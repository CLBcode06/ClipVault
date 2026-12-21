//! Per-mode capture settings (F8 replay clip vs F9 live recording), validated once so the
//! Settings UI, the recorder and the replay worker all agree on what a valid frame rate and
//! output size are.
//!
//! Design: a mode's frame rate is one string (`"24"`, `"30"`, `"60"`, `"120"`, `"144"`,
//! `"custom:<1..=512>"` or `"unlimited"`), and its resolution is one string (`"native"`,
//! `"720p"`, `"1080p"`, `"1440p"`, `"4K"`). Strings keep the settings file readable and
//! backward compatible; everything else uses the typed `FpsSetting` / `Resolution` values.
use crate::capture::Frame;
use crate::models::Settings;
#[cfg(test)]
use std::time::Duration;

pub const FPS_PRESETS: [u32; 5] = [24, 30, 60, 120, 144];
pub const CUSTOM_FPS_MIN: u32 = 1;
pub const CUSTOM_FPS_MAX: u32 = 512;
/// Replay buffer frame rate before v0.2.0. Kept as the migrated default for F8.
pub const LEGACY_REPLAY_FPS: u32 = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolutionPreset {
    P720,
    P1080,
    P1440,
    K4,
}

impl ResolutionPreset {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            ResolutionPreset::P720 => (1280, 720),
            ResolutionPreset::P1080 => (1920, 1080),
            ResolutionPreset::P1440 => (2560, 1440),
            ResolutionPreset::K4 => (3840, 2160),
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            ResolutionPreset::P720 => "720p",
            ResolutionPreset::P1080 => "1080p",
            ResolutionPreset::P1440 => "1440p",
            ResolutionPreset::K4 => "4K",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FpsSetting {
    Fixed(u32),
    /// Capture as fast as the capture system and encoder allow; no upper cap, no synthetic
    /// fixed frame rate. Timestamps come from the capture clock (wall-clock elapsed time).
    /// No longer offered in the UI (kept so legacy settings files still deserialize); the
    /// settings parser never produces it.
    #[allow(dead_code)]
    Unlimited,
}

impl FpsSetting {
    /// Nominal rate used only for planning (audio chunk sizes, UI copy); Unlimited has none.
    pub fn nominal(self) -> Option<u32> {
        match self {
            FpsSetting::Fixed(n) => Some(n),
            FpsSetting::Unlimited => None,
        }
    }
    /// Capture pacing period for a fixed rate. Unlimited returns `None` (run back to back,
    /// waiting only for the capture source to deliver a new frame). Used by unit tests: the
    /// recorder itself paces with its own deadline timer, and Unlimited simply skips pacing.
    #[cfg(test)]
    pub fn interval(self) -> Option<Duration> {
        self.nominal()
            .map(|n| Duration::from_secs_f64(1.0 / n.max(1) as f64))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Native,
    Preset(ResolutionPreset),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitrateMode {
    /// Use the recommended bitrate for the mode's resolution and frame rate.
    Recommended,
    /// Use the user's own `bitrate_mbps` (× quality factor).
    Custom,
}

impl BitrateMode {
    pub fn key(self) -> &'static str {
        match self {
            BitrateMode::Recommended => "recommended",
            BitrateMode::Custom => "custom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scaling {
    /// Legacy setting value retained for backward-compatible settings deserialization.
    Native,
    /// Legacy setting value retained for backward-compatible settings deserialization.
    Fit,
}

impl Scaling {
    pub fn key(self) -> &'static str {
        match self {
            Scaling::Native => "native",
            Scaling::Fit => "fit",
        }
    }
}

/// How the Settings UI interprets the entered custom frame rate. It treats an empty or
/// out-of-range value as an error instead of clamping, so pressing "Use" on 0 or 513 is
/// rejected with a message and the current setting is kept.
pub fn validate_custom_fps(text: &str) -> std::result::Result<u32, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("Enter a whole number between 1 and 512".into());
    }
    if !t.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("'{t}' is not a whole number (1 to 512)"));
    }
    match t.parse::<u32>() {
        Ok(n) if (CUSTOM_FPS_MIN..=CUSTOM_FPS_MAX).contains(&n) => Ok(n),
        _ => Err(format!("Frame rate must be between 1 and 512 (got {t})")),
    }
}

/// Short label for a frame-rate setting (for summaries and warnings).
pub fn fps_label(fps: FpsSetting) -> String {
    match fps {
        FpsSetting::Fixed(n) => format!("{n} fps"),
        FpsSetting::Unlimited => "Unlimited fps".into(),
    }
}

/// Short label for a resolution setting.
pub fn resolution_label(res: Resolution) -> String {
    match res {
        Resolution::Native => "native".into(),
        Resolution::Preset(p) => p.key().into(),
    }
}

/// Parse a stored frame-rate string. Missing, empty or invalid values fall back to `default`.
pub fn parse_fps(text: &str, default: u32) -> FpsSetting {
    let t = text.trim().to_ascii_lowercase();
    // "Unlimited" is no longer offered; any legacy value falls back to the default.
    if t == "unlimited" {
        return FpsSetting::Fixed(default);
    }
    if let Some(rest) = t.strip_prefix("custom:") {
        if let Ok(n) = rest.trim().parse::<u32>() {
            if (CUSTOM_FPS_MIN..=CUSTOM_FPS_MAX).contains(&n) {
                return FpsSetting::Fixed(n);
            }
        }
        return FpsSetting::Fixed(default);
    }
    if let Ok(n) = t.parse::<u32>() {
        if FPS_PRESETS.contains(&n) {
            return FpsSetting::Fixed(n);
        }
        // A plain number outside the presets is treated like a custom value if it is in range.
        if (CUSTOM_FPS_MIN..=CUSTOM_FPS_MAX).contains(&n) {
            return FpsSetting::Fixed(n);
        }
    }
    FpsSetting::Fixed(default)
}

/// Format a frame rate as stored in settings.json.
pub fn fps_to_string(fps: FpsSetting) -> String {
    match fps {
        FpsSetting::Fixed(n) if FPS_PRESETS.contains(&n) => n.to_string(),
        FpsSetting::Fixed(n) => format!("custom:{n}"),
        // No longer offered in the UI; never round-trips back to a settings file.
        FpsSetting::Unlimited => "60".into(),
    }
}

/// Parse a stored resolution string. Missing, empty or invalid values fall back to native.
pub fn parse_resolution(text: &str) -> Resolution {
    match text.trim().to_ascii_lowercase().as_str() {
        "720p" => Resolution::Preset(ResolutionPreset::P720),
        "1080p" => Resolution::Preset(ResolutionPreset::P1080),
        "1440p" => Resolution::Preset(ResolutionPreset::P1440),
        "4k" => Resolution::Preset(ResolutionPreset::K4),
        // "native", empty and anything invalid: keep the native capture size.
        _ => Resolution::Native,
    }
}

pub fn resolution_to_string(res: Resolution) -> String {
    match res {
        Resolution::Native => "native".into(),
        Resolution::Preset(p) => p.key().to_string(),
    }
}

pub fn parse_bitrate_mode(text: &str) -> BitrateMode {
    match text.trim().to_ascii_lowercase().as_str() {
        "custom" => BitrateMode::Custom,
        _ => BitrateMode::Recommended,
    }
}

pub fn parse_scaling(text: &str) -> Scaling {
    match text.trim().to_ascii_lowercase().as_str() {
        "fit" => Scaling::Fit,
        _ => Scaling::Native,
    }
}

/// One mode's validated capture configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeConfig {
    pub fps: FpsSetting,
    pub resolution: Resolution,
    pub scaling: Scaling,
    pub bitrate_mode: BitrateMode,
    /// The user's own bitrate (Mbps) when `bitrate_mode == Custom`.
    pub custom_bitrate_mbps: u32,
}

/// Default frame rates for a missing or invalid value: F8 keeps the legacy 15 fps replay rate,
/// F9 defaults to 60 fps. Resolution defaults to native for both.
impl Settings {
    pub fn replay_mode_defaults() -> u32 {
        LEGACY_REPLAY_FPS
    }
    pub fn record_mode_defaults() -> u32 {
        60
    }

    /// Validated F8 replay-clip mode. Section 2/3 migration: a settings.json without a schema
    /// version (pre-v0.2.0) has no replay resolution/fps fields, so it gets the legacy 15 fps
    /// replay default at native resolution (the previous fixed behaviour) while F9 keeps the
    /// old `fps` value at native resolution.
    pub fn replay_mode(&self) -> ModeConfig {
        let d = Self::replay_mode_defaults();
        ModeConfig {
            fps: parse_fps(&self.replay_fps, d),
            resolution: parse_resolution(&self.replay_resolution),
            scaling: parse_scaling(&self.resolution_scaling),
            bitrate_mode: parse_bitrate_mode(&self.bitrate_mode),
            custom_bitrate_mbps: self.bitrate_mbps.clamp(2, 200),
        }
    }

    /// Validated F9 live-recording mode. For a migrated pre-v0.2.0 file `record_fps` is empty,
    /// which resolves to `self.fps` (the old single frame-rate setting).
    pub fn record_mode(&self) -> ModeConfig {
        let d = Self::record_mode_defaults();
        let fps_text = if self.record_fps.trim().is_empty() {
            self.fps.to_string()
        } else {
            self.record_fps.clone()
        };
        ModeConfig {
            fps: parse_fps(&fps_text, d),
            resolution: parse_resolution(&self.record_resolution),
            scaling: parse_scaling(&self.resolution_scaling),
            bitrate_mode: parse_bitrate_mode(&self.bitrate_mode),
            custom_bitrate_mbps: self.bitrate_mbps.clamp(2, 200),
        }
    }
}

/// Recommended encoder bitrate (Mbps) for a resolution at a frame rate. `fps == None` means
/// Unlimited, estimated at 60 fps. The rule is a simple bits-per-pixel target (0.10 bit per
/// pixel per frame, i.e. 1080p60 ≈ 12 Mbps, 1080p30 ≈ 6 Mbps, 4K60 ≈ 50 Mbps), rounded to the
/// nearest Mbps and clamped to 2..200 Mbps.
pub fn recommended_bitrate_mbps(res: Resolution, fps: FpsSetting) -> u32 {
    let (w, h) = match res {
        Resolution::Native => (1920, 1080),
        Resolution::Preset(p) => p.dimensions(),
    };
    let rate = fps.nominal().unwrap_or(60) as f64;
    let mbps = (w as f64 * h as f64 * rate * 0.10) / 1_000_000.0;
    (mbps.round() as u32).clamp(2, 200)
}

/// Warnings shown in amber under the bitrate control for a custom bitrate. Empty means the
/// value is within the recommended range (half to double the recommendation).
pub fn custom_bitrate_warnings(res: Resolution, fps: FpsSetting, mbps: u32) -> Vec<String> {
    let rec = recommended_bitrate_mbps(res, fps);
    let mut out = Vec::new();
    if mbps + 1 < rec / 2 {
        out.push(format!(
            "{mbps} Mbps is well below the recommended {rec} Mbps for this resolution and frame rate - the clip will look soft and blocky in motion."
        ));
    } else if mbps > rec.saturating_mul(2) {
        out.push(format!(
            "{mbps} Mbps is well above the recommended {rec} Mbps for this resolution and frame rate - this mostly wastes disk space and encoder time."
        ));
    }
    out
}

/// Output video size for a mode. A resolution preset always selects that exact output
/// size and fits the source into it with letterboxing; Native preserves the source dimensions.
/// NV12/H.264 require even dimensions, so odd native sizes are padded up by one pixel rather
/// than cropped. H.264 frame cropping is represented in the bitstream/container.
pub fn output_size(source_w: u32, source_h: u32, mode: &ModeConfig) -> (u32, u32) {
    let (w, h) = match mode.resolution {
        Resolution::Preset(p) => p.dimensions(),
        Resolution::Native => (source_w, source_h),
    };
    align_even(w, h)
}

/// A preset always applies, independent of the legacy scaling preference. Native does not scale.
pub fn frame_output(source_w: u32, source_h: u32, mode: &ModeConfig) -> Option<(u32, u32)> {
    if mode.resolution != Resolution::Native {
        Some(output_size(source_w, source_h, mode))
    } else {
        let (w, h) = output_size(source_w, source_h, mode);
        ((w, h) != (source_w, source_h)).then_some((w, h))
    }
}

/// NV12 encoders require even dimensions. Pad odd dimensions instead of cropping image pixels.
pub fn align_even(w: u32, h: u32) -> (u32, u32) {
    let w = w.max(2);
    let h = h.max(2);
    (w.saturating_add(w % 2), h.saturating_add(h % 2))
}

/// Where the source frame is placed inside the output frame, in output pixels: the scaled
/// content rectangle `(x, y, w, h)`; the rest is filled with black. Preserves the source aspect
/// ratio exactly (no stretching, no cropping): scale = min(out_w/src_w, out_h/src_h).
pub fn fit_rect(src_w: u32, src_h: u32, out_w: u32, out_h: u32) -> (u32, u32, u32, u32) {
    let sw = src_w.max(1) as f64;
    let sh = src_h.max(1) as f64;
    let scale = (out_w as f64 / sw).min(out_h as f64 / sh);
    let cw = ((sw * scale).round() as u32).clamp(2, out_w) & !1;
    let ch = ((sh * scale).round() as u32).clamp(2, out_h) & !1;
    let x = ((out_w - cw) / 2) & !1;
    let y = ((out_h - ch) / 2) & !1;
    (x, y, cw, ch)
}

/// Convert a BGRA frame (any size, any stride) into a tightly packed BGRA frame of exactly
/// `out_w x out_h`. Native copies pixels 1:1 and pads with black; a resolution preset fits the
/// source into the output frame preserving aspect ratio with black bars. Pure so the
/// scaling/aspect logic can be unit-tested on any machine.
pub fn render_frame(frame: &Frame, cfg: &ModeConfig, out_w: u32, out_h: u32) -> Frame {
    let (ow, oh) = (out_w.max(2) & !1, out_h.max(2) & !1);
    let mut out = vec![0u8; ow as usize * oh as usize * 4];
    let (dx, dy, dw, dh) = if cfg.resolution != Resolution::Native {
        fit_rect(frame.width, frame.height, ow, oh)
    } else {
        (0, 0, frame.width.min(ow), frame.height.min(oh))
    };
    if cfg.resolution == Resolution::Native {
        // Native copy (crop/pad when the sizes differ): row by row, no interpolation.
        for y in 0..dh as usize {
            let src = &frame.bgra[y * frame.stride..y * frame.stride + dw as usize * 4];
            out[y * ow as usize * 4..y * ow as usize * 4 + dw as usize * 4].copy_from_slice(src);
        }
    } else {
        // Pixel interpolation does not need f64 precision. f32 arithmetic avoids the
        // substantially more expensive per-channel f64 operations in this full-frame loop.
        let sw = frame.width.max(1) as f32;
        let sh = frame.height.max(1) as f32;
        let sx = sw / dw.max(1) as f32;
        let sy = sh / dh.max(1) as f32;
        // Precompute source coordinates once per output row/column rather than doing
        // floor/clamp/coordinate arithmetic for every output pixel. The maps are tiny compared
        // with the frame buffer and particularly reduce CPU work at 1440p/4K.
        let x_map: Vec<(usize, usize, f32)> = (0..dw)
            .map(|ox| {
                let fx =
                    ((ox as f32 + 0.5) * sx - 0.5).clamp(0.0, frame.width.saturating_sub(1) as f32);
                let x0 = fx.floor() as usize;
                (
                    x0,
                    (x0 + 1).min(frame.width.saturating_sub(1) as usize),
                    fx - x0 as f32,
                )
            })
            .collect();
        let y_map: Vec<(usize, usize, f32)> = (0..dh)
            .map(|oy| {
                let fy = ((oy as f32 + 0.5) * sy - 0.5)
                    .clamp(0.0, frame.height.saturating_sub(1) as f32);
                let y0 = fy.floor() as usize;
                (
                    y0,
                    (y0 + 1).min(frame.height.saturating_sub(1) as usize),
                    fy - y0 as f32,
                )
            })
            .collect();
        for (oy, &(y0, y1, ty)) in y_map.iter().enumerate() {
            for (ox, &(x0, x1, tx)) in x_map.iter().enumerate() {
                let dst = ((dy as usize + oy) * ow as usize + (dx as usize + ox)) * 4;
                for c in 0..4 {
                    let p00 = frame.bgra[y0 * frame.stride + x0 * 4 + c] as f32;
                    let p10 = frame.bgra[y0 * frame.stride + x1 * 4 + c] as f32;
                    let p01 = frame.bgra[y1 * frame.stride + x0 * 4 + c] as f32;
                    let p11 = frame.bgra[y1 * frame.stride + x1 * 4 + c] as f32;
                    let top = p00 + (p10 - p00) * tx;
                    let bot = p01 + (p11 - p01) * tx;
                    out[dst + c] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    Frame {
        width: ow,
        height: oh,
        bgra: out,
        stride: ow as usize * 4,
    }
}

/// Duration the replay buffer actually holds given the adaptive/selected payload budget and the
/// mode's resolution and frame rate. Used for the warning shown in Settings. Returns the number
/// of seconds that are expected to fit (never more than the configured clip length).
pub fn expected_replay_seconds(
    configured_seconds: f64,
    mode: &ModeConfig,
    source: (u32, u32),
    budget_bytes: usize,
    bytes_per_frame_estimate: usize,
) -> f64 {
    let (w, h) = output_size(source.0, source.1, mode);
    let scale = (w as f64 * h as f64) / (1920.0 * 1080.0);
    let frame_bytes = (bytes_per_frame_estimate as f64 * scale).max(16_000.0);
    let fps = mode.fps.nominal().unwrap_or(60) as f64;
    let per_frame = frame_bytes + 48_000.0 * 2.0 * 2.0 / fps;
    let fit = (budget_bytes as f64 / per_frame / fps).floor();
    configured_seconds.min(fit).max(0.0)
}

/// Amber warning text for the replay (F8) mode when the configured clip length cannot fit the
/// payload budget at the chosen resolution/frame rate. `None` when the full length fits.
pub fn replay_budget_warning(
    configured_seconds: f64,
    mode: &ModeConfig,
    source: (u32, u32),
    budget_bytes: usize,
) -> Option<String> {
    replay_budget_warning_for_path(configured_seconds, mode, source, budget_bytes, None)
}

/// Replay-window warning using the active ring's storage model. Some(bps) means the
/// continuous encoded H.264 ring is active; None uses the JPEG + PCM estimate.
pub fn replay_budget_warning_for_path(
    configured_seconds: f64,
    mode: &ModeConfig,
    source: (u32, u32),
    budget_bytes: usize,
    encoded_bitrate_bps: Option<u32>,
) -> Option<String> {
    let est = if let Some(bps) = encoded_bitrate_bps {
        // Encoded video plus the 192 kbps AAC track; budget is payload bytes, not process RAM.
        let bytes_per_second = (bps as f64 + 192_000.0) / 8.0;
        (budget_bytes as f64 / bytes_per_second).min(configured_seconds)
    } else {
        // Conservative high-entropy JPEG estimate. This is only for the JPEG + PCM path.
        expected_replay_seconds(configured_seconds, mode, source, budget_bytes, 373_000)
    };
    if est + 0.5 >= configured_seconds {
        return None;
    }
    let what = match mode.fps {
        FpsSetting::Unlimited => "Unlimited fps".to_string(),
        FpsSetting::Fixed(n) => format!("{n} fps"),
    };
    let res = match mode.resolution {
        Resolution::Native => "native resolution".to_string(),
        Resolution::Preset(p) => format!("{} ({}x{})", p.key(), p.dimensions().0, p.dimensions().1),
    };
    let budget_label = if budget_bytes >= 1024 * 1024 * 1024 {
        format!(
            "{:.1} GiB",
            budget_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
        )
    } else {
        format!("{} MiB", (budget_bytes / (1024 * 1024)).max(1))
    };
    let path_label = encoded_bitrate_bps
        .map(|bps| format!("encoded H.264 at {:.1} Mbps", bps as f64 / 1_000_000.0))
        .unwrap_or_else(|| "high-detail JPEG + PCM".to_string());
    Some(format!(
        "At {res} and {what}, the {budget_label} replay payload budget holds roughly {:.0}s of {path_label}, shorter than the {}s clip length - the oldest footage is dropped first, so F8 may save less than {}s. Lower the resolution or frame rate for F8 to keep the full length.",
        est, configured_seconds as u32, configured_seconds as u32
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(fps: &str, res: &str, scaling: &str) -> ModeConfig {
        ModeConfig {
            fps: parse_fps(fps, 30),
            resolution: parse_resolution(res),
            scaling: parse_scaling(scaling),
            bitrate_mode: BitrateMode::Recommended,
            custom_bitrate_mbps: 12,
        }
    }

    #[test]
    fn fps_presets_and_custom_boundaries() {
        for p in FPS_PRESETS {
            assert_eq!(parse_fps(&p.to_string(), 30), FpsSetting::Fixed(p));
        }
        assert_eq!(parse_fps("custom:1", 30), FpsSetting::Fixed(1));
        assert_eq!(parse_fps("custom:512", 30), FpsSetting::Fixed(512));
        assert_eq!(parse_fps("custom:0", 30), FpsSetting::Fixed(30));
        assert_eq!(parse_fps("custom:513", 30), FpsSetting::Fixed(30));
        assert_eq!(parse_fps("custom:abc", 30), FpsSetting::Fixed(30));
        // Unlimited is no longer offered: a legacy value falls back to the default.
        assert_eq!(parse_fps("unlimited", 30), FpsSetting::Fixed(30));
        assert_eq!(parse_fps("", 30), FpsSetting::Fixed(30));
        assert_eq!(parse_fps("bogus", 30), FpsSetting::Fixed(30));
        // UI validation rejects 0, 513 and non-numeric, accepts 1 and 512.
        assert!(validate_custom_fps("0").is_err());
        assert!(validate_custom_fps("513").is_err());
        assert!(validate_custom_fps("abc").is_err());
        assert!(validate_custom_fps("").is_err());
        assert_eq!(validate_custom_fps("1"), Ok(1));
        assert_eq!(validate_custom_fps("512"), Ok(512));
        assert_eq!(validate_custom_fps(" 144 "), Ok(144));
    }

    #[test]
    fn fps_strings_round_trip() {
        for f in [
            FpsSetting::Fixed(24),
            FpsSetting::Fixed(60),
            FpsSetting::Fixed(144),
            FpsSetting::Fixed(1),
            FpsSetting::Fixed(512),
            FpsSetting::Fixed(75),
        ] {
            let s = fps_to_string(f);
            assert_eq!(parse_fps(&s, 30), f, "round trip {s}");
        }
        assert_eq!(fps_to_string(FpsSetting::Fixed(30)), "30");
        assert_eq!(fps_to_string(FpsSetting::Fixed(33)), "custom:33");
        // The removed option never round-trips back into a settings file.
        assert_eq!(fps_to_string(FpsSetting::Unlimited), "60");
        assert_eq!(parse_fps("unlimited", 30), FpsSetting::Fixed(30));
    }

    #[test]
    fn resolution_presets_have_expected_dimensions() {
        assert_eq!(ResolutionPreset::P720.dimensions(), (1280, 720));
        assert_eq!(ResolutionPreset::P1080.dimensions(), (1920, 1080));
        assert_eq!(ResolutionPreset::P1440.dimensions(), (2560, 1440));
        assert_eq!(ResolutionPreset::K4.dimensions(), (3840, 2160));
        assert_eq!(
            parse_resolution("720p"),
            Resolution::Preset(ResolutionPreset::P720)
        );
        assert_eq!(
            parse_resolution("4k"),
            Resolution::Preset(ResolutionPreset::K4)
        );
        assert_eq!(parse_resolution("native"), Resolution::Native);
        assert_eq!(parse_resolution("nonsense"), Resolution::Native);
        assert_eq!(
            resolution_to_string(Resolution::Preset(ResolutionPreset::P1440)),
            "1440p"
        );
    }

    #[test]
    fn unlimited_has_no_fixed_interval() {
        assert_eq!(FpsSetting::Unlimited.nominal(), None);
        assert_eq!(FpsSetting::Unlimited.interval(), None);
        assert_eq!(
            FpsSetting::Fixed(30).interval(),
            Some(Duration::from_secs_f64(1.0 / 30.0))
        );
        assert_eq!(FpsSetting::Unlimited, FpsSetting::Unlimited);
    }

    #[test]
    fn output_size_preserves_exact_presets_and_native_dimensions() {
        let m = mode("30", "native", "native");
        assert_eq!(output_size(1921, 1081, &m), (1922, 1082));
        assert_eq!(output_size(1366, 768, &m), (1366, 768));
        let m = mode("30", "1080p", "native");
        assert_eq!(output_size(3000, 2000, &m), (1920, 1080));
        let m = mode("30", "720p", "fit");
        assert_eq!(output_size(3000, 2000, &m), (1280, 720));
        let m = mode("30", "1080p", "fit");
        assert_eq!(output_size(3000, 2000, &m), (1920, 1080));
        let m = mode("30", "1440p", "native");
        assert_eq!(output_size(640, 480, &m), (2560, 1440));
        let m = mode("30", "4K", "native");
        assert_eq!(output_size(640, 480, &m), (3840, 2160));
        let m = mode("30", "native", "fit");
        assert_eq!(output_size(1920, 1080, &m), (1920, 1080));
    }

    #[test]
    fn frame_output_applies_presets_independent_of_legacy_scaling_setting() {
        assert_eq!(
            frame_output(1920, 1080, &mode("30", "1080p", "native")),
            Some((1920, 1080))
        );
        assert_eq!(frame_output(1920, 1080, &mode("30", "native", "fit")), None);
        assert_eq!(
            frame_output(1920, 1080, &mode("30", "720p", "native")),
            Some((1280, 720))
        );
        assert_eq!(
            frame_output(2560, 1440, &mode("30", "1080p", "fit")),
            Some((1920, 1080))
        );
    }

    #[test]
    fn fit_rect_preserves_aspect_ratio_for_common_and_odd_sizes() {
        // 16:9 into 16:9 fills the frame.
        assert_eq!(fit_rect(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
        // 16:10 (1.6) into 16:9 (1.78) is pillarboxed left/right.
        let (x, y, w, h) = fit_rect(1920, 1200, 1920, 1080);
        assert_eq!((y, h), (0, 1080));
        assert_eq!(x * 2 + w, 1920);
        assert!(((w as f64 / h as f64) - 1.6).abs() < 0.01);
        // 21:9 (2.37) into 16:9 is letterboxed top/bottom.
        let (x, y, w, h) = fit_rect(2560, 1080, 1920, 1080);
        assert_eq!((x, w), (0, 1920));
        assert!(h < 900 && h % 2 == 0 && y > 0);
        assert!(y * 2 + h == 1080 || y * 2 + h == 1078);
        // 4:3 into 16:9 pillarboxes left/right.
        let (x, y, w, h) = fit_rect(1600, 1200, 1920, 1080);
        assert_eq!((y, h), (0, 1080));
        assert!(x > 0 && w < 1920 && x % 2 == 0 && w % 2 == 0);
        assert!(((w as f64 / h as f64) - (1600.0 / 1200.0)).abs() < 0.01);
        // Odd source sizes never produce odd output rects and never exceed the frame.
        let (x, y, w, h) = fit_rect(1367, 769, 1920, 1080);
        assert_eq!((w % 2, h % 2), (0, 0));
        assert!(x + w <= 1920 && y + h <= 1080);
        // Small 16:9 source into 1080p upscales to fill the frame; 4:3 keeps its ratio with bars.
        let (_, _, w, h) = fit_rect(640, 360, 1920, 1080);
        assert_eq!((w, h), (1920, 1080));
        let (_, _, w, h) = fit_rect(640, 480, 1920, 1080);
        assert_eq!((w, h), (1440, 1080));
        // Every result stays inside the output frame.
        for (sw, sh, ow, oh) in [
            (1920, 1080, 1280, 720),
            (2560, 1440, 3840, 2160),
            (1000, 1001, 1920, 1080),
        ] {
            let (x, y, w, h) = fit_rect(sw, sh, ow, oh);
            assert!(x + w <= ow && y + h <= oh, "{sw}x{sh} into {ow}x{oh}");
        }
    }

    #[test]
    fn render_native_keeps_native_content_without_scaling() {
        // Keep native size: a 4x2 frame in a 1920x1072 output is copied 1:1 at the top-left,
        // the rest is black; the resolution preset ("1080p") is ignored by Scaling::Native.
        let src = Frame {
            width: 4,
            height: 2,
            bgra: vec![255u8; 4 * 2 * 4],
            stride: 16,
        };
        let cfg = mode("30", "native", "native");
        let out = render_frame(&src, &cfg, 1920, 1080);
        assert_eq!((out.width, out.height), (1920, 1080));
        assert_eq!(&out.bgra[..4], &[255, 255, 255, 255]);
        // Row 0 pixel 4 is black (no scaling), row 1 starts at 1920*4 bytes and is copied too.
        assert_eq!(&out.bgra[16..20], &[0, 0, 0, 0]);
        assert_eq!(&out.bgra[1920 * 4..1920 * 4 + 4], &[255, 255, 255, 255]);
        assert_eq!(&out.bgra[out.bgra.len() - 4..], &[0, 0, 0, 0]);
        // Native with the same aligned size is a straight copy of the frame.
        let src = Frame {
            width: 16,
            height: 16,
            bgra: vec![7u8; 16 * 16 * 4],
            stride: 64,
        };
        let out = render_frame(&src, &cfg, 16, 16);
        assert!(out.bgra.iter().all(|&v| v == 7));
    }

    #[test]
    fn render_fit_letterboxes_with_black_bars() {
        // 2:1 source into a 1:1 output is letterboxed top/bottom; center is the source colour.
        let src = Frame {
            width: 4,
            height: 2,
            bgra: vec![200u8; 4 * 2 * 4],
            stride: 16,
        };
        let cfg = mode("30", "1080p", "fit");
        let out = render_frame(&src, &cfg, 16, 16);
        assert_eq!((out.width, out.height), (16, 16));
        assert_eq!(&out.bgra[..4], &[0, 0, 0, 0], "top bar is black");
        let mid = (8 * 16 + 8) * 4;
        assert_eq!(out.bgra[mid], 200, "center is source");
        let bottom = (15 * 16 + 8) * 4;
        assert_eq!(
            &out.bgra[bottom..bottom + 4],
            &[0, 0, 0, 0],
            "bottom bar is black"
        );
        // 1:1 source into 16x16 fills the frame without bars; into 16x8 it is pillarboxed.
        let src = Frame {
            width: 2,
            height: 2,
            bgra: vec![50u8; 2 * 2 * 4],
            stride: 8,
        };
        let out = render_frame(&src, &cfg, 16, 8);
        assert_eq!(out.bgra[..4], [0, 0, 0, 0], "left bar");
        let mid = (4 * 16 + 8) * 4;
        assert_eq!(out.bgra[mid], 50);
        let right = (4 * 16 + 15) * 4;
        assert_eq!(out.bgra[right], 0, "right bar");
    }

    #[test]
    fn recommended_bitrate_scales_with_resolution_and_fps() {
        let b = |r, f| recommended_bitrate_mbps(r, f);
        assert_eq!(
            b(
                Resolution::Preset(ResolutionPreset::P1080),
                FpsSetting::Fixed(60)
            ),
            12
        );
        assert_eq!(
            b(
                Resolution::Preset(ResolutionPreset::P1080),
                FpsSetting::Fixed(30)
            ),
            6
        );
        assert_eq!(
            b(
                Resolution::Preset(ResolutionPreset::P720),
                FpsSetting::Fixed(30)
            ),
            3
        );
        assert_eq!(
            b(
                Resolution::Preset(ResolutionPreset::P1080),
                FpsSetting::Fixed(120)
            ),
            25
        );
        assert_eq!(
            b(
                Resolution::Preset(ResolutionPreset::P1440),
                FpsSetting::Fixed(144)
            ),
            53
        );
        assert_eq!(
            b(
                Resolution::Preset(ResolutionPreset::K4),
                FpsSetting::Fixed(60)
            ),
            50
        );
        assert_eq!(b(Resolution::Native, FpsSetting::Unlimited), 12);
        assert_eq!(
            b(
                Resolution::Preset(ResolutionPreset::K4),
                FpsSetting::Fixed(512)
            ),
            200
        );
    }

    #[test]
    fn custom_bitrate_warns_only_outside_double_or_half_the_recommendation() {
        let res = Resolution::Preset(ResolutionPreset::P1080);
        let fps = FpsSetting::Fixed(60); // recommended 12
        assert!(custom_bitrate_warnings(res, fps, 8).is_empty());
        assert!(custom_bitrate_warnings(res, fps, 24).is_empty());
        assert!(!custom_bitrate_warnings(res, fps, 3).is_empty());
        assert!(!custom_bitrate_warnings(res, fps, 40).is_empty());
        assert!(custom_bitrate_warnings(res, fps, 3)[0].contains("below the recommended 12 Mbps"));
        assert!(custom_bitrate_warnings(res, fps, 40)[0].contains("above the recommended 12 Mbps"));
    }

    #[test]
    fn encoded_replay_warning_uses_encoded_bitrate_instead_of_jpeg_estimate() {
        let budget = 96 * 1024 * 1024;
        let low = mode("15", "native", "native");
        assert!(replay_budget_warning_for_path(
            30.0,
            &low,
            (1920, 1080),
            budget,
            Some(12_000_000),
        )
        .is_none());
        let warning = replay_budget_warning_for_path(
            30.0,
            &low,
            (1920, 1080),
            budget,
            Some(40_000_000),
        )
        .unwrap();
        assert!(warning.contains("encoded H.264"));
    }

    #[test]
    fn replay_budget_warning_only_when_window_is_shorter() {
        let budget = 96 * 1024 * 1024;
        // High-detail estimate ~373 KB/frame at 1080p: 15 fps for 30 s (450 frames) needs
        // ~168 MB, more than 96 MiB, so the warning appears; 720p at 15 fps fits ~37 s.
        let low = mode("15", "native", "native");
        let small = mode("15", "720p", "fit");
        assert!(replay_budget_warning(30.0, &small, (1920, 1080), budget).is_none());
        assert!(replay_budget_warning(30.0, &low, (1920, 1080), budget).is_some());
        assert!(replay_budget_warning(10.0, &low, (1920, 1080), budget).is_none());
        let high = mode("144", "4K", "fit");
        let w = replay_budget_warning(30.0, &high, (1920, 1080), budget).expect("warning");
        assert!(w.contains("4K") && w.contains("144 fps") && w.contains("96 MiB"));
        let w512 =
            replay_budget_warning(30.0, &high, (1920, 1080), 512 * 1024 * 1024).expect("warning");
        assert!(w512.contains("512 MiB"));
    }

    #[test]
    fn config_serialization_round_trip_and_old_file_migration() {
        let s = Settings {
            replay_fps: "120".into(),
            record_fps: "60".into(),
            replay_resolution: "720p".into(),
            record_resolution: "1440p".into(),
            resolution_scaling: "fit".into(),
            bitrate_mode: "custom".into(),
            bitrate_mbps: 7,
            ..Settings::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"schema_version\":4"));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.replay_fps, "120");
        assert_eq!(back.record_fps, "60");
        assert_eq!(back.replay_resolution, "720p");
        assert_eq!(back.record_resolution, "1440p");
        assert_eq!(back.resolution_scaling, "fit");
        assert_eq!(back.bitrate_mode, "custom");
        assert_eq!(back.schema_version, 4);
        // Independence: changing F8 does not change F9 and vice versa.
        let mut only_f8 = back.clone();
        only_f8.replay_fps = "30".into();
        only_f8.replay_resolution = "4K".into();
        let m9 = only_f8.sanitized().record_mode();
        assert_eq!(m9.fps, FpsSetting::Fixed(60));
        assert_eq!(m9.resolution, Resolution::Preset(ResolutionPreset::P1440));
        let mut only_f9 = back.clone();
        only_f9.record_fps = "24".into();
        only_f9.record_resolution = "720p".into();
        let m8 = only_f9.sanitized().replay_mode();
        assert_eq!(m8.fps, FpsSetting::Fixed(120));
        assert_eq!(m8.resolution, Resolution::Preset(ResolutionPreset::P720));

        // Old v0.1.x settings.json: no schema_version, no per-mode fields.
        let old = r#"{"fps":120,"bitrate_mbps":12,"max_clip_seconds":30}"#;
        let parsed: Settings = serde_json::from_str(old).unwrap();
        let parsed = parsed.sanitized();
        assert_eq!(parsed.schema_version, 4);
        assert_eq!(
            parsed.record_mode().fps,
            FpsSetting::Fixed(120),
            "F9 keeps the old fps"
        );
        assert_eq!(
            parsed.replay_mode().fps,
            FpsSetting::Fixed(15),
            "F8 keeps the legacy 15 fps"
        );
        assert_eq!(parsed.record_mode().resolution, Resolution::Native);
        assert_eq!(parsed.replay_mode().resolution, Resolution::Native);
        assert_eq!(parsed.replay_mode().scaling, Scaling::Native);
        assert_eq!(parsed.replay_mode().bitrate_mode, BitrateMode::Custom);
        assert_eq!(parsed.bitrate_mbps, 12, "the old bitrate stays in effect");
        assert_eq!(parsed.max_clip_seconds, 30);

        // Missing and invalid fields get safe defaults, unrelated settings untouched.
        let bad = r#"{"schema_version":2,"record_fps":"custom:9999","replay_fps":"nope","replay_resolution":"8k","resolution_scaling":"weird","bitrate_mode":"x","bitrate_mbps":100000,"max_clip_seconds":42}"#;
        let p: Settings = serde_json::from_str(bad).unwrap();
        let p = p.sanitized();
        assert_eq!(p.max_clip_seconds, 42);
        assert_eq!(p.record_mode().fps, FpsSetting::Fixed(60));
        assert_eq!(p.replay_mode().fps, FpsSetting::Fixed(15));
        assert_eq!(p.replay_mode().resolution, Resolution::Native);
        assert_eq!(p.replay_mode().scaling, Scaling::Native);
        assert_eq!(p.bitrate_mode, "recommended");
        assert_eq!(p.bitrate_mbps, 200);
        assert_eq!(p.record_mode().bitrate_mode, BitrateMode::Recommended);
    }
}
