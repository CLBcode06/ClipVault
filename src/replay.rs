//! Rolling pre-roll replay buffer: keeps the most recent N seconds of frames and audio so an F8
//! clip saves what just happened instead of the next N seconds.
//!
//! Memory efficiency: raw BGRA frames at 1080p are ~8 MB each (gigabytes for a 30 s buffer), so
//! each captured frame is JPEG-compressed with WIC when pushed into the buffer and decoded back to
//! BGRA only when a clip is saved. Audio is stored as 16-bit PCM instead of f32.
//!
//! All replay data (compressed frames + audio PCM payload) is accounted against one shared
//! `ReplayMemory` budget with an atomic reserve-before-admit rule (`try_reserve`), so the
//! account can never exceed the budget, even while a save job holds drained data (it stays
//! charged until the save job drops its `ReplayDrain`). A new frame+audio pair that does not
//! fit triggers eviction of the oldest pairs (1 frame + 1 audio chunk together) and is dropped
//! if it still does not fit; the replay cadence (15 fps), JPEG quality and configured duration
//! are unchanged.
use crate::capture::Frame;
use crate::replay_memory::{audio_bytes, frame_bytes, take_replay_queues, ReplayMemory};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Default memory budget for the buffered (compressed) frames and audio.
pub const DEFAULT_MEMORY_BUDGET_BYTES: usize = crate::replay_memory::DEFAULT_MEMORY_BUDGET_BYTES;

/// One buffered frame: JPEG bytes (compressed) plus its dimensions.
pub struct BufferedFrame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Owned set of paired pre-roll frames (compressed) and audio chunks drained from the buffer.
/// The drained bytes stay charged to the shared `ReplayMemory` until this value is dropped.
pub struct ReplayDrain {
    pub frames: VecDeque<BufferedFrame>,
    pub audio: VecDeque<Vec<i16>>,
    pub seconds: f64,
    pub fps: u32,
    // Read by unit tests only (drain diagnostics).
    #[cfg_attr(not(test), allow(dead_code))]
    pub bytes: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    pub audio_bytes: usize,
    memory: Option<Arc<ReplayMemory>>,
    charged: usize,
}

impl ReplayDrain {
    /// Total bytes (frames + audio) held by this drain, still charged to the shared budget.
    #[cfg(test)]
    pub fn accounted_bytes(&self) -> usize {
        self.frames
            .iter()
            .map(|f| frame_bytes(&f.jpeg))
            .sum::<usize>()
            + self.audio.iter().map(|c| audio_bytes(c)).sum::<usize>()
    }
}

impl Drop for ReplayDrain {
    fn drop(&mut self) {
        if let Some(mem) = &self.memory {
            mem.release(self.charged);
        }
    }
}

pub struct ReplayBuffer {
    max_seconds: f64,
    fps: u32,
    width: u32,
    height: u32,
    /// Compressed frames in chronological order (oldest first).
    frames: VecDeque<BufferedFrame>,
    /// Audio chunks paired 1:1 with frames: interleaved stereo i16 at 48 kHz.
    audio: VecDeque<Vec<i16>>,
    frame_duration: Duration,
    last_push: Option<Instant>,
    /// Bytes currently charged to `memory` by this buffer (frames + audio).
    buffered_bytes: usize,
    /// Bytes of frame payload held (subset of `buffered_bytes`, diagnostics/compat).
    frame_bytes: usize,
    /// Bytes of audio PCM held (subset of `buffered_bytes`).
    audio_bytes: usize,
    /// Shared replay memory account (budget + live buffer + save jobs).
    memory: Arc<ReplayMemory>,
    /// Count of frames dropped due to the memory budget (diagnostics).
    pub dropped_for_budget: u64,
}

impl ReplayBuffer {
    // Used by unit tests (and other test modules) only.
    #[cfg(test)]
    pub fn new(seconds: f64, fps: u32, width: u32, height: u32) -> Self {
        Self::with_memory(
            seconds,
            fps,
            width,
            height,
            ReplayMemory::new(DEFAULT_MEMORY_BUDGET_BYTES),
        )
    }

    pub fn with_memory(
        seconds: f64,
        fps: u32,
        width: u32,
        height: u32,
        memory: Arc<ReplayMemory>,
    ) -> Self {
        Self {
            max_seconds: seconds.max(1.0),
            fps: fps.max(1),
            width: width.max(2),
            height: height.max(2),
            frames: VecDeque::new(),
            audio: VecDeque::new(),
            frame_duration: Duration::from_secs_f64(1.0 / fps.max(1) as f64),
            last_push: None,
            buffered_bytes: 0,
            frame_bytes: 0,
            audio_bytes: 0,
            memory,
            dropped_for_budget: 0,
        }
    }

    #[cfg(test)]
    pub fn memory(&self) -> &Arc<ReplayMemory> {
        &self.memory
    }

    fn capacity(&self) -> usize {
        ((self.max_seconds * self.fps as f64).ceil() as usize).max(2)
    }

    pub fn is_due(&self) -> bool {
        match self.last_push {
            None => true,
            Some(t) => t.elapsed() >= self.frame_duration.saturating_sub(Duration::from_millis(1)),
        }
    }

    fn pop_front(&mut self) -> bool {
        if let Some(f) = self.frames.pop_front() {
            let fb = frame_bytes(&f.jpeg);
            self.frame_bytes = self.frame_bytes.saturating_sub(fb);
            self.buffered_bytes = self.buffered_bytes.saturating_sub(fb);
            self.memory.release(fb);
            if let Some(chunk) = self.audio.pop_front() {
                let ab = audio_bytes(&chunk);
                self.audio_bytes = self.audio_bytes.saturating_sub(ab);
                self.buffered_bytes = self.buffered_bytes.saturating_sub(ab);
                self.memory.release(ab);
            }
            return true;
        }
        false
    }

    /// Push a captured frame (encoded to JPEG) and the paired audio chunk (i16 PCM).
    /// Evicts the oldest frame/audio pairs to stay within `max_seconds` and the shared budget.
    ///
    /// Budget rule: the new frame+audio pair is admitted only after `try_reserve` succeeds, so
    /// the shared account can never exceed the budget. If it does not fit, oldest pairs are
    /// evicted (never dropping the newest frame being pushed) until it fits; if it still does
    /// not fit (e.g. a save job holds most of the budget), the new pair is dropped instead.
    pub fn push(&mut self, frame: &Frame, audio_chunk: Vec<i16>) {
        let w = frame.width & !1;
        let h = frame.height & !1;
        let jpeg = match crate::jpeg::encode_jpeg(w, h, &frame.bgra, frame.stride) {
            Ok(j) => j,
            Err(_) => return,
        };
        let fb = frame_bytes(&jpeg);
        let ab = audio_bytes(&audio_chunk);
        while !self.memory.try_reserve(fb + ab) {
            // Evict the oldest pair to make room. If the buffer is already empty and the new
            // pair still does not fit (e.g. a save job holds most of the budget), drop the new
            // pair: the account never exceeds the budget and the next frame is tried again.
            if self.frames.is_empty() {
                return;
            }
            let before = self.buffered_bytes;
            self.pop_front();
            let freed = before.saturating_sub(self.buffered_bytes);
            self.dropped_for_budget += 1;
            self.memory.note_evicted(freed);
        }
        self.frames.push_back(BufferedFrame {
            jpeg,
            width: w,
            height: h,
        });
        self.audio.push_back(audio_chunk);
        self.frame_bytes += fb;
        self.audio_bytes += ab;
        self.buffered_bytes += fb + ab;
        let cap = self.capacity();
        while self.frames.len() > cap {
            self.pop_front();
        }
        let _ = (self.width, self.height);
        self.last_push = Some(Instant::now());
    }

    pub fn current_seconds(&self) -> f64 {
        self.frames.len() as f64 / self.fps as f64
    }
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }
    pub fn fps(&self) -> u32 {
        self.fps
    }
    /// Bytes held by this buffer (frames + audio).
    pub fn buffered_bytes(&self) -> usize {
        self.buffered_bytes
    }
    #[cfg(test)]
    pub fn frame_bytes(&self) -> usize {
        self.frame_bytes
    }
    #[cfg(test)]
    pub fn audio_bytes(&self) -> usize {
        self.audio_bytes
    }

    /// Drain the whole buffer for encoding. The audio chunks and frames are paired 1:1.
    /// The drained bytes remain charged to the shared budget until the returned `ReplayDrain`
    /// is dropped.
    pub fn drain(&mut self) -> ReplayDrain {
        // Move the queues into the drain instead of collecting them into new Vecs. The old
        // implementation allocated a second set of queue storage and left the original
        // VecDeque capacities resident in the live buffer while the save thread encoded.
        // `take` transfers ownership of those allocations to the drain with no element copies.
        let (frames, audio) = take_replay_queues(&mut self.frames, &mut self.audio);
        let dur = frames.len() as f64 / self.fps.max(1) as f64;
        let bytes = self.frame_bytes;
        let audio_bytes = self.audio_bytes;
        let charged = self.buffered_bytes;
        self.buffered_bytes = 0;
        self.frame_bytes = 0;
        self.audio_bytes = 0;
        self.last_push = None;
        ReplayDrain {
            frames,
            audio,
            seconds: dur,
            fps: self.fps,
            bytes,
            audio_bytes,
            memory: Some(self.memory.clone()),
            charged,
        }
    }

    /// Drop all buffered data and return its bytes to the shared budget.
    pub fn clear(&mut self) {
        self.frames.clear();
        self.audio.clear();
        if self.buffered_bytes > 0 {
            self.memory.release(self.buffered_bytes);
        }
        self.buffered_bytes = 0;
        self.frame_bytes = 0;
        self.audio_bytes = 0;
        self.last_push = None;
    }
}

impl Drop for ReplayBuffer {
    fn drop(&mut self) {
        // A replaced buffer (settings/target change) must return its bytes to the shared budget
        // so the next buffer starts from the same account.
        if self.buffered_bytes > 0 {
            self.memory.release(self.buffered_bytes);
            self.buffered_bytes = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay_memory::ReplayMemory;

    fn buf_with(seconds: f64, fps: u32, mem: Arc<ReplayMemory>) -> ReplayBuffer {
        ReplayBuffer::with_memory(seconds, fps, 640, 480, mem)
    }

    fn raw_frame(w: u32, h: u32) -> Frame {
        // JPEG-encodable synthetic frame (flat colour so the encoded size is tiny and stable).
        Frame {
            width: w,
            height: h,
            bgra: vec![0x80; (w * h * 4) as usize],
            stride: (w * 4) as usize,
        }
    }

    #[test]
    fn drain_moves_queue_allocations_out_of_live_buffer() {
        let mem = ReplayMemory::new(8 * 1024 * 1024);
        let mut buffer = ReplayBuffer::with_memory(10.0, 15, 1920, 1080, mem.clone());
        buffer.frames = VecDeque::with_capacity(64);
        buffer.audio = VecDeque::with_capacity(64);
        buffer.frames.push_back(BufferedFrame {
            jpeg: vec![1, 2, 3, 4],
            width: 1920,
            height: 1080,
        });
        buffer.audio.push_back(vec![10, 20, 30, 40]);
        buffer.frame_bytes = 4;
        buffer.audio_bytes = 8;
        buffer.buffered_bytes = 12;
        assert!(mem.try_reserve(12));

        let frame_capacity = buffer.frames.capacity();
        let audio_capacity = buffer.audio.capacity();
        let drained = buffer.drain();

        assert_eq!(drained.frames.len(), 1);
        assert_eq!(drained.audio.len(), 1);
        assert_eq!(drained.frames[0].jpeg, [1, 2, 3, 4]);
        assert_eq!(drained.audio[0], [10, 20, 30, 40]);
        assert_eq!(drained.bytes, 4);
        assert_eq!(drained.audio_bytes, 8);
        assert_eq!(drained.accounted_bytes(), 12);
        assert_eq!(buffer.buffered_bytes(), 0);
        assert_eq!(buffer.frame_count(), 0);
        assert_eq!(buffer.frames.capacity(), 0);
        assert_eq!(buffer.audio.capacity(), 0);
        assert_eq!(frame_capacity, drained.frames.capacity());
        assert_eq!(audio_capacity, drained.audio.capacity());
        // Drained data stays charged while the save job owns it.
        assert_eq!(mem.accounted(), 12);
        drop(drained);
        assert_eq!(mem.accounted(), 0);
    }

    #[test]
    fn drain_preserves_frame_audio_pairing_and_timing() {
        let mut buffer = ReplayBuffer::new(10.0, 15, 640, 480);
        for value in 0..3u8 {
            buffer.frames.push_back(BufferedFrame {
                jpeg: vec![value],
                width: 640,
                height: 480,
            });
            buffer.audio.push_back(vec![value as i16, -(value as i16)]);
        }

        let drained = buffer.drain();
        assert_eq!(drained.seconds, 3.0 / 15.0);
        assert_eq!(drained.fps, 15);
        assert_eq!(drained.frames.len(), drained.audio.len());
        for (index, (frame, audio)) in drained.frames.iter().zip(drained.audio.iter()).enumerate() {
            assert_eq!(frame.jpeg, [index as u8]);
            assert_eq!(audio, &[index as i16, -(index as i16)]);
        }
    }

    #[test]
    fn push_counts_frames_and_audio_and_releases_on_clear() {
        let mem = ReplayMemory::new(64 * 1024 * 1024);
        let mut buffer = buf_with(10.0, 15, mem.clone());
        let frame = raw_frame(640, 480);
        buffer.push(&frame, vec![0i16; 3200]);
        buffer.push(&frame, vec![0i16; 3200]);
        assert_eq!(buffer.frame_count(), 2);
        assert_eq!(buffer.audio_bytes(), 2 * 6400);
        assert_eq!(
            buffer.buffered_bytes(),
            buffer.frame_bytes() + buffer.audio_bytes()
        );
        assert_eq!(mem.accounted(), buffer.buffered_bytes());
        assert_eq!(mem.budget(), 64 * 1024 * 1024);
        buffer.clear();
        assert_eq!(buffer.buffered_bytes(), 0);
        assert_eq!(mem.accounted(), 0);
    }

    #[test]
    fn budget_evicts_oldest_pairs_and_never_drops_below_two_frames() {
        // A noisy frame compresses poorly, so a 4 MiB budget is exceeded after a few frames.
        let mem = ReplayMemory::new(4 * 1024 * 1024);
        let mut buffer = buf_with(30.0, 15, mem.clone());
        let w = 640u32;
        let h = 480u32;
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let mut seed = 0x1234_5678u32;
        for px in bgra.as_chunks_mut::<4>().0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            px[0] = (seed >> 8) as u8;
            px[1] = (seed >> 16) as u8;
            px[2] = (seed >> 24) as u8;
            px[3] = 255;
        }
        let frame = Frame {
            width: w,
            height: h,
            bgra,
            stride: (w * 4) as usize,
        };
        for _ in 0..300 {
            buffer.push(&frame, vec![0i16; 3200]);
        }
        assert!(buffer.frame_count() >= 2);
        assert_eq!(
            buffer.audio_bytes() / 6400,
            buffer.frame_count(),
            "frames and audio stay paired 1:1"
        );
        assert!(
            mem.accounted() <= mem.budget(),
            "shared budget respected: {} > {}",
            mem.accounted(),
            mem.budget()
        );
        assert!(buffer.dropped_for_budget > 0);
        assert_eq!(mem.accounted(), buffer.buffered_bytes());
    }

    #[test]
    fn shared_budget_counts_drained_data_until_save_job_drops_it() {
        let mem = ReplayMemory::new(64 * 1024 * 1024);
        let mut buffer = buf_with(10.0, 15, mem.clone());
        let frame = raw_frame(640, 480);
        for _ in 0..5 {
            buffer.push(&frame, vec![0i16; 3200]);
        }
        let live_before = buffer.buffered_bytes();
        let drain = buffer.drain();
        assert_eq!(buffer.buffered_bytes(), 0);
        // While the save job holds the drain, its bytes are still accounted.
        assert_eq!(mem.accounted(), live_before);
        // The live buffer refills under the same shared budget.
        buffer.push(&frame, vec![0i16; 3200]);
        assert_eq!(mem.accounted(), live_before + buffer.buffered_bytes());
        drop(drain);
        assert_eq!(mem.accounted(), buffer.buffered_bytes());
    }

    #[test]
    fn full_budget_held_by_save_job_drops_new_frames_without_exceeding_budget() {
        // 4 MiB is the ReplayMemory floor. Fill the buffer with noisy frames until it is
        // close to the budget, drain it (a save job now owns the data) and keep pushing.
        let mem = ReplayMemory::new(4 * 1024 * 1024);
        let mut buffer = buf_with(30.0, 15, mem.clone());
        let w = 640u32;
        let h = 480u32;
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let mut seed = 0x9e37_79b9u32;
        for px in bgra.as_chunks_mut::<4>().0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            px[0] = (seed >> 8) as u8;
            px[1] = (seed >> 16) as u8;
            px[2] = (seed >> 24) as u8;
            px[3] = 255;
        }
        let frame = Frame {
            width: w,
            height: h,
            bgra,
            stride: (w * 4) as usize,
        };
        for _ in 0..40 {
            buffer.push(&frame, vec![0i16; 3200]);
        }
        assert!(mem.accounted() <= mem.budget());
        let drain = buffer.drain();
        let drain_bytes = drain.accounted_bytes();
        assert_eq!(mem.accounted(), drain_bytes);
        // Push many frames while the save job still owns most/all of the budget.
        for _ in 0..80 {
            buffer.push(&frame, vec![0i16; 3200]);
            assert!(
                mem.accounted() <= mem.budget(),
                "account {} exceeded budget {} while a save job held {} bytes",
                mem.accounted(),
                mem.budget(),
                drain_bytes
            );
        }
        assert_eq!(mem.accounted(), drain_bytes + buffer.buffered_bytes());
        // Once the save job drops its drain, the live buffer can grow again.
        let before = buffer.buffered_bytes();
        drop(drain);
        for _ in 0..5 {
            buffer.push(&frame, vec![0i16; 3200]);
        }
        assert!(mem.accounted() <= mem.budget());
        assert!(buffer.buffered_bytes() > 0 || before == 0);
        assert_eq!(mem.accounted(), buffer.buffered_bytes());
    }

    #[test]
    fn frame_larger_than_the_whole_budget_is_dropped_without_charging() {
        // 4 MiB is the ReplayMemory floor. A fully random 4K BGRA frame compresses to more
        // than 4 MiB of JPEG, so it can never be admitted.
        let mem = ReplayMemory::new(4 * 1024 * 1024);
        let mut buffer = buf_with(30.0, 15, mem.clone());
        let (w, h) = (3840u32, 2160u32);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let mut seed = 0x1234_5678u32;
        for px in bgra.as_chunks_mut::<4>().0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            px[0] = (seed >> 8) as u8;
            px[1] = (seed >> 16) as u8;
            px[2] = (seed >> 24) as u8;
            px[3] = 255;
        }
        let huge = Frame {
            width: w,
            height: h,
            bgra,
            stride: (w * 4) as usize,
        };
        buffer.push(&huge, vec![0i16; 3200]);
        assert!(
            mem.accounted() <= mem.budget(),
            "account {} > budget {}",
            mem.accounted(),
            mem.budget()
        );
        assert_eq!(
            buffer.frame_count(),
            0,
            "an oversized frame must not be stored"
        );
        assert_eq!(
            mem.accounted(),
            0,
            "a rejected frame must not leave bytes charged"
        );
    }

    #[test]
    fn new_buffer_uses_default_96_mib_budget() {
        let buffer = ReplayBuffer::new(30.0, 15, 1920, 1080);
        assert_eq!(buffer.memory().budget(), 96 * 1024 * 1024);
        assert_eq!(DEFAULT_MEMORY_BUDGET_BYTES, 96 * 1024 * 1024);
    }
}
