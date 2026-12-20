# Installation

## From the beta release (recommended)

1. Download `ClipVault-0.4.0-beta.1-win64.zip` from the [v0.4.0-beta.1 GitHub pre-release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.4.0-beta.1).
2. Verify the SHA-256 hash published with the release (also in `SHA256SUMS.txt` inside the zip):
   ```powershell
   Get-FileHash .\ClipVault-0.4.0-beta.1-win64.zip -Algorithm SHA256
   Get-FileHash .\ClipVault.exe -Algorithm SHA256
   ```
3. Extract the zip anywhere and run `ClipVault.exe`. No installer is required; the app is a portable executable.
4. On first run, ClipVault creates a library folder at `%LOCALAPPDATA%\ClipVault\Library\CaptureLibrary\` and shows its dashboard window. Closing the window hides it to the **system tray**; use the tray icon menu (**Open**, **Save clip**, **Start/stop record**, **Take screenshot**, **Exit**) or **F7** to bring it back.

To keep captures on another drive, change **Library folder** in **Settings > Storage** (or pass `--root <folder>` on the command line).

### Start with Windows

The stored legacy `start_with_windows` setting is **not implemented** in this beta. No Startup shortcut is created; use a shortcut in `shell:startup` manually if you need it.

## From source

See [Building and Testing](Building-and-Testing). In short:

```powershell
cargo build --release --locked
.\target\release\clipvault.exe
```

## Command line

```
ClipVault.exe [--root <folder>] [--self-test] [--probe <clip.mp4>] [--version] [--help]
```

| Flag | Meaning |
| --- | --- |
| `--root <folder>` | Use a specific library folder for this run and remember it as the default. |
| `--self-test` | Run a real end-to-end check (screenshot, clip with audio, replay clip, player playback/seek) and print diagnostics; exit code 0 on success. |
| `--probe <clip.mp4>` | Open a clip with the in-app player decoder and print its duration, size, and audio status. |
| `--version` / `--help` | Print the version or usage text. |

## Uninstalling

Exit ClipVault from the tray menu, delete `ClipVault.exe`, and (optionally) delete `%LOCALAPPDATA%\ClipVault`. Since Start with Windows is not implemented, there is no ClipVault startup shortcut to remove.
