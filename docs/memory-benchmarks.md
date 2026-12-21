# ClipVault memory benchmarks — Phase 3

> Historical baseline note: the measurements below were taken with the fixed 96 MiB (and earlier
> 192 MiB) replay payload budgets used before v0.5.0. ClipVault 0.5.0 introduced the adaptive budget
> that 0.5.1 and 0.6.0 continue to use, replacing that default with
> an adaptive 64 MiB–1 GiB budget (256 MiB fallback); these figures are retained as historical
> evaluation data, not as a description of the current default.
>
> 0.6.0 additions relevant to memory accounting: the encoded replay ring can estimate its window
> from the active encoded H.264 bitrate plus the 192 kbps AAC track, the JPEG path recycles one
> compressed output allocation and retains a reusable RGB conversion scratch buffer (both outside
> the payload account), audio hot paths retain capacity, and debug builds assert on replay-memory
> over-release. No new end-to-end process memory benchmark is claimed for 0.6.0; the new CPU scaler
> benchmark in `benches/scaler.rs` measures only `render_frame` throughput at 1080p/1440p/4K.

Measurements on Windows 11 x64 (1920x1080 display session), release builds:
- **baseline**: `v0.1.2` (`dc7f91f`)
- **mem-opt**: this branch (`perf/comprehensive-memory-optimisation`)

Process figures are sampled from `Get-Process` (Working Set = WS, Private Bytes).
Replay-buffer figures come from a deterministic harness that pushes 450 synthetic 1920x1080 /
2560x1440 / 3840x2160 frames (30 s at 15 fps) into `ReplayBuffer` and reads the accounting
counters (JPEG payload + audio PCM). The synthetic frames are high-entropy, so they compress
worse than typical gameplay; the *relative* comparison between the two builds is the point.

## Benchmark method (v0.1.6+)

`cargo bench --bench replay_memory -- --runs 10` repeats every measurement 10 times and
prints the **median** and **min..max range** for timing (the allocation count and requested
bytes are deterministic and identical across runs), together with environment details
(OS, architecture, build profile, CPU count, `rustc` version, Windows version, package
version) and an after-save retention check (live queue capacity left allocated after a drain,
and shared-account bytes charged while a save job holds a drain vs after release). Do not
quote a single run as a result: run with at least 5 runs and report the median and range.

The process figures in the tables below were recorded before this harness existed and are
**single runs** on one machine; treat them as indicative, not precise. On the noisy
shared-CI path the benchmark runs only manually or on a weekly schedule
(`.github/workflows/bench.yml`).

> Environment notes: the test session runs on a 1920x1080 display, so the 1440p/4K process
> figures cannot be captured through a real window (the foreground window on this machine is a
> 1312x848/1936x1040 browser window); 1440p/4K replay numbers are therefore measured on the
> replay buffer directly. Process-level 1080p runs are noisy because the replay target follows
> the foreground window; numbers below are single runs and should be read as indicative.

## 1. Replay-buffer memory (deterministic harness, 30 s @ 15 fps, 450 frames pushed)

| Resolution | Baseline budget / held | Baseline buffered | Baseline replay window | Mem-opt budget / held | Mem-opt buffered | Mem-opt replay window |
|---|---|---|---|---|---|---|
| 1080p (1920x1080) | 192 MiB / 230 frames | 191.3 MiB | 15.3 s | 96 MiB / 114 frames | 95.5 MiB | 7.6 s |
| 1440p (2560x1440) | 192 MiB / 131 frames | 191.3 MiB | 8.7 s | 96 MiB / 65 frames | 95.3 MiB | 4.3 s |
| 4K (3840x2160) | 192 MiB / 59 frames | 191.2 MiB | 3.9 s | 96 MiB / 29 frames | 94.2 MiB | 1.9 s |

- Hard budget is now **96 MiB** (was 192 MiB) and includes **audio PCM** (was frames only). From v0.1.4 the limit is enforced by atomic reservation (`try_reserve`), so the account never exceeds the budget; it covers replay payload only, not temporary encode buffers, capture frames or the encoder.
- `buffered_bytes` = JPEG bytes + audio PCM (`samples * 2`); the shared account also includes
  drained data owned by in-flight F8 save jobs until the save job drops its `ReplayDrain`.
- Audio PCM for a 30 s buffer at 15 fps is 450 x 3200 samples x 2 bytes = **2.88 MB**; it is now
  part of the budget (previously invisible; the 192 MiB cap effectively applied to frames only).
- **Trade-off to be aware of**: with 96 MiB the effective replay window at high resolutions /
  high-entropy content is shorter than with 192 MiB (see table: 7.6 s vs 15.3 s at 1080p for
  this worst-case synthetic content). The configured replay duration (`max_clip_seconds`) is
  unchanged; the budget only evicts the oldest pairs when the buffer would exceed it. Typical
  desktop/gameplay content compresses several times better than the synthetic frames here.
- Unit tests cover accounting invariants: 1:1 frame/audio pairing during eviction, a new pair is
  admitted only if it fits (an oversized frame is dropped), drained data stays charged until
  the save job drops it, a replaced buffer returns its bytes, concurrent reservations never
  exceed the budget, and the default budget is 96 MiB.

## 2. Process memory — 1080p, replay fill 15 s, F8 save

| Build | Fill (max WS / avg WS / end WS / max private) | F8 peak WS / peak private | post-F8 WS / private | Clip |
|---|---|---|---|---|
| baseline v0.1.2 | 103.7 / 91.9 / 93.2 / 102.5 MB | 187.5 / 331.0 MB | 144.4 / 149.8 MB | 5,715,300 B, 4.74 s |
| mem-opt branch | 86.6 / 83.4 / 85.2 / 90.3 MB | 180.0 / 327.1 MB | 137.1 / 140.5 MB | 5,816,918 B, 4.80 s |

- Idle replay fill memory is ~15-20 MB lower with the 96 MiB budget and audio accounting.
- The F8 save peak is dominated by the H.264/HEVC encode path (sink writer + staging + one
  decoded frame) and is roughly unchanged (~180 MB WS).
- Note: the save of a 15 s buffer took ~31-32 s on both builds on this machine (pre-existing:
  the software encoder on this session is the bottleneck, not the change).

## 3. Process memory — 1080p, F9 recording (12 s)

| Build | Pre-record WS / private | Recording peak WS / private | CPU | After WS / private |
|---|---|---|---|---|
| baseline v0.1.2 | 90.6 / 87.1 MB | 203.0 / 224.3 MB | 828 ms | 148.7 / 136.3 MB |
| mem-opt branch | 81.8 / 78.0 MB | 185.6 / 207.0 MB | 766 ms | 135.5 / 123.1 MB |

Both recorded a 11.90 s clip with audio at 1312x848. Peak and post-recording memory are
~10-17 MB lower on the branch (replay buffer paused/cleared during recording, 96 MiB budget).

## 4. Capture-path allocations eliminated (by design)

- **Desktop Duplication replay/recording**: previously `dup.grab()` allocated a full-desktop
  BGRA frame (33.2 MB at 4K, 8.3 MB at 1080p) per frame and `crop_frame` then allocated a
  second window-sized buffer. Now the staging texture is mapped once and only the crop rows are
  copied directly into the window-sized output buffer — the full-desktop CPU copy is gone.
- **WGC**: removed the intermediate `DEFAULT`-usage copy texture (one GPU texture + one
  `CopyResource` per frame); the frame texture is copied straight into the staging texture.
- **Replay worker**: one `pcm_f32` scratch vector is reused per frame for the samples returned
  by `next_chunk` (the i16 conversion is moved into the buffer as the frame's paired audio
  chunk, so it is allocated per frame and not reused).
- **Recording via Desktop Duplication** now also crops to the target rect (previously the
  encoder read the top-left of the full desktop frame).

## 5. Stress / reliability checks run

- Repeated F8 saves: 2 consecutive saves per build in the process runs above (clip produced
  each time; accounting returned to 0 after save in the self-test output).
- F8 while replay capture continues: the save job owns its drained data under the shared
  account while the live buffer refills under the same budget (unit test
  `shared_budget_counts_drained_data_until_save_job_drops_it`).
- Memory-pressure / eviction: unit tests `budget_evicts_oldest_pairs_and_never_drops_below_two_frames`
  and `memory_accounting_tracks_charge_release_and_peak`.
- Window switching / target change: self-test and the process runs exercise target switching;
  the replaced buffer returns its bytes to the shared account (`ReplayBuffer::drop`).
- Long recording: not run for the full `max_clip_seconds` (30 s default) in this session; the
  F9 path is unchanged except for the shared accounting and crop; recording memory is bounded
  by sink-writer throttling (unchanged from v0.1.2).
- Unit tests: `cargo test --offline` — 14 passed (7 prior + 5 replay accounting + 1 crop bounds + 1 replay_memory).
- Self-test (`--self-test`): exit 0, with `shared_accounted`/`budget`/`replay_memory_after_save`
  lines reporting 96 MiB budget and accounting returning to 0 after the save.
