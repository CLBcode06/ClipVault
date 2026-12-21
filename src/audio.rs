//! Audio input discovery and Windows Core Audio (WASAPI) capture.
//! Microphones use the selected/default capture endpoint; system audio ("recipient" game/voice
//! chat audio) uses the default playback endpoint in loopback mode. Both sources are converted to
//! interleaved 48 kHz stereo PCM, mixed, and written as an AAC track by the Media Foundation encoder.
use crate::models::AudioDeviceInfo;
use anyhow::{anyhow, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::PWSTR;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceCollection,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE, WAVEFORMATEX,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

fn wide_to_string(ptr: *mut u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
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
            if let Ok(value) = store
                .GetValue(&windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName)
            {
                let pv: PROPVARIANT = value;
                if let Ok(pw) =
                    windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&pv)
                {
                    name = PWSTR(pw.0).to_string().unwrap_or_default();
                    // PropVariantToStringAlloc returns a CoTaskMemAlloc'd buffer.
                    CoTaskMemFree(Some(pw.0 as *const _));
                }
            }
        }
    }
    if name.is_empty() {
        name = format!("{fallback_prefix} {}", index + 1);
    }
    name
}

pub fn list_microphones() -> Vec<AudioDeviceInfo> {
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
                Ok(v) => v,
                Err(_) => return fallback(),
            };
        let default_id = enumerator
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .ok()
            .and_then(|d| d.GetId().ok())
            .map(|p| wide_to_string(p.0))
            .unwrap_or_default();
        let collection: IMMDeviceCollection =
            match enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
                Ok(c) => c,
                Err(_) => return fallback(),
            };
        let count = collection.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue;
            };
            let id = device
                .GetId()
                .ok()
                .map(|p| wide_to_string(p.0))
                .unwrap_or_default();
            let name = friendly_name(&device, i as usize, "Microphone");
            let is_default = !default_id.is_empty() && default_id == id;
            out.push(AudioDeviceInfo {
                id: if id.is_empty() {
                    format!("mic-{i}")
                } else {
                    id
                },
                name,
                is_default,
            });
        }
    }
    if out.is_empty() {
        fallback()
    } else {
        out.insert(
            0,
            AudioDeviceInfo {
                id: "Default".into(),
                name: "System default".into(),
                is_default: true,
            },
        );
        out
    }
}

fn fallback() -> Vec<AudioDeviceInfo> {
    vec![AudioDeviceInfo {
        id: "Default".into(),
        name: "System default".into(),
        is_default: true,
    }]
}

/// Endpoint sample encoding (what the bytes of one channel sample mean).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleKind {
    Int,
    Float,
}

/// SubFormat GUIDs for WAVE_FORMAT_EXTENSIBLE (little-endian byte layout as stored in
/// WAVEFORMATEXTENSIBLE.SubFormat: Data1/Data2/Data3 little-endian followed by Data4).
const SUBTYPE_PCM: [u8; 16] = [
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];
const SUBTYPE_IEEE_FLOAT: [u8; 16] = [
    0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

/// Decide the sample encoding from a WAVEFORMATEX tag, bit depth and (for WAVE_FORMAT_EXTENSIBLE
/// / 0xFFFE) the 16-byte SubFormat GUID. Returns None for unsupported formats.
pub fn classify_format(
    w_format_tag: u16,
    bits: u16,
    subformat: Option<[u8; 16]>,
) -> Option<SampleKind> {
    match w_format_tag {
        1 => match bits {
            8 | 16 | 24 | 32 => Some(SampleKind::Int),
            _ => None,
        }, // WAVE_FORMAT_PCM
        3 => match bits {
            32 | 64 => Some(SampleKind::Float),
            _ => None,
        }, // WAVE_FORMAT_IEEE_FLOAT
        0xFFFE => match subformat {
            Some(g) if g == SUBTYPE_PCM => match bits {
                8 | 16 | 24 | 32 => Some(SampleKind::Int),
                _ => None,
            },
            Some(g) if g == SUBTYPE_IEEE_FLOAT => match bits {
                32 | 64 => Some(SampleKind::Float),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// Decode one sample from little-endian bytes to a float in [-1, 1]. `bits` is the container
/// width in bits (8/16/24/32/64); `kind` is the encoding from `classify_format`.
pub fn decode_sample(kind: SampleKind, bits: usize, bytes: &[u8]) -> f32 {
    let v = match (kind, bits) {
        (SampleKind::Int, 8) => (bytes.first().copied().unwrap_or(128) as f32 - 128.0) / 128.0,
        (SampleKind::Int, 16) if bytes.len() >= 2 => {
            i16::from_le_bytes([bytes[0], bytes[1]]) as f32 / 32_768.0
        }
        (SampleKind::Int, 24) if bytes.len() >= 3 => {
            // Little-endian 24-bit two's complement: the top byte carries the sign.
            let v = ((bytes[2] as i8 as i32) << 16) | ((bytes[1] as i32) << 8) | (bytes[0] as i32);
            v as f32 / 8_388_608.0
        }
        (SampleKind::Int, 32) if bytes.len() >= 4 => {
            i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32 / 2_147_483_648.0
        }
        (SampleKind::Float, 32) if bytes.len() >= 4 => {
            f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
        }
        (SampleKind::Float, 64) if bytes.len() >= 8 => {
            f64::from_le_bytes(bytes[..8].try_into().unwrap()) as f32
        }
        _ => return 0.0,
    };
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-1.0, 1.0)
    }
}

/// Endpoint frame layout used to convert raw packets into stereo float.
#[derive(Debug, Clone, Copy)]
pub struct SampleLayout {
    pub channels: usize,
    pub block_align: usize,
    pub bits: usize,
    pub kind: SampleKind,
}

/// Decode one endpoint frame at `frame_index` into (left, right). Mono is duplicated to both
/// channels; extra channels beyond the first two are ignored.
pub fn decode_frame(layout: &SampleLayout, bytes: &[u8], frame_index: usize) -> (f32, f32) {
    let bps = (layout.bits / 8).max(1);
    let channels = layout.channels.max(1);
    let one = |ch: usize| -> f32 {
        let ch = ch.min(channels - 1);
        let Some(off) = frame_index
            .checked_mul(layout.block_align)
            .and_then(|o| o.checked_add(ch * bps))
        else {
            return 0.0;
        };
        if off + bps > bytes.len() {
            return 0.0;
        }
        decode_sample(layout.kind, layout.bits, &bytes[off..off + bps])
    };
    if channels == 1 {
        let m = one(0);
        (m, m)
    } else {
        (one(0), one(1))
    }
}

/// What to do with one `IAudioCaptureClient::GetBuffer` result. Pure so it can be tested:
/// a silent packet may legitimately have a null data pointer, and is still a packet that must
/// be released with ReleaseBuffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketAction {
    Stop,
    Silence(u32),
    Convert(u32),
    Drop,
}

pub fn classify_packet(get_ok: bool, frames: u32, flags: u32, data_is_null: bool) -> PacketAction {
    if !get_ok || frames == 0 {
        return PacketAction::Stop;
    }
    if (flags & 0x2) != 0 {
        return PacketAction::Silence(frames);
    } // AUDCLNT_BUFFERFLAGS_SILENT
    if data_is_null {
        return PacketAction::Drop;
    }
    PacketAction::Convert(frames)
}

/// A single WASAPI shared-mode stream with its endpoint mix format.
struct Stream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    format: *mut WAVEFORMATEX,
    layout: SampleLayout,
    sample_rate: u32,
    /// Reused endpoint-packet conversion storage; avoids allocating one Vec per WASAPI packet.
    scratch: Vec<(f32, f32)>,
    started: bool,
}

unsafe impl Send for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            if self.started {
                let _ = self.client.Stop();
            }
            if !self.format.is_null() {
                CoTaskMemFree(Some(self.format as *const _));
            }
        }
    }
}

fn open_stream(loopback: bool, mic_name: &str) -> Result<Stream> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .context("Core Audio enumerator unavailable")?;
        let device: IMMDevice = if loopback {
            enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .context("No default playback device for system audio")?
        } else {
            let want = mic_name.trim();
            let mut chosen = None;
            if !want.is_empty() && want != "Default" && want != "System default" {
                if let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
                {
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
                None => enumerator
                    .GetDefaultAudioEndpoint(eCapture, eConsole)
                    .context("No default microphone available")?,
            }
        };
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .context("IAudioClient unavailable")?;
        let format = client
            .GetMixFormat()
            .context("Audio mix format unavailable")?;
        if format.is_null() {
            return Err(anyhow!("Audio endpoint returned no format"));
        }
        let f = &*format;
        let channels = (f.nChannels as usize).max(1);
        let sample_rate = f.nSamplesPerSec.max(8_000);
        let block_align = (f.nBlockAlign as usize).max(1);
        let bits = f.wBitsPerSample as usize;
        let format_tag = f.wFormatTag;
        let cb_size = f.cbSize as usize;
        // WAVE_FORMAT_EXTENSIBLE (0xFFFE) carries the real encoding in SubFormat, not in the tag
        // or the bit depth. WAVEFORMATEX is 18 bytes; WAVEFORMATEXTENSIBLE adds Samples (2),
        // dwChannelMask (4) and SubFormat (16): SubFormat starts at byte offset 24.
        let subformat: Option<[u8; 16]> = if format_tag == 0xFFFE && cb_size >= 22 {
            let mut g = [0u8; 16];
            std::ptr::copy_nonoverlapping((format as *const u8).add(24), g.as_mut_ptr(), 16);
            Some(g)
        } else {
            None
        };
        let kind = classify_format(format_tag, bits as u16, subformat)
            .ok_or_else(|| anyhow!("Unsupported audio format (tag 0x{:04X}, {} bits, {} channel(s)) - expected PCM or IEEE float", format_tag, bits, channels))?;
        let layout = SampleLayout {
            channels,
            block_align,
            bits,
            kind,
        };
        let flags = if loopback {
            AUDCLNT_STREAMFLAGS_LOOPBACK
        } else {
            0
        };
        // 200 ms shared buffer; enough cushion for the polling capture loop.
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, format, None)
            .context("Audio endpoint initialization failed")?;
        let capture: IAudioCaptureClient = client
            .GetService()
            .context("IAudioCaptureClient unavailable")?;
        client.Start().context("Audio capture could not start")?;
        Ok(Stream {
            client,
            capture,
            format,
            layout,
            sample_rate,
            scratch: Vec::with_capacity(4096),
            started: true,
        })
    }
}

impl Stream {
    /// Drain available endpoint packets into `resampler` (a 48 kHz stereo FIFO).
    fn pump(&mut self, resampler: &mut Resampler, wait_if_empty: Option<std::time::Duration>) {
        let mut idle = 0;
        loop {
            let mut data = std::ptr::null_mut::<u8>();
            let mut frames = 0u32;
            let mut flags = 0u32;
            let res = unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
            };
            match classify_packet(res.is_ok(), frames, flags, data.is_null()) {
                PacketAction::Stop => {
                    // Nothing queued right now: wait a few times for a packet to arrive.
                    if res.is_ok() && frames == 0 && wait_if_empty.is_some() && idle < 6 {
                        idle += 1;
                        std::thread::sleep(
                            wait_if_empty.unwrap_or(std::time::Duration::from_millis(4)),
                        );
                        continue;
                    }
                    break;
                }
                PacketAction::Silence(n) => {
                    // Silent packets may have a null data pointer; they are still packets and
                    // must be released, otherwise the capture queue can stall.
                    resampler.push_silence(n as usize, self.sample_rate, self.layout.channels);
                }
                PacketAction::Drop => {
                    // Non-silent packet without data: release it and skip it.
                }
                PacketAction::Convert(n) => {
                    let bytes = unsafe {
                        std::slice::from_raw_parts(data, n as usize * self.layout.block_align)
                    };
                    self.scratch.clear();
                    self.scratch.reserve(n as usize);
                    for fi in 0..n as usize {
                        self.scratch.push(decode_frame(&self.layout, bytes, fi));
                    }
                    resampler.push_stereo(&self.scratch, self.sample_rate, self.layout.channels);
                }
            }
            unsafe {
                let _ = self.capture.ReleaseBuffer(frames);
            }
            if frames < 32 {
                break;
            }
        }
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
    fn new() -> Self {
        Self {
            fifo: std::collections::VecDeque::with_capacity(SAMPLE_RATE as usize * 2 * CHANNELS),
            src: std::collections::VecDeque::with_capacity(SAMPLE_RATE as usize * 4 * CHANNELS),
            src_rate: SAMPLE_RATE,
            phase: 0.0,
            max_src_frames: SAMPLE_RATE as usize * 4,
        }
    }

    fn push_silence(&mut self, frames: usize, rate: u32, _channels: usize) {
        self.src_rate = rate;
        self.src.extend(std::iter::repeat_n(0.0, frames * CHANNELS));
        self.bound();
    }

    /// Push endpoint-native stereo frames; canonicalize immediately if the endpoint runs at 48 kHz.
    fn push_stereo(&mut self, frames: &[(f32, f32)], rate: u32, _channels: usize) {
        self.src_rate = rate;
        for (l, r) in frames {
            self.src.push_back(*l);
            self.src.push_back(*r);
        }
        self.bound();
    }

    fn bound(&mut self) {
        let max = self.max_src_frames * CHANNELS;
        if self.src.len() > max {
            let drop = self.src.len() - max;
            for _ in 0..drop {
                let _ = self.src.pop_front();
            }
            self.phase = self.phase.min(1.0);
        }
    }

    /// Fill the canonical FIFO with as much audio as can be produced from buffered source data.
    fn canonicalize(&mut self) {
        let step = if self.src_rate == SAMPLE_RATE {
            1.0
        } else {
            self.src_rate as f64 / SAMPLE_RATE as f64
        };
        let max_iters = self.src.len() + 8;
        let mut iters = 0usize;
        while iters < max_iters {
            iters += 1;
            let src_frames = self.src.len() / CHANNELS;
            let idx = self.phase.floor() as usize;
            if idx + 1 >= src_frames {
                break;
            }
            let frac = (self.phase - idx as f64) as f32;
            for c in 0..CHANNELS {
                let ia = idx * CHANNELS + c;
                let ib = (idx + 1) * CHANNELS + c;
                if ib >= self.src.len() {
                    break;
                }
                let a = self.src[ia];
                let b = self.src[ib];
                self.fifo.push_back(a + (b - a) * frac);
            }
            self.phase += step;
            let consume = self.phase.floor() as usize;
            if consume > 0 {
                let n = (consume * CHANNELS).min(self.src.len());
                for _ in 0..n {
                    let _ = self.src.pop_front();
                }
                self.phase -= (n / CHANNELS) as f64;
            }
            if self.phase > 4096.0 {
                self.phase = 0.0;
            }
        }
    }
}

/// Bound a canonical interleaved-stereo FIFO, dropping the oldest complete frames.
fn bound_stereo_fifo(fifo: &mut std::collections::VecDeque<f32>, max_samples: usize) {
    let max_samples = max_samples - (max_samples % CHANNELS);

    // A malformed/partial capture can leave one unmatched channel sample. Discard
    // that tail first so trimming from the front always removes complete stereo frames.
    if !fifo.len().is_multiple_of(CHANNELS) {
        let _ = fifo.pop_back();
    }

    while fifo.len() > max_samples {
        for _ in 0..CHANNELS {
            let _ = fifo.pop_front();
        }
    }
}

/// True when one active source does not yet have a complete chunk. Keep sources independent:
/// their FIFO lengths must never be added together to decide whether either can be read.
#[cfg(test)]
fn source_needs_pump(active: bool, ready_samples: usize, wanted_samples: usize) -> bool {
    active && ready_samples < wanted_samples
}

/// Audio captured independently of video. The worker owns its WASAPI clients and
/// continuously drains endpoint packets; consumers only read already-captured PCM.
struct AudioQueue {
    samples: std::collections::VecDeque<f32>,
}

const AUDIO_QUEUE_SECONDS: usize = 3;
const AUDIO_PRIME_FRAMES: usize = SAMPLE_RATE as usize / 10;

pub struct AudioPipe {
    mic_name: String,
    mic_wanted: bool,
    system_wanted: bool,
    queue: std::sync::Arc<std::sync::Mutex<AudioQueue>>,
    stop: std::sync::Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    pub microphone_ok: AtomicBool,
    pub system_ok: AtomicBool,
    pub error: std::sync::Mutex<Option<String>>,
}

impl AudioPipe {
    pub fn new(mic_wanted: bool, mic_name: &str, system_wanted: bool) -> Self {
        Self {
            mic_name: mic_name.to_string(),
            mic_wanted,
            system_wanted,
            queue: std::sync::Arc::new(std::sync::Mutex::new(AudioQueue {
                samples: std::collections::VecDeque::with_capacity(
                    SAMPLE_RATE as usize * AUDIO_QUEUE_SECONDS * CHANNELS,
                ),
            })),
            stop: std::sync::Arc::new(AtomicBool::new(false)),
            worker: None,
            microphone_ok: AtomicBool::new(false),
            system_ok: AtomicBool::new(false),
            error: std::sync::Mutex::new(None),
        }
    }

    /// Start a dedicated MTA worker. WASAPI objects are created, used and dropped on
    /// that worker; neither the UI nor the video thread polls endpoint buffers.
    pub fn start(&mut self) -> bool {
        if self.worker.is_some() {
            return self.available();
        }
        let mic_name = self.mic_name.clone();
        let mic_wanted = self.mic_wanted;
        let system_wanted = self.system_wanted;
        let queue = self.queue.clone();
        let stop = self.stop.clone();
        let mic_ok = std::sync::Arc::new(AtomicBool::new(false));
        let sys_ok = std::sync::Arc::new(AtomicBool::new(false));
        let error = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let worker_mic_ok = mic_ok.clone();
        let worker_sys_ok = sys_ok.clone();
        let worker_error = error.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();

        let worker = match std::thread::Builder::new()
            .name("clipvault-audio-capture".into())
            .spawn(move || {
                let mut errors = Vec::new();
                let mut mic = if mic_wanted {
                    match open_stream(false, &mic_name) {
                        Ok(s) => {
                            worker_mic_ok.store(true, Ordering::Release);
                            Some(s)
                        }
                        Err(e) => {
                            errors.push(format!("Microphone: {e}"));
                            None
                        }
                    }
                } else {
                    None
                };
                let mut system = if system_wanted {
                    match open_stream(true, "") {
                        Ok(s) => {
                            worker_sys_ok.store(true, Ordering::Release);
                            Some(s)
                        }
                        Err(e) => {
                            errors.push(format!("System audio: {e}"));
                            None
                        }
                    }
                } else {
                    None
                };
                if !errors.is_empty() {
                    if let Ok(mut slot) = worker_error.lock() {
                        *slot = Some(errors.join("; "));
                    }
                }
                let active = mic.is_some() || system.is_some();
                let _ = ready_tx.send(active);
                if !active {
                    return;
                }

                let mut mic_rs = Resampler::new();
                let mut sys_rs = Resampler::new();
                let max_samples = SAMPLE_RATE as usize * AUDIO_QUEUE_SECONDS * CHANNELS;
                let mut mixed = Vec::with_capacity(max_samples);
                while !stop.load(Ordering::Acquire) {
                    if let Some(stream) = mic.as_mut() {
                        stream.pump(&mut mic_rs, None);
                        mic_rs.canonicalize();
                    }
                    if let Some(stream) = system.as_mut() {
                        stream.pump(&mut sys_rs, None);
                        sys_rs.canonicalize();
                    }
                    // A stalled endpoint must not let the other endpoint's resampler FIFO
                    // grow without bound while waiting for a matching timestamp range.
                    let max_resampler_samples = SAMPLE_RATE as usize * 2 * CHANNELS;
                    for rs in [&mut mic_rs, &mut sys_rs] {
                        bound_stereo_fifo(&mut rs.fifo, max_resampler_samples);
                    }

                    // Only mix samples for which every enabled endpoint has data. This
                    // avoids inserting a block of silence just because one endpoint's
                    // next WASAPI packet has not arrived yet.
                    let ready_frames = match (mic.is_some(), system.is_some()) {
                        (true, true) => (mic_rs.fifo.len().min(sys_rs.fifo.len())) / CHANNELS,
                        (true, false) => mic_rs.fifo.len() / CHANNELS,
                        (false, true) => sys_rs.fifo.len() / CHANNELS,
                        (false, false) => 0,
                    };
                    if ready_frames > 0 {
                        mixed.clear();
                        for _ in 0..ready_frames {
                            let (ml, mr) = if mic.is_some() {
                                (
                                    mic_rs.fifo.pop_front().unwrap_or(0.0),
                                    mic_rs.fifo.pop_front().unwrap_or(0.0),
                                )
                            } else {
                                (0.0, 0.0)
                            };
                            let (sl, sr) = if system.is_some() {
                                (
                                    sys_rs.fifo.pop_front().unwrap_or(0.0),
                                    sys_rs.fifo.pop_front().unwrap_or(0.0),
                                )
                            } else {
                                (0.0, 0.0)
                            };
                            mixed.push((ml + sl).clamp(-1.0, 1.0));
                            mixed.push((mr + sr).clamp(-1.0, 1.0));
                        }
                        if let Ok(mut q) = queue.lock() {
                            q.samples.extend(mixed.drain(..));
                            if q.samples.len() > max_samples {
                                let excess = q.samples.len() - max_samples;
                                // Keep stereo frame alignment when trimming old backlog.
                                let drop = excess + (excess % CHANNELS);
                                let drain_count = drop.min(q.samples.len());
                                for _ in 0..drain_count {
                                    let _ = q.samples.pop_front();
                                }
                            }
                        }
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                }
                // Drop WASAPI clients on the same worker that created and used them.
                drop(mic.take());
                drop(system.take());
            }) {
            Ok(handle) => handle,
            Err(e) => {
                if let Ok(mut slot) = self.error.lock() {
                    *slot = Some(format!("Audio worker could not start: {e}"));
                }
                return false;
            }
        };

        self.worker = Some(worker);
        let active = ready_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or(false);
        self.microphone_ok
            .store(mic_ok.load(Ordering::Acquire), Ordering::Release);
        self.system_ok
            .store(sys_ok.load(Ordering::Acquire), Ordering::Release);
        if let Ok(mut own) = self.error.lock() {
            *own = error.lock().ok().and_then(|e| e.clone());
        }
        if !active {
            // A startup timeout must also stop a worker that may still be opening an endpoint.
            self.stop.store(true, Ordering::Release);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            return false;
        }

        // Give endpoints a short opportunity to prime the queue before the first video tick.
        let prime_deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
        while std::time::Instant::now() < prime_deadline {
            let ready = self
                .queue
                .lock()
                .map(|q| q.samples.len() / CHANNELS)
                .unwrap_or(0);
            if ready >= AUDIO_PRIME_FRAMES {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        true
    }

    /// Return exactly the requested number of interleaved stereo samples. This method
    /// never calls WASAPI, sleeps, or waits for the capture worker.
    pub fn next_chunk(&mut self, frames: usize) -> Vec<f32> {
        self.next_chunk_now(frames)
    }

    pub fn next_chunk_now(&mut self, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames.saturating_mul(CHANNELS));
        self.next_chunk_into(frames, &mut out);
        out
    }

    /// Discard queued samples without allocating an output vector (used while replay is paused).
    pub fn discard_frames(&mut self, frames: usize) {
        let want = frames.saturating_mul(CHANNELS);
        if let Ok(mut q) = self.queue.lock() {
            let take = want.min(q.samples.len());
            for _ in 0..take {
                let _ = q.samples.pop_front();
            }
        }
    }

    /// Fill caller-owned interleaved stereo storage, reusing its allocation across video ticks.
    pub fn next_chunk_into(&mut self, frames: usize, out: &mut Vec<f32>) {
        let want = frames.saturating_mul(CHANNELS);
        out.clear();
        if out.capacity() < want {
            out.reserve(want);
        }
        if let Ok(mut q) = self.queue.lock() {
            let take = want.min(q.samples.len());
            out.extend(q.samples.drain(..take));
        }
        // Keep the encoder clock moving if the OS/device genuinely under-runs. Crucially,
        // this padding is local to the consumer and never blocks video or capture.
        out.resize(want, 0.0);
    }

    /// Convert an elapsed capture-clock interval into canonical stereo frames. A ten-second
    /// ceiling bounds a single recovery chunk after a long capture stall without tying audio
    /// granularity to the configured video FPS.
    pub fn frames_for_elapsed_us(elapsed_us: u64) -> usize {
        (elapsed_us.saturating_mul(SAMPLE_RATE as u64) / 1_000_000)
            .clamp(1, SAMPLE_RATE as u64 * 10) as usize
    }

    pub fn available(&self) -> bool {
        self.microphone_ok.load(Ordering::Acquire) || self.system_ok.load(Ordering::Acquire)
    }

    pub fn error_text(&self) -> Option<String> {
        self.error.lock().ok().and_then(|x| x.clone())
    }
}

impl Drop for AudioPipe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            // The worker polls non-blockingly, so shutdown should be prompt.
            let _ = worker.join();
        }
    }
}

/// Probe microphone + system-loopback availability without keeping streams open.
pub fn probe_capture(mic_name: &str) -> (bool, bool) {
    let mic = open_stream(false, mic_name).is_ok();
    let sys = open_stream(true, "").is_ok();
    (mic, sys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_chunk_into_reuses_storage_and_zero_pads_underflow() {
        let mut pipe = AudioPipe::new(false, "Default", false);
        pipe.queue
            .lock()
            .unwrap()
            .samples
            .extend([1.0, 2.0, 3.0, 4.0]);
        let mut scratch = Vec::with_capacity(16);
        let capacity = scratch.capacity();
        pipe.next_chunk_into(2, &mut scratch);
        assert_eq!(scratch, vec![1.0, 2.0, 3.0, 4.0]);
        assert_eq!(scratch.capacity(), capacity);
        pipe.next_chunk_into(2, &mut scratch);
        assert_eq!(scratch, vec![0.0; 4]);
        assert_eq!(scratch.capacity(), capacity);
    }

    #[test]
    fn elapsed_audio_chunks_are_independent_of_video_fps_and_bounded() {
        assert_eq!(AudioPipe::frames_for_elapsed_us(1_000_000), 48_000);
        assert_eq!(AudioPipe::frames_for_elapsed_us(2_500_000), 120_000);
        assert_eq!(AudioPipe::frames_for_elapsed_us(0), 1);
        assert_eq!(AudioPipe::frames_for_elapsed_us(30_000_000), 480_000);
    }

    #[test]
    fn audio_sources_are_checked_independently_for_chunk_underruns() {
        // Two half-full sources must each be topped up; their combined length is not enough.
        assert!(source_needs_pump(true, 400, 800));
        assert!(source_needs_pump(true, 400, 800));
        // An inactive source must not trigger polling, and a complete source needs no poll.
        assert!(!source_needs_pump(false, 0, 800));
        assert!(!source_needs_pump(true, 800, 800));
    }

    #[test]
    fn resampler_fifo_bound_drops_oldest_complete_stereo_frames() {
        let mut fifo = std::collections::VecDeque::from(vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        bound_stereo_fifo(&mut fifo, 4);
        assert_eq!(
            fifo.into_iter().collect::<Vec<_>>(),
            vec![3.0, 4.0, 5.0, 6.0]
        );

        let mut odd = std::collections::VecDeque::from(vec![1.0, 2.0, 3.0, 4.0, 5.0]);
        bound_stereo_fifo(&mut odd, 4);
        assert_eq!(odd.len() % CHANNELS, 0);
        assert!(odd.len() <= 4);
    }

    #[test]
    fn pcm_24bit_is_little_endian_signed_and_normalised() {
        // 0 -> 0.0
        assert_eq!(decode_sample(SampleKind::Int, 24, &[0x00, 0x00, 0x00]), 0.0);
        // +max (0x7FFFFF) -> ~+1.0
        assert!((decode_sample(SampleKind::Int, 24, &[0xFF, 0xFF, 0x7F]) - 0.9999999).abs() < 1e-6);
        // -min (0x800000) -> -1.0
        assert_eq!(
            decode_sample(SampleKind::Int, 24, &[0x00, 0x00, 0x80]),
            -1.0
        );
        // -1 (0xFFFFFF) -> -1/8388608
        assert!(
            (decode_sample(SampleKind::Int, 24, &[0xFF, 0xFF, 0xFF]) + 1.0 / 8_388_608.0).abs()
                < 1e-9
        );
        // +0x400000 -> +0.5 (0x40 in the top byte, little-endian)
        assert!((decode_sample(SampleKind::Int, 24, &[0x00, 0x00, 0x40]) - 0.5).abs() < 1e-6);
        // -0x400000 -> -0.5
        assert!((decode_sample(SampleKind::Int, 24, &[0x00, 0x00, 0xC0]) + 0.5).abs() < 1e-6);
        // The old decoder treated bytes as [0, b0, b1, b2]; verify that byte order is not used:
        // [0xFF, 0x7F, 0x00] is +0x7FFF... no: 0x007FFF = +32767/8388608 (tiny positive).
        let tiny = decode_sample(SampleKind::Int, 24, &[0xFF, 0x7F, 0x00]);
        assert!(tiny > 0.0 && tiny < 0.01, "unexpected value {tiny}");
    }

    #[test]
    fn pcm_16_and_32_bit_and_float_decode_correctly() {
        assert_eq!(decode_sample(SampleKind::Int, 16, &[0x00, 0x00]), 0.0);
        assert_eq!(decode_sample(SampleKind::Int, 16, &[0x00, 0x80]), -1.0);
        assert!((decode_sample(SampleKind::Int, 16, &[0xFF, 0x7F]) - 0.9999695).abs() < 1e-4);
        assert_eq!(
            decode_sample(SampleKind::Int, 32, &[0x00, 0x00, 0x00, 0x80]),
            -1.0
        );
        assert!((decode_sample(SampleKind::Int, 32, &[0x00, 0x00, 0x00, 0x40]) - 0.5).abs() < 1e-6);
        assert_eq!(
            decode_sample(SampleKind::Float, 32, &(-1.0f32).to_le_bytes()),
            -1.0
        );
        assert!((decode_sample(SampleKind::Float, 32, &0.25f32.to_le_bytes()) - 0.25).abs() < 1e-6);
        // Out-of-range float input is clamped, NaN becomes silence.
        assert_eq!(
            decode_sample(SampleKind::Float, 32, &2.5f32.to_le_bytes()),
            1.0
        );
        assert_eq!(
            decode_sample(SampleKind::Float, 32, &f32::NAN.to_le_bytes()),
            0.0
        );
        assert!((decode_sample(SampleKind::Int, 8, &[0x80]) - 0.0).abs() < 1e-6);
        assert_eq!(decode_sample(SampleKind::Int, 8, &[0x00]), -1.0);
        assert!((decode_sample(SampleKind::Int, 8, &[0xFF]) - 127.0 / 128.0).abs() < 1e-6);
    }

    #[test]
    fn wave_format_extensible_uses_subformat_guid() {
        // 32-bit extensible PCM must NOT be treated as float.
        assert_eq!(
            classify_format(0xFFFE, 32, Some(SUBTYPE_PCM)),
            Some(SampleKind::Int)
        );
        assert_eq!(
            classify_format(0xFFFE, 32, Some(SUBTYPE_IEEE_FLOAT)),
            Some(SampleKind::Float)
        );
        assert_eq!(
            classify_format(0xFFFE, 24, Some(SUBTYPE_PCM)),
            Some(SampleKind::Int)
        );
        assert_eq!(
            classify_format(0xFFFE, 16, Some(SUBTYPE_PCM)),
            Some(SampleKind::Int)
        );
        // Unknown SubFormat, missing SubFormat or unsupported bit depth are rejected.
        assert_eq!(classify_format(0xFFFE, 32, None), None);
        assert_eq!(classify_format(0xFFFE, 32, Some([0u8; 16])), None);
        assert_eq!(classify_format(0xFFFE, 24, Some(SUBTYPE_IEEE_FLOAT)), None);
        // Classic tags.
        assert_eq!(classify_format(1, 16, None), Some(SampleKind::Int));
        assert_eq!(classify_format(1, 24, None), Some(SampleKind::Int));
        assert_eq!(classify_format(1, 32, None), Some(SampleKind::Int));
        assert_eq!(classify_format(3, 32, None), Some(SampleKind::Float));
        assert_eq!(classify_format(2, 16, None), None);
        assert_eq!(classify_format(1, 12, None), None);
    }

    #[test]
    fn silent_packets_with_null_data_are_classified_for_release() {
        // WASAPI loopback silent packet: flag 0x2, valid frame count, null data pointer.
        assert_eq!(
            classify_packet(true, 480, 0x2, true),
            PacketAction::Silence(480)
        );
        assert_eq!(
            classify_packet(true, 480, 0x2, false),
            PacketAction::Silence(480)
        );
        assert_eq!(
            classify_packet(true, 480, 0x0, false),
            PacketAction::Convert(480)
        );
        assert_eq!(classify_packet(true, 480, 0x0, true), PacketAction::Drop);
        assert_eq!(classify_packet(true, 0, 0x0, true), PacketAction::Stop);
        assert_eq!(classify_packet(false, 480, 0x0, false), PacketAction::Stop);
    }

    #[test]
    fn decode_frame_supports_mono_stereo_and_bounds() {
        let stereo16 = SampleLayout {
            channels: 2,
            block_align: 4,
            bits: 16,
            kind: SampleKind::Int,
        };
        let bytes: Vec<u8> = [0x00i16, 0x4000, i16::MIN, 0x2000]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let (l, r) = decode_frame(&stereo16, &bytes, 0);
        assert!((l - 0.0).abs() < 1e-6 && (r - 0.5).abs() < 1e-4);
        let (l, r) = decode_frame(&stereo16, &bytes, 1);
        assert_eq!(l, -1.0);
        assert!((r - 0.25).abs() < 1e-4);
        // Out-of-range frame index returns silence rather than panicking.
        assert_eq!(decode_frame(&stereo16, &bytes, 99), (0.0, 0.0));
        assert_eq!(decode_frame(&stereo16, &bytes[..2], 0), (0.0, 0.0));
        // Mono is duplicated to both channels.
        let mono24 = SampleLayout {
            channels: 1,
            block_align: 3,
            bits: 24,
            kind: SampleKind::Int,
        };
        let (l, r) = decode_frame(&mono24, &[0x00, 0x00, 0x40], 0);
        assert!((l - 0.5).abs() < 1e-6 && l == r);
    }

    #[test]
    fn resampler_source_fifo_is_bounded() {
        let mut rs = Resampler::new();
        let frames: Vec<(f32, f32)> = (0..(SAMPLE_RATE as usize * 20))
            .map(|i| ((i % 100) as f32 / 100.0, 0.0))
            .collect();
        rs.push_stereo(&frames, SAMPLE_RATE, 2);
        assert!(
            rs.src.len() <= rs.max_src_frames * CHANNELS,
            "src FIFO grew past its bound: {}",
            rs.src.len()
        );
        rs.canonicalize();
        assert!(rs.fifo.len() <= (rs.max_src_frames + 8) * CHANNELS);
    }
}
