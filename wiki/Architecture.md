# Architecture

ClipVault is a single Rust binary (`clipvault.exe`, crate `clipvault`) using the `windows` crate for Win32/WinRT/DirectX/Media Foundation bindings. No external tools (FFmpeg, .NET runtimes, Electron) are needed at runtime. Release packaging uses Inno Setup to produce a per-user Windows installer around that executable.

## Source layout

| File | Responsibility |
| --- | --- |
| `src/main.rs` | CLI (`--root`, `--self-test`, `--probe`, `--version`, `--help`), DPI awareness, UI thread, self-test |
| `src/ui.rs` | Owner-drawn GDI dashboard, preview modal, poster/thumbnail caching, in-app player controls and direct frame presentation, COM STA folder-picker bridge, system tray icon/menu, hotkeys, close/exit confirmation, background snapshot/poll workers and async action dispatch |
| `src/engine.rs` | Foreground target tracking, replay orchestration (including 15-second alt-tab grace, 5-second target/size debounce, mark-as-game), bounded JPEG replay worker, background replay/recording/F8 preparation, clip/replay/recording orchestration, library finalization, storage cleanup and root switching |
| `src/capture.rs` | Frame acquisition: WGC -> Desktop Duplication -> GDI BitBlt; `ReplayCapture`; bounded D3D11 readback; capture adapter selection; cropped screenshot writer; recording thread |
| `src/capture_mode.rs` | F8/F9 mode parsing (FPS, resolution, bitrate), exact/even output sizing, CPU bilinear scaler, replay budget warning estimates |
| `src/mp4_writer.rs` | Native non-fragmented MP4 writer for already-encoded H.264/AAC replay drains (`ftyp`/`moov`/`mdat`, AVCC/AAC configuration, sample tables, edit lists, temp-file/atomic output) |
| `src/encoder.rs` | Media Foundation sink writer: H.264/HEVC video + AAC audio, live (wall-clock) and JPEG replay (re-encode) encoders |
| `src/live_encode.rs` | Continuous H.264/AAC replay ring encoders (hardware preferred, software H.264 fallback), sequence-header recovery, GOP request, GPU binding, and Media Foundation fallback mux for F8 |
| `src/audio.rs` | Dedicated `clipvault-audio-capture` WASAPI shared-mode microphone + loopback worker, bounded resamplers/queue, reusable buffers, mixer (`AudioPipe`) |
| `src/replay.rs`, `src/replay_encoded.rs`, `src/replay_memory.rs` | Rolling pre-roll buffers: JPEG+PCM and encoded H.264/AAC samples, bounded snapshot/drain, adaptive shared payload budget/accounting and debug over-release detection |
| `src/startup.rs` | Per-user Windows startup registration through `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` |
| `src/storage.rs` | Windows Videos Known Folder resolver (`SHGetKnownFolderPath` + `FOLDERID_Videos`) and default media root |
| `src/jpeg.rs` | WIC JPEG encode/decode used by the replay buffer, with reusable scratch/output support |
| `src/player.rs` | COM apartment guard, background `clipvault-player-decode` worker (`IMFSourceReader` video/audio decode, `IMF2DBuffer::Lock2D` RGB32 scanline/signed-pitch handling, snapshot publication), frame notifications, bounded WinMM `waveOut` playback thread (`clipvault-audio-play`), balanced 1 ms timer resolution during audible playback |
| `src/png.rs` | Lossless PNG writer (zlib deflate via `miniz_oxide`, adaptive filters) |
| `src/game.rs`, `src/catalog.rs` | Foreground window/process detection, browser/game classification, game rules |
| `src/library.rs` | Library index, capture folders, metadata, auto-cleanup, settings persistence |
| `src/models.rs`, `src/winrt.rs` | Shared data models (`Settings` schema v7 with close/exit/startup/target settings, `MediaItem`, `Snapshot`, save-progress fields) and capture capability probe |
| `src/log.rs` | Background `clipvault-log-writer` thread with bounded queue and ~1 MB rotation; synchronous panic report fallback |
| `setup/ClipVault.iss` | Inno Setup x64 per-user installer definition (`%LOCALAPPDATA%\Programs\ClipVault`, stable AppId, shortcuts, optional launch) |

## Capture pipeline

1. **Target tracking** (`game::current_target`): reads the foreground window, its process image name/path, class and title; classifies it into category/game/browser page; computes the physical-pixel rectangle. ClipVault's own window is never a target. Browsers are classified as non-game targets; custom game rules are matched by executable name.
2. **Frame source** (`capture.rs`): Windows Graphics Capture for a window handle, DXGI Desktop Duplication for a screen rectangle, GDI `BitBlt` as the last fallback. Frames are BGRA. WGC initializes a COM MTA on the replay worker, sizes its pool from the capture item's content size, bounds its first-frame wait to 2 seconds, and reuses readback/frame allocations. Staging-map readback uses `D3D11_MAP_FLAG_DO_NOT_WAIT` with a 500 ms retry cap. DXGI duplication is only created when WGC is not active. Automatic GPU selection prefers a high-VRAM non-software adapter and falls back to the target monitor's adapter; the active capture D3D device is passed to the replay encoder.
3. **Replay buffer** (`engine.rs` + `replay*.rs` + `live_encode.rs` + `mp4_writer.rs`): the replay thread follows the foreground target (game targets only by default unless **Clip on any target** is enabled; browsers and Windows shell/system surfaces are not clip targets). A 15-second grace period preserves the previous game buffer across brief alt-tabs while capture/audio pause and discard audio; uncatalogued executables can be marked as games from the Home card. Replay startup requires a stable foreground/size for 5 seconds, preflights the target and grabs a first frame before opening audio/encoders, and backs off for 5-15 seconds after capture failures; an unavailable first frame stops replay safely. With Auto/H.264 the ring continuously encodes H.264 video + AAC audio (hardware preferred, continuous software H.264 fallback accepted with a CPU warning); H.265 uses the JPEG + PCM ring so F8 can prefer HEVC at save. On F8, the encoded ring drains a bounded snapshot of the configured replay window (keyframe-aligned, one leading AAC packet retained) and writes the non-fragmented MP4 with `mp4_writer::write_encoded_drain`; if direct writing fails, the partial file is removed and `live_encode::mux_drain_to_mp4_with_progress` is used as the Media Foundation fallback. Otherwise (or when H.265 is selected/encoded setup fails) frames are JPEG-encoded on a bounded worker (`clipvault-replay-jpeg`) with reusable scratch/output buffers and paired with mixed 16-bit PCM audio; F8 decodes/re-encodes into MP4 through `encoder::encode_replay_to_mp4`, preferring HEVC when H.265 is selected and falling back to H.264 if unavailable. A shared **adaptive payload budget** (one eighth of physical RAM, at most half of currently available RAM, clamped to 64 MiB..1 GiB, 256 MiB fallback) covers live buffers and in-flight saves. The buffer pauses/clears during live recording and on target changes; queued JPEG frames are invalidated across pauses/target changes. F8 readiness+drain holds the buffer lock and uses an RAII save gate; replay audio/video use capture-clock timing with elapsed-time audio chunk sizing; encoder errors are logged and hardware encoders attempt recovery with GOP/ring clears, stopping replay if unrecoverable. Target changes recreate both video and audio encoders and clear the ring even when dimensions match. Replay startup and F8 preparation/save run off the UI thread. Known open issue: **#37** (real-game replay A/V sync validation across hardware and 60/144 FPS).
4. **Live recording** (`capture::start_recording` + `encoder::record_to_mp4`): a capture thread grabs frames at the target FPS, converts BGRA->NV12 and streams samples to a Media Foundation sink writer; audio chunks are pulled from `AudioPipe` in step with wall-clock time. F9 startup runs on a background worker and waits briefly for replay shutdown; F9 has no application duration limit and stops on the next F9 press, capture/encoder failure, or low-disk guard. On stop, the sink writer is finalized and the file is moved into the library.
5. **Finalization** (`engine::finalize_clip`): the temporary MP4 is moved to the configured media root:
   `<root>\CaptureLibrary\Videos\Games\<slug>\` for clips or `...\Videos\Other\<slug>\` for
   non-game targets; screenshots go to `<root>\CaptureLibrary\Screenshots\Games|Other\<slug>\`.
   Dimensions are probed, a `MediaItem` is recorded, storage cleanup is enforced, and the UI is
   refreshed. Legacy `<root>\CaptureLibrary\Captures\...` files remain indexed and are never moved
   or deleted by upgrade.
6. **Settings and startup** (`models.rs`, `startup.rs`, `engine.rs`): settings default to schema v7
   and migrate older files while preserving preferences. Schema v4 enables close-to-tray for older
   files, schema v6 enables WGC direct capture, and schema v7 clears **Clip on any target** once to
   make game-only F8 the upgrade default. Saving settings that affect the replay pipeline stops the
   old buffer so it is rebuilt. `Engine::new` and settings saves synchronise the HKCU Run
   registration via `startup::apply`. The library root defaults beneath the Windows Videos Known
   Folder (`storage::default_media_root`) and the selected root is persisted in
   `%LOCALAPPDATA%\ClipVault\root.json`.

## Audio pipeline

`AudioPipe::start` creates a dedicated `clipvault-audio-capture` MTA worker owning the WASAPI clients. It opens the selected (or default) microphone capture endpoint and the default render endpoint with `AUDCLNT_STREAMFLAGS_LOOPBACK`, continuously drains packets in the mix format (float or 16/24/32-bit PCM), converts to stereo float using reusable scratch storage, resamples linearly to 48 kHz into bounded FIFOs (trimmed on complete stereo-frame boundaries), mixes enabled sources when ready, and pushes into a bounded mixed-audio queue with reusable output capacity. `next_chunk(frames)`/`next_chunk_into` return already-captured PCM and zero-pad local silence on underrun (with startup priming); `next_chunk_now` is the non-paced variant used by wall-clock-driven live recording. `frames_for_elapsed_us` converts elapsed capture time to audio frames independently of video FPS, clamped to a ten-second safety bound. Replay audio is timestamped after capture returns; encoded replay places each audio chunk at the interval start by subtracting its actual PCM duration, and pauses are excluded from the replay clock. Drop/shutdown stops and joins the worker. The mixed result is encoded as one 48 kHz stereo AAC track; separate tracks are not implemented. Real-game capture-side sync validation remains required (#37, open).

## Player pipeline

The built-in player opens Media Foundation source readers on a dedicated `clipvault-player-decode` worker. That worker decodes video (NV12/BGRA/RGB32) and audio (PCM16), converts frames to BGRA, and publishes the newest decoded snapshot; the UI thread reads the snapshot and presents frames directly (`WM_APP` notification + `StretchDIBits` with `COLORONCOLOR`) instead of repainting the dashboard for every decoded frame. Frame notifications are coalesced so at most one message is pending, and the decoder reads ahead while skipping superseded overdue frames. RGB32 frames use `IMF2DBuffer::Lock2D` when available to read the decoder surface's actual scanline-zero pointer and signed pitch (fixing diagonal black/white corruption); a contiguous-buffer path remains as fallback with checked row arithmetic and negative-stride handling. On the separate `clipvault-audio-play` thread, PCM is queued to WinMM `waveOut` in bounded buffers (about four queued blocks, under 85 ms application-side buffering), freed only after unprepare; play/seek/unmute resynchronise the queue and the media clock freezes while seeking. The timer-resolution guard requests 1 ms resolution only during audible playback and balances it with `timeEndPeriod`. In v0.6.2, clip-card hover previews open the original saved MP4 through the silent video-only player after a 250 ms debounce. Media Foundation reader startup runs on a named background worker with an 8 MiB stack; stale hover targets are discarded, only one active preview player is retained, and preview frames remain in memory. Hover preview FPS is clamped to the supported 10–30 FPS range. This restores the preview path without generating proxy files or opening an audio device. Posters/thumbnails remain independently cached. Player diagnostics are logged every 5 seconds.

## Encoding parameters

- **Video:** H.264 (Main profile) is preferred when `encoder != "H.265"`; selecting H.265 tries HEVC with H.264 fallback for live recording and for F8 save encoding. The continuous replay ring in `live_encode.rs` enumerates hardware H.264 first and then software H.264 with synthetic priming probes; software H.264 is accepted for continuous replay at startup/target change with a higher-CPU warning, while resize/recovery replacements require hardware and stop replay otherwise. When H.265 is selected, F8 uses the JPEG + PCM ring and prefers HEVC at save time (H.264 fallback if HEVC setup fails).
- Output size preserves the full captured frame; `enc_size` pads odd dimensions up to even (keeping exact 1920x1080 for 1080p) instead of cropping. Resolution presets always fit/letterbox into the exact preset dimensions while preserving aspect ratio; Native keeps source dimensions with even padding. The legacy scaling setting is retained only for settings compatibility. CPU scaling uses f32 bilinear interpolation with precomputed axis coordinate maps. Bitrate = `bitrate_mbps x quality factor` (Low 0.5, Medium 0.75, High 1.0, Ultra 1.5), clamped 2-200 Mbps.
- **Audio:** AAC, 48 kHz, stereo, 16-bit input, ~24 KB/s output.
- **Timeline:** live recordings use wall-clock timestamps (starting at 0) with audio brought up to the same position. Replay clips use capture-clock timestamps: JPEG replay frames carry their capture PTS and audio is chunked from elapsed capture time; encoded replay encoders accept explicit capture-clock timestamps (`encode_at`), audio PTS equals the interval end minus its actual PCM duration, and pauses are excluded. Target changes reset both encoders and the timeline. F8 and F9 support 24/30/60/120/144 presets or custom 1-512 FPS independently. Known limitations: #37 (real-game A/V sync validation across hardware and 60/144 FPS) remains open; #48 has the 15-second grace period, **Mark as game** and game-only upgrade default implemented, but there is no first-run target-policy prompt.
- **MP4:** F8 encoded clips use the native non-fragmented MP4 writer (`ftyp`/`moov`/`mdat`, 10 MHz media timescale, length-prefixed AVCC H.264, optional AAC-LC 48 kHz stereo, interleaved samples, sample tables and edit lists) with temporary-file atomic replacement and fail-closed validation; the Media Foundation mux path (`MFTranscodeContainerType_MPEG4`, interleaved samples, `moov` before `mdat`, throttling disabled, progress reporting) is the fallback. JPEG replay re-encoding and live recording use the Media Foundation sink writer; live recording keeps default throttling (bounded memory), while replay encode/mux paths disable throttling.

## Threading

| Thread / worker | Purpose |
| --- | --- |
| `clipvault-ui` | Message loop, painting, input, preview/player UI and direct frame presentation; 16 ms timer coordinates background polling/snapshot refresh instead of doing engine work inline |
| `clipvault-ui-background-poll` | Single-flight background `engine.tick()`/target/replay sync + snapshot for the UI |
| `clipvault-ui-snapshot-refresh` | Single-flight snapshot refresh off the window thread |
| `clipvault-startup` | Initial target discovery and replay sync after startup |
| `clipvault-ui-engine-action` | Async settings save, library-root switch, remove/favorite, mark-as-game, catalog reset |
| `clipvault-screenshot` | Background screenshot capture + completion notification |
| `clipvault-folder-picker` | Dedicated COM STA `IFileOpenDialog` folder picker; result posted to UI |
| `clipvault-capture-access-probe` | WinRT capture capability probe off the UI thread |
| `clipvault-replay-start` | Replay startup preflight, then replay capture/encode loop orchestration (encoded ring or JPEG feed), health diagnostics, pause/target-change handling |
| `clipvault-replay-jpeg` | Bounded JPEG compression/insertion worker for the JPEG replay path |
| `clipvault-replay-request` | F8 readiness/drain preparation off the UI thread |
| `clipvault-replay-save` / `clipvault-replay-mux` | JPEG replay re-encode+finalize / encoded replay native-MP4-or-fallback write+finalize |
| `clipvault-record-start` | F9 recording startup (device/encoder creation) off the UI thread |
| `clipvault-capture` | Live recording capture + encode |
| `clipvault-finalize` | Joins the capture thread and finalizes the clip |
| `clipvault-audio-capture` | WASAPI endpoint capture, resampling, mixing and bounded queue |
| `clipvault-audio-play` | Bounded WinMM `waveOut` playback for the in-app player |
| `clipvault-player-decode` | Media Foundation player video/audio decode, conversion and snapshot publication |
| `clipvault-log-writer` | Asynchronous bounded-queue file logging with rotation |

The UI stays responsive because recording/replay encoding, F8/F9 preparation and saves, audio capture, player decode and playback, screenshots, settings/library mutations and logging run on their own threads; the UI consumes snapshots and presents frames/controls. WGC frame polling is non-blocking after the first frame, and fixed-rate ticks repeat the last frame rather than stalling capture.