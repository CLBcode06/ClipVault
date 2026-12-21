# ClipVault Wiki

ClipVault is a lightweight native Windows gameplay recorder built in Rust. It detects the game,
browser page, or app in the foreground, keeps a rolling pre-roll replay buffer, records unlimited
F9 sessions and lossless screenshots with microphone and system audio, files everything into a
local library, and lives in the system tray.

It is a single native executable with no Electron, no browser runtime, and no external encoder or
upload service. H.264/HEVC + AAC are encoded through Windows Media Foundation.

## Pages

| Page | What it covers |
| --- | --- |
| [Installation](Installation) | Installer and portable ZIP, SHA-256 verification, upgrades/uninstall, command-line flags |
| [Features](Features) | Replay buffer, F8 clips, unlimited F9 recording, screenshots, audio, player, tray, library |
| [Shortcuts](Shortcuts) | Default hotkeys and how to rebind them |
| [Settings](Settings) | Every setting and what it does, schema v4 migration, startup and close behaviour |
| [Storage and Library](Storage-and-Library) | Videos/Screenshots folders, legacy Captures, custom roots and Restore, naming, auto-cleanup |
| [Performance](Performance) | Adaptive replay budget, measured RAM/CPU baseline, implementation notes |
| [Architecture](Architecture) | Source layout and how capture → encode → library works |
| [Building and Testing](Building-and-Testing) | Build requirements, self-test notes, unit tests, packaging |
| [Troubleshooting](Troubleshooting) | Common questions, recovery, diagnostics, and known limitations |

## Quick start (v0.5.1)

1. Download `ClipVault-0.5.1-Setup-x64.exe` and `ClipVault-0.5.1-Setup-x64.exe.sha256` from the [v0.5.1 release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.5.1), verify the installer SHA-256, and run it to install per-user under `%LOCALAPPDATA%\Programs\ClipVault` (no administrator prompt). Alternatively download `ClipVault-0.5.1-win64.zip` and `ClipVault-0.5.1-win64.zip.sha256`, verify, extract, and run `ClipVault.exe`.
2. ClipVault starts in the **system tray** (click the tray icon or press **F7** to open the dashboard). For new installations, closing the window exits by default; enable **Close to system tray** in Settings if you want the X button to hide the dashboard. Upgraded settings enable it automatically.
3. Play a game, or switch to a browser/app. ClipVault follows the foreground window and keeps the
   configured pre-roll window buffered. Brief alt-tabs out of a game keep the previous buffer
   for a 15-second grace period while capture pauses; use **Mark as game** on the Home target card
   for an uncatalogued game, or enable **Clip on any target** if you also want replay on desktop
   and other apps.
4. Press **F8** to save the previous N seconds from the replay buffer, **F9** to start or stop an
   unlimited live recording, and **F10** for a screenshot.

## Requirements

- Windows 10 (version 1809 or newer) or Windows 11, x64.
- A GPU/DirectX 11 device with Windows Graphics Capture (falls back to Desktop Duplication, then
  GDI BitBlt).
- Windows Media Foundation (present on standard Windows 10/11 installs) for H.264/HEVC + AAC
  encoding. Auto/H.264 uses the continuous hardware H.264 replay ring when available (otherwise
  the JPEG + PCM fallback); H.265 selection uses JPEG + PCM buffering and prefers HEVC when
  saving an F8 clip, falling back to H.264 if HEVC is unavailable.

## Release status and validation

- v0.5.1 validation covers 102 unit tests (including a real 1920x1080 Media Foundation replay
  encode dimension test and odd-native frame-padding regression test), formatting check, Clippy,
  all-targets build, `cargo audit`, release build, Inno Setup installer compilation, and the
  `--version` smoke test. Check the [v0.5.1 release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.5.1)
  and GitHub Actions runs for the current results; CI does not establish that every gameplay
  scenario has been tested.
- The `--self-test` live-recording script still does not press the second F9 stop itself and can
  time out; do not treat a self-test failure as proof that manual F9 recording is broken.
- Open limitations: replay capture A/V sync (**#37**) still needs alignment fixes/real-game 60/144
  FPS validation, and the alt-tab/unknown-game workflow (**#48**) has a 15-second grace period and
  **Mark as game** but no first-run prompt and still gates unknown games by default.
- Not every GPU, driver, fullscreen, anti-cheat, resolution or long-duration gameplay scenario has
  been validated. See the limitations pages before relying on a capture workflow.
