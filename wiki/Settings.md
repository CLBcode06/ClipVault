# Settings

Open **Settings** in the dashboard sidebar. Changes apply when you press **Save changes**
(shortcuts and some capture settings restart the replay buffer).

Settings files use **schema version 3**. Existing files from older schemas are migrated on load
and retain their existing options; the new hover-preview preference defaults to 15 FPS.

## General

| Setting | Default | Description |
| --- | --- | --- |
| Start with Windows | Off | Stored only: not implemented yet (no Startup shortcut is created). |

## Capture

| Setting | Default | Description |
| --- | --- | --- |
| F8 replay length | 30 s (5–300) | Rolling replay-window duration saved by F8. It also bounds how much history can be held and is separate from F9 duration. |
| Replay frame rate (F8) | 15 fps | Frame rate of the rolling replay buffer: **24/30/60/120/144** presets or a custom **1–512** value. Independent of F9. |
| Recording frame rate (F9) | 60 fps | Frame rate for live recording: the same **24/30/60/120/144** presets and custom **1–512** range. Independent of F8. |
| Hover preview FPS | 15 fps | **10, 15, or 30 FPS** for muted clip-card hover previews only. It does not change F8/F9 capture or player playback. |
| Replay resolution (F8) | Native | 720p/1080p/1440p/4K (aspect ratio preserved) or Native. |
| Recording resolution (F9) | Native | Same presets, applied to live recordings. |
| Resolution scaling | Keep native size | **Keep native size** never scales. **Fit** scales to the chosen preset's box, letterboxing/pillarboxing to preserve the source aspect ratio. A preset without Fit is ignored. |
| Bitrate | Recommended | **Recommended** is derived from resolution, frame rate and quality. **Custom** lets you type a value (2–200 Mbps); an amber warning appears when it is far outside the recommended range. |
| Quality | High (Low/Medium/High/Ultra) | Scales the encoder bitrate: Low 0.5×, Medium 0.75×, High 1×, Ultra 1.5×. |
| Encoder | Auto (Auto/H.264/H.265) | Preferred video codec. H.264 is tried first when Auto; fallback depends on the capture path. The continuous replay ring is H.264-only. |
| GPU | Auto | Preferred DXGI adapter for capture. |
| Direct capture (WGC) | On | Use Windows Graphics Capture for the target window; otherwise / on failure, Desktop Duplication and then GDI. |
| Capture cursor | On | Include the mouse cursor in window captures. |
| Clip on any target | Off | When off (default), F8 replay clipping only runs while a game is the foreground target; on the desktop or in apps nothing is buffered, but F9 live recording still works everywhere. Turn on to allow clipping on anything on screen. |

Frame rates are chosen from the presets (24/30/60/120/144) or a custom value from 1 to 512;
there is no "Unlimited" frame-rate option. F9 recording duration is unlimited until stopped;
F8's replay window remains bounded by **F8 replay length**.

## Audio

| Setting | Default | Description |
| --- | --- | --- |
| Microphone | Off | Capture the microphone into clips. Pick the device below it (Default or a specific capture endpoint). |
| System audio | On | Capture what is playing on the default output device (WASAPI loopback — "recipient" audio in voice chat/games). |

Both sources are mixed to 48 kHz stereo and written as one AAC track. Separate tracks are not
implemented. If a device is unavailable the other source still records.

## Storage

| Setting | Default | Description |
| --- | --- | --- |
| Library folder | `%LOCALAPPDATA%\ClipVault\Library` | Root folder for captures, index, and settings. Can be changed with the folder picker or typed. |
| Max storage | 40 GB (1–2048) | Storage limit. |
| Auto delete | On | When the limit is exceeded, the oldest unstarred captures are deleted; favorites are protected. |

The Storage page also shows usage, lets you enforce cleanup now, and reset the game-rule
catalog / export or import settings (`settings-export.json` in the library folder).

## Shortcuts

| Action | Default |
| --- | --- |
| Capture clip | F8 |
| Start/stop record | F9 |
| Screenshot | F10 |
| Show ClipVault | F7 |

Click a shortcut's button and press a new key combination; press Esc to cancel. Global hotkeys
are re-registered when you save.
