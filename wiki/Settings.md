# Settings

Open **Settings** in the dashboard sidebar. Changes apply when you press **Save changes**
(shortcuts and some capture settings restart the replay buffer).

## General

| Setting | Default | Description |
| --- | --- | --- |
| Start with Windows | Off | Adds a shortcut to the user Startup folder. |
| Launcher | Xbox Game Bar | Preferred launcher label shown in the app (informational). |

## Capture

| Setting | Default | Description |
| --- | --- | --- |
| Clip length | 30 s (5–300) | Length of the replay buffer (previous N seconds saved on F8) and maximum length of a live F9 recording. |
| FPS | 60 (30/60/120) | Target frame rate for live recording. The replay buffer uses 15 fps. |
| Bitrate | 12 Mbps (2–100) | Base encoder bitrate. |
| Quality | High (Low/Medium/High/Ultra) | Scales the encoder bitrate: Low 0.5×, Medium 0.75×, High 1×, Ultra 1.5×. |
| Encoder | Auto (Auto/H.264/H.265) | Preferred video codec. H.264 is tried first when Auto; falls back to the other codec if unavailable. |
| GPU | Auto | Preferred DXGI adapter for capture. |
| Direct capture (WGC) | On | Use Windows Graphics Capture for the target window; otherwise / on failure, Desktop Duplication and then GDI. |
| Capture cursor | On | Include the mouse cursor in window captures. |

## Audio

| Setting | Default | Description |
| --- | --- | --- |
| Microphone | Off | Capture the microphone into clips. Pick the device below it (Default or a specific capture endpoint). |
| System audio | On | Capture what is playing on the default output device (WASAPI loopback — "recipient" audio in voice chat/games). |

Both sources are mixed to 48 kHz stereo and written as an AAC track. If a device is unavailable
the other source still records.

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
