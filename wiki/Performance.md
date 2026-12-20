# Performance

The **0.4.0-beta.1** measurements below were taken on the installed Windows 11 x64 release build with a 1920×1080 desktop target, replay at 15 fps and recording at 60 fps. Working set and private memory are process counters, not GPU memory or total system memory. They remain useful as the closest measured process baseline for the 0.4.1 codebase; 0.4.1 changed F9 duration and frame-rate controls but did not include a new full process benchmark. The historical figures that follow were measured on earlier test sessions and remain indicative.

## 0.4.0-beta.1 measured benchmark

Environment: 13th Gen Intel Core i7-13620H (10 cores / 16 logical processors), Intel UHD Graphics + NVIDIA GeForce RTX 4050 Laptop GPU, Windows 11 x64. The executable verified as SHA-256 `b833ff9c961141cd19cb39a1dd76d44fc8ede3854cc1099d019800f72729f648`.

| Phase | Working set | Private memory | CPU / notes |
| --- | --- | --- | --- |
| Idle/startup with continuous replay active | ~164 MB | ~137–148 MB | ~1.0–1.5 CPU-seconds during startup |
| Replay buffer steady state, desktop 1920×1080 | ~174–183 MB | ~146–149 MB | ~8.6% of one logical core (~0.54% of the 16-thread machine); flat after warm-up |
| Live recording F9, desktop 1920×1080, ~20 s | ~161–170 MB | ~160–188 MB observed | ~55% of one logical core (~3.5% of machine CPU); ~25 threads |
| Installed `--self-test` end-to-end | peak ~283 MB | peak ~269 MB | 12.29 s wall, 2.55 CPU-seconds total; peak 37 threads / 728 handles |

The F9 benchmark used DXGI Desktop Duplication, produced a 22,817,880-byte MP4, and showed the continuous replay buffer warm-up settling around 160–184 MB working set. After F9 stopped, process memory dropped back to about 64 MB working set / 29 MB private in that run. The installed self-test produced a 6,121-byte PNG screenshot, a 5.03 s live recording with audio, and a 2.1 s replay clip, then verified playback/seek.

### What changed from the older measurements

- The older desktop idle figure of roughly 21 MB working set / 4 MB private was measured with no replay target. The new measurement had continuous hardware H.264 replay buffering active, so those numbers describe different states.
- Earlier JPEG/PCM replay-fill figures were around 85–104 MB working set. The current continuous encoded replay stack is higher (~174–183 MB) because it uses Media Foundation, DirectX, hardware encoder and audio modules; the 96 MiB replay budget still limits replay payload only, not total process RAM.
- Current F9 working-set peaks (~170 MB) are in the same range as or slightly below the older ~186–203 MB F9 measurements.
- CPU on the new machine was modest during replay (~0.54% of the machine) and higher during live recording (~3.5% of the machine). Tests use different machines and capture paths, so compare these as indicative rather than a strict regression benchmark.

## Historical benchmarks (pre-0.4.0)

Measured on older release builds (Windows 11 x64, 1920×1072 capture target, replay buffer 15 fps, 20 s clip length). Working set is the Task Manager "Memory" figure.

| Phase | Working set | CPU |
| --- | --- | --- |
| Idle with replay buffer filling (20 s) | ~80 MB (flat) | ~2% of one core |
| Screenshot F10 | — | ~240 ms, ~0.4–0.5 MB PNG at 4K |
| Replay clip F8 | peak ~180 MB while encoding | encoding runs in the background; ~1 s to tens of seconds depending on length/resolution/encoder (a 15 s 1080p buffer took ~31 s with the software encoder on the test machine) |
| Live recording F9 (8 s, H.264 + AAC) | peak ~197 MB | ~49% of one core; clip duration 8.00 s |

### Older replay-buffer and process measurements

The `docs/memory-benchmarks.md` phase measured the JPEG + PCM replay path on the older machine:

- 30 s @ 15 fps synthetic 1080p high-entropy frames: optimized 96 MiB budget held 114 frames / 7.6 s; the earlier 192 MiB budget held 230 frames / 15.3 s.
- 1440p: optimized 65 frames / 4.3 s; earlier 131 frames / 8.7 s.
- 4K: optimized 29 frames / 1.9 s; earlier 59 frames / 3.9 s.
- The hard budget is **96 MiB** (formerly 192 MiB) and includes audio PCM. It is a replay payload budget, not a total process RAM cap.
- Earlier 1080p process runs reported ~85 MB replay-fill working set, ~180 MB F8 peak working set, and ~185–203 MB F9 peak working set.
- Replay-memory allocation benchmark (0.4.0 source, release profile, 300 chunks): drain baseline 2 allocations / 14,400 bytes vs optimized 0 allocations; audio baseline 600 allocations / 5,760,000 bytes vs optimized 2 allocations / 19,200 bytes (99.67% fewer requested allocations); audio timing median ~115 µs baseline vs ~40 µs optimized. This isolates allocation churn, not end-to-end process RSS.

## Why the numbers look like this

- **Replay buffer memory**: on the JPEG fallback path, buffered frames are JPEG-encoded (WIC) on capture and decoded one frame at a time while encoding a clip; audio is kept as 16-bit PCM. On 0.3.0+ with a hardware H.264 encoder, the replay ring continuously stores encoded H.264/AAC access units instead. A hard **96 MiB payload budget** (shared by the live buffer and F8 save jobs, counting video payload and audio, enforced by atomic reservation) evicts the oldest data if the configured clip length would exceed it. Temporary capture/encode buffers, GPU resources and encoder working memory sit outside that budget.
- **Capture paths**: Desktop Duplication crops directly out of the mapped staging texture without a full-desktop CPU copy; WGC copies the frame texture directly into the staging texture.
- **Screenshots**: lossless PNG with zlib deflate and adaptive row filters (instead of stored uncompressed blocks), about an 80× size reduction at 4K in the older measurements.
- **Bounded encoder memory**: the Media Foundation sink writer runs with its normal throttling, so `WriteSample` waits for the encoder instead of queueing unbounded uncompressed frames.
- **Wall-clock timestamps**: live recording timestamps frames and audio from the wall clock, so clip duration matches real time even when encoding runs slower than the target FPS.
- **H.264 preference**: live recording prefers H.264 and falls back to HEVC only if H.264 setup fails. The continuous replay ring uses hardware H.264 and falls back to JPEG + PCM when hardware H.264 is unavailable.
- **Encoder alignment**: the encoder receives the largest top-left 16-px-aligned area of the captured frame (`enc_size`); resolution presets apply only with Fit.
- **DPI awareness and worker isolation**: per-monitor DPI awareness keeps window/screen/WGC sizes in physical pixels. Audio capture moves to a dedicated worker with bounded queues, JPEG replay compression moves to a bounded worker, and WGC polling is non-blocking after the first frame in 0.4.0.
- **Known limits**: the 96 MiB budget is not process RAM; high-resolution/high-entropy footage can hold a shorter window than Clip length. The 0.4.0 replay path still has open issues tracked in #37, #38, #39 and #49.

## Before vs after (historical same-machine comparison)

| | Before | After |
| --- | --- | --- |
| Replay buffer, 11 s idle | ~1.9 GB (raw BGRA frames) | < 80 MB (compressed JPEG frames, 20 s full) |
| Live record 5–8 s | up to ~4 GB (un-throttled HEVC path) | ~200 MB peak |
| 4K screenshot | ~23 MB (stored PNG) | ~0.5 MB (deflate PNG, lossless) |
| 8 s recording duration | 5.2 s (dropped frames) | 8.00 s (wall-clock timestamps) |
