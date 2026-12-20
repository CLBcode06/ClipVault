# Performance

The figures below are historical release-build measurements on one Windows 11 x64 machine (1920×1072 capture target, replay buffer 15 fps, 20 s clip length). They are indicative, not guarantees; a 0.4.0-beta.1 build should be measured afresh on the target hardware.

| Phase | Working set | CPU/notes |
| --- | --- | --- |
| Idle with replay buffer filling (20 s) | ~80–85 MB (flat) | ~2% of one core |
| Screenshot F10 | — | ~240 ms, a few hundred KB–0.5 MB PNG at 4K |
| Replay clip F8 | peak ~180 MB while encoding | On v0.3.0+ with hardware H.264, F8 remuxes already-encoded samples and is fast; on the JPEG fallback, a 15 s 1080p buffer took ~31 s to re-encode with the software encoder on the test machine |
| Live recording F9 (8 s, H.264 + AAC) | peak ~197 MB | ~50% of one core; clip duration 8.00 s |

## Why the numbers look like this

- **Replay buffer memory**: on the original JPEG path, buffered frames are JPEG-encoded (WIC) on capture at the configured replay frame rate (15 fps by default) and decoded one frame at a time while encoding a clip. Audio is kept as 16-bit PCM. On v0.3.0+ the continuous hardware H.264/AAC ring stores encoded access units instead. A hard **96 MiB payload budget** (shared by the live buffer and F8 save jobs, counting video payload and audio, enforced by atomic reservation) evicts the oldest data if clip length × payload size would exceed it. This is a replay payload budget, not a total process RAM cap: temporary JPEG/encode buffers, capture frames and the encoder sit outside it. Desktop Duplication crops straight out of the mapped staging texture (no full-desktop CPU copy), and WGC copies the frame texture directly into the staging texture. See `docs/memory-benchmarks.md` and `docs/memory-optimisation.md` in the source tree.
- **Screenshots**: lossless PNG with zlib deflate and adaptive row filters (instead of stored uncompressed blocks), an ~80× size reduction at 4K.
- **Bounded encoder memory**: the Media Foundation sink writer runs with its normal throttling, so `WriteSample` waits for the encoder instead of queueing unbounded uncompressed frames.
- **Wall-clock timestamps**: live recording timestamps frames and audio from the wall clock, so the clip duration matches real time even when encoding runs slower than the target FPS.
- **H.264 preference fix**: WGC live recordings previously requested HEVC (slow software encode), which together with the un-throttled writer could push memory to several GB. They now prefer H.264 and fall back only if H.264 setup fails.
- **Encoder alignment**: the encoder receives the largest top-left 16-px-aligned area of the captured frame (`enc_size`), which hardware/software MFTs accept (e.g. a 4107×2023 WGC window texture is encoded as 4096×2016). Resolution presets apply only with Fit; 1080p Fit output aligns to 1920×1072.
- **DPI awareness**: the process is per-monitor DPI aware from startup, so `GetWindowRect`, screen metrics, and WGC texture sizes are consistent physical pixels on scaled displays.
- **Off-thread work**: JPEG replay compression runs on a bounded worker; WASAPI capture, resampling and mixing run on a dedicated audio worker with bounded queues/backlogs; video thumbnails/posters decode on a background worker; the UI timer runs at 16 ms while slower background polling stays at 250 ms.

## Before vs after (historical measurements)

| | Before | After |
| --- | --- | --- |
| Replay buffer, 11 s idle | ~1.9 GB (raw BGRA frames) | < 80 MB (compressed JPEG frames, 20 s full) |
| Live record 5–8 s | up to ~4 GB (un-throttled HEVC path) | ~200 MB peak |
| 4K screenshot | ~23 MB (stored PNG) | ~0.5 MB (deflate PNG, lossless) |
| 8 s recording duration | 5.2 s (dropped frames) | 8.00 s (wall-clock timestamps) |
