//! In-app clip player: Media Foundation Source Reader decodes the MP4's video stream to RGB32
//! (BGRA) frames on demand and decodes the AAC audio stream to PCM16 so the UI can play sound
//! through WinMM waveOut. No external player is needed.
use anyhow::{anyhow, Context, Result};
use std::path::Path;
use std::time::Instant;
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::{
    waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutWrite, HWAVEOUT,
    MIDI_WAVE_OPEN_TYPE, WAVEFORMATEX, WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER, WHDR_DONE,
};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFAttributes, IMFMediaBuffer, IMFMediaType, IMFSample, IMFSourceReader,
    MFAudioFormat_PCM, MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromURL,
    MFMediaType_Audio, MFMediaType_Video, MFStartup, MFVideoFormat_RGB32,
    MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_PD_DURATION, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_VERSION,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0_0};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(period: u32) -> u32;
    fn timeEndPeriod(period: u32) -> u32;
}

/// Requests 1 ms Windows timer resolution only while audible playback is active.
/// Without this, default ~15.6 ms timer granularity throttles both the decode
/// worker's short waits and the UI's 16 ms WM_TIMER presentation cadence.
struct PlaybackTimerResolution;

impl PlaybackTimerResolution {
    fn begin() -> Option<Self> {
        unsafe { (timeBeginPeriod(1) == 0).then_some(Self) }
    }
}

impl Drop for PlaybackTimerResolution {
    fn drop(&mut self) {
        unsafe {
            let _ = timeEndPeriod(1);
        }
    }
}

static MF_INIT: std::sync::Once = std::sync::Once::new();

/// Tracks whether this call actually incremented the current thread's COM
/// initialization count. RPC_E_CHANGED_MODE means the thread already has a
/// valid apartment of a different type; that is usable, but must not be
/// balanced with CoUninitialize from this call.
struct ComApartment {
    must_uninitialize: bool,
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.must_uninitialize {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

fn init_player() -> Result<ComApartment> {
    let must_uninitialize = unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        if hr.is_ok() {
            // S_OK or S_FALSE: this call owns one COM init count.
            true
        } else if hr.0 == 0x8001_0106u32 as i32 {
            // RPC_E_CHANGED_MODE: COM was already initialized on this
            // thread (usually STA). Keep using that apartment without
            // calling CoUninitialize for an initialization we did not own.
            false
        } else {
            return Err(windows::core::Error::from(hr))
                .context("Initialize COM apartment for Media Foundation");
        }
    };

    MF_INIT.call_once(|| unsafe {
        let _ = MFStartup(MF_VERSION, 0);
    });
    Ok(ComApartment { must_uninitialize })
}

const VIDEO_STREAM: u32 = -4i32 as u32; // MF_SOURCE_READER_FIRST_VIDEO_STREAM
const AUDIO_STREAM: u32 = -3i32 as u32; // MF_SOURCE_READER_FIRST_AUDIO_STREAM
const MEDIASOURCE_ATTR: u32 = -1i32 as u32; // MF_SOURCE_READER_MEDIASOURCE

/// Video frame decoded for display (BGRA, tightly packed top-down).
#[derive(Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

struct WaveOut {
    handle: HWAVEOUT,
}

/// Owns both the PCM allocation and its stable waveOut header until playback completes.
struct QueuedWaveBuffer {
    _data: Vec<u8>,
    header: Box<WAVEHDR>,
}

unsafe impl Send for WaveOut {}

impl WaveOut {
    fn open(rate: u32, channels: u16) -> Result<Self> {
        unsafe {
            let mut fmt: WAVEFORMATEX = std::mem::zeroed();
            fmt.wFormatTag = WAVE_FORMAT_PCM as u16;
            fmt.nChannels = channels.max(1);
            fmt.nSamplesPerSec = rate.max(8000);
            fmt.wBitsPerSample = 16;
            fmt.nBlockAlign = fmt.nChannels * 2;
            fmt.nAvgBytesPerSec = fmt.nSamplesPerSec * fmt.nBlockAlign as u32;
            fmt.cbSize = 0;
            let mut handle = HWAVEOUT::default();
            let r = waveOutOpen(
                Some(&mut handle),
                WAVE_MAPPER,
                &fmt,
                None,
                None,
                MIDI_WAVE_OPEN_TYPE(0),
            );
            if r != 0 {
                return Err(anyhow!("waveOutOpen failed ({r})"));
            }
            Ok(Self { handle })
        }
    }
    fn reset(&self) {
        unsafe {
            let _ = waveOutReset(self.handle);
        }
    }
    /// Submit a PCM block immediately. The returned storage must remain alive until
    /// WHDR_DONE is set and the header has been unprepared.
    fn queue(&self, bytes: Vec<u8>) -> Option<QueuedWaveBuffer> {
        if bytes.is_empty() {
            return None;
        }
        unsafe {
            let mut data = bytes;
            let mut header = Box::new(WAVEHDR {
                lpData: windows::core::PSTR(data.as_mut_ptr()),
                dwBufferLength: data.len() as u32,
                ..Default::default()
            });
            if waveOutPrepareHeader(
                self.handle,
                &mut *header,
                std::mem::size_of::<WAVEHDR>() as u32,
            ) != 0
            {
                return None;
            }
            if waveOutWrite(
                self.handle,
                &mut *header,
                std::mem::size_of::<WAVEHDR>() as u32,
            ) != 0
            {
                let _ = windows::Win32::Media::Audio::waveOutUnprepareHeader(
                    self.handle,
                    &mut *header,
                    std::mem::size_of::<WAVEHDR>() as u32,
                );
                return None;
            }
            Some(QueuedWaveBuffer {
                _data: data,
                header,
            })
        }
    }

    fn finished(&self, buffer: &QueuedWaveBuffer) -> bool {
        buffer.header.dwFlags & WHDR_DONE != 0
    }

    fn unprepare(&self, mut buffer: QueuedWaveBuffer) {
        unsafe {
            let _ = windows::Win32::Media::Audio::waveOutUnprepareHeader(
                self.handle,
                &mut *buffer.header,
                std::mem::size_of::<WAVEHDR>() as u32,
            );
        }
        // Keep the PCM allocation alive through waveOutUnprepareHeader.
        drop(buffer);
    }
}

impl Drop for WaveOut {
    fn drop(&mut self) {
        unsafe {
            let _ = waveOutReset(self.handle);
            let _ = waveOutClose(self.handle);
        }
    }
}

/// Dedicated audio playback thread: receives PCM16 blocks and plays them through WinMM waveOut
/// so the UI thread never blocks on device writes.
struct AudioThread {
    tx: std::sync::mpsc::SyncSender<AudioCmd>,
    handle: Option<std::thread::JoinHandle<()>>,
    outstanding: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    outstanding_bytes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    backpressure: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

enum AudioCmd {
    Play(Vec<u8>),
    Stop,
    Shutdown,
}

impl AudioThread {
    fn spawn(rate: u32, channels: u16) -> Option<Self> {
        // Bound queued PCM so decode cannot run ahead of real-time playback and build latency.
        let (tx, rx) = std::sync::mpsc::sync_channel::<AudioCmd>(8);
        let outstanding = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker_outstanding = outstanding.clone();
        let outstanding_bytes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker_bytes = outstanding_bytes.clone();
        let backpressure = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<bool>(1);
        let handle = std::thread::Builder::new()
            .name("clipvault-audio-play".into())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || {
                // Open the output device before reporting ready, not on the first PCM block.
                let opened = WaveOut::open(rate, channels).ok();
                let _ = ready_tx.send(opened.is_some());
                let Some(wo) = opened else {
                    return;
                };
                let mut queued: std::collections::VecDeque<QueuedWaveBuffer> =
                    std::collections::VecDeque::new();
                loop {
                    // Retire completed headers, then immediately submit waiting PCM. Keeping
                    // several waveOut buffers queued avoids a gap at every ~100 ms boundary.
                    {
                        while queued.front().is_some_and(|b| wo.finished(b)) {
                            if let Some(done) = queued.pop_front() {
                                let completed_bytes = done.header.dwBufferLength as usize;
                                wo.unprepare(done);
                                worker_outstanding
                                    .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                                worker_bytes.fetch_sub(
                                    completed_bytes,
                                    std::sync::atomic::Ordering::AcqRel,
                                );
                            }
                        }
                    }
                    match rx.recv_timeout(std::time::Duration::from_millis(2)) {
                        Ok(AudioCmd::Play(bytes)) => {
                            if bytes.is_empty() {
                                continue;
                            }
                            let byte_count = bytes.len();
                            if let Some(buffer) = wo.queue(bytes) {
                                queued.push_back(buffer);
                            } else {
                                worker_outstanding
                                    .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                                worker_bytes
                                    .fetch_sub(byte_count, std::sync::atomic::Ordering::AcqRel);
                            }
                        }
                        Ok(AudioCmd::Stop) => {
                            wo.reset();
                            while let Some(buffer) = queued.pop_front() {
                                wo.unprepare(buffer);
                            }
                            worker_outstanding.store(0, std::sync::atomic::Ordering::Release);
                            worker_bytes.store(0, std::sync::atomic::Ordering::Release);
                        }
                        Ok(AudioCmd::Shutdown)
                        | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            wo.reset();
                            while let Some(buffer) = queued.pop_front() {
                                wo.unprepare(buffer);
                            }
                            drop(wo);
                            worker_outstanding.store(0, std::sync::atomic::Ordering::Release);
                            worker_bytes.store(0, std::sync::atomic::Ordering::Release);
                            break;
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            })
            .ok()?;
        if !ready_rx.recv().unwrap_or(false) {
            let _ = handle.join();
            return None;
        }
        Some(Self {
            tx,
            handle: Some(handle),
            outstanding,
            outstanding_bytes,
            backpressure,
        })
    }
    /// Queue audio without blocking the video decoder when the device is behind.
    fn try_play(&self, bytes: Vec<u8>) -> Result<(), Vec<u8>> {
        use std::sync::atomic::Ordering;
        // Four ~20 ms blocks cap application-side audio buffering near 80 ms
        // while leaving enough runway for brief video decode/conversion stalls.
        let mut count = self.outstanding.load(Ordering::Acquire);
        loop {
            if count >= 4 {
                self.backpressure.fetch_add(1, Ordering::Relaxed);
                return Err(bytes);
            }
            match self.outstanding.compare_exchange_weak(
                count,
                count + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => count = actual,
            }
        }
        self.outstanding_bytes
            .fetch_add(bytes.len(), Ordering::AcqRel);
        match self.tx.try_send(AudioCmd::Play(bytes)) {
            Ok(()) => Ok(()),
            Err(std::sync::mpsc::TrySendError::Full(AudioCmd::Play(bytes))) => {
                self.outstanding.fetch_sub(1, Ordering::AcqRel);
                self.outstanding_bytes
                    .fetch_sub(bytes.len(), Ordering::AcqRel);
                self.backpressure.fetch_add(1, Ordering::Relaxed);
                Err(bytes)
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                self.outstanding.fetch_sub(1, Ordering::AcqRel);
                self.outstanding_bytes.store(0, Ordering::Release);
                Ok(())
            }
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                self.outstanding.fetch_sub(1, Ordering::AcqRel);
                Ok(())
            }
        }
    }
    fn stop(&self) {
        let _ = self.tx.send(AudioCmd::Stop);
    }
}

impl Drop for AudioThread {
    fn drop(&mut self) {
        let _ = self.tx.send(AudioCmd::Shutdown);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub struct PlayerCore {
    /// Keeps this thread's COM apartment initialised while SourceReaders are alive.
    _com: ComApartment,
    /// Primary source reader: video stream only (RGB32/NV12).
    video: IMFSourceReader,
    /// Secondary source reader for audio (PCM16) so both streams can be read independently.
    audio: Option<IMFSourceReader>,
    audio_rate: u32,
    audio_channels: u16,
    pub nominal_fps: f64,
    pub duration: f64,
    pub current_time: f64,
    pub width: u32,
    pub height: u32,
    pub playing: bool,
    pub ended: bool,
    pub frame: Option<std::sync::Arc<VideoFrame>>,
    frame_generation: usize,
    pub muted: bool,
    pub has_audio: bool,
    pub audio_error: Option<String>,
    /// Last playback/seek error (e.g. a decode failure after seeking); surfaced in the UI.
    pub last_error: Option<String>,
    clock_started: Option<Instant>,
    clock_offset: f64,
    /// A future-timestamped sample retained until the playback clock reaches it.
    /// SourceReader samples must never be discarded merely because they arrived ahead of the clock.
    pending_video_sample: Option<(IMFSample, i64)>,
    /// Short PCM16 playback queue (decoded ahead of the clock by a small margin).
    pcm: Vec<i16>,
    pcm_pos: usize,
    /// One decoded audio block retained when the bounded output queue is temporarily full.
    pending_audio: Option<Vec<u8>>,
    audio_thread: Option<AudioThread>,
    audio_eof: bool,
    diag: String,
    /// Real display size from the container (crop target for NV12's padded height).
    display_size: (u32, u32),
    /// Rolling performance counters, emitted every five seconds while playing.
    diag_window_started: Instant,
    diag_ticks: u64,
    diag_samples: u64,
    diag_frames: u64,
    diag_read_total: std::time::Duration,
    diag_read_max: std::time::Duration,
    diag_convert_total: std::time::Duration,
    diag_convert_max: std::time::Duration,
    diag_audio_total: std::time::Duration,
    diag_audio_max: std::time::Duration,
}

unsafe impl Send for PlayerCore {}

impl PlayerCore {
    fn open_with_audio(path: &Path, audio_enabled: bool) -> Result<Self> {
        use std::os::windows::ffi::OsStrExt;

        let com = init_player()?;
        // Resolve library-relative paths before handing them to Media Foundation. Its URL
        // resolver can reject relative/extended-length paths even when Rust can stat them.
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()?.join(path)
        };
        let resolved = std::fs::canonicalize(&absolute)
            .with_context(|| format!("Resolve clip path {}", absolute.display()))?;
        // Media Foundation's URL resolver does not consistently accept the Win32
        // extended-length prefix returned by canonicalize. Strip \\\\?\\ for local paths.
        let mut wide: Vec<u16> = resolved.as_os_str().encode_wide().collect();
        if wide.starts_with(&[92, 92, 63, 92]) {
            wide.drain(..4);
        }
        wide.push(0);
        let video: IMFSourceReader = unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1)
                .context("Create Media Foundation video reader attributes")?;
            let attrs = attrs.expect("MFCreateAttributes succeeded");
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .context("Enable Media Foundation video processing")?;
            MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), Some(&attrs)).with_context(|| {
                format!("Open clip with Media Foundation at {}", resolved.display())
            })?
        };
        let duration = unsafe {
            video
                .GetPresentationAttribute(MEDIASOURCE_ATTR, &MF_PD_DURATION)
                .ok()
                .map(|pv| pv_u64(&pv) as f64 / 10_000_000.0)
                .filter(|d| *d > 0.0)
                .unwrap_or(0.0)
        };
        let mut video_mt_err: Option<String> = None;
        // Capture the source's native coded/display frame size before switching output types; the
        // decoder pads NV12 heights to multiples of 16, so we crop to the real size when presenting.
        let mut display_size: (u32, u32) = (0, 0);
        let mut nominal_fps = 0.0f64;
        unsafe {
            if let Ok(native) = video.GetNativeMediaType(VIDEO_STREAM, 0) {
                if let Ok(rate) = native.GetUINT64(&MF_MT_FRAME_RATE) {
                    let numerator = (rate >> 32) as u32;
                    let denominator = rate as u32;
                    if numerator > 0 && denominator > 0 {
                        nominal_fps = numerator as f64 / denominator as f64;
                    }
                }
                if let Ok(fs) = native.GetUINT64(&MF_MT_FRAME_SIZE) {
                    display_size = ((fs >> 32) as u32, fs as u32);
                }
            }
            let out = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            if let Err(e) = video.SetCurrentMediaType(VIDEO_STREAM, None, Some(&out)) {
                // RGB32 conversion unavailable (e.g. codec lacks video processor) - try NV12 and
                // convert in software when decoding.
                video_mt_err = Some(format!("RGB32: {e}"));
                let out2 = MFCreateMediaType()?;
                out2.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                out2.SetGUID(
                    &MF_MT_SUBTYPE,
                    &windows::Win32::Media::MediaFoundation::MFVideoFormat_NV12,
                )?;
                video
                    .SetCurrentMediaType(VIDEO_STREAM, None, Some(&out2))
                    .context("Configure NV12 fallback output for Media Foundation video reader")?;
            }
            let _ = video.SetStreamSelection(VIDEO_STREAM, true);
            let _ = video.SetStreamSelection(AUDIO_STREAM, false);
        }
        // Audio reader (optional: a silent clip still plays video).
        let mut audio: Option<IMFSourceReader> = None;
        let mut audio_rate = 48_000u32;
        let mut audio_channels = 2u16;
        let mut audio_error = None;
        let mut has_audio = false;
        if audio_enabled {
            unsafe {
                let reader_result = (|| {
                    let mut attrs: Option<IMFAttributes> = None;
                    MFCreateAttributes(&mut attrs, 1)?;
                    let attrs = attrs.expect("MFCreateAttributes succeeded");
                    attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
                    MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), Some(&attrs))
                })();
                match reader_result {
                    Ok(a) => {
                        let pcm_format = MFCreateMediaType().ok();
                        let mut configured = false;
                        if let Some(mt) = pcm_format {
                            let _ = mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio);
                            let _ = mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM);
                            let _ = mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                            if a.SetCurrentMediaType(AUDIO_STREAM, None, Some(&mt)).is_ok()
                                && a.SetStreamSelection(AUDIO_STREAM, true).is_ok()
                            {
                                let _ = a.SetStreamSelection(VIDEO_STREAM, false);
                                if let Ok(cur) = a.GetCurrentMediaType(AUDIO_STREAM) {
                                    if let Ok(r) = cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) {
                                        audio_rate = r.max(8000);
                                    }
                                    if let Ok(c) = cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) {
                                        audio_channels = c.clamp(1, 2) as u16;
                                    }
                                }
                                configured = true;
                                has_audio = true;
                            }
                        }
                        if configured {
                            audio = Some(a);
                        }
                    }
                    Err(_) => {
                        audio_error = Some("Audio stream could not be opened".into());
                    }
                }
            }
        }
        let mut player = Self {
            _com: com,
            video,
            audio,
            audio_rate,
            audio_channels,
            nominal_fps,
            duration,
            current_time: 0.0,
            width: 0,
            height: 0,
            playing: false,
            ended: false,
            frame: None,
            frame_generation: 0,
            muted: false,
            has_audio,
            audio_error,
            last_error: None,
            clock_started: None,
            clock_offset: 0.0,
            pending_video_sample: None,
            pcm: Vec::new(),
            pcm_pos: 0,
            pending_audio: None,
            audio_thread: None,
            audio_eof: false,
            diag: format!(
                "video_rgb32_err={:?} display={}x{}",
                video_mt_err, display_size.0, display_size.1
            ),
            display_size,
            diag_window_started: Instant::now(),
            diag_ticks: 0,
            diag_samples: 0,
            diag_frames: 0,
            diag_read_total: std::time::Duration::ZERO,
            diag_read_max: std::time::Duration::ZERO,
            diag_convert_total: std::time::Duration::ZERO,
            diag_convert_max: std::time::Duration::ZERO,
            diag_audio_total: std::time::Duration::ZERO,
            diag_audio_max: std::time::Duration::ZERO,
        };
        player.decode_until(0.0, true)?;
        if player.frame.is_none() {
            return Err(anyhow!("Could not decode the clip video ({})", player.diag));
        }
        Ok(player)
    }

    /// Decode enough video samples to reach `target` seconds (or one frame if `force`).
    fn decode_until(&mut self, target: f64, force: bool) -> Result<()> {
        unsafe {
            for _ in 0..3 {
                let mut flags = 0u32;
                let mut ts = 0i64;
                let mut sample: Option<IMFSample> = None;
                if let Err(e) = self.video.ReadSample(
                    VIDEO_STREAM,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut sample),
                ) {
                    self.diag = format!("{} read_sample_err={e}", self.diag);
                    return Err(anyhow!("ReadSample failed: {e}"));
                }
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    self.ended = !self.playing;
                    self.diag = format!("{} eof", self.diag);
                    break;
                }
                if let Some(s) = sample {
                    let st = ts as f64 / 10_000_000.0;
                    if force || st <= target + 0.035 {
                        if let Some((frame, fts)) =
                            decode_frame(&self.video, VIDEO_STREAM, &s, self.display_size)
                        {
                            self.width = frame.width;
                            self.height = frame.height;
                            self.frame = Some(std::sync::Arc::new(frame));

                            self.frame_generation = self.frame_generation.wrapping_add(1);
                            self.current_time = self.current_time.max(fts);
                        } else {
                            let mt = self.video.GetCurrentMediaType(VIDEO_STREAM);
                            if let Ok(mt) = mt {
                                let subt = mt
                                    .GetGUID(&MF_MT_SUBTYPE)
                                    .ok()
                                    .map(|g| format!("{:08x}-{:04x}", g.data1, g.data2))
                                    .unwrap_or_default();
                                let fs = mt.GetUINT64(&MF_MT_FRAME_SIZE).ok().unwrap_or(0);
                                self.diag = format!(
                                    "{} frame_none w={} h={} subt={} sample_len={:?}",
                                    self.diag,
                                    fs >> 32,
                                    fs & 0xffffffff,
                                    subt,
                                    s.GetTotalLength().ok()
                                );
                            } else {
                                self.diag = format!("{} frame_none_mt_err", self.diag);
                            }
                        }
                    } else {
                        break;
                    }
                } else {
                    self.diag = format!("{} empty_sample", self.diag);
                }
                if !force {
                    break;
                }
            }
        }
        Ok(())
    }

    pub fn set_playing(&mut self, play: bool) {
        if play {
            if self.ended || self.current_time >= self.duration.max(0.01) - 0.05 {
                self.seek_to(0.0);
            }
            self.playing = true;
            self.ended = false;
            // Freeze video while the audio reader is repositioned and the first
            // PCM block is submitted to an already-open output device.
            self.clock_started = None;
            self.clock_offset = self.current_time;
            self.resync_audio();
            self.open_audio();
            if !self.muted && self.has_audio {
                self.queue_audio_blocks(1);
            }
            self.clock_started = Some(Instant::now());
        } else {
            if self.playing {
                self.current_time = self.compute_time();
            }
            self.playing = false;
            self.clock_started = None;
            self.clock_offset = self.current_time;
            if let Some(a) = self.audio_thread.as_ref() {
                a.stop();
            }
        }
    }

    pub fn toggle(&mut self) {
        let p = self.playing;
        self.set_playing(!p);
    }

    pub fn toggle_mute(&mut self) {
        self.set_muted(!self.muted);
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if muted {
            if let Some(a) = self.audio_thread.as_ref() {
                a.stop();
            }
        } else if self.playing {
            // Freeze at the current position while audio is repositioned and primed.
            self.current_time = self.compute_time();
            self.clock_offset = self.current_time;
            self.clock_started = None;
            self.resync_audio();
            self.open_audio();
            if self.has_audio {
                self.queue_audio_blocks(1);
            }
            self.clock_started = Some(Instant::now());
        }
    }

    /// Re-align the audio reader with the master playback clock after pause or mute.
    fn resync_audio(&mut self) {
        let target = self.compute_time();
        if let Some(audio) = self.audio.as_ref() {
            Self::seek_reader(audio, AUDIO_STREAM, target);
        }
        self.pcm.clear();
        self.pcm_pos = 0;
        self.pending_audio = None;
        self.audio_eof = false;
        if let Some(output) = self.audio_thread.as_ref() {
            output.stop();
        }
    }

    fn compute_time(&self) -> f64 {
        match self.clock_started {
            Some(t) => {
                (self.clock_offset + t.elapsed().as_secs_f64()).min(if self.duration > 0.0 {
                    self.duration
                } else {
                    f64::MAX
                })
            }
            None => self.current_time,
        }
    }

    /// Seek an IMFSourceReader to 100-ns `target` seconds using GUID_NULL (default 100ns time
    /// format) and a VT_I8 POSITIVE offset PROPVARIANT. Returns whether the seek succeeded.
    fn seek_reader(reader: &IMFSourceReader, stream: u32, target: f64) -> bool {
        unsafe {
            let mut pos = PROPVARIANT::default();
            let p = &mut *(&mut pos.Anonymous.Anonymous as *mut _ as *mut PROPVARIANT_0_0);
            p.vt = windows::Win32::System::Variant::VT_I8;
            p.Anonymous.hVal = (target.max(0.0) * 10_000_000.0) as i64;
            let ok = reader.SetCurrentPosition(&GUID::zeroed(), &pos).is_ok();
            let _ = reader.Flush(stream);
            ok
        }
    }

    pub fn seek_to(&mut self, seconds: f64) {
        // Stop advancing the wall clock before either SourceReader is repositioned.
        self.clock_started = None;
        let target = seconds.clamp(
            0.0,
            if self.duration > 0.0 {
                self.duration
            } else {
                seconds.max(0.0)
            },
        );
        let ok = Self::seek_reader(&self.video, VIDEO_STREAM, target);
        if !ok {
            // A failed seek can leave the async reader in a bad state; play from the start instead of
            // risking a stalled read.
            Self::seek_reader(&self.video, VIDEO_STREAM, 0.0);
            self.current_time = 0.0;
            self.clock_offset = 0.0;
        } else {
            self.current_time = target;
            self.clock_offset = target;
        }
        // Keep the clock frozen until video is decoded and audio is repositioned.
        self.clock_offset = self.current_time;
        self.ended = false;
        self.pending_video_sample = None;
        // A decode failure after seeking leaves the frame at the old position: keep the error
        // instead of silently dropping it (the UI shows `last_error`).
        self.last_error = self
            .decode_until(self.current_time, true)
            .err()
            .map(|e| format!("Seek failed: {e}"));
        if let Some(a) = self.audio_thread.as_ref() {
            a.stop();
        }
        self.pcm.clear();
        self.pcm_pos = 0;
        self.pending_audio = None;
        if let Some(a) = self.audio.as_ref() {
            Self::seek_reader(a, AUDIO_STREAM, self.current_time);
            self.audio_eof = false;
        }
        if self.playing {
            if !self.muted && self.has_audio {
                self.open_audio();
                self.queue_audio_blocks(1);
            }
            self.clock_offset = self.current_time;
            self.clock_started = Some(Instant::now());
        }
    }

    /// Advance playback by one UI timer tick: decode video up to the clock and push audio samples.
    pub fn tick(&mut self) {
        if !self.playing {
            return;
        }
        let now = self.compute_time();
        let mut reached_end = false;
        let mut samples_this_tick = 0u64;
        let mut published_frame = false;
        let read_elapsed;
        let mut convert_elapsed = std::time::Duration::ZERO;
        // Read ahead to the playback clock, but convert only the newest due sample.
        // This catches up after a slow tick without wasting CPU converting superseded frames.
        let read_started = Instant::now();
        unsafe {
            let mut newest_due: Option<IMFSample> = None;
            let mut empty_reads = 0u32;
            let mut reads = 0u32;
            let frame_duration = if self.nominal_fps > 0.0 {
                1.0 / self.nominal_fps
            } else {
                1.0 / 30.0
            };
            while reads < 8 && empty_reads < 4 {
                let (flags, ts, sample) =
                    if let Some((sample, ts)) = self.pending_video_sample.take() {
                        (0u32, ts, Some(sample))
                    } else {
                        let mut flags = 0u32;
                        let mut ts = 0i64;
                        let mut sample: Option<IMFSample> = None;
                        if self
                            .video
                            .ReadSample(
                                VIDEO_STREAM,
                                0,
                                None,
                                Some(&mut flags),
                                Some(&mut ts),
                                Some(&mut sample),
                            )
                            .is_err()
                        {
                            break;
                        }
                        (flags, ts, sample)
                    };
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    reached_end = true;
                    break;
                }
                if let Some(sample) = sample {
                    reads += 1;
                    samples_this_tick += 1;
                    let sample_time = sample.GetSampleTime().ok().unwrap_or(ts);
                    let sample_seconds = sample_time as f64 / 10_000_000.0;
                    if sample_seconds > now + 0.002 {
                        self.pending_video_sample = Some((sample, sample_time));
                        break;
                    }
                    newest_due = Some(sample);
                    if now - sample_seconds <= frame_duration {
                        break;
                    }
                } else {
                    empty_reads += 1;
                }
            }
            read_elapsed = read_started.elapsed();
            if let Some(sample) = newest_due {
                let convert_started = Instant::now();
                if let Some((frame, fts)) =
                    decode_frame(&self.video, VIDEO_STREAM, &sample, self.display_size)
                {
                    self.width = frame.width;
                    self.height = frame.height;
                    self.frame = Some(std::sync::Arc::new(frame));
                    self.frame_generation = self.frame_generation.wrapping_add(1);
                    self.current_time = self.current_time.max(fts);
                    published_frame = true;
                }
                convert_elapsed = convert_started.elapsed();
            }
        }
        self.current_time = self.current_time.max(now.min(if self.duration > 0.0 {
            self.duration
        } else {
            now
        }));
        // Audio: decode a chunk, then play if the device is free.
        let audio_started = Instant::now();
        if !self.muted && self.has_audio && !self.audio_eof {
            self.play_audio_tick();
        }
        let audio_elapsed = audio_started.elapsed();
        self.diag_ticks += 1;
        self.diag_samples += samples_this_tick;
        self.diag_frames += if published_frame { 1 } else { 0 };
        self.diag_read_total += read_elapsed;
        self.diag_read_max = self.diag_read_max.max(read_elapsed);
        self.diag_convert_total += convert_elapsed;
        self.diag_convert_max = self.diag_convert_max.max(convert_elapsed);
        self.diag_audio_total += audio_elapsed;
        self.diag_audio_max = self.diag_audio_max.max(audio_elapsed);
        if self.diag_window_started.elapsed() >= std::time::Duration::from_secs(5) {
            let seconds = self.diag_window_started.elapsed().as_secs_f64().max(0.001);
            let ticks = self.diag_ticks as f64;
            let frames = self.diag_frames as f64;
            crate::log::info(format!(
                "Player decode diagnostics: target={:.2} FPS, {:.1} ticks/s, {:.1} decoded/displayed frames/s, {:.1} source samples/s; read avg/max {:.2}/{:.2} ms, BGRA conversion avg/max {:.2}/{:.2} ms, audio work avg/max {:.2}/{:.2} ms",
                self.nominal_fps,
                ticks / seconds,
                frames / seconds,
                self.diag_samples as f64 / seconds,
                self.diag_read_total.as_secs_f64() * 1000.0 / ticks.max(1.0),
                self.diag_read_max.as_secs_f64() * 1000.0,
                self.diag_convert_total.as_secs_f64() * 1000.0 / frames.max(1.0),
                self.diag_convert_max.as_secs_f64() * 1000.0,
                self.diag_audio_total.as_secs_f64() * 1000.0 / ticks.max(1.0),
                self.diag_audio_max.as_secs_f64() * 1000.0,
            ));
            if let Some(audio) = self.audio_thread.as_ref() {
                let blocks = audio.outstanding.load(std::sync::atomic::Ordering::Acquire);
                let bytes = audio
                    .outstanding_bytes
                    .load(std::sync::atomic::Ordering::Acquire);
                let queued_ms = bytes as f64 * 1000.0
                    / (self.audio_rate.max(1) as f64 * self.audio_channels.max(1) as f64 * 2.0);
                let backpressure = audio
                    .backpressure
                    .swap(0, std::sync::atomic::Ordering::AcqRel);
                crate::log::info(format!("Player audio diagnostics: queued_blocks={}, queued_audio={:.0} ms, backpressure_events/5s={}, output_rate={} Hz, channels={}", blocks, queued_ms, backpressure, self.audio_rate, self.audio_channels));
            } else if self.has_audio && !self.muted {
                crate::log::info("Player audio diagnostics: output thread not running");
            }
            self.diag_window_started = Instant::now();
            self.diag_ticks = 0;
            self.diag_samples = 0;
            self.diag_frames = 0;
            self.diag_read_total = std::time::Duration::ZERO;
            self.diag_read_max = std::time::Duration::ZERO;
            self.diag_convert_total = std::time::Duration::ZERO;
            self.diag_convert_max = std::time::Duration::ZERO;
            self.diag_audio_total = std::time::Duration::ZERO;
            self.diag_audio_max = std::time::Duration::ZERO;
        }
        if reached_end || (self.duration > 0.0 && now >= self.duration) {
            self.playing = false;
            self.ended = true;
            self.current_time = self.duration.max(self.current_time);
            self.clock_started = None;
        }
    }

    fn open_audio(&mut self) {
        if self.audio_thread.is_none() && self.has_audio && !self.muted {
            self.audio_thread = AudioThread::spawn(self.audio_rate, self.audio_channels);
        }
    }

    fn play_audio_tick(&mut self) {
        // Fill the independent waveOut queue in one pass rather than coupling one
        // ~20 ms audio block to each video worker tick.
        self.open_audio();
        self.queue_audio_blocks(8);
    }

    /// Decode and queue PCM. Playback start/seek primes one block before the
    /// media clock starts; normal ticks keep the queue replenished.
    fn queue_audio_blocks(&mut self, max_blocks: usize) {
        for _ in 0..max_blocks {
            if let Some(bytes) = self.pending_audio.take() {
                if let Some(output) = self.audio_thread.as_ref() {
                    if let Err(bytes) = output.try_play(bytes) {
                        self.pending_audio = Some(bytes);
                        break;
                    }
                } else {
                    break;
                }
            }
            if self.pcm_pos >= self.pcm.len() {
                self.pcm.clear();
                self.pcm_pos = 0;
                self.decode_audio_chunk();
            }
            if self.pcm_pos >= self.pcm.len() {
                break;
            }
            let slice = &self.pcm[self.pcm_pos..];
            let bytes: Vec<u8> = unsafe {
                std::slice::from_raw_parts(slice.as_ptr() as *const u8, slice.len() * 2).to_vec()
            };
            self.pcm_pos = self.pcm.len();
            if let Some(output) = self.audio_thread.as_ref() {
                if let Err(bytes) = output.try_play(bytes) {
                    self.pending_audio = Some(bytes);
                    break;
                }
            } else {
                break;
            }
        }
    }

    fn decode_audio_chunk(&mut self) {
        let Some(audio) = self.audio.as_ref() else {
            return;
        };
        // Aggregate AAC output into ~20 ms blocks. AudioThread permits up to
        // four outstanding blocks, keeping application-side buffering near 80 ms.
        let target_samples = (self.audio_rate as usize * self.audio_channels as usize / 50).max(1);
        unsafe {
            for _ in 0..16 {
                if self.pcm.len() >= target_samples || self.audio_eof {
                    break;
                }
                let mut flags = 0u32;
                let mut sample: Option<IMFSample> = None;
                if audio
                    .ReadSample(
                        AUDIO_STREAM,
                        0,
                        None,
                        Some(&mut flags),
                        None,
                        Some(&mut sample),
                    )
                    .is_err()
                {
                    self.audio_eof = true;
                    break;
                }
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    self.audio_eof = true;
                    break;
                }
                if let Some(s) = sample {
                    if let Ok(buffer) = s.ConvertToContiguousBuffer() {
                        let mut ptr: *mut u8 = std::ptr::null_mut();
                        let mut max_len = 0u32;
                        let mut cur_len = 0u32;
                        if buffer
                            .Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len))
                            .is_ok()
                        {
                            if !ptr.is_null() {
                                let count = cur_len as usize / 2;
                                let src = if count == 0 {
                                    &[][..]
                                } else {
                                    std::slice::from_raw_parts(ptr as *const i16, count)
                                };
                                self.pcm.extend_from_slice(src);
                            }
                            let _ = buffer.Unlock();
                        }
                    }
                }
            }
        }
    }
}

/// UI-facing player handle. Media Foundation readers and all decode work live on
/// a dedicated worker; the window thread only reads a small snapshot and sends commands.
#[derive(Clone)]
struct PlayerSnapshot {
    duration: f64,
    nominal_fps: f64,
    current_time: f64,
    width: u32,
    height: u32,
    playing: bool,
    ended: bool,
    frame: Option<std::sync::Arc<VideoFrame>>,
    muted: bool,
    has_audio: bool,
    audio_error: Option<String>,
    last_error: Option<String>,
}

enum PlayerCommand {
    SetPlaying(bool),
    Toggle,
    Seek(f64),
    ToggleMute,
    SetNotifyWindow(isize),
    Shutdown,
}

pub struct ClipPlayer {
    pub duration: f64,
    pub nominal_fps: f64,
    pub current_time: f64,
    pub width: u32,
    pub height: u32,
    pub playing: bool,
    pub ended: bool,
    pub frame: Option<std::sync::Arc<VideoFrame>>,
    pub muted: bool,
    pub has_audio: bool,
    pub audio_error: Option<String>,
    pub last_error: Option<String>,
    snapshot: std::sync::Arc<std::sync::Mutex<PlayerSnapshot>>,
    /// At most one frame-ready message may be queued for the UI at a time.
    frame_notify_pending: std::sync::Arc<std::sync::atomic::AtomicBool>,
    tx: std::sync::mpsc::Sender<PlayerCommand>,
}

impl ClipPlayer {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_internal(path, false, 8)
    }

    /// Open a video-only player used for hover previews and thumbnails. Audio is not
    /// opened at all, so a preview can never briefly leak sound before a mute command.
    pub fn open_silent(path: &Path, preview_fps: u32) -> Result<Self> {
        let interval_ms = (1000 / preview_fps.clamp(10, 30)).max(1) as u64;
        Self::open_internal(path, true, interval_ms)
    }

    /// Open the main player and notify the UI thread as soon as each new frame is published.
    pub fn open_for_window(path: &Path, hwnd: HWND) -> Result<Self> {
        let mut player = Self::open_internal(path, false, 1)?;
        player.set_frame_notify_window(hwnd);
        Ok(player)
    }

    pub fn set_frame_notify_window(&mut self, hwnd: HWND) {
        let _ = self
            .tx
            .send(PlayerCommand::SetNotifyWindow(hwnd.0 as isize));
    }

    fn open_internal(path: &Path, silent: bool, worker_interval_ms: u64) -> Result<Self> {
        let path = path.to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel::<PlayerCommand>();
        let (ready_tx, ready_rx) =
            std::sync::mpsc::sync_channel::<Result<PlayerSnapshot, String>>(1);
        let snapshot = std::sync::Arc::new(std::sync::Mutex::new(PlayerSnapshot {
            duration: 0.0,
            nominal_fps: 0.0,
            current_time: 0.0,
            width: 0,
            height: 0,
            playing: false,
            ended: false,
            frame: None,
            muted: false,
            has_audio: false,
            audio_error: None,
            last_error: None,
        }));
        let worker_snapshot = snapshot.clone();
        let frame_notify_pending = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_frame_notify_pending = frame_notify_pending.clone();
        std::thread::Builder::new()
            .name("clipvault-player-decode".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                // COM and Media Foundation are initialized on the thread that owns the readers.
                let mut core = match PlayerCore::open_with_audio(&path, !silent) {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("{e:#}")));
                        return;
                    }
                };
                // Keep the wait between decode attempts very short: each audible
                // tick now consumes only one source frame, so a 60 FPS clip must not pay
                // an extra 4 ms sleep after every ~15 ms decode/conversion operation.
                let tick_interval_ms = if silent { worker_interval_ms } else { 1 };
                let mut timer_resolution: Option<PlaybackTimerResolution> = None;
                let mut published_frame: Option<std::sync::Arc<VideoFrame>> = None;
                let mut published_ptr = 0usize;
                let mut notify_hwnd = 0isize;
                let make_snapshot = |core: &PlayerCore,
                                     frame: &mut Option<std::sync::Arc<VideoFrame>>,
                                     frame_ptr: &mut usize| {
                    if let Some(current) = core.frame.as_ref() {
                        let ptr = core.frame_generation;
                        if ptr != *frame_ptr {
                            *frame = Some(current.clone());
                            *frame_ptr = ptr;
                        }
                    }
                    PlayerSnapshot {
                        duration: core.duration,
                        nominal_fps: core.nominal_fps,
                        current_time: core.current_time,
                        width: core.width,
                        height: core.height,
                        playing: core.playing,
                        ended: core.ended,
                        frame: frame.clone(),
                        muted: core.muted,
                        has_audio: core.has_audio,
                        audio_error: core.audio_error.clone(),
                        last_error: core.last_error.clone(),
                    }
                };
                let initial = make_snapshot(&core, &mut published_frame, &mut published_ptr);
                {
                    if let Ok(mut state) = worker_snapshot.lock() {
                        *state = initial.clone();
                    }
                }
                let _ = ready_tx.send(Ok(initial));
                loop {
                    match rx.recv_timeout(std::time::Duration::from_millis(tick_interval_ms)) {
                        Ok(PlayerCommand::SetPlaying(play)) => core.set_playing(play),
                        Ok(PlayerCommand::Toggle) => core.toggle(),
                        Ok(PlayerCommand::Seek(t)) => core.seek_to(t),
                        Ok(PlayerCommand::ToggleMute) => core.toggle_mute(),
                        Ok(PlayerCommand::SetNotifyWindow(hwnd)) => notify_hwnd = hwnd,
                        Ok(PlayerCommand::Shutdown)
                        | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            if core.playing {
                                core.tick();
                            }
                        }
                    }
                    // timeBeginPeriod is process-wide on supported Windows versions, so this
                    // also lets the UI's 16 ms WM_TIMER present frames at the intended cadence.
                    if !silent && core.playing && timer_resolution.is_none() {
                        timer_resolution = PlaybackTimerResolution::begin();
                    } else if (!core.playing || silent) && timer_resolution.is_some() {
                        timer_resolution.take();
                    }
                    let previous_frame_generation = published_ptr;
                    let state = make_snapshot(&core, &mut published_frame, &mut published_ptr);
                    if let Ok(mut current) = worker_snapshot.lock() {
                        *current = state;
                    }
                    if published_ptr != previous_frame_generation && notify_hwnd != 0 {
                        // Coalesce frame notifications: if the UI is busy presenting a frame,
                        // keep only one queued message and let it read the newest snapshot.
                        use std::sync::atomic::Ordering;
                        if worker_frame_notify_pending
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                        {
                            let posted = unsafe {
                                PostMessageW(
                                    Some(HWND(notify_hwnd as _)),
                                    0x8000 + 5,
                                    WPARAM(0),
                                    LPARAM(0),
                                )
                            };
                            if posted.is_err() {
                                worker_frame_notify_pending.store(false, Ordering::Release);
                            }
                        }
                    }
                }
                // PlayerCore and its audio output thread are dropped here, away from the UI.
                drop(core);
            })
            .context("Start background clip playback worker")?;

        let initial = ready_rx
            .recv()
            .map_err(|_| anyhow!("Clip playback worker exited before opening the clip"))?
            .map_err(|e| anyhow!(e))?;
        Ok(Self {
            duration: initial.duration,
            nominal_fps: initial.nominal_fps,
            current_time: initial.current_time,
            width: initial.width,
            height: initial.height,
            playing: initial.playing,
            ended: initial.ended,
            frame: initial.frame,
            muted: initial.muted,
            has_audio: initial.has_audio,
            audio_error: initial.audio_error,
            last_error: initial.last_error,
            snapshot,
            frame_notify_pending,
            tx,
        })
    }

    /// Acknowledge a queued frame notification before reading the latest worker snapshot.
    /// Clearing first allows a concurrent frame publish to enqueue one follow-up notification.
    pub fn acknowledge_frame_notification(&self) {
        self.frame_notify_pending
            .store(false, std::sync::atomic::Ordering::Release);
    }

    /// Refresh UI-visible state without performing any decoding or waiting on Media Foundation.
    pub fn tick(&mut self) {
        let state = match self.snapshot.lock() {
            Ok(s) => s.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        self.duration = state.duration;
        self.nominal_fps = state.nominal_fps;
        self.current_time = state.current_time;
        self.width = state.width;
        self.height = state.height;
        self.playing = state.playing;
        self.ended = state.ended;
        self.frame = state.frame;
        self.muted = state.muted;
        self.has_audio = state.has_audio;
        self.audio_error = state.audio_error;
        self.last_error = state.last_error;
    }

    pub fn set_playing(&mut self, play: bool) {
        let _ = self.tx.send(PlayerCommand::SetPlaying(play));
    }
    pub fn toggle(&mut self) {
        let _ = self.tx.send(PlayerCommand::Toggle);
    }
    pub fn toggle_mute(&mut self) {
        let _ = self.tx.send(PlayerCommand::ToggleMute);
    }
    pub fn seek_to(&mut self, seconds: f64) {
        let _ = self.tx.send(PlayerCommand::Seek(seconds));
    }
}

impl Drop for ClipPlayer {
    fn drop(&mut self) {
        let _ = self.tx.send(PlayerCommand::Shutdown);
    }
}

fn pv_u64(pv: &PROPVARIANT) -> u64 {
    unsafe { pv.Anonymous.Anonymous.Anonymous.uhVal }
}

fn decode_frame(
    source: &IMFSourceReader,
    stream: u32,
    sample: &IMFSample,
    display: (u32, u32),
) -> Option<(VideoFrame, f64)> {
    unsafe {
        let ts = sample
            .GetSampleTime()
            .ok()
            .map(|t| t as f64 / 10_000_000.0)
            .unwrap_or(0.0);
        let mt: IMFMediaType = source.GetCurrentMediaType(stream).ok()?;
        let fs = mt.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
        let width = (fs >> 32) as u32;
        let height = (fs & 0xFFFF_FFFF) as u32;
        if width == 0 || height == 0 {
            return None;
        }
        let is_nv12 = mt
            .GetGUID(&MF_MT_SUBTYPE)
            .is_ok_and(|sub| sub == windows::Win32::Media::MediaFoundation::MFVideoFormat_NV12);
        let mut stride = mt
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map(|s| s as i32)
            .unwrap_or(0);
        if stride == 0 {
            stride = if is_nv12 {
                width as i32
            } else {
                (width * 4) as i32
            };
        }

        // Lock the decoder's native 2-D surface when available. Lock2D supplies the
        // actual scanline-zero pointer and signed pitch; relying only on DEFAULT_STRIDE
        // after flattening a surface can misinterpret row layout and create diagonal tearing.
        let mut frame = None;
        if !is_nv12 {
            if let Ok(buffer) = sample.GetBufferByIndex(0) {
                if let Ok(buffer_2d) = buffer.cast::<IMF2DBuffer>() {
                    let mut scanline0: *mut u8 = std::ptr::null_mut();
                    let mut pitch = 0i32;
                    if buffer_2d.Lock2D(&mut scanline0, &mut pitch).is_ok() {
                        if !scanline0.is_null() {
                            frame = bgra_from_rgb32_2d(scanline0, width, height, pitch);
                        }
                        let _ = buffer_2d.Unlock2D();
                    }
                }
            }
        }
        if frame.is_none() {
            let buffer: IMFMediaBuffer = sample.ConvertToContiguousBuffer().ok()?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len = 0u32;
            let mut cur_len = 0u32;
            buffer
                .Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len))
                .ok()?;
            let converted = if ptr.is_null() || cur_len == 0 {
                None
            } else {
                let src = std::slice::from_raw_parts(ptr, cur_len as usize);
                if is_nv12 {
                    nv12_to_bgra(src, width, height, stride.unsigned_abs() as usize)
                } else {
                    bgra_from_rgb32(src, width, height, stride)
                }
            };
            let _ = buffer.Unlock();
            frame = converted;
        }
        let mut frame = frame?;
        let (mut vw, mut vh) = (width, height);
        if display.0 >= 2
            && display.1 >= 2
            && display.0 <= width
            && display.1 <= height
            && (display.0 != width || display.1 != height)
        {
            let row = display.0 as usize * 4;
            let mut cropped = vec![0u8; row * display.1 as usize];
            for y in 0..display.1 as usize {
                let src = y * width as usize * 4;
                let dst = y * row;
                cropped[dst..dst + row].copy_from_slice(&frame[src..src + row]);
            }
            vw = display.0;
            vh = display.1;
            frame = cropped;
        }
        Some((
            VideoFrame {
                width: vw,
                height: vh,
                bgra: frame,
            },
            ts,
        ))
    }
}

/// Copy RGB32 rows from an IMF2DBuffer scanline-zero pointer using its signed pitch.
fn bgra_from_rgb32_2d(
    scanline0: *const u8,
    width: u32,
    height: u32,
    pitch: i32,
) -> Option<Vec<u8>> {
    if scanline0.is_null() || pitch == 0 {
        return None;
    }
    let row_bytes = (width as usize).checked_mul(4)?;
    if (pitch.unsigned_abs() as usize) < row_bytes {
        return None;
    }
    let mut out = vec![0u8; row_bytes.checked_mul(height as usize)?];
    for y in 0..height as usize {
        let row_offset = (y as isize).checked_mul(pitch as isize)?;
        // SAFETY: The caller passes the scanline-zero pointer from a locked IMF2DBuffer;
        // pitch is the decoder-provided distance between rows, and the output allocation
        // is sized to hold every tightly packed row.
        unsafe {
            let row = scanline0.offset(row_offset);
            std::ptr::copy_nonoverlapping(row, out.as_mut_ptr().add(y * row_bytes), row_bytes);
        }
    }
    Some(out)
}

/// Copy RGB32/BGRX into a tightly packed top-down buffer for GDI presentation.
///
/// BI_RGB rendering ignores the fourth byte, so preserve the decoder's X/alpha byte instead
/// of rewriting it for every pixel. The common tightly-packed case is a single bulk copy.
fn bgra_from_rgb32(src: &[u8], width: u32, height: u32, stride: i32) -> Option<Vec<u8>> {
    let row_bytes = (width as usize).checked_mul(4)?;
    let total = row_bytes.checked_mul(height as usize)?;
    let src_stride = stride.unsigned_abs() as usize;
    if stride == 0 {
        return (src.len() >= total).then(|| src[..total].to_vec());
    }
    if src_stride < row_bytes || src.len() < src_stride.checked_mul(height as usize)? {
        return None;
    }
    if stride > 0 && src_stride == row_bytes {
        return Some(src[..total].to_vec());
    }

    let mut out = vec![0u8; total];
    let bottom_up = stride < 0;
    for y in 0..height as usize {
        let sy = if bottom_up {
            height as usize - 1 - y
        } else {
            y
        };
        let start = sy.checked_mul(src_stride)?;
        let dst = y * row_bytes;
        out[dst..dst + row_bytes].copy_from_slice(&src[start..start + row_bytes]);
    }
    Some(out)
}

/// Convert an NV12 sample (Y plane + interleaved UV plane, stride-aligned) to BGRA.
fn nv12_to_bgra(src: &[u8], width: u32, height: u32, stride: usize) -> Option<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    let stride = if stride >= w { stride } else { w };
    let y_len = stride.checked_mul(h)?;
    let uv_stride = stride; // NV12 UV rows typically share the Y stride
    let uv_off = y_len;
    if src.len() < uv_off + uv_stride * (h / 2) {
        return None;
    }
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let y_row = y * stride;
        let uv_row = uv_off + (y / 2) * uv_stride;
        for x in 0..w {
            let yy = src[y_row + x] as i32;
            let uvx = (x / 2) * 2;
            let u = src[uv_row + uvx] as i32 - 128;
            let v = src[uv_row + uvx + 1] as i32 - 128;
            let c = ((yy - 16).max(0) * 298 + 128) >> 8;
            let r = (c + ((359 * v) >> 8)).clamp(0, 255);
            let g = (c - ((88 * u + 183 * v) >> 8)).clamp(0, 255);
            let b = (c + ((454 * u) >> 8)).clamp(0, 255);
            let o = (y * w + x) * 4;
            out[o] = b as u8;
            out[o + 1] = g as u8;
            out[o + 2] = r as u8;
            out[o + 3] = 255;
        }
    }
    Some(out)
}
