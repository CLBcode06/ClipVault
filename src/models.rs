use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Settings schema version. Version 7 disables non-game F8 clipping on upgrade.
    /// Older settings files are migrated by `sanitized()`.
    #[serde(default)]
    pub schema_version: u32,
    pub storage_limit_gb: u64,
    /// Maximum duration of the F8 rolling replay window (seconds). F9 recording is unlimited.
    pub max_clip_seconds: u32,
    /// Hover-preview playback cadence; restricted to lightweight 10/15/30 FPS.
    pub preview_fps: u32,
    /// Legacy single frame rate (v0.1.x). Kept so an old settings.json migrates: it becomes
    /// the F9 live-recording frame rate when `record_fps` is absent. New files mirror the F9
    /// value here for older viewers.
    pub fps: u32,
    /// F9 live-recording frame rate: "24"/"30"/"60"/"120"/"144" or "custom:<1-512>".
    /// Empty means "use `fps`" (migrated v0.1.x file).
    pub record_fps: String,
    /// F8 replay-clip frame rate, same format as `record_fps`.
    pub replay_fps: String,
    /// F9 live-recording output resolution: "native" (default), "720p", "1080p", "1440p", "4K".
    pub record_resolution: String,
    /// F8 replay-clip output resolution, same format as `record_resolution`.
    pub replay_resolution: String,
    /// Legacy v0.2-v0.5 scaling preference retained for settings-file compatibility.
    /// Resolution presets now always fit/letterbox; Native preserves the source dimensions.
    pub resolution_scaling: String,
    /// "recommended" (default) or "custom" (use `bitrate_mbps` for both modes).
    pub bitrate_mode: String,
    /// User bitrate in Mbps when `bitrate_mode` is "custom".
    pub bitrate_mbps: u32,
    pub quality: String,
    pub encoder: String,
    pub gpu: String,
    pub direct_capture: bool,
    pub capture_cursor: bool,
    pub microphone: bool,
    pub microphone_device: String,
    pub system_audio: bool,
    pub auto_delete: bool,
    /// Allow the replay buffer / F8 clipping on any foreground target (desktop, apps, ...).
    /// Off by default: clips are only captured while a game is the target. Live recording (F9)
    /// is unaffected.
    pub clip_any_target: bool,
    pub start_with_windows: bool,
    /// Hide the dashboard in the tray when the window close button is pressed.
    pub close_to_tray: bool,
    /// Ask before stopping an active recording during application exit.
    pub confirm_exit_while_recording: bool,
    pub shortcut_clip: String,
    pub shortcut_record: String,
    pub shortcut_screenshot: String,
    pub shortcut_show: String,
    pub library_root: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: 7,
            storage_limit_gb: 40,
            max_clip_seconds: 30,
            preview_fps: 15,
            fps: 60,
            record_fps: String::new(),
            replay_fps: "15".into(),
            record_resolution: "native".into(),
            replay_resolution: "native".into(),
            resolution_scaling: "native".into(),
            bitrate_mode: "recommended".into(),
            bitrate_mbps: 12,
            quality: "High".into(),
            encoder: "Auto".into(),
            gpu: "Auto".into(),
            direct_capture: true,
            capture_cursor: true,
            microphone: false,
            microphone_device: "Default".into(),
            system_audio: true,
            auto_delete: true,
            clip_any_target: false,
            start_with_windows: false,
            close_to_tray: false,
            confirm_exit_while_recording: true,
            shortcut_clip: "F8".into(),
            shortcut_record: "F9".into(),
            shortcut_screenshot: "F10".into(),
            shortcut_show: "F7".into(),
            library_root: String::new(),
        }
    }
}

impl Settings {
    pub fn sanitized(mut self) -> Self {
        self.storage_limit_gb = self.storage_limit_gb.clamp(1, 2048);
        self.max_clip_seconds = self.max_clip_seconds.clamp(5, 300);
        if ![10, 15, 30].contains(&self.preview_fps) {
            self.preview_fps = 15;
        }
        self.bitrate_mbps = self.bitrate_mbps.clamp(2, 200);
        // --- schema v2: independent F8/F9 frame rate + resolution, bitrate mode, scaling ---
        // Migration from a v0.1.x file (no schema_version key => 0): F9 keeps the old `fps`
        // value, F8 keeps the legacy 15 fps replay rate, both at native resolution, and the
        // old single `bitrate_mbps` stays in effect (bitrate_mode = custom) so upgrading does
        // not change the bitrate the user already had. New installs default to "recommended".
        let legacy = self.schema_version < 2;
        if legacy {
            self.bitrate_mode = "custom".into();
        }
        if self.record_fps.trim().is_empty() {
            self.record_fps = match self.fps {
                30 | 60 | 120 => self.fps.to_string(),
                _ => "60".into(),
            };
        } else {
            let parsed = crate::capture_mode::parse_fps(&self.record_fps, 60);
            self.record_fps = crate::capture_mode::fps_to_string(parsed);
        }
        if self.replay_fps.trim().is_empty() {
            self.replay_fps = "15".into();
        } else {
            let parsed = crate::capture_mode::parse_fps(&self.replay_fps, 15);
            let n = parsed.nominal().unwrap_or(15).clamp(1, 512);
            self.replay_fps = if [10, 15, 30].contains(&n) {
                n.to_string()
            } else {
                format!("custom:{n}")
            };
        }
        // Legacy mirror of the F9 frame rate for older viewers of settings.json. Unlimited has no
        // fixed rate; keep the mirror at a sane value.
        self.fps = crate::capture_mode::parse_fps(&self.record_fps, 60)
            .nominal()
            .unwrap_or(60);
        self.record_resolution = crate::capture_mode::resolution_to_string(
            crate::capture_mode::parse_resolution(&self.record_resolution),
        );
        self.replay_resolution = crate::capture_mode::resolution_to_string(
            crate::capture_mode::parse_resolution(&self.replay_resolution),
        );
        self.resolution_scaling = crate::capture_mode::parse_scaling(&self.resolution_scaling)
            .key()
            .into();
        self.bitrate_mode = crate::capture_mode::parse_bitrate_mode(&self.bitrate_mode)
            .key()
            .into();
        // Schema v4 adds configurable close-to-tray and recording-exit confirmation.
        // Existing installations retain the former close-to-tray behaviour.
        if self.schema_version < 4 {
            self.close_to_tray = true;
            self.confirm_exit_while_recording = true;
        }
        // Schema v6 switches legacy installs to the recommended Windows Graphics Capture
        // path. DXGI Desktop Duplication has caused driver-level startup stalls on some
        // hybrid-GPU systems. Users can still explicitly turn this off in Settings.
        if self.schema_version < 6 {
            self.direct_capture = true;
        }
        // Schema v7 makes game-only F8 clipping the upgrade default. This deliberately
        // clears a previously enabled "Clip on any target" preference once; users can
        // opt back in explicitly from Settings after upgrading.
        if self.schema_version < 7 {
            self.clip_any_target = false;
        }
        self.schema_version = 7;
        if !matches!(self.quality.as_str(), "Low" | "Medium" | "High" | "Ultra") {
            self.quality = "High".into();
        }
        if !matches!(self.encoder.as_str(), "Auto" | "H.264" | "H.265") {
            self.encoder = "Auto".into();
        }
        let s = self.shortcut_clip.trim().to_ascii_uppercase();
        if s.is_empty() || s.len() > 32 {
            self.shortcut_clip = "F8".into();
        } else {
            self.shortcut_clip = s;
        }
        let s = self.shortcut_record.trim().to_ascii_uppercase();
        if s.is_empty() || s.len() > 32 {
            self.shortcut_record = "F9".into();
        } else {
            self.shortcut_record = s;
        }
        let s = self.shortcut_screenshot.trim().to_ascii_uppercase();
        if s.is_empty() || s.len() > 32 {
            self.shortcut_screenshot = "F10".into();
        } else {
            self.shortcut_screenshot = s;
        }
        let s = self.shortcut_show.trim().to_ascii_uppercase();
        if s.is_empty() || s.len() > 32 {
            self.shortcut_show = "F7".into();
        } else {
            self.shortcut_show = s;
        }
        self
    }

    /// Whether settings that configure the running F8 replay pipeline changed.
    /// These require the rolling buffer to be rebuilt; preview and F9 settings do not.
    pub fn replay_pipeline_changed(&self, other: &Self) -> bool {
        self.max_clip_seconds != other.max_clip_seconds
            || self.replay_fps != other.replay_fps
            || self.replay_resolution != other.replay_resolution
            || self.bitrate_mode != other.bitrate_mode
            || self.bitrate_mbps != other.bitrate_mbps
            || self.quality != other.quality
            || self.encoder != other.encoder
            || self.gpu != other.gpu
            || self.direct_capture != other.direct_capture
            || self.capture_cursor != other.capture_cursor
            || self.microphone != other.microphone
            || self.microphone_device != other.microphone_device
            || self.system_audio != other.system_audio
            || self.clip_any_target != other.clip_any_target
    }

    /// Quality-preset factor applied to a bitrate: Low 0.5x, Medium 0.75x, High 1x, Ultra 1.5x.
    pub fn quality_factor(&self) -> f64 {
        match self.quality.as_str() {
            "Low" => 0.5,
            "Medium" => 0.75,
            "Ultra" => 1.5,
            _ => 1.0,
        }
    }

    /// Encoder bitrate in bits per second for one mode. With `bitrate_mode == "recommended"`
    /// the recommended bitrate for the mode's resolution and frame rate (× quality factor) is
    /// used; with `"custom"` the user's own `bitrate_mbps` (× quality factor).
    pub fn mode_bitrate_bps(&self, mode: &crate::capture_mode::ModeConfig) -> u32 {
        let base_mbps = match mode.bitrate_mode {
            crate::capture_mode::BitrateMode::Recommended => {
                crate::capture_mode::recommended_bitrate_mbps(mode.resolution, mode.fps)
            }
            crate::capture_mode::BitrateMode::Custom => mode.custom_bitrate_mbps.max(1),
        };
        let bps = base_mbps as f64 * 1_000_000.0 * self.quality_factor();
        (bps.clamp(2_000_000.0, 150_000_000.0)) as u32
    }
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;
    use crate::capture_mode::ResolutionPreset;

    #[test]
    fn mode_bitrate_uses_recommended_or_custom_times_quality() {
        let mut s = Settings::default();
        // Default: Recommended, High quality. F9 default native 60 fps -> 12 Mbps.
        let m = s.record_mode();
        assert_eq!(
            m.bitrate_mode,
            crate::capture_mode::BitrateMode::Recommended
        );
        assert_eq!(s.mode_bitrate_bps(&m), 12_000_000);
        s.quality = "Ultra".into();
        assert_eq!(s.mode_bitrate_bps(&m), 18_000_000);
        s.quality = "Low".into();
        assert_eq!(s.mode_bitrate_bps(&m), 6_000_000);
        s.quality = "High".into();
        // Custom: the user's bitrate applies to both modes regardless of resolution/fps.
        s.bitrate_mode = "custom".into();
        s.bitrate_mbps = 7;
        s.replay_resolution = "4K".into();
        s.resolution_scaling = "fit".into();
        s.replay_fps = "144".into();
        let r = s.replay_mode();
        assert_eq!(
            r.resolution,
            crate::capture_mode::Resolution::Preset(ResolutionPreset::K4)
        );
        assert_eq!(s.mode_bitrate_bps(&r), 7_000_000);
        // Recommended at 4K 144 fps is far higher than at native 60 fps.
        s.bitrate_mode = "recommended".into();
        let r = s.replay_mode();
        assert!(s.mode_bitrate_bps(&r) > s.mode_bitrate_bps(&m));
        // The user's own bitrate is clamped to 2..200 Mbps by sanitized().
        s.bitrate_mode = "custom".into();
        s.bitrate_mbps = 1000;
        assert_eq!(s.sanitized().bitrate_mbps, 200);
    }

    #[test]
    fn clip_any_target_is_off_by_default_and_for_legacy_settings() {
        assert!(!Settings::default().clip_any_target);
        // An old settings.json without the key loads it as false (serde default).
        let old: Settings =
            serde_json::from_str(r#"{"storage_limit_gb":40,"max_clip_seconds":30,"fps":60}"#)
                .unwrap();
        assert!(!old.clip_any_target);
    }

    #[test]
    fn default_settings_keep_previous_recording_defaults() {
        // Regression: a fresh install records F9 at the old defaults (native size, 60 fps,
        // High quality -> 12 Mbps recommended, which equals the old 12 Mbps base bitrate).
        let s = Settings::default().sanitized();
        let m = s.record_mode();
        assert_eq!(m.fps, crate::capture_mode::FpsSetting::Fixed(60));
        assert_eq!(m.resolution, crate::capture_mode::Resolution::Native);
        assert_eq!(m.scaling, crate::capture_mode::Scaling::Native);
        assert_eq!(
            m.bitrate_mode,
            crate::capture_mode::BitrateMode::Recommended
        );
        assert_eq!(s.mode_bitrate_bps(&m), 12_000_000);
        assert_eq!(s.encoder, "Auto");
        assert_eq!(s.fps, 60);
        // F8 keeps the legacy 15 fps replay rate at native resolution.
        let r = s.replay_mode();
        assert_eq!(r.fps, crate::capture_mode::FpsSetting::Fixed(15));
        assert_eq!(r.resolution, crate::capture_mode::Resolution::Native);
    }

    #[test]
    fn schema_three_migrates_close_to_tray_and_exit_confirmation() {
        let old: Settings =
            serde_json::from_str(r#"{ "schema_version": 3, "start_with_windows": false }"#)
                .unwrap();
        let migrated = old.sanitized();
        assert_eq!(migrated.schema_version, 7);
        // v0.4.x always hid the window in the tray when its close button was pressed.
        assert!(migrated.close_to_tray);
        assert!(migrated.confirm_exit_while_recording);
    }

    #[test]
    fn schema_four_preserves_explicit_close_behaviour() {
        let configured: Settings = serde_json::from_str(
            r#"{ "schema_version": 4, "close_to_tray": false, "confirm_exit_while_recording": false }"#
        ).unwrap();
        let configured = configured.sanitized();
        assert!(!configured.close_to_tray);
        assert!(!configured.confirm_exit_while_recording);
    }

    #[test]
    fn schema_five_migrates_to_windows_graphics_capture() {
        let old: Settings =
            serde_json::from_str(r#"{ "schema_version": 5, "direct_capture": false }"#).unwrap();
        let migrated = old.sanitized();
        assert_eq!(migrated.schema_version, 7);
        assert!(migrated.direct_capture);
    }

    #[test]
    fn schema_six_preserves_explicit_capture_choice() {
        let configured: Settings =
            serde_json::from_str(r#"{ "schema_version": 6, "direct_capture": false }"#).unwrap();
        let configured = configured.sanitized();
        assert!(!configured.direct_capture);
    }

    #[test]
    fn schema_seven_migrates_any_target_clipping_to_game_only() {
        let old: Settings =
            serde_json::from_str(r#"{ "schema_version": 6, "clip_any_target": true }"#).unwrap();
        let migrated = old.sanitized();
        assert_eq!(migrated.schema_version, 7);
        assert!(!migrated.clip_any_target);

        // Once on schema 7, an explicit user choice is preserved on subsequent loads.
        let configured: Settings =
            serde_json::from_str(r#"{ "schema_version": 7, "clip_any_target": true }"#).unwrap();
        assert!(configured.sanitized().clip_any_target);
    }

    #[test]
    fn replay_pipeline_change_detection_covers_runtime_inputs() {
        let base = Settings::default().sanitized();
        let mut changed = base.clone();
        changed.replay_fps = "30".into();
        assert!(base.replay_pipeline_changed(&changed));

        let mut changed = base.clone();
        changed.microphone = !changed.microphone;
        assert!(base.replay_pipeline_changed(&changed));

        let mut changed = base.clone();
        changed.preview_fps = 30;
        assert!(!base.replay_pipeline_changed(&changed));

        let mut changed = base.clone();
        changed.record_fps = "30".into();
        assert!(!base.replay_pipeline_changed(&changed));
    }

    #[test]
    fn preview_fps_and_f8_custom_rate_are_sanitized() {
        let settings = Settings {
            preview_fps: 12,
            replay_fps: "custom:512".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(settings.preview_fps, 15);
        assert_eq!(
            settings.replay_mode().fps,
            crate::capture_mode::FpsSetting::Fixed(512)
        );

        let settings = Settings {
            preview_fps: 30,
            ..Settings::default()
        };
        assert_eq!(settings.sanitized().preview_fps, 30);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: String,
    pub title: String,
    pub game: String,
    pub slug: String,
    pub category: String,
    pub kind: String,
    pub file: String,
    pub created_at: i64,
    pub created_label: String,
    pub size_bytes: u64,
    pub duration_seconds: f64,
    pub width: u32,
    pub height: u32,
    pub favorite: bool,
    pub exists: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CaptureTarget {
    pub title: String,
    pub process: String,
    pub exe: String,
    pub hwnd: isize,
    pub width: i32,
    pub height: i32,
    pub is_game: bool,
    pub category: String,
    pub icon: String,
    pub color: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct AdapterInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub dedicated_vram_mb: u64,
    pub software: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct GameRule {
    pub name: String,
    pub exe: String,
    pub genre: String,
    pub slug: String,
    pub accent: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct LibraryPayload {
    pub items: Vec<MediaItem>,
    pub games: Vec<GameRule>,
    pub storage_used_bytes: u64,
    pub storage_limit_bytes: u64,
    pub root: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub settings: Settings,
    pub library: LibraryPayload,
    pub target: CaptureTarget,
    pub adapters: Vec<AdapterInfo>,
    pub audio_devices: Vec<AudioDeviceInfo>,
    pub recording: bool,
    pub recording_elapsed: f64,
    pub replay: bool,
    pub replay_encoded: bool,
    pub replay_save_active: bool,
    pub replay_save_progress: u8,
    pub replay_elapsed: f64,
    pub capture_ready: bool,
    pub capture_mode: String,
    pub encoder_status: String,
    pub status: String,
    pub hotkeys_ok: bool,
    pub version: String,
    pub root: String,
    pub started_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct RootConfig {
    pub root: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct HotkeyState {
    pub clip: bool,
    pub record: bool,
    pub screenshot: bool,
    pub show: bool,
}

pub fn root_config_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("clipvault"));
    base.join("ClipVault").join("root.json")
}
