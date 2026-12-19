//! Disk-space guard for recordings.
//!
//! A recording writes straight into the library volume; when the volume fills up the encoder
//! fails mid-write and the clip is lost. The guard refuses to start a recording when the
//! volume is nearly full and stops an in-progress recording cleanly (finalizing what was
//! recorded) when the free space drops below [`MIN_FREE_BYTES_WHILE_RECORDING`].
use std::path::Path;

/// Free space required before a recording may start.
pub const MIN_FREE_BYTES_TO_START: u64 = 250 * 1024 * 1024;
/// Free space below which an in-progress recording is stopped cleanly.
pub const MIN_FREE_BYTES_WHILE_RECORDING: u64 = 64 * 1024 * 1024;

/// Free bytes available to the current user on the volume containing `path` (or the nearest
/// existing parent). Returns `None` when the volume cannot be queried (the guard then does not
/// block recording, because "unknown" must not disable capture on unusual file systems).
pub fn free_bytes(path: &Path) -> Option<u64> {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        if !probe.pop() {
            break;
        }
    }
    let wide: Vec<u16> = probe
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut free: u64 = 0;
        windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            windows::core::PCWSTR(wide.as_ptr()),
            Some(&mut free),
            None,
            None,
        )
        .ok()?;
        Some(free)
    }
}

fn mb(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / 1073741824.0)
    } else {
        format!("{} MB", bytes / (1024 * 1024))
    }
}

/// Whether a recording may start when `free` bytes are available. `Ok(())` allows it; `Err` is
/// the user-facing reason it was refused.
pub fn can_start(free: Option<u64>) -> Result<(), String> {
    match free {
        Some(f) if f < MIN_FREE_BYTES_TO_START => Err(format!(
            "Not enough disk space to record ({} free, {} needed) - free up space or change the library folder",
            mb(f), mb(MIN_FREE_BYTES_TO_START)
        )),
        _ => Ok(()),
    }
}

/// Whether an in-progress recording should stop because disk space is running low. Returns the
/// user-facing reason when it should.
pub fn should_stop(free: Option<u64>) -> Option<String> {
    match free {
        Some(f) if f < MIN_FREE_BYTES_WHILE_RECORDING => Some(format!(
            "disk space is almost full ({} free) - recording stopped and the clip was saved",
            mb(f)
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_guard_thresholds() {
        assert!(
            can_start(None).is_ok(),
            "unknown free space must not block recording"
        );
        assert!(can_start(Some(MIN_FREE_BYTES_TO_START)).is_ok());
        let err = can_start(Some(10 * 1024 * 1024)).unwrap_err();
        assert!(
            err.contains("Not enough disk space"),
            "unexpected message: {err}"
        );
        assert!(err.contains("10 MB"), "unexpected message: {err}");
        assert!(can_start(Some(MIN_FREE_BYTES_TO_START - 1)).is_err());

        assert_eq!(should_stop(None), None);
        assert_eq!(should_stop(Some(MIN_FREE_BYTES_WHILE_RECORDING)), None);
        let stop = should_stop(Some(0)).expect("zero free space must stop the recording");
        assert!(
            stop.contains("disk space is almost full"),
            "unexpected message: {stop}"
        );
        assert!(should_stop(Some(MIN_FREE_BYTES_WHILE_RECORDING - 1)).is_some());
    }

    #[test]
    fn free_bytes_reports_a_number_for_existing_temp_dir() {
        // The temp dir exists on this machine; GetDiskFreeSpaceExW should return a value.
        let free = free_bytes(&std::env::temp_dir());
        assert!(free.is_some(), "free_bytes returned None for the temp dir");
        assert!(free.unwrap() > 0, "free bytes should be positive");
    }
}
