#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod capture;
mod capture_mode;
mod catalog;
mod disk;
mod encoder;
mod engine;
mod game;
mod jpeg;
mod library;
mod live_encode;
mod log;
mod models;
mod player;
mod png;
mod replay;
mod replay_encoded;
mod replay_memory;
mod startup;
mod storage;
mod sync;
mod ui;
mod winrt;

use anyhow::Result;
use engine::Engine;
use library::{default_library_root, load_root_pointer, save_root_pointer};
use std::path::PathBuf;

fn resolve_root() -> PathBuf {
    if let Some(p) = load_root_pointer() {
        return p;
    }
    default_library_root()
}

fn main() {
    // The release build has no console (windows_subsystem = "windows"), so install the panic
    // hook and diagnostic log as early as possible to leave a trace before any abort.
    log::install_panic_hook();
    // Make the whole process per-monitor DPI aware before any window or capture call so window
    // rectangles, screen metrics and captured frame sizes are all in physical pixels (matching
    // WGC/DWM). Without this, GetWindowRect returns DPI-virtualized coordinates on scaled displays.
    unsafe {
        if windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
        .is_err()
        {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetProcessDPIAware();
        }
    }
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && matches!(args[1].as_str(), "--version" | "-V") {
        println!("ClipVault {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.len() > 1 && args[1] == "--help" {
        println!("ClipVault {}\n\nUsage: clipvault [--root <folder>] [--self-test] [--probe <clip.mp4>]\n\nClipVault lives in the system tray. Use the shortcuts in Settings to clip, record, screenshot, or open the library.", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.len() > 2 && args[1] == "--probe" {
        match player::ClipPlayer::open(std::path::Path::new(&args[2])) {
            Ok(p) => println!(
                "probe: duration={:.2}s {}x{} audio_track={} audio_error={}",
                p.duration,
                p.width,
                p.height,
                p.has_audio,
                p.audio_error.clone().unwrap_or_else(|| "none".into())
            ),
            Err(e) => {
                eprintln!("probe failed: {e:#}");
                std::process::exit(1);
            }
        }
        return;
    }
    let mut root_arg: Option<String> = None;
    let mut self_test = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--root" if i + 1 < args.len() => {
                root_arg = Some(args[i + 1].clone());
                i += 2;
            }
            "--self-test" => {
                self_test = true;
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    if self_test {
        match run_self_test(root_arg) {
            Ok(msg) => {
                println!("{msg}");
            }
            Err(e) => {
                eprintln!("Self-test failed: {e:#}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Err(e) = run(root_arg) {
        let text = format!("ClipVault could not start:\n\n{e:#}");
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
                None,
                &windows::core::HSTRING::from(text),
                &windows::core::HSTRING::from("ClipVault"),
                windows::Win32::UI::WindowsAndMessaging::MB_OK
                    | windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
            );
        }
    }
}

fn run(root_arg: Option<String>) -> Result<()> {
    // Window messages for the dashboard run on this worker with a generously sized stack: several
    // release-optimized UI and Media Foundation routines allocate large stack frames that would
    // otherwise overflow the 1 MB default Windows thread stack at clip finalization.
    let handle = std::thread::Builder::new()
        .name("clipvault-ui".into())
        .stack_size(48 * 1024 * 1024)
        .spawn(move || -> Result<()> {
            let root = root_arg.map(PathBuf::from).unwrap_or_else(resolve_root);
            std::fs::create_dir_all(&root)?;
            log::init(&root);
            let _ = save_root_pointer(&root);
            let engine = match Engine::new(root.clone()) {
                Ok(engine) => engine,
                Err(e) => {
                    log::error(format!("ClipVault could not start: {e:#}"));
                    return Err(e);
                }
            };
            // Explain the default F8 target policy once. This is deliberately a normal
            // Yes/No prompt: declining keeps the safer game-only default, while users can
            // enable the setting later or mark an uncatalogued game from the Home target card.
            let mut first_run_settings = engine.active_settings();
            if !first_run_settings.clip_any_target_prompted {
                let message = windows::core::HSTRING::from(
                    "Clip on any target lets F8 save replay clips while any foreground app is active.\n\nChoose Yes to enable it. Choose No to keep F8 limited to recognised games. You can change this later in Settings, or use Mark as game for an uncatalogued game.",
                );
                let title = windows::core::HSTRING::from("ClipVault - Clip on any target");
                let answer = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
                        None,
                        &message,
                        &title,
                        windows::Win32::UI::WindowsAndMessaging::MB_YESNO
                            | windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
                    )
                };
                if answer == windows::Win32::UI::WindowsAndMessaging::IDYES {
                    first_run_settings.clip_any_target = true;
                }
                first_run_settings.clip_any_target_prompted = true;
                if let Err(e) = engine.save_settings(first_run_settings) {
                    log::warn(format!("Could not save first-run target preference: {e:#}"));
                }
            }
            log::info(format!(
                "ClipVault {} started (library {})",
                env!("CARGO_PKG_VERSION"),
                root.display()
            ));
            ui::run(engine, root)
        })
        .map_err(|e| anyhow::anyhow!("could not start UI thread: {e}"))?;
    handle
        .join()
        .map_err(|_| anyhow::anyhow!("UI thread exited unexpectedly"))?
}

fn run_self_test_inner(root_arg: Option<String>) -> Result<String> {
    let root = root_arg
        .map(PathBuf::from)
        .unwrap_or_else(default_library_root);
    std::fs::create_dir_all(&root)?;
    log::init(&root);
    let engine = Engine::new(root.clone())?;
    let adapters = game::adapter_choices();
    let audio = audio::list_microphones();
    engine.refresh_target();
    let snap = engine.snapshot();
    let mut lines = vec![
        format!("ClipVault {} self-test", env!("CARGO_PKG_VERSION")),
        format!("library_root={}", root.display()),
        format!("adapters={}", adapters.len()),
        format!("audio_devices={}", audio.len()),
        format!(
            "target={} [{}] {}x{}",
            snap.target.title, snap.target.category, snap.target.width, snap.target.height
        ),
        format!("items={}", snap.library.items.len()),
    ];
    let mut failures: Vec<String> = Vec::new();
    // Verify real screenshot capture (used on the first Ctrl+F10 press).
    if let Ok(item) = engine.take_screenshot(None) {
        lines.push(format!(
            "screenshot={} {}x{} {} bytes",
            item.file, item.width, item.height, item.size_bytes
        ));
    } else {
        lines.push("screenshot=FAILED".into());
        failures.push("screenshot capture failed".into());
    }
    // Verify short MP4 recording (saves a real H.264 clip).
    let mut settings = engine.active_settings();
    settings.max_clip_seconds = 2;
    settings.bitrate_mbps = 4;
    settings.record_fps = "30".into();
    settings.replay_fps = "15".into();
    settings.record_resolution = "native".into();
    settings.replay_resolution = "native".into();
    settings.resolution_scaling = "native".into();
    engine.save_settings(settings)?;
    // Report the actual Media Foundation H.264 transform selected on this machine. The
    // encoder constructor probes hardware first and may fall back to software.
    let target = engine.snapshot().target;
    let (probe_w, probe_h) = encoder::enc_size(
        target.width.max(2) as u32,
        target.height.max(2) as u32,
        0,
        0,
    );
    match live_encode::VideoEncoder::new(probe_w, probe_h, 30, 4_000_000, true) {
        Ok(probe) => lines.push(format!(
            "video_encoder={} acceleration={}",
            probe.name(),
            if probe.is_hardware() {
                "hardware"
            } else {
                "software"
            }
        )),
        Err(e) => {
            lines.push(format!("video_encoder=FAILED {e:#}"));
            failures.push(format!("video encoder probe failed: {e:#}"));
        }
    }
    let before_live_count = engine
        .snapshot()
        .library
        .items
        .iter()
        .filter(|i| i.kind == "clip")
        .count();
    // F9 is a toggle: explicitly wait for startup, record for two seconds, then
    // send the second F9 press to stop and finalize the test recording.
    engine.start_or_stop_recording(None);
    let start_deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut live_started = false;
    while std::time::Instant::now() < start_deadline {
        engine.tick();
        if engine.snapshot().recording {
            live_started = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if live_started {
        std::thread::sleep(std::time::Duration::from_secs(2));
        engine.start_or_stop_recording(None);
    } else {
        lines.push("live_recording_start=FAILED timeout".into());
        failures.push("live recording did not start within 10 seconds".into());
    }
    // Wait for the stop/finalizer to persist a new clip, not merely any older clip.
    let save_deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
    let mut live_saved = false;
    while live_started && std::time::Instant::now() < save_deadline {
        engine.tick();
        let snap = engine.snapshot();
        // Count only clips created after this self-test started its F9 recording.
        let clip_count = snap
            .library
            .items
            .iter()
            .filter(|i| i.kind == "clip")
            .count();
        if !snap.recording && clip_count > before_live_count {
            live_saved = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if live_started && !live_saved {
        lines.push("live_recording_stop_save=FAILED timeout".into());
        failures.push("live recording did not stop and save within 25 seconds".into());
    }
    // Allow the finalizer a moment to update the status message and index.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let after = engine.snapshot();
    lines.push(format!("status={}", after.status));
    lines.push(format!("items_after={}", after.library.items.len()));
    if let Some(item) = after
        .library
        .items
        .iter()
        .filter(|i| i.kind == "clip")
        .max_by_key(|i| i.created_at)
    {
        let path = {
            let lib = engine.lib.lock().unwrap();
            let mut found = lib.working_dir.join(&item.file);
            for base in [&lib.working_dir, &lib.root] {
                let candidate = base.join(&item.file);
                if candidate.exists() {
                    found = candidate;
                    break;
                }
            }
            found
        };
        match player::ClipPlayer::open(&path) {
            Ok(p) => lines.push(format!(
                "live_clip_player=duration={:.2}s {}x{} audio_track={} audio_error={}",
                p.duration,
                p.width,
                p.height,
                p.has_audio,
                p.audio_error.clone().unwrap_or_else(|| "none".into())
            )),
            Err(e) => {
                lines.push(format!("live_clip_player=FAILED {e:#}"));
                failures.push(format!("live clip could not be opened: {e:#}"));
            }
        }
    } else {
        lines.push("live_clip=FAILED no clip was saved within 25 seconds".into());
        failures.push("live recording did not produce a clip within 25 seconds".into());
    }
    // Probe real audio endpoints (microphone + system loopback) without requiring both to exist.
    {
        let probe_settings = engine.active_settings();
        let (mic_ok, sys_ok) = audio::probe_capture(&probe_settings.microphone_device);
        lines.push(format!(
            "audio_capture=mic:{mic_ok} system_loopback:{sys_ok}"
        ));
        // Also exercise the mixed audio pipe used by clips/replay.
        let mut pipe = audio::AudioPipe::new(true, &probe_settings.microphone_device, true);
        let started = pipe.start();
        let chunk = pipe.next_chunk(1000);
        lines.push(format!(
            "audio_pipe=started:{started} mixer:{} frames_returned:{} err:{}",
            pipe.available(),
            chunk.len() / audio::CHANNELS,
            pipe.error_text().unwrap_or_else(|| "none".into())
        ));
    }
    // Verify the rolling replay buffer saves the PREVIOUS seconds (not the next).
    // Use the library's default settings for clip length (>=5s) then let the buffer fill a little.
    {
        let mut settings = engine.active_settings();
        settings.max_clip_seconds = 5;
        settings.record_fps = "30".into();
        settings.replay_fps = "15".into();
        settings.clip_any_target = true;
        settings.bitrate_mbps = 4;
        settings.microphone = false;
        settings.system_audio = true;
        engine.set_target_now();
        engine.refresh_target();
        engine.save_settings(settings)?;
        engine.start_replay_buffer();
        let fill_start = std::time::Instant::now();
        // Wait until the buffer has held at least 2s of footage (replay buffer starts immediately).
        while fill_start.elapsed() < std::time::Duration::from_secs(12) {
            engine.tick();
            let snap = engine.snapshot();
            if snap.replay_elapsed >= 4.5 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let before_count = engine
            .snapshot()
            .library
            .items
            .iter()
            .filter(|i| i.kind == "clip")
            .count();
        let buf_info = engine.replay_buffer.lock().ok().and_then(|b| {
            b.as_ref().map(|b| {
                let g = b.lock().unwrap();
                (
                    g.frame_count(),
                    g.current_seconds(),
                    g.fps(),
                    g.buffered_bytes(),
                )
            })
        });
        let enc_info = engine.replay_encoded_buffer.lock().ok().and_then(|b| {
            b.as_ref().map(|b| {
                let g = b.lock().unwrap();
                (
                    g.video_count(),
                    g.audio_count(),
                    g.current_seconds(),
                    g.buffered_bytes(),
                    g.has_keyframe(),
                )
            })
        });
        lines.push(format!(
            "replay_encoded_buffer(frames,audio,seconds,bytes,key)={enc_info:?}"
        ));
        // Compare the saved F8 duration with the real wall-clock fill interval (capped
        // at the configured 5-second replay window) to catch accelerated replay timelines.
        let expected_replay_duration = fill_start.elapsed().as_secs_f64().min(5.0);
        let started = engine.capture_replay_clip();
        lines.push(format!("replay_buffer_started={started} replay_elapsed={:.1} buffer(frames,seconds,fps,bytes)={:?} shared_accounted={} budget={}", engine.snapshot().replay_elapsed, buf_info, engine.replay_memory.accounted(), engine.replay_memory.budget()));
        if !started {
            failures.push("replay buffer did not contain enough frames to start saving".into());
        }
        if engine.replay_memory.accounted() > engine.replay_memory.budget() {
            failures.push(format!(
                "shared replay budget exceeded: {} > {}",
                engine.replay_memory.accounted(),
                engine.replay_memory.budget()
            ));
        }
        let save_start = std::time::Instant::now();
        let mut replay_saved = false;
        while save_start.elapsed() < std::time::Duration::from_secs(25) {
            engine.tick();
            let snap = engine.snapshot();
            if snap
                .library
                .items
                .iter()
                .filter(|i| i.kind == "clip")
                .count()
                > before_count
            {
                replay_saved = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let snap = engine.snapshot();
        lines.push(format!(
            "replay_memory_after_save(accounted,peak,budget,evicted)={:?}",
            (
                engine.replay_memory.accounted(),
                engine.replay_memory.peak(),
                engine.replay_memory.budget(),
                engine.replay_memory.evicted()
            )
        ));
        if replay_saved {
            if let Some(item) = snap
                .library
                .items
                .iter()
                .filter(|i| i.kind == "clip")
                .max_by_key(|i| i.created_at)
            {
                lines.push(format!(
                    "replay_clip={} duration={:.1}s expected_wall_clock={:.1}s {}x{} {} bytes",
                    item.file,
                    item.duration_seconds,
                    expected_replay_duration,
                    item.width,
                    item.height,
                    item.size_bytes
                ));
                if (item.duration_seconds - expected_replay_duration).abs() > 1.0 {
                    failures.push(format!(
                        "F8 replay duration {:.2}s differs from wall-clock fill {:.2}s by more than 1s",
                        item.duration_seconds, expected_replay_duration
                    ));
                }
                // Verify the clip is playable through the in-app player's decoder (first frame).
                let path = {
                    let lib = engine.lib.lock().unwrap();
                    let mut found = lib.working_dir.join(&item.file);
                    for base in [&lib.working_dir, &lib.root] {
                        let candidate = base.join(&item.file);
                        if candidate.exists() {
                            found = candidate;
                            break;
                        }
                    }
                    found
                };
                match player::ClipPlayer::open(&path) {
                    Ok(mut p) => {
                        let open_info = format!(
                            "duration={:.1}s {}x{} audio_track={} audio_error={}",
                            p.duration,
                            p.width,
                            p.height,
                            p.has_audio,
                            p.audio_error.clone().unwrap_or_else(|| "none".into())
                        );
                        // Exercise playback: play for up to ~1.2s of wall time with the same tick cadence as the UI.
                        p.set_playing(true);
                        let play_start = std::time::Instant::now();
                        let mut ticks = 0;
                        while play_start.elapsed() < std::time::Duration::from_millis(1200) {
                            p.tick();
                            ticks += 1;
                            std::thread::sleep(std::time::Duration::from_millis(16));
                        }
                        let adv = p.current_time;
                        p.set_playing(false);
                        // Seek to the middle then back to the start.
                        let dur = p.duration.max(0.5);
                        p.seek_to((dur * 0.5).min(dur));
                        let mid = p.current_time;
                        p.seek_to(0.0);
                        lines.push(format!("in_app_player=opened {open_info} played_to={adv:.2}s ticks={ticks} seek_mid={mid:.2}s seek_back={:.2}s", p.current_time));
                    }
                    Err(e) => {
                        lines.push(format!("in_app_player=FAILED {e:#}"));
                        failures.push(format!("replay clip could not be opened: {e:#}"));
                    }
                }
            } else {
                failures.push("replay clip was indexed but could not be located".into());
            }
        } else {
            lines.push(format!("replay_clip=FAILED status={}", snap.status));
            failures.push(format!(
                "replay clip was not saved within 25 seconds: {}",
                snap.status
            ));
        }
    }
    if failures.is_empty() {
        lines[0] = format!("ClipVault {} self-test OK", env!("CARGO_PKG_VERSION"));
        Ok(lines.join("\n"))
    } else {
        lines.push(format!("self_test=FAILED checks={}", failures.len()));
        for failure in &failures {
            lines.push(format!("failure={failure}"));
        }
        // Preserve the detailed diagnostics even though main converts this error into exit code 1.
        eprintln!("{}", lines.join("\n"));
        Err(anyhow::anyhow!(failures.join("; ")))
    }
}

fn run_self_test(root_arg: Option<String>) -> Result<String> {
    run_self_test_inner(root_arg)
}
