//! Which open window is a game, so sharing can offer it. There is no system flag for "a game":
//! this reads where the program is installed and, on Mac, what kind of app it declares itself.

/// Installed through a game store. The stores' own launchers live nearby and don't count.
fn in_game_folder(path: &str) -> bool {
    let path = path.replace('\\', "/").to_lowercase();
    if path.contains("/epic games/launcher/") || path.contains("/riot games/riot client/") {
        return false;
    }
    [
        "/steamapps/common/",
        "/epic games/",
        "/riot games/",
        "/gog galaxy/games/",
        "/gog games/",
        "/ubisoft game launcher/games/",
        "/ea games/",
        "/xboxgames/",
        "/rockstar games/",
    ]
    .iter()
    .any(|folder| path.contains(folder))
}

#[cfg(target_os = "macos")]
fn app_is_game(executable: &str) -> bool {
    use objc2_foundation::{NSBundle, NSString};
    if in_game_folder(executable) {
        return true;
    }
    let Some(end) = executable.find(".app/") else {
        return false;
    };
    let path = NSString::from_str(&executable[..end + ".app".len()]);
    NSBundle::bundleWithPath(&path)
        .and_then(|bundle| {
            bundle.objectForInfoDictionaryKey(&NSString::from_str("LSApplicationCategoryType"))
        })
        .and_then(|category| category.downcast::<NSString>().ok())
        // public.app-category.games, and its kinds like public.app-category.action-games.
        .is_some_and(|category| category.to_string().ends_with("games"))
}

/// A test for "is this window id a game", from one look at what's on screen.
#[cfg(target_os = "macos")]
pub fn detector() -> impl Fn(u64) -> bool {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFString};
    use objc2_core_graphics::{
        CGWindowListCopyWindowInfo, CGWindowListOption, kCGWindowNumber, kCGWindowOwnerPID,
    };
    use std::collections::HashSet;
    let number = |window: &CFDictionary, key: &CFString| -> Option<i64> {
        // SAFETY: the window list's values under these keys are CFNumbers, kept alive by the list.
        unsafe {
            let value = window
                .value((key as *const CFString).cast())
                .cast::<CFNumber>();
            value.as_ref()?.as_i64()
        }
    };
    let mut games = HashSet::new();
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    if let Some(windows) = CGWindowListCopyWindowInfo(options, 0) {
        for index in 0..windows.count() {
            // SAFETY: the index is in range, and each entry of the list is a CFDictionary.
            let window = unsafe { &*windows.value_at_index(index).cast::<CFDictionary>() };
            // SAFETY: Core Graphics exports these keys for the life of the process.
            let (id, pid) = unsafe {
                (
                    number(window, kCGWindowNumber),
                    number(window, kCGWindowOwnerPID),
                )
            };
            let (Some(id), Some(pid)) = (id, pid) else {
                continue;
            };
            let mut path = [0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            // SAFETY: the buffer is writable for the length given.
            let length = unsafe {
                libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32)
            };
            if length > 0 && app_is_game(&String::from_utf8_lossy(&path[..length as usize])) {
                games.insert(id as u64);
            }
        }
    }
    move |id| games.contains(&id)
}

/// The game window nearest the front, if one is open: its window id, which is also the window
/// capturer's id for it, and its title. Read with plain window calls, since it runs every few
/// seconds: listing windows through a capturer starts a graphics device each time.
#[cfg(target_os = "windows")]
pub fn game_window() -> Option<(u64, String)> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    let installed_as_game = |pid: u32| {
        // SAFETY: a process that has ended only makes these calls fail; each pointer is valid.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return false;
            }
            let mut path = [0_u16; 1024];
            let mut length = path.len() as u32;
            let read = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                path.as_mut_ptr(),
                &mut length,
            );
            CloseHandle(process);
            read != 0 && in_game_folder(&String::from_utf16_lossy(&path[..length as usize]))
        }
    };
    let mut games = std::collections::HashMap::new();
    capturable_windows(|pid| *games.entry(pid).or_insert_with(|| installed_as_game(pid))).next()
}

/// Whether a window can be captured now, asked with plain window calls like [`game_window`].
#[cfg(target_os = "windows")]
pub fn window_state(id: u64) -> super::WindowState {
    use super::WindowState;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
    let hwnd = id as usize as HWND;
    // SAFETY: it only looks the handle up; one that is no window's gives 0.
    if unsafe { IsWindow(hwnd) } == 0 {
        WindowState::Closed
    } else if on_screen(hwnd) {
        WindowState::Shown
    } else {
        WindowState::Hidden
    }
}

/// Shown, not minimized, and not hidden by the system, as on another virtual desktop.
#[cfg(target_os = "windows")]
fn on_screen(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
    let mut cloaked = 0_u32;
    // SAFETY: a window that has closed only makes these calls fail; the pointer is valid for
    // the size given.
    unsafe {
        IsWindowVisible(hwnd) != 0
            && IsIconic(hwnd) == 0
            && (DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            ) != 0
                || cloaked == 0)
    }
}

/// Top-level windows the window capturer lists, front to back, whose process `wanted` accepts
/// (it gets the process id): shown and not minimized, on the taskbar (not owned by another
/// window unless marked as an app window), no tool window, not hidden by the system, titled.
/// This app's own windows are left out.
#[cfg(target_os = "windows")]
pub(super) fn capturable_windows(
    mut wanted: impl FnMut(u32) -> bool,
) -> impl Iterator<Item = (u64, String)> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongW, GetWindowTextLengthW,
        GetWindowTextW, GetWindowThreadProcessId, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    unsafe extern "system" fn visit(hwnd: HWND, list: LPARAM) -> i32 {
        // SAFETY: `list` is the Vec passed below, which outlives the enumeration.
        unsafe { (*(list as *mut Vec<HWND>)).push(hwnd) };
        1
    }
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: the callback only adds to the Vec, which outlives the call.
    unsafe { EnumWindows(Some(visit), &mut windows as *mut Vec<HWND> as LPARAM) };
    // SAFETY: no arguments.
    let own = unsafe { GetCurrentProcessId() };
    windows
        .into_iter()
        .filter(|hwnd| on_screen(*hwnd))
        .filter_map(move |hwnd| {
            // SAFETY: a window that has closed since it was listed only makes these calls fail;
            // each pointer is valid for the size given.
            unsafe {
                let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                if (!GetWindow(hwnd, GW_OWNER).is_null() && style & WS_EX_APPWINDOW == 0)
                    || style & WS_EX_TOOLWINDOW != 0
                {
                    return None;
                }
                let mut pid = 0_u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid == 0 || pid == own || GetWindowTextLengthW(hwnd) <= 0 || !wanted(pid) {
                    return None;
                }
                let mut title = [0_u16; 500];
                let length = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
                let title: String = String::from_utf16_lossy(&title[..length.max(0) as usize])
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(160)
                    .collect();
                (!title.is_empty()).then_some((hwnd as u64, title))
            }
        })
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "windows")]
    #[test]
    fn a_window_that_is_gone_or_hidden_is_told_from_one_that_shows() {
        use super::super::WindowState;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetDesktopWindow, IsWindowVisible, SW_SHOWMINNOACTIVE,
            ShowWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
        };
        assert_eq!(super::window_state(0), WindowState::Closed);
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: the class is one of the system's, its name ends with a zero, and the window is
        // made, changed and destroyed on this thread.
        unsafe {
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!window.is_null());
            let state = || super::window_state(window as usize as u64);
            // CI's runner is a service. Its session has no screen, and no window ever shows there.
            let screen = IsWindowVisible(GetDesktopWindow()) != 0;
            let open = if screen {
                WindowState::Shown
            } else {
                WindowState::Hidden
            };
            assert_eq!(state(), open);
            ShowWindow(window, SW_SHOWMINNOACTIVE);
            assert_eq!(state(), WindowState::Hidden);
            DestroyWindow(window);
            assert_eq!(state(), WindowState::Closed);
        }
    }

    use super::in_game_folder;

    #[test]
    fn games_are_told_from_their_launchers_by_where_they_live() {
        assert!(in_game_folder(
            r"C:\Program Files (x86)\Steam\steamapps\common\Counter-Strike Global Offensive\cs2.exe"
        ));
        assert!(in_game_folder(r"D:\Epic Games\Fortnite\FortniteClient.exe"));
        assert!(in_game_folder(r"C:\Riot Games\VALORANT\live\VALORANT.exe"));
        assert!(in_game_folder(
            "/Users/me/Library/Application Support/Steam/steamapps/common/Hades/Hades.app/Hades"
        ));
        assert!(!in_game_folder(
            r"C:\Program Files (x86)\Epic Games\Launcher\Portal\EpicGamesLauncher.exe"
        ));
        assert!(!in_game_folder(r"C:\Riot Games\Riot Client\RiotClient.exe"));
        assert!(!in_game_folder(
            r"C:\Program Files\Mozilla Firefox\firefox.exe"
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_mac_app_says_when_it_is_a_game() {
        assert!(super::app_is_game(
            "/System/Applications/Chess.app/Contents/MacOS/Chess"
        ));
        assert!(!super::app_is_game(
            "/System/Applications/Calculator.app/Contents/MacOS/Calculator"
        ));
    }
}
