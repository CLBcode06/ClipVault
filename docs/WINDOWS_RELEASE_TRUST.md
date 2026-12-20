# Windows release trust and Defender false positives

ClipVault is a native Windows application. A clean build and transparent release provenance reduce avoidable security concerns, but neither guarantees that Microsoft Defender or SmartScreen will never display a warning.

## Release controls

- Build release binaries on the repository's Windows GitHub Actions runner from a versioned source revision.
- Publish a SHA-256 checksum alongside the portable ZIP so users can verify that their download matches the build artifact; the release page also lists the installer digest.
- Keep dependencies audited and avoid packers, obfuscators, unsigned bundled executables, and opaque download/install scripts.
- Where a legitimate publisher Authenticode certificate is available, configure the repository Actions secrets:
  - `WINDOWS_CERTIFICATE_BASE64`: base64-encoded PFX certificate.
  - `WINDOWS_CERTIFICATE_PASSWORD`: PFX password.
- The release workflow signs `ClipVault.exe` with SHA-256 and an RFC 3161 timestamp before packaging when signing secrets are configured. The executable checksum is calculated after signing. The Inno Setup installer embeds that executable, but the Setup `.exe` itself is not Authenticode-signed by the current workflow.
- When no signing secrets are configured, the workflow prints `No signing certificate configured; producing an unsigned build.` and both the standalone executable and the installer are unsigned.

## If Microsoft Defender flags a release

1. Verify the ZIP and executable checksum against the published `ClipVault-<version>-win64.zip.sha256` file and the installer checksum listed on the release page.
2. Confirm the file was built by the repository's official Actions workflow and comes from the official release URL.
3. Check the file's Authenticode state (`Get-AuthenticodeSignature`); do not assume it is signed.
4. Submit the exact flagged executable or installer to Microsoft's Security Intelligence file-submission portal: https://www.microsoft.com/en-us/wdsi/filesubmission
5. Select the incorrect-detection / false-positive classification and include the detection name and the official release URL.
6. Do not ask users to disable Defender or add broad exclusions as a workaround.

## Important limitations

Authenticode signing identifies the publisher and helps establish file integrity; it does not certify that software is harmless and does not guarantee SmartScreen reputation. A signing certificate must be issued to the legitimate publisher and kept private. Microsoft controls Defender detections and SmartScreen reputation, so a false-positive correction may require Microsoft's review. No signing certificate is assumed to be configured for a release; the workflow only signs when both signing secrets are present.
