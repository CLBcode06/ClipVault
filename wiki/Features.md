# Features

## Replay buffer — clips of the previous N seconds (F8)

ClipVault continuously keeps the **most recent N seconds** of the foreground game, browser page,
or app in memory, including its audio. Pressing **F8** (or the "Save clip" button, or the tray
menu's **Save clip**) saves what just happened, not the next N seconds.

- The buffer follows the foreground window automatically. When the target changes, the buffer is
  cleared so a clip never mixes two different targets. A 15-second grace period keeps the previous
  game buffer across brief alt-tabs while capture pauses; uncatalogued executables can be added
  with **Mark as game** on the Home target card (no first-run prompt yet; **Clip on any target** is
  still required for other targets, and unknown games remain gated by default).
- The buffer pauses and clears while a live recording (F9) is running.
- Idle buffering uses the independently configured F8 rate: **24/30/60/120/144 FPS** presets or a
  custom **1–512 FPS** rate. The default is 15 FPS.
- On a machine with a working **hardware H.264 encoder** and Auto/H.264 selected, ClipVault
  continuously encodes H.264 video and AAC audio into a keyframe-aligned ring, then remuxes the
  encoded samples into an MP4 on F8. This is the preferred fast-save path.
- Without hardware H.264, or when **Encoder: H.265** is selected, frames are **JPEG-compressed with
  WIC** and paired with PCM audio, then decoded and re-encoded to MP4 on F8 (with H.265 selected,
  the save encoder prefers HEVC and falls back to H.264 if HEVC is unavailable). JPEG compression
  runs on a bounded background worker.
- Both paths share one **adaptive replay payload budget** covering video payload and audio,
  including data drained by an in-flight save. At startup it is selected from Windows memory
  status as one eighth of physical RAM, capped at half currently available RAM, and clamped to
  **64 MiB..1 GiB** (256 MiB fallback if the query fails). It evicts the oldest data when needed
  and is not a cap on total process RAM. High-resolution/high-entropy footage can therefore hold
  a shorter window than the configured F8 length.
- Replay resolution is independently configurable (Native, 720p, 1080p, 1440p, 4K) and is scaled
  for every preset, preserving aspect ratio with letterboxing into the exact preset dimensions;
  Native keeps the source size (odd dimensions are padded to even, not cropped).

## Live recording (F9)

**F9** starts a live recording of the active target and **F9** again stops and saves it. There is
no application-imposed maximum duration: recording continues until you stop it, or until a
capture, encoder, or low-disk condition requires it to stop.

The recording is streamed to an MP4 (H.264 preferred, HEVC fallback) with AAC audio through a
Media Foundation sink writer, so the full session is not buffered in memory. Finalization runs on
a background thread. Video frames and audio are timestamped from the wall clock, so elapsed
duration remains real time even if the encoder cannot keep up with the configured FPS.

F9 has its own frame-rate and resolution settings, independent of F8. F9 frame-rate presets are
**24/30/60/120/144 FPS**, with a custom **1–512 FPS** range.

## Screenshots (F10)

**F10** captures the active target as a **lossless PNG**, compressed with zlib deflate and
adaptive PNG row filters.

## Audio: microphone + system ("recipient") audio

Every clip and recording mixes:

- **Microphone** — default or chosen capture endpoint (WASAPI shared mode).
- **System audio** — the default output endpoint captured as WASAPI **loopback**, i.e. audio
  playing on the machine.

Both are resampled to 48 kHz stereo and mixed in lockstep with video, then written as one 48 kHz
stereo **AAC** track. Toggle each source in **Settings > Audio** and choose the microphone device
there. Separate microphone/system tracks are not implemented. Audio capture runs on a dedicated
worker with bounded queues/backlogs.

## In-app media player

Clips open in a built-in player in the preview modal (no external player needed):

- Decodes video with Media Foundation (`IMFSourceReader`, NV12 or BGRA) and audio as PCM16 on a
  dedicated background worker; decoded frames are published to the UI as snapshots.
- Presents frames directly with `StretchDIBits` (`COLORONCOLOR`) instead of repainting the whole
  dashboard for every frame.
- Plays audio through WinMM `waveOut` on a dedicated thread with a bounded queue (about four blocks,
  under 85 ms buffering), resynchronises on play/seek/unmute, freezes the clock while seeking,
  and requests 1 ms timer resolution only while audible playback is active. The UI never blocks.
- Controls: **Play/Pause** (Space or button), **seek bar** (drag/click), **−5 s / +5 s**
  (Left/Right), **Mute** (M), **Replay** (R), **Esc** to close.
- Shows current time and total duration. Playback-side timing fixes are not evidence that F8
  recording-side capture sync (#37, open) is resolved.

Screenshots are previewed with the same modal (decoded through WIC).

## Hover previews

Clip cards load poster frames asynchronously. Hovering a clip card starts one muted preview and
releases it when the pointer leaves. The **Hover preview FPS** setting provides **10, 15, or
30 FPS** and throttles only muted clip-card hover previews; it does not change F8 or F9 capture
frame rates or in-app player playback.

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
Thumbnails and posters are generated in the background via WIC.

## Storage and settings

- **Library folder** can be changed via Browse/typed path or **Restore** in Settings; root changes
  are disabled while recording. Existing files at the previous root are left in place.
- **Max storage** (GB) with automatic cleanup: the oldest unstarred captures are removed when
  the limit is enforced; starred (favorite) items are protected.
- **F8 replay length** (5–300 seconds), independent F8/F9 frame rates and resolutions,
  **Hover preview FPS** (10/15/30), resolution presets (720p/1080p/1440p/4K, Native by default)
  with automatic preset fitting or Native size, recommended or custom bitrate (2–200 Mbps), and quality presets
  (**Low** 0.5×, **Medium** 0.75×, **High** 1×, **Ultra** 1.5× encoder bitrate).
- **Settings schema version 4** migrates older settings files while preserving their existing
  options. Close to system tray defaults off for new installs and on for migrated older schemas;
  Confirm exit while recording defaults on; hover-preview FPS is retained.
- Encoder preference (Auto / H.264 / H.265), GPU adapter, direct WGC capture, cursor capture,
  microphone/system audio, and rebindable shortcuts.
- Settings export/import to `settings-export.json` and reset of the game-rule catalog.

## Not available in 0.5.1

- Separate microphone and system-audio tracks.
- Trimming, in/out-point editing, or per-game capture profiles.
- A continuous H.265 encoded ring (F8 still supports HEVC by using JPEG buffering and encoding the saved clip as HEVC).
- AI features, automatic event clipping, cloud uploads, sharing, accounts, social features, or
  mobile clients.

## Known limitations

- The continuous encoded replay path requires hardware H.264; without it the JPEG + PCM fallback
  is used.
- Open issue **#37 (replay capture A/V sync):** capture-clock timestamps, elapsed-time audio
  chunking, fail-closed encoder recovery, atomic F8 drain safety and target-change encoder resets
  are implemented, but the initial encoded-replay audio chunk can overlap the next chunk's
  timestamp and real-game F8 A/V sync at 60/144 FPS still needs validation/fixes. The built-in
  player's playback sync changes do not prove recording-side sync is correct.\n- Open issue **#48 (alt-tab / uncatalogued games):** the 15-second grace period and **Mark as game**\n  action exist, but there is no first-run prompt about **Clip on any target** and unknown games\n  still cannot be clipped by default until marked or that setting is enabled.\n- H.265 F8 clips use JPEG buffering and prefer HEVC on save with H.264 fallback; there is no\n  continuous HEVC replay ring. Windows gameplay/audio-sync testing remains necessary; CI alone\n  cannot validate driver-specific capture and Media Foundation behavior.
- The adaptive replay budget is a payload cap, not a process RAM cap; high-resolution or
  high-entropy footage can still hold a shorter replay window than the configured length.
- Resolution presets always fit/letterbox into exact preset dimensions; CPU scaling can limit high-resolution preset capture.
- Windows 10/11 x64 is the supported target. Extended sessions and every GPU/driver/game should
  be tested on your own machine; exclusive fullscreen, DRM-protected content and anti-cheat
  combinations have not been exhaustively validated and may not be capturable.
- No publisher signing certificate is configured by default: builds are unsigned unless signing
  secrets are supplied, and SmartScreen/Defender warnings remain possible.
