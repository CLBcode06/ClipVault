# Storage and Library

## Default locations

| What | Where |
| --- | --- |
| Library root (fresh install) | `<Windows Videos known folder>\ClipVault`, typically `%USERPROFILE%\Videos\ClipVault` (or a redirected/OneDrive location Windows reports) |
| Existing-install root | Preserved from the saved root pointer, typically the previous `%LOCALAPPDATA%\ClipVault\Library` |
| New videos | `<root>\CaptureLibrary\Videos\Games\<slug>\` or `<root>\CaptureLibrary\Videos\Other\<slug>\` |
| New screenshots | `<root>\CaptureLibrary\Screenshots\Games\<slug>\` or `<root>\CaptureLibrary\Screenshots\Other\<slug>\` |
| Legacy captures (still indexed) | `<root>\CaptureLibrary\Captures\<Category>\<slug>\` and older direct-under-`CaptureLibrary` files |
| Settings | `<root>\CaptureLibrary\settings.json` (and `settings-export.json` on export) |
| Game rules | `<root>\CaptureLibrary\games.json` |
| Library index | `<root>\CaptureLibrary\library.json` |
| Temp files | `<root>\Temp` (partial recordings and replay encodes) |
| Root pointer | `%LOCALAPPDATA%\ClipVault\root.json` (remembers a custom root and persisted default) |
| Logs | `<root>\logs\clipvault.log` (with a rotated `.1` backup) |

The default root is resolved with the Windows Videos Known Folder API (`SHGetKnownFolderPath`
with `FOLDERID_Videos`), so redirected folders are respected where Windows resolves them. If that
fails, ClipVault falls back to `%USERPROFILE%\Videos\ClipVault`; if environment lookup also
fails, it uses the temp directory's `Videos\ClipVault`.

## Folder layout

New media:

```text
CaptureLibrary/
  settings.json
  games.json
  library.json
  Videos/
    Games/<game-name>/
      2026-12-20_10-30-00_clip_vault-001.mp4
    Other/<target-or-app>/
      2026-12-20_10-32-00_clip_vault-001.mp4
  Screenshots/
    Games/<game-name>/
      2026-12-20_10-31-00_shot_vault-001.png
    Other/<target-or-app>/
      2026-12-20_10-33-00_shot_vault-001.png
  Captures/                    (legacy v0.4.x and older; scanned, not written by v0.6.0)
    Games/<game-name>/
    Browser/<site-or-page>/
    Applications/<app-title>/
    Desktop/desktop/
    Other/<slug>/
```

New captures use **Games** when the target is confidently identified as a game and **Other**
otherwise; the game/target display name is slugified into the folder name. Legacy category
folders (`Browser`, `Applications`, `Desktop`, `Other`) remain visible through the library index.

Slugs are lowercase ASCII with dashes. Each capture gets a timestamped file name plus a
sequence suffix and a `metadata.json` record (title, duration, width, height, size, favorite).

## Upgrading from v0.4.x

- The saved root pointer is kept, so existing libraries and settings remain at their original
  location. Existing settings are migrated to schema v7 while preserving preferences, including
  hover-preview FPS; schema v7 clears **Clip on any target** once on upgrade (the setting can be
  re-enabled in Settings), and schema v6 enables Windows Graphics Capture direct capture for older
  installations. Old schema-v3-and-older files enable close-to-system-tray to preserve prior
  window-close behaviour.
- Legacy `Captures\` content is scanned into the library and is **not moved or deleted** during
  upgrade.
- New captures after upgrade are written into the new `Videos\` and `Screenshots\` trees under
  the same `CaptureLibrary` root.

## Changing or restoring the root

- **Settings > Storage > Library folder** lets you browse to or type another root; **Restore**
  switches back to the default Videos root.
- Root changes are blocked while a recording is active.
- When switching to a different root, ClipVault opens the new library and copies existing media
  files and `metadata.json` sidecars from the previous root into it, leaving the old root's files
  on disk. Ensure there is enough disk space for the copy. Settings are stored in the newly
  opened library's `CaptureLibrary\settings.json`; the previous library is not deleted.
- `--root <folder>` selects a root for that run and saves it as the pointer; `CLIPVAULT_LIBRARY`
  can also override the location.

## Recording and replay files

- F8 saves the previous N seconds from the rolling replay buffer to an MP4 in the `Videos` tree:
  encoded H.264/AAC samples go through the native non-fragmented MP4 writer (temporary
  `.mp4-writing` file with atomic rename) first, falling back to the Media Foundation mux path if
  direct writing fails; JPEG + PCM buffering uses Media Foundation re-encoding on the save worker.
- F9 records until stopped and saves on the background finalize thread into the `Videos` tree;
  stopping on exit waits for finalisation before the window closes.
- F10 saves a lossless PNG screenshot into the `Screenshots` tree.
- Interrupted F9 recordings are written in `<root>\Temp` as `partial_<pid>.mp4`; on restart,
  readable partials are imported as **Recovered recording** clips, while unreadable files are
  kept and reported rather than silently deleted.

## Clip preview storage

- Hover previews decode the original saved MP4 directly; they do not generate or retain separate preview-video files.
- Poster/thumbnail frames and active hover-player frames are held in memory. They are discarded when no longer needed and are not indexed as library captures.
- Preview playback therefore does not add files under CaptureLibrary or Temp, does not count toward the storage limit, and does not create extra cleanup candidates. Automatic cleanup continues to remove only eligible indexed captures.

## Automatic cleanup

With **Auto delete** on, saving a new capture while over **Max storage** removes the oldest
unstarred captures until total usage is under the limit again. Starred (favorite) items are never
deleted by cleanup. The Storage page can enforce the limit immediately and shows current usage
per item. Cleanup only removes indexed captures; it does not run over arbitrary files outside the
library index.

## Metadata and search

The library index stores each item's title, category, game/space, kind (`clip`/`screenshot`),
file path, duration, dimensions, size, creation time, and favorite flag. The dashboard's search
filters by title, game/space, category and file name.
