# Features

## Clip-card hover previews (v0.6.2)

Hover over a clip card in the library to preview the saved clip silently. The preview opens the original MP4 directly after a short debounce; it does not create a proxy video, duplicate the clip, re-encode media, or play audio.

- Preview decoding and Media Foundation reader startup run on a background worker so opening a preview does not block the dashboard thread.
- Playback cadence follows **Settings > Video > Hover preview FPS** (10, 15 or 30 FPS).
- Only the current hover target is retained. Moving to another card, leaving the card, opening the preview modal, or switching to Settings invalidates the previous request/player.
- Failed preview opens are logged and are not repeatedly retried until the hover target changes.
- Preview frames and player state are memory-only; see [Storage and Library](Storage-and-Library).


## Replay buffer — clips of the previous N seconds (F8)

ClipVault continuously keeps the **most recent N seconds** of the foreground game, browser page,
or app in memory, including its audio. Pressing **F8** (or the "Save clip" button, or the tray
menu's **Save clip**) saves what just happened, not the next N seconds.

- The buffer follows the foreground window automatically. When the target changes, the buffer is
  cleared so a clip never mixes two different targets. A 15-second grace period keeps the previous
  game buffer across brief alt-tabs while capture pauses and audio is discarded; uncatalogued
  executables can be added with **Mark as game** on the Home target card. There is no first-run
  target-policy prompt in 0.6.0: **Clip on any target** is off by default (schema v7 clears it once
  on upgrade and users can re-enable it in Settings), browsers are classified as non-game targets,
  and Windows shell/system surfaces (Desktop, Search, Start, shell hosts etc.) are never clipped
  even when **Clip on any target** is enabled.
- Replay startup waits for a stable foreground target and size (5-second debounce), preflights the
  target and acquires a first frame before creating audio/encoders, backs off after capture
  failures, and stops if the captured game window is destroyed.
- The buffer pauses and clears while a live recording (F9) is running.
- Idle buffering uses the independently configured F8 rate: **24/30/60/120/144 FPS** presets or a
  custom **1–512 FPS** rate. The default is 15 FPS.
- With **Auto** or **H.264** selected, ClipVault continuously encodes H.264 video and AAC audio
  into a keyframe-aligned ring, preferring a hardware H.264 encoder and accepting a continuous
  software H.264 fallback at startup/target changes with a higher-CPU warning. F8 drains the
  already-encoded samples for the configured replay window and writes a non-fragmented MP4
  directly with ClipVault's native MP4 writer (`src/mp4_writer.rs`): `ftyp`/`moov`/`mdat`,
  length-prefixed AVC samples, `avcC`, AAC track/configuration, sample tables, timestamps, edit
  lists and atomic temp-file replacement. No second encode is performed on this path. If direct
  writing fails, ClipVault removes the partial output and falls back to the Media Foundation mux
  path.
- With **Encoder: H.265**, or when continuous encoded replay setup fails, frames are
  **JPEG-compressed with WIC** and paired with PCM audio, then decoded and re-encoded to MP4 on F8
  (with H.265 selected, the save encoder prefers HEVC and falls back to H.264 if HEVC is
  unavailable). JPEG compression runs on a bounded background worker with reusable scratch/output
  buffers.
- Both paths share one **adaptive replay payload budget** covering video payload and audio,
  including data drained by an in-flight save. At startup it is selected from Windows memory
  status as one eighth of physical RAM, capped at half currently available RAM, and clamped to
  **64 MiB..1 GiB** (256 MiB fallback if the query fails). It evicts the oldest data when needed
  and is not a cap on total process RAM. High-resolution/high-entropy footage can therefore hold
  a shorter window than the configured F8 length; Settings estimates the active path's window
  using encoded bitrate + AAC rate for the encoded ring or the JPEG + PCM estimate for the fallback.
- Replay resolution is independently configurable (Native, 720p, 1080p, 1440p, 4K) and is scaled
  for every preset, preserving aspect ratio with letterboxing into the exact preset dimensions;
  Native keeps the source size (odd dimensions are padded to even, not cropped). The CPU scaler
  uses f32 bilinear interpolation with precomputed axis maps.
- F8 saving reports progress in the dashboard (**Saving clip… N%**) and rejects ineligible/system
  targets, insufficient footage, memory pressure or unavailable capture with specific status
  messages.

## Live recording (F9)

**F9** starts a live recording of the active target and **F9** again stops and saves it. There is
no application-imposed maximum duration: recording continues until you stop it, or until a
capture, encoder, or low-disk condition requires it to stop.

The recording is streamed to an MP4 (H.264 preferred, HEVC fallback) with AAC audio through a
Media Foundation sink writer, so the full session is not buffered in memory. F9 startup runs on a
background worker and waits briefly for the replay pipeline to shut down. Finalization runs on a
background thread. Video frames and audio are timestamped from the wall clock, so elapsed
duration remains real time even if the encoder cannot keep up with the configured FPS.

F9 has its own frame-rate and resolution settings, independent of F8. F9 frame-rate presets are
**24/30/60/120/144 FPS**, with a custom **1–512 FPS** range.

## Screenshots (F10)

**F10** captures the active target as a **lossless PNG**, compressed with zlib deflate and
adaptive PNG row filters. Screenshot capture and result delivery run off the UI thread.

## Audio: microphone + system ("recipient") audio

Every clip and recording mixes:

- **Microphone** — default or chosen capture endpoint (WASAPI shared mode).
- **System audio** — the default output endpoint captured as WASAPI **loopback**, i.e. audio
  playing on the machine.

Both are resampled to 48 kHz stereo and mixed in lockstep with video, then written as one 48 kHz
stereo **AAC** track. Toggle each source in **Settings > Audio** and choose the microphone device
there. Separate microphone/system tracks are not implemented. Audio capture runs on a dedicated
worker with bounded queues/backlogs and reusable packet/mixer/consumer buffers. Replay audio
chunks are sized from elapsed capture time (independent of video FPS) and timestamped after
capture returns; real-game audio/video synchronization still needs validation across hardware and
60/144 FPS workloads (#37, open).

## In-app media player

Clips open in a built-in player in the preview modal (no external player needed):

- Decodes video with Media Foundation (`IMFSourceReader`, RGB32/BGRA/NV12) and audio as PCM16 on a
  dedicated background worker; decoded frames are published to the UI as shared snapshots. Frame
  notifications are coalesced and the decoder reads ahead, skipping superseded overdue frames.
- RGB32 frames use `IMF2DBuffer::Lock2D` when available to read the decoder surface's actual
  scanline-zero pointer and **signed pitch**, fixing diagonal black/white artefacts on clips that
  played correctly in Windows Media Player. A contiguous-buffer fallback with checked row
  arithmetic and negative-stride handling is retained.
- Presents frames directly with `StretchDIBits` (`COLORONCOLOR`) instead of repainting the whole
  dashboard for every frame.
- Plays audio through WinMM `waveOut` on a dedicated thread with a bounded queue (about four blocks,
  under 85 ms buffering), resynchronises on play/seek/unmute, freezes the clock while seeking,
  and requests 1 ms timer resolution only while audible playback is active. The UI never blocks.
- Controls: **Play/Pause** (Space or button), **seek bar** (drag/click), **−5 s / +5 s**
  (Left/Right), **Mute** (M), **Replay** (R), **Esc** to close.
- Shows current time, total duration and source FPS. Playback-side timing fixes are not evidence
  that F8 recording-side capture sync (#37, open) is resolved.

Screenshots are previewed with the same modal (decoded through WIC).

## Posters and previews

Clip cards load poster/thumbnail frames asynchronously. Muted hover-video previews are restored in **v0.6.2**: after the pointer settles over a clip card, ClipVault opens the saved MP4 in the silent video-only player on a background worker and plays at the configured **Hover preview FPS** (10/15/30). Moving to another card or leaving the card cancels the previous preview. Hover playback never opens an audio device. It reads the same MP4 files written by the native H.264/AAC writer or the Media Foundation fallback; it does not re-encode clips or create duplicate preview files. Decoded preview frames are held in memory and released when the hover preview closes. Screenshot previews render at viewer resolution.

## System tray and closing behaviour

ClipVault lives in the notification area:

- Click the tray icon (or double-click) to show/hide the dashboard; **F7** toggles it too.
- **Close to system tray** (Settings): off by default for new installations, enabled automatically
  when migrating settings from schema v3 or older to preserve the previous close behaviour. When
  on, closing the window with X hides it to the tray; when off, closing the window exits ClipVault.
- **Confirm exit while recording** (Settings, default on): when the window close would otherwise
  hide ClipVault while a recording is running, ClipVault asks before stopping and exiting. Unsaved
  settings also prompt before discarding changes. When Close to system tray is off, closing with
  X exits directly, stops any active recording, and waits for finalisation before closing.
- **Exit** in the tray menu is always an explicit exit action; it stops any active recording and
  waits for finalisation rather than minimising to the tray.
- Tray menu: **Open ClipVault**, **Settings**, **Save clip** (previous N seconds),
  **Start/stop record**, **Take screenshot**, **Exit**.

## Start with Windows

**Settings > Storage > Start ClipVault with Windows** registers or removes ClipVault in the
current user's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` key. It requires no
administrator privileges, is synchronised on startup and when settings are saved, and uses one
stable value name so repeated saves do not create duplicate entries.

## Library, organization, and dashboard

New captures are filed separately for video and screenshots:

```text
<Library root>\CaptureLibrary\
  Videos\Games\<game>\             (or Videos\Other\<target>\)
  Screenshots\Games\<game>\        (or Screenshots\Other\<target>\)
  Captures\<Category>\<slug>\      (legacy path; still scanned for existing files)
```

- New media uses **Games** for targets confidently identified as a game and **Other** for
  everything else; the target/game display name becomes the folder slug.
- Legacy captures under `CaptureLibrary\Captures\Games|Browser|Applications|Desktop|Other\<slug>`
  remain supported and appear in the library. They are not moved or deleted by upgrade.
- Files are named with a timestamp and sequence, e.g.
  `2026-12-19_00-38-43_shot_vault-001.png`.

The native owner-drawn GDI dashboard has **Home**, **Clips**, **Screenshots**, **Games &
spaces**, **Favorites**, **Storage**, **Settings**, a preview modal, context menus, and search.
Thumbnails and posters are generated in the background via WIC. Dashboard snapshots, engine
polling, settings/library mutations, folder picker, screenshots and F8/F9 operations run off the
UI thread so the window stays responsive.

## Storage and settings

- **Library folder** can be changed via Browse/typed path or **Restore** in Settings; root changes
  are disabled while recording. Existing files at the previous root are left in place.
- **Max storage** (GB) with automatic cleanup: the oldest unstarred captures are removed when
  the limit is enforced; starred (favorite) items are protected.
- **F8 replay length** (5–300 seconds), independent F8/F9 frame rates and resolutions,
  **Hover preview FPS** (10/15/30; controls the cadence of muted clip-card hover previews restored in v0.6.2), resolution
  presets (720p/1080p/1440p/4K, Native by default) with automatic preset fitting or Native size,
  recommended or custom bitrate (2–200 Mbps), and quality presets (**Low** 0.5×, **Medium** 0.75×,
  **High** 1×, **Ultra** 1.5× encoder bitrate).
- **Settings schema version 7** migrates older settings files while preserving their existing
  options. Schema v7 clears **Clip on any target** once on upgrade and sets game-only F8 clipping
  as the default; schema v6 enables Windows Graphics Capture direct capture for older installs;
  close to system tray defaults off for new installs and on for schema < 4; Confirm exit while
  recording defaults on; hover-preview FPS is retained and controls the v0.6.2 hover preview cadence.
- Encoder preference (Auto / H.264 / H.265), GPU adapter (Auto prefers a high-VRAM discrete
  adapter and falls back to the target monitor's adapter), direct WGC capture, cursor capture,
  microphone/system audio, and rebindable shortcuts.
- Settings export/import to `settings-export.json` and reset of the game-rule catalog.
- **Mark as game** on the Home target card persists a custom executable rule for an uncatalogued
  game.

## Not available in 0.6.2

- Separate microphone and system-audio tracks.
- Trimming, in/out-point editing, or per-game capture profiles.
- A continuous H.265/HEVC encoded ring (F8 still supports HEVC by using JPEG buffering and
  encoding the saved clip as HEVC).
- A first-run **Clip on any target** prompt (the setting is in Settings; schema v7 clears it once
  on upgrade).
- Separate pre-rendered preview-video proxy files (hover previews decode the original MP4 on demand).
- GPU scaling (CPU f32/precomputed-map scaling is used; 1080p/1440p/4K benchmark only).
- AI features, automatic event clipping, cloud uploads, sharing, accounts, social features, or
  mobile clients.

## Known limitations

- The continuous encoded replay path probes hardware then software H.264; software H.264 is
  accepted at startup/target changes with a higher-CPU warning, but resize/recovery replacements
  require hardware and stop replay otherwise. Without a usable H.264 path the JPEG + PCM fallback
  is used. H.265 selection uses JPEG + PCM buffering and prefers HEVC at save with H.264 fallback;
  there is no continuous HEVC ring.
- The native direct MP4 writer supports H.264 video with optional AAC-LC 48 kHz stereo, monotonic
  timestamps, an initial keyframe and 32-bit sizes/offsets. Unsupported stream shapes fail closed
  to the Media Foundation fallback; the fallback may omit audio when Media Foundation provides no
  AAC user data.
- Open issue **#37 (replay capture A/V sync):** capture-clock timestamps, elapsed-time audio
  chunking, audio PTS interval alignment, fail-closed encoder recovery, atomic F8 drain safety and
  target-change encoder resets are implemented, but real-game F8 A/V sync at 60/144 FPS still
  needs validation across representative hardware. The built-in player's playback sync changes do
  not prove recording-side sync is correct.
- Open issue **#48:** the 15-second alt-tab grace period, **Mark as game** action and game-only
  upgrade default exist, but there is no first-run target-policy prompt; unknown games remain
  gated until marked or **Clip on any target** is enabled, and Windows shell/system surfaces are
  always rejected.
- Hover preview decoding uses a second silent Media Foundation reader while a clip card is hovered; the open is debounced and performed off the UI thread, but the additional decode can still use CPU and memory while active.
- The adaptive replay budget is a payload cap, not a process RAM cap; high-resolution or
  high-entropy footage can still hold a shorter replay window than the configured length.
- Resolution presets always fit/letterbox into exact preset dimensions; CPU scaling can limit
  high-resolution preset capture. GPU scaling is not implemented.
- Windows 10/11 x64 is the supported target. Extended sessions and every GPU/driver/game should
  be tested on your own machine; exclusive fullscreen, DRM-protected content and anti-cheat
  combinations have not been exhaustively validated and may not be capturable.
- No publisher signing certificate is configured by default (and none is configured for the
  v0.6.0 release): builds are unsigned unless signing secrets are supplied, the Inno Setup
  wrapper `.exe` is not signed by the workflow even when the embedded executable is, and
  SmartScreen/Defender warnings remain possible. Verify both SHA-256 checksum files.
