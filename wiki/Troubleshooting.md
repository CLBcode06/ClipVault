# Troubleshooting

## ClipVault is running but I can't see the window

ClipVault minimizes to the **system tray**. Click the tray icon (it may be in the overflow "^"
area) or press **F7** to show the dashboard. Closing the window with the X also hides it to the
tray; use **Exit** in the tray menu to quit.

## F8 says "Replay buffer is still filling"

The rolling buffer needs a moment after startup or after the foreground target changes. Wait a
second or two (the status bar shows the buffer state) and press F8 again. The buffer also pauses
while a live recording (F9) is running.

## A clip is shorter than expected

The replay buffer holds at most **Clip length** seconds (default 30 s) at the configured F8
frame rate (15 fps by default), or up to the 96 MiB replay payload budget (frames + audio,
shared with in-flight F8 saves; it is not a total process RAM limit). A high F8 frame rate or
resolution can make the budget the limiting factor; Settings shows an amber warning when the
budget cannot hold the configured clip length. If you change the target window (alt-tab), the buffer
starts over from empty so clips never mix different targets. Live recordings are limited by
**Clip length** as well.

## Audio is missing from a clip

- Check **Settings > Audio**: enable **Microphone** and/or **System audio** and pick the right
  microphone device.
- System audio uses WASAPI loopback on the **default output device** — set the game/voice chat's
  output as the Windows default playback device.
- The self-test's `audio_capture=mic:… system_loopback:…` line shows whether the endpoints could
  be opened. If both are `false`, check Windows privacy settings (Settings > Privacy >
  Microphone) and that a playback device exists.
- `--probe clip.mp4` prints `audio_track=true/false` and any audio error.

## The clip is HEVC and won't play in some players

ClipVault prefers **H.264** (broad compatibility) and only falls back to HEVC if the H.264
encoder cannot be configured. Some machines lack the HEVC Video Extensions for playback; the
in-app player decodes both. You can force **Encoder: H.264** in Settings.

## Recording memory usage / performance

The sink writer is throttled so recording memory stays bounded (typically ~200 MB). See
[Performance](Performance). If a machine lacks a hardware H.264 encoder, encoding is slower and
the recorder keeps real-time duration by spacing frames out; lower **FPS**, **Bitrate**, or
**Quality** in Settings to reduce load.

## A recording stops at a fixed length

Live recordings (F9) stop automatically at **Clip length** seconds (max 300). Press F9 again
earlier to stop and save.

## Captures are going into the wrong folder or the wrong game

ClipVault classifies the foreground window's executable and title. Games known by common window
classes/exes or title keywords are grouped as Games; browser windows are grouped by the active
site/page. Use the library's "Move" / re-classify options, or edit `games.json` rules (and the
Settings > Games & spaces page's catalog reset/export) to add a game. Exclusively fullscreen or
protected (DRM) content may not be capturable with WGC/Desktop Duplication.

## Hotkeys don't work

Another application may own the same key combination. The sidebar warning and the
**Settings > Shortcuts** rows name the shortcut that failed and why ("already in use by another
app", "blocked by an elevated window", "not a valid shortcut"); rebind it to a different key
combination and save.

## Something failed - where are the diagnostics?

ClipVault writes a rolling log to `<library>\logs\clipvault.log` (about 1 MB, with one
`clipvault.log.1` backup) recording capture, encoder, audio and settings errors, the capture
engine selected and the reason for fallbacks. If ClipVault crashes, a panic message and backtrace
are written there too before the process exits. The log contains no audio data or file contents.

## A recording was interrupted (crash or power loss)

The recording file is written to `<library>\Temp\partial_<pid>.mp4` and finished when recording
stops. On the next start ClipVault checks that folder: a readable recording is imported into the
library as a "Recovered recording" clip, and an unfinished one is kept where it is and its path
is shown in the status bar and the log (it may not play because it was never finalized).

## Storage cleanup deleted a clip

With **Auto delete** on, the oldest unstarred captures are removed to stay under **Max storage**.
Star (favorite) items you want to keep. Turn auto delete off if you don't want automatic
cleanup.

## Known limitations

- An Unlimited replay frame rate is bounded by the capture pipeline and the 96 MiB budget, so
  the buffer may hold far less than the clip length at very high frame rates.
- Buffered replay frames are JPEG-compressed in memory (lossless PNG is used for screenshots).
- GPU adapter selection is saved and attempted, but not validated on multi-GPU machines.
- Tested on Windows 11 x64 only; exclusive fullscreen / anti-cheat protected games were not
  tested.
- The encoder selection is a preference: fallback to the other codec can happen if the preferred
  one cannot be configured for the active resolution.
