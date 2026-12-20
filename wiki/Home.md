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

## Quick start (v0.5.0)

1. Download `ClipVault-0.5.0-Setup-x64.exe` from the [v0.5.0 release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.5.0) and verify its SHA-256 against the release page. Run it to install per-user under `%LOCALAPPDATA%\Programs\ClipVault` (no administrator prompt). Alternatively download `ClipVault-0.5.0-win64.zip` and its `.sha256` file, verify, extract, and run `ClipVault.exe`.
2. ClipVault starts in the **system tray** (click the tray icon or press **F7** to open the dashboard). For new installations, closing the window exits by default; enable **Close to system tray** in Settings if you want the X button to hide the dashboard. Upgraded settings enable it automatically.
3. Play a game, or switch to a browser/app. ClipVault follows the foreground window and keeps the
   configured pre-roll window buffered; use **Clip on any target** if you also want replay on
   desktop and apps.
4. Press **F8** to save the previous N seconds from the replay buffer, **F9** to start or stop an
   unlimited live recording, and **F10** for a screenshot.

## Requirements

- Windows 10 (version 1809 or newer) or Windows 11, x64.
- A GPU/DirectX 11 device with Windows Graphics Capture (falls back to Desktop Duplication, then
  GDI BitBlt).
- Windows Media Foundation (present on standard Windows 10/11 installs) for H.264/HEVC + AAC
  encoding. The continuous replay ring uses a hardware H.264 encoder when available; otherwise
  ClipVault uses its JPEG + PCM fallback path.

## Release status and validation

- v0.5.0 automated validation: 96 unit tests passed on Windows CI, along with formatting, Clippy,
  all-targets build, `cargo audit`, release build, Inno Setup installer compilation, and the
  `--version` smoke test.
- The user installed and tested the generated installer manually.
- Not every GPU, driver, fullscreen, anti-cheat, resolution or long-duration gameplay scenario has
  been validated. See the limitations pages before relying on a capture workflow.
