# Windows installer test plan

This checklist validates the ClipVault per-user Windows installer for v0.6.1.

## Test environment

- Windows 10 or Windows 11 x64.
- A standard (non-administrator) user account.
- A clean VM snapshot or disposable Windows test profile.
- A v0.6.0 installation package for upgrade testing.
- A v0.6.1 installer built by the Windows CI workflow.

## Fresh installation

1. Run the v0.6.1 installer as a standard user.
2. Confirm no administrator prompt is required.
3. Confirm the default destination is `%LOCALAPPDATA%\\Programs\\ClipVault`.
4. Confirm the Start Menu entries for **ClipVault** and **Uninstall ClipVault** are created.
5. Select the optional desktop shortcut and verify it launches ClipVault.
6. Confirm the application starts and reports version 0.6.1.

## In-place upgrade

1. Install v0.6.0 using its official per-user installer.
2. Create sample clips and screenshots and configure at least one non-default setting.
3. Exit ClipVault and run the v0.6.1 installer.
4. Confirm the previous installation directory is selected automatically.
5. Confirm the installed application is updated to version 0.6.1 without creating a second installation.
6. Confirm shortcuts still work and the saved clips, screenshots and settings remain available.

## Uninstall

1. Uninstall through Windows **Settings > Apps > Installed apps** (or **Apps & features**).
2. Repeat from the Start Menu **Uninstall ClipVault** shortcut in a separate test installation.
3. Confirm the application files and ClipVault shortcuts are removed.
4. Confirm the user's Videos\\ClipVault data folder remains, including clips, screenshots, settings, indexes and logs.
5. Confirm uninstall does not remove unrelated files or folders.

## Safety and failure cases

- Start ClipVault before running the installer and confirm setup handles the running application safely.
- Attempt to start a second installer while one is already running; confirm the setup mutex prevents concurrent installation.
- Cancel setup and confirm the existing installation remains usable.
- Confirm an uninstall does not run any data-directory cleanup command.
- Verify portable ZIP usage is unaffected by installer changes.

## Release gate

The installer must compile in Windows CI and pass the fresh-install, in-place-upgrade and uninstall checks on a real Windows test machine before v0.6.1 is published. CI compilation alone does not prove the interactive upgrade and uninstall paths.
