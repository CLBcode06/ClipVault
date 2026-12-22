# Installation

## From a release (recommended)

The v0.6.2 Windows CI build is available from [GitHub Actions run #51151302104](https://github.com/CLBcode06/ClipVault/actions/runs/51151302104) under **Artifacts** (`ClipVault-installer-win64` and `ClipVault-portable-win64`). These temporary artifacts expire after 14 days. Once a v0.6.2 GitHub Release is published, use the permanent release assets instead. The v0.6.2 installer retains the maintenance choices for existing installations.

### Windows installer

1. Download `ClipVault-0.6.1-Setup-x64.exe` and `ClipVault-0.6.1-Setup-x64.exe.sha256` from the GitHub Actions artifact ZIP (until the GitHub Release is published). Extract the ZIP first; it contains the `.exe` and `.sha256` sidecar.
2. Verify the installer SHA-256 against the published `.exe.sha256` file:
   ```powershell
   Get-FileHash .\ClipVault-0.6.1-Setup-x64.exe -Algorithm SHA256
   Get-Content .\ClipVault-0.6.1-Setup-x64.exe.sha256
   ```
3. Run the installer. It is Windows x64, per-user, and does **not** require administrator
   privileges. It installs to `%LOCALAPPDATA%\Programs\ClipVault`, creates a Start Menu shortcut,
   offers an unchecked optional desktop shortcut, and can launch ClipVault when setup finishes.
   The stable AppId allows later installers to upgrade the same installation. When Setup detects an existing registered ClipVault installation, it first presents **Update ClipVault** and **Uninstall ClipVault**. Choose Update to continue through the normal upgrade wizard; choose Uninstall to run the registered uninstaller. After successful removal, Setup exits rather than continuing into a fresh installation. Fresh installations, where no existing registration is detected, use the standard wizard.

Uninstall removes the installed application files and shortcuts. It intentionally leaves user
settings and recordings outside the installation directory untouched. The installer maintenance
uninstall option uses the same registered uninstaller and exits Setup after uninstall completes.
The application directory is removed only when it is empty; unrelated or remaining files are not
forcibly deleted. If **Start with Windows**
was enabled, review the current user's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
entry (`ClipVault`) before or after uninstalling, because the uninstaller itself does not remove
that per-user registration.

### Portable ZIP

1. Download `ClipVault-0.6.1-win64.zip` and `ClipVault-0.6.1-win64.zip.sha256`.
2. Verify the ZIP and executable checksums before running:
   ```powershell
   Get-FileHash .\ClipVault-0.6.1-win64.zip -Algorithm SHA256
   Get-FileHash .\ClipVault.exe -Algorithm SHA256
   ```
   Compare the ZIP hash with the `.sha256` file, and the executable hash with `SHA256SUMS.txt`
   inside the extracted ZIP.
3. Extract the ZIP anywhere and run `ClipVault.exe`. No installer is required.

### First run and default storage

Fresh installations default the library root to `ClipVault` beneath the user's Windows Videos
Known Folder (resolved through the Windows known-folder API, so redirected/OneDrive folders are
respected where Windows reports them). A typical layout is:

```text
%USERPROFILE%\Videos\ClipVault\
  CaptureLibrary\
    Videos\Games\<game>\
    Videos\Other\<target>\
    Screenshots\Games\<game>\
    Screenshots\Other\<target>\
    Captures\                 (legacy v0.4.x and older captures, still indexed)
  Temp\
  logs\clipvault.log
```

Existing installations keep their saved library root (`%LOCALAPPDATA%\ClipVault\root.json`) and
existing `Captures\` content; upgrade does not move or delete recordings. To use another drive,
change **Library folder** in **Settings > Storage** (or pass `--root <folder>`). **Restore** in
Settings returns the root to the default Videos location. Changing the root is refused during an
active recording.

### Authenticode and Windows security

Authenticode signing is **optional**: the release workflow signs `ClipVault.exe` only when a
legitimate publisher certificate is configured in the repository's Actions secrets
(`WINDOWS_CERTIFICATE_BASE64` and `WINDOWS_CERTIFICATE_PASSWORD`). A missing certificate does not
block a release, and builds without those secrets are **unsigned**, matching v0.6.0. Even when the
embedded `ClipVault.exe` is signed, the Inno Setup installer `.exe` itself is not signed by the
current workflow. Check Properties > Digital Signatures, or run:

```powershell
Get-AuthenticodeSignature .\ClipVault-0.6.1-Setup-x64.exe
Get-AuthenticodeSignature .\ClipVault.exe
```

Unsigned builds can trigger SmartScreen or Microsoft Defender warnings. Verify both published `.sha256` sidecars (and `SHA256SUMS.txt` inside the portable ZIP), and
see [Windows release trust](https://github.com/CLBcode06/ClipVault/blob/main/docs/WINDOWS_RELEASE_TRUST.md)
in the source repository for false-positive submission guidance. Do not disable Defender as a
workaround.

### Start with Windows

**Settings > Storage > Start ClipVault with Windows** is now implemented. Enabling it registers
the current executable in the current user's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
key under the value name `ClipVault`; disabling removes it. It does not require administrator
access, and the registration is synchronised when settings are saved and during application
startup. The setting is off by default.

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
| `--self-test` | Runs an end-to-end check (screenshot, short F9 recording started/stopped with a new-clip check, encoder diagnostics, audio probes, F8 replay clip with wall-clock duration check, and in-app player playback/seek); it needs a real desktop/audio environment. See [Building and Testing](Building-and-Testing). |
| `--probe <clip.mp4>` | Open a clip with the in-app player decoder and print its duration, size, and audio status. |
| `--version` / `--help` | Print the version or usage text. |

## Uninstalling

- **Installer build:** use Windows Settings > Apps (or the installed uninstaller). Application
  files and shortcuts are removed; settings and recordings remain in your library root.
- **Portable build:** exit ClipVault from the tray menu, delete `ClipVault.exe`, and optionally
  delete the library root and `%LOCALAPPDATA%\ClipVault`.
