# Features

## Replay buffer — clips of the previous N seconds (F8)

ClipVault continuously keeps the **most recent N seconds** of the foreground game, browser page,
or app in memory, including its audio. Pressing **F8** (or the "Save clip" button, or the tray
menu's **Save clip**) saves what just happened, not the next N seconds.

- The buffer follows the foreground window automatically. When the target changes, the buffer is
  cleared so a clip never mixes two different targets.
- The buffer pauses and clears while a live recording (F9) is running.
- Idle buffering uses the independently configured F8 rate: **24/30/60/120/144 FPS** presets or a
  custom **1–512 FPS** rate. The default is 15 FPS.
- On a machine with a working **hardware H.264 encoder**, ClipVault continuously encodes H.264
  video and AAC audio into a keyframe-aligned ring, then remuxes the encoded samples into an MP4
  on F8. This is the preferred fast-save path.
- Without hardware H.264, frames are **JPEG-compressed with WIC** and paired with PCM audio, then
  decoded and re-encoded to MP4 on F8. JPEG compression runs on a bounded background worker.
- Both paths share a hard **96 MiB replay payload budget** covering video payload and audio,
  including data drained by an in-flight save. It evicts the oldest data if needed and is not a
  cap on total process RAM.
- Replay resolution is independently configurable (Native, 720p, 1080p, 1440p, 4K) and is scaled
  only when **Fit** is selected.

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

- Decodes video with Media Foundation (`IMFSourceReader`, NV12 or BGRA) and audio as PCM16.
- Plays audio through WinMM `waveOut` on a dedicated thread so the UI never blocks.
- Controls: **Play/Pause** (Space or button), **seek bar** (drag/click), **−5 s / +5 s**
  (Left/Right), **Mute** (M), **Replay** (R), **Esc** to close.
- Shows current time and total duration.

Screenshots are previewed with the same modal (decoded through WIC).

## Hover previews

Clip cards load poster frames asynchronously. Hovering a clip card starts one muted preview and
releases it when the pointer leaves. The new **Hover preview FPS** setting provides **10, 15, or
30 FPS** and throttles only muted clip-card hover previews; it does not change F8 or F9 capture
frame rates or in-app player playback.

## System tray

ClipVault lives in the notification area:

- Click the tray icon (or double-click) to show/hide the dashboard; **F7** toggles it too.
- Closing the dashboard window hides it to the tray instead of exiting.
- Tray menu: **Open**, **Save clip** (previous N seconds), **Start/stop record**,
  **Take screenshot**, **Exit**.

## Library, organization, and dashboard

Captures are filed automatically under:

```
<Library>\CaptureLibrary\Captures\<Category>\<slug>\
    Games | Browser | Applications | Desktop | Other
```

- **Games** — matched by executable path/name, catalog rules, or known window classes/titles.
- **Browser** — the active site/page for supported browsers.
- **Applications** — common desktop apps, named by window title.
- **Desktop** — the screen itself when no window is active.
- **Other** — anything unrecognized.

Files are named with a timestamp and sequence, e.g.
`2026-12-19_00-38-43_shot_vault-001.png`.

The native owner-drawn GDI dashboard has **Home**, **Clips**, **Screenshots**, **Games &
spaces**, **Favorites**, **Storage**, **Settings**, a preview modal, context menus, and search.
Thumbnails and posters are generated in the background via WIC.

## Storage and settings

- **Max storage** (GB) with automatic cleanup: the oldest unstarred captures are removed when
  the limit is enforced; starred (favorite) items are protected.
- **F8 replay length** (5–300 seconds), independent F8/F9 frame rates and resolutions,
  **Hover preview FPS** (10/15/30), resolution presets (720p/1080p/1440p/4K, Native by default)
  with keep-native/fit scaling, recommended or custom bitrate (2–200 Mbps), and quality presets
  (**Low** 0.5×, **Medium** 0.75×, **High** 1×, **Ultra** 1.5× encoder bitrate).
- Settings schema version 3 migrates older settings files while preserving their existing options.
- Encoder preference (Auto / H.264 / H.265), GPU adapter, direct WGC capture, cursor capture,
  microphone/system audio, and rebindable shortcuts.
- Settings export/import to `settings-export.json` and reset of the game-rule catalog.

## Not available in 0.4.1

- Separate microphone and system-audio tracks.
- Trimming, in/out-point editing, or per-game capture profiles.
- Automatic startup shortcut via **Start with Windows** (legacy field only).
- Continuous H.265 replay (the encoded replay ring is H.264; H.265 preference applies to live
  recording where supported).
- AI features, automatic event clipping, cloud uploads, sharing, accounts, social features, or
  mobile clients.

## Known limitations

- The continuous encoded replay path requires hardware H.264; without it the JPEG + PCM fallback
  is used.
- Open encoded-replay issues remain tracked in #37 (timestamps/pacing), #38 (swallowed encoder
  errors), #39 (F8 stop/race guard), and #49 (encoder/audio timeline reset on target change).
- The 96 MiB replay budget is a payload cap, not a process RAM cap; high-resolution or
  high-entropy footage can hold a shorter replay window than the configured length.
- Resolution presets apply only with Fit; CPU scaling can limit high-resolution Fit capture.
- Windows 10/11 x64 is the supported target. Extended sessions and every GPU/driver/game should
  be tested on your own machine; exclusive fullscreen and DRM-protected content may not be
  capturable.
