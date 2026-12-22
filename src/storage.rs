//! Windows Known Folder helpers and the ClipVault media directory layout.
use std::path::PathBuf;

/// Resolve the user's Videos known folder. Windows resolves redirection (including OneDrive
/// Known Folder Move) here; no username or drive letter is hard-coded.
pub fn videos_root() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Videos, SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Videos, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let result = PathBuf::from(std::ffi::OsString::from_wide(PCWSTR(path.0).as_wide()));
        CoTaskMemFree(Some(path.0 as *const core::ffi::c_void));
        Some(result)
    }
}

/// Default ClipVault media root, beneath the user's resolved Videos known folder.
pub fn default_media_root() -> PathBuf {
    videos_root()
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .map(|p| p.join("Videos"))
        })
        .unwrap_or_else(|| std::env::temp_dir().join("Videos"))
        .join("ClipVault")
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_root_is_named_clipvault_and_has_a_parent() {
        let root = super::default_media_root();
        assert_eq!(root.file_name().and_then(|s| s.to_str()), Some("ClipVault"));
        assert!(root.parent().is_some());
    }
}
