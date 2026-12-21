# ClipVault memory optimisation — baseline (Phase 0)

> Historical baseline note: this Phase 0 document describes the pre-v0.5.0 fixed-budget work
> (192 MiB/96 MiB). ClipVault 0.5.0 introduced the adaptive 64 MiB–1 GiB replay payload budget (still
> used in 0.5.1 and 0.6.0) with a
> 256 MiB fallback, computed at startup from Windows memory information. The measurements and
> decisions below are retained as historical context.
>
> 0.6.0 note: replay audio/video buffers now reuse capacity in the hot paths, the JPEG replay buffer
> retains a reusable RGB scratch buffer and recycles one compressed JPEG output allocation (both
> outside the payload budget), Settings replay-window warnings use the active encoded bitrate plus
> the AAC rate where applicable, and debug builds detect replay-memory over-release. The CPU scaler
> uses f32 interpolation with precomputed axis maps and has a 1080p/1440p/4K benchmark in
> `benches/scaler.rs`; these are implementation changes, not a new end-to-end memory measurement.

Branch: `perf/comprehensive-memory-optimisation`. Base: `dc7f91f` (v0.1.2).

Goal: reduce **unnecessary** memory overhead without reducing recording or playback quality.
Non-negotiable: replay stays at 15 FPS, JPEG quality unchanged, capture resolution unchanged,
48 kHz audio unchanged, video bitrate and encoder configuration unchanged, replay duration
unchanged, 192 MiB → 96 MiB budget still never causes silent audio/video loss.

This report lists where ClipVault's memory actually goes, measured from the v0.1.2 source and a
release build on Windows 11 x64 (1920x1080 primary display, 4K target tested via the 4096x2016
self-test target; the 1440p/4K matrix in Phase 3 records the numbers).

## 1. Where memory is consumed

| Consumer | Where | Typical size | Notes |
|---|---|---|---|
| Replay buffer (compressed frames) | `replay::ReplayBuffer.frames` | up to `memory_budget` (192 MiB) | WIC-JPEG frames at 15 fps, 16 px aligned |
| Replay buffer (audio PCM) | `replay::ReplayBuffer.audio` | ~0.5 MB/s of replay (300 chunks × 12.8 KB for 20 s) | **not counted** against the budget before this change |
| Live capture frame (BGRA) | engine `last_frame` | ~33 MB at 4096x2016, ~8 MB at 1920x1080 | one raw frame is retained for static-screen repeats |
| DXGI staging texture | `DuplicationCapture.staging` | full desktop (~33 MB GPU at 4K) | recreated on size change |
| WGC textures | `WgcCapture.staging` (staging + copy) | 2 full frames in GPU memory | copy is unnecessary: WGC frame texture is already a BGRA texture |
| GDI capture | `gdi_capture` | 1 BGRA frame per grab | BitBlt directly at the target rect (already cropped) |
| Cropping | `capture::crop_frame` | 1 full-screen BGRA + 1 cropped BGRA | allocates the full duplicated desktop (`dup.grab()`) then copies the window region to a new `Vec` |
| Replay save (`ReplayDrain`) | save thread | sum of drained JPEG + PCM | owned by the save job while `encode_replay_to_mp4` runs |
| Save encoding scratch | `encode_replay_to_mp4` | one decoded BGRA frame (~33 MB at 4K) + one NV12 sample (~6 MB at 4K) | frames decoded one at a time, never two |
| AudioPipe / resamplers | `AudioPipe` | ~1.5 MB (4 s × 48 kHz stereo f32 FIFO per resampler) | bounded by `max_src_frames` |
| Live recording encoder | MF sink writer + H.264/HEVC | bounded by sink-writer throttling (~50-200 MB peak WS observed) | not part of the replay budget |

### Findings

1. **Replay audio is not accounted for.** `ReplayBuffer.buffered_bytes` only sums JPEG lengths;
   PCM audio (~0.5 MB/s, ~5.8 MB for a 20 s 4K buffer) is invisible to the budget. Requirement:
   include it.
2. **The live buffer and save jobs do not share one budget.** `drain()` empties the live buffer
   and hands the ownership to the save job, so while `encode_replay_to_mp4` runs the live buffer
   starts filling again and can hold a full 192 MiB while the save job still holds its drained
   data — up to two budgets in flight at once. Requirement: shared budget.
3. **A new buffer is created on every `start_replay_buffer`** (settings change, target change).
   Because the old `Arc<Mutex<ReplayBuffer>>` is dropped by the worker loop on the next tick,
   there is a short window where old + new buffer coexist; the memory accounting must tolerate
   this (the old buffer's bytes are returned to the shared budget when the worker drops it).
4. **Desktop Duplication allocates a full-desktop frame on every grab** (`dup.grab()` →
   `vec![0; desktop]`) and then `crop_frame` allocates the window-sized frame and copies row by
   row. At 4K with a 1280x720 window that is ~33 MB + 3.7 MB allocated per frame at 15 fps.
   The staging texture can be mapped and the window region copied straight into an output buffer
   (or at least the full-screen copy can be avoided when a crop rectangle is known up front).
5. **WGC copies the frame twice on the GPU**: `CopyResource(copy, tex)` then
   `CopyResource(staging, copy)`. WGC's `IDirect3DTexture2D` is already
   `B8G8R8A8_UNORM` and can be copied directly to the staging texture.
6. **Crop and capture buffers are freshly allocated per frame** instead of being reused by the
   replay worker's capture handles (`crop_frame` allocates `Vec<u8>` each grab; `DuplicationCopy`
   allocates `Vec<u8>` each copy; WGC `copy_texture` allocates `Vec<u8>` each grab).
7. **Audio scratch on the replay worker**: `replay_loop` allocates `pcm_f32` (from `next_chunk`)
   and `pcm16` (a fresh `Vec<i16>` via `collect`) for every frame. Only `pcm16` is
   stored in the buffer.

## 2. Safe optimisation opportunities (implemented in Phase 1 + 2)

| Area | Change | Quality impact |
|---|---|---|
| Budget | 192 MiB → **96 MiB** default (`DEFAULT_MEMORY_BUDGET_BYTES`), a hard cap on the replay payload (frames + audio PCM) enforced by atomic reservation (`try_reserve`, v0.1.4); when the budget is reached the oldest frame+audio pairs are evicted and a new pair that cannot fit is dropped | none; fps, JPEG quality, resolution, audio and configured duration unchanged |
| Accounting | `ReplayMemory` shared budget counts JPEG bytes (`jpeg.len()`) + audio PCM bytes (`samples * 2`). Vector spare capacity, queue slot capacity and temporary encode/capture buffers are **not** counted (the budget is a payload budget, not a process RAM cap) | none |
| Shared budget | Live `ReplayBuffer` and save jobs share one `Arc<ReplayMemory>`; a save job's drained bytes stay accounted until the drain is dropped | none |
| Drain | `drain()` transfers ownership into the drain; the drain returns its bytes to the shared budget on drop | none |
| Capture | Duplication: map staging once, copy only the requested crop rows straight into the output buffer (no full-desktop BGRA copy) | pixel-identical |
| WGC | Remove the intermediate `copy` texture: `CopyResource(staging, tex)` directly | pixel-identical |
| Audio | Reuse one `Vec<f32>` scratch buffer per frame for `next_chunk`'s samples in the replay loop. The converted `Vec<i16>` is moved into the buffer (each frame keeps its own paired audio chunk), so it is not reused | identical samples |
| Capture output buffers | **Not implemented in v0.1.3**: WGC/Duplication/GDI still allocate a fresh output `Vec<u8>` per captured frame (planned for v0.2.1) | — |

## 3. Measurement method (Phase 3)

`docs/memory-benchmarks.md` records process Working Set, private bytes, peak working set and
GPU-ish staging sizes for idle replay, live recording and F8 save at 1080p, 1440p and 4K, plus
stress tests (long recording, repeated F8 saves, F8 while capture continues, monitor changes,
window switching, memory-pressure eviction). The unit tests in `src/replay.rs` and
`src/replay_memory.rs` cover accounting/ownership invariants and run in CI.
