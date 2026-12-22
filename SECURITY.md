# Security policy

## Supported versions

ClipVault is a local Windows application. Security and release-integrity fixes are made on the
current release line; **0.6.0** is the current release.

## Reporting a vulnerability

Please report suspected security issues privately through the repository's **Security** tab
(GitHub Security Advisories / "Report a vulnerability") rather than opening a public issue with
exploit details. Include:

- the ClipVault version (`ClipVault.exe --version`) and how it was installed;
- the Windows version and relevant capture/audio device or GPU details;
- steps to reproduce, impact, and any proof-of-concept or crash log you can share safely.

If GitHub private reporting is unavailable to you, open a minimal public issue asking for a
private channel without including vulnerability details.

## Release integrity

- Releases are built from versioned source on the repository's Windows GitHub Actions runners.
- Published releases include SHA-256 sidecar files for both the portable ZIP and the installer:
  `ClipVault-<version>-win64.zip.sha256` and `ClipVault-<version>-Setup-x64.exe.sha256`.
  The portable ZIP also contains `SHA256SUMS.txt` for `ClipVault.exe`.
- Authenticode signing is optional and only applied when both `WINDOWS_CERTIFICATE_BASE64` and
  `WINDOWS_CERTIFICATE_PASSWORD` are configured. No signing secrets are configured by default, so
  the v0.6.0 release artifacts are expected to be unsigned; the Inno Setup installer `.exe` itself
  is not signed by the current release workflow even when the embedded executable is signed.
  Check `Get-AuthenticodeSignature` and verify checksums before running a download.
- Never disable Microsoft Defender or add broad exclusions as a workaround for a warning. See
  [docs/WINDOWS_RELEASE_TRUST.md](docs/WINDOWS_RELEASE_TRUST.md) for verification and false-positive
  reporting guidance.

## Dependency and release auditing

Release preparation includes `cargo audit` against the RustSec advisory database and review of
unsafe/FFI and release-workflow changes. A clean audit result is a point-in-time check, not a
guarantee that the software is vulnerability-free. See the release notes and CHANGELOG for the
0.6.0 validation summary and known limitations, including that real-world gameplay and A/V
synchronization validation remain separate from automated CI checks.
