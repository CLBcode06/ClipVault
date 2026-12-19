# ClipVault

ClipVault is a lightweight native Windows capture companion: it detects the game, browser page,
or app in the foreground, records clips and screenshots, and files them into a per-game/per-space
library with a native dashboard.

- [Source code](https://github.com/CLBcode06/ClipVault) - [Releases](https://github.com/CLBcode06/ClipVault/releases) - [Wiki](https://github.com/CLBcode06/ClipVault/wiki) - [Changelog](CHANGELOG.md)

## Download and run

1. Download `ClipVault-<version>-win64.zip` from the [Releases](https://github.com/CLBcode06/ClipVault/releases)
   page, extract it and run `ClipVault.exe` (the folder also contains `README.md`, `CHANGELOG.md`,
   `LICENSE` and `SHA256SUMS.txt`).
   Building from source gives `target\release\clipvault.exe` instead (see [Build and test](#build-and-test)).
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
  background; F8 saves exactly that footage. On v0.3.0 the buffer continuously encodes each
  frame once with a hardware H.264 Media Foundation encoder (48 kHz stereo AAC for
  audio) and stores the finished access units in a keyframe-aligned ring, so F8 remuxes the
  clip into an MP4 instead of decoding and re-encoding it. Hardware encoder candidates are
  probe-encoded at startup and rejected if they cannot produce output. When no hardware H.264
  encoder is available the previous JPEG-frame + PCM replay buffer is used unchanged instead of
  running a software encoder continuously in the background. The replay payload (encoded
  video + audio, or JPEG frames + audio PCM on the fallback path) is capped at a hard
  **96 MiB**, shared by the live buffer and any in-flight F8 save job; when the cap is
  reached the oldest data is evicted, so high-resolution/high-entropy content can hold a
  shorter window than the configured clip length. The buffer follows the foreground
  game/browser/app and clears when the target or its size changes.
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
- Settings: max storage and automatic cleanup, clip length, independent capture settings for
  replay clips (F8) and live recording (F9) - frame rate (24/30/60/120/144, a custom 1-512
  value or Unlimited), resolution (720p/1080p/1440p/4K, kept native by default), bitrate
  (recommended or custom with an amber warning when it is far from the recommendation) -
  quality preset (Low 0.5x / Medium 0.75x / High 1x / Ultra 1.5x encoder bitrate), encoder
  preference, GPU adapter, capture mode/cursor, microphone/system-audio toggles, microphone
  device preference, and rebindable global shortcuts.
- Storage cleanup removes the oldest unstarred captures when the limit is enforced and starred
  items are protected. Settings can be exported to/imported from `settings-export.json` in the
  library folder.
- A rolling diagnostic log at `<library>\logs\clipvault.log` (about 1 MB, one `.1` backup)
  records capture, encoder, audio and settings errors, capture-mode fallbacks and panics.
  Playback read/decode failures are shown in the player overlay rather than silently ignored.
- Interrupted recordings left in `Temp\` after a crash are imported as a "Recovered recording"
  clip when readable (otherwise kept and reported), never silently deleted.

## Memory model: replay payload budget vs process RAM

These are two different numbers and the docs quote both, so they are kept apart here:

- **Replay payload budget: 96 MiB (hard cap).** This covers only what the replay system owns:
  the encoded H.264/AAC access units of the live buffer *and* any F8 save job in flight
  (drained data stays charged until the save job drops it). On the JPEG fallback path it covers
  the JPEG-compressed frames plus the 16-bit PCM audio instead. It is enforced with an
  atomic reservation (`try_reserve`), so the accounted payload never exceeds 96 MiB. Audio
  data is part of that budget.
  The buffer window is `clip length x F8 frame rate` frames, so the chosen clip length is
  honoured at any frame rate; the budget only evicts oldest frame+audio pairs when the payload
  would exceed 96 MiB (a high F8 frame rate and resolution can therefore hold less than the
  full clip length, and the Settings page shows an amber warning when that is the case). The
  old 192 MiB figure applied to a previous build (frames only); the current build uses
  **96 MiB** including audio.
- **Process RAM is higher and is not capped by the budget.** Working set / private bytes
  include the desktop window, GDI/D3D resources, capture buffers, one decoded BGRA frame and
  Media Foundation encoder buffers during a save, container/vector spare capacity of the
  queue, the JPEG encoder's temporary buffers, and everything else in the process. Measured
  process figures are in [docs/memory-benchmarks.md](docs/memory-benchmarks.md).

How long a 96 MiB payload lasts depends on content: with the worst-case high-entropy synthetic
frames used in the benchmark, 1080p held about 7.6 s, 1440p about 4.3 s and 4K about 1.9 s
(roughly 114 / 65 / 29 frames at 15 fps). Typical desktop and gameplay content compresses
several times better, so the same 96 MiB holds considerably more footage there.

## Measured usage

From [docs/memory-benchmarks.md](docs/memory-benchmarks.md) (release build, Windows 11 x64,
single runs on one test machine; treat them as indicative rather than precise):

- Idle with the replay buffer filling (20 s, 15 fps): ~80-85 MB working set, ~2% of one CPU core.
- Screenshot (F10): ~240 ms, a few hundred KB PNG at 4K.
- Replay clip (F8): on v0.3.0 the save is a remux of already-encoded H.264/AAC samples (no
  decode or re-encode), so it no longer waits on an encoder pass. On the JPEG fallback path
  the save still re-encodes and takes much longer (previously ~31 s for a 15 s buffer on the
  test machine).
- Live recording (F9, 8 s, H.264 + AAC): peak ~197 MB working set, ~50% of one CPU core; the
  clip duration matches wall time (8.00 s). The sink writer is throttled, so memory stays
  bounded even when the encoder cannot keep up.

## Replay memory optimisation

Replay payload (compressed frames + audio PCM) is accounted against one shared **96 MiB** budget
covering both the live buffer and any F8 save job in flight; the drain stays charged until the
save job drops it, and a new frame is admitted only through an atomic reservation that never
lets the account exceed the budget. Desktop Duplication copies only the requested crop out of
the mapped staging texture (no full-desktop CPU frame per grab) and WGC no longer performs an
extra GPU copy. The replay worker reuses one `Vec<f32>` scratch buffer for the audio samples it
reads each frame; the converted i16 chunk is moved into the buffer as the frame's paired audio
and is not reused. Capture output buffers are still allocated per frame. See
[docs/memory-optimisation.md](docs/memory-optimisation.md) for the baseline analysis.

Replay saving also avoids temporary queue copies and reuses an audio PCM scratch buffer. Run
`cargo bench --bench replay_memory -- --runs 10` to reproduce the isolated allocation benchmark
(it reports the median and min..max over repeated runs plus environment details; it measures
allocation churn and accounting, not process RSS).

## What's new in 0.2.0

Branch `feat/independent-capture-settings`. See [CHANGELOG.md](CHANGELOG.md) for the full list.

- **Independent capture settings for replay and recording.** F8 (replay clip) and F9 (live
  recording) each have their own frame rate and resolution instead of sharing one FPS value.
- **Validated frame-rate model**: 24/30/60/120/144 presets, a custom value from 1 to 512, or
  Unlimited (genuine variable-frame-rate capture; frames are written with measured timestamps).
- **Resolution presets** 720p/1080p/1440p/4K that preserve the source aspect ratio (letterboxed
  or pillarboxed when the shapes differ). By default the native size is kept; scaling only
  happens when you choose a preset and Fit.
- **Bitrate**: a recommended value derived from resolution, frame rate and quality, or your own
  value with an amber warning when it is far outside the recommended range.
- Clips still honour the chosen clip length regardless of quality - the replay buffer window is
  frame-count based, and the 96 MiB payload budget is only a hard cap.
- Settings schema version 2 with automatic migration of existing `settings.json` files.

## What's new in 0.1.6

Branch `chore/quality-ci-docs` - cleanup only, no behaviour changes. See [CHANGELOG.md](CHANGELOG.md)
for the full list.

- Compiler and Clippy warnings are at zero across all targets (binary, tests, benchmark), with
  the few allowed lints explained in code; the tree is formatted with `cargo fmt`.
- Dead code and obsolete PNG encoder paths removed; PNG output is verified by decoding it in
  tests.
- CI now checks formatting, Clippy, tests, builds and `cargo audit` on `windows-latest`, and
  benchmarks run on a schedule or manually instead of on every push. A tag-triggered workflow
  builds the release zip and SHA-256 as artifacts (it does not publish a release automatically).
- `README.md` rewritten (memory numbers reconciled, payload vs process RAM separated, UTF-8),
  plus `LICENSE`, `CONTRIBUTING.md`, an issue template and a privacy statement.

Older changes are in [CHANGELOG.md](CHANGELOG.md).

## Important limits

- Clips are H.264/HEVC + AAC MP4; "lossless" applies to screenshots (PNG) and to the in-memory
  replay buffer only in the sense that audio is PCM - buffered frames use JPEG compression.
- Encoder selection is a preference: if H.264 is unavailable for the active resolution the app
  may fall back to HEVC (or vice versa) rather than lose the recording.
- GPU selection is saved and displayed, and the capture layer attempts to use the requested
  adapter, but it has not been validated on a dedicated GPU.
- The replay buffer defaults to 15 fps to keep CPU and memory low; its frame rate is now
  configurable independently of live recording (an Unlimited F8 rate is bounded by the capture
  pipeline and the 96 MiB budget, so it can hold far less than the clip length).
- This build was tested on one Windows 11 x64 machine. Actual game capture (exclusive fullscreen,
  protected content, anti-cheat) was not tested.
- `start_with_windows` is shown in Settings but not implemented yet (the toggle is stored
  but no Startup shortcut is created).

## Build and test

Requirements: Rust/Cargo (MSVC, stable toolchain with `rustfmt` and `clippy`), Windows 10/11
with Media Foundation. Only the crates in `Cargo.lock` are needed.

```powershell
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo build --release --offline
target\release\clipvault.exe --self-test --root C:\Temp\clipvault-selftest
```

The self-test performs a real screenshot, a short real MP4 recording with audio, a replay clip
from the rolling buffer and an in-app player playback/seek check, then prints the diagnostics.
`cargo test --locked` runs the unit tests (library/MP4 parsing, replay memory and pairing, audio
format conversion, crop bounds, logging, locking, hotkeys, PNG/JPEG). See
[CONTRIBUTING.md](CONTRIBUTING.md) and `wiki/Building-and-Testing.md` for details.

## Privacy

ClipVault captures the screen and microphone locally. Recordings, screenshots, settings and the
diagnostic log stay on your machine; nothing is uploaded or sent anywhere. See
[PRIVACY.md](PRIVACY.md).

## Source layout

- `src/main.rs`: CLI and startup
- `src/ui.rs`: native GDI dashboard and interactions, tray icon, in-app player modal
- `src/engine.rs`: target tracking, recording/replay orchestration, storage cleanup
- `src/capture.rs`: WGC / Desktop Duplication / GDI frame acquisition
- `src/encoder.rs`: Media Foundation H.264/HEVC + AAC MP4 sink writer
- `src/audio.rs`: WASAPI microphone + system loopback capture and mixer
- `src/replay.rs`, `src/replay_memory.rs`: rolling pre-roll replay buffer and its shared budget
- `src/jpeg.rs`: WIC JPEG encode/decode for the replay buffer
- `src/player.rs`: Media Foundation + WinMM in-app clip player
- `src/log.rs`: rolling diagnostic log and panic hook
- `src/sync.rs`: poison-safe mutex locking helper
- `src/disk.rs`: disk-space guard for recordings
- `src/game.rs` and `src/catalog.rs`: foreground detection and game rules
- `src/library.rs`: library index, capture folders, metadata, auto-cleanup
- `src/png.rs`: lossless PNG writer
- `src/models.rs`, `src/winrt.rs`: shared models and capture-capability probe
- `benches/replay_memory.rs`: allocation/timing benchmark for replay saves

## License

MIT - see [LICENSE](LICENSE).
