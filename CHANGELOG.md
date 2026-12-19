# Changelog

All notable changes to ClipVault are documented here.

## [0.1.4] - Data safety fixes

Branch `fix/data-safety`. No new features or UI changes.

### Fixed
- **Startup crash on non-ASCII filenames**: `parse_timestamp_ms` sliced the filename at fixed
  byte offsets and panicked (aborting release builds) on multi-byte names during the startup
  index rebuild. It now uses char-boundary-safe `get()` and validates separators and ranges.
- **Index rebuild corrupted library entries**: rebuilt items lost the `Captures/` prefix
  (`working_dir.join(item.file)` no longer pointed at the file, so delete/cleanup/duration
  failed), sidecar metadata (favorites, game display name, duration, dimensions) was not
  matched because it keyed on a legacy id prefix, and `rename_game_dir` never rewrote relative
  `item.file` paths. Rebuilds now keep the relative path, match sidecar entries by path (legacy
  id-prefix fallback kept), restore metadata, and `rename_game_dir` rewrites relative paths.
- **Two F8 saves could collide**: every save used and deleted the same `Temp/replay_<pid>.mp4`.
  Each save now gets a unique `replay_<pid>_<seq>.mp4`, and a single-save gate rejects a second
  F8 with a status message while one is running. A rejected F8 no longer drains the live buffer.
- **Whole-file reads for MP4 metadata**: `media_duration` read the file twice (JSON attempt +
  byte scan) and `probe_mp4_size` read it whole for `tkhd`. Both now share a box walker that
  reads top-level headers, skips `mdat` by seeking and loads only `moov`; supports 64-bit box
  sizes and `mvhd`/`tkhd` v0 and v1 (v1 `tkhd` width/height offsets were off by 4 bytes). The
  JSON shortcut is removed. `find_item` reloads `library.json` on a miss instead of rebuilding
  the whole index from disk.
- **Atomic writes and corrupt settings**: `atomic_write` now writes a temp file and relies on
  Rust's replacing `fs::rename` (no window where the file is missing). A corrupt
  `settings.json` or `games.json` is preserved as `<name>.corrupt`, the defaults are restored
  and the startup status tells the user instead of silently resetting.
- **Replay A/V desync (issue #6)**: frames that failed to decode or were smaller than the
  encoder surface were skipped and audio was selected by written-frame count. Each frame slot
  now keeps its original timestamp, a bad slot repeats the previous good frame, and audio
  chunk `i` is always paired with slot `i`.
- **Hard replay memory budget (issue #2)**: `ReplayMemory::charge` was unconditional. It is
  replaced by `try_reserve` (atomic CAS that only succeeds when `accounted + bytes <= budget`);
  `ReplayBuffer::push` evicts the oldest frame+audio pairs until a new pair fits and drops the
  new pair if it cannot. The account can no longer exceed the 96 MiB budget, including while
  an F8 save job holds drained data. The budget covers replay payload only (frames + audio PCM),
  not temporary encode buffers, capture frames or the encoder.

### Documentation
- Corrected the replay memory claims (issues #26, #17): the 96 MiB limit is a replay payload
  budget, not a process RAM cap; only the `pcm_f32` scratch buffer is reused (the i16 chunk is
  moved into the buffer); capture output buffers are still per-frame; F8 save time is
  encoder-bound and can take tens of seconds; the stale 192 MiB line was removed.

### Tests
- Added unit tests for timestamp parsing, index rebuild/favorites/game name/delete, game-dir
  rename, MP4 metadata (v0/v1, truncation, large `mdat`, JSON rejection), `find_item` reload,
  atomic write, JSON read states, corrupt settings copy/warning, F8 save gate and temp names,
  replay encode with corrupt/small frames, and hard budget reservation (limits, concurrency,
  over-budget pushes, oversized frame).

## [0.1.3] - Comprehensive memory optimisation

Branch `perf/comprehensive-memory-optimisation`. See `docs/memory-optimisation.md` (Phase 0
baseline) and `docs/memory-benchmarks.md` (Phase 3 results).

### Changed
- **Replay memory budget reduced from 192 MiB to 96 MiB** (`DEFAULT_MEMORY_BUDGET_BYTES`), now
  covering compressed frames **and** audio PCM. Queue slot capacity is no longer charged; the
  audio rule is `samples * 2` bytes everywhere.
- **Shared replay memory accounting** (`replay_memory::ReplayMemory`): the live replay buffer
  and any in-flight F8 save jobs share one atomic account. Drained data stays charged to the
  budget until the save job drops its `ReplayDrain`, so the live buffer and a saving clip can
  never exceed the budget together. A replaced buffer (`ReplayBuffer::drop`) returns its bytes.
- **Eviction is pair-wise**: the buffer evicts the oldest frame + its audio chunk together and
  never drops below 2 frames; no silent audio/video loss for in-budget data. Replay fps (15),
  JPEG quality, capture resolution, audio (48 kHz PCM/AAC), bitrate, encoder config and the
  configured replay duration are unchanged.
- **Capture crop happens at map time** (`DuplicationCapture::grab_cropped`): the staging
  texture is mapped once and only the requested crop rows are copied to the CPU — the
  full-desktop BGRA allocation per frame is gone for replay and for Desktop Duplication
  recording (which now also crops to the target rect correctly).
- **Windows Graphics Capture**: removed the intermediate copy texture; the frame texture is
  copied straight into the staging texture (one less GPU texture + copy per frame).
- **Replay worker** reuses one `pcm_f32` scratch buffer per frame instead of allocating it from
  `next_chunk` every frame. (The converted `pcm16` chunk is moved into the buffer as the
  frame's paired audio and is not reused - wording corrected in 0.1.4.)

### Added
- `ReplayBuffer::with_memory` (shared account), `buffered_bytes()` (frames + audio),
  `frame_bytes()`, `audio_bytes()`, `shared_accounted_bytes()`; `ReplayDrain::accounted_bytes()`.
- `ReplayMemory` with `budget()`, `accounted()`, `peak()`, `evicted()`, `charge()`, `release()`.
- Self-test output now reports `shared_accounted`, `budget` and `replay_memory_after_save`.
- Unit tests: replay accounting/ownership (5 tests), replay memory helper (2 tests), crop
  bounds (1 test).
- Docs: `docs/memory-optimisation.md` and `docs/memory-benchmarks.md`.

### Trade-off
- With a 96 MiB budget the effective replay window is shorter at high resolutions and
  high-entropy content (measured on synthetic worst-case frames: 7.6 s vs 15.3 s at 1080p,
  4.3 s vs 8.7 s at 1440p, 1.9 s vs 3.9 s at 4K). The configured replay duration is unchanged;
  the budget only evicts the oldest pairs when exceeded. Typical content compresses much better.

## [0.1.2] - Replay allocation efficiency

### Changed
- Replay-buffer draining transfers ownership of the existing frame/audio `VecDeque` allocations into the save job instead of collecting their contents into new `Vec`s. This avoids retaining old queue backing allocations in the live replay worker while a clip is encoded, and avoids copying queue elements during F8.
- Replay audio encoding reuses one scratch PCM vector across chunks instead of allocating and cloning a fresh vector for every audio sample. Sample values, padding, timestamps and encoder settings are unchanged.
- Removed the unnecessary `Clone` implementation from `BufferedFrame` to prevent accidental deep copies of compressed frame payloads.

### Quality and behavior preserved
- Replay remains at 15 fps; JPEG encoding quality, captured dimensions, video bitrate, audio sample rate, PCM values, and Media Foundation encoder configuration are unchanged.
- The 192 MiB compressed-frame budget is unchanged. No shorter replay duration or lower-quality capture settings were introduced.

### Benchmarks and tests
- Added a reproducible release-mode allocation benchmark (`cargo bench --bench replay_memory`) for queue draining and PCM chunk preparation, using the same helpers as production code.
- Added unit tests for queue ownership transfer, audio sample preservation/zero-padding, frame/audio pairing, and duration/FPS metadata.
- Windows CI runs `cargo test --locked` and the replay allocation benchmark on pushes and pull requests.
- The benchmark isolates allocator traffic; it does not claim lower baseline process RAM or RSS.


## [0.1.1] - Capture and storage reliability

Fixes merged from the `fix/capture-reliability` branch.

### Fixed

- **Replay buffer target switching**: the replay buffer now starts a fresh segment when either the
  foreground window handle *or* the window title changes. Previously both fields had to change,
  so switching to a new browser tab/page (same window, new title) or to another window with the
  same title could leave the replay buffer attached to a stale capture, and F8 could save footage
  from the wrong target or from before the switch.
- **Multi-monitor capture origins**: Desktop Duplication now records the selected DXGI output's
  actual desktop origin (`desktop_origin`) and crops replay frames relative to it, so capture
  works correctly when the target monitor is positioned left of or above the primary display
  (negative desktop coordinates). Applies to both `ReplayCapture` constructors.
- **GDI fallback on negative coordinates**: the GDI BitBlt fallback now keeps negative
  screen-space origins instead of clamping them to zero, which previously captured the wrong
  screen region on multi-monitor layouts with a monitor left of / above the primary.
- **Recoverable metadata/index writes**: JSON and index writes (`atomic_write` in
  `src/library.rs`) now use unique sibling temporary files (`create_new`, fsync) so concurrent
  writes can no longer truncate each other's temp file. On Windows, where rename cannot replace
  an existing file, the previous file is moved aside as a backup, the new file is installed, and
  the backup is restored if installing fails — instead of deleting the old settings/index first
  and risking data loss.
- **Strict self-test exit code**: `--self-test` now collects required-check failures (screenshot,
  live recording, live-clip player open, replay buffer save, replay-clip player open/seek),
  prints a `self_test=FAILED checks=N` summary with each `failure=` line, writes the full
  diagnostics to stderr, and exits with a non-zero code. Previously a failed check could still
  exit 0. Audio endpoints remain diagnostic only (a PC may have no microphone or loopback
  device).

### Validation

- `cargo build --release --offline` and `cargo test --offline` (3/3 tests) pass on Windows 11
  x64 with MSVC.
- `--self-test` passed two consecutive runs (screenshot, 5 s H.264+AAC live clip, microphone +
  system loopback audio, replay buffer/clip save, in-app player playback and seek).
- Multi-monitor origin handling was verified by code review only (the validation machine is a
  single-monitor session).

## [0.1.0] - Initial release

- Native Windows capture companion in Rust: rolling pre-roll replay buffer (F8, JPEG-compressed
  frames + 16-bit PCM audio, 192 MB cap), live recording (F9, H.264/HEVC + AAC, wall-clock
  timestamps, bounded memory via sink-writer throttling), lossless deflate PNG screenshots
  (F10), microphone + WASAPI loopback (system/recipient) audio mixed to 48 kHz stereo AAC,
  in-app Media Foundation + WinMM clip player (play/pause, seek, mute, replay), system tray,
  owner-drawn GDI dashboard, rebindable global hotkeys, automatic per-game/browser/app library
  with storage limit and auto-cleanup, quality presets scaling encoder bitrate, DPI awareness,
  16-px-aligned encode size, unit tests, end-to-end self-test and wiki.
