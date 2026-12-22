# Performance

The process measurements below were taken on the **0.4.0-beta.1** Windows 11 x64 release build
with a 1920×1080 desktop target, replay at 15 fps and recording at 60 fps. Working set and private
memory are process counters, not GPU memory or total system memory. No new full-process benchmark
has been recorded for 0.6.0; the 0.4.0-beta.1 figures remain the closest measured process baseline
and are indicative. Historical figures from earlier sessions are labelled as such.

## Adaptive replay memory (0.5.0+)

0.5.0 introduced, and 0.5.1/0.6.0 retain, an adaptive replay payload budget replacing the fixed
**96 MiB** budget used by 0.4.x. It is computed once at application startup from Windows
`GlobalMemoryStatusEx`:

```text
budget = clamp(min(physical_RAM / 8, available_RAM / 2), 64 MiB, 1 GiB)
fallback = 256 MiB if GlobalMemoryStatusEx fails
```

- The live replay buffer and any in-flight F8 save share the same `ReplayMemory` budget.
- Reservations are atomic: accounted payload never exceeds the selected budget.
- This is still a **replay payload budget**, not a process-wide RAM cap. It counts encoded
  H.264/AAC access units on the continuous replay ring, or JPEG frame bytes plus PCM audio on the
  fallback path, plus drained data held by an in-flight save until it is dropped.
- The budget is chosen at startup from currently available memory; it does not resize during the
  session.
- Other memory (capture buffers, temporary JPEG/encoder buffers, reusable RGB scratch and the
  recycled JPEG vector's spare capacity, decoded frames, Media Foundation encoder buffers, GPU
  resources and the dashboard) sits outside the account. In 0.6.0, debug builds assert on
  replay-memory over-release, Settings uses the active encoded bitrate + 192 kbps AAC estimate
  when the encoded ring is running, and audio/JPEG hot paths retain/recycle capacity. No new
  end-to-end process memory benchmark is claimed for 0.6.0.

No end-to-end 0.5.1, 0.5.2 or 0.6.0 process memory benchmark is claimed here. The 0.4.x benchmark figures below
were measured with the old fixed payload budget and should not be read as measurements of the
adaptive-budget build.

## CPU scaler microbenchmark (0.6.0)

Run `cargo bench --bench scaler` on Windows to measure the CPU bilinear scaler using a synthetic
1920×1080 BGRA source rendered to 1080p, 1440p and 4K. The benchmark reports per-run milliseconds
per frame and output megapixels per second (`benches/scaler.rs`, registered in `Cargo.toml`);
Windows CI runs it after the unit tests and prints the measurements in the workflow log. It has
no pass/fail threshold and measures only the scaler function, not capture, encoding, GPU transfer,
full-process memory or end-to-end gameplay. The implementation uses f32 interpolation and
precomputed horizontal/vertical coordinate maps. GPU scaling remains unimplemented and requires a
separate Direct3D video-processor/shader investigation and image-quality validation before it can
be considered.

## 0.4.0-beta.1 measured benchmark (historical baseline)

Environment: 13th Gen Intel Core i7-13620H (10 cores / 16 logical processors), Intel UHD Graphics
+ NVIDIA GeForce RTX 4050 Laptop GPU, Windows 11 x64. The executable verified as SHA-256
`b833ff9c961141cd19cb39a1dd76d44fc8ede3854cc1099d019800f72729f648`.

| Phase | Working set | Private memory | CPU / notes |
| --- | --- | --- | --- |
| Idle/startup with continuous replay active | ~164 MB | ~137–148 MB | ~1.0–1.5 CPU-seconds during startup |
| Replay buffer steady state, desktop 1920×1080 | ~174–183 MB | ~146–149 MB | ~8.6% of one logical core (~0.54% of the 16-thread machine); flat after warm-up |
| Live recording F9, desktop 1920×1080, ~20 s | ~161–170 MB | ~160–188 MB observed | ~55% of one logical core (~3.5% of machine CPU); ~25 threads |
| Installed `--self-test` end-to-end | peak ~283 MB | peak ~269 MB | 12.29 s wall, 2.55 CPU-seconds total; peak 37 threads / 728 handles |

The F9 benchmark used DXGI Desktop Duplication, produced a 22,817,880-byte MP4, and showed the
continuous replay buffer warm-up settling around 160–184 MB working set. After F9 stopped, process
memory dropped back to about 64 MB working set / 29 MB private in that run. The installed
self-test produced a 6,121-byte PNG screenshot, a 5.03 s live recording with audio, and a 2.1 s
replay clip, then verified playback/seek.

### What changed from the older measurements

- The older desktop idle figure of roughly 21 MB working set / 4 MB private was measured with no
  replay target. The 0.4.0-beta.1 measurement had continuous hardware H.264 replay buffering
  active, so those numbers describe different states.
- Earlier JPEG/PCM replay-fill figures were around 85–104 MB working set. The 0.4.0 continuous
  encoded replay stack was higher (~174–183 MB) because it uses Media Foundation, DirectX,
  hardware encoder and audio modules. During 0.4.x the fixed 96 MiB budget limited replay payload
  only, not total process RAM.
- 0.4.x F9 working-set peaks (~170 MB) are in the same range as or slightly below the older
  ~186–203 MB F9 measurements.
- CPU on the new machine was modest during replay (~0.54% of the machine) and higher during live
  recording (~3.5% of the machine). Tests use different machines and capture paths, so compare
  these as indicative rather than a strict regression benchmark.

## Historical benchmarks (pre-0.4.0)

Measured on older release builds (Windows 11 x64, 1920×1072 capture target, replay buffer 15 fps,
20 s clip length). Working set is the Task Manager "Memory" figure.

| Phase | Working set | CPU |
| --- | --- | --- |
| Idle with replay buffer filling (20 s) | ~80 MB (flat) | ~2% of one core |
| Screenshot F10 | — | ~240 ms, ~0.4–0.5 MB PNG at 4K |
| Replay clip F8 | peak ~180 MB while encoding | encoding runs in the background; ~1 s to tens of seconds depending on length/resolution/encoder (a 15 s 1080p buffer took ~31 s with the software encoder on the test machine) |
| Live recording F9 (8 s, H.264 + AAC) | peak ~197 MB | ~49% of one core; clip duration 8.00 s |

### Older replay-buffer and process measurements

The `docs/memory-benchmarks.md` phase measured the JPEG + PCM replay path on the older machine:

- 30 s @ 15 fps synthetic 1080p high-entropy frames: optimized 96 MiB budget held 114 frames /
  7.6 s; the earlier 192 MiB budget held 230 frames / 15.3 s.
- 1440p: optimized 65 frames / 4.3 s; earlier 131 frames / 8.7 s.
- 4K: optimized 29 frames / 1.9 s; earlier 59 frames / 3.9 s.
- In that historical 0.1.x–0.4.x benchmark phase the hard budget was **96 MiB** (formerly
  192 MiB) and included audio PCM. That was a replay payload budget, not a total process RAM cap;
  it is not used by 0.5.0 or later.
- Earlier 1080p process runs reported ~85 MB replay-fill working set, ~180 MB F8 peak working set,
  and ~185–203 MB F9 peak working set.
- Replay-memory allocation benchmark (0.4.0 source, release profile, 300 chunks): drain baseline
  2 allocations / 14,400 bytes vs optimized 0 allocations; audio baseline 600 allocations /
  5,760,000 bytes vs optimized 2 allocations / 19,200 bytes (99.67% fewer requested allocations);
  audio timing median ~115 µs baseline vs ~40 µs optimized. This isolates allocation churn, not
  end-to-end process RSS.

## Why the numbers look like this

- **Replay buffer memory (0.5.0+)**: on the JPEG fallback path, buffered frames are JPEG-encoded
  (WIC) on capture and decoded one frame at a time while encoding a clip; audio is kept as 16-bit
  PCM. With Auto/H.264, the replay ring continuously stores encoded H.264/AAC access units
  (hardware preferred, continuous software H.264 fallback accepted with a higher-CPU warning);
  F8 writes those samples through the native MP4 writer (`src/mp4_writer.rs`) with Media
  Foundation mux fallback instead of re-encoding. The adaptive payload budget (shared by the live
  buffer and F8 save jobs, counting video payload and audio, enforced by atomic reservation)
  evicts the oldest data if the configured clip length would exceed it. Temporary capture/encode
  buffers, reusable JPEG scratch, one recycled compressed JPEG output, GPU resources and encoder
  working memory sit outside that budget. Selecting H.265 for F8 uses the JPEG + PCM ring and
  prefers HEVC when encoding the saved clip (falling back to H.264).
- **Capture paths**: Desktop Duplication crops directly out of the mapped staging texture without
  a full-desktop CPU copy; WGC copies the frame texture directly into the staging texture.
- **Screenshots**: lossless PNG with zlib deflate and adaptive row filters (instead of stored
  uncompressed blocks), about an 80× size reduction at 4K in the older measurements.
- **Bounded encoder memory**: live-recording sink writer runs with its normal throttling, so
  `WriteSample` waits for the encoder instead of queueing unbounded uncompressed frames. Replay
  encode and replay mux paths disable sink-writer throttling to reduce save latency; replay payload
  memory remains governed by the adaptive budget.
- **Wall-clock timestamps**: live recording timestamps frames and audio from the wall clock, so
  clip duration matches real time even when encoding runs slower than the target FPS. The encoded
  replay ring uses capture-clock timestamps (timestamps are taken after capture returns), paces
  from the start of the capture/encode cycle, and resets both encoders on target changes.
- **Codec preference**: H.264 is preferred unless H.265 is selected in Settings. Live
  recording tries the preferred codec and falls back to the other if setup fails. The continuous
  replay ring probes hardware H.264 first and accepts a continuous software H.264 fallback at
  startup/target changes (higher-CPU warning); resize/recovery replacements require hardware and
  stop replay otherwise. F8 with H.265 selected uses JPEG + PCM buffering and prefers HEVC at save
  time with H.264 fallback; there is no continuous HEVC ring.
- **Encoder alignment and resolution**: `enc_size` keeps the full captured frame and pads odd
  dimensions up to even (no 16-pixel cropping); 1080p encodes at exactly 1920x1080. Resolution
  presets always fit/letterbox into the exact selected dimensions while preserving aspect ratio;
  the legacy scaling setting is retained only for settings compatibility.
- **DPI awareness and worker isolation**: per-monitor DPI awareness keeps window/screen/WGC sizes
  in physical pixels. Audio capture moves to a dedicated worker with bounded queues, JPEG replay
  compression moves to a bounded worker, and WGC polling is non-blocking after the first frame.
- **Built-in player (0.5.1+/0.6.0 playback-side)**: decoding and conversion run on the background
  `clipvault-player-decode` worker; decoded frames are presented directly with coalesced
  notifications instead of repainting the dashboard, RGB32 uses `IMF2DBuffer::Lock2D` with signed
  pitch when available plus a contiguous fallback, and the dedicated `clipvault-audio-play` thread
  bounds queued PCM to roughly four blocks / under 85 ms. Silent poster/thumbnail previews open
  video-only; in v0.6.2, muted clip-card hover previews also open the original MP4 in the
  video-only player after a 250 ms debounce on a background worker, following the 10/15/30 FPS
  **Hover preview FPS** setting, with only one active preview at a time. These playback changes
  do not by themselves prove F8 recording-side A/V sync is fixed.
- **Known limits**: the adaptive budget is not process RAM; high-resolution/high-entropy footage
  can hold a shorter window than Clip length, especially on a busy/low-memory machine. Replay
  implementation fixes for #38, #39, #40, #44, #47 and #49 are included in the branch, and 0.6.0
  adds replay timing/alignment improvements, but **#37** (real-game capture A/V sync validation at
  60/144 FPS across hardware) remains open. **#48** has the 15-second grace period, **Mark as
  game** and schema v7 game-only upgrade default implemented, but no first-run prompt and unknown
  games remain gated until marked or **Clip on any target** is enabled. The CPU scaler benchmark
  measures only `render_frame`, and no end-to-end 0.6.0 process memory benchmark is claimed.

## Before vs after (historical same-machine comparison)

| | Before | After |
| --- | --- | --- |
| Replay buffer, 11 s idle | ~1.9 GB (raw BGRA frames) | < 80 MB (compressed JPEG frames, 20 s full) |
| Live record 5–8 s | up to ~4 GB (un-throttled HEVC path) | ~200 MB peak |
| 4K screenshot | ~23 MB (stored PNG) | ~0.5 MB (deflate PNG, lossless) |
| 8 s recording duration | 5.2 s (dropped frames) | 8.00 s (wall-clock timestamps) |
