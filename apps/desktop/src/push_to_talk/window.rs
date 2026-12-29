//! The hidden window that Windows sends key and mouse input to, on a thread of its own.

use std::cell::RefCell;
use std::sync::{Arc, mpsc};
use std::time::Instant;

use anyhow::Result;
use global_hotkey::HotKeyState;
use global_hotkey::hotkey::Modifiers;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenElevation};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::WTSRegisterSessionNotification;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Input::{GetRegisteredRawInputDevices, HRAWINPUT, RAWINPUTDEVICE};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::keys::{Main, held_mods, read};
use super::watching::{Down, Input};
use super::{
    FRONT_SETTLES, HOTKEY, KEYS_TIMER, LOOK, LOOK_HOTKEY, LOOK_TIMER, Shared, WM_CHANGED,
    WM_DESKTOP, WM_FRONT,
};

/// Whether raw input of this kind goes to `window`.
pub(super) fn registered(window: isize, usage: u16) -> bool {
    // A program names the few kinds of device it listens to; this has room for all of them.
    let mut devices = [RAWINPUTDEVICE::default(); 16];
    let mut count = devices.len() as u32;
    // SAFETY: the count and size describe `devices`.
    let found = unsafe {
        GetRegisteredRawInputDevices(
            devices.as_mut_ptr(),
            &mut count,
            size_of::<RAWINPUTDEVICE>() as u32,
        )
    };
    found != u32::MAX
        && devices.iter().take(found as usize).any(|device| {
            device.usUsagePage == 1
                && device.usUsage == usage
                && device.hwndTarget as isize == window
        })
}

/// The thread's side: what its window needs between messages.
struct Local {
    window: HWND,
    shared: Arc<Shared>,
    /// The key is taken as a hotkey for as long as the window in front may be one whose keys
    /// raw input doesn't show us.
    hotkey: bool,
    front_since: Instant,
    /// That a hotkey was heard as a key is logged once.
    logged: bool,
}

thread_local! {
    static LOCAL: RefCell<Option<Local>> = const { RefCell::new(None) };
}

/// Ends talking however the thread ends.
pub(super) struct Silence(pub(super) Arc<Shared>);

impl Drop for Silence {
    fn drop(&mut self) {
        self.0.release();
    }
}

pub(super) fn run(shared: Arc<Shared>, ready: &mpsc::Sender<Result<isize>>) {
    let _silence = Silence(shared.clone());
    let window = match create_window() {
        Ok(window) => window,
        Err(error) => {
            let _ = ready.send(Err(error.into()));
            return;
        }
    };
    LOCAL.set(Some(Local {
        window,
        shared,
        hotkey: false,
        front_since: Instant::now(),
        logged: false,
    }));
    // SAFETY: the window belongs to this thread, and the callback matches its type and lives as
    // long as the program. Any of these may fail; the look at the key while it's held covers it.
    let hooks = unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        // 0: this session only.
        WTSRegisterSessionNotification(window, 0);
        [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_DESKTOPSWITCH].map(|event| {
            SetWinEventHook(
                event,
                event,
                std::ptr::null_mut(),
                Some(noticed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        })
    };
    let _ = ready.send(Ok(window as isize));
    // SAFETY: a zeroed MSG is a valid one to read into.
    let mut message: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: reads and dispatches this thread's own messages.
    while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe { DispatchMessageW(&message) };
    }
    for hook in hooks {
        // SAFETY: hooks set above, by this thread; one that failed is null and refused.
        unsafe { UnhookWinEvent(hook) };
    }
    LOCAL.set(None);
}

fn create_window() -> std::io::Result<HWND> {
    let class: Vec<u16> = "FlexspeakPushToTalk\0".encode_utf16().collect();
    // SAFETY: the class name outlives both calls; zeroed fields are the documented defaults.
    let window = unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(procedure);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        // Refused when an earlier listener registered it already, which is as good.
        RegisterClassW(&wc);
        CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if window.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    Ok(window)
}

/// Another window came to the front, or another desktop took over. Runs on the thread that asked.
unsafe extern "system" fn noticed(
    _hook: HWINEVENTHOOK,
    event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    let message = if event == EVENT_SYSTEM_DESKTOPSWITCH {
        WM_DESKTOP
    } else {
        WM_FRONT
    };
    let window = LOCAL.with(|local| {
        local
            .try_borrow()
            .ok()
            .and_then(|local| local.as_ref().map(|local| local.window))
    });
    if let Some(window) = window {
        // SAFETY: a message to this thread's own window.
        unsafe { PostMessageW(window, message, 0, 0) };
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CLOSE => {
            // SAFETY: this thread's own window.
            unsafe { DestroyWindow(window) };
            return 0;
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's own message loop.
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        _ => {}
    }
    LOCAL.with(|local| {
        if let Ok(mut local) = local.try_borrow_mut()
            && let Some(local) = local.as_mut()
        {
            local.message(message, wparam, lparam);
        }
    });
    // Raw input asks for this too: Windows frees the event there.
    // SAFETY: forwarding the message this procedure was given, unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

impl Local {
    fn message(&mut self, message: u32, wparam: WPARAM, lparam: LPARAM) {
        match message {
            WM_INPUT => {
                if let Some((input, device)) = read(lparam as HRAWINPUT) {
                    self.input(input, device);
                }
            }
            WM_INPUT_DEVICE_CHANGE if wparam as u32 == GIDC_REMOVAL => {
                let change = self.shared.change(|watch| watch.device_gone(lparam));
                self.settle(change, LOOK);
                self.shared.shortcuts(|keys| {
                    keys.let_go(|down| down.device == lparam || down.device == 0)
                });
            }
            WM_TIMER if wparam == LOOK_TIMER => {
                let held = {
                    let watch = self.shared.watch();
                    watch.down.is_some() && watch.want.as_ref().is_some_and(|w| w.main.held())
                };
                if !held {
                    self.quiet();
                }
            }
            WM_TIMER if wparam == KEYS_TIMER => {
                let down = self
                    .shared
                    .shortcuts(|keys| keys.let_go(|down| !down.main.held()));
                if !down {
                    // SAFETY: a timer of this thread's own window.
                    unsafe { KillTimer(self.window, KEYS_TIMER) };
                }
            }
            WM_HOTKEY => {
                let change = self.shared.change(|watch| {
                    let fresh = watch.down.is_none() && watch.want.is_some();
                    fresh.then(|| {
                        watch.down = Some(Down {
                            key: None,
                            device: 0,
                        });
                        true
                    })
                });
                self.settle(change, LOOK_HOTKEY);
            }
            WM_WTSSESSION_CHANGE | WM_DESKTOP => self.quiet(),
            WM_CHANGED => {
                self.stop_looking();
                // Taken for the last key, if at all.
                self.take_hotkey(false);
                self.front_changed();
            }
            WM_FRONT => self.front_changed(),
            _ => {}
        }
    }

    fn input(&mut self, input: Input, device: isize) {
        // Keys do reach us with this window in front, so there is no need to take one away.
        if self.hotkey
            && matches!(input, Input::Key { .. })
            && self.front_since.elapsed() > FRONT_SETTLES
        {
            self.take_hotkey(false);
        }
        let change = self
            .shared
            .change(|watch| watch.input(input, device, held_mods));
        self.settle(change, LOOK);
        let (mut pressed, mut heard) = (false, false);
        self.shared.shortcuts(|keys| {
            let before = keys.down.len();
            let events = keys.input(input, device, held_mods);
            pressed = keys.down.len() > before;
            heard = (events.iter()).any(|event| event.state == HotKeyState::Pressed);
            events
        });
        if pressed {
            // SAFETY: a timer of this thread's own window. It ends itself once no key is down.
            unsafe { SetTimer(self.window, KEYS_TIMER, LOOK, None) };
        }
        // Mouse buttons are always heard here, so they say nothing about the program in front.
        if heard && matches!(input, Input::Key { .. }) && !self.logged {
            self.logged = true;
            tracing::info!("the program in front has hotkeys off; heard a shortcut without");
        }
    }

    /// Looks at the key for as long as it is held.
    fn settle(&mut self, change: Option<bool>, look: u32) {
        match change {
            // SAFETY: a timer of this thread's own window.
            Some(true) => unsafe {
                SetTimer(self.window, LOOK_TIMER, look, None);
            },
            Some(false) => self.stop_looking(),
            None => {}
        }
    }

    fn quiet(&mut self) {
        self.shared.release();
        self.stop_looking();
    }

    fn stop_looking(&mut self) {
        // SAFETY: a timer of this thread's own window; stopping one that isn't running only fails.
        unsafe { KillTimer(self.window, LOOK_TIMER) };
    }

    /// Windows shows a program no raw input meant for one with higher rights, such as a game run
    /// as administrator, but its hotkeys work there. So the key is taken the old way while such
    /// a window is in front. A mouse button can't be, nor can Shift, Ctrl or Alt by itself.
    fn front_changed(&mut self) {
        self.front_since = Instant::now();
        // SAFETY: only asks which window is in front.
        let front = unsafe { GetForegroundWindow() };
        self.take_hotkey(keeps_its_input(front));
    }

    fn take_hotkey(&mut self, take: bool) {
        if self.hotkey {
            // SAFETY: the hotkey this thread registered.
            unsafe { UnregisterHotKey(self.window, HOTKEY) };
            self.hotkey = false;
        }
        if !take {
            return;
        }
        let Some((vk, mods)) = self
            .shared
            .watch()
            .want
            .as_ref()
            .and_then(|want| match want.main {
                Main::Key(vk) if !(VK_LSHIFT..=VK_RMENU).contains(&vk) => Some((vk, want.mods)),
                _ => None,
            })
        else {
            return;
        };
        let mut flags = MOD_NOREPEAT;
        for (held, flag) in [
            (Modifiers::CONTROL, MOD_CONTROL),
            (Modifiers::SHIFT, MOD_SHIFT),
            (Modifiers::ALT, MOD_ALT),
            (Modifiers::META, MOD_WIN),
        ] {
            if mods.contains(held) {
                flags |= flag;
            }
        }
        // SAFETY: registers a hotkey for this thread's own window.
        self.hotkey = unsafe { RegisterHotKey(self.window, HOTKEY, flags, u32::from(vk)) != 0 };
    }
}

/// Whether `window` belongs to a program with higher rights than ours, or one that won't say.
fn keeps_its_input(window: HWND) -> bool {
    let mut process = 0;
    // SAFETY: asks for the window's process, into a local.
    unsafe { GetWindowThreadProcessId(window, &mut process) };
    if process == 0 {
        return false;
    }
    // SAFETY: opens the process to ask one question; the handle is closed below. Our own
    // process handle is a constant and needs no closing.
    unsafe {
        if elevated(GetCurrentProcess()) == Some(true) {
            return false;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        if handle.is_null() {
            return true;
        }
        let elevated = elevated(handle);
        CloseHandle(handle);
        elevated != Some(false)
    }
}

/// Whether a process runs with administrator rights, if it can be asked.
///
/// # Safety
/// `process` must be a valid process handle.
unsafe fn elevated(process: HANDLE) -> Option<bool> {
    // SAFETY: the handle is valid as promised; the buffer is the size given, and the token is
    // closed again.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        // TOKEN_ELEVATION is this one number.
        let mut elevation = 0u32;
        let mut length = 0;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<u32>() as u32,
            &mut length,
        );
        CloseHandle(token);
        (read != 0).then_some(elevation != 0)
    }
}
