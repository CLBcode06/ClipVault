# Windows test plan for the offline gameplay recorder

Run these checks on the feature branch before considering a merge.

## Build and automated checks

From a Windows machine with the stable Rust toolchain installed:

```powershell
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
cargo build --release
```

The project uses Windows APIs, so the authoritative compile and runtime checks must run on Windows. Do not treat a non-Windows compile as proof that capture works.

## Manual capture matrix

For each available GPU vendor (NVIDIA, AMD, Intel), record the GPU model, driver version, Windows build, selected capture mode, encoder, resolution, frame rate, and observed CPU/GPU/RAM usage.

- [ ] Launch app with network disconnected; all core functions remain available.
- [ ] Start app, hide dashboard, and verify tray operation.
- [ ] Capture a windowed game.
- [ ] Capture a borderless fullscreen game.
- [ ] Capture an exclusive-fullscreen game where supported.
- [ ] Capture the desktop and a regular application window.
- [ ] Switch foreground windows and verify replay footage does not cross-contaminate targets.
- [ ] Save replay clips at short and long configured durations.
- [ ] Start and stop a manual recording.
- [ ] Capture system audio and microphone; verify sync and device selection.
- [ ] Disable each audio source independently.
- [ ] Take and preview a lossless screenshot.
- [ ] Change resolution, frame rate, bitrate, and encoder preference.
- [ ] Exercise encoder-unavailable and capture-fallback paths.
- [ ] Fill the replay buffer and verify memory remains bounded.
- [ ] Fill the configured library quota and verify safe cleanup.
- [ ] Verify active recordings and favourites are never removed by cleanup.
- [ ] Restart the app and verify the local library is indexed correctly.
- [ ] Verify no account, upload, telemetry, analytics, or social UI is present.

## Trim workflow acceptance

When the minimal trim workflow is implemented:

- [ ] Open a local clip in the preview.
- [ ] Hover a clip card and confirm a muted video preview appears after the debounce.
- [ ] Confirm preview cadence follows the 10/15/30 FPS setting.
- [ ] Move rapidly between cards and leave/re-enter; confirm stale previews do not appear and only the current card previews.
- [ ] Open the preview modal or Settings while hovering; confirm the hover player stops and memory is released.
- [ ] Confirm hover previews do not create files in CaptureLibrary or Temp and do not affect storage accounting/cleanup.
- [ ] Test hover previews while replay capture and F9 recording are active; check for UI stalls, audio interference, and elevated CPU/RAM use.
- [ ] Set an in-point and out-point and reject invalid/empty ranges.
- [ ] Save the trimmed result as a new file.
- [ ] Confirm the original file remains unchanged.
- [ ] Verify audio/video synchronisation after trimming.
- [ ] Test cuts both on and between keyframes.
- [ ] Confirm stream-copy versus re-encode behaviour is communicated accurately.

## Release gate

Do not merge solely because the code compiles. The branch should be tested on at least one real Windows machine with a hardware encoder, and any unavailable vendor paths should be clearly documented rather than claimed as tested.
