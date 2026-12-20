# ClipVault Wiki

ClipVault is a free, offline-first native Windows **gameplay recorder** built in Rust. It detects the game, browser page, or app in the foreground, keeps a rolling pre-roll replay buffer, records clips and screenshots with microphone and system ("recipient") audio mixed into one AAC track, files captures into a per-game/per-space library, and lives in the system tray.

It is a single native executable with no Electron, browser runtime, account, cloud upload, telemetry, or external encoder tool (H.264/HEVC + AAC use Windows Media Foundation).

## Pages

| Page | What it covers |
| --- | --- |
| [Installation](Installation) | Running the beta release, portable use, command-line flags |
| [Features](Features) | Replay buffer, clips, recording, screenshots, audio, player, tray, library |
| [Shortcuts](Shortcuts) | Default hotkeys and how to rebind them |
| [Settings](Settings) | Every setting and what it does |
| [Storage and Library](Storage-and-Library) | Where captures are stored, naming, auto-cleanup |
| [Performance](Performance) | Measured RAM/CPU and the fixes behind it |
| [Architecture](Architecture) | Source layout and how capture → encode → library works |
| [Building and Testing](Building-and-Testing) | Build requirements, self-test, unit tests |
| [Troubleshooting](Troubleshooting) | Common questions and limitations |

## Quick start

1. Download `ClipVault-0.4.0-beta.1-win64.zip` from the [v0.4.0-beta.1 pre-release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.4.0-beta.1) and verify it with the published SHA-256 checksum.
2. Run `ClipVault.exe`. It starts in the **system tray** (look for the ClipVault icon next to the clock; click it or press **F7** to open the dashboard).
3. Play your game, or switch to a browser/app. ClipVault follows the foreground window; F8 replay buffering runs for recognized game targets by default (enable **Clip on any target** to buffer anything). F9 live recording works on the desktop and in apps too.
4. Press **F8** to save a clip of the previous N seconds, **F9** to start/stop a bounded live recording, **F10** for a screenshot.

## Requirements

- Windows 10 (version 1809 or newer) or Windows 11, x64.
- A GPU/DirectX 11 device with Windows Graphics Capture (falls back to Desktop Duplication, then GDI BitBlt).
- Windows Media Foundation (present on standard Windows 10/11 installs) for H.264/HEVC + AAC encoding. If a hardware H.264 encoder is unavailable for the continuous replay ring, F8 uses the JPEG + PCM fallback path instead.
- Beta limitations: no trimming workflow, separate microphone/system audio tracks, per-game profiles, or working Start-with-Windows shortcut are implemented. See the root README and CHANGELOG for the full limitation list.
