# ClipVault

ClipVault is a lightweight native Windows capture companion: it detects the game, browser page,
or app in the foreground, records clips and screenshots, and files them into a per-game/per-space
library with a native dashboard.

## Run it

1. Run `ClipVault-0.1.0-win64\ClipVault.exe` (or `target\release\clipvault.exe`).
2. ClipVault lives in the **system tray** (click the tray icon or **F7** to show/hide the
   dashboard; closing the window hides it to the tray; the tray menu has Open, Save clip,
   Start/stop record, Take screenshot and Exit).
3. Default shortcuts: **F8** save a clip of the **previous N seconds** (from the rolling replay
   buffer), **F9** start/stop a live recording (up to N seconds), **F10** screenshot, **F7**
   show/hide the dashboard. All four can be changed in **Settings > Shortcuts**.
4. Captures are written under `%LOCALAPPDATA%\ClipVault\Library\CaptureLibrary\Captures\`
   by default, grouped by `Games`, `Browser`, `Applications`, `Desktop`, or `Other`, then by
   game/page/app. Change the library folder in **Settings > Storage**.

Command line: `ClipVault.exe [--root <folder>] [--self-test] [--version] [--help]`.

## What works

- Native owner-drawn GDI dashboard (no browser/Electron runtime): Home, Clips, Screenshots,
  Games & spaces, Favorites, Storage, Settings, preview modal, context menus, and search.
- Foreground target matching for popular game executables and window titles, plus browser-page
  titles, applications, and desktop; files are automatically grouped and named.
- **Rolling pre-roll replay buffer**: the last N seconds of screen and audio are kept in the
  background; F8 saves exactly that footage. Buffered frames are JPEG-compressed with WIC and
  audio is stored as 16-bit PCM, so a full 30 s buffer stays in tens of megabytes instead of
  gigabytes. The replay payload (compressed frames + audio PCM) is capped at a hard **96 MiB**
  shared by the live buffer and any in-flight F8 save; this is a replay payload budget, not a
  cap on total process RAM (capture buffers, temporary encode buffers and encoder memory sit
  outside it). The buffer follows the foreground game/browser/app and clears when the target
  changes.
- **Real audio in clips**: microphone (default/selected capture endpoint) and **system /
  recipient audio** (default output endpoint, WASAPI loopback) are mixed to 48 kHz stereo and
  encoded as an AAC track in every recorded clip and replay clip. Both can be toggled in
  Settings.
- **In-app media player**: clips open in a built-in preview with play/pause, seek bar,
  -5 s/+5 s, mute and replay (Space, Left/Right, M, R, Esc), decoding video via Media
  Foundation and playing the AAC track through WinMM.
- Real screenshots saved as **lossless compressed PNG** (zlib deflate with adaptive PNG
  filters, typically a few hundred KB for a 4K screen instead of tens of MB), with background
  WIC thumbnails and image preview.
- Real MP4 recording through Windows Graphics Capture, Desktop Duplication, or GDI fallback,
  encoded with the Windows Media Foundation sink writer. Recording finalization runs in the
  background so the dashboard stays responsive.
- Settings: max storage and automatic cleanup, clip length, FPS, bitrate, quality preset
  (Low 0.5x / Medium 0.75x / High 1x / Ultra 1.5x encoder bitrate), encoder preference, GPU
  adapter, capture mode/cursor, microphone/system-audio toggles, microphone device preference,
  and rebindable global shortcuts.
- Storage cleanup removes the oldest unstarred captures when the limit is enforced and starred
  items are protected. Settings can be exported to/imported from `settings-export.json` in the
  library folder.

## Measured usage (release build, Windows 11 x64, 1920x1072 target)

- Idle with the replay buffer filling (15 fps, 20 s): ~80 MB working set, ~2% of one CPU core.
- Screenshot (F10): ~240 ms, a few hundred KB PNG at 4K.
- Replay clip (F8): encoding runs in the background and takes from about a second up to tens
  of seconds depending on clip length, resolution and the encoder (a 15 s 1080p buffer took
  ~31 s with the software encoder on the test machine); peak ~180 MB working set during encoding.
- Live recording (F9, 8 s, H.264 + AAC): peak ~197 MB working set, ~50% of one CPU core,
  clip duration matches wall time exactly (8.00 s). The sink writer is throttled, so memory is
  bounded even when the encoder cannot keep up.

Earlier builds used up to ~4 GB during long recordings because the sink writer ran un-throttled
and WGC live capture preferred HEVC (slow software encode); both are fixed, and recordings now
use H.264 by default when available.

## Replay memory optimisation (v0.1.3)

Replay payload (compressed frames + audio PCM) is accounted against one shared **96 MiB** budget
covering both the live buffer and any F8 save job in flight; the drain stays charged until the
save job drops it, and a new frame is admitted only through an atomic reservation that never
lets the account exceed the budget. Desktop Duplication copies only the requested crop out of
the mapped staging texture (no full-desktop CPU frame per grab) and WGC no longer performs an
extra GPU copy. The replay worker reuses one `Vec<f32>` scratch buffer for the audio samples it
reads each frame; the converted i16 chunk is moved into the buffer as the frame's paired audio
and is not reused. Capture output buffers are still allocated per frame. Replay stays at 15 fps
with unchanged JPEG quality, resolution, bitrate, 48 kHz audio, encoder configuration and
configured replay duration. The budget is a replay payload figure: it does not include
container capacity, temporary JPEG/encode buffers, capture frames or the encoder's working
memory, so process working set and peak private bytes are higher (see
[docs/memory-benchmarks.md](docs/memory-benchmarks.md)). See
[docs/memory-optimisation.md](docs/memory-optimisation.md) for the baseline analysis.

## Replay-save allocation efficiency

Replay saving avoids temporary queue copies and reuses an audio PCM scratch buffer. This reduces allocation churn during F8 saves; it does not materially reduce the replay buffer's baseline working set or process RSS. Capture cadence, image dimensions, JPEG quality, bitrate and audio format are unchanged (the replay payload budget introduced in v0.1.3 is 96 MiB, not 192 MiB - see above). Run `cargo bench --bench replay_memory` to reproduce the isolated allocation benchmark. See [CHANGELOG.md](CHANGELOG.md) and [Building and Testing](wiki/Building-and-Testing.md) for details.

## What's new in 0.1.5

Branch `fix/audio-capture-correctness`. See [CHANGELOG.md](CHANGELOG.md) for full details.

- **Audio capture correctness** - WASAPI silent loopback packets (null data pointer) are now
  released instead of stalling capture; 24-bit PCM is decoded little-endian signed; 32-bit
  `WAVE_FORMAT_EXTENSIBLE` streams use the SubFormat GUID (PCM vs IEEE float) instead of being
  assumed float; unsupported formats are reported instead of guessed.
- **Capture correctness** - Desktop Duplication always releases its acquired frame, retries only
  timeouts and recreates the duplication after `ACCESS_LOST` (desktop switch, lock screen/UAC);
  the WGC frame pool is recreated when the captured window is resized; negative-origin
  (multi-monitor) crops intersect the source rectangle correctly; a capture thread that cannot be
  created is reported in the status bar instead of panicking.
- **Playback** - a decode failure after seeking is shown instead of ignored.
- **Diagnostics** - ClipVault now writes a rolling log to `<library>\logs\clipvault.log`
  (~1 MB, one `.1` backup) with capture, encoder, audio and settings errors, and a panic hook
  writes panic messages and backtraces there before the process aborts.
- **Interrupted recordings** - a recording left in `Temp\` after a crash is no longer deleted: if
  it can be read it is imported as a "Recovered recording" clip, otherwise it is kept and its
  path is reported in the status bar and the log.
- **Disk-space guard** - recording will not start with less than 250 MB free on the library
  volume and stops cleanly (saving what was recorded) below 64 MB.
- **Named shortcut failures** - the sidebar and Settings now name the shortcut that could not be
  registered and why (already in use by another app, blocked by an elevated window, invalid).

## What's new in 0.1.1

See [CHANGELOG.md](CHANGELOG.md) for full details. Highlights from the
`fix/capture-reliability` branch:

- **Replay buffer follows target changes correctly** â€” a new window handle *or* a changed window
  title now starts a fresh buffer segment (previously both had to change, so switching tabs or
  pages could leave F8 pointing at stale footage).
- **Multi-monitor capture origins fixed** â€” Desktop Duplication crops relative to the selected
  DXGI output's real desktop origin, and the GDI fallback keeps negative screen coordinates, so
  monitors left of or above the primary display capture the right region.
- **Recoverable settings/library writes** â€” unique temp files, backup + restore on failure
  instead of deleting the previous file first.
- **Strict self-test** â€” a failed required check (screenshot, live clip, player, replay save)
  now makes `--self-test` print a failure summary to stderr and exit non-zero.

## Important limits

- Clips are H.264/HEVC + AAC MP4; "lossless" applies to screenshots (PNG) and to the in-memory
  replay buffer only in the sense that audio is PCM â€” buffered frames use JPEG compression.
- Encoder selection is a preference: if H.264 is unavailable for the active resolution the app
  may fall back to HEVC (or vice versa) rather than lose the recording.
- GPU selection is saved and displayed, and the capture layer attempts to use the requested
  adapter, but it has not been validated on a dedicated GPU.
- The replay buffer runs at 15 fps to keep CPU and memory low even though live recording can use
  the configured FPS.
- This build was tested on one Windows 11 x64 machine. Actual game capture (exclusive fullscreen,
  protected content, anti-cheat) was not tested.

## Build and test

Requirements: Rust/Cargo (MSVC), Windows 10/11 with Media Foundation. Only the crates in
`Cargo.lock` are needed.

```powershell
cargo build --release --offline
target\release\clipvault.exe --self-test --root C:\Temp\clipvault-selftest
```

The self-test performs a real screenshot, a short real MP4 recording with audio, a replay clip
from the rolling buffer and an in-app player playback/seek check, then prints the diagnostics.
`cargo test --offline` runs the unit tests (48 tests: library/MP4 parsing, replay memory, audio
format conversion, crop bounds, logging, locking, hotkeys, PNG/JPEG).

## Source layout

- `src/main.rs`: CLI and startup
- `src/ui.rs`: native GDI dashboard and interactions, tray icon, in-app player modal
- `src/engine.rs`: target tracking, recording/replay orchestration, storage cleanup
- `src/capture.rs`: WGC / Desktop Duplication / GDI frame acquisition
- `src/encoder.rs`: Media Foundation H.264/HEVC + AAC MP4 sink writer
- `src/audio.rs`: WASAPI microphone + system loopback capture and mixer
- `src/replay.rs`: rolling pre-roll replay buffer (compressed frames + PCM audio)
- `src/jpeg.rs`: WIC JPEG encode/decode for the replay buffer
- `src/player.rs`: Media Foundation + WinMM in-app clip player
- `src/log.rs`: rolling diagnostic log and panic hook
- `src/sync.rs`: poison-safe mutex locking helper
- `src/disk.rs`: disk-space guard for recordings
- `src/game.rs` and `src/catalog.rs`: foreground detection and game rules
- `src/library.rs`: library index, capture folders, metadata, auto-cleanup
- `src/png.rs`: lossless PNG writer
- `src/models.rs`, `src/winrt.rs`: shared models and capture-capability probe
