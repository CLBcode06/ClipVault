# Windows release trust and Defender false positives

ClipVault is a native Windows application. A clean build and transparent release provenance reduce avoidable security concerns, but neither guarantees that Microsoft Defender or SmartScreen will never display a warning.

## Release controls

- Build release binaries on the repository's Windows GitHub Actions runner from a versioned source revision.
- Publish a SHA-256 checksum alongside each ZIP so users can verify that their download matches the build artifact.
- Keep dependencies audited and avoid packers, obfuscators, unsigned bundled executables, and opaque download/install scripts.
- Where a legitimate publisher Authenticode certificate is available, configure the repository Actions secrets:
  - `WINDOWS_CERTIFICATE_BASE64`: base64-encoded PFX certificate.
  - `WINDOWS_CERTIFICATE_PASSWORD`: PFX password.
- The release workflow signs `ClipVault.exe` with SHA-256 and an RFC 3161 timestamp before packaging. The checksum is calculated after signing.

## If Microsoft Defender flags a release

1. Verify the ZIP and executable checksum against the published SHA-256 file.
2. Confirm the executable was built by the repository's official Actions workflow.
3. Submit the exact flagged executable to Microsoft's Security Intelligence file-submission portal: https://www.microsoft.com/en-us/wdsi/filesubmission
4. Select the incorrect-detection / false-positive classification and include the detection name and the official release URL.
5. Do not ask users to disable Defender or add broad exclusions as a workaround.

## Important limitations

Authenticode signing identifies the publisher and helps establish file integrity; it does not certify that software is harmless and does not guarantee SmartScreen reputation. A signing certificate must be issued to the legitimate publisher and kept private. Microsoft controls Defender detections and SmartScreen reputation, so a false-positive correction may require Microsoft's review.
