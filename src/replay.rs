//! Rolling pre-roll replay buffer: keeps the most recent N seconds of frames and audio so an F8
//! clip saves what just happened instead of the next N seconds.
//!
//! Memory efficiency: raw BGRA frames at 1080p are ~8 MB each (gigabytes for a 30 s buffer), so
//! each captured frame is JPEG-compressed with WIC when pushed into the buffer and decoded back to
//! BGRA only when a clip is saved. Audio is stored as 16-bit PCM instead of f32. A hard byte budget
//! evicts the oldest frames if a long clip length would otherwise grow memory too far.
use crate::capture::Frame;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Default memory budget for the buffered (compressed) frames.
pub const DEFAULT_MEMORY_BUDGET_BYTES: usize = 192 * 1024 * 1024;

/// One buffered frame: JPEG bytes (compressed) plus its dimensions.
pub struct BufferedFrame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Owned set of paired pre-roll frames (compressed) and audio chunks drained from the buffer.
pub struct ReplayDrain {
    pub frames: VecDeque<BufferedFrame>,
    pub audio: VecDeque<Vec<i16>>,
    pub seconds: f64,
    pub fps: u32,
    pub bytes: usize,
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
    /// Total bytes of JPEG frame data currently held.
    buffered_bytes: usize,
    /// Hard cap on buffered frame bytes; oldest frames are evicted above this.
    memory_budget: usize,
    /// Count of frames dropped due to the memory budget (diagnostics).
    pub dropped_for_budget: u64,
}

impl ReplayBuffer {
    pub fn new(seconds: f64, fps: u32, width: u32, height: u32) -> Self {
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
            memory_budget: DEFAULT_MEMORY_BUDGET_BYTES,
            dropped_for_budget: 0,
        }
    }

    pub fn with_budget(mut self, bytes: usize) -> Self { self.memory_budget = bytes.max(4 * 1024 * 1024); self }

    fn capacity(&self) -> usize { ((self.max_seconds * self.fps as f64).ceil() as usize).max(2) }

    pub fn is_due(&self) -> bool {
        match self.last_push { None => true, Some(t) => t.elapsed() >= self.frame_duration.saturating_sub(Duration::from_millis(1)) }
    }

    /// Push a captured frame (encoded to JPEG) and the paired audio chunk (i16 PCM).
    /// Evicts the oldest frames to stay within `max_seconds` and the memory budget.
    pub fn push(&mut self, frame: &Frame, audio_chunk: Vec<i16>) {
        let w = frame.width & !1;
        let h = frame.height & !1;
        let jpeg = match crate::jpeg::encode_jpeg(w, h, &frame.bgra, frame.stride) {
            Ok(j) => j,
            Err(_) => return,
        };
        self.buffered_bytes += jpeg.len();
        self.frames.push_back(BufferedFrame { jpeg, width: w, height: h });
        self.audio.push_back(audio_chunk);
        let cap = self.capacity();
        while self.frames.len() > cap {
            if let Some(f) = self.frames.pop_front() { self.buffered_bytes = self.buffered_bytes.saturating_sub(f.jpeg.len()); }
            self.audio.pop_front();
        }
        while self.buffered_bytes > self.memory_budget && self.frames.len() > 2 {
            if let Some(f) = self.frames.pop_front() { self.buffered_bytes = self.buffered_bytes.saturating_sub(f.jpeg.len()); }
            self.audio.pop_front();
            self.dropped_for_budget += 1;
        }
        let _ = (self.width, self.height);
        self.last_push = Some(Instant::now());
    }

    pub fn current_seconds(&self) -> f64 { self.frames.len() as f64 / self.fps as f64 }
    pub fn frame_count(&self) -> usize { self.frames.len() }
    pub fn seconds_capacity(&self) -> f64 { self.max_seconds }
    pub fn fps(&self) -> u32 { self.fps }
    pub fn buffered_bytes(&self) -> usize { self.buffered_bytes }

    /// Drain the whole buffer for encoding. The audio chunks and frames are paired 1:1.
    pub fn drain(&mut self) -> ReplayDrain {
        // Move the queues into the drain instead of collecting them into new Vecs. The old
        // implementation allocated a second set of queue storage and left the original
        // VecDeque capacities resident in the live buffer while the save thread encoded.
        // `take` transfers ownership of those allocations to the drain with no element copies.
        let frames = std::mem::take(&mut self.frames);
        let audio = std::mem::take(&mut self.audio);
        let dur = frames.len() as f64 / self.fps.max(1) as f64;
        let bytes = self.buffered_bytes;
        self.buffered_bytes = 0;
        self.last_push = None;
        ReplayDrain { frames, audio, seconds: dur, fps: self.fps, bytes }
    }

    pub fn clear(&mut self) { self.frames.clear(); self.audio.clear(); self.buffered_bytes = 0; self.last_push = None; }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_moves_queue_allocations_out_of_live_buffer() {
        let mut buffer = ReplayBuffer::new(10.0, 15, 1920, 1080);
        buffer.frames = VecDeque::with_capacity(64);
        buffer.audio = VecDeque::with_capacity(64);
        buffer.frames.push_back(BufferedFrame {
            jpeg: vec![1, 2, 3, 4],
            width: 1920,
            height: 1080,
        });
        buffer.audio.push_back(vec![10, 20, 30, 40]);
        buffer.buffered_bytes = 4;

        let frame_capacity = buffer.frames.capacity();
        let audio_capacity = buffer.audio.capacity();
        let drained = buffer.drain();

        assert_eq!(drained.frames.len(), 1);
        assert_eq!(drained.audio.len(), 1);
        assert_eq!(drained.frames[0].jpeg, [1, 2, 3, 4]);
        assert_eq!(drained.audio[0], [10, 20, 30, 40]);
        assert_eq!(drained.bytes, 4);
        assert_eq!(buffer.buffered_bytes(), 0);
        assert_eq!(buffer.frame_count(), 0);
        assert_eq!(buffer.frames.capacity(), 0);
        assert_eq!(buffer.audio.capacity(), 0);
        assert_eq!(frame_capacity, drained.frames.capacity());
        assert_eq!(audio_capacity, drained.audio.capacity());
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
}
