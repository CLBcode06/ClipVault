//! Media Foundation H.264/HEVC MP4 recording. No external encoder executable is required.
use crate::capture::Frame;
use anyhow::{anyhow, Context, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use windows::core::GUID;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFSample, IMFSinkWriter, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFCreateSinkWriterFromURL, MFMediaType_Audio, MFMediaType_Video, MFStartup,
    MFTranscodeContainerType_MPEG4, MFVideoFormat_H264, MFVideoFormat_HEVC,
    MFVideoInterlace_Progressive, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_LEVEL, MF_MT_MPEG2_PROFILE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SINK_WRITER_DISABLE_THROTTLING, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

static MF_INIT: Once = Once::new();
static MF_OK: AtomicBool = AtomicBool::new(false);

pub(crate) fn init_media() -> Result<()> {
    MF_INIT.call_once(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if MFStartup(MF_VERSION, 0).is_ok() {
            MF_OK.store(true, Ordering::Relaxed);
        }
    });
    if MF_OK.load(Ordering::Relaxed) {
        Ok(())
    } else {
        Err(anyhow!(
            "Windows Media Foundation could not be initialized (Media Feature Pack may be missing)"
        ))
    }
}

fn pack_u32_pair(a: u32, b: u32) -> u64 {
    ((a as u64) << 32) | b as u64
}

/// Choose an encoder frame size. NV12 requires even dimensions; pad odd dimensions up
/// rather than cropping captured pixels. Optional limits are applied before even alignment.
pub fn enc_size(frame_w: u32, frame_h: u32, limit_w: u32, limit_h: u32) -> (u32, u32) {
    let mut w = frame_w.max(2);
    let mut h = frame_h.max(2);
    if limit_w >= 2 && limit_w < w {
        w = limit_w;
    }
    if limit_h >= 2 && limit_h < h {
        h = limit_h;
    }
    (w.saturating_add(w % 2), h.saturating_add(h % 2))
}

fn configure_output(
    writer: &IMFSinkWriter,
    width: u32,
    height: u32,
    fps: u32,
    bitrate: u32,
    prefer_h264: bool,
) -> Result<(u32, bool)> {
    unsafe {
        let try_codec = |is_h264: bool| -> Result<u32> {
            let out = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out.SetGUID(
                &MF_MT_SUBTYPE,
                if is_h264 {
                    &MFVideoFormat_H264
                } else {
                    &MFVideoFormat_HEVC
                },
            )?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            out.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height))?;
            out.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1))?;
            out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
            if is_h264 {
                // Main profile (77) at level 4.2 (42) provides broad player compatibility.
                let _ = out.SetUINT32(&MF_MT_MPEG2_PROFILE, 77);
                let _ = out.SetUINT32(&MF_MT_MPEG2_LEVEL, 42);
            }
            // HEVC output from the Media Foundation sink defaults to a container sample entry the
            // Windows HEVC Video Extensions can decode; H.264 is preferred when available.
            let stream = writer.AddStream(&out)?;
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(
                &MF_MT_SUBTYPE,
                &windows::Win32::Media::MediaFoundation::MFVideoFormat_NV12,
            )?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            input.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height))?;
            input.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1))?;
            input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, width)?;

            writer.SetInputMediaType(stream, &input, None)?;
            Ok(stream)
        };
        // The Microsoft Media Foundation H.264 encoder fails AddStream on some systems while the
        // HEVC encoder works; try H.264 first when requested, then HEVC, and strictly honour an
        // explicit H.265 preference before falling back.
        if prefer_h264 {
            if let Ok(s) = try_codec(true) {
                return Ok((s, true));
            }
            match try_codec(false) {
                Ok(s) => return Ok((s, false)),
                Err(e) => return Err(anyhow!("No H.264/HEVC encoder available: {e}")),
            }
        }
        // Explicit H.265 is still allowed to fall back so a recording is never lost.
        match try_codec(false) {
            Ok(s) => Ok((s, false)),
            Err(_) => try_codec(true)
                .map(|s| (s, true))
                .map_err(|e| anyhow!("No HEVC/H.264 encoder available: {e}")),
        }
    }
}

/// Convert one BGRA frame into an NV12 plane (`dst` must be width*height*3/2 bytes).
/// Shared by the recording sink writer and the continuous replay encoder so the colour
/// conversion (and therefore the recorded picture) is identical on both paths.
#[allow(dead_code)]
pub(crate) fn bgra_to_nv12(bgra: &[u8], stride: usize, width: u32, height: u32, dst: &mut [u8]) {
    let w = width as usize;
    let h = height as usize;
    let y_size = w * h;
    for y in 0..h {
        let src_row = &bgra[y * stride..y * stride + w * 4];
        let dst_offset = y * w;
        for x in 0..w {
            let p = &src_row[x * 4..x * 4 + 4];
            let b = p[0] as i32;
            let g = p[1] as i32;
            let r = p[2] as i32;
            let yy = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            dst[dst_offset + x] = yy.clamp(16, 235) as u8;
        }
    }
    let uv_row = (w / 2) * 2;
    for yy in 0..(h / 2) {
        let src_y = yy * 2;
        let src_row = &bgra[src_y * stride..src_y * stride + w * 4];
        let base = y_size + yy * uv_row;
        for x in 0..(w / 2) {
            let p = &src_row[x * 2 * 4..x * 2 * 4 + 4];
            let b = p[0] as i32;
            let g = p[1] as i32;
            let r = p[2] as i32;
            let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            dst[base + x * 2] = u.clamp(16, 240) as u8;
            dst[base + x * 2 + 1] = v.clamp(16, 240) as u8;
        }
    }
}

#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn write_nv12_sample(
    writer: &IMFSinkWriter,
    stream: u32,
    width: u32,
    height: u32,
    bgra: &[u8],
    stride: usize,
    timestamp: i64,
    duration: i64,
) -> Result<()> {
    let y_size = (width as usize * height as usize) as u32;
    let uv_size = ((width as usize * height as usize) / 2) as u32;
    let buffer = unsafe { MFCreateMemoryBuffer(y_size + uv_size)? };
    unsafe {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len = 0u32;
        buffer.Lock(&mut ptr, Some(&mut max_len), None)?;
        let dst = std::slice::from_raw_parts_mut(ptr, (y_size + uv_size) as usize);
        bgra_to_nv12(bgra, stride, width, height, dst);
        buffer.Unlock()?;
        buffer.SetCurrentLength(y_size + uv_size)?;
        let sample: IMFSample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(timestamp)?;
        sample.SetSampleDuration(duration)?;
        writer.WriteSample(stream, &sample)?;
    }
    Ok(())
}

fn write_audio_sample(
    writer: &IMFSinkWriter,
    stream: u32,
    pcm: &[f32],
    timestamp: i64,
    duration: i64,
) -> Result<()> {
    if pcm.len() < 2 {
        return Ok(());
    }
    let bytes_len = (pcm.len() * 2) as u32;
    unsafe {
        let buffer = MFCreateMemoryBuffer(bytes_len)?;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len = 0u32;
        buffer.Lock(&mut ptr, Some(&mut max_len), None)?;
        let pcm16 = std::slice::from_raw_parts_mut(ptr as *mut i16, pcm.len());
        for (dst, sample) in pcm16.iter_mut().zip(pcm.iter()) {
            *dst = (*sample * 32767.0).clamp(-32768.0, 32767.0) as i16;
        }
        buffer.Unlock()?;
        buffer.SetCurrentLength(bytes_len)?;
        let sample: IMFSample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(timestamp)?;
        sample.SetSampleDuration(duration)?;
        writer.WriteSample(stream, &sample)?;
    }
    Ok(())
}

fn configure_audio(writer: &IMFSinkWriter) -> Result<Option<u32>> {
    unsafe {
        let out = MFCreateMediaType()?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        out.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        out.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, crate::audio::SAMPLE_RATE)?;
        out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
        out.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        let stream = match writer.AddStream(&out) {
            Ok(s) => s,
            Err(_) => return Ok(None),
        };
        let input = MFCreateMediaType()?;
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        input.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        input.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        input.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, crate::audio::SAMPLE_RATE)?;
        input.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        input.SetUINT32(
            &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
            crate::audio::SAMPLE_RATE * 4,
        )?;
        if writer.SetInputMediaType(stream, &input, None).is_err() {
            return Ok(None);
        }
        Ok(Some(stream))
    }
}

/// Record until the duration elapses or stop is set. `grab` provides BGRA frames.
/// `stop_note` receives a human-readable reason when the recording ended early for an external
/// reason (currently only the disk-space guard); the clip is still finalized and saved.
#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
pub fn record_to_mp4<F>(
    out_path: &Path,
    duration: f64,
    fps: crate::capture_mode::FpsSetting,
    bitrate_bps: u32,
    prefer_h264: bool,
    stop: Arc<AtomicBool>,
    audio: Arc<std::sync::Mutex<crate::audio::AudioPipe>>,
    fallback_w: u32,
    fallback_h: u32,
    stop_note: &std::sync::Mutex<Option<String>>,
    grab: &mut F,
) -> Result<()>
where
    F: FnMut() -> Result<Frame>,
{
    use crate::capture_mode::FpsSetting;
    init_media()?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let start = Instant::now();
    let deadline = duration
        .is_finite()
        .then(|| Duration::from_secs_f64(duration.max(0.5)));
    // Unlimited: capture back to back with no fixed cadence; every sample is timestamped and
    // sized from the capture clock (wall-clock elapsed time), so the container is genuinely
    // variable-frame-rate and the duration stays equal to wall time. A nominal rate is only
    // put in the track header for players that expect a frame-rate field.
    let unlimited = matches!(fps, FpsSetting::Unlimited);
    let nominal_fps = fps.nominal().unwrap_or(60).max(1);
    let frame_time = Duration::from_secs_f64(1.0 / nominal_fps as f64);
    // Hold the first frame before creating the sink writer so output dimensions are known.
    let first = grab().context("grab first frame")?;
    // Media Foundation NV12 input requires even dimensions, while captured frames (e.g. WGC
    // window textures) can be any size. Keep the full frame and pad odd dimensions up by at most
    // one pixel rather than cropping; `write_nv12_sample` only reads `width` columns from each
    // stride-wide row and the padded edge is filled by the converter.
    let (width, height) = enc_size(first.width, first.height, fallback_w, fallback_h);
    let frames_per_audio_chunk = (crate::audio::SAMPLE_RATE / nominal_fps).max(1);
    let audio_index: i64 = 0;

    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 3)?;
        let attrs = attrs.ok_or_else(|| anyhow!("Media attributes unavailable"))?;
        let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
        // Replay clips are offline jobs: do not pace compressed writes against the media clock.
        let _ = attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1);
        let _ = attrs.SetGUID(
            &MFTranscodeContainerType_MPEG4,
            &MFTranscodeContainerType_MPEG4,
        );
        let wide: Vec<u16> = out_path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let writer: IMFSinkWriter =
            MFCreateSinkWriterFromURL(windows::core::PCWSTR(wide.as_ptr()), None, &attrs)
                .context("MFCreateSinkWriterFromURL")?;
        let (stream, _is_h264) = configure_output(
            &writer,
            width,
            height,
            nominal_fps,
            bitrate_bps,
            prefer_h264,
        )?;
        // Poison-safe: a poisoned audio lock is recovered and reported to the log, never treated
        // as "no audio" (which silently produced a video-only clip).
        let audio_available = crate::sync::lock_named(&audio, "audio capture state").available();
        let audio_stream = if audio_available {
            configure_audio(&writer)?
        } else {
            None
        };
        writer.BeginWriting()?;

        let frame_dur = 10_000_000i64 / nominal_fps as i64;
        // Video and audio both start at timeline 0 so the clip duration equals the recording time.
        let lead: i64 = 0;
        let mut written_frames: i64 = 0;
        let mut audio_written: i64 = 0; // stereo samples (frames) written to the AAC track
        let mut next_due = Instant::now();
        let mut result: Result<()> = Ok(());
        // Unlimited (VFR): each sample's duration is the gap to the next sample's timestamp.
        let mut last_ts: Option<i64> = None;

        // Video samples are timestamped from the wall clock rather than a fixed frame counter:
        // the sink writer is throttled (bounded memory), so if encoding cannot keep up with the
        // target FPS, frames land further apart on the timeline instead of shortening the clip.
        let mut write_frame = |frame: &Frame, el_ns: i64| -> Result<()> {
            let ts = lead + el_ns / 100;
            let dur = if unlimited {
                last_ts.map(|prev| (ts - prev).max(1)).unwrap_or(frame_dur)
            } else {
                frame_dur
            };
            if unlimited {
                last_ts = Some(ts);
            }
            write_nv12_sample(
                &writer,
                stream,
                width,
                height,
                &frame.bgra,
                frame.stride,
                ts,
                dur,
            )?;
            written_frames += 1;
            Ok(())
        };

        // Audio is written to match the same wall-clock timeline: bring the audio track up to the
        // timestamp of each video frame (e.g. 800 samples at 60 fps, 3200 at 15 fps).
        let mut write_audio_to = |astream: u32,
                                  audio_slot: &Arc<std::sync::Mutex<crate::audio::AudioPipe>>,
                                  el_ns: i64|
         -> Result<()> {
            let target_samples = (el_ns / 100) * crate::audio::SAMPLE_RATE as i64 / 10_000_000i64;
            let mut want = target_samples - audio_written;
            if want <= 0 {
                return Ok(());
            }
            want = want.min(crate::audio::SAMPLE_RATE as i64); // at most 1 s buffered per write
            let want = want as usize;
            // Always write the audio chunk: a poisoned lock is recovered (and logged), not
            // silently skipped, so the audio track does not drift out of sync with the video.
            let mut pipe = crate::sync::lock_named(audio_slot, "audio capture state");
            let pcm = pipe.next_chunk_now(want);
            let ts = lead + audio_written * 10_000_000i64 / crate::audio::SAMPLE_RATE as i64;
            let dur = want as i64 * 10_000_000i64 / crate::audio::SAMPLE_RATE as i64;
            write_audio_sample(&writer, astream, &pcm, ts, dur)?;
            audio_written += want as i64;
            Ok(())
        };

        let _ = (frames_per_audio_chunk, audio_index);
        write_frame(&first, 0)?;
        if let Some(astream) = audio_stream {
            write_audio_to(astream, &audio, 0)?;
        }
        // Keep the last valid image. WGC only delivers a new surface when the compositor
        // changes; a 24 fps video inside a 60 fps recording must still produce 60 timed samples.
        let mut last_frame = Some(first);
        next_due += frame_time;
        // Disk-space guard: check the output volume about once a second while recording. If the
        // volume runs low, stop looping, finalize what was recorded and report why via stop_note.
        let out_volume = out_path.parent().unwrap_or_else(|| Path::new("."));
        let mut last_disk_check = Instant::now();
        while deadline
            .map(|limit| start.elapsed() < limit)
            .unwrap_or(true)
            && !stop.load(Ordering::Relaxed)
        {
            if last_disk_check.elapsed() >= Duration::from_secs(1) {
                last_disk_check = Instant::now();
                if let Some(note) = crate::disk::should_stop(crate::disk::free_bytes(out_volume)) {
                    crate::log::error(format!("Recording stopped early: {note}"));
                    if let Ok(mut g) = stop_note.lock() {
                        *g = Some(note);
                    }
                    break;
                }
            }
            let now = Instant::now();
            if !unlimited && now < next_due {
                std::thread::sleep((next_due - now).min(Duration::from_millis(4)));
                continue;
            }
            let mut got_new_frame = false;
            if let Ok(frame) = grab() {
                if frame.width >= width && frame.height >= height {
                    last_frame = Some(frame);
                    got_new_frame = true;
                }
            }
            let el_ns = start.elapsed().as_nanos() as i64;
            if unlimited {
                // Unlimited mode records only actual newly delivered frames.
                if got_new_frame {
                    if let Some(frame) = last_frame.as_ref() {
                        if let Err(e) = write_frame(frame, el_ns) {
                            result = Err(e);
                            break;
                        }
                    }
                    if let Some(astream) = audio_stream {
                        if let Err(e) = write_audio_to(astream, &audio, el_ns) {
                            result = Err(e);
                            break;
                        }
                    }
                }
            } else {
                // Fixed-rate mode writes one sample per clock tick, repeating the last image
                // when WGC has no fresh compositor frame. Audio is advanced on the same clock,
                // not only when a new visual surface happens to arrive.
                if let Some(frame) = last_frame.as_ref() {
                    if let Err(e) = write_frame(frame, el_ns) {
                        result = Err(e);
                        break;
                    }
                }
                if let Some(astream) = audio_stream {
                    if let Err(e) = write_audio_to(astream, &audio, el_ns) {
                        result = Err(e);
                        break;
                    }
                }
            }
            if !unlimited {
                next_due += frame_time;
                if Instant::now() > next_due + frame_time * 3 {
                    next_due = Instant::now();
                }
            }
        }
        // Flush the audio track up to the final wall-clock position so it ends with the video.
        if let Some(astream) = audio_stream {
            let el_ns = start.elapsed().as_nanos() as i64;
            if let Err(e) = write_audio_to(astream, &audio, el_ns) {
                if result.is_ok() {
                    result = Err(e);
                }
            }
        }
        let _ = written_frames;
        match writer.Finalize() {
            Ok(_) => {}
            Err(e) => {
                if result.is_ok() {
                    result = Err(e.into());
                }
            }
        }
        result?;
    }
    // Verify that the container was finalized before reporting success.
    if std::fs::metadata(out_path)
        .map(|m| m.len() > 32)
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err(anyhow!("Encoder produced no output"))
    }
}

/// Encode replay-buffer frames that were stored JPEG-compressed (plus i16 stereo PCM audio
/// chunks) into an MP4. Frames are decoded back to BGRA one at a time so only a single
/// uncompressed frame is ever held in memory.
pub fn encode_replay_to_mp4(
    out_path: &Path,
    drain: &crate::replay::ReplayDrain,
    bitrate_bps: u32,
    prefer_h264: bool,
) -> Result<()> {
    init_media()?;
    if drain.frames.is_empty() {
        return Err(anyhow!("Replay buffer has no frames"));
    }
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let fps = drain.fps.max(1);
    let first = &drain.frames[0];
    let (width, height) = enc_size(first.width, first.height, 0, 0);
    let chunk_frames = (crate::audio::SAMPLE_RATE / fps).max(1) as usize;
    let has_audio = !drain.audio.is_empty();
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 3)?;
        let attrs = attrs.ok_or_else(|| anyhow!("Media attributes unavailable"))?;
        let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
        // Replay clips are offline encodes: disable sink-writer pacing.
        let _ = attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1);
        let _ = attrs.SetGUID(
            &MFTranscodeContainerType_MPEG4,
            &MFTranscodeContainerType_MPEG4,
        );
        let wide: Vec<u16> = out_path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let writer: IMFSinkWriter =
            MFCreateSinkWriterFromURL(windows::core::PCWSTR(wide.as_ptr()), None, &attrs)
                .context("MFCreateSinkWriterFromURL")?;
        let (stream, _is_h264) =
            configure_output(&writer, width, height, fps, bitrate_bps, prefer_h264)?;
        let audio_stream = if has_audio {
            configure_audio(&writer)?
        } else {
            None
        };
        writer.BeginWriting()?;
        let frame_dur = 10_000_000i64 / fps as i64;
        // Every buffered frame slot i owns timestamp i * frame_dur (or its measured PTS for an
        // Unlimited replay), and audio chunk i is paired with slot i. A slot whose JPEG fails
        // to decode (or is smaller than the encoder surface) is filled by repeating the most
        // recent good frame, so the video timeline keeps its original timing and audio never
        // shifts against video.
        let pts_100ns = |i: usize| -> i64 {
            if drain.variable {
                drain.frames[i].pts_us as i64 * 10
            } else {
                i as i64 * frame_dur
            }
        };
        let slot_dur = |i: usize| -> i64 {
            if drain.variable {
                if i + 1 < drain.frames.len() {
                    (pts_100ns(i + 1) - pts_100ns(i)).max(1)
                } else {
                    frame_dur
                }
            } else {
                frame_dur
            }
        };
        let mut last_good: Option<usize> = None;
        for (i, bf) in drain.frames.iter().enumerate() {
            let ts = pts_100ns(i);
            let dur = slot_dur(i);
            let decoded = if bf.width >= width && bf.height >= height {
                crate::jpeg::decode_jpeg(&bf.jpeg)
                    .ok()
                    .filter(|(fw, fh, _)| *fw >= width && *fh >= height)
            } else {
                None
            };
            match decoded {
                Some((fw, _fh, bgra)) => {
                    write_nv12_sample(
                        &writer,
                        stream,
                        width,
                        height,
                        &bgra,
                        (fw * 4) as usize,
                        ts,
                        dur,
                    )?;
                    last_good = Some(i);
                }
                None => {
                    // Repeat the previous good frame for this slot (decoded again so only one
                    // uncompressed frame is in memory at a time). Slots before the first good
                    // frame have no picture to repeat and are left empty.
                    if let Some(prev) = last_good {
                        if let Ok((fw, fh, bgra)) =
                            crate::jpeg::decode_jpeg(&drain.frames[prev].jpeg)
                        {
                            if fw >= width && fh >= height {
                                write_nv12_sample(
                                    &writer,
                                    stream,
                                    width,
                                    height,
                                    &bgra,
                                    (fw * 4) as usize,
                                    ts,
                                    dur,
                                )?;
                            }
                        }
                    }
                }
            }
        }
        if let Some(astream) = audio_stream {
            // Reuse one scratch allocation for all chunks rather than cloning a fresh Vec for
            // every audio sample. The PCM values, padding, timestamps and encoded output stay
            // identical; only the temporary allocation pattern changes. Take one chunk per
            // frame slot so chunk i always stays on slot i's timestamp (its real length and
            // the measured slot time for an Unlimited replay).
            let mut pcm = Vec::new();
            let slots = drain.frames.len();
            for (i, chunk) in drain.audio.iter().take(slots).enumerate() {
                let sample_frames = (chunk.len() / 2) as i64;
                let audio_dur = 10_000_000i64 * sample_frames / crate::audio::SAMPLE_RATE as i64;
                // Fixed-rate chunks are padded to the nominal per-frame size (unchanged
                // behaviour); Unlimited chunks already carry exactly the samples for their gap.
                let target = if drain.variable {
                    chunk.len()
                } else {
                    chunk_frames * 2
                };
                crate::replay_memory::reuse_audio_chunk(&mut pcm, chunk, target);
                write_audio_i16(&writer, astream, &pcm, pts_100ns(i), audio_dur)?;
            }
        }
        if let Err(e) = writer.Finalize() {
            return Err(e.into());
        }
    }
    if std::fs::metadata(out_path)
        .map(|m| m.len() > 32)
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err(anyhow!("Encoder produced no output"))
    }
}

fn write_audio_i16(
    writer: &IMFSinkWriter,
    stream: u32,
    pcm: &[i16],
    timestamp: i64,
    duration: i64,
) -> Result<()> {
    if pcm.len() < 2 {
        return Ok(());
    }
    let bytes_len = (pcm.len() * 2) as u32;
    unsafe {
        let buffer = MFCreateMemoryBuffer(bytes_len)?;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len = 0u32;
        buffer.Lock(&mut ptr, Some(&mut max_len), None)?;
        std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, ptr, bytes_len as usize);
        buffer.Unlock()?;
        buffer.SetCurrentLength(bytes_len)?;
        let sample: IMFSample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(timestamp)?;
        sample.SetSampleDuration(duration)?;
        writer.WriteSample(stream, &sample)?;
    }
    Ok(())
}

/// Extract the duration of an MP4 using Media Foundation's property store is avoided here:
/// the recording layer already knows the measured duration and the library uses that value.
#[allow(dead_code)]
pub fn mf_h264_guid() -> GUID {
    MFVideoFormat_H264
}

#[allow(dead_code)]
/// Best-effort detection of a hardware H.264 encoder (Media Foundation MFT). Used by the v0.3.0
/// replay path to decide whether to encode continuously in hardware or fall back to the JPEG
/// replay buffer. Returns false on any failure (no hardware encoder, MF unavailable, etc.).
pub fn hardware_h264_encoder_available() -> bool {
    if init_media().is_err() {
        return false;
    }
    unsafe {
        use windows::Win32::Media::MediaFoundation::{
            MFMediaType_Video, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_NV12,
            MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
            MFT_REGISTER_TYPE_INFO,
        };
        use windows::Win32::System::Com::CoTaskMemFree;
        let input = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_NV12,
        };
        let output = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let mut activates: *mut Option<windows::Win32::Media::MediaFoundation::IMFActivate> =
            std::ptr::null_mut();
        let mut count = 0u32;
        let hr = MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &mut activates,
            &mut count,
        );
        if hr.is_err() || count == 0 || activates.is_null() {
            if !activates.is_null() {
                CoTaskMemFree(Some(activates as *const _));
            }
            return false;
        }
        // Release each activate object before freeing the array.
        for i in 0..count as usize {
            let slot = activates.add(i);
            let obj = std::ptr::read(slot);
            drop(obj);
        }
        CoTaskMemFree(Some(activates as *const _));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Frame;
    use crate::replay::ReplayBuffer;

    fn solid_frame(w: u32, h: u32, color: [u8; 3]) -> Frame {
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[0] = color[0];
            px[1] = color[1];
            px[2] = color[2];
            px[3] = 255;
        }
        Frame {
            width: w,
            height: h,
            bgra,
            stride: (w * 4) as usize,
        }
    }

    #[test]
    fn encoder_size_pads_to_even_instead_of_cropping_to_sixteen() {
        assert_eq!(enc_size(1920, 1080, 0, 0), (1920, 1080));
        assert_eq!(enc_size(1366, 768, 0, 0), (1366, 768));
        assert_eq!(enc_size(1921, 1081, 0, 0), (1922, 1082));
        assert_eq!(enc_size(3840, 2160, 1920, 1080), (1920, 1080));
    }

    #[test]
    fn replay_encode_1080p_keeps_exact_dimensions() {
        let fps = 15u32;
        let mut buffer = ReplayBuffer::new(5.0, fps, 1920, 1080);
        for i in 0..2 {
            let frame = solid_frame(1920, 1080, [(i * 40) as u8, 80, 160]);
            buffer.push(&frame, vec![0i16; 3200]);
        }
        let drain = buffer.drain();
        let dir = std::env::temp_dir().join(format!(
            "clipvault-encoder-1080p-test-{}-{}",
            std::process::id(),
            crate::library::now_millis()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("replay-1080p.mp4");
        encode_replay_to_mp4(&out, &drain, 12_000_000, true).expect("encode 1080p replay");
        let player = crate::player::ClipPlayer::open(&out).expect("open 1080p clip");
        assert_eq!(
            (player.width, player.height),
            (1920, 1080),
            "1080p output must not be cropped to a multiple of 16"
        );
        assert!(player.has_audio, "audio track missing");
        drop(player);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replay_encode_keeps_timeline_and_audio_paired_when_frames_are_bad() {
        let fps = 15u32;
        let n = 10usize;
        let mut buffer = ReplayBuffer::new(5.0, fps, 320, 240);
        for i in 0..n {
            let frame = if i == 6 {
                solid_frame(160, 120, [20, 200, 20])
            } else {
                solid_frame(320, 240, [(i * 20) as u8, 40, 200])
            };
            buffer.push(&frame, vec![(i as i16) * 100; 3200]);
        }
        let mut drain = buffer.drain();
        // Corrupt one frame's JPEG so it cannot be decoded.
        drain.frames[3].jpeg = vec![0xff, 0xd8, 0x00, 0x01, 0x02, 0x03];
        let dir = std::env::temp_dir().join(format!(
            "clipvault-encoder-test-{}-{}",
            std::process::id(),
            crate::library::now_millis()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("replay.mp4");
        encode_replay_to_mp4(&out, &drain, 4_000_000, true).expect("encode replay");
        let player = crate::player::ClipPlayer::open(&out).expect("open encoded clip");
        let expected = n as f64 / fps as f64;
        assert!(player.has_audio, "audio track missing");
        assert!((player.duration - expected).abs() <= 0.12, "duration {:.3}s should stay close to {:.3}s (bad frames must not shorten the timeline)", player.duration, expected);
        assert_eq!((player.width, player.height), (320, 240));
        drop(player);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
