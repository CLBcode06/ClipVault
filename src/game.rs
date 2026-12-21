//! Window and process detection for the foreground screen.
//! Detects likely games using executable/catalog/window signals, detects the browser and
//! the active site, and returns a capture target suitable for the capture engines.
use crate::capture::list_adapters;
use crate::catalog::{guess_game_from_title, is_known_game, rule_map};
use crate::models::{CaptureTarget, HotkeyState};
use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::MonitorFromWindow;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible,
};

fn read_class(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 256];
        let n = GetClassNameW(hwnd, &mut buf);
        if n <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..n as usize])
        }
    }
}

pub fn window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize + 1).min(2048)];
        let n = GetWindowTextW(hwnd, &mut buf);
        if n <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..n as usize])
                .trim()
                .to_string()
        }
    }
}

fn window_process(hwnd: HWND) -> (u32, String, String) {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return (0, String::new(), String::new());
        }
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return (pid, String::new(), String::new());
        };
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let path = if QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok()
        {
            String::from_utf16_lossy(&buf[..size as usize])
        } else {
            String::new()
        };
        let _ = CloseHandle(handle);
        let exe = path
            .replace('/', "\\")
            .rsplit('\\')
            .next()
            .unwrap_or("")
            .to_string();
        (pid, exe, path)
    }
}

fn window_rect(hwnd: HWND) -> RECT {
    unsafe {
        let mut rect = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            let _ = GetWindowRect(hwnd, &mut rect);
        }
        if rect.right - rect.left < 64 || rect.bottom - rect.top < 64 {
            let _ = GetWindowRect(hwnd, &mut rect);
        }
        rect
    }
}

fn is_shell_window(class: &str) -> bool {
    matches!(
        class,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "ApplicationFrameWindow"
    )
}

fn detect_browser(exe: &str, title: &str) -> Option<String> {
    let exe_l = exe.to_ascii_lowercase();
    let browser = matches!(
        exe_l.as_str(),
        "chrome.exe" | "msedge.exe" | "brave.exe" | "opera.exe" | "vivaldi.exe" | "arc.exe"
    ) || exe_l == "firefox.exe";
    if !browser {
        // Browsers hosted by an application frame (Windows 8/10 UWP) are identified by title suffix.
        let t = title.to_ascii_lowercase();
        if t.ends_with(" - google chrome")
            || t.ends_with(" - microsoft\u{200b} edge")
            || t.ends_with(" - mozilla firefox")
        {
            return Some("Browser".into());
        }
        return None;
    }
    Some("Browser".into())
}

fn browser_site(title: &str, exe: &str) -> Option<(String, String)> {
    let (head, rest) = title.rsplit_once(" - ").unwrap_or((title, ""));
    let candidate = if rest.is_empty() { head } else { rest };
    let candidate = candidate.trim();
    for part in candidate
        .split(['\u{2014}', '|'])
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let low = part.to_ascii_lowercase();
        if low.ends_with(".com")
            || low.ends_with(".org")
            || low.ends_with(".net")
            || low.ends_with(".io")
            || low.ends_with(".tv")
            || low.ends_with(".gg")
            || low.ends_with(".co.uk")
        {
            return Some((part.to_string(), "Globe".into()));
        }
    }
    let known: &[(&str, &str)] = &[
        ("youtube", "YouTube"),
        ("google", "Google"),
        ("github", "GitHub"),
        ("reddit", "Reddit"),
        ("twitch", "Twitch"),
        ("discord", "Discord"),
        ("x.com", "X"),
        ("twitter", "X"),
        ("bilibili", "Bilibili"),
        ("netflix", "Netflix"),
        ("wikipedia", "Wikipedia"),
        ("stack overflow", "Stack Overflow"),
        ("gmail", "Gmail"),
        ("chatgpt", "ChatGPT"),
    ];
    let low = title.to_ascii_lowercase();
    for (needle, name) in known {
        if low.contains(needle) {
            return Some(((*name).into(), "Globe".into()));
        }
    }
    if !head.is_empty()
        && !matches!(
            head.to_ascii_lowercase().as_str(),
            "new tab"
                | "about:blank"
                | "start page"
                | "microsoft edge"
                | "google chrome"
                | "mozilla firefox"
        )
    {
        return Some((head.to_string(), "Globe".into()));
    }
    let _ = exe;
    None
}

fn classify(exe: &str, path: &str, title: &str, class: &str) -> (bool, String, String, String) {
    let exe_l = exe.to_ascii_lowercase();
    let class_l = class.to_ascii_lowercase();
    if exe_l == "clipvault.exe" {
        return (false, "Other".into(), "ClipVault".into(), "Other".into());
    }
    if matches!(
        exe_l.as_str(),
        "explorer.exe"
            | "shellexperiencehost.exe"
            | "searchhost.exe"
            | "startmenuexperiencehost.exe"
            | "lockapp.exe"
            | "textinputhost.exe"
    ) && (class_l == "progman"
        || class_l == "workerw"
        || class_l == "shell_traywnd"
        || class_l == "shell_secondarytraywnd"
        || class_l == "applicationframewindow"
        || is_shell_window(class))
    {
        return (false, "Desktop".into(), "Desktop".into(), "Desktop".into());
    }
    if let Some((site, icon)) = browser_site(title, exe) {
        return (false, "Browser".into(), site.clone(), icon);
    }
    if detect_browser(exe, title).is_some() {
        return (false, "Browser".into(), "Browser".into(), "Globe".into());
    }
    // Common desktop applications should land in Applications, not in the Games library.
    let app_like = matches!(
        exe_l.as_str(),
        "notepad.exe"
            | "code.exe"
            | "code - insiders.exe"
            | "windowsterminal.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "word.exe"
            | "winword.exe"
            | "excel.exe"
            | "powerpnt.exe"
            | "outlook.exe"
            | "telegram.exe"
            | "whatsapp.exe"
            | "slack.exe"
            | "spotify.exe"
            | "calculatorapp.exe"
            | "systemsettings.exe"
            | "steam.exe"
            | "taskmgr.exe"
            | "rtss.exe"
            | "obs64.exe"
            | "explorer.exe"
            | "finder.exe"
            | "discord.exe"
            | "ms-teams.exe"
            | "teams.exe"
            | "notion.exe"
            | "figma.exe"
            | "photoshop.exe"
            | "premiere pro.exe"
            | "firefox.exe"
            | "chrome.exe"
            | "msedge.exe"
            | "brave.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "arc.exe"
    );
    if app_like {
        let name = title
            .split(" - ")
            .last()
            .unwrap_or(title)
            .trim()
            .to_string();
        let _name = if name.is_empty() {
            exe.trim_end_matches(".exe").to_string()
        } else {
            name
        };
        return (
            false,
            "Applications".into(),
            title.truncate_chars(60),
            "App".into(),
        );
    }
    if is_known_game(path, exe) {
        let name = exe.trim_end_matches(".exe").replace(['_', '-'], " ");
        let name = title_case(&name);
        return (true, "Games".into(), name, "Gamepad".into());
    }
    if let Some(rule) = guess_game_from_title(title) {
        return (true, "Games".into(), rule.name, "Gamepad".into());
    }
    // Games often use fullscreen/exclusive windows without a regular framed class. Require a
    // non-shell window with usable dimensions and an executable that isn't a system process.
    let system = class_l.starts_with("shell_")
        || class_l == "progman"
        || class_l == "workerw"
        || exe_l.starts_with("dwm.exe")
        || exe_l == "csrss.exe";
    if !system
        && !exe_l.is_empty()
        && (class_l == "unitywndclass"
            || class_l == "unrealwindow"
            || class_l == "valve001"
            || class_l == "rungame")
    {
        let name = title.split(" - ").next().unwrap_or(title).trim();
        return (
            true,
            "Games".into(),
            if name.is_empty() {
                title_case(exe.trim_end_matches(".exe"))
            } else {
                name.to_string()
            },
            "Gamepad".into(),
        );
    }
    (false, "Other".into(), "Desktop".into(), "Desktop".into())
}

fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

trait TruncateChars {
    fn truncate_chars(&self, n: usize) -> String;
}
impl TruncateChars for str {
    fn truncate_chars(&self, n: usize) -> String {
        if self.chars().count() <= n {
            self.to_string()
        } else {
            self.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
        }
    }
}

fn foreground_valid() -> Option<HWND> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        if !IsWindowVisible(hwnd).as_bool() {
            return None;
        }
        let rect = window_rect(hwnd);
        if rect.right - rect.left < 120 || rect.bottom - rect.top < 80 {
            return None;
        }
        // Ignore our own overlay/toasts: they are owned by clipvault.exe and handled by classify.
        Some(hwnd)
    }
}

/// True when the current foreground window belongs to ClipVault itself (dashboard or tray).
pub fn foreground_is_self() -> bool {
    // Do not use foreground_valid() here: it intentionally rejects invisible or unusually
    // small windows. During startup that can misclassify ClipVault's own dashboard as "no
    // foreground window", causing current_target() to manufacture a Desktop target and start
    // full-screen DXGI replay capture while the user is still on the dashboard.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return false;
    }
    let mut foreground_pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut foreground_pid));
    }
    foreground_pid != 0 && foreground_pid == unsafe { GetCurrentProcessId() }
}

pub fn current_target() -> CaptureTarget {
    // Treat ClipVault itself as "no capture target", never as the whole desktop. This is a
    // second guard for callers that use current_target() directly instead of refresh_target().
    if foreground_is_self() {
        return CaptureTarget::default();
    }
    let Some(hwnd) = foreground_valid() else {
        return desktop_target();
    };
    let (_, exe, path) = window_process(hwnd);
    if exe.eq_ignore_ascii_case("clipvault.exe") {
        return CaptureTarget::default();
    }
    let title = window_title(hwnd);
    let class = read_class(hwnd);
    let (is_game, category, _name, icon) = classify(&exe, &path, &title, &class);
    let rect = window_rect(hwnd);
    let color = rule_map()
        .get(&exe.to_ascii_lowercase())
        .map(|r| r.accent.clone())
        .unwrap_or_else(|| match category.as_str() {
            "Browser" => "#32b7a6".into(),
            "Applications" => "#8d7bff".into(),
            "Desktop" => "#8d8b91".into(),
            "Games" => "#f7a43a".into(),
            _ => "#8d8b91".into(),
        });
    CaptureTarget {
        title: title.truncate_chars(72),
        process: exe,
        exe: path,
        hwnd: hwnd.0 as isize,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
        is_game,
        category,
        icon,
        color,
    }
}

fn desktop_target() -> CaptureTarget {
    let (w, h) = unsafe {
        (
            windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
            ),
            windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
            ),
        )
    };
    // A desktop target captures the screen itself (hwnd 0 makes target_rect use width/height),
    // never whatever window happens to be in the foreground (e.g. ClipVault's own dashboard).
    let hwnd = 0isize;
    let _ = MonitorFromWindow; // keep import used on all code paths
    CaptureTarget {
        title: "Desktop".into(),
        process: String::new(),
        exe: String::new(),
        hwnd,
        width: w.max(1280),
        height: h.max(720),
        is_game: false,
        category: "Desktop".into(),
        icon: "Desktop".into(),
        color: "#8d8b91".into(),
    }
}

/// Return the foreground rectangle, or the virtual desktop when nothing useful is foregrounded.
pub fn target_rect(target: &CaptureTarget) -> RECT {
    let hwnd = HWND(target.hwnd as *mut _);
    if !hwnd.0.is_null() {
        // Capture the visible DWM frame bounds rather than GetWindowRect's outer bounds
        // (which include invisible resize borders and do not match WGC's content size).
        let rect = window_rect(hwnd);
        if rect.right - rect.left >= 64 && rect.bottom - rect.top >= 64 {
            return rect;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: target.width.max(1),
        bottom: target.height.max(1),
    }
}

pub fn highlighted_rect(hwnd: isize) -> RECT {
    unsafe {
        let hwnd = HWND(hwnd as *mut _);
        if hwnd.0.is_null() {
            return RECT {
                left: 0,
                top: 0,
                right: windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                    windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
                ),
                bottom: windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                    windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
                ),
            };
        }
        window_rect(hwnd)
    }
}

#[allow(dead_code)]
pub fn is_game_target(target: &CaptureTarget) -> bool {
    target.is_game && target.category == "Games"
}

/// Build adapter choices for the settings UI.
pub fn adapter_choices() -> Vec<crate::models::AdapterInfo> {
    let mut out = vec![crate::models::AdapterInfo {
        id: "Auto".into(),
        name: "Auto".into(),
        description: "Let Windows pick the best GPU".into(),
        dedicated_vram_mb: 0,
        software: false,
    }];
    for (id, name, vram, software) in list_adapters() {
        if software || name.is_empty() {
            continue;
        }
        let description = if vram > 0 {
            format!("{} GB VRAM · DirectX 11", ((vram + 511) / 1024).max(1))
        } else {
            "DirectX 11".into()
        };
        out.push(crate::models::AdapterInfo {
            id,
            name,
            description,
            dedicated_vram_mb: vram,
            software,
        });
    }
    out
}

#[allow(dead_code)]
pub fn noop_hotkeys() -> HotkeyState {
    HotkeyState::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browsers_are_not_misclassified_as_games_for_replay_gating() {
        let (is_game, category, _, _) = classify(
            "chrome.exe",
            r"C:\\Program Files\\Google\\Chrome\\chrome.exe",
            "YouTube - Google Chrome",
            "Chrome_WidgetWin_1",
        );
        assert!(!is_game);
        assert_eq!(category, "Browser");

        let (is_game, category, _, _) = classify(
            "firefox.exe",
            r"C:\\Program Files\\Mozilla Firefox\\firefox.exe",
            "Mozilla Firefox",
            "MozillaWindowClass",
        );
        assert!(!is_game);
        assert_eq!(category, "Browser");
    }
}
