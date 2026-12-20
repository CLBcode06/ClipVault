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
| [Installation](Installation) | Running the release, SHA-256 verification, portable use, command-line flags |
| [Features](Features) | Replay buffer, F8 clips, unlimited F9 recording, screenshots, audio, player, tray, library |
| [Shortcuts](Shortcuts) | Default hotkeys and how to rebind them |
| [Settings](Settings) | Every setting and what it does, including hover-preview FPS |
| [Storage and Library](Storage-and-Library) | Where captures are stored, naming, auto-cleanup |
| [Performance](Performance) | Measured RAM/CPU and the implementation notes behind it |
| [Architecture](Architecture) | Source layout and how capture → encode → library works |
| [Building and Testing](Building-and-Testing) | Build requirements, self-test, unit tests, packaging |
| [Troubleshooting](Troubleshooting) | Common questions, recovery, and known limitations |

## Quick start

1. Download `ClipVault-0.4.1-win64.zip` from the [v0.4.1 release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.4.1) and verify its SHA-256 checksum.
2. Extract the ZIP and run `ClipVault.exe`. It starts in the **system tray** (click the tray icon
   or press **F7** to open the dashboard).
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
