#![allow(dead_code)]
//! Encoded-sample replay ring (v0.3.0): stores already-encoded H.264 video samples and AAC
//! audio samples instead of JPEG frames, so F8 can remux them into an MP4 almost instantly
//! (no decode/re-encode) and the buffer uses far less memory.
//!
//! Eviction is keyframe-aligned: the oldest data is only dropped down to the next IDR frame,
//! so the saved clip always starts on a decodable keyframe. The effective window is therefore
//! the configured clip length plus at most one keyframe interval (~1 s).
//!
//! Every payload byte is accounted against the shared `ReplayMemory` budget exactly like the
//! JPEG buffer: bytes are reserved before being admitted and stay charged to a save job until
//! its drain is dropped.

use crate::replay_memory::ReplayMemory;
use std::collections::VecDeque;
use std::sync::Arc;

/// One encoded video sample (H.264 access unit) with its timing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedSample {
    pub data: Vec<u8>,
    /// Presentation time in 100-ns units, relative to the first buffered sample.
    pub pts_100ns: i64,
    /// True for an IDR/keyframe, i.e. a point the stream can start decoding from.
    pub keyframe: bool,
}

impl EncodedSample {
    pub fn bytes(&self) -> usize {
        self.data.len()
    }
}

/// Encoded audio sample (AAC access unit) with its timing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedAudio {
    pub data: Vec<u8>,
    pub pts_100ns: i64,
}

impl EncodedAudio {
    pub fn bytes(&self) -> usize {
        self.data.len()
    }
}

/// Owned copy of the ring contents for one save job. The bytes stay charged to the shared
/// budget until this value is dropped, so a save never lets the live buffer over-reserve.
pub struct EncodedDrain {
    pub video: Vec<EncodedSample>,
    pub audio: Vec<EncodedAudio>,
    /// Duration covered by the drained samples (seconds).
    pub seconds: f64,
    /// Encoded video frame rate (nominal), for the container headers.
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    pub video_codec: String,
    /// SPS/PPS from the encoder, needed to remux without re-encoding.
    pub sequence_header: Vec<u8>,
    /// AAC AudioSpecificConfig (MF_MT_USER_DATA), empty for a video-only clip.
    pub audio_user_data: Vec<u8>,
    memory: Option<Arc<ReplayMemory>>,
    charged: usize,
}

impl EncodedDrain {
    /// Total payload bytes held by this drain (still charged to the shared budget).
    pub fn accounted_bytes(&self) -> usize {
        self.video.iter().map(|s| s.bytes()).sum::<usize>()
            + self.audio.iter().map(|a| a.bytes()).sum::<usize>()
    }
}

impl Drop for EncodedDrain {
    fn drop(&mut self) {
        if let Some(mem) = &self.memory {
            mem.release(self.charged);
        }
    }
}

/// Encoded-sample ring buffer: newest at the back, oldest at the front.
pub struct EncodedReplayBuffer {
    max_seconds: f64,
    fps: u32,
    width: u32,
    height: u32,
    video_codec: String,
    sequence_header: Vec<u8>,
    audio_user_data: Vec<u8>,
    video: VecDeque<EncodedSample>,
    audio: VecDeque<EncodedAudio>,
    buffered_bytes: usize,
    memory: Arc<ReplayMemory>,
    /// Newest video timestamp seen (monotonic).
    last_pts_100ns: i64,
    /// Samples dropped because a single one did not fit the budget (diagnostics).
    pub dropped_for_budget: u64,
}

impl EncodedReplayBuffer {
    pub fn new(
        seconds: f64,
        fps: u32,
        width: u32,
        height: u32,
        video_codec: &str,
        memory: Arc<ReplayMemory>,
    ) -> Self {
        Self {
            max_seconds: seconds.max(1.0),
            fps: fps.max(1),
            width: width.max(2),
            height: height.max(2),
            video_codec: video_codec.to_string(),
            sequence_header: Vec::new(),
            audio_user_data: Vec::new(),
            video: VecDeque::new(),
            audio: VecDeque::new(),
            buffered_bytes: 0,
            memory,
            last_pts_100ns: 0,
            dropped_for_budget: 0,
        }
    }

    pub fn fps(&self) -> u32 {
        self.fps
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn video_codec(&self) -> &str {
        &self.video_codec
    }
    pub fn buffered_bytes(&self) -> usize {
        self.buffered_bytes
    }
    pub fn video_count(&self) -> usize {
        self.video.len()
    }
    pub fn audio_count(&self) -> usize {
        self.audio.len()
    }

    /// Seconds of footage currently held (newest minus oldest timestamp).
    pub fn current_seconds(&self) -> f64 {
        match (self.video.front(), self.video.back()) {
            (Some(f), Some(b)) => (b.pts_100ns.saturating_sub(f.pts_100ns)) as f64 / 10_000_000.0,
            _ => 0.0,
        }
    }

    /// True once at least one keyframe is buffered (a clip can be saved from it).
    pub fn has_keyframe(&self) -> bool {
        self.video.iter().any(|s| s.keyframe)
    }

    /// Number of keyframes currently retained in the ring, for capture diagnostics.
    pub fn keyframe_count(&self) -> usize {
        self.video.iter().filter(|sample| sample.keyframe).count()
    }

    /// Index of the second keyframe (the start of the next group), if there are two or more.
    fn second_keyframe(&self) -> Option<usize> {
        self.video
            .iter()
            .enumerate()
            .filter(|(_, s)| s.keyframe)
            .nth(1)
            .map(|(i, _)| i)
    }

    /// Remove `video[..cut]` and any audio older than the new oldest video, releasing bytes.
    fn release_prefix(&mut self, cut: usize) {
        if cut == 0 {
            return;
        }
        let mut freed = 0usize;
        for _ in 0..cut {
            if let Some(s) = self.video.pop_front() {
                freed += s.bytes();
            }
        }
        let new_front_pts = self.video.front().map(|s| s.pts_100ns).unwrap_or(i64::MAX);
        while let Some(a) = self.audio.front() {
            if a.pts_100ns < new_front_pts {
                freed += a.bytes();
                self.audio.pop_front();
            } else {
                break;
            }
        }
        self.buffered_bytes = self.buffered_bytes.saturating_sub(freed);
        self.memory.release(freed);
        self.memory.note_evicted(freed);
    }

    /// Release the oldest keyframe-aligned group (oldest IDR up to the next IDR). With only one
    /// keyframe the whole buffer is released (the window is being dropped anyway). Returns false
    /// when there is nothing left to release.
    fn evict_oldest_group(&mut self) -> bool {
        if self.video.is_empty() {
            return false;
        }
        let cut = self.second_keyframe().unwrap_or(self.video.len());
        self.release_prefix(cut);
        true
    }

    /// Admit one encoded video sample. Returns false if it did not fit the budget.
    pub fn push_video(&mut self, sample: EncodedSample) -> bool {
        let need = sample.bytes();
        while !self.memory.try_reserve(need) {
            if !self.evict_oldest_group() {
                self.dropped_for_budget += 1;
                return false;
            }
        }
        self.last_pts_100ns = sample.pts_100ns;
        self.video.push_back(sample);
        self.buffered_bytes += need;
        self.trim_window();
        true
    }

    /// Admit one encoded audio sample. Returns false if it did not fit the budget.
    pub fn push_audio(&mut self, sample: EncodedAudio) -> bool {
        let need = sample.bytes();
        while !self.memory.try_reserve(need) {
            if !self.evict_oldest_group() {
                self.dropped_for_budget += 1;
                return false;
            }
        }
        self.audio.push_back(sample);
        self.buffered_bytes += need;
        true
    }

    /// Drop whole keyframe groups that lie entirely before the configured window.
    fn trim_window(&mut self) {
        let max_pts = (self.max_seconds * 10_000_000.0) as i64;
        // Only evict while the oldest group is fully outside the window: the newest keyframe
        // is kept so the buffer always has a decodable start.
        loop {
            let oldest = match self.video.front() {
                Some(s) => s.pts_100ns,
                None => return,
            };
            if self.last_pts_100ns.saturating_sub(oldest) <= max_pts {
                return;
            }
            // Find the next keyframe; if it is also outside the window we can drop the group.
            let next_kf = self
                .second_keyframe()
                .and_then(|i| self.video.get(i).map(|s| (i, s.pts_100ns)));
            match next_kf {
                Some((i, pts)) if self.last_pts_100ns.saturating_sub(pts) > max_pts => {
                    self.release_prefix(i);
                }
                _ => return,
            }
        }
    }

    /// Copy the complete ring for tests and diagnostics.
    pub fn drain(&mut self) -> EncodedDrain {
        self.drain_from(0)
    }

    /// Snapshot only the configured replay window. The first sample is moved back to the
    /// nearest preceding IDR so the H.264 bitstream remains independently decodable.
    /// This is a bounded copy: older keyframe groups retained for eviction slack are not
    /// included in the saved MP4.
    pub fn drain_clip(&mut self) -> EncodedDrain {
        let newest = match self.video.back() {
            Some(sample) => sample.pts_100ns,
            None => return self.drain_from(0),
        };
        let cutoff = newest.saturating_sub((self.max_seconds * 10_000_000.0) as i64);
        let mut start = 0usize;
        for (index, sample) in self.video.iter().enumerate() {
            if sample.keyframe && sample.pts_100ns <= cutoff {
                start = index;
            }
        }
        // If the window has not filled yet, start at the oldest retained IDR.
        if !self
            .video
            .iter()
            .take(start + 1)
            .any(|sample| sample.keyframe)
        {
            start = self
                .video
                .iter()
                .position(|sample| sample.keyframe)
                .unwrap_or(0);
        }
        self.drain_from(start)
    }

    fn drain_from(&mut self, video_start: usize) -> EncodedDrain {
        let first_video_pts = self
            .video
            .get(video_start)
            .map(|sample| sample.pts_100ns)
            .unwrap_or(0);
        // Keep one AAC packet before the first video frame to avoid cutting the audio
        // decoder's leading overlap; discard audio belonging to older replay footage.
        let audio_start = self
            .audio
            .iter()
            .position(|sample| sample.pts_100ns >= first_video_pts)
            .map(|index| index.saturating_sub(1))
            .unwrap_or_else(|| self.audio.len().saturating_sub(1));
        let video_slice = self.video.iter().skip(video_start);
        let audio_slice = self.audio.iter().skip(audio_start);
        let base = match (self.video.get(video_start), self.audio.get(audio_start)) {
            (Some(video), Some(audio)) => video.pts_100ns.min(audio.pts_100ns),
            (Some(video), None) => video.pts_100ns,
            (None, Some(audio)) => audio.pts_100ns,
            (None, None) => 0,
        };
        let video_count = self.video.len().saturating_sub(video_start);
        let audio_count = self.audio.len().saturating_sub(audio_start);
        let charged = video_slice.clone().map(EncodedSample::bytes).sum::<usize>()
            + audio_slice.clone().map(EncodedAudio::bytes).sum::<usize>();
        let empty_drain = || EncodedDrain {
            video: Vec::new(),
            audio: Vec::new(),
            seconds: 0.0,
            fps: self.fps,
            width: self.width,
            height: self.height,
            video_codec: self.video_codec.clone(),
            sequence_header: self.sequence_header.clone(),
            audio_user_data: self.audio_user_data.clone(),
            memory: Some(self.memory.clone()),
            charged: 0,
        };
        if !self.memory.try_reserve(charged) {
            return empty_drain();
        }
        let mut video = Vec::new();
        if video.try_reserve(video_count).is_err() {
            self.memory.release(charged);
            return empty_drain();
        }
        for sample in self.video.iter().skip(video_start) {
            let mut data = Vec::new();
            if data.try_reserve(sample.data.len()).is_err() {
                self.memory.release(charged);
                return empty_drain();
            }
            data.extend_from_slice(&sample.data);
            video.push(EncodedSample {
                data,
                pts_100ns: sample.pts_100ns.saturating_sub(base),
                keyframe: sample.keyframe,
            });
        }
        let mut audio = Vec::new();
        if audio.try_reserve(audio_count).is_err() {
            self.memory.release(charged);
            return empty_drain();
        }
        for sample in self.audio.iter().skip(audio_start) {
            let mut data = Vec::new();
            if data.try_reserve(sample.data.len()).is_err() {
                self.memory.release(charged);
                return empty_drain();
            }
            data.extend_from_slice(&sample.data);
            audio.push(EncodedAudio {
                data,
                pts_100ns: sample.pts_100ns.saturating_sub(base),
            });
        }
        let seconds = video
            .last()
            .map(|sample| sample.pts_100ns as f64 / 10_000_000.0)
            .unwrap_or(0.0);
        EncodedDrain {
            video,
            audio,
            seconds,
            fps: self.fps,
            width: self.width,
            height: self.height,
            video_codec: self.video_codec.clone(),
            sequence_header: self.sequence_header.clone(),
            audio_user_data: self.audio_user_data.clone(),
            memory: Some(self.memory.clone()),
            charged,
        }
    }

    /// Record the encoder's SPS/PPS and AAC config so a later drain can be remuxed.
    pub fn set_codec_config(&mut self, sequence_header: &[u8], audio_user_data: &[u8]) {
        self.sequence_header = sequence_header.to_vec();
        self.audio_user_data = audio_user_data.to_vec();
    }

    /// Drop everything and return the bytes to the shared budget.
    pub fn clear(&mut self) {
        self.video.clear();
        self.audio.clear();
        if self.buffered_bytes > 0 {
            self.memory.release(self.buffered_bytes);
        }
        self.buffered_bytes = 0;
        self.last_pts_100ns = 0;
    }
}

impl Drop for EncodedReplayBuffer {
    fn drop(&mut self) {
        if self.buffered_bytes > 0 {
            self.memory.release(self.buffered_bytes);
            self.buffered_bytes = 0;
        }
    }
}

#[cfg(test)]
pub(crate) fn test_encoded_drain() -> EncodedDrain {
    EncodedDrain {
        video: vec![
            EncodedSample {
                data: vec![0, 0, 0, 1, 0x65, 1, 2],
                pts_100ns: 0,
                keyframe: true,
            },
            EncodedSample {
                data: vec![0, 0, 0, 1, 0x41, 3, 4],
                pts_100ns: 333_333,
                keyframe: false,
            },
        ],
        audio: Vec::new(),
        seconds: 0.066,
        fps: 30,
        width: 640,
        height: 480,
        video_codec: "H264".into(),
        sequence_header: vec![
            1, 0x42, 0, 0x1e, 0xff, 0xe1, 0, 4, 0x67, 0x42, 0, 0x1e, 1, 0, 2, 0x68, 0xce,
        ],
        audio_user_data: Vec::new(),
        memory: None,
        charged: 0,
    }
}

#[cfg(test)]
pub(crate) fn test_encoded_drain_with_audio() -> EncodedDrain {
    let mut drain = test_encoded_drain();
    drain.audio = vec![EncodedAudio {
        data: vec![0x21, 0x10],
        pts_100ns: 0,
    }];
    drain.audio_user_data = vec![0; 12]
        .into_iter()
        .chain([0x11, 0x90])
        .collect();
    drain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Arc<ReplayMemory> {
        ReplayMemory::new(4 * 1024 * 1024)
    }

    fn sample(pts: i64, key: bool, len: usize) -> EncodedSample {
        EncodedSample {
            data: vec![0u8; len],
            pts_100ns: pts,
            keyframe: key,
        }
    }

    fn audio(pts: i64, len: usize) -> EncodedAudio {
        EncodedAudio {
            data: vec![0u8; len],
            pts_100ns: pts,
        }
    }

    const SEC: i64 = 10_000_000;

    #[test]
    fn eviction_drops_whole_keyframe_groups_only() {
        let m = mem();
        let mut b = EncodedReplayBuffer::new(10.0, 30, 1920, 1080, "H.264", m.clone());
        // Two keyframe groups (IDR at 0 and at 1s), then more frames.
        b.push_video(sample(0, true, 100));
        b.push_video(sample(10, false, 100));
        b.push_video(sample(SEC, true, 100));
        b.push_video(sample(SEC + 10, false, 100));
        assert_eq!(b.video_count(), 4);
        let before = m.accounted();
        assert!(b.evict_oldest_group());
        // The first group (2 samples before the second IDR) is gone; the rest starts at an IDR.
        assert_eq!(b.video_count(), 2);
        assert!(b.video.front().unwrap().keyframe);
        assert_eq!(b.video.front().unwrap().pts_100ns, SEC);
        assert!(m.accounted() < before);
    }

    #[test]
    fn window_len_plus_one_keyframe_is_kept() {
        let mut b = EncodedReplayBuffer::new(2.0, 30, 640, 480, "H.264", mem());
        // One IDR per second for 5 seconds.
        for i in 0..5 {
            b.push_video(sample(i * SEC, true, 50));
            b.push_video(sample(i * SEC + SEC / 2, false, 50));
        }
        // Window is 2s: oldest kept IDR must be within 2s of the newest (plus one group).
        let span = b.current_seconds();
        assert!(span <= 2.5 + 0.01, "span {span} exceeded window+keyframe");
        assert!(b.has_keyframe());
    }

    #[test]
    fn drain_rebases_video_and_audio_to_zero() {
        let mut b = EncodedReplayBuffer::new(5.0, 30, 640, 480, "H.264", mem());
        b.push_video(sample(1000, true, 10));
        b.push_video(sample(2000, false, 10));
        b.push_audio(audio(1500, 5));
        b.push_audio(audio(2500, 5));
        let d = b.drain();
        assert_eq!(d.video[0].pts_100ns, 0);
        assert_eq!(d.video[1].pts_100ns, 1000);
        assert_eq!(d.audio[0].pts_100ns, 500);
        assert_eq!(d.audio[1].pts_100ns, 1500);
        assert!(d.video[0].keyframe);
        assert_eq!(
            d.accounted_bytes(),
            d.video.iter().map(|s| s.data.len()).sum::<usize>()
                + d.audio.iter().map(|a| a.data.len()).sum::<usize>()
        );
    }

    #[test]
    fn clip_drain_starts_at_keyframe_nearest_configured_window() {
        let mut b = EncodedReplayBuffer::new(2.0, 30, 640, 480, "H.264", mem());
        for second in 0..4 {
            b.push_video(sample(second * SEC, true, 10));
            b.push_video(sample(second * SEC + SEC / 2, false, 10));
            b.push_audio(audio(second * SEC, 5));
        }
        let d = b.drain_clip();
        assert_eq!(d.video.first().unwrap().pts_100ns, 0);
        assert!(d.video.first().unwrap().keyframe);
        // Newest frame is at 3.5s; the 2s window starts at 1.5s, so decode
        // from the preceding IDR at 1s rather than copying the older 0s group.
        assert_eq!(d.video[0].pts_100ns, 0);
        assert!(d.seconds >= 2.4 && d.seconds <= 2.6);
        assert!(d.video.iter().any(|s| s.pts_100ns == SEC && s.keyframe));
        assert!(d.video.iter().all(|s| s.pts_100ns >= 0));
    }

    #[test]
    fn clip_drain_excludes_old_audio_and_keeps_one_leading_packet() {
        let mut b = EncodedReplayBuffer::new(2.0, 30, 640, 480, "H.264", mem());
        for second in 0..4 {
            b.push_video(sample(second * SEC, true, 10));
            b.push_video(sample(second * SEC + SEC / 2, false, 10));
            b.push_audio(audio(second * SEC - 100, 5));
            b.push_audio(audio(second * SEC + SEC / 2, 5));
        }
        let d = b.drain_clip();
        assert!(!d.audio.is_empty());
        assert!(d.audio.len() <= 6, "old replay audio should not be copied");
    }

    #[test]
    fn drain_keeps_audio_that_starts_before_first_video_frame() {
        let mut b = EncodedReplayBuffer::new(5.0, 30, 640, 480, "H.264", mem());
        b.push_audio(audio(0, 5));
        b.push_video(sample(50_000, true, 10));
        b.push_audio(audio(100_000, 5));
        let d = b.drain();
        assert_eq!(d.audio.len(), 2, "leading AAC packet must not be discarded");
        assert_eq!(d.audio[0].pts_100ns, 0);
        assert_eq!(d.video[0].pts_100ns, 50_000);
    }

    #[test]
    fn drain_budget_failure_keeps_live_ring_and_does_not_allocate_copy() {
        let memory = ReplayMemory::new(150);
        let budget = memory.budget();
        let mut buffer = EncodedReplayBuffer::new(5.0, 30, 640, 480, "H.264", memory.clone());
        // ReplayMemory enforces a 4 MiB minimum budget; leave only 50 bytes free
        // so reserving the save-job copy must fail without mutating the live ring.
        assert!(buffer.push_video(sample(0, true, budget - 50)));
        assert_eq!(memory.accounted(), budget - 50);

        let drain = buffer.drain();
        assert!(drain.video.is_empty());
        assert_eq!(
            buffer.video_count(),
            1,
            "failed drain must retain the live ring"
        );
        assert_eq!(
            memory.accounted(),
            budget - 50,
            "failed drain must release its reservation"
        );
    }

    #[test]
    fn drain_bytes_stay_charged_until_dropped() {
        let m = mem();
        let mut b = EncodedReplayBuffer::new(5.0, 30, 640, 480, "H.264", m.clone());
        b.push_video(sample(0, true, 100));
        let live = m.accounted();
        let d = b.drain();
        assert_eq!(m.accounted(), live + d.accounted_bytes());
        drop(d);
        assert_eq!(m.accounted(), live);
    }

    #[test]
    fn budget_evicts_old_groups_and_never_exceeds_the_cap() {
        let m = ReplayMemory::new(4 * 1024 * 1024);
        let mut b = EncodedReplayBuffer::new(30.0, 30, 640, 480, "H.264", m.clone());
        // Push groups of 1 MB each; the 4 MiB budget can hold at most 4 groups.
        for i in 0..10 {
            b.push_video(sample(i * SEC, true, 1024 * 1024));
            b.push_video(sample(i * SEC + 10, false, 1024 * 1024));
        }
        assert!(m.accounted() <= m.budget());
        assert!(b.buffered_bytes() <= m.budget());
        assert!(b.video_count() < 20, "old groups should have been evicted");
    }

    #[test]
    fn oversized_single_sample_is_dropped_not_reserved() {
        let m = ReplayMemory::new(4 * 1024 * 1024);
        let mut b = EncodedReplayBuffer::new(5.0, 30, 640, 480, "H.264", m.clone());
        b.push_video(sample(0, true, 1000));
        // A single sample larger than the whole budget is never admitted: the buffer is
        // evicted to try to make room, then the sample is dropped.
        assert!(!b.push_video(sample(SEC, true, 8 * 1024 * 1024)));
        assert_eq!(b.dropped_for_budget, 1);
        assert_eq!(m.accounted(), 0);
        assert!(m.accounted() <= m.budget());
    }

    #[test]
    fn clear_returns_bytes_to_the_account() {
        let m = mem();
        let mut b = EncodedReplayBuffer::new(5.0, 30, 640, 480, "H.264", m.clone());
        b.push_video(sample(0, true, 500));
        b.push_audio(audio(0, 250));
        assert_eq!(m.accounted(), 750);
        b.clear();
        assert_eq!(m.accounted(), 0);
        assert_eq!(b.video_count(), 0);
        assert_eq!(b.audio_count(), 0);
    }
}
