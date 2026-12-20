# Features

## Replay buffer — clips of the previous N seconds (F8)

ClipVault keeps the **most recent N seconds** of the foreground game / browser page / app in memory (and their audio). Pressing **F8** (or **Save clip** in the dashboard/tray) saves what just happened — not the next N seconds.

- The buffer follows the foreground window automatically. When the target changes (you alt-tab to another game, browser tab, or application), the buffer is cleared so a clip never mixes two different targets.
- The buffer pauses and clears while a live recording (F9) is running.
- Idle buffering runs at the configured replay frame rate (**15 fps default**; presets 10/15/30, custom 1–120). The replay frame rate is independent of the recording rate (presets 24/30/60/120/144, custom 1–512).
- **Two replay paths:** on a machine with a working **hardware H.264 encoder**, ClipVault continuously encodes video/AAC audio and F8 remuxes already-encoded samples into an MP4 (fast save). Hardware H.264 is required for the continuous ring; a software H.264 preference is rejected and the fallback path is used. Otherwise buffered frames are **JPEG-compressed with WIC** and audio is PCM, then the saved clip is decoded/re-encoded to MP4 (slower save). JPEG compression/insertion runs on a bounded background worker.
- A hard **96 MiB** replay payload budget is shared by the live buffer and any in-flight F8 save and includes video payload plus audio (enforced by atomic reservation). The oldest data is evicted if a long clip or high-resolution/high-entropy content would exceed it; it does not cap total process RAM.
- Known open replay-loop issues remain in this beta: nominal pacing/timestamps and A/V drift, swallowed encoded errors, F8/stop race safety, and full encoder/audio timeline reset on target changes. Do not assume these are fixed. The continuous ring is H.264-only even if F8 encoder preference is H.265.

## Live recording (F9)

**F9** starts a live recording of the active target (bounded by **Clip length** in Settings) and **F9** again stops and saves it early. F9 works in apps and on the desktop as well as games. The recording is written to MP4 (H.264 preferred, HEVC fallback) with H.264/HEVC video + AAC audio. Finalization runs on a background thread so the dashboard stays responsive; memory is bounded by the Media Foundation sink writer's back-pressure. Video frames are timestamped from the wall clock, so a recording's duration matches real time even if the encoder cannot keep up with the configured FPS.

## Screenshots (F10)

**F10** captures the active target as a **lossless PNG**, compressed with zlib deflate and adaptive PNG row filters. DXGI Desktop Duplication screenshot fallback crops to the requested window rectangle; WGC is preferred when available.

## Audio: microphone + system ("recipient") audio

Every clip and recording can mix:

- **Microphone** — default or chosen capture endpoint (WASAPI shared mode, off by default).
- **System audio** — the default output endpoint captured as WASAPI **loopback** (on by default), i.e. what the game / other people are playing.

Both are resampled to **48 kHz stereo** and mixed into a **single stereo AAC track**. Separate microphone/system tracks are not implemented. Dispatching capture to a dedicated worker with bounded queues/backlogs keeps endpoint polling off the video capture thread. Toggle each source in **Settings > Audio** and pick the microphone device there.

## In-app media player

Clips open in a built-in player in the preview modal (no external player needed):

- Decodes video with Media Foundation (`IMFSourceReader`, NV12 or BGRA) and audio as PCM16; future-timestamped video samples are retained until their presentation time.
- Plays audio through WinMM `waveOut` on a dedicated thread so the UI never blocks.
- Controls: **Play/Pause** (Space or button), **seek bar** (drag/click), **−5 s / +5 s** (Left/Right), **Mute** (M), **Replay** (R), **Esc** to close.
- Player open/seek errors include the underlying Media Foundation error chain. Clip cards have muted hover previews; screenshot previews decode at viewer resolution.

Screenshots are previewed with the same modal (decoded through WIC). Neither trim nor per-game profiles are available in this beta.

## System tray

ClipVault lives in the notification area:

- Click the tray icon (or double-click) to show/hide the dashboard; **F7** toggles it too.
- Closing the dashboard window hides it to the tray instead of exiting.
- Tray menu: **Open**, **Save clip** (previous N seconds), **Start/stop record**, **Take screenshot**, **Exit**.

## Library, organization, and dashboard

Captures are filed automatically under:

```
<Library>\CaptureLibrary\Captures\<Category>\<slug>\
    Games | Browser | Applications | Desktop | Other
```

- **Games** — matched by executable path/name, catalog rules, or known window classes/titles.
- **Browser** — the active site/page (e.g. YouTube, GitHub, or the page title) for Chrome, Edge, Firefox, Brave, Opera, Vivaldi, Arc.
- **Applications** — common desktop apps, named by window title.
- **Desktop** — the screen itself when no window is active.
- **Other** — anything unrecognized.

The native owner-drawn GDI dashboard has **Home**, **Clips**, **Screenshots**, **Games & spaces**, **Favorites**, **Storage**, **Settings**, a preview modal, context menus, and search. Thumbnails and clip posters are generated asynchronously via WIC.

## Storage management

- **Max storage** (GB) with automatic cleanup: the oldest unstarred captures are removed when the limit is enforced; starred (favorite) items are protected.
- Clip length (5–300 s), independent replay/recording frame rates and resolution presets (720p/1080p/1440p/4K; native by default), keep-native/fit scaling, recommended or custom bitrate (2–150 Mbps, amber warning when far from recommendation), and quality preset (**Low** 0.5×, **Medium** 0.75×, **High** 1×, **Ultra** 1.5× encoder bitrate).
- Encoder preference (Auto / H.264 / H.265), GPU adapter, direct WGC capture, cursor capture.
- **Clip on any target** defaults off: F8 replay buffering only runs for recognized game targets; F9 still records anything. Enable it to buffer desktop/app/browser targets too.
- Settings export/import to `settings-export.json` in the library folder, and reset of the game-rule catalog.

## Not available in 0.4.0-beta.1

No trim/in-point/out-point/export workflow, no separate microphone/system tracks, no per-game capture profiles, no working Start-with-Windows shortcut, no automatic event clipping, accounts, uploads, sharing, social features, cloud or AI features. See the root README for the full limitation list and open bugs.
