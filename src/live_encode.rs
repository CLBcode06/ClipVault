//! Continuous H.264/AAC encoding for the replay buffer (v0.3.0).
//!
//! Instead of storing JPEG frames and re-encoding them on F8, the replay loop encodes each
//! frame once with a hardware-first H.264 MFT (software H.264 is the explicit CPU fallback) and
//! stores finished access units in [`crate::replay_encoded::EncodedReplayBuffer`]. Saving a clip
//! is then a pure remux (copy the encoded samples into an MP4), keeping F8 fast. JPEG replay is
//! reserved for cases where continuous H.264 cannot be started or H.265 is explicitly selected.
//!
//! The encoder is deliberately long-lived: creating an MFT per frame would be far slower than
//! the JPEG path. It is recreated (and the ring cleared) when the capture target or its size
//! changes, because a stream cannot mix dimensions.
#![allow(dead_code)]

use crate::encoder::bgra_to_nv12;
use crate::replay_encoded::{EncodedAudio, EncodedSample};
use anyhow::{anyhow, Result};
use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};
use windows::core::{IUnknown, Interface, GUID, HRESULT};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncMPVGOPSize, IMFActivate, IMFDXGIDeviceManager, IMFMediaEvent,
    IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform, METransformDrainComplete,
    METransformHaveOutput, METransformNeedInput, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFCreateDXGIDeviceManager, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFMediaType_Audio, MFMediaType_Video, MFSampleExtension_CleanPoint, MFTEnumEx,
    MFT_FRIENDLY_NAME_Attribute, MFVideoFormat_H264, MFVideoFormat_NV12,
    MFVideoInterlace_Progressive, MFT_CATEGORY_AUDIO_ENCODER, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_FLAG_ALL, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MF_EVENT_FLAG_NO_WAIT,
    MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
    MF_LOW_LATENCY, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_LEVEL, MF_MT_MPEG2_PROFILE,
    MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_USER_DATA,
    MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_UI4};

fn pack_u32_pair(a: u32, b: u32) -> u64 {
    ((a as u64) << 32) | b as u64
}

/// Owns the COM activate array returned by `MFTEnumEx`: takes every activate object and frees
/// the array. The returned objects are released when the vector is dropped.
unsafe fn take_activates(activates: *mut Option<IMFActivate>, count: u32) -> Vec<IMFActivate> {
    let mut out = Vec::with_capacity(count as usize);
    if activates.is_null() {
        return out;
    }
    for i in 0..count as usize {
        let slot = activates.add(i);
        if let Some(value) = std::ptr::read(slot) {
            out.push(value);
        }
    }
    CoTaskMemFree(Some(activates as *const _));
    out
}

/// Enumeration attempts for [`try_mfts`], in priority order. Each entry carries the flags
/// passed to `MFTEnumEx` and whether transforms returned by those flags are hardware encoders.
/// The hardware attempt uses `MFT_ENUM_FLAG_HARDWARE` (plus sort/filter for preferred order),
/// not `MFT_ENUM_FLAG_SYNCMFT`, because Microsoft's software H.264 encoder is a sync MFT and
/// would otherwise win every "hardware first" lookup. The fallback explicitly excludes the
/// hardware flag so the reported hardware bit always matches the flags that selected the MFT.
fn enumeration_attempts(
    hardware_first: bool,
) -> [(windows::Win32::Media::MediaFoundation::MFT_ENUM_FLAG, bool); 2] {
    let software_all = MFT_ENUM_FLAG_ALL & !MFT_ENUM_FLAG_HARDWARE;
    if hardware_first {
        [
            (MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, true),
            (MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, false),
        ]
    } else {
        [
            (MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, false),
            (software_all, false),
        ]
    }
}

/// Read the friendly name attribute exposed by a Media Foundation activate object.
unsafe fn mft_friendly_name(activate: &IMFActivate) -> String {
    let Ok(len) = activate.GetStringLength(&MFT_FRIENDLY_NAME_Attribute) else {
        return "unknown".to_string();
    };
    if len == 0 {
        return "unknown".to_string();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let mut written = 0u32;
    match activate.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, Some(&mut written)) {
        Ok(()) => {
            let n = (written as usize).min(buf.len());
            let name = String::from_utf16_lossy(&buf[..n]);
            let name = name.trim_matches('\0').trim();
            if name.is_empty() {
                "unknown".to_string()
            } else {
                name.to_string()
            }
        }
        Err(_) => "unknown".to_string(),
    }
}

/// Enumerate MFTs for `category` matching the given input/output subtypes and try to configure
/// each candidate in priority order until `configure` succeeds. Hardware attempts are tried
/// before software attempts (when `hardware_first` is set), and the `hardware` bool passed to
/// `configure` reflects the flags that produced that candidate. A broken hardware MFT (for
/// example one whose driver cannot activate in the current session) does not prevent trying the
/// next hardware MFT or the software fallback.
unsafe fn try_mfts<T, F>(
    category: windows::core::GUID,
    major_in: windows::core::GUID,
    sub_in: windows::core::GUID,
    major_out: windows::core::GUID,
    sub_out: windows::core::GUID,
    hardware_first: bool,
    mut configure: F,
) -> Result<T>
where
    F: FnMut(&IMFActivate, bool) -> Result<T>,
{
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: major_in,
        guidSubtype: sub_in,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: major_out,
        guidSubtype: sub_out,
    };
    let mut last_error: Option<anyhow::Error> = None;
    for (flags, hardware) in enumeration_attempts(hardware_first) {
        let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        let hr = MFTEnumEx(
            category,
            flags,
            Some(&input),
            Some(&output),
            &mut activates,
            &mut count,
        );
        if hr.is_err() {
            if !activates.is_null() {
                CoTaskMemFree(Some(activates as *const _));
            }
            continue;
        }
        for activate in take_activates(activates, count) {
            let name = mft_friendly_name(&activate);
            match configure(&activate, hardware) {
                Ok(value) => return Ok(value),
                Err(e) => {
                    crate::log::warn(format!(
                        "Media Foundation candidate '{name}' ({}) failed activation/configuration: {e:#}; continuing encoder selection",
                        if hardware { "hardware" } else { "software" }
                    ));
                    last_error = Some(e);
                }
            }
        }
    }
    Err(last_error
        .unwrap_or_else(|| anyhow!("No Media Foundation transform found for this format")))
}

fn get_sequence_header(transform: &IMFTransform) -> Vec<u8> {
    unsafe {
        let Ok(out_type) = transform.GetOutputCurrentType(0) else {
            return Vec::new();
        };
        let Ok(size) = out_type.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) else {
            return Vec::new();
        };
        if size == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u8; size as usize];
        match out_type.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut buf, None) {
            Ok(()) => buf,
            Err(_) => Vec::new(),
        }
    }
}

/// H.264 keyframe detection from an Annex-B (or AVCC length-prefixed) access unit.
pub fn h264_is_keyframe(data: &[u8]) -> bool {
    // Annex-B start codes: 00 00 01 (or 00 00 00 01).
    let mut found_start_code = false;
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            found_start_code = true;
            let nal = i + 3;
            if nal < data.len() {
                let nal_type = data[nal] & 0x1f;
                // 5 = IDR slice, 7 = SPS (a stream restart), 8 = PPS.
                if nal_type == 5 || nal_type == 7 {
                    return true;
                }
            }
            i = nal + 1;
        } else {
            i += 1;
        }
    }
    if found_start_code {
        return false;
    }
    // AVCC: 4-byte big-endian length followed by a NAL unit.
    let mut off = 0usize;
    while off + 4 <= data.len() {
        let len =
            u32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]) as usize;
        if len == 0 || off + 4 + len > data.len() {
            break;
        }
        let nal_type = data[off + 4] & 0x1f;
        if nal_type == 5 || nal_type == 7 {
            return true;
        }
        off += 4 + len;
    }
    false
}

/// Long-lived H.264 encoder MFT.
// The encoders are owned by a single replay worker thread; the COM interface is never shared
// concurrently, so moving the value across threads is sound.
unsafe impl Send for VideoEncoder {}
unsafe impl Send for AudioEncoder {}

pub struct VideoEncoder {
    transform: IMFTransform,
    width: u32,
    height: u32,
    fps: u32,
    hardware: bool,
    name: String,
    provides_samples: bool,
    output_size: u32,
    sequence_header: Vec<u8>,
    nv12: Vec<u8>,
    next_pts: i64,
    frame_dur: i64,
    output_type: IMFMediaType,
    /// Event generator for asynchronous (hardware) MFTs.
    events: Option<IMFMediaEventGenerator>,
    is_async: bool,
    input_credits: u32,
    drain_complete: bool,
    /// Maximum time to wait for one asynchronous encoder event before declaring it stalled.
    event_timeout: Duration,
    /// Keeps the capture adapter's D3D11 manager alive for hardware MFTs.
    _d3d_manager: Option<IMFDXGIDeviceManager>,
}

// ICodecAPI is declared by codecapi.h but is not exposed by the windows 0.62 metadata.
#[repr(transparent)]
#[derive(Clone)]
struct ICodecApi(IUnknown);

unsafe impl Interface for ICodecApi {
    type Vtable = ICodecApi_Vtbl;
    const IID: GUID = GUID::from_u128(0x901db4c7_31ce_41a2_85dc_8fa0bf41b8da);
}

#[repr(C)]
#[allow(non_snake_case)]
struct ICodecApi_Vtbl {
    base__: windows::core::IUnknown_Vtbl,
    IsSupported: usize,
    IsModifiable: usize,
    GetParameterRange: usize,
    GetParameterValues: usize,
    GetDefaultValue: usize,
    GetValue: usize,
    SetValue:
        unsafe extern "system" fn(*mut core::ffi::c_void, *const GUID, *const VARIANT) -> HRESULT,
    RegisterForEvent: usize,
    UnregisterForEvent: usize,
    SetAllDefaults: usize,
    SetValueWithNotify: usize,
    SetAllDefaultsWithNotify: usize,
    GetAllSettings: usize,
    SetAllSettings: usize,
    SetAllSettingsWithNotify: usize,
}

fn set_encoder_gop(transform: &IMFTransform, fps: u32, name: &str) {
    let codec: ICodecApi = match transform.cast() {
        Ok(codec) => codec,
        Err(error) => {
            crate::log::warn(format!(
                "H.264 encoder '{name}' does not expose ICodecAPI; one-second GOP could not be requested: {error}"
            ));
            return;
        }
    };
    let value = VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_UI4,
                Anonymous: VARIANT_0_0_0 { ulVal: fps.max(1) },
                ..Default::default()
            }),
        },
    };
    let result = unsafe {
        (Interface::vtable(&codec).SetValue)(
            Interface::as_raw(&codec),
            &CODECAPI_AVEncMPVGOPSize,
            &value,
        )
        .ok()
    };
    match result {
        Ok(()) => crate::log::info(format!(
            "H.264 encoder '{name}': requested GOP={} frames (~1 second)",
            fps.max(1)
        )),
        Err(error) => crate::log::warn(format!(
            "H.264 encoder '{name}' rejected one-second GOP request ({} frames): {error}",
            fps.max(1)
        )),
    }
}

unsafe fn build_video_encoder(
    activate: &IMFActivate,
    width: u32,
    height: u32,
    fps: u32,
    bitrate: u32,
    hardware: bool,
    d3d_device: Option<&ID3D11Device>,
) -> Result<VideoEncoder> {
    let friendly_name = mft_friendly_name(activate);
    let transform: IMFTransform = match activate.ActivateObject() {
        Ok(transform) => transform,
        Err(error) => {
            // The caller owns IMFActivate shutdown even when activation fails; some vendor
            // activators partially initialise before returning an HRESULT.
            let _ = activate.ShutdownObject();
            return Err(anyhow!("activate transform '{friendly_name}': {error}"));
        }
    };
    let attrs = transform
        .GetAttributes()
        .map_err(|e| anyhow!("get attributes on '{friendly_name}': {e}"))?;
    // Determine async capability and unlock the transform before sending any MFT messages.
    // Some hardware MFTs (notably Intel Quick Sync) reject SET_D3D_MANAGER until unlocked.
    let is_async = attrs
        .GetUINT32(&MF_TRANSFORM_ASYNC)
        .map(|v| v != 0)
        .unwrap_or(false);
    if is_async {
        attrs
            .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
            .map_err(|e| anyhow!("unlock async transform '{friendly_name}': {e}"))?;
    }

    // A hybrid laptop may capture on NVIDIA while Quick Sync belongs to Intel. Never pass
    // another vendor's D3D device to a hardware encoder: create a device on the encoder's
    // adapter instead. Keep the device manager alive in the encoder for the MFT lifetime.
    let encoder_vendor = {
        let lower = friendly_name.to_ascii_lowercase();
        if lower.contains("intel") {
            Some("intel")
        } else if lower.contains("nvidia") {
            Some("nvidia")
        } else {
            None
        }
    };
    let capture_adapter_name = d3d_device.and_then(|device| unsafe {
        device
            .cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>()
            .ok()
            .and_then(|dxgi| dxgi.GetAdapter().ok())
            .and_then(|adapter| {
                adapter
                    .cast::<windows::Win32::Graphics::Dxgi::IDXGIAdapter1>()
                    .ok()
            })
            .and_then(|adapter| adapter.GetDesc1().ok())
            .map(|desc| {
                let end = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                String::from_utf16_lossy(&desc.Description[..end])
            })
    });
    let alternate_device = if hardware
        && encoder_vendor.is_some_and(|vendor| {
            !capture_adapter_name
                .as_deref()
                .is_some_and(|name| name.to_ascii_lowercase().contains(vendor))
        }) {
        let vendor = encoder_vendor.unwrap();
        let adapter = crate::capture::list_adapters()
            .into_iter()
            .find(|(_, name, _, software)| !software && name.to_ascii_lowercase().contains(vendor));
        match adapter {
            Some((id, name, _, _)) => {
                crate::log::info(format!(
                    "H.264 encoder '{friendly_name}': capture GPU does not match encoder vendor; creating D3D11 device on '{name}'"
                ));
                Some(crate::capture::create_graphics_device(&id).map_err(|e| {
                    anyhow!("create encoder-adapter D3D11 device for '{friendly_name}': {e:#}")
                })?)
            }
            None => {
                crate::log::warn(format!(
                    "H.264 encoder '{friendly_name}': no matching {vendor} adapter found; leaving D3D manager unbound"
                ));
                None
            }
        }
    } else {
        None
    };
    let capture_matches_encoder = encoder_vendor.is_none_or(|vendor| {
        capture_adapter_name
            .as_deref()
            .is_some_and(|name| name.to_ascii_lowercase().contains(vendor))
    });
    let encoder_device = if capture_matches_encoder {
        d3d_device
    } else {
        alternate_device.as_ref().map(|graphics| &graphics.device)
    };
    let d3d_manager = if hardware {
        if let Some(device) = encoder_device {
            let mut reset_token = 0u32;
            let mut manager: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut manager)
                .map_err(|e| anyhow!("create DXGI device manager for '{friendly_name}': {e}"))?;
            let manager = manager.ok_or_else(|| {
                anyhow!("DXGI device manager creation returned no manager for '{friendly_name}'")
            })?;
            let unknown: IUnknown = device
                .cast()
                .map_err(|e| anyhow!("query encoder D3D11 device for '{friendly_name}': {e}"))?;
            manager
                .ResetDevice(&unknown, reset_token)
                .map_err(|e| anyhow!("bind matching GPU to '{friendly_name}': {e}"))?;
            transform
                .ProcessMessage(
                    MFT_MESSAGE_SET_D3D_MANAGER,
                    Interface::as_raw(&manager) as usize,
                )
                .map_err(|e| anyhow!("set matching GPU on '{friendly_name}': {e}"))?;
            crate::log::info(format!(
                "H.264 encoder '{friendly_name}' bound to its matching D3D11 adapter"
            ));
            Some(manager)
        } else {
            None
        }
    } else {
        None
    };
    let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
    // Configure the GOP before media-type negotiation; several hardware MFTs ignore
    // codec properties applied after SetInputType/SetOutputType.
    set_encoder_gop(&transform, fps, &friendly_name);

    let out = MFCreateMediaType()?;
    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
    out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate.max(1))?;
    out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    out.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height))?;
    out.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1))?;
    out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
    let _ = out.SetUINT32(&MF_MT_MPEG2_PROFILE, 77);
    let _ = out.SetUINT32(&MF_MT_MPEG2_LEVEL, 42);

    let inp = MFCreateMediaType()?;
    inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
    inp.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    inp.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height))?;
    inp.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1))?;
    inp.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
    inp.SetUINT32(&MF_MT_DEFAULT_STRIDE, width)?;

    // Encoders generally expect the output type first, but a few require input first.
    if transform.SetOutputType(0, &out, 0).is_err() || transform.SetInputType(0, &inp, 0).is_err() {
        transform
            .SetInputType(0, &inp, 0)
            .map_err(|e| anyhow!("set input type on '{friendly_name}': {e}"))?;
        transform
            .SetOutputType(0, &out, 0)
            .map_err(|e| anyhow!("set output type on '{friendly_name}': {e}"))?;
    }
    let output_type = transform
        .GetOutputCurrentType(0)
        .map_err(|e| anyhow!("get output type on '{friendly_name}': {e}"))?;
    let info = transform
        .GetOutputStreamInfo(0)
        .map_err(|e| anyhow!("get output stream info on '{friendly_name}': {e}"))?;
    let provides_samples = info.dwFlags
        & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32
        != 0;
    let output_size = if info.cbSize > 0 {
        info.cbSize
    } else {
        (width * height).max(1024 * 1024)
    };
    let events = if is_async {
        Some(
            transform
                .cast::<IMFMediaEventGenerator>()
                .map_err(|e| anyhow!("get event generator on '{friendly_name}': {e}"))?,
        )
    } else {
        None
    };
    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
    let sequence_header = get_sequence_header(&transform);
    let nv12 = vec![0u8; (width as usize * height as usize * 3 / 2).max(1)];
    Ok(VideoEncoder {
        transform,
        width,
        height,
        fps,
        hardware,
        name: friendly_name,
        provides_samples,
        output_size,
        sequence_header,
        nv12,
        next_pts: 0,
        frame_dur: 10_000_000 / fps as i64,
        output_type,
        events,
        is_async,
        input_credits: 0,
        drain_complete: false,
        event_timeout: Duration::from_secs(5),
        _d3d_manager: d3d_manager,
    })
}

/// Run a short real encode probe before accepting any candidate, then rebuild a clean
/// instance so probe frames and timestamps cannot leak into the replay stream. A candidate
/// that cannot produce H.264 output is rejected before replay startup completes.
fn probe_candidate<T>(
    candidate: T,
    probe: impl FnOnce(&mut T) -> Result<()>,
    rebuild: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let mut candidate = candidate;
    probe(&mut candidate)?;
    drop(candidate);
    rebuild()
}

impl VideoEncoder {
    /// Create an encoder for an even-sized NV12 frame. Odd dimensions are padded, not cropped.
    pub fn new(width: u32, height: u32, fps: u32, bitrate: u32, prefer_h264: bool) -> Result<Self> {
        Self::new_with_device(width, height, fps, bitrate, prefer_h264, None)
    }

    /// Create an encoder pinned to the D3D11 adapter used by the replay capture backend.
    pub fn new_with_device(
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
        prefer_h264: bool,
        d3d_device: Option<&ID3D11Device>,
    ) -> Result<Self> {
        crate::encoder::init_media()?;
        let width = width.max(2).saturating_add(width % 2);
        let height = height.max(2).saturating_add(height % 2);
        let fps = fps.max(1);
        let _ = prefer_h264; // the replay ring stores H.264; software falls back to H.264 too
        unsafe {
            try_mfts(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFMediaType_Video,
                MFVideoFormat_NV12,
                MFMediaType_Video,
                MFVideoFormat_H264,
                true,
                |activate, hardware| {
                    let first = build_video_encoder(
                        activate, width, height, fps, bitrate, hardware, d3d_device,
                    )?;
                    let candidate = probe_candidate(
                        first,
                        |encoder| {
                            let kind = if hardware { "hardware" } else { "software" };
                            encoder
                                .probe_encode()
                                .map_err(|e| anyhow!("{kind} probe encode failed: {e:#}"))
                        },
                        || {
                            // ActivateObject caches its instance; shut it down so the real encoder
                            // is a fresh MFT with a clean stream state and event/timestamp queues.
                            activate
                                .ShutdownObject()
                                .map_err(|e| anyhow!("shutdown probe transform: {e}"))?;
                            build_video_encoder(
                                activate, width, height, fps, bitrate, hardware, d3d_device,
                            )
                        },
                    )?;
                    crate::log::info(format!(
                        "H.264 encoder selected: '{}' ({})",
                        candidate.name,
                        if candidate.hardware {
                            "hardware"
                        } else {
                            "software"
                        }
                    ));
                    Ok(candidate)
                },
            )
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn fps(&self) -> u32 {
        self.fps
    }
    /// True when the MFT came from an enumeration that requested hardware encoders.
    pub fn is_hardware(&self) -> bool {
        self.hardware
    }
    /// Friendly name reported by the selected Media Foundation transform.
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn sequence_header(&self) -> &[u8] {
        &self.sequence_header
    }
    pub fn output_type(&self) -> &IMFMediaType {
        &self.output_type
    }

    /// Encode synthetic frames to verify that this encoder actually produces H.264 output.
    /// Used at startup for hardware MFT candidates that activate and negotiate media types
    /// successfully but fail on the first real encode (driver/session limitations).
    fn probe_encode(&mut self) -> Result<()> {
        const MAX_PROBE_FRAMES: usize = 8;
        self.event_timeout = Duration::from_secs(2);
        let width = self.width as usize;
        let height = self.height as usize;
        let stride = width * 4;
        let mut frame = vec![0u8; stride * height];
        for (y, row) in frame.chunks_exact_mut(stride).enumerate() {
            for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px[0] = ((x ^ y) & 0xff) as u8;
                px[1] = ((y.wrapping_mul(3)) & 0xff) as u8;
                px[2] = ((x.wrapping_mul(5)) & 0xff) as u8;
                px[3] = 255;
            }
        }
        for _ in 0..MAX_PROBE_FRAMES {
            frame[0] = frame[0].wrapping_add(17);
            let samples = self.encode(&frame, stride)?;
            if samples.iter().any(|sample| !sample.data.is_empty()) {
                if self.sequence_header.is_empty() {
                    self.sequence_header = get_sequence_header(&self.transform);
                }
                return Ok(());
            }
        }
        Err(anyhow!("encoder produced no output during probe encode"))
    }

    /// Run one `ProcessOutput` call. Handles dynamic output-type changes by retrying.
    unsafe fn process_output_once(&mut self) -> Result<OutputPoll> {
        loop {
            let mut output = MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(None),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            };
            if !self.provides_samples {
                let buffer = MFCreateMemoryBuffer(self.output_size)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buffer)?;
                output.pSample = ManuallyDrop::new(Some(sample));
            }
            let mut status = 0u32;
            let mut outputs = [output];
            let result = self.transform.ProcessOutput(0, &mut outputs, &mut status);
            // Always release what the MFT returned, even on error.
            let sample = ManuallyDrop::take(&mut outputs[0].pSample);
            let events = ManuallyDrop::take(&mut outputs[0].pEvents);
            drop(events);
            match result {
                Ok(()) => {
                    let encoded = match sample {
                        Some(sample) => read_video_sample(&sample)?,
                        None => None,
                    };
                    return Ok(OutputPoll::Data(encoded));
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                    return Ok(OutputPoll::NeedMoreInput);
                }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    // Accept the encoder's new output type. An asynchronous MFT queues another
                    // METransformHaveOutput event for the stream-changed output; retrying here
                    // immediately would be rejected as E_UNEXPECTED.
                    let new_type = self
                        .transform
                        .GetOutputAvailableType(0, 0)
                        .map_err(|e| anyhow!("GetOutputAvailableType after stream change: {e}"))?;
                    self.transform
                        .SetOutputType(0, &new_type, 0)
                        .map_err(|e| anyhow!("SetOutputType after stream change: {e}"))?;
                    self.output_type = new_type;
                    self.sequence_header = get_sequence_header(&self.transform);
                    if self.is_async {
                        return Ok(OutputPoll::AwaitEvent);
                    }
                }
                Err(e) => return Err(anyhow!("ProcessOutput failed: {e:?}")),
            }
        }
    }

    /// Synchronous MFT drain: keep calling `ProcessOutput` until NEED_MORE_INPUT.
    fn drain(&mut self) -> Result<Vec<EncodedSample>> {
        let mut samples = Vec::new();
        loop {
            match unsafe { self.process_output_once()? } {
                OutputPoll::Data(Some(sample)) => samples.push(sample),
                OutputPoll::Data(None) => {}
                OutputPoll::NeedMoreInput => break,
                OutputPoll::AwaitEvent => continue,
            }
        }
        Ok(samples)
    }

    /// Read and handle one event from an asynchronous (hardware) MFT. Returns false when no
    /// event is currently queued.
    fn pump_async_event(&mut self, samples: &mut Vec<EncodedSample>) -> Result<bool> {
        let Some(events) = self.events.clone() else {
            return Err(anyhow!("Asynchronous encoder has no event generator"));
        };
        let event: IMFMediaEvent = match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
            Ok(event) => event,
            Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(false),
            Err(e) => return Err(anyhow!("GetEvent failed: {e:?}")),
        };
        let status = unsafe { event.GetStatus()? };
        if status.is_err() {
            return Err(anyhow!("MFT event reported failure: {status:?}"));
        }
        let event_type = unsafe { event.GetType()? };
        drop(event);
        if event_type == METransformNeedInput.0 as u32 {
            self.input_credits = self.input_credits.saturating_add(1);
        } else if event_type == METransformHaveOutput.0 as u32 {
            match unsafe { self.process_output_once()? } {
                OutputPoll::Data(Some(sample)) => samples.push(sample),
                OutputPoll::Data(None) | OutputPoll::NeedMoreInput | OutputPoll::AwaitEvent => {}
            }
        } else if event_type == METransformDrainComplete.0 as u32 {
            self.drain_complete = true;
        }
        Ok(true)
    }

    /// Poll for an asynchronous event until one arrives or `timeout` elapses.
    fn pump_async_wait(
        &mut self,
        timeout: Duration,
        samples: &mut Vec<EncodedSample>,
    ) -> Result<bool> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.pump_async_event(samples)? {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn pump_async_available(&mut self, samples: &mut Vec<EncodedSample>) -> Result<()> {
        while self.pump_async_event(samples)? {}
        Ok(())
    }

    /// Encode one BGRA frame. Returns the finished access units (usually one), or an empty
    /// vector when the frame is too small for the encoder surface (it is skipped, never encoded
    /// from partially valid memory).
    pub fn encode(&mut self, bgra: &[u8], stride: usize) -> Result<Vec<EncodedSample>> {
        self.encode_at(bgra, stride, self.next_pts)
    }

    /// Encode one BGRA frame using the caller's monotonic capture-clock timestamp.
    /// The returned access units retain this timestamp through Media Foundation.
    pub fn encode_at(
        &mut self,
        bgra: &[u8],
        stride: usize,
        pts_100ns: i64,
    ) -> Result<Vec<EncodedSample>> {
        if stride < self.width as usize * 4 || bgra.len() < stride * self.height as usize {
            crate::log::warn(format!(
                "H.264 encoder skipped undersized frame: encoder={}x{} stride={} bytes={} (required stride>={} bytes>={})",
                self.width,
                self.height,
                stride,
                bgra.len(),
                self.width as usize * 4,
                stride.saturating_mul(self.height as usize)
            ));
            return Ok(Vec::new());
        }
        bgra_to_nv12(bgra, stride, self.width, self.height, &mut self.nv12);
        let sample = unsafe {
            let buffer = MFCreateMemoryBuffer(self.nv12.len() as u32)?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len = 0u32;
            buffer.Lock(&mut ptr, Some(&mut max_len), None)?;
            std::ptr::copy_nonoverlapping(self.nv12.as_ptr(), ptr, self.nv12.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(self.nv12.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts_100ns)?;
            sample.SetSampleDuration(self.frame_dur)?;
            sample
        };
        if self.is_async {
            let mut samples = Vec::new();
            while self.input_credits == 0 {
                if !self.pump_async_wait(self.event_timeout, &mut samples)? {
                    return Err(anyhow!(
                        "Hardware encoder stopped requesting input (timed out)"
                    ));
                }
            }
            let mut attempts = 0u32;
            loop {
                self.input_credits = self.input_credits.saturating_sub(1);
                match unsafe { self.transform.ProcessInput(0, &sample, 0) } {
                    Ok(()) => break,
                    Err(e)
                        if e.code()
                            == windows::Win32::Media::MediaFoundation::MF_E_NOTACCEPTING =>
                    {
                        // No credit after all; wait for the next input/output event.
                        while self.input_credits == 0 {
                            if !self.pump_async_wait(self.event_timeout, &mut samples)? {
                                return Err(anyhow!(
                                    "Hardware encoder rejected input and timed out waiting for another event"
                                ));
                            }
                        }
                        attempts += 1;
                        if attempts > 1_000 {
                            return Err(anyhow!(
                                "Hardware encoder repeatedly rejected input (MF_E_NOTACCEPTING)"
                            ));
                        }
                    }
                    Err(e) => return Err(anyhow!("ProcessInput failed: {e:?}")),
                }
            }
            self.next_pts = pts_100ns.saturating_add(self.frame_dur);
            self.pump_async_available(&mut samples)?;
            return Ok(samples);
        }
        let mut samples = Vec::new();
        let mut attempts = 0u32;
        loop {
            match unsafe { self.transform.ProcessInput(0, &sample, 0) } {
                Ok(()) => break,
                Err(e) if e.code() == windows::Win32::Media::MediaFoundation::MF_E_NOTACCEPTING => {
                    // The encoder is full: collect pending output and retry.
                    samples.extend(self.drain()?);
                    attempts += 1;
                    if attempts > 1_000 {
                        return Err(anyhow!(
                            "Encoder repeatedly rejected input (MF_E_NOTACCEPTING)"
                        ));
                    }
                }
                Err(e) => return Err(anyhow!("ProcessInput failed: {e:?}")),
            }
        }
        self.next_pts = pts_100ns.saturating_add(self.frame_dur);
        samples.extend(self.drain()?);
        Ok(samples)
    }

    /// End the stream and return the remaining access units.
    pub fn finish(&mut self) -> Result<Vec<EncodedSample>> {
        if self.is_async {
            unsafe {
                self.transform
                    .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
            }
            let mut samples = Vec::new();
            while !self.drain_complete {
                if !self.pump_async_wait(self.event_timeout, &mut samples)? {
                    return Err(anyhow!("Hardware encoder drain timed out"));
                }
            }
            self.pump_async_available(&mut samples)?;
            self.drain_complete = false;
            self.input_credits = 0;
            return Ok(samples);
        }
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
        }
        let samples = self.drain()?;
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
        }
        Ok(samples)
    }
}

enum OutputPoll {
    Data(Option<EncodedSample>),
    NeedMoreInput,
    /// Stream change negotiated; an asynchronous MFT will signal the next output with a new event.
    AwaitEvent,
}

unsafe fn read_video_sample(sample: &IMFSample) -> Result<Option<EncodedSample>> {
    let pts = sample.GetSampleTime().unwrap_or(0);
    let clean = sample
        .GetUINT32(&MFSampleExtension_CleanPoint)
        .map(|v| v != 0)
        .unwrap_or(false);
    let buffer = sample.ConvertToContiguousBuffer()?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    buffer.Lock(&mut ptr, None, Some(&mut len))?;
    let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
    buffer.Unlock()?;
    if data.is_empty() {
        return Ok(None);
    }
    let keyframe = clean || h264_is_keyframe(&data);
    Ok(Some(EncodedSample {
        data,
        pts_100ns: pts,
        keyframe,
    }))
}

/// Long-lived AAC encoder MFT (48 kHz stereo 16-bit PCM input).
pub struct AudioEncoder {
    transform: IMFTransform,
    provides_samples: bool,
    output_size: u32,
    output_type: IMFMediaType,
    next_pts: i64,
}

impl AudioEncoder {
    pub fn new(bitrate: u32) -> Result<Self> {
        crate::encoder::init_media()?;
        unsafe {
            try_mfts(
                MFT_CATEGORY_AUDIO_ENCODER,
                MFMediaType_Audio,
                MFAudioFormat_PCM,
                MFMediaType_Audio,
                MFAudioFormat_AAC,
                false,
                |activate, _hardware| {
                    let friendly_name = mft_friendly_name(activate);
                    let transform: IMFTransform = activate
                        .ActivateObject()
                        .map_err(|e| anyhow!("activate transform '{friendly_name}': {e}"))?;
                    if let Ok(attrs) = transform.GetAttributes() {
                        let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
                    }
                    let out = MFCreateMediaType()?;
                    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                    out.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                    out.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                    out.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, crate::audio::SAMPLE_RATE)?;
                    out.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    let bps = bitrate.max(96_000) / 8;
                    out.SetUINT32(&MF_MT_AVG_BITRATE, bps * 8)?;
                    out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bps)?;
                    let _ = out.SetUINT32(
                        &windows::Win32::Media::MediaFoundation::MF_MT_AAC_PAYLOAD_TYPE,
                        0,
                    );
                    let _ = out.SetUINT32(
                        &windows::Win32::Media::MediaFoundation::MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION,
                        0x29,
                    );
                    transform
                        .SetOutputType(0, &out, 0)
                        .map_err(|e| anyhow!("set AAC output type on '{friendly_name}': {e}"))?;
                    let inp = MFCreateMediaType()?;
                    inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                    inp.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                    inp.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                    inp.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, crate::audio::SAMPLE_RATE)?;
                    inp.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    inp.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                    inp.SetUINT32(
                        &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                        crate::audio::SAMPLE_RATE * 4,
                    )?;
                    transform
                        .SetInputType(0, &inp, 0)
                        .map_err(|e| anyhow!("set PCM input type on '{friendly_name}': {e}"))?;
                    let output_type = transform.GetOutputCurrentType(0)?;
                    let info = transform.GetOutputStreamInfo(0)?;
                    let provides_samples = info.dwFlags
                        & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                            | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                            as u32
                        != 0;
                    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
                    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
                    crate::log::info(format!("AAC encoder selected: '{friendly_name}'"));
                    Ok(Self {
                        transform,
                        provides_samples,
                        output_size: info.cbSize.max(16 * 1024),
                        output_type,
                        next_pts: 0,
                    })
                },
            )
        }
    }

    pub fn output_type(&self) -> &IMFMediaType {
        &self.output_type
    }

    /// AAC AudioSpecificConfig (MF_MT_USER_DATA) needed to remux the encoded audio.
    pub fn user_data(&self) -> Vec<u8> {
        unsafe {
            let Ok(size) = self.output_type.GetBlobSize(&MF_MT_USER_DATA) else {
                return Vec::new();
            };
            if size == 0 {
                return Vec::new();
            }
            let mut buf = vec![0u8; size as usize];
            match self.output_type.GetBlob(&MF_MT_USER_DATA, &mut buf, None) {
                Ok(()) => buf,
                Err(_) => Vec::new(),
            }
        }
    }

    fn drain(&mut self) -> Result<Vec<EncodedAudio>> {
        let mut samples = Vec::new();
        loop {
            let mut output = MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(None),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            };
            if !self.provides_samples {
                unsafe {
                    let buffer = MFCreateMemoryBuffer(self.output_size)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buffer)?;
                    output.pSample = ManuallyDrop::new(Some(sample));
                }
            }
            let mut status = 0u32;
            let mut outputs = [output];
            let result = unsafe { self.transform.ProcessOutput(0, &mut outputs, &mut status) };
            let sample = unsafe { ManuallyDrop::take(&mut outputs[0].pSample) };
            let events = unsafe { ManuallyDrop::take(&mut outputs[0].pEvents) };
            drop(events);
            match result {
                Ok(()) => {
                    if let Some(sample) = sample {
                        if let Some(a) = unsafe { read_audio_sample(&sample)? } {
                            samples.push(a);
                        }
                    }
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => unsafe {
                    if let Ok(new_type) = self.transform.GetOutputAvailableType(0, 0) {
                        let _ = self.transform.SetOutputType(0, &new_type, 0);
                        self.output_type = new_type;
                    }
                },
                Err(e) => return Err(e.into()),
            }
        }
        Ok(samples)
    }

    /// Encode one interleaved i16 stereo chunk.
    pub fn encode(&mut self, pcm: &[i16]) -> Result<Vec<EncodedAudio>> {
        self.encode_at(pcm, self.next_pts)
    }

    /// Encode an audio chunk at the same monotonic capture-clock origin as its video frame.
    pub fn encode_at(&mut self, pcm: &[i16], pts_100ns: i64) -> Result<Vec<EncodedAudio>> {
        if pcm.is_empty() {
            return Ok(Vec::new());
        }
        let frames = (pcm.len() / 2) as i64;
        let dur = frames * 10_000_000 / crate::audio::SAMPLE_RATE as i64;
        unsafe {
            let byte_len = std::mem::size_of_val(pcm) as u32;
            let buffer = MFCreateMemoryBuffer(byte_len)?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len = 0u32;
            buffer.Lock(&mut ptr, Some(&mut max_len), None)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, ptr, byte_len as usize);
            buffer.Unlock()?;
            buffer.SetCurrentLength(byte_len)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts_100ns)?;
            sample.SetSampleDuration(dur)?;
            loop {
                match self.transform.ProcessInput(0, &sample, 0) {
                    Ok(()) => break,
                    Err(e)
                        if e.code()
                            == windows::Win32::Media::MediaFoundation::MF_E_NOTACCEPTING =>
                    {
                        let _ = self.drain()?;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            self.next_pts = pts_100ns.saturating_add(dur);
        }
        self.drain()
    }

    pub fn finish(&mut self) -> Result<Vec<EncodedAudio>> {
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
        }
        let samples = self.drain()?;
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
        }
        Ok(samples)
    }
}

unsafe fn read_audio_sample(sample: &IMFSample) -> Result<Option<EncodedAudio>> {
    let pts = sample.GetSampleTime().unwrap_or(0);
    let buffer = sample.ConvertToContiguousBuffer()?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    buffer.Lock(&mut ptr, None, Some(&mut len))?;
    let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
    buffer.Unlock()?;
    if data.is_empty() {
        return Ok(None);
    }
    Ok(Some(EncodedAudio {
        data,
        pts_100ns: pts,
    }))
}

/// Remux a drained encoded ring into an MP4 without re-encoding. Builds the compressed media
/// types from the drain (SPS/PPS and AAC config captured by the live encoder) and delegates to
/// [`mux_encoded_to_mp4`].
pub fn mux_drain_to_mp4(
    out_path: &std::path::Path,
    drain: &crate::replay_encoded::EncodedDrain,
    bitrate: u32,
    fps: u32,
) -> Result<()> {
    mux_drain_to_mp4_with_progress(out_path, drain, bitrate, fps, |_| {})
}

/// Remux while reporting the proportion of compressed samples written to the MP4 sink.
pub fn mux_drain_to_mp4_with_progress<F>(
    out_path: &std::path::Path,
    drain: &crate::replay_encoded::EncodedDrain,
    bitrate: u32,
    fps: u32,
    mut progress: F,
) -> Result<()>
where
    F: FnMut(u32),
{
    use windows::Win32::Media::MediaFoundation::{
        IMFMediaType, MFAudioFormat_AAC, MFCreateMediaType, MFMediaType_Audio, MFMediaType_Video,
        MFVideoFormat_H264, MFVideoInterlace_Progressive, MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
        MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS,
        MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
        MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_LEVEL, MF_MT_MPEG2_PROFILE,
        MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_USER_DATA,
    };
    // Some hardware MFTs publish SPS/PPS only in-band with their first IDR
    // sample rather than through MF_MT_MPEG_SEQUENCE_HEADER.
    let sequence_header = if drain.sequence_header.is_empty() {
        drain
            .video
            .iter()
            .find(|sample| sample.keyframe)
            .and_then(|sample| extract_h264_sequence_header(&sample.data))
            .ok_or_else(|| anyhow!("Replay buffer has no H.264 sequence header (encoder type and first keyframe both lacked SPS/PPS)"))?
    } else {
        drain.sequence_header.clone()
    };
    let fps = fps.max(1);
    unsafe {
        let video: IMFMediaType = MFCreateMediaType()?;
        video.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        video.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        video.SetUINT32(&MF_MT_AVG_BITRATE, bitrate.max(1))?;
        video.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        video.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(drain.width, drain.height))?;
        video.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1))?;
        video.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
        let _ = video.SetUINT32(&MF_MT_MPEG2_PROFILE, 77);
        let _ = video.SetUINT32(&MF_MT_MPEG2_LEVEL, 42);
        video.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &sequence_header)?;

        let audio: Option<IMFMediaType> =
            if !drain.audio.is_empty() && !drain.audio_user_data.is_empty() {
                let a: IMFMediaType = MFCreateMediaType()?;
                a.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                a.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                a.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                a.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, crate::audio::SAMPLE_RATE)?;
                a.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                a.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                a.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
                a.SetBlob(&MF_MT_USER_DATA, &drain.audio_user_data)?;
                Some(a)
            } else {
                None
            };
        mux_encoded_to_mp4_with_progress(
            out_path,
            drain,
            &video,
            audio.as_ref(),
            fps,
            &mut progress,
        )?;
    }
    Ok(())
}

/// Build an AVCDecoderConfigurationRecord from SPS/PPS NAL units carried in a sample.
fn extract_h264_sequence_header(data: &[u8]) -> Option<Vec<u8>> {
    let mut nals: Vec<&[u8]> = Vec::new();
    let mut i = 0usize;
    let mut annex_b = false;
    while i + 3 < data.len() {
        let start_len = if data[i..].starts_with(&[0, 0, 0, 1]) {
            Some(4)
        } else if data[i..].starts_with(&[0, 0, 1]) {
            Some(3)
        } else {
            None
        };
        if let Some(prefix) = start_len {
            annex_b = true;
            let start = i + prefix;
            let mut end = start;
            while end + 3 < data.len()
                && !data[end..].starts_with(&[0, 0, 1])
                && !data[end..].starts_with(&[0, 0, 0, 1])
            {
                end += 1;
            }
            let nal_end = if end + 3 >= data.len() {
                data.len()
            } else {
                end
            };
            if nal_end > start {
                nals.push(&data[start..nal_end]);
            }
            i = nal_end;
        } else {
            i += 1;
        }
    }
    if !annex_b {
        // Media Foundation H.264 samples may use four-byte AVCC length prefixes.
        let mut offset = 0usize;
        while offset + 4 <= data.len() {
            let len = u32::from_be_bytes(data[offset..offset + 4].try_into().ok()?) as usize;
            offset += 4;
            if len == 0 || offset.checked_add(len)? > data.len() {
                return None;
            }
            nals.push(&data[offset..offset + len]);
            offset += len;
        }
        if offset != data.len() {
            return None;
        }
    }
    let sps = nals
        .iter()
        .copied()
        .find(|nal| nal.first().map(|b| b & 0x1f) == Some(7))?;
    let pps = nals
        .iter()
        .copied()
        .find(|nal| nal.first().map(|b| b & 0x1f) == Some(8))?;
    if sps.len() < 4 || sps.len() > u16::MAX as usize || pps.len() > u16::MAX as usize {
        return None;
    }
    let mut header = Vec::with_capacity(11 + sps.len() + pps.len());
    header.extend_from_slice(&[1, sps[1], sps[2], sps[3], 0xff, 0xe1]);
    header.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    header.extend_from_slice(sps);
    header.push(1);
    header.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    header.extend_from_slice(pps);
    Some(header)
}

/// Remux a drained encoded ring into an MP4 without re-encoding: the MPEG-4 sink accepts the
/// encoder's compressed H.264 output types directly, so this only copies finished samples.
pub fn mux_encoded_to_mp4(
    out_path: &std::path::Path,
    drain: &crate::replay_encoded::EncodedDrain,
    video_type: &IMFMediaType,
    audio_type: Option<&IMFMediaType>,
    fps: u32,
) -> Result<()> {
    mux_encoded_to_mp4_with_progress(out_path, drain, video_type, audio_type, fps, &mut |_| {})
}

fn mux_encoded_to_mp4_with_progress<F>(
    out_path: &std::path::Path,
    drain: &crate::replay_encoded::EncodedDrain,
    video_type: &IMFMediaType,
    audio_type: Option<&IMFMediaType>,
    fps: u32,
    progress: &mut F,
) -> Result<()>
where
    F: FnMut(u32),
{
    if drain.video.is_empty() {
        return Err(anyhow!("Replay buffer has no encoded frames"));
    }
    crate::encoder::init_media()?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let wide: Vec<u16> = out_path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        use windows::Win32::Media::MediaFoundation::{
            IMFAttributes, MFCreateAttributes, MFCreateFile, MFCreateMPEG4MediaSink,
            MFCreateSinkWriterFromMediaSink, MF_ACCESSMODE_WRITE, MF_FILEFLAGS_NONE,
            MF_MPEG4SINK_MOOV_BEFORE_MDAT, MF_OPENMODE_DELETE_IF_EXIST,
            MF_SINK_WRITER_DISABLE_THROTTLING,
        };
        let stream = MFCreateFile(
            MF_ACCESSMODE_WRITE,
            MF_OPENMODE_DELETE_IF_EXIST,
            MF_FILEFLAGS_NONE,
            windows::core::PCWSTR(wide.as_ptr()),
        )?;
        let sink = MFCreateMPEG4MediaSink(&stream, video_type, audio_type)?;
        let mut attrs_opt: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs_opt, 2)?;
        if let Some(attrs) = &attrs_opt {
            let _ = attrs.SetUINT32(&MF_MPEG4SINK_MOOV_BEFORE_MDAT, 1);
            // Replay clips are offline remuxes, not real-time recordings. The default
            // Sink Writer throttles WriteSample to a media clock and can make a 20-30s
            // clip take roughly its full playback duration to mux. Disable that pacing
            // so already-encoded H.264/AAC samples are written as quickly as the sink
            // and storage can accept them.
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        }
        let writer = MFCreateSinkWriterFromMediaSink(&sink, attrs_opt.as_ref())?;
        let video_stream = writer.AddStream(video_type)?;
        writer.SetInputMediaType(video_stream, video_type, None)?;
        let audio_stream = match audio_type {
            Some(t) => {
                let s = writer.AddStream(t)?;
                writer.SetInputMediaType(s, t, None)?;
                Some(s)
            }
            None => None,
        };
        writer.BeginWriting()?;
        let frame_dur = 10_000_000i64 / fps.max(1) as i64;
        let total_samples = drain.video.len()
            + if audio_stream.is_some() {
                drain.audio.len()
            } else {
                0
            };
        let total_samples = total_samples.max(1);
        let mut written = 0usize;
        let mut video_index = 0usize;
        let mut audio_index = 0usize;
        let mut last_progress_log = Instant::now();
        let write_started = Instant::now();
        progress(0);

        // Media Foundation's sink writer has bounded per-stream queues. Feeding the entire
        // video stream before audio can block WriteSample while the sink waits for the other
        // stream to advance. Interleave by presentation timestamp so neither queue starves.
        while video_index < drain.video.len()
            || (audio_stream.is_some() && audio_index < drain.audio.len())
        {
            let write_video = match (
                drain.video.get(video_index),
                drain
                    .audio
                    .get(audio_index)
                    .filter(|_| audio_stream.is_some()),
            ) {
                (Some(video), Some(audio)) => video.pts_100ns <= audio.pts_100ns,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => break,
            };

            if write_video {
                let sample = &drain.video[video_index];
                let dur = drain
                    .video
                    .get(video_index + 1)
                    .map(|next| (next.pts_100ns - sample.pts_100ns).max(1))
                    .unwrap_or(frame_dur);
                write_encoded_sample(&writer, video_stream, &sample.data, sample.pts_100ns, dur)?;
                video_index += 1;
            } else if let Some(stream) = audio_stream {
                let sample = &drain.audio[audio_index];
                let dur = drain
                    .audio
                    .get(audio_index + 1)
                    .map(|next| (next.pts_100ns - sample.pts_100ns).max(1))
                    .unwrap_or(1024 * 10_000_000 / crate::audio::SAMPLE_RATE as i64);
                write_encoded_sample(&writer, stream, &sample.data, sample.pts_100ns, dur)?;
                audio_index += 1;
            }

            written += 1;
            if written.is_multiple_of(16) || written == total_samples {
                progress(1 + (written * 89 / total_samples) as u32);
            }
            if written.is_multiple_of(256) && last_progress_log.elapsed() >= Duration::from_secs(1)
            {
                crate::log::info(format!(
                    "F8 save: mux sample writes {written}/{total_samples} (video={video_index}/{}, audio={audio_index}/{}, elapsed={:.1}s)",
                    drain.video.len(), drain.audio.len(), write_started.elapsed().as_secs_f64()
                ));
                last_progress_log = Instant::now();
            }
        }
        crate::log::info(format!(
            "F8 save: mux sample writes complete (video={}, audio={}, elapsed={:.2}s)",
            video_index,
            audio_index,
            write_started.elapsed().as_secs_f64()
        ));
        // SinkWriter::Finalize has no progress callback; reserve this phase honestly rather
        // than claiming 100% while the MP4 index/container is still being written.
        progress(95);
        let finalize_started = Instant::now();
        crate::log::info(format!(
            "F8 save: MP4 finalization started after {:.2}s of sample writes",
            write_started.elapsed().as_secs_f64()
        ));
        writer.Finalize()?;
        crate::log::info(format!(
            "F8 save: MP4 finalization completed in {:.2}s",
            finalize_started.elapsed().as_secs_f64()
        ));
        progress(97);
    }
    if std::fs::metadata(out_path)
        .map(|m| m.len() > 32)
        .unwrap_or(false)
    {
        progress(98);
        Ok(())
    } else {
        Err(anyhow!("Encoder produced no output"))
    }
}

unsafe fn write_encoded_sample(
    writer: &windows::Win32::Media::MediaFoundation::IMFSinkWriter,
    stream: u32,
    data: &[u8],
    timestamp: i64,
    duration: i64,
) -> Result<()> {
    use windows::Win32::Media::MediaFoundation::{MFCreateMemoryBuffer, MFCreateSample};
    let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut max_len = 0u32;
    buffer.Lock(&mut ptr, Some(&mut max_len), None)?;
    std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
    buffer.Unlock()?;
    buffer.SetCurrentLength(data.len() as u32)?;
    let sample = MFCreateSample()?;
    sample.AddBuffer(&buffer)?;
    sample.SetSampleTime(timestamp)?;
    sample.SetSampleDuration(duration)?;
    writer.WriteSample(stream, &sample)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_sps_pps_from_annex_b_idr_sample() {
        let sample = [
            0, 0, 0, 1, 0x65, 0x88, 0x84, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0, 0, 1, 0x68, 0xee, 0x3c,
            0x80,
        ];
        let header = extract_h264_sequence_header(&sample).unwrap();
        assert_eq!(&header[..6], &[1, 0x64, 0, 0x28, 0xff, 0xe1]);
        assert_eq!(&header[6..8], &[0, 4]);
        assert_eq!(&header[8..12], &[0x67, 0x64, 0, 0x28]);
        assert_eq!(header[12], 1);
        assert_eq!(&header[13..15], &[0, 4]);
        assert_eq!(&header[15..], &[0x68, 0xee, 0x3c, 0x80]);
    }

    #[test]
    fn extracts_sps_pps_from_avcc_length_prefixed_sample() {
        let sample = [
            0, 0, 0, 4, 0x67, 0x64, 0, 0x28, 0, 0, 0, 4, 0x68, 0xee, 0x3c, 0x80,
        ];
        assert!(extract_h264_sequence_header(&sample).is_some());
    }

    fn solid_bgra(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
        let mut v = vec![0u8; (w * h * 4) as usize];
        for px in v.as_chunks_mut::<4>().0 {
            px[0] = c[0];
            px[1] = c[1];
            px[2] = c[2];
            px[3] = 255;
        }
        v
    }

    #[test]
    fn hardware_first_enumeration_requests_hardware_then_excludes_it_from_fallback() {
        let attempts = enumeration_attempts(true);
        assert!(attempts[0].0.contains(MFT_ENUM_FLAG_HARDWARE));
        assert!(attempts[0].0.contains(MFT_ENUM_FLAG_SORTANDFILTER));
        assert!(!attempts[0].0.contains(MFT_ENUM_FLAG_SYNCMFT));
        assert!(attempts[0].1, "hardware attempt must report hardware=true");
        assert!(!attempts[1].0.contains(MFT_ENUM_FLAG_HARDWARE));
        assert!(
            !attempts[1].1,
            "software fallback must report hardware=false"
        );
    }

    #[test]
    fn non_hardware_enumeration_never_reports_hardware() {
        for (flags, hardware) in enumeration_attempts(false) {
            assert!(!flags.contains(MFT_ENUM_FLAG_HARDWARE));
            assert!(!hardware);
        }
    }

    #[test]
    fn encoder_probe_rejects_candidates_that_cannot_encode_and_rebuilds_successes() {
        let mut probed = false;
        let mut rebuilt = false;
        let rejected: Result<u32> = probe_candidate(
            7,
            |_| {
                probed = true;
                Err(anyhow!("simulated probe encode failure"))
            },
            || {
                rebuilt = true;
                Ok(9)
            },
        );
        assert!(rejected.is_err(), "probe failure must reject the candidate");
        assert!(probed);
        assert!(!rebuilt, "a rejected probe must not build a replacement");

        // Both hardware and software candidates must pass a real encode probe. Successful
        // candidates are rebuilt so probe frames and timestamps cannot leak into replay.
        let accepted = probe_candidate(7, |_| Ok(()), || Ok(9)).expect("probe success");
        assert_eq!(accepted, 9);
    }

    #[test]
    fn h264_encoder_produces_keyframe_and_sequence_header() {
        let mut enc = VideoEncoder::new(320, 240, 30, 4_000_000, true).expect("h264 encoder");
        assert!(!enc.name().is_empty());
        let frame = solid_bgra(320, 240, [30, 120, 200]);
        let mut samples = Vec::new();
        for i in 0..12 {
            let f = solid_bgra(320, 240, [(i * 15) as u8, 120, 200]);
            samples.extend(enc.encode(&f, 320 * 4).expect("encode frame"));
        }
        samples.extend(enc.finish().expect("flush"));
        assert!(!samples.is_empty(), "encoder produced no samples");
        assert!(samples.iter().any(|s| s.keyframe), "no keyframe in output");
        assert!(
            !enc.sequence_header().is_empty(),
            "no SPS/PPS sequence header"
        );
        let _ = frame;
    }

    #[test]
    fn aac_encoder_produces_samples() {
        let mut enc = AudioEncoder::new(128_000).expect("aac encoder");
        let pcm = vec![0i16; 1024 * 2 * 4];
        let mut out = Vec::new();
        for _ in 0..4 {
            out.extend(enc.encode(&pcm).expect("encode audio"));
        }
        out.extend(enc.finish().expect("flush audio"));
        assert!(!out.is_empty(), "AAC encoder produced no samples");
    }

    #[test]
    fn keyframe_detection_handles_annex_b() {
        // IDR NAL (type 5) after a 4-byte start code is a keyframe; a non-IDR slice is not.
        assert!(h264_is_keyframe(&[0, 0, 0, 1, 0x65, 0x88]));
        assert!(!h264_is_keyframe(&[0, 0, 0, 1, 0x41, 0x88]));
        assert!(h264_is_keyframe(&[0, 0, 1, 0x67]));
    }
}

#[cfg(test)]
mod mux_tests {
    use super::*;
    use windows::Win32::Media::MediaFoundation::{
        MFCreateFile, MFCreateMPEG4MediaSink, MFCreateSinkWriterFromMediaSink, MF_ACCESSMODE_WRITE,
        MF_FILEFLAGS_NONE, MF_MPEG4SINK_MOOV_BEFORE_MDAT, MF_OPENMODE_DELETE_IF_EXIST,
    };

    fn solid_bgra(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
        let mut v = vec![0u8; (w * h * 4) as usize];
        for px in v.as_chunks_mut::<4>().0 {
            px[0] = c[0];
            px[1] = c[1];
            px[2] = c[2];
            px[3] = 255;
        }
        v
    }

    #[test]
    fn encoded_samples_mux_into_playable_mp4() {
        crate::encoder::init_media().unwrap();
        let w = 320u32;
        let h = 240u32;
        let fps = 30u32;
        let mut enc = VideoEncoder::new(w, h, fps, 4_000_000, true).expect("h264 encoder");
        let mut samples = Vec::new();
        for i in 0..30 {
            let f = solid_bgra(w, h, [(i * 8) as u8, 100, 200]);
            samples.extend(enc.encode(&f, (w * 4) as usize).expect("encode"));
        }
        samples.extend(enc.finish().expect("flush"));
        assert!(!samples.is_empty());

        let dir = std::env::temp_dir().join(format!("cv-mux-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("muxed.mp4");
        let wide: Vec<u16> = out
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let stream = MFCreateFile(
                MF_ACCESSMODE_WRITE,
                MF_OPENMODE_DELETE_IF_EXIST,
                MF_FILEFLAGS_NONE,
                windows::core::PCWSTR(wide.as_ptr()),
            )
            .expect("file stream");
            let sink =
                MFCreateMPEG4MediaSink(&stream, enc.output_type(), None).expect("mpeg4 sink");
            let mut attrs_opt: Option<windows::Win32::Media::MediaFoundation::IMFAttributes> = None;
            windows::Win32::Media::MediaFoundation::MFCreateAttributes(&mut attrs_opt, 2).unwrap();
            let attrs = attrs_opt.unwrap();
            let _ = attrs.SetUINT32(&MF_MPEG4SINK_MOOV_BEFORE_MDAT, 1);
            let writer = MFCreateSinkWriterFromMediaSink(&sink, &attrs).expect("writer from sink");
            let stream_id = writer.AddStream(enc.output_type()).expect("add stream");
            writer
                .SetInputMediaType(stream_id, enc.output_type(), None)
                .expect("set input");
            writer.BeginWriting().expect("begin");
            for s in &samples {
                let buf = MFCreateMemoryBuffer(s.data.len() as u32).unwrap();
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut max_len = 0u32;
                buf.Lock(&mut ptr, Some(&mut max_len), None).unwrap();
                std::ptr::copy_nonoverlapping(s.data.as_ptr(), ptr, s.data.len());
                buf.Unlock().unwrap();
                buf.SetCurrentLength(s.data.len() as u32).unwrap();
                let smp = MFCreateSample().unwrap();
                smp.AddBuffer(&buf).unwrap();
                smp.SetSampleTime(s.pts_100ns).unwrap();
                smp.SetSampleDuration(10_000_000 / fps as i64).unwrap();
                writer.WriteSample(stream_id, &smp).unwrap();
            }
            writer.Finalize().expect("finalize");
        }
        let player = crate::player::ClipPlayer::open(&out).expect("open muxed clip");
        assert!(
            (player.duration - 1.0).abs() < 0.3,
            "duration {}",
            player.duration
        );
        assert_eq!((player.width, player.height), (w, h));
        drop(player);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod ring_mux_tests {
    use super::*;
    use crate::replay_encoded::EncodedReplayBuffer;
    use crate::replay_memory::ReplayMemory;

    fn solid_bgra(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
        let mut v = vec![0u8; (w * h * 4) as usize];
        for px in v.as_chunks_mut::<4>().0 {
            px[0] = c[0];
            px[1] = c[1];
            px[2] = c[2];
            px[3] = 255;
        }
        v
    }

    #[test]
    fn encoded_ring_drain_remuxes_into_playable_mp4() {
        let w = 320u32;
        let h = 240u32;
        let fps = 30u32;
        let mut enc = VideoEncoder::new(w, h, fps, 4_000_000, true).expect("h264 encoder");
        let mut ring =
            EncodedReplayBuffer::new(10.0, fps, w, h, "H.264", ReplayMemory::new(8 * 1024 * 1024));
        for i in 0..30 {
            let f = solid_bgra(w, h, [(i * 8) as u8, 100, 200]);
            for s in enc.encode(&f, (w * 4) as usize).expect("encode") {
                ring.push_video(s);
            }
        }
        for s in enc.finish().expect("flush") {
            ring.push_video(s);
        }
        ring.set_codec_config(enc.sequence_header(), &[]);
        assert!(ring.has_keyframe());
        let drain = ring.drain();
        assert!(!drain.video.is_empty());
        assert_eq!(drain.video[0].pts_100ns, 0);

        let dir = std::env::temp_dir().join(format!("cv-ring-mux-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("ring.mp4");
        mux_drain_to_mp4(&out, &drain, 4_000_000, fps).expect("mux drain");
        let player = crate::player::ClipPlayer::open(&out).expect("open remuxed clip");
        assert!(
            (player.duration - 1.0).abs() < 0.35,
            "duration {}",
            player.duration
        );
        assert_eq!((player.width, player.height), (w, h));
        drop(player);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
