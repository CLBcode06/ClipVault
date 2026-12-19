# ClipVault Wiki

ClipVault is a lightweight native Windows capture companion built in Rust. It detects the game,
browser page, or app in the foreground, keeps a rolling pre-roll replay buffer, records clips and
screenshots with real microphone and system ("recipient") audio, files everything automatically
into a per-game/per-space library, and lives in the system tray.

It is a single native executable (~1 MB) with no Electron, no browser runtime, and no external
encoders (H.264/HEVC + AAC are encoded through Windows Media Foundation).

## Pages

| Page | What it covers |
| --- | --- |
| [Installation](Installation) | Running the release, portable use, command-line flags |
| [Features](Features) | Replay buffer, clips, recording, screenshots, audio, player, tray, library |
| [Shortcuts](Shortcuts) | Default hotkeys and how to rebind them |
| [Settings](Settings) | Every setting and what it does |
| [Storage and Library](Storage-and-Library) | Where captures are stored, naming, auto-cleanup |
| [Performance](Performance) | Measured RAM/CPU and the fixes behind it |
| [Architecture](Architecture) | Source layout and how capture → encode → library works |
| [Building and Testing](Building-and-Testing) | Build requirements, self-test, unit tests |
| [Troubleshooting](Troubleshooting) | Common questions and limitations |

## Quick start

1. Download `ClipVault-0.1.0-win64.zip` from the Releases page and unzip it.
2. Run `ClipVault.exe`. It starts in the **system tray** (look for the ClipVault icon next to the
   clock; click it or press **F7** to open the dashboard).
3. Play your game, or switch to a browser/app. ClipVault follows the foreground window and keeps
   the last N seconds buffered.
4. Press **F8** to save a clip of the previous N seconds, **F9** to start/stop a live recording,
   **F10** for a screenshot.

## Requirements

- Windows 10 (version 1809 or newer) or Windows 11, x64.
- A GPU/DirectX 11 device with Windows Graphics Capture (falls back to Desktop Duplication, then
  GDI BitBlt).
- Windows Media Foundation (present on all standard Windows 10/11 installs) for H.264/HEVC +
  AAC encoding. If the HEVC encoder is unavailable, H.264 is used.
