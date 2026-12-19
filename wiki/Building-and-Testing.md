# Building and Testing

## Requirements

- Rust (stable, MSVC toolchain: `x86_64-pc-windows-msvc`) and the Visual Studio C++ build tools.
- Windows 10/11 SDK (for the `windows` crate).
- All crate dependencies are listed in `Cargo.lock`; with an offline crates cache, builds work
  with `--offline`:
  - `windows = "0.62.2"` (Win32 / WinRT / Media Foundation / DirectX bindings)
  - `anyhow`, `serde`, `serde_json`
  - `miniz_oxide` (pure-Rust deflate for lossless PNG)

## Build

```powershell
cargo build --release --offline
# binary: target\release\clipvault.exe
```

Release profile (see `Cargo.toml`): `opt-level = 2`, thin LTO, 1 codegen unit,
`panic = "abort"`, stripped.

## Tests

```powershell
cargo test --offline
```

Runs the unit tests:

- `png::tests::crc_known_value` — CRC32 check value.
- `png::tests::png_signature_and_chunks` — PNG signature/IHDR/IDAT layout.
- `jpeg::tests::jpeg_round_trip` — WIC JPEG encode → decode round trip at 320×200 with a mean
  per-channel error check.

## Self-test (end-to-end, needs a desktop session and audio devices)

```powershell
target\release\clipvault.exe --self-test --root C:\Temp\clipvault-selftest
```

This does real work and prints diagnostics:

- screenshot capture (PNG size and dimensions)
- a short live MP4 recording (H.264 + AAC), then probes it with the in-app player
  (`live_clip_player=duration=… audio_track=true`)
- audio endpoint probes (`audio_capture=mic:… system_loopback:…`) and an `AudioPipe` mix test
- replay buffer fill (waits ~2.5 s), then an F8-equivalent replay clip save and player
  playback/seek check (`in_app_player=opened duration=… played_to=… seek_mid=… seek_back=…`)
- required capture/recording/player/replay failures are reported and cause a non-zero process exit;
  microphone and system-loopback endpoint availability is reported but is not mandatory

Exit code 0 means every required check succeeded. A failed screenshot, missing live clip, player
open failure, or failed replay save/player check returns a non-zero exit code with a failure
summary. Audio endpoint availability is diagnostic because some PCs have no microphone or
loopback endpoint. Run it from an interactive desktop session (it captures the actual screen,
so the self-test's temporary library root should be a writable folder).

## Capture reliability notes (v0.1.1)

- Desktop Duplication crops are relative to the selected DXGI output's actual desktop origin;
  this supports monitors placed left of or above the primary display.
- The GDI fallback keeps negative desktop coordinates rather than clamping them to zero.
- The replay buffer resets when either the foreground window handle or its title changes.
- Settings/library JSON writes use unique temp files and back up the previous file before
  replacing it, restoring it if the install fails.
- The self-test returns a non-zero exit code when a required check fails (screenshot, live clip,
  player open, replay save/player); audio endpoints stay diagnostic only.

## Probing a clip

```powershell
target\release\clipvault.exe --probe path\to\clip.mp4
```

Prints `duration`, `width×height`, `audio_track`, and `audio_error` using the same Media
Foundation decoder as the in-app player.

## Packaging a release

1. `cargo build --release --offline`
2. Copy `target\release\clipvault.exe` to `ClipVault-0.1.0-win64\ClipVault.exe`.
3. Copy `README.md` to the package folder.
4. Zip the folder as `ClipVault-0.1.0-win64.zip` and attach it to the GitHub release together
   with `SHA256SUMS.txt`.

## Project hygiene notes

- The crate compiles with many `dead_code`/unused-import warnings; they are harmless. Use
  `cargo check` to see them.
- The app uses large explicit thread stacks (see Architecture) to avoid stack overflows in
  release-optimized Media Foundation and GDI code paths.
- `--root` and the self-test accept any folder; tests never touch the default library unless run
  without `--root`.


## Replay memory efficiency tests

The replay memory-efficiency branch adds unit tests in `src/replay.rs`:

- `drain_moves_queue_allocations_out_of_live_buffer` verifies draining transfers the queue allocations and preserves the buffered JPEG/audio payloads and byte count.
- `drain_preserves_frame_audio_pairing_and_timing` verifies chronological pairing and the reported duration/FPS survive draining.

Run the full suite on Windows with:

```powershell
cargo test --locked
```

A GitHub Actions workflow also runs this command on Windows for pushes and pull requests. The tests are committed but must pass in CI before the branch should be merged. The changes do not alter capture cadence, image dimensions, JPEG quality, encoder bitrate, or audio format.

## Shared replay memory accounting tests (branch `perf/comprehensive-memory-optimisation`)

The comprehensive memory optimisation adds accounting and ownership tests:

- `src/replay_memory.rs`: `memory_accounting_tracks_charge_release_and_peak`,
  `memory_budget_floor_and_audio_byte_count` — shared budget charge/release/peak and the audio
  byte rule (`samples * 2`).
- `src/replay.rs`: `push_counts_frames_and_audio_and_releases_on_clear`,
  `budget_evicts_oldest_pairs_and_never_drops_below_two_frames`,
  `shared_budget_counts_drained_data_until_save_job_drops_it`,
  `new_buffer_uses_default_96_mib_budget`.
- `src/capture.rs`: `crop_bounds_rounds_to_even_and_clamps` — crop clamping/even rounding used by
  the direct-from-staging crop (`DuplicationCapture::grab_cropped`).

The `--self-test` output now includes `shared_accounted`, `budget` and
`replay_memory_after_save(accounted,peak,budget,evicted)` lines and fails if the shared budget
is exceeded. Baseline investigation is in `docs/memory-optimisation.md`; Phase 3 measurements
are in `docs/memory-benchmarks.md`.


## Reproducible replay allocation benchmark

A standalone release-mode benchmark isolates the exact shared helpers used by production replay
saving: queue ownership transfer and reusable PCM chunk preparation.

Run on Windows with Rust stable:

```powershell
cargo bench --bench replay_memory
```

Optional positional arguments are chunk count, source i16 samples per audio chunk, and target
samples after zero-padding. Defaults are 300, 3200, and 6400. For example:

```powershell
cargo bench --bench replay_memory -- 300 3200 6400
```

The benchmark prints allocation/reallocation call counts, requested allocation bytes, elapsed
microseconds/nanoseconds, and retained live-queue capacity. Setup allocations are excluded from
the measured sections. It compares the original `drain(..).collect()` and clone/resize patterns
with the same helper functions called by production code.

Results are machine- and allocator-dependent. The benchmark measures allocation churn in these
isolated code paths; it does **not** measure process RSS, working set, capture textures, or total
end-to-end RAM usage. Do not interpret fewer temporary allocations as a reduction in baseline
replay-buffer RAM.
