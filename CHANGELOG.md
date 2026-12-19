# Unreleased

## Capture and storage reliability

- Corrected replay-buffer target switching so a changed window handle or a changed title starts a fresh capture segment. The previous logic required both fields to change, which could leave the replay buffer attached to a stale window.
- Preserve the actual DXGI output desktop origin and use it when cropping Desktop Duplication frames. This matters when the target monitor is positioned left of or above the primary display.
- Keep negative screen-space origins when using the GDI fallback instead of clamping them to zero.
- Make JSON/index writes use unique temporary files in the destination directory. On Windows, where rename does not replace an existing file, preserve the previous file as a backup and restore it if installing the new file fails.
- Make the end-to-end --self-test return an error (and therefore a non-zero process exit code) when required screenshot, live-recording, clip-player, or replay checks fail. Audio endpoint availability remains diagnostic because machines may legitimately have no microphone or loopback endpoint.

## Validation

- Source changes were reviewed against the existing Windows capture and library code.
- A Windows MSVC build, cargo test --offline, and interactive multi-monitor/audio self-test still need to be run on a Windows 10/11 machine. These checks have not been executed by this change authoring session.
