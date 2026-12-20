# ClipVault

ClipVault is a **free, offline-first Windows gameplay recorder** with a rolling instant-replay buffer, manual full-session recording, lossless screenshots, and a local library. It is a native Rust application: no account, upload, telemetry, cloud service, ads, or browser/Electron runtime.

- [Source code](https://github.com/CLBcode06/ClipVault) - [Releases](https://github.com/CLBcode06/ClipVault/releases) - [Wiki](https://github.com/CLBcode06/ClipVault/wiki) - [Changelog](CHANGELOG.md)

> **Release:** this is ClipVault **0.4.1** (release tag `v0.4.1`) for Windows 10/11 x64. See the known limitations below before relying on a capture workflow.

## Download and run

1. Download `ClipVault-0.4.1-win64.zip` from the [v0.4.1 release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.4.1), verify it with the accompanying SHA-256 checksum, extract it, and run `ClipVault.exe`.
2. ClipVault lives in the **system tray** (click the tray icon or press **F7** to show/hide the dashboard; closing the window hides it to the tray; the tray menu has Open, Save clip, Start/stop record, Take screenshot, and Exit).
3. Default shortcuts: **F8** save a clip of the previous N seconds from the rolling replay buffer, **F9** start/stop an unlimited-duration live recording, **F10** take a screenshot, and **F7** show/hide the dashboard. All four are rebindable in **Settings > Shortcuts**.
4. Captures are written under `%LOCALAPPDATA%\ClipVault\Library\CaptureLibrary\Captures\` by default, grouped by `Games`, `Browser`, `Applications`, `Desktop`, or `Other`, then by game/page/application. Change the library folder in **Settings > Storage** or with `--root`.
5. Release zips contain `ClipVault.exe`, `README.md`, `CHANGELOG.md`, `LICENSE`, `SHA256SUMS.txt`, and a Windows x64 executable checksum file.

Command line: `ClipVault.exe [--root <folder>] [--self-test] [--probe <clip.mp4>] [--version] [--help]`.

## What works

### Capture and replay

- **Foreground target tracking:** ClipVault detects the game, browser page, application or desktop in front, chooses a capture rectangle, and files captures into the local library.
- **Frame sources:** Windows Graphics Capture (WGC), with DXGI Desktop Duplication and GDI fallback paths. WGC is the preferred direct-capture path and is also used for screenshots when available.
- **Rolling pre-roll replay (F8):** keeps the previous configured clip-length window in the background and saves it when F8 is pressed or **Save clip** is chosen. The replay buffer follows the foreground target, starts a fresh segment on target/size changes, and pauses while a live recording is running.
- **Two replay paths:**
  - On a machine with a working **hardware H.264 encoder**, the replay ring continuously encodes H.264 video and AAC audio, then remuxes already-encoded samples into an MP4 on F8. A software H.264 selection is rejected for the continuous ring; the JPEG path is used instead.
  - Otherwise the replay path uses **JPEG-compressed frames plus PCM audio**, then re-encodes the saved clip to MP4. JPEG compression is handed off to a separate bounded worker so it does not block capture/audio.
- **Bounded replay payload:** the live buffer and in-flight replay saves share a **96 MiB** replay payload budget. It counts encoded/JPEG video payload and audio, evicts the oldest data to stay within the limit, and is separate from total process RAM. High-resolution/high-entropy content can therefore hold a shorter window than the configured clip length.
- **Manual recording (F9):** starts an MP4 recording of the active target and continues until F9 is pressed again or a capture, encoder, or low-disk condition requires it to stop. Media Foundation encodes H.264/HEVC + AAC and streams samples to disk throughout the session.
- **Screenshots (F10):** capture the active target as a **lossless PNG** compressed with zlib deflate and adaptive PNG filters. DXGI screenshot fallback crops to the requested window rectangle.

### Audio

- **Microphone** (default or selected capture endpoint, WASAPI shared mode) and **system/recipient audio** (default output endpoint, WASAPI loopback) can be enabled independently.
- Both are resampled to **48 kHz stereo** and mixed into **one stereo AAC track** in every supported clip and recording. Separate microphone/system tracks are **not** implemented.
- Audio capture runs on its own worker with bounded endpoint/resampler backlogs and a short priming period, so endpoint polling does not block video capture. Underruns are padded locally so the encoder clock can continue.

### Player, previews and dashboard

- **In-app player:** clips open in the built-in preview using Media Foundation video decoding and a dedicated WinMM audio path. Controls include play/pause (**Space**), seek bar and **−5 s/+5 s** (**Left/Right**), mute (**M**), replay (**R**), and close (**Esc**). Player open/seek errors include the underlying error chain.
- **Video posters and hover preview:** clip cards get asynchronously decoded poster frames; hovering a clip card starts one muted preview and releases it when the pointer leaves. The preview cadence is configurable at 10, 15, or 30 FPS in Settings and does not affect F8/F9 capture frame rates.
- **Screenshot previews:** screenshots preview at viewer resolution rather than upscaling gallery thumbnails.
- **Native dashboard:** owner-drawn GDI interface with Home, Clips, Screenshots, Games & spaces, Favorites, Storage, Settings, search, folders, preview modal, context actions, and tray menu.

### Library and settings

- **Local library:** index, sidecar metadata, favorites/star protection, storage usage, automatic cleanup of oldest unstarred items, library-folder switching, and unique temporary save names. **Show in folder** opens the file in Explorer.
- **Settings:** F8 replay length (5–300 seconds), independent F8/F9 frame rates and resolutions, hover-preview FPS (10/15/30), resolution Fit/Keep-native choice, recommended/custom bitrate with warnings, quality preset, encoder preference, GPU adapter selection, direct WGC capture/cursor toggles, microphone/system-audio toggles and microphone device, **Clip on any target**, automatic cleanup, storage limit, library folder, and rebindable shortcuts.
- **Frame-rate controls:** F8 and F9 share presets **24/30/60/120/144 fps** and custom **1–512** ranges, while retaining independent values. Hover previews have a separate **10/15/30 FPS** setting. F9 records until manually stopped; F8's rolling replay window remains configurable.
- **Settings profile:** export/import `settings-export.json` in the library folder.
- **Diagnostics:** rolling `logs\clipvault.log` (about 1 MB with a `.1` backup) records capture/encoder/audio/settings errors, capture fallbacks, and panic reports. `--self-test` runs real screenshot, recording, replay, and player checks; audio endpoint availability is diagnostic rather than a hard requirement. Report bugs with the log and exact reproduction steps on the [issue tracker](https://github.com/CLBcode06/ClipVault/issues); report Defender false positives through Microsoft's [file-submission portal](https://www.microsoft.com/en-us/wdsi/filesubmission) and see [Windows release trust](docs/WINDOWS_RELEASE_TRUST.md).
- **Interrupted-recording recovery:** readable partial recordings from `Temp\` are imported as **Recovered recording** clips; unreadable partial files are kept and reported rather than silently deleted.

## Privacy and offline behavior

ClipVault captures the screen and microphone locally. Recordings, screenshots, settings, indexes and diagnostic logs stay on the machine and the library folder you choose. There is no runtime account, upload, sharing, telemetry, analytics, or cloud dependency in the source. See [PRIVACY.md](PRIVACY.md).

## Important limitations and unfinished work

- **Validation status:** real gameplay coverage is limited to the test machine and automated/self-test checks; exclusive fullscreen, protected/DRM content, anti-cheat behavior, every GPU vendor/driver, and every resolution were not exhaustively validated. Extended sessions and hardware-specific capture behavior should be tested on your Windows machine.
- **Audio is one mixed track:** microphone and system audio are mixed to one AAC track. Separate tracks and per-source synchronization beyond the worker's bounded mixing are not implemented.
- **No trimming or editing workflow:** in-point/out-point selection, saving a trimmed copy, and per-game profiles are product-direction items, not available features in this beta. The original recording is never overwritten because no trim operation is exposed.
- **Replay loop caveats:** the continuous encoded replay path is H.264-only even if F8 encoder preference is set to H.265. Known issues remain open for nominal pacing/timestamps and A/V drift (#37), swallowed encoded-loop errors (#38), F8/stop race safety (#39), and full encoder/audio timeline reset on target changes (#49). Do not assume those are fixed in the beta.
- **Resolution and Fit:** resolution presets apply only when **Fit with letterbox** is selected; the default **Keep native size** leaves capture at native dimensions. Scaling is CPU-based and can limit high-resolution/high-FPS Fit capture. Native recommended bitrate is estimated using 1080p dimensions.
- **Encoder display/logging:** the Settings page indicates whether a hardware H.264 encoder is available and whether F8 is using continuous H.264 or the JPEG fallback, but does not show the selected MFT's full name/vendor in the UI; the chosen encoder name is logged when replay starts.
- **Memory:** the 96 MiB limit is a replay payload budget only, not a cap on process working set. Capture buffers, temporary JPEG/encoder buffers, decoded frames, and Media Foundation buffers are outside that account.
- **Windows only:** Windows 10/11 x64 with Media Foundation is required. Some hardware/driver combinations may lack hardware H.264 and use the JPEG replay path.
- **Not implemented:** Start-with-Windows is not exposed as a working feature in the current dashboard; the stored legacy field is not used to create a startup shortcut. There are no AI features, automatic event clipping, cloud uploads, sharing, accounts, social features, or mobile clients.

## Memory model: replay payload budget vs process RAM

- **Replay payload budget: 96 MiB (hard cap).** This covers only replay-owned data: the encoded H.264/AAC payload of the live ring or the JPEG frames plus PCM audio on the fallback path, including an in-flight F8 save until its drain is dropped. Admission uses an atomic reservation so the accounted payload does not exceed the budget. Oldest data is evicted (keyframe-aligned groups on the encoded path, frame+audio pairs on the JPEG path).
- **Process RAM is higher and is not capped by the budget.** Working set/private bytes include the dashboard, GDI/D3D resources, capture buffers, decoded frames, JPEG conversion buffers, Media Foundation working buffers, and allocator capacity. See [docs/memory-benchmarks.md](docs/memory-benchmarks.md) and [docs/memory-optimisation.md](docs/memory-optimisation.md) for prior measurements and the allocation model.

## Build and test

Requirements: Windows 10/11 x64, Rust/Cargo (MSVC stable toolchain with `rustfmt` and `clippy`), Windows SDK/Media Foundation, and the crates in `Cargo.lock`.

```powershell
cargo fmt --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo build --release --locked
target\release\clipvault.exe --version
target\release\clipvault.exe --self-test --root C:\Temp\clipvault-selftest
```

`--self-test` performs a real screenshot, a short MP4 recording with audio, a replay clip save from the rolling buffer, and in-app playback/seek checks, then prints diagnostics and exits non-zero for required check failures. `cargo test --locked` runs the unit tests covering lib/MP4 parsing, replay memory/pairing, audio conversion and bounds, capture crop/error handling, logging, locking, hotkeys, PNG/JPEG, and config migration. CI runs formatting, Clippy with warnings denied, unit tests, all-targets build, and `cargo audit` on Windows; the replay benchmark is manual/weekly. See [CONTRIBUTING.md](CONTRIBUTING.md) and `docs/OVERHAUL_TEST_PLAN.md` for the manual Windows capture matrix.

## Source layout

- `src/main.rs`: CLI/startup and DPI awareness
- `src/ui.rs`: native GDI dashboard, tray, hotkeys, preview modal and player UI
- `src/engine.rs`: target tracking, recording/replay orchestration, save/finalization, library sync
- `src/capture.rs`: WGC / DXGI Desktop Duplication / GDI frame acquisition and screenshots
- `src/encoder.rs`: Media Foundation H.264/HEVC + AAC MP4 sink writer and replay encode path
- `src/live_encode.rs`: continuous hardware H.264/AAC replay ring encoders and pass-through mux
- `src/audio.rs`: dedicated WASAPI microphone + system-loopback worker, resamplers and mixer
- `src/replay.rs`, `src/replay_encoded.rs`, `src/replay_memory.rs`: rolling JPEG/PCM and encoded-sample replay buffers with shared budget accounting
- `src/jpeg.rs`, `src/png.rs`: WIC JPEG and lossless PNG codecs
- `src/player.rs`: Media Foundation + WinMM in-app clip player
- `src/library.rs`, `src/models.rs`: local index/folders/metadata/settings and shared models
- `src/game.rs`, `src/catalog.rs`: foreground detection and game/browser/application classification
- `src/log.rs`, `src/sync.rs`, `src/disk.rs`: diagnostics, lock recovery and disk-space guard
- `src/winrt.rs`: capture capability probe
- `benches/replay_memory.rs`: replay allocation/timing benchmark
- `docs/`: product direction, overhaul test plan, and memory notes

## License

MIT — see [LICENSE](LICENSE).


## Windows installer and storage (v0.5.0)

The Windows x64 installer is built from `setup/ClipVault.iss`. It installs per-user (no
administrator prompt), creates a Start Menu shortcut, offers an optional desktop shortcut,
and can launch ClipVault after setup. Re-running the installer upgrades the same AppId/install
location. Uninstall removes the application files and shortcuts but deliberately leaves the
user's settings and recordings untouched.

Fresh installations use the Windows Videos Known Folder, including Windows/OneDrive folder
redirection, as the default root:

```text
Videos/ClipVault/
  Videos/<Games|Other>/<game>/
  Screenshots/<Games|Other>/<game>/
```

The configured root can be changed in Settings. Existing installations retain their saved
library-root pointer and existing `Captures/` files; no recordings are moved or deleted by
upgrade. New captures use separate video and screenshot trees when the selected root is the
new layout.

The replay payload budget is selected from physical and currently available RAM (one eighth of
physical RAM, no more than half of currently available RAM, bounded to 64 MiB..1 GiB). It is a
hard cap for replay payloads, not a process-wide memory limit; a busy or low-memory machine can
still hold less than the requested replay duration. The UI's replay-window warning reports the
duration that currently fits.

The application-level **Start ClipVault with Windows** option uses the current user's Run key.
**Close to system tray** controls whether the window close button hides the dashboard or exits;
an explicit Exit from the tray always exits. Existing v0.4.x settings migrate to preserve their
previous close-to-tray behaviour.
