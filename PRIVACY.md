# Privacy statement

ClipVault runs entirely on your Windows PC.

- **What it captures:** the screen (the foreground game, browser page or app, or the selected
  monitor), the microphone you select, and the system/loopback audio of the default playback
  device, so that clips, screenshots and live recordings contain audio.
- **Where the data goes:** captures are saved to your library folder (`%USERPROFILE%\Videos\ClipVault`
  by default via the Windows Videos Known Folder, or the folder you choose in Settings).
  Settings, the game rules and a small diagnostic log (`logs\clipvault.log`) are stored in the
  same library folder.
- **No network use:** ClipVault does not upload, transmit or share screen images, audio,
  recordings, screenshots, settings or logs with anyone. It has no telemetry, no analytics
  and no account system.
- **Diagnostics and crash reports:** capture/encoder/audio/settings diagnostics are written to the
  local rolling log only, and when a panic occurs the panic message and backtrace are written to
  the local log file (with a fallback panic log under `%LOCALAPPDATA%\ClipVault\logs`) only. They
  are not sent anywhere. The log contains no audio data or file contents.
- **Deleting data:** all data lives in the library folder. Delete that folder (or individual
  captures in the dashboard) to remove it. The library folder location is saved in
  `%LOCALAPPDATA%\ClipVault\root.json`; deleting that file resets the location to the default
  Videos location. Existing installations may still point at a previously selected library
  folder until changed in Settings.

This statement covers the ClipVault application itself. Files you choose to share from your
library are outside its control.
