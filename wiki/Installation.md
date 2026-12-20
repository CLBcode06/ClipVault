# Installation

## From a release (recommended)

1. Download `ClipVault-0.4.1-win64.zip` from the [v0.4.1 GitHub release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.4.1).
2. Verify the ZIP and the executable checksums before running:
   ```powershell
   Get-FileHash .\ClipVault-0.4.1-win64.zip -Algorithm SHA256
   Get-FileHash .\ClipVault.exe -Algorithm SHA256
   ```
   Compare them with the accompanying `.sha256` download and `SHA256SUMS.txt` inside the ZIP.
3. Extract the ZIP anywhere and run `ClipVault.exe`. No installer is required; the app is a
   portable executable.
4. On first run, ClipVault creates a library folder at
   `%LOCALAPPDATA%\ClipVault\Library\CaptureLibrary\` and shows its dashboard window. Closing the
   window hides it to the **system tray**; use the tray menu (**Open**, **Save clip**,
   **Start/stop record**, **Take screenshot**, **Exit**) or **F7** to bring it back.

To keep captures on another drive, change **Library folder** in **Settings > Storage** (or pass
`--root <folder>` on the command line).

### Authenticode and Windows security

The release workflow can sign `ClipVault.exe` only when a legitimate publisher certificate is
configured in the repository's Actions secrets. Otherwise the build is **unsigned**. Check the
executable's Properties > Digital Signatures tab before assuming it is signed. Even a signed
executable can be flagged by Microsoft Defender or SmartScreen; see
[Windows release trust](../docs/WINDOWS_RELEASE_TRUST.md) in the source tree for verification and
false-positive reporting steps.

### Start with Windows

The legacy **Start with Windows** setting is stored for compatibility but does **not** create a
Startup shortcut in this release. Create a shortcut manually if you want ClipVault to launch at
sign-in.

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
| `--self-test` | Run a real end-to-end check (screenshot, recording with audio, replay clip, player playback/seek) and print diagnostics; exit code 0 on success. |
| `--probe <clip.mp4>` | Open a clip with the in-app player decoder and print its duration, size, and audio status. |
| `--version` / `--help` | Print the version or usage text. |

## Uninstalling

Exit ClipVault from the tray menu, delete `ClipVault.exe`, and (optionally) delete
`%LOCALAPPDATA%\ClipVault`.
