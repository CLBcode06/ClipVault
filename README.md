# ClipVault

ClipVault is a **free, offline-first Windows gameplay recorder** with a rolling instant-replay buffer, manual full-session recording, lossless screenshots, and a local library. It is a native Rust application: no account, upload, telemetry, cloud service, ads, or browser/Electron runtime.

- [Source code](https://github.com/CLBcode06/ClipVault) - [Releases](https://github.com/CLBcode06/ClipVault/releases) - [Wiki](https://github.com/CLBcode06/ClipVault/wiki) - [Changelog](CHANGELOG.md)

> **Release:** this is ClipVault **0.6.2** (restored clip-card hover previews) for Windows 10/11 x64. See the known limitations below before relying on a capture workflow.

## Download and run

1. **Windows installer (recommended):** download `ClipVault-0.6.2-Setup-x64.exe` and its `ClipVault-0.6.2-Setup-x64.exe.sha256` checksum from the [v0.6.2 GitHub release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.6.2), and verify the SHA-256 with `Get-FileHash .\ClipVault-0.6.2-Setup-x64.exe -Algorithm SHA256`. Run the installer; it installs per-user under `%LOCALAPPDATA%\Programs\ClipVault` without an administrator prompt, adds a Start Menu shortcut and an optional desktop shortcut, and can launch ClipVault when setup finishes. If ClipVault is already installed, running Setup again presents **Update ClipVault** and **Uninstall ClipVault** choices. Update replaces the installed application in place; uninstall runs the registered uninstaller. The installer is per-user and does not require administrator rights. Uninstall removes the application and shortcuts while preserving settings, library indexes, logs, clips and screenshots stored outside the application folder in your configured library/data location. The standard Windows Installed Apps / Apps & features uninstall entry is also available.
2. **Portable ZIP:** download `ClipVault-0.6.2-win64.zip` and `ClipVault-0.6.2-win64.zip.sha256`, verify the ZIP with `Get-FileHash .\ClipVault-0.6.2-win64.zip -Algorithm SHA256`, extract it, and run `ClipVault.exe`. No installer is required.
3. ClipVault lives in the **system tray** (click the tray icon or press **F7** to show/hide the dashboard; the tray menu has Open ClipVault, Settings, Save clip, Start/stop record, Take screenshot, and Exit). **Close to system tray** is off by default for new installations and on for settings migrated from older schemas; **Confirm exit while recording** is on by default.
4. Default shortcuts: **F8** save a clip of the previous N seconds from the rolling replay buffer, **F9** start/stop an unlimited-duration live recording, **F10** take a screenshot, and **F7** show/hide the dashboard. All four are rebindable in **Settings > Shortcuts**.
5. **Start with Windows** is available in Settings. It registers ClipVault in the current user's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` key and does not require administrator rights.
6. New captures are stored in separate `Videos` and `Screenshots` trees under `CaptureLibrary` inside the library root. Fresh installations resolve the root through the Windows Videos Known Folder (typically `%USERPROFILE%\Videos\ClipVault`, or the redirected folder Windows reports), giving paths such as `...\ClipVault\CaptureLibrary\Videos\Games\<game>\` and `...\ClipVault\CaptureLibrary\Screenshots\Other\<target>\`. Existing installations keep their saved root and legacy `Captures\` content remains discoverable. Change the root in **Settings > Storage > Library folder** or with `--root`; **Restore** returns the root to the default Videos location. Root changes are blocked while recording and do not delete files at the previous root.
7. The ZIP contains `ClipVault.exe`, `README.md`, `CHANGELOG.md`, `LICENSE`, and `SHA256SUMS.txt`; the release publishes both `ClipVault-0.6.2-win64.zip.sha256` and `ClipVault-0.6.2-Setup-x64.exe.sha256`.

Command line: `ClipVault.exe [--root <folder>] [--self-test] [--probe <clip.mp4>] [--version] [--help]`.

## v0.6.1 installer changes

- Re-running Setup when ClipVault is already installed offers **Update ClipVault** or **Uninstall ClipVault**. Update continues through the standard installer wizard and reuses the existing installation directory.
- The uninstall choice launches the registered ClipVault uninstaller, waits for it to finish, and exits Setup rather than continuing into a fresh installation. Cleanup only attempts to remove the application directory if it is empty.
- Existing per-user installation identity, Start Menu shortcuts and Windows uninstall registration are retained. User clips, screenshots, settings, indexes and logs are stored outside the application directory and are not intentionally removed by uninstall.
- Fresh installations continue to use the normal installation wizard; maintenance choices appear when an existing registered installation is detected.

## What works

### Capture and replay

- **Clip-card hover previews (v0.6.2):** hovering a clip card opens a muted preview of the original saved MP4 after a short debounce. Preview decoding starts on a background worker, follows the **Hover preview FPS** setting (10/15/30 FPS), and is cancelled when the hover target changes or the preview is no longer relevant. It does not create proxy/preview files, re-encode clips, or play audio.

- **Foreground target tracking:** ClipVault detects the game, browser page, application or desktop in front, chooses a capture rectangle, and files captures into the local library.
- **Frame sources:** Windows Graphics Capture (WGC), with DXGI Desktop Duplication and GDI fallback paths. WGC is the preferred direct-capture path and is also used for screenshots when available.
- **Rolling pre-roll replay (F8):** keeps the previous configured clip-length window in the background and saves it when F8 is pressed or **Save clip** is chosen. The replay buffer follows the foreground target, starts a fresh segment on target/size changes, and pauses while a live recording is running.
- **F8 MP4 save pipeline (0.6.0):** when the continuous encoded H.264/AAC replay ring is active, F8 drains the already-encoded H.264 video and AAC audio samples and writes a standard, non-fragmented MP4 directly using ClipVault's native MP4 writer (`src/mp4_writer.rs`). The writer builds `ftyp`/`moov`/`mdat`, decoder configuration, sample tables, timestamps and edit lists without re-encoding, writing to a temporary file and atomically replacing the destination. If direct writing fails, ClipVault removes the partial output and falls back to the Media Foundation mux path; JPEG + PCM replay remains the compatibility path when the continuous encoded ring is not selected or cannot start.
- **Two replay paths:**
  - When **Auto** or **H.264** is selected, the replay ring continuously encodes H.264 video and AAC audio into a keyframe-aligned ring, preferring a hardware H.264 encoder and accepting a continuous software H.264 fallback with a higher-CPU warning. F8 saves the already-encoded samples directly with the native MP4 writer (with Media Foundation muxing as fallback); no second encode is performed on the normal path.
  - When **H.265** is selected or continuous encoded replay initialization fails, the replay path uses **JPEG-compressed frames plus PCM audio**, then re-encodes the saved clip to MP4 (preferring HEVC for H.265 with H.264 fallback). JPEG compression is handed off to a separate bounded worker so it does not block capture/audio.
- **Adaptive replay payload budget:** the live replay buffer and in-flight replay saves share one adaptive payload budget, selected at startup from Windows memory information: one eighth of physical RAM, capped at half currently available RAM, and clamped between **64 MiB and 1 GiB** (256 MiB if Windows cannot report memory). It counts encoded/JPEG video payload and audio, evicts the oldest data to stay within the limit, and is separate from total process RAM. High-resolution/high-entropy content can therefore hold a shorter window than the configured clip length.
- **Manual recording (F9):** starts an MP4 recording of the active target and continues until F9 is pressed again or a capture, encoder, or low-disk condition requires it to stop. Media Foundation encodes H.264/HEVC + AAC and streams samples to disk throughout the session.
- **Screenshots (F10):** capture the active target as a **lossless PNG** compressed with zlib deflate and adaptive PNG filters. DXGI screenshot fallback crops to the requested window rectangle.

### Audio

- **Microphone** (default or selected capture endpoint, WASAPI shared mode) and **system/recipient audio** (default output endpoint, WASAPI loopback) can be enabled independently.
- Both are resampled to **48 kHz stereo** and mixed into **one stereo AAC track** in every supported clip and recording. Separate microphone/system tracks are **not** implemented.
- Audio capture runs on its own worker with bounded endpoint/resampler backlogs and a short priming period, so endpoint polling does not block video capture. Underruns are padded locally so the encoder clock can continue.

### Player, previews and dashboard

- **In-app player:** clips open in the built-in preview using Media Foundation video/audio decoding on a background worker and a dedicated bounded WinMM `waveOut` audio queue (~85 ms application-side buffering, 1 ms timer resolution only during audible playback). Decoded frames are presented directly without rebuilding the dashboard on every frame. Controls include play/pause (**Space**), seek bar and **−5 s/+5 s** (**Left/Right**), mute (**M**), replay (**R**), and close (**Esc**). Player open/seek errors include the underlying error chain. RGB32 decoding uses `IMF2DBuffer::Lock2D` when available to read the decoder surface's actual scanline-zero pointer and signed pitch, fixing diagonal black/white corruption seen with some F8 clips while retaining a contiguous-buffer fallback.
- **Video posters and previews:** clip cards get asynchronously decoded poster/thumbnail frames; screenshot previews render at viewer resolution rather than upscaling gallery thumbnails. Automatic muted hover-video previews are restored in v0.6.2. Clip cards open the saved MP4 in the silent player after a short hover debounce; opening runs on a background worker and uses the configured 10/15/30 FPS cadence. Previews read the original clip directly and keep decoded frames in memory, so they do not create extra preview files or increase library storage usage.
- **Native dashboard:** owner-drawn GDI interface with Home, Clips, Screenshots, Games & spaces, Favorites, Storage, Settings, search, folders, preview modal, context actions, and tray menu.

### Library and settings

- **Local library:** index, sidecar metadata, favorites/star protection, storage usage, automatic cleanup of oldest unstarred items, library-folder switching, and unique temporary save names. **Show in folder** opens the file in Explorer.
- **Storage layout:** new clips go into `CaptureLibrary\Videos\Games\<game>` or `CaptureLibrary\Videos\Other\<target>`; new screenshots go into `CaptureLibrary\Screenshots\Games\<game>` or `CaptureLibrary\Screenshots\Other\<target>`. Legacy `CaptureLibrary\Captures\<Category>\<slug>` and older direct-under-`CaptureLibrary` files are still scanned into the library and are not moved or deleted during upgrade. The default root is resolved through the Windows Videos Known Folder API; if that fails, ClipVault falls back to `%USERPROFILE%\Videos\ClipVault`.
- **Library root and Restore:** **Settings > Storage** shows the library folder, lets you browse to or type a custom root, and provides **Restore** to switch back to the default Videos root. Root changes are refused while a recording is running; the previous root is left on disk rather than deleted.
- **Settings:** F8 replay length (5–300 seconds), independent F8/F9 frame rates and resolutions, hover-preview FPS (10/15/30), resolution presets that fit/letterbox automatically (or Native size), recommended/custom bitrate with warnings, quality preset, encoder preference, GPU adapter selection, direct WGC capture/cursor toggles, microphone/system-audio toggles and microphone device, **Clip on any target**, marking an unknown executable as a game from the Home target card, automatic cleanup, storage limit, library folder, **Start ClipVault with Windows**, **Close to system tray**, **Confirm exit while recording**, and rebindable shortcuts.
- **Frame-rate controls:** F8 and F9 share presets **24/30/60/120/144 fps** and custom **1–512** ranges, while retaining independent values. Hover previews have a separate **10/15/30 FPS** setting. F9 records until manually stopped; F8's rolling replay window remains configurable.
- **Settings migration:** settings schema is now **v7**. Existing settings files are migrated in place while preserving preferences; schema v3's hover-preview FPS is retained. Schema v7 makes game-only F8 clipping the upgrade default and clears a previously enabled **Clip on any target** preference once (users can re-enable it in Settings); schema v6 enables Windows Graphics Capture direct capture for older installations unless explicitly changed later. New installs default to Close to system tray off and Confirm exit while recording on; settings from schema v3 and older enable Close to system tray to preserve the previous close behaviour, with Confirm exit while recording on. Unreadable settings files are preserved as `.corrupt` backups before defaults are restored.
- **Close and exit behaviour:** when **Close to system tray** is on, closing the dashboard with the X hides it to the tray; explicit **Exit** from the tray always exits. If a recording is active (or settings are unsaved) when the close button would otherwise hide the window, ClipVault asks before stopping and exiting; **Confirm exit while recording** controls the recording prompt. When Close to system tray is off, the close button exits directly and stops any active recording, waiting for finalisation to finish. Exiting from the tray follows the explicit exit path.
- **Settings profile:** export/import `settings-export.json` in the library folder.
- **Diagnostics:** rolling `logs\clipvault.log` (about 1 MB with a `.1` backup) records capture/encoder/audio/settings errors, capture fallbacks, and panic reports. Report bugs with the log and exact reproduction steps on the [issue tracker](https://github.com/CLBcode06/ClipVault/issues); report Defender false positives through Microsoft's [file-submission portal](https://www.microsoft.com/en-us/wdsi/filesubmission) and see [Windows release trust](docs/WINDOWS_RELEASE_TRUST.md).
- **Interrupted-recording recovery:** readable partial recordings from `Temp\` are imported as **Recovered recording** clips; unreadable partial files are kept and reported rather than silently deleted.

## Privacy and offline behavior

ClipVault captures the screen and microphone locally. Recordings, screenshots, settings, indexes and diagnostic logs stay on the machine and the library folder you choose. There is no runtime account, upload, sharing, telemetry, analytics, or cloud dependency in the source. See [PRIVACY.md](PRIVACY.md).

## Important limitations and unfinished work

- **Validation status:** automated checks include the unit test suite (MP4 writer/parser, replay memory and timing, encoded ring draining, encoder dimensions and H.264 headers, audio buffers, settings migrations, capture/scaler helpers and more) and Windows CI (formatting check, Clippy with warnings denied, unit tests, all-targets build, 1080p/1440p/4K CPU scaler benchmark, `cargo audit`, optimized release build, portable ZIP and installer packaging, and `--version` smoke test). Real gameplay/hardware coverage is limited to the test machine: exclusive fullscreen, protected/DRM content, anti-cheat behavior, every GPU vendor/driver, and every resolution were not exhaustively validated. Extended sessions and hardware-specific capture behavior should be tested on your Windows machine. CI does not establish that every gameplay scenario has been tested; real-world A/V synchronization across different hardware and 60/144 FPS gameplay remains a separate validation requirement.
- **Windows and hardware coverage:** Windows 10/11 x64 is the only supported target. Exclusive fullscreen capture may behave differently depending on the game and capture API. Protected/DRM content may not be capturable, and anti-cheat compatibility has not been exhaustively validated.
- **Replay memory and duration:** the adaptive budget is a replay payload budget, not a total process RAM limit. Capture buffers, temporary JPEG/encoder buffers, reusable JPEG conversion/output buffers, decoded frames, and Media Foundation buffers are outside that account. High-resolution/high-entropy footage can hit the budget before the configured duration; Settings shows an amber replay-window warning when the estimated budget cannot hold the configured F8 length, using the active encoded bitrate plus AAC rate for the encoded ring or the JPEG + PCM estimate for the fallback path.
- **Replay loop and open issues:** the continuous encoded replay ring prefers hardware H.264 and now also accepts a continuous software H.264 fallback with a higher-CPU warning; resize replacement and encoder recovery still require hardware and stop replay otherwise. When H.265 is selected, F8 uses the JPEG + PCM ring and prefers HEVC when encoding the saved clip, falling back to H.264 if unavailable. Replay audio/video use capture-clock timing, encoder failures are logged and recovered or stopped cleanly, and target changes reset both encoders. **Replay validation:** replay audio intervals are timestamped after capture returns and sized from elapsed capture time, and encoded audio timestamps are aligned to the interval. The earlier first-chunk interval issue has been addressed in the replay timing path, but real-game audio/video synchronization still needs validation across representative hardware and 60/144 FPS gameplay; 0.6.0 does not claim all real-world A/V sync problems are definitively solved. The 15-second grace period and **Mark as game** action also still need broad Windows gameplay validation. There is no first-run target-policy prompt in 0.6.0; schema v7 clears **Clip on any target** once on upgrade, and users can re-enable it in Settings or use **Mark as game** on the Home target card.
- **Audio is one mixed track:** microphone and system audio are mixed to one 48 kHz stereo AAC track. Separate tracks and per-source synchronization beyond the worker's bounded mixing are not implemented.
- **No trimming or editing workflow:** in-point/out-point selection, saving a trimmed copy, and per-game profiles are product-direction items, not available features. The original recording is never overwritten because no trim operation is exposed.
- **Resolution:** presets always fit/letterbox the source to the exact selected dimensions; Native preserves source dimensions (odd sizes are padded to even rather than cropped). Scaling is CPU-based using f32 bilinear interpolation with precomputed axis maps and can limit high-resolution/high-FPS preset capture; GPU scaling is not implemented. Native recommended bitrate is estimated using 1080p dimensions.
- **Encoder display/logging:** the Settings page indicates hardware H.264 availability and the configured F8 buffering/encoding mode; the running status bar and log report whether continuous H.264 (hardware or software fallback) or JPEG fallback is active, along with the selected encoder name. The Settings page does not show the selected MFT's full vendor/name list.
- **Signing and download warnings:** Authenticode signing is optional, matching the v0.6.2 workflow. When `WINDOWS_CERTIFICATE_BASE64` and `WINDOWS_CERTIFICATE_PASSWORD` are configured as GitHub Actions secrets with a legitimate publisher certificate, the workflow signs `ClipVault.exe` (SHA-256 with an RFC 3161 timestamp) and generates checksums for the resulting artifacts. A missing certificate does not block a tagged release: the Setup installer `.exe` itself is not signed by the workflow, and builds without those secrets are unsigned. Signing improves publisher identity but does not guarantee that Chrome Safe Browsing, Defender or SmartScreen will immediately trust a new/uncommon download. See [Windows release trust](docs/WINDOWS_RELEASE_TRUST.md) for verification and false-positive reporting steps.
- **Not implemented:** AI features, automatic event clipping, cloud uploads, sharing, accounts, social features, or mobile clients.

## Memory model: replay payload budget vs process RAM

- **Replay payload budget (adaptive, hard-capped at runtime).** At startup, ClipVault reads Windows memory status and chooses `min(physical RAM / 8, currently available RAM / 2)` clamped to **64 MiB..1 GiB**; if the memory query fails it uses **256 MiB**. The budget covers only replay-owned data: encoded H.264/AAC access units of the live ring or JPEG frames plus PCM audio on the fallback path, including an in-flight F8 save until its drain is dropped. Admission uses an atomic reservation so the accounted payload does not exceed the selected budget. Oldest data is evicted (keyframe-aligned groups on the encoded path, frame+audio pairs on the JPEG path). One recycled compressed JPEG output allocation and the reusable JPEG conversion scratch buffer are intentionally outside the payload account; debug builds assert on replay-memory over-release.
- **Process RAM is higher and is not capped by the budget.** Working set/private bytes include the dashboard, GDI/D3D resources, capture buffers, decoded frames, JPEG conversion buffers, Media Foundation working buffers, and allocator capacity. See [docs/memory-benchmarks.md](docs/memory-benchmarks.md) and [docs/memory-optimisation.md](docs/memory-optimisation.md) for prior historical measurements and the allocation model; those documents predate the v0.5.0 adaptive budget and remain historical notes.

## Build and test

Requirements: Windows 10/11 x64, Rust/Cargo (MSVC stable toolchain with `rustfmt` and `clippy`), Windows SDK/Media Foundation, and the crates in `Cargo.lock`. Building the installer requires Inno Setup (the CI workflow installs it on the Windows runner).

```powershell
cargo fmt --all
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo build --locked --all-targets
cargo bench --locked --bench scaler
cargo audit
cargo build --release --locked
target\release\clipvault.exe --version
```

CI runs a formatting check (`cargo fmt --all -- --check`), Clippy with warnings denied, unit tests, all-targets build, the 1080p/1440p/4K CPU scaler benchmark, `cargo audit`, the release executable build, portable ZIP and Inno Setup installer compilation with separate SHA-256 checksums, and a `--version` smoke test on Windows. The test suite covers native MP4 writing and library MP4 parsing, replay memory/pairing and adaptive budget logic, bounded encoded replay snapshots and drain timestamps, exact 1080p encode dimensions, odd-native padding, H.264 SPS/PPS recovery, audio conversion/buffers and elapsed-time chunking, replay target gating and migrations to schema v7, storage roots, capture crop/error/pool handling, logging, locking, hotkeys, PNG/JPEG, and config migration. See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/OVERHAUL_TEST_PLAN.md](docs/OVERHAUL_TEST_PLAN.md) for the manual Windows capture matrix.

`--self-test` performs a real screenshot, a short live F9 recording (it waits for recording startup, records for two seconds, sends the stop toggle and waits for a newly saved clip), an audio probe, an F8 replay clip save, and in-app player open/play/seek checks, printing diagnostics and exiting non-zero on failed checks. It also reports the selected H.264 encoder name and hardware/software acceleration and compares the saved F8 replay duration with elapsed wall-clock fill time. The self-test still requires a real Windows desktop session, capture devices and audio endpoints, does not probe H.265/HEVC, and is not a substitute for manual gameplay testing or real-world A/V synchronization validation.

## Source layout

- `src/main.rs`: CLI/startup, DPI awareness and end-to-end self-test
- `src/ui.rs`: native GDI dashboard, tray, hotkeys, preview modal and player UI (background snapshot/poll workers and async actions)
- `src/engine.rs`: target tracking, recording/replay orchestration, background replay prep/save/finalization, library sync
- `src/capture.rs`: WGC / DXGI Desktop Duplication / GDI frame acquisition, bounded GPU readback and screenshots
- `src/mp4_writer.rs`: native non-fragmented MP4 writer for already-encoded H.264/AAC replay samples (`ftyp`/`moov`/`mdat`, AVC/AAC configuration, sample tables, edit lists, atomic output)
- `src/encoder.rs`: Media Foundation H.264/HEVC + AAC MP4 sink writer and JPEG replay encode path
- `src/live_encode.rs`: continuous H.264/AAC replay ring encoders (hardware preferred, software fallback), sequence-header recovery and Media Foundation fallback mux
- `src/audio.rs`: dedicated WASAPI microphone + system-loopback worker, resamplers, mixer and reusable PCM buffers
- `src/replay.rs`, `src/replay_encoded.rs`, `src/replay_memory.rs`: rolling JPEG/PCM and encoded-sample replay buffers with bounded snapshots and adaptive shared budget accounting
- `src/startup.rs`, `src/storage.rs`: per-user Windows startup registration and Videos known-folder/storage layout helpers
- `src/jpeg.rs`, `src/png.rs`: WIC JPEG (with reusable scratch/output support) and lossless PNG codecs
- `src/player.rs`: Media Foundation (including `IMF2DBuffer::Lock2D` RGB32 decoding) + WinMM in-app clip player
- `src/library.rs`, `src/models.rs`: local index/folders/metadata/settings (schema v7) and shared models
- `src/game.rs`, `src/catalog.rs`: foreground detection and game/browser/application classification
- `src/log.rs`, `src/sync.rs`, `src/disk.rs`: background diagnostics writer, lock recovery and disk-space guard
- `src/winrt.rs`: capture capability probe
- `src/capture_mode.rs`: resolution/frame-rate/bitrate modes, exact/even output sizing and CPU scaler
- `benches/replay_memory.rs`, `benches/scaler.rs`: replay allocation/timing and CPU scaler benchmarks
- `setup/ClipVault.iss`: per-user Inno Setup Windows installer
- `docs/`: product direction, overhaul test plan, release trust, and memory notes

## License

MIT — see [LICENSE](LICENSE).
