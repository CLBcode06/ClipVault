# Changelog

All notable changes to ClipVault are documented here.

## [Unreleased] - Replay memory efficiency

### Changed
- Replay-buffer draining transfers ownership of the existing frame/audio `VecDeque` allocations into the save job instead of collecting their contents into new `Vec`s. This avoids retaining old queue backing allocations in the live replay worker while a clip is encoded, and avoids copying queue elements during F8.
- Replay audio encoding reuses one scratch PCM vector across chunks instead of allocating and cloning a fresh vector for every audio sample. Sample values, padding, timestamps and encoder settings are unchanged.
- Removed the unnecessary `Clone` implementation from `BufferedFrame` to prevent accidental deep copies of compressed frame payloads.

### Quality and behavior preserved
- Replay remains at 15 fps; JPEG encoding quality, captured dimensions, video bitrate, audio sample rate, PCM values, and Media Foundation encoder configuration are unchanged.
- The 192 MiB compressed-frame budget is unchanged. No shorter replay duration or lower-quality capture settings were introduced.

### Tests
- Added replay-drain unit tests for queue ownership transfer, retained data, frame/audio pairing, and duration/FPS metadata.
- Windows CI runs `cargo test --locked` on pushes and pull requests.
- Tests have been added but have not yet been executed in this editing environment.
