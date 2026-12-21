//! Shared application state used by the UI and capture worker threads.
use crate::capture::{self, RecorderConfig, RecorderControl};
use crate::catalog::default_rules;
use crate::game;
use crate::library::{now_millis, parse_png_size, sanitize_filename, slugify, stamp_now, Library};
use crate::live_encode::{AudioEncoder, VideoEncoder};
use crate::models::*;
use crate::replay::ReplayBuffer;
use crate::replay_encoded::EncodedReplayBuffer;
use crate::replay_memory::ReplayMemory;
use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

/// Releases the single-save permit even if a replay save worker exits by unwinding.
struct ReplaySaveGuard(Arc<Engine>);

impl Drop for ReplaySaveGuard {
    fn drop(&mut self) {
        self.0.replay_save_gate.release();
        self.0.replay_save_active.store(false, Ordering::Release);
        self.0.post_refresh();
    }
}

/// Decrements the live replay-worker count even if the worker exits by unwinding.
struct ReplayWorkerGuard(Arc<Engine>);

impl Drop for ReplayWorkerGuard {
    fn drop(&mut self) {
        self.0.replay_workers.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone, Debug)]
struct ReplayCandidate {
    hwnd: isize,
    process: String,
    width: u32,
    height: u32,
    since_ms: u64,
}

pub struct Engine {
    pub lib: Mutex<Library>,
    pub target: Mutex<CaptureTarget>,
    pub recording: Mutex<Option<RecorderControl>>,
    /// Prevent duplicate F9 starts while audio/capture devices initialise in the background.
    pub recording_starting: AtomicBool,
    /// Prevent concurrent replay-buffer initialisation from the UI timer/settings path.
    pub replay_starting: AtomicBool,
    /// Invalidates an in-flight replay initialisation when F8 settings are changed.
    pub replay_settings_generation: AtomicU64,
    /// Number of replay capture/encoder workers that have not fully shut down.
    pub replay_workers: AtomicU64,
    pub recording_target: Mutex<Option<CaptureTarget>>,
    pub recording_file: Mutex<Option<String>>,
    pub recording_started_ms: AtomicU64,
    pub recording_elapsed_ms: AtomicU64,
    /// Early-stop reason filled by the encoder (e.g. disk nearly full).
    pub recording_stop_note: Mutex<Option<Arc<Mutex<Option<String>>>>>,
    /// Continuous rolling replay buffer running whenever ClipVault is open (idle).
    pub replay_buffer: Mutex<Option<Arc<Mutex<ReplayBuffer>>>>,
    /// Encoded-sample replay buffer used by the v0.3.0 continuous-encoding path.
    #[allow(dead_code)]
    pub replay_encoded_buffer: Mutex<Option<Arc<Mutex<EncodedReplayBuffer>>>>,
    /// Shared replay memory account (live buffer + in-flight F8 save jobs).
    pub replay_memory: Arc<ReplayMemory>,
    pub replay_started_ms: AtomicU64,
    /// Start time of the short grace window after focus leaves an eligible game.
    pub replay_disallowed_since_ms: AtomicU64,
    /// Foreground target identity and first-seen time used to debounce launch/focus churn.
    replay_candidate: Mutex<Option<ReplayCandidate>>,
    /// Backoff after a capture backend fails to deliver its initial frame; prevents an
    /// automatic encoder/capture restart loop on a broken target or driver.
    pub replay_retry_after_ms: AtomicU64,
    pub replay_fps: AtomicU64,
    pub replay_audio: Mutex<Option<Arc<Mutex<crate::audio::AudioPipe>>>>,
    pub replay_target: Mutex<Option<CaptureTarget>>,
    /// One F8 replay save at a time; a second press while a save is running is rejected.
    pub replay_save_gate: SaveGate,
    /// Whether an F8 clip is currently being written/finalized.
    pub replay_save_active: AtomicBool,
    /// Determinate progress through muxing/finalization (0-100).
    pub replay_save_progress: AtomicU64,
    /// Monotonic counter used to give each F8 save its own temporary MP4 path.
    pub replay_save_seq: AtomicU64,
    pub status: Mutex<String>,
    pub started_at: i64,
    pub adapters: Mutex<Vec<AdapterInfo>>,
    pub audio: Mutex<Vec<AudioDeviceInfo>>,
    pub capture_mode: Mutex<String>,
    pub capture_ready: AtomicBool,
    pub hotkeys_ok: AtomicBool,
    pub root: Mutex<PathBuf>,
    pub ui_hwnd: AtomicU64,
}

impl Engine {
    pub fn new(root: PathBuf) -> Result<Arc<Self>> {
        let lib = Library::open(root.clone())?;
        let adapters = game::adapter_choices();
        let audio = crate::audio::list_microphones();
        // Surface corrupt settings/rules immediately instead of silently using defaults.
        for warning in &lib.load_warnings {
            crate::log::warn(warning);
        }
        if let Err(e) = crate::startup::apply(lib.settings.start_with_windows) {
            crate::log::warn(format!(
                "Could not synchronise Windows startup registration: {e:#}"
            ));
        }
        let status = if lib.load_warnings.is_empty() {
            "Ready. Your foreground game is detected automatically.".to_string()
        } else {
            lib.load_warnings.join(" ")
        };
        Ok(Arc::new(Self {
            lib: Mutex::new(lib),
            target: Mutex::new(CaptureTarget::default()),
            recording: Mutex::new(None),
            recording_starting: AtomicBool::new(false),
            replay_starting: AtomicBool::new(false),
            replay_settings_generation: AtomicU64::new(0),
            replay_workers: AtomicU64::new(0),
            recording_target: Mutex::new(None),
            recording_file: Mutex::new(None),
            recording_started_ms: AtomicU64::new(0),
            recording_elapsed_ms: AtomicU64::new(0),
            recording_stop_note: Mutex::new(None),
            replay_buffer: Mutex::new(None),
            replay_encoded_buffer: Mutex::new(None),
            replay_memory: ReplayMemory::new(crate::replay_memory::recommended_budget_bytes()),
            replay_started_ms: AtomicU64::new(0),
            replay_disallowed_since_ms: AtomicU64::new(0),
            replay_candidate: Mutex::new(None),
            replay_retry_after_ms: AtomicU64::new(0),
            replay_fps: AtomicU64::new(30),
            replay_audio: Mutex::new(None),
            replay_target: Mutex::new(None),
            replay_save_gate: SaveGate::new(),
            replay_save_active: AtomicBool::new(false),
            replay_save_progress: AtomicU64::new(0),
            replay_save_seq: AtomicU64::new(0),
            status: Mutex::new(status),
            started_at: now_millis(),
            adapters: Mutex::new(adapters),
            audio: Mutex::new(audio),
            capture_mode: Mutex::new("Ready".into()),
            capture_ready: AtomicBool::new(false),
            hotkeys_ok: AtomicBool::new(true),
            root: Mutex::new(root),
            ui_hwnd: AtomicU64::new(0),
        }))
    }

    pub fn set_status(&self, message: impl Into<String>) {
        *crate::sync::lock(&self.status) = message.into();
        self.post_refresh();
    }

    pub fn post_refresh(&self) {
        let hwnd = self.ui_hwnd.load(Ordering::Relaxed);
        if hwnd != 0 {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    crate::ui::WM_CLIPVAULT_REFRESH,
                    Default::default(),
                    Default::default(),
                );
            }
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let lib = crate::sync::lock(&self.lib);
        let mut library = lib.payload();
        let settings = lib.settings.clone();
        for item in library.items.iter_mut() {
            item.exists = true;
        }
        let target = crate::sync::lock(&self.target).clone();
        let elapsed = self.recording_elapsed_ms.load(Ordering::Relaxed) as f64 / 1000.0;
        Snapshot {
            settings,
            library,
            target,
            adapters: crate::sync::lock(&self.adapters).clone(),
            audio_devices: crate::sync::lock(&self.audio).clone(),
            recording: crate::sync::lock(&self.recording).is_some(),
            recording_elapsed: elapsed,
            replay: crate::sync::lock(&self.replay_buffer).is_some(),
            replay_encoded: crate::sync::lock(&self.replay_encoded_buffer).is_some(),
            replay_save_active: self.replay_save_active.load(Ordering::Acquire),
            replay_save_progress: self.replay_save_progress.load(Ordering::Relaxed).min(100) as u8,
            replay_elapsed: if self.replay_started_ms.load(Ordering::Relaxed) > 0 {
                ((now_millis().max(0) as u64)
                    .saturating_sub(self.replay_started_ms.load(Ordering::Relaxed)))
                    as f64
                    / 1000.0
            } else {
                0.0
            },
            capture_ready: self.capture_ready.load(Ordering::Relaxed),
            capture_mode: crate::sync::lock(&self.capture_mode).clone(),
            encoder_status: if cfg!(target_os = "windows") {
                "Media Foundation H.264/HEVC".into()
            } else {
                "Unavailable".into()
            },
            status: crate::sync::lock(&self.status).clone(),
            hotkeys_ok: self.hotkeys_ok.load(Ordering::Relaxed),
            version: env!("CARGO_PKG_VERSION").into(),
            root: crate::sync::lock(&self.root).to_string_lossy().to_string(),
            started_at: self.started_at,
        }
    }

    pub fn refresh_target(&self) {
        // Do not translate ClipVault's own foreground window into a synthetic Desktop target.
        // On first launch there is no previous target to retain; doing so used to start a
        // full-screen DXGI replay capture of the desktop while the dashboard was foreground.
        // That needlessly exercises the display driver's duplication path during startup and
        // can stall the entire desktop on affected hybrid-GPU systems.
        if game::foreground_is_self() {
            return;
        }
        let mut t = game::current_target();
        if !t.is_game {
            // User-added executable rules are stored with the library and supplement the
            // built-in detection catalog, so uncatalogued games remain recognized on restart.
            if let Some(rule) = crate::sync::lock(&self.lib)
                .game_rule_for(&t.process, &t.title)
                .filter(|rule| rule.exe.eq_ignore_ascii_case(&t.process))
            {
                t.is_game = true;
                t.category = "Games".into();
                t.icon = "Gamepad".into();
                t.color = rule.accent;
            }
        }
        *crate::sync::lock(&self.target) = t;
    }

    /// Start or stop the replay buffer as the foreground target changes and the
    /// clip-any-target setting allows. Called from the UI tick, so it never spawns more than
    /// one buffer: it only acts on an actual state change.
    pub fn sync_replay_buffer_with_target(self: &Arc<Self>) {
        if crate::sync::lock(&self.recording).is_some()
            || self.recording_starting.load(Ordering::Acquire)
        {
            // Live recording owns the capture pipeline; a later replay start must earn a
            // completely fresh stable-foreground interval.
            *crate::sync::lock(&self.replay_candidate) = None;
            return;
        }
        // A closed game window is not an ordinary focus change. Stop the replay
        // session as soon as Windows reports that its capture HWND no longer exists.
        // This runs on the background target-sync worker, never the UI thread.
        let replay_target = crate::sync::lock(&self.replay_target).clone();
        if let Some(target) = replay_target.filter(|target| target.hwnd != 0) {
            let hwnd = HWND(target.hwnd as *mut _);
            if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                crate::log::warn(format!(
                    "Replay target window was destroyed (title='{}', process='{}', hwnd={:#x}); stopping replay immediately",
                    target.title, target.process, target.hwnd
                ));
                self.stop_replay_buffer();
                return;
            }
        }
        let target = crate::sync::lock(&self.target).clone();
        let allowed = self.replay_allowed_for(&target);
        let running = crate::sync::lock(&self.replay_buffer).is_some()
            || crate::sync::lock(&self.replay_encoded_buffer).is_some();
        if allowed {
            self.replay_disallowed_since_ms.store(0, Ordering::Release);
            if !running {
                const STABLE_FOREGROUND_MS: u64 = 5_000;
                let now = now_millis().max(0) as u64;
                let retry_after = self.replay_retry_after_ms.load(Ordering::Acquire);
                if now < retry_after {
                    return;
                }
                let rect = if target.hwnd != 0 {
                    game::target_rect(&target)
                } else {
                    game::highlighted_rect(0)
                };
                let identity = (
                    target.hwnd,
                    target.process.to_ascii_lowercase(),
                    (rect.right - rect.left).max(2) as u32,
                    (rect.bottom - rect.top).max(2) as u32,
                );
                let stable_since = {
                    let mut candidate_state = crate::sync::lock(&self.replay_candidate);
                    match candidate_state.as_ref() {
                        Some(candidate)
                            if candidate.hwnd == identity.0
                                && candidate.process == identity.1
                                && candidate.width == identity.2
                                && candidate.height == identity.3 =>
                        {
                            candidate.since_ms
                        }
                        _ => {
                            *candidate_state = Some(ReplayCandidate {
                                hwnd: identity.0,
                                process: identity.1.clone(),
                                width: identity.2,
                                height: identity.3,
                                since_ms: now,
                            });
                            crate::log::info(format!(
                                "Replay startup debounce: target '{}' ({}) at {}x{} became eligible; waiting {}s of stable foreground and size",
                                target.title, target.process, identity.2, identity.3,
                                STABLE_FOREGROUND_MS / 1000
                            ));
                            return;
                        }
                    }
                };
                if now.saturating_sub(stable_since) < STABLE_FOREGROUND_MS {
                    return;
                }
                crate::log::info(format!(
                    "Replay startup debounce: target '{}' ({}) remained stable at {}x{}; starting capture",
                    target.title, target.process, identity.2, identity.3
                ));
                self.start_replay_buffer();
            }
        } else if running {
            // Focus leaving an eligible target breaks any pending stability interval.
            *crate::sync::lock(&self.replay_candidate) = None;
            let now = now_millis().max(0) as u64;
            let since = self.replay_disallowed_since_ms.load(Ordering::Acquire);
            if since == 0 {
                self.replay_disallowed_since_ms
                    .store(now.max(1), Ordering::Release);
            } else if now.saturating_sub(since) >= 15_000 {
                crate::log::warn(format!(
                    "Replay buffer stopped after 15s without an eligible foreground target (title='{}', process='{}', hwnd={:#x})",
                    target.title, target.process, target.hwnd
                ));
                self.stop_replay_buffer();
            }
        } else {
            self.replay_disallowed_since_ms.store(0, Ordering::Release);
            *crate::sync::lock(&self.replay_candidate) = None;
        }
    }

    pub fn active_target(&self) -> CaptureTarget {
        let recorder_running = crate::sync::lock(&self.recording).is_some();
        if recorder_running {
            return crate::sync::lock(&self.recording_target)
                .clone()
                .unwrap_or_default();
        }
        crate::sync::lock(&self.target).clone()
    }

    /// Resolve a destination folder + title record for a capture event.
    fn destination(
        &self,
        target: &CaptureTarget,
        lib: &mut Library,
        kind: &str,
        ext: &str,
    ) -> (PathBuf, String, String, String) {
        // Determine category, display name, slug/accent.
        let mut category = target.category.clone();
        let mut name = target.title.clone();
        let mut accent = target.color.clone();
        let exe = target.process.to_ascii_lowercase();
        let title_l = target.title.to_ascii_lowercase();

        if exe == "javaw.exe" || exe == "java.exe" {
            if let Some(rule) = lib.game_rule_for(&exe, &target.title) {
                name = rule.name;
                accent = rule.accent;
                category = "Games".into();
            } else {
                category = "Applications".into();
                name = target.title.clone();
            }
        } else if let Some(rule) = lib.game_rule_for(&exe, &target.title) {
            category = "Games".into();
            name = rule.name;
            accent = rule.accent;
        } else if category == "Browser" {
            if name.is_empty() || name == "Browser" {
                name = browser_fallback(&title_l);
            }
            accent = "#32b7a6".into();
        } else if category == "Games" {
            if let Some(rule) = crate::catalog::guess_game_from_title(&target.title) {
                name = rule.name;
                accent = rule.accent;
            }
        } else if category == "Applications" {
            if name.is_empty() {
                name = target.process.trim_end_matches(".exe").to_string();
            }
            accent = "#8d7bff".into();
        } else {
            name = "Desktop".into();
            accent = "#8d8b91".into();
        }
        if name.trim().is_empty() {
            name = if kind == "screenshot" {
                "Screenshot".into()
            } else {
                "Clip".into()
            };
        }
        // Folder-safe and concise display name.
        let display = sanitize_filename(&name)
            .chars()
            .take(72)
            .collect::<String>();
        let slug = slugify(&display);
        // Keep the media tree simple and predictable: known games get their own folder;
        // anything not confidently identified as a game goes into Other.
        let cat_dir = if category == "Games" {
            "Games"
        } else {
            "Other"
        };
        let media_root = if kind == "screenshot" {
            lib.screenshots_parent()
        } else {
            lib.videos_parent()
        };
        let dir = media_root.join(cat_dir).join(&slug);
        let _ = std::fs::create_dir_all(&dir);
        let stem = format!(
            "{}_{}vault",
            stamp_now(),
            if kind == "screenshot" {
                "shot_"
            } else {
                "clip_"
            }
        );
        let ext_clean = if ext.is_empty() {
            if kind == "screenshot" {
                "png"
            } else {
                "mp4"
            }
        } else {
            ext
        };
        let filename = lib.next_name(&dir, &stem, ext_clean);
        let _ = accent;
        (dir.join(&filename), cat_dir.to_string(), display, slug)
    }

    #[allow(clippy::too_many_arguments)]
    // Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
    fn record_new_item(
        &self,
        lib: &mut Library,
        path: &PathBuf,
        category: &str,
        game_name: &str,
        slug: &str,
        kind: &str,
        duration: f64,
        width: u32,
        height: u32,
    ) -> Result<MediaItem> {
        let id = lib.new_id(if kind == "screenshot" { "shot" } else { "clip" });
        let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        // Persist paths relative to the configured media root. Legacy Captures/ paths
        // remain valid and are not moved or rewritten during upgrade.
        let file_rel = lib.rel_from_root(path).replace('\\', "/");
        let item = MediaItem {
            id,
            title: path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Capture".into()),
            game: game_name.to_string(),
            slug: slug.to_string(),
            category: category.to_string(),
            kind: kind.to_string(),
            file: file_rel,
            created_at: now_millis(),
            created_label: crate::library::format_date(now_millis()),
            size_bytes: bytes,
            duration_seconds: duration,
            width,
            height,
            favorite: false,
            exists: true,
        };
        lib.index.insert(item.id.clone(), item.clone());
        lib.persist_sidecar(&item)?;
        lib.persist_index()?;
        Ok(item)
    }

    pub fn take_screenshot(&self, target_override: Option<CaptureTarget>) -> Result<MediaItem> {
        let target = target_override.unwrap_or_else(|| self.active_target());
        let (out_path, category, display, slug) = {
            let mut lib = crate::sync::lock(&self.lib);
            self.destination(&target, &mut lib, "screenshot", "png")
        };
        let rect = if target.hwnd != 0 {
            game::target_rect(&target)
        } else {
            game::highlighted_rect(0)
        };
        let (gpu, cursor, wgc) = {
            let lib = crate::sync::lock(&self.lib);
            (
                lib.settings.gpu.clone(),
                lib.settings.capture_cursor,
                lib.settings.direct_capture,
            )
        };
        let hwnd = if target.hwnd != 0 {
            Some(HWND(target.hwnd as *mut _))
        } else {
            None
        };
        let (w, h, used_engine) =
            capture::write_screenshot(&out_path, hwnd.as_ref(), rect, &gpu, cursor, wgc).or_else(
                |_| {
                    // Last-resort desktop screenshot so the user still receives an image.
                    let wp = out_path.clone();
                    let (w, h) = capture::write_gdi_screenshot(
                        &wp,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        rect.left,
                        rect.top,
                    )?;
                    Ok::<_, anyhow::Error>((w, h, "GDI"))
                },
            )?;
        *crate::sync::lock(&self.capture_mode) = used_engine.to_string();
        self.capture_ready.store(true, Ordering::Relaxed);
        let (pw, ph) = parse_png_size(&out_path);
        let (w, h) = if pw > 0 && ph > 0 { (pw, ph) } else { (w, h) };
        let mut lib = crate::sync::lock(&self.lib);
        let item = self.record_new_item(
            &mut lib,
            &out_path,
            &category,
            &display,
            &slug,
            "screenshot",
            0.0,
            w,
            h,
        )?;
        let evicted = if lib.settings.auto_delete {
            lib.enforce_storage(&item.id)
        } else {
            Vec::new()
        };
        drop(lib);
        self.set_status(if evicted.is_empty() {
            format!("Screenshot saved to {display}")
        } else {
            format!(
                "Screenshot saved to {display} · {} older item(s) cleared to make room",
                evicted.len()
            )
        });
        Ok(item)
    }

    /// Run the full WGC/D3D screenshot path away from the native window thread.
    pub fn take_screenshot_async(self: &Arc<Self>) -> bool {
        let engine = Arc::clone(self);
        match std::thread::Builder::new()
            .name("clipvault-screenshot".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                engine.refresh_target();
                let result = engine.take_screenshot(None).map_err(|error| {
                    crate::log::error(format!("Screenshot failed: {error:#}"));
                    error.to_string()
                });
                let snapshot = engine.snapshot();
                let payload = Box::new((snapshot, result));
                let raw = Box::into_raw(payload);
                let hwnd = engine.ui_hwnd.load(Ordering::Relaxed);
                if hwnd == 0
                    || unsafe {
                        windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            crate::ui::WM_SCREENSHOT_DONE,
                            Default::default(),
                            windows::Win32::Foundation::LPARAM(raw as isize),
                        )
                    }
                    .is_err()
                {
                    unsafe {
                        drop(Box::from_raw(raw));
                    }
                }
            }) {
            Ok(_) => {
                self.set_status("Taking screenshot in the background…");
                true
            }
            Err(error) => {
                crate::log::error(format!("Could not start screenshot worker: {error}"));
                self.set_status(format!("Could not start screenshot: {error}"));
                false
            }
        }
    }

    /// (Re)start the rolling replay buffer for the current settings. Called at UI startup and after
    /// saving settings. The buffer only records while idle; F9 live recordings pause it.
    /// Whether the replay buffer is allowed to run for `target` under the current settings.
    /// By default (clip_any_target = false) only game targets are buffered, so F8 has nothing
    /// to save on the desktop or in apps. F9 live recording is unaffected.
    pub fn replay_allowed_for(&self, target: &CaptureTarget) -> bool {
        replay_target_allowed(target, self.active_settings().clip_any_target)
    }

    /// Stop the rolling replay buffer (if running) and release its audio pipe. The worker
    /// thread exits on its next `still_current` check.
    pub fn stop_replay_buffer(&self) {
        *crate::sync::lock(&self.replay_buffer) = None;
        *crate::sync::lock(&self.replay_encoded_buffer) = None;
        *crate::sync::lock(&self.replay_audio) = None;
        *crate::sync::lock(&self.replay_target) = None;
        self.replay_started_ms.store(0, Ordering::Relaxed);
        self.replay_disallowed_since_ms.store(0, Ordering::Release);
    }

    pub fn start_replay_buffer(self: &Arc<Self>) {
        // Never initialise a second encoder while an F9 start or recording owns the pipeline.
        if self.recording_starting.load(Ordering::Acquire)
            || crate::sync::lock(&self.recording).is_some()
            || self.replay_workers.load(Ordering::Acquire) != 0
        {
            return;
        }
        if self.replay_starting.swap(true, Ordering::AcqRel) {
            return;
        }
        let engine = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("clipvault-replay-start".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                struct Reset<'a>(&'a AtomicBool);
                impl Drop for Reset<'_> {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Release);
                    }
                }
                let _reset = Reset(&engine.replay_starting);
                engine.start_replay_buffer_inner();
            });
        if let Err(e) = spawned {
            self.replay_starting.store(false, Ordering::Release);
            crate::log::error(format!("Could not start replay initialisation thread: {e}"));
            self.set_status(format!("Could not start replay buffer: {e}"));
        }
    }

    fn start_replay_buffer_inner(self: &Arc<Self>) {
        crate::log::info("Replay buffer initialisation started on background thread");
        if self.recording_starting.load(Ordering::Acquire)
            || crate::sync::lock(&self.recording).is_some()
        {
            return;
        }
        let settings_generation = self.replay_settings_generation.load(Ordering::Acquire);
        let s = self.active_settings();
        let target = self.active_target();
        self.replay_disallowed_since_ms.store(0, Ordering::Release);
        if !self.replay_allowed_for(&target) {
            crate::log::info(format!(
                "Replay startup skipped: no eligible foreground target (title='{}', process='{}', is_game={}, clip_any_target={})",
                target.title, target.process, target.is_game, s.clip_any_target
            ));
            self.stop_replay_buffer();
            return;
        }
        // Retain the initial target rectangle for the worker's capture backend; encoder
        // dimensions below are taken from the first actual captured frame instead.
        let rect: RECT = if target.hwnd != 0 {
            game::target_rect(&target)
        } else {
            game::highlighted_rect(0)
        };
        // F8 replay mode: its own frame rate (default 15 fps, migrated from the fixed replay
        // rate) and resolution, independent of the F9 live-recording mode.
        let mode = s.replay_mode();
        let fps = mode.fps;
        let nominal_fps = fps.nominal().unwrap_or(60);
        crate::log::info(format!(
            "F8 settings applied: fps={fps:?}, resolution={:?}, bitrate={} bps, encoder={}, gpu={}, direct_capture={}, clip_any_target={}, cursor={}, microphone={}, system_audio={}",
            mode.resolution, s.mode_bitrate_bps(&mode), s.encoder, s.gpu,
            s.direct_capture, s.clip_any_target, s.capture_cursor, s.microphone, s.system_audio
        ));
        // Prove that the target can actually deliver a frame before starting audio,
        // enumerating Media Foundation encoders, or running the synthetic encoder probe.
        // Use the real WGC ContentSize (or actual fallback frame size), not DWM's
        // potentially border-inclusive GetWindowRect dimensions.
        crate::log::info(
            "Replay startup: opening capture backend before audio/encoder initialisation",
        );
        let mut preflight_capture = Self::open_replay_capture(&target, &s, &mode);
        crate::log::info("Replay startup: first frame acquisition begin");
        let preflight_started = std::time::Instant::now();
        let preflight_frame = match preflight_capture.grab() {
            Ok(frame) => {
                crate::log::info(format!(
                    "Replay startup: first frame acquired {}x{} stride={} bytes={} in {:.1} ms",
                    frame.width,
                    frame.height,
                    frame.stride,
                    frame.bgra.len(),
                    preflight_started.elapsed().as_secs_f64() * 1000.0
                ));
                frame
            }
            Err(error) => {
                let detail = format!("{error:#}");
                crate::log::error(format!(
                    "Replay startup: initial frame acquisition failed after {:.1} ms: {detail}",
                    preflight_started.elapsed().as_secs_f64() * 1000.0
                ));
                self.replay_retry_after_ms
                    .store(now_millis().max(0) as u64 + 5_000, Ordering::Release);
                self.set_status(format!(
                    "Replay waiting for capture to become ready: {detail}"
                ));
                return;
            }
        };
        let (out_w, out_h) =
            crate::encoder::enc_size(preflight_frame.width, preflight_frame.height, 0, 0);
        crate::log::info(format!(
            "Replay startup: encoder dimensions derived from first captured frame: {out_w}x{out_h}"
        ));
        let current_target = self.active_target();
        if !self.replay_allowed_for(&current_target)
            || current_target.hwnd != target.hwnd
            || !current_target.process.eq_ignore_ascii_case(&target.process)
        {
            crate::log::info(format!(
                "Replay startup cancelled after first-frame preflight: target identity changed (initial hwnd={:#x}, process='{}'; current hwnd={:#x}, process='{}')",
                target.hwnd, target.process, current_target.hwnd, current_target.process
            ));
            return;
        }
        *crate::sync::lock(&self.replay_candidate) = None;
        crate::log::info("Replay startup: creating audio capture pipeline");
        let mut audio_pipe =
            crate::audio::AudioPipe::new(s.microphone, &s.microphone_device, s.system_audio);
        if audio_pipe.start() {
            crate::log::info("Replay startup: audio capture pipeline started");
        } else {
            crate::log::info(
                "Replay startup: no audio source is active; continuing with silent capture",
            );
        }
        let audio_clock_start = std::time::Instant::now();
        let audio = Arc::new(Mutex::new(audio_pipe));
        // One shared replay memory account across the live buffer and any in-flight save jobs.
        // out_w/out_h came from the first real captured frame above, not the DWM window rect.
        let prefer_h264 = s.encoder != "H.265";
        let bitrate = s.mode_bitrate_bps(&mode);
        let audio_bitrate = 24_000u32 * 8;
        // The instant replay ring stores H.264 access units. H.265 remains an explicit
        // slower JPEG/re-encode mode so the selected codec is never silently changed.
        let replay_d3d_device = preflight_capture.d3d_device();
        let encoded = if prefer_h264 {
            (|| -> Result<(VideoEncoder, AudioEncoder)> {
                let ve = VideoEncoder::new_with_device(
                    out_w,
                    out_h,
                    nominal_fps,
                    bitrate,
                    true,
                    replay_d3d_device.as_ref(),
                )?;
                let ae = AudioEncoder::new(audio_bitrate)?;
                Ok((ve, ae))
            })()
        } else {
            Err(anyhow!(
                "H.265 replay uses the JPEG buffer so F8 can encode HEVC"
            ))
        };
        // F9 or a settings save may have invalidated this initialisation while the
        // hardware encoder was being created. Never publish a buffer built from stale settings.
        let current_target = self.active_target();
        if self.recording_starting.load(Ordering::Acquire)
            || crate::sync::lock(&self.recording).is_some()
            || self.replay_settings_generation.load(Ordering::Acquire) != settings_generation
            || !self.replay_allowed_for(&current_target)
            || current_target.hwnd != target.hwnd
            || !current_target.process.eq_ignore_ascii_case(&target.process)
        {
            crate::log::info(format!(
                "Replay startup cancelled after encoder initialisation: recording/settings/foreground target changed (initial hwnd={:#x}, process='{}'; current hwnd={:#x}, process='{}')",
                target.hwnd, target.process, current_target.hwnd, current_target.process
            ));
            return;
        }
        match encoded {
            Ok((video_enc, audio_enc)) => {
                if video_enc.is_hardware() {
                    crate::log::info(format!(
                        "Replay buffer: continuous H.264 using hardware encoder '{}'",
                        video_enc.name()
                    ));
                    self.set_status("Instant replay active · hardware H.264");
                } else {
                    crate::log::warn(format!(
                        "Replay buffer: hardware H.264 unavailable; using continuous software H.264 encoder '{}' (higher CPU usage, instant-save path retained)",
                        video_enc.name()
                    ));
                    self.set_status(
                        "Instant replay active · software H.264 fallback (higher CPU usage)",
                    );
                }
                // Encoded path.
                let buffer = Arc::new(Mutex::new(EncodedReplayBuffer::new(
                    s.max_clip_seconds as f64,
                    nominal_fps,
                    out_w,
                    out_h,
                    "H.264",
                    self.replay_memory.clone(),
                )));
                {
                    let mut b = crate::sync::lock(&buffer);
                    b.set_codec_config(video_enc.sequence_header(), &audio_enc.user_data());
                }
                if self.recording_starting.load(Ordering::Acquire)
                    || crate::sync::lock(&self.recording).is_some()
                {
                    return;
                }
                *crate::sync::lock(&self.replay_encoded_buffer) = Some(buffer.clone());
                *crate::sync::lock(&self.replay_buffer) = None;
                *crate::sync::lock(&self.replay_audio) = Some(audio.clone());
                *crate::sync::lock(&self.replay_target) = Some(target.clone());
                if self.replay_settings_generation.load(Ordering::Acquire) != settings_generation {
                    self.stop_replay_buffer();
                    return;
                }
                self.replay_started_ms
                    .store(now_millis().max(0) as u64, Ordering::Relaxed);
                self.replay_fps.store(nominal_fps as u64, Ordering::Relaxed);
                self.replay_workers.fetch_add(1, Ordering::AcqRel);
                let _worker_guard = ReplayWorkerGuard(Arc::clone(self));
                crate::log::info(
                    "Replay startup: handing the preflight capture backend and first frame directly to the encoded replay loop",
                );
                Arc::clone(self).replay_loop_encoded(
                    buffer,
                    audio,
                    target,
                    rect,
                    fps,
                    mode,
                    video_enc,
                    audio_enc,
                    out_w,
                    out_h,
                    bitrate,
                    preflight_capture,
                    preflight_frame,
                    audio_clock_start,
                );
                return;
            }
            Err(e) if prefer_h264 => {
                crate::log::warn(format!(
                    "Encoded H.264/AAC replay unavailable ({e:#}); falling back to slower JPEG replay and F8 re-encoding"
                ));
                self.set_status(
                    "Instant replay is using slower JPEG fallback · clips take longer to save",
                );
            }
            Err(e) => {
                crate::log::info(format!(
                    "H.265 replay selected; using JPEG replay and slower F8 HEVC encoding ({e:#})"
                ));
                self.set_status(
                    "H.265 replay uses slower JPEG fallback · clips take longer to save",
                );
            }
        }

        // Falling back to JPEG: make sure a stale encoded ring cannot be used by F8.
        if self.replay_settings_generation.load(Ordering::Acquire) != settings_generation {
            return;
        }
        if self.recording_starting.load(Ordering::Acquire)
            || crate::sync::lock(&self.recording).is_some()
        {
            return;
        }
        *crate::sync::lock(&self.replay_encoded_buffer) = None;
        let buffer = Arc::new(Mutex::new(ReplayBuffer::with_memory(
            s.max_clip_seconds as f64,
            nominal_fps,
            out_w,
            out_h,
            self.replay_memory.clone(),
        )));
        if self.recording_starting.load(Ordering::Acquire)
            || crate::sync::lock(&self.recording).is_some()
        {
            return;
        }
        *crate::sync::lock(&self.replay_buffer) = Some(buffer.clone());
        *crate::sync::lock(&self.replay_audio) = Some(audio.clone());
        *crate::sync::lock(&self.replay_target) = Some(target.clone());
        if self.replay_settings_generation.load(Ordering::Acquire) != settings_generation {
            self.stop_replay_buffer();
            return;
        }
        self.replay_started_ms
            .store(now_millis().max(0) as u64, Ordering::Relaxed);
        self.replay_fps.store(nominal_fps as u64, Ordering::Relaxed);
        self.replay_workers.fetch_add(1, Ordering::AcqRel);
        let _worker_guard = ReplayWorkerGuard(Arc::clone(self));
        crate::log::info(
            "Replay startup: handing the preflight capture backend and first frame directly to the JPEG replay loop",
        );
        Arc::clone(self).replay_loop(
            buffer,
            audio,
            target,
            rect,
            fps,
            mode,
            preflight_capture,
            preflight_frame,
            audio_clock_start,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn replay_loop(
        self: Arc<Self>,
        buffer: Arc<Mutex<ReplayBuffer>>,
        audio: Arc<Mutex<crate::audio::AudioPipe>>,
        initial_target: CaptureTarget,
        _rect: RECT,
        fps: crate::capture_mode::FpsSetting,
        mode: crate::capture_mode::ModeConfig,
        mut capture: capture::ReplayCapture,
        initial_frame: capture::Frame,
        clock_start: std::time::Instant,
    ) {
        let s = self.active_settings();
        let mut current_target = initial_target;
        crate::log::info(format!(
            "Replay worker: starting target='{}' process='{}' fps={:?} resolution={:?} direct_capture={} encoder={}",
            current_target.title, current_target.process, fps, mode, s.direct_capture, s.encoder
        ));
        crate::log::info(
            "Replay worker: using preflight capture backend; no second device/pool initialisation",
        );
        let nominal_fps = fps.nominal().unwrap_or(60).max(1);
        let chunk_frames = (crate::audio::SAMPLE_RATE / nominal_fps).max(1) as usize;
        let mut since_target_check = 0u32;
        // Reused per-frame scratch: the f32 samples from the audio pipe and their i16 conversion.
        let mut pcm_f32: Vec<f32> = Vec::with_capacity(chunk_frames * crate::audio::CHANNELS);
        let mut pcm16: Vec<i16> = Vec::with_capacity(chunk_frames * crate::audio::CHANNELS);
        // Keep the last raw frame for static-screen repeats and error recovery; raw BGRA is only
        // retained for one frame, not the whole buffer.
        let mut last_frame: Option<capture::Frame> = None;
        let mut pending_initial_frame = Some(initial_frame);
        let mut first_capture = true;
        let unlimited = matches!(fps, crate::capture_mode::FpsSetting::Unlimited);
        // Temporal target checks run roughly once a second at any frame rate (Unlimited would
        // otherwise check many times per frame).
        let target_check_frames = nominal_fps.max(1);
        // Unlimited timestamps: capture-clock microseconds since the first buffered frame, and
        // audio sized to the real gap between frames so audio stays paired with the video.

        let mut paused_at: Option<std::time::Instant> = None;
        let mut paused_total = Duration::ZERO;
        let mut last_pts_us = 0u64;
        // JPEG compression is CPU-heavy at high resolutions. Keep it off the capture/audio
        // worker and bound the hand-off to a few frames so RAM cannot grow during a save stall.
        let (frame_tx, frame_rx) =
            std::sync::mpsc::sync_channel::<(u64, capture::Frame, Vec<i16>, Option<u64>)>(3);
        let writer_buffer = buffer.clone();
        let writer_generation = Arc::new(AtomicU64::new(0));
        let worker_generation = writer_generation.clone();
        let mut frame_generation = 0u64;
        let mut first_loop_diagnostics = true;
        let frame_writer = std::thread::Builder::new()
            .name("clipvault-replay-jpeg".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                while let Ok((generation, frame, audio, pts)) = frame_rx.recv() {
                    let mut b = crate::sync::lock(&writer_buffer);
                    // Check while holding the buffer lock. A target switch increments the
                    // generation before clearing the buffer, so queued frames from the old
                    // target can never be appended after that clear.
                    if generation == worker_generation.load(Ordering::Acquire) {
                        b.push_with_timing(&frame, audio, pts);
                    }
                }
            })
            .ok();
        loop {
            // The engine owns this buffer only while this Arc is the current one.
            if first_loop_diagnostics {
                crate::log::info(
                    "Replay worker [JPEG]: waiting to check replay-buffer ownership mutex",
                );
            }
            let ownership_wait = std::time::Instant::now();
            let still_current = crate::sync::lock(&self.replay_buffer)
                .as_ref()
                .map(|b| Arc::ptr_eq(b, &buffer))
                .unwrap_or(false);
            if ownership_wait.elapsed() >= Duration::from_millis(100) {
                crate::log::warn(format!(
                    "Replay worker [JPEG]: waited {:.1} ms for replay-buffer ownership mutex",
                    ownership_wait.elapsed().as_secs_f64() * 1000.0
                ));
            }
            if !still_current {
                crate::log::info(
                    "Replay worker [JPEG]: buffer ownership changed; exiting frame loop",
                );
                break;
            }
            // Preserve the previous game buffer briefly while focus is on another app.
            // Do not append desktop frames/audio during this grace period.
            if first_loop_diagnostics {
                crate::log::info("Replay worker [JPEG]: waiting to check foreground-target mutex");
            }
            let target_wait = std::time::Instant::now();
            let foreground_target = crate::sync::lock(&self.target).clone();
            if target_wait.elapsed() >= Duration::from_millis(100) {
                crate::log::warn(format!(
                    "Replay worker [JPEG]: waited {:.1} ms for foreground-target mutex",
                    target_wait.elapsed().as_secs_f64() * 1000.0
                ));
            }
            first_loop_diagnostics = false;
            if !self.replay_allowed_for(&foreground_target) {
                if paused_at.is_none() {
                    crate::log::info(format!(
                        "Replay worker [JPEG]: pausing; foreground target '{}' ({}) is not eligible",
                        foreground_target.title, foreground_target.process
                    ));
                    paused_at = Some(std::time::Instant::now());
                }
                // Discard audio captured while the user is away from the game so it cannot
                // be appended to the game's replay when focus returns.
                crate::sync::lock(&audio).discard_frames((crate::audio::SAMPLE_RATE / 10) as usize);
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            if let Some(start) = paused_at.take() {
                let paused = start.elapsed();
                paused_total += paused;
                crate::log::info(format!(
                    "Replay worker [JPEG]: foreground target eligible again after {:.1}s pause",
                    paused.as_secs_f64()
                ));
            }
            if crate::sync::lock(&self.recording).is_some() {
                // Live recording owns the capture pipeline. Pause the replay media clock and
                // discard its audio while F9 runs so stale audio cannot leak into the next clip.
                if paused_at.is_none() {
                    paused_at = Some(std::time::Instant::now());
                }
                crate::sync::lock(&audio).discard_frames((crate::audio::SAMPLE_RATE / 30) as usize);
                // Invalidate queued JPEG work before clearing, so no pre-recording frame can be
                // appended after the clear while the replay worker is paused.
                frame_generation = frame_generation.wrapping_add(1);
                writer_generation.store(frame_generation, Ordering::Release);
                {
                    let mut b = crate::sync::lock(&buffer);
                    b.clear();
                }
                last_frame = None;
                std::thread::sleep(Duration::from_millis(30));
                continue;
            }
            if !unlimited {
                let due = crate::sync::lock(&buffer).is_due();
                if !due {
                    std::thread::sleep(Duration::from_millis(4));
                    continue;
                }
            }
            since_target_check += 1;
            if since_target_check >= target_check_frames {
                // Follow the foreground window (alt-tab to a game, browser, etc.), but never switch
                // to ClipVault's own window; if the new target differs, start a fresh buffer so the
                // previous N seconds do not mix two different games.
                since_target_check = 0;
                let fresh = crate::sync::lock(&self.target).clone();
                // Either a new window handle OR a changed title identifies a new capture
                // target. Using AND here missed transitions where only one field changed.
                if self.replay_allowed_for(&fresh)
                    && !fresh.title.is_empty()
                    && (fresh.hwnd != current_target.hwnd
                        || !fresh.process.eq_ignore_ascii_case(&current_target.process))
                {
                    current_target = fresh;
                    frame_generation = frame_generation.wrapping_add(1);
                    writer_generation.store(frame_generation, Ordering::Release);
                    capture = Self::open_replay_capture(&current_target, &s, &mode);
                    // A new target starts a new capture session. Require its first frame before
                    // encoding or accepting audio; a failed WGC session must not spin forever.
                    first_capture = true;
                    *crate::sync::lock(&self.replay_target) = Some(current_target.clone());
                    last_frame = None;
                    let mut b = crate::sync::lock(&buffer);
                    b.clear();
                    last_pts_us = clock_start
                        .elapsed()
                        .saturating_sub(paused_total)
                        .as_micros() as u64;
                }
            }
            // Start the frame-time budget before audio/capture/encoding work. If we start the
            // clock only after JPEG compression, all of that work is added on top of the requested
            // interval and a nominal 60 fps replay can run substantially slower.
            crate::sync::lock(&buffer).mark_capture_started();
            // Timestamp after capture returns so a slow Desktop Duplication/WGC grab is included
            // in this interval rather than shifting its audio into the following video packet.
            let captured = match pending_initial_frame.take() {
                Some(frame) => Ok(frame),
                None => capture.grab(),
            };
            if first_capture && captured.is_err() {
                let reason = captured
                    .as_ref()
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_else(|| "capture returned no frame".into());
                crate::log::info(format!(
                    "Replay worker [JPEG]: initial capture frame unavailable; stopping this replay session cleanly ({reason})"
                ));
                frame_generation = frame_generation.wrapping_add(1);
                writer_generation.store(frame_generation, Ordering::Release);
                crate::sync::lock(&buffer).clear();
                self.replay_retry_after_ms.store(
                    (now_millis().max(0) as u64).saturating_add(15_000),
                    Ordering::Release,
                );
                self.stop_replay_buffer();
                self.set_status("Replay paused because Windows did not provide a capture frame");
                return;
            }
            if first_capture {
                self.replay_retry_after_ms.store(0, Ordering::Release);
                first_capture = false;
            }
            let now_us = clock_start
                .elapsed()
                .saturating_sub(paused_total)
                .as_micros() as u64;
            // Pair audio with the actual interval since the previous accepted frame.
            // This keeps fixed-FPS clips in real time when capture/JPEG work overruns.
            // The first chunk spans the replay-clock origin; later chunks span the time since
            // the last submitted frame. Keep audio granularity independent of video FPS and
            // allow up to ten seconds to recover from a delayed capture tick.
            let interval_us = if last_pts_us == 0 {
                now_us
            } else {
                now_us.saturating_sub(last_pts_us)
            };
            let want_frames = crate::audio::AudioPipe::frames_for_elapsed_us(interval_us);
            // A poisoned audio lock is recovered and logged instead of silently dropping the
            // audio track to silence.
            let mut a = crate::sync::lock_named(&audio, "replay audio capture state");
            a.next_chunk_into(want_frames, &mut pcm_f32);
            pcm16.clear();
            pcm16.extend(
                pcm_f32
                    .iter()
                    .map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16),
            );
            let frame = match captured {
                Ok(f) => {
                    if let Some(previous) = last_frame.replace(f) {
                        capture.recycle_frame(previous);
                    }
                    last_frame.as_ref()
                }
                Err(_) => last_frame.as_ref(),
            };
            if let Some(f) = frame {
                let pts = Some(now_us);
                let item = (frame_generation, f.clone(), std::mem::take(&mut pcm16), pts);
                let queued = if frame_writer.is_some() {
                    match frame_tx.try_send(item) {
                        Ok(()) => true,
                        Err(std::sync::mpsc::TrySendError::Full(_)) => false,
                        Err(std::sync::mpsc::TrySendError::Disconnected((
                            _generation,
                            frame,
                            audio,
                            pts,
                        ))) => {
                            crate::sync::lock(&buffer).push_with_timing(&frame, audio, pts);
                            true
                        }
                    }
                } else {
                    let (_generation, frame, audio, pts) = item;
                    crate::sync::lock(&buffer).push_with_timing(&frame, audio, pts);
                    true
                };
                // Keep the audio interval open across dropped queue frames: the next
                // accepted frame receives the whole elapsed audio span in every FPS mode.
                if queued {
                    last_pts_us = now_us.max(1);
                }
            } else {
                // No frame yet: keep real-time cadence while the first capture succeeds.
                std::thread::sleep(Duration::from_millis((1000 / nominal_fps) as u64));
            }
        }
        drop(frame_tx);
        if let Some(writer) = frame_writer {
            if writer.join().is_err() {
                crate::log::error("Replay JPEG worker panicked");
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn replay_loop_encoded(
        self: Arc<Self>,
        buffer: Arc<Mutex<EncodedReplayBuffer>>,
        audio: Arc<Mutex<crate::audio::AudioPipe>>,
        initial_target: CaptureTarget,
        _rect: RECT,
        fps: crate::capture_mode::FpsSetting,
        mode: crate::capture_mode::ModeConfig,
        mut video_enc: VideoEncoder,
        mut audio_enc: AudioEncoder,
        out_w: u32,
        out_h: u32,
        bitrate: u32,
        mut capture: capture::ReplayCapture,
        initial_frame: capture::Frame,
        clock_start: std::time::Instant,
    ) {
        let s = self.active_settings();
        let mut current_target = initial_target;
        crate::log::info(format!(
            "Replay worker [encoded]: entered; target='{}' process='{}' hwnd={} fps={:?} mode={:?} bitrate={} out={}x{}",
            current_target.title, current_target.process, current_target.hwnd, fps, mode, bitrate, out_w, out_h
        ));
        crate::log::info(
            "Replay worker [encoded]: using preflight capture backend; no second device/pool initialisation",
        );
        let nominal_fps = fps.nominal().unwrap_or(60).max(1);
        let chunk_frames = (crate::audio::SAMPLE_RATE / nominal_fps).max(1) as usize;
        let mut pcm_f32: Vec<f32> = Vec::with_capacity(chunk_frames * crate::audio::CHANNELS);
        let mut pcm16: Vec<i16> = Vec::with_capacity(chunk_frames * crate::audio::CHANNELS);
        let mut last_frame: Option<capture::Frame> = None;
        let mut pending_initial_frame = Some(initial_frame);
        let unlimited = matches!(fps, crate::capture_mode::FpsSetting::Unlimited);
        let target_check_frames = nominal_fps.max(1);
        let mut paused_at: Option<std::time::Instant> = None;
        let mut paused_total = Duration::ZERO;
        let mut last_pts_us = 0u64;
        let mut since_target_check = 0u32;
        let _ = (out_w, out_h);
        let mut sequence_header = video_enc.sequence_header().to_vec();
        let mut first_capture = true;
        let mut first_audio_chunk = true;
        let mut last_health_log = std::time::Instant::now();
        let mut captured_frames = 0u64;
        let mut capture_errors = 0u64;
        let mut no_new_frame_ticks = 0u64;
        let mut first_video_encode_logged = false;
        let mut encoded_video_samples = 0u64;
        let mut last_video_output = std::time::Instant::now();
        let mut first_loop_diagnostics = true;
        loop {
            if first_loop_diagnostics {
                crate::log::info(
                    "Replay worker [encoded]: waiting to check replay-buffer ownership mutex",
                );
            }
            let ownership_wait = std::time::Instant::now();
            let still_current = crate::sync::lock(&self.replay_encoded_buffer)
                .as_ref()
                .map(|b| Arc::ptr_eq(b, &buffer))
                .unwrap_or(false);
            if ownership_wait.elapsed() >= Duration::from_millis(100) {
                crate::log::warn(format!(
                    "Replay worker [encoded]: waited {:.1} ms for replay-buffer ownership mutex",
                    ownership_wait.elapsed().as_secs_f64() * 1000.0
                ));
            }
            if !still_current {
                crate::log::info(
                    "Replay worker [encoded]: buffer ownership changed; exiting frame loop",
                );
                break;
            }
            // Keep the last game footage during a short alt-tab grace period. The
            // foreground application must not be appended to the previous game's buffer.
            if first_loop_diagnostics {
                crate::log::info(
                    "Replay worker [encoded]: waiting to check foreground-target mutex",
                );
            }
            let target_wait = std::time::Instant::now();
            let foreground_target = crate::sync::lock(&self.target).clone();
            if target_wait.elapsed() >= Duration::from_millis(100) {
                crate::log::warn(format!(
                    "Replay worker [encoded]: waited {:.1} ms for foreground-target mutex",
                    target_wait.elapsed().as_secs_f64() * 1000.0
                ));
            }
            first_loop_diagnostics = false;
            if !self.replay_allowed_for(&foreground_target) {
                if paused_at.is_none() {
                    crate::log::info(format!(
                        "Replay worker [encoded]: pausing; foreground target '{}' ({}) is not eligible",
                        foreground_target.title, foreground_target.process
                    ));
                    paused_at = Some(std::time::Instant::now());
                }
                // Discard audio captured while the user is away from the game so it cannot
                // be appended to the game's replay when focus returns.
                let _ =
                    crate::sync::lock(&audio).next_chunk((crate::audio::SAMPLE_RATE / 10) as usize);
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            if let Some(start) = paused_at.take() {
                let paused = start.elapsed();
                paused_total += paused;
                crate::log::info(format!(
                    "Replay worker [encoded]: resuming after {:.1}s without an eligible foreground target",
                    paused.as_secs_f64()
                ));
            }
            if crate::sync::lock(&self.recording).is_some() {
                // Live recording owns the capture pipeline. Pause this timeline and discard
                // mixed audio until F9 stops; the old replay buffer is cleared below.
                if paused_at.is_none() {
                    paused_at = Some(std::time::Instant::now());
                }
                let _ =
                    crate::sync::lock(&audio).next_chunk((crate::audio::SAMPLE_RATE / 30) as usize);
                {
                    let mut b = crate::sync::lock(&buffer);
                    b.clear();
                }
                last_frame = None;
                std::thread::sleep(Duration::from_millis(30));
                continue;
            }
            let frame_started = std::time::Instant::now();
            since_target_check += 1;
            if since_target_check >= target_check_frames {
                since_target_check = 0;
                let fresh = crate::sync::lock(&self.target).clone();
                if self.replay_allowed_for(&fresh)
                    && !fresh.title.is_empty()
                    && (fresh.hwnd != current_target.hwnd
                        || !fresh.process.eq_ignore_ascii_case(&current_target.process))
                {
                    current_target = fresh;
                    // Start the new capture session and acquire its real first frame before
                    // enumerating/probing a replacement encoder. DWM window bounds can include
                    // invisible borders and are not a reliable encoder size.
                    capture = Self::open_replay_capture(&current_target, &s, &mode);
                    let target_first_frame = match capture.grab() {
                        Ok(frame) => frame,
                        Err(error) => {
                            crate::log::error(format!(
                                "Replay target changed but its first capture frame failed: {error:#}"
                            ));
                            crate::sync::lock(&buffer).clear();
                            self.stop_replay_buffer();
                            self.set_status(
                                "Replay stopped because the new target did not provide a capture frame",
                            );
                            return;
                        }
                    };
                    let (nw, nh) = crate::encoder::enc_size(
                        target_first_frame.width,
                        target_first_frame.height,
                        0,
                        0,
                    );
                    crate::log::info(format!(
                        "Replay target changed: first real frame is {}x{}; rebuilding encoder at {}x{}",
                        target_first_frame.width, target_first_frame.height, nw, nh
                    ));
                    let target_d3d_device = capture.d3d_device();
                    // A target switch is a new media timeline even when the new target has
                    // identical dimensions. Recreate BOTH encoders unconditionally so delayed
                    // samples, timestamps and codec state from the previous target cannot leak
                    // into the next clip.
                    let reset_ok = match (
                        VideoEncoder::new_with_device(
                            nw,
                            nh,
                            nominal_fps,
                            bitrate,
                            true,
                            target_d3d_device.as_ref(),
                        ),
                        AudioEncoder::new(24_000 * 8),
                    ) {
                        (Ok(ve), Ok(ae)) => {
                            if !ve.is_hardware() {
                                crate::log::warn(format!(
                                    "Replay target changed: hardware H.264 unavailable; continuing with software encoder '{}' (higher CPU usage)",
                                    ve.name()
                                ));
                                self.set_status(
                                    "Instant replay active · software H.264 fallback (higher CPU usage)",
                                );
                            } else {
                                crate::log::info(format!(
                                    "Replay target changed: hardware H.264 encoder '{}' active",
                                    ve.name()
                                ));
                                self.set_status("Instant replay active · hardware H.264");
                            }
                            video_enc = ve;
                            audio_enc = ae;
                            sequence_header = video_enc.sequence_header().to_vec();
                            let mut b = crate::sync::lock(&buffer);
                            b.clear();
                            b.set_codec_config(video_enc.sequence_header(), &audio_enc.user_data());
                            true
                        }
                        (Err(e), _) => {
                            crate::log::error(format!(
                                "Could not recreate video encoder after replay target change: {e:#}"
                            ));
                            false
                        }
                        (_, Err(e)) => {
                            crate::log::error(format!(
                                "Could not recreate audio encoder after replay target change: {e:#}"
                            ));
                            false
                        }
                    };
                    if !reset_ok {
                        crate::sync::lock(&buffer).clear();
                        self.stop_replay_buffer();
                        self.set_status(
                            "Replay stopped because its encoder could not be restarted for the new target",
                        );
                        return;
                    }
                    // Reuse the frame acquired before encoder creation; do not capture a
                    // second frame or recreate the WGC pool for the same target.
                    pending_initial_frame = Some(target_first_frame);
                    // A changed target gets a fresh first-frame deadline.
                    first_capture = true;
                    *crate::sync::lock(&self.replay_target) = Some(current_target.clone());
                    last_frame = None;
                    let mut b = crate::sync::lock(&buffer);
                    b.clear();
                    last_pts_us = clock_start
                        .elapsed()
                        .saturating_sub(paused_total)
                        .as_micros() as u64;
                }
            }
            // Capture first, then stamp the interval at the instant the frame is available.
            // This includes time spent blocked in the capture API in the matching audio packet.
            if first_capture {
                crate::log::info(
                    "Replay worker [encoded]: consuming the first frame acquired during startup preflight",
                );
            }
            let capture_started = std::time::Instant::now();
            let captured = match pending_initial_frame.take() {
                Some(frame) => Ok(frame),
                None => capture.grab(),
            };
            let capture_elapsed = capture_started.elapsed();
            match &captured {
                Ok(frame) => {
                    captured_frames = captured_frames.saturating_add(1);
                    if first_capture {
                        crate::log::info(format!(
                            "Replay worker [encoded]: first preflight frame accepted {}x{} stride={} bytes={}",
                            frame.width, frame.height, frame.stride, frame.bgra.len()
                        ));
                    }
                }
                Err(error) => {
                    let detail = format!("{error:#}");
                    if detail.contains(
                        "No new frame is currently available from Windows Graphics Capture",
                    ) {
                        // WGC is update-driven. A tick without a new compositor frame is
                        // normal when the target presents below the requested replay rate;
                        // the previous frame is reused to keep the output timeline constant.
                        no_new_frame_ticks = no_new_frame_ticks.saturating_add(1);
                    } else {
                        capture_errors = capture_errors.saturating_add(1);
                    }
                    if first_capture {
                        crate::log::info(format!(
                            "Replay worker [encoded]: first frame was not available after {:.1} ms: {detail}",
                            capture_elapsed.as_secs_f64() * 1000.0
                        ));
                    }
                }
            }
            if first_capture && captured.is_err() {
                let reason = captured
                    .as_ref()
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_else(|| "capture returned no frame".into());
                crate::log::info(format!(
                    "Replay worker [encoded]: capture did not produce an initial frame; stopping this replay session cleanly ({reason})"
                ));
                crate::sync::lock(&buffer).clear();
                self.replay_retry_after_ms.store(
                    (now_millis().max(0) as u64).saturating_add(15_000),
                    Ordering::Release,
                );
                self.stop_replay_buffer();
                self.set_status("Replay paused because Windows did not provide a capture frame");
                return;
            }
            if first_capture {
                self.replay_retry_after_ms.store(0, Ordering::Release);
            }
            first_capture = false;
            let now_us = clock_start
                .elapsed()
                .saturating_sub(paused_total)
                .as_micros() as u64;
            // Keep audio consumption tied to elapsed capture time, not the requested
            // video rate. If capture/encoding overruns a frame deadline, the next audio
            // packet grows to cover that interval instead of silently shortening the clip.
            let elapsed_us = now_us.saturating_sub(last_pts_us);
            let want_frames = crate::audio::AudioPipe::frames_for_elapsed_us(if last_pts_us == 0 {
                now_us
            } else {
                elapsed_us
            });
            let mut a = crate::sync::lock_named(&audio, "replay audio capture state");
            if first_audio_chunk {
                crate::log::info(format!(
                    "Replay worker [encoded]: first audio chunk begin (requested_frames={want_frames})"
                ));
            }
            a.next_chunk_into(want_frames, &mut pcm_f32);
            if first_audio_chunk {
                crate::log::info(format!(
                    "Replay worker [encoded]: first audio chunk complete (samples={})",
                    pcm_f32.len()
                ));
                first_audio_chunk = false;
            }
            pcm16.clear();
            pcm16.extend(
                pcm_f32
                    .iter()
                    .map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16),
            );
            let frame = match captured {
                Ok(f) => {
                    if let Some(previous) = last_frame.replace(f) {
                        capture.recycle_frame(previous);
                    }
                    last_frame.as_ref()
                }
                Err(_) => last_frame.as_ref(),
            };
            if let Some(f) = frame {
                // Both capture modes use Media Foundation's 100 ns timebase.
                // now_us is microseconds, so convert to 100 ns units in either mode.
                let pts_100ns = now_us as i64 * 10;
                // The capture can be a different size than the requested output (a window
                // resized, DPI, or a clamped rect). Recreate the encoder on size change and
                // clear the ring so a stream never mixes dimensions.
                let (ew, eh) = crate::encoder::enc_size(f.width, f.height, 0, 0);
                if ew != video_enc.width() || eh != video_enc.height() {
                    let capture_d3d_device = capture.d3d_device();
                    match VideoEncoder::new_with_device(
                        ew,
                        eh,
                        nominal_fps,
                        bitrate,
                        true,
                        capture_d3d_device.as_ref(),
                    ) {
                        Ok(ve) if ve.is_hardware() => {
                            video_enc = ve;
                            sequence_header = video_enc.sequence_header().to_vec();
                            let mut b = crate::sync::lock(&buffer);
                            b.clear();
                            b.set_codec_config(video_enc.sequence_header(), &audio_enc.user_data());
                        }
                        Ok(ve) => {
                            crate::log::error(format!(
                                "Replay stopped: replacement encoder '{}' is not hardware accelerated",
                                ve.name()
                            ));
                            crate::sync::lock(&buffer).clear();
                            self.stop_replay_buffer();
                            self.set_status("Replay stopped because the resized target has no supported hardware encoder");
                            return;
                        }
                        Err(e) => {
                            crate::log::error(format!(
                                "Replay stopped: could not recreate encoder for resized target: {e:#}"
                            ));
                            crate::sync::lock(&buffer).clear();
                            self.stop_replay_buffer();
                            self.set_status("Replay stopped because its encoder could not be restarted after a resolution change");
                            return;
                        }
                    }
                }
                // Encode video. The encoder's own timestamps are kept (they are monotonic and
                // already account for reordering); the ring rebases them when drained.
                let encode_started = std::time::Instant::now();
                let encoded = video_enc.encode_at(&f.bgra, f.stride, pts_100ns);
                if !first_video_encode_logged {
                    first_video_encode_logged = true;
                    match &encoded {
                        Ok(samples) if samples.is_empty() => crate::log::info(format!(
                            "Replay worker [encoded]: first frame accepted; hardware encoder is priming (no access unit emitted yet, elapsed_ms={:.1})",
                            encode_started.elapsed().as_secs_f64() * 1000.0
                        )),
                        Ok(samples) => crate::log::info(format!(
                            "Replay worker [encoded]: first frame encoded (output_samples={}, elapsed_ms={:.1})",
                            samples.len(), encode_started.elapsed().as_secs_f64() * 1000.0
                        )),
                        Err(error) => crate::log::error(format!(
                            "Replay worker [encoded]: first video encode failed after {:.1} ms: {error:#}",
                            encode_started.elapsed().as_secs_f64() * 1000.0
                        )),
                    }
                }
                // Hardware encoders deliver the SPS/PPS only after the first stream-change
                // negotiation, so keep the ring's codec config in sync with the encoder.
                if video_enc.sequence_header() != sequence_header.as_slice() {
                    sequence_header = video_enc.sequence_header().to_vec();
                    let mut b = crate::sync::lock(&buffer);
                    b.set_codec_config(&sequence_header, &audio_enc.user_data());
                }
                match encoded {
                    Ok(vid_samples) => {
                        if !vid_samples.is_empty() {
                            encoded_video_samples =
                                encoded_video_samples.saturating_add(vid_samples.len() as u64);
                            last_video_output = std::time::Instant::now();
                        }
                        let mut b = crate::sync::lock(&buffer);
                        for sample in vid_samples {
                            b.push_video(sample);
                        }
                    }
                    Err(e) => {
                        crate::log::error(format!(
                            "Replay video encoder failed; attempting recovery: {e:#}"
                        ));
                        // Samples from a failed MFT session may be incomplete or out of order.
                        // Drop the current GOP before attempting to resume.
                        crate::sync::lock(&buffer).clear();
                        let capture_d3d_device = capture.d3d_device();
                        match VideoEncoder::new_with_device(
                            video_enc.width(),
                            video_enc.height(),
                            nominal_fps,
                            bitrate,
                            true,
                            capture_d3d_device.as_ref(),
                        ) {
                            Ok(replacement) if replacement.is_hardware() => {
                                video_enc = replacement;
                                sequence_header = video_enc.sequence_header().to_vec();
                                let mut b = crate::sync::lock(&buffer);
                                b.clear();
                                b.set_codec_config(
                                    video_enc.sequence_header(),
                                    &audio_enc.user_data(),
                                );
                                crate::log::info("Replay video encoder recovered");
                            }
                            Ok(replacement) => {
                                crate::log::error(format!(
                                    "Replay video recovery refused software encoder '{}'",
                                    replacement.name()
                                ));
                                self.stop_replay_buffer();
                                self.set_status(
                                    "Replay stopped because video encoder recovery was unavailable",
                                );
                                return;
                            }
                            Err(recovery) => {
                                crate::log::error(format!(
                                    "Replay video encoder recovery failed: {recovery:#}"
                                ));
                                self.stop_replay_buffer();
                                self.set_status(
                                    "Replay stopped because video encoder recovery failed",
                                );
                                return;
                            }
                        }
                    }
                }
                // Encode audio with its own timeline so A/V stay paired. Never silently discard
                // an encoder error: clear the ring because it can no longer guarantee continuity.
                // The PCM packet covers the interval ending at this video timestamp.
                // Stamp its start so the AAC timeline reflects the actual captured sample count.
                let audio_frames = pcm16.len() / crate::audio::CHANNELS;
                let audio_duration_us =
                    audio_frames as u64 * 1_000_000 / crate::audio::SAMPLE_RATE as u64;
                let audio_pts_100ns = now_us.saturating_sub(audio_duration_us) as i64 * 10;
                match audio_enc.encode_at(&pcm16, audio_pts_100ns) {
                    Ok(aud_samples) => {
                        let mut b = crate::sync::lock(&buffer);
                        for sample in aud_samples {
                            b.push_audio(sample);
                        }
                    }
                    Err(e) => {
                        crate::log::error(format!(
                            "Replay audio encoder failed; attempting recovery: {e:#}"
                        ));
                        match AudioEncoder::new(24_000 * 8) {
                            Ok(replacement) => {
                                audio_enc = replacement;
                                let mut b = crate::sync::lock(&buffer);
                                b.clear();
                                b.set_codec_config(
                                    video_enc.sequence_header(),
                                    &audio_enc.user_data(),
                                );
                                crate::log::info("Replay audio encoder recovered");
                            }
                            Err(recovery) => {
                                crate::log::error(format!(
                                    "Replay audio encoder recovery failed: {recovery:#}"
                                ));
                                self.stop_replay_buffer();
                                self.set_status(
                                    "Replay stopped because audio encoder recovery failed",
                                );
                                return;
                            }
                        }
                    }
                }
                // Advance the audio clock only after this frame/audio interval was
                // submitted, so a dropped capture frame is included in the next interval.
                last_pts_us = now_us.max(1);
            }
            if last_health_log.elapsed() >= Duration::from_secs(5) {
                let keyframes = crate::sync::lock(&buffer).keyframe_count();
                crate::log::info(format!(
                    "Replay worker [encoded] health: frames_acquired={} no_new_frame_ticks={} capture_errors={} video_access_units={} keyframes={} seconds_since_video_output={:.1} encoder='{}' hardware={} elapsed_s={:.1}",
                    captured_frames, no_new_frame_ticks, capture_errors, encoded_video_samples,
                    keyframes, last_video_output.elapsed().as_secs_f64(), video_enc.name(),
                    video_enc.is_hardware(), clock_start.elapsed().as_secs_f64()
                ));
                last_health_log = std::time::Instant::now();
            }
            // Pace against the start of the capture/encode cycle. Sleeping a full frame
            // interval after the work made the real cadence slower than the configured FPS
            // and accumulated A/V drift under load.
            if !unlimited {
                let frame_period = Duration::from_secs_f64(1.0 / nominal_fps as f64);
                let remaining = frame_period.saturating_sub(frame_started.elapsed());
                if !remaining.is_zero() {
                    std::thread::sleep(remaining);
                }
            }
        }
    }

    fn open_replay_capture(
        target: &CaptureTarget,
        s: &Settings,
        mode: &crate::capture_mode::ModeConfig,
    ) -> capture::ReplayCapture {
        let rect: RECT = if target.hwnd != 0 {
            game::target_rect(target)
        } else {
            game::highlighted_rect(0)
        };
        let hwnd = if target.hwnd != 0 {
            Some(HWND(target.hwnd as *mut _))
        } else {
            None
        };
        let selected_gpu = capture::gpu_for_window(&s.gpu, hwnd);
        crate::log::info(format!(
            "Replay capture: opening target='{}' process='{}' hwnd={} rect=({},{} {}x{}) backend_preference={} gpu={} (configured={})",
            target.title,
            target.process,
            target.hwnd,
            rect.left,
            rect.top,
            (rect.right - rect.left).max(0),
            (rect.bottom - rect.top).max(0),
            if s.direct_capture { "WGC" } else { "DXGI" },
            selected_gpu,
            if s.gpu.trim().is_empty() { "Auto" } else { &s.gpu }
        ));
        let mut cap = capture::ReplayCapture::new_rect(
            hwnd,
            rect,
            &selected_gpu,
            s.capture_cursor,
            s.direct_capture,
        );
        crate::log::info("Replay capture: backend construction returned");
        let (w, h) = (
            (rect.right - rect.left).max(2) as u32,
            (rect.bottom - rect.top).max(2) as u32,
        );
        if let Some((out_w, out_h)) = crate::capture_mode::frame_output(w, h, mode) {
            cap.set_output(Some(capture::FrameOutput {
                width: out_w,
                height: out_h,
                mode: *mode,
            }));
        }
        if let Err(error) = cap.start() {
            crate::log::error(format!("Replay capture: backend start failed: {error:#}"));
        } else {
            crate::log::info("Replay capture: backend start completed");
        }
        cap
    }

    /// Queue all F8 work away from the window thread. Buffer locks can be held by the
    /// capture worker while it appends frames, so even draining the ring must never block
    /// the native message pump.
    pub fn capture_replay_clip_async(self: &Arc<Self>) -> bool {
        let already_saving = self.replay_save_active.swap(true, Ordering::AcqRel);
        if !already_saving {
            self.replay_save_progress.store(0, Ordering::Release);
            self.set_status("Preparing replay clip…");
        }
        let engine = Arc::clone(self);
        match std::thread::Builder::new()
            .name("clipvault-replay-request".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                crate::log::info("F8: replay clip preparation started on background thread");
                let started = engine.capture_replay_clip();
                crate::log::info(format!(
                    "F8: replay clip preparation finished (save_started={started})"
                ));
                if !started && !engine.replay_save_gate.is_held() {
                    engine.replay_save_active.store(false, Ordering::Release);
                }
                engine.post_refresh();
            }) {
            Ok(_) => true,
            Err(e) => {
                crate::log::error(format!("Could not start F8 replay request thread: {e}"));
                if !already_saving {
                    self.replay_save_active.store(false, Ordering::Release);
                }
                self.set_status(format!("Could not start clip capture: {e}"));
                false
            }
        }
    }

    /// F8 "Capture clip": encode the previous N seconds from the rolling replay buffer into an MP4.
    pub fn capture_replay_clip(self: &Arc<Self>) -> bool {
        if crate::sync::lock(&self.recording).is_some() {
            self.set_status("A recording is already in progress - stop it first");
            return false;
        }
        // v0.3.0 encoded path: remux already-encoded samples instead of re-encoding JPEGs.
        if crate::sync::lock(&self.replay_encoded_buffer).is_some() {
            return self.capture_replay_clip_encoded();
        }
        if crate::sync::lock(&self.replay_buffer).is_none() {
            let target = crate::sync::lock(&self.target).clone();
            let settings = self.active_settings();
            if let Some(reason) = replay_target_rejection_reason(&target, settings.clip_any_target)
            {
                crate::log::warn(format!(
                    "F8 rejected: {reason} (title='{}', process='{}', is_game={}, clip_any_target={})",
                    target.title, target.process, target.is_game, settings.clip_any_target
                ));
                self.set_status(reason);
                return false;
            }
            crate::log::warn(format!(
                "F8 rejected: eligible target '{}' ({}) has no active replay buffer (clip_any_target={})",
                target.title, target.process, settings.clip_any_target
            ));
            self.set_status("Replay buffer is not ready yet - try again in a moment");
            return false;
        }
        // Only one F8 save may run at a time: a second save would drain the live buffer again
        // and (previously) deleted the first save's temporary file while it was still encoding.
        if !self.replay_save_gate.try_acquire() {
            self.set_status("A clip is already being saved - please wait for it to finish");
            return false;
        }
        // Hold the outer Option lock while checking and draining. The previous two-lock
        // sequence allowed stop_replay_buffer() to replace the buffer with None between the
        // readiness check and drain, turning a normal target/settings transition into a panic.
        let drain_result = {
            let buffer = crate::sync::lock(&self.replay_buffer);
            match buffer.as_ref() {
                Some(buf) => {
                    let mut buf = crate::sync::lock(buf);
                    let frames_ready = buf.frame_count();
                    if frames_ready < 2 {
                        Err(Some(buf.current_seconds()))
                    } else {
                        Ok(buf.drain())
                    }
                }
                None => Err(None),
            }
        };
        let drain = match drain_result {
            Ok(drain) => drain,
            Err(Some(secs)) => {
                self.replay_save_gate.release();
                crate::log::warn(format!(
                    "F8 rejected: JPEG replay buffer still filling ({secs:.1}s available, {}s requested)",
                    self.active_settings().max_clip_seconds
                ));
                self.set_status(format!(
                    "Replay buffer is still filling ({:.1}s of {}s) - try again",
                    secs,
                    self.active_settings().max_clip_seconds
                ));
                return false;
            }
            Err(None) => {
                self.replay_save_gate.release();
                crate::log::error(
                    "F8 failed: JPEG replay buffer stopped before a clip could be drained",
                );
                self.set_status(
                    "Replay buffer stopped before the clip could be captured - try again",
                );
                return false;
            }
        };
        let s = self.active_settings();
        // Use the target the buffered footage actually came from rather than whatever window is
        // focused when F8 is pressed (usually ClipVault itself for the in-app button).
        let target = crate::sync::lock(&self.replay_target)
            .clone()
            .unwrap_or_else(|| self.active_target());
        let _fps = drain.fps.max(1);
        let tmp_dir = crate::sync::lock(&self.lib).temp_dir();
        let _ = std::fs::create_dir_all(&tmp_dir);
        // Unique temporary file per save: saves can take tens of seconds and the replay buffer
        // keeps running meanwhile, so a fixed per-PID name would collide with the next save.
        let seq = self.replay_save_seq.fetch_add(1, Ordering::Relaxed);
        let out_path = tmp_dir.join(replay_temp_name(std::process::id(), seq));
        self.set_status("Saving clip from replay buffer…");
        let engine = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("clipvault-replay-save".into())
            .stack_size(48 * 1024 * 1024)
            .spawn(move || {
                let _save_guard = ReplaySaveGuard(engine.clone());
                let prefer_h264 = s.encoder != "H.265";
                let bitrate = s.mode_bitrate_bps(&s.replay_mode());
                let seconds = drain.seconds;
                let result =
                    crate::encoder::encode_replay_to_mp4(&out_path, &drain, bitrate, prefer_h264);
                let _ = drain;
                match result {
                    Ok(()) => match engine.finalize_clip(&out_path, &target, seconds) {
                        Ok(item) => {
                            engine.set_status(format!(
                                "Clip saved from previous {:.1}s - {}",
                                item.duration_seconds, item.game
                            ));
                        }
                        Err(e) => {
                            crate::log::error(format!(
                                "Could not save clip from replay buffer: {e:#}"
                            ));
                            let _ = std::fs::remove_file(&out_path);
                            engine.set_status(format!("Could not save clip: {e}"));
                        }
                    },
                    Err(e) => {
                        crate::log::error(format!("Replay clip encoding failed: {e:#}"));
                        let _ = std::fs::remove_file(&out_path);
                        engine.set_status(format!("Clip encoding failed: {e}"));
                    }
                }
                engine.post_refresh();
            });
        if let Err(e) = spawned {
            self.replay_save_gate.release();
            crate::log::error(format!("Could not start replay encoder thread: {e}"));
            self.set_status(format!("Could not start replay encoder: {e}"));
            return false;
        }
        true
    }

    /// F8 save from the encoded ring: drain finished H.264/AAC samples and remux them into an
    /// MP4. No decode or re-encode happens here, so the save is a fast copy.
    fn capture_replay_clip_encoded(self: &Arc<Self>) -> bool {
        if !self.replay_save_gate.try_acquire() {
            self.set_status("A clip is already being saved - please wait for it to finish");
            return false;
        }
        // As with the JPEG path, keep the outer Option lock held from readiness check
        // through drain so a concurrent stop/target change cannot invalidate the buffer.
        let requested_seconds = self.active_settings().max_clip_seconds as f64;
        let drain_result = {
            let buffer = crate::sync::lock(&self.replay_encoded_buffer);
            match buffer.as_ref() {
                Some(buf) => {
                    let mut buf = crate::sync::lock(buf);
                    let frames = buf.video_count();
                    let has_key = buf.has_keyframe();
                    let secs = buf.current_seconds();
                    if frames < 2 || !has_key {
                        crate::log::warn(format!(
                            "F8 rejected: encoded replay has insufficient samples (video_samples={frames}, keyframes={}, buffered={secs:.2}s)",
                            buf.keyframe_count()
                        ));
                        Err(secs)
                    } else {
                        let drain = buf.drain_clip();
                        Ok(drain)
                    }
                }
                None => {
                    return {
                        self.replay_save_gate.release();
                        crate::log::error(
                            "F8 failed: encoded replay buffer disappeared before the drain lock was acquired",
                        );
                        self.set_status(
                            "Replay buffer stopped before the clip could be captured - try again",
                        );
                        false
                    }
                }
            }
        };
        let drain = match drain_result {
            Ok(drain) if drain.video.is_empty() => {
                self.replay_save_gate.release();
                crate::log::error(format!(
                    "F8 failed: encoded replay drain could not reserve its copy (buffered={:.2}s); live ring retained",
                    drain.seconds
                ));
                self.set_status(
                    "Not enough replay memory to copy this clip - wait for the buffer to trim and try again",
                );
                return false;
            }
            Ok(drain) => drain,
            Err(secs) => {
                self.replay_save_gate.release();
                crate::log::warn(format!(
                    "F8 rejected: encoded replay buffer has insufficient footage ({secs:.1}s available)"
                ));
                self.set_status(format!(
                    "Not enough replay footage yet ({secs:.1}s available) - keep playing and try again"
                ));
                return false;
            }
        };
        let s = self.active_settings();
        let target = crate::sync::lock(&self.replay_target)
            .clone()
            .unwrap_or_else(|| self.active_target());
        let tmp_dir = crate::sync::lock(&self.lib).temp_dir();
        let _ = std::fs::create_dir_all(&tmp_dir);
        let seq = self.replay_save_seq.fetch_add(1, Ordering::Relaxed);
        let out_path = tmp_dir.join(replay_temp_name(std::process::id(), seq));
        self.set_status("Saving clip from replay buffer…");
        let engine = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("clipvault-replay-mux".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let _save_guard = ReplaySaveGuard(engine.clone());
                let bitrate = s.mode_bitrate_bps(&s.replay_mode());
                let fps = drain.fps.max(1);
                let seconds = drain.seconds;
                crate::log::info(format!(
                    "F8 save: detached snapshot ready (video_samples={}, audio_samples={}, duration={:.1}s, payload_bytes={})",
                    drain.video.len(),
                    drain.audio.len(),
                    seconds,
                    drain.accounted_bytes()
                ));
                let save_started = std::time::Instant::now();
                crate::log::info("F8 save: direct MP4 writer started");
                let direct_progress_engine = engine.clone();
                let direct_result = crate::mp4_writer::write_encoded_drain(
                    &out_path,
                    &drain,
                    move |percent| {
                        let previous = direct_progress_engine
                            .replay_save_progress
                            .swap(percent as u64, Ordering::Relaxed);
                        if previous != percent as u64 {
                            direct_progress_engine.post_refresh();
                        }
                    },
                );
                let result = match direct_result {
                    Ok(()) => {
                        crate::log::info(format!(
                            "F8 save: direct MP4 write complete in {:.2}s",
                            save_started.elapsed().as_secs_f64()
                        ));
                        Ok(())
                    }
                    Err(direct_error) => {
                        crate::log::warn(format!(
                            "F8 save: direct MP4 writer declined this stream; falling back to Media Foundation remux: {direct_error:#}"
                        ));
                        let _ = std::fs::remove_file(&out_path);
                        let fallback_started = std::time::Instant::now();
                        let fallback_progress_engine = engine.clone();
                        let fallback = crate::live_encode::mux_drain_to_mp4_with_progress(
                            &out_path,
                            &drain,
                            bitrate,
                            fps,
                            move |percent| {
                                let previous = fallback_progress_engine
                                    .replay_save_progress
                                    .swap(percent as u64, Ordering::Relaxed);
                                if previous != percent as u64 {
                                    fallback_progress_engine.post_refresh();
                                }
                            },
                        );
                        if fallback.is_ok() {
                            crate::log::info(format!(
                                "F8 save: Media Foundation fallback remux completed in {:.2}s",
                                fallback_started.elapsed().as_secs_f64()
                            ));
                        }
                        fallback
                    }
                };
                match result {
                    Ok(()) => {
                        engine.replay_save_progress.store(99, Ordering::Relaxed);
                        crate::log::info(format!(
                            "F8 save: MP4 write complete in {:.2}s; finalizing library entry",
                            save_started.elapsed().as_secs_f64()
                        ));
                        let library_started = std::time::Instant::now();
                        match engine.finalize_clip(&out_path, &target, seconds) {
                            Ok(item) => {
                                engine.replay_save_progress.store(100, Ordering::Release);
                                crate::log::info(format!(
                                    "F8 save: library entry finalized in {:.2}s (total {:.2}s)",
                                    library_started.elapsed().as_secs_f64(),
                                    save_started.elapsed().as_secs_f64()
                                ));
                                engine.set_status(format!(
                                    "Clip saved from previous {:.1}s - {}",
                                    item.duration_seconds, item.game
                                ))
                            }
                            Err(e) => {
                                crate::log::error(format!(
                                    "F8 save: library finalization failed after {:.2}s: {e:#}",
                                    library_started.elapsed().as_secs_f64()
                                ));
                                let _ = std::fs::remove_file(&out_path);
                                engine.set_status(format!("Could not save clip: {e}"));
                            }
                        }
                    }
                    Err(e) => {
                        crate::log::error(format!("F8 save: MP4 remux failed: {e:#}"));
                        let _ = std::fs::remove_file(&out_path);
                        engine.set_status(format!("Clip encoding failed: {e}"));
                    }
                }
                crate::log::info("F8 save: worker finished");
                engine.post_refresh();
            });
        if let Err(e) = spawned {
            self.replay_save_gate.release();
            self.replay_save_active.store(false, Ordering::Release);
            crate::log::error(format!("Could not start replay mux thread: {e}"));
            self.set_status(format!("Could not start replay encoder: {e}"));
            return false;
        }
        true
    }

    /// Queue F9 startup away from the window thread. Device/encoder creation can block for
    /// seconds on some Windows driver stacks, so the hotkey handler must only enqueue work.
    pub fn start_recording_async(self: &Arc<Self>) -> bool {
        if crate::sync::lock(&self.recording).is_some() {
            return self.stop_recording();
        }
        if self.recording_starting.swap(true, Ordering::AcqRel) {
            self.set_status("Recording is already starting…");
            return false;
        }
        self.set_status("Starting recording…");
        let engine = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("clipvault-record-start".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                struct Reset<'a>(&'a AtomicBool);
                impl Drop for Reset<'_> {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Release);
                    }
                }
                let _reset = Reset(&engine.recording_starting);
                crate::log::info("F9 recording initialisation started on background thread");
                let started = engine.start_or_stop_recording(None);
                crate::log::info(format!(
                    "F9 recording initialisation finished (started={started})"
                ));
            });
        if let Err(e) = spawned {
            self.recording_starting.store(false, Ordering::Release);
            crate::log::error(format!(
                "Could not start recording initialisation thread: {e}"
            ));
            self.set_status(format!("Could not start recording: {e}"));
            return false;
        }
        true
    }

    pub fn start_or_stop_recording(
        self: &Arc<Self>,
        target_override: Option<CaptureTarget>,
    ) -> bool {
        if crate::sync::lock(&self.recording).is_some() {
            self.stop_recording();
            return false;
        }
        let s = self.active_settings();
        let target = target_override.unwrap_or_else(|| self.active_target());
        let rect: RECT = if target.hwnd != 0 {
            game::target_rect(&target)
        } else {
            game::highlighted_rect(0)
        };
        // The rolling replay worker owns its own Media Foundation encoder. Stop it and wait
        // for the worker to release that encoder before opening the F9 recording pipeline.
        crate::log::info("F9: stopping replay buffer before live recording");
        self.stop_replay_buffer();
        let replay_shutdown_started = std::time::Instant::now();
        while self.replay_starting.load(Ordering::Acquire)
            || self.replay_workers.load(Ordering::Acquire) != 0
        {
            if replay_shutdown_started.elapsed() >= Duration::from_secs(5) {
                let message = "Could not start recording because the replay encoder did not shut down in time. Try again after restarting ClipVault.";
                crate::log::error(message);
                self.set_status(message);
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Clear once more in case replay initialisation completed just before the first stop.
        self.stop_replay_buffer();
        crate::log::info("F9: replay buffer stopped; opening live recording pipeline");
        let tmp_dir = crate::sync::lock(&self.lib).temp_dir();
        // Disk-space guard: refuse to start a recording when the library volume is nearly full.
        if let Err(reason) = crate::disk::can_start(crate::disk::free_bytes(&tmp_dir)) {
            crate::log::error(format!("Recording not started: {reason}"));
            self.set_status(reason);
            return false;
        }
        let _ = std::fs::create_dir_all(&tmp_dir);
        let out_path = tmp_dir.join(crate::library::partial_recording_name(std::process::id()));
        let _ = std::fs::remove_file(&out_path);
        let mode = s.record_mode();
        let fps = mode.fps;
        let bitrate = s.mode_bitrate_bps(&mode);
        let prefer_h264 = s.encoder != "H.265";
        crate::log::info(format!(
            "F9 settings applied: fps={fps:?}, resolution={:?}, bitrate={} bps, encoder={}, gpu={}, direct_capture={}, cursor={}, microphone={}, system_audio={}",
            mode.resolution, bitrate, s.encoder, s.gpu, s.direct_capture,
            s.capture_cursor, s.microphone, s.system_audio
        ));
        let (src_w, src_h) = (
            (rect.right - rect.left).max(2) as u32,
            (rect.bottom - rect.top).max(2) as u32,
        );
        // A resolution preset always applies and fits the source; Native keeps the source size.
        let output =
            crate::capture_mode::frame_output(src_w, src_h, &mode).map(|(out_w, out_h)| {
                capture::FrameOutput {
                    width: out_w,
                    height: out_h,
                    mode,
                }
            });
        let mut audio_pipe =
            crate::audio::AudioPipe::new(s.microphone, &s.microphone_device, s.system_audio);
        crate::log::info("F9: starting audio capture");
        let _audio_started = audio_pipe.start();
        crate::log::info("F9: audio capture initialisation returned");
        let audio = Arc::new(Mutex::new(audio_pipe));
        let stop_note: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let cfg = RecorderConfig {
            hwnd: target.hwnd,
            rect,
            out_path: out_path.clone(),
            // F9 is user-stopped; the encoder still terminates on disk/resource failure.
            duration: f64::INFINITY,
            fps,
            bitrate_bps: bitrate,
            output,
            gpu: s.gpu.clone(),
            cursor: s.capture_cursor,
            prefer_wgc: s.direct_capture,
            prefer_h264,
            audio: audio.clone(),
            stop_note: stop_note.clone(),
        };
        crate::log::info("F9: opening video capture and encoder");
        let control = match capture::start_recording(cfg) {
            Ok(control) => control,
            Err(e) => {
                crate::log::error(format!("Could not start recording: {e:#}"));
                self.set_status(format!("Could not start recording: {e}"));
                return false;
            }
        };
        crate::log::info("F9: video capture and encoder initialised");
        *crate::sync::lock(&self.recording) = Some(control);
        *crate::sync::lock(&self.recording_target) = Some(target.clone());
        *crate::sync::lock(&self.recording_file) = Some(out_path.to_string_lossy().to_string());
        *crate::sync::lock(&self.recording_stop_note) = Some(stop_note);
        self.recording_started_ms
            .store(now_millis().max(0) as u64, Ordering::Relaxed);
        self.recording_elapsed_ms.store(0, Ordering::Relaxed);
        self.capture_ready.store(false, Ordering::Relaxed);
        self.set_status(format!("Recording {} · unlimited duration", target.title));
        true
    }

    pub fn stop_recording(self: &Arc<Self>) -> bool {
        let mut control = match crate::sync::lock(&self.recording).take() {
            Some(c) => c,
            None => return false,
        };
        self.set_status("Finishing clip…");
        let tmp = crate::sync::lock(&self.recording_file)
            .take()
            .map(PathBuf::from);
        let target = crate::sync::lock(&self.recording_target)
            .take()
            .unwrap_or_default();
        let stop_note = crate::sync::lock(&self.recording_stop_note).take();
        let elapsed_ms = self.recording_elapsed_ms.load(Ordering::Relaxed) as f64 / 1000.0;
        // The UI thread must stay responsive while the encoder flushes the MP4: join the capture
        // worker on a helper thread with a generous stack, then finalize the clip into the library.
        let engine = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("clipvault-finalize".into())
            .stack_size(48 * 1024 * 1024)
            .spawn(move || {
                let result = control.join();
                engine.finish_recording(result, tmp, target, elapsed_ms, stop_note);
            });
        if let Err(e) = spawned {
            crate::log::error(format!("Could not start recorder finalizer: {e}"));
            self.set_status(format!("Could not start recorder finalizer: {e}"));
        }
        true
    }

    fn finish_recording(
        &self,
        result: Result<()>,
        tmp: Option<PathBuf>,
        target: CaptureTarget,
        elapsed_ms: f64,
        stop_note: Option<Arc<Mutex<Option<String>>>>,
    ) -> bool {
        match result {
            Ok(()) => {
                if let Some(tmp_path) = tmp {
                    match self.finalize_clip(&tmp_path, &target, elapsed_ms.max(0.25)) {
                        Ok(item) => {
                            let note = stop_note
                                .as_ref()
                                .and_then(|n| crate::sync::lock(n).clone());
                            if let Some(n) = &note {
                                crate::log::warn(format!(
                                    "Recording stopped early: {n} (clip {})",
                                    item.file
                                ));
                            }
                            self.capture_ready.store(true, Ordering::Relaxed);
                            let text = match note {
                                Some(n) => format!(
                                    "Clip saved - {} - {:.1}s ({n})",
                                    item.game, item.duration_seconds
                                ),
                                None => format!(
                                    "Clip saved - {} - {:.1}s",
                                    item.game, item.duration_seconds
                                ),
                            };
                            self.set_status(text);
                            self.refresh_target();
                            return true;
                        }
                        Err(e) => {
                            crate::log::error(format!("Could not save clip: {e:#}"));
                            self.set_status(format!("Could not save clip: {e}"));
                        }
                    }
                }
            }
            Err(e) => {
                let msg = format!("{e}");
                if let Some(tp) = tmp {
                    let _ = std::fs::remove_file(tp);
                }
                if !msg.contains("cancelled") {
                    crate::log::error(format!("Recording failed: {msg}"));
                    self.set_status(format!("Recording failed: {e}"));
                } else {
                    self.set_status("Recording cancelled");
                }
            }
        }
        self.refresh_target();
        false
    }

    fn finalize_clip(
        &self,
        tmp_path: &Path,
        target: &CaptureTarget,
        duration: f64,
    ) -> Result<MediaItem> {
        let (out_path, category, display, slug) = {
            let mut lib = crate::sync::lock(&self.lib);
            self.destination(target, &mut lib, "clip", "mp4")
        };
        crate::library::move_or_copy(tmp_path, &out_path)?;
        let (w, h) =
            probe_mp4_size(&out_path).unwrap_or((target.width as u32, target.height as u32));
        let mut lib = crate::sync::lock(&self.lib);
        let item = self.record_new_item(
            &mut lib, &out_path, &category, &display, &slug, "clip", duration, w, h,
        )?;
        let evicted = if lib.settings.auto_delete {
            lib.enforce_storage(&item.id)
        } else {
            Vec::new()
        };
        if !evicted.is_empty() { /* older captures cleared to stay under the limit */ }
        Ok(item)
    }

    pub fn active_settings(&self) -> Settings {
        crate::sync::lock(&self.lib).settings.clone()
    }

    pub fn save_settings(&self, s: Settings) -> Result<Snapshot> {
        let ordered = s.sanitized();
        let replay_pipeline_changed = {
            let mut lib = crate::sync::lock(&self.lib);
            let changed = lib.settings.replay_pipeline_changed(&ordered);
            if let Err(e) = lib.save_settings(ordered.clone()) {
                crate::log::error(format!("Settings could not be saved: {e:#}"));
                return Err(e);
            }
            changed
        };
        if replay_pipeline_changed {
            self.replay_settings_generation
                .fetch_add(1, Ordering::AcqRel);
            self.stop_replay_buffer();
            crate::log::info("F8 replay settings changed; old buffer stopped and will be rebuilt with the saved settings");
        }
        if let Err(e) = crate::startup::apply(ordered.start_with_windows) {
            crate::log::error(format!(
                "Could not update Windows startup registration: {e:#}"
            ));
            return Err(e);
        }
        self.set_status("Settings saved");
        Ok(self.snapshot())
    }

    /// Move the library to another folder and switch the running session to it.
    pub fn switch_root(&self, new_root: &std::path::Path) -> Result<()> {
        std::fs::create_dir_all(new_root)?;
        let probe = new_root.join(".clipvault-write-test");
        std::fs::write(&probe, b"ok")?;
        let _ = std::fs::remove_file(&probe);
        if crate::sync::lock(&self.recording).is_some() {
            return Err(anyhow!("Stop recording before changing the library folder"));
        }
        let (mut lib, old) = {
            let g = crate::sync::lock(&self.lib);
            (Library::open(new_root.to_path_buf())?, g.root.clone())
        };
        if old != new_root {
            let _ = lib.import_legacy(&old);
        }
        *crate::sync::lock(&self.lib) = lib;
        crate::library::save_root_pointer(new_root)?;
        *crate::sync::lock(&self.root) = new_root.to_path_buf();
        self.set_status(format!("Library moved to {}", new_root.display()));
        Ok(())
    }

    pub fn tick(self: &Arc<Self>) {
        if crate::sync::lock(&self.recording).is_some() {
            let start = self.recording_started_ms.load(Ordering::Relaxed);
            let now = now_millis().max(0) as u64;
            let elapsed = now.saturating_sub(start);
            self.recording_elapsed_ms.store(elapsed, Ordering::Relaxed);
            // F9 has no application duration limit; the worker ends on manual stop or a
            // terminal capture/encoder/storage condition.
            let worker_done = {
                crate::sync::lock(&self.recording)
                    .as_ref()
                    .map(|c| !c.is_running())
                    .unwrap_or(false)
            };
            if worker_done {
                let mut control = match crate::sync::lock(&self.recording).take() {
                    Some(c) => c,
                    None => return,
                };
                control.request_stop();
                self.set_status("Finishing clip…");
                let tmp = crate::sync::lock(&self.recording_file)
                    .take()
                    .map(PathBuf::from);
                let target = crate::sync::lock(&self.recording_target)
                    .take()
                    .unwrap_or_default();
                let stop_note = crate::sync::lock(&self.recording_stop_note).take();
                let elapsed_ms = self.recording_elapsed_ms.load(Ordering::Relaxed) as f64 / 1000.0;
                // Dispatch the join/finalize on a helper with a large stack; see stop_recording.
                let engine = Arc::clone(self);
                let spawned = std::thread::Builder::new()
                    .name("clipvault-finalize".into())
                    .stack_size(48 * 1024 * 1024)
                    .spawn(move || {
                        let result = control.join();
                        engine.finish_recording(result, tmp, target, elapsed_ms, stop_note);
                    });
                if let Err(e) = spawned {
                    crate::log::error(format!("Could not start recorder finalizer: {e}"));
                    self.set_status(format!("Could not start recorder finalizer: {e}"));
                }
            }
            self.post_refresh();
        }
    }

    pub fn set_target_now(&self) {
        let t = game::current_target();
        *crate::sync::lock(&self.target) = t;
    }

    pub fn remove_item(&self, id: &str) -> bool {
        crate::sync::lock(&self.lib).delete_item(id).is_some()
    }

    pub fn set_favorite(&self, id: &str, fav: bool) -> bool {
        crate::sync::lock(&self.lib).set_favorite(id, fav).is_some()
    }

    /// Add the currently focused executable to the user's game catalog.
    pub fn mark_target_as_game(&self) -> Result<String> {
        let target = crate::sync::lock(&self.target).clone();
        let exe = target.process.trim().to_ascii_lowercase();
        if exe.is_empty() || exe == "clipvault.exe" {
            return Err(anyhow!(
                "There is no application executable to add as a game"
            ));
        }
        if target.is_game {
            return Ok(target.title);
        }
        let name = target
            .title
            .split(" - ")
            .next()
            .unwrap_or(&target.title)
            .trim();
        let name = if name.is_empty() {
            exe.trim_end_matches(".exe").replace(['_', '-'], " ")
        } else {
            name.to_string()
        };
        let mut lib = crate::sync::lock(&self.lib);
        if !lib
            .games
            .iter()
            .any(|rule| rule.exe.eq_ignore_ascii_case(&exe))
        {
            lib.games.push(GameRule {
                name: name.clone(),
                exe: exe.clone(),
                genre: "Custom".into(),
                slug: slugify(&name),
                accent: "#f7a43a".into(),
            });
            lib.save_rules()?;
        }
        drop(lib);
        let mut active = crate::sync::lock(&self.target);
        if active.process.eq_ignore_ascii_case(&exe) {
            active.is_game = true;
            active.category = "Games".into();
            active.icon = "Gamepad".into();
            active.color = "#f7a43a".into();
        }
        self.post_refresh();
        Ok(name)
    }

    pub fn reset_catalog(&self) -> Result<()> {
        let mut lib = crate::sync::lock(&self.lib);
        lib.games = default_rules();
        lib.save_rules()?;
        Ok(())
    }
}

fn browser_fallback(title: &str) -> String {
    let first = title.split(" - ").next().unwrap_or(title).trim();
    if first.is_empty() || first.eq_ignore_ascii_case("new tab") {
        "Browser".into()
    } else {
        first.chars().take(60).collect()
    }
}

/// MP4 visual track width/height, parsed from the `moov` box only (no full-file read).
pub fn probe_mp4_size(path: &Path) -> Option<(u32, u32)> {
    crate::library::parse_mp4_metadata(path).and_then(|m| m.size)
}

// Recording timer is polled by the UI message loop via Engine::tick().

/// Single-permit, non-blocking gate used to reject a second F8 save while one is encoding.
pub struct SaveGate(AtomicBool);

impl SaveGate {
    pub fn new() -> Self {
        Self(AtomicBool::new(false))
    }
    /// Returns true if this caller acquired the gate; false if a save is already running.
    pub fn try_acquire(&self) -> bool {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
    pub fn release(&self) {
        self.0.store(false, Ordering::Release);
    }
    pub fn is_held(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Explain why a foreground window cannot own a rolling replay buffer. Keep this
/// separate from the boolean gate so F8 can report the actual reason instead of telling
/// users to enable Clip on any target when the focused window is a Windows shell surface.
fn replay_target_rejection_reason(
    target: &CaptureTarget,
    clip_any_target: bool,
) -> Option<&'static str> {
    let title = target.title.trim();
    let process_l = target.process.trim().to_ascii_lowercase();
    let title_l = title.to_ascii_lowercase();
    let system_surface = title_l == "program manager"
        || target.category.eq_ignore_ascii_case("desktop")
        || process_l.is_empty()
        || matches!(
            process_l.as_str(),
            "clipvault.exe"
                | "applicationframehost.exe"
                | "shellexperiencehost.exe"
                | "startmenuexperiencehost.exe"
                | "searchhost.exe"
                | "lockapp.exe"
                | "textinputhost.exe"
                | "dwm.exe"
        );

    if title.is_empty() || target.hwnd == 0 {
        Some("No capturable foreground window was found - focus an app window and try again")
    } else if system_surface {
        Some("Windows system surfaces (such as Search or the Desktop) cannot be clipped - focus an app window")
    } else if !target.is_game && !clip_any_target {
        Some("This window is not identified as a game - enable 'Clip on any target' in Settings")
    } else {
        None
    }
}

/// Whether a foreground window is a valid rolling-replay target.
fn replay_target_allowed(target: &CaptureTarget, clip_any_target: bool) -> bool {
    replay_target_rejection_reason(target, clip_any_target).is_none()
}

/// Temporary MP4 name for an F8 save. Each save gets a fresh sequence number so concurrent or
/// back-to-back saves never share a file while an encoder is still writing to it.
pub fn replay_temp_name(pid: u32, seq: u64) -> String {
    format!("replay_{pid}_{seq}.mp4")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_gate_rejects_a_second_concurrent_save() {
        let gate = SaveGate::new();
        assert!(gate.try_acquire());
        assert!(gate.is_held());
        assert!(
            !gate.try_acquire(),
            "a second save must be rejected while one is running"
        );
        gate.release();
        assert!(!gate.is_held());
        assert!(
            gate.try_acquire(),
            "gate must be reusable after the first save finishes"
        );
    }

    #[test]
    fn replay_target_gate_excludes_windows_shell_and_system_hosted_surfaces() {
        let game = CaptureTarget {
            title: "Example Game".into(),
            process: "game.exe".into(),
            hwnd: 123,
            is_game: true,
            category: "Games".into(),
            ..CaptureTarget::default()
        };
        assert!(replay_target_allowed(&game, false));

        let app = CaptureTarget {
            title: "Notepad".into(),
            process: "notepad.exe".into(),
            hwnd: 456,
            ..CaptureTarget::default()
        };
        assert!(!replay_target_allowed(&app, false));
        assert!(replay_target_allowed(&app, true));

        let settings = CaptureTarget {
            title: "Settings".into(),
            process: "ApplicationFrameHost.exe".into(),
            hwnd: 789,
            ..CaptureTarget::default()
        };
        assert!(!replay_target_allowed(&settings, true));
        assert_eq!(
            replay_target_rejection_reason(&settings, true),
            Some("Windows system surfaces (such as Search or the Desktop) cannot be clipped - focus an app window")
        );

        let shell = CaptureTarget {
            title: "Program Manager".into(),
            process: "explorer.exe".into(),
            hwnd: 101,
            ..CaptureTarget::default()
        };
        assert!(!replay_target_allowed(&shell, true));

        let desktop = CaptureTarget {
            title: "Desktop".into(),
            category: "Desktop".into(),
            ..CaptureTarget::default()
        };
        assert!(!replay_target_allowed(&desktop, true));
    }

    #[test]
    fn replay_temp_names_never_collide() {
        let a = replay_temp_name(1234, 0);
        let b = replay_temp_name(1234, 1);
        let c = replay_temp_name(5678, 0);
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_eq!(replay_temp_name(1234, 0), a);
        assert!(a.starts_with("replay_") && a.ends_with(".mp4"));
    }
}
