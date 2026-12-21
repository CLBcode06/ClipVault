# Architecture

ClipVault is a single Rust binary (`clipvault.exe`, crate `clipvault`) using the `windows` crate for Win32/WinRT/DirectX/Media Foundation bindings. No external tools (FFmpeg, .NET runtimes, Electron) are needed at runtime. Release packaging uses Inno Setup to produce a per-user Windows installer around that executable.

## Source layout

| File | Responsibility |
| --- | --- |
| `src/main.rs` | CLI (`--root`, `--self-test`, `--probe`, `--version`, `--help`), DPI awareness, UI thread, self-test |
| `src/ui.rs` | Owner-drawn GDI dashboard, preview modal, hover/screenshot preview caching, in-app player controls and direct frame presentation, COM STA folder-picker bridge, system tray icon/menu, hotkeys, close/exit confirmation |
| `src/engine.rs` | Foreground target tracking, replay orchestration (including 15-second alt-tab grace and mark-as-game), bounded JPEG replay worker, background replay/recording startup guards, clip/replay/recording orchestration, library finalization, storage cleanup, storage-root switching |
| `src/capture.rs` | Frame acquisition: WGC → Desktop Duplication → GDI BitBlt; `ReplayCapture`; cropped screenshot writer; recording thread |
| `src/encoder.rs` | Media Foundation sink writer: H.264/HEVC video + AAC audio, live (wall-clock) and JPEG replay (re-encode) encoders |
| `src/live_encode.rs` | Continuous hardware H.264/AAC replay ring encoders and pass-through MP4 mux for F8 |
| `src/audio.rs` | Dedicated `clipvault-audio-capture` WASAPI shared-mode microphone + loopback worker, bounded resamplers/queue, mixer (`AudioPipe`) |
| `src/replay.rs`, `src/replay_encoded.rs`, `src/replay_memory.rs` | Rolling pre-roll buffers: JPEG+PCM and encoded H.264/AAC samples, adaptive shared payload budget/accounting |
| `src/startup.rs` | Per-user Windows startup registration through `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` |
| `src/storage.rs` | Windows Videos Known Folder resolver (`SHGetKnownFolderPath` + `FOLDERID_Videos`) and default media root |
| `src/jpeg.rs` | WIC JPEG encode/decode used by the replay buffer |
| `src/player.rs` | COM apartment guard, background `clipvault-player-decode` worker (`IMFSourceReader` video/audio decode, snapshot publication), UI frame notification, bounded WinMM `waveOut` playback thread (`clipvault-audio-play`), balanced 1 ms timer resolution during audible playback |
| `src/png.rs` | Lossless PNG writer (zlib deflate via `miniz_oxide`, adaptive filters) |
| `src/game.rs`, `src/catalog.rs` | Foreground window/process detection, browser/game classification, game rules |
| `src/library.rs` | Library index, capture folders, metadata, auto-cleanup, settings persistence |
| `src/models.rs`, `src/winrt.rs` | Shared data models (`Settings` schema v4 with close/exit/startup settings, `MediaItem`, `Snapshot`, …) and capture capability probe |
| `setup/ClipVault.iss` | Inno Setup x64 per-user installer definition (`%LOCALAPPDATA%\Programs\ClipVault`, stable AppId, shortcuts, optional launch) |

## Capture pipeline

1. **Target tracking** (`game::current_target`): reads the foreground window, its process image name/path, class and title; classifies it into category/game/browser page; computes the physical-pixel rectangle. ClipVault's own window is never a target.
2. **Frame source** (`capture.rs`): Windows Graphics Capture for a window handle, DXGI Desktop Duplication for a screen rectangle, GDI `BitBlt` as the last fallback. Frames are BGRA. WGC polls non-blockingly after the first frame; fixed-rate capture repeats the last frame on the clock tick, while the newer encoder paths only write fresh frames for variable timing.
3. **Replay buffer** (`engine.rs` + `replay*.rs` + `live_encode.rs`): the replay thread follows the foreground target (game targets only by default unless **Clip on any target** is enabled; browsers are treated as non-game). A 15-second grace period preserves the previous game buffer across brief alt-tabs while capture/audio pause; uncatalogued executables can be marked as games from the Home card. With Auto/H.264 and a hardware H.264 encoder it continuously encodes H.264 video and AAC audio into a keyframe-aligned ring; F8 drains and remuxes saved samples. Otherwise (or when H.265 is selected) frames are JPEG-encoded on a bounded worker (`clipvault-replay-jpeg`) and paired with mixed 16-bit PCM audio; F8 decodes/re-encodes into MP4, preferring HEVC when H.265 is selected and falling back to H.264 if unavailable. A shared **adaptive payload budget** (one eighth of physical RAM, at most half of currently available RAM, clamped to 64 MiB..1 GiB, 256 MiB fallback) covers live buffers and in-flight saves. The buffer pauses/clears during live recording and on target changes; queued JPEG frames are invalidated across pauses/target changes. F8 readiness+drain holds the buffer lock and uses an RAII save gate, and replay encoders use capture-clock timestamps; encoder errors are logged and hardware encoders attempt recovery with GOP/ring clears, stopping replay if unrecoverable. On a target switch both encoded-replay video and audio encoders are recreated, codec configuration refreshed, and the ring cleared even when dimensions match. Replay startup runs off the UI thread. Known open issues: **#37** (initial encoded-replay audio chunk overlap/real-game sync validation) and **#48** (no first-run prompt; unknown games gated by default).
4. **Live recording** (`capture::start_recording` + `encoder::record_to_mp4`): a capture thread grabs frames at the target FPS, converts BGRA→NV12 and streams samples to a Media Foundation sink writer; audio chunks are pulled from `AudioPipe` in step with wall-clock time. F9 has no application duration limit and stops on the next F9 press, capture/encoder failure, or low-disk guard. On stop, the sink writer is finalized and the file is moved into the library.
5. **Finalization** (`engine::finalize_clip`): the temporary MP4 is moved to the configured media root:
   `<root>\CaptureLibrary\Videos\Games\<slug>\` for clips or `...\Videos\Other\<slug>\` for
   non-game targets; screenshots go to `<root>\CaptureLibrary\Screenshots\Games|Other\<slug>\`.
   Dimensions are probed, a `MediaItem` is recorded, storage cleanup is enforced, and the UI is
   refreshed. Legacy `<root>\CaptureLibrary\Captures\...` files remain indexed and are never moved
   or deleted by upgrade.
6. **Settings and startup** (`models.rs`, `startup.rs`, `engine.rs`): settings default to schema v4
   and migrate older files while preserving preferences; old schemas enable close-to-tray to
   preserve the prior behaviour. `Engine::new` and settings saves synchronise the HKCU Run
   registration via `startup::apply`. The library root defaults beneath the Windows Videos Known
   Folder (`storage::default_media_root`) and the selected root is persisted in
   `%LOCALAPPDATA%\ClipVault\root.json`.

## Audio pipeline

`AudioPipe::start` creates a dedicated `clipvault-audio-capture` MTA worker owning the WASAPI clients. It opens the selected (or default) microphone capture endpoint and the default render endpoint with `AUDCLNT_STREAMFLAGS_LOOPBACK`, continuously drains packets in the mix format (float or 16/24/32-bit PCM), converts to stereo float, resamples linearly to 48 kHz into bounded FIFOs, mixes enabled sources when ready, and pushes into a bounded 3-second mixed-audio queue. `next_chunk(frames)` returns already-captured PCM and pads local silence on underrun (with startup priming); `next_chunk_now` is the non-paced variant used by wall-clock-driven live recording. Replay audio is chunked from elapsed capture time rather than nominal frame rate; encoded-replay audio is stamped at the chunk interval start. Drop/shutdown stops and joins the worker. The mixed result is encoded as one 48 kHz stereo AAC track; separate tracks are not implemented. Known capture-side sync limitation: the first encoded-replay audio chunk can overlap the next chunk's timestamp (#37, open).\n\n## Player pipeline\n\nThe built-in player opens Media Foundation source readers on a dedicated `clipvault-player-decode` worker. That worker decodes video (NV12/BGRA) and audio (PCM16), converts frames to BGRA, and publishes the newest decoded snapshot; the UI thread reads the snapshot and presents frames directly (`WM_APP` notification + `StretchDIBits` with `COLORONCOLOR`) instead of repainting the dashboard for every decoded frame. Hover previews open video-only and silently, honoring the 10/15/30 FPS hover-preview setting. On the separate `clipvault-audio-play` thread, PCM is queued to WinMM `waveOut` in bounded buffers (about four queued blocks, under 85 ms application-side buffering), freed only after unprepare; play/seek/unmute resynchronise the queue and the media clock freezes while seeking. The timer-resolution guard requests 1 ms resolution only during audible playback and balances it with `timeEndPeriod(1)`. Playback-side timing/stability work is independent of F8 capture-side sync (#37 remains open).

## Encoding parameters

- **Video**: H.264 (Main profile) is preferred when `encoder != "H.265"`; selecting H.265 tries HEVC with H.264 fallback for live recording and for F8 save encoding. The continuous replay ring in `live_encode.rs` still enumerates hardware H.264 only; when H.265 is selected, F8 uses the JPEG + PCM ring and prefers HEVC at save time (H.264 fallback if HEVC setup fails).
- Output size preserves the full captured frame; `enc_size` pads odd dimensions up to even (keeping exact 1920x1080 for 1080p) instead of cropping. Resolution presets always fit/letterbox into the exact preset dimensions while preserving aspect ratio; Native keeps source dimensions with even padding. The legacy scaling setting is retained only for settings compatibility. Bitrate = `bitrate_mbps × quality factor` (Low 0.5, Medium 0.75, High 1.0, Ultra 1.5), clamped 2–200 Mbps.
- **Audio**: AAC, 48 kHz, stereo, 16-bit input, ~24 KB/s output.
- **Timeline**: live recordings use wall-clock timestamps (starting at 0) with audio brought up to the same position. Replay clips use capture-clock timestamps: JPEG replay frames carry their capture PTS and audio is chunked from elapsed capture time; encoded replay encoders accept explicit capture-clock timestamps (`encode_at`) and pace capture from the start of the cycle. Target changes reset both encoders and the timeline. F8 and F9 support 24/30/60/120/144 presets or custom 1–512 FPS independently. Known limitations: #37 (initial encoded-replay audio chunk overlap/real-game A/V sync validation) and #48 (no first-run prompt for Clip on any target; unknown games remain gated by default) remain open; implementation fixes for #38, #39, #40, #44, #47 and #49 are in 0.5.1.
- **MP4**: Media Foundation sink writer with `MFTranscodeContainerType_MPEG4`; hardware transforms enabled; throttling left at its default (bounded memory).

## Threading

| Thread | Purpose |
| --- | --- |
| `clipvault-ui` | Message loop, painting, input, preview/player UI and direct frame presentation; 16 ms timer with slower background polling |
| `clipvault-replay` | Replay capture/encode orchestration (encoded ring or JPEG feed) |
| `clipvault-replay-jpeg` | Bounded JPEG compression/insertion worker for the JPEG replay path |
| `clipvault-replay-save` | Replay clip save + finalize |
| `clipvault-capture` | Live recording capture + encode |
| `clipvault-finalize` | Joins the capture thread and finalizes the clip |
| `clipvault-audio-capture` | WASAPI endpoint capture, resampling, mixing and bounded queue |
| `clipvault-audio-play` | Bounded WinMM `waveOut` playback for the in-app player |\n| `clipvault-player-decode` | Media Foundation player video/audio decode, conversion and snapshot publication |\n| Folder picker STA thread | Dedicated COM STA `IFileOpenDialog` folder picker; result posted to UI via `WM_APP` |

The UI stays responsive because recording/replay encoding, audio capture, player decode and player audio run on their own threads; the UI only consumes the latest player snapshot and presents frames/controls. Replay buffer startup and F9 startup use background threads with atomic guards. WGC frame polling is non-blocking after the first frame, and fixed-rate ticks repeat the last frame rather than stalling capture.
