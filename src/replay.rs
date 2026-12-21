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
//! if it still does not fit.
//!
//! Time window (v0.2.0): the buffer targets the configured clip length at the configured F8
//! frame rate (`capacity = clip_seconds * fps` frames). That is the *preferred* window: it is
//! met whenever the payload budget allows (the configured duration is not shortened by the
//! cap). Replay memory is bounded by a machine-aware shared budget (a fraction of physical and
//! available RAM, capped at 1 GiB). When the preferred window cannot fit, the oldest pairs are
//! evicted and Settings shows an amber warning with the duration that actually fits.
use crate::capture::Frame;
use crate::replay_memory::{audio_bytes, frame_bytes, take_replay_queues, ReplayMemory};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Fallback memory budget for the buffered (compressed) frames and audio.
#[allow(dead_code)] // Compatibility constant used by the test-only constructor.
pub const DEFAULT_MEMORY_BUDGET_BYTES: usize = crate::replay_memory::DEFAULT_MEMORY_BUDGET_BYTES;

/// One buffered frame: JPEG bytes (compressed) plus its dimensions and timeline position.
pub struct BufferedFrame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Presentation time in microseconds, relative to the oldest frame of the buffer (or to
    /// the buffer's first captured frame). For a fixed frame rate this is `index * 1e6/fps`;
    /// for Unlimited it is the measured capture-clock time, so the saved clip keeps real
    /// time and audio stays in sync.
    pub pts_us: u64,
}

/// Owned set of paired pre-roll frames (compressed) and audio chunks drained from the buffer.
/// The drained bytes stay charged to the shared `ReplayMemory` until this value is dropped.
pub struct ReplayDrain {
    pub frames: VecDeque<BufferedFrame>,
    pub audio: VecDeque<Vec<i16>>,
    pub seconds: f64,
    pub fps: u32,
    /// True when the frames carry measured (variable) timestamps from an Unlimited capture;
    /// the encoder then uses each frame's `pts_us` instead of fixed `1/fps` spacing.
    pub variable: bool,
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
    /// True once a frame was pushed with a measured timestamp (Unlimited capture). The window
    /// is then clipped by time rather than by frame count.
    variable: bool,
    /// PTS of the newest frame (monotonic capture-clock microseconds).
    last_pts_us: u64,
    /// Bytes currently charged to `memory` by this buffer (frames + audio).
    buffered_bytes: usize,
    /// Bytes of frame payload held (subset of `buffered_bytes`, diagnostics/compat).
    frame_bytes: usize,
    /// Bytes of audio PCM held (subset of `buffered_bytes`).
    audio_bytes: usize,
    /// Shared replay memory account (budget + live buffer + save jobs).
    memory: Arc<ReplayMemory>,
    /// Reused full-frame BGRA-to-BGR conversion storage for JPEG encoding.
    rgb_scratch: Vec<u8>,
    /// One recycled compressed-frame allocation reused after the oldest frame is evicted.
    jpeg_pool: Vec<Vec<u8>>,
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
            variable: false,
            last_pts_us: 0,
            buffered_bytes: 0,
            frame_bytes: 0,
            audio_bytes: 0,
            memory,
            rgb_scratch: Vec::new(),
            jpeg_pool: Vec::with_capacity(1),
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

    /// Mark the beginning of a capture cycle so capture, audio acquisition and JPEG work all
    /// consume the same frame-time budget instead of being added after the configured interval.
    pub fn mark_capture_started(&mut self) {
        self.last_push = Some(Instant::now());
    }

    fn recycle_jpeg(&mut self, mut jpeg: Vec<u8>) {
        jpeg.clear();
        // Retain only one buffer: this captures the common one-frame eviction cadence without
        // accumulating spare high-resolution allocations outside the payload budget.
        if self.jpeg_pool.is_empty() {
            self.jpeg_pool.push(jpeg);
        }
    }

    fn pop_front(&mut self) -> bool {
        if let Some(f) = self.frames.pop_front() {
            let fb = frame_bytes(&f.jpeg);
            self.recycle_jpeg(f.jpeg);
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
    // Used by unit tests and the encoder test; the replay worker uses `push_with_timing`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn push(&mut self, frame: &Frame, audio_chunk: Vec<i16>) {
        self.push_with_timing(frame, audio_chunk, None);
    }

    /// Push a frame with an optional measured PTS (capture-clock microseconds since the first
    /// buffered frame). `None` uses the fixed `1/fps` slot spacing. A `Some` value marks the
    /// buffer as variable-rate (Unlimited capture): its window is then clipped by
    /// `max_seconds` of real time instead of by frame count.
    pub fn push_with_timing(&mut self, frame: &Frame, audio_chunk: Vec<i16>, pts_us: Option<u64>) {
        let w = frame.width & !1;
        let h = frame.height & !1;
        let mut jpeg = self.jpeg_pool.pop().unwrap_or_default();
        if crate::jpeg::encode_jpeg_with_scratch_into(
            w,
            h,
            &frame.bgra,
            frame.stride,
            &mut self.rgb_scratch,
            &mut jpeg,
        )
        .is_err()
        {
            self.recycle_jpeg(jpeg);
            return;
        }
        let fb = frame_bytes(&jpeg);
        let ab = audio_bytes(&audio_chunk);
        while !self.memory.try_reserve(fb + ab) {
            // Evict the oldest pair to make room. If the buffer is already empty and the new
            // pair still does not fit (e.g. a save job holds most of the budget), drop the new
            // pair: the account never exceeds the budget and the next frame is tried again.
            if self.frames.is_empty() {
                self.recycle_jpeg(jpeg);
                return;
            }
            let before = self.buffered_bytes;
            self.pop_front();
            let freed = before.saturating_sub(self.buffered_bytes);
            self.dropped_for_budget += 1;
            self.memory.note_evicted(freed);
        }
        let pts_us = match pts_us {
            Some(t) => {
                self.variable = true;
                self.last_pts_us = t;
                t
            }
            None => {
                if self.frames.is_empty() {
                    self.last_pts_us = 0;
                }
                let step = 1_000_000 / self.fps.max(1) as u64;
                self.last_pts_us += step;
                self.last_pts_us
            }
        };
        self.frames.push_back(BufferedFrame {
            jpeg,
            width: w,
            height: h,
            pts_us,
        });
        self.audio.push_back(audio_chunk);
        self.frame_bytes += fb;
        self.audio_bytes += ab;
        self.buffered_bytes += fb + ab;
        if self.variable {
            // Window by time: drop pairs older than max_seconds behind the newest frame.
            let max_us = (self.max_seconds * 1_000_000.0) as u64;
            while let Some(oldest) = self.frames.front() {
                if self.last_pts_us.saturating_sub(oldest.pts_us) <= max_us {
                    break;
                }
                self.pop_front();
            }
        } else {
            let cap = self.capacity();
            while self.frames.len() > cap {
                self.pop_front();
            }
        }
        let _ = (self.width, self.height);
    }

    pub fn current_seconds(&self) -> f64 {
        if self.variable {
            // Real elapsed time between the oldest buffered frame and the newest one.
            match (self.frames.front(), self.frames.back()) {
                (Some(f), Some(b)) => (b.pts_us.saturating_sub(f.pts_us)) as f64 / 1_000_000.0,
                _ => 0.0,
            }
        } else {
            self.frames.len() as f64 / self.fps as f64
        }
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
        // Normalize PTS so the saved clip starts at zero.
        let base = frames.front().map(|f| f.pts_us).unwrap_or(0);
        let mut frames = frames;
        for f in frames.iter_mut() {
            f.pts_us = f.pts_us.saturating_sub(base);
        }
        let dur = if self.variable {
            frames
                .back()
                .map(|f| f.pts_us as f64 / 1_000_000.0)
                .unwrap_or(0.0)
        } else {
            frames.len() as f64 / self.fps.max(1) as f64
        };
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
            variable: self.variable,
            bytes,
            audio_bytes,
            memory: Some(self.memory.clone()),
            charged,
        }
    }

    /// Drop all buffered data and return its bytes to the shared budget.
    pub fn clear(&mut self) {
        while let Some(frame) = self.frames.pop_front() {
            self.recycle_jpeg(frame.jpeg);
        }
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
            pts_us: 0,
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
                pts_us: value as u64 * 66_666,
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
    fn evicted_jpeg_output_capacity_is_reused_for_the_next_frame() {
        let mem = ReplayMemory::new(8 * 1024 * 1024);
        let mut buffer = ReplayBuffer::with_memory(1.0, 1, 64, 64, mem);
        let frame = raw_frame(64, 64);

        buffer.push(&frame, vec![0; 8]);
        buffer.push(&frame, vec![0; 8]);
        buffer.push(&frame, vec![0; 8]); // Evicts the first JPEG into the one-slot pool.
        let recycled_capacity = buffer.jpeg_pool[0].capacity();

        buffer.push(&frame, vec![0; 8]); // Consumes the recycled output allocation.
        assert_eq!(
            buffer.frames.back().unwrap().jpeg.capacity(),
            recycled_capacity
        );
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
    fn new_buffer_uses_default_replay_memory_budget() {
        let buffer = ReplayBuffer::new(30.0, 15, 1920, 1080);
        assert_eq!(buffer.memory().budget(), DEFAULT_MEMORY_BUDGET_BYTES);
    }

    /// A solid frame whose blue (and red/green) channel encodes `tag`, so a decoded JPEG
    /// reveals which frame it is even after lossy encoding.
    fn tagged_frame(tag: u8, w: u32, h: u32) -> Frame {
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[0] = tag;
            px[1] = tag;
            px[2] = tag;
            px[3] = 255;
        }
        Frame {
            width: w,
            height: h,
            bgra,
            stride: (w * 4) as usize,
        }
    }

    /// A noisy frame (so JPEG stays large enough to force budget eviction) with a solid
    /// 128x128 centre block in colour (tag, tag, tag) that survives JPEG compression.
    fn noisy_frame_with_tagged_centre(tag: u8, w: u32, h: u32) -> Frame {
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let mut seed = 0x1234_5678u32 ^ (tag as u32).wrapping_mul(2654435761);
        for (i, px) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            px[0] = (seed >> 24) as u8;
            px[1] = (seed >> 16) as u8;
            px[2] = (seed >> 8) as u8;
            px[3] = 255;
            let (x, y) = ((i as u32) % w, (i as u32) / w);
            if x >= w / 2 - 64 && x < w / 2 + 64 && y >= h / 2 - 64 && y < h / 2 + 64 {
                px[0] = tag;
                px[1] = tag;
                px[2] = tag;
            }
        }
        Frame {
            width: w,
            height: h,
            bgra,
            stride: (w * 4) as usize,
        }
    }

    #[test]
    fn window_is_clip_seconds_at_any_frame_rate() {
        // capacity = clip_seconds * fps, so 3 s at 30 fps keeps 90 frames (not 45 as a fixed
        // 15 fps window would) - the clip length is honoured whatever the chosen F8 rate.
        let mem = ReplayMemory::new(64 * 1024 * 1024);
        let mut buffer = buf_with(3.0, 30, mem);
        let frame = raw_frame(64, 64);
        for _ in 0..100 {
            buffer.push(&frame, vec![0i16; 100]);
        }
        assert_eq!(buffer.frame_count(), 90);
        assert!((buffer.current_seconds() - 3.0).abs() < 0.001);
        assert_eq!(buffer.fps(), 30);
    }

    #[test]
    fn variable_timing_uses_measured_pts_and_clips_by_time() {
        // Unlimited capture: measured PTS with irregular gaps. The window is max_seconds of
        // real time, the drain keeps the measured spacing (normalized to zero) and reports the
        // real duration instead of count/fps.
        let mem = ReplayMemory::new(64 * 1024 * 1024);
        let mut buffer = buf_with(1.0, 60, mem);
        let frame = raw_frame(64, 64);
        // Irregular gaps: 0, 100ms, 350ms, 900ms, 1.4s (the first two of 1.0s window evicted).
        for (pts_us, chunk) in [
            (0u64, 100i16),
            (100_000, 200),
            (350_000, 300),
            (900_000, 400),
            (1_400_000, 500),
        ] {
            buffer.push_with_timing(&frame, vec![chunk; 320], Some(pts_us));
        }
        assert_eq!(
            buffer.frame_count(),
            2,
            "frames more than 1s older than the newest are evicted"
        );
        let seconds = buffer.current_seconds();
        assert!(
            (seconds - 0.5).abs() < 0.01,
            "0.9s..1.4s = 0.5s, got {seconds}"
        );
        let drained = buffer.drain();
        assert!(drained.variable);
        assert_eq!(drained.frames.len(), drained.audio.len());
        let pts: Vec<u64> = drained.frames.iter().map(|f| f.pts_us).collect();
        assert_eq!(pts, vec![0, 500_000], "normalized, spacing preserved");
        assert!((drained.seconds - 0.5).abs() < 0.01);
        assert_eq!(drained.audio.front().unwrap()[0], 400, "audio stays paired");
    }

    #[test]
    fn fixed_rate_pts_are_evenly_spaced_and_drain_normalizes() {
        let mem = ReplayMemory::new(64 * 1024 * 1024);
        let mut buffer = buf_with(10.0, 30, mem);
        let frame = raw_frame(64, 64);
        for _ in 0..3 {
            buffer.push(&frame, vec![0i16; 100]);
        }
        let drained = buffer.drain();
        assert!(!drained.variable);
        let pts: Vec<u64> = drained.frames.iter().map(|f| f.pts_us).collect();
        assert_eq!(pts, vec![0, 33_333, 66_666]);
        assert_eq!(drained.seconds, 3.0 / 30.0);
    }

    #[test]
    fn eviction_keeps_each_frame_paired_with_its_own_audio_chunk() {
        // 4 MiB is the ReplayMemory floor. Push frames tagged 0..60 with a matching audio
        // chunk value; noisy frames force the budget to evict the oldest pairs.
        let mem = ReplayMemory::new(4 * 1024 * 1024);
        let mut buffer = buf_with(30.0, 15, mem.clone());
        let w = 640u32;
        let h = 480u32;
        for tag in 0..60u8 {
            // Noisy pixels make each frame large enough to force eviction; a solid block in
            // the centre carries the tag so the decoded JPEG reveals which frame it is.
            let frame = noisy_frame_with_tagged_centre(tag, w, h);
            buffer.push(&frame, vec![tag as i16; 3200]);
        }
        assert!(
            buffer.dropped_for_budget > 0,
            "the test must exercise eviction"
        );
        assert_eq!(buffer.frames.len(), buffer.audio.len());
        let mut last_tag: Option<i16> = None;
        for audio in buffer.audio.iter() {
            let chunk_tag = audio[0];
            assert!(
                audio.iter().all(|s| *s == chunk_tag),
                "an audio chunk must not be mixed with another frame's audio"
            );
            assert!(
                (0..=59).contains(&chunk_tag),
                "every audio chunk keeps its own tag"
            );
            if let Some(prev) = last_tag {
                assert_eq!(
                    chunk_tag,
                    prev + 1,
                    "eviction must remove whole pairs so the remaining frames stay consecutive"
                );
            }
            last_tag = Some(chunk_tag);
        }
        // Decode the first remaining frame: its pixel tag must match its audio chunk's tag
        // (lossy JPEG, so allow a small tolerance), proving frames and audio were evicted
        // and drained as pairs.
        let first_frame = &buffer.frames[0];
        let first_audio_tag = buffer.audio[0][0] as u8;
        let (fw, fh, bgra) =
            crate::jpeg::decode_jpeg(&first_frame.jpeg).expect("buffered JPEG must decode");
        let centre = ((fh / 2) * fw + fw / 2) as usize * 4;
        for channel in 0..3 {
            let diff = (bgra[centre + channel] as i32 - first_audio_tag as i32).abs();
            assert!(
                diff <= 6,
                "frame pixel tag {} is not paired with audio tag {first_audio_tag}",
                bgra[centre + channel]
            );
        }
        // Also check the queue order directly through a drain.
        let drained = buffer.drain();
        assert_eq!(drained.frames.len(), drained.audio.len());
        assert_eq!(mem.accounted(), drained.accounted_bytes());
    }

    #[test]
    fn two_buffers_sharing_a_budget_never_exceed_it_and_release_on_drop() {
        let mem = ReplayMemory::new(4 * 1024 * 1024);
        let frame = tagged_frame(7, 640, 480);
        let mut a = buf_with(30.0, 15, mem.clone());
        let mut b = buf_with(30.0, 15, mem.clone());
        for _ in 0..20 {
            a.push(&frame, vec![1i16; 3200]);
            b.push(&frame, vec![2i16; 3200]);
            assert!(
                mem.accounted() <= mem.budget(),
                "shared account {} exceeded budget {}",
                mem.accounted(),
                mem.budget()
            );
        }
        assert_eq!(mem.accounted(), a.buffered_bytes() + b.buffered_bytes());
        assert!(b.frame_count() > 0, "buffer b must still admit frames");
        // Dropping one buffer returns its bytes; the other keeps its own.
        let b_bytes = b.buffered_bytes();
        drop(a);
        assert_eq!(mem.accounted(), b_bytes);
        b.clear();
        assert_eq!(mem.accounted(), 0);
    }

    #[test]
    fn concurrent_push_and_drain_on_a_shared_budget_stay_consistent() {
        let mem = ReplayMemory::new(4 * 1024 * 1024);
        let mut buffer = buf_with(30.0, 15, mem.clone());
        let frame = tagged_frame(3, 640, 480);
        for _ in 0..8 {
            buffer.push(&frame, vec![3i16; 3200]);
        }
        let drain = buffer.drain();
        let drain_bytes = drain.accounted_bytes();
        assert_eq!(mem.accounted(), drain_bytes);
        // While a save job holds the drain, another thread keeps pushing into a second
        // buffer sharing the account. Neither may push the shared total over the budget.
        let mem2 = mem.clone();
        let handle = std::thread::spawn(move || {
            let mut b = ReplayBuffer::with_memory(30.0, 15, 640, 480, mem2.clone());
            let frame = tagged_frame(4, 640, 480);
            for _ in 0..40 {
                b.push(&frame, vec![4i16; 3200]);
                assert!(mem2.accounted() <= mem2.budget());
            }
            b.buffered_bytes()
        });
        for _ in 0..40 {
            buffer.push(&frame, vec![3i16; 3200]);
            assert!(mem.accounted() <= mem.budget());
        }
        let other_bytes = handle.join().unwrap();
        // The other buffer was dropped when its thread finished, so only the drain + buffer remain.
        assert_eq!(mem.accounted(), drain_bytes + buffer.buffered_bytes());
        assert_eq!(buffer.audio.len(), buffer.frames.len());
        drop(drain);
        assert_eq!(mem.accounted(), buffer.buffered_bytes());
        buffer.clear();
        assert_eq!(mem.accounted(), 0);
        let _ = other_bytes;
    }

    #[test]
    fn drain_outlives_the_live_buffer_and_dropping_the_buffer_releases_its_bytes() {
        let mem = ReplayMemory::new(64 * 1024 * 1024);
        let mut buffer = buf_with(10.0, 15, mem.clone());
        let frame = tagged_frame(9, 640, 480);
        for _ in 0..4 {
            buffer.push(&frame, vec![9i16; 3200]);
        }
        let drain = buffer.drain();
        let drained_bytes = drain.accounted_bytes();
        // Replace the live buffer while the save job still owns the drain.
        buffer.push(&frame, vec![9i16; 3200]);
        let live_bytes = buffer.buffered_bytes();
        drop(buffer);
        assert_eq!(
            mem.accounted(),
            drained_bytes,
            "the drain keeps its bytes charged after the buffer is dropped"
        );
        assert_eq!(drain.frames.len(), drain.audio.len());
        assert_eq!(drain.frames.len(), 4);
        // The drain's allocations remain valid and paired after the live buffer is gone.
        for (f, a) in drain.frames.iter().zip(drain.audio.iter()) {
            assert!(!f.jpeg.is_empty());
            assert_eq!(a.len(), 3200);
            assert!(a.iter().all(|s| *s == 9));
        }
        drop(drain);
        assert_eq!(
            mem.accounted(),
            0,
            "all charges released after the drain is dropped"
        );
        assert!(live_bytes > 0);
    }
}
