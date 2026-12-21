# Troubleshooting

## ClipVault is running but I can't see the window

ClipVault can live in the **system tray**. Click the tray icon (it may be in the overflow "^"
area) or press **F7** to show the dashboard. Whether closing with the X hides to the tray is
controlled by **Close to system tray** in Settings: new installations default it **off**
(so X exits), while settings migrated from schema v3 or older enable it to preserve the old
behaviour. If Close to system tray is on, use **Exit** in the tray menu to quit. When
**Confirm exit while recording** is on and a recording is active as the window close would hide
it, ClipVault asks before stopping/saving and exiting.

## F8 says "Replay buffer is still filling"

The rolling buffer needs a moment after startup or after the foreground target changes. Wait a
second or two (the status bar shows the buffer state) and press F8 again. The buffer also pauses
while a live recording (F9) is running, and during the 15-second alt-tab grace period while an ineligible app is foreground. If the buffer was stopped between the readiness check and
the save, 0.5.1 reports that it stopped before the clip could be captured instead of panicking.

## A clip is shorter than expected

The replay buffer holds at most **F8 replay length** seconds (default 30 s) at the configured F8
frame rate. It is also limited by the **adaptive replay payload budget**: at startup 0.5.1 selects
`min(physical RAM / 8, available RAM / 2)`, clamped to **64 MiB..1 GiB** (256 MiB fallback), for
video payload plus audio shared with in-flight F8 saves. It is not a total process RAM limit.
High-resolution or high-entropy footage can reach the budget before the configured duration;
Settings shows an amber warning when the estimated budget cannot hold full F8 length. If you
change the target window, the buffer starts over so clips never mix different targets.

## F9 recording does not stop by itself

That is expected in 0.5.1. Press **F9** again to stop and save. ClipVault still stops early if
capture or encoding fails or the output volume runs low (below the low-disk guard threshold).

## Start with Windows does not take effect

Open **Settings > Storage** and check **Start ClipVault with Windows**, then save settings. It
runs `reg.exe` against the current user's
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `ClipVault`; no administrator rights
are required. Enabling stores the current executable path in quotes. If saving reports an error,
check `<library>\logs\clipvault.log` for the startup registration error. Turning the setting off
queries and removes the value; an absent value is treated as already disabled. If you uninstall
ClipVault while this setting is on, review that Run entry manually.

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

ClipVault prefers **H.264** (broad compatibility) and falls back to HEVC when needed for live
recording or when HEVC is available and selected. Some machines lack the HEVC Video Extensions
for playback; the in-app player decodes both. You can force **Encoder: H.264** in Settings. The
continuous replay ring is always H.264; selecting **Encoder: H.265** makes F8 use the JPEG + PCM
buffer and prefer HEVC when encoding the saved clip, falling back to H.264 if HEVC setup fails.

## Recording memory usage / performance

Live recording streams samples directly to the Media Foundation MP4 writer, so the full session
is not buffered in memory. Historical 0.4.0 process measurements are around 160–200 MB working
set; see [Performance](Performance). If a machine lacks a hardware H.264 encoder, encoding is
slower and frames can become sparser; lower **FPS**, **Bitrate**, or **Quality** in Settings to
reduce load. The adaptive replay payload budget is separate from process RAM and is computed at
startup, not dynamically resized.

## A recording stops unexpectedly

If F9 stops without you pressing it, check `<library>\logs\clipvault.log` for the stop reason.
Likely causes are capture/encoder failure or low free disk space (recording stops cleanly below
the disk guard threshold and reports the reason). Partial recordings are recovered from
`<library>\Temp` on next start when readable. Exiting ClipVault while recording stops the clip
and waits up to about 30 seconds for finalisation to finish before the window closes.

## Hover preview is using CPU

Open **Settings** and set **Hover preview FPS** to 10 or 15 FPS. The setting throttles only muted
clip-card hover previews; it does not affect F8/F9 capture or the full in-app player.

## Captures are going into a different folder than expected

0.5.1 separates new captures into
`<root>\CaptureLibrary\Videos\Games|Other\<target>\` for clips/recordings and
`<root>\CaptureLibrary\Screenshots\Games|Other\<target>\` for screenshots. New installations
default the root to `<Windows Videos known folder>\ClipVault` (for example
`%USERPROFILE%\Videos\ClipVault`), while upgrades keep the saved root pointer and can still show
legacy files from `<root>\CaptureLibrary\Captures\<Category>\<slug>\`.

Use **Settings > Storage > Library folder** to choose a custom root or **Restore** to return to
the default Videos root. Changing the root is blocked while recording and does not delete the old
root's files. ClipVault classifies the foreground window's executable and title; games known by
common window classes/exes or title keywords are grouped as Games, while other targets go into
Other for new captures. Use the library's Move/re-classify options or edit `games.json` rules
(and the Settings > Games & spaces page's catalog reset/export) to adjust classification.
Exclusive fullscreen or protected (DRM) content may not be capturable with WGC/Desktop
Duplication.

## Hotkeys don't work

Another application may own the same key combination. The sidebar warning and the
**Settings > Shortcuts** rows name the shortcut that failed and why ("already in use by another
app", "blocked by an elevated window", "not a valid shortcut"); rebind it to a different key
combination and save.

## Something failed - where are the diagnostics?

ClipVault writes a rolling log to `<library>\logs\clipvault.log` (about 1 MB, with one
`clipvault.log.1` backup) recording capture, encoder, audio and settings errors, the capture
engine selected and the reason for fallbacks. Replay encoder failures and recovery attempts are
logged too. If ClipVault crashes, a panic message and backtrace are written there before the
process exits. The log contains no audio data or file contents.
Report bugs with the log and exact steps on the [issue tracker](https://github.com/CLBcode06/ClipVault/issues).
For a Defender false positive, verify the published zip checksum sidecar and the separate installer
`.exe.sha256` sidecar (plus `SHA256SUMS.txt` inside the zip), then submit the exact flagged
executable or installer to Microsoft's
[Security Intelligence portal](https://www.microsoft.com/en-us/wdsi/filesubmission). See
[Windows release trust](https://github.com/CLBcode06/ClipVault/blob/main/docs/WINDOWS_RELEASE_TRUST.md).

## `--self-test` reports live_clip failed or times out

This is a known limitation of the automated self-test script in 0.5.1: its live-recording check
starts unlimited-duration F9 recording and waits for a finalized clip, but does not issue the
second F9 stop itself. It can therefore time out while the recording is still running and leave
later replay checks incomplete. This does not by itself mean manual F9 recording is broken; check
manual F9 stop/save behavior and the log. The unit test suite and Windows CI still run and pass
independently. Do not treat a self-test failure as proof that every capture path is validated or
as a substitute for manual testing.

## A recording was interrupted (crash or power loss)

The recording file is written to `<library>\Temp\partial_<pid>.mp4` and finished when recording
stops. On the next start ClipVault checks that folder: a readable recording is imported into the
library as a "Recovered recording" clip, and an unfinished one is kept where it is and its path
is shown in the status bar and the log (it may not play because it was never finalized).

## Storage cleanup deleted a clip

With **Automatic cleanup** on, the oldest unstarred captures are removed to stay under **Maximum
storage**. Star (favorite) items you want to keep. Turn automatic cleanup off if you don't want
automatic cleanup.

## Known limitations

- The continuous replay ring requires a hardware H.264 encoder; otherwise ClipVault falls back to
  JPEG frames + PCM audio. H.265 selection uses JPEG buffering and prefers HEVC at save time with
  H.264 fallback.
- Open issue **#37** tracks remaining F8 replay capture A/V sync work (initial encoded-replay audio
  chunk overlap; real-game 60/144 FPS validation). Open issue **#48** tracks the missing first-run
  prompt and default gating of uncatalogued games (the 15-second alt-tab grace period and **Mark
  as game** action are implemented in 0.5.1). Implementation fixes for #38, #39, #40, #44, #47 and
  #49 are included in 0.5.1.
- `--self-test` can time out in its live-recording step because the script does not press the
  second F9 stop; this is a known script limitation, not evidence that manual F9 recording is
  broken.
- The adaptive replay payload budget is not a process RAM cap; high-resolution/high-entropy content
  can hold a much shorter window than the configured F8 length, and Windows reports available
  memory at startup only.
- Audio is one mixed 48 kHz stereo AAC track; separate microphone/system tracks are not
  implemented.
- Trim/editing and per-game profiles are not available.
- GPU adapter selection is saved and attempted, but not validated on multi-GPU machines.
- The release is generally tested on Windows 11 x64; extended gameplay, hardware/driver
  combinations, exclusive fullscreen and anti-cheat protected games should be tested on your
  machine.
- No publisher signing certificate is configured by default; installer and executable can be
  unsigned and Windows Defender/SmartScreen warnings are still possible.
