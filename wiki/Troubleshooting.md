# Troubleshooting

## ClipVault is running but I can't see the window

ClipVault can live in the **system tray**. Click the tray icon (it may be in the overflow "^"
area) or press **F7** to show the dashboard. Whether closing with the X hides to the tray is
controlled by **Close to system tray** in Settings: new installations default it **off**
(so X exits), while settings migrated from schema v3 or older enable it to preserve the old
behaviour. If Close to system tray is on, use **Exit** in the tray menu to quit. When
**Confirm exit while recording** is on and a recording is active as the window close would hide
it, ClipVault asks before stopping/saving and exiting.

## F8 says "Replay buffer is still filling" or rejects the target

The rolling buffer needs a moment after startup, a target change or a capture restart. Replay
startup waits for a target/size to remain stable for 5 seconds and preflights the first frame before
opening audio/encoders; wait a moment (the status bar shows the buffer state) and press F8 again.
The encoded ring can save once it has at least two video samples and a keyframe; JPEG replay needs
at least two buffered frames. The buffer also pauses while a live recording (F9) is running, and
during the 15-second alt-tab grace period while an ineligible app is focused. If the buffer stopped
between the readiness check and the save, ClipVault reports that it stopped before the clip could
be captured instead of panicking. F8 also reports target rejection reasons: a non-game window
requires **Mark as game** or **Clip on any target**, and Windows shell/system surfaces (Desktop,
Search, Start, shell hosts) are always rejected. Browser windows are treated as non-game.

## A clip is shorter than expected

The replay buffer holds at most **F8 replay length** seconds (default 30 s) at the configured F8
frame rate. It is also limited by the **adaptive replay payload budget**: at startup 0.6.0 selects
`min(physical RAM / 8, available RAM / 2)`, clamped to **64 MiB..1 GiB** (256 MiB fallback), for
video payload plus audio shared with in-flight F8 saves. It is not a total process RAM limit.
High-resolution or high-entropy footage can reach the budget before the configured duration;
Settings shows an amber warning using the active path's estimate (encoded H.264 bitrate + AAC rate
for the continuous ring, or the high-detail JPEG + PCM estimate for the fallback). If you change
the target window, the buffer starts over so clips never mix different targets. An encoded drain
also backs up to the nearest preceding IDR keyframe (up to one GOP before the cutoff); if the
configured window has not filled yet, F8 saves the available footage and reports how much was
buffered.

## F9 recording does not stop by itself

That is expected in 0.6.0. Press **F9** again to stop and save. ClipVault still stops early if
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
- The direct MP4 writer only writes an audio track when a valid AAC configuration is available;
  otherwise it declines the stream and the Media Foundation fallback mux is used. If Media
  Foundation also supplies no AAC user data, the fallback may produce video-only output; check the
  log for writer/remux diagnostics.

## The clip is HEVC and won't play in some players

ClipVault prefers **H.264** (broad compatibility) and falls back to HEVC when needed for live
recording or when HEVC is available and selected. Some machines lack the HEVC Video Extensions
for playback; the in-app player decodes both. You can force **Encoder: H.264** in Settings. The
continuous replay ring is H.264 (hardware preferred, continuous software H.264 fallback accepted
with a higher-CPU warning); selecting **Encoder: H.265** makes F8 use the JPEG + PCM buffer and
prefer HEVC when encoding the saved clip, falling back to H.264 if HEVC setup fails.

## Recording memory usage / performance

Live recording streams samples directly to the Media Foundation MP4 writer, so the full session
is not buffered in memory. Encoded F8 clips drain encoded samples into the native MP4 writer
(with Media Foundation mux fallback) without re-encoding, while JPEG replay uses Media Foundation
re-encoding. Historical 0.4.0 process measurements are around 160–200 MB working set; see
[Performance](Performance). No new end-to-end process memory benchmark is claimed for 0.6.0. If a
machine lacks a hardware H.264 encoder, the continuous ring may use software H.264 with higher CPU
usage (or fall back to JPEG); lower **FPS**, **Bitrate**, or **Quality** in Settings to reduce
load. The adaptive replay payload budget is separate from process RAM and is computed at startup,
not dynamically resized.

## A recording stops unexpectedly

If F9 stops without you pressing it, check `<library>\logs\clipvault.log` for the stop reason.
Likely causes are capture/encoder failure or low free disk space (recording stops cleanly below
the disk guard threshold and reports the reason). Partial recordings are recovered from
`<library>\Temp` on next start when readable. Exiting ClipVault while recording stops the clip
and waits up to about 30 seconds for finalisation to finish before the window closes.

## Hover preview is using CPU or not playing

Clip-card hover previews were restored in v0.6.2. After a 250 ms hover debounce, ClipVault opens the
original saved MP4 in the silent video-only player on a background worker (`clipvault-hover-preview`)
and plays it at the **Hover preview FPS** cadence (10, 15 or 30 FPS). Only one preview player is
active at a time; moving to another card, leaving the card, opening the preview modal or switching to
Settings cancels the previous preview. The preview does not create proxy/preview files, re-encode
clips or play audio. A muted preview decode still uses some CPU and memory while active; failed
opens are logged and are not retried until the hover target changes. Posters and thumbnails continue
to load asynchronously. The setting does not affect F8/F9 capture or the full in-app player.

## Captures are going into a different folder than expected

0.6.0 keeps new captures in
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
Duplication. Settings schema v7 clears **Clip on any target** once on upgrade; re-enable it in
Settings if you want F8 on desktop/apps, or use **Mark as game** for an uncatalogued game.

## Hotkeys don't work

Another application may own the same key combination. The sidebar warning and the
**Settings > Shortcuts** rows name the shortcut that failed and why ("already in use by another
app", "blocked by an elevated window", "not a valid shortcut"); rebind it to a different key
combination and save.

## Something failed - where are the diagnostics?

ClipVault writes a rolling log to `<library>\logs\clipvault.log` (about 1 MB, with one
`clipvault.log.1` backup) using a bounded background writer, recording startup stages, capture
backend/preflight/fallback diagnostics, GPU selection, WGC/COM/readback timeouts, encoder
activation/priming/health, replay pause/resume/F8 timings, audio and settings errors, and player
GDI/audio timing. The log contains no audio data or file contents. If ClipVault crashes, a panic
message and backtrace are written synchronously to the log (with a fallback panic log under
`%LOCALAPPDATA%\ClipVault\logs`) before the process exits. If the disk stalls, the background
writer may drop log lines rather than block capture/replay.
Report bugs with the log and exact steps on the [issue tracker](https://github.com/CLBcode06/ClipVault/issues).
For a Defender false positive, verify the published zip checksum sidecar and the separate installer
`.exe.sha256` sidecar (plus `SHA256SUMS.txt` inside the zip), then submit the exact flagged
executable or installer to Microsoft's
[Security Intelligence portal](https://www.microsoft.com/en-us/wdsi/filesubmission). See
[Windows release trust](https://github.com/CLBcode06/ClipVault/blob/main/docs/WINDOWS_RELEASE_TRUST.md).

## `--self-test` reports live_clip failed or times out

The 0.6.0 self-test was corrected to wait for recording startup, record for two seconds, send the
second F9 toggle to stop, and wait for a newly saved clip count rather than accepting an older clip.
It reports the selected H.264 encoder name and hardware/software acceleration, compares F8 replay
duration with wall-clock fill time, and exits non-zero with a failure summary if checks fail. It
still depends on a real Windows desktop session, capture devices and audio endpoints, and does not
probe H.265/HEVC. A timeout may indicate an environment limitation or capture/encoder problem; check
`clipvault.log` and do not treat a self-test failure as proof that manual recording is broken or a
passing unit-test suite as full gameplay validation. Real-world A/V synchronisation checks remain
necessary.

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

- The continuous replay ring prefers hardware H.264 and accepts a continuous software H.264
  fallback at startup/target changes with a higher-CPU warning; resize/recovery replacements still
  require hardware and stop replay otherwise. When no usable H.264 path exists, ClipVault falls
  back to JPEG frames + PCM audio. H.265 selection uses JPEG buffering and prefers HEVC at save
  time with H.264 fallback; there is no continuous HEVC ring.
- The direct MP4 writer supports H.264 + optional AAC-LC 48 kHz stereo, monotonic timestamps, an
  initial keyframe and 32-bit sizes/offsets; unsupported streams fail closed to the Media
  Foundation mux fallback, which may omit audio without AAC user data.
- Open issue **#37** tracks remaining real-game F8 replay capture A/V sync validation across
  representative hardware and 60/144 FPS workloads. Replay timing/alignment improvements are
  implemented, but they do not by themselves prove every real-world synchronization case is
  solved. Open issue **#48** has the 15-second alt-tab grace period, **Mark as game** and schema v7
  game-only upgrade default implemented, but there is no first-run target-policy prompt and
  Windows system surfaces are always rejected.
- Hover preview decoding uses a second silent Media Foundation reader while a clip card is hovered; the open is debounced and performed off the UI thread, but the additional decode can still use CPU and memory while active. It does not create preview files or play audio.
- The adaptive replay payload budget is not a process RAM cap; high-resolution/high-entropy content
  can hold a much shorter window than the configured F8 length, and Windows reports available
  memory at startup only.
- Audio is one mixed 48 kHz stereo AAC track; separate microphone/system tracks are not
  implemented.
- Trim/editing and per-game profiles are not available.
- CPU scaling uses f32 interpolation and precomputed axis maps; GPU scaling is not implemented.
  Automatic GPU adapter selection prefers a high-VRAM non-software adapter and falls back to the
  target monitor's adapter, but multi-GPU/driver behaviour has not been exhaustively validated.
- The release is generally tested on Windows 11 x64; extended gameplay, hardware/driver
  combinations, exclusive fullscreen and anti-cheat protected games should be tested on your
  machine. CI and synthetic tests do not substitute for gameplay validation.
- No publisher signing certificate is configured by default (none is configured for v0.6.0);
  installer and executable are unsigned and Windows Defender/SmartScreen warnings are still
  possible. The Setup `.exe` is not Authenticode-signed by the workflow even when signing secrets
  are configured for the embedded executable.
