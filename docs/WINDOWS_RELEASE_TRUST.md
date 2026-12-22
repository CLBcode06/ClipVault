# Windows release trust, Google Safe Browsing and Defender false positives

ClipVault is a native Windows application. A clean build, signed publisher identity, transparent release provenance and published checksums reduce avoidable security concerns, but none can guarantee that Google Safe Browsing, Microsoft Defender or SmartScreen will never warn about a new or uncommon download.

## Release controls

- Build release binaries on the repository's Windows GitHub Actions runner from a versioned source revision.
- Publish the portable ZIP, installer EXE and separate SHA-256 sidecar checksums to the official GitHub Release. Before publication, CI uploads separate installer and portable artifacts that expire after 14 days; these are not permanent release downloads.
- Keep the application purpose, publisher identity, installation behaviour and data handling accurately described. Do not bundle unrelated software, change browser settings, add startup persistence without clear user choice, or use packers/obfuscators.
- Keep dependencies audited and retain the source code and release workflow for public inspection.
- Authenticode signing is **optional**, matching the v0.6.2 release workflow. A missing certificate must not block a tagged release.
- If a legitimate publisher certificate is available, these GitHub Actions repository secrets can be configured:
  - `WINDOWS_CERTIFICATE_BASE64`: base64-encoded PFX certificate.
  - `WINDOWS_CERTIFICATE_PASSWORD`: PFX password.
- When both secrets are present, the workflow signs `ClipVault.exe` with SHA-256 and an RFC 3161 timestamp before packaging. The Inno Setup installer itself is not signed by this workflow. When the secrets are absent, both the executable and installer are built unsigned, as they are for the v0.6.2 CI build. SHA-256 checksums are generated for the resulting artifacts.
- If configured, keep the PFX and password only in GitHub Actions secrets. Never commit the certificate, password, or temporary PFX to the repository or release artifacts.

A publisher certificate must identify the real publisher. Do not use a self-signed certificate, a borrowed certificate, or a certificate issued under a misleading identity. Signing helps users identify the publisher and builds a consistent signing history; it does not certify that software is harmless and does not instantly create download reputation.

## Google Chrome / Safe Browsing warnings

Google may warn about an uncommon executable or installer even when the file is legitimate. New files and publishers have limited download reputation; Google evaluates downloads independently. Authenticode signing and checksums improve provenance and integrity, but **do not guarantee that Chrome will stop warning**. Google says uncommon-download warnings can clear after Safe Browsing evaluates the download.

If Chrome reports a dangerous or uncommon download:

1. Do not tell users to disable Safe Browsing or bypass the warning.
2. Confirm the exact warning text. A site warning, an uncommon-download warning, and a dangerous-file warning can have different causes.
3. Verify that the download is from the official repository release and compare its SHA-256 against the published sidecar checksum.
4. Check the file signature with PowerShell:
   ```powershell
   Get-AuthenticodeSignature .\ClipVault-0.6.2-Setup-x64.exe | Format-List
   Get-FileHash .\ClipVault-0.6.2-Setup-x64.exe -Algorithm SHA256
   ```
5. If the detection appears incorrect, report the exact public download URL to Google's [Safe Browsing incorrect-warning report](https://safebrowsing.google.com/safebrowsing/report_error/). Include the filename, SHA-256, exact Chrome warning, and that it is the official ClipVault release. Google controls the review and classification.
6. If Google Search Console reports a site security issue for a website you control, follow Google's [Security Issues report guidance](https://support.google.com/webmasters/answer/9044101) and request a review after correcting the listed issue.

Google's documentation explains that an uncommon download may trigger a warning until Safe Browsing evaluates it, and that harmful-download findings must be reviewed through the appropriate site-owner process. See [Google's malware and unwanted software guidance](https://developers.google.com/search/docs/monitor-debug/security/malware).

## Microsoft Defender / SmartScreen false positives

1. Verify the published ZIP or installer checksum and confirm the artifact came from the official GitHub Actions workflow.
2. Check the file's Authenticode signature with `Get-AuthenticodeSignature`; do not assume it is signed.
3. Submit the exact flagged executable or installer to Microsoft's [Security Intelligence file-submission portal](https://www.microsoft.com/en-us/wdsi/filesubmission).
4. Select the incorrect-detection / false-positive classification and include the detection name and official release URL.
5. Do not ask users to disable Defender or add broad exclusions as a workaround.

## Important limitations

Authenticode signing identifies the publisher and helps establish file integrity. It does not guarantee SmartScreen reputation or Google Safe Browsing approval. New and uncommon software may continue to receive warnings while reputation is established. Google and Microsoft control their own detections and review timelines; ClipVault cannot clear a warning directly.
