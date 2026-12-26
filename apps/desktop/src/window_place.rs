//! The main window's place on screen, kept between launches, what full screen needs beyond
//! covering the monitor, and the taskbar flash that asks for attention while the window is in
//! the background. Windows only; elsewhere these do nothing.
//! Like `window_icon`, the window is found by its title on the calling UI thread.

use crate::settings::WindowPlace;

/// The smallest piece of a saved window that must lie on a connected display for it to open
/// there again: enough of the title bar to grab it.
const GRAB: i32 = 48;

/// Where the window is now, in physical pixels: its restored rectangle while it is maximized
/// or minimized. `None` before the window exists, as in headless previews, and in full screen,
/// where it covers a monitor rather than being anywhere of its own.
#[cfg(windows)]
pub fn current() -> Option<WindowPlace> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, GetWindowRect, IsIconic, IsZoomed, WINDOWPLACEMENT,
    };
    let hwnd = window()?;
    if is_full_screen(hwnd) {
        return None;
    }
    // SAFETY: `hwnd` is a live window owned by this UI thread; both structs are plain data.
    unsafe {
        let maximized = IsZoomed(hwnd) != 0;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if maximized || IsIconic(hwnd) != 0 {
            let mut placement: WINDOWPLACEMENT = std::mem::zeroed();
            placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            if GetWindowPlacement(hwnd, &mut placement) == 0 {
                return None;
            }
            rect = placement.rcNormalPosition;
        } else if GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
        let width = u32::try_from(rect.right - rect.left).ok()?;
        let height = u32::try_from(rect.bottom - rect.top).ok()?;
        (width > 0 && height > 0).then_some(WindowPlace {
            x: rect.left,
            y: rect.top,
            width,
            height,
            maximized,
        })
    }
}

#[cfg(not(windows))]
pub fn current() -> Option<WindowPlace> {
    None
}

/// Whether nobody can see the window: hidden in the notification area, or minimized. Asked of
/// the window itself, so a way of showing it that the app never hears about still counts.
/// False before the window exists, as in headless previews.
#[cfg(windows)]
pub fn unseen() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
    // SAFETY: `hwnd` is a live window owned by this UI thread.
    window().is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 })
}

#[cfg(not(windows))]
pub fn unseen() -> bool {
    false
}

/// Whether the window is the one in front, or `None` where there is none to ask about. Windows
/// sends no word about a window that opened behind another one, as after an update while you
/// play, and one you minimize can keep the focus until another takes it.
#[cfg(windows)]
pub fn in_front() -> Option<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let hwnd = window()?;
    // SAFETY: takes nothing; the returned handle is only compared.
    Some(unsafe { GetForegroundWindow() } == hwnd && !unseen())
}

#[cfg(not(windows))]
pub fn in_front() -> Option<bool> {
    None
}

/// Whether the top of a saved window still lies on a connected display, so a monitor that has
/// gone since doesn't open it out of reach.
#[cfg(windows)]
pub fn on_screen(place: &WindowPlace) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
    let width = i32::try_from(place.width).unwrap_or(i32::MAX);
    let grab = RECT {
        left: place.x.saturating_add(width / 2 - GRAB / 2),
        top: place.y,
        right: place.x.saturating_add(width / 2 + GRAB / 2),
        bottom: place.y.saturating_add(GRAB / 2),
    };
    // SAFETY: plain value arguments; the returned handle is only compared with null.
    !unsafe { MonitorFromRect(&grab, MONITOR_DEFAULTTONULL) }.is_null()
}

#[cfg(not(windows))]
pub fn on_screen(_: &WindowPlace) -> bool {
    false
}

/// A saved size that is still at least the window's minimum; smaller ones are dropped.
pub fn usable(place: &WindowPlace) -> bool {
    place.width >= GRAB as u32 * 4 && place.height >= GRAB as u32 * 4
}

static MAXIMIZE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The window maximizes once it is first on screen, as it was when it last closed.
pub fn maximize_when_shown() {
    MAXIMIZE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Cheap: called at the start of every frame, does something once at most.
#[cfg(windows)]
pub fn apply() {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, SW_MAXIMIZE, ShowWindow};
    if FRAME_FIXED.load(Ordering::Relaxed) && !MAXIMIZE.load(Ordering::Relaxed) {
        return;
    }
    let Some(hwnd) = window() else {
        return;
    };
    if !FRAME_FIXED.swap(true, Ordering::Relaxed) {
        fix_full_screen_frame(hwnd);
        refresh_frame(hwnd);
    }
    if !MAXIMIZE.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: `hwnd` is a live window owned by this UI thread.
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            MAXIMIZE.store(false, Ordering::Relaxed);
            ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }
}

#[cfg(not(windows))]
pub fn apply() {}

#[cfg(windows)]
static FRAME_FIXED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Windows works out a new window's frame once while creating it, before winit's borderless
/// handling can answer, so the first frame has a native title bar and borders. Rune's winit
/// no longer refreshes the frame after creation (rune#760), so a window opened at its saved
/// size and place kept Windows' title bar above the header until a resize, such as
/// maximizing. Asking again once hands the whole window to the client area.
#[cfg(windows)]
fn refresh_frame(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
        SetWindowPos,
    };
    // SAFETY: `hwnd` is a live window owned by this UI thread; nothing moves or resizes.
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED
                | SWP_NOMOVE
                | SWP_NOSIZE
                | SWP_NOZORDER
                | SWP_NOACTIVATE
                | SWP_NOOWNERZORDER,
        );
    }
}

/// Whether the window is full screen, which has no caption: winit drops the frame styles then,
/// and only then.
#[cfg(windows)]
pub fn is_full_screen(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongPtrW, WS_CAPTION};
    // SAFETY: only reads a style of the window it is given.
    unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION == 0 }
}

/// Full screen, the whole window is the picture. Rune's frame treats a window that was
/// maximized before going full screen as still maximized and keeps the sizing border's band at
/// the top, plus a pixel at each edge with an auto-hiding taskbar, so the stream sat inside
/// empty edges. This hands the client area the whole window rect, after the procedures below
/// have run. It also hears first that another window comes to the front, see [`Taskbar`].
#[cfg(windows)]
fn fix_full_screen_frame(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        NCCALCSIZE_PARAMS, WA_INACTIVE, WM_ACTIVATE, WM_NCCALCSIZE,
    };
    unsafe extern "system" fn procedure(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        // SAFETY: forwards to the next procedure; for `WM_NCCALCSIZE` with a nonzero
        // `wparam`, `lparam` points to the `NCCALCSIZE_PARAMS` Windows documents.
        unsafe {
            if message == WM_ACTIVATE {
                if wparam as u16 as u32 == WA_INACTIVE {
                    stop_floating(hwnd);
                } else {
                    // Looked at closely again, as if it had just gone full screen.
                    TASKBAR.set(Taskbar::default());
                }
            }
            if message != WM_NCCALCSIZE || wparam == 0 || !is_full_screen(hwnd) {
                return DefSubclassProc(hwnd, message, wparam, lparam);
            }
            let params = &mut *(lparam as *mut NCCALCSIZE_PARAMS);
            let outer = params.rgrc[0];
            DefSubclassProc(hwnd, message, wparam, lparam);
            params.rgrc[0] = outer;
            0
        }
    }
    // SAFETY: `hwnd` is a live window owned by this UI thread, which runs its procedures.
    unsafe {
        SetWindowSubclass(hwnd, Some(procedure), 0x464C_5853, 0);
    }
}

/// Keeps the taskbar off a full-screen picture.
///
/// Windows moves the taskbar aside when a window tells it that it is full screen. Rune hides
/// the window from the desktop for the moment the change takes, winit tells the taskbar within
/// that moment, and the taskbar, which finds no such window on screen, stays: over the foot of
/// the picture, exactly where a stream's bar is. The pointer on its way there left the window
/// and the bar went away. So the taskbar is told again once the window shows, and for a while
/// after this looks whether it went.
#[cfg(windows)]
#[derive(Clone, Copy, Default)]
struct Taskbar {
    /// When the window came on screen in full screen. `None` until then, and in the window.
    shown: Option<std::time::Instant>,
    /// When to look again; at once without one.
    next: Option<std::time::Instant>,
    /// How often it was told since it last was out of the way.
    told: u32,
}

#[cfg(windows)]
thread_local! {
    // A cell rather than a borrow: the calls below can bring the window's own messages in.
    static TASKBAR: std::cell::Cell<Taskbar> = const {
        std::cell::Cell::new(Taskbar { shown: None, next: None, told: 0 })
    };
    /// The window is over everything while it is in front: the taskbar wouldn't go.
    static FLOATING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How often the taskbar is told before the window goes over it.
#[cfg(windows)]
const TELL_TASKBAR: u32 = 3;

/// Called with every poll: full screen, sees to it that the taskbar isn't over the picture, and
/// says when to look again.
#[cfg(windows)]
pub fn keep_taskbar_away(full_screen: bool) -> Option<std::time::Instant> {
    use std::time::Duration;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, HWND_TOPMOST};
    let mut taskbar = TASKBAR.get();
    if !full_screen {
        if taskbar.shown.is_some() || FLOATING.get() {
            TASKBAR.set(Taskbar::default());
            if let Some(hwnd) = window() {
                stop_floating(hwnd);
            }
        }
        return None;
    }
    let now = std::time::Instant::now();
    if let Some(next) = taskbar.next.filter(|next| now < *next) {
        return Some(next);
    }
    let hwnd = window()?;
    if !is_full_screen(hwnd) || is_cloaked(hwnd) {
        taskbar.next = Some(now + Duration::from_millis(60));
        TASKBAR.set(taskbar);
        return taskbar.next;
    }
    let first = taskbar.shown.is_none();
    let shown = *taskbar.shown.get_or_insert(now);
    // Closely while it settles, then with the second's tick.
    let wait = if now.duration_since(shown) < Duration::from_secs(3) {
        Duration::from_millis(200)
    } else {
        Duration::from_secs(1)
    };
    taskbar.next = Some(now + wait);
    // Behind another app the taskbar belongs there, and coming back moves it aside.
    // SAFETY: takes nothing and returns a handle that is only compared.
    let in_front = unsafe { GetForegroundWindow() } == hwnd;
    let over = in_front && !FLOATING.get() && taskbar_over(hwnd);
    let tell = first || (over && taskbar.told < TELL_TASKBAR);
    let float = over && !tell;
    taskbar.told = if tell { taskbar.told + 1 } else { 0 };
    TASKBAR.set(taskbar);
    if tell {
        if over {
            tracing::debug!(target: "flexspeak::ui", told = taskbar.told, "the taskbar is over full screen");
        }
        tell_taskbar(hwnd);
    }
    if float {
        tracing::info!(target: "flexspeak::ui", "the taskbar stayed over full screen; the window goes over it");
        FLOATING.set(true);
        restack(hwnd, HWND_TOPMOST);
    }
    taskbar.next
}

#[cfg(not(windows))]
pub fn keep_taskbar_away(_: bool) -> Option<std::time::Instant> {
    None
}

/// Back among the other windows, and under the one that is in front now.
#[cfg(windows)]
fn stop_floating(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, HWND_NOTOPMOST, WS_EX_TOPMOST,
    };
    if !FLOATING.replace(false) {
        return;
    }
    restack(hwnd, HWND_NOTOPMOST);
    // SAFETY: the window in front is only read, and only stands for a place in the order.
    unsafe {
        let front = GetForegroundWindow();
        if !front.is_null()
            && front != hwnd
            && GetWindowLongPtrW(front, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0
        {
            restack(hwnd, front);
        }
    }
}

/// Moves the window in the order of windows, without moving, sizing or activating it.
#[cfg(windows)]
fn restack(
    hwnd: windows_sys::Win32::Foundation::HWND,
    after: windows_sys::Win32::Foundation::HWND,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos,
    };
    // SAFETY: `hwnd` is a live window owned by this UI thread; `after` only names a place.
    unsafe {
        SetWindowPos(
            hwnd,
            after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

/// Whether Windows keeps a window off the screen though it counts as visible.
#[cfg(windows)]
fn is_cloaked(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let mut cloaked = 0_u32;
    // SAFETY: the attribute writes a 4-byte value into `cloaked` during the call.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
    cloaked != 0
}

/// Whether a taskbar is drawn over the window. One that hides itself leaves a strip of two
/// pixels at the edge, which counts as out of the way.
#[cfg(windows)]
fn taskbar_over(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GetClassNameW, GetWindow, GetWindowRect, IsWindowVisible,
    };
    // SAFETY: walks up the order of windows, reading each; a handle that has died by then
    // fails the calls, which ends the walk or skips it.
    unsafe {
        let mut own = RECT::default();
        if GetWindowRect(hwnd, &mut own) == 0 {
            return false;
        }
        let mut above = GetWindow(hwnd, GW_HWNDPREV);
        // Windows may be reordered under the walk; it never has to go this far.
        for _ in 0..4096 {
            if above.is_null() {
                break;
            }
            let mut class = [0_u16; 32];
            let length = GetClassNameW(above, class.as_mut_ptr(), class.len() as i32);
            let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
            let mut bar = RECT::default();
            if matches!(class.as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
                && IsWindowVisible(above) != 0
                && !is_cloaked(above)
                && GetWindowRect(above, &mut bar) != 0
                && covers(
                    [own.left, own.top, own.right, own.bottom],
                    [bar.left, bar.top, bar.right, bar.bottom],
                )
            {
                return true;
            }
            above = GetWindow(above, GW_HWNDPREV);
        }
    }
    false
}

/// Whether a bar takes more than a hidden taskbar's strip of a window. Both are
/// `[left, top, right, bottom]`.
#[cfg(any(windows, test))]
fn covers(window: [i32; 4], bar: [i32; 4]) -> bool {
    let across = window[2].min(bar[2]) - window[0].max(bar[0]);
    let down = window[3].min(bar[3]) - window[1].max(bar[1]);
    across.min(down) > 6
}

/// Whether another app is in front and fills the monitor the window is on, as a game does.
/// Windows calls the window visible all the same, see [`unseen`].
#[cfg(windows)]
pub fn behind_full_screen() -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowRect,
    };
    let Some(hwnd) = window() else {
        return false;
    };
    // SAFETY: only reads the window in front, a monitor and their places; a handle that has
    // died by then fails the calls.
    unsafe {
        let front = GetForegroundWindow();
        if front.is_null() || front == hwnd {
            return false;
        }
        let mut class = [0_u16; 32];
        let length = GetClassNameW(front, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
        // The desktop fills the monitor too, but lies under every window.
        if matches!(class.as_str(), "Progman" | "WorkerW") {
            return false;
        }
        let mut place = RECT::default();
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let on = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        GetWindowRect(front, &mut place) != 0
            && GetMonitorInfoW(on, &mut monitor) != 0
            && fills(
                [place.left, place.top, place.right, place.bottom],
                [
                    monitor.rcMonitor.left,
                    monitor.rcMonitor.top,
                    monitor.rcMonitor.right,
                    monitor.rcMonitor.bottom,
                ],
            )
    }
}

#[cfg(not(windows))]
pub fn behind_full_screen() -> bool {
    false
}

/// Whether a window leaves nothing of a monitor free. Both are `[left, top, right, bottom]`.
#[cfg(any(windows, test))]
fn fills(window: [i32; 4], monitor: [i32; 4]) -> bool {
    window[0] <= monitor[0]
        && window[1] <= monitor[1]
        && window[2] >= monitor[2]
        && window[3] >= monitor[3]
}

/// Tells the taskbar that the window is full screen. It acts on a change, so it hears first
/// that the window isn't.
#[cfg(windows)]
fn tell_taskbar(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{ITaskbarList2, TaskbarList};
    let hwnd = windows::Win32::Foundation::HWND(hwnd);
    // SAFETY: the UI thread runs COM for winit and the tray; the object lives for this call.
    let told: windows::core::Result<()> = unsafe {
        CoCreateInstance::<_, ITaskbarList2>(&TaskbarList, None, CLSCTX_INPROC_SERVER).and_then(
            |list| {
                list.HrInit()?;
                list.MarkFullscreenWindow(hwnd, false)?;
                list.MarkFullscreenWindow(hwnd, true)
            },
        )
    };
    if let Err(error) = told {
        tracing::debug!(%error, "the taskbar wasn't told about full screen");
    }
}

/// Flashes the taskbar button until the window comes to the front, or stops it.
#[cfg(windows)]
pub fn flash(on: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FLASHW_STOP, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
    };
    let Some(hwnd) = window() else {
        return;
    };
    let info = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd,
        dwFlags: if on {
            FLASHW_TRAY | FLASHW_TIMERNOFG
        } else {
            FLASHW_STOP
        },
        uCount: 0,
        dwTimeout: 0,
    };
    // SAFETY: `info` describes a live window owned by this UI thread.
    unsafe {
        FlashWindowEx(&info);
    }
}

#[cfg(not(windows))]
pub fn flash(_: bool) {}

/// This UI thread's window titled "Flexspeak", shown or hidden.
#[cfg(windows)]
fn window() -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetWindowTextW};
    unsafe extern "system" fn visit(hwnd: HWND, found: LPARAM) -> i32 {
        // SAFETY: enumeration supplies a valid window of this thread, and `found` is the
        // `HWND` slot passed below, which outlives the enumeration.
        unsafe {
            let mut title = [0_u16; 64];
            let length = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
            if String::from_utf16_lossy(&title[..length.max(0) as usize]) == "Flexspeak" {
                *(found as *mut HWND) = hwnd;
                return 0;
            }
        }
        1
    }
    let mut found: HWND = std::ptr::null_mut();
    // SAFETY: the callback only writes `found` for the duration of this call.
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(visit),
            &mut found as *mut HWND as LPARAM,
        );
    }
    (!found.is_null()).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_saved_windows_are_not_restored() {
        let place = |width, height| WindowPlace {
            x: 0,
            y: 0,
            width,
            height,
            maximized: false,
        };
        assert!(usable(&place(1180, 790)));
        assert!(!usable(&place(0, 790)));
        assert!(!usable(&place(1180, 40)));
    }

    #[test]
    fn a_taskbar_covers_a_window_unless_it_hides_itself() {
        let window = [-2560, 0, 0, 1440];
        assert!(covers(window, [-2560, 1392, 0, 1440]));
        // On a side.
        assert!(covers(window, [-2560, 0, -2498, 1440]));
        // Hiding itself, it leaves two pixels at the edge.
        assert!(!covers(window, [-2560, 1438, 0, 1486]));
        // The other monitor's.
        assert!(!covers(window, [0, 1392, 2560, 1440]));
    }

    #[test]
    fn a_game_fills_its_monitor_and_a_maximized_window_leaves_the_taskbar() {
        let monitor = [-2560, 0, 0, 1440];
        assert!(fills(monitor, monitor));
        // Across both monitors.
        assert!(fills([-2560, 0, 2560, 1440], monitor));
        // Maximized, a window's borders reach past the edges, but not over the taskbar.
        assert!(!fills([-2568, -8, 8, 1400], monitor));
        // On the other monitor.
        assert!(!fills([0, 0, 2560, 1440], monitor));
    }
}
