# Features

## Replay buffer — clips of the previous N seconds (F8)

ClipVault continuously keeps the **most recent N seconds** of the foreground game / browser page
/ app in memory (and their audio). Pressing **F8** (or the "Capture clip" button, or the tray
menu's **Save clip**) saves exactly what just happened — not the next N seconds.

- The buffer follows the foreground window automatically. When the target changes (you alt-tab
  to another game, browser tab, or application), the buffer is cleared so a clip never mixes two
  different targets.
- The buffer pauses and clears while a live recording (F9) is running.
- Idle buffering runs at the configured replay frame rate (15 fps by default) to keep CPU and memory low. The replay frame rate is independent of the recording rate and can be set to 24/30/60/120/144, a custom 1–512 value, or Unlimited.
- Buffered frames are **JPEG-compressed with WIC** when they enter the buffer and decoded back
  to pixels only while the clip is being encoded, so a full 30 s buffer uses tens of megabytes
  rather than gigabytes. A hard **96 MiB** replay payload budget (shared with any in-flight F8
  save and including audio PCM, enforced by atomic reservation) evicts the oldest frame+audio
  pairs if a very long clip length would exceed it; it does not cap total process RAM.
- Saved clips are re-encoded to H.264 or HEVC MP4 with an AAC audio track.

## Live recording (F9)

**F9** starts a live recording of the active target (bounded by **Clip length** in Settings) and
**F9** again stops and saves it early. The recording is written to MP4 (H.264 preferred, HEVC
fallback) with H.264 + AAC audio. Finalization runs on a background thread so the dashboard stays
responsive; memory is bounded by the Media Foundation sink writer's back-pressure. Video frames
are timestamped from the wall clock, so a recording's duration always matches real time even if
the encoder cannot keep up with the configured FPS (frames simply become sparser).

## Screenshots (F10)

**F10** captures the active target as a **lossless PNG**, compressed with real zlib deflate and
adaptive PNG row filters (typically a few hundred KB for a 4K screen).

## Audio: microphone + system ("recipient") audio

Every clip and recording mixes:

- **Microphone** — default or chosen capture endpoint (WASAPI shared mode).
- **System audio** — the default output endpoint captured as WASAPI **loopback**, i.e. what the
  game / other people (recipients) are playing.

Both are resampled to 48 kHz stereo and mixed in lockstep with video frames, then encoded into a
single 48 kHz stereo **AAC** track. Toggle each source in **Settings > Audio** and pick the
microphone device there.

## In-app media player

Clips open in a built-in player in the preview modal (no external player needed):

- Decodes video with Media Foundation (`IMFSourceReader`, NV12 or BGRA) and audio as PCM16.
- Plays audio through WinMM `waveOut` on a dedicated thread so the UI never blocks.
- Controls: **Play/Pause** (Space or button), **seek bar** (drag/click), **−5 s / +5 s**
  (Left/Right), **Mute** (M), **Replay** (R), **Esc** to close.
- Shows current time / total duration.

Screenshots are previewed with the same modal (decoded through WIC).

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
- **Browser** — the active site/page (e.g. YouTube, GitHub, or the page title) for Chrome,
  Edge, Firefox, Brave, Opera, Vivaldi, Arc.
- **Applications** — common desktop apps, named by window title.
- **Desktop** — the screen itself when no window is active.
- **Other** — anything unrecognized.

Files are named with a timestamp and sequence, e.g. `2026-12-19_00-38-43_shot_vault-001.png`.

The native owner-drawn GDI dashboard has: **Home**, **Clips**, **Screenshots**, **Games &
spaces**, **Favorites**, **Storage**, **Settings**, a preview modal, context menus, and search.
Thumbnails are generated in the background via WIC.

## Storage management

- **Max storage** (GB) with automatic cleanup: the oldest unstarred captures are removed when the
  limit is enforced; starred (favorite) items are protected.
- Clip length (5–300 s), independent replay/recording frame rates (24/30/60/120/144, custom
  1–512, or Unlimited), resolution presets (720p/1080p/1440p/4K, native by default) with
  keep-native/fit scaling, recommended or custom bitrate (2–200 Mbps, amber warning when far
  from the recommendation), and quality preset (**Low** 0.5×, **Medium** 0.75×, **High** 1×,
  **Ultra** 1.5× encoder bitrate).
- Encoder preference (Auto / H.264 / H.265), GPU adapter, capture mode (WGC direct capture or
  not; automatic fallback to Desktop Duplication, then GDI), cursor capture.
- Settings export/import to `settings-export.json` in the library folder, and reset of the
  game-rule catalog.
