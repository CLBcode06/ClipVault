# ClipVault Wiki

ClipVault is a lightweight native Windows gameplay recorder built in Rust. It detects the game,
browser page, or app in the foreground, keeps a rolling pre-roll replay buffer, records unlimited
F9 sessions and lossless screenshots with microphone and system audio, files everything into a
local library, and lives in the system tray.

It is a single native executable with no Electron, no browser runtime, and no external encoder or
upload service. H.264/HEVC + AAC are encoded through Windows Media Foundation, and encoded F8
replay clips are written directly into a non-fragmented MP4 by ClipVault's native MP4 writer.

## Pages

| Page | What it covers |
| --- | --- |
| [Installation](Installation) | Installer and portable ZIP, SHA-256 verification, upgrades/uninstall, command-line flags |
| [Features](Features) | Replay buffer, F8 clips, unlimited F9 recording, screenshots, audio, player, tray, library |
| [Shortcuts](Shortcuts) | Default hotkeys and how to rebind them |
| [Settings](Settings) | Every setting and what it does, schema v7 migration, startup and close behaviour |
| [Storage and Library](Storage-and-Library) | Videos/Screenshots folders, legacy Captures, custom roots and Restore, naming, auto-cleanup |
| [Performance](Performance) | Adaptive replay budget, measured RAM/CPU baseline, scaler benchmark, implementation notes |
| [Architecture](Architecture) | Source layout and how capture → replay → native MP4/fallback → library works |
| [Building and Testing](Building-and-Testing) | Build requirements, self-test notes, unit tests, benchmarks, packaging |
| [Troubleshooting](Troubleshooting) | Common questions, recovery, diagnostics, and known limitations |

## Quick start (v0.6.2)

1. Download `ClipVault-0.6.2-Setup-x64.exe` and `ClipVault-0.6.2-Setup-x64.exe.sha256` from the [v0.6.2 release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.6.2), verify the installer SHA-256, and run it to install per-user under `%LOCALAPPDATA%\Programs\ClipVault` (no administrator prompt). Alternatively download `ClipVault-0.6.2-win64.zip` and `ClipVault-0.6.2-win64.zip.sha256`, verify, extract, and run `ClipVault.exe`. The installer is a separate download and is not included in the portable ZIP. When ClipVault is already installed, the installer offers **Update ClipVault** or **Uninstall ClipVault**; see Installation.
2. ClipVault starts in the **system tray** (click the tray icon or press **F7** to open the dashboard). For new installations, closing the window exits by default; enable **Close to system tray** in Settings if you want the X button to hide the dashboard. Upgraded settings enable it automatically.
3. Play a game, or switch to a browser/app. ClipVault follows the foreground window and keeps the
   configured pre-roll window buffered. Brief alt-tabs out of a game keep the previous buffer
   for a 15-second grace period while capture pauses; use **Mark as game** on the Home target card
   for an uncatalogued game, or enable **Clip on any target** if you also want replay on desktop
   and other apps (Windows shell/system surfaces remain ineligible). Schema v7 clears
   **Clip on any target** once on upgrade; there is no first-run target-policy prompt.
4. Press **F8** to save the previous N seconds from the replay buffer, **F9** to start or stop an
   unlimited live recording, and **F10** for a screenshot. Encoded F8 saves use the native MP4
   writer and show progress in the dashboard.

## Requirements

- Windows 10 (version 1809 or newer) or Windows 11, x64.
- A GPU/DirectX 11 device with Windows Graphics Capture (falls back to Desktop Duplication, then
  GDI BitBlt).
- Windows Media Foundation (present on standard Windows 10/11 installs) for H.264/HEVC + AAC
  encoding. Auto/H.264 uses the continuous H.264 replay ring, preferring hardware and accepting a
  continuous software H.264 fallback with a higher-CPU warning; H.265 selection uses JPEG + PCM
  buffering and prefers HEVC when saving an F8 clip, falling back to H.264 if HEVC is unavailable.

## v0.6.1 installer changes

- When Setup detects an existing registered ClipVault installation, it offers **Update ClipVault** or **Uninstall ClipVault**. Update uses the existing installation; fresh installs retain the normal wizard.
- The uninstall option runs the registered uninstaller, waits for completion, and exits Setup cleanly instead of continuing into an unfinished installation. Cleanup only attempts to remove the application directory if it is empty.
- Clips, screenshots, settings, indexes and logs are stored outside the application directory and are not intentionally removed by uninstall. The per-user installer, Start Menu uninstall shortcut and Windows Installed Apps registration remain supported.

## Release status and validation

- v0.6.2 was manually tested and confirmed working, and its Windows CI passed on commit `4a56d3523cf2835909072bfc24018b90ff24ea6b` (run [#51151302104](https://github.com/CLBcode06/ClipVault/actions/runs/51151302104)): formatting, Clippy, tests, all-targets build, scaler benchmark, dependency audit, optimized executable, portable ZIP/checksum, installer/checksum and advisory coverage. The verified installer and portable ZIP (with checksums) are published as permanent assets on the [v0.6.2 GitHub Release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.6.2).

- v0.6.0 is a clipping-pipeline overhaul: encoded F8 saves use the native MP4 writer
  (`src/mp4_writer.rs`) first with Media Foundation mux fallback, while the JPEG + PCM path remains
  for H.265 or when continuous encoded replay is unavailable. See the [v0.6.0 release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.6.0)
  and CHANGELOG for the full list of changes.
- Automated checks cover formatting, Clippy with warnings denied, the unit test suite (including
  native MP4 writer tests, replay memory/timing, encoder dimensions, audio buffers, capture/scaler
  helpers and schema migrations), all-targets build, the 1080p/1440p/4K CPU scaler benchmark,
  `cargo audit`, optimized release build, portable ZIP/checksum packaging, Inno Setup
  installer/checksum packaging and `--version` smoke test. Check the GitHub Actions run for the
  release commit and tag for current results; CI does not establish that every gameplay scenario
  has been tested.
- `--self-test` now waits for F9 recording startup, records briefly, sends the stop toggle and
  verifies a newly saved clip (rather than accepting an older clip), reports the H.264 encoder name
  and hardware/software acceleration, and compares F8 replay duration with wall-clock fill time.
  It still depends on a real desktop session, capture devices and audio endpoints and does not
  probe H.265/HEVC.
- Open limitations: real-game replay capture A/V sync (**#37**) still needs validation across
  representative hardware and 60/144 FPS workloads; the alt-tab/unknown-game workflow (**#48**) has
  a 15-second grace period, **Mark as game** and the schema v7 game-only default, but no first-run
  prompt and unknown games remain gated until marked or **Clip on any target** is enabled.
  Automatic clip-card hover previews are restored in 0.6.2; they decode the original MP4 silently without creating preview files.
- Authenticode signing is optional: `ClipVault.exe` is signed only when publisher certificate
  secrets are configured, and the Setup `.exe` wrapper is not Authenticode-signed by the workflow
  even if signing secrets are configured for the embedded executable. Builds without those secrets
  are **unsigned** and can trigger SmartScreen or Defender warnings; verify both `.sha256` files
  before running.
- Not every GPU, driver, fullscreen, anti-cheat, resolution or long-duration gameplay scenario has
  been validated. See the limitations pages before relying on a capture workflow.
