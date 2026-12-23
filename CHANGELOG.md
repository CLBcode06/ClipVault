## [0.7.0] - Unreleased

### Installer and setup experience
- Replaced the stock wizard presentation with a ClipVault-branded four-step interface: Welcome, Options, Install, and Finish.
- Added a persistent dark sidebar with step navigation and version, an editable per-user install path, an optional desktop shortcut, an amber install progress indicator, and a launch-on-finish option.
- Added generated, high-resolution installer UI bitmap assets for the branded logo, cards, buttons, checkboxes and finish artwork; refined the dark background and hover-state colours for consistent rendering.
- Kept the existing Inno Setup installation engine, stable AppId, per-user installation model, update detection, and user-data preservation behaviour.
- Kept the native Inno Setup Cancel button enabled while moving it off-screen on custom pages, restoring its original position on the stock Preparing page. This preserves the normal Windows title-bar close and cancellation path while allowing the custom Exit button to use the native cancel handler.
- Fixed custom Exit and title-bar close handling so Setup can close normally instead of becoming stuck; retained the existing cancellation guard after a completed uninstall.
- Replaced the ambiguous existing-install Yes/No prompt with clearly labelled **Update**, **Delete**, and **Cancel** choices. Update continues with the existing installation; Delete follows the uninstall path; Cancel retains the existing cancel behaviour.
- Preserved the existing uninstall confirmation messaging and explicit reassurance that clips, screenshots, and settings are preserved.
- Kept the existing installation identity and per-user installation model so upgrades continue to target the existing installation.
- Updated the existing-install choice dialog for the Inno Setup 6.7 custom-form API.
- Applied the ClipVault `.ico` to the native application window and system-tray icon, and included `clipvault.ico` alongside the installed executable so the app can load its branded icon when launched.

### Planned for this release
- Complete custom installer pages, progress and result notifications.
- Improve update, repair, uninstall, and portable-install detection flows.
- Add the in-app GitHub Releases updater with SHA-256 verification and separate stable/beta channels.
- Continue UI/UX polish across navigation, clip library, player, settings, onboarding, and notifications.

# Changelog

## [0.6.2] - 2026-12-22

### Preview clips
- Restore muted, automatic clip-card hover previews using the saved MP4 clip as the playback source. Preview opening is debounced and Media Foundation initialisation runs on a background worker so the dashboard window thread is not blocked.
- Reuse the existing **Hover preview FPS** setting (10/15/30 FPS) and the silent video-only player; preview playback does not open an audio device or play clip audio.
- Use the same MP4 playback path for clips produced by the native H.264/AAC MP4 writer and the Media Foundation fallback, without re-encoding or creating duplicate preview video files.
- Keep preview frames and player state in memory only. No preview files are added to the library or Temp folder, so storage accounting and automatic cleanup continue to apply only to actual captures and existing temporary recording/replay files.
- Cancel stale hover requests when the pointer leaves a card, another card is hovered, the preview modal opens, or Settings is selected. Failed preview opens are logged and are not repeatedly retried until the hover target changes.

### Validation status
- Windows GitHub Actions run 51151302104 passed on commit `4a56d3523cf2835909072bfc24018b90ff24ea6b`: formatting, Clippy (warnings denied), unit tests, all-targets build, CPU scaler benchmark, dependency audit, optimized Windows executable, portable ZIP + checksum, and Inno Setup installer + checksum packaging all succeeded. The advisory coverage job also succeeded.
- The workflow uploaded separate `ClipVault-installer-win64` and `ClipVault-portable-win64` artifacts. Manual Windows testing by the developer confirmed the restored clip-card hover previews work. The portable ZIP and installer EXE (with their SHA-256 checksums) are published as permanent GitHub Release assets.

## [0.6.1] - 2026-12-22

### Windows installer improvements
- Keep the stable Inno Setup application ID and previous install directory so updates replace the existing per-user installation in place.
- When an existing ClipVault installation is detected, show a maintenance choice for **Update ClipVault** or **Uninstall ClipVault**. Fresh installs retain the normal setup wizard.
- The uninstall choice launches the registered uninstaller and waits for it to finish. After successful removal, Setup exits rather than continuing into an incomplete installation; it only attempts to remove the application directory when it is empty.
- Register the application uninstaller and provide an **Uninstall ClipVault** Start Menu entry, alongside the standard Windows Installed Apps / Apps & features entry.
- Prevent concurrent installer instances with a setup mutex and close ClipVault before replacing installed application files.
- Keep clips, screenshots, settings, library indexes and logs outside the application install directory. The installer does not intentionally remove user data during upgrades or uninstall.
- Keep the installer per-user and x64; no administrator elevation is required.

### Download trust and signing
- Authenticode signing is optional for CI/release builds when publisher certificate secrets are configured; builds without those secrets are unsigned.
- When signing is configured, the workflow signs `ClipVault.exe` (SHA-256 with an RFC 3161 timestamp). The Setup installer `.exe` itself is not signed by the workflow. SHA-256 checksums are generated for the resulting release artifacts.
- Document browser reputation warnings, signature/checksum verification and false-positive reporting. Signing improves provenance but cannot guarantee immediate browser reputation.

### Validation status
- The Windows CI workflow compiles the installer and checks its versioned output and SHA-256 checksum.
- Manual Windows testing confirmed fresh installation, in-place upgrade from v0.6.0, the Update and Uninstall maintenance choices, uninstall from Windows Installed Apps and the Start Menu, and that user data remains intact after uninstall.

## [0.6.0] - 2026-12-21

ClipVault **0.6.0** is a significant release that overhauls the clipping pipeline. It incorporates the complete `feature/instant-mp4-writer` development line since v0.5.0 (including the interim v0.5.1 fixes) and replaces the normal encoded-replay F8 save path with a native MP4 writer. The historical 0.5.1 release notes are retained below.

### Major architectural changes
- **Direct native MP4 generation for encoded replay clips.** The normal F8 save path for the continuous encoded H.264/AAC replay ring now drains already-encoded samples and writes a conventional, non-fragmented MP4 directly with ClipVault's own MP4 writer. The previous Media Foundation sink-writer remux is no longer the primary path; it remains as an automatic fallback if the direct writer declines the stream. This removes an unnecessary remux pass and makes F8 saves more direct. The JPEG + PCM replay buffer and its Media Foundation re-encode path remain available when the continuous encoded ring is not selected or cannot start.
- **New native MP4 writer (`src/mp4_writer.rs`).** A self-contained ISO BMFF writer builds `ftyp`, `moov` and `mdat`, converts H.264 Annex-B data into length-prefixed AVC samples, constructs `avcC`, handles AAC AudioSpecificConfig and audio tracks, and generates video/audio sample tables, timestamps, edit lists and track metadata. It writes to a temporary file and atomically replaces the destination, and it fails closed with bounds checks and validation tests for malformed or oversized inputs.
- **More work moved off the UI thread.** Background snapshot refresh, UI polling/tick work, startup target discovery, F8 preparation, F8 save/finalization, F9 startup, screenshot capture, settings/library mutations, the COM STA folder picker, WinRT capture-capability probing and file logging now run on dedicated workers or threads. The UI consumes snapshots and presents frames instead of blocking on engine locks, Media Foundation, shell dialogs or disk writes.
- **Replay preflight and stability architecture.** Replay startup verifies the target and acquires a first frame before creating audio/encoders, debounces foreground/size changes for 5 seconds, backs off after capture failures, stops when a captured game window is destroyed, and preserves the previous game buffer across short alt-tabs with a 15-second grace period while capture and audio are paused.

### Clipping and replay pipeline
- **Encoded F8 path:** the encoded replay ring drains a bounded snapshot of the configured replay window, backs the start up to the nearest preceding IDR keyframe, keeps one leading AAC packet so the AAC decoder's overlap is preserved, and excludes older keyframe groups retained as eviction slack. The live ring stays intact if the shared memory account cannot reserve the copy; an empty MP4 is never written.
- **Direct writer first, Media Foundation fallback second:** F8 attempts the native MP4 writer first. If it returns an error, ClipVault removes the partial output, logs the reason and falls back to the Media Foundation mux path. Both paths report progress during saving; the dashboard shows a "Saving clip… N%" progress bar and progress is preserved across duplicate F8 presses. The save gate and detached-save resources are released through RAII guards on every exit path.
- **Continuous encoded ring fallback behavior:** the ring prefers hardware H.264 but now probes and accepts software H.264 at startup and on target changes, with a higher-CPU warning/status. H.265 selection still uses the JPEG + PCM ring and asks the F8 save encoder to prefer HEVC with H.264 fallback; there is no continuous HEVC ring. Resize replacement and encoder recovery still require a hardware encoder and stop replay with a clear status if none is available.
- **JPEG + PCM path retained:** when the continuous encoded ring is unavailable, H.265 is selected or encoded initialization fails, frames are JPEG-compressed on a bounded worker and paired with PCM audio, then re-encoded on F8. The existing capture and fallback behaviour is preserved.
- **Replay target handling and diagnostics:** browsers are classified as non-game targets; ClipVault never captures itself; Windows shell/system surfaces (Desktop, Search, Start, shell hosts etc.) are rejected even with **Clip on any target** enabled. **Mark as game** on the Home target card persists a custom executable rule matched by executable name. F8 rejections now report the specific reason, replay pauses/F9 overrides discard audio, target changes recreate both video and audio encoders and clear the ring, and encoded worker health/lock/first-frame diagnostics are logged.
- **Settings schema v7:** game-only F8 clipping is the default, and upgrading clears a previously enabled **Clip on any target** preference once so users explicitly opt back in from Settings. Schema v6 migrates older installations to Windows Graphics Capture as the preferred direct capture path; existing explicit choices are preserved from schema 6 onward. Saving settings that affect the replay pipeline stops the old buffer so it is rebuilt with the new values.

### MP4 generation and encoding
- **Container layout:** the native writer emits `ftyp` followed by `moov` and `mdat` with a 10 MHz media timescale and 1 kHz movie timescale. Video and audio samples are sorted by presentation timestamp and interleaved in `mdat`.
- **H.264 handling:** accepts Annex-B 3- or 4-byte start codes or existing 4-byte length prefixes, converts samples to 4-byte length-prefixed AVC, builds `avcC` from an existing configuration record or from SPS/PPS in the sequence header/first IDR sample, and recovers SPS/PPS from the first IDR when the Media Foundation sequence header is empty.
- **AAC handling:** accepts a raw 2-byte AudioSpecificConfig or a Media Foundation user-data blob with its WAVEFORMATEX/WAVEINFO prefix, validates AAC-LC 48 kHz stereo configuration and packet sizes, and writes the `mp4a`/`esds` audio track and metadata when audio is present.
- **Tables and metadata:** writes `stsd`, run-length-coalesced `stts`, `stsc`, `stsz`, `stco` and video `stss` tables, per-track duration/time metadata, handler names and edit lists when a track's first timestamp is non-zero. Track IDs, movie/track durations and `next_track_ID` are derived from the actual tracks written.
- **Fail-closed validation and atomic output:** rejects non-H.264 codec labels, streams without an initial keyframe, reordered/duplicate/zero timestamps, oversized boxes or 4 GiB size/offset overflows, and invalid AAC configuration. Output is written to a `.mp4-writing` temporary file, flushed and synced, then renamed over the destination; partial files are removed on failure.
- **Media Foundation encoder/mux improvements:** disables sink-writer throttling only for replay encodes and the replay mux path, writes `moov` before `mdat` and interleaves audio/video samples in the fallback mux, reports sample-write progress, and logs encoder activation/first-frame/finalization diagnostics. Encoder setup now probes all hardware and software H.264 candidates with synthetic priming frames, shuts down failed Media Foundation activations, requests a roughly one-second GOP through `ICodecAPI`, matches hybrid/Quick Sync encoders to the capture GPU device instead of blindly binding an unrelated NVIDIA adapter, and reports undersized skipped frames.

### Audio and synchronization
- **Replay audio interval timing:** both replay loops now timestamp each audio interval after capture returns, so slow grabs/stalls are included in the matching interval. Audio chunk sizing is based on elapsed capture time (`frames_for_elapsed_us`) and is independent of video FPS, clamped to a ten-second recovery bound.
- **Timestamp alignment:** encoded replay timestamps video on the capture clock and places each audio chunk at the interval start by subtracting its actual PCM duration; JPEG replay uses capture-clock PTS for both fixed and unlimited paths; replay pauses are excluded from the replay clock and the first interval starts from the replay clock origin. These changes address the earlier first-chunk overlap window, but see the validation caveat below.
- **Buffer and allocation reuse:** WASAPI packet conversion scratch, resampler FIFOs/queues, mixer output and consumer PCM buffers retain capacity; resampler/mixed queues trim on complete stereo-frame boundaries; `next_chunk_into` reuses caller buffers and zero-pads underruns; paused replay discards audio without allocating PCM vectors.
- **JPEG and replay memory reuse:** the JPEG replay buffer retains a reusable BGRA-to-BGR conversion scratch buffer and recycles one compressed JPEG output allocation after eviction; these reusable buffers sit outside the accounted replay payload budget.
- **Replay memory diagnostics:** debug builds detect release calls larger than the outstanding reservation, helping catch double-release/accounting bugs; release builds keep saturating behavior. Settings replay-window warnings now use the active encoded bitrate plus the 192 kbps AAC rate when the encoded ring is running, and retain the high-detail JPEG + PCM estimate for the fallback path.
- **Validation caveat:** these timing changes are covered by synthetic/unit tests, but real-game audio/video synchronization still requires validation across representative hardware and 60/144 FPS workloads (issue #37). 0.6.0 does not claim that every real-world A/V sync problem is definitively resolved.

### Player and decoder fixes
- **Diagonal black-and-white decoder corruption fix:** F8 clips that played correctly in Windows Media Player could show diagonal black/white artefacts in ClipVault's built-in player. RGB32 decoding now uses Media Foundation's `IMF2DBuffer::Lock2D` when available, reading the actual scanline-zero pointer and **signed pitch** from the decoder surface instead of assuming the flattened contiguous buffer's stride metadata always describes the real row layout. The contiguous-buffer fallback is retained, now with checked row arithmetic and handling for negative/bottom-up stride.
- **Player architecture and presentation:** decoding, conversion and snapshot publication run on a dedicated `clipvault-player-decode` worker; the UI reads shared frame snapshots and presents new frames directly with `StretchDIBits` using `COLORONCOLOR`. Player frame notifications are coalesced and acknowledged to keep the UI responsive; the decoder reads ahead, skips superseded overdue frames, exposes source FPS and logs playback/GDI diagnostics.
- **Playback audio path:** a dedicated `clipvault-audio-play` thread queues bounded WinMM `waveOut` blocks (about four blocks / under 85 ms application-side buffering), requests 1 ms timer resolution only during audible playback, resynchronizes on play/seek/unmute, freezes the media clock while seeking, and silently opens video-only previews with no audio device. These playback-side changes are not evidence that F8 recording-side sync is proven correct.
- **Hover previews:** automatic hover-video decoding is disabled in this build because it opened a second Media Foundation reader during dashboard/replay startup and contributed to stalls. Poster/thumbnail decoding remains available, and the persisted **Hover preview FPS** setting is retained for compatibility.

### Capture and performance improvements
- **Capture backend behavior:** Windows Graphics Capture is preferred, with DXGI Desktop Duplication and GDI BitBlt fallbacks; DXGI duplication is no longer created when WGC is active. WGC initializes a COM MTA on the replay worker, sizes its frame pool from the actual `GraphicsCaptureItem` content size (even-rounded), waits up to 2 seconds for the first frame, and reuses readback allocations and recycled frame buffers.
- **Bounded GPU readback:** D3D11 staging maps use `D3D11_MAP_FLAG_DO_NOT_WAIT` with a retry loop capped at 500 ms so a stalled graphics driver cannot block capture indefinitely.
- **GPU selection and encoder binding:** automatic capture GPU selection prefers a non-software adapter with at least 1 GiB VRAM, falls back to the target monitor's DXGI adapter, and exposes the active capture device to the replay encoder so hardware encoding is bound to the capture GPU. Explicit GPU settings and Quick Sync/NVIDIA adapter handling were hardened.
- **CPU scaler:** bilinear scaling uses f32 interpolation with precomputed horizontal/vertical coordinate maps instead of per-pixel f64 arithmetic. Resolution presets always fit and letterbox into exact preset dimensions; Native preserves source dimensions with odd sizes padded up to even (replacing the previous 16-pixel alignment that could crop 1080p to 1072 or crop odd frames). The legacy scaling setting remains for settings compatibility only.
- **Scaler benchmark:** added `benches/scaler.rs` and a Windows CI step measuring CPU `render_frame` latency and throughput for 1080p, 1440p and 4K from a 1920×1080 source. GPU scaling remains unimplemented, and the benchmark measures only the scaler, not capture, encoding, memory or end-to-end gameplay.

### UI and usability
- **Dashboard responsiveness:** background snapshot/poll workers keep engine locks and snapshot construction off the window thread; settings saves, library actions, **Mark as game**, catalog reset and library-root restore run asynchronously with busy handling and completion toasts; screenshots and F8/F9 startup report progress without freezing the dashboard.
- **Replay save feedback:** Home shows a live save-progress bar while an encoded F8 clip is being written/finalized, and F8/F9 failure statuses provide specific reasons (replay still filling, insufficient footage, memory pressure, ineligible/system target, capture unavailable, etc.).
- **Target card and settings clarity:** uncatalogued foreground apps expose **Mark as game**; shows the active F8 buffering/encoding mode and target rejection reasons; explains that resolution presets always fit/letterbox and Native preserves odd-padded source dimensions; settings schema v7 migration clarifies **Clip on any target** defaults.
- **Inherited v0.5.1 usability work:** the branch also includes independent F8/F9 rates and resolutions, separate `CaptureLibrary\Videos` and `CaptureLibrary\Screenshots` trees with legacy `Captures` indexing, **Restore** for the library root, per-user **Start with Windows** registration, configurable **Close to system tray** / **Confirm exit while recording**, settings profile export/import, interrupted-recording recovery and rebindable hotkeys.
- **Player and screenshot previews:** direct player frame presentation avoids full dashboard repaints; screenshot previews render at viewer resolution; clip posters/thumbnails remain asynchronously decoded while automatic hover video preview is disabled.

### Bug fixes
- **Replay safety and error handling (v0.5.1 line):** removed F8 save panics from buffer check-then-expect races (#39); replay video/audio encode failures, recovery and target-change reconfiguration failures are logged, hardware encoders attempt recovery, and unrecoverable failures stop replay with a visible status (#38); target changes reset encoders and timelines even when dimensions match (#49); null Media Foundation buffer pointers are checked before slice creation; F8 keeps the buffer lock through readiness/drain and releases the gate on every exit.
- **Resolution and H.265 fixes (v0.5.1 line):** presets apply regardless of the legacy scaling setting with letterboxing (#40); 1080p encodes at exactly 1920×1080 and odd Native dimensions are padded instead of cropped (#44); selecting H.265 uses the JPEG ring and prefers HEVC at save with documented H.264 fallback (#47).
- **0.6.0 stability fixes:** corrected F9 self-test start/stop/new-clip sequence; stopped replay when the target window is destroyed; added first-frame fail-safe and retry backoff to prevent restart loops; fixed low-memory encoded drain to keep the live ring and avoid empty MP4 output; fixed replay target misclassification (ClipVault itself, Windows shell surfaces, browsers, custom rules); fixed WGC/COM startup and hybrid-GPU encoder binding issues; fixed failed MFT activation cleanup; fixed oversized/invalid AAC and sample metadata handling in the MP4 writer; fixed the player diagonal-corruption rendering bug.
- **Open or partially addressed issues:** #37 (real-game replay A/V sync validation) remains open despite the timing/alignment improvements; #48's **Mark as game** action, 15-second grace period and game-only upgrade default are implemented, but there is no first-run target-policy prompt (the option is in Settings and on the Home target card), and unknown games remain gated until marked or **Clip on any target** is enabled.

### Testing and diagnostics
- **F9 self-test corrected:** the automated live-recording check now records a baseline clip count, starts F9, waits up to 10 seconds for recording startup, records for two seconds, sends the second F9 toggle to stop, and waits up to 25 seconds for recording to stop and a **newly saved** clip count to increase, so an older clip can no longer be accepted as proof of a new recording.
- **Other self-test changes:** reports the selected H.264 encoder name and `hardware`/`software` acceleration, compares F8 replay duration against the elapsed wall-clock fill interval (tolerance 1 second), waits for the replay buffer to reach the tested fill threshold, prints encoded/JPEG replay buffer state and memory accounting, tests screenshot, audio endpoint probes/mix and in-app player open/play/seek, and returns a clear failure summary with a non-zero exit when checks fail. It still depends on a real Windows desktop, capture hardware and audio devices and does not probe H.265/HEVC.
- **Unit test coverage added:** native MP4 writer box/sample/AVCC/AAC/edit-list/offset/metadata tests including validation with the library MP4 metadata parser; bounded encoded snapshot/drain/keyframe/audio-boundary/low-memory tests; encoder dimension alignment and 1080p regression tests; H.264 SPS/PPS recovery tests; audio chunk sizing/storage reuse/FIFO-bound tests; replay memory over-release and adaptive budget/warning tests; schema v5/v6/v7 migration tests; replay target gate/browser/system-surface tests; JPEG scratch/recycling tests; capture crop/pool/readback/odd-native padding tests.
- **Benchmarks and diagnostics:** `cargo bench --bench scaler` added to Windows CI; replay allocation benchmark retained. Logging now uses a background writer thread with a bounded queue and ~1 MB rotation (dropping lines rather than blocking callers if the queue fills; panic reports still write synchronously with a fallback path). Added structured diagnostics for startup stages, background UI polls, capture preflight/backend/GPU selection, WGC startup, replay pause/resume/lock waits, encoder priming/output health, F8/F9 timings, library recovery warnings (deduplicated per path) and player GDI/audio timing.

### Build, packaging and release infrastructure
- **Version consistency:** `Cargo.toml`, `Cargo.lock`, `setup/ClipVault.iss`, README, CHANGELOG and release workflows identify version **0.6.0**. No new crate dependencies were added; `Cargo.lock` changed only for the package version.
- **Separate downloads:** releases publish `ClipVault-0.6.0-win64.zip` (portable) with `ClipVault-0.6.0-win64.zip.sha256`, and `ClipVault-0.6.0-Setup-x64.exe` (per-user Inno Setup installer) with `ClipVault-0.6.0-Setup-x64.exe.sha256`. The installer is never bundled inside the portable ZIP; the portable ZIP contains `ClipVault.exe`, README, CHANGELOG, LICENSE and `SHA256SUMS.txt`. The installer is built from the existing Inno Setup configuration and writes to `dist\`.
- **CI changes:** `rust-tests.yml` is check-only formatting, Clippy with warnings denied, unit tests, all-targets build, scaler benchmark, `cargo audit`, optimized release build, portable ZIP/checksum packaging, Inno Setup installer/checksum packaging and separate workflow artifacts; `workflow_dispatch` and `pull_request`/push triggers are supported. `release-build.yml` validates tag `v<cargo version>`, builds/signs-if-configured, packages both distributions separately, smoke-tests `--version`, and on `v*` tags publishes the portable ZIP, installer EXE and both `.sha256` files to the GitHub Release with `contents: write` and generated release notes.
- **Code-signing transparency:** no signing certificate secrets are configured by default; the v0.6.0 release binaries are expected to be unsigned unless `WINDOWS_CERTIFICATE_BASE64` and `WINDOWS_CERTIFICATE_PASSWORD` are provided. The workflow signs only the application executable when secrets exist; the Setup `.exe` wrapper itself is not Authenticode-signed by the workflow even when the embedded executable is signed. Unsigned builds can trigger SmartScreen or Defender warnings; verify both SHA-256 checksum files and `Get-AuthenticodeSignature`.

### Documentation and security
- Updated README, CHANGELOG, CONTRIBUTING, PRIVACY, SECURITY, `docs/WINDOWS_RELEASE_TRUST.md`, memory notes and wiki pages to describe the direct MP4 pipeline, Media Foundation fallback, JPEG + PCM path, player `Lock2D` fix, capture/scaler work, schema v7 migration, corrected self-test, disabled automatic hover preview and unsigned-release guidance. Stale claims about the old remux-only pipeline, a first-run target prompt, an unfixed F9 self-test and v0.5.1 download names were corrected.
- `SECURITY.md` documents private vulnerability reporting, release-integrity verification, optional signing and dependency/release auditing; `PRIVACY.md` and the issue template reflect the default Videos Known Folder layout and diagnostics location. The bug report template points at the current log path.
- No runtime network access, telemetry, analytics, accounts or uploads were added. `cargo audit` runs in Windows CI against the RustSec advisory database as a point-in-time check; it is not a guarantee that dependencies are vulnerability-free.

### Known limitations and outstanding validation
- **Real-world gameplay validation is still required**, especially audio/video synchronization across different hardware and 60/144 FPS workloads (issue #37). CI and synthetic tests are not a substitute for real-device gameplay testing; the player's playback-side fixes do not prove F8 capture-side sync is correct.
- The native direct MP4 writer deliberately supports the exact stream shapes produced by ClipVault's continuous H.264/AAC ring (H.264 video, optional AAC-LC 48 kHz stereo, monotonically ordered timestamps, 32-bit sizes/offsets, no B-frame reordering). Unsupported streams fail closed to the Media Foundation mux fallback. The fallback may omit audio when Media Foundation provides no AAC user data.
- Continuous encoded replay accepts software H.264 at startup/target change with a higher-CPU warning, but resize/recovery replacements still require hardware H.264 and stop replay otherwise. H.265 remains JPEG-buffered and re-encoded, with no continuous HEVC ring.
- Automatic hover-video preview decoding is disabled in 0.6.0 (the FPS setting is retained); poster/thumbnail decoding remains active. Restored in 0.6.2: clip-card hover previews again decode the saved MP4 silently on a background worker.
- There is no first-run **Clip on any target** prompt; schema v7 resets the setting to Off once on upgrade, and Windows system surfaces are always rejected. Uncatalogued games must be marked with **Mark as game** or clipped with **Clip on any target** enabled.
- The adaptive replay budget is a payload cap, not a total process RAM limit; high-resolution/high-entropy content can hold a shorter window than configured. No new end-to-end process memory benchmark is claimed for 0.6.0; the scaler benchmark covers only CPU `render_frame`, and GPU scaling is not implemented.
- Windows 10/11 x64 is the only supported target. Exclusive fullscreen, DRM-protected content, anti-cheat combinations, GPU vendor/driver variations and extended sessions have not been exhaustively validated. `--self-test` requires a real desktop session, capture devices and audio endpoints; do not treat a failed self-test in an unsupported/headless environment as proof that manual recording is broken.

## [0.5.1] - 2026-12-21

### Added
- **Background clip player decoder:** video decoding, audio decoding, conversion and snapshot publication now run on a dedicated `clipvault-player-decode` worker thread. The UI thread reads the latest snapshot and presents frames without blocking on Media Foundation.
- **Bounded playback audio path:** the built-in player queues small PCM blocks on a dedicated `clipvault-audio-play` thread (WinMM `waveOut`), caps application-side audio buffering at roughly four blocks / under 85 ms, resynchronises on play/seek/unmute, freezes the media clock while seeking, and requests 1 ms Windows timer resolution only while audible playback is active. These are playback-side changes and are not counted as proof that F8 recording-side A/V synchronisation is resolved.
- **Direct player frame presentation:** newly decoded frames notify the window and are presented directly with `StretchDIBits` using `COLORONCOLOR` instead of rebuilding the whole dashboard for every video frame. Hover previews are silent, open video-only with no audio device, and honour the configured 10/15/30 FPS preview cadence.
- **Non-blocking startup paths:** replay-buffer initialisation and F9 recording startup run on background threads with atomic busy guards; the library folder picker runs on its own COM STA thread so modal shell dialogs no longer block the UI.
- **Replay target controls:** the Home target card now has **Mark as game** for uncatalogued executables, browsers are classified as non-game targets for default F8 gating, and a 15-second grace period preserves the previous game buffer across brief alt-tabs while pausing replay capture and audio.
- **H.265 preference for F8:** selecting **Encoder: H.265** uses the JPEG + PCM replay ring and asks the save encoder to prefer HEVC, falling back to H.264 only when HEVC is unavailable. Settings shows whether F8 is buffering JPEG or continuous H.264 and what the save path prefers.
- **Separate release artifacts and checksums:** the release workflow uploads the portable ZIP plus `.zip.sha256` and the installer EXE plus `.exe.sha256` as separate workflow artifacts. The installer script default and all release documentation now identify version 0.5.1.

### Improved
- **Replay timing:** both replay loops use capture-clock timestamps and audio chunks sized from elapsed capture time rather than the nominal frame rate; the encoded loop paces from the start of the capture/encode cycle and resets both encoders and the ring on target changes. Queued JPEG frames are invalidated across target changes and pauses. See the known limitation below: issue #37 remains open.
- **Replay error handling and save safety:** encoder failures are logged, failed encoder state is dropped, hardware encoders attempt recovery, and unrecoverable failures stop replay with a visible status instead of stalling silently. F8 saves keep the replay-buffer lock through readiness and drain and release the save gate on every exit.
- **Resolution controls and exact dimensions:** resolution presets now always apply independently of the legacy scaling setting, fit/letterbox into the exact preset size, and Native pads odd dimensions to even instead of cropping. A 1920x1080 encode regression test checks the actual Media Foundation output dimensions. `FrameOutput::apply` now applies native even-dimension padding instead of returning odd frames unchanged.
- **Settings changes apply to replay:** saving settings that affect the replay pipeline restarts the replay buffer with the new values.
- **F8 status and diagnostics:** Settings and logs report the replay encoder/ring path, encoder recovery, and built-in player presentation/audio diagnostics.
- **Documentation and release metadata:** README, wiki, release trust notes, privacy statement, issue template, and installer metadata were refreshed for 0.5.1; CI now checks formatting instead of silently rewriting source on the runner.

### Fixed
- **F8 save panic race (#39):** removed the check-then-`expect` buffer races on both replay save paths; saves return a clear status if the buffer stopped first.
- **Swallowed replay encoder errors (#38):** video/audio encode failures, target-change reconfiguration failures, and resize failures are now logged and stop or recover replay deterministically.
- **Resolution presets ignored with Scaling: Native (#40):** presets apply automatically with letterboxing/pillarboxing and the obsolete scaling UI control was removed while retaining settings-file migration.
- **1080p cropped to 1920x1072 / odd sizes cropped (#44):** encoder dimensions keep exact even sizes, 1080p encodes at 1920x1080, and odd native frames are padded instead of cropped.
- **F8 H.265 selection ignored (#47):** F8 now prefers HEVC when H.265 is selected by using the JPEG buffer path, with documented H.264 fallback.
- **Target-change encoder timeline (#49):** target changes unconditionally recreate both video and audio encoders, clear the ring, refresh codec configuration, and reset the audio interval.
- **Built-in player playback stability:** moved decoding and audio output off the UI thread, bounded playback queues, fixed frame-generation tracking and seek/clock placement, and removed the HALFTONE scaling bottleneck.
- **Replay safety hardening from release audit:** Media Foundation frame/audio buffer pointers are checked before creating Rust slices, avoiding undefined behaviour if a reader returns a null locked buffer.

### Performance
- Built-in playback avoids per-frame dashboard repaints, copies only the shared frame handle per paint, uses bulk BGRA conversion and faster GDI `COLORONCOLOR` scaling, and avoids opening audio for silent hover previews. These changes target playback responsiveness and memory traffic; no new full-process benchmark is claimed for 0.5.1.
- Replay startup and F9 startup no longer block the UI thread; the adaptive replay payload budget accounting from 0.5.0 is unchanged.

### Security and dependencies
- No new crate dependencies were added; `Cargo.lock` changed only for the `clipvault` version bump. `cargo audit` was run during release validation against the RustSec advisory database and reported zero advisories for the 27 locked crates at that point in time; this is a point-in-time tool result, not a guarantee that the software is vulnerability-free.
- Release workflow signing remains optional and only happens when both `WINDOWS_CERTIFICATE_BASE64` and `WINDOWS_CERTIFICATE_PASSWORD` are configured. The installer `.exe` itself is not Authenticode-signed by the workflow, and unsigned builds remain possible. Both release artifacts now have published SHA-256 sidecar checksums.
- Unsafe/FFI audit covered the WinMM timer and `waveOut` buffer lifetime changes, COM apartment handling, folder-picker STA result ownership, frame-presentation handles, Media Foundation buffer locking, registry startup command quoting, and the release workflow's secret/permission handling. See the release report for findings and residual supply-chain risks.

### Known limitations
- **Open issue #37 (replay capture A/V synchronisation):** capture-clock timestamps, elapsed-time audio chunking, cycle-based pacing and a wall-clock self-test check were added, but the initial encoded-replay audio chunk is submitted before an elapsed interval and can overlap the next chunk's timestamp, and both replay paths need real-game A/V sync validation at 60/144 FPS. The built-in player's playback sync fixes do not prove F8 recording sync is correct.
- **Open issue #48 (alt-tab and uncatalogued games):** the 15-second grace period and **Mark as game** action are implemented, but there is no first-run prompt about **Clip on any target**, and an uncatalogued game still cannot be clipped by default until the user marks it or enables that setting.
- The continuous encoded replay ring uses hardware H.264 only. H.265 F8 clips use JPEG buffering and prefer HEVC at save time, falling back to H.264 when HEVC is unavailable; there is no continuous HEVC ring.
- The self-test live-recording check starts unlimited-duration F9 recording but still does not issue the stop press itself, so it can time out and leave later replay checks incomplete; a self-test exit 0 is not claimed for 0.5.1.
- The adaptive replay payload budget is a payload cap, not a total process RAM cap; high-resolution/high-entropy footage can hold a shorter window than configured.
- No signing certificate is configured by default; assets are unsigned unless signing secrets are supplied, the Setup EXE itself is not signed by the workflow, and SmartScreen/Defender warnings remain possible. Verify the published SHA-256 sidecars and Authenticode status.
- Windows 10/11 x64 is the only supported target. Exclusive fullscreen, DRM-protected content, anti-cheat combinations, GPU vendor/driver variations and extended gameplay sessions have not been exhaustively validated.

### Validation
- Local Windows validation of this release branch: 102 unit tests passed (including a real 1920x1080 Media Foundation replay encode dimension test and an odd-native frame padding regression test); `cargo fmt --all -- --check`, Clippy with `-D warnings`, all-targets build, and `cargo audit` results are recorded in the release report. GitHub Actions Windows CI results and published artifact hashes are recorded in the release report and release page.

## [0.5.0] - 2026-12-20

### Added
- **Adaptive replay-memory budget:** the replay payload budget uses Windows `GlobalMemoryStatusEx` to choose one eighth of physical RAM, capped at half currently available RAM and clamped to 64 MiB–1 GiB, with a 256 MiB fallback when the query fails. Live replay buffers and in-flight F8 saves share the budget.
- **Per-user Windows installer:** `setup/ClipVault.iss` builds an x64 Inno Setup installer under `%LOCALAPPDATA%\Programs\ClipVault` without administrator rights, with Start Menu and optional desktop shortcuts, upgrade support through a stable AppId, and an option to launch ClipVault after setup. Uninstall leaves user settings and recordings outside the app directory.
- **Start with Windows:** **Start ClipVault with Windows** registers the current executable under the current user's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` key, synchronised on start and when settings are saved.
- **Close and exit behaviour:** **Close to system tray** and **Confirm exit while recording** are configurable. New installations default to close-to-tray off and exit confirmation on; settings from schemas older than v4 migrate to close-to-tray on and exit confirmation on to preserve the old behaviour. Explicit tray Exit remains an exit action.
- **Separate Videos and Screenshots storage:** new captures use separate `CaptureLibrary\Videos\Games\|Other\<game>` and `CaptureLibrary\Screenshots\Games\|Other\<game>` trees. Fresh roots default beneath the Windows Videos Known Folder (`Videos\ClipVault`), respecting folder redirection where the API resolves it.
- **Storage controls:** Settings can change the library root or use **Restore** to return to the default Videos root; root changes are blocked during recording. Existing library roots, legacy `Captures\` content and metadata remain supported without moving or deleting files.
- **Settings schema v4:** existing settings files migrate to version 4 while preserving preferences, including the schema v3 hover-preview FPS (10/15/30).

### Changed
- Replay memory no longer defaults to a fixed 96 MiB ceiling; the adaptive payload budget replaces it. Accounting still bounds replay payloads only (encoded/JPEG video, PCM audio, and an in-flight save drain), not process RAM.
- New installations use the separate Videos/Screenshots structure and resolve the default root through the Windows known-folder API, falling back to `%USERPROFILE%\Videos\ClipVault` if needed. Existing library roots and legacy `Captures\` content remain discoverable and are not moved or deleted by upgrade.
- Saving settings synchronises startup registration, and exiting with an active recording waits for recorder finalisation before the window is destroyed.
- Release packaging now compiles and uploads `ClipVault-<version>-Setup-x64.exe` alongside the portable ZIP and its SHA-256 file. Tag builds require the tag to match `Cargo.toml` and still do not automatically publish a GitHub Release.

### Fixed / reliability
- **Replay buffer drain race:** F8 clip saves hold the buffer-container lock from readiness check through draining, preventing a target/settings transition from removing the buffer between the check and the drain on both JPEG and encoded replay paths.
- **Replay encoder failures:** encoded-replay video and audio encoder errors are logged rather than silently discarded; failed video GOPs are cleared, hardware video and audio encoders attempt recovery, and the ring is cleared when continuity cannot be guaranteed.
- **Replay timing and target switches:** encoded-replay frames and audio use monotonic capture-clock timestamps and pace from the start of each capture/encode cycle; on target switches both replay encoders are recreated and the ring is cleared even when dimensions match. These reduce the conditions tracked in #37, #38, #39, and #49, but those issues remain open pending broader real-world validation.
- **Recording exit finalisation:** stopping a recording on application exit waits for the clip finalisation status rather than exiting as soon as an older clip exists.

### Testing
- Automated validation on the release branch: **96 unit tests passed** and **0 failed**; Rust formatting, Clippy with warnings denied, all-targets Windows build, `cargo audit`, release build, Inno Setup installer compilation, and the executable `--version` smoke test passed in Windows GitHub Actions (https://github.com/CLBcode06/ClipVault/actions/runs/50692154937 and https://github.com/CLBcode06/ClipVault/actions/runs/50692155004).
- Manual installer installation was performed and confirmed working by the user. CI and unit tests do not establish that every GPU, driver, fullscreen, anti-cheat, resolution or long-duration gameplay scenario has been tested.

### Upgrade notes
- Existing users keep their existing library root pointer, settings and recordings during upgrade. Settings migrate to schema v4; unreadable settings files are preserved with a `.corrupt` backup before defaults are used.
- The Windows installer installs per-user and does not require administrator privileges. Re-running it upgrades the same AppId/install location. Uninstall removes application files and shortcuts but leaves user settings and recordings outside the installation directory.
- Legacy `Captures\` content remains discoverable in the library and is not moved or deleted by upgrade. **Restore** changes the root back to the default without deleting recordings in the old root.

### Known limitations
- Windows 10/11 x64 is the supported target. Exclusive fullscreen, DRM-protected content, anti-cheat combinations, GPU vendors/drivers, resolutions and extended gameplay sessions have not been exhaustively validated.
- Adaptive replay memory is a replay payload budget, not a total process RAM limit; high-resolution/high-entropy footage may still produce a shorter replay window than configured under memory pressure.
- The continuous encoded replay path uses hardware H.264; without it ClipVault uses the JPEG + PCM fallback. Replay timestamp/pacing, encoder error handling, stop/save races and target-change timeline reset require careful cross-hardware review; #37, #38, #39 and #49 remain open.
- Microphone and system audio are mixed into one 48 kHz stereo AAC track; separate tracks are not implemented. Trimming/editing and per-game capture profiles are not implemented.
- No publisher signing certificate is configured by default: installer and executable are unsigned unless legitimate release secrets are supplied, and SmartScreen/Defender warnings remain possible. Verify published SHA-256 checksums and use Microsoft's false-positive reporting process when needed.

All notable changes to ClipVault are documented here.

## [0.4.1] - 2026-12-20

### Added
- **Unlimited F9 recording:** F9 now records until you press F9 again to stop and save. It keeps the existing capture, encoder, and low-disk failure handling and streams samples to the MP4 writer instead of buffering the whole session in memory.
- **Expanded F8/F9 frame-rate controls:** F8 and F9 now share **24/30/60/120/144 FPS** presets and a custom **1–512 FPS** range while retaining independent frame-rate, resolution, and F8 replay-window settings.
- **Configurable hover previews:** added a persisted **10/15/30 FPS** setting for muted clip-card hover previews only.

### Changed
- **Settings schema v3:** older settings files are migrated to version 3 and retain their existing options; a new hover-preview FPS preference is persisted.
- **Copy and labels:** recording status and Settings now distinguish the F8 rolling replay window from unlimited-duration F9 recordings.
- **Packaging workflow:** release validation runs on pull requests and release branches as well as tags, and package names derive from the Cargo version.

### Security and release integrity
- Added optional Authenticode signing to the Windows release workflow using the optional `WINDOWS_CERTIFICATE_BASE64` and `WINDOWS_CERTIFICATE_PASSWORD` Actions secrets. Signing is available only when a legitimate publisher certificate is configured; an unsigned build remains the default, and signing does not guarantee that Defender or SmartScreen will never warn.
- Added `docs/WINDOWS_RELEASE_TRUST.md` with release controls and false-positive reporting guidance.

### Fixed
- Corrected legacy settings-migration tests for schema version 3.

### Known limitations
- F8 replay saving can still hit the open encoded-replay issues tracked in #37, #38, #39, and #49.
- The 96 MiB replay payload budget is not a process-RAM cap; high-resolution or high-entropy footage can hold a shorter replay window than the configured clip length.
- Audio remains one mixed 48 kHz stereo AAC track; separate microphone and system-audio tracks, trimming, and per-game profiles are not implemented.
- Windows 10/11 x64 is the supported target. Real gameplay and hardware coverage remains limited to the test machine; extended sessions and every GPU/driver combination should be tested by users.

All notable changes to ClipVault are documented here.

## [0.4.0-beta.1] - 2026-12-20

Release tag: `v0.4.0-beta.1` (pre-release/beta). This beta consolidates the offline gameplay-recorder overhaul merged from PR #61, covering commits through `22538c232794cc0e1c82edb1507ab3746a3c500e`. The user previously tested that merged feature-branch tree as a downloadable build; this release commit adds the version and documentation changes on top of the same code and is tested separately before publication.

### Added
- **Dedicated audio capture worker** (`src/audio.rs`): WASAPI microphone and system-loopback clients are now created, drained, resampled, mixed and released on a `clipvault-audio-capture` worker rather than being polled by the UI/video thread. The worker has a bounded 3-second mixed-audio queue, bounded resampler backlogs, startup priming and explicit shutdown; capture consumers only read already-captured PCM instead of sleeping or polling endpoints.
- **Non-blocking WGC frame polling** (`src/capture.rs`, `src/encoder.rs`): after the first frame, Windows Graphics Capture can return no new compositor frame without blocking the recorder. Fixed-rate capture repeats the last valid frame on the clock tick, while audio continues to advance; Unlimited-style code paths only write fresh frames.
- **Bounded JPEG replay worker** (`src/engine.rs`): JPEG compression and buffer insertion moved off the capture/audio loop to a separate `clipvault-replay-jpeg` worker with a three-frame bounded queue. Generation checks invalidate queued frames on target changes and recording pauses, and capture-cycle timing now starts before capture/audio/JPEG work.
- **Crop-correct screenshot capture** (`src/capture.rs`): the DXGI Desktop Duplication screenshot path uses `capture_png_cropped`, so the requested window rectangle is captured instead of the full desktop. WGC screenshot capture remains the preferred path when available.
- **Clip-card posters and muted hover previews** (`src/ui.rs`, `src/player.rs`): library clip cards load poster frames asynchronously on the thumbnail worker; hovering a clip card starts one muted preview, and `WM_MOUSELEAVE`/`TrackMouseEvent` closes it cleanly when the pointer leaves. Video thumbnails are decoded off the paint path.
- **Viewer-resolution screenshot previews** (`src/ui.rs`): screenshot previews use a separate viewer-sized image cache instead of upscaling the 520×300 gallery thumbnail; cached previews are released when the preview closes.
- **UI refresh cadence controls** (`src/ui.rs`): the UI timer runs at 16 ms for video presentation while slower engine/library polling remains on a 250 ms cadence.

### Fixed
- **Player/preview opening and COM lifetime** (`src/player.rs`): `init_player()` now returns a COM-apartment guard, treats `RPC_E_CHANGED_MODE` as an already-usable apartment without balancing `CoUninitialize`, and reports other initialization failures. This fixes the incorrect HRESULT/API handling that could break Media Foundation playback initialization.
- **Media Foundation path resolution** (`src/player.rs`): clip paths are resolved to absolute/canonical paths, Win32 extended-length prefixes are stripped for local playback, and non-ASCII paths are preserved as UTF-16 for the URL resolver.
- **Video playback scheduling** (`src/player.rs`): future-timestamped video samples are retained in `pending_video_sample` until their presentation time instead of being dropped, preventing skipped video frames during playback; pending samples and seek/decode errors are reset or surfaced correctly.
- **Player error visibility** (`src/ui.rs`): player-open errors now include the underlying Media Foundation error chain so failures are diagnosable.
- **Replay FPS UI and validation** (`src/models.rs`, `src/ui.rs`, `src/capture_mode.rs`): replay F8 settings now default to 15 fps with presets 10/15/30 and custom 1–120 validation; F9 live recording retains presets 24/30/60/120/144 and custom 1–512. Legacy/unavailable Unlimited values fall back rather than being offered in the UI.
- **Capture cleanup scope** (`src/capture.rs`): removed only genuinely unused helpers (`DuplicationCapture::grab`, `capture_png`) while preserving WGC, Desktop Duplication, GDI and fallback behavior; stale WGC frame-pool checks and fixed-rate repeat behavior remain in place.
- **Hover state cleanup** (`src/ui.rs`): mouse-leave tracking prevents stale hover previews/thumbnails after the pointer leaves a clip card.

### Changed
- **Product documentation** (`docs/PRODUCT_DIRECTION.md`, `docs/OVERHAUL_TEST_PLAN.md`): added the offline gameplay-recorder contract, non-goals and Windows acceptance test plan. These documents describe product direction and validation gates; planned features such as minimal trimming and per-game profiles are not implemented by this release.
- **README** rewritten for the beta: current download/CLI instructions, implemented F8/F9 capture and replay behavior, mixed AAC audio, library/storage behavior, tests, and explicit limitations now replace outdated 0.2/0.3 claims.
- Package description and release identity updated for the offline-first gameplay recorder beta.

### Notes and known limitations
- Audio remains **mixed microphone + system loopback in one 48 kHz stereo AAC track**. Separate microphone and system-audio tracks are not implemented.
- Minimal trim/in-point/out-point/export workflow and per-game capture profiles are not implemented. The original source is never overwritten because no trim feature exists yet.
- The continuous encoded replay path requires a hardware H.264 encoder; otherwise the JPEG + PCM replay path is used. The encoded path remains H.264, including when the F8 encoder preference is H.265, and the selected hardware/software encoder name is logged at replay start rather than shown in Settings.
- Ordinary F8 clip saving can still hit the known replay-loop issues tracked in #37 (nominal frame pacing/timestamps), #38 (swallowed encoder errors), #39 (F8 stop/race guard) and #49 (encoder/audio timeline reset on target change); those are not claimed fixed in this beta.
- The 96 MiB replay payload budget is separate from process RAM and covers encoded/JPEG video payload plus audio; high-resolution/high-entropy footage can hold a shorter window than the configured clip length. Resolution presets are applied only with Fit (native-size default), CPU scaling can limit high-resolution Fit capture, and Native bitrate estimation assumes 1080p.
- The app is Windows 10/11 x64 only. Real GPU/driver/gameplay coverage remains limited to the available test machine and automated/self-test checks; exclusive fullscreen, DRM content, anti-cheat behavior and every GPU vendor/resolution were not exhaustively validated.

## [0.3.1] - Hardware encoder detection and capture stability

Compatible fixes for the encoded H.264/AAC replay buffer introduced in 0.3.0.

### Fixed
- **Hardware H.264 detection** (`src/live_encode.rs`): the hardware-first MFT enumeration now
  requests `MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER` instead of `SYNCMFT`, which
  could select Microsoft's software H.264 encoder while labelling it as hardware. The reported
  hardware flag now follows the flags that selected the MFT, and the chosen encoder's friendly
  name and hardware/software status are written to the log. If no hardware encoder is found,
  the continuous encoded replay ring is not started and the JPEG replay path is used.
- **Asynchronous hardware encoder support** (`src/live_encode.rs`): hardware H.264 encoder MFTs
  are unlocked and driven through their `METransformNeedInput` / `METransformHaveOutput` events,
  including output type renegotiation after a stream-change response.
- **Hardware encoder startup probe** (`src/live_encode.rs`): each hardware candidate is
  probe-encoded with synthetic frames before it is selected, and rebuilt cleanly after a
  successful probe. A MFT that activates but then fails during encoding is rejected and
  selection falls through to the next hardware candidate, software fallback, or JPEG replay.
  Asynchronous encoder event waits are bounded so a stalled transform cannot hang startup.
- **Encoded replay ring lifecycle** (`src/engine.rs`): the encoded replay buffer now counts as
  running when syncing the replay buffer with the foreground target, so the UI tick does not
  restart it continuously. The ring's H.264 sequence header is refreshed when a hardware MFT
  emits it after the first stream-change negotiation.
- **WGC frame-size stability** (`src/capture.rs`, `src/game.rs`): replay capture now uses the
  DWM extended frame bounds (excluding invisible resize borders) and discards stale frames from
  an old WGC frame pool until the pool matches the reported content size. Transient size
  mismatches can no longer alternate frames between encoder sizes, recreate the H.264 encoder,
  and clear the replay ring during `--self-test` or normal capture.

### Changed
- **Hardware-only continuous replay ring**: one hardware H.264 Media Foundation encoder per
  replay session. Recreated (and the ring cleared) when the capture target or its size changes.
  When no hardware H.264 encoder is available, the JPEG replay path is used instead of running
  a software encoder continuously in the background.

### Notes
- The saved clip uses the F8 replay mode's bitrate and resolution and AAC audio.
- Replay duration, 48 kHz audio and A/V pairing are unchanged.

## [0.3.0] - Encoded replay buffer

Branch `feat/h264-replay-buffer`. F8 saves faster and the replay buffer uses far less memory
by encoding continuously and only copying finished data when a clip is saved.

### Added
- **Encoded-sample replay ring** (`src/replay_encoded.rs`): H.264 video access units and AAC
  audio are stored instead of JPEG frames. Eviction is keyframe-aligned, so every saved clip
  starts on a decodable IDR frame, and the shared replay memory budget is still enforced.
- **Long-lived H.264/AAC encoders** (`src/live_encode.rs`): one hardware-preferred Media
  Foundation encoder per replay session, with a software fallback. Recreated (and the ring
  cleared) when the capture target or its size changes.
- **Pass-through F8 save**: a clip is remuxed from the encoded ring into an MP4 without any
  decode or re-encode, which is what makes the save nearly instant.
- Hardware H.264 encoder detection; when no encoder is available the proven JPEG replay path
  is used unchanged.

### Notes
- The saved clip uses the F8 replay mode's bitrate and resolution and AAC audio.
- Replay duration, 48 kHz audio and A/V pairing are unchanged.

## [0.2.1] - Idle memory and CPU

Branch `perf/idle-memory`. Reduces RAM and CPU usage while idle without changing recording
quality or the configured replay window.

### Added
- **`Clip on any target` setting** (default off): when off, the F8 replay buffer only runs
  while a game is the foreground target, so nothing is buffered on the desktop or in apps and
  the idle footprint drops sharply. F9 live recording is unaffected. Turn it on to allow
  clipping on anything on screen.
- Replay buffer is paused/restarted automatically as the foreground target changes.
- **Draggable scrollbar** in Settings (and the library view): grab the thumb or click the
  track to scroll, with a vertical-resize cursor over it.
- **Smoothed UI shapes**: rounded corners (toggle switches, chips, cards, buttons) are drawn
  with one exact circle for all four corners and anti-aliased against the panel behind them,
  without blurring text. GDI's `RoundRect` rounds corners unevenly on Windows (one corner
  looked rounded while the others were square), so it was replaced with a coverage-based
  rasterizer.

### Fixed
- Deleting a capture no longer closes the application: the confirmation dialog used to
  re-enter the window procedure while the UI state was borrowed, panicking with
  "RefCell already borrowed".
- Settings capture-card height now matches the real rows (the FPS rows with their custom
  field/note were under-counted), so the toggles no longer overlap the Storage card.
- Removed the "Unlimited" frame-rate option from Settings; legacy "unlimited" values fall
  back to the default rate.

### Changed
- Idle footprint on the desktop (no game target) fell from ~82 MB WS / ~74 MB private to
  ~21 MB WS / ~4 MB private with the default setting, and CPU from ~3.8% to ~1.1%.

## [0.2.0] - Independent capture settings

Branch `feat/independent-capture-settings`. F8 (replay clip) and F9 (live recording) can now be
configured separately.

### Added
- **Per-mode capture settings**: `record_fps`, `replay_fps`, `record_resolution`,
  `replay_resolution`, `resolution_scaling` and `bitrate_mode` in `settings.json`, with
  `schema_version` 2. Existing files (no version) are migrated: the old shared `fps` becomes the
  recording rate, the replay keeps its historical 15 fps, resolutions stay native and the old
  `bitrate_mbps` is treated as a custom bitrate.
- **Frame-rate model** (`src/capture_mode.rs`): 24/30/60/120/144 presets, a custom value from
  1 to 512 (validated and clamped), or Unlimited. Unlimited captures as fast as the pipeline
  allows and writes genuine variable-frame-rate MP4 (per-frame timestamps and durations).
- **Resolution presets** 720p/1080p/1440p/4K preserving the source aspect ratio, with
  letterboxing/pillarboxing, plus a **Keep native size** default and a **Fit** option. Scaling
  only happens when Fit and a preset are both chosen; native keeps the capture untouched.
- **Recommended bitrate** derived from resolution, frame rate and the quality preset, with a
  **Custom** option: values outside half..double the recommendation show an amber warning in
  Settings and are still accepted.
- Replay window warning in Settings when the 96 MiB payload budget cannot hold the configured
  clip length at the chosen F8 frame rate and resolution.
- Tests for FPS parsing/boundaries, preset round-trips, recommendation scaling, aspect-ratio
  fitting, frame-output selection, settings migration and defaults, variable-timestamp replay
  timing and the settings round-trip.

### Changed
- The replay buffer window is now `clip length x F8 fps` frames (previously 15 fps), so the
  chosen clip length is honoured regardless of quality; the shared 96 MiB budget remains a hard
  cap and evicts oldest pairs only when it would be exceeded.
- The Settings Capture card is laid out per mode (F8 and F9 rows) instead of one shared FPS row;
  the hero chips show the recording mode's frame rate and the effective bitrate.
- Saved clips and recordings use each mode's own bitrate, resolution and frame rate; the
  replay save path uses the F8 settings and the encoder uses the F8 frame rate for pacing.

## [0.1.6] - Quality, CI and documentation

Branch `chore/quality-ci-docs`. Cleanup only: no behaviour changes, no settings changes.

### Changed
- **Compiler and Clippy warnings at zero** for the binary, tests and benchmark: unused imports
  and bindings, an unreachable match arm, an unused `icon` variable and overwritten
  `last_error` assignments were cleared; Clippy fixes are mechanical (else-if chains,
  redundant casts/conversions, `as_chunks`, `clamp`, `sort_by_key`, `&Path` parameters,
  in-place struct init). `clippy::too_many_arguments` is allowed with a comment on
  immediate-mode drawing and recorder/encoder helpers whose parameters are positional.
- **`cargo fmt`** applied to the whole tree; CI enforces `cargo fmt --check`.
- **Dead code audit** (provably unused items removed): unused `Engine` methods
  (`save_running_settings`, `enforce_storage_now`, `set_favorite_item`, `reset_settings`,
  `pick_root`), the recorder progress channel (`RecorderEvent`, `Mode`), `ReplayCapture::new`,
  `capture_window_still`, `GraphicsDevice` adapter fields (the adapter name/id is now logged
  when the D3D11 device is created), unused `Library` helpers (`require_file`, `alive_path`,
  `rules`, `refresh_media`, `game_rule_by_slug`, `working_path`, `folder_for`, the `Cache`
  scratch dir), unused `models` (`ActionRequest`, `ApiResponse`, `GameRules`), `ClipPlayer`
  path/audio-rate getters, `ReplayBuffer::with_budget`/`seconds_capacity`, `ReplayMemory::reset_peak`,
  and unused UI constants, `Action` variants, paint/text helpers and window toggles. Helpers
  that are only exercised by unit tests are gated with `#[cfg(test)]`.
- **PNG encoder cleanup**: removed the obsolete stored-block/streaming encoders,
  `bgra_to_rgba_in_place` and `encode_placeholder`; only `encode_png_from_bgra_opaque`
  remains. Tests now decode the produced PNG (chunk CRCs, zlib inflate, unfiltering) and
  check the pixels, and cover invalid dimensions.
- **Benchmark** (`benches/replay_memory.rs`): `--runs N` repeats every measurement and reports
  median and min..max timing (allocs/bytes are deterministic), prints environment details
  (OS, arch, profile, CPU count, `rustc`, Windows version) and an after-save retention check;
  the README no longer quotes single runs as precise results.
- **README rewritten**: 96 MiB replay payload budget (the old 192 MiB figure belonged to the
  pre-v0.1.3 frames-only budget), payload RAM vs process RAM separated, "tens of MB for 30 s"
  replaced with the measured payload/window figures, the F8 save time (~31 s software encode
  on the test machine) stated accurately, stale install path and old "What's new in 0.1.1"
  section removed, mojibake repaired (UTF-8).
- **Docs**: `docs/memory-benchmarks.md` benchmark method (repeated runs, median/range,
  environment), `docs/memory-benchmarks.md` and wiki `Performance.md`/`Troubleshooting.md`
  touched up where they disagreed with the code.

### Added
- **CI** (`.github/workflows/rust-tests.yml`): `actions/checkout@v7`, `cargo fmt --check`,
  `cargo clippy --all-targets --all-features --locked -- -D warnings`, `cargo test --locked`,
  `cargo build --locked --all-targets`, `cargo audit`, plus an advisory coverage job
  (`cargo llvm-cov`, non-blocking). `cargo bench` was removed from the push workflow and moved
  to `.github/workflows/bench.yml` (manual dispatch or weekly schedule).
- **Tag workflow** (`.github/workflows/release-build.yml`): on `v*` tags, checks the tag
  against `Cargo.toml`, builds the release exe, packages `ClipVault-<version>-win64.zip` with
  `SHA256SUMS.txt`, a `.sha256` file and uploads them as workflow artifacts. It does **not**
  publish a GitHub Release (release publishing stays a manual, approved step).
- **Tests**: replay eviction keeps each frame paired with its own audio chunk (decoded JPEG
  tag vs audio tag), two buffers sharing one budget never exceed it and release on drop,
  concurrent push/drain on a shared budget, and a drained `ReplayDrain` outliving the live
  buffer while keeping its bytes charged; PNG decode tests (above). 54 tests.
- **Repo files**: `LICENSE` (MIT), `CONTRIBUTING.md`, `PRIVACY.md`, `.github/ISSUE_TEMPLATE/bug_report.md`
  (asks for Windows version, GPU, game, ClipVault version and log file), corrected Cargo
  `description` (no library target).

### Tests (54, `cargo test --offline`)
The 48 tests from v0.1.5 plus the replay pairing/shared-budget/lifetime tests and the PNG
decode/validation tests.

## [0.1.5] - Audio, capture and playback correctness

Branch `fix/audio-capture-correctness`. No new features or settings changes; clip quality,
bitrate, 48 kHz audio and encoder settings are unchanged.

### Fixed
- **WASAPI silent packets stalled audio capture (issue #3)**: a silent loopback packet can have
  a null `pData` with a valid frame count; the old code exited the pump before
  `ReleaseBuffer(frames)`, so the capture queue could stall. Packet handling is now a pure
  `classify_packet`; silent packets push silence and are always released (as is every packet
  with `frames > 0`, including data-less ones that are skipped).
- **24-bit PCM decoded with the wrong byte order (issue #4)**: the sample was built as
  `[0, b0, b1, b2]` (shifted, never negative). It is now little-endian signed with sign
  extension (`((b2 as i8) << 16) | b1 << 8 | b0`, / 8 388 608).
- **WAVE_FORMAT_EXTENSIBLE ignored the SubFormat GUID (issue #5)**: every 32-bit extensible
  stream was treated as IEEE float. `classify_format` now reads the `SubFormat` GUID
  (`KSDATAFORMAT_SUBTYPE_PCM` / `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`) and rejects unsupported
  formats with a clear error instead of guessing; `decode_sample` handles 8/16/24/32-bit int
  and 32/64-bit float, clamping to [-1, 1] and mapping NaN to silence. The
  `PropVariantToStringAlloc` buffer for device names is now freed.
- **Poisoned audio mutex silently dropped the audio track (issue #11)**: the encoder used
  `lock().map(..).unwrap_or(false)` and `if let Ok(pipe)` for the audio pipe, producing a
  video-only clip with no warning. A new `sync::lock` helper recovers poisoned mutexes and logs
  the poison once; the encoder, the replay loop and engine state on the touched paths use it.
- **`crop_bounds` mis-intersected negative origins (issue #8)**: clamping the origin to 0 kept
  the full requested width, so a window partly off the left/top of a negative-origin monitor
  (or spanning monitors) was cropped wider than intended and included wrong pixels. The
  intersection `[cx, cx+cw) x [cy, cy+ch)` is now computed in `i64` (overflow-safe) and rounded
  down to even. The old unit test that encoded the bug was updated.
- **Desktop Duplication frame leaked on cast failure (issue #9)**: `AcquireNextFrame` was
  followed by `ReleaseFrame()` only on the happy path. A `FrameGuard` now releases the acquired
  frame on every exit path (success, error, early return, panic).
- **Panic when the capture thread could not be created (issue #10)**: `start_recording` used
  `.expect("capture thread")`; it now returns `Result<RecorderControl>` and the engine shows
  "Could not start recording: …" in the status bar.
- **WGC frame pool fixed at creation size (issue #12)**: resizing the captured window left the
  pool at the old size. The pool is now recreated (`Direct3D11CaptureFramePool::Recreate`) when
  the frame's content size changes (`pool_size_for` rounds up to even).
- **Desktop Duplication treated every `AcquireNextFrame` error as a timeout (issue #13)**: only
  `DXGI_ERROR_WAIT_TIMEOUT` is retried now; `DXGI_ERROR_ACCESS_LOST` recreates the duplication
  once and retries (desktop switch, mode change, lock screen/UAC); any other error is reported
  immediately with its message.
- **`ClipPlayer::seek_to` ignored `decode_until` errors (issue #7)**: the error is stored in
  `last_error` and drawn over the player; cleared on the next successful seek.

### Added (from the review; no settings changes)
- **Rolling diagnostic log**: `<library>\logs\clipvault.log` (~1 MB, rotated once to
  `clipvault.log.1`). The release build has no console; capture/encoder/audio/settings errors
  and capture-mode fallbacks are now logged by `log::info/warn/error`. Messages are sanitised
  (newlines collapsed, truncated) and contain no audio data or file contents.
- **Panic hook**: writes the panic message, source location and backtrace to the log before
  the `panic = "abort"` runtime terminates the process. Under `--self-test` the log is written
  to `<root>\logs\clipvault.log` as well.
- **Poison-safe lock helper** (`sync::lock` / `sync::lock_named`): applied to the engine and
  encoder paths touched by this branch, not the whole codebase.
- **Interrupted recording recovery**: `Temp\partial_<pid>.mp4` left by a crash is no longer
  deleted. At startup a readable (finalized) file is imported into the library as a
  "Recovered recording" clip and reported; an unfinalized file is kept where it is and its path
  is reported in the startup status and log. Files with no data are removed. (Fragmented-MP4
  containers, which would make a truncated file always playable, were not adopted; that remains
  a design question.)
- **Disk-space guard**: recording refuses to start below 250 MB free on the library volume, and
  stops cleanly (finalizing the clip and saying why in the status bar) below 64 MB while
  recording.
- **Named hotkey failures**: the sidebar warning and the Settings shortcut rows now name the
  shortcut and the reason ("already in use by another app", "blocked by an elevated window",
  "not a valid shortcut") instead of a generic message; failures are logged.

### Tests (48, `cargo test --offline`)
`audio::tests` (24-bit signed LE, 16/32/float decode, extensible SubFormat GUIDs, silent packet
classification, frame layout, resampler source bound), `capture::tests` (crop_bounds negative
origins/overflow, acquire error classification, WGC pool size), `disk::tests` (guard thresholds,
free space query), `ui::tests` (hotkey failure naming), `log::tests` (sanitise, rotate, append,
panic report), `sync::tests` (poison recovery), `library::tests` (partial name round trip,
interrupted recording recovery).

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
