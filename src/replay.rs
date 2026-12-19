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
#[derive(Clone)]
pub struct BufferedFrame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Owned set of paired pre-roll frames (compressed) and audio chunks drained from the buffer.
pub struct ReplayDrain {
    pub frames: Vec<BufferedFrame>,
    pub audio: Vec<Vec<i16>>,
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
        let frames: Vec<BufferedFrame> = self.frames.drain(..).collect();
        let audio: Vec<Vec<i16>> = self.audio.drain(..).collect();
        let dur = frames.len() as f64 / self.fps.max(1) as f64;
        let bytes = self.buffered_bytes;
        self.buffered_bytes = 0;
        self.last_push = None;
        ReplayDrain { frames, audio, seconds: dur, fps: self.fps, bytes }
    }

    pub fn clear(&mut self) { self.frames.clear(); self.audio.clear(); self.buffered_bytes = 0; self.last_push = None; }
}
