//! Whether a full-screen app, or the lock screen, covers a display.

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::{
            EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetForegroundWindow,
            GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
            IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_CAPTION, WS_MAXIMIZE, WS_THICKFRAME,
        },
    },
    core::BOOL,
};

use super::{covers, is_cloaked, is_desktop, is_task_switcher, process_image};

/// Returns `true` if the foreground window covers the entire `screen`
/// (for example, video, presentation, or game). The desktop does not count,
/// and neither does a normally maximized window: its content still starts
/// below the title bar. Custom-frame apps may retain maximize/resize style
/// bits in full screen, so measure their content instead of those styles.
#[must_use]
pub fn foreground_is_fullscreen(screen: RECT) -> bool {
    // SAFETY: Read-only queries on the foreground window.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || is_desktop(hwnd) || is_task_switcher(hwnd) {
            return false;
        }
        // A window that is not on screen covers nothing. Right after signing
        // in, the foreground is often a shell host (Start, Search, the text
        // input host) whose screen-sized window is hidden or cloaked; taken
        // for a full-screen app, it kept the dock and the bar hidden.
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_cloaked(hwnd) {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == GetCurrentProcessId() || is_launcher(hwnd) {
            return false;
        }
        // The same hosts also keep a screen-sized surface on screen while
        // Explorer is still starting, before the shell cloaks it: the dock
        // hid for 12 s after sign-in behind an empty CoreWindow. They are
        // never an app the user plays or watches full screen.
        if process_image(pid).is_some_and(|image| is_shell_overlay_host(&image)) {
            return false;
        }
        fullscreen_owner_chain(hwnd, screen)
    }
}

/// Whether `screen` shows an app full screen, even when the user works on
/// another display. The window in front counts first; otherwise the top app
/// window on `screen` decides. Without this, clicking on one display brought
/// the menu bar back over a game or video still full screen on the other.
#[must_use]
pub fn display_is_fullscreen(screen: RECT) -> bool {
    if foreground_is_fullscreen(screen) {
        return true;
    }
    // Launchpad is an intentional fullscreen medsCustoms surface. Do not mistake
    // a game behind it for the foreground display while the launcher is open.
    let front = unsafe { GetForegroundWindow() };
    if is_launcher(front) {
        // SAFETY: Read-only query on the foreground launcher, which may close.
        let mut bounds = RECT::default();
        if unsafe { GetWindowRect(front, &mut bounds) }.is_ok() && intersects(bounds, screen) {
            return false;
        }
    }
    top_window_on(screen).is_some_and(|hwnd| fullscreen_owner_chain(hwnd, screen))
}

/// The highest window in z-order that shows on `screen` and could be an app
/// the user looks at: not ours, not a shell overlay, and not a tool, click-
/// through or always-on-top overlay window (unless that one fills the screen).
fn top_window_on(screen: RECT) -> Option<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` points to the Vec below, alive for the whole
        // synchronous enumeration.
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: Read-only queries; EnumWindows lists top-level windows from the
    // top of the z-order down, and the Vec outlives the call.
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&raw mut all as isize));
        let own = GetCurrentProcessId();
        for hwnd in all {
            if !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || is_cloaked(hwnd)
                || is_desktop(hwnd)
                || is_task_switcher(hwnd)
            {
                continue;
            }
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() || !intersects(rect, screen) {
                continue;
            }
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) != 0 {
                continue;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == own || is_launcher(hwnd)
                || process_image(pid).is_some_and(|image| is_shell_overlay_host(&image))
            {
                continue;
            }
            // Picture-in-picture and other floating overlays stay above the
            // app the display shows; look past them.
            if ex & WS_EX_TOPMOST.0 != 0 && !fills_screen(hwnd, screen) {
                continue;
            }
            return Some(hwnd);
        }
    }
    None
}

pub(super) fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// Windows' own overlay hosts: input panels, Start, Search, the shell's
/// flyouts. Not the lock screen, which really covers the desktop.
pub(super) fn is_shell_overlay_host(image: &str) -> bool {
    const HOSTS: [&str; 5] = [
        "TextInputHost.exe",
        "ShellExperienceHost.exe",
        "StartMenuExperienceHost.exe",
        "SearchHost.exe",
        "ShellHost.exe",
    ];
    let name = image.rsplit(['\\', '/']).next().unwrap_or(image);
    // Only Windows' copies: an app cannot borrow the name from elsewhere.
    let system = image
        .get(..11)
        .is_some_and(|root| root.eq_ignore_ascii_case(r"C:\Windows\"));
    system && HOSTS.iter().any(|host| name.eq_ignore_ascii_case(host))
}

/// Whether the lock screen is in front: Windows' own LockApp.
#[must_use]
pub fn foreground_is_lock_screen() -> bool {
    let mut pid = 0u32;
    // SAFETY: Read-only queries of the foreground window and its process id.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
    }
    process_image(pid).is_some_and(|image| is_lock_app(&image))
}

pub(super) fn is_lock_app(image: &str) -> bool {
    let name = image.rsplit(['\\', '/']).next().unwrap_or(image);
    // Only Windows' copy, as for the overlay hosts.
    let system = image
        .get(..11)
        .is_some_and(|root| root.eq_ignore_ascii_case(r"C:\Windows\"));
    system && name.eq_ignore_ascii_case("LockApp.exe")
}

/// medsCustoms's full-screen launcher, which runs in a process of its own and keeps
/// the dock and the bar on screen.
pub fn is_launcher(hwnd: HWND) -> bool {
    let mut class = [0u16; 32];
    // SAFETY: Reads into the buffer passed.
    let length =
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut class) };
    let length = usize::try_from(length).unwrap_or(0);
    String::from_utf16_lossy(&class[..length]) == "MedsCustomsSearchWindow"
}

pub(super) fn fullscreen_owner_chain(mut hwnd: HWND, screen: RECT) -> bool {
    // A player's floating playback controls can take focus while their owner
    // stays full screen. Follow only that owner chain, never unrelated windows.
    // SAFETY: Read-only queries; bound traversal even if a window changes owners.
    unsafe {
        for _ in 0..16 {
            if IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && !is_cloaked(hwnd)
                && fills_screen(hwnd, screen)
            {
                return true;
            }
            let Ok(owner) = GetWindow(hwnd, GW_OWNER) else {
                break;
            };
            if owner.is_invalid() {
                break;
            }
            hwnd = owner;
        }
    }
    false
}

pub(super) fn fills_screen(hwnd: HWND, screen: RECT) -> bool {
    // SAFETY: Read-only queries with stack outputs; none sends a synchronous
    // message to the app, so a hung player cannot block the dock here.
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let outer = rect;
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if GetClientRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let mut top_left = POINT {
            x: rect.left,
            y: rect.top,
        };
        let mut bottom_right = POINT {
            x: rect.right,
            y: rect.bottom,
        };
        if !ClientToScreen(hwnd, &mut top_left).as_bool()
            || !ClientToScreen(hwnd, &mut bottom_right).as_bool()
        {
            return false;
        }
        let client = RECT {
            left: top_left.x,
            top: top_left.y,
            right: bottom_right.x,
            bottom: bottom_right.y,
        };
        if fullscreen_geometry(outer, client, screen, style) {
            return true;
        }
        // Some windowed-fullscreen games use the Windows work area if an
        // AppBar is registered. Treat a frameless game filling that area as
        // fullscreen too; do not move or resize the game to force it.
        if style & WS_CAPTION.0 == WS_CAPTION.0 || style & WS_THICKFRAME.0 != 0 {
            return false;
        }
        let center = POINT {
            x: screen.left + (screen.right - screen.left) / 2,
            y: screen.top + (screen.bottom - screen.top) / 2,
        };
        crate::system::monitor_at(center).is_some_and(|monitor| {
            let work = RECT {
                left: monitor.work_left, top: monitor.work_top,
                right: monitor.work_right, bottom: monitor.work_bottom,
            };
            fullscreen_geometry(outer, client, work, style)
                && super::is_game_window(hwnd.0 as isize)
        })
    }
}

// Keep ordinary maximized windows distinct from borderless games. Borderless
// games can have tiny DPI rounding gaps or retain the maximize bit.
fn fullscreen_geometry(outer: RECT, client: RECT, screen: RECT, style: u32) -> bool {
    let framed = style & WS_CAPTION.0 == WS_CAPTION.0 || style & WS_THICKFRAME.0 != 0;
    if framed {
        return covers(outer, screen)
            && covers(client, screen)
            && (style & WS_MAXIMIZE.0 == 0 || outer == screen);
    }
    const TOLERANCE: i32 = 2;
    let nearly_covers = |rect: RECT| {
        rect.left <= screen.left + TOLERANCE
            && rect.top <= screen.top + TOLERANCE
            && rect.right >= screen.right - TOLERANCE
            && rect.bottom >= screen.bottom - TOLERANCE
    };
    nearly_covers(outer) && nearly_covers(client)
}

#[cfg(test)]
mod geometry_tests {
    use super::*;
    const SCREEN: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };

    #[test]
    fn exact_and_dpi_rounded_borderless_windows_are_fullscreen() {
        assert!(fullscreen_geometry(SCREEN, SCREEN, SCREEN, 0));
        let rounded = RECT { bottom: 1079, ..SCREEN };
        assert!(fullscreen_geometry(rounded, rounded, SCREEN, WS_MAXIMIZE.0));
        let overscan = RECT { left: -2, top: -2, right: 1922, bottom: 1082 };
        assert!(fullscreen_geometry(overscan, overscan, SCREEN, WS_MAXIMIZE.0));
    }

    #[test]
    fn regular_maximized_and_windowed_apps_are_not_fullscreen() {
        let outer = RECT { left: -8, top: -8, right: 1928, bottom: 1088 };
        let client = RECT { top: 30, ..SCREEN };
        assert!(!fullscreen_geometry(outer, client, SCREEN, WS_CAPTION.0 | WS_MAXIMIZE.0));
        assert!(!fullscreen_geometry(outer, SCREEN, SCREEN, WS_THICKFRAME.0 | WS_MAXIMIZE.0));
        let work_area = RECT { bottom: 1030, ..SCREEN };
        assert!(!fullscreen_geometry(work_area, work_area, SCREEN, 0));
    }

    #[test]
    fn fullscreen_on_a_secondary_monitor_does_not_hide_the_primary() {
        let second = RECT { left: 1920, right: 3840, ..SCREEN };
        assert!(!fullscreen_geometry(second, second, SCREEN, 0));
        assert!(fullscreen_geometry(second, second, second, 0));
    }
}
