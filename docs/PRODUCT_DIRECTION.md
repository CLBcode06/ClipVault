# ClipVault product direction

ClipVault is a free, offline-first Windows gameplay recorder. Its purpose is to make reliable gameplay capture and instant replay easy while keeping the application small, quiet, and local.

## Product contract

- Windows desktop application; Rust implementation.
- No account, sign-in, telemetry, analytics, ads, subscription, premium tier, cloud service, upload, sharing workflow, social feed, comments, likes, or mobile client.
- No AI, automatic highlight detection, kill/headshot detection, voice-triggered clipping, or other automatic event clipping.
- User-initiated capture only: continuous local replay buffer, manual clip save, manual full-session recording, and screenshots.
- Local library only. The user controls the library folder and can open files in Explorer.
- Editing is intentionally limited to preview, selecting an in-point and out-point, and saving the trimmed result. Keep the original unless the user explicitly deletes it.
- Capture should support games and ordinary desktop/application capture. Browser-specific page tracking is not a product goal.

## Core feature set

### Capture
- Rolling instant-replay buffer with configurable duration.
- User-triggered save of the previous configured interval.
- Manual start/stop session recording.
- Game/window and desktop capture with robust fallback paths.
- Screenshot capture.
- Configurable resolution, frame rate, bitrate, and encoder preference.
- Hardware encoding where available (NVIDIA, AMD, Intel); graceful fallback when unavailable.
- Per-game capture profiles and automatic foreground-game detection.
- Tray operation and configurable global shortcuts.

### Audio
- System/game audio and microphone capture.
- Independent enable/disable controls and device selection.
- Keep audio/video timestamps synchronised.
- Preserve independent tracks where the capture pipeline supports it; do not silently claim separation when sources are mixed.

### Local library
- Browse and preview clips and screenshots.
- Group clips by game/application and date.
- Search, sort, rename, favourite, and delete local files.
- Configurable storage location and storage limit.
- Safe cleanup that protects favourites and never deletes a file while it is being written.

### Minimal trimming
- Preview a local recording.
- Set start and end positions.
- Save a trimmed copy locally.
- Prefer stream-copy/remux when codec/keyframe boundaries permit; otherwise clearly indicate when a re-encode is required.
- Never overwrite the source recording by default.

## Non-goals

The following are deliberately out of scope: AI features, automatic event clipping, cloud storage, uploads, share links, account systems, social/community features, mobile apps, monetisation, subscriptions, advertisements, advanced effects, transitions, stickers, captions, and multi-track creative editing.

## Engineering principles

1. Preserve a working capture pipeline; do not replace Windows Graphics Capture, DXGI, Media Foundation, or WASAPI merely for architectural fashion.
2. Keep capture, encoding, audio, replay buffering, storage, and UI boundaries explicit.
3. Bound replay memory and disk usage. Make limits visible in settings and diagnostics.
4. Keep expensive capture, encoding, thumbnailing, and media operations off the UI thread.
5. Treat privacy as an architectural property: no runtime network dependency or outbound telemetry.
6. Prefer native Windows APIs and hardware encoders; measure CPU, GPU, memory, frame pacing, and output correctness on real hardware.
7. Keep the source recording safe when trimming or exporting.
8. Document supported Windows versions, GPU capabilities, limitations, and reproducible test steps.

## Acceptance checklist

- [ ] Starts and operates without an internet connection.
- [ ] No account, upload, telemetry, analytics, or social functionality.
- [ ] Replay buffer can be configured and saved with a global hotkey.
- [ ] Manual recording can be started and stopped.
- [ ] Game/system audio and microphone can be configured independently.
- [ ] Clips and screenshots remain on the selected local drive.
- [ ] Library browsing, preview, rename, favourite, and delete work locally.
- [ ] Trimming saves a new local file and leaves the source intact.
- [ ] Storage cleanup respects active recordings and favourites.
- [ ] Windows build and automated tests pass.
- [ ] Tested on NVIDIA, AMD, and Intel systems where hardware is available.
