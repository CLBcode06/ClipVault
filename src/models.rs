use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub storage_limit_gb: u64,
    pub max_clip_seconds: u32,
    pub fps: u32,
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
    pub start_with_windows: bool,
    pub launcher: String,
    pub shortcut_clip: String,
    pub shortcut_record: String,
    pub shortcut_screenshot: String,
    pub shortcut_show: String,
    pub library_root: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            storage_limit_gb: 40,
            max_clip_seconds: 30,
            fps: 60,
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
            start_with_windows: false,
            launcher: "Xbox Game Bar".into(),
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
        self.fps = match self.fps { 30 | 60 | 120 => self.fps, _ => 60 };
        self.bitrate_mbps = self.bitrate_mbps.clamp(2, 100);
        if !matches!(self.quality.as_str(), "Low" | "Medium" | "High" | "Ultra") { self.quality = "High".into(); }
        if !matches!(self.encoder.as_str(), "Auto" | "H.264" | "H.265") { self.encoder = "Auto".into(); }
        let s = self.shortcut_clip.trim().to_ascii_uppercase();
        if s.is_empty() || s.len() > 32 { self.shortcut_clip = "F8".into(); } else { self.shortcut_clip = s; }
        let s = self.shortcut_record.trim().to_ascii_uppercase();
        if s.is_empty() || s.len() > 32 { self.shortcut_record = "F9".into(); } else { self.shortcut_record = s; }
        let s = self.shortcut_screenshot.trim().to_ascii_uppercase();
        if s.is_empty() || s.len() > 32 { self.shortcut_screenshot = "F10".into(); } else { self.shortcut_screenshot = s; }
        let s = self.shortcut_show.trim().to_ascii_uppercase();
        if s.is_empty() || s.len() > 32 { self.shortcut_show = "F7".into(); } else { self.shortcut_show = s; }
        self
    }

    /// Encoder bitrate in bits per second, scaled by the chosen quality preset. Lower quality
    /// presets spend fewer bits and produce correspondingly smaller clips.
    pub fn effective_bitrate_bps(&self) -> u32 {
        let factor = match self.quality.as_str() { "Low" => 0.5, "Medium" => 0.75, "Ultra" => 1.5, _ => 1.0 };
        let base = self.bitrate_mbps.max(1) as f64 * 1_000_000.0;
        (base * factor).max(2_000_000.0).min(150_000_000.0) as u32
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

#[derive(Clone, Debug, Deserialize, Default)]
pub struct ActionRequest {
    pub action: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub favorite: Option<bool>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub settings: Option<Settings>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ApiResponse {
    pub ok: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_id: Option<String>,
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

pub type GameRules = BTreeMap<String, GameRule>;

pub fn root_config_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("clipvault"));
    base.join("ClipVault").join("root.json")
}
