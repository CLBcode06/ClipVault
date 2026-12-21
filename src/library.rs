use crate::catalog::default_rules;
use crate::models::{root_config_path, GameRule, LibraryPayload, MediaItem, RootConfig, Settings};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Name of the temporary recording file for a recording started by process `pid`. The file is
/// written straight to this path during recording and finalized (moov written) on stop, so a
/// crash leaves it behind for `Library::recover_interrupted_recordings`.
pub fn partial_recording_name(pid: u32) -> String {
    format!("partial_{pid}.mp4")
}

/// Parse the pid out of a `partial_<pid>.mp4` file name (None for any other name).
pub fn partial_recording_pid(name: &str) -> Option<u32> {
    let stem = name.strip_prefix("partial_")?.strip_suffix(".mp4")?;
    if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stem.parse().ok()
}

pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "uncategorized".into()
    } else {
        out
    }
}

pub fn format_date(ms: i64) -> String {
    // Civil date from Unix days (Howard Hinnant's algorithm); no locale dependency.
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86400);
    let sod = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let suffix = if hh >= 12 { "PM" } else { "AM" };
    let h12 = if hh % 12 == 0 { 12 } else { hh % 12 };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02} {}",
        year, m, d, h12, mm, suffix
    )
}

fn ms_from_date(year: i32, month: u32, day: u32, h: u32, m: u32, s: u32) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mm = month as i32;
    let doy = (153 * (mm + if mm > 2 { -3 } else { 9 }) + 2) / 5 + day as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days as i64 * 86400000 + (h as i64 * 3600 + m as i64 * 60 + s as i64) * 1000
}

fn parse_timestamp_ms(value: &str) -> Option<i64> {
    // YYYY-MM-DD_HH-MM-SS. Use `get` so non-ASCII (multi-byte) names return None instead of
    // panicking on a non-char-boundary slice; the separators must match exactly as well.
    if value.len() < 19 {
        return None;
    }
    let year: i32 = value.get(0..4)?.parse().ok()?;
    if value.get(4..5)? != "-" {
        return None;
    }
    let month: u32 = value.get(5..7)?.parse().ok()?;
    if value.get(7..8)? != "-" {
        return None;
    }
    let day: u32 = value.get(8..10)?.parse().ok()?;
    if value.get(10..11)? != "_" {
        return None;
    }
    let h: u32 = value.get(11..13)?.parse().ok()?;
    if value.get(13..14)? != "-" {
        return None;
    }
    let m: u32 = value.get(14..16)?.parse().ok()?;
    if value.get(16..17)? != "-" {
        return None;
    }
    let s: u32 = value.get(17..19)?.parse().ok()?;
    // Validate the calendar ranges loosely so garbage like "9999-99-99_99-99-99" is rejected.
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || h > 23 || m > 59 || s > 60 {
        return None;
    }
    Some(ms_from_date(year, month, day, h, m, s))
}

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);
static RECOVERY_WARNINGS_LOGGED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn log_recovery_warning_once(path: &Path, message: &str) {
    let logged = RECOVERY_WARNINGS_LOGGED.get_or_init(|| Mutex::new(HashSet::new()));
    let Ok(mut logged) = logged.lock() else {
        return;
    };
    if logged.insert(path.to_path_buf()) {
        crate::log::warn(message);
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("clipvault-data");
    let suffix = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), suffix));

    // Create a unique sibling temp file so concurrent writes cannot truncate one another.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .with_context(|| format!("create temporary file {}", tmp.display()))?;
    if let Err(err) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("write temporary file {}", tmp.display()));
    }
    drop(file);

    // Rust's `fs::rename` maps to MoveFileExW(MOVEFILE_REPLACE_EXISTING) on Windows, which
    // atomically replaces an existing destination. Moving the old file aside first would
    // leave a window where no file exists (and the backup unused); the temp file plus the
    // replacing rename is the standard atomic-replace pattern.
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("replace {}", path.display()));
    }
    Ok(())
}

/// Outcome of reading a JSON file: distinguishes "not there" from "there but unreadable".
pub enum JsonRead<T> {
    Found(T),
    Missing,
    Corrupt(String),
}

pub fn read_json_checked<T: serde::de::DeserializeOwned>(path: &Path) -> JsonRead<T> {
    let data = match fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return JsonRead::Missing,
        Err(e) => return JsonRead::Corrupt(format!("could not read {}: {e}", path.display())),
    };
    match serde_json::from_slice::<T>(&data) {
        Ok(v) => JsonRead::Found(v),
        Err(e) => JsonRead::Corrupt(format!("{} is not valid JSON: {e}", path.display())),
    }
}

/// Lenient variant used by callers that only need a value when it is readable.
pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    match read_json_checked::<T>(path) {
        JsonRead::Found(v) => Some(v),
        _ => None,
    }
}

/// Keep a copy of an unreadable file next to it (e.g. `settings.json.corrupt`) so the user's
/// data is never silently thrown away when defaults are restored.
fn preserve_corrupt(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy().to_string();
    let backup = path.with_file_name(format!("{name}.corrupt"));
    let _ = fs::copy(path, &backup);
    Some(backup)
}

pub fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    atomic_write(path, &serde_json::to_vec_pretty(value)?)
}

pub fn default_library_root() -> PathBuf {
    if let Some(v) = std::env::var_os("CLIPVAULT_LIBRARY").filter(|v| !v.is_empty()) {
        return PathBuf::from(v);
    }
    crate::storage::default_media_root()
}

pub fn load_root_pointer() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("CLIPVAULT_LIBRARY").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    read_json::<RootConfig>(&root_config_path())
        .map(|c| c.root)
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
}

pub fn save_root_pointer(root: &Path) -> Result<()> {
    let cfg = RootConfig {
        root: root.to_string_lossy().to_string(),
    };
    write_json(&root_config_path(), &cfg)
}

pub struct Library {
    pub root: PathBuf,
    pub settings: Settings,
    pub index: BTreeMap<String, MediaItem>,
    pub games: Vec<GameRule>,
    pub working_dir: PathBuf,
    /// Non-fatal problems found while loading (e.g. a corrupt settings.json) to show the user.
    pub load_warnings: Vec<String>,
}

impl Library {
    pub fn open(root: PathBuf) -> Result<Self> {
        let working_dir = root.join("CaptureLibrary");
        let recording_dir = root.join("Temp");
        fs::create_dir_all(&working_dir)?;
        fs::create_dir_all(&recording_dir)?;
        let mut lib = Self {
            root,
            settings: Settings::default(),
            index: BTreeMap::new(),
            games: default_rules(),
            working_dir,
            load_warnings: Vec::new(),
        };
        match read_json_checked::<Settings>(&lib.settings_path()) {
            JsonRead::Found(s) => lib.settings = s.sanitized(),
            JsonRead::Missing => {}
            JsonRead::Corrupt(err) => {
                let backup = preserve_corrupt(&lib.settings_path());
                lib.load_warnings.push(format!(
                    "Settings could not be read ({err}); defaults were restored.{}",
                    backup
                        .map(|p| format!(" The unreadable file was kept as {}.", p.display()))
                        .unwrap_or_default()
                ));
            }
        }
        if let Some(v) = std::env::var_os("CLIPVAULT_SETTINGS") {
            let p = PathBuf::from(v);
            if let Some(s) = read_json::<Settings>(&p) {
                lib.settings = s.sanitized();
            }
        }
        lib.load_rules();
        lib.rebuild_index()?;
        lib.clean_stale_parts();
        Ok(lib)
    }

    pub fn settings_path(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn rules_path(&self) -> PathBuf {
        self.root.join("games.json")
    }
    pub fn index_path(&self) -> PathBuf {
        self.working_dir.join("library.json")
    }
    pub fn temp_dir(&self) -> PathBuf {
        self.root.join("Temp")
    }
    /// Legacy capture folder retained for existing v0.4.x recordings.
    pub fn captures_parent(&self) -> PathBuf {
        self.working_dir.join("Captures")
    }
    /// New video clips are stored separately from screenshots.
    pub fn videos_parent(&self) -> PathBuf {
        self.working_dir.join("Videos")
    }
    /// New screenshots are stored separately from video clips.
    pub fn screenshots_parent(&self) -> PathBuf {
        self.working_dir.join("Screenshots")
    }

    fn load_rules(&mut self) {
        match read_json_checked::<Vec<GameRule>>(&self.rules_path()) {
            JsonRead::Found(rules) if !rules.is_empty() => {
                self.games = rules;
                return;
            }
            JsonRead::Found(_) | JsonRead::Missing => {}
            JsonRead::Corrupt(err) => {
                let backup = preserve_corrupt(&self.rules_path());
                self.load_warnings.push(format!(
                    "Game rules could not be read ({err}); the default catalog was restored.{}",
                    backup
                        .map(|p| format!(" The unreadable file was kept as {}.", p.display()))
                        .unwrap_or_default()
                ));
            }
        }
        self.games = default_rules();
        let _ = write_json(&self.rules_path(), &self.games);
    }

    pub fn save_settings(&mut self, s: Settings) -> Result<()> {
        self.settings = s.sanitized();
        write_json(&self.settings_path(), &self.settings)
    }

    pub fn save_rules(&self) -> Result<()> {
        write_json(&self.rules_path(), &self.games)
    }

    fn clean_stale_parts(&mut self) {
        for name in ["partial", "partial.json"] {
            let p = self.temp_dir().join(name);
            if p.is_file() {
                let _ = fs::remove_file(p);
            }
        }
        if let Ok(entries) = fs::read_dir(self.temp_dir()) {
            for entry in entries.flatten() {
                let path = entry.path();
                if let Some(ext) = path.extension().and_then(|x| x.to_str()) {
                    if ext.eq_ignore_ascii_case("part") {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
        self.recover_interrupted_recordings();
    }

    /// A recording that was interrupted by a crash or a forced exit leaves
    /// `Temp/partial_<pid>.mp4` behind (the live recording file is written straight to that path
    /// and the MP4 index is written at the end). Instead of silently deleting it:
    /// - if the file has a readable MP4 index (it was finalized or nearly so), it is imported
    ///   into the library as a recovered clip and reported in the startup status;
    /// - otherwise the file is kept where it is (never deleted) and its path is reported in the
    ///   startup status and the log, so a long recording is not lost without a trace.
    fn recover_interrupted_recordings(&mut self) {
        let temp = self.temp_dir();
        let Ok(entries) = fs::read_dir(&temp) else {
            return;
        };
        let mut parts: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .and_then(partial_recording_pid)
                        .is_some()
            })
            .collect();
        parts.sort();
        for path in parts {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            // A file belonging to this very process is the one start_recording is about to reuse.
            if partial_recording_pid(&name) == Some(std::process::id()) {
                continue;
            }
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if size < 4096 {
                // Empty/aborted before any media was written.
                let _ = fs::remove_file(&path);
                continue;
            }
            let meta = parse_mp4_metadata(&path);
            let playable = meta
                .map(|m| m.duration > 0.05 && m.size.is_some())
                .unwrap_or(false);
            if playable {
                let m = meta.unwrap();
                let (w, h) = m.size.unwrap_or((0, 0));
                if let Some(item) = self.import_recovered_clip(&path, m.duration, w, h) {
                    let msg = format!(
                        "Recovered an interrupted recording into your library: {}",
                        item.title
                    );
                    crate::log::warn(&msg);
                    self.load_warnings.push(msg);
                    continue;
                }
            }
            let msg = format!(
                "An interrupted recording from a previous session was kept at {} (it could not be finalized, so it may not play).",
                path.display()
            );
            log_recovery_warning_once(&path, &msg);
            self.load_warnings.push(msg);
        }
    }

    /// Move a recovered, readable partial recording (or an external clip) into the library as a
    /// clip under Other / Recovered recording. `path` is the file to import (moved).
    pub fn import_recovered_clip(
        &mut self,
        path: &Path,
        duration: f64,
        width: u32,
        height: u32,
    ) -> Option<MediaItem> {
        let dir = self
            .captures_parent()
            .join("Other")
            .join("recovered-recording");
        fs::create_dir_all(&dir).ok()?;
        let stem = format!("{}_clip_vault", stamp_now());
        let filename = self.next_name(&dir, &stem, "mp4");
        let dest = dir.join(&filename);
        if let Err(e) = move_or_copy(path, &dest) {
            crate::log::error(format!(
                "Could not import recovered recording {}: {e:#}",
                path.display()
            ));
            return None;
        }
        let rel = dest
            .strip_prefix(&self.working_dir)
            .ok()?
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        let now = now_millis();
        let item = MediaItem {
            id: self.new_id("clip"),
            title: filename.clone(),
            game: "Recovered recording".into(),
            slug: "recovered-recording".into(),
            category: "Other".into(),
            kind: "clip".into(),
            file: rel,
            created_at: now,
            created_label: format_date(now),
            size_bytes: bytes,
            duration_seconds: duration,
            width,
            height,
            favorite: false,
            exists: true,
        };
        self.index.insert(item.id.clone(), item.clone());
        let _ = self.persist_sidecar(&item);
        let _ = self.persist_index();
        Some(item)
    }

    pub fn rebuild_index(&mut self) -> Result<()> {
        let mut found: BTreeMap<String, MediaItem> = BTreeMap::new();
        // Captures live under CaptureLibrary/Captures/<Category>/<Game>/ (older builds wrote
        // them directly under CaptureLibrary); scan both roots.
        for scan_root in [
            self.videos_parent(),
            self.screenshots_parent(),
            self.captures_parent(),
            self.working_dir.clone(),
        ] {
            if let Ok(categories) = fs::read_dir(&scan_root) {
                for cat in categories.flatten() {
                    let cat_path = cat.path();
                    if !cat_path.is_dir() {
                        continue;
                    }
                    let category = cat.file_name().to_string_lossy().to_string();
                    if !matches!(
                        category.as_str(),
                        "Games" | "Desktop" | "Browser" | "Applications" | "Other"
                    ) {
                        continue;
                    }
                    if let Ok(games) = fs::read_dir(&cat_path) {
                        for game in games.flatten() {
                            let game_path = game.path();
                            if !game_path.is_dir() {
                                continue;
                            }
                            let game_name = game.file_name().to_string_lossy().to_string();
                            let meta_path = game_path.join("metadata.json");
                            let sidecar: BTreeMap<String, MediaItem> =
                                read_json(&meta_path).unwrap_or_default();
                            let mut files: Vec<PathBuf> = fs::read_dir(&game_path)
                                .into_iter()
                                .flatten()
                                .flatten()
                                .map(|e| e.path())
                                .filter(|p: &PathBuf| p.is_file() && is_media_file(p))
                                .collect();
                            files.sort();
                            for path in files {
                                let rel = path
                                    .strip_prefix(&self.working_dir)
                                    .unwrap_or(&path)
                                    .to_string_lossy()
                                    .replace('\\', "/");
                                if let Some(item) =
                                    item_from_file(&path, &rel, &category, &game_name, &sidecar)
                                {
                                    let stale = self
                                        .index
                                        .get(&item.id)
                                        .map(|old| old.duration_seconds)
                                        .unwrap_or(0.0);
                                    let mut item = item;
                                    if item.kind == "clip"
                                        && item.duration_seconds <= 0.0
                                        && stale > 0.0
                                    {
                                        item.duration_seconds = stale;
                                    }
                                    if item.duration_seconds <= 0.0 && item.kind == "clip" {
                                        item.duration_seconds =
                                            media_duration(&self.working_dir.join(&item.file));
                                    }
                                    found.insert(item.id.clone(), item);
                                }
                            }
                        }
                    }
                }
            }
        }
        self.index = found;
        self.persist_index()?;
        Ok(())
    }

    pub fn persist_index(&self) -> Result<()> {
        write_json(&self.index_path(), &self.index)
    }

    pub fn persist_sidecar(&self, item: &MediaItem) -> Result<()> {
        let path = self.working_dir.join(&item.file);
        let Some(dir) = path.parent() else {
            return Ok(());
        };
        let meta_path = dir.join("metadata.json");
        let mut sidecar: BTreeMap<String, MediaItem> = read_json(&meta_path).unwrap_or_default();
        sidecar.insert(item.id.clone(), item.clone());
        write_json(&meta_path, &sidecar)
    }

    pub fn game_rule_for(&self, exe: &str, title: &str) -> Option<GameRule> {
        let exe_l = exe.to_ascii_lowercase();
        let title_l = title.to_ascii_lowercase();
        // Prefer exact executable matches, then title matches. Generic host processes
        // (java.exe, dota2/league wrappers) need a title hint to avoid false positives.
        let title_rules: Vec<&GameRule> = self
            .games
            .iter()
            .filter(|r| {
                let n = r.name.to_ascii_lowercase();
                n.len() >= 4 && title_l.contains(&n)
            })
            .collect();
        if !title_rules.is_empty() {
            if let Some(r) = title_rules.iter().find(|r| r.exe == exe_l) {
                return Some((*r).clone());
            }
            return title_rules
                .into_iter()
                .max_by_key(|r| r.name.len())
                .cloned();
        }
        if exe_l.is_empty() || exe_l == "java.exe" || exe_l == "javaw.exe" || exe_l == "hl2.exe" {
            return None;
        }
        self.games
            .iter()
            .find(|r| r.exe == exe_l && !r.name.is_empty())
            .cloned()
    }

    // Only exercised by unit tests: the UI looks items up through the engine snapshot.
    #[cfg(test)]
    pub fn find_item(&mut self, id: &str) -> Option<&mut MediaItem> {
        // A cache miss reloads the persisted index once instead of scanning every capture
        // folder on disk (`rebuild_index` reads file metadata and MP4 headers for the whole
        // library, which is costly for libraries of hundreds of clips).
        if !self.index.contains_key(id) {
            if let Some(persisted) = read_json::<BTreeMap<String, MediaItem>>(&self.index_path()) {
                for (k, v) in persisted {
                    self.index.entry(k).or_insert(v);
                }
            }
        }
        self.index.get_mut(id)
    }

    pub fn new_id(&self, prefix: &str) -> String {
        let mut n = 1;
        loop {
            let id = format!("{}-{:04}", prefix, n);
            if !self.index.contains_key(&id) {
                return id;
            }
            n += 1;
        }
    }

    pub fn next_name(&self, dir: &Path, stem: &str, ext: &str) -> String {
        for n in 1..10000 {
            let name = format!("{}-{:03}.{}", stem, n, ext);
            if !dir.join(&name).exists() {
                return name;
            }
        }
        format!("{}-{}.{}", stem, now_millis(), ext)
    }

    // Only exercised by unit tests.
    #[cfg(test)]
    pub fn rename_game_dir(&mut self, from: &Path, to: &Path) -> Result<()> {
        if from == to {
            return Ok(());
        }
        if !from.exists() {
            fs::create_dir_all(to)?;
            return Ok(());
        }
        if !to.exists() {
            fs::rename(from, to)?;
        } else {
            for entry in fs::read_dir(from)?.flatten() {
                let p = entry.path();
                let dst = to.join(entry.file_name());
                if !dst.exists() {
                    fs::rename(&p, &dst)?;
                }
            }
            if fs::read_dir(from)?.next().is_none() {
                let _ = fs::remove_dir(from);
            }
        }
        // `item.file` is relative to `working_dir` (e.g. `Captures/Games/<slug>/...`), while
        // `from`/`to` are absolute folders, so compare relative paths rather than raw prefixes.
        let rel_of = |p: &Path| -> Option<String> {
            let stripped = p.strip_prefix(&self.working_dir).ok()?;
            let s = stripped.to_string_lossy().replace('\\', "/");
            Some(s.trim_end_matches('/').to_string())
        };
        let (Some(from_rel), Some(to_rel)) = (rel_of(from), rel_of(to)) else {
            return Ok(());
        };
        let from_prefix = format!("{}/", from_rel);
        let to_prefix = format!("{}/", to_rel);
        for item in self.index.values_mut() {
            let file_norm = item.file.replace('\\', "/");
            if let Some(rest) = file_norm.strip_prefix(&from_prefix) {
                item.file = format!("{}{}", to_prefix, rest);
            }
        }
        let _ = self.persist_index();
        Ok(())
    }

    pub fn rel_from_root(&self, path: &Path) -> String {
        // Prefer a path relative to CaptureLibrary/Captures so metadata stays portable even if
        // the library folder is moved to another drive.
        if let Ok(rel) = path.strip_prefix(self.captures_parent()) {
            return format!("Captures/{}", rel.to_string_lossy().replace('\\', "/"));
        }
        path.strip_prefix(&self.working_dir)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string()
    }
    pub fn enforce_storage(&mut self, protected: &str) -> Vec<String> {
        let limit = self
            .settings
            .storage_limit_gb
            .saturating_mul(1024 * 1024 * 1024);
        let removed = Vec::new();
        let mut used = self.used_bytes();
        if used <= limit {
            return removed;
        }
        let mut candidates: Vec<(i64, String)> = self
            .index
            .values()
            // Only completed, existing, unstarred captures are eligible for automatic cleanup.
            .filter(|i| i.exists && i.id != protected && !i.favorite)
            .map(|i| (i.created_at, i.id.clone()))
            .collect();
        candidates.sort_by_key(|(t, _)| *t);
        let mut did = Vec::new();
        for (_, id) in candidates {
            if used <= limit {
                break;
            }
            if let Some(item) = self.index.get(&id).cloned() {
                let path = self.working_dir.join(&item.file);
                if fs::remove_file(&path).is_err() {
                    continue;
                }
                used = used.saturating_sub(item.size_bytes);
                if let Some(mut it) = self.index.remove(&id) {
                    it.exists = false;
                    let _ = self.persist_sidecar(&it);
                }
                if let Some(parent) = path.parent() {
                    let _ = clean_empty_dir(parent);
                }
                did.push(item.title);
            }
        }
        let _ = self.persist_index();
        did
    }

    pub fn used_bytes(&self) -> u64 {
        let mut sum = 0u64;
        for cat in [self.working_dir.clone(), self.temp_dir()] {
            if let Ok(walk) = std::fs::read_dir(&cat) {
                for entry in walk.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        if let Ok(inner) = walk_dir(&p) {
                            sum = sum.saturating_add(inner);
                        }
                    } else if let Ok(m) = entry.metadata() {
                        sum = sum.saturating_add(m.len());
                    }
                }
            }
        }
        sum
    }

    pub fn payload(&self) -> LibraryPayload {
        let mut items: Vec<MediaItem> = self.index.values().cloned().collect();
        items.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        LibraryPayload {
            items,
            games: self.games.clone(),
            storage_used_bytes: self.used_bytes(),
            storage_limit_bytes: self
                .settings
                .storage_limit_gb
                .saturating_mul(1024 * 1024 * 1024),
            root: self.root.to_string_lossy().to_string(),
        }
    }

    pub fn delete_item(&mut self, id: &str) -> Option<MediaItem> {
        let item = self.index.get(id)?.clone();
        let path = self.working_dir.join(&item.file);
        let _ = fs::remove_file(&path);
        let mut stored = item.clone();
        stored.exists = false;
        let _ = self.persist_sidecar(&stored);
        self.index.remove(id);
        if let Some(parent) = path.parent() {
            let _ = clean_empty_dir(parent);
        }
        let _ = self.persist_index();
        Some(item)
    }

    pub fn import_legacy(&mut self, old_root: &Path) -> Result<()> {
        let old_work = old_root.join("CaptureLibrary");
        let new_work = self.working_dir.clone();
        if old_work.is_dir() {
            for entry in walk_files(&old_work) {
                let rel = entry
                    .strip_prefix(&old_work)
                    .unwrap_or(&entry)
                    .to_path_buf();
                let dest = new_work.join(&rel);
                if !dest.exists() {
                    if let Some(p) = dest.parent() {
                        let _ = fs::create_dir_all(p);
                    }
                    let _ = fs::copy(&entry, &dest);
                }
            }
        }
        self.rebuild_index()
    }

    pub fn set_favorite(&mut self, id: &str, favorite: bool) -> Option<MediaItem> {
        let item = self.index.get_mut(id)?;
        item.favorite = favorite;
        let saved = item.clone();
        let _ = self.persist_sidecar(&saved);
        let _ = self.persist_index();
        Some(saved)
    }
}

fn clean_empty_dir(dir: &Path) -> std::io::Result<()> {
    let is_media_dir = dir
        .file_name()
        .map(|n| {
            n != "Games" && n != "Desktop" && n != "Browser" && n != "Applications" && n != "Other"
        })
        .unwrap_or(false);
    if !is_media_dir {
        return Ok(());
    }
    let remaining: Vec<_> = fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
    let only_meta = remaining
        .iter()
        .all(|e| e.file_name().to_string_lossy() == "metadata.json");
    if remaining.is_empty() || only_meta {
        let _ = fs::remove_file(dir.join("metadata.json"));
        let _ = fs::remove_dir(dir);
    }
    Ok(())
}

fn walk_dir(dir: &Path) -> std::io::Result<u64> {
    let mut n = 0u64;
    for e in fs::read_dir(dir)?.flatten() {
        let p = e.path();
        if p.is_dir() {
            n += walk_dir(&p)?;
        } else if let Ok(m) = e.metadata() {
            n += m.len();
        }
    }
    Ok(n)
}

fn walk_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk_files(&p));
            } else if p.is_file()
                && (is_media_file(&p)
                    || p.file_name().map(|n| n == "metadata.json").unwrap_or(false))
            {
                out.push(p);
            }
        }
    }
    out
}

pub fn is_media_file(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "mp4" | "mkv" | "webm" | "gif")
    )
}

/// Rebuild an index entry from a file on disk. `rel` is the path relative to
/// `CaptureLibrary` (e.g. `Captures/Games/<slug>/<file>` or legacy `Games/<slug>/<file>`);
/// it is stored verbatim as `MediaItem.file` so `working_dir.join(file)` keeps resolving to
/// the real file after a rebuild. Metadata (favorite, game display name, duration, ...) is
/// restored from the folder sidecar (`metadata.json`) by matching the stored relative path,
/// falling back to the legacy `Category_filename` id prefix for entries written by older builds.
fn item_from_file(
    path: &Path,
    rel: &str,
    category: &str,
    game: &str,
    sidecar: &BTreeMap<String, MediaItem>,
) -> Option<MediaItem> {
    let bytes = fs::metadata(path).ok()?.len();
    let file_name = path.file_name()?.to_string_lossy().to_string();
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    let kind = if ext == "png" || ext == "gif" {
        "screenshot"
    } else {
        "clip"
    };
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let (ts, _) = stem.split_once("_clipvault_").unwrap_or((&stem, ""));
    let created = parse_timestamp_ms(ts).unwrap_or_else(|| {
        fs::metadata(path)
            .ok()
            .and_then(|m| m.created().ok().or_else(|| m.modified().ok()))
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    });
    let name_id = format!("{}_{}", category, file_name);
    let old = sidecar
        .values()
        .find(|x| x.file.eq_ignore_ascii_case(rel))
        .or_else(|| {
            sidecar
                .values()
                .find(|x| x.title.eq_ignore_ascii_case(&file_name) && x.id.starts_with(&name_id))
        });
    if let Some(old) = old {
        let mut r = old.clone();
        r.size_bytes = bytes;
        r.file = rel.to_string();
        r.exists = true;
        if r.game.trim().is_empty() {
            r.game = game.to_string();
        }
        if r.slug.trim().is_empty() {
            r.slug = slugify(&r.game);
        }
        return Some(r);
    }
    // Without a sidecar the folder slug is all we have; prefer a catalog display name if the
    // slug matches a known game.
    let display = default_rules()
        .into_iter()
        .find(|r| r.slug.eq_ignore_ascii_case(game))
        .map(|r| r.name)
        .unwrap_or_else(|| game.to_string());
    let id = format!("{}_{}", name_id, created);
    let human_time = format_date(created);
    Some(MediaItem {
        id,
        title: file_name.clone(),
        game: display.clone(),
        slug: slugify(&display),
        category: category.to_string(),
        kind: kind.to_string(),
        file: rel.to_string(),
        created_at: created,
        created_label: human_time,
        size_bytes: bytes,
        duration_seconds: 0.0,
        width: 0,
        height: 0,
        favorite: false,
        exists: true,
    })
}

pub fn parse_png_size(path: &Path) -> (u32, u32) {
    if let Ok(mut f) = fs::File::open(path) {
        let mut hdr = [0u8; 24];
        if f.read_exact(&mut hdr).is_ok() && &hdr[..8] == b"\x89PNG\r\n\x1a\n" {
            return (
                u32::from_be_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]),
                u32::from_be_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]),
            );
        }
    }
    (0, 0)
}

pub fn sanitize_filename(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    s = s.trim().trim_matches('.').to_string();
    if s.is_empty() {
        "Capture".into()
    } else {
        s.chars().take(96).collect()
    }
}

pub fn stamp_now() -> String {
    let ms = now_millis();
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86400);
    let sod = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
        year,
        m,
        d,
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}

pub fn media_duration(path: &Path) -> f64 {
    parse_mp4_metadata(path).map(|m| m.duration).unwrap_or(0.0)
}

/// Metadata parsed from the `moov` box of an MP4, without reading the (potentially multi-GB)
/// media data: only box headers are read at the top level, and only the `moov` payload is
/// loaded. Supports 64-bit box sizes and 32/64-bit (`mvhd`/`tkhd` v0 and v1) fields.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mp4Metadata {
    pub duration: f64,
    pub size: Option<(u32, u32)>,
}

/// Upper bound on the `moov` payload we are willing to load (a few MB even for long clips).
const MAX_MOOV_BYTES: u64 = 64 * 1024 * 1024;

pub pub(crate) fn parse_mp4_metadata(path: &Path) -> Option<Mp4Metadata> {
    let file = fs::File::open(path).ok()?;
    let file_len = file.metadata().ok()?.len();
    let mut reader = std::io::BufReader::new(file);
    let mut pos = 0u64;
    let mut moov: Option<Vec<u8>> = None;
    while pos + 8 <= file_len {
        let header = read_box_header(&mut reader, file_len - pos)?;
        let payload_start = pos + header.header_len;
        if header.payload_len > file_len.saturating_sub(payload_start) {
            // Truncated file: the box claims more data than exists.
            return None;
        }
        if &header.kind == b"moov" {
            if header.payload_len > MAX_MOOV_BYTES {
                return None;
            }
            let mut buf = vec![0u8; header.payload_len as usize];
            reader.read_exact(&mut buf).ok()?;
            moov = Some(buf);
            break;
        }
        let next = payload_start.checked_add(header.payload_len)?;
        if next <= pos {
            break;
        }
        use std::io::Seek;
        reader.seek(std::io::SeekFrom::Start(next)).ok()?;
        pos = next;
    }
    let moov = moov?;
    Some(parse_moov(&moov))
}

struct BoxHeader {
    kind: [u8; 4],
    header_len: u64,
    payload_len: u64,
}

fn read_box_header<R: Read>(r: &mut R, remaining: u64) -> Option<BoxHeader> {
    if remaining < 8 {
        return None;
    }
    let mut head = [0u8; 8];
    r.read_exact(&mut head).ok()?;
    let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    let kind = [head[4], head[5], head[6], head[7]];
    let (header_len, payload_len) = match size32 {
        0 => (8u64, remaining - 8),
        1 => {
            if remaining < 16 {
                return None;
            }
            let mut ext = [0u8; 8];
            r.read_exact(&mut ext).ok()?;
            let size64 = u64::from_be_bytes(ext);
            if size64 < 16 {
                return None;
            }
            (16u64, size64 - 16)
        }
        8..=u32::MAX => (8u64, size32 as u64 - 8),
        _ => return None,
    };
    Some(BoxHeader {
        kind,
        header_len,
        payload_len,
    })
}

/// Iterate boxes inside an in-memory payload: yields `(kind, payload slice)`.
fn child_boxes(mut data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        if data.len() < 8 {
            return None;
        }
        let size32 = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        let kind = [data[4], data[5], data[6], data[7]];
        let (hdr, size) = match size32 {
            0 => (8usize, data.len()),
            1 => {
                if data.len() < 16 {
                    return None;
                }
                let size64 = u64::from_be_bytes([
                    data[8], data[9], data[10], data[11], data[12], data[13], data[14], data[15],
                ]);
                if size64 < 16 || size64 > data.len() as u64 {
                    return None;
                }
                (16usize, size64 as usize)
            }
            8..=u32::MAX => (8usize, size32 as usize),
            _ => return None,
        };
        if size < hdr || size > data.len() {
            return None;
        }
        let payload = &data[hdr..size];
        data = &data[size..];
        Some((kind, payload))
    })
}

fn parse_moov(moov: &[u8]) -> Mp4Metadata {
    let mut meta = Mp4Metadata::default();
    for (kind, payload) in child_boxes(moov) {
        match &kind {
            b"mvhd" => {
                let v = payload.first().copied().unwrap_or(0);
                let (timescale, duration) = if v == 1 {
                    if payload.len() < 32 {
                        continue;
                    }
                    (
                        u32::from_be_bytes(payload[20..24].try_into().unwrap()) as f64,
                        u64::from_be_bytes(payload[24..32].try_into().unwrap()) as f64,
                    )
                } else {
                    if payload.len() < 20 {
                        continue;
                    }
                    (
                        u32::from_be_bytes(payload[12..16].try_into().unwrap()) as f64,
                        u32::from_be_bytes(payload[16..20].try_into().unwrap()) as f64,
                    )
                };
                if timescale > 0.0 {
                    meta.duration = (duration / timescale).max(0.0);
                }
            }
            b"trak" => {
                for (tk, tp) in child_boxes(payload) {
                    if &tk != b"tkhd" {
                        continue;
                    }
                    if let Some(sz) = parse_tkhd_size(tp) {
                        if meta.size.is_none() {
                            meta.size = Some(sz);
                        }
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    meta
}

fn parse_tkhd_size(payload: &[u8]) -> Option<(u32, u32)> {
    let v = payload.first().copied()?;
    let (w_off, h_off) = if v == 1 {
        (88usize, 92usize)
    } else {
        (76usize, 80usize)
    };
    if payload.len() < h_off + 4 {
        return None;
    }
    let w = u32::from_be_bytes(payload[w_off..w_off + 4].try_into().ok()?) >> 16;
    let h = u32::from_be_bytes(payload[h_off..h_off + 4].try_into().ok()?) >> 16;
    // Guard against odd MP4 files: a plausible display dimension pairs width and height.
    if (32..=32768).contains(&w) && (32..=32768).contains(&h) {
        Some((w, h))
    } else {
        None
    }
}

pub fn copy_file_locked(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if dst.exists() {
        let _ = fs::remove_file(dst);
    }
    let mut input = fs::File::open(src).with_context(|| format!("open {}", src.display()))?;
    let mut output = fs::File::create(dst).with_context(|| format!("create {}", dst.display()))?;
    let mut buf = [0u8; 1024 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n])?;
    }
    output.flush()?;
    Ok(())
}

pub fn move_or_copy(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if dst.exists() {
        let _ = fs::remove_file(dst);
    }
    match fs::rename(src, dst) {
        Ok(_) => Ok(()),
        Err(_) => {
            copy_file_locked(src, dst)?;
            let _ = fs::remove_file(src);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "clipvault-test-{}-{}-{}",
            tag,
            std::process::id(),
            now_millis()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn index_rebuild_preserves_paths_favorites_game_name_and_delete() {
        let root = temp_root("rebuild");
        let mut lib = Library::open(root.clone()).unwrap();
        // Create a capture the way the engine does (CaptureLibrary/Captures/Games/<slug>/<file>).
        let dir = lib.captures_parent().join("Games").join("counter-strike-2");
        fs::create_dir_all(&dir).unwrap();
        let file_name = "2026-12-18_10-30-00_clip_vault-001.mp4".to_string();
        let path = dir.join(&file_name);
        fs::write(&path, b"fake-mp4").unwrap();
        let rel = format!("Captures/Games/counter-strike-2/{file_name}");
        let id = lib.new_id("clip");
        let item = MediaItem {
            id: id.clone(),
            title: file_name.clone(),
            game: "Counter-Strike 2".into(),
            slug: "counter-strike-2".into(),
            category: "Games".into(),
            kind: "clip".into(),
            file: rel.clone(),
            created_at: now_millis(),
            created_label: format_date(now_millis()),
            size_bytes: 8,
            duration_seconds: 12.0,
            width: 1920,
            height: 1080,
            favorite: true,
            exists: true,
        };
        lib.index.insert(id.clone(), item.clone());
        lib.persist_sidecar(&item).unwrap();
        lib.persist_index().unwrap();

        lib.rebuild_index().unwrap();
        let rebuilt = lib.index.get(&id).unwrap_or_else(|| {
            panic!(
                "item {id} missing after rebuild; index keys: {:?}",
                lib.index.keys().collect::<Vec<_>>()
            )
        });
        assert!(
            lib.working_dir.join(&rebuilt.file).exists(),
            "rebuilt path {} does not resolve under working_dir",
            rebuilt.file
        );
        assert_eq!(rebuilt.file, rel);
        assert!(rebuilt.favorite, "favorite was lost on rebuild");
        assert_eq!(
            rebuilt.game, "Counter-Strike 2",
            "display game name was lost on rebuild"
        );
        assert_eq!(rebuilt.duration_seconds, 12.0);
        assert_eq!(rebuilt.width, 1920);

        // delete_item must remove the real file on disk.
        lib.delete_item(&id).unwrap();
        assert!(!path.exists(), "delete_item did not remove the real file");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn new_media_roots_are_separate_and_keep_legacy_captures_path() {
        let root = temp_root("media-roots");
        let lib = Library::open(root.clone()).unwrap();
        assert_eq!(
            lib.videos_parent(),
            root.join("CaptureLibrary").join("Videos")
        );
        assert_eq!(
            lib.screenshots_parent(),
            root.join("CaptureLibrary").join("Screenshots")
        );
        assert_eq!(
            lib.captures_parent(),
            root.join("CaptureLibrary").join("Captures")
        );
        fs::create_dir_all(lib.videos_parent().join("Games").join("test-game")).unwrap();
        fs::create_dir_all(lib.screenshots_parent().join("Other").join("desktop")).unwrap();
        assert!(lib.videos_parent().join("Games").join("test-game").is_dir());
        assert!(lib
            .screenshots_parent()
            .join("Other")
            .join("desktop")
            .is_dir());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_game_dir_rewrites_relative_item_paths() {
        let root = temp_root("rename");
        let mut lib = Library::open(root.clone()).unwrap();
        let old_dir = lib.captures_parent().join("Games").join("old-slug");
        fs::create_dir_all(&old_dir).unwrap();
        fs::write(old_dir.join("a.mp4"), b"x").unwrap();
        lib.index.insert(
            "clip-0001".into(),
            MediaItem {
                id: "clip-0001".into(),
                title: "a.mp4".into(),
                game: "Old".into(),
                slug: "old-slug".into(),
                category: "Games".into(),
                kind: "clip".into(),
                file: "Captures/Games/old-slug/a.mp4".into(),
                created_at: 1,
                created_label: String::new(),
                size_bytes: 1,
                duration_seconds: 1.0,
                width: 1,
                height: 1,
                favorite: false,
                exists: true,
            },
        );
        let new_dir = lib.captures_parent().join("Games").join("new-slug");
        lib.rename_game_dir(&old_dir, &new_dir).unwrap();
        assert_eq!(lib.index["clip-0001"].file, "Captures/Games/new-slug/a.mp4");
        assert!(lib.working_dir.join(&lib.index["clip-0001"].file).exists());
        let _ = fs::remove_dir_all(&root);
    }

    fn mp4_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(8 + payload.len());
        v.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    fn mvhd_payload(version: u8, timescale: u32, duration: u64) -> Vec<u8> {
        let mut p = vec![0u8; if version == 1 { 108 } else { 100 }];
        p[0] = version;
        if version == 1 {
            p[20..24].copy_from_slice(&timescale.to_be_bytes());
            p[24..32].copy_from_slice(&duration.to_be_bytes());
        } else {
            p[12..16].copy_from_slice(&timescale.to_be_bytes());
            p[16..20].copy_from_slice(&(duration as u32).to_be_bytes());
        }
        p
    }

    fn tkhd_payload(version: u8, w: u32, h: u32) -> Vec<u8> {
        let mut p = vec![0u8; if version == 1 { 96 } else { 84 }];
        p[0] = version;
        let (wo, ho) = if version == 1 { (88, 92) } else { (76, 80) };
        p[wo..wo + 4].copy_from_slice(&(w << 16).to_be_bytes());
        p[ho..ho + 4].copy_from_slice(&(h << 16).to_be_bytes());
        p
    }

    fn synth_mp4(mvhd: Vec<u8>, tkhd: Vec<u8>, mdat_payload: usize) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend(mp4_box(b"ftyp", b"isom\0\0\0\0isom"));
        f.extend(mp4_box(b"mdat", &vec![0u8; mdat_payload]));
        let mut moov = Vec::new();
        moov.extend(mp4_box(b"mvhd", &mvhd));
        let mut trak = Vec::new();
        trak.extend(mp4_box(b"tkhd", &tkhd));
        moov.extend(mp4_box(b"trak", &trak));
        f.extend(mp4_box(b"moov", &moov));
        f
    }

    #[test]
    fn mp4_metadata_reads_duration_and_size_for_v0_and_v1() {
        let root = temp_root("mp4meta");
        let v0 = root.join("v0.mp4");
        fs::write(
            &v0,
            synth_mp4(
                mvhd_payload(0, 1000, 12_345),
                tkhd_payload(0, 1920, 1080),
                4096,
            ),
        )
        .unwrap();
        assert_eq!(media_duration(&v0), 12.345);
        assert_eq!(parse_mp4_metadata(&v0).unwrap().size, Some((1920, 1080)));

        let v1 = root.join("v1.mp4");
        fs::write(
            &v1,
            synth_mp4(
                mvhd_payload(1, 600, 600 * 100_000),
                tkhd_payload(1, 3840, 2160),
                4096,
            ),
        )
        .unwrap();
        assert_eq!(media_duration(&v1), 100_000.0);
        assert_eq!(parse_mp4_metadata(&v1).unwrap().size, Some((3840, 2160)));

        // The old JSON shortcut must no longer be used to fake durations.
        let json = root.join("not-really.mp4");
        fs::write(&json, b"{\"duration_seconds\": 5.0}").unwrap();
        assert_eq!(media_duration(&json), 0.0);
        assert_eq!(parse_mp4_metadata(&json), None);
        // Truncated file (mdat claims more bytes than exist) returns no metadata.
        let trunc = root.join("trunc.mp4");
        let mut bytes = mp4_box(b"ftyp", b"isom\0\0\0\0isom");
        bytes.extend_from_slice(&(10_000_000u32).to_be_bytes());
        bytes.extend_from_slice(b"mdat");
        fs::write(&trunc, bytes).unwrap();
        assert_eq!(parse_mp4_metadata(&trunc), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn mp4_metadata_skips_media_data_without_reading_it() {
        // A 4 MiB mdat before moov: the walker must seek over it (it does not read the whole
        // file into memory) and still find duration/size after it.
        let root = temp_root("mp4big");
        let big = root.join("big.mp4");
        fs::write(
            &big,
            synth_mp4(
                mvhd_payload(0, 1000, 42_000),
                tkhd_payload(0, 1280, 720),
                4 * 1024 * 1024,
            ),
        )
        .unwrap();
        assert_eq!(media_duration(&big), 42.0);
        assert_eq!(parse_mp4_metadata(&big).unwrap().size, Some((1280, 720)));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_item_reloads_persisted_index_without_a_full_disk_rebuild() {
        let root = temp_root("finditem");
        let mut lib = Library::open(root.clone()).unwrap();
        let item = MediaItem {
            id: "clip-0001".into(),
            title: "a.mp4".into(),
            game: "Game".into(),
            slug: "game".into(),
            category: "Games".into(),
            kind: "clip".into(),
            file: "Captures/Games/game/a.mp4".into(),
            created_at: 1,
            created_label: String::new(),
            size_bytes: 1,
            duration_seconds: 3.0,
            width: 1,
            height: 1,
            favorite: false,
            exists: true,
        };
        lib.index.insert(item.id.clone(), item.clone());
        lib.persist_index().unwrap();
        // Simulate an in-memory miss (index cleared) while library.json still has the item.
        lib.index.clear();
        assert!(lib.find_item("clip-0001").is_some());
        // A file dropped on disk without being indexed is not discovered by find_item (that is
        // what the explicit rebuild_index is for), so a miss stays cheap.
        let dir = lib.captures_parent().join("Games").join("game");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("unindexed.mp4"), b"x").unwrap();
        assert!(lib.find_item("clip-9999").is_none());
        assert_eq!(lib.index.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn atomic_write_replaces_existing_file_without_leftover_files() {
        let root = temp_root("atomic");
        let target = root.join("settings.json");
        write_json(&target, &Settings::default()).unwrap();
        let s = Settings {
            max_clip_seconds: 17,
            ..Settings::default()
        };
        write_json(&target, &s).unwrap();
        let back: Settings = match read_json_checked(&target) {
            JsonRead::Found(v) => v,
            _ => panic!("settings unreadable"),
        };
        assert_eq!(back.max_clip_seconds, 17);
        let leftovers: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".tmp") || n.ends_with(".bak"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "atomic_write left temp/backup files: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn read_json_checked_distinguishes_missing_from_corrupt() {
        let root = temp_root("jsonread");
        let missing = root.join("missing.json");
        assert!(matches!(
            read_json_checked::<Settings>(&missing),
            JsonRead::Missing
        ));
        let bad = root.join("bad.json");
        fs::write(&bad, b"{ not json").unwrap();
        assert!(matches!(
            read_json_checked::<Settings>(&bad),
            JsonRead::Corrupt(_)
        ));
        let good = root.join("good.json");
        write_json(&good, &Settings::default()).unwrap();
        assert!(matches!(
            read_json_checked::<Settings>(&good),
            JsonRead::Found(_)
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_settings_keep_a_corrupt_copy_and_report_a_warning() {
        let root = temp_root("corrupt");
        let lib = Library::open(root.clone()).unwrap();
        let settings_path = lib.settings_path();
        drop(lib);
        fs::write(&settings_path, b"{ this is not valid json").unwrap();
        let lib = Library::open(root.clone()).unwrap();
        assert_eq!(
            lib.settings.max_clip_seconds,
            Settings::default().max_clip_seconds
        );
        assert!(
            root.join("settings.json.corrupt").exists(),
            "corrupt settings were not preserved"
        );
        assert_eq!(
            fs::read(root.join("settings.json.corrupt")).unwrap(),
            b"{ this is not valid json"
        );
        assert!(
            lib.load_warnings
                .iter()
                .any(|w| w.contains("Settings could not be read")),
            "no warning recorded: {:?}",
            lib.load_warnings
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_timestamp_handles_non_ascii_and_short_names() {
        // Multi-byte characters at the slice offsets used to panic (byte slicing mid-char).
        assert_eq!(parse_timestamp_ms("ゲーム動画クリップ.mp4"), None);
        assert_eq!(parse_timestamp_ms("🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮"), None);
        assert_eq!(
            parse_timestamp_ms("2026-12-18_10-30-00_clip"),
            parse_timestamp_ms("2026-12-18_10-30-00")
        );
        assert_eq!(parse_timestamp_ms("short"), None);
        assert_eq!(parse_timestamp_ms(""), None);
        assert!(parse_timestamp_ms("2026-12-18_10-30-00").is_some());
        // A multibyte character overlapping the fixed offsets must not panic either.
        assert_eq!(parse_timestamp_ms("2026-12-18_10-30-0é"), None);
        assert_eq!(parse_timestamp_ms("2026-12-1é_10-30-00"), None);
    }

    #[test]
    fn partial_recording_names_round_trip() {
        assert_eq!(partial_recording_name(1234), "partial_1234.mp4");
        assert_eq!(partial_recording_pid("partial_1234.mp4"), Some(1234));
        assert_eq!(partial_recording_pid("partial_.mp4"), None);
        assert_eq!(partial_recording_pid("partial_12a.mp4"), None);
        assert_eq!(partial_recording_pid("partial_12.mp4.bak"), None);
        assert_eq!(partial_recording_pid("clip.mp4"), None);
        assert_eq!(partial_recording_pid("partial.json"), None);
    }

    #[test]
    fn interrupted_recordings_are_recovered_or_kept_never_deleted() {
        let root = temp_root("recover");
        let lib = Library::open(root.clone()).unwrap();
        let temp = lib.temp_dir();
        fs::create_dir_all(&temp).unwrap();
        // A readable (finalized) recording left by a crashed process (pid 424242 is not ours).
        let good = temp.join(partial_recording_name(424242));
        fs::write(
            &good,
            synth_mp4(
                mvhd_payload(0, 1000, 9_500),
                tkhd_payload(0, 1280, 720),
                8192,
            ),
        )
        .unwrap();
        // An unfinalized recording (media data only, no moov) left by another dead process.
        let broken = temp.join(partial_recording_name(434343));
        let mut broken_bytes = Vec::new();
        broken_bytes.extend(mp4_box(b"ftyp", b"isom\0\0\0\0isom"));
        broken_bytes.extend(mp4_box(b"mdat", &vec![7u8; 8192]));
        fs::write(&broken, &broken_bytes).unwrap();
        // A tiny leftover is removed (nothing was recorded).
        let empty = temp.join(partial_recording_name(444444));
        fs::write(&empty, b"x").unwrap();
        // A file named with this process's pid is the live recording path: untouched.
        let own = temp.join(partial_recording_name(std::process::id()));
        fs::write(&own, &broken_bytes).unwrap();
        drop(lib);

        let lib = Library::open(root.clone()).unwrap();
        // The readable partial became a library clip.
        let recovered: Vec<&MediaItem> = lib
            .index
            .values()
            .filter(|i| i.game == "Recovered recording")
            .collect();
        assert_eq!(
            recovered.len(),
            1,
            "expected one recovered clip, got {}",
            recovered.len()
        );
        let item = recovered[0];
        assert_eq!(item.kind, "clip");
        assert_eq!(item.category, "Other");
        assert_eq!(item.slug, "recovered-recording");
        assert_eq!(
            item.file,
            format!("Captures/Other/recovered-recording/{}", item.title)
        );
        assert!(
            lib.working_dir.join(&item.file).exists(),
            "recovered file missing at {}",
            item.file
        );
        assert!((item.duration_seconds - 9.5).abs() < 1e-6);
        assert_eq!((item.width, item.height), (1280, 720));
        assert!(
            !good.exists(),
            "the partial file should have been moved into the library"
        );
        assert_eq!(
            fs::read(lib.working_dir.join(&item.file)).unwrap(),
            synth_mp4(
                mvhd_payload(0, 1000, 9_500),
                tkhd_payload(0, 1280, 720),
                8192
            )
        );
        // The unfinalized recording is kept in place and reported (not deleted).
        assert!(broken.exists(), "unfinalized partial recording was deleted");
        assert!(
            lib.load_warnings
                .iter()
                .any(|w| w.contains("interrupted recording") && w.contains("partial_434343.mp4")),
            "warnings: {:?}",
            lib.load_warnings
        );
        assert!(
            lib.load_warnings
                .iter()
                .any(|w| w.contains("Recovered an interrupted recording")),
            "warnings: {:?}",
            lib.load_warnings
        );
        // Tiny leftover removed; this process's file untouched.
        assert!(!empty.exists());
        assert!(own.exists());
        let _ = fs::remove_dir_all(&root);
    }
}
