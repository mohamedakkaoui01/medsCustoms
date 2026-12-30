//! Whether a full-screen app, or the lock screen, covers a display.

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::{
            EnumWindows, FindWindowExW, GetAncestor, GetCursorPos, GetGUIThreadInfo, GUITHREADINFO, GUI_INMENUMODE, GUI_POPUPMENUMODE, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetForegroundWindow,
            GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic, GW_HWNDPREV,
            IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_CAPTION, WS_MAXIMIZE, WS_THICKFRAME, SetWindowPos, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOZORDER, SWP_NOOWNERZORDER, SWP_NOSIZE,
        },
    },
    core::BOOL,
};

use super::{covers, is_cloaked, is_desktop, is_wallpaper, is_switch_transient, process_image};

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
        if hwnd.is_invalid() || is_desktop(hwnd) || is_switch_transient(hwnd) {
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
    // Start and the desktop context menu are intentional shell interaction,
    // even when a borderless game retains a full-screen HWND behind them.
    if start_shows_on(screen) || desktop_interaction_on(screen) {
        return false;
    }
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

/// Keep the game work area intact while Start temporarily reveals the shell.
pub fn fullscreen_behind_start(screen: RECT) -> bool {
    start_shows_on(screen) && (foreground_is_fullscreen(screen)
        || top_window_on(screen).is_some_and(|hwnd| fullscreen_owner_chain(hwnd, screen)))
}

/// Start can be shown above a game without minimizing the game. Restrict
/// the exception to Start's own monitor and only while the host is visible.
pub fn start_shows_on(screen: RECT) -> bool {
    let front = unsafe { GetForegroundWindow() };
    let _ = crate::launcher::is_start_window(front);
    crate::launcher::start_is_shown()
        && crate::launcher::start_point().is_some_and(|point| point_on_screen(point, screen))
}

fn point_on_screen(point: POINT, screen: RECT) -> bool {
    point.x >= screen.left && point.x < screen.right
        && point.y >= screen.top && point.y < screen.bottom
}

/// Resolve an Explorer desktop popup to its actual owner. Never treat an
/// arbitrary application's context menu as the desktop.
fn desktop_owner(mut hwnd: HWND) -> Option<HWND> {
    unsafe {
        for _ in 0..16 {
            if hwnd.is_invalid() { break; }
            let root = GetAncestor(hwnd, GA_ROOT);
            if is_wallpaper(root) && IsWindowVisible(root).as_bool() && !is_cloaked(root) {
                return Some(root);
            }
            hwnd = GetWindow(root, GW_OWNER).ok()?;
        }
    }
    None
}

fn foreground_desktop() -> Option<HWND> {
    unsafe {
        let front = GetForegroundWindow();
        if let Some(desktop) = desktop_owner(front) { return Some(desktop); }
        let thread = GetWindowThreadProcessId(front, None);
        if thread == 0 { return None; }
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(thread, &mut info).is_ok()
            && (info.flags.contains(GUI_INMENUMODE) || info.flags.contains(GUI_POPUPMENUMODE))
        {
            return desktop_owner(info.hwndMenuOwner).or_else(|| desktop_owner(info.hwndFocus));
        }
        None
    }
}

pub fn foreground_is_desktop_context() -> bool {
    foreground_desktop().is_some()
}

/// Show Desktop leaves some borderless HWNDs logically visible. If Explorer
/// owns the interaction on the current monitor, the game must not hide the
/// shell there; other monitors still use their actual z-order.
pub fn desktop_interaction_on(screen: RECT) -> bool {
    let Some(desktop) = foreground_desktop() else { return false; };
    unsafe {
        let mut bounds = RECT::default();
        let mut point = POINT::default();
        GetWindowRect(desktop, &mut bounds).is_ok() && covers(bounds, screen)
            && GetCursorPos(&mut point).is_ok() && point_on_screen(point, screen)
    }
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
        let desktop = foreground_desktop();
        for hwnd in all {
            // Win+D can raise Explorer's desktop above a borderless game
            // without minimizing or hiding that game's native window.
            // Stop at the actual foreground desktop, not a background WorkerW.
            if is_wallpaper(hwnd)
                && (desktop == Some(hwnd) || FindWindowExW(Some(hwnd), None, windows::core::w!("SHELLDLL_DefView"), None).is_ok())
                && !IsIconic(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool()
                && !is_cloaked(hwnd)
            {
                let mut desktop = RECT::default();
                if GetWindowRect(hwnd, &mut desktop).is_ok() && covers(desktop, screen) {
                    return None;
                }
            }
            if !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || is_cloaked(hwnd)
                || is_desktop(hwnd)
                || is_switch_transient(hwnd)
            {
                continue;
            }
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() || !intersects(rect, screen) {
                continue;
            }
            if desktop.is_some() && foreground_desktop_covers(hwnd, screen) {
                return None;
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

/// Desktop z-order is meaningful during Show Desktop, when tracked windows may
/// still claim to be visible. Do not consider a window behind the actual
/// foreground wallpaper as covering that part of the desktop.
pub fn foreground_desktop_covers(hwnd: HWND, rect: RECT) -> bool {
    // SAFETY: Read-only z-order and geometry queries.
    unsafe {
        let Some(desktop) = foreground_desktop() else { return false; };
        if hwnd == desktop || !is_wallpaper(desktop) || !IsWindowVisible(desktop).as_bool()
            || IsIconic(desktop).as_bool() || is_cloaked(desktop)
        {
            return false;
        }
        let mut bounds = RECT::default();
        if GetWindowRect(desktop, &mut bounds).is_err() {
            return false;
        }
        // A displaced borderless game may extend past the display. Only its
        // visible portion matters, not pixels clipped outside the monitor.
        let center = POINT {
            x: rect.left + (rect.right - rect.left) / 2,
            y: rect.top + (rect.bottom - rect.top) / 2,
        };
        let visible = crate::system::monitor_at(center).map_or(rect, |monitor| RECT {
            left: rect.left.max(monitor.screen.left),
            top: rect.top.max(monitor.screen.top),
            right: rect.right.min(monitor.screen.right),
            bottom: rect.bottom.min(monitor.screen.bottom),
        });
        if !nonempty(visible) || !covers(bounds, visible) {
            return false;
        }
        // Prove the desktop is above this window. A failed query, a stale
        // handle or an incomplete walk is not evidence of occlusion.
        let mut above = hwnd;
        for _ in 0..2_000 {
            let Ok(next) = GetWindow(above, GW_HWNDPREV) else { break };
            if next.is_invalid() {
                break;
            }
            if next == desktop {
                return true;
            }
            above = next;
        }
        false
    }
}

fn window_geometry(hwnd: HWND) -> Option<(RECT, RECT, u32)> {
    // SAFETY: Read-only queries with stack outputs; none sends a synchronous
    // message to the app, so a hung player cannot block the dock here.
    unsafe {
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        let outer = rect;
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        GetClientRect(hwnd, &mut rect).ok()?;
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
            return None;
        }
        let client = RECT {
            left: top_left.x,
            top: top_left.y,
            right: bottom_right.x,
            bottom: bottom_right.y,
        };
        Some((outer, client, style))
    }
}

pub(super) fn fills_screen(hwnd: HWND, screen: RECT) -> bool {
    let Some((outer, client, style)) = window_geometry(hwnd) else {
        return false;
    };
    if fullscreen_geometry(outer, client, screen, style) {
        return true;
    }
    // Some windowed-fullscreen games use the Windows work area if an
    // AppBar is registered. Treat a frameless game filling that area as
    // fullscreen too; keep native geometry unless the menu bar displaced it.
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
        // Keep detecting a game shifted by our 28-logical-pixel menu bar
        // after the work area is released, until native bounds settle.
        let bar_height = (28.0 * monitor.scale).round() as i32;
        super::is_game_window(hwnd.0 as isize)
            && (fullscreen_geometry(outer, client, work, style)
                || borderless_top_gap(outer, client, screen, style, bar_height))
    })
}

/// True only for a frameless screen-wide game at exactly the menu bar's
/// former top inset, with its bottom at the monitor edge or clipped past it.
/// Reject ordinary windowed games and exact exclusive fullscreen geometry.
fn borderless_top_gap(outer: RECT, client: RECT, screen: RECT, style: u32, inset: i32) -> bool {
    if inset <= 2 || inset >= (screen.bottom - screen.top) / 4
        || style & WS_CAPTION.0 == WS_CAPTION.0 || style & WS_THICKFRAME.0 != 0
    {
        return false;
    }
    let matches = |rect: RECT| {
        (rect.left - screen.left).abs() <= 2
            && (rect.right - screen.right).abs() <= 2
            && (rect.top - screen.top - inset).abs() <= 2
            && rect.bottom >= screen.bottom - 2
            && rect.bottom <= screen.bottom + inset + 2
    };
    matches(outer) && matches(client)
}

/// Restore a foreground borderless game displaced by our own menu bar.
/// Never activate, change z-order, styles, or touch an exclusive fullscreen
/// or ordinary game window. Used only after the bar frees its reservation.
pub fn align_borderless_game(screen: RECT, strip: RECT) {
    if strip.top != screen.top || strip.left != screen.left || strip.right != screen.right {
        return;
    }
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() || !super::is_game_window(hwnd.0 as isize)
        || !unsafe { IsWindowVisible(hwnd) }.as_bool()
        || unsafe { IsIconic(hwnd) }.as_bool() || is_cloaked(hwnd)
    {
        return;
    }
    let Some((outer, client, style)) = window_geometry(hwnd) else { return };
    if !borderless_top_gap(outer, client, screen, style, strip.bottom - strip.top) {
        return;
    }
    // Revalidate foreground just before the asynchronous, non-activating move.
    unsafe {
        if GetForegroundWindow() == hwnd {
            let _ = SetWindowPos(hwnd, None, screen.left, screen.top,
                screen.right - screen.left, screen.bottom - screen.top,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS
                    | if outer.right - outer.left == screen.right - screen.left
                        && outer.bottom - outer.top == screen.bottom - screen.top
                    { SWP_NOSIZE } else { windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0) });
        }
    }
}

// Keep ordinary maximized windows distinct from borderless games. Borderless
// games can have tiny DPI rounding gaps or retain the maximize bit.
fn nonempty(rect: RECT) -> bool {
    rect.right > rect.left && rect.bottom > rect.top
}

fn fullscreen_geometry(outer: RECT, client: RECT, screen: RECT, style: u32) -> bool {
    // Monitor geometry can be transiently empty during a display change.
    // It must never suppress the UI on account of an invalid rectangle.
    if !nonempty(screen) || !nonempty(outer) || !nonempty(client) {
        return false;
    }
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
    #[test]
    fn shell_overlay_is_scoped_to_its_monitor() {
        use super::{point_on_screen, POINT, RECT};
        let left = RECT { left: -1920, top: 0, right: 0, bottom: 1080 };
        let right = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(point_on_screen(POINT { x: -1, y: 100 }, left));
        assert!(!point_on_screen(POINT { x: -1, y: 100 }, right));
        assert!(point_on_screen(POINT { x: 0, y: 100 }, right));
        assert!(!point_on_screen(POINT { x: 0, y: 100 }, left));
    }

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
    fn a_borderless_game_displaced_by_the_menu_bar_is_distinct_from_windowed_mode() {
        let shifted = RECT { top: 28, bottom: 1108, ..SCREEN };
        let fitted = RECT { top: 28, ..SCREEN };
        assert!(borderless_top_gap(shifted, shifted, SCREEN, 0, 28));
        assert!(borderless_top_gap(fitted, fitted, SCREEN, WS_MAXIMIZE.0, 28));
        assert!(!borderless_top_gap(SCREEN, SCREEN, SCREEN, 0, 28));
        assert!(!borderless_top_gap(fitted, fitted, SCREEN, WS_CAPTION.0, 28));
        let windowed = RECT { right: 1600, bottom: 900, ..fitted };
        assert!(!borderless_top_gap(windowed, windowed, SCREEN, 0, 28));
        let scaled = RECT { left: -1920, top: 35, right: 0, bottom: 1080 };
        let second = RECT { left: -1920, right: 0, ..SCREEN };
        assert!(borderless_top_gap(scaled, scaled, second, 0, 35));
    }

    #[test]
    fn invalid_geometry_is_never_fullscreen() {
        let empty = RECT { right: 0, ..SCREEN };
        assert!(!fullscreen_geometry(SCREEN, SCREEN, empty, 0));
        assert!(!fullscreen_geometry(empty, SCREEN, SCREEN, 0));
        assert!(!fullscreen_geometry(SCREEN, RECT::default(), SCREEN, 0));
    }

    #[test]
    fn fullscreen_on_a_secondary_monitor_does_not_hide_the_primary() {
        let second = RECT { left: 1920, right: 3840, ..SCREEN };
        assert!(!fullscreen_geometry(second, second, SCREEN, 0));
        assert!(fullscreen_geometry(second, second, second, 0));
    }
}
