# Building and Testing

## Requirements

- Rust (stable, MSVC toolchain: `x86_64-pc-windows-msvc`) and the Visual Studio C++ build tools.
- Windows 10/11 SDK (for the `windows` crate).
- Inno Setup 6 (`iscc.exe`) to compile the Windows installer (`setup/ClipVault.iss`).
- All crate dependencies are listed in `Cargo.lock`; with an offline crates cache, builds work with `--offline`:
  - `windows = "0.62.2"` (Win32 / WinRT / Media Foundation / DirectX bindings)
  - `anyhow`, `serde`, `serde_json`
  - `miniz_oxide` (pure-Rust deflate for lossless PNG)

No new crate dependencies were added for 0.6.0; `Cargo.lock` changed only for the package version.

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
cargo bench --locked --bench scaler
cargo audit
cargo build --release --locked
target\release\clipvault.exe --version
```

For **v0.6.2** the Windows CI workflow runs:

- formatting check (`cargo fmt --all -- --check`, check-only, not rewriting source),
- Clippy with warnings denied on all targets/features,
- `cargo test --locked`,
- `cargo build --locked --all-targets`,
- the CPU scaler benchmark (`cargo bench --locked --bench scaler`) at 1080p, 1440p and 4K,
- `cargo audit` against the RustSec advisory database,
- an optimized release build,
- portable ZIP/checksum packaging and separate Inno Setup installer/checksum packaging.

The workflow runs on `push`, `pull_request` and manual `workflow_dispatch`, and uploads the portable ZIP + checksum and installer EXE + checksum as separate workflow artifacts with 14-day retention. The v0.6.2 run [#51151302104](https://github.com/CLBcode06/ClipVault/actions/runs/51151302104) passed all steps on commit `4a56d3523cf2835909072bfc24018b90ff24ea6b`, including formatting, Clippy, tests, all-targets build, scaler benchmark, `cargo audit`, optimized Windows build, both packages/checksums and the advisory coverage job. Manual Windows testing by the developer confirmed v0.6.2 works; the verified installer and portable ZIP (with checksums) are published as permanent assets on the [v0.6.2 Release](https://github.com/CLBcode06/ClipVault/releases/tag/v0.6.2). The coverage job is advisory (non-blocking). The separate **Release build (tag)** workflow (which also runs on pull requests) performs the `--version` smoke test; see [Packaging a release](#packaging-a-release).

The expanded unit suite covers native MP4 writing and library MP4 parsing, MP4 box/sample tables, AVCC and AAC configuration, edit lists/timestamps/offsets, replay memory/pairing and adaptive budget logic, bounded encoded replay snapshots/keyframe/audio-leading-packet/low-memory drains, encoded ring timestamps and H.264 SPS/PPS recovery, exact 1920x1080 encode dimensions and odd-native padding, audio conversion/bounds/elapsed-time chunking/storage reuse/FIFO bounds, replay target gating (games/browsers/system surfaces/ClipVault self), settings migrations to schema v7, storage roots, capture crop/error/pool/readback handling, JPEG scratch/recycling, logging (including async writer), locking, hotkeys, PNG/JPEG, and live encode/MF mux checks available on the machine.

Automated validation for the current release is recorded in the GitHub Actions run for the release commit/tag and in the release page. CI does not establish that every GPU, driver, gameplay, fullscreen, anti-cheat, resolution, audio-device or extended-session scenario has been tested; manual installer installation, real gameplay validation and A/V synchronization across different hardware and 60/144 FPS workloads remain separate validation requirements.

See `docs/OVERHAUL_TEST_PLAN.md` for the manual Windows capture matrix; some real capture/player coverage depends on available audio devices and a desktop session.

## Self-test (end-to-end, needs a desktop session and audio devices)

```powershell
target\release\clipvault.exe --self-test --root C:\Temp\clipvault-selftest
```

The self-test performs real work and prints diagnostics:

- screenshot capture (PNG size and dimensions),
- video encoder probe reporting the selected H.264 encoder name and `acceleration=hardware|software`,
- a short live F9 MP4 recording (H.264 + AAC): the test records the baseline clip count, starts F9,
  waits up to 10 seconds for recording to start, records for two seconds, sends the second F9
  toggle to stop, and waits up to 25 seconds for recording to stop and a **newly saved** clip count
  to increase; it then probes that clip with the in-app player
  (`live_clip_player=duration=… audio_track=true`),
- audio endpoint probes (`audio_capture=mic:… system_loopback:…`) and an `AudioPipe` mix test,
- replay buffer fill, then an F8-equivalent replay clip save: it waits for the test fill threshold,
  compares the saved replay duration with the elapsed wall-clock fill interval (tolerance 1s),
  prints encoded/JPEG buffer state and shared memory accounting, and checks playback/seek in the
  in-app player (`in_app_player=opened duration=… played_to=… seek_mid=… seek_back=…`),
- `shared_accounted`, adaptive `budget`, and `replay_memory_after_save(accounted,peak,budget,evicted)` lines.

The F9 sequence was corrected in 0.6.0 so the self-test no longer accepts an older clip as proof
of a new recording. It still depends on a real Windows desktop session, capture hardware and audio
endpoints, probes H.264 only (not H.265/HEVC), and exits non-zero with a failure summary if a
check fails. Do not describe the self-test as passing unless it actually exits 0 in your
environment, and do not treat a passing unit-test suite as full gameplay validation.

## Capture reliability notes

- Desktop Duplication crops are relative to the selected DXGI output's actual desktop origin; this supports monitors placed left of or above the primary display.
- The GDI fallback keeps negative desktop coordinates rather than clamping them to zero.
- Windows Graphics Capture is preferred; DXGI Desktop Duplication is only created when WGC is not active. WGC initializes COM MTA on the replay worker, sizes its pool from the actual capture item content size, bounds first-frame wait to 2 seconds, and reuses readback/frame buffers. D3D11 staging readback uses non-blocking maps with a 500 ms retry cap.
- Replay startup requires a stable target/size for 5 seconds, preflights capture and the first frame before audio/encoders, and backs off after capture failures. Replay stops if the target window is destroyed or no first frame arrives.
- The replay buffer resets when the target changes; generation checks invalidate queued JPEG frames when the target changes or recording pauses. Encoded-replay video and audio encoders are recreated on target switches even when dimensions match, and both JPEG/encoded F8 saves hold the buffer lock through readiness and drain.
- Encoded F8 clips use the native non-fragmented MP4 writer first (`src/mp4_writer.rs`, temporary `.mp4-writing` file and atomic rename) and fall back to the Media Foundation mux path if direct writing declines the stream. The JPEG + PCM path remains for H.265 or when continuous encoded replay is unavailable.
- Settings/library JSON writes use unique temp files and back up the previous file before replacing it, restoring it if the install fails.
- Replay encoder errors are logged; failed video GOPs are cleared and hardware video/audio encoders attempt recovery. The ring is cleared when continuity cannot be guaranteed. The continuous ring prefers hardware H.264 and accepts a software H.264 fallback at startup/target changes with a higher-CPU warning; resize/recovery replacements require hardware and stop replay otherwise.
- Storage writes go to separate `CaptureLibrary\Videos` and `CaptureLibrary\Screenshots` trees; the library still scans legacy `Captures\` and older direct-under-`CaptureLibrary` files.
- Settings files migrate to schema v7: schema v7 clears **Clip on any target** once on upgrade; schema v6 enables WGC direct capture; schema < 4 enables close-to-tray to preserve old behaviour.

## Probing a clip

```powershell
target\release\clipvault.exe --probe path\to\clip.mp4
```

Prints `duration`, `width×height`, `audio_track`, and `audio_error` using the same Media Foundation
decoder as the in-app player.

## Packaging a release

The repository's **Release build (tag)** workflow is the official path. It triggers on pull
requests, pushes to `release/**`, and version tags `v*`. On a tag it validates that the tag name
equals `v<Cargo.toml version>`, builds on `windows-latest` from the tagged commit, optionally signs
the application executable only when legitimate publisher secrets (`WINDOWS_CERTIFICATE_BASE64` and
`WINDOWS_CERTIFICATE_PASSWORD`) are configured, packages `ClipVault.exe` with `README.md`,
`CHANGELOG.md`, `LICENSE`, and `SHA256SUMS.txt` into `ClipVault-<version>-win64.zip` plus
`ClipVault-<version>-win64.zip.sha256`, and uploads those as a portable workflow artifact. It then
installs Inno Setup 6, compiles `setup/ClipVault.iss` into `ClipVault-<version>-Setup-x64.exe`,
writes its `.exe.sha256` sidecar, uploads the installer EXE + checksum as a separate workflow
artifact, and runs `target/release/clipvault.exe --version` as a smoke test.

On `v*` tag builds the workflow has `contents: write` and publishes the GitHub Release assets
(ZIP, ZIP SHA-256, Setup EXE and Setup SHA-256) with generated release notes; the release is
created/updated from the validated tag build. It does not bundle the installer inside the portable
ZIP. No signing secrets are configured by default (and none are configured for v0.6.0), so builds
are unsigned unless secrets are supplied; the Setup `.exe` itself is not Authenticode-signed by the
workflow even when the embedded executable is signed. Unsigned builds can trigger SmartScreen or
Defender warnings.

To reproduce locally:

1. `cargo build --release --locked`
2. Stage `target\release\clipvault.exe` as `ClipVault-0.6.0-win64\ClipVault.exe` (release zips use
   `ClipVault.exe`; the local Cargo binary is `clipvault.exe`).
3. Copy `README.md`, `CHANGELOG.md`, `LICENSE`, and write/verify `SHA256SUMS.txt` and the ZIP
   `.sha256` file.
4. Zip the folder as `ClipVault-0.6.0-win64.zip`, verify the extracted executable's `--version`
   and Authenticode state, and keep the ZIP and its checksum as the portable download.
5. With Inno Setup installed, run `iscc "/DAppVersion=0.6.0" setup\ClipVault.iss`; the installer
   is written to `dist\ClipVault-0.6.0-Setup-x64.exe`. Write/verify
   `ClipVault-0.6.0-Setup-x64.exe.sha256`, verify it starts and installs per-user without
   elevation, and keep the installer and its checksum as the separate installer download. The
   Setup executable itself is not Authenticode-signed by the current workflow even when the
   embedded `ClipVault.exe` is signed.

## Project hygiene notes

- Keep new code warning-free; CI runs Clippy with warnings denied.
- The app uses explicit thread stacks to avoid stack overflows in release-optimized Media Foundation and GDI code paths.
- `--root` and the self-test accept any folder; tests never touch the default library unless run without `--root`.

## Replay memory efficiency tests

The replay memory-efficiency work adds unit tests in `src/replay.rs`:

- `drain_moves_queue_allocations_out_of_live_buffer` verifies draining transfers the queue allocations and preserves the buffered JPEG/audio payloads and byte count.
- `drain_preserves_frame_audio_pairing_and_timing` verifies chronological pairing and the reported duration/FPS survive draining.

Run the full suite on Windows with `cargo test --locked`; the `rust-tests` GitHub Actions workflow also runs it on Windows for pushes and pull requests.

## Shared replay memory accounting tests

The comprehensive memory optimisation adds accounting and ownership tests:

- `src/replay_memory.rs`: `memory_accounting_tracks_charge_release_and_peak`,
  `memory_budget_floor_and_audio_byte_count`, `adaptive_budget_scales_with_ram_and_available_memory`,
  and `release_detects_double_release_in_debug_builds` — shared budget charge/release/peak, the
  audio byte rule (`samples * 2`), adaptive one-eighth/physical/half-available clamping, and debug
  over-release detection.
- `src/models.rs`: schema migration tests including schema v5/6/7 behavior, `direct_capture`
  migration, game-only `clip_any_target` reset/preservation and replay pipeline change detection.
- `src/library.rs`: `new_media_roots_are_separate_and_keep_legacy_captures_path` — separate
  Videos/Screenshots roots and legacy Captures path.
- `src/replay.rs`: `push_counts_frames_and_audio_and_releases_on_clear`,
  `budget_evicts_oldest_pairs_and_never_drops_below_two_frames`,
  `shared_budget_counts_drained_data_until_save_job_drops_it`,
  `new_buffer_uses_default_replay_memory_budget`, and JPEG output-capacity recycling.
- `src/capture.rs`: `crop_bounds_rounds_to_even_and_clamps` and odd-native dimension padding —
  crop clamping/even rounding used by the direct-from-staging crop and `FrameOutput::apply`.

0.6.0 also adds tests in `src/mp4_writer.rs` (11 tests covering atom sizes, Annex-B to AVCC,
AVCC preservation, `stts` coalescing, one-based `stss`, AAC configuration, reordered PTS
rejection, metadata-parser validation, second audio track layout, interleaved sample offsets and
retained durations), `src/replay_encoded.rs` (bounded clip drain keyframe/window/audio-leading
packet and low-memory drain keeps live ring), `src/audio.rs` (reusable chunk storage/zero-pad,
elapsed chunk sizing independent of video FPS and bounds, FIFO trimming), `src/encoder.rs`
(even padding/no-16-crop and 1080p exact dimensions), `src/live_encode.rs` (SPS/PPS recovery from
Annex-B and AVCC IDR samples), `src/replay.rs` (recycled JPEG capacity), `src/capture_mode.rs`
(encoded replay warning uses encoded bitrate) and replay target-gate/browser/system-surface tests.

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

## Reproducible CPU scaler benchmark

`benches/scaler.rs` (registered as a harness-free bench in `Cargo.toml`) measures CPU
`capture_mode::render_frame` only: a synthetic 1920×1080 BGRA source is scaled in fit mode to
1080p, 1440p and 4K for 8 iterations, printing per-frame milliseconds and output
megapixels/second.

```powershell
cargo bench --locked --bench scaler
```

The scaler uses f32 bilinear interpolation and precomputed horizontal/vertical coordinate maps.
Windows CI runs this benchmark after the unit tests; it has no pass/fail threshold and does not
measure capture, encoding, GPU transfer, process memory or end-to-end gameplay. GPU scaling is not
implemented.
