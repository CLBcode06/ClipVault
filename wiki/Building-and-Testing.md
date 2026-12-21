# Building and Testing

## Requirements

- Rust (stable, MSVC toolchain: `x86_64-pc-windows-msvc`) and the Visual Studio C++ build tools.
- Windows 10/11 SDK (for the `windows` crate).
- Inno Setup 6 (`iscc.exe`) to compile the Windows installer (`setup/ClipVault.iss`).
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
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo build --locked --all-targets
```

For v0.5.1 the unit suite has **102 tests** covering lib/MP4 parsing, replay memory/pairing and
adaptive budget logic, encoded ring draining/timestamps, exact 1920x1080 Media Foundation replay
encode dimensions, odd-native frame padding, audio conversion/bounds, capture crop/error/pool
handling, capture mode/fps/bitrate/settings migration (including schema v4), storage roots,
logging, locking, hotkeys, PNG/JPEG, and live encode/MF mux checks available on the machine. The
GitHub Actions `rust-tests` workflow runs the formatting check (`cargo fmt --all -- --check`),
Clippy with warnings denied, `cargo test --locked`, all-targets build, `cargo audit`, and
advisory coverage on Windows.

Automated validation for v0.5.1 is recorded in the release report and release page, with Windows
CI runs available from the repository Actions page for the release branch and tag. The checks
cover 102 unit tests, formatting, Clippy, all-targets build, `cargo audit`, the release
executable build, Inno Setup installer compilation, and the `--version` smoke test. CI does not
establish that every GPU, driver, gameplay, fullscreen, anti-cheat, resolution or extended-session
scenario has been tested; manual installer installation and real gameplay validation should also
be checked for the current release where applicable.

The Rust tests workflow uses `cargo fmt --all -- --check` (a real formatting check) followed by
Clippy, tests, build and `cargo audit`.

See `docs/OVERHAUL_TEST_PLAN.md` for the manual Windows capture matrix; some real
capture/player coverage depends on available audio devices and a desktop session.

## Self-test (end-to-end, needs a desktop session and audio devices)

```powershell
target\release\clipvault.exe --self-test --root C:\Temp\clipvault-selftest
```

The self-test is intended to do real work and print diagnostics:

- screenshot capture (PNG size and dimensions)
- a short live MP4 recording (H.264 + AAC), then probes it with the in-app player
  (`live_clip_player=duration=… audio_track=true`)
- audio endpoint probes (`audio_capture=mic:… system_loopback:…`) and an `AudioPipe` mix test
- replay buffer fill, then an F8-equivalent replay clip save and player playback/seek check
  (`in_app_player=opened duration=… played_to=… seek_mid=… seek_back=…`)
- `shared_accounted`, adaptive `budget`, and `replay_memory_after_save(accounted,peak,budget,evicted)` lines

**Known 0.5.1 self-test limitation:** the live-recording check starts F9 via
`start_or_stop_recording(None)` once and then waits up to 25 seconds for a clip to be finalized,
but does not issue the second F9 press that stops the unlimited-duration recording. It can
therefore report `live_clip=FAILED no clip was saved within 25 seconds`, leave a partial
recording in `Temp`, and skip or fail later replay checks. This is a known self-test script
limitation in 0.5.1, not evidence that manual F9 recording is broken or that the build is fully
validated. Do not describe the self-test as passing unless it actually exits 0 in your
environment.

## Capture reliability notes

- Desktop Duplication crops are relative to the selected DXGI output's actual desktop origin; this supports monitors placed left of or above the primary display.
- The GDI fallback keeps negative desktop coordinates rather than clamping them to zero.
- The replay buffer resets when the target changes; generation checks invalidate queued JPEG frames when the target changes or recording pauses. In 0.5.0 and 0.5.1 encoded-replay encoders are recreated on target switches even when dimensions match, and both JPEG/encoded F8 saves hold the buffer lock through readiness and drain.
- Settings/library JSON writes use unique temp files and back up the previous file before replacing it, restoring it if the install fails.
- Replay encoder errors are logged; failed video GOPs are cleared and hardware video/audio encoders attempt recovery. The ring is cleared when continuity cannot be guaranteed.
- Storage writes go to separate `CaptureLibrary\Videos` and `CaptureLibrary\Screenshots` trees; the library still scans legacy `Captures\` and older direct-under-`CaptureLibrary` files.
- Settings files migrate to schema v4; old settings without `close_to_tray` get close-to-tray enabled to preserve old behaviour.

## Probing a clip

```powershell
target\release\clipvault.exe --probe path\to\clip.mp4
```

Prints `duration`, `width×height`, `audio_track`, and `audio_error` using the same Media Foundation
decoder as the in-app player.

## Packaging a release

The repository's **Release build (tag)** workflow is the official path. It builds on
`windows-latest` from the tagged commit, validates the tag against `Cargo.toml`, optionally signs
the executable when legitimate publisher secrets are configured, packages `ClipVault.exe` with
`README.md`, `CHANGELOG.md`, `LICENSE`, and `SHA256SUMS.txt`, and uploads the portable ZIP plus
`ClipVault-<version>-win64.zip.sha256` as a workflow artifact. It then installs Inno Setup 6,
compiles `setup/ClipVault.iss` into `ClipVault-<version>-Setup-x64.exe`, uploads the installer EXE
plus `ClipVault-<version>-Setup-x64.exe.sha256` as a separate workflow artifact, and runs
`target/release/clipvault.exe --version` as a smoke test.

The workflow does **not** publish a GitHub Release automatically; release publication is a
separate verified step after inspecting the downloaded artifact and checksums. Tag validation
fails if the tag name does not equal `v<Cargo.toml version>`.

To reproduce locally:

1. `cargo build --release --locked`
2. Stage `target\release\clipvault.exe` as `ClipVault-0.5.1-win64\ClipVault.exe` (release zips use
   `ClipVault.exe`; the local Cargo binary is `clipvault.exe`).
3. Copy `README.md`, `CHANGELOG.md`, `LICENSE`, and write/verify `SHA256SUMS.txt` and the ZIP
   `.sha256` file.
4. Zip the folder as `ClipVault-0.5.1-win64.zip`, verify the extracted executable's `--version`
   and Authenticode state, and publish the ZIP plus its checksum.
5. With Inno Setup installed, run `iscc "/DAppVersion=0.5.1" setup\ClipVault.iss`; the installer
   is written to `dist\ClipVault-0.5.1-Setup-x64.exe`. Write/verify
   `ClipVault-0.5.1-Setup-x64.exe.sha256`, verify it starts and installs per-user without
   elevation, and publish the installer plus its checksum. The Setup executable itself is not
   Authenticode-signed by the current workflow even when the embedded `ClipVault.exe` is signed.

## Project hygiene notes

- Keep new code warning-free; CI runs Clippy with warnings denied.
- The app uses explicit thread stacks to avoid stack overflows in release-optimized Media Foundation and GDI code paths.
- `--root` and the self-test accept any folder; tests never touch the default library unless run without `--root`.

## Replay memory efficiency tests

The replay memory-efficiency branch adds unit tests in `src/replay.rs`:

- `drain_moves_queue_allocations_out_of_live_buffer` verifies draining transfers the queue allocations and preserves the buffered JPEG/audio payloads and byte count.
- `drain_preserves_frame_audio_pairing_and_timing` verifies chronological pairing and the reported duration/FPS survive draining.

Run the full suite on Windows with `cargo test --locked`; the `rust-tests` GitHub Actions workflow also runs it on Windows for pushes and pull requests.

## Shared replay memory accounting tests

The comprehensive memory optimisation adds accounting and ownership tests:

- `src/replay_memory.rs`: `memory_accounting_tracks_charge_release_and_peak`,
  `memory_budget_floor_and_audio_byte_count`, and `adaptive_budget_scales_with_ram_and_available_memory`
  — shared budget charge/release/peak, the audio byte rule (`samples * 2`), and adaptive
  one-eighth/physical/half-available clamping.
- `src/models.rs`: `schema_three_migrates_close_to_tray_and_exit_confirmation`,
  `schema_four_preserves_explicit_close_behaviour` — schema v4 migration defaults and preservation.
- `src/library.rs`: `new_media_roots_are_separate_and_keep_legacy_captures_path` — separate
  Videos/Screenshots roots and legacy Captures path.
- `src/replay.rs`: `push_counts_frames_and_audio_and_releases_on_clear`,
  `budget_evicts_oldest_pairs_and_never_drops_below_two_frames`,
  `shared_budget_counts_drained_data_until_save_job_drops_it`,
  `new_buffer_uses_default_replay_memory_budget`.
- `src/capture.rs`: `crop_bounds_rounds_to_even_and_clamps` — crop clamping/even rounding used by
  the direct-from-staging crop (`DuplicationCapture::grab_cropped`).

The `--self-test` output includes `shared_accounted`, `budget` and
`replay_memory_after_save(accounted,peak,budget,evicted)` lines when it reaches those checks, and
checks that the shared budget is not exceeded. Baseline investigation is in
`docs/memory-optimisation.md`; Phase 3 historical measurements are in `docs/memory-benchmarks.md`
(those docs predate the adaptive budget introduced in 0.5.0).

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
