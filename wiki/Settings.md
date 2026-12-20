# Settings

Open **Settings** in the dashboard sidebar. Changes apply when you save settings (shortcuts and some capture settings restart the replay buffer).

## General

| Setting | Default | Description |
| --- | --- | --- |
| Start with Windows | Off | Stored legacy field only: **not implemented** (no Startup shortcut is created). |

## Capture

| Setting | Default | Description |
| --- | --- | --- |
| Clip length | 30 s (5–300) | Length of the replay buffer (previous N seconds saved on F8) and maximum length of a live F9 recording. |
| Replay frame rate (F8) | 15 fps | Frame rate of the rolling replay buffer: presets 10/15/30 or a custom 1–120 value. The legacy Unlimited option is not offered. |
| Recording frame rate (F9) | 60 fps | Frame rate for live recording: presets 24/30/60/120/144 or custom 1–512. |
| Replay resolution (F8) | Native | 720p/1080p/1440p/4K (aspect ratio preserved) or Native. |
| Recording resolution (F9) | Native | Same presets, applied to live recordings. |
| Resolution scaling | Keep native size | **Keep native size** never scales (presets ignored). **Fit** scales to the chosen preset's box, letterboxing/pillarboxing to preserve aspect ratio. Output is aligned to 16 px (e.g. 1080p becomes 1920×1072); CPU scaling can be a bottleneck at high resolutions/FPS. |
| Bitrate | Recommended | **Recommended** uses 0.10 bit/pixel/frame, assuming 1080p for Native, multiplied by the quality preset and clamped to 2–150 Mbps. **Custom** lets you type one shared value (2–150 Mbps) for both F8/F9; an amber warning appears outside half-to-double the recommendation. |
| Quality | High (Low/Medium/High/Ultra) | Scales the encoder bitrate: Low 0.5×, Medium 0.75×, High 1×, Ultra 1.5×. |
| Encoder | Auto (Auto/H.264/H.265) | Preferred video codec for live recording. H.264 is tried first when Auto; falls back to the other codec if unavailable. The continuous F8 encoded ring is always H.264. |
| GPU | Auto | Preferred DXGI adapter for capture. |
| Direct capture (WGC) | On | Use Windows Graphics Capture for the target window; otherwise / on failure, Desktop Duplication and then GDI. |
| Capture cursor | On | Include the mouse cursor in window captures. |
| Clip on any target | Off | When off (default), F8 replay clipping only runs while a game is the foreground target; on desktop or apps nothing is buffered, but F9 live recording still works everywhere. Turn on to allow clipping on anything on screen. |

F8 replay frame rates use presets 10/15/30 or custom 1–120; F9 recording uses presets 24/30/60/120/144 or custom 1–512. There is no user-facing Unlimited option.

## Audio

| Setting | Default | Description |
| --- | --- | --- |
| Microphone | Off | Capture the microphone into clips. Pick the device below it (Default or a specific capture endpoint). |
| System audio | On | Capture what is playing on the default output device (WASAPI loopback — "recipient" audio in voice chat/games). |

Both sources are mixed to **one 48 kHz stereo AAC track**. Separate tracks are not implemented. If a device is unavailable, the other source still records. Audio capture runs on a dedicated worker with bounded queues/backlogs.

## Storage

| Setting | Default | Description |
| --- | --- | --- |
| Library folder | `%LOCALAPPDATA%\ClipVault\Library` | Root folder for captures, index, and settings. Can be changed with the folder picker or typed. |
| Max storage | 40 GB (1–2048) | Storage limit. |
| Auto delete | On | When the limit is exceeded, the oldest unstarred captures are deleted; favorites are protected. |

The Storage page also shows usage, lets you enforce cleanup now, and reset the game-rule catalog / export or import settings (`settings-export.json` in the library folder).

## Shortcuts

| Action | Default |
| --- | --- |
| Capture clip | F8 |
| Start/stop record | F9 |
| Screenshot | F10 |
| Show ClipVault | F7 |

Click a shortcut's button and press a new key combination; press Esc to cancel. Global hotkeys are re-registered when you save.

## Known limitations

The beta has open replay-loop issues (nominal pacing/timestamps, swallowed encode errors, F8/stop race safety, target-change timeline reset), uses one mixed audio track, has no trim workflow or per-game profiles, and applies resolution presets only with Fit. See the root README and CHANGELOG for details.
