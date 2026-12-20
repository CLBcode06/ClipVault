# Building and Testing

## Requirements

- Rust (stable, MSVC toolchain: `x86_64-pc-windows-msvc`) and the Visual Studio C++ build tools.
- Windows 10/11 SDK (for the `windows` crate).
- All crate dependencies are listed in `Cargo.lock`; with an offline crates cache, builds work with `--offline`:
  - `windows = "0.62.2"` (Win32 / WinRT / Media Foundation / DirectX bindings)
  - `anyhow`, `serde`, `serde_json`
  - `miniz_oxide` (pure-Rust deflate for lossless PNG)

## Build

```powershell
cargo build --release --locked
# binary: target\release\clipvault.exe
```

Release profile (see `Cargo.toml`): `opt-level = 2`, thin LTO, 1 codegen unit, `panic = "abort"`, stripped.

## Tests and CI

```powershell
cargo fmt --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo build --locked --all-targets
```

The unit suite has 91 tests covering lib/MP4 parsing, replay memory/pairing and encoded ring draining, audio conversion/bounds, capture crop/error/pool handling, capture mode/fps/bitrate/settings migration, logging, locking, hotkeys, PNG/JPEG, and live encode/MF mux checks that are available on the machine. The GitHub Actions `rust-tests` workflow runs formatting, Clippy with warnings denied, `cargo test --locked`, all-targets build, `cargo audit`, and advisory coverage on Windows. See `docs/OVERHAUL_TEST_PLAN.md` for the manual Windows capture matrix; some real capture/player coverage depends on available audio devices and a desktop session.

## Self-test (end-to-end, needs a desktop session and audio devices)

```powershell
target\release\clipvault.exe --self-test --root C:\Temp\clipvault-selftest
```

This does real work and prints diagnostics:

- screenshot capture (PNG size and dimensions)
- a short live MP4 recording (H.264 + AAC), then probes it with the in-app player (`live_clip_player=duration=… audio_track=true`)
- audio endpoint probes (`audio_capture=mic:… system_loopback:…`) and an `AudioPipe` mix test
- replay buffer fill, then an F8-equivalent replay clip save and player playback/seek check (`in_app_player=opened duration=… played_to=… seek_mid=… seek_back=…`)
- required capture/recording/player/replay failures are reported and cause a non-zero process exit; microphone and system-loopback endpoint availability is reported but is not mandatory

Exit code 0 means every required check succeeded. A failed screenshot, missing live clip, player open failure, or failed replay save/player check returns a non-zero exit code with a failure summary. Audio endpoint availability is diagnostic because some PCs have no microphone or loopback endpoint. Run it from an interactive desktop session (it captures the actual screen, so the self-test's temporary library root should be a writable folder).

## Capture reliability notes

- Desktop Duplication crops are relative to the selected DXGI output's actual desktop origin; this supports monitors placed left of or above the primary display.
- The GDI fallback keeps negative desktop coordinates rather than clamping them to zero.
- The replay buffer resets when the target changes; generation checks invalidate queued JPEG frames when the target changes or recording pauses.
- Settings/library JSON writes use unique temp files and back up the previous file before replacing it, restoring it if the install fails.
- The self-test returns a non-zero exit code when a required check fails (screenshot, live clip, player open, replay save/player); audio endpoints stay diagnostic only.

## Probing a clip

```powershell
target\release\clipvault.exe --probe path\to\clip.mp4
```

Prints `duration`, `width×height`, `audio_track`, and `audio_error` using the same Media Foundation decoder as the in-app player.

## Packaging a release

The repository's **Release build (tag)** workflow is the official path. It builds on
`windows-latest` from the tagged commit, validates the tag against `Cargo.toml`, optionally signs
the executable when legitimate publisher secrets are configured, packages `ClipVault.exe` with
`README.md`, `CHANGELOG.md`, `LICENSE`, and `SHA256SUMS.txt`, and uploads the ZIP plus
`ClipVault-<version>-win64.zip.sha256` as workflow artifacts.

To reproduce locally:

1. `cargo build --release --locked`
2. Stage `target\release\clipvault.exe` as `ClipVault-0.4.1-win64\ClipVault.exe` (release zips use `ClipVault.exe`; the local Cargo binary is `clipvault.exe`).
3. Copy `README.md`, `CHANGELOG.md`, `LICENSE`, and write/verify `SHA256SUMS.txt` and the ZIP `.sha256` file.
4. Zip the folder as `ClipVault-0.4.1-win64.zip`, verify the extracted executable's `--version` and Authenticode state, and publish the ZIP plus its checksum.

## Project hygiene notes

- CI runs formatting and Clippy with warnings denied; keep new code warning-free.
- The app uses explicit thread stacks to avoid stack overflows in release-optimized Media Foundation and GDI code paths.
- `--root` and the self-test accept any folder; tests never touch the default library unless run without `--root`.

## Replay memory efficiency tests

The replay memory-efficiency branch adds unit tests in `src/replay.rs`:

- `drain_moves_queue_allocations_out_of_live_buffer` verifies draining transfers the queue allocations and preserves the buffered JPEG/audio payloads and byte count.
- `drain_preserves_frame_audio_pairing_and_timing` verifies chronological pairing and the reported duration/FPS survive draining.

Run the full suite on Windows with `cargo test --locked`; the `rust-tests` GitHub Actions workflow also runs it on Windows for pushes and pull requests.

## Shared replay memory accounting tests

The comprehensive memory optimisation adds accounting and ownership tests:

- `src/replay_memory.rs`: `memory_accounting_tracks_charge_release_and_peak`, `memory_budget_floor_and_audio_byte_count` — shared budget charge/release/peak and the audio byte rule (`samples * 2`).
- `src/replay.rs`: `push_counts_frames_and_audio_and_releases_on_clear`, `budget_evicts_oldest_pairs_and_never_drops_below_two_frames`, `shared_budget_counts_drained_data_until_save_job_drops_it`, `new_buffer_uses_default_96_mib_budget`.
- `src/capture.rs`: `crop_bounds_rounds_to_even_and_clamps` — crop clamping/even rounding used by the direct-from-staging crop (`DuplicationCapture::grab_cropped`).

The `--self-test` output includes `shared_accounted`, `budget` and `replay_memory_after_save(accounted,peak,budget,evicted)` lines and fails if the shared budget is exceeded. Baseline investigation is in `docs/memory-optimisation.md`; Phase 3 measurements are in `docs/memory-benchmarks.md`.

## Reproducible replay allocation benchmark

A standalone release-mode benchmark isolates the exact shared helpers used by production replay saving: queue ownership transfer and reusable PCM chunk preparation.

```powershell
cargo bench --bench replay_memory
```

Optional positional arguments are chunk count, source i16 samples per audio chunk, and target samples after zero-padding. Defaults are 300, 3200, and 6400. For example:

```powershell
cargo bench --bench replay_memory -- 300 3200 6400
```

The benchmark prints allocation/reallocation call counts, requested allocation bytes, elapsed microseconds/nanoseconds, and retained live-queue capacity. Results are machine- and allocator-dependent; it measures isolated allocation churn, not process RSS or total end-to-end RAM, and is run manually or on a schedule rather than every push.
