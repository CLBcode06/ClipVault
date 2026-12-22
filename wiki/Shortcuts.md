# Shortcuts

## Global hotkeys (work from any application)

| Key | Action |
| --- | --- |
| **F8** | Save a clip of the **previous** N seconds from the replay buffer |
| **F9** | Start/stop an unlimited-duration live recording |
| **F10** | Take a screenshot |
| **F7** | Show / hide the ClipVault dashboard |

All four can be rebound in **Settings > Shortcuts** (use the rebind button and press the desired
key combination, e.g. `Ctrl+Shift+F8`). Hotkeys are registered with Windows `RegisterHotKey`; if
another application owns the same combination, the Settings screen shows which shortcuts were
not registered.

## In-app player

When a clip is open in the preview modal:

| Key | Action |
| --- | --- |
| **Space** | Play / pause |
| **← / →** | Seek −5 s / +5 s |
| **M** | Mute / unmute |
| **R** | Replay from the start |
| **Esc** | Close the player |

You can also click the transport buttons, drag or click on the seek bar, and use the buttons in
the modal.

## Tray menu

Right-click the notification-area icon:

- **Open ClipVault** — show the dashboard
- **Settings** — open the Settings page
- **Save clip** — same as F8
- **Start/stop record** — same as F9
- **Take screenshot** — same as F10
- **Exit** — explicit exit; stops any active recording and waits for clip finalisation to finish before exiting
