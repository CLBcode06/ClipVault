# ClipVault

ClipVault is a **free, offline-first Windows gameplay recorder** with a rolling instant-replay buffer, manual full-session recording, lossless screenshots, and a local library. It is a native Rust application: no account, upload, telemetry, cloud service, ads, or browser/Electron runtime.

- [Source code](https://github.com/CLBcode06/ClipVault) - [Releases](https://github.com/CLBcode06/ClipVault/releases) - [Wiki](https://github.com/CLBcode06/ClipVault/wiki) - [Changelog](CHANGELOG.md)

> **Release:** this is ClipVault **0.6.0** (release tag `v0.6.0`) for Windows 10/11 x64. See the known limitations below before relying on a capture workflow.

## Download and run

1. **Windows installer (recommended):** download `ClipVault-0.6.0-Setup-x64.exe` and its `ClipVault-0.6.0-Setup-x64.exe.sha256` checksum from the [v0.6.0 release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.6.0), and verify the SHA-256 with `Get-FileHash .\ClipVault-0.6.0-Setup-x64.exe -Algorithm SHA256`. Run the installer; it installs per-user under `%LOCALAPPDATA%\Programs\ClipVault` without an administrator prompt, adds a Start Menu shortcut and an optional desktop shortcut, and can launch ClipVault when setup finishes. Re-running it upgrades the same installation; uninstall removes the app and its shortcuts but leaves your settings and recordings untouched.
2. **Portable ZIP:** download `ClipVault-0.6.0-win64.zip` and `ClipVault-0.6.0-win64.zip.sha256`, verify the ZIP with `Get-FileHash .\ClipVault-0.6.0-win64.zip -Algorithm SHA256`, extract it, and run `ClipVault.exe`. No installer is required.
3. ClipVault lives in the **system tray** (click the tray icon or press **F7** to show/hide the dashboard; the tray menu has Open ClipVault, Settings, Save clip, Start/stop record, Take screenshot, and Exit). **Close to system tray** is off by default for new installations and on for settings migrated from older schemas; **Confirm exit while recording** is on by default.
4. Default shortcuts: **F8** save a clip of the previous N seconds from the rolling replay buffer, **F9** start/stop an unlimited-duration live recording, **F10** take a screenshot, and **F7** show/hide the dashboard. All four are rebindable in **Settings > Shortcuts**.
5. **Start with Windows** is available in Settings. It registers ClipVault in the current user's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` key and does not require administrator rights.
6. New captures are stored in separate `Videos` and `Screenshots` trees under `CaptureLibrary` inside the library root. Fresh installations resolve the root through the Windows Videos Known Folder (typically `%USERPROFILE%\Videos\ClipVault`, or the redirected folder Windows reports), giving paths such as `...\ClipVault\CaptureLibrary\Videos\Games\<game>\` and `...\ClipVault\CaptureLibrary\Screenshots\Other\<target>\`. Existing installations keep their saved root and legacy `Captures\` content remains discoverable. Change the root in **Settings > Storage > Library folder** or with `--root`; **Restore** returns the root to the default Videos location. Root changes are blocked while recording and do not delete files at the previous root.
7. The ZIP contains `ClipVault.exe`, `README.md`, `CHANGELOG.md`, `LICENSE`, and `SHA256SUMS.txt`; the release publishes both `ClipVault-0.6.0-win64.zip.sha256` and `ClipVault-0.6.0-Setup-x64.exe.sha256`.

Command line: `ClipVault.exe [--root <folder>] [--self-test] [--probe <clip.mp4>] [--version] [--help]`.

## What works

### Capture and replay

- **Foreground target tracking:** ClipVault detects the game, browser page, application or desktop in front, chooses a capture rectangle, and files captures into the local library.
- **Frame sources:** Windows Graphics Capture (WGC), with DXGI Desktop Duplication and GDI fallback paths. WGC is the preferred direct-capture path and is also used for screenshots when available.
- **Rolling pre-roll replay (F8):** keeps the previous configured clip-length window in the background and saves it when F8 is pressed or **Save clip** is chosen. The replay buffer follows the foreground target, starts a fresh segment on target/size changes, and pauses while a live recording is running.
- **F8 MP4 save pipeline (0.6.0):** when the continuous hardware H.264 ring is active, F8 writes the already-encoded H.264/AAC samples directly into a standard MP4 using ClipVault's native MP4 writer. The writer builds the container metadata and sample tables without re-encoding. If direct writing fails, ClipVault falls back to the Media Foundation mux path; JPEG + PCM replay remains the compatibility path when continuous hardware H.264 is unavailable or not selected.
- **Two replay paths:**
  - On a machine with a working **hardware H.264 encoder**, the replay ring continuously encodes H.264 video and AAC audio, then remuxes already-encoded samples into an MP4 on F8. A software H.264 selection is rejected for the continuous ring; the JPEG path is used instead.
  - Otherwise the replay path uses **JPEG-compressed frames plus PCM audio**, then re-encodes the saved clip to MP4. JPEG compression is handed off to a separate bounded worker so it does not block capture/audio.
- **Adaptive replay payload budget:** the live replay buffer and in-flight replay saves share one adaptive payload budget, selected at startup from Windows memory information: one eighth of physical RAM, capped at half currently available RAM, and clamped between **64 MiB and 1 GiB** (256 MiB if Windows cannot report memory). It counts encoded/JPEG video payload and audio, evicts the oldest data to stay within the limit, and is separate from total process RAM. High-resolution/high-entropy content can therefore hold a shorter window than the configured clip length.
- **Manual recording (F9):** starts an MP4 recording of the active target and continues until F9 is pressed again or a capture, encoder, or low-disk condition requires it to stop. Media Foundation encodes H.264/HEVC + AAC and streams samples to disk throughout the session.
- **Screenshots (F10):** capture the active target as a **lossless PNG** compressed with zlib deflate and adaptive PNG filters. DXGI screenshot fallback crops to the requested window rectangle.

### Audio

- **Microphone** (default or selected capture endpoint, WASAPI shared mode) and **system/recipient audio** (default output endpoint, WASAPI loopback) can be enabled independently.
- Both are resampled to **48 kHz stereo** and mixed into **one stereo AAC track** in every supported clip and recording. Separate microphone/system tracks are **not** implemented.
- Audio capture runs on its own worker with bounded endpoint/resampler backlogs and a short priming period, so endpoint polling does not block video capture. Underruns are padded locally so the encoder clock can continue.

### Player, previews and dashboard

- **In-app player:** clips open in the built-in preview using Media Foundation video/audio decoding on a background worker and a dedicated bounded WinMM `waveOut` audio queue (~85 ms application-side buffering, 1 ms timer resolution only during audible playback). Decoded frames are presented directly without rebuilding the dashboard on every frame. Controls include play/pause (**Space**), seek bar and **−5 s/+5 s** (**Left/Right**), mute (**M**), replay (**R**), and close (**Esc**). Player open/seek errors include the underlying error chain. RGB32 decoding uses the Media Foundation 2D buffer's actual scanline pointer and pitch when available, preventing incorrect stride interpretation on decoder surfaces.
- **Video posters and hover preview:** clip cards get asynchronously decoded poster frames; hovering a clip card starts one muted preview and releases it when the pointer leaves. The preview cadence is configurable at 10, 15, or 30 FPS in Settings and does not affect F8/F9 capture frame rates.
- **Screenshot previews:** screenshots preview at viewer resolution rather than upscaling gallery thumbnails.
- **Native dashboard:** owner-drawn GDI interface with Home, Clips, Screenshots, Games & spaces, Favorites, Storage, Settings, search, folders, preview modal, context actions, and tray menu.

### Library and settings

- **Local library:** index, sidecar metadata, favorites/star protection, storage usage, automatic cleanup of oldest unstarred items, library-folder switching, and unique temporary save names. **Show in folder** opens the file in Explorer.
- **Storage layout:** new clips go into `CaptureLibrary\Videos\Games\<game>` or `CaptureLibrary\Videos\Other\<target>`; new screenshots go into `CaptureLibrary\Screenshots\Games\<game>` or `CaptureLibrary\Screenshots\Other\<target>`. Legacy `CaptureLibrary\Captures\<Category>\<slug>` and older direct-under-`CaptureLibrary` files are still scanned into the library and are not moved or deleted during upgrade. The default root is resolved through the Windows Videos Known Folder API; if that fails, ClipVault falls back to `%USERPROFILE%\Videos\ClipVault`.
- **Library root and Restore:** **Settings > Storage** shows the library folder, lets you browse to or type a custom root, and provides **Restore** to switch back to the default Videos root. Root changes are refused while a recording is running; the previous root is left on disk rather than deleted.
- **Settings:** F8 replay length (5–300 seconds), independent F8/F9 frame rates and resolutions, hover-preview FPS (10/15/30), resolution presets that fit/letterbox automatically (or Native size), recommended/custom bitrate with warnings, quality preset, encoder preference, GPU adapter selection, direct WGC capture/cursor toggles, microphone/system-audio toggles and microphone device, **Clip on any target**, marking an unknown executable as a game from the Home target card, automatic cleanup, storage limit, library folder, **Start ClipVault with Windows**, **Close to system tray**, **Confirm exit while recording**, and rebindable shortcuts.
- **Frame-rate controls:** F8 and F9 share presets **24/30/60/120/144 fps** and custom **1–512** ranges, while retaining independent values. Hover previews have a separate **10/15/30 FPS** setting. F9 records until manually stopped; F8's rolling replay window remains configurable.
- **Settings migration:** settings schema is now **v4**. Existing settings files are migrated in place while preserving preferences; schema v3's hover-preview FPS is retained. New installs default to Close to system tray off and Confirm exit while recording on; settings from schema v3 and older enable Close to system tray to preserve the previous close behaviour, with Confirm exit while recording on. Unreadable settings files are preserved as `.corrupt` backups before defaults are restored.
- **Close and exit behaviour:** when **Close to system tray** is on, closing the dashboard with the X hides it to the tray; explicit **Exit** from the tray always exits. If a recording is active (or settings are unsaved) when the close button would otherwise hide the window, ClipVault asks before stopping and exiting; **Confirm exit while recording** controls the recording prompt. When Close to system tray is off, the close button exits directly and stops any active recording, waiting for finalisation to finish. Exiting from the tray follows the explicit exit path.
- **Settings profile:** export/import `settings-export.json` in the library folder.
- **Diagnostics:** rolling `logs\clipvault.log` (about 1 MB with a `.1` backup) records capture/encoder/audio/settings errors, capture fallbacks, and panic reports. Report bugs with the log and exact reproduction steps on the [issue tracker](https://github.com/CLBcode06/ClipVault/issues); report Defender false positives through Microsoft's [file-submission portal](https://www.microsoft.com/en-us/wdsi/filesubmission) and see [Windows release trust](docs/WINDOWS_RELEASE_TRUST.md).
- **Interrupted-recording recovery:** readable partial recordings from `Temp\` are imported as **Recovered recording** clips; unreadable partial files are kept and reported rather than silently deleted.

## Privacy and offline behavior

ClipVault captures the screen and microphone locally. Recordings, screenshots, settings, indexes and diagnostic logs stay on the machine and the library folder you choose. There is no runtime account, upload, sharing, telemetry, analytics, or cloud dependency in the source. See [PRIVACY.md](PRIVACY.md).

## Important limitations and unfinished work

- **Validation status:** automated checks cover 102 unit tests (including a real 1920x1080 Media Foundation replay encode dimension check and odd-native frame padding regression test) and Windows CI (formatting check, Clippy, tests, all-targets build, `cargo audit`, release build, installer build, and `--version` smoke test). Real gameplay/hardware coverage is limited to the test machine: exclusive fullscreen, protected/DRM content, anti-cheat behavior, every GPU vendor/driver, and every resolution were not exhaustively validated. Extended sessions and hardware-specific capture behavior should be tested on your Windows machine. CI does not establish that every gameplay scenario has been tested, and `--self-test` is not claimed to pass because of the known live-recording script limitation below.
- **Windows and hardware coverage:** Windows 10/11 x64 is the only supported target. Exclusive fullscreen capture may behave differently depending on the game and capture API. Protected/DRM content may not be capturable, and anti-cheat compatibility has not been exhaustively validated.
- **Replay memory and duration:** the adaptive budget is a replay payload budget, not a total process RAM limit. Capture buffers, temporary JPEG/encoder buffers, decoded frames, and Media Foundation buffers are outside that account. High-resolution/high-entropy footage can hit the budget before the configured duration; Settings shows an amber replay-window warning when the estimated budget cannot hold the configured F8 length.
- **Replay loop and open issues:** the continuous encoded replay path uses hardware H.264. When H.265 is selected, F8 uses the JPEG + PCM ring and prefers HEVC when encoding the saved clip, falling back to H.264 if unavailable. Replay audio/video use capture-clock timing, encoder failures are logged and recovered or stopped cleanly, and target changes reset both encoders. **Replay validation:** replay audio intervals are now based on elapsed capture time, with timestamps taken after capture returns. The earlier first-chunk interval issue has been addressed in the replay timing path, but real-game audio/video synchronization still needs validation across representative hardware and 60/144 FPS gameplay. The 15-second grace period and **Mark as game** action also still need broad Windows gameplay validation. The first-run explanation now lets users choose whether to enable **Clip on any target** or keep the recognised-games-only default.
- **Audio is one mixed track:** microphone and system audio are mixed to one 48 kHz stereo AAC track. Separate tracks and per-source synchronization beyond the worker's bounded mixing are not implemented.
- **No trimming or editing workflow:** in-point/out-point selection, saving a trimmed copy, and per-game profiles are product-direction items, not available features. The original recording is never overwritten because no trim operation is exposed.
- **Resolution:** presets always fit/letterbox the source to the exact selected dimensions; Native preserves source dimensions (odd sizes are padded to even rather than cropped). Scaling is CPU-based and can limit high-resolution/high-FPS preset capture. Native recommended bitrate is estimated using 1080p dimensions.
- **Encoder display/logging:** the Settings page indicates whether a hardware H.264 encoder is available and whether F8 is using continuous H.264 or the JPEG fallback, but does not show the selected MFT's full name/vendor in the UI; the chosen encoder name is logged when replay starts.
- **Signing and Windows warnings:** no publisher signing certificate is configured by default. The v0.6.0 release assets are **unsigned** unless signing secrets are configured for a build, and the Setup installer `.exe` is not Authenticode-signed by the workflow even when the embedded executable is signed. Unsigned builds can trigger SmartScreen or Microsoft Defender warnings. Check `Get-AuthenticodeSignature` and verify the published `.sha256` files before running; report false positives through Microsoft's portal. See [docs/WINDOWS_RELEASE_TRUST.md](docs/WINDOWS_RELEASE_TRUST.md) and [SECURITY.md](SECURITY.md).
- **Not implemented:** AI features, automatic event clipping, cloud uploads, sharing, accounts, social features, or mobile clients.

## Memory model: replay payload budget vs process RAM

- **Replay payload budget (adaptive, hard-capped at runtime).** At startup, ClipVault reads Windows memory status and chooses `min(physical RAM / 8, currently available RAM / 2)` clamped to **64 MiB..1 GiB**; if the memory query fails it uses **256 MiB**. The budget covers only replay-owned data: encoded H.264/AAC access units of the live ring or JPEG frames plus PCM audio on the fallback path, including an in-flight F8 save until its drain is dropped. Admission uses an atomic reservation so the accounted payload does not exceed the selected budget. Oldest data is evicted (keyframe-aligned groups on the encoded path, frame+audio pairs on the JPEG path).
- **Process RAM is higher and is not capped by the budget.** Working set/private bytes include the dashboard, GDI/D3D resources, capture buffers, decoded frames, JPEG conversion buffers, Media Foundation working buffers, and allocator capacity. See [docs/memory-benchmarks.md](docs/memory-benchmarks.md) and [docs/memory-optimisation.md](docs/memory-optimisation.md) for prior historical measurements and the allocation model; those documents predate the v0.5.0 adaptive budget.

## Build and test

Requirements: Windows 10/11 x64, Rust/Cargo (MSVC stable toolchain with `rustfmt` and `clippy`), Windows SDK/Media Foundation, and the crates in `Cargo.lock`. Building the installer requires Inno Setup (the CI workflow installs it on the Windows runner).

```powershell
cargo fmt --all
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo build --release --locked
target\release\clipvault.exe --version
```

CI runs a formatting check (`cargo fmt --all -- --check`), Clippy with warnings denied, unit tests, all-targets build, `cargo audit`, the release executable build, Inno Setup installer compilation, and a `--version` smoke test on Windows. The test suite covers lib/MP4 parsing, replay memory/pairing and adaptive budget logic, encoded replay ring drain/timestamps, exact 1080p encode dimensions, odd-native padding, settings migration to schema v4, storage roots, audio conversion and bounds, capture crop/error handling, logging, locking, hotkeys, PNG/JPEG, and config migration. See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/OVERHAUL_TEST_PLAN.md](docs/OVERHAUL_TEST_PLAN.md) for the manual Windows capture matrix.

`--self-test` is intended to perform a real screenshot, a short live recording, an audio probe, a replay clip save, and in-app playback/seek checks and print diagnostics. **Known limitation:** in v0.6.0 the live-recording check still starts unlimited-duration F9 recording but does not press stop itself, so that check can time out and the rest of the self-test may not complete; do not treat a failed self-test as proof that manual recording is broken, or a passing unit-test suite as full gameplay validation.

## Source layout

- `src/main.rs`: CLI/startup and DPI awareness
- `src/ui.rs`: native GDI dashboard, tray, hotkeys, preview modal and player UI
- `src/engine.rs`: target tracking, recording/replay orchestration, save/finalization, library sync
- `src/capture.rs`: WGC / DXGI Desktop Duplication / GDI frame acquisition and screenshots
- `src/encoder.rs`: Media Foundation H.264/HEVC + AAC MP4 sink writer and replay encode path
- `src/live_encode.rs`: continuous hardware H.264/AAC replay ring encoders and pass-through mux
- `src/audio.rs`: dedicated WASAPI microphone + system-loopback worker, resamplers and mixer
- `src/replay.rs`, `src/replay_encoded.rs`, `src/replay_memory.rs`: rolling JPEG/PCM and encoded-sample replay buffers with adaptive shared budget accounting
- `src/startup.rs`, `src/storage.rs`: per-user Windows startup registration and Videos known-folder/storage layout helpers
- `src/jpeg.rs`, `src/png.rs`: WIC JPEG and lossless PNG codecs
- `src/player.rs`: Media Foundation + WinMM in-app clip player
- `src/library.rs`, `src/models.rs`: local index/folders/metadata/settings and shared models
- `src/game.rs`, `src/catalog.rs`: foreground detection and game/browser/application classification
- `src/log.rs`, `src/sync.rs`, `src/disk.rs`: diagnostics, lock recovery and disk-space guard
- `src/winrt.rs`: capture capability probe
- `benches/replay_memory.rs`: replay allocation/timing benchmark
- `setup/ClipVault.iss`: per-user Inno Setup Windows installer
- `docs/`: product direction, overhaul test plan, release trust, and memory notes

## License

MIT — see [LICENSE](LICENSE).
