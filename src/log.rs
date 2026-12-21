//! Rolling diagnostic log in the library folder (`<library>/logs/clipvault.log`).
//!
//! The release build is a `windows_subsystem = "windows"` binary with no console, so capture,
//! encoder, audio and settings errors had nowhere to go. This module appends short timestamped
//! lines to a size-limited log file and rotates it to `clipvault.log.1` when it grows past
//! [`MAX_LOG_BYTES`]. Nothing sensitive is written: only messages produced by ClipVault code
//! (no audio data, no file contents, no settings secrets - there are none).
//!
//! The log is best effort: if the file cannot be opened, logging is silently skipped (a log
//! failure must never break capture or UI code). `init` is safe to call more than once.
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Mutex, OnceLock};

/// Rotate the log once it reaches this size (~1 MiB, about 10k lines).
pub const MAX_LOG_BYTES: u64 = 1_000_000;
/// Longest single message stored (long error chains are truncated).
pub const MAX_MESSAGE_CHARS: usize = 2_000;

static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static LOG_SENDER: OnceLock<Mutex<Option<SyncSender<String>>>> = OnceLock::new();
/// Address of the last mutex reported as poisoned; avoids logging the same poison on every
/// lock call (the replay loop and encoder lock the audio state many times per second).
static LAST_POISON_REPORTED: AtomicU64 = AtomicU64::new(0);

/// Enable logging into `<dir>/logs/clipvault.log`. Creates the directory if needed.
pub fn init(dir: &Path) -> Option<PathBuf> {
    let log_dir = dir.join("logs");
    let _ = fs::create_dir_all(&log_dir);
    let path = log_dir.join("clipvault.log");
    if let Ok(mut slot) = LOG_PATH.lock() {
        *slot = Some(path.clone());
    }
    // File I/O, rotation and metadata checks must never run on the UI/capture caller.
    // A bounded queue keeps logging from becoming an unbounded memory sink if the disk stalls.
    let (sender, receiver) = sync_channel(4096);
    let writer_path = path.clone();
    if std::thread::Builder::new()
        .name("clipvault-log-writer".into())
        .spawn(move || writer_loop(writer_path, receiver))
        .is_ok()
    {
        let slot = LOG_SENDER.get_or_init(|| Mutex::new(None));
        if let Ok(mut current) = slot.lock() {
            *current = Some(sender);
        }
    }
    Some(path)
}

/// Make a message safe for one log line: collapse newlines to a space and truncate.
pub fn sanitize_message(message: &str) -> String {
    let cleaned: String = message
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.chars().count() > MAX_MESSAGE_CHARS {
        let mut s: String = trimmed.chars().take(MAX_MESSAGE_CHARS).collect();
        s.push_str("...");
        s
    } else {
        trimmed.to_string()
    }
}

fn now_stamp() -> String {
    let ms = crate::library::now_millis().max(0);
    let date = crate::library::format_date(ms);
    let tod = ms % 86_400_000;
    format!(
        "{date} {:02}:{:02}:{:02}.{:03}",
        tod / 3_600_000,
        (tod / 60_000) % 60,
        (tod / 1000) % 60,
        tod % 1000
    )
}

/// Rotate `path` to `path.1` when it is at least `max_bytes` long. Returns true if rotated.
pub fn rotate_if_needed(path: &Path, max_bytes: u64) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() < max_bytes {
        return false;
    }
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".1");
    let backup = PathBuf::from(backup);
    let _ = fs::remove_file(&backup);
    fs::rename(path, &backup).is_ok()
}

fn writer_loop(path: PathBuf, receiver: Receiver<String>) {
    let mut file: Option<File> = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok();
    let mut bytes = fs::metadata(&path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    while let Ok(line) = receiver.recv() {
        if bytes.saturating_add(line.len() as u64) >= MAX_LOG_BYTES {
            if let Some(mut current) = file.take() {
                let _ = current.flush();
            }
            let _ = rotate_if_needed(&path, MAX_LOG_BYTES);
            file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .ok();
            bytes = fs::metadata(&path)
                .map(|metadata| metadata.len())
                .unwrap_or(0);
        }
        if file.is_none() {
            file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .ok();
        }
        let wrote = file
            .as_mut()
            .map(|current| current.write_all(line.as_bytes()).is_ok())
            .unwrap_or(false);
        if wrote {
            bytes = bytes.saturating_add(line.len() as u64);
        } else {
            file = None;
        }
    }
    if let Some(mut current) = file {
        let _ = current.flush();
    }
}

fn write(level: &str, message: &str) {
    let line = format!(
        "[{}] [{}] {}\r\n",
        now_stamp(),
        level,
        sanitize_message(message)
    );
    let Some(slot) = LOG_SENDER.get() else {
        return;
    };
    let sender = match slot.lock() {
        Ok(guard) => guard.clone(),
        Err(error) => error.into_inner().clone(),
    };
    let Some(sender) = sender else {
        return;
    };
    // Never wait for the disk or the writer queue on the calling thread.
    match sender.try_send(line) {
        Ok(()) | Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {}
    }
}

/// Append an informational line.
pub fn info(message: impl AsRef<str>) {
    write("INFO", message.as_ref());
}
/// Append a warning line.
pub fn warn(message: impl AsRef<str>) {
    write("WARN", message.as_ref());
}
/// Append an error line.
pub fn error(message: impl AsRef<str>) {
    write("ERROR", message.as_ref());
}

/// Report a poisoned mutex at `addr` once (subsequent reports for the same address are skipped
/// until a different mutex is reported). Used by the poison-safe lock helper.
pub fn report_poison(addr: usize, what: &str) {
    let last = LAST_POISON_REPORTED.swap(addr as u64, Ordering::Relaxed);
    if last == addr as u64 {
        return;
    }
    error(format!(
        "Lock poisoned ({what}): a thread panicked while holding it; recovered with the last state"
    ));
}

/// Write a panic report from the panic hook (message + location + backtrace). Uses a raw file
/// open rather than the logging mutex so a panic while the mutex is held cannot deadlock the
/// hook before the process aborts.
pub fn panic_report(message: &str) {
    let path = match LOG_PATH.try_lock() {
        Ok(g) => g.clone(),
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner().clone(),
        Err(std::sync::TryLockError::WouldBlock) => return,
    };
    let Some(path) = path else {
        return;
    };
    let line = format!(
        "[{}] [PANIC] {}\r\n",
        now_stamp(),
        sanitize_message(message)
    );
    let _ = rotate_if_needed(&path, MAX_LOG_BYTES);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
        let _ = f.flush();
    }
    // Also write next to the default library root if a custom location is unlocked.
    if let Some(fallback) = default_fallback_dir() {
        let p = fallback.join("logs").join("clipvault-panic.log");
        let _ = fs::create_dir_all(p.parent().unwrap());
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&p) {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

fn default_fallback_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("ClipVault"))
}

/// Install the process panic hook: writes the panic message, source location and a backtrace to
/// the log before the `panic = "abort"` runtime terminates the process. Chaining the previous
/// hook keeps the usual stderr output in debug/test builds.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".into());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        panic_report(&format!("panic at {location}: {payload}\n{backtrace}"));
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    // The log path is process-global: tests that call init() take this lock so they do not
    // redirect each other's logs while running in parallel.
    static GLOBAL_LOG_GUARD: Mutex<()> = Mutex::new(());

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "clipvault-log-test-{}-{}-{}",
            tag,
            std::process::id(),
            crate::library::now_millis()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sanitize_message_collapses_newlines_and_truncates() {
        assert_eq!(sanitize_message("a\nb\r\nc"), "a b  c"); // each of \n, \r, \n becomes one space
        assert_eq!(sanitize_message("  trim me  "), "trim me");
        let long = "x".repeat(MAX_MESSAGE_CHARS + 50);
        let out = sanitize_message(&long);
        assert_eq!(out.chars().count(), MAX_MESSAGE_CHARS + 3);
        assert!(out.ends_with("..."));
    }

    #[test]
    fn rotate_if_needed_moves_old_log_to_backup() {
        let dir = temp_dir("rotate");
        let path = dir.join("clipvault.log");
        fs::write(&path, vec![b'a'; 50]).unwrap();
        assert!(!rotate_if_needed(&path, 100));
        assert!(path.exists() && !dir.join("clipvault.log.1").exists());
        fs::write(&path, vec![b'b'; 120]).unwrap();
        assert!(rotate_if_needed(&path, 100));
        assert!(!path.exists());
        let backup = dir.join("clipvault.log.1");
        assert_eq!(fs::metadata(&backup).unwrap().len(), 120);
        // A second rotation replaces the backup rather than failing.
        fs::write(&path, vec![b'c'; 130]).unwrap();
        assert!(rotate_if_needed(&path, 100));
        let content = fs::read(&backup).unwrap();
        assert_eq!(content.len(), 130);
        assert!(content.iter().all(|&b| b == b'c'));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_creates_log_dir_and_logging_appends() {
        let _guard = GLOBAL_LOG_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("append");
        let path = init(&dir).unwrap();
        assert_eq!(path, dir.join("logs").join("clipvault.log"));
        info("hello world");
        warn("careful\nnow");
        error("boom");
        // Logging is intentionally asynchronous so callers never wait for disk I/O.
        // Wait for the writer thread instead of racing it with the assertions.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let text = loop {
            let text = fs::read_to_string(&path).unwrap_or_default();
            if text.contains("[ERROR] boom") || std::time::Instant::now() >= deadline {
                break text;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(text.contains("[INFO] hello world"), "log: {text}");
        assert!(text.contains("[WARN] careful now"), "log: {text}"); // newline collapsed to a space
        assert!(text.contains("[ERROR] boom"), "log: {text}");
        assert!(text.lines().count() >= 3);
        // Lines start with the timestamp bracket and level bracket.
        assert!(
            text.lines()
                .all(|l| l.starts_with('[') && l.contains("] [")),
            "log lines: {text}"
        );
        *LOG_PATH.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn panic_report_writes_message_and_backtrace() {
        let _guard = GLOBAL_LOG_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("panic");
        let path = init(&dir).unwrap();
        let before = fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .count();
        panic_report("panic at src/x.rs:1:1: test panic message\nBacktrace:\n  frame 0");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[PANIC] panic at src/x.rs:1:1: test panic message Backtrace:"));
        assert!(text.lines().count() > before);
        *LOG_PATH.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let _ = fs::remove_dir_all(&dir);
    }
}
