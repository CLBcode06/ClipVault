# Settings

Open **Settings** in the dashboard sidebar. Changes apply when you press **Save changes**
(shortcuts and some capture settings restart the replay buffer). Saving settings also synchronises
the per-user **Start with Windows** registration.

Settings files use **schema version 7**. Existing files from older schemas are migrated on load
and retain their existing options, including the schema v3 hover-preview FPS preference. During
migration to schema v7, **Clip on any target** is reset to Off once so F8 only clips recognised
games by default; users can explicitly enable it again in Settings. There is no first-run
target-policy prompt. Settings
from schema v3 and older enable **Close to system tray** to preserve the previous window-close
behaviour and enable **Confirm exit while recording**. New installations default to Close to
system tray off and Confirm exit while recording on. Unreadable settings files are preserved as
`settings.json.corrupt` before defaults are used.

## Storage and application behaviour

| Setting | Default | Description |
| --- | --- | --- |
| Maximum storage | 40 GB (1–2048) | Storage limit. When exceeded, the oldest unstarred captures are deleted; favorites are protected. |
| Library folder | `<Videos known folder>\ClipVault` | Root for `CaptureLibrary` (media, index, settings, game rules) and `Temp`. Browse to or type a path, or press **Restore** to return to the default Videos Known Folder root. Changing the root is disabled while recording; existing files at the old root are left in place. |
| Automatic cleanup (Auto delete) | On | Remove the oldest unstarred captures when the limit is exceeded; starred items stay. |
| Start ClipVault with Windows | Off | Registers the current executable in the current user's `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` key under `ClipVault`. No administrator rights are required. The registration is synchronised on startup and when settings are saved. |
| Close to system tray | Off (new); On after migration from schema < 4 | When on, the window X button hides ClipVault to the tray. When off, the X button exits (stopping any active recording and waiting for finalisation). An explicit tray Exit always exits. |
| Confirm exit while recording | On | When Close to system tray is on, asks before the window close stops an active recording and exits. Unsaved settings changes also prompt before being discarded. Explicit tray Exit is an exit action and follows the direct exit path. |

The Storage page also shows usage, lets you enforce cleanup now, and reset the game-rule
catalog. Settings export/import (`settings-export.json`) lives in the library folder.

The actual media folders are inside the root's `CaptureLibrary`:
`<root>\CaptureLibrary\Videos\Games|Other\<target>\` and
`<root>\CaptureLibrary\Screenshots\Games|Other\<target>\`. Legacy `Captures\` files remain
indexed and are not moved.

## Capture

| Setting | Default | Description |
| --- | --- | --- |
| F8 replay length | 30 s (5–300) | Rolling replay-window duration saved by F8. It also bounds how much history can be held and is separate from F9 duration. The adaptive replay budget may hold a shorter window at high resolution/high entropy; Settings shows an amber warning when estimated capacity is below the configured length. |
| Replay frame rate (F8) | 15 fps | Frame rate of the rolling replay buffer: **24/30/60/120/144** presets or a custom **1–512** value. Independent of F9. |
| Recording frame rate (F9) | 60 fps | Frame rate for live recording: the same **24/30/60/120/144** presets and custom **1–512** range. Independent of F8. |
| Hover preview FPS | 15 fps | **10, 15, or 30 FPS** cadence for the muted clip-card hover previews restored in v0.6.2. Opening is debounced by 250 ms and runs on a background worker; it does not change F8/F9 capture or normal player playback. |
| Replay resolution (F8) | Native | 720p/1080p/1440p/4K (aspect ratio preserved) or Native. |
| Recording resolution (F9) | Native | Same presets, applied to live recordings. |
| Resolution behavior | Automatic | A resolution preset always fits the source into the exact preset size with letterboxing/pillarboxing. Native preserves the source size (odd dimensions are padded to even). The old scaling setting is retained only for settings-file compatibility. |
| Bitrate | Recommended | **Recommended** is derived from resolution, frame rate and quality. **Custom** lets you type a value (2–200 Mbps); an amber warning appears when it is far outside the recommended range. |
| Quality | High (Low/Medium/High/Ultra) | Scales the encoder bitrate: Low 0.5×, Medium 0.75×, High 1×, Ultra 1.5×. |
| Encoder | Auto (Auto/H.264/H.265) | Preferred video codec. For Auto/H.264, F8 uses the continuous H.264/AAC ring (hardware preferred, continuous software H.264 fallback accepted with a higher-CPU warning) and writes encoded samples directly with the native MP4 writer, with Media Foundation mux as fallback. When H.265 is selected it uses the JPEG + PCM ring and prefers HEVC for the saved clip, falling back to H.264 if unavailable. |
| GPU | Auto | Preferred DXGI adapter for capture. |
| Direct capture (WGC) | On | Use Windows Graphics Capture for the target window; otherwise / on failure, Desktop Duplication and then GDI. |
| Capture cursor | On | Include the mouse cursor in window captures. |
| Clip on any target | Off | When off, F8 runs for recognised games. A 15-second grace period preserves the last game buffer while briefly alt-tabbing to an ineligible app; buffering pauses and audio is discarded during that time. For an uncatalogued game, use **Mark as game** on the Home target card to add its executable to your catalog; alternatively enable this setting to allow F8 on any foreground app. Windows shell/system surfaces (Desktop, Search, Start, shell hosts) are always rejected, and browsers are classified as non-game. Schema v7 clears this setting once on upgrade; there is no first-run prompt. F9 works everywhere. |

Frame rates are chosen from the presets (24/30/60/120/144) or a custom value from 1 to 512;
there is no "Unlimited" frame-rate option. F9 recording duration is unlimited until stopped;
F8's replay window remains bounded by **F8 replay length** and the adaptive replay payload budget.

## Audio

| Setting | Default | Description |
| --- | --- | --- |
| Microphone | Off | Capture the microphone into clips. Pick the device below it (Default or a specific capture endpoint). |
| System audio | On | Capture what is playing on the default output device (WASAPI loopback — "recipient" audio in voice chat/games). |

Both sources are mixed to 48 kHz stereo and written as one AAC track. Separate tracks are not
implemented. If a device is unavailable the other source still records.

## Replay memory budget

The replay payload budget is computed once at startup using Windows `GlobalMemoryStatusEx`:
`min(physical RAM / 8, currently available RAM / 2)`, clamped to **64 MiB..1 GiB**, with a
**256 MiB** fallback if the query fails. The live replay buffer and any in-flight F8 save share
this single budget. It counts replay payload only (encoded/JPEG video bytes and PCM audio), not
total process RAM. The previous fixed **96 MiB** default is no longer used in 0.6.0. Settings uses
the active encoded bitrate + 192 kbps AAC estimate when the encoded ring is running, or the
high-detail JPEG + PCM estimate for the fallback path, and shows an amber warning when the
estimated window is shorter than the configured F8 length. Debug builds detect replay-memory
over-release; one recycled compressed JPEG output allocation and the reusable RGB conversion
scratch stay outside the payload account.

## Shortcuts

| Action | Default |
| --- | --- |
| Capture clip | F8 |
| Start/stop record | F9 |
| Screenshot | F10 |
| Show ClipVault | F7 |

Click a shortcut's button and press a new key combination; press Esc to cancel. Global hotkeys
are re-registered when you save.
