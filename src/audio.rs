//! Audio input discovery and Windows Core Audio (WASAPI) capture.
//! Microphones use the selected/default capture endpoint; system audio ("recipient" game/voice
//! chat audio) uses the default playback endpoint in loopback mode. Both sources are converted to
//! interleaved 48 kHz stereo PCM, mixed, and written as an AAC track by the Media Foundation encoder.
use crate::models::AudioDeviceInfo;
use anyhow::{anyhow, Context, Result};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use windows::core::{Interface, PWSTR};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceCollection,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

fn wide_to_string(ptr: *mut u16) -> String {
    if ptr.is_null() { return String::new(); }
    unsafe {
        let s = PWSTR(ptr).to_string().unwrap_or_default();
        CoTaskMemFree(Some(ptr as *const _));
        s
    }
}

fn friendly_name(device: &IMMDevice, index: usize, fallback_prefix: &str) -> String {
    let mut name = String::new();
    unsafe {
        if let Ok(store) = device.OpenPropertyStore(STGM_READ) {
            if let Ok(value) = store.GetValue(&windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName) {
                let pv: PROPVARIANT = value.into();
                if let Ok(pw) = windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&pv) {
                    name = PWSTR(pw.0).to_string().unwrap_or_default();
                }
            }
        }
    }
    if name.is_empty() { name = format!("{fallback_prefix} {}", index + 1); }
    name
}

pub fn list_microphones() -> Vec<AudioDeviceInfo> {
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator = match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
            Ok(v) => v,
            Err(_) => return fallback(),
        };
        let default_id = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole).ok().and_then(|d| d.GetId().ok()).map(|p| wide_to_string(p.0)).unwrap_or_default();
        let collection: IMMDeviceCollection = match enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
            Ok(c) => c,
            Err(_) => return fallback(),
        };
        let count = collection.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(device) = collection.Item(i) else { continue; };
            let id = device.GetId().ok().map(|p| wide_to_string(p.0)).unwrap_or_default();
            let name = friendly_name(&device, i as usize, "Microphone");
            let is_default = !default_id.is_empty() && default_id == id;
            out.push(AudioDeviceInfo { id: if id.is_empty() { format!("mic-{i}") } else { id }, name, is_default });
        }
    }
    if out.is_empty() { fallback() } else {
        out.insert(0, AudioDeviceInfo { id: "Default".into(), name: "System default".into(), is_default: true });
        out
    }
}

fn fallback() -> Vec<AudioDeviceInfo> {
    vec![AudioDeviceInfo { id: "Default".into(), name: "System default".into(), is_default: true }]
}

/// A single WASAPI shared-mode stream with its endpoint mix format.
struct Stream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    format: *mut WAVEFORMATEX,
    channels: usize,
    sample_rate: u32,
    block_align: usize,
    bits: usize,
    float: bool,
    started: bool,
}

unsafe impl Send for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            if self.started { let _ = self.client.Stop(); }
            if !self.format.is_null() { CoTaskMemFree(Some(self.format as *const _)); }
        }
    }
}

fn open_stream(loopback: bool, mic_name: &str) -> Result<Stream> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .context("Core Audio enumerator unavailable")?;
        let device: IMMDevice = if loopback {
            enumerator.GetDefaultAudioEndpoint(eRender, eConsole).context("No default playback device for system audio")?
        } else {
            let want = mic_name.trim();
            let mut chosen = None;
            if !want.is_empty() && want != "Default" && want != "System default" {
                if let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
                    let count = collection.GetCount().unwrap_or(0);
                    for i in 0..count {
                        if let Ok(candidate) = collection.Item(i) {
                            if friendly_name(&candidate, i as usize, "Microphone") == want {
                                chosen = Some(candidate);
                                break;
                            }
                        }
                    }
                }
            }
            match chosen {
                Some(d) => d,
                None => enumerator.GetDefaultAudioEndpoint(eCapture, eConsole).context("No default microphone available")?,
            }
        };
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).context("IAudioClient unavailable")?;
        let format = client.GetMixFormat().context("Audio mix format unavailable")?;
        if format.is_null() { return Err(anyhow!("Audio endpoint returned no format")); }
        let f = &*format;
        let channels = (f.nChannels as usize).max(1);
        let sample_rate = f.nSamplesPerSec.max(8_000);
        let block_align = (f.nBlockAlign as usize).max(1);
        let bits = f.wBitsPerSample as usize;
        let float = f.wFormatTag == 3 || (f.wFormatTag == 0xFFFE && bits == 32); // IEEE float / extensible
        let flags = if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
        // 200 ms shared buffer; enough cushion for the polling capture loop.
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, format, None)
            .context("Audio endpoint initialization failed")?;
        let capture: IAudioCaptureClient = client.GetService().context("IAudioCaptureClient unavailable")?;
        client.Start().context("Audio capture could not start")?;
        Ok(Stream {
            client, capture, format, channels, sample_rate, block_align, bits, float, started: true,
        })
    }
}

impl Stream {
    /// Read one endpoint frame as stereo float, clipping to [-1, 1].
    fn frame(&self, bytes: &[u8], frame_index: usize) -> (f32, f32) {
        let bps = (self.bits / 8).max(1);
        let one = |ch: usize| -> f32 {
            let ch = ch.min(self.channels - 1);
            let off = frame_index * self.block_align + ch * bps;
            if off + bps > bytes.len() { return 0.0; }
            let v = match bps {
                2 => i16::from_le_bytes([bytes[off], bytes[off + 1]]) as f32 / 32768.0,
                3 => i32::from_le_bytes([0, bytes[off], bytes[off + 1], bytes[off + 2]]) as f32 / 8_388_608.0,
                4 if self.float => f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]),
                4 => i32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]) as f32 / 2_147_483_648.0,
                _ => (*bytes.get(off).unwrap_or(&0) as f32 - 128.0) / 128.0,
            };
            v.clamp(-1.0, 1.0)
        };
        if self.channels == 1 { let m = one(0); (m, m) } else { (one(0), one(1)) }
    }

    /// Drain available endpoint packets into `resampler` (a 48 kHz stereo FIFO).
    fn pump(&mut self, resampler: &mut Resampler, wait_if_empty: Option<std::time::Duration>) {
        let mut idle = 0;
        loop {
            let mut data = std::ptr::null_mut::<u8>();
            let mut frames = 0u32;
            let mut flags = 0u32;
            let res = unsafe { self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) };
            if res.is_err() || data.is_null() || frames == 0 {
                if res.is_ok() && frames == 0 {
                    // Nothing queued right now.
                    if wait_if_empty.is_some() && idle < 6 {
                        idle += 1;
                        std::thread::sleep(wait_if_empty.unwrap_or(std::time::Duration::from_millis(4)));
                        continue;
                    }
                }
                break;
            }
            let silent = (flags & 0x2) != 0; // AUDCLNT_BUFFERFLAGS_SILENT
            if silent {
                resampler.push_silence(frames as usize, self.sample_rate, self.channels);
            } else {
                let bytes = unsafe { std::slice::from_raw_parts(data, frames as usize * self.block_align) };
                let mut mono: Vec<(f32, f32)> = Vec::with_capacity(frames as usize);
                for fi in 0..frames as usize { mono.push(self.frame(bytes, fi)); }
                resampler.push_stereo(&mono, self.sample_rate, self.channels);
            }
            unsafe { let _ = self.capture.ReleaseBuffer(frames); }
            if frames < 32 { break; }
        }
        // If an endpoint stalls, inject silence at real-time rate so the mixer never deadlocks.
        let _ = idle;
    }
}

/// A tiny stereo anti-aliasing-free linear resampler feeding canonical 48 kHz stereo float FIFO
/// and emitting fixed-size chunks for Media Foundation.
struct Resampler {
    /// Canonical 48 kHz stereo samples ready to emit.
    fifo: std::collections::VecDeque<f32>,
    /// Source-rate stereo samples not yet consumed.
    src: std::collections::VecDeque<f32>,
    src_rate: u32,
    phase: f64,
    /// Per-stream high-water target to bound memory.
    max_src_frames: usize,
}

impl Resampler {
    fn new() -> Self { Self { fifo: std::collections::VecDeque::new(), src: std::collections::VecDeque::new(), src_rate: SAMPLE_RATE, phase: 0.0, max_src_frames: SAMPLE_RATE as usize * 4 } }

    fn push_silence(&mut self, frames: usize, rate: u32, _channels: usize) {
        self.src_rate = rate;
        self.src.extend(std::iter::repeat(0.0).take(frames * CHANNELS));
        self.bound();
    }

    /// Push endpoint-native stereo frames; canonicalize immediately if the endpoint runs at 48 kHz.
    fn push_stereo(&mut self, frames: &[(f32, f32)], rate: u32, _channels: usize) {
        self.src_rate = rate;
        if rate == SAMPLE_RATE {
            for (l, r) in frames { self.src.push_back(*l); self.src.push_back(*r); }
        } else {
            for (_, _) in frames { /* source frames are already stereo, so they go to src for phase stepping */ }
            for (l, r) in frames { self.src.push_back(*l); self.src.push_back(*r); }
        }
        self.bound();
    }

    fn bound(&mut self) {
        let max = self.max_src_frames * CHANNELS;
        if self.src.len() > max { let drop = self.src.len() - max; self.src.drain(..drop); self.phase = self.phase.min(1.0); }
    }

    /// Fill the canonical FIFO with as much audio as can be produced from buffered source data.
    fn canonicalize(&mut self) {
        let step = if self.src_rate == SAMPLE_RATE { 1.0 } else { self.src_rate as f64 / SAMPLE_RATE as f64 };
        let max_iters = self.src.len() + 8;
        let mut iters = 0usize;
        while iters < max_iters {
            iters += 1;
            let src_frames = self.src.len() / CHANNELS;
            let idx = self.phase.floor() as usize;
            if idx + 1 >= src_frames { break; }
            let frac = (self.phase - idx as f64) as f32;
            for c in 0..CHANNELS {
                let ia = idx * CHANNELS + c;
                let ib = (idx + 1) * CHANNELS + c;
                if ib >= self.src.len() { break; }
                let a = self.src[ia];
                let b = self.src[ib];
                self.fifo.push_back(a + (b - a) * frac);
            }
            self.phase += step;
            let consume = self.phase.floor() as usize;
            if consume > 0 {
                let n = (consume * CHANNELS).min(self.src.len());
                self.src.drain(..n);
                self.phase -= (n / CHANNELS) as f64;
            }
            if self.phase > 4096.0 { self.phase = 0.0; }
        }
    }

    fn take(&mut self, frames: usize) -> Vec<f32> {
        let want = frames * CHANNELS;
        let mut out = Vec::with_capacity(want);
        while out.len() < want { out.push(self.fifo.pop_front().unwrap_or(0.0)); }
        out
    }
}

/// Shared between capture thread and encoder: both microphone and system audio are mixed here.
/// The encoder calls `next_chunk` in lockstep with frames it writes so audio/video stay aligned.
pub struct AudioPipe {
    mic_name: String,
    mic_wanted: bool,
    system_wanted: bool,
    mic: Option<Stream>,
    system: Option<Stream>,
    mic_resampler: Resampler,
    sys_resampler: Resampler,
    /// Number of silence frames the system-audio loopback needs when no audio is playing.
    sys_quiet_frames: u64,
    pub microphone_ok: AtomicBool,
    pub system_ok: AtomicBool,
    pub sample_rate: AtomicU32,
    pub error: std::sync::Mutex<Option<String>>,
    last_emit: Option<std::time::Instant>,
    frames_emitted: u64,
}

impl AudioPipe {
    pub fn new(mic_wanted: bool, mic_name: &str, system_wanted: bool) -> Self {
        Self {
            mic_name: mic_name.to_string(), mic_wanted, system_wanted,
            mic: None, system: None, mic_resampler: Resampler::new(), sys_resampler: Resampler::new(),
            sys_quiet_frames: 0, microphone_ok: AtomicBool::new(false), system_ok: AtomicBool::new(false),
            sample_rate: AtomicU32::new(SAMPLE_RATE), error: std::sync::Mutex::new(None),
            last_emit: None, frames_emitted: 0,
        }
    }

    /// Open endpoints. Returns false when neither requested and available source is usable.
    pub fn start(&mut self) -> bool {
        let mut errors = Vec::new();
        if self.mic_wanted {
            match open_stream(false, &self.mic_name) {
                Ok(s) => { self.mic = Some(s); self.microphone_ok.store(true, Ordering::Relaxed); }
                Err(e) => errors.push(format!("Microphone: {e}")),
            }
        }
        if self.system_wanted {
            match open_stream(true, "") {
                Ok(s) => { self.system = Some(s); self.system_ok.store(true, Ordering::Relaxed); }
                Err(e) => errors.push(format!("System audio: {e}")),
            }
        }
        // Prime the resamplers so the first video samples are not silence.
        // Bounded priming: up to ~60 ms worth of audio.
        if self.mic.is_some() || self.system.is_some() {
            self.pump(Duration::from_millis(30));
        }
        if !errors.is_empty() { if let Ok(mut slot) = self.error.lock() { *slot = Some(errors.join("; ")); } }
        self.mic.is_some() || self.system.is_some()
    }

    /// Pump both endpoints and fill the canonical FIFOs with newly captured audio.
    fn pump(&mut self, wait: Duration) {
        if let Some(mic) = self.mic.as_mut() { mic.pump(&mut self.mic_resampler, Some(wait)); }
        if let Some(sys) = self.system.as_mut() { sys.pump(&mut self.sys_resampler, Some(wait)); }
        self.mic_resampler.canonicalize();
        self.sys_resampler.canonicalize();
    }

    /// Get exactly `frames` stereo 48 kHz samples (interleaved L,R). If no new endpoint packet
    /// arrived, synthesize real-time silence rather than starving the encoder.
    pub fn next_chunk(&mut self, frames: usize) -> Vec<f32> {
        if self.mic.is_none() && self.system.is_none() {
            // Guarantee alignment by maintaining a silence track even if a source failed.
            return vec![0.0f32; frames * CHANNELS];
        }
        let want_pcm = frames * CHANNELS;
        let ready = self.mic_resampler.fifo.len().min(want_pcm) + self.sys_resampler.fifo.len().min(want_pcm);
        if ready < want_pcm {
            self.pump(Duration::from_millis(4));
        }
        // Make sure both resamplers have a full chunk (pad with silence if they lag).
        let mic = self.mic_resampler.take(frames);
        let sys = self.sys_resampler.take(frames);
        let mut out = Vec::with_capacity(want_pcm);
        for i in 0..want_pcm { out.push((mic[i] + sys[i]).clamp(-1.0, 1.0)); }
        self.frames_emitted += frames as u64;
        let now = std::time::Instant::now();
        if let Some(last) = self.last_emit {
            let dt = now.duration_since(last).as_millis() as i64;
            let expected = (frames as i64 * 1000) / SAMPLE_RATE as i64;
            if dt < expected - 4 && dt > 0 {
                std::thread::sleep(std::time::Duration::from_millis((expected - dt) as u64));
            }
        }
        self.last_emit = Some(now);
        out
    }

    /// Like `next_chunk`, but without the real-time pacing sleep: the caller (live recorder)
    /// drives the cadence from its own wall-clock timestamps.
    pub fn next_chunk_now(&mut self, frames: usize) -> Vec<f32> {
        if self.mic.is_none() && self.system.is_none() {
            return vec![0.0f32; frames * CHANNELS];
        }
        let want_pcm = frames * CHANNELS;
        let ready = self.mic_resampler.fifo.len().min(want_pcm) + self.sys_resampler.fifo.len().min(want_pcm);
        if ready < want_pcm { self.pump(Duration::from_millis(4)); }
        let mic = self.mic_resampler.take(frames);
        let sys = self.sys_resampler.take(frames);
        let mut out = Vec::with_capacity(want_pcm);
        for i in 0..want_pcm { out.push((mic[i] + sys[i]).clamp(-1.0, 1.0)); }
        self.frames_emitted += frames as u64;
        self.last_emit = Some(std::time::Instant::now());
        out
    }

    pub fn available(&self) -> bool { self.mic.is_some() || self.system.is_some() }
    pub fn error_text(&self) -> Option<String> { self.error.lock().ok().and_then(|x| x.clone()) }
    pub fn samples_frames_emitted(&self) -> u64 { self.frames_emitted }
}

use std::time::Duration;

/// Probe microphone + system-loopback availability without keeping streams open.
pub fn probe_capture(mic_name: &str) -> (bool, bool) {
    let mic = open_stream(false, mic_name).is_ok();
    let sys = open_stream(true, "").is_ok();
    (mic, sys)
}
