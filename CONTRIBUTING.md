# Contributing to ClipVault

Thanks for taking a look. ClipVault is a Windows-only Rust application; these notes cover the
basics for issues and pull requests.

## Reporting a bug

Open an issue using the bug report template and include:

- the Windows version (for example Windows 11 23H2, build 22631),
- your GPU/adapter (and whether hardware encoding worked),
- the game, browser or app that was being captured,
- the ClipVault version (`ClipVault.exe --version`),
- the log file `<library>\logs\clipvault.log` (and `clipvault.log.1` if present) - please check
  it for anything personal before attaching it.

## Development setup

Requirements: Windows 10/11, Rust/Cargo with the MSVC toolchain and the `rustfmt` and `clippy`
components, Media Foundation (included with Windows). Only the crates in `Cargo.lock` are used.

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo build --release --locked
target\release\clipvault.exe --self-test --root C:\Temp\clipvault-selftest
```

CI runs the same formatting check (`cargo fmt --all -- --check`), Clippy with warnings denied,
unit tests, all-targets build, the CPU scaler benchmark (`cargo bench --locked --bench scaler`),
`cargo audit`, the optimized Windows executable build, portable ZIP/checksum and Inno Setup
installer/checksum packaging, and a `--version` smoke test on `windows-latest`. `--self-test`
needs a desktop session, capture devices and audio devices; its live-recording check now waits
for F9 startup, records briefly, sends the stop toggle and verifies a newly saved clip, but it
still depends on the real Windows environment (see the wiki Building and Testing page). The
replay allocation benchmark remains available manually or on a schedule:
`cargo bench --locked --bench replay_memory -- --runs 10`.

## Pull requests

- One logical change per branch/PR; keep commits small and focused.
- Add or update a unit test for a bug fix or pure behaviour change, or state how you tested a
  change that cannot be unit-tested on your machine.
- Do not change capture quality defaults (JPEG quality, bitrate, 48 kHz audio, encoder
  configuration, replay duration, A/V sync) without discussing it in an issue first.
- Update `CHANGELOG.md` (and docs where they would become inaccurate) and bump the version in
  `Cargo.toml` for a release branch.
- Make sure `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features --locked -- -D warnings`
  and `cargo test --locked` pass before opening the PR. Only allow a lint with a short comment
  explaining why.
- Do not publish a GitHub release from a PR branch; releases are cut from `main` after approval.

## Code map

See the source layout in [README.md](README.md#source-layout) and the wiki
`Architecture.md` page for how capture, the replay buffer, the native MP4 writer, the encoder,
the library and the dashboard fit together. Encoded F8 clips are written by `src/mp4_writer.rs`
first, with the Media Foundation mux path in `src/live_encode.rs` as the fallback; JPEG + PCM
replay is re-encoded through `src/encoder.rs`.
