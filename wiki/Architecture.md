# Architecture

ClipVault is a single Rust binary (`clipvault.exe`, crate `clipvault`) using the `windows` crate
for Win32/WinRT/DirectX/Media Foundation bindings. No external tools (FFmpeg, .NET runtimes,
Electron) are needed.

## Source layout

| File | Responsibility |
| --- | --- |
| `src/main.rs` | CLI (`--root`, `--self-test`, `--probe`, `--version`, `--help`), DPI awareness, UI thread, self-test |
| `src/ui.rs` | Owner-drawn GDI dashboard, preview modal, in-app player controls, system tray icon/menu, hotkeys |
| `src/engine.rs` | Foreground target tracking, replay buffer worker, clip/replay/recording orchestration, library finalization, storage cleanup |
| `src/capture.rs` | Frame acquisition: WGC → Desktop Duplication → GDI BitBlt; `ReplayCapture`; screenshot writer; recording thread |
| `src/encoder.rs` | Media Foundation sink writer: H.264/HEVC video + AAC audio, live (wall-clock) and replay (JPEG-stream) encoders |
| `src/audio.rs` | WASAPI shared-mode capture (microphone) + loopback (system/recipient audio), resamplers, mixer (`AudioPipe`) |
| `src/replay.rs` | Rolling pre-roll buffer: compressed frames + i16 PCM audio, time/size caps |
| `src/jpeg.rs` | WIC JPEG encode/decode used by the replay buffer |
| `src/player.rs` | Media Foundation `IMFSourceReader` video/audio decode + WinMM `waveOut` playback thread |
| `src/png.rs` | Lossless PNG writer (zlib deflate via `miniz_oxide`, adaptive filters) |
| `src/game.rs`, `src/catalog.rs` | Foreground window/process detection, browser/game classification, game rules |
| `src/library.rs` | Library index, capture folders, metadata, auto-cleanup, settings persistence |
| `src/models.rs`, `src/winrt.rs` | Shared data models (`Settings`, `MediaItem`, `Snapshot`, …) and capture capability probe |

## Capture pipeline

1. **Target tracking** (`game::current_target`): reads the foreground window, its process image
   name/path, class and title; classifies it into category/game/browser page; computes the
   physical-pixel rectangle. ClipVault's own window is never a target.
2. **Frame source** (`capture.rs`): Windows Graphics Capture for a window handle, DXGI Desktop
   Duplication for a screen rectangle, GDI `BitBlt` as the last fallback. Frames are BGRA.
3. **Replay buffer** (`engine.rs` + `replay.rs`): a background thread at 15 fps grabs the
   foreground target, encodes each frame to JPEG (WIC) and pairs it with the mixed 16-bit audio
   chunk. Pressing F8 drains the buffer, and a save thread decodes frames one by one and encodes
   them to MP4.
4. **Live recording** (`capture::start_recording` + `encoder::record_to_mp4`): a capture thread
   grabs frames at the target FPS, converts BGRA→NV12 and writes samples to a Media Foundation
   sink writer; audio chunks are pulled from `AudioPipe` in step with wall-clock time. On stop,
   the sink writer is finalized and the file is moved into the library.
5. **Finalization** (`engine::finalize_clip`): the temporary MP4 is moved to
   `<Captures>/<Category>/<slug>/`, dimensions are probed, a `MediaItem` is recorded, storage
   cleanup is enforced, and the UI is refreshed.

## Audio pipeline

`AudioPipe` opens the selected (or default) microphone capture endpoint and the default render
endpoint with `AUDCLNT_STREAMFLAGS_LOOPBACK`. Each endpoint has a `Stream` that reads packets in
the mix format (float or 16/24/32-bit PCM), converts to stereo float, resamples linearly to
48 kHz, and buffers in a FIFO. `next_chunk(frames)` returns `frames` stereo samples mixed from
both sources (silence where a source is missing). `next_chunk_now` is the non-paced variant used
by wall-clock-driven live recording.

## Encoding parameters

- **Video**: H.264 (Main profile) preferred when `encoder != "H.265"`; HEVC fallback. Output
  size is the largest 16-px-aligned area of the first captured frame (`enc_size`). Bitrate =
  `bitrate_mbps × quality factor` (Low 0.5, Medium 0.75, High 1.0, Ultra 1.5), clamped 2–150
  Mbps.
- **Audio**: AAC, 48 kHz, stereo, 16-bit input, ~24 KB/s output.
- **Timeline**: live recordings use wall-clock timestamps (starting at 0) with audio brought up
  to the same position; replay clips use fixed `1 / fps` spacing (default 15 fps).
- **MP4**: Media Foundation sink writer with `MFTranscodeContainerType_MPEG4`; hardware
  transforms enabled; throttling left at its default (bounded memory).

## Threading

| Thread | Stack | Purpose |
| --- | --- | --- |
| `clipvault-ui` | 48 MB | Message loop, painting, input (large stack for GDI/MF finalization routines) |
| `clipvault-replay` | 32 MB | Replay buffer capture/JPEG loop |
| `clipvault-replay-save` | 48 MB | Replay clip encode + finalize |
| `clipvault-capture` | 24 MB | Live recording capture + encode |
| `clipvault-finalize` | 48 MB | Joins the capture thread and finalizes the clip |
| `clipvault-audio-play` | 4 MB | WinMM `waveOut` playback for the in-app player |

The UI stays responsive because recording/replay encoding and player audio run on their own
threads; the player's `tick()` only decodes due frames and queues audio.
