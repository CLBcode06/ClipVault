# Storage and Library

## Default locations

| What | Where |
| --- | --- |
| Library root | `%LOCALAPPDATA%\ClipVault\Library` |
| Captures | `<root>\CaptureLibrary\Captures\<Category>\<slug>\` |
| Settings | `<root>\CaptureLibrary\settings.json` (and `settings-export.json` on export) |
| Game rules | `<root>\CaptureLibrary\games.json` |
| Temp files | `<root>\Temp` (partial recordings and replay encodes) |
| Root pointer | `%LOCALAPPDATA%\ClipVault\root.json` (remembers a custom `--root`) |
| Logs | `<root>\logs\clipvault.log` (with a rotated `.1` backup) |

Change the root in **Settings > Storage** or with `--root <folder>`. Moving the library migrates
existing captures.

## Folder layout

```
CaptureLibrary/
  settings.json
  games.json
  captures/  (index/metadata)
  Captures/
    Games/<game-name>/
      2026-12-19_00-35-10_clip_vault-001.mp4
    Browser/<site-or-page>/
      2026-12-19_00-38-43_shot_vault-001.png
    Applications/<app-title>/
    Desktop/desktop/
    Other/
```

Categories:

- **Games** — executable path or name matches a known game, a catalog rule, or a game window
  class (`UnityWndClass`, `UnrealWindow`, `Valve001`, `RunGame`).
- **Browser** — Chrome/Edge/Firefox/Brave/Opera/Vivaldi/Arc windows, grouped by the active site
  or page title.
- **Applications** — common desktop apps, grouped by title.
- **Desktop** — the screen when no foreground app window is active.
- **Other** — anything else.

Slugs are lowercase ASCII with dashes. Each capture gets a timestamped file name plus a
sequence suffix and a `metadata.json` record (title, duration, width, height, size, favorite).

## Recording and replay files

- F8 saves the previous N seconds from the rolling replay buffer to an MP4.
- F9 records until stopped and saves on the background finalize thread.
- F10 saves a lossless PNG screenshot.
- Interrupted F9 recordings are written in `<root>\Temp` as `partial_<pid>.mp4`; on restart,
  readable partials are imported as **Recovered recording** clips, while unreadable files are
  kept and reported rather than silently deleted.

## Automatic cleanup

With **Auto delete** on, saving a new capture while over **Max storage** removes the oldest
unstarred captures until total usage is under the limit again. Starred (favorite) items are never
deleted by cleanup. The Storage page can enforce the limit immediately and shows current usage
per item.

## Metadata and search

The library index stores each item's title, category, game/space, kind (`clip`/`screenshot`),
file path, duration, dimensions, size, creation time, and favorite flag. The dashboard's search
filters by title, game/space, category and file name.
