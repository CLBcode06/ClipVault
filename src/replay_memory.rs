//! Small allocation helpers shared by the application and the reproducible replay benchmark,
//! plus the process-wide replay memory accounting.
//!
//! Accounting model (the exact guarantee):
//! - `ReplayMemory` is a shared, atomically updated counter of the bytes currently owned by the
//!   replay subsystem across the live buffer and any F8 save job. What is counted is the
//!   payload: every compressed frame's JPEG bytes (`jpeg.len()`) plus every audio chunk's i16
//!   PCM (`samples * 2`).
//! - Hard limit: the counter is only ever increased through `try_reserve()`, which succeeds
//!   only when `accounted + bytes <= budget` (atomic CAS). `accounted()` therefore never
//!   exceeds `budget()` - not under concurrent reservations, and not while a save job holds
//!   drained data (the drain stays charged until its `ReplayDrain` is dropped).
//! - When a new frame does not fit, the live buffer evicts its oldest frame+audio pair first
//!   (releasing those bytes) and drops the new frame if it still does not fit. Replay fps,
//!   JPEG quality and the configured replay duration are unchanged; only the oldest pairs are
//!   evicted early when the budget is reached.
//! - NOT counted: container/vector spare capacity, the replay buffer's reusable JPEG RGB
//!   conversion scratch and one recycled JPEG output vector capacity, one decoded BGRA frame and other Media Foundation encoder
//!   buffers while a clip is saved, capture-side CPU/GPU buffers, and the rest of the process.
//!   The budget is a replay payload budget, not a process RAM cap.
//! - The accounting is lock-free (atomics) so the capture worker and the save thread never block
//!   each other on accounting.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Fallback replay payload budget when Windows cannot report physical memory.
pub const DEFAULT_MEMORY_BUDGET_BYTES: usize = 256 * 1024 * 1024;

/// Choose a conservative shared replay-payload budget from current machine memory.
/// It uses at most one eighth of physical RAM and at most half of currently available RAM,
/// bounded to 64 MiB..1 GiB. This replaces the old fixed 96 MiB ceiling while keeping the
/// payload accounting hard-bounded. The budget covers compressed frames, PCM and save-job
/// copies; it is not a process-wide RAM limit.
pub fn recommended_budget_bytes() -> usize {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status).is_ok() };
    if !ok {
        return DEFAULT_MEMORY_BUDGET_BYTES;
    }
    let total_limit = (status.ullTotalPhys / 8) as usize;
    let available_limit = (status.ullAvailPhys / 2) as usize;
    total_limit
        .min(available_limit)
        .clamp(64 * 1024 * 1024, 1024 * 1024 * 1024)
}

#[cfg(test)]
mod budget_tests {
    const MIB: usize = 1024 * 1024;

    fn budget_for(total: usize, available: usize) -> usize {
        (total / 8).min(available / 2).clamp(64 * MIB, 1024 * MIB)
    }

    #[test]
    fn adaptive_budget_scales_with_ram_and_available_memory() {
        assert_eq!(budget_for(4 * 1024 * MIB, 2 * 1024 * MIB), 512 * MIB);
        assert_eq!(budget_for(16 * 1024 * MIB, 8 * 1024 * MIB), 1024 * MIB);
        assert_eq!(budget_for(8 * 1024 * MIB, 128 * MIB), 64 * MIB);
    }
}

/// Transfer both replay queues into the save job without copying their elements.
pub(crate) fn take_replay_queues<T, U>(
    frames: &mut VecDeque<T>,
    audio: &mut VecDeque<U>,
) -> (VecDeque<T>, VecDeque<U>) {
    (std::mem::take(frames), std::mem::take(audio))
}

/// Copy one audio chunk into a reusable output buffer and pad it to the encoder's sample count.
/// The sample sequence and zero-padding are identical to clone-then-resize.
pub(crate) fn reuse_audio_chunk(scratch: &mut Vec<i16>, chunk: &[i16], target_samples: usize) {
    scratch.clear();
    scratch.extend_from_slice(chunk);
    if scratch.len() < target_samples {
        scratch.resize(target_samples, 0);
    }
}

/// Bytes charged for an audio chunk held in the replay buffer or a save job (i16 PCM).
pub fn audio_bytes(chunk: &[i16]) -> usize {
    std::mem::size_of_val(chunk)
}

/// Bytes charged for a compressed frame.
pub fn frame_bytes(frame: &[u8]) -> usize {
    frame.len()
}

pub struct ReplayMemory {
    budget: AtomicUsize,
    accounted: AtomicUsize,
    peak: AtomicUsize,
    /// Bytes evicted from the front of the buffer because of the budget (diagnostics).
    evicted: AtomicUsize,
}

impl ReplayMemory {
    pub fn new(budget: usize) -> Arc<Self> {
        Arc::new(Self {
            budget: AtomicUsize::new(budget.max(4 * 1024 * 1024)),
            accounted: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            evicted: AtomicUsize::new(0),
        })
    }

    pub fn budget(&self) -> usize {
        self.budget.load(Ordering::Relaxed)
    }
    /// Bytes currently owned by the live replay buffer plus any save jobs.
    pub fn accounted(&self) -> usize {
        self.accounted.load(Ordering::Relaxed)
    }
    pub fn peak(&self) -> usize {
        self.peak.load(Ordering::Relaxed)
    }
    pub fn evicted(&self) -> usize {
        self.evicted.load(Ordering::Relaxed)
    }
    // Used by unit tests only.
    #[cfg(test)]
    pub fn over_budget(&self) -> bool {
        self.accounted() > self.budget()
    }

    /// Try to reserve `bytes` from the shared budget atomically. Returns true and adds the
    /// bytes to the account only if `accounted + bytes <= budget`; the counter never exceeds
    /// the budget, even with several threads reserving concurrently.
    pub fn try_reserve(&self, bytes: usize) -> bool {
        let budget = self.budget.load(Ordering::Relaxed);
        let mut cur = self.accounted.load(Ordering::Acquire);
        loop {
            let Some(next) = cur.checked_add(bytes) else {
                return false;
            };
            if next > budget {
                return false;
            }
            match self.accounted.compare_exchange_weak(
                cur,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    let mut peak = self.peak.load(Ordering::Relaxed);
                    while next > peak {
                        match self.peak.compare_exchange_weak(
                            peak,
                            next,
                            Ordering::AcqRel,
                            Ordering::Relaxed,
                        ) {
                            Ok(_) => break,
                            Err(p) => peak = p,
                        }
                    }
                    return true;
                }
                Err(p) => cur = p,
            }
        }
    }

    /// Return `bytes` to the shared budget. Debug builds assert on over-release; release builds
    /// saturate at zero so an accounting bug cannot underflow the counter.
    pub fn release(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let mut cur = self.accounted.load(Ordering::Acquire);
        loop {
            debug_assert!(
                cur >= bytes,
                "ReplayMemory release exceeds reserved bytes: releasing {bytes} from {cur}"
            );
            let next = cur.saturating_sub(bytes);
            match self.accounted.compare_exchange_weak(
                cur,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(p) => cur = p,
            }
        }
    }

    pub fn note_evicted(&self, bytes: usize) {
        self.evicted.fetch_add(bytes, Ordering::Relaxed);
    }
}

// This file is also included by benches/replay_memory.rs (which builds with cfg(test) but
// never runs these tests), so the imports below are not always "used" in that build.
#[cfg(test)]
#[allow(unused_imports)]
mod tests {
    use super::{audio_bytes, frame_bytes, reuse_audio_chunk, take_replay_queues, ReplayMemory};
    use std::collections::VecDeque;

    #[test]
    #[should_panic(expected = "ReplayMemory release exceeds reserved bytes")]
    fn release_detects_double_release_in_debug_builds() {
        let memory = ReplayMemory::new(1024);
        assert!(memory.try_reserve(16));
        memory.release(16);
        memory.release(16);
    }

    #[test]
    fn queue_transfer_moves_capacity_and_values() {
        let mut frames = VecDeque::with_capacity(32);
        let mut audio = VecDeque::with_capacity(32);
        frames.push_back(vec![1u8, 2, 3]);
        audio.push_back(vec![4i16, 5, 6]);
        let frame_capacity = frames.capacity();
        let audio_capacity = audio.capacity();

        let (drained_frames, drained_audio) = take_replay_queues(&mut frames, &mut audio);

        assert_eq!(frames.capacity(), 0);
        assert_eq!(audio.capacity(), 0);
        assert_eq!(drained_frames.capacity(), frame_capacity);
        assert_eq!(drained_audio.capacity(), audio_capacity);
        assert_eq!(drained_frames[0], [1, 2, 3]);
        assert_eq!(drained_audio[0], [4, 5, 6]);
    }

    #[test]
    fn reusable_audio_buffer_matches_clone_and_resize() {
        let chunk = vec![123i16; 3200];
        let mut expected = chunk.clone();
        expected.resize(6400, 0);
        let mut scratch = Vec::new();

        reuse_audio_chunk(&mut scratch, &chunk, 6400);
        assert_eq!(scratch, expected);
        reuse_audio_chunk(&mut scratch, &chunk[..100], 6400);
        assert_eq!(&scratch[..100], &chunk[..100]);
        assert!(scratch[100..].iter().all(|sample| *sample == 0));
    }

    #[test]
    fn memory_accounting_tracks_charge_release_and_peak() {
        let mem = ReplayMemory::new(8 * 1024 * 1024);
        assert_eq!(mem.accounted(), 0);
        assert_eq!(mem.budget(), 8 * 1024 * 1024);
        assert!(mem.try_reserve(1000));
        assert!(mem.try_reserve(500));
        assert_eq!(mem.accounted(), 1500);
        assert_eq!(mem.peak(), 1500);
        mem.release(700);
        assert_eq!(mem.accounted(), 800);
        assert_eq!(mem.peak(), 1500);
        // Release the remaining reservation exactly; over-release is covered by the panic test.
        mem.release(800);
        assert_eq!(mem.accounted(), 0);
        assert!(!mem.over_budget());
    }

    #[test]
    fn try_reserve_never_lets_the_account_exceed_the_budget() {
        // ReplayMemory floors the budget at 4 MiB.
        let mem = ReplayMemory::new(0);
        let budget = mem.budget();
        assert!(
            mem.try_reserve(budget),
            "the whole budget must be reservable"
        );
        assert_eq!(mem.accounted(), budget);
        assert!(
            !mem.try_reserve(1),
            "a reservation beyond the budget must be rejected"
        );
        assert_eq!(
            mem.accounted(),
            budget,
            "a rejected reservation must not change the account"
        );
        assert!(!mem.over_budget());
        mem.release(1000);
        assert!(mem.try_reserve(1000));
        assert_eq!(mem.accounted(), budget);
        assert!(
            !mem.try_reserve(usize::MAX),
            "overflowing reservations must be rejected"
        );
    }

    #[test]
    fn concurrent_reservations_never_exceed_the_budget() {
        let mem = ReplayMemory::new(4 * 1024 * 1024);
        let budget = mem.budget();
        let chunk = 64 * 1024usize;
        let mut handles = Vec::new();
        for _ in 0..8 {
            let m = mem.clone();
            handles.push(std::thread::spawn(move || {
                let mut reserved = 0usize;
                for _ in 0..200 {
                    if m.try_reserve(chunk) {
                        reserved += chunk;
                    }
                }
                reserved
            }));
        }
        let total: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
        assert!(total <= budget, "reserved {total} > budget {budget}");
        assert!(
            total >= budget - 7 * chunk,
            "reservations should fill most of the budget, got {total}"
        );
        assert!(mem.accounted() <= mem.budget());
        assert!(!mem.over_budget());
    }

    #[test]
    fn memory_budget_floor_and_audio_byte_count() {
        let mem = ReplayMemory::new(0);
        assert_eq!(mem.budget(), 4 * 1024 * 1024);
        assert_eq!(audio_bytes(&[0i16; 3200]), 6400);
        assert_eq!(frame_bytes(&[0u8; 1234]), 1234);
    }
}
