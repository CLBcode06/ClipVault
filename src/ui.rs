#![allow(non_snake_case)]
//! ClipVault's native desktop interface.
//! Owner-drawn with GDI into a double-buffered window: instant startup, no WebView runtime,
//! and a consistent dark game-capture dashboard.
use crate::engine::Engine;
use crate::models::{MediaItem, Settings, Snapshot};
use crate::winrt;
use anyhow::Result;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS,
    DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetTextExtentPoint32W,
    InvalidateRect, ReleaseDC, ScreenToClient, SelectObject, SetBkMode, SetStretchBltMode,
    SetTextColor, StretchDIBits, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    CLIP_DEFAULT_PRECIS, COLORONCOLOR, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
    DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    FF_DONTCARE, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, ReleaseCapture as ReleaseMouseCapture, TrackMouseEvent,
    UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    TME_LEAVE, TRACKMOUSEEVENT, TRACKMOUSEEVENT_FLAGS,
};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, DrawIconEx, GetClientRect, GetCursorPos, GetMessagePos, GetMessageW,
    GetSystemMetrics, GetWindowRect, IsZoomed, KillTimer, LoadCursorW, LoadIconW, LoadImageW,
    MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, ShowWindow, TrackPopupMenu, TranslateMessage, UnregisterClassW,
    CS_HREDRAW, CS_VREDRAW, DI_NORMAL, GWLP_USERDATA, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_SIZENS,
    IDI_APPLICATION, IDYES, IMAGE_ICON, LR_LOADFROMFILE, MB_YESNO, MF_SEPARATOR, MF_STRING,
    MINMAXINFO, SM_CXICON, SM_CXSCREEN, SM_CYICON, SM_CYSCREEN, SW_HIDE, SW_RESTORE, SW_SHOW,
    SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON, TRACK_POPUP_MENU_FLAGS, WM_APP, WM_CHAR,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_HOTKEY, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCHITTEST, WM_PAINT, WM_SETCURSOR, WM_SIZE, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_TIMER, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};
// LOWORD/HIWORD extraction for mouse message coordinates (stored in lParam).
fn GET_X_LPARAM(lp: LPARAM) -> i32 {
    (lp.0 as i16) as i32
}
fn GET_Y_LPARAM(lp: LPARAM) -> i32 {
    ((lp.0 >> 16) as i16) as i32
}
trait RectExt {
    fn width_r(&self) -> i32;
    fn height_r(&self) -> i32;
}
impl RectExt for RECT {
    fn width_r(&self) -> i32 {
        self.right - self.left
    }
    fn height_r(&self) -> i32 {
        self.bottom - self.top
    }
}

pub const WM_CLIPVAULT_REFRESH: u32 = WM_APP + 1;
const WM_REPAINT_LATER: u32 = WM_APP + 2;
const WM_COPYDATA_LITE: u32 = WM_APP + 3;
const WM_CLIPVAULT_FOLDER_PICKED: u32 = WM_APP + 4;
const WM_CLIPVAULT_PLAYER_FRAME: u32 = WM_APP + 5;
const WM_BACKGROUND_POLL_DONE: u32 = WM_APP + 6;
const WM_CAPTURE_ACCESS_DONE: u32 = WM_APP + 7;
pub const WM_SCREENSHOT_DONE: u32 = WM_APP + 8;
const WM_ENGINE_ACTION_DONE: u32 = WM_APP + 9;
static APP_ICON_HANDLE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static BACKGROUND_POLL_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static SNAPSHOT_REFRESH_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static ENGINE_ACTION_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static BACKGROUND_POLL_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const TIMER_TICK: usize = 1;
const HOTKEY_CLIP: i32 = 1;
const HOTKEY_RECORD: i32 = 2;
const HOTKEY_SHOT: i32 = 3;
const HOTKEY_SHOW: i32 = 4;
const WM_TRAY: u32 = WM_APP + 10;
const TRAY_ID: u32 = 1;
const CLASS_NAME: PCWSTR = w!("ClipVaultWindow");
const SIDEBAR_W: i32 = 292;
const TOPBAR_H: i32 = 56;

// Match the custom Inno Setup installer palette (TColor values converted from BGR to RGB).
const BG: u32 = 0x111318;
const TOP_BG: u32 = 0x0e0f14;
const PANEL: u32 = 0x181b24;
const CARD: u32 = 0x1a1d27;
const CARD_2: u32 = 0x242832;
const BORDER: u32 = 0x272c38;
const BORDER_LIGHT: u32 = 0x3a414f;
const TEXT: u32 = 0xf2f4f8;
const MUTED: u32 = 0x9aa2b2;
const MUTED_2: u32 = 0x737d8f;
const ACCENT: u32 = 0xf7a43a;
const ACCENT_LIGHT: u32 = 0xffc066;
const ACCENT_DARK: u32 = 0x8a5015;
const GREEN: u32 = 0x18d49b;
const RED: u32 = 0xf04f63;
/// Yellowish amber used for "this custom value may not do what you expect" warnings.
const AMBER: u32 = 0xffb74d;
const PURPLE: u32 = 0xa08cff;
const TEAL: u32 = 0x3ec8b7;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Clips,
    Screenshots,
    Games,
    Favorites,
    Storage,
    Settings,
}

#[derive(Clone)]
struct Hit {
    rect: RECT,
    action: Action,
}

struct PlayerState {
    player: crate::player::ClipPlayer,
    last_render: std::time::Instant,
    error: Option<String>,
    paint_window_started: std::time::Instant,
    paint_frames: u64,
    paint_total: std::time::Duration,
    paint_max: std::time::Duration,
}

#[derive(Clone)]
enum Action {
    Tab(Tab),
    Clip,
    Record,
    Screenshot,
    OpenFolder,
    OpenFile(String),
    Reveal(String),
    CopyPath(String),
    Delete(String),
    PlayerTogglePlay,
    PlayerSeek(f64),
    PlayerMute,
    PlayerBack,
    PlayerForward,
    PlayerReplay,
    Favorite(String, bool),
    CardMenu(String),
    SaveSettings,
    PickRoot,
    ResetRoot,
    ResetGames,
    SetEncoder(String),
    /// Frame rate for F8 (false) or F9 (true) from the preset / unlimited chips.
    SetModeFps(bool, crate::capture_mode::FpsSetting),
    /// Resolution for F8 (false) or F9 (true): "native", "720p", "1080p", "1440p", "4K".
    SetModeResolution(bool, crate::capture_mode::Resolution),
    /// Bitrate choice: "recommended" or "custom".
    SetBitrateMode(crate::capture_mode::BitrateMode),
    SetQuality(String),
    SetPreviewFps(u32),
    SetToggle(u8, bool),
    EditField(FieldKey),
    /// Commit the text field being edited (same as pressing Enter).
    CommitField,
    OpenPreview(String),
    HoverPreview(String),
    ClosePreview,
    OpenGpuMenu(RECT),
    OpenAudioMenu(RECT),
    SelectGpu(String),
    SelectAudio(String),
    ExportSettings,
    ImportSettings,
    GameFolder(String),
    MarkTargetAsGame,
    RevealFolder(PathBuf),
    ClearFilter,
    DiscardSettings,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum FieldKey {
    Limit,
    MaxSeconds,
    Bitrate,
    CustomFpsRecord,
    CustomFpsReplay,
    ClipKey,
    RecordKey,
    ShotKey,
    ShowKey,
    LibraryRoot,
    Search,
}

#[derive(Clone)]
struct Field {
    rect: RECT,
    buffer: String,
}

enum EngineAction {
    SaveSettings(Box<Settings>),
    SwitchRoot(PathBuf),
    RemoveItem(String),
    Favorite(String, bool),
    MarkTargetAsGame,
    ResetCatalog,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnStyle {
    Primary,
    Ghost,
    Danger,
    Subtle,
}

#[derive(Clone)]
struct Thumb {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

struct RenderState {
    mem_dc: HDC,
    bitmap: windows::Win32::Graphics::Gdi::HBITMAP,
    old_bitmap: HGDIOBJ,
    width: i32,
    height: i32,
}

pub struct AppState {
    engine: Arc<Engine>,
    hwnd: HWND,
    tab: Tab,
    snapshot: Snapshot,
    hits: Vec<Hit>,
    hover: Option<(i32, i32)>,
    scroll: i32,
    content_height: i32,
    viewport_height: i32,
    /// Geometry of the last drawn scrollbar: (x, top, height, thumb_pos, thumb_height).
    /// None when it was not drawn.
    scrollbar: Option<(i32, i32, i32, i32, i32)>,
    /// Grab offset inside the scrollbar thumb while dragging it.
    scroll_drag: Option<i32>,
    selected: Option<String>,
    settings_draft: Option<Settings>,
    settings_dirty: bool,
    fields: HashMap<FieldKey, Field>,
    editing_key: Option<FieldKey>,
    original_edit: String,
    capture_keys: bool,
    key_preview: String,
    filter_game: Option<String>,
    toast: Option<(String, std::time::Instant, bool)>,
    thumbs: HashMap<String, Option<Thumb>>,
    /// Larger, viewer-sized screenshot decodes; never reuse the small gallery thumbnails here.
    preview_images: HashMap<String, Option<Thumb>>,
    render: Option<RenderState>,
    last_size: (i32, i32),
    last_background_tick: std::time::Instant,
    hotkeys: [bool; 4],
    /// Per-shortcut registration failure reason (None = registered).
    hotkey_errors: [Option<String>; 4],
    capture_access: winrt::CaptureAccess,
    exit_requested: bool,
    player: Option<(String, PlayerState)>,
    /// Muted, lightweight player used only while a clip card is hovered.
    hover_player: Option<(String, crate::player::ClipPlayer)>,
    /// Clip currently under the pointer; opening is delayed until hover settles.
    hover_requested: Option<String>,
    hover_request_since: std::time::Instant,
    /// Prevent repeated reopen attempts when a clip cannot be decoded.
    hover_attempted: Option<String>,
    /// Media Foundation open runs off the window thread; the timer adopts completed players.
    hover_open_rx:
        Option<std::sync::mpsc::Receiver<(String, Result<crate::player::ClipPlayer, String>)>>,
    hover_preview_last_tick: std::time::Instant,
    hit_clip: Option<i32>,
    clip_top: i32,
    clip_bottom: i32,
    content_y_end: i32,
    folder_picker_open: bool,
}

// ---------- small helpers ----------

fn rgb(hex: u32) -> u32 {
    ((hex & 0xff) << 16) | (hex & 0xff00) | ((hex >> 16) & 0xff)
}
fn fg(hex: u32) -> COLORREF {
    COLORREF(rgb(hex))
}
/// True when `row` is inside a corner band (the arc rows at the top or bottom).
fn is_corner_row(row: i32, h: i32, r: i32) -> bool {
    r > 0 && (row < r || row >= h - r)
}

/// Exact horizontal edge of the corner circle on `row`, as a floating-point x offset from
/// the shape's left side. Symmetric top/bottom and left/right by construction.
fn corner_edge(row: i32, h: i32, r: i32) -> f32 {
    if r <= 0 {
        return 0.0;
    }
    // Distance from the nearest horizontal end of the shape, in pixel centres.
    let d = if row < r {
        (r - row) as f32 - 0.5
    } else if row >= h - r {
        (row - (h - r)) as f32 + 0.5
    } else {
        return 0.0;
    };
    let fr = r as f32 - 0.5;
    fr - (fr * fr - d * d).max(0.0).sqrt()
}

/// Integer horizontal inset of row `row`, so the solid span starts at the first pixel whose
/// centre is inside the arc.
fn corner_inset(row: i32, h: i32, r: i32) -> i32 {
    corner_edge(row, h, r).round() as i32
}

fn mix_color(a: u32, b: u32, t: f32) -> u32 {
    let mix = |x: u32, y: u32| -> u32 { (x as f32 + (y as f32 - x as f32) * t).round() as u32 };
    (mix((a >> 16) & 255, (b >> 16) & 255) << 16)
        | (mix((a >> 8) & 255, (b >> 8) & 255) << 8)
        | mix(a & 255, b & 255)
}
fn parse_hex(s: &str, fallback: u32) -> u32 {
    let t = s.trim().trim_start_matches('#');
    if t.len() == 6 {
        u32::from_str_radix(t, 16).unwrap_or(fallback)
    } else {
        fallback
    }
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn inside(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn format_bytes(n: u64) -> String {
    if n >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", n as f64 / 1073741824.0)
    } else if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / 1048576.0)
    } else if n >= 1024 {
        format!("{:.0} KB", n as f64 / 1024.0)
    } else {
        format!("{n} B")
    }
}
fn format_duration(s: f64) -> String {
    let total = s.max(0.0).round() as u32;
    format!("{:02}:{:02}", total / 60, total % 60)
}
fn format_clock(s: f64) -> String {
    let total = s.max(0.0).floor() as u32;
    format!("{:02}:{:02}", total / 60, total % 60)
}
/// Draws a decoded BGRA frame into the window DC. COLORONCOLOR avoids GDI's expensive
/// halftone resampling on every playback repaint; the frame pixels are top-down BGRX.
#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn draw_bgra_frame(hdc: HDC, x: i32, y: i32, w: i32, h: i32, bgra: &[u8], src_w: u32, src_h: u32) {
    if w <= 0 || h <= 0 || src_w == 0 || src_h == 0 {
        return;
    }
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: src_w as i32,
                biHeight: -(src_h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                ..Default::default()
            },
            ..Default::default()
        };
        let _ = SetStretchBltMode(hdc, COLORONCOLOR);
        let _ = StretchDIBits(
            hdc,
            x,
            y,
            w,
            h,
            0,
            0,
            src_w as i32,
            src_h as i32,
            Some(bgra.as_ptr() as *const _),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

/// Present only the newest player frame directly to the window. The dashboard is retained
/// between frames; rebuilding its cards, text, hit targets and rounded shapes at video rate
/// was starving presentation even though StretchDIBits itself was fast.
fn present_player_frame(st: &mut AppState, hwnd: HWND) {
    let Some((id, ps)) = st.player.as_mut() else {
        return;
    };
    if st.selected.as_deref() != Some(id.as_str()) {
        return;
    }
    let Some(frame) = ps.player.frame.clone() else {
        return;
    };
    unsafe {
        let mut client = RECT::default();
        if GetClientRect(hwnd, &mut client).is_err() {
            return;
        }
        let (w, h) = (client.width_r(), client.height_r());
        if w <= 0 || h <= 0 {
            return;
        }
        let scale = (w as f32 / 1320.0).min(h as f32 / 860.0).clamp(0.70, 1.30);
        let sc = |v: i32| (v as f32 * scale).round() as i32;
        let modal_w = (w - sc(80)).min(sc(1080));
        let modal_h = (h - sc(70)).min(sc(780));
        let viewer_h = modal_h - sc(142);
        let controls_h = sc(78);
        let stage_h = (viewer_h - controls_h).max(sc(80));
        let vx = (w - modal_w) / 2 + sc(12);
        let vy = (h - modal_h) / 2 + sc(12);
        let vw = modal_w - sc(24);
        let (iw, ih) = fit_size(
            frame.width,
            frame.height,
            (vw - sc(8)).max(1) as u32,
            (stage_h - sc(8)).max(1) as u32,
        );
        let ix = vx + (vw - iw as i32) / 2;
        let iy = vy + (stage_h - ih as i32) / 2;
        let hdc = GetDC(Some(hwnd));
        if !hdc.is_invalid() {
            let started = std::time::Instant::now();
            draw_bgra_frame(
                hdc,
                ix,
                iy,
                iw as i32,
                ih as i32,
                &frame.bgra,
                frame.width,
                frame.height,
            );
            let elapsed = started.elapsed();
            ps.paint_frames += 1;
            ps.paint_total += elapsed;
            ps.paint_max = ps.paint_max.max(elapsed);
            if ps.paint_window_started.elapsed() >= std::time::Duration::from_secs(5) {
                let seconds = ps.paint_window_started.elapsed().as_secs_f64().max(0.001);
                crate::log::info(format!(
                    "Player GDI diagnostics: {:.1} direct frame presents/s, avg/max StretchDIBits {:.2}/{:.2} ms",
                    ps.paint_frames as f64 / seconds,
                    ps.paint_total.as_secs_f64() * 1000.0 / ps.paint_frames.max(1) as f64,
                    ps.paint_max.as_secs_f64() * 1000.0,
                ));
                ps.paint_window_started = std::time::Instant::now();
                ps.paint_frames = 0;
                ps.paint_total = std::time::Duration::ZERO;
                ps.paint_max = std::time::Duration::ZERO;
            }
            let _ = ReleaseDC(Some(hwnd), hdc);
        }
    }
}

fn short_date(label: &str) -> String {
    let mut it = label.split_whitespace();
    let date = it.next().unwrap_or("");
    let time = it.next().unwrap_or("");
    let parts: Vec<&str> = date.split('-').collect();
    if parts.len() != 3 {
        return label.to_string();
    }
    let month = parts[1]
        .parse::<u32>()
        .ok()
        .and_then(|m| {
            [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ]
            .get((m.saturating_sub(1)) as usize)
            .copied()
        })
        .unwrap_or("");
    let day = parts[2].trim_start_matches('0');
    format!("{month} {day} ? {time}")
}
fn category_color(cat: &str) -> u32 {
    match cat {
        "Games" => ACCENT,
        "Browser" => TEAL,
        "Applications" => PURPLE,
        _ => MUTED,
    }
}
const ICON_GAME: &str = "\u{25C6}";
const ICON_GLOBE: &str = "\u{25CE}";
const ICON_APP: &str = "\u{25A6}";
const ICON_DESKTOP: &str = "\u{25A3}";
const ICON_DOT: &str = "\u{2022}";
fn glyph(icon: &str) -> &'static str {
    match icon {
        "Globe" => ICON_GLOBE,
        "App" => ICON_APP,
        "Desktop" => ICON_DESKTOP,
        "Gamepad" => ICON_GAME,
        _ => ICON_DOT,
    }
}
fn clean(s: &str) -> String {
    if !s.contains('?') && !s.contains("\u{FFFD}") {
        return s.to_string();
    }
    // Some earlier text was round-tripped through a single-byte encoding; make those labels
    // typographically consistent at draw time.
    let mut out = s
        .replace(" ? ", " \u{00B7} ")
        .replace(" ?", "")
        .replace("?", "");
    out = out
        .replace("Clip started  stops", "Clip started: stops")
        .replace(
            "press the shortcut again to stop early",
            "shortcut again stops early",
        );
    out = out
        .replace("Recording started  max", "Recording started - max")
        .replace("coordinates are locked to", "target locked: ");
    out = out.replace("Hotkeys active  listening", "Hotkeys active - listening");
    out = out
        .replace("DESKTOP  LIVE DISPLAY", "DESKTOP - LIVE DISPLAY")
        .replace("titles loaded  incl.", "titles loaded - incl.");
    out = out
        .replace("Starred  protected", "Starred - protected")
        .replace("Saved ", "Saved")
        .replace("Settings saved ", "Settings saved - ")
        .replace("Clip saved ", "Clip saved - ");
    out = out
        .replace("Screenshot saved ", "Screenshot saved - ")
        .replace("Game catalog restored ", "Game catalog restored - ");
    out = out.replace("-  ", "- ").replace(" ?", "");
    out
}
fn category_glyph(cat: &str) -> &'static str {
    match cat {
        "Games" => "\u{25C6}",
        "Browser" => "\u{25CE}",
        "Applications" => "\u{25A6}",
        _ => "\u{25A3}",
    }
}
fn glyph_icon_for(cat: &str) -> &'static str {
    category_glyph(cat)
}

fn ui_text(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

// ---------- painting primitives ----------

#[derive(Clone, Copy)]
struct Paint {
    hdc: HDC,
    height: i32,
}

impl Paint {
    fn fill(&self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            let r = rect(x, y, w, h);
            let brush = CreateSolidBrush(fg(color));
            FillRect(self.hdc, &r, brush);
            let _ = DeleteObject(brush.into());
        }
    }
    fn round(&self, x: i32, y: i32, w: i32, h: i32, color: u32, radius: i32) {
        if w <= 0 || h <= 0 {
            return;
        }
        let r = radius.min(w / 2).min(h / 2).max(0);
        if r <= 0 {
            self.fill(x, y, w, h, color);
            return;
        }
        // Draw the shape ourselves instead of using RoundRect: GDI's RoundRect arc differs
        // between corners (a Windows quirk), which made one corner look rounded and the others
        // not. Every pixel gets a coverage value from the same corner-circle test, so all four
        // corners come out identical.
        for row in 0..h {
            let inset = corner_inset(row, h, r);
            if inset * 2 >= w {
                continue;
            }
            let solid_w = w - inset * 2;
            // Solid middle of the row (one FillRect per row).
            self.fill(x + inset, y + row, solid_w, 1, color);
            // Exact partial coverage at both ends of the corner bands.
            if is_corner_row(row, h, r) {
                let edge = corner_edge(row, h, r);
                // Left pixel spans [inset-1, inset]; right pixel spans [w-inset, w-inset+1].
                let left_cov = (inset as f32 - edge).clamp(0.0, 1.0);
                let right_cov = left_cov; // mirror-symmetric
                self.blend_pixel(x + inset - 1, y + row, color, left_cov);
                self.blend_pixel(x + w - inset, y + row, color, right_cov);
            }
        }
    }

    /// Blends the existing pixel toward `fill` by `cov` (0 = keep, 1 = replace).
    fn blend_pixel(&self, x: i32, y: i32, fill: u32, cov: f32) {
        if cov <= 0.02 {
            return;
        }
        let bg = self.get_pixel(x, y);
        if cov >= 0.98 {
            self.set_pixel(x, y, fill);
        } else {
            self.set_pixel(x, y, mix_color(bg, fill, cov));
        }
    }

    fn get_pixel(&self, x: i32, y: i32) -> u32 {
        // GetPixel returns a COLORREF (0x00BBGGRR); the rest of the drawing code works in
        // 0x00RRGGBB, so swap the red and blue bytes before mixing.
        let c = unsafe { windows::Win32::Graphics::Gdi::GetPixel(self.hdc, x, y).0 & 0x00ff_ffff };
        rgb(c)
    }

    fn set_pixel(&self, x: i32, y: i32, color: u32) {
        unsafe {
            windows::Win32::Graphics::Gdi::SetPixel(self.hdc, x, y, fg(color));
        }
    }
    #[allow(clippy::too_many_arguments)]
    // Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
    fn card(&self, x: i32, y: i32, w: i32, h: i32, fill: u32, border: u32, radius: i32) {
        if border == 0 {
            self.round(x, y, w, h, fill, radius);
            return;
        }
        self.round(x, y, w, h, border, radius);
        self.round(x + 1, y + 1, w - 2, h - 2, fill, (radius - 1).max(1));
    }
}

struct Fonts {
    title: HFONT,
    h1: HFONT,
    h2: HFONT,
    h3: HFONT,
    body: HFONT,
    body_bold: HFONT,
    small: HFONT,
    small_bold: HFONT,
    tiny: HFONT,
    tiny_bold: HFONT,
    hero: HFONT,
    number: HFONT,
    icon: HFONT,
    action_icon: HFONT,
    icon_big: HFONT,
}
impl Fonts {
    fn new(scale: f32) -> Self {
        let mk = |px: i32, weight: u32, face: PCWSTR| unsafe {
            CreateFontW(
                -(px as f32 * scale).round() as i32,
                0,
                0,
                0,
                weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH.0 as u32 | FF_DONTCARE.0 as u32,
                face,
            )
        };
        let ui = w!("Segoe UI");
        Self {
            title: mk(19, FW_BOLD.0, ui),
            h1: mk(29, FW_SEMIBOLD.0, ui),
            h2: mk(20, FW_SEMIBOLD.0, ui),
            h3: mk(15, FW_SEMIBOLD.0, ui),
            body: mk(13, FW_NORMAL.0, ui),
            body_bold: mk(13, FW_SEMIBOLD.0, ui),
            small: mk(11, FW_NORMAL.0, ui),
            small_bold: mk(11, FW_SEMIBOLD.0, ui),
            tiny: mk(10, FW_NORMAL.0, ui),
            tiny_bold: mk(10, FW_SEMIBOLD.0, ui),
            hero: mk(32, FW_BOLD.0, ui),
            number: mk(24, FW_BOLD.0, ui),
            icon: mk(17, FW_SEMIBOLD.0, ui),
            action_icon: mk(21, FW_NORMAL.0, w!("Segoe MDL2 Assets")),
            icon_big: mk(30, FW_BOLD.0, w!("Segoe UI Symbol")),
        }
    }
    fn all(&self) -> [HFONT; 15] {
        [
            self.title,
            self.h1,
            self.h2,
            self.h3,
            self.body,
            self.body_bold,
            self.small,
            self.small_bold,
            self.tiny,
            self.tiny_bold,
            self.hero,
            self.number,
            self.icon,
            self.action_icon,
            self.icon_big,
        ]
    }
    fn delete(self) {
        for f in self.all() {
            unsafe {
                let _ = DeleteObject(f.into());
            }
        }
    }
}

struct Draw<'a> {
    p: Paint,
    s: f32,
    fonts: &'a Fonts,
}
impl<'a> Draw<'a> {
    fn sc(&self, v: i32) -> i32 {
        (v as f32 * self.s).round() as i32
    }
    fn fill(&self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        self.p.fill(x, y, w, h, color);
    }
    fn round(&self, x: i32, y: i32, w: i32, h: i32, color: u32, radius: i32) {
        self.p.round(x, y, w, h, color, self.sc(radius));
    }
    #[allow(clippy::too_many_arguments)]
    // Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
    fn card(&self, x: i32, y: i32, w: i32, h: i32, fill: u32, border: u32, radius: i32) {
        self.p.card(x, y, w, h, fill, border, self.sc(radius));
    }
    #[allow(clippy::too_many_arguments)]
    // Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
    fn text_flags(
        &self,
        s: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        font: &HFONT,
        color: u32,
        flags: DRAW_TEXT_FORMAT,
    ) {
        let fixed = clean(s);
        let s = fixed.as_str();
        if s.is_empty() || w <= 0 {
            return;
        }
        unsafe {
            let old = SelectObject(self.p.hdc, (*font).into());
            SetBkMode(self.p.hdc, TRANSPARENT);
            SetTextColor(self.p.hdc, fg(color));
            let mut wide = ui_text(s);
            let mut r = rect(x, y, w, h);
            DrawTextW(self.p.hdc, &mut wide, &mut r, flags);
            SelectObject(self.p.hdc, old);
        }
    }
    #[allow(clippy::too_many_arguments)]
    // Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
    fn text(&self, s: &str, x: i32, y: i32, w: i32, h: i32, font: &HFONT, color: u32) {
        self.text_flags(
            s,
            x,
            y,
            w,
            h,
            font,
            color,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    }
    fn text_right_side(&self, s: &str, right: i32, y: i32, font: &HFONT, color: u32) {
        let w = self.width_of(s, font);
        self.text(s, right - w, y, w + self.sc(2), self.sc(20), font, color);
    }
    #[allow(clippy::too_many_arguments)]
    // Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
    fn text_center(&self, s: &str, x: i32, y: i32, w: i32, h: i32, font: &HFONT, color: u32) {
        self.text_flags(
            s,
            x,
            y,
            w,
            h,
            font,
            color,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    }
    fn width_of(&self, s: &str, font: &HFONT) -> i32 {
        unsafe {
            let old = SelectObject(self.p.hdc, (*font).into());
            let wide = ui_text(s);
            let mut sz = SIZE::default();
            let _ = GetTextExtentPoint32W(self.p.hdc, &wide, &mut sz);
            SelectObject(self.p.hdc, old);
            sz.cx
        }
    }
}

// ---------- state ----------

impl AppState {
    fn new(engine: Arc<Engine>, hwnd: HWND) -> Self {
        let mut st = Self {
            engine,
            hwnd,
            tab: Tab::Home,
            snapshot: Snapshot::default_values(),
            hits: Vec::new(),
            hover: None,
            scroll: 0,
            content_height: 0,
            viewport_height: 0,
            scrollbar: None,
            scroll_drag: None,
            selected: None,
            settings_draft: None,
            settings_dirty: false,
            fields: HashMap::new(),
            editing_key: None,
            original_edit: String::new(),
            capture_keys: false,
            key_preview: String::new(),
            filter_game: None,
            toast: None,
            thumbs: HashMap::new(),
            preview_images: HashMap::new(),
            render: None,
            last_size: (0, 0),
            last_background_tick: std::time::Instant::now(),
            hotkeys: [false; 4],
            hotkey_errors: [None, None, None, None],
            capture_access: winrt::CaptureAccess::default(),
            exit_requested: false,
            player: None,
            hover_player: None,
            hover_requested: None,
            hover_request_since: std::time::Instant::now(),
            hover_attempted: None,
            hover_open_rx: None,
            hover_preview_last_tick: std::time::Instant::now(),
            hit_clip: None,
            clip_top: 0,
            clip_bottom: 0,
            content_y_end: 0,
            folder_picker_open: false,
        };
        st.engine
            .ui_hwnd
            .store(hwnd.0 as usize as u64, std::sync::atomic::Ordering::Relaxed);
        // The initial library snapshot is delivered by the startup worker after the
        // message pump begins; do not clone the library on the window thread.
        st.sync_fields();
        st
    }
    fn sync_fields(&mut self) {
        let s = self
            .settings_draft
            .clone()
            .unwrap_or_else(|| self.snapshot.settings.clone());
        let vals = [
            (FieldKey::Limit, s.storage_limit_gb.to_string()),
            (FieldKey::MaxSeconds, s.max_clip_seconds.to_string()),
            (FieldKey::Bitrate, s.bitrate_mbps.to_string()),
            (
                FieldKey::CustomFpsRecord,
                custom_fps_text(s.record_mode().fps),
            ),
            (
                FieldKey::CustomFpsReplay,
                custom_replay_fps_text(s.replay_mode().fps),
            ),
            (FieldKey::ClipKey, s.shortcut_clip.clone()),
            (FieldKey::RecordKey, s.shortcut_record.clone()),
            (FieldKey::ShotKey, s.shortcut_screenshot.clone()),
            (FieldKey::ShowKey, s.shortcut_show.clone()),
        ];
        for (k, v) in vals {
            self.fields.entry(k).or_insert_with(|| Field {
                rect: RECT::default(),
                buffer: v,
            });
        }
        if let Some(f) = self.fields.get_mut(&FieldKey::LibraryRoot) {
            if self.editing_key != Some(FieldKey::LibraryRoot) {
                f.buffer = self.snapshot.root.clone();
            }
        } else {
            self.fields.insert(
                FieldKey::LibraryRoot,
                Field {
                    rect: RECT::default(),
                    buffer: self.snapshot.root.clone(),
                },
            );
        }
    }
    fn reset_editable_fields(&mut self) {
        self.editing_key = None;
        self.capture_keys = false;
        self.key_preview.clear();
        self.fields.remove(&FieldKey::Limit);
        self.fields.remove(&FieldKey::MaxSeconds);
        self.fields.remove(&FieldKey::Bitrate);
        self.fields.remove(&FieldKey::CustomFpsRecord);
        self.fields.remove(&FieldKey::CustomFpsReplay);
        self.fields.remove(&FieldKey::ClipKey);
        self.fields.remove(&FieldKey::RecordKey);
        self.fields.remove(&FieldKey::ShotKey);
        self.fields.remove(&FieldKey::ShowKey);
        self.fields.remove(&FieldKey::LibraryRoot);
        self.sync_fields();
    }
    fn refresh(&mut self) {
        self.invalidate();
        if SNAPSHOT_REFRESH_RUNNING.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return;
        }
        let engine = Arc::clone(&self.engine);
        // HWND contains a raw pointer and is not Send; carry its integer value to the
        // worker and reconstruct the handle only for the PostMessage call.
        let hwnd = self.hwnd.0 as usize;
        let spawned = std::thread::Builder::new()
            .name("clipvault-ui-snapshot-refresh".into())
            .spawn(move || {
                struct SnapshotReset;
                impl Drop for SnapshotReset {
                    fn drop(&mut self) {
                        SNAPSHOT_REFRESH_RUNNING.store(false, std::sync::atomic::Ordering::Release);
                    }
                }
                let _reset = SnapshotReset;
                let payload = Box::into_raw(Box::new(engine.snapshot()));
                if unsafe {
                    PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        WM_BACKGROUND_POLL_DONE,
                        WPARAM(0),
                        LPARAM(payload as isize),
                    )
                }
                .is_err()
                {
                    unsafe {
                        drop(Box::from_raw(payload));
                    }
                }
            });
        if let Err(error) = spawned {
            SNAPSHOT_REFRESH_RUNNING.store(false, std::sync::atomic::Ordering::Release);
            crate::log::error(format!(
                "Could not start background UI snapshot refresh: {error}"
            ));
        }
    }
    fn refresh_with_snapshot(&mut self, snap: Snapshot) {
        self.snapshot = snap;
        self.thumbs
            .retain(|id, _| self.snapshot.library.items.iter().any(|i| &i.id == id));
        if let Some(id) = self.selected.clone() {
            if !self.snapshot.library.items.iter().any(|i| i.id == id) {
                self.selected = None;
                self.player = None;
            }
        }
        if let Some((id, _)) = &self.player {
            if self.selected.as_ref().map(|s| s != id).unwrap_or(true) {
                self.player = None;
            }
        }
        if let Some(g) = self.filter_game.clone() {
            if !self.snapshot.library.items.iter().any(|i| i.game == g) {
                self.filter_game = None;
            }
        }
        self.sync_fields();
    }
    fn draft(&self) -> Settings {
        self.settings_draft
            .clone()
            .unwrap_or_else(|| self.snapshot.settings.clone())
    }
    fn draft_mut(&mut self) -> &mut Settings {
        if self.settings_draft.is_none() {
            self.settings_draft = Some(self.snapshot.settings.clone());
        }
        self.settings_draft.as_mut().unwrap()
    }
    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), std::time::Instant::now(), false));
    }
    fn error(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), std::time::Instant::now(), true));
    }
    fn hit(&mut self, r: RECT, action: Action) {
        if let Some(top) = self.hit_clip {
            let sb = ((SIDEBAR_W as f32) * self.ui_scale()).round() as i32;
            if r.bottom <= top + 1
                || r.top >= self.clip_bottom - 1
                || r.right <= sb
                || r.left >= self.last_size.0
            {
                return;
            }
        }
        self.hits.push(Hit { rect: r, action });
    }
    fn hovered(&self, r: &RECT) -> bool {
        self.hover.map(|(x, y)| inside(r, x, y)).unwrap_or(false)
    }
    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }
    fn item_path(&self, item: &MediaItem) -> PathBuf {
        // Render and hover paths must not acquire Engine::lib: capture/save workers may
        // hold that mutex while updating the library index. LibraryPayload.root is part
        // of the last background-published snapshot.
        PathBuf::from(&self.snapshot.library.root)
            .join("CaptureLibrary")
            .join(&item.file)
    }
    fn folder_for(&self, slug: &str, category: &str) -> PathBuf {
        let captures = PathBuf::from(&self.snapshot.library.root)
            .join("CaptureLibrary")
            .join("Captures");
        let dir = captures.join(category).join(slug);
        if dir.exists() {
            dir
        } else {
            captures
        }
    }
    fn search(&self) -> String {
        self.fields
            .get(&FieldKey::Search)
            .map(|f| f.buffer.clone())
            .unwrap_or_default()
    }
    fn ui_scale(&self) -> f32 {
        (self.last_size.0 as f32 / 1320.0)
            .min(self.last_size.1 as f32 / 860.0)
            .clamp(0.70, 1.30)
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            settings: Settings::default(),
            library: crate::models::LibraryPayload {
                items: Vec::new(),
                games: Vec::new(),
                storage_used_bytes: 0,
                storage_limit_bytes: 40 * 1024 * 1024 * 1024,
                root: String::new(),
            },
            target: crate::models::CaptureTarget::default(),
            adapters: Vec::new(),
            audio_devices: Vec::new(),
            recording: false,
            recording_elapsed: 0.0,
            replay: false,
            replay_encoded: false,
            replay_save_active: false,
            replay_save_progress: 0,
            replay_elapsed: 0.0,
            capture_ready: false,
            capture_mode: String::new(),
            encoder_status: String::new(),
            status: String::new(),
            hotkeys_ok: true,
            version: env!("CARGO_PKG_VERSION").into(),
            root: String::new(),
            started_at: 0,
        }
    }
}
trait SnapshotDefault {
    fn default_values() -> Snapshot;
}
impl SnapshotDefault for Snapshot {
    fn default_values() -> Snapshot {
        Snapshot::default()
    }
}

// ---------- actions ----------

fn pick_folder(owner: HWND) -> Option<PathBuf> {
    // The caller runs this classic Shell browser on a dedicated COM STA thread.
    unsafe {
        let mut display = [0u16; 800];
        let mut title = ui_text("Choose the ClipVault library folder");
        let bi = windows::Win32::UI::Shell::BROWSEINFOW {
            hwndOwner: owner,
            lpszTitle: PCWSTR(title.as_mut_ptr()),
            ulFlags: 0x00000041 | 0x00000001, // BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE
            pszDisplayName: windows::core::PWSTR(display.as_mut_ptr()),
            ..Default::default()
        };
        let pidl = windows::Win32::UI::Shell::SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return None;
        }
        let mut path_buf = [0u16; 260];
        let ok = windows::Win32::UI::Shell::SHGetPathFromIDListW(pidl, &mut path_buf);
        let text = if ok.as_bool() {
            let end = path_buf
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(path_buf.len());
            String::from_utf16_lossy(&path_buf[..end])
        } else {
            String::new()
        };
        windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const _));
        if text.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(text.trim()))
        }
    }
}

struct FolderPickerResult {
    path: Option<PathBuf>,
    error: Option<String>,
}

fn start_folder_picker(st: &mut AppState) {
    if st.folder_picker_open {
        return;
    }
    st.folder_picker_open = true;
    st.toast("Opening folder picker…");
    st.invalidate();
    // HWND wraps a raw pointer and is not Send; pass its integer handle across threads.
    let hwnd_value = st.hwnd.0 as usize;
    let spawn = std::thread::Builder::new()
        .name("clipvault-folder-picker".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let hwnd = HWND(hwnd_value as *mut std::ffi::c_void);
            crate::log::info("Library folder picker: initialising COM STA");
            let com_result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let result = if com_result.is_ok() {
                crate::log::info("Library folder picker: COM STA ready; entering Shell dialog");
                let path = pick_folder(hwnd);
                crate::log::info("Library folder picker: Shell dialog returned");
                FolderPickerResult { path, error: None }
            } else {
                let error =
                    format!("Could not initialise the folder picker COM apartment: {com_result:?}");
                crate::log::error(error.clone());
                FolderPickerResult {
                    path: None,
                    error: Some(error),
                }
            };
            if com_result.is_ok() {
                unsafe { CoUninitialize() };
            }
            let payload = Box::into_raw(Box::new(result));
            let posted = unsafe {
                PostMessageW(
                    Some(hwnd),
                    WM_CLIPVAULT_FOLDER_PICKED,
                    WPARAM(0),
                    LPARAM(payload as isize),
                )
            };
            if posted.is_err() {
                unsafe {
                    drop(Box::from_raw(payload));
                }
                crate::log::warn(
                    "Library folder picker: could not post result to the UI (window closed)",
                );
            }
        });
    if let Err(error) = spawn {
        st.folder_picker_open = false;
        crate::log::error(format!("Could not start folder picker thread: {error}"));
        st.error("Could not start the folder picker. Check the log for details.");
    }
}

fn apply_folder_picker_result(st: &mut AppState, result: FolderPickerResult) {
    st.folder_picker_open = false;
    if let Some(error) = result.error {
        st.error(error);
        return;
    }
    let Some(path) = result.path else {
        st.toast("Folder selection cancelled");
        st.invalidate();
        return;
    };
    crate::log::info("Library folder picker: applying selected folder");
    if let Some(field) = st.fields.get_mut(&FieldKey::LibraryRoot) {
        field.buffer = path.to_string_lossy().to_string();
    }
    let editing = st.editing_key;
    st.editing_key = Some(FieldKey::LibraryRoot);
    commit_field(st, false);
    st.editing_key = editing;
    st.invalidate();
}

fn open_path(path: &Path) {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let _ = ShellExecuteW(
            None,
            &windows::core::HSTRING::from("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
fn reveal_path(path: &Path) {
    let param = windows::core::HSTRING::from(format!("/select,\"{}\"", path.display()));
    unsafe {
        let _ = ShellExecuteW(
            None,
            &windows::core::HSTRING::from("open"),
            &windows::core::HSTRING::from("explorer.exe"),
            &param,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
fn set_clipboard(owner: HWND, text: &str) -> bool {
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;
        let mut ok = false;
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
            let ptr = GlobalLock(mem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(mem);
                let handle = windows::Win32::Foundation::HANDLE(mem.0);
                if SetClipboardData(13, Some(handle)).is_ok() {
                    ok = true;
                }
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

fn normalize_hotkey(raw: &str) -> Option<String> {
    let parts: Vec<&str> = raw
        .split('+')
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    let mut mods = Vec::new();
    for p in &parts[..parts.len() - 1] {
        let m = match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "Ctrl",
            "shift" => "Shift",
            "alt" => "Alt",
            "win" | "super" | "windows" => "Win",
            _ => return None,
        };
        if !mods.contains(&m) {
            mods.push(m);
        }
    }
    let key = key_display(parts[parts.len() - 1])?;
    mods.sort_by_key(|m| match *m {
        "Ctrl" => 0,
        "Shift" => 1,
        "Alt" => 2,
        _ => 3,
    });
    let mut out = mods.join("+");
    if !out.is_empty() {
        out.push('+');
    }
    out.push_str(key);
    Some(out)
}
fn key_display(p: &str) -> Option<&'static str> {
    const KEYS: &[(&str, &str)] = &[
        ("f1", "F1"),
        ("f2", "F2"),
        ("f3", "F3"),
        ("f4", "F4"),
        ("f5", "F5"),
        ("f6", "F6"),
        ("f7", "F7"),
        ("f8", "F8"),
        ("f9", "F9"),
        ("f10", "F10"),
        ("f11", "F11"),
        ("f12", "F12"),
        ("f13", "F13"),
        ("f14", "F14"),
        ("f15", "F15"),
        ("f16", "F16"),
        ("f17", "F17"),
        ("f18", "F18"),
        ("f19", "F19"),
        ("f20", "F20"),
        ("f21", "F21"),
        ("f22", "F22"),
        ("f23", "F23"),
        ("f24", "F24"),
        ("0", "0"),
        ("1", "1"),
        ("2", "2"),
        ("3", "3"),
        ("4", "4"),
        ("5", "5"),
        ("6", "6"),
        ("7", "7"),
        ("8", "8"),
        ("9", "9"),
        ("a", "A"),
        ("b", "B"),
        ("c", "C"),
        ("d", "D"),
        ("e", "E"),
        ("f", "F"),
        ("g", "G"),
        ("h", "H"),
        ("i", "I"),
        ("j", "J"),
        ("k", "K"),
        ("l", "L"),
        ("m", "M"),
        ("n", "N"),
        ("o", "O"),
        ("p", "P"),
        ("q", "Q"),
        ("r", "R"),
        ("s", "S"),
        ("t", "T"),
        ("u", "U"),
        ("v", "V"),
        ("w", "W"),
        ("x", "X"),
        ("y", "Y"),
        ("z", "Z"),
        ("printscreen", "PrintScreen"),
        ("prtsc", "PrintScreen"),
        ("print", "PrintScreen"),
        ("insert", "Insert"),
        ("ins", "Insert"),
        ("delete", "Delete"),
        ("del", "Delete"),
        ("home", "Home"),
        ("end", "End"),
        ("pageup", "PageUp"),
        ("pgup", "PageUp"),
        ("pagedown", "PageDown"),
        ("pgdn", "PageDown"),
        ("pause", "Pause"),
        ("scrolllock", "ScrollLock"),
        ("tab", "Tab"),
        ("space", "Space"),
        ("enter", "Enter"),
        ("return", "Enter"),
        ("backspace", "Backspace"),
        ("escape", "Esc"),
        ("esc", "Esc"),
        ("num0", "Num0"),
        ("num1", "Num1"),
        ("num2", "Num2"),
        ("num3", "Num3"),
        ("num4", "Num4"),
        ("num5", "Num5"),
        ("num6", "Num6"),
        ("num7", "Num7"),
        ("num8", "Num8"),
        ("num9", "Num9"),
        ("np0", "Num0"),
        ("np1", "Num1"),
        ("np2", "Num2"),
        ("np3", "Num3"),
        ("np4", "Num4"),
        ("np5", "Num5"),
        ("np6", "Num6"),
        ("np7", "Num7"),
        ("np8", "Num8"),
        ("np9", "Num9"),
    ];
    let lower = p.to_ascii_lowercase();
    KEYS.iter().find(|(k, _)| *k == lower).map(|(_, v)| *v)
}
fn parse_hotkey(raw: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let norm = normalize_hotkey(raw)?;
    let mut bits = 0u32;
    let mut key: Option<u32> = None;
    for part in norm.split('+') {
        match part {
            "Ctrl" => bits |= MOD_CONTROL.0,
            "Shift" => bits |= MOD_SHIFT.0,
            "Alt" => bits |= MOD_ALT.0,
            "Win" => bits |= MOD_WIN.0,
            k if k.starts_with('F')
                && k.len() >= 2
                && k[1..].chars().all(|c| c.is_ascii_digit()) =>
            {
                let n: u32 = k[1..].parse().ok()?;
                if (1..=24).contains(&n) {
                    key = Some(111 + n);
                } else {
                    return None;
                }
            }
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_uppercase() => {
                key = Some(k.as_bytes()[0] as u32)
            }
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() => {
                key = Some(k.as_bytes()[0] as u32)
            }
            "PrintScreen" => key = Some(0x2C),
            "Insert" => key = Some(0x2D),
            "Delete" => key = Some(0x2E),
            "Home" => key = Some(0x24),
            "End" => key = Some(0x23),
            "PageUp" => key = Some(0x21),
            "PageDown" => key = Some(0x22),
            "Pause" => key = Some(0x13),
            "Tab" => key = Some(0x09),
            "Space" => key = Some(0x20),
            "Enter" => key = Some(0x0D),
            "Backspace" => key = Some(0x08),
            "Esc" => key = Some(0x1B),
            k if k.starts_with("Num") => {
                let n: u32 = k[3..].parse().ok()?;
                if n <= 9 {
                    key = Some(96 + n);
                } else {
                    return None;
                }
            }
            _ => return None,
        }
    }
    key.map(|k| (HOT_KEY_MODIFIERS(bits | MOD_NOREPEAT.0), k))
}

/// Human-readable text for the four shortcut rows (Settings) and the sidebar warning.
const HOTKEY_LABELS: [&str; 4] = [
    "Save clip",
    "Start / stop recording",
    "Screenshot",
    "Show ClipVault",
];

/// Extract the Win32 error code from an HRESULT (`HRESULT_FROM_WIN32(code)` = 0x8007_0000 | code).
/// Pure so it can be unit-tested.
pub fn win32_error_code(hresult: u32) -> u32 {
    if hresult & 0xFFFF_0000 == 0x8007_0000 {
        hresult & 0xFFFF
    } else {
        hresult
    }
}

/// Explain why RegisterHotKey failed, given its HRESULT.
pub fn hotkey_register_error_text(hresult: u32) -> &'static str {
    match win32_error_code(hresult) {
        1409 => "already in use by another app", // ERROR_HOTKEY_ALREADY_REGISTERED
        5 => "blocked by an elevated window",    // ERROR_ACCESS_DENIED
        _ => "could not be registered",
    }
}

/// One-line name of the first failed shortcut, e.g. `"Ctrl+F8 - already in use by another app"`.
/// `shortcuts` are the four configured shortcut texts, `errors` the per-row failure reason.
pub fn hotkey_failure_summary(
    shortcuts: [&str; 4],
    errors: &[Option<String>; 4],
) -> Option<String> {
    let failed: Vec<String> = (0..4)
        .filter_map(|i| {
            errors[i].as_ref().map(|reason| {
                let key = if shortcuts[i].trim().is_empty() {
                    HOTKEY_LABELS[i].to_string()
                } else {
                    shortcuts[i].trim().to_string()
                };
                format!("{key} - {reason}")
            })
        })
        .collect();
    if failed.is_empty() {
        None
    } else {
        Some(failed.join(", "))
    }
}

fn register_hotkeys(st: &mut AppState) {
    let set = st.draft();
    let defs = [
        (HOTKEY_CLIP, set.shortcut_clip.clone()),
        (HOTKEY_RECORD, set.shortcut_record.clone()),
        (HOTKEY_SHOT, set.shortcut_screenshot.clone()),
        (HOTKEY_SHOW, set.shortcut_show.clone()),
    ];
    unsafe {
        for id in [HOTKEY_CLIP, HOTKEY_RECORD, HOTKEY_SHOT, HOTKEY_SHOW] {
            let _ = UnregisterHotKey(Some(st.hwnd), id);
        }
        st.hotkeys = [false; 4];
        st.hotkey_errors = [None, None, None, None];
        for (i, (id, text)) in defs.iter().enumerate() {
            match parse_hotkey(text) {
                Some((mods, vk)) => {
                    match RegisterHotKey(Some(st.hwnd), *id, mods, vk) {
                        Ok(_) => st.hotkeys[i] = true,
                        Err(e) => {
                            let reason = hotkey_register_error_text(e.code().0 as u32).to_string();
                            crate::log::warn(format!("Shortcut '{}' ({}) was not registered: {reason} (HRESULT 0x{:08X})", text.trim(), HOTKEY_LABELS[i], e.code().0 as u32));
                            st.hotkey_errors[i] = Some(reason);
                        }
                    }
                }
                None => {
                    st.hotkey_errors[i] = Some("not a valid shortcut".to_string());
                    crate::log::warn(format!(
                        "Shortcut '{}' ({}) is not valid",
                        text.trim(),
                        HOTKEY_LABELS[i]
                    ));
                }
            }
        }
    }
    st.engine.hotkeys_ok.store(
        st.hotkeys.iter().all(|x| *x),
        std::sync::atomic::Ordering::Relaxed,
    );
}

#[cfg(test)]
mod tests {
    use super::{hotkey_failure_summary, hotkey_register_error_text, win32_error_code};

    #[test]
    fn hotkey_errors_are_named_with_their_reason() {
        // HRESULT_FROM_WIN32(1409) = ERROR_HOTKEY_ALREADY_REGISTERED
        assert_eq!(win32_error_code(0x8007_0581), 1409);
        assert_eq!(win32_error_code(0x8007_0005), 5);
        assert_eq!(win32_error_code(0x8000_4005), 0x8000_4005);
        assert_eq!(
            hotkey_register_error_text(0x8007_0581),
            "already in use by another app"
        );
        assert_eq!(
            hotkey_register_error_text(0x8007_0005),
            "blocked by an elevated window"
        );
        assert_eq!(
            hotkey_register_error_text(0x8000_4005),
            "could not be registered"
        );
        let shortcuts = ["Ctrl+F8", "Ctrl+F9", "Ctrl+F10", "Ctrl+F7"];
        let errors = [
            None,
            Some("already in use by another app".to_string()),
            None,
            Some("not a valid shortcut".to_string()),
        ];
        assert_eq!(
            hotkey_failure_summary(shortcuts, &errors).as_deref(),
            Some("Ctrl+F9 - already in use by another app, Ctrl+F7 - not a valid shortcut")
        );
        let none = [None, None, None, None];
        assert_eq!(hotkey_failure_summary(shortcuts, &none), None);
        // An empty shortcut text falls back to the row label.
        let empty = ["", "Ctrl+F9", "Ctrl+F10", "Ctrl+F7"];
        let err = [Some("not a valid shortcut".to_string()), None, None, None];
        assert_eq!(
            hotkey_failure_summary(empty, &err).as_deref(),
            Some("Save clip - not a valid shortcut")
        );
    }
}

/// Text shown in the custom-FPS box: the number for a non-preset fixed rate, empty otherwise.
fn replay_fps_to_string(fps: crate::capture_mode::FpsSetting) -> String {
    match fps {
        crate::capture_mode::FpsSetting::Fixed(n) if [10, 15, 30].contains(&n) => n.to_string(),
        crate::capture_mode::FpsSetting::Fixed(n) => format!("custom:{n}"),
        crate::capture_mode::FpsSetting::Unlimited => "15".into(),
    }
}
fn custom_replay_fps_text(fps: crate::capture_mode::FpsSetting) -> String {
    match fps {
        crate::capture_mode::FpsSetting::Fixed(n) if ![10, 15, 30].contains(&n) => n.to_string(),
        _ => String::new(),
    }
}

fn custom_fps_text(fps: crate::capture_mode::FpsSetting) -> String {
    match fps {
        crate::capture_mode::FpsSetting::Fixed(n)
            if !crate::capture_mode::FPS_PRESETS.contains(&n) =>
        {
            n.to_string()
        }
        _ => String::new(),
    }
}

fn commit_field(st: &mut AppState, keep_focus: bool) {
    let Some(key) = st.editing_key else { return };
    let text = st
        .fields
        .get(&key)
        .map(|x| x.buffer.trim().to_string())
        .unwrap_or_default();
    match key {
        FieldKey::Limit => {
            let old = st.draft().storage_limit_gb;
            let v = text.parse::<u64>().ok().map(|x| x.clamp(1, 2048));
            if let Some(v) = v {
                st.draft_mut().storage_limit_gb = v;
                if v != old {
                    st.settings_dirty = true;
                }
            }
            let shown = st.draft().storage_limit_gb.to_string();
            if let Some(f) = st.fields.get_mut(&key) {
                f.buffer = shown;
            }
        }
        FieldKey::MaxSeconds => {
            let old = st.draft().max_clip_seconds;
            let v = text.parse::<u32>().ok().map(|x| x.clamp(5, 300));
            if let Some(v) = v {
                st.draft_mut().max_clip_seconds = v;
                if v != old {
                    st.settings_dirty = true;
                }
            }
            let shown = st.draft().max_clip_seconds.to_string();
            if let Some(f) = st.fields.get_mut(&key) {
                f.buffer = shown;
            }
        }
        FieldKey::Bitrate => {
            let old = st.draft().bitrate_mbps;
            let v = text.parse::<u32>().ok().map(|x| x.clamp(2, 200));
            if let Some(v) = v {
                st.draft_mut().bitrate_mbps = v;
                if v != old {
                    st.settings_dirty = true;
                }
            }
            let shown = st.draft().bitrate_mbps.to_string();
            if let Some(f) = st.fields.get_mut(&key) {
                f.buffer = shown;
            }
        }
        FieldKey::CustomFpsRecord | FieldKey::CustomFpsReplay => {
            let record = key == FieldKey::CustomFpsRecord;
            let old = if record {
                st.draft().record_mode().fps
            } else {
                st.draft().replay_mode().fps
            };
            match crate::capture_mode::validate_custom_fps(&text) {
                Ok(n) => {
                    let fps = crate::capture_mode::FpsSetting::Fixed(n);
                    if fps != old {
                        let s = if record {
                            crate::capture_mode::fps_to_string(fps)
                        } else {
                            replay_fps_to_string(fps)
                        };
                        let d = st.draft_mut();
                        if record {
                            d.record_fps = s;
                            d.fps = n;
                        } else {
                            d.replay_fps = s;
                        }
                        st.settings_dirty = true;
                    }
                    if let Some(f) = st.fields.get_mut(&key) {
                        f.buffer = n.to_string();
                    }
                }
                Err(msg) => {
                    st.error(msg);
                    if let Some(f) = st.fields.get_mut(&key) {
                        f.buffer = if record {
                            custom_fps_text(old)
                        } else {
                            custom_replay_fps_text(old)
                        };
                    }
                }
            }
        }
        FieldKey::ClipKey | FieldKey::RecordKey | FieldKey::ShotKey | FieldKey::ShowKey => {
            if let Some(norm) = normalize_hotkey(&text) {
                let d = st.draft_mut();
                let slot = match key {
                    FieldKey::ClipKey => &mut d.shortcut_clip,
                    FieldKey::RecordKey => &mut d.shortcut_record,
                    FieldKey::ShotKey => &mut d.shortcut_screenshot,
                    _ => &mut d.shortcut_show,
                };
                if *slot != norm {
                    *slot = norm.clone();
                    st.settings_dirty = true;
                }
                if let Some(f) = st.fields.get_mut(&key) {
                    f.buffer = norm;
                }
            } else {
                let old = match key {
                    FieldKey::ClipKey => st.draft().shortcut_clip,
                    FieldKey::RecordKey => st.draft().shortcut_record,
                    FieldKey::ShotKey => st.draft().shortcut_screenshot,
                    _ => st.draft().shortcut_show,
                };
                st.error("Shortcut not recognized. Use e.g. F8 or Ctrl+Shift+F8 - restored the previous shortcut.");
                if let Some(f) = st.fields.get_mut(&key) {
                    f.buffer = old;
                }
            }
        }
        FieldKey::LibraryRoot => {
            let target = text.clone();
            let current = st.snapshot.root.clone();
            if target.is_empty() || target == current {
                if let Some(f) = st.fields.get_mut(&key) {
                    f.buffer = current;
                }
            } else {
                if st.snapshot.recording {
                    st.error("Stop the recording before changing the library folder.");
                    if let Some(f) = st.fields.get_mut(&key) {
                        f.buffer = current;
                    }
                } else if start_engine_action(st, EngineAction::SwitchRoot(PathBuf::from(&target)))
                {
                    if let Some(f) = st.fields.get_mut(&key) {
                        f.buffer = target;
                    }
                } else if let Some(f) = st.fields.get_mut(&key) {
                    f.buffer = current;
                }
            }
        }
        FieldKey::Search => {}
    }
    if keep_focus && !matches!(key, FieldKey::LibraryRoot) {
        if key == FieldKey::Limit
            || key == FieldKey::MaxSeconds
            || key == FieldKey::Bitrate
            || key == FieldKey::CustomFpsRecord
            || key == FieldKey::CustomFpsReplay
        {
            let shown = match key {
                FieldKey::Limit => st.draft().storage_limit_gb.to_string(),
                FieldKey::MaxSeconds => st.draft().max_clip_seconds.to_string(),
                FieldKey::Bitrate => st.draft().bitrate_mbps.to_string(),
                FieldKey::CustomFpsRecord => custom_fps_text(st.draft().record_mode().fps),
                _ => custom_fps_text(st.draft().replay_mode().fps),
            };
            if let Some(f) = st.fields.get_mut(&key) {
                f.buffer = shown;
            }
        }
    } else {
        st.editing_key = None;
        st.capture_keys = false;
        st.key_preview.clear();
    }
}

fn discard_edit(st: &mut AppState) {
    let Some(key) = st.editing_key.take() else {
        return;
    };
    st.capture_keys = false;
    st.key_preview.clear();
    let s = st.draft();
    let restore = match key {
        FieldKey::Limit => s.storage_limit_gb.to_string(),
        FieldKey::MaxSeconds => s.max_clip_seconds.to_string(),
        FieldKey::Bitrate => s.bitrate_mbps.to_string(),
        FieldKey::CustomFpsRecord => custom_fps_text(s.record_mode().fps),
        FieldKey::CustomFpsReplay => custom_fps_text(s.replay_mode().fps),
        FieldKey::ClipKey => s.shortcut_clip,
        FieldKey::RecordKey => s.shortcut_record,
        FieldKey::ShotKey => s.shortcut_screenshot,
        FieldKey::ShowKey => s.shortcut_show,
        FieldKey::LibraryRoot => st.snapshot.root.clone(),
        FieldKey::Search => String::new(),
    };
    if let Some(f) = st.fields.get_mut(&key) {
        f.buffer = restore;
    }
}

fn start_engine_action(st: &mut AppState, action: EngineAction) -> bool {
    if ENGINE_ACTION_RUNNING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        st.toast("Another library operation is still running…");
        return false;
    }
    let engine = Arc::clone(&st.engine);
    let hwnd = st.hwnd.0 as usize;
    let spawned = std::thread::Builder::new()
        .name("clipvault-ui-engine-action".into())
        .spawn(move || {
            struct Reset(bool);
            impl Drop for Reset {
                fn drop(&mut self) {
                    if self.0 {
                        ENGINE_ACTION_RUNNING.store(false, std::sync::atomic::Ordering::Release);
                    }
                }
            }
            let mut reset = Reset(true);
            let result: std::result::Result<String, String> = match &action {
                EngineAction::SaveSettings(settings) => engine
                    .save_settings((**settings).clone())
                    .map(|_| "Settings saved".to_string())
                    .map_err(|e| format!("Could not save settings: {e}")),
                EngineAction::SwitchRoot(root) => engine
                    .switch_root(root)
                    .map(|_| format!("Library moved to {}", root.display()))
                    .map_err(|e| format!("Could not use that library folder: {e}")),
                EngineAction::RemoveItem(id) => {
                    if engine.remove_item(id) {
                        Ok("Capture deleted".into())
                    } else {
                        Err("Could not delete the capture".into())
                    }
                }
                EngineAction::Favorite(id, fav) => {
                    if engine.set_favorite(id, *fav) {
                        Ok(if *fav {
                            "Added to Favorites - automatic cleanup will skip it".into()
                        } else {
                            "Removed from Favorites".into()
                        })
                    } else {
                        Err("Could not update the favorite".into())
                    }
                }
                EngineAction::MarkTargetAsGame => engine
                    .mark_target_as_game()
                    .map(|name| format!("Added {name} to the game catalog"))
                    .map_err(|e| format!("Could not add this app as a game: {e}")),
                EngineAction::ResetCatalog => engine
                    .reset_catalog()
                    .map(|_| "Game catalog restored".into())
                    .map_err(|e| format!("Could not reset catalog: {e}")),
            };
            let snapshot = engine.snapshot();
            let payload = Box::into_raw(Box::new((action, snapshot, result)));
            if unsafe {
                PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    WM_ENGINE_ACTION_DONE,
                    WPARAM(0),
                    LPARAM(payload as isize),
                )
            }
            .is_ok()
            {
                // Keep the single-action gate closed until the UI has adopted this result.
                reset.0 = false;
            } else {
                unsafe {
                    drop(Box::from_raw(payload));
                }
            }
        });
    if let Err(error) = spawned {
        ENGINE_ACTION_RUNNING.store(false, std::sync::atomic::Ordering::Release);
        st.error(format!(
            "Could not start background library operation: {error}"
        ));
        return false;
    }
    st.toast("Working in the background…");
    st.invalidate();
    true
}

fn save_settings(st: &mut AppState) {
    if st.editing_key.is_some() {
        let editing_library_root = st.editing_key == Some(FieldKey::LibraryRoot);
        commit_field(st, false);
        if editing_library_root {
            return;
        }
    }
    let dirty_before = st.settings_dirty;
    if !dirty_before {
        st.toast("Settings are already up to date");
        return;
    }
    let Some(draft) = st.settings_draft.clone() else {
        st.toast("No changes to save");
        return;
    };
    let _ = start_engine_action(st, EngineAction::SaveSettings(Box::new(draft)));
}
fn set_toggle(st: &mut AppState, key: u8, val: bool) {
    let d = st.draft_mut();
    match key {
        0 => d.capture_cursor = val,
        1 => d.direct_capture = val,
        2 => d.microphone = val,
        3 => d.system_audio = val,
        4 => d.auto_delete = val,
        5 => d.start_with_windows = val,
        6 => d.clip_any_target = val,
        7 => d.close_to_tray = val,
        8 => d.confirm_exit_while_recording = val,
        _ => {}
    }
    st.settings_dirty = true;
}

fn create_clip(st: &mut AppState) {
    // Do not refresh target discovery or acquire replay-buffer locks in the window
    // procedure. F8 queues all preparation and saving on a dedicated worker thread.
    if st.snapshot.recording {
        st.toast("A recording is already in progress - stop it first");
        return;
    }
    if st.settings_dirty {
        st.error("Save or discard your unsaved settings before capturing");
        return;
    }
    let started = st.engine.capture_replay_clip_async();
    // Keep the last background-published snapshot; never acquire engine locks on F8.
    st.selected = None;
    if started {
        st.toast("Preparing the replay clip in the background…");
    } else {
        st.error(st.snapshot.status.clone());
    }
    st.invalidate();
}
fn toggle_record(st: &mut AppState) {
    // Target discovery and recorder setup are performed by the engine's worker;
    // the window procedure only consults the last posted snapshot.
    if st.snapshot.recording {
        st.engine.stop_recording();
        st.refresh();
        st.toast(st.snapshot.status.clone());
        st.invalidate();
        return;
    }
    if st.settings_dirty {
        st.error("Save or discard your unsaved settings before capturing");
        return;
    }
    if st.engine.start_recording_async() {
        st.toast("Starting recording…");
    } else {
        st.error(st.snapshot.status.clone());
    }
    st.invalidate();
}
fn take_screenshot(st: &mut AppState) {
    if st.settings_dirty {
        st.error("Save or discard your unsaved settings before capturing");
        return;
    }
    if st.engine.take_screenshot_async() {
        st.toast("Taking screenshot in the background…");
    } else {
        st.error(st.snapshot.status.clone());
    }
    st.invalidate();
}
fn run_action(st: &mut AppState, action: Action) {
    match action {
        Action::Tab(tab) => {
            st.tab = tab;
            st.scroll = 0;
            st.selected = None;
            if tab == Tab::Games {
                st.filter_game = None;
            }
        }
        Action::Clip => create_clip(st),
        Action::Record => toggle_record(st),
        Action::Screenshot => take_screenshot(st),
        Action::OpenFolder => {
            let p = PathBuf::from(&st.snapshot.root);
            let _ = std::fs::create_dir_all(&p);
            open_path(&p);
        }
        Action::OpenFile(id) => {
            if let Some(item) = st.snapshot.library.items.iter().find(|i| i.id == id) {
                let p = st.item_path(item);
                if p.exists() {
                    open_path(&p);
                } else {
                    st.error("This file is no longer on disk");
                }
            }
        }
        Action::Reveal(id) => {
            if let Some(item) = st.snapshot.library.items.iter().find(|i| i.id == id) {
                reveal_path(&st.item_path(item));
            }
        }
        Action::CopyPath(id) => {
            if let Some(item) = st.snapshot.library.items.iter().find(|i| i.id == id) {
                let p = st.item_path(item).to_string_lossy().to_string();
                if set_clipboard(st.hwnd, &p) {
                    st.toast("File path copied to clipboard");
                } else {
                    st.error("The clipboard is busy - try again");
                }
            }
        }
        Action::Delete(id) => {
            if let Some(item) = st
                .snapshot
                .library
                .items
                .iter()
                .find(|i| i.id == id)
                .cloned()
            {
                let msg = windows::core::HSTRING::from(format!("Permanently delete this {} from '{}'?\n\n{}\n\nThis removes the file from disk.", if item.kind == "screenshot" { "screenshot" } else { "clip" }, item.game, st.item_path(&item).display()));
                let yes = unsafe {
                    MessageBoxW(
                        Some(st.hwnd),
                        &msg,
                        &windows::core::HSTRING::from("Delete capture"),
                        MB_YESNO | windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING,
                    ) == IDYES
                };
                if yes
                    && start_engine_action(st, EngineAction::RemoveItem(id.clone()))
                    && st.selected.as_deref() == Some(&id)
                {
                    st.selected = None;
                }
            }
        }
        Action::Favorite(id, fav) => {
            let _ = start_engine_action(st, EngineAction::Favorite(id, fav));
        }
        Action::CardMenu(id) => {
            card_menu(st, &id);
            return;
        }
        Action::OpenPreview(id) => {
            // Opening a clip preview starts the built-in player; screenshots use the image preview.
            let item = st
                .snapshot
                .library
                .items
                .iter()
                .find(|i| i.id == id)
                .cloned();
            if let Some(item) = item.filter(|i| i.kind == "clip") {
                let path = st.item_path(&item);
                if path.exists() {
                    match crate::player::ClipPlayer::open_for_window(&path, st.hwnd) {
                        Ok(p) => {
                            st.selected = Some(id.clone());
                            st.player = Some((
                                id,
                                PlayerState {
                                    player: p,
                                    last_render: std::time::Instant::now(),
                                    error: None,
                                    paint_window_started: std::time::Instant::now(),
                                    paint_frames: 0,
                                    paint_total: std::time::Duration::ZERO,
                                    paint_max: std::time::Duration::ZERO,
                                },
                            ));
                        }
                        Err(e) => {
                            st.selected = Some(id);
                            st.error(format!(
                                "This clip could not be opened in the built-in player: {e:#}"
                            ));
                        }
                    }
                } else {
                    st.selected = Some(id);
                    st.player = None;
                    st.error("This file is no longer on disk");
                }
            } else {
                st.selected = Some(id);
                st.player = None;
            }
        }
        Action::HoverPreview(_) => {}
        Action::ClosePreview => {
            close_preview(st);
        }
        Action::PlayerTogglePlay => {
            if let Some((_, ps)) = st.player.as_mut() {
                ps.player.toggle();
                ps.last_render = std::time::Instant::now();
            }
        }
        Action::PlayerSeek(frac) => {
            if let Some((_, ps)) = st.player.as_mut() {
                let d = ps.player.duration.max(0.0);
                let target = if ps.player.ended && frac >= 0.999 {
                    0.0
                } else {
                    frac.clamp(0.0, 1.0) * d
                };
                ps.player.seek_to(target);
                ps.player.tick();
                ps.last_render = std::time::Instant::now();
            }
        }
        Action::PlayerMute => {
            if let Some((_, ps)) = st.player.as_mut() {
                ps.player.toggle_mute();
            }
        }
        Action::PlayerBack => {
            if let Some((_, ps)) = st.player.as_mut() {
                let t = (ps.player.current_time - 5.0).max(0.0);
                ps.player.seek_to(t);
            }
        }
        Action::PlayerForward => {
            if let Some((_, ps)) = st.player.as_mut() {
                let t = (ps.player.current_time + 5.0).min(ps.player.duration.max(0.0));
                ps.player.seek_to(t);
            }
        }
        Action::PlayerReplay => {
            if let Some((_, ps)) = st.player.as_mut() {
                ps.player.seek_to(0.0);
                ps.player.set_playing(true);
                ps.last_render = std::time::Instant::now();
            }
        }
        Action::SaveSettings => save_settings(st),
        Action::ResetRoot => {
            let default_root = crate::library::default_library_root();
            if st.snapshot.recording {
                st.error("Stop the recording before changing the library folder.");
            } else {
                let _ = start_engine_action(st, EngineAction::SwitchRoot(default_root));
            }
        }
        Action::PickRoot => {
            // Browse replaces the path being edited. Do not commit it first: committing a
            // LibraryRoot field can synchronously move/re-index the library before the dialog.
            if st.editing_key.is_some() {
                discard_edit(st);
            }
            start_folder_picker(st);
        }
        Action::MarkTargetAsGame => {
            let _ = start_engine_action(st, EngineAction::MarkTargetAsGame);
        }
        Action::ResetGames => {
            let _ = start_engine_action(st, EngineAction::ResetCatalog);
        }
        Action::SetEncoder(v) => {
            if st.draft().encoder != v {
                st.draft_mut().encoder = v;
                st.settings_dirty = true;
            }
        }
        Action::SetModeFps(record, fps) => {
            let d = st.draft();
            let cur = if record {
                d.record_mode().fps
            } else {
                d.replay_mode().fps
            };
            if cur != fps {
                let s = if record {
                    crate::capture_mode::fps_to_string(fps)
                } else {
                    replay_fps_to_string(fps)
                };
                let d = st.draft_mut();
                if record {
                    d.record_fps = s.clone();
                    if let Some(n) = fps.nominal() {
                        d.fps = n;
                    }
                } else {
                    d.replay_fps = s;
                }
                st.settings_dirty = true;
            }
            // Refresh the custom-FPS text box for this mode.
            let key = if record {
                FieldKey::CustomFpsRecord
            } else {
                FieldKey::CustomFpsReplay
            };
            let shown = if record {
                custom_fps_text(fps)
            } else {
                custom_replay_fps_text(fps)
            };
            if let Some(f) = st.fields.get_mut(&key) {
                f.buffer = shown;
            }
        }
        Action::SetModeResolution(record, res) => {
            let d = st.draft();
            let cur = if record {
                d.record_mode().resolution
            } else {
                d.replay_mode().resolution
            };
            if cur != res {
                let s = crate::capture_mode::resolution_to_string(res);
                let d = st.draft_mut();
                if record {
                    d.record_resolution = s;
                } else {
                    d.replay_resolution = s;
                }
                st.settings_dirty = true;
            }
        }
        Action::SetBitrateMode(mode) => {
            let d = st.draft();
            if d.bitrate_mode != mode.key() {
                let prev = d.bitrate_mode.clone();
                let d = st.draft_mut();
                d.bitrate_mode = mode.key().into();
                // Switching to custom starts from the recommended value so the field is sensible.
                if prev != "custom" && mode == crate::capture_mode::BitrateMode::Custom {
                    d.bitrate_mbps = crate::capture_mode::recommended_bitrate_mbps(
                        d.replay_mode().resolution,
                        d.replay_mode().fps,
                    );
                }
                st.settings_dirty = true;
            }
        }
        Action::SetPreviewFps(v) => {
            if [10, 15, 30].contains(&v) && st.draft().preview_fps != v {
                st.draft_mut().preview_fps = v;
                st.settings_dirty = true;
            }
        }
        Action::SetQuality(v) => {
            if st.draft().quality != v {
                st.draft_mut().quality = v;
                st.settings_dirty = true;
            }
        }
        Action::SetToggle(k, v) => set_toggle(st, k, v),
        Action::SelectGpu(id) => {
            if st.draft().gpu != id {
                st.draft_mut().gpu = id;
                st.settings_dirty = true;
            }
        }
        Action::SelectAudio(name) => {
            if st.draft().microphone_device != name {
                st.draft_mut().microphone_device = name;
                st.settings_dirty = true;
            }
        }
        Action::ExportSettings => {
            let s = st.draft();
            let path = PathBuf::from(&st.snapshot.root).join("settings-export.json");
            if let Err(e) = std::fs::write(&path, serde_json::to_vec_pretty(&s).unwrap_or_default())
            {
                st.error(format!("Export failed: {e}"));
            } else {
                open_path(&path);
                st.toast(format!("Settings exported to {}", path.display()));
            }
        }
        Action::ImportSettings => {
            let path = PathBuf::from(&st.snapshot.root).join("settings-export.json");
            match std::fs::read(&path) {
                Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
                    Ok(imported) => {
                        let mut imported = imported.sanitized();
                        imported.library_root = st.snapshot.root.clone();
                        st.settings_draft = Some(imported);
                        st.settings_dirty = true;
                        st.editing_key = None;
                        st.reset_editable_fields();
                        st.editing_key = None;
                        st.sync_fields();
                        st.toast("Settings imported - review and press Save changes");
                    }
                    Err(_) => {
                        st.error("settings-export.json is not a valid ClipVault settings profile")
                    }
                },
                Err(_) => st.error(format!(
                    "No settings-export.json found in {}",
                    st.snapshot.root
                )),
            }
        }
        Action::GameFolder(name) => {
            st.tab = Tab::Clips;
            st.filter_game = Some(name);
            st.scroll = 0;
        }
        Action::RevealFolder(path) => {
            let _ = std::fs::create_dir_all(&path);
            open_path(&path);
        }
        Action::ClearFilter => {
            st.filter_game = None;
            st.scroll = 0;
        }
        Action::DiscardSettings => {
            st.settings_draft = None;
            st.settings_dirty = false;
            st.editing_key = None;
            st.capture_keys = false;
            st.key_preview.clear();
            st.reset_editable_fields();
            st.toast("Unsaved settings changes discarded");
        }
        Action::EditField(key) => {
            if st.editing_key.is_some() && st.editing_key != Some(key) {
                commit_field(st, false);
            }
            st.editing_key = Some(key);
            st.capture_keys = false;
            if let Some(f) = st.fields.get_mut(&key) {
                st.original_edit = f.buffer.clone();
            }
        }
        Action::CommitField => {
            commit_field(st, false);
            st.invalidate();
        }
        Action::OpenGpuMenu(anchor) => {
            gpu_menu(st, anchor);
        }
        Action::OpenAudioMenu(anchor) => {
            audio_menu(st, anchor);
        }
    }
    st.invalidate();
}

fn card_menu(st: &mut AppState, id: &str) {
    let Some(item) = st
        .snapshot
        .library
        .items
        .iter()
        .find(|i| i.id == id)
        .cloned()
    else {
        return;
    };
    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let h = |s: &str| windows::core::HSTRING::from(s);
        let _ = AppendMenuW(menu, MF_STRING, 1, &h("Open in media player"));
        let _ = AppendMenuW(menu, MF_STRING, 2, &h("Show in folder"));
        let _ = AppendMenuW(menu, MF_STRING, 3, &h("Copy file path"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            4,
            &h(if item.favorite {
                "Remove from Favorites"
            } else {
                "Add to Favorites"
            }),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 5, &h("Delete permanently."));
        let mut pt = windows::Win32::Foundation::POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(st.hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            st.hwnd,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(menu);
        chosen
    };
    match cmd {
        1 => run_action(st, Action::OpenFile(id.to_string())),
        2 => run_action(st, Action::Reveal(id.to_string())),
        3 => run_action(st, Action::CopyPath(id.to_string())),
        4 => run_action(st, Action::Favorite(id.to_string(), !item.favorite)),
        5 => run_action(st, Action::Delete(id.to_string())),
        _ => {}
    }
}
fn gpu_menu(st: &mut AppState, anchor: RECT) {
    let adapters = st.snapshot.adapters.clone();
    let current = st.draft().gpu;
    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let h = |s: &str| windows::core::HSTRING::from(s);
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            1,
            &h("Auto - best available GPU (recommended)"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        for (i, a) in adapters.iter().enumerate() {
            let label = format!(
                "{}  -  {} ? {} MB",
                a.name, a.description, a.dedicated_vram_mb
            );
            let _ = AppendMenuW(menu, MF_STRING, 100 + i, &h(&label));
        }
        let _ = st.hwnd;
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            anchor.left,
            anchor.bottom,
            Some(0),
            st.hwnd,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(menu);
        chosen
    };
    if cmd == 1 {
        run_action(st, Action::SelectGpu("Auto".into()));
    } else if cmd >= 100 {
        if let Some(a) = adapters.get((cmd - 100) as usize) {
            let _ = current;
            run_action(st, Action::SelectGpu(a.id.clone()));
        }
    }
}
fn audio_menu(st: &mut AppState, anchor: RECT) {
    let devices = st.snapshot.audio_devices.clone();
    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let h = |s: &str| windows::core::HSTRING::from(s);
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            1,
            &h("Default - system default microphone"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        for (i, a) in devices.iter().enumerate() {
            let label = if a.is_default {
                format!("{}  (default)", a.name)
            } else {
                a.name.clone()
            };
            let _ = AppendMenuW(menu, MF_STRING, 100 + i, &h(&label));
        }
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            anchor.left,
            anchor.bottom,
            Some(0),
            st.hwnd,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(menu);
        chosen
    };
    if cmd == 1 {
        run_action(st, Action::SelectAudio("Default".into()));
    } else if cmd >= 100 {
        if let Some(a) = devices.get((cmd - 100) as usize) {
            run_action(st, Action::SelectAudio(a.name.clone()));
        }
    }
}

// ---------- thumbnails (WIC) ----------

fn fit_size(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (1, 1);
    }
    let s = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    (
        (w as f64 * s).round().max(1.0) as u32,
        (h as f64 * s).round().max(1.0) as u32,
    )
}
fn load_image_wic(path: &Path, max_w: u32, max_h: u32, direct_no_upscale: bool) -> Option<Thumb> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGR, IWICImagingFactory,
        WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnLoad,
    };
    unsafe {
        let factory: IWICImagingFactory = windows::Win32::System::Com::CoCreateInstance(
            &CLSID_WICImagingFactory,
            None,
            windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
        )
        .ok()?;
        let wide: Vec<u16> = path
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                windows::Win32::Foundation::GENERIC_ACCESS_RIGHTS(
                    windows::Win32::Foundation::GENERIC_READ.0,
                ),
                WICDecodeMetadataCacheOnLoad,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        let (tw, th) = if direct_no_upscale && w <= max_w && h <= max_h {
            (w, h)
        } else {
            fit_size(w, h, max_w, max_h)
        };
        let mut pixels = vec![0u8; (tw as usize) * (th as usize) * 4];
        let stride = tw * 4;
        if tw == w && th == h {
            let converter = factory.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppBGR,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            converter
                .CopyPixels(std::ptr::null(), stride, &mut pixels)
                .ok()?;
        } else {
            let scaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(&frame, tw, th, WICBitmapInterpolationModeFant)
                .ok()?;
            let converter = factory.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &scaler,
                    &GUID_WICPixelFormat32bppBGR,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            converter
                .CopyPixels(std::ptr::null(), stride, &mut pixels)
                .ok()?;
        }
        Some(Thumb {
            width: tw,
            height: th,
            pixels,
        })
    }
}
fn draw_thumb(hdc: HDC, x: i32, y: i32, w: i32, h: i32, t: &Thumb) {
    if t.width == 0 || t.height == 0 || t.pixels.is_empty() {
        return;
    }
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: t.width as i32,
                biHeight: -(t.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let _ = SetStretchBltMode(hdc, COLORONCOLOR);
        let _ = StretchDIBits(
            hdc,
            x,
            y,
            w,
            h,
            0,
            0,
            t.width as i32,
            t.height as i32,
            Some(t.pixels.as_ptr() as *const _),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}
fn draw_thumb_cover(hdc: HDC, x: i32, y: i32, w: i32, h: i32, t: &Thumb) {
    if t.width == 0 || t.height == 0 || w <= 0 || h <= 0 || t.pixels.is_empty() {
        return;
    }
    let dest_ratio = w as f64 / h as f64;
    let src_ratio = t.width as f64 / t.height as f64;
    let (src_x, src_y, src_w, src_h) = if src_ratio > dest_ratio {
        let crop_w = ((t.height as f64 * dest_ratio).round() as u32).clamp(1, t.width);
        ((t.width - crop_w) / 2, 0, crop_w, t.height)
    } else {
        let crop_h = ((t.width as f64 / dest_ratio).round() as u32).clamp(1, t.height);
        (0, (t.height - crop_h) / 2, t.width, crop_h)
    };
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: t.width as i32,
                biHeight: -(t.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let _ = SetStretchBltMode(hdc, COLORONCOLOR);
        let _ = StretchDIBits(
            hdc,
            x,
            y,
            w,
            h,
            src_x as i32,
            src_y as i32,
            src_w as i32,
            src_h as i32,
            Some(t.pixels.as_ptr() as *const _),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}
fn ensure_thumb(st: &mut AppState, item: &MediaItem) -> Option<Thumb> {
    if let Some(entry) = st.thumbs.get(&item.id) {
        return entry.as_ref().cloned();
    }
    // Video decoding happens on the thumbnail worker, never during a paint callback.
    if item.kind == "clip" {
        return None;
    }
    let loaded = if item.kind == "screenshot" {
        load_image_wic(&st.item_path(item), 520, 300, false)
    } else {
        None
    };
    st.thumbs.insert(item.id.clone(), loaded.clone());
    loaded
}
fn spawn_thumbs(st: &mut AppState) {
    let pending: Vec<(String, PathBuf)> = st
        .snapshot
        .library
        .items
        .iter()
        .filter(|i| {
            matches!(i.kind.as_str(), "screenshot" | "clip")
                && !st.thumbs.contains_key(&i.id)
                && i.exists
        })
        .take(4)
        .map(|i| (i.id.clone(), st.item_path(i)))
        .collect();
    if pending.is_empty() {
        return;
    }
    for (id, _) in &pending {
        st.thumbs.insert(id.clone(), None);
    }
    let hwnd = st.hwnd;
    let _ = hwnd.0 as usize;
    std::thread::spawn(move || {
        for (id, path) in pending {
            let loaded = if path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("png"))
                .unwrap_or(false)
            {
                load_image_wic(&path, 520, 300, false)
            } else {
                load_video_thumb(&path)
            };
            THUMB_QUEUE.lock().unwrap().push((id, loaded));
            if let Ok(map) = THUMB_HWND.lock() {
                if *map != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(*map as *mut _)),
                            WM_COPYDATA_LITE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
        }
    });
}
fn load_video_thumb(path: &Path) -> Option<Thumb> {
    let mut player = crate::player::ClipPlayer::open_silent(path, 10).ok()?;
    let frame = player.frame.take()?;
    Some(Thumb {
        width: frame.width,
        height: frame.height,
        pixels: frame.bgra.clone(),
    })
}
static THUMB_QUEUE: std::sync::Mutex<Vec<(String, Option<Thumb>)>> =
    std::sync::Mutex::new(Vec::new());
static THUMB_HWND: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
fn drain_thumbs(st: &mut AppState) -> bool {
    let items: Vec<(String, Option<Thumb>)> = {
        let mut q = THUMB_QUEUE.lock().unwrap();
        std::mem::take(&mut *q)
    };
    if items.is_empty() {
        return false;
    }
    for (id, t) in items {
        if st.snapshot.library.items.iter().any(|i| i.id == id) {
            st.thumbs.insert(id, t);
        }
    }
    true
}

// ---------- window ----------

thread_local! {
    static THREAD_STATE: std::cell::RefCell<Option<Box<AppState>>> = const { std::cell::RefCell::new(None) };
}
fn with_state<R>(f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
    // A modal dialog (MessageBoxW, TrackPopupMenu) pumps messages on this same thread while
    // the caller still holds the state borrow, so the window proc can re-enter here. Ignoring
    // the nested call keeps the modal's message loop alive instead of panicking on a second
    // borrow (which used to close the whole app, e.g. when deleting a capture).
    THREAD_STATE.with(|s| match s.try_borrow_mut() {
        Ok(mut state) => state.as_mut().map(|st| f(st)),
        Err(_) => None,
    })
}

static TRAY_ICON: Mutex<isize> = Mutex::new(0);
static TRAY_HWND: Mutex<u64> = Mutex::new(0);

fn tray_command(hwnd: HWND, id: u32) {
    let Some(st) = with_state(|st| {
        match id {
            1 => show_main_window(st, hwnd),
            6 => {
                st.tab = Tab::Settings;
                show_main_window(st, hwnd);
            }
            2 => {
                let was_recording = st.snapshot.recording;
                toggle_record(st);
                if st.snapshot.recording {
                    st.toast("Recording started from tray");
                } else if was_recording {
                    st.toast("Recording stopped - clip saved");
                }
            }
            3 => {
                create_clip(st);
                st.toast(st.snapshot.status.clone());
            }
            4 => {
                take_screenshot(st);
                st.toast(st.snapshot.status.clone());
            }
            5 => {
                // Exit through the same path as the window close button (prompts if recording/dirty).
                st.exit_requested = true;
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            _ => {}
        }
        true
    }) else {
        return;
    };
    let _ = st;
}

fn handle_tray_message(hwnd: HWND) {
    let pos = unsafe { GetMessagePos() };
    let x = ((pos as i16) as i32).max(0);
    let y = (((pos >> 16) as i16) as i32).max(0);
    unsafe {
        let menu = CreatePopupMenu().unwrap_or_default();
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            1,
            &windows::core::HSTRING::from("Open ClipVault"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            6,
            &windows::core::HSTRING::from("Settings"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            3,
            &windows::core::HSTRING::from(&format!(
                "Save clip (previous {}s)",
                with_state(|st| st.snapshot.settings.max_clip_seconds).unwrap_or(30)
            )),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            2,
            &windows::core::HSTRING::from("Start / stop recording"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            4,
            &windows::core::HSTRING::from("Take screenshot"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            5,
            &windows::core::HSTRING::from("Exit ClipVault"),
        );
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TRACK_POPUP_MENU_FLAGS(TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0),
            x,
            y,
            Some(0),
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), 0, WPARAM(0), LPARAM(0));
        if cmd.0 != 0 {
            tray_command(hwnd, cmd.0 as u32);
        }
        let _ = DestroyMenu(menu);
    }
}

fn tray_data(hwnd: HWND, icon: isize) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: windows::Win32::UI::WindowsAndMessaging::HICON(icon as *mut _),
        ..Default::default()
    };
    for (i, ch) in "ClipVault - replay buffer ready".encode_utf16().enumerate() {
        if i < d.szTip.len() - 1 {
            d.szTip[i] = ch;
        }
    }
    d
}

fn tray_add(hwnd: HWND, icon: isize) -> bool {
    unsafe {
        let data = tray_data(hwnd, icon);
        let ok = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
        if ok {
            let mut ver = tray_data(hwnd, icon);
            ver.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &ver);
        }
        ok
    }
}

fn tray_remove(hwnd: HWND, icon: isize) {
    unsafe {
        let data = tray_data(hwnd, icon);
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn tray_notify(hwnd: HWND, icon: isize, title: &str, body: &str) {
    unsafe {
        let mut d = tray_data(hwnd, icon);
        d.uFlags = NIF_INFO | NIF_ICON | NIF_TIP;
        for (i, ch) in title.encode_utf16().enumerate() {
            if i < d.szInfoTitle.len() - 1 {
                d.szInfoTitle[i] = ch;
            }
        }
        for (i, ch) in body.encode_utf16().enumerate() {
            if i < d.szInfo.len() - 1 {
                d.szInfo[i] = ch;
            }
        }
        d.dwInfoFlags = NIIF_INFO;
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

fn show_main_window(st: &mut AppState, hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    st.refresh();
    st.invalidate();
}

pub fn run(engine: Arc<Engine>, _root: PathBuf) -> Result<()> {
    crate::log::info("UI startup: entering native window setup");
    unsafe {
        if SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
        .is_err()
        {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetProcessDPIAware();
        }
        let hinstance = GetModuleHandleW(None)?;
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        // Load the app icon from beside the installed executable for the window and tray.
        let icon_path = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("clipvault.ico")));
        let icon = icon_path
            .and_then(|path| {
                use std::os::windows::ffi::OsStrExt;
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                LoadImageW(
                    None,
                    PCWSTR(wide.as_ptr()),
                    IMAGE_ICON,
                    (GetSystemMetrics(SM_CXICON) * 3 / 2).max(1),
                    (GetSystemMetrics(SM_CYICON) * 3 / 2).max(1),
                    LR_LOADFROMFILE,
                )
                .ok()
                .map(|handle| windows::Win32::UI::WindowsAndMessaging::HICON(handle.0))
            })
            .unwrap_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());
        APP_ICON_HANDLE.store(icon.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance.into(),
            hIcon: icon,
            hCursor: cursor,
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: CLASS_NAME,
            hIconSm: icon,
        };
        let _ = RegisterClassExW(&class);
        crate::log::info("UI startup: registering window class and creating dashboard window");
        let hwnd = CreateWindowExW(
            Default::default(),
            CLASS_NAME,
            w!("ClipVault"),
            WS_OVERLAPPEDWINDOW,
            110,
            70,
            1320,
            860,
            None,
            None,
            Some(hinstance.into()),
            None,
        )?;
        *THUMB_HWND.lock().unwrap() = hwnd.0 as usize as u64;
        // Center on the work area of the primary monitor.
        let mut wa = RECT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETWORKAREA,
            0,
            Some(&mut wa as *mut _ as *mut _),
            windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let w = 1320;
        let h = 860;
        let x = wa.left + ((wa.right - wa.left - w) / 2).max(0);
        let y = wa.top + ((wa.bottom - wa.top - h) / 2).max(0);
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
            hwnd,
            None,
            x,
            y,
            w,
            h,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
        );
        let value = 1i32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &value as *const _ as *const _,
            4,
        );
        crate::log::info(format!(
            "UI startup: dashboard HWND created ({})",
            hwnd.0 as usize
        ));
        crate::log::info("UI startup: constructing dashboard state and initial snapshot");
        let state = Box::new(AppState::new(engine, hwnd));
        crate::log::info("UI startup: dashboard state ready");
        let ptr = state.as_ref() as *const AppState as isize;
        THREAD_STATE.with(|s| {
            *s.borrow_mut() = Some(state);
        });
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        // This timer handles controls, library state and background work. Video frames
        // arrive independently through WM_CLIPVAULT_PLAYER_FRAME.
        let _ = SetTimer(Some(hwnd), TIMER_TICK, 16, None);
        *TRAY_ICON.lock().unwrap() = icon.0 as isize;
        *TRAY_HWND.lock().unwrap() = hwnd.0 as usize as u64;
        let tray_ok = tray_add(hwnd, icon.0 as isize);
        crate::log::info(format!(
            "UI startup: tray icon registration complete (success={tray_ok})"
        ));
        with_state(|st| {
            register_hotkeys(st);
            // Show the dashboard immediately. Target discovery and replay startup can
            // enter Win32/COM/audio driver code, so perform them after the message loop
            // is running and never hold up the window thread.
            st.refresh();
            st.invalidate();
            // WinRT capability probing can block during COM/graphics startup. Run it away
            // from the window thread and deliver the result as a posted message.
            let probe_hwnd = st.hwnd.0 as usize;
            let probe = std::thread::Builder::new()
                .name("clipvault-capture-access-probe".into())
                .spawn(move || {
                    let access = winrt::probe_capture_access();
                    let payload = Box::into_raw(Box::new(access));
                    let posted = PostMessageW(
                        Some(HWND(probe_hwnd as *mut _)),
                        WM_CAPTURE_ACCESS_DONE,
                        WPARAM(0),
                        LPARAM(payload as isize),
                    );
                    if posted.is_err() {
                        drop(Box::from_raw(payload));
                    }
                });
            if let Err(e) = probe {
                crate::log::warn(format!("Could not start capture-access probe: {e}"));
            }
            if !BACKGROUND_POLL_RUNNING.swap(true, std::sync::atomic::Ordering::AcqRel) {
                let engine = Arc::clone(&st.engine);
                let hwnd = st.hwnd.0 as usize;
                let spawned = std::thread::Builder::new()
                    .name("clipvault-startup".into())
                    .spawn(move || {
                        struct StartupReset;
                        impl Drop for StartupReset {
                            fn drop(&mut self) {
                                BACKGROUND_POLL_RUNNING
                                    .store(false, std::sync::atomic::Ordering::Release);
                            }
                        }
                        let _reset = StartupReset;
                        engine.set_target_now();
                        engine.refresh_target();
                        // Route startup through the same five-second stable-foreground
                        // debounce used by the periodic target poll.
                        engine.sync_replay_buffer_with_target();
                        let payload = Box::into_raw(Box::new(engine.snapshot()));
                        let posted = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            WM_BACKGROUND_POLL_DONE,
                            WPARAM(1),
                            LPARAM(payload as isize),
                        );
                        if posted.is_err() {
                            drop(Box::from_raw(payload));
                        }
                    });
                if let Err(e) = spawned {
                    BACKGROUND_POLL_RUNNING.store(false, std::sync::atomic::Ordering::Release);
                    crate::log::error(format!(
                        "Could not start background startup initialisation: {e}"
                    ));
                }
            }
        });
        crate::log::info("UI startup: message pump running");
        let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        crate::log::info("UI shutdown: message pump exited; releasing window resources");
        let _ = KillTimer(Some(hwnd), TIMER_TICK);
        tray_remove(hwnd, icon.0 as isize);
        *TRAY_ICON.lock().unwrap() = 0;
        *TRAY_HWND.lock().unwrap() = 0;
        *THUMB_HWND.lock().unwrap() = 0;
        if let Some(mut st) = THREAD_STATE.with(|s| s.borrow_mut().take()) {
            if let Some(rs) = st.render.take() {
                SelectObject(rs.mem_dc, rs.old_bitmap);
                let _ = DeleteObject(rs.bitmap.into());
                let _ = DeleteDC(rs.mem_dc);
            }
        }
        let _ = UnregisterClassW(CLASS_NAME, Some(hinstance.into()));
    }
    Ok(())
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SIZE | WM_EXITSIZEMOVE => {
            with_state(|st| {
                resize_backbuffer(st, hwnd);
                st.refresh();
                st.invalidate();
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            // Keep the vertical-resize cursor while the pointer is over the scrollbar; the
            // default arrow everywhere else. Returning TRUE stops the class cursor.
            let over_bar = with_state(|st| {
                let mut pt = windows::Win32::Foundation::POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut pt);
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                st.scroll_drag.is_some() || scrollbar_hovered(st, pt.x, pt.y)
            })
            .unwrap_or(false);
            unsafe {
                let id = if over_bar { IDC_SIZENS } else { IDC_ARROW };
                if let Ok(cur) = LoadCursorW(None, id) {
                    let _ = SetCursor(Some(cur));
                }
            }
            LRESULT(1)
        }
        WM_PAINT => {
            with_state(|st| paint_window(st, hwnd));
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_CLIPVAULT_PLAYER_FRAME => {
            with_state(|st| {
                if let Some((_, ps)) = st.player.as_mut() {
                    // Release the coalescing gate before reading the snapshot so a frame
                    // published during this handler can schedule one subsequent update.
                    ps.player.acknowledge_frame_notification();
                    ps.player.tick();
                }
                present_player_frame(st, hwnd);
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_TICK => {
            let refresh_needed = with_state(|st| {
                let mut changed = drain_thumbs(st);
                // Capture-target discovery and replay-buffer synchronisation can enter
                // Win32, audio and Media Foundation code. Never run them on the window
                // thread: a slow driver/COM call must not stop the message pump.
                if st.last_background_tick.elapsed() >= std::time::Duration::from_millis(250) {
                    st.last_background_tick = std::time::Instant::now();
                    if !BACKGROUND_POLL_RUNNING.swap(true, std::sync::atomic::Ordering::AcqRel) {
                        let engine = Arc::clone(&st.engine);
                        let hwnd = st.hwnd.0 as usize;
                        let poll_number = BACKGROUND_POLL_COUNT.fetch_add(
                            1,
                            std::sync::atomic::Ordering::Relaxed,
                        ) + 1;
                        let trace_poll = poll_number == 1 || poll_number.is_multiple_of(40);
                        let spawned = std::thread::Builder::new()
                            .name("clipvault-ui-background-poll".into())
                            .spawn(move || {
                                struct PollReset;
                                impl Drop for PollReset {
                                    fn drop(&mut self) {
                                        BACKGROUND_POLL_RUNNING
                                            .store(false, std::sync::atomic::Ordering::Release);
                                    }
                                }
                                let _reset = PollReset;
                                if trace_poll {
                                    crate::log::info(format!(
                                        "UI background poll #{poll_number}: begin"
                                    ));
                                }
                                let phase = std::time::Instant::now();
                                engine.tick();
                                if trace_poll {
                                    crate::log::info(format!(
                                        "UI background poll #{poll_number}: engine tick complete ({:.1} ms)",
                                        phase.elapsed().as_secs_f64() * 1000.0
                                    ));
                                }
                                let phase = std::time::Instant::now();
                                engine.refresh_target();
                                if trace_poll {
                                    crate::log::info(format!(
                                        "UI background poll #{poll_number}: target discovery complete ({:.1} ms)",
                                        phase.elapsed().as_secs_f64() * 1000.0
                                    ));
                                }
                                let phase = std::time::Instant::now();
                                engine.sync_replay_buffer_with_target();
                                if trace_poll {
                                    crate::log::info(format!(
                                        "UI background poll #{poll_number}: replay sync dispatched ({:.1} ms)",
                                        phase.elapsed().as_secs_f64() * 1000.0
                                    ));
                                }
                                let phase = std::time::Instant::now();
                                let snap = engine.snapshot();
                                if trace_poll {
                                    crate::log::info(format!(
                                        "UI background poll #{poll_number}: snapshot complete ({:.1} ms); target='{}' game={} replay={} recording={}",
                                        phase.elapsed().as_secs_f64() * 1000.0,
                                        snap.target.title,
                                        snap.target.is_game,
                                        snap.replay,
                                        snap.recording
                                    ));
                                }
                                // Snapshots are already produced on this worker. Always post
                                // the latest one so UI actions that change library metadata (not
                                // just item counts/status) are reflected without a window-thread clone.
                                let payload = Box::into_raw(Box::new(snap));
                                let posted = unsafe {
                                    PostMessageW(
                                        Some(HWND(hwnd as *mut _)),
                                        WM_BACKGROUND_POLL_DONE,
                                        WPARAM(1),
                                        LPARAM(payload as isize),
                                    )
                                };
                                if posted.is_err() {
                                    unsafe { drop(Box::from_raw(payload)); }
                                }
                            });
                        if let Err(e) = spawned {
                            BACKGROUND_POLL_RUNNING
                                .store(false, std::sync::atomic::Ordering::Release);
                            crate::log::error(format!("Could not start background UI poll: {e}"));
                        }
                    }
                }
                if st
                    .toast
                    .as_ref()
                    .map(|(_, t, _)| t.elapsed().as_secs_f32() > 3.4)
                    .unwrap_or(false)
                {
                    st.toast = None;
                    changed = true;
                }
                // Lazy screenshot thumbnails, only for the items currently visible on screen.
                let pending = st
                    .snapshot
                    .library
                    .items
                    .iter()
                    .filter(|i| {
                        matches!(i.kind.as_str(), "screenshot" | "clip")
                            && !st.thumbs.contains_key(&i.id)
                    })
                    .count();
                if pending > 0 && st.tab != Tab::Settings && st.selected.is_none() {
                    spawn_thumbs(st);
                }
                // Hover previews open on a worker after the pointer settles. This keeps
                // Media Foundation startup off the window thread and guarantees at most one
                // active preview player for the card currently under the pointer.
                if st.hover_requested.is_none() || st.selected.is_some() || st.tab == Tab::Settings {
                    st.hover_player = None;
                    st.hover_open_rx = None;
                    st.hover_attempted = None;
                } else {
                    let wanted = st.hover_requested.clone();
                    let active_id = st.hover_player.as_ref().map(|(id, _)| id.clone());
                    if active_id != wanted {
                        st.hover_player = None;
                    }
                    if let Some(rx) = st.hover_open_rx.take() {
                        match rx.try_recv() {
                            Ok((id, result)) => {
                                if wanted.as_deref() == Some(id.as_str()) {
                                    match result {
                                        Ok(mut preview) => {
                                            preview.set_playing(true);
                                            st.hover_preview_last_tick = std::time::Instant::now();
                                            st.hover_player = Some((id.clone(), preview));
                                            st.hover_attempted = Some(id);
                                            changed = true;
                                        }
                                        Err(error) => {
                                            crate::log::warn(format!("Hover preview could not open: {error}"));
                                            st.hover_attempted = Some(id);
                                        }
                                    }
                                }
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => {
                                st.hover_open_rx = Some(rx);
                            }
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
                        }
                    }
                    if st.hover_open_rx.is_none()
                        && st.hover_player.is_none()
                        && wanted.as_ref() != st.hover_attempted.as_ref()
                        && st.hover_request_since.elapsed() >= std::time::Duration::from_millis(250)
                    {
                        if let Some(id) = wanted {
                            if let Some(item) = st.snapshot.library.items.iter()
                                .find(|item| item.id == id && item.kind == "clip" && item.exists)
                            {
                                let path = st.item_path(item);
                                let fps = st.snapshot.settings.preview_fps.clamp(10, 30);
                                let (tx, rx) = std::sync::mpsc::channel();
                                let worker_id = id.clone();
                                let spawn = std::thread::Builder::new()
                                    .name("clipvault-hover-preview".into())
                                    .stack_size(8 * 1024 * 1024)
                                    .spawn(move || {
                                        let result = crate::player::ClipPlayer::open_silent(&path, fps)
                                            .map_err(|error| format!("{error:#}"));
                                        let _ = tx.send((worker_id, result));
                                    });
                                match spawn {
                                    Ok(_) => st.hover_open_rx = Some(rx),
                                    Err(error) => {
                                        crate::log::warn(format!("Could not start hover preview worker: {error}"));
                                        st.hover_attempted = Some(id);
                                    }
                                }
                            } else {
                                st.hover_attempted = Some(id);
                            }
                        }
                    }
                }
                let preview_interval = std::time::Duration::from_secs_f64(
                    1.0 / st.snapshot.settings.preview_fps.clamp(10, 30) as f64,
                );
                if st.hover_player.is_some()
                    && st.hover_preview_last_tick.elapsed() >= preview_interval
                {
                    if let Some((_, preview)) = st.hover_player.as_mut() {
                        preview.tick();
                    }
                    st.hover_preview_last_tick = std::time::Instant::now();
                    changed = true;
                }
                if let Some((_, ps)) = st.player.as_mut() {
                    ps.player.tick();
                    // Playback controls and timestamps need only a modest refresh cadence.
                    // Video pixels are presented by WM_CLIPVAULT_PLAYER_FRAME on frame arrival.
                    if ps.player.playing
                        && ps.last_render.elapsed() >= std::time::Duration::from_millis(250)
                    {
                        ps.last_render = std::time::Instant::now();
                        changed = true;
                    } else if !ps.player.playing && ps.last_render.elapsed().as_millis() < 500 {
                        changed = true;
                    }
                }
                changed || st.snapshot.recording
            })
            .unwrap_or(false);
            if refresh_needed {
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            with_state(|st| match wparam.0 as i32 {
                HOTKEY_CLIP => create_clip(st),
                HOTKEY_RECORD => toggle_record(st),
                HOTKEY_SHOT => take_screenshot(st),
                HOTKEY_SHOW => unsafe {
                    if IsZoomed(hwnd).as_bool() && IsWindowVisibleBool(hwnd) {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    } else {
                        let _ = ShowWindow(hwnd, SW_SHOW);
                        if IsZoomed(hwnd).as_bool() {
                            let _ = ShowWindow(hwnd, SW_RESTORE);
                        }
                        let _ = SetForegroundWindow(hwnd);
                        st.refresh();
                        st.invalidate();
                    }
                },
                _ => {}
            });
            LRESULT(0)
        }
        WM_CLIPVAULT_REFRESH | WM_REPAINT_LATER => {
            // Engine notifications can arrive while capture or Media Foundation is starting.
            // Do not acquire engine locks or clone the library on the window thread.
            // The background poll obtains and delivers the next snapshot.
            with_state(|st| st.invalidate());
            LRESULT(0)
        }
        WM_COPYDATA_LITE => {
            with_state(|st| {
                if drain_thumbs(st) {
                    st.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_BACKGROUND_POLL_DONE => {
            let payload = lparam.0 as *mut Snapshot;
            if !payload.is_null() {
                let snapshot = unsafe { *Box::from_raw(payload) };
                with_state(|st| {
                    st.refresh_with_snapshot(snapshot);
                    st.invalidate();
                });
            } else if wparam.0 != 0 {
                with_state(|st| st.invalidate());
            }
            LRESULT(0)
        }
        WM_ENGINE_ACTION_DONE => {
            let payload =
                lparam.0 as *mut (EngineAction, Snapshot, std::result::Result<String, String>);
            if !payload.is_null() {
                let (action, snapshot, result) = unsafe { *Box::from_raw(payload) };
                ENGINE_ACTION_RUNNING.store(false, std::sync::atomic::Ordering::Release);
                with_state(|st| {
                    st.refresh_with_snapshot(snapshot);
                    match (action, result) {
                        (EngineAction::SaveSettings(_), Ok(message)) => {
                            st.settings_draft = None;
                            st.settings_dirty = false;
                            st.hover_player = None;
                            st.hover_preview_last_tick = std::time::Instant::now();
                            st.reset_editable_fields();
                            register_hotkeys(st);
                            st.refresh();
                            st.toast(message);
                        }
                        (EngineAction::SaveSettings(_), Err(error)) => {
                            st.error(error);
                        }
                        (EngineAction::SwitchRoot(root), Ok(message)) => {
                            if let Some(field) = st.fields.get_mut(&FieldKey::LibraryRoot) {
                                field.buffer = root.to_string_lossy().to_string();
                            }
                            st.thumbs.clear();
                            st.toast(message);
                        }
                        (EngineAction::SwitchRoot(_), Err(error)) => {
                            if let Some(field) = st.fields.get_mut(&FieldKey::LibraryRoot) {
                                field.buffer = st.snapshot.root.clone();
                            }
                            st.error(error);
                        }
                        (EngineAction::RemoveItem(id), Ok(message)) => {
                            st.thumbs.remove(&id);
                            st.toast(message);
                        }
                        (EngineAction::RemoveItem(_), Err(error)) => st.error(error),
                        (EngineAction::Favorite(_, _), Ok(message))
                        | (EngineAction::MarkTargetAsGame, Ok(message))
                        | (EngineAction::ResetCatalog, Ok(message)) => st.toast(message),
                        (EngineAction::Favorite(_, _), Err(error))
                        | (EngineAction::MarkTargetAsGame, Err(error))
                        | (EngineAction::ResetCatalog, Err(error)) => st.error(error),
                    }
                    st.invalidate();
                });
            }
            LRESULT(0)
        }
        WM_SCREENSHOT_DONE => {
            let payload = lparam.0 as *mut (Snapshot, Result<MediaItem, String>);
            if !payload.is_null() {
                let (snapshot, result) = unsafe { *Box::from_raw(payload) };
                with_state(|st| {
                    st.refresh_with_snapshot(snapshot);
                    match result {
                        Ok(item) => {
                            let evicted = st.snapshot.status.contains("cleared");
                            st.toast(format!(
                                "Screenshot saved - {} {}x{}{}",
                                item.game,
                                item.width,
                                item.height,
                                if evicted {
                                    " - older items cleared"
                                } else {
                                    ""
                                }
                            ));
                        }
                        Err(error) => st.error(format!("Screenshot failed: {error}")),
                    }
                    st.invalidate();
                });
            }
            LRESULT(0)
        }
        WM_CAPTURE_ACCESS_DONE => {
            let payload = lparam.0 as *mut winrt::CaptureAccess;
            if !payload.is_null() {
                let access = unsafe { *Box::from_raw(payload) };
                with_state(|st| {
                    st.capture_access = access;
                    st.invalidate();
                });
            }
            LRESULT(0)
        }
        WM_CLIPVAULT_FOLDER_PICKED => {
            let payload = lparam.0 as *mut FolderPickerResult;
            if !payload.is_null() {
                let result = unsafe { *Box::from_raw(payload) };
                with_state(|st| apply_folder_picker_result(st, result));
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = (GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam));
            // A click on the scrollbar starts a drag (and captures the mouse so it keeps
            // tracking outside the window). It is handled before the normal hit testing.
            let grabbed = with_state(|st| scrollbar_grab(st, x, y)).unwrap_or(false);
            if grabbed {
                unsafe {
                    windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                }
                return LRESULT(0);
            }
            with_state(|st| {
                // Suggestion: clicking outside the search field unfocuses it. All clicks commit any active field first.
                if st.editing_key.is_some() {
                    let key = st.editing_key.unwrap();
                    let inside_field = st
                        .fields
                        .get(&key)
                        .map(|f| inside(&f.rect, x, y))
                        .unwrap_or(false);
                    if !inside_field {
                        commit_field(st, false);
                    }
                }
                let hit = find_hit(st, x, y);
                if let Some(action) = hit {
                    run_action(st, action);
                } else if st.selected.is_some() {
                    st.selected = None;
                    st.invalidate();
                }
                st.engine.post_refresh();
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut tracking = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TRACKMOUSEEVENT_FLAGS(TME_LEAVE.0),
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tracking);
            }
            let (x, y) = (GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam));
            // Dragging the scrollbar thumb: update the scroll position from the pointer.
            let dragged = with_state(|st| {
                if scrollbar_drag(st, y) {
                    st.invalidate();
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if dragged {
                return LRESULT(0);
            }
            with_state(|st| {
                let prev = st.hover;
                st.hover = Some((x, y));
                // Start exactly one muted preview for the clip card under the pointer.
                let wanted = st
                    .hits
                    .iter()
                    .rev()
                    .find(|h| matches!(&h.action, Action::HoverPreview(_)) && inside(&h.rect, x, y))
                    .and_then(|h| match &h.action {
                        Action::HoverPreview(id) => Some(id.clone()),
                        _ => None,
                    });
                // Do not open Media Foundation readers in WM_MOUSEMOVE. Record the desired
                // card only; the background UI timer debounces and opens it on a worker.
                if wanted != st.hover_requested {
                    st.hover_requested = wanted;
                    st.hover_player = None;
                    st.hover_open_rx = None;
                    st.hover_attempted = None;
                    st.hover_request_since = std::time::Instant::now();
                }
                if prev != st.hover {
                    if st.snapshot.recording {
                        schedule_repaint(hwnd);
                    } else {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_state(|st| {
                st.hover = None;
                st.hover_player = None;
                st.hover_requested = None;
                st.hover_open_rx = None;
                st.hover_attempted = None;
                st.hover_request_since = std::time::Instant::now();
                st.hover_preview_last_tick = std::time::Instant::now();
                st.invalidate();
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let dragging = with_state(|st| st.scroll_drag.take().is_some()).unwrap_or(false);
            if dragging {
                unsafe {
                    let _ = ReleaseMouseCapture();
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            with_state(|st| {
                if st.editing_key.is_some() {
                    return;
                }
                let delta = ((wparam.0 as i32) >> 16) as i16 as i32;
                let visible = (st.content_height - st.viewport_height).max(0);
                let next = (st.scroll - delta / 3).clamp(0, visible);
                if next != st.scroll {
                    st.scroll = next;
                    st.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            with_state(|st| {
                on_key(st, wparam.0 as u32);
            });
            LRESULT(0)
        }
        WM_SYSKEYDOWN => {
            with_state(|st| {
                if st.editing_key.is_some() {
                    on_key(st, wparam.0 as u32);
                }
            });
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CHAR => {
            with_state(|st| on_char(st, wparam.0 as u32));
            LRESULT(0)
        }
        WM_SYSKEYUP => LRESULT(0),
        WM_SYSCHAR => LRESULT(0),
        WM_KILLFOCUS => {
            with_state(|st| {
                if st.editing_key.is_some()
                    && matches!(
                        st.editing_key,
                        Some(
                            FieldKey::Limit
                                | FieldKey::MaxSeconds
                                | FieldKey::Bitrate
                                | FieldKey::CustomFpsRecord
                                | FieldKey::CustomFpsReplay
                                | FieldKey::LibraryRoot
                        )
                    )
                {
                    commit_field(st, false);
                    st.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let info = lparam.0 as *mut MINMAXINFO;
            if !info.is_null() {
                unsafe {
                    (*info).ptMinTrackSize.x = 1040;
                    (*info).ptMinTrackSize.y = 700;
                }
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            LRESULT(hit_test_resize(hwnd, GET_X_LPARAM(lparam), GET_Y_LPARAM(lparam)) as isize)
        }
        WM_TRAY => {
            // NOTIFYICON_VERSION_4: LOWORD(lparam) is the icon id, HIWORD(lparam) is the event.
            // (Legacy v0 form puts the mouse message in lparam; handle both.)
            let lp = lparam.0 as u32;
            let hi = (lp >> 16) & 0xFFFF;
            let lo = lp & 0xFFFF;
            // With NOTIFYICON_VERSION_4, HIWORD is the event (NIN_SELECT=0x400, WM_CONTEXTMENU=0x7B,
            // WM_LBUTTONUP=0x202 ...) and LOWORD is the icon id. Legacy fallback: whole lparam is event.
            let event = if hi != 0 { hi } else { lo };
            match event {
                0x0400 | 0x0401 | 0x0202 | 0x0203 => {
                    with_state(|st| {
                        show_main_window(st, hwnd);
                    });
                }
                0x007B | 0x0205 => handle_tray_message(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // The close button follows the user's close-to-tray preference. Explicit tray Exit
            // always exits, even when close-to-tray is enabled.
            let exiting = with_state(|st| st.exit_requested || !st.snapshot.settings.close_to_tray)
                .unwrap_or(true);
            if exiting {
                let was_recording = with_state(|st| {
                    if st.snapshot.recording {
                        st.engine.stop_recording();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
                if was_recording {
                    // Wait for this stop operation to finish. Checking whether *any* old clip
                    // exists can return immediately and terminate the process before this clip
                    // has been finalized.
                    let wait = std::time::Instant::now();
                    while wait.elapsed() < std::time::Duration::from_secs(30) {
                        let finished = with_state(|st| st.snapshot.status != "Finishing clip…")
                            .unwrap_or(true);
                        if finished {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                }
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            let recording_or_dirty =
                with_state(|st| st.snapshot.recording || st.settings_dirty).unwrap_or(false);
            if recording_or_dirty {
                let proceed = with_state(|st| {
                    if st.snapshot.recording && st.snapshot.settings.confirm_exit_while_recording {
                        let msg = windows::core::HSTRING::from("A recording is still running. Stop it, save the clip, and exit ClipVault?");
                        unsafe { return MessageBoxW(Some(hwnd), &msg, &windows::core::HSTRING::from("ClipVault"), MB_YESNO | windows::Win32::UI::WindowsAndMessaging::MB_ICONQUESTION) == IDYES; }
                    }
                    if st.settings_dirty {
                        let msg = windows::core::HSTRING::from("You have unsaved settings changes.\n\nExit ClipVault without saving them?");
                        unsafe { return MessageBoxW(Some(hwnd), &msg, &windows::core::HSTRING::from("Unsaved changes"), MB_YESNO | windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING) == IDYES; }
                    }
                    true
                }).unwrap_or(true);
                if proceed {
                    with_state(|st| {
                        if st.snapshot.recording {
                            st.engine.stop_recording();
                        }
                    });
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                LRESULT(0)
            } else {
                // Minimize to tray: keep capturing and listening to hotkeys.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                with_state(|st| {
                    st.toast("ClipVault is still running in the system tray");
                    st.invalidate();
                });
                tray_notify(
                    hwnd,
                    *TRAY_ICON.lock().unwrap(),
                    "ClipVault is still running",
                    "Use the tray icon or your shortcuts to clip, record, or reopen ClipVault.",
                );
                LRESULT(0)
            }
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn close_preview(st: &mut AppState) {
    if let Some((_, ps)) = st.player.take() {
        let mut p = ps.player;
        p.set_playing(false);
    }
    if let Some(id) = st.selected.take() {
        st.preview_images.remove(&id);
    }
}

fn schedule_repaint(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_REPAINT_LATER, WPARAM(0), LPARAM(0));
    }
}
unsafe fn IsWindowVisibleBool(hwnd: HWND) -> bool {
    windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool()
}
fn hit_test_resize(hwnd: HWND, sx: i32, sy: i32) -> u32 {
    unsafe {
        if IsZoomed(hwnd).as_bool() {
            return HTCLIENT;
        }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            let _ = GetWindowRect(hwnd, &mut r);
        }
        let g = 6;
        let left = sx <= r.left + g;
        let right = sx >= r.right - g;
        let top = sy <= r.top + g;
        let bottom = sy >= r.bottom - g;
        if left && top {
            return HTTOPLEFT;
        } else if right && top {
            return HTTOPRIGHT;
        } else if left && bottom {
            return HTBOTTOMLEFT;
        } else if right && bottom {
            return HTBOTTOMRIGHT;
        } else if left {
            return HTLEFT;
        } else if right {
            return HTRIGHT;
        } else if top {
            return HTTOP;
        } else if bottom {
            return HTBOTTOM;
        }
    }
    HTCLIENT
}
fn find_hit(st: &AppState, x: i32, y: i32) -> Option<Action> {
    st.hits
        .iter()
        .rev()
        .find(|h| inside(&h.rect, x, y))
        .map(|h| h.action.clone())
}

fn on_key(st: &mut AppState, vk: u32) {
    if st.selected.is_some() {
        if vk == 0x1B {
            close_preview(st);
            st.invalidate();
            return;
        }
        if st.player.is_some() {
            match vk {
                0x20 => run_action(st, Action::PlayerTogglePlay),
                0x25 => run_action(st, Action::PlayerBack),
                0x27 => run_action(st, Action::PlayerForward),
                0x4D => run_action(st, Action::PlayerMute),
                0x52 => run_action(st, Action::PlayerReplay),
                _ => {}
            }
            if !matches!(vk, 0x20 | 0x25 | 0x27 | 0x4D | 0x52) {
                st.invalidate();
            }
        }
        return;
    }
    if let Some(key) = st.editing_key {
        if st.capture_keys
            || matches!(
                key,
                FieldKey::ClipKey | FieldKey::RecordKey | FieldKey::ShotKey | FieldKey::ShowKey
            )
        {
            st.capture_keys = true;
            match vk {
                0x1B => {
                    if key == FieldKey::Search {
                        if let Some(f) = st.fields.get_mut(&key) {
                            f.buffer.clear();
                        }
                    } else {
                        discard_edit(st);
                    }
                }
                0x08 => {
                    if key == FieldKey::Search {
                        if let Some(f) = st.fields.get_mut(&key) {
                            f.buffer.pop();
                        }
                    }
                }
                0x0D | 0x09 => {
                    if key != FieldKey::Search {
                        commit_field(st, false);
                    }
                }
                _ => {
                    if let Some(combo) = combo_from_vk(vk) {
                        if let Some(f) = st.fields.get_mut(&key) {
                            f.buffer = combo.clone();
                        }
                        st.key_preview = combo;
                        st.settings_dirty = true;
                    }
                }
            }
            st.invalidate();
            return;
        }
        match vk {
            0x1B => {
                if key == FieldKey::Search {
                    if let Some(f) = st.fields.get_mut(&key) {
                        f.buffer.clear();
                    }
                } else {
                    discard_edit(st);
                }
            }
            0x0D | 0x09 => {
                if key != FieldKey::Search {
                    commit_field(st, false);
                    st.invalidate();
                }
            }
            0x08 => {
                if let Some(f) = st.fields.get_mut(&key) {
                    if key == FieldKey::LibraryRoot {
                        /* use Backspace via WM_CHAR for paths */
                        return;
                    }
                    f.buffer.pop();
                }
            }
            _ => {}
        }
        if key == FieldKey::Search {
            st.invalidate();
        }
        return;
    }
    match vk {
        0x1B => {
            if st.filter_game.is_some() {
                st.filter_game = None;
            } else if st.tab != Tab::Home {
                st.tab = Tab::Home;
                st.scroll = 0;
            }
            st.invalidate();
        }
        0x26 => scroll_by(st, -dsc(st, 78)),
        0x28 => scroll_by(st, dsc(st, 78)),
        0x21 => scroll_by(st, -(view_height(st) - 80)),
        0x22 => scroll_by(st, view_height(st) - 80),
        0x24 => scroll_by(st, -(st.scroll)),
        0x23 => scroll_by(st, view_height(st)),
        0x20 if st.tab == Tab::Clips => run_action(st, Action::Clip),
        0x20 if st.tab == Tab::Screenshots => run_action(st, Action::Screenshot),
        0x0D if st.tab == Tab::Clips => run_action(st, Action::Clip),
        _ => {}
    }
    st.invalidate();
}

fn dsc(st: &AppState, v: i32) -> i32 {
    let scale = (st.last_size.0 as f32 / 1320.0)
        .min(st.last_size.1 as f32 / 860.0)
        .clamp(0.70, 1.30);
    (v as f32 * scale).round() as i32
}
fn view_height(st: &AppState) -> i32 {
    st.viewport_height.max(100)
}
fn scroll_by(st: &mut AppState, delta: i32) {
    let max = (st.content_height - st.viewport_height).max(0);
    st.scroll = (st.scroll + delta).clamp(0, max);
}

fn combo_from_vk(vk: u32) -> Option<String> {
    let mut mods = Vec::new();
    unsafe {
        if GetAsyncKeyState(0x11) < 0 {
            mods.push("Ctrl");
        }
        if GetAsyncKeyState(0x10) < 0 {
            mods.push("Shift");
        }
        if GetAsyncKeyState(0x12) < 0 {
            mods.push("Alt");
        }
        if GetAsyncKeyState(0x5B) < 0 || GetAsyncKeyState(0x5C) < 0 {
            mods.push("Win");
        }
    }
    let key = match vk {
        0x11 | 0x12 | 0x10 | 0x5B | 0x5C | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0xA4 | 0xA5 => return None,
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x20 => "Space".into(),
        0x2C => "PrintScreen".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x13 => "Pause".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x08 => "Backspace".into(),
        _ => return None,
    };
    mods.push(&key);
    Some(mods.join("+"))
}

fn on_char(st: &mut AppState, ch: u32) {
    let Some(key) = st.editing_key else {
        return;
    };
    if st.capture_keys && !matches!(key, FieldKey::Search | FieldKey::LibraryRoot) {
        return;
    }
    let c = char::from_u32(ch).unwrap_or('\0');
    if c == '\0' || c == '\r' || c == '\n' || c == '\t' || c == '\x1b' || c == '\x08' {
        return;
    }
    if matches!(key, FieldKey::LibraryRoot | FieldKey::Search) {
        if let Some(f) = st.fields.get_mut(&key) {
            let max = if key == FieldKey::Search { 90 } else { 260 };
            if f.buffer.chars().count() < max {
                f.buffer.push(c);
            }
        }
        if key == FieldKey::Search && st.tab == Tab::Settings {
            st.tab = Tab::Home;
            st.scroll = 0;
        }
        st.invalidate();
    }
}

fn resize_backbuffer(st: &mut AppState, hwnd: HWND) {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);
    st.last_size = (w, h);
    if let Some(rs) = &st.render {
        if rs.width == w && rs.height == h {
            return;
        }
    }
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        ReleaseDC(None, screen);
        if let Some(rs) = st.render.take() {
            SelectObject(rs.mem_dc, rs.old_bitmap);
            let _ = DeleteObject(rs.bitmap.into());
            let _ = DeleteDC(rs.mem_dc);
        }
        st.render = Some(RenderState {
            mem_dc: mem,
            bitmap: bmp,
            old_bitmap: old,
            width: w,
            height: h,
        });
    }
}

fn paint_window(st: &mut AppState, hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen_dc = BeginPaint(hwnd, &mut ps);
        if st
            .render
            .as_ref()
            .map(|r| (r.width, r.height) != st.last_size)
            .unwrap_or(true)
        {
            resize_backbuffer(st, hwnd);
        }
        if let Some(rs) = &st.render {
            let (w, h) = (rs.width, rs.height);
            let hdc = rs.mem_dc;
            let scale = (w as f32 / 1320.0).min(h as f32 / 860.0).clamp(0.70, 1.30);
            let fonts = Fonts::new(scale);
            st.hits.clear();
            render_all(st, hdc, w, h, scale, &fonts);
            let _ = BitBlt(screen_dc, 0, 0, w, h, Some(hdc), 0, 0, SRCCOPY);
            fonts.delete();
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

fn render_all(st: &mut AppState, hdc: HDC, w: i32, h: i32, scale: f32, fonts: &Fonts) {
    let d = Draw {
        p: Paint { hdc, height: h },
        s: scale,
        fonts,
    };
    d.fill(0, 0, w, h, BG);
    let sidebar_w = d.sc(SIDEBAR_W);
    // Home follows the reference layout: branding lives in the rail and the
    // content begins directly below the native Windows title bar.
    let top_h = if st.tab == Tab::Home {
        0
    } else {
        d.sc(TOPBAR_H)
    };
    if st.tab != Tab::Home {
        draw_topbar(st, &d, w, top_h);
    }
    draw_sidebar(st, &d, sidebar_w, top_h, h);
    let content_x = sidebar_w + d.sc(if st.tab == Tab::Home { 39 } else { 26 });
    let content_w = w - content_x - d.sc(if st.tab == Tab::Home { 28 } else { 26 });
    let page_top = if st.tab == Tab::Home {
        d.sc(33)
    } else {
        top_h + d.sc(20)
    };
    if st.tab == Tab::Settings {
        draw_settings(st, &d, content_x, page_top, content_w, h, hdc);
    } else {
        draw_main(st, &d, content_x, page_top, content_w, h, hdc);
    }
    // Preview is drawn last and owns hit testing while it is open.
    if let Some(id) = st.selected.clone() {
        draw_preview(st, &d, w, h, &id, hdc);
    }
    if st.tab != Tab::Settings
        && !st.snapshot.recording
        && !st.hotkeys.iter().all(|x| *x)
        && st.selected.is_none()
    {
        // Thin advisory line on top of the page when a global shortcut could not be registered.
        let note = "One or more shortcuts are in use by another application - open Settings > Shortcuts to choose another key.";
        let tw = d.width_of(note, &d.fonts.small_bold) + d.sc(34);
        let nx = (w - tw) / 2 + d.sc(SIDEBAR_W / 2);
        let ny = h - d.sc(54);
        d.card(nx, ny, tw, d.sc(34), 0x3a2413, 0xc57c2a, 10);
        d.round(nx + d.sc(14), ny + d.sc(13), d.sc(8), d.sc(8), ACCENT, 4);
        d.text(
            note,
            nx + d.sc(28),
            ny,
            tw - d.sc(36),
            d.sc(34),
            &d.fonts.small_bold,
            0xffd79d,
        );
    }
    if let Some((msg, _, is_err)) = st.toast.clone() {
        draw_toast(st, &d, w, h, &msg, is_err);
    }
}

#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn button(
    st: &mut AppState,
    d: &Draw,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    label: &str,
    action: Action,
    style: BtnStyle,
    enabled: bool,
) -> RECT {
    let r = rect(x, y, w, h);
    let hovered = enabled && st.hovered(&r);
    let (fill, border, fgcolor) = match style {
        BtnStyle::Primary => (
            if hovered {
                0xffb657
            } else if enabled {
                ACCENT
            } else {
                0x6b5335
            },
            if enabled {
                if hovered {
                    0xffc57a
                } else {
                    0xffbd68
                }
            } else {
                0x6b5335
            },
            if enabled { 0x211508 } else { 0x9c968c },
        ),
        BtnStyle::Danger => (
            if hovered { 0x42222a } else { 0x351d24 },
            if hovered { RED } else { 0x66313c },
            if enabled { 0xffb9c1 } else { 0x8d7b7f },
        ),
        BtnStyle::Ghost => (
            if hovered { CARD_2 } else { CARD },
            if hovered { BORDER_LIGHT } else { BORDER },
            if enabled { TEXT } else { MUTED_2 },
        ),
        BtnStyle::Subtle => (
            if hovered { CARD_2 } else { 0x13161d },
            if hovered { BORDER } else { 0 },
            if enabled {
                if hovered {
                    TEXT
                } else {
                    MUTED
                }
            } else {
                MUTED_2
            },
        ),
    };
    d.card(x, y, w, h, fill, border, 8);
    d.text_center(
        label,
        x + d.sc(6),
        y,
        w - d.sc(12),
        h,
        &d.fonts.small_bold,
        fgcolor,
    );
    if enabled {
        st.hit(r, action);
    }
    r
}

fn draw_topbar(st: &mut AppState, d: &Draw, w: i32, top_h: i32) {
    d.fill(0, 0, w, top_h, TOP_BG);
    d.fill(0, top_h - 1, w, 1, BORDER);
    // Use the same installed .ico as the window and system-tray icon.
    let lx = d.sc(18);
    let ly = d.sc(12);
    let ls = d.sc(32);
    let icon = APP_ICON_HANDLE.load(std::sync::atomic::Ordering::Relaxed);
    if icon != 0 {
        unsafe {
            let _ = DrawIconEx(
                d.p.hdc,
                lx,
                ly,
                HICON(icon as *mut _),
                ls,
                ls,
                0,
                None,
                DI_NORMAL,
            );
        }
    }
    d.text(
        "ClipVault",
        lx + d.sc(39),
        d.sc(12),
        d.sc(130),
        d.sc(30),
        &d.fonts.title,
        TEXT,
    );
    // Search field, aligned to the right side of the header.
    let search_w = d.sc(430).min(w / 2);
    let search_x = (w - d.sc(18) - d.sc(206) - d.sc(12) - search_w).max(d.sc(SIDEBAR_W) + d.sc(18));
    let sr = rect(search_x, d.sc(12), search_w, d.sc(32));
    let focused = st.editing_key == Some(FieldKey::Search);
    d.card(
        sr.left,
        sr.top,
        search_w,
        d.sc(32),
        0x181b24,
        if focused {
            ACCENT
        } else if st.hovered(&sr) {
            BORDER_LIGHT
        } else {
            BORDER
        },
        8,
    );
    d.text(
        "\u{2315}",
        sr.left + d.sc(10),
        sr.top,
        d.sc(18),
        d.sc(32),
        &d.fonts.body_bold,
        if focused { ACCENT } else { MUTED_2 },
    );
    let field = st.fields.entry(FieldKey::Search).or_insert(Field {
        rect: sr,
        buffer: String::new(),
    });
    field.rect = sr;
    let search_text = field.buffer.clone();
    let placeholder = "Search games, apps, clips and screenshots";
    if search_text.is_empty() && !focused {
        d.text(
            placeholder,
            sr.left + d.sc(34),
            sr.top,
            search_w - d.sc(110),
            d.sc(32),
            &d.fonts.body,
            MUTED_2,
        );
    } else {
        let shown = if focused {
            format!("{search_text}|")
        } else {
            search_text.clone()
        };
        d.text(
            &shown,
            sr.left + d.sc(34),
            sr.top,
            search_w - d.sc(108),
            d.sc(32),
            &d.fonts.body,
            if search_text.is_empty() { MUTED } else { TEXT },
        );
    }
    if search_text.is_empty() {
        let hint = "Ctrl F";
        let hw = d.width_of(hint, &d.fonts.tiny_bold) + d.sc(14);
        d.round(
            sr.right - hw - d.sc(7),
            sr.top + d.sc(7),
            hw,
            d.sc(18),
            CARD_2,
            4,
        );
        d.text_center(
            hint,
            sr.right - hw - d.sc(7),
            sr.top + d.sc(7),
            hw,
            d.sc(18),
            &d.fonts.tiny_bold,
            MUTED,
        );
    } else {
        let cr = rect(sr.right - d.sc(30), sr.top + d.sc(2), d.sc(28), d.sc(28));
        d.text_center("x", cr.left, cr.top, d.sc(28), d.sc(28), &d.fonts.h3, MUTED);
        st.hit(cr, Action::EditField(FieldKey::Search)); // clicking clears via topbar click handling (double-click clears)
        let _ = cr;
    }
    st.hit(sr, Action::EditField(FieldKey::Search));
    // Status pill
    let recording = st.snapshot.recording;
    let status_w = d.sc(206);
    let status_x = w - d.sc(18) - status_w;
    if st.hovered(&rect(status_x, d.sc(12), status_w, d.sc(32))) {
        let _ = w;
    }
    d.card(
        status_x,
        d.sc(12),
        status_w,
        d.sc(32),
        if recording { 0x2d161d } else { 0x141922 },
        if recording { 0x7b3342 } else { CARD_2 },
        16,
    );
    if recording {
        d.round(status_x + d.sc(12), d.sc(22), d.sc(12), d.sc(12), RED, 6);
        d.round(status_x + d.sc(16), d.sc(26), d.sc(4), d.sc(4), 0xffffff, 2);
        d.text(
            &format!("REC ? {}", format_duration(st.snapshot.recording_elapsed)),
            status_x + d.sc(31),
            d.sc(12),
            status_w - d.sc(40),
            d.sc(32),
            &d.fonts.small_bold,
            0xffd9df,
        );
    } else {
        d.round(status_x + d.sc(14), d.sc(24), d.sc(8), d.sc(8), GREEN, 4);
        d.text(
            &format!(
                "Ready ? {}",
                st.snapshot.target.category.to_ascii_lowercase()
            ),
            status_x + d.sc(29),
            d.sc(12),
            status_w - d.sc(40),
            d.sc(32),
            &d.fonts.small_bold,
            0xc9d8cf,
        );
    }
}

#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn nav_row(
    st: &mut AppState,
    d: &Draw,
    x: i32,
    y: i32,
    w: i32,
    label: &str,
    icon: &str,
    tab: Tab,
    count: usize,
) -> i32 {
    let h = d.sc(52);
    let r = rect(x, y, w, h);
    let active = st.tab == tab && !(tab == Tab::Clips && st.filter_game.is_some());
    let hov = st.hovered(&r);
    if active {
        d.card(x, y, w, h, CARD_2, BORDER_LIGHT, 8);
        d.fill(x, y + d.sc(9), d.sc(3), h - d.sc(18), ACCENT);
    } else if hov {
        d.round(x, y, w, h, PANEL, 8);
    }
    d.text_center(
        icon,
        x + d.sc(10),
        y,
        d.sc(26),
        h,
        &d.fonts.action_icon,
        if active {
            ACCENT
        } else if hov {
            0xd5dbe7
        } else {
            MUTED
        },
    );
    d.text(
        label,
        x + d.sc(42),
        y,
        w - d.sc(78),
        h,
        if active {
            &d.fonts.body_bold
        } else {
            &d.fonts.body
        },
        if active || hov { TEXT } else { 0xc3c9d5 },
    );
    if count > 0 {
        let c = count.min(9999).to_string();
        let cw = d.width_of(&c, &d.fonts.tiny_bold) + d.sc(12);
        d.round(
            x + w - cw - d.sc(10),
            y + (h - d.sc(20)) / 2,
            cw,
            d.sc(20),
            if active { 0x45331a } else { PANEL },
            10,
        );
        d.text_center(
            &c,
            x + w - cw - d.sc(10),
            y + (h - d.sc(20)) / 2,
            cw,
            d.sc(20),
            &d.fonts.tiny_bold,
            if active { ACCENT_LIGHT } else { MUTED },
        );
    }
    st.hit(r, Action::Tab(tab));
    y + h + d.sc(3)
}

fn draw_sidebar(st: &mut AppState, d: &Draw, w: i32, top_h: i32, h: i32) {
    d.fill(0, 0, w, h, TOP_BG);
    d.fill(w - 1, 0, 1, h, BORDER);
    let x = d.sc(12);
    let inner = w - d.sc(24);
    let mut y;
    if top_h == 0 {
        // Reuse the real application icon resource in the rail header.
        let icon = APP_ICON_HANDLE.load(std::sync::atomic::Ordering::Relaxed);
        if icon != 0 {
            unsafe {
                let _ = DrawIconEx(
                    d.p.hdc,
                    d.sc(24),
                    d.sc(30),
                    HICON(icon as *mut _),
                    d.sc(48),
                    d.sc(48),
                    0,
                    None,
                    DI_NORMAL,
                );
            }
        }
        d.text(
            "ClipVault",
            d.sc(90),
            d.sc(32),
            d.sc(170),
            d.sc(48),
            &d.fonts.title,
            TEXT,
        );
        y = d.sc(102);
    } else {
        y = top_h + d.sc(18);
    }
    y = nav_row(st, d, x, y, inner, "Home", "\u{E80F}", Tab::Home, 0);
    y += d.sc(4);
    y = nav_row(st, d, x, y, inner, "Clips", "\u{E714}", Tab::Clips, 0);
    y += d.sc(2);
    y = nav_row(
        st,
        d,
        x,
        y,
        inner,
        "Screenshots",
        "\u{E722}",
        Tab::Screenshots,
        0,
    );
    y += d.sc(2);
    y = nav_row(st, d, x, y, inner, "Games", "\u{E7FC}", Tab::Games, 0);
    y += d.sc(2);
    y = nav_row(
        st,
        d,
        x,
        y,
        inner,
        "Favorites",
        "\u{E734}",
        Tab::Favorites,
        0,
    );
    y += d.sc(2);
    y = nav_row(st, d, x, y, inner, "Storage", "\u{E8B7}", Tab::Storage, 0);
    y += d.sc(14);
    d.fill(x + d.sc(12), y, inner - d.sc(24), 1, BORDER);
    y += d.sc(14);
    // Storage meter stays above Settings at the bottom of the rail.
    let card_h = d.sc(108);
    let card_y = (h - d.sc(264)).max(y + d.sc(12));
    if card_y + card_h > h {
        return;
    }
    d.card(x, card_y, inner, card_h, CARD, BORDER, 10);
    let used = st.snapshot.library.storage_used_bytes;
    let limit = st.snapshot.library.storage_limit_bytes.max(1);
    let frac = (used as f64 / limit as f64).clamp(0.0, 1.0) as f32;
    d.text_center(
        "\u{E8B7}",
        x + d.sc(10),
        card_y + d.sc(12),
        d.sc(32),
        d.sc(32),
        &d.fonts.action_icon,
        MUTED,
    );
    d.text(
        "Library Storage",
        x + d.sc(50),
        card_y + d.sc(8),
        inner - d.sc(100),
        d.sc(22),
        &d.fonts.small_bold,
        TEXT,
    );
    d.text_right_side(
        &format!("{}%", (frac * 100.0).round() as i32),
        x + inner - d.sc(12),
        card_y + d.sc(8),
        &d.fonts.tiny_bold,
        if frac > 0.9 { RED } else { MUTED },
    );
    let bx = x + d.sc(12);
    let by = card_y + d.sc(43);
    let bw = inner - d.sc(24);
    d.text(
        &format!("{} / {}", format_bytes(used), format_bytes(limit)),
        bx,
        card_y + d.sc(30),
        bw,
        d.sc(18),
        &d.fonts.tiny,
        MUTED,
    );
    d.round(bx, by, bw, d.sc(7), BORDER, 4);
    if frac > 0.0 {
        d.round(
            bx,
            by,
            ((bw as f32) * frac).max(d.sc(7) as f32) as i32,
            d.sc(7),
            if frac > 0.9 { RED } else { ACCENT },
            4,
        );
    }
    let settings_y = h - d.sc(120);
    let _ = nav_row(
        st,
        d,
        x,
        settings_y,
        inner,
        "Settings",
        "\u{E713}",
        Tab::Settings,
        0,
    );
}
// ---------- pages ----------

fn page_title(st: &AppState) -> (&'static str, &'static str) {
    match st.tab {
        Tab::Home => ("Good evening", "Your capture workspace"),
        Tab::Clips => (
            "Clips",
            "Every recorded moment, filed automatically by the game or app you were using.",
        ),
        Tab::Screenshots => (
            "Screenshots",
            "Full-resolution snapshots of your games, browser and desktop.",
        ),
        Tab::Games => (
            "Games & spaces",
            "Each game, browser or app gets its own folder inside your library.",
        ),
        Tab::Favorites => (
            "Favorites",
            "Starred captures are kept here first and protected from automatic cleanup.",
        ),
        Tab::Storage => (
            "Storage",
            "See what is using space and keep the library inside your limit.",
        ),
        Tab::Settings => (
            "Settings",
            "Capture quality, storage, shortcuts, and what ClipVault records.",
        ),
    }
}

fn filtered_items<'a>(
    items: &'a [MediaItem],
    tab: Tab,
    query: &str,
    filter_game: Option<&str>,
) -> Vec<&'a MediaItem> {
    let q = query.trim().to_ascii_lowercase();
    items
        .iter()
        .filter(|i| {
            let tab_ok = match tab {
                Tab::Clips | Tab::Screenshots => true,
                Tab::Favorites => i.favorite,
                _ => true,
            };
            let kind_ok = match tab {
                Tab::Clips => st_kind_filter(i, filter_game),
                Tab::Screenshots => {
                    i.kind == "screenshot" && filter_game.map(|g| i.game == g).unwrap_or(true)
                }
                _ => filter_game
                    .map(|g| i.game == g || i.slug == g)
                    .unwrap_or(true),
            };
            let search_ok = q.is_empty()
                || i.game.to_ascii_lowercase().contains(&q)
                || i.category.to_ascii_lowercase().contains(&q)
                || i.kind.contains(&q)
                || i.title.to_ascii_lowercase().contains(&q);
            tab_ok && kind_ok && search_ok
        })
        .collect()
}
fn st_kind_filter(i: &MediaItem, filter_game: Option<&str>) -> bool {
    // The Clips view shows clips; when a specific game is chosen (from Games or the home
    // strip) screenshots from that game are included too so a space's captures sit together.
    match filter_game {
        Some(g) => i.game == g || i.slug == g,
        None => i.kind == "clip",
    }
}

fn draw_home_search(st: &mut AppState, d: &Draw, x: i32, top: i32, w: i32) {
    let search_w = d.sc(453).min(w * 48 / 100);
    let search_h = d.sc(49);
    let sx = x + w - search_w;
    let sy = top + d.sc(10);
    let sr = rect(sx, sy, search_w, search_h);
    let focused = st.editing_key == Some(FieldKey::Search);
    d.card(
        sr.left,
        sr.top,
        search_w,
        search_h,
        CARD,
        if focused { ACCENT } else { BORDER },
        24,
    );
    d.text(
        "\u{E721}",
        sr.left + d.sc(16),
        sr.top,
        d.sc(28),
        search_h,
        &d.fonts.action_icon,
        if focused { ACCENT } else { MUTED },
    );
    let field = st.fields.entry(FieldKey::Search).or_insert(Field {
        rect: sr,
        buffer: String::new(),
    });
    field.rect = sr;
    let search_text = field.buffer.clone();
    if search_text.is_empty() && !focused {
        d.text(
            "Search clips, games, or files…",
            sr.left + d.sc(58),
            sr.top,
            search_w - d.sc(76),
            search_h,
            &d.fonts.body,
            MUTED,
        );
    } else {
        let shown = if focused {
            format!("{search_text}|")
        } else {
            search_text
        };
        d.text(
            &shown,
            sr.left + d.sc(58),
            sr.top,
            search_w - d.sc(76),
            search_h,
            &d.fonts.body,
            TEXT,
        );
    }
    st.hit(sr, Action::EditField(FieldKey::Search));
}

fn draw_main(st: &mut AppState, d: &Draw, x: i32, top: i32, w: i32, h: i32, hdc: HDC) {
    let (title, subtitle) = page_title(st);
    let heading_w = if st.tab == Tab::Home {
        (w - d.sc(20) - d.sc(453).min(w * 48 / 100)).max(d.sc(120))
    } else {
        (w - d.sc(420)).max(d.sc(120))
    };
    d.text(title, x, top, heading_w, d.sc(38), &d.fonts.h1, TEXT);
    d.text(
        subtitle,
        x,
        top + d.sc(39),
        heading_w,
        d.sc(20),
        &d.fonts.small,
        MUTED,
    );
    // Home places the search field alongside the greeting, as in the reference.
    if st.tab == Tab::Home {
        draw_home_search(st, d, x, top, w);
    }
    // Home has dedicated capture cards; keep the header uncluttered there.
    if st.tab != Tab::Home {
        // Header action buttons, right-aligned. Capture buttons reflect live state.
        let btn_y = top + d.sc(2);
        let btn_h = d.sc(36);
        let right = x + w;
        let recording = st.snapshot.recording;
        let clip_label = format!("Clip  |  {}", st.snapshot.settings.shortcut_clip);
        let rec_label = if recording {
            format!(
                "Stop  |  {}",
                format_duration(st.snapshot.recording_elapsed)
            )
        } else {
            format!("Record  |  {}", st.snapshot.settings.shortcut_record)
        };
        let shot_label = format!(
            "Screenshot  |  {}",
            st.snapshot.settings.shortcut_screenshot
        );
        let buttons: Vec<(&str, Action, BtnStyle, i32)> = vec![
            ("Open folder", Action::OpenFolder, BtnStyle::Ghost, 98),
            (
                &rec_label,
                Action::Record,
                if recording {
                    BtnStyle::Danger
                } else {
                    BtnStyle::Ghost
                },
                108,
            ),
            (&shot_label, Action::Screenshot, BtnStyle::Ghost, 132),
            (&clip_label, Action::Clip, BtnStyle::Primary, 86),
        ];
        let gap = d.sc(8);
        let widths: Vec<i32> = buttons
            .iter()
            .map(|(label, _, _, min_w)| {
                (d.width_of(label, &d.fonts.small_bold) + d.sc(28)).max(d.sc(*min_w))
            })
            .collect();
        let total: i32 = widths.iter().sum::<i32>() + gap * (buttons.len() as i32 - 1);
        let mut bx = right - total;
        for ((label, action, style, _), bw) in buttons.iter().zip(widths.iter()) {
            button(
                st,
                d,
                bx,
                btn_y,
                *bw,
                btn_h,
                label,
                action.clone(),
                *style,
                true,
            );
            bx += *bw + gap;
        }
    }
    // Body area with a virtual scroll offset.
    let body_top = top + d.sc(if st.tab == Tab::Home { 94 } else { 78 });
    let body_h = (h - body_top - d.sc(18)).max(100);
    st.viewport_height = body_h;
    let start_y = body_top - st.scroll;

    st.hit_clip = Some(body_top);
    st.clip_top = body_top;
    st.clip_bottom = body_top + body_h;
    match st.tab {
        Tab::Home => draw_home(st, d, x, start_y, w, body_h, hdc, body_top),
        Tab::Clips | Tab::Screenshots | Tab::Favorites => {
            draw_gallery(st, d, x, start_y, w, body_h, hdc)
        }
        Tab::Games => draw_games(st, d, x, start_y, w, body_h, hdc),
        Tab::Storage => {
            draw_storage(st, d, x, start_y, w, body_h);
        }
        Tab::Settings => {}
    }
    st.hit_clip = None;
    let end_total = st.content_y_end;
    let content_h = (end_total + st.scroll) - body_top;
    st.content_height = content_h.max(body_h);
    let max_scroll = (st.content_height - body_h).max(0);
    if st.scroll > max_scroll {
        st.scroll = max_scroll;
    }
    if st.scroll > 0 || max_scroll > 0 {
        draw_scrollbar(st, d, x + w + d.sc(14), body_top, body_h);
    }
}

impl AppState {
    fn mark_content_end(&mut self, y: i32) {
        self.content_y_end = y;
    }
}

fn draw_scrollbar(st: &mut AppState, d: &Draw, x: i32, top: i32, height: i32) {
    let _ = st.scroll.max(0);
    let max = (st.content_height - height).max(0);
    if max <= 0 || height <= 0 {
        st.scrollbar = None;
        return;
    }
    let track_w = d.sc(6);
    let thumb_h = (((height as f32) / (st.content_height as f32)) * (height as f32))
        .clamp(d.sc(34) as f32, height as f32) as i32;
    let travel = (height - thumb_h).max(0);
    let pos = ((st.scroll as f32 / max as f32) * travel as f32).round() as i32;
    st.scrollbar = Some((x, top, height, pos, thumb_h));
    d.round(x, top, track_w, height, BORDER, 3);
    let thumb_color = if st.scroll_drag.is_some() {
        MUTED_2
    } else {
        BORDER_LIGHT
    };
    d.round(x, top + pos, track_w, thumb_h, thumb_color, 3);
}

/// Whether the pointer is over the scrollbar track.
fn scrollbar_hovered(st: &AppState, x: i32, y: i32) -> bool {
    st.scrollbar
        .map(|(sx, top, height, _, _)| x >= sx - 4 && x <= sx + 12 && y >= top && y <= top + height)
        .unwrap_or(false)
}

/// Pointer down on the scrollbar: start dragging (grab the thumb, or jump the thumb under the
/// pointer when the track is clicked). Returns true when the click was on the scrollbar.
fn scrollbar_grab(st: &mut AppState, x: i32, y: i32) -> bool {
    let Some((sx, top, height, pos, thumb_h)) = st.scrollbar else {
        return false;
    };
    if x < sx - 4 || x > sx + 12 || y < top || y > top + height {
        return false;
    }
    let max = (st.content_height - height).max(0);
    let travel = (height - thumb_h).max(0);
    if y >= top + pos && y <= top + pos + thumb_h {
        // Grab the thumb where it was clicked.
        st.scroll_drag = Some(y - (top + pos));
    } else if travel > 0 {
        // Click on the track: centre the thumb on the pointer and start dragging from there.
        let thumb_top = (y - top - thumb_h / 2).clamp(0, travel);
        st.scroll = ((thumb_top as f32 / travel as f32) * max as f32).round() as i32;
        st.scroll_drag = Some(thumb_h / 2);
    } else {
        return false;
    }
    st.invalidate();
    true
}

/// Pointer move while the scrollbar thumb is held: map the pointer back to a scroll offset.
fn scrollbar_drag(st: &mut AppState, y: i32) -> bool {
    let Some(offset) = st.scroll_drag else {
        return false;
    };
    let Some((_sx, top, height, _pos, thumb_h)) = st.scrollbar else {
        return false;
    };
    let max = (st.content_height - height).max(0);
    let travel = (height - thumb_h).max(0);
    if travel <= 0 || max <= 0 {
        return true;
    }
    let thumb_top = (y - offset - top).clamp(0, travel);
    let next = ((thumb_top as f32 / travel as f32) * max as f32).round() as i32;
    if next != st.scroll {
        st.scroll = next;
        return true;
    }
    // Still consume the move while dragging even at the ends.
    true
}

#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn draw_home(
    st: &mut AppState,
    d: &Draw,
    x: i32,
    y: i32,
    w: i32,
    _h: i32,
    hdc: HDC,
    clip_top: i32,
) {
    let target = st.snapshot.target.clone();
    let hero_h = d.sc(231);
    draw_hero(st, d, x, y, w, hero_h, &target);
    let mut cy = y + hero_h + d.sc(24);

    // Quick actions retain their existing actions and live hotkeys.
    let compact_actions = w < d.sc(900);
    let gap = d.sc(if compact_actions { 10 } else { 16 });
    let qw = if compact_actions {
        w
    } else {
        (w - gap * 2) / 3
    };
    let qh = d.sc(92);
    let recording = st.snapshot.recording;
    let cards: [(&str, String, &str, String, u32, Action); 3] = [
        (
            "Save clip",
            format!(
                "Capture your last {} seconds",
                st.snapshot.settings.max_clip_seconds
            ),
            "\u{E72C}",
            st.snapshot.settings.shortcut_clip.clone(),
            ACCENT,
            Action::Clip,
        ),
        (
            if recording {
                "Stop & save"
            } else {
                "Start recording"
            },
            if recording {
                format!(
                    "Recording · {}",
                    format_duration(st.snapshot.recording_elapsed)
                )
            } else {
                "Record until you stop".to_string()
            },
            "",
            st.snapshot.settings.shortcut_record.clone(),
            RED,
            Action::Record,
        ),
        (
            "Take screenshot",
            "Capture your screen".to_string(),
            "\u{E722}",
            st.snapshot.settings.shortcut_screenshot.clone(),
            GREEN,
            Action::Screenshot,
        ),
    ];
    for (i, (title, sub, icon, hotkey, color, action)) in cards.into_iter().enumerate() {
        let cx = if compact_actions {
            x
        } else {
            x + i as i32 * (qw + gap)
        };
        let cy = if compact_actions {
            cy + i as i32 * (qh + gap)
        } else {
            cy
        };
        let r = rect(cx, cy, qw, qh);
        let hov = st.hovered(&r);
        let primary = i == 0;
        d.card(
            cx,
            cy,
            qw,
            qh,
            if primary {
                if hov {
                    ACCENT_LIGHT
                } else {
                    ACCENT
                }
            } else if hov {
                CARD_2
            } else {
                CARD
            },
            if primary {
                ACCENT_LIGHT
            } else if hov {
                BORDER_LIGHT
            } else {
                BORDER
            },
            12,
        );
        d.round(
            cx + d.sc(16),
            cy + (qh - d.sc(44)) / 2,
            d.sc(44),
            d.sc(44),
            if primary {
                ACCENT_DARK
            } else {
                mix_color(CARD, color, 0.20)
            },
            12,
        );
        let icon_x = cx + d.sc(16);
        let icon_y = cy + (qh - d.sc(44)) / 2;
        if i == 1 {
            // Draw the record symbol as a true filled circle rather than a font glyph.
            let dot = d.sc(12);
            d.round(
                icon_x + (d.sc(44) - dot) / 2,
                icon_y + (d.sc(44) - dot) / 2,
                dot,
                dot,
                RED,
                dot / 2,
            );
        } else {
            d.text_center(
                icon,
                icon_x,
                icon_y,
                d.sc(44),
                d.sc(44),
                &d.fonts.action_icon,
                if primary { TOP_BG } else { color },
            );
        }
        let key_w = (d.width_of(&hotkey, &d.fonts.small_bold) + d.sc(18)).clamp(d.sc(40), d.sc(72));
        d.text(
            title,
            cx + d.sc(76),
            cy + d.sc(15),
            qw - key_w - d.sc(102),
            d.sc(24),
            &d.fonts.h3,
            if primary { TOP_BG } else { TEXT },
        );
        d.text(
            &sub,
            cx + d.sc(76),
            cy + d.sc(47),
            qw - key_w - d.sc(102),
            d.sc(20),
            &d.fonts.small,
            if primary { TOP_BG } else { MUTED },
        );
        let key = rect(
            cx + qw - key_w - d.sc(14),
            cy + (qh - d.sc(38)) / 2,
            key_w,
            d.sc(38),
        );
        d.round(
            key.left,
            key.top,
            key.width_r(),
            key.height_r(),
            if primary { ACCENT_DARK } else { TOP_BG },
            7,
        );
        d.text_center(
            &hotkey,
            key.left,
            key.top,
            key.width_r(),
            key.height_r(),
            &d.fonts.small_bold,
            if primary { TOP_BG } else { TEXT },
        );
        st.hit(r, action);
    }
    cy += if compact_actions {
        qh * 3 + gap * 2 + d.sc(24)
    } else {
        qh + d.sc(24)
    };
    let status_h = d.sc(66);
    d.card(
        x,
        cy,
        w,
        status_h,
        if recording {
            mix_color(CARD, RED, 0.12)
        } else if st.snapshot.replay {
            mix_color(CARD, GREEN, 0.12)
        } else {
            CARD
        },
        if recording {
            mix_color(BORDER, RED, 0.45)
        } else if st.snapshot.replay {
            mix_color(BORDER, GREEN, 0.55)
        } else {
            BORDER
        },
        10,
    );
    d.round(
        x + d.sc(14),
        cy + d.sc(23),
        d.sc(12),
        d.sc(12),
        if recording {
            RED
        } else if st.snapshot.replay {
            GREEN
        } else {
            MUTED
        },
        6,
    );
    if !recording && st.snapshot.replay {
        d.text_center(
            "\u{E73E}",
            x + d.sc(12),
            cy + d.sc(21),
            d.sc(16),
            d.sc(16),
            &d.fonts.action_icon,
            TOP_BG,
        );
    }
    d.text(
        if recording {
            "Recording in progress"
        } else if st.snapshot.replay {
            "Replay buffer ready"
        } else {
            "Replay buffer off"
        },
        x + d.sc(76),
        cy + d.sc(5),
        d.sc(190),
        d.sc(22),
        &d.fonts.small_bold,
        if recording {
            RED
        } else if st.snapshot.replay {
            GREEN
        } else {
            MUTED
        },
    );
    d.text(
        &if recording {
            format!(
                "Recording · {} elapsed",
                format_duration(st.snapshot.recording_elapsed)
            )
        } else if st.snapshot.replay {
            format!(
                "Always capturing the last {} seconds",
                st.snapshot.settings.max_clip_seconds
            )
        } else {
            "No rolling capture is active.".to_string()
        },
        x + d.sc(76),
        cy + d.sc(29),
        w - d.sc(220),
        d.sc(18),
        &d.fonts.tiny,
        if recording { RED } else { MUTED },
    );
    if st.snapshot.replay && !recording {
        let (bx, bw, bar_y) = if w < d.sc(850) {
            (x + d.sc(76), (w - d.sc(100)).max(d.sc(40)), cy + d.sc(51))
        } else {
            (x + w * 29 / 100, w * 55 / 100, cy + d.sc(34))
        };
        d.round(bx, bar_y, bw, d.sc(7), mix_color(CARD, GREEN, 0.25), 4);
        let progress = (st.snapshot.replay_elapsed
            / st.snapshot.settings.max_clip_seconds.max(1) as f64)
            .clamp(0.0, 1.0) as f32;
        d.round(
            bx,
            bar_y,
            ((bw as f32 * progress).max(d.sc(7) as f32)) as i32,
            d.sc(7),
            GREEN,
            4,
        );
        if w >= d.sc(850) {
            d.text_right_side(
                &format!("{}s rolling buffer", st.snapshot.settings.max_clip_seconds),
                x + w - d.sc(12),
                cy + d.sc(26),
                &d.fonts.tiny_bold,
                MUTED,
            );
        }
    }
    cy += status_h + d.sc(34);
    d.fill(x, cy - d.sc(14), w, d.sc(1), BORDER);
    if st.snapshot.replay_save_active {
        let progress = st.snapshot.replay_save_progress.min(100) as i32;
        let label = format!("Saving clip… {progress}%");
        d.text(&label, x, cy, w, d.sc(18), &d.fonts.small_bold, TEXT);
        let bar_y = cy + d.sc(22);
        let bar_h = d.sc(7);
        d.round(x, bar_y, w, bar_h, CARD_2, 4);
        let fill_w = (w * progress / 100).clamp(0, w);
        if fill_w > 0 {
            d.round(x, bar_y, fill_w, bar_h, ACCENT, 4);
        }
        cy += d.sc(42);
    }
    // Recent captures
    let query = st.search();
    let items: Vec<MediaItem> = filtered_items(&st.snapshot.library.items, Tab::Home, &query, None)
        .into_iter()
        .cloned()
        .collect();
    let items: Vec<&MediaItem> = items.iter().collect();
    let view_all = rect(x + w - d.sc(86), cy, d.sc(86), d.sc(24));
    let va_hov = st.hovered(&view_all);
    d.text(
        "View all \u{2192}",
        view_all.left,
        cy,
        d.sc(86),
        d.sc(24),
        &d.fonts.small_bold,
        if va_hov { ACCENT_LIGHT } else { ACCENT },
    );
    st.hit(view_all, Action::Tab(Tab::Clips));
    d.text_center(
        "\u{E823}",
        x,
        cy,
        d.sc(42),
        d.sc(42),
        &d.fonts.action_icon,
        ACCENT_LIGHT,
    );
    d.text(
        "Recent captures",
        x + d.sc(60),
        cy,
        w - d.sc(170),
        d.sc(26),
        &d.fonts.h3,
        TEXT,
    );
    d.text(
        "Your latest clips and screenshots",
        x + d.sc(60),
        cy + d.sc(26),
        w - d.sc(170),
        d.sc(20),
        &d.fonts.small,
        MUTED,
    );
    cy += d.sc(65);
    if items.is_empty() {
        let eh = d.sc(180);
        d.card(x, cy, w, eh, CARD, BORDER, 13);
        d.round(
            x + w / 2 - d.sc(26),
            cy + d.sc(24),
            d.sc(52),
            d.sc(52),
            CARD_2,
            14,
        );
        d.text_center(
            "\u{2726}",
            x + w / 2 - d.sc(26),
            cy + d.sc(24),
            d.sc(52),
            d.sc(52),
            &d.fonts.icon,
            ACCENT,
        );
        d.text_center(
            if st.search().trim().is_empty() {
                "Your library starts here"
            } else {
                "No captures match your search"
            },
            x,
            cy + d.sc(86),
            w,
            d.sc(24),
            &d.fonts.h3,
            TEXT,
        );
        d.text_center(if st.search().trim().is_empty() { "Play a game or use a browser, then press Clip or Record - ClipVault detects what you were doing and files the capture in the right folder." } else { "Try a different game or app name, or clear the search box." }, x + d.sc(40), cy + d.sc(112), w - d.sc(80), d.sc(36), &d.fonts.small, MUTED);
        st.mark_content_end(cy + eh + d.sc(8));
    } else {
        cy = draw_media_grid(st, d, x, cy, w, &items[..items.len().min(8)], hdc, clip_top);
        if items.len() > 8 {
            let link = rect(x + w / 2 - d.sc(70), cy + d.sc(4), d.sc(140), d.sc(24));
            d.text_center(
                &format!("View all {} captures", items.len()),
                link.left,
                link.top,
                link.width_r(),
                link.height_r(),
                &d.fonts.small_bold,
                ACCENT,
            );
            st.hit(link, Action::Tab(Tab::Clips));
            cy += d.sc(28);
        }
        st.mark_content_end(cy + d.sc(6));
    }
}

fn draw_hero(
    st: &mut AppState,
    d: &Draw,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    target: &crate::models::CaptureTarget,
) {
    d.card(x, y, w, h, CARD, BORDER, 14);
    // ClipVault intentionally leaves the capture target empty while its own window is foreground.
    // Render a useful desktop fallback without changing the engine's capture-target semantics.
    let title = if target.title.trim().is_empty() {
        "Desktop"
    } else {
        target.title.as_str()
    };
    let category = if target.category.trim().is_empty() {
        "Desktop"
    } else {
        target.category.as_str()
    };
    let desktop = category.eq_ignore_ascii_case("Desktop") || target.hwnd == 0;
    let (screen_w, screen_h) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let display_w = if target.width > 0 {
        target.width
    } else {
        screen_w.max(1)
    };
    let display_h = if target.height > 0 {
        target.height
    } else {
        screen_h.max(1)
    };

    // Preview panel: charcoal layers and a centred monitor outline.
    let pw = d.sc(337).min(w * 32 / 100);
    let ph = d.sc(194).min(h - d.sc(30));
    let px = x + d.sc(16);
    let py = y + (h - ph) / 2;
    d.round(px, py, pw, ph, PANEL, 10);
    d.round(
        px + d.sc(6),
        py + d.sc(6),
        pw - d.sc(12),
        ph - d.sc(12),
        mix_color(PANEL, CARD_2, 0.52),
        8,
    );
    let cx = px + pw / 2;
    let cy = py + ph / 2 - d.sc(8);
    d.card(
        cx - d.sc(33),
        cy - d.sc(25),
        d.sc(66),
        d.sc(48),
        PANEL,
        GREEN,
        8,
    );
    d.round(cx - d.sc(27), cy - d.sc(19), d.sc(54), d.sc(36), TOP_BG, 5);
    d.round(cx - d.sc(4), cy + d.sc(23), d.sc(8), d.sc(13), GREEN, 2);
    d.round(cx - d.sc(23), cy + d.sc(35), d.sc(46), d.sc(4), GREEN, 2);
    d.text_center(
        "Choose what you want to capture",
        px + d.sc(12),
        py + ph - d.sc(24),
        pw - d.sc(24),
        d.sc(18),
        &d.fonts.tiny,
        MUTED,
    );

    let tx = px + pw + d.sc(26);
    let tw = (x + w - tx - d.sc(54)).max(d.sc(160));
    let badge_y = y + d.sc(20);
    let badge_w = d.sc(138);
    d.round(
        tx,
        badge_y,
        badge_w,
        d.sc(30),
        mix_color(CARD, GREEN, 0.17),
        15,
    );
    d.round(
        tx + d.sc(17),
        badge_y + d.sc(12),
        d.sc(6),
        d.sc(6),
        GREEN,
        3,
    );
    d.text(
        "Active display",
        tx + d.sc(29),
        badge_y,
        badge_w - d.sc(34),
        d.sc(30),
        &d.fonts.small_bold,
        GREEN,
    );

    d.text_center(
        "\u{E7F4}",
        tx,
        y + d.sc(61),
        d.sc(34),
        d.sc(36),
        &d.fonts.action_icon,
        MUTED,
    );
    d.text(
        title,
        tx + d.sc(42),
        y + d.sc(61),
        tw - d.sc(42),
        d.sc(36),
        &d.fonts.h2,
        TEXT,
    );
    let compact_chips = tw < d.sc(420);
    let desc = if desktop {
        format!("Windows desktop · {} × {}", display_w, display_h)
    } else {
        let process = if target.process.is_empty() {
            title
        } else {
            target.process.as_str()
        };
        if target.is_game {
            format!("{process} · recognised game")
        } else {
            format!("{process} · {}", category.to_ascii_lowercase())
        }
    };
    d.text(
        &desc,
        tx + d.sc(42),
        y + d.sc(98),
        tw - d.sc(42),
        d.sc(20),
        if compact_chips {
            &d.fonts.tiny
        } else {
            &d.fonts.small
        },
        MUTED,
    );

    let chip_y = y + h - d.sc(58);
    let rec_mode = st.snapshot.settings.record_mode();
    let chips = [
        ("\u{E916}", crate::capture_mode::fps_label(rec_mode.fps)),
        (
            "\u{E823}",
            format!(
                "{} Mbps",
                st.snapshot.settings.mode_bitrate_bps(&rec_mode) / 1_000_000
            ),
        ),
        ("\u{E734}", st.snapshot.settings.quality.clone()),
        ("\u{E753}", st.snapshot.settings.encoder.clone()),
    ];
    let mut chip_x = tx;
    for (i, (icon, label)) in chips.iter().enumerate() {
        let chip_w = if compact_chips {
            ((tw - d.sc(8)) / 2).max(d.sc(72))
        } else {
            d.width_of(label, &d.fonts.tiny_bold) + d.sc(34)
        };
        let current_x = if compact_chips {
            tx + (i % 2) as i32 * (chip_w + d.sc(8))
        } else {
            chip_x
        };
        let current_y = if compact_chips {
            y + d.sc(146) + (i / 2) as i32 * d.sc(39)
        } else {
            chip_y
        };
        let chip_h = if compact_chips { d.sc(34) } else { d.sc(45) };
        d.card(current_x, current_y, chip_w, chip_h, CARD_2, BORDER, 8);
        d.text_center(
            icon,
            current_x + d.sc(4),
            current_y,
            d.sc(22),
            chip_h,
            &d.fonts.action_icon,
            if i == 2 { ACCENT } else { MUTED },
        );
        d.text(
            label,
            current_x + d.sc(28),
            current_y,
            chip_w - d.sc(32),
            chip_h,
            &d.fonts.small_bold,
            if i == 2 { ACCENT_LIGHT } else { TEXT },
        );
        if !compact_chips {
            chip_x += chip_w + d.sc(8);
        }
    }

    // Preserve the existing game-catalog action for non-desktop foreground windows.
    if !desktop && !target.is_game && !target.process.is_empty() {
        let mark = rect(tx + d.sc(42), y + d.sc(124), d.sc(124), d.sc(20));
        let hov = st.hovered(&mark);
        d.text_center(
            "Mark as game",
            mark.left,
            mark.top,
            mark.width_r(),
            mark.height_r(),
            &d.fonts.small_bold,
            if hov { ACCENT_LIGHT } else { ACCENT },
        );
        st.hit(mark, Action::MarkTargetAsGame);
    }

    // Keep the folder shortcut only for a real named target, not the synthetic desktop fallback.
    let link = rect(x + w - d.sc(42), y + d.sc(14), d.sc(28), d.sc(28));
    let hov = st.hovered(&link);
    d.text_center(
        "\u{E76C}",
        link.left,
        link.top,
        link.width_r(),
        link.height_r(),
        &d.fonts.action_icon,
        if hov { ACCENT_LIGHT } else { MUTED },
    );
    if !desktop && !title.trim().is_empty() {
        st.hit(link, Action::GameFolder(title.to_string()));
    }
}
fn sanitize_runtime(s: &str) -> String {
    s.trim().to_string()
}

fn draw_gallery(st: &mut AppState, d: &Draw, x: i32, y: i32, w: i32, _h: i32, hdc: HDC) {
    let query = st.search();
    let filter = st.filter_game.clone();
    let tab = st.tab;
    let owned: Vec<MediaItem> =
        filtered_items(&st.snapshot.library.items, tab, &query, filter.as_deref())
            .into_iter()
            .cloned()
            .collect();
    let items: Vec<&MediaItem> = owned.iter().collect();
    let mut cy = y;
    // Filter chips
    let show_filter =
        st.filter_game.is_some() || (st.tab == Tab::Clips) || st.tab == Tab::Screenshots;
    if show_filter {
        let mut cx = x;
        if let Some(g) = st.filter_game.clone() {
            let r = rect(
                cx,
                cy,
                d.width_of(&g, &d.fonts.small_bold) + d.sc(44),
                d.sc(28),
            );
            d.card(
                r.left,
                r.top,
                r.width_r(),
                r.height_r(),
                0x352a1a,
                ACCENT_DARK,
                14,
            );
            d.text(
                &format!("{}  ?", g),
                r.left + d.sc(12),
                r.top,
                r.width_r() - d.sc(16),
                r.height_r(),
                &d.fonts.small_bold,
                ACCENT_LIGHT,
            );
            let hov = st.hovered(&r);
            let _ = hov;
            st.hit(r, Action::ClearFilter);
            cx += r.width_r() + d.sc(8);
        }
        if st.filter_game.is_none() {
            let group_label = match st.tab {
                Tab::Clips => "clips",
                Tab::Screenshots => "screenshots",
                Tab::Favorites => "favorites",
                _ => "captures",
            };
            d.text(
                &format!("{} {}", items.len(), group_label),
                cx,
                cy,
                d.sc(200),
                d.sc(28),
                &d.fonts.small_bold,
                MUTED,
            );
        }
        cy += d.sc(38);
    }
    if items.is_empty() {
        let eh = d.sc(230);
        d.card(x, cy, w, eh, CARD, BORDER, 14);
        d.round(
            x + w / 2 - d.sc(30),
            cy + d.sc(32),
            d.sc(60),
            d.sc(60),
            CARD_2,
            16,
        );
        let (icon, color) = match st.tab {
            Tab::Screenshots => ("\u{25A2}", TEAL),
            Tab::Favorites => ("\u{2605}", ACCENT),
            Tab::Clips => ("\u{25B6}", ACCENT),
            _ => ("\u{2726}", ACCENT),
        };
        d.text_center(
            icon,
            x + w / 2 - d.sc(30),
            cy + d.sc(32),
            d.sc(60),
            d.sc(60),
            &d.fonts.h2,
            color,
        );
        let (label, sub) = match st.tab {
            Tab::Clips if st.filter_game.is_some() => ("Nothing here yet", "Capture something in this game or app and it will appear in this folder."),
            Tab::Clips => ("No clips yet", "Press Record (or your recording shortcut). Clips are saved automatically, up to the length set in Settings."),
            Tab::Screenshots => ("No screenshots yet", "Press Screenshot (or your screenshot shortcut) to save a PNG of the game, browser or desktop you are looking at."),
            Tab::Favorites => ("No favorites yet", "Open any capture and press Favorite - starred items are protected from automatic cleanup."),
            _ => ("Nothing here yet", "Use the capture buttons above or your hotkeys."),
        };
        d.text_center(label, x, cy + d.sc(108), w, d.sc(26), &d.fonts.h2, TEXT);
        d.text_center(
            sub,
            x + d.sc(40),
            cy + d.sc(138),
            w - d.sc(80),
            d.sc(36),
            &d.fonts.small,
            MUTED,
        );
        if st.tab == Tab::Favorites || (st.tab == Tab::Clips && st.filter_game.is_none()) {
            // helpful primary action inside the empty state
            let label = if st.tab == Tab::Favorites {
                "Browse clips"
            } else {
                "Start recording"
            };
            let bw = d.sc(170);
            let bx = x + (w - bw) / 2;
            button(
                st,
                d,
                bx,
                cy + d.sc(176),
                bw,
                d.sc(34),
                label,
                if st.tab == Tab::Favorites {
                    Action::Tab(Tab::Clips)
                } else {
                    Action::Record
                },
                BtnStyle::Ghost,
                true,
            );
        }
        st.mark_content_end(cy + eh + d.sc(6));
        return;
    }
    let end = draw_media_grid(st, d, x, cy, w, &items, hdc, 0);
    st.mark_content_end(end + d.sc(6));
}

/// Draws the grid of media cards. Returns the y position just below the grid.
#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn draw_media_grid(
    st: &mut AppState,
    d: &Draw,
    x: i32,
    y: i32,
    w: i32,
    items: &[&MediaItem],
    hdc: HDC,
    clip_top: i32,
) -> i32 {
    let gap = d.sc(16);
    let cols = if w >= d.sc(1080) {
        4
    } else if w >= d.sc(760) {
        3
    } else {
        2
    };
    let card_w = (w - gap * (cols - 1)) / cols;
    let thumb_h = ((card_w as f32 * 0.49).round() as i32).max(d.sc(86));
    let card_h = thumb_h + d.sc(98);
    let mut y = y;
    let mut idx = 0usize;
    while idx < items.len() {
        let row_y = y;
        // Paint only cards intersecting the viewport vertically (with a small margin), but keep
        // hit regions limited to visible pixels so off-screen widgets cannot be clicked.
        let mut any_visible = false;
        for col in 0..cols as usize {
            let Some(item) = items.get(idx + col) else {
                break;
            };
            let cx = x + col as i32 * (card_w + gap);
            let r = rect(cx, row_y, card_w, card_h);
            let visible = r.bottom > clip_top - d.sc(4) && r.top < d.p.height + d.sc(4);
            if visible {
                any_visible = true;
                draw_media_card(st, d, &r, card_w, card_h, thumb_h, item, hdc, clip_top);
            }
        }
        let _ = any_visible;
        y = row_y + card_h + gap;
        idx += cols as usize;
    }
    y - gap
}

#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn draw_media_card(
    st: &mut AppState,
    d: &Draw,
    r: &RECT,
    cw: i32,
    ch: i32,
    th: i32,
    item: &MediaItem,
    hdc: HDC,
    clip_top: i32,
) {
    let x = r.left;
    let y = r.top;
    let hovered = st.hovered(r);
    let accent = category_color(&item.category);
    d.card(
        x,
        y,
        cw,
        ch,
        if hovered { CARD_2 } else { CARD },
        if hovered { BORDER_LIGHT } else { BORDER },
        12,
    );
    // Thumbnail region
    let tx = x + d.sc(5);
    let ty = y + d.sc(5);
    let tw = cw - d.sc(10);
    let thh = th - d.sc(5);
    d.round(tx, ty, tw, thh, mix_color(CARD, accent, 0.17), 9);
    // Register the whole card as a hover target before the star/menu hit regions.
    if item.kind == "clip" {
        st.hit(*r, Action::HoverPreview(item.id.clone()));
    }
    let thumb = if item.exists {
        ensure_thumb(st, item)
    } else {
        None
    };
    let live_frame = st
        .hover_player
        .as_ref()
        .filter(|(id, _)| id == &item.id)
        .and_then(|(_, p)| p.frame.as_ref())
        .map(|f| Thumb {
            width: f.width,
            height: f.height,
            pixels: f.bgra.clone(),
        });
    let thumb = live_frame.as_ref().or(thumb.as_ref());
    if let Some(t) = thumb.as_ref() {
        // Fill the thumbnail viewport with a centred cover crop (no letterboxing).
        draw_thumb_cover(hdc, tx, ty, tw, thh, t);
    } else if item.kind == "screenshot" && item.exists {
        // Still decoding - quiet placeholder.
        d.text_center("Loading preview.", tx, ty, tw, thh, &d.fonts.tiny, MUTED_2);
    } else {
        let cx = tx + tw / 2;
        let cy = ty + thh / 2;
        d.round(
            cx - d.sc(28),
            cy - d.sc(28),
            d.sc(56),
            d.sc(56),
            mix_color(CARD, accent, 0.30),
            15,
        );
        d.text_center(
            category_glyph(&item.category),
            cx - d.sc(28),
            cy - d.sc(28),
            d.sc(56),
            d.sc(56),
            &d.fonts.icon_big,
            mix_color(accent, TEXT, 0.18),
        );
        if item.kind == "clip" {
            // Play button on clips (open in the default media player).
            let pr = d.sc(26);
            d.round(cx - pr / 2, cy + d.sc(34), pr, d.sc(26), TOP_BG, 13);
            d.text_center(
                "\u{25B6}",
                cx - d.sc(10),
                cy + d.sc(34),
                d.sc(20),
                d.sc(26),
                &d.fonts.small_bold,
                TEXT,
            );
        }
    }
    // The reference uses a small PNG badge for still images; clip cards stay clean.
    if item.kind == "screenshot" {
        let kind_label = "PNG";
        let kw = d.width_of(kind_label, &d.fonts.tiny_bold) + d.sc(16);
        d.round(
            tx + tw - kw - d.sc(8),
            ty + d.sc(8),
            kw,
            d.sc(20),
            TOP_BG,
            5,
        );
        d.text_center(
            kind_label,
            tx + tw - kw - d.sc(8),
            ty + d.sc(8),
            kw,
            d.sc(20),
            &d.fonts.tiny_bold,
            TEAL,
        );
    }
    if item.kind == "clip" {
        let dur = format_duration(item.duration_seconds);
        let dw = d.width_of(&dur, &d.fonts.tiny_bold) + d.sc(14);
        d.round(
            tx + tw - dw - d.sc(8),
            ty + d.sc(8),
            dw,
            d.sc(19),
            TOP_BG,
            5,
        );
        d.text_center(
            &dur,
            tx + tw - dw - d.sc(8),
            ty + d.sc(8),
            dw,
            d.sc(19),
            &d.fonts.tiny_bold,
            TEXT,
        );
    }
    // Favorite star (registered before the card so it wins hit testing)
    let star = rect(tx + d.sc(7), ty + d.sc(7), d.sc(27), d.sc(23));
    let shov = st.hovered(&star);
    if item.favorite || shov {
        d.round(
            star.left,
            star.top,
            d.sc(27),
            d.sc(23),
            if item.favorite { 0x45331a } else { 0x232938 },
            6,
        );
        d.text_center(
            if item.favorite {
                "\u{2605}"
            } else {
                "\u{2606}"
            },
            star.left,
            star.top - 1,
            d.sc(27),
            d.sc(23),
            &d.fonts.small_bold,
            if item.favorite { ACCENT_LIGHT } else { TEXT },
        );
        st.hit(star, Action::Favorite(item.id.clone(), !item.favorite));
    }
    // Metadata
    d.text(
        &item.title,
        x + d.sc(12),
        y + th + d.sc(1),
        cw - d.sc(46),
        d.sc(22),
        &d.fonts.body_bold,
        TEXT,
    );
    d.text_center(
        category_glyph(&item.category),
        x + d.sc(10),
        y + th + d.sc(24),
        d.sc(20),
        d.sc(18),
        &d.fonts.icon,
        MUTED,
    );
    d.text(
        &item.game,
        x + d.sc(34),
        y + th + d.sc(22),
        cw - d.sc(58),
        d.sc(20),
        &d.fonts.small,
        MUTED,
    );
    let meta = format!(
        "{} · {}",
        short_date(&item.created_label),
        format_bytes(item.size_bytes)
    );
    d.text(
        &meta,
        x + d.sc(12),
        y + th + d.sc(45),
        cw - d.sc(24),
        d.sc(18),
        &d.fonts.tiny,
        MUTED,
    );
    let menu = rect(x + cw - d.sc(34), y + th + d.sc(1), d.sc(24), d.sc(22));
    let mhov = st.hovered(&menu);
    if mhov {
        d.round(menu.left, menu.top, d.sc(24), d.sc(22), CARD_2, 5);
    }
    d.text_center(
        "\u{2026}",
        menu.left,
        menu.top - 4,
        d.sc(24),
        d.sc(22),
        &d.fonts.h3,
        if mhov { TEXT } else { MUTED },
    );
    st.hit(menu, Action::CardMenu(item.id.clone()));
    if !item.exists {
        d.round(tx, ty, tw, thh, 0x0a0c11, 9);
        d.text_center(
            "File missing on disk",
            tx,
            ty,
            tw,
            thh,
            &d.fonts.small_bold,
            RED,
        );
    }
    // Whole card opens a preview and reveals actions.
    let open_rect = if item.exists {
        rect(x, y, cw, ch)
    } else {
        rect(x, y, cw, th)
    };
    let _ = clip_top;
    st.hit(open_rect, Action::OpenPreview(item.id.clone()));
}

/// (category, game, slug, icon) -> (clips, screenshots, bytes)
type GameGroupKey = (String, String, String, String);

fn draw_games(st: &mut AppState, d: &Draw, x: i32, y: i32, w: i32, _h: i32, _hdc: HDC) {
    let mut groups: std::collections::BTreeMap<GameGroupKey, (usize, usize, u64)> =
        std::collections::BTreeMap::new();
    for it in &st.snapshot.library.items {
        let key = (
            it.category.clone(),
            it.game.clone(),
            it.slug.clone(),
            match it.category.as_str() {
                "Games" => "Gamepad",
                "Browser" => "Globe",
                "Applications" => "App",
                _ => "Desktop",
            }
            .to_string(),
        );
        let e = groups.entry(key).or_insert((0, 0, 0));
        if it.kind == "clip" {
            e.0 += 1;
        } else {
            e.1 += 1;
        }
        e.2 += it.size_bytes;
    }
    let query = st.search();
    let q = query.trim().to_ascii_lowercase();
    if !q.is_empty() {
        // Search shows matching captures instead of folders, so every capture is reachable.
        let owned: Vec<MediaItem> =
            filtered_items(&st.snapshot.library.items, Tab::Home, &query, None)
                .into_iter()
                .cloned()
                .collect();
        let items: Vec<&MediaItem> = owned.iter().collect();
        let heading = format!(
            "{} capture{} matching '{}'",
            items.len(),
            if items.len() == 1 { "" } else { "s" },
            q
        );
        d.text(&heading, x, y, w, d.sc(22), &d.fonts.small_bold, MUTED);
        let end = draw_media_grid(st, d, x, y + d.sc(30), w, &items, _hdc, y);
        st.mark_content_end(end + d.sc(6));
        return;
    }
    if groups.is_empty() {
        d.card(x, y, w, d.sc(210), CARD, BORDER, 14);
        d.round(
            x + w / 2 - d.sc(30),
            y + d.sc(26),
            d.sc(60),
            d.sc(60),
            CARD_2,
            16,
        );
        d.text_center(
            "\u{25C6}",
            x + w / 2 - d.sc(30),
            y + d.sc(26),
            d.sc(60),
            d.sc(60),
            &d.fonts.h2,
            ACCENT,
        );
        d.text_center(
            "No spaces yet",
            x,
            y + d.sc(98),
            w,
            d.sc(26),
            &d.fonts.h2,
            TEXT,
        );
        d.text_center("When you capture a game, browser page, application or the desktop, ClipVault creates a folder for it under CaptureLibrary and lists it here.", x + d.sc(40), y + d.sc(128), w - d.sc(80), d.sc(40), &d.fonts.small, MUTED);
        st.mark_content_end(y + d.sc(216));
        return;
    }
    // category sections in a stable order
    let order = ["Games", "Browser", "Applications", "Desktop", "Other"];
    let mut cy = y;
    for cat in order {
        let rows: Vec<_> = groups.iter().filter(|((c, _, _, _), _)| c == cat).collect();
        if rows.is_empty() {
            continue;
        }
        let label = match cat {
            "Games" => "Games",
            "Browser" => "Browser pages & sites",
            "Applications" => "Applications",
            "Desktop" => "Desktop",
            _ => "Other",
        };
        let color = category_color(cat);
        d.round(x, cy + d.sc(5), d.sc(8), d.sc(8), color, 4);
        d.text(
            label,
            x + d.sc(15),
            cy,
            d.sc(260),
            d.sc(20),
            &d.fonts.small_bold,
            0xd4dae6,
        );
        d.text(
            &format!("? {}", rows.len()),
            x + d.sc(270),
            cy,
            d.sc(80),
            d.sc(20),
            &d.fonts.small,
            MUTED_2,
        );
        cy += d.sc(26);
        let cols = if w >= d.sc(1000) {
            3
        } else if w >= d.sc(680) {
            2
        } else {
            1
        };
        let gap = d.sc(12);
        let cw = (w - gap * (cols - 1)) / cols;
        let ch = d.sc(88);
        for (i, entry) in rows.iter().enumerate() {
            let ((cat2, name, slug, _icon), (clips, shots, bytes)) = entry;
            let cx = x + (i as i32 % cols) * (cw + gap);
            let gy = cy + (i as i32 / cols) * (ch + gap);
            let r = rect(cx, gy, cw, ch);
            let hov = st.hovered(&r);
            d.card(
                cx,
                gy,
                cw,
                ch,
                if hov { CARD_2 } else { CARD },
                if hov { BORDER_LIGHT } else { BORDER },
                11,
            );
            d.round(
                cx + d.sc(12),
                gy + d.sc(14),
                d.sc(40),
                d.sc(40),
                mix_color(CARD, category_color(cat2), 0.24),
                11,
            );
            d.text_center(
                glyph_icon_for(cat2.as_str()),
                cx + d.sc(12),
                gy + d.sc(14),
                d.sc(40),
                d.sc(40),
                &d.fonts.icon,
                category_color(cat2),
            );
            d.text(
                name,
                cx + d.sc(62),
                gy + d.sc(11),
                cw - d.sc(74),
                d.sc(24),
                &d.fonts.h3,
                TEXT,
            );
            let counts = match (*clips, *shots) {
                (c, 0) => format!("{c} clip{}", if c == 1 { "" } else { "s" }),
                (0, s) => format!("{s} screenshot{}", if s == 1 { "" } else { "s" }),
                (c, s) => format!(
                    "{c} clip{} + {s} screenshot{}",
                    if c == 1 { "" } else { "s" },
                    if s == 1 { "" } else { "s" }
                ),
            };
            d.text(
                &counts,
                cx + d.sc(62),
                gy + d.sc(34),
                cw - d.sc(74),
                d.sc(20),
                &d.fonts.small,
                MUTED,
            );
            d.fill(cx + d.sc(12), gy + d.sc(62), cw - d.sc(24), 1, 0x252b37);
            let folder = st.folder_for(slug, cat2);
            let rel = {
                folder
                    .strip_prefix(Path::new(&st.snapshot.library.root))
                    .unwrap_or(&folder)
                    .to_string_lossy()
                    .replace('\\', "/")
            };
            d.text(
                &rel,
                cx + d.sc(12),
                gy + d.sc(64),
                cw - d.sc(92),
                d.sc(22),
                &d.fonts.tiny,
                MUTED_2,
            );
            d.text_right_side(
                &format_bytes(*bytes),
                cx + cw - d.sc(12),
                gy + d.sc(64),
                &d.fonts.tiny_bold,
                MUTED,
            );
            let folder_btn = rect(cx + cw - d.sc(34), gy + d.sc(8), d.sc(26), d.sc(24));
            let fhov = st.hovered(&folder_btn);
            if fhov {
                d.round(
                    folder_btn.left,
                    folder_btn.top,
                    d.sc(26),
                    d.sc(24),
                    0x2a3040,
                    6,
                );
            }
            d.text_center(
                "\u{2197}",
                folder_btn.left,
                folder_btn.top,
                d.sc(26),
                d.sc(24),
                &d.fonts.small_bold,
                if fhov { TEXT } else { MUTED },
            );
            st.hit(folder_btn, Action::RevealFolder(folder));
            st.hit(r, Action::GameFolder(name.clone()));
        }
        let rows_count = rows.len() as i32;
        cy += ((rows_count + cols - 1) / cols) * (ch + gap) + d.sc(8);
    }
    st.mark_content_end(cy);
}

fn draw_settings(st: &mut AppState, d: &Draw, x: i32, top: i32, w: i32, h: i32, hdc: HDC) {
    let _ = hdc;
    let (title, subtitle) = page_title(st);
    d.text(title, x, top, w - d.sc(420), d.sc(38), &d.fonts.h1, TEXT);
    d.text(
        subtitle,
        x,
        top + d.sc(39),
        w - d.sc(420),
        d.sc(20),
        &d.fonts.small,
        MUTED,
    );
    let dirty = st.settings_dirty || st.editing_key.is_some();
    let btn_y = top + d.sc(2);
    let btn_h = d.sc(36);
    let mut right = x + w;
    let resolve_w = d.width_of("Discard changes", &d.fonts.small_bold) + d.sc(28);
    if dirty {
        right -= resolve_w;
        button(
            st,
            d,
            right,
            btn_y,
            resolve_w,
            btn_h,
            "Discard changes",
            Action::DiscardSettings,
            BtnStyle::Ghost,
            true,
        );
        right -= d.sc(8);
    }
    let save_label = if dirty { "Save changes" } else { "Saved ?" };
    let save_w = (d.width_of(save_label, &d.fonts.small_bold) + d.sc(36)).max(d.sc(112));
    right -= save_w;
    button(
        st,
        d,
        right,
        btn_y,
        save_w,
        btn_h,
        save_label,
        Action::SaveSettings,
        if dirty {
            BtnStyle::Primary
        } else {
            BtnStyle::Subtle
        },
        dirty,
    );

    let body_top = top + d.sc(78);
    let body_h = (h - body_top - d.sc(18)).max(100);
    st.viewport_height = body_h;
    st.clip_top = body_top;
    st.clip_bottom = body_top + body_h;
    st.hit_clip = Some(body_top);
    let draft = st.draft();
    let mut y = body_top - st.scroll;
    let card_pad = d.sc(20);
    let cx = x + card_pad;
    let cw = w - d.sc(40);
    // Column widths for the two-column form rows.
    let label_w = d.sc(196);
    let control_x = cx + label_w;
    let control_w = cw - label_w;

    // --- Capture ---
    let sec1_h = d.sc(capture_section_height(&draft, &st.snapshot, &st.engine));
    if y + sec1_h > body_top && y < body_top + body_h {
        d.card(x, y, w, sec1_h, PANEL, BORDER, 13);
        let mut sy = y + d.sc(16);
        let t = "Capture";
        d.text(t, cx, sy, cw, d.sc(24), &d.fonts.h3, TEXT);
        d.text(
            "How clips and screenshots are recorded and encoded.",
            cx,
            sy + d.sc(23),
            cw,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        sy += d.sc(52);
        // Row helper closures can't borrow mutable state; laid out explicitly.
        // Clip length
        d.text(
            "F8 replay length",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Replay-window duration saved by F8 (F9 recording is unlimited)",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        field_box(
            st,
            d,
            FieldKey::MaxSeconds,
            control_x,
            sy - d.sc(4),
            d.sc(76),
            true,
        );
        d.text(
            "seconds",
            control_x + d.sc(86),
            sy - d.sc(4),
            d.sc(80),
            d.sc(36),
            &d.fonts.small,
            MUTED,
        );
        sy += d.sc(52);
        // Frame rate (per mode)
        d.text(
            "Frame rate",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "F8 clips and F9 recordings each have their own rate and size",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(36),
            &d.fonts.tiny,
            MUTED,
        );
        sy += d.sc(50);
        let rec = draft.record_mode();
        let rep = draft.replay_mode();
        sy = fps_mode_row(st, d, cx, sy, label_w, control_x, control_w, false, rep.fps);
        sy = fps_mode_row(st, d, cx, sy, label_w, control_x, control_w, true, rec.fps);
        d.text(
            "Hover preview FPS",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Playback rate for muted clip-card hover previews only",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(30),
            &d.fonts.tiny,
            MUTED,
        );
        let preview_rates = [10u32, 15, 30];
        let preview_labels = ["10", "15", "30"];
        let preview_active = preview_rates.map(|n| draft.preview_fps == n);
        chips(
            st,
            d,
            control_x,
            sy - d.sc(2),
            &preview_labels,
            &preview_active,
            |i| Action::SetPreviewFps(preview_rates[i]),
            |_| false,
        );
        sy += d.sc(52);
        sy += d.sc(10);
        // Resolution (per mode)
        d.text(
            "Resolution",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Native keeps what the game or window renders",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(36),
            &d.fonts.tiny,
            MUTED,
        );
        sy += d.sc(50);
        sy = res_mode_row(st, d, cx, sy, label_w, control_x, false, rep.resolution);
        sy = res_mode_row(st, d, cx, sy, label_w, control_x, true, rec.resolution);
        d.text(
            "Preset scaling",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Resolution presets always fit and letterbox the source to the exact preset size. Native keeps the source size.",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(36),
            &d.fonts.tiny,
            MUTED,
        );
        // The old scaling preference is retained in settings.json for backwards compatibility,
        // but presets now always apply consistently and Native is the explicit no-scale option.
        d.text(
            "No additional scaling setting is needed. Existing settings are migrated without changing the selected resolution.",
            control_x,
            sy + d.sc(4),
            control_w - d.sc(12),
            d.sc(36),
            &d.fonts.tiny,
            MUTED_2,
        );
        sy += d.sc(62);
        // Bitrate
        d.text(
            "Bitrate",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Recommended follows resolution and FPS; custom lets you choose",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(36),
            &d.fonts.tiny,
            MUTED,
        );
        let bitrate_custom = crate::capture_mode::parse_bitrate_mode(&draft.bitrate_mode)
            == crate::capture_mode::BitrateMode::Custom;
        let rec_bitrate = crate::capture_mode::recommended_bitrate_mbps(rec.resolution, rec.fps);
        let rep_bitrate = crate::capture_mode::recommended_bitrate_mbps(rep.resolution, rep.fps);
        chips(
            st,
            d,
            control_x,
            sy - d.sc(2),
            &["Recommended", "Custom"],
            &[!bitrate_custom, bitrate_custom],
            |i| {
                Action::SetBitrateMode(if i == 0 {
                    crate::capture_mode::BitrateMode::Recommended
                } else {
                    crate::capture_mode::BitrateMode::Custom
                })
            },
            |_| false,
        );
        let rec_label = crate::capture_mode::fps_label(rec.fps);
        let rep_label = crate::capture_mode::fps_label(rep.fps);
        let rec_res = crate::capture_mode::resolution_label(rec.resolution);
        let rep_res = crate::capture_mode::resolution_label(rep.resolution);
        if !bitrate_custom {
            d.text(
                &format!("Recommended: F9 {rec_bitrate} Mbps ({rec_res}, {rec_label}) · F8 {rep_bitrate} Mbps ({rep_res}, {rep_label})"),
                control_x + d.sc(230),
                sy - d.sc(2),
                (control_w - d.sc(240)).max(120),
                d.sc(32),
                &d.fonts.tiny,
                ACCENT_LIGHT,
            );
            sy += d.sc(52);
        } else {
            field_box(
                st,
                d,
                FieldKey::Bitrate,
                control_x,
                sy - d.sc(4),
                d.sc(76),
                true,
            );
            d.text(
                "Mbps",
                control_x + d.sc(86),
                sy - d.sc(4),
                d.sc(60),
                d.sc(36),
                &d.fonts.small,
                MUTED,
            );
            d.text(
                &format!("Recommended: F9 {rec_bitrate} Mbps · F8 {rep_bitrate} Mbps"),
                control_x + d.sc(150),
                sy - d.sc(4),
                (control_w - d.sc(160)).max(120),
                d.sc(36),
                &d.fonts.tiny,
                MUTED,
            );
            sy += d.sc(46);
            // Amber warnings for custom values far from the recommendation.
            let mut warned = false;
            for wmsg in crate::capture_mode::custom_bitrate_warnings(
                rec.resolution,
                rec.fps,
                draft.bitrate_mbps,
            ) {
                d.text(
                    &format!("F9 recording: {wmsg}"),
                    control_x,
                    sy,
                    control_w - d.sc(12),
                    d.sc(18),
                    &d.fonts.tiny,
                    AMBER,
                );
                sy += d.sc(18);
                warned = true;
            }
            for wmsg in crate::capture_mode::custom_bitrate_warnings(
                rep.resolution,
                rep.fps,
                draft.bitrate_mbps,
            ) {
                d.text(
                    &format!("F8 clips: {wmsg}"),
                    control_x,
                    sy,
                    control_w - d.sc(12),
                    d.sc(18),
                    &d.fonts.tiny,
                    AMBER,
                );
                sy += d.sc(18);
                warned = true;
            }
            if !warned {
                d.text(
                    "Within the recommended range (half to double) - no warnings.",
                    control_x,
                    sy,
                    control_w - d.sc(12),
                    d.sc(18),
                    &d.fonts.tiny,
                    MUTED_2,
                );
                sy += d.sc(18);
            }
            sy += d.sc(8);
        }
        // Replay-window warning: amber when the adaptive payload budget holds less than the clip
        // length at the chosen F8 frame rate and effective resolution.
        let target = &st.snapshot.target;
        let src = (target.width.max(2) as u32, target.height.max(2) as u32);
        let src = crate::capture_mode::frame_output(src.0, src.1, &rep).unwrap_or(src);
        let encoded_bitrate = if st.snapshot.replay_encoded {
            Some(draft.mode_bitrate_bps(&rep))
        } else {
            None
        };
        if let Some(wmsg) = crate::capture_mode::replay_budget_warning_for_path(
            draft.max_clip_seconds as f64,
            &rep,
            src,
            st.engine.replay_memory.budget(),
            encoded_bitrate,
        ) {
            d.text(
                &wmsg,
                control_x,
                sy,
                control_w - d.sc(12),
                d.sc(36),
                &d.fonts.tiny,
                AMBER,
            );
            sy += d.sc(38);
        }
        // Encoder
        d.text(
            "Encoder",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Auto picks H.264 for the widest compatibility",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        let enc = draft.encoder.clone();
        chips(
            st,
            d,
            control_x,
            sy - d.sc(2),
            &["Auto", "H.264", "H.265"],
            &[enc == "Auto", enc == "H.264", enc == "H.265"],
            |i| Action::SetEncoder(["Auto", "H.264", "H.265"][i].into()),
            |_| false,
        );
        sy += d.sc(52);
        // Quality
        d.text(
            "Quality",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Preset hint for the encoder (bitrate sets the output size)",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        let q = draft.quality.clone();
        chips(
            st,
            d,
            control_x,
            sy - d.sc(2),
            &["Low", "Medium", "High", "Ultra"],
            &[q == "Low", q == "Medium", q == "High", q == "Ultra"],
            |i| Action::SetQuality(["Low", "Medium", "High", "Ultra"][i].into()),
            |_| false,
        );
        sy += d.sc(52);
        // Capture GPU
        d.text(
            "Capture GPU",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Adapter used to encode and copy frames",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        let gpu_label = if draft.gpu == "Auto" {
            "Auto - best available adapter".to_string()
        } else {
            st.snapshot
                .adapters
                .iter()
                .find(|a| a.id == draft.gpu)
                .map(|a| format!("{} ? {} MB", a.name, a.dedicated_vram_mb))
                .unwrap_or_else(|| draft.gpu.clone())
        };
        dropdown(
            st,
            d,
            control_x,
            sy - d.sc(4),
            (control_w - d.sc(12)).min(d.sc(420)),
            &gpu_label,
            Action::OpenGpuMenu(RECT::default()),
        );
        sy += d.sc(50);
        // Toggles row
        d.fill(cx, sy, cw, 1, 0x242a37);
        sy += d.sc(12);
        let col_w = cw / 2;
        let left_y = sy;
        let mut ly = toggle_row(
            st,
            d,
            cx,
            left_y,
            col_w - d.sc(10),
            "Capture cursor",
            "Draw the mouse pointer into captures",
            draft.capture_cursor,
            0,
        );
        ly = toggle_row(
            st,
            d,
            cx,
            ly,
            col_w - d.sc(10),
            "Direct capture",
            "Windows Graphics Capture (recommended)",
            draft.direct_capture,
            1,
        );
        ly = toggle_row(
            st,
            d,
            cx,
            ly,
            col_w - d.sc(10),
            "Clip on any target",
            "Allow F8 on any app; otherwise only recognized games. Mark this app as a game from Home.",
            draft.clip_any_target,
            6,
        );
        let _ = ly;
        let f8_encoder_status = if draft.encoder == "H.265" {
            "F8 buffering: JPEG; HEVC is preferred when saving"
        } else if crate::encoder::hardware_h264_encoder_available() {
            "F8 encoding: continuous H.264 (hardware encoder available)"
        } else {
            "F8 encoding: JPEG replay buffer (no hardware H.264 encoder found)"
        };
        d.text(
            f8_encoder_status,
            cx,
            ly,
            col_w - d.sc(10),
            d.sc(18),
            &d.fonts.tiny,
            MUTED_2,
        );
        let mut ry = sy;
        ry = toggle_row(
            st,
            d,
            cx + col_w,
            ry,
            col_w - d.sc(4),
            "Microphone",
            if !draft.microphone {
                "Off - your mic is not saved into clips"
            } else {
                "Included in clips - mixed into the MP4 audio track"
            },
            draft.microphone,
            2,
        );
        ry = toggle_row(
            st,
            d,
            cx + col_w,
            ry,
            col_w - d.sc(4),
            "System audio",
            if draft.system_audio {
                "Included in clips - game, calls and other playback (loopback)"
            } else {
                "Off - playback audio is not saved into clips"
            },
            draft.system_audio,
            3,
        );
        let _ = (ry, control_x, control_w);
    }
    y += sec1_h + d.sc(14);

    // --- Storage ---
    let sec2_h = d.sc(420);
    if y + sec2_h > body_top && y < body_top + body_h {
        d.card(x, y, w, sec2_h, PANEL, BORDER, 13);
        let mut sy = y + d.sc(16);
        d.text(
            "Storage and Application Behaviour",
            cx,
            sy,
            cw,
            d.sc(24),
            &d.fonts.h3,
            TEXT,
        );
        d.text("Keep the library inside a size budget - the oldest unstarred captures are cleared first.", cx, sy + d.sc(23), cw, d.sc(18), &d.fonts.tiny, MUTED);
        sy += d.sc(52);
        d.text(
            "Maximum storage",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Oldest unstarred captures are removed first",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        field_box(
            st,
            d,
            FieldKey::Limit,
            control_x,
            sy - d.sc(4),
            d.sc(76),
            true,
        );
        d.text(
            "GB",
            control_x + d.sc(86),
            sy - d.sc(4),
            d.sc(40),
            d.sc(36),
            &d.fonts.small,
            MUTED,
        );
        d.text(
            &format!(
                "{} used of {}",
                format_bytes(st.snapshot.library.storage_used_bytes),
                format_bytes(st.snapshot.library.storage_limit_bytes)
            ),
            control_x + d.sc(136),
            sy - d.sc(4),
            control_w - d.sc(150),
            d.sc(36),
            &d.fonts.small,
            MUTED,
        );
        sy += d.sc(52);
        d.text(
            "Library folder",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Captures go into CaptureLibrary inside this folder",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        let browse_w = d.width_of("Browse.", &d.fonts.small_bold) + d.sc(30);
        let reset_w = d.width_of("Restore", &d.fonts.small_bold) + d.sc(30);
        let field_w = control_w - browse_w - reset_w - d.sc(20) - d.sc(8);
        field_box(
            st,
            d,
            FieldKey::LibraryRoot,
            control_x,
            sy - d.sc(4),
            field_w,
            false,
        );
        button(
            st,
            d,
            control_x + field_w + d.sc(8),
            sy - d.sc(4),
            browse_w,
            d.sc(36),
            "Browse.",
            Action::PickRoot,
            BtnStyle::Ghost,
            true,
        );
        button(
            st,
            d,
            control_x + field_w + browse_w + d.sc(16),
            sy - d.sc(4),
            reset_w,
            d.sc(36),
            "Restore",
            Action::ResetRoot,
            BtnStyle::Ghost,
            true,
        );
        sy += d.sc(52);
        let mut ty = toggle_row(
            st,
            d,
            cx,
            sy,
            cw,
            "Automatic cleanup",
            "Remove the oldest unstarred item when the limit is reached - starred items stay",
            draft.auto_delete,
            4,
        );
        ty += d.sc(6);
        ty = toggle_row(
            st,
            d,
            cx,
            ty,
            cw,
            "Start ClipVault with Windows",
            "Register this app for the current Windows user only",
            draft.start_with_windows,
            5,
        );
        ty = toggle_row(
            st,
            d,
            cx,
            ty,
            cw,
            "Close to system tray",
            "Keep recording and replay capture running when the window is closed",
            draft.close_to_tray,
            7,
        );
        ty = toggle_row(
            st,
            d,
            cx,
            ty,
            cw,
            "Confirm exit while recording",
            "Ask before stopping an active recording and exiting",
            draft.confirm_exit_while_recording,
            8,
        );
        d.text(
            &format!(
                "Videos: {}",
                PathBuf::from(&st.snapshot.root).join("Videos").display()
            ),
            cx,
            ty + d.sc(2),
            cw,
            d.sc(18),
            &d.fonts.tiny,
            MUTED_2,
        );
        d.text(
            &format!(
                "Screenshots: {}",
                PathBuf::from(&st.snapshot.root)
                    .join("Screenshots")
                    .display()
            ),
            cx,
            ty + d.sc(20),
            cw,
            d.sc(18),
            &d.fonts.tiny,
            MUTED_2,
        );
    }
    y += sec2_h + d.sc(14);

    // --- Shortcuts ---
    let sec3_h = d.sc(252);
    if y + sec3_h > body_top && y < body_top + body_h {
        d.card(x, y, w, sec3_h, PANEL, BORDER, 13);
        let mut sy = y + d.sc(16);
        d.text("Shortcuts", cx, sy, cw, d.sc(24), &d.fonts.h3, TEXT);
        d.text(
            "Click a shortcut, then press the new key combination on your keyboard. Esc cancels.",
            cx,
            sy + d.sc(23),
            cw,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        sy += d.sc(54);
        let rows: [(FieldKey, &str, &str, usize); 4] = [
            (
                FieldKey::ClipKey,
                "Save clip",
                "Caps a clip of the targeted screen",
                0,
            ),
            (
                FieldKey::RecordKey,
                "Start / stop recording",
                "Toggles bounded recording",
                1,
            ),
            (
                FieldKey::ShotKey,
                "Screenshot",
                "Saves a full-resolution PNG",
                2,
            ),
            (
                FieldKey::ShowKey,
                "Show ClipVault",
                "Brings this window to the front",
                3,
            ),
        ];
        let half = cw / 2;
        for (key, label, sub, idx) in rows {
            let col = idx % 2;
            let row = idx / 2;
            let fx = cx + col as i32 * half;
            let fy = sy + row as i32 * d.sc(74);
            d.text(
                label,
                fx,
                fy,
                half - d.sc(170),
                d.sc(22),
                &d.fonts.body_bold,
                TEXT,
            );
            d.text(
                sub,
                fx,
                fy + d.sc(21),
                half - d.sc(170),
                d.sc(18),
                &d.fonts.tiny,
                MUTED,
            );
            field_box(
                st,
                d,
                key,
                fx + half - d.sc(160),
                fy - d.sc(2),
                d.sc(142),
                false,
            );
            if !st.hotkeys[idx] {
                let reason = st.hotkey_errors[idx]
                    .clone()
                    .unwrap_or_else(|| "could not be registered".to_string());
                d.text(
                    &format!("{reason} - try another"),
                    fx + half - d.sc(160),
                    fy + d.sc(34),
                    half - d.sc(160),
                    d.sc(16),
                    &d.fonts.tiny,
                    RED,
                );
            }
        }
    }
    y += sec3_h + d.sc(14);

    // --- Recognition & profile ---
    let sec4_h = d.sc(268);
    if y + sec4_h > body_top && y < body_top + body_h {
        d.card(x, y, w, sec4_h, PANEL, BORDER, 13);
        let mut sy = y + d.sc(16);
        d.text(
            "Game recognition & audio",
            cx,
            sy,
            cw,
            d.sc(24),
            &d.fonts.h3,
            TEXT,
        );
        d.text("ClipVault identifies the game, browser page or app in the foreground and files captures automatically.", cx, sy + d.sc(23), cw, d.sc(18), &d.fonts.tiny, MUTED);
        sy += d.sc(54);
        d.text(
            "Game catalog",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Recognizes popular launchers, executables and window titles",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        d.text(&format!("{} titles loaded ? incl. Valorant, CS2, Fortnite, Minecraft, Warzone, League, GTA.", st.snapshot.library.games.len()), control_x, sy - d.sc(4), control_w - d.sc(116), d.sc(36), &d.fonts.small, MUTED);
        button(
            st,
            d,
            x + w - card_pad - d.sc(104),
            sy - d.sc(4),
            d.sc(104),
            d.sc(34),
            "Reset catalog",
            Action::ResetGames,
            BtnStyle::Ghost,
            true,
        );
        sy += d.sc(52);
        d.text(
            "Microphone",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Device preference for voice recording",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        let mic_label = if draft.microphone_device == "Default" {
            "System default microphone".to_string()
        } else {
            draft.microphone_device.clone()
        };
        dropdown(
            st,
            d,
            control_x,
            sy - d.sc(4),
            d.sc(280),
            &mic_label,
            Action::OpenAudioMenu(RECT::default()),
        );
        sy += d.sc(50);
        d.fill(cx, sy, cw, 1, 0x242a37);
        sy += d.sc(12);
        d.text(
            "Settings profile",
            cx,
            sy,
            label_w,
            d.sc(20),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            "Save or load settings-export.json in the library folder",
            cx,
            sy + d.sc(19),
            label_w,
            d.sc(18),
            &d.fonts.tiny,
            MUTED,
        );
        let ex_w = d.width_of("Export JSON", &d.fonts.small_bold) + d.sc(26);
        let im_w = d.width_of("Import JSON", &d.fonts.small_bold) + d.sc(26);
        button(
            st,
            d,
            control_x,
            sy - d.sc(4),
            ex_w,
            d.sc(32),
            "Export JSON",
            Action::ExportSettings,
            BtnStyle::Ghost,
            true,
        );
        button(
            st,
            d,
            control_x + ex_w + d.sc(8),
            sy - d.sc(4),
            im_w,
            d.sc(32),
            "Import JSON",
            Action::ImportSettings,
            BtnStyle::Ghost,
            true,
        );
        let info = if st.capture_access.available {
            format!("Graphics Capture   ?   {}", st.capture_access.status)
        } else {
            format!("Graphics Capture   !   {}", st.capture_access.status)
        };
        d.text(
            &info,
            control_x + ex_w + im_w + d.sc(20),
            sy - d.sc(4),
            control_w - ex_w - im_w - d.sc(20),
            d.sc(32),
            &d.fonts.tiny,
            if st.capture_access.available {
                MUTED_2
            } else {
                ACCENT
            },
        );
    }
    y += sec4_h + d.sc(3);
    st.mark_content_end(y + st.scroll);
    st.hit_clip = None;
    let content_h = (st.content_y_end - body_top).max(body_h);
    st.content_height = content_h;
    let max_scroll = (content_h - body_h).max(0);
    if st.scroll > max_scroll {
        st.scroll = max_scroll;
    }
    if max_scroll > 0 {
        draw_scrollbar_at(st, d, x + w + d.sc(14), body_top, body_h);
    }
}

fn draw_scrollbar_at(st: &mut AppState, d: &Draw, x: i32, top: i32, height: i32) {
    draw_scrollbar(st, d, x, top, height);
}

#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn fps_mode_row(
    st: &mut AppState,
    d: &Draw,
    cx: i32,
    sy: i32,
    label_w: i32,
    control_x: i32,
    control_w: i32,
    record: bool,
    fps: crate::capture_mode::FpsSetting,
) -> i32 {
    use crate::capture_mode::{FpsSetting, FPS_PRESETS};
    let title = if record {
        "F9 recording FPS"
    } else {
        "F8 clip FPS"
    };
    let sub = if record {
        "Live recording (F9). Independent of F8 clips."
    } else {
        "Replay buffer saved by F8. Independent of F9 recordings."
    };
    d.text(title, cx, sy, label_w, d.sc(20), &d.fonts.body_bold, TEXT);
    d.text(
        sub,
        cx,
        sy + d.sc(19),
        label_w,
        d.sc(30),
        &d.fonts.tiny,
        MUTED,
    );
    let presets: Vec<u32> = FPS_PRESETS.to_vec();
    let labels: Vec<String> = presets.iter().map(|n| n.to_string()).collect();
    let label_refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
    let active: Vec<bool> = presets
        .iter()
        .map(|n| fps == FpsSetting::Fixed(*n))
        .collect();
    chips(
        st,
        d,
        control_x,
        sy - d.sc(2),
        &label_refs,
        &active,
        |i| Action::SetModeFps(record, FpsSetting::Fixed(presets[i])),
        |_| false,
    );
    let row2 = sy + d.sc(36);
    let key = if record {
        FieldKey::CustomFpsRecord
    } else {
        FieldKey::CustomFpsReplay
    };
    d.text(
        "Custom (1-512)",
        control_x,
        row2,
        d.sc(104),
        d.sc(32),
        &d.fonts.tiny,
        MUTED,
    );
    field_box(
        st,
        d,
        key,
        control_x + d.sc(104),
        row2 - d.sc(2),
        d.sc(76),
        true,
    );
    button(
        st,
        d,
        control_x + d.sc(186),
        row2 - d.sc(2),
        d.sc(56),
        d.sc(36),
        "Use",
        Action::CommitField,
        BtnStyle::Ghost,
        true,
    );
    let note = if let FpsSetting::Fixed(n) = fps {
        if FPS_PRESETS.contains(&n) {
            "Higher is smoother but uses more CPU and disk."
        } else {
            "Custom fixed rate (1 to 512). Values outside that range are rejected."
        }
    } else {
        "Higher is smoother but uses more CPU and disk."
    };
    d.text(
        note,
        control_x,
        row2 + d.sc(34),
        control_w - d.sc(12),
        d.sc(18),
        &d.fonts.tiny,
        MUTED_2,
    );
    row2 + d.sc(62)
}

#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn res_mode_row(
    st: &mut AppState,
    d: &Draw,
    cx: i32,
    sy: i32,
    label_w: i32,
    control_x: i32,
    record: bool,
    res: crate::capture_mode::Resolution,
) -> i32 {
    use crate::capture_mode::{Resolution, ResolutionPreset};
    let title = if record {
        "F9 recording resolution"
    } else {
        "F8 clip resolution"
    };
    let sub = if record {
        "Live recording (F9). Independent of F8 clips."
    } else {
        "Replay buffer saved by F8. Independent of F9 recordings."
    };
    d.text(title, cx, sy, label_w, d.sc(20), &d.fonts.body_bold, TEXT);
    d.text(
        sub,
        cx,
        sy + d.sc(19),
        label_w,
        d.sc(18),
        &d.fonts.tiny,
        MUTED,
    );
    let items: [(&str, Resolution); 5] = [
        ("Native", Resolution::Native),
        ("720p", Resolution::Preset(ResolutionPreset::P720)),
        ("1080p", Resolution::Preset(ResolutionPreset::P1080)),
        ("1440p", Resolution::Preset(ResolutionPreset::P1440)),
        ("4K", Resolution::Preset(ResolutionPreset::K4)),
    ];
    let labels: Vec<&str> = items.iter().map(|(l, _)| *l).collect();
    let active: Vec<bool> = items.iter().map(|(_, r)| res == *r).collect();
    chips(
        st,
        d,
        control_x,
        sy - d.sc(2),
        &labels,
        &active,
        |i| Action::SetModeResolution(record, items[i].1),
        |_| false,
    );
    sy + d.sc(48)
}

/// Layout height (in 96-dpi units) of the Capture card in Settings, mirroring the increments
/// used by `draw_settings` so the card always fits its rows, warnings included.
fn capture_section_height(
    draft: &Settings,
    snap: &Snapshot,
    engine: &crate::engine::Engine,
) -> i32 {
    use crate::capture_mode::{parse_bitrate_mode, BitrateMode};
    let rec = draft.record_mode();
    let rep = draft.replay_mode();
    let mut h = 16 + 52; // top padding + title
    h += 52; // clip length
    h += 50; // frame-rate header
    h += 98 + 98; // F8 + F9 fps rows (chips + custom field/note)
    h += 52; // independent hover-preview FPS selector
    h += 10; // gap
    h += 50; // resolution header
    h += 48 + 48; // F8 + F9 resolution rows
    h += 62; // scaling row + note
    let bitrate_custom = parse_bitrate_mode(&draft.bitrate_mode) == BitrateMode::Custom;
    h += if bitrate_custom {
        let mut n = 0;
        n += crate::capture_mode::custom_bitrate_warnings(
            rec.resolution,
            rec.fps,
            draft.bitrate_mbps,
        )
        .len() as i32;
        n += crate::capture_mode::custom_bitrate_warnings(
            rep.resolution,
            rep.fps,
            draft.bitrate_mbps,
        )
        .len() as i32;
        if n == 0 {
            n = 1;
        }
        46 + 18 * n + 8
    } else {
        52
    };
    let src = (
        snap.target.width.max(2) as u32,
        snap.target.height.max(2) as u32,
    );
    let src = crate::capture_mode::frame_output(src.0, src.1, &rep).unwrap_or(src);
    let encoded_bitrate = if snap.replay_encoded {
        Some(draft.mode_bitrate_bps(&rep))
    } else {
        None
    };
    if crate::capture_mode::replay_budget_warning_for_path(
        draft.max_clip_seconds as f64,
        &rep,
        src,
        engine.replay_memory.budget(),
        encoded_bitrate,
    )
    .is_some()
    {
        h += 38;
    }
    h += 52 + 52 + 50; // encoder, quality, GPU
    h += 13 + 12; // divider
    h += 132; // three toggle rows
    h += 16; // bottom padding
    h
}

#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn chips(
    st: &mut AppState,
    d: &Draw,
    x: i32,
    y: i32,
    labels: &[&str],
    active: &[bool],
    action: impl Fn(usize) -> Action,
    _extra: impl Fn(usize) -> bool,
) {
    let mut cx = x;
    let h = d.sc(32);
    for (i, label) in labels.iter().enumerate() {
        let on = *active.get(i).unwrap_or(&false);
        let cw = (d.width_of(label, &d.fonts.small_bold) + d.sc(30)).max(d.sc(56));
        let r = rect(cx, y, cw, h);
        let hov = st.hovered(&r);
        d.card(
            cx,
            y,
            cw,
            h,
            if on {
                0x3d2e19
            } else if hov {
                0x242a36
            } else {
                0x11141b
            },
            if on { ACCENT } else { BORDER },
            8,
        );
        d.text_center(
            label,
            cx,
            y,
            cw,
            h,
            &d.fonts.small_bold,
            if on {
                ACCENT_LIGHT
            } else if hov {
                TEXT
            } else {
                MUTED
            },
        );
        st.hit(r, action(i));
        cx += cw + d.sc(6);
    }
}

fn dropdown(st: &mut AppState, d: &Draw, x: i32, y: i32, w: i32, label: &str, open: Action) {
    let h = d.sc(36);
    let r = rect(x, y, w, h);
    let hov = st.hovered(&r);
    d.card(
        x,
        y,
        w,
        h,
        if hov { 0x171b25 } else { 0x11141b },
        if hov { BORDER_LIGHT } else { BORDER },
        8,
    );
    d.text(label, x + d.sc(11), y, w - d.sc(36), h, &d.fonts.body, TEXT);
    d.text_center(
        "\u{25BE}",
        x + w - d.sc(26),
        y,
        d.sc(20),
        h,
        &d.fonts.small_bold,
        if hov { TEXT } else { MUTED },
    );
    let action = match open {
        Action::OpenGpuMenu(_) => Action::OpenGpuMenu(r),
        Action::OpenAudioMenu(_) => Action::OpenAudioMenu(r),
        other => other,
    };
    st.hit(r, action);
}

fn field_box(st: &mut AppState, d: &Draw, key: FieldKey, x: i32, y: i32, w: i32, numeric: bool) {
    let h = d.sc(36);
    let focused = st.editing_key == Some(key);
    let r = rect(x, y, w, h);
    let hov = st.hovered(&r);
    let (border, bg) = if focused {
        (ACCENT, 0x0f1219)
    } else if hov {
        (BORDER_LIGHT, 0x141821)
    } else {
        (BORDER, 0x11141b)
    };
    if let Some(f) = st.fields.get_mut(&key) {
        f.rect = r;
    }
    let buffer = st
        .fields
        .get(&key)
        .map(|f| f.buffer.clone())
        .unwrap_or_default();
    d.card(x, y, w, h, bg, border, 8);
    if key == FieldKey::LibraryRoot {
        if focused {
            d.text(
                &buffer,
                x + d.sc(10),
                y,
                w - d.sc(18),
                h,
                &d.fonts.body,
                TEXT,
            );
        } else {
            d.text(
                &buffer,
                x + d.sc(10),
                y,
                w - d.sc(18),
                h,
                &d.fonts.body,
                if buffer.is_empty() { MUTED_2 } else { 0xd5dbe7 },
            );
        }
    } else if focused
        && matches!(
            key,
            FieldKey::ClipKey | FieldKey::RecordKey | FieldKey::ShotKey | FieldKey::ShowKey
        )
    {
        let shown = if st.key_preview.is_empty() {
            "Press shortcut.".to_string()
        } else {
            st.key_preview.clone()
        };
        d.text(
            &shown,
            x + d.sc(10),
            y,
            w - d.sc(18),
            h,
            &d.fonts.small_bold,
            if st.key_preview.is_empty() {
                MUTED_2
            } else {
                ACCENT_LIGHT
            },
        );
    } else {
        let shown = if focused {
            format!("{buffer}|")
        } else {
            buffer.clone()
        };
        let font = if numeric {
            &d.fonts.body_bold
        } else if key == FieldKey::LibraryRoot {
            &d.fonts.body
        } else {
            &d.fonts.small_bold
        };
        d.text(
            &shown,
            x + d.sc(10),
            y,
            w - d.sc(18),
            h,
            font,
            if focused { TEXT } else { 0xe3e7ef },
        );
    }
    let _ = numeric;
    st.hit(r, Action::EditField(key));
}

#[allow(clippy::too_many_arguments)]
// Immediate-mode drawing/recording helpers take geometry, style and data directly; a struct would only add noise.
fn toggle_row(
    st: &mut AppState,
    d: &Draw,
    x: i32,
    y: i32,
    w: i32,
    label: &str,
    sub: &str,
    value: bool,
    key: u8,
) -> i32 {
    let h = d.sc(44);
    let r = rect(x, y, w, h);
    let hov = st.hovered(&r);
    if hov {
        d.round(x, y, w, h, 0x1b202a, 8);
    }
    d.text(
        label,
        x + d.sc(10),
        y + d.sc(1),
        w - d.sc(70),
        d.sc(22),
        &d.fonts.body_bold,
        TEXT,
    );
    d.text(
        sub,
        x + d.sc(10),
        y + d.sc(20),
        w - d.sc(70),
        d.sc(18),
        &d.fonts.tiny,
        MUTED,
    );
    let tw = d.sc(38);
    let th = d.sc(21);
    let tx = x + w - tw - d.sc(12);
    let ty = y + (h - th) / 2;
    d.round(
        tx,
        ty,
        tw,
        th,
        if value { ACCENT } else { 0x303746 },
        th / 2,
    );
    let kx = if value { tx + tw - th } else { tx + d.sc(2) };
    d.round(
        kx + d.sc(1),
        ty + d.sc(2),
        th - d.sc(4),
        th - d.sc(4),
        if value { 0x1d1306 } else { 0xb8c0cf },
        (th - d.sc(4)) / 2,
    );
    st.hit(r, Action::SetToggle(key, !value));
    y + h
}

// ---------- preview & toast ----------

fn draw_toast(st: &mut AppState, d: &Draw, w: i32, h: i32, message: &str, is_err: bool) {
    let text_w = d.width_of(message, &d.fonts.small_bold).min(w - d.sc(120));
    let tw = text_w + d.sc(44);
    let tx = (w - tw) / 2;
    let ty = h - d.sc(56);
    d.card(
        tx,
        ty,
        tw,
        d.sc(38),
        if is_err { 0x3a1d24 } else { 0x222836 },
        if is_err { RED } else { BORDER_LIGHT },
        11,
    );
    d.round(
        tx + d.sc(15),
        ty + d.sc(15),
        d.sc(8),
        d.sc(8),
        if is_err { RED } else { GREEN },
        4,
    );
    d.text(
        message,
        tx + d.sc(30),
        ty,
        tw - d.sc(40),
        d.sc(38),
        &d.fonts.small_bold,
        if is_err { 0xffd5da } else { TEXT },
    );
    let _ = st;
}

fn draw_preview(st: &mut AppState, d: &Draw, w: i32, h: i32, id: &str, hdc: HDC) {
    let Some(item) = st
        .snapshot
        .library
        .items
        .iter()
        .find(|i| i.id == id)
        .cloned()
    else {
        st.selected = None;
        return;
    };
    // Scrim
    d.fill(0, 0, w, h, 0x07090d);
    st.hits.clear();
    // Register scrim first so any control added later wins the reverse search.
    st.hit(rect(0, 0, w, h), Action::ClosePreview);
    let modal_w = (w - d.sc(80)).min(d.sc(1080));
    let modal_h = (h - d.sc(70)).min(d.sc(780));
    let x = (w - modal_w) / 2;
    let y = (h - modal_h) / 2;
    d.card(x, y, modal_w, modal_h, 0x141823, 0x3b4559, 14);
    let viewer_h = modal_h - d.sc(142);
    let vx = x + d.sc(12);
    let vy = y + d.sc(12);
    let vw = modal_w - d.sc(24);
    d.round(vx, vy, vw, viewer_h, 0x090b10, 10);
    let path = st.item_path(&item);
    let playable = item.kind == "clip"
        && st
            .player
            .as_ref()
            .map(|(pid, _)| pid == &item.id)
            .unwrap_or(false);
    if !item.exists || !path.exists() {
        d.text_center(
            "This file is no longer on disk",
            vx,
            vy,
            vw,
            viewer_h,
            &d.fonts.h3,
            RED,
        );
    } else if item.kind == "screenshot" {
        let loaded = if let Some(cached) = st.preview_images.get(&item.id) {
            cached.clone()
        } else {
            // Decode specifically for the large preview surface. Gallery thumbnails are capped
            // at 520x300 and are intentionally not suitable for full-size viewing.
            let decoded = load_image_wic(
                &path,
                (vw - d.sc(8)).max(1) as u32,
                (viewer_h - d.sc(8)).max(1) as u32,
                true,
            );
            st.preview_images.insert(item.id.clone(), decoded.clone());
            decoded
        };
        if let Some(t) = loaded {
            let (iw, ih) = fit_size(
                t.width,
                t.height,
                (vw - d.sc(8)).max(1) as u32,
                (viewer_h - d.sc(8)).max(1) as u32,
            );
            let ix = vx + (vw - iw as i32) / 2;
            let iy = vy + (viewer_h - ih as i32) / 2;
            draw_thumb(hdc, ix, iy, iw as i32, ih as i32, &t);
        } else {
            d.text_center(
                "Preview could not be decoded - use 'Open in player' to view the original.",
                vx,
                vy,
                vw,
                viewer_h,
                &d.fonts.body,
                MUTED,
            );
        }
    } else if playable {
        let controls_h = d.sc(78);
        let stage_h = (viewer_h - controls_h).max(d.sc(80));
        // Copy out the display state we need; keep the player borrowed only briefly.
        let (frame_opt, playing, ended, muted, has_audio, duration, current_time, player_error) = {
            let (_, ps) = st.player.as_mut().unwrap();
            // Clone only the Arc: copying the full BGRA frame on every paint caused
            // unnecessary multi-megabyte memory traffic at playback frame rate.
            let f = ps.player.frame.clone();
            (
                f,
                ps.player.playing,
                ps.player.ended,
                ps.player.muted,
                ps.player.has_audio,
                ps.player.duration.max(0.0),
                ps.player.current_time,
                ps.player.last_error.clone(),
            )
        };
        if let Some(e) = &player_error {
            d.text_center(e, vx, vy + d.sc(10), vw, d.sc(24), &d.fonts.small, RED);
        }
        let center_hit = rect(
            vx + vw / 2 - d.sc(34),
            vy + stage_h / 2 - d.sc(34),
            d.sc(68),
            d.sc(68),
        );
        if let Some(frame) = frame_opt {
            let (iw, ih) = fit_size(
                frame.width,
                frame.height,
                (vw - d.sc(8)).max(1) as u32,
                (stage_h - d.sc(8)).max(1) as u32,
            );
            let ix = vx + (vw - iw as i32) / 2;
            let iy = vy + (stage_h - ih as i32) / 2;
            let paint_started = std::time::Instant::now();
            draw_bgra_frame(
                hdc,
                ix,
                iy,
                iw as i32,
                ih as i32,
                &frame.bgra,
                frame.width,
                frame.height,
            );
            let paint_elapsed = paint_started.elapsed();
            if let Some((_, ps)) = st.player.as_mut() {
                ps.paint_frames += 1;
                ps.paint_total += paint_elapsed;
                ps.paint_max = ps.paint_max.max(paint_elapsed);
                if ps.paint_window_started.elapsed() >= std::time::Duration::from_secs(5) {
                    let seconds = ps.paint_window_started.elapsed().as_secs_f64().max(0.001);
                    crate::log::info(format!(
                        "Player GDI diagnostics: {:.1} frame paints/s, avg/max StretchDIBits {:.2}/{:.2} ms",
                        ps.paint_frames as f64 / seconds,
                        ps.paint_total.as_secs_f64() * 1000.0 / ps.paint_frames.max(1) as f64,
                        ps.paint_max.as_secs_f64() * 1000.0,
                    ));
                    ps.paint_window_started = std::time::Instant::now();
                    ps.paint_frames = 0;
                    ps.paint_total = std::time::Duration::ZERO;
                    ps.paint_max = std::time::Duration::ZERO;
                }
            }
            if !playing && !ended {
                let px = vx + vw / 2;
                let py = vy + stage_h / 2;
                d.round(
                    px - d.sc(34),
                    py - d.sc(34),
                    d.sc(68),
                    d.sc(68),
                    0x000000,
                    34,
                );
                d.round(px - d.sc(30), py - d.sc(30), d.sc(60), d.sc(60), ACCENT, 30);
                d.text_center(
                    "\u{25B6}",
                    px - d.sc(26),
                    py - d.sc(29),
                    d.sc(52),
                    d.sc(60),
                    &d.fonts.icon_big,
                    0x1d1205,
                );
            }
        } else {
            d.text_center("Decoding clip…", vx, vy, vw, stage_h, &d.fonts.body, MUTED);
        }
        // Controls strip: play/pause, replay, -5s, +5s, mute, seek bar, time.
        let cy = vy + stage_h + d.sc(8);
        let btn = d.sc(34);
        let play_label = if playing { "\u{23F8}" } else { "\u{25B6}" };
        let x0 = vx + d.sc(10);
        let r_play = button(
            st,
            d,
            x0,
            cy,
            btn,
            btn,
            play_label,
            Action::PlayerTogglePlay,
            BtnStyle::Primary,
            true,
        );
        let r_replay = button(
            st,
            d,
            x0 + btn + d.sc(6),
            cy,
            btn,
            btn,
            "\u{23EA}",
            Action::PlayerReplay,
            BtnStyle::Ghost,
            true,
        );
        let r_back = button(
            st,
            d,
            x0 + (btn + d.sc(6)) * 2,
            cy,
            d.sc(48),
            btn,
            "-5s",
            Action::PlayerBack,
            BtnStyle::Ghost,
            true,
        );
        let r_fwd = button(
            st,
            d,
            x0 + (btn + d.sc(6)) * 2 + d.sc(54),
            cy,
            d.sc(48),
            btn,
            "+5s",
            Action::PlayerForward,
            BtnStyle::Ghost,
            true,
        );
        let mute_x = x0 + (btn + d.sc(6)) * 2 + d.sc(110);
        let mute_label = if muted || !has_audio {
            "\u{1F507}"
        } else {
            "\u{1F50A}"
        };
        let _ = button(
            st,
            d,
            mute_x,
            cy,
            btn,
            btn,
            mute_label,
            Action::PlayerMute,
            BtnStyle::Ghost,
            true,
        );
        let _ = (r_play, r_replay, r_back, r_fwd);
        let time_w = d.sc(116);
        let bar_x = mute_x + btn + d.sc(10);
        let bar_w = (vx + vw - d.sc(10) - time_w - d.sc(8) - bar_x).max(d.sc(120));
        let bar_y = cy + btn / 2;
        d.round(bar_x, bar_y - d.sc(3), bar_w, d.sc(6), 0x2a2f3d, 3);
        let frac = if duration > 0.0 {
            (current_time / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        if frac > 0.0 {
            d.round(
                bar_x,
                bar_y - d.sc(3),
                ((bar_w as f32) * frac).max(d.sc(6) as f32) as i32,
                d.sc(6),
                ACCENT,
                3,
            );
        }
        let knob_x = bar_x + (bar_w as f32 * frac) as i32;
        d.round(
            knob_x - d.sc(6),
            bar_y - d.sc(6),
            d.sc(12),
            d.sc(12),
            0xffffff,
            6,
        );
        // Seek hit area: clicking seeks to the clicked fraction of the clip.
        let seek_frac = match st.hover {
            Some((px, _)) => ((px - bar_x) as f64 / bar_w.max(1) as f64).clamp(0.0, 1.0),
            None => frac as f64,
        };
        st.hit(
            rect(bar_x, bar_y - d.sc(14), bar_w, d.sc(28)),
            Action::PlayerSeek(seek_frac),
        );
        if !playing && !ended {
            st.hit(center_hit, Action::PlayerTogglePlay);
        }
        let time = format!(
            "{} / {}",
            format_clock(current_time),
            format_clock(duration)
        );
        d.text(
            &time,
            bar_x + bar_w + d.sc(8),
            cy,
            time_w,
            btn,
            &d.fonts.small_bold,
            0xd7dce8,
        );
        if ended {
            d.text_center(
                "Playback finished - press replay or the play button.",
                vx,
                vy + stage_h - d.sc(40),
                vw,
                d.sc(24),
                &d.fonts.small_bold,
                0xffffff,
            );
        }
    } else {
        // Clip preview that could not open in the built-in player: offer the system player.
        let accent = category_color(&item.category);
        d.round(
            vx + (vw - d.sc(300)) / 2,
            vy + (viewer_h / 2 - d.sc(92)).max(d.sc(20)),
            d.sc(300),
            d.sc(160),
            mix_color(0x0c1018, accent, 0.16),
            14,
        );
        let px = vx + vw / 2;
        let py = vy + viewer_h / 2 - d.sc(12);
        d.round(px - d.sc(36), py - d.sc(36), d.sc(72), d.sc(72), ACCENT, 36);
        d.text_center(
            "\u{25B6}",
            px - d.sc(30),
            py - d.sc(35),
            d.sc(60),
            d.sc(72),
            &d.fonts.icon_big,
            0x1d1205,
        );
        d.text_center(
            "Press 'Open in player' to play this clip",
            px - d.sc(220),
            py + d.sc(54),
            d.sc(440),
            d.sc(24),
            &d.fonts.body,
            0xd7dce8,
        );
        if let Some((_, ps)) = st.player.as_ref() {
            if let Some(e) = &ps.error {
                d.text_center(
                    e,
                    vx,
                    vy + viewer_h - d.sc(60),
                    vw,
                    d.sc(24),
                    &d.fonts.small,
                    RED,
                );
            }
        }
    }
    // Info
    let iy = y + d.sc(12) + viewer_h + d.sc(12);
    d.text(
        &item.game,
        x + d.sc(20),
        iy,
        modal_w - d.sc(230),
        d.sc(28),
        &d.fonts.h2,
        TEXT,
    );
    let kind = if item.kind == "clip" {
        "Clip"
    } else {
        "Screenshot"
    };
    let dims = format!("{}x{}", item.width, item.height);
    let duration_text = if item.kind == "screenshot" {
        "-".to_string()
    } else {
        format_duration(item.duration_seconds)
    };
    let clip_fps = st
        .player
        .as_ref()
        .map(|(_, ps)| ps.player.nominal_fps)
        .filter(|fps| *fps > 0.0)
        .map(|fps| format!("{fps:.2} FPS"))
        .unwrap_or_else(|| "FPS unavailable".to_string());
    let info = format!(
        "{} | {} | {} | {} | {} | {}",
        kind,
        duration_text,
        dims,
        clip_fps,
        format_bytes(item.size_bytes),
        short_date(&item.created_label)
    );
    d.text(
        &info,
        x + d.sc(20),
        iy + d.sc(28),
        modal_w - d.sc(230),
        d.sc(20),
        &d.fonts.small,
        MUTED,
    );
    let sub = path.to_string_lossy().to_string();
    d.text(
        &sub,
        x + d.sc(20),
        iy + d.sc(48),
        modal_w - d.sc(230),
        d.sc(18),
        &d.fonts.tiny,
        MUTED_2,
    );
    // Buttons
    let by = y + modal_h - d.sc(54);
    let pw = d.width_of("Open in player", &d.fonts.small_bold) + d.sc(28);
    let fw = d.width_of("Show in folder", &d.fonts.small_bold) + d.sc(28);
    let cw = d.width_of("Copy path", &d.fonts.small_bold) + d.sc(28);
    let sw = d.width_of(
        if item.favorite {
            "\u{2605} Favorite"
        } else {
            "\u{2606} Favorite"
        },
        &d.fonts.small_bold,
    ) + d.sc(28);
    let dw = d.width_of("Delete", &d.fonts.small_bold) + d.sc(28);
    let gap = d.sc(8);
    let total = pw + fw + cw + sw + dw + gap * 4;
    let mut bx = x + modal_w - d.sc(16) - total;
    button(
        st,
        d,
        bx,
        by,
        pw,
        d.sc(36),
        "Open in player",
        Action::OpenFile(item.id.clone()),
        BtnStyle::Primary,
        true,
    );
    bx += pw + gap;
    button(
        st,
        d,
        bx,
        by,
        fw,
        d.sc(36),
        "Show in folder",
        Action::Reveal(item.id.clone()),
        BtnStyle::Ghost,
        true,
    );
    bx += fw + gap;
    button(
        st,
        d,
        bx,
        by,
        cw,
        d.sc(36),
        "Copy path",
        Action::CopyPath(item.id.clone()),
        BtnStyle::Ghost,
        true,
    );
    bx += cw + gap;
    button(
        st,
        d,
        bx,
        by,
        sw,
        d.sc(36),
        if item.favorite {
            "\u{2605} Favorite"
        } else {
            "\u{2606} Favorite"
        },
        Action::Favorite(item.id.clone(), !item.favorite),
        if item.favorite {
            BtnStyle::Primary
        } else {
            BtnStyle::Ghost
        },
        true,
    );
    bx += sw + gap;
    button(
        st,
        d,
        bx,
        by,
        dw,
        d.sc(36),
        "Delete",
        Action::Delete(item.id.clone()),
        BtnStyle::Danger,
        true,
    );
    let close_w = d.width_of("Close  Esc", &d.fonts.small_bold) + d.sc(24);
    button(
        st,
        d,
        x + d.sc(16),
        by,
        close_w,
        d.sc(36),
        "Close  Esc",
        Action::ClosePreview,
        BtnStyle::Subtle,
        true,
    );
}

fn draw_storage(st: &mut AppState, d: &Draw, x: i32, y: i32, w: i32, _h: i32) -> i32 {
    let lib = st.snapshot.library.clone();
    let used = lib.storage_used_bytes;
    let limit = lib.storage_limit_bytes.max(1);
    let frac = (used as f64 / limit as f64).clamp(0.0, 1.0) as f32;
    let ch = d.sc(184);
    d.card(x, y, w, ch, CARD, BORDER, 13);
    d.text(
        "STORAGE USED",
        x + d.sc(22),
        y + d.sc(16),
        d.sc(200),
        d.sc(18),
        &d.fonts.tiny_bold,
        MUTED_2,
    );
    d.text(
        &format!("{} / {}", format_bytes(used), format_bytes(limit)),
        x + d.sc(22),
        y + d.sc(36),
        w - d.sc(44),
        d.sc(44),
        &d.fonts.hero,
        TEXT,
    );
    d.text_right_side(
        &format!("{:.1}% full", frac * 100.0),
        x + w - d.sc(22),
        y + d.sc(40),
        &d.fonts.small_bold,
        if frac > 0.9 {
            RED
        } else if frac > 0.75 {
            ACCENT_LIGHT
        } else {
            GREEN
        },
    );
    let bx = x + d.sc(22);
    let by = y + d.sc(94);
    let bw = w - d.sc(44);
    d.round(bx, by, bw, 12, 0x272d3a, 6);
    if frac > 0.0 {
        d.round(
            bx,
            by,
            ((bw as f32) * frac).max(12.0) as i32,
            12,
            if frac > 0.9 {
                RED
            } else if frac > 0.75 {
                ACCENT
            } else {
                GREEN
            },
            6,
        );
    }
    d.text("Automatic cleanup removes the oldest unstarred captures first when the library reaches its limit. Starred items are protected.", bx, by + d.sc(24), bw, d.sc(20), &d.fonts.small, MUTED);
    d.text(
        &format!("Library folder: {}", lib.root),
        bx,
        by + d.sc(48),
        bw,
        d.sc(18),
        &d.fonts.tiny,
        MUTED_2,
    );
    let cy = y + ch + d.sc(14);

    let clips_b: u64 = lib
        .items
        .iter()
        .filter(|i| i.kind == "clip")
        .map(|i| i.size_bytes)
        .sum();
    let shots_b: u64 = lib
        .items
        .iter()
        .filter(|i| i.kind == "screenshot")
        .map(|i| i.size_bytes)
        .sum();
    let starred: u64 = lib
        .items
        .iter()
        .filter(|i| i.favorite)
        .map(|i| i.size_bytes)
        .sum();
    let cols = 3;
    let gap = d.sc(12);
    let cw = (w - gap * (cols - 1)) / cols;
    let bh = d.sc(90);
    let stats = [
        (
            "Clips",
            clips_b,
            ACCENT,
            lib.items.iter().filter(|i| i.kind == "clip").count(),
        ),
        (
            "Screenshots",
            shots_b,
            TEAL,
            lib.items.iter().filter(|i| i.kind == "screenshot").count(),
        ),
        (
            "Starred ? protected",
            starred,
            PURPLE,
            lib.items.iter().filter(|i| i.favorite).count(),
        ),
    ];
    for (i, (label, bytes, color, count)) in stats.iter().enumerate() {
        let sx = x + i as i32 * (cw + gap);
        d.card(sx, cy, cw, bh, CARD, BORDER, 11);
        d.round(sx + d.sc(14), cy + d.sc(14), d.sc(4), d.sc(40), *color, 2);
        d.text(
            label,
            sx + d.sc(26),
            cy + d.sc(10),
            cw - d.sc(36),
            d.sc(20),
            &d.fonts.small_bold,
            MUTED,
        );
        d.text(
            &format_bytes(*bytes),
            sx + d.sc(26),
            cy + d.sc(30),
            cw - d.sc(36),
            d.sc(30),
            &d.fonts.number,
            TEXT,
        );
        d.text(
            &format!("{count} item{}", if *count == 1 { "" } else { "s" }),
            sx + d.sc(26),
            cy + d.sc(62),
            cw - d.sc(36),
            d.sc(18),
            &d.fonts.tiny,
            MUTED_2,
        );
    }
    let mut ly = cy + bh + d.sc(18);

    // Captures on disk, largest first - shows what uses the space.
    let mut sorted: Vec<&MediaItem> = lib.items.iter().filter(|i| i.exists).collect();
    sorted.sort_by_key(|i| std::cmp::Reverse(i.size_bytes));
    d.text(
        "Largest captures",
        x,
        ly,
        w - d.sc(170),
        d.sc(22),
        &d.fonts.h3,
        TEXT,
    );
    let clear_btn = rect(x + w - d.sc(172), ly - d.sc(2), d.sc(172), d.sc(28));
    let ch_over = st.hovered(&clear_btn);
    if ch_over {
        d.round(
            clear_btn.left,
            clear_btn.top,
            clear_btn.width_r(),
            clear_btn.height_r(),
            CARD_2,
            7,
        );
    }
    d.text_center(
        "Open library folder",
        clear_btn.left,
        clear_btn.top,
        clear_btn.width_r(),
        clear_btn.height_r(),
        &d.fonts.small_bold,
        if ch_over { TEXT } else { ACCENT_LIGHT },
    );
    st.hit(clear_btn, Action::OpenFolder);
    ly += d.sc(30);
    if sorted.is_empty() {
        d.card(x, ly, w, d.sc(56), CARD, BORDER, 10);
        d.text_center(
            "No captures stored yet - clips and screenshots will be listed here.",
            x,
            ly,
            w,
            d.sc(56),
            &d.fonts.small,
            MUTED,
        );
        ly += d.sc(56);
    }
    for item in sorted.iter().take(10) {
        let r = rect(x, ly, w, d.sc(46));
        let hov = st.hovered(&r);
        if hov {
            d.round(x, ly, w, d.sc(46), CARD_2, 8);
        }
        d.round(
            x + d.sc(12),
            ly + d.sc(14),
            d.sc(8),
            d.sc(8),
            category_color(&item.category),
            4,
        );
        d.text(
            &item.game,
            x + d.sc(28),
            ly,
            d.sc(200),
            d.sc(46),
            &d.fonts.body_bold,
            TEXT,
        );
        d.text(
            &item.file,
            x + d.sc(236),
            ly,
            w - d.sc(420),
            d.sc(46),
            &d.fonts.tiny,
            MUTED_2,
        );
        d.text_right_side(
            &format!(
                "{} ? {}",
                if item.kind == "clip" {
                    format_duration(item.duration_seconds)
                } else {
                    "PNG".into()
                },
                format_bytes(item.size_bytes)
            ),
            x + w - d.sc(14),
            ly + d.sc(2),
            &d.fonts.tiny_bold,
            MUTED,
        );
        st.hit(r, Action::OpenPreview(item.id.clone()));
        ly += d.sc(48);
    }
    st.mark_content_end(ly + d.sc(8));
    ly
}
