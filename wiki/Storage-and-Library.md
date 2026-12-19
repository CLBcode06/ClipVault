# Storage and Library

## Default locations

| What | Where |
| --- | --- |
| Library root | `%LOCALAPPDATA%\ClipVault\Library` |
| Captures | `<root>\CaptureLibrary\Captures\<Category>\<slug>\` |
| Settings | `<root>\CaptureLibrary\settings.json` (and `settings-export.json` on export) |
| Game rules | `<root>\CaptureLibrary\games.json` |
| Temp files | `<root>\Temp` (partial recordings and replay encodes) |
| Root pointer | `%LOCALAPPDATA%\ClipVault\root.txt` (remembers a custom `--root`) |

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
    Desktop/
    Other/
```

Categories:

- **Games** — executable path or name matches a known game, a catalog rule, or a game window
  class (`UnityWndClass`, `UnrealWindow`, `Valve001`, `RunGame`).
- **Browser** — Chrome/Edge/Firefox/Brave/Opera/Vivaldi/Arc windows, grouped by the active site
  (from the window title, e.g. YouTube, GitHub) or the page title.
- **Applications** — common desktop apps (Notepad, VS Code, browsers' siblings, Discord, etc.).
- **Desktop** — the screen (no foreground app window).
- **Other** — anything else.

Slugs are lowercase ASCII with dashes. Each capture gets a timestamped file name plus a
sequence suffix and a `metadata.json` record (title, duration, width, height, size, favorite).

## Automatic cleanup

With **Auto delete** on, saving a new capture while over **Max storage** removes the oldest
unstarred captures until the total is under the limit again. Starred (favorite) items are never
deleted by cleanup. The Storage page can enforce the limit immediately and shows the current
usage per item.

## Metadata and search

The library index stores each item's title, category, game/space, kind (`clip`/`screenshot`),
file path, duration, dimensions, size, creation time, and favorite flag. The dashboard's search
filters by title, game/space, category and file name.
