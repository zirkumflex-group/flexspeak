//! Hearing the push-to-talk key on Windows without taking it from anyone.
//!
//! A registered hotkey (what mute and deafen use) fires only with exactly its own modifiers held
//! and takes the key away from every other app, so holding Shift to run cut you off, and a key
//! the game uses as well stopped working there. Push-to-talk therefore listens to raw input: the
//! key or mouse button reaches the game as always, and other modifiers don't matter.
//!
//! The other shortcuts stay hotkeys, but a game can turn those off while it is in front, as Arma 3
//! seems to: with `RIDEV_NOHOTKEYS`, or by taking the keyboard for itself in DirectInput. Raw input
//! still has the keys then, so [`Keys`] hears them here. A press that sets off a hotkey isn't sent
//! as raw input, so one press never counts as two. Windows has no hotkeys for mouse buttons, so a
//! shortcut on one is only ever heard here.
//!
//! A small thread of its own owns the window raw input arrives at, so neither a busy window nor
//! a mouse sending thousands of moves a second gets in the way. What it hears goes no further
//! than [`Watch`] and [`Keys`], which know the keys they are looking for; no key is ever logged.
//!
//! The microphone must never stay open by mistake. Besides the key's own release, talking ends
//! when Windows no longer sees the key held (looked at while you talk), when the desktop changes
//! (lock screen, administrator prompts), when the session is locked or disconnected, when a
//! keyboard or mouse goes away, and when this thread ends for whatever reason.

use std::{
    cell::RefCell,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use global_hotkey::{
    GlobalHotKeyEvent, HotKeyState,
    hotkey::{Code, Modifiers},
};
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
use windows_sys::Win32::UI::Input::{
    GetRawInputData, GetRegisteredRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTHEADER, RID_INPUT, RIDEV_DEVNOTIFY, RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD,
    RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::shortcuts::{MouseButton, Trigger};

/// How often a held key is looked at, in case its release never arrives.
const LOOK: u32 = 50;
/// The same while talking through a hotkey, which has no release of its own.
const LOOK_HOTKEY: u32 = 10;
const LOOK_TIMER: usize = 1;
/// The same for the other shortcuts.
const KEYS_TIMER: usize = 2;
const HOTKEY: i32 = 1;
/// Another key to listen for, or none.
const WM_CHANGED: u32 = WM_APP + 1;
/// Which window is in front changed.
const WM_FRONT: u32 = WM_APP + 2;
/// The desktop taking input changed: a lock screen or an administrator prompt came or went.
const WM_DESKTOP: u32 = WM_APP + 3;
/// Keys on their way as another window comes to the front may still be heard from the last one.
const FRONT_SETTLES: Duration = Duration::from_millis(300);

/// The key or button to hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Main {
    /// By its virtual key code. Shift, Ctrl and Alt have those that tell left from right.
    Key(u16),
    Button(MouseButton),
}

impl Main {
    /// What raw input calls it, and the modifiers it needs. `None` for a key Windows has no
    /// code for.
    fn of(trigger: Trigger) -> Option<(Self, Modifiers)> {
        Some(match trigger {
            Trigger::Key(key) => (
                Self::Key(virtual_key(key.key, key.mods)?),
                plain_mods(key.mods),
            ),
            Trigger::Mouse(button, mods) => (Self::Button(button), plain_mods(mods)),
            Trigger::Modifier(key) => (Self::Key(modifier_key(key)?), Modifiers::empty()),
        })
    }

    /// Whether Windows sees it held now. It answers no while another desktop has the input.
    fn held(self) -> bool {
        match self {
            // Whatever Shift makes of the key.
            Self::Key(vk) => down(vk) || navigation_twin(vk).is_some_and(down),
            Self::Button(button) => down(match button {
                MouseButton::Middle => VK_MBUTTON,
                MouseButton::Back => VK_XBUTTON1,
                MouseButton::Forward => VK_XBUTTON2,
            }),
        }
    }
}

/// What to listen for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    main: Main,
    /// Must be held as the key goes down. More than these may be.
    mods: Modifiers,
    /// The other shortcuts, whose own combination of the same key isn't talking.
    others: Vec<(Main, Modifiers)>,
}

impl Want {
    pub fn new(trigger: Trigger, others: &[Trigger]) -> Option<Self> {
        let (main, mods) = Main::of(trigger)?;
        Some(Self {
            main,
            mods,
            others: others.iter().filter_map(|other| Main::of(*other)).collect(),
        })
    }
}

fn down(vk: u16) -> bool {
    // SAFETY: takes a key code and only reads the keyboard's state.
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

/// What is held on the keyboard. AltGr counts as the Ctrl and Alt it is to hotkeys, and is there
/// by its own name as well.
fn held_mods() -> Modifiers {
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, down(VK_CONTROL));
    mods.set(Modifiers::SHIFT, down(VK_SHIFT));
    mods.set(Modifiers::ALT, down(VK_MENU));
    mods.set(Modifiers::META, down(VK_LWIN) || down(VK_RWIN));
    mods.set(Modifiers::ALT_GRAPH, down(VK_RMENU));
    mods
}

/// The modifiers a shortcut can have.
fn plain_mods(mods: Modifiers) -> Modifiers {
    mods & (Modifiers::CONTROL | Modifiers::SHIFT | Modifiers::ALT | Modifiers::META)
}

/// What one raw event says about a key or button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
    Key {
        vk: u16,
        scan: u16,
        extended: bool,
        up: bool,
    },
    /// What changed on a mouse; it can be several buttons at once.
    Buttons(u32),
}

/// The bits raw input sets as a button goes down and up.
fn button_bits(button: MouseButton) -> (u32, u32) {
    match button {
        MouseButton::Middle => (RI_MOUSE_MIDDLE_BUTTON_DOWN, RI_MOUSE_MIDDLE_BUTTON_UP),
        MouseButton::Back => (RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_4_UP),
        MouseButton::Forward => (RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_BUTTON_5_UP),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Down {
    /// The physical key, whose release counts whatever name it then has: Shift renames the
    /// number pad's keys while they are held.
    key: Option<(u16, bool)>,
    /// The keyboard or mouse it is on; 0 when Windows doesn't say.
    device: isize,
}

/// Turns raw events into talking and not talking. Everything here is told to it, so it can be
/// tested without a keyboard.
#[derive(Default)]
struct Watch {
    want: Option<Want>,
    down: Option<Down>,
}

impl Watch {
    /// Listens for something else from here on, and starts out not talking.
    fn listen(&mut self, want: Option<Want>) {
        self.want = want;
        self.down = None;
    }

    /// The new state, if this event changed it. `mods` is asked only when it matters.
    fn input(
        &mut self,
        input: Input,
        device: isize,
        mods: impl FnOnce() -> Modifiers,
    ) -> Option<bool> {
        let want = self.want.as_ref()?;
        let (hit, up, key) = match (want.main, input) {
            (
                Main::Key(vk),
                Input::Key {
                    vk: pressed,
                    scan,
                    extended,
                    up,
                },
            ) => {
                let pad = number_pad(vk).is_some_and(|pad| pad == scan && !extended);
                let same = self.down.is_some_and(|d| d.key == Some((scan, extended)));
                (
                    vk == pressed || pad || (up && scan != 0 && same),
                    up,
                    Some((scan, extended)),
                )
            }
            (Main::Button(button), Input::Buttons(changed)) => {
                let (down, up) = button_bits(button);
                (changed & (down | up) != 0, changed & up != 0, None)
            }
            _ => return None,
        };
        if !hit {
            return None;
        }
        if up {
            return self.release();
        }
        // Held down, a key repeats itself.
        if self.down.is_some() {
            return None;
        }
        let held = mods();
        // AltGr presses a left Ctrl along with it, which isn't you talking.
        if want.main == Main::Key(VK_LCONTROL) && held.contains(Modifiers::ALT_GRAPH) {
            return None;
        }
        let held = plain_mods(held);
        if !held.contains(want.mods) || want.others.contains(&(want.main, held)) {
            return None;
        }
        self.down = Some(Down { key, device });
        Some(true)
    }

    fn release(&mut self) -> Option<bool> {
        self.down.take().map(|_| false)
    }

    /// A keyboard or mouse was unplugged. Its keys stay down as far as Windows is concerned.
    fn device_gone(&mut self, device: isize) -> Option<bool> {
        match self.down {
            Some(down) if down.device == device || down.device == 0 => self.release(),
            _ => None,
        }
    }
}

/// Hears the shortcuts that are mouse buttons, and those that are hotkeys when the program in
/// front has turned hotkeys off.
#[derive(Default)]
struct Keys {
    /// Each with the id of its [`Trigger`].
    wanted: Vec<(Main, Modifiers, u32)>,
    down: Vec<KeyDown>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KeyDown {
    main: Main,
    /// The physical key and what it is on, as in [`Down`].
    key: Option<(u16, bool)>,
    device: isize,
    /// The shortcut it set off. None if its modifiers weren't held as it went down: repeating
    /// itself after one is let go doesn't make it a press.
    id: Option<u32>,
}

impl Keys {
    /// Listens for these from here on. Returns the shortcuts let go by that.
    fn listen(&mut self, triggers: &[Trigger]) -> Vec<GlobalHotKeyEvent> {
        self.wanted = triggers
            .iter()
            .filter_map(|trigger| {
                let (main, mods) = Main::of(*trigger)?;
                Some((main, mods, trigger.id()))
            })
            .collect();
        let wanted = std::mem::take(&mut self.wanted);
        let gone = self.let_go(|down| {
            down.id
                .is_some_and(|id| !wanted.iter().any(|(_, _, other)| *other == id))
        });
        self.wanted = wanted;
        gone
    }

    fn input(
        &mut self,
        input: Input,
        device: isize,
        mods: impl Fn() -> Modifiers,
    ) -> Vec<GlobalHotKeyEvent> {
        match input {
            Input::Key {
                vk,
                scan,
                extended,
                up,
            } => {
                let (main, key) = (Main::Key(vk), Some((scan, extended)));
                // Without a scan code, as programs may press keys, the name has to do.
                let same = |down: &KeyDown| down.key == key && (scan != 0 || down.main == main);
                if up {
                    return self.let_go(same);
                }
                if self.down.iter().any(same) {
                    return Vec::new();
                }
                self.press(main, key, device, mods).into_iter().collect()
            }
            Input::Buttons(changed) => {
                let mut events = Vec::new();
                for button in MouseButton::ALL {
                    let (down, up) = button_bits(button);
                    let main = Main::Button(button);
                    let same = |down: &KeyDown| down.main == main;
                    if changed & down != 0 && !self.down.iter().any(same) {
                        events.extend(self.press(main, None, device, &mods));
                    }
                    if changed & up != 0 {
                        events.extend(self.let_go(same));
                    }
                }
                events
            }
        }
    }

    /// Something went down. Returns the shortcut it sets off with what else is held.
    fn press(
        &mut self,
        main: Main,
        key: Option<(u16, bool)>,
        device: isize,
        mods: impl Fn() -> Modifiers,
    ) -> Option<GlobalHotKeyEvent> {
        if !self.wanted.iter().any(|(wanted, ..)| *wanted == main) {
            return None;
        }
        let held = plain_mods(mods());
        let id = self
            .wanted
            .iter()
            .find(|(wanted, mods, _)| *wanted == main && *mods == held)
            .map(|(_, _, id)| *id);
        self.down.push(KeyDown {
            main,
            key,
            device,
            id,
        });
        id.map(|id| GlobalHotKeyEvent {
            id,
            state: HotKeyState::Pressed,
        })
    }

    /// Lets go of the keys this is true of, and returns the shortcuts among them.
    fn let_go(&mut self, gone: impl Fn(&KeyDown) -> bool) -> Vec<GlobalHotKeyEvent> {
        let mut released = Vec::new();
        self.down.retain(|down| {
            let gone = gone(down);
            if gone && let Some(id) = down.id {
                released.push(GlobalHotKeyEvent {
                    id,
                    state: HotKeyState::Released,
                });
            }
            !gone
        });
        released
    }
}

/// The scan code of a number pad key, which it keeps while Shift or Num Lock renames it.
fn number_pad(vk: u16) -> Option<u16> {
    Some(match vk {
        VK_NUMPAD0 => 0x52,
        VK_NUMPAD1 => 0x4f,
        VK_NUMPAD2 => 0x50,
        VK_NUMPAD3 => 0x51,
        VK_NUMPAD4 => 0x4b,
        VK_NUMPAD5 => 0x4c,
        VK_NUMPAD6 => 0x4d,
        VK_NUMPAD7 => 0x47,
        VK_NUMPAD8 => 0x48,
        VK_NUMPAD9 => 0x49,
        VK_DECIMAL => 0x53,
        _ => return None,
    })
}

/// What a number pad key is called with Shift held or Num Lock off.
fn navigation_twin(vk: u16) -> Option<u16> {
    Some(match vk {
        VK_NUMPAD0 => VK_INSERT,
        VK_NUMPAD1 => VK_END,
        VK_NUMPAD2 => VK_DOWN,
        VK_NUMPAD3 => VK_NEXT,
        VK_NUMPAD4 => VK_LEFT,
        VK_NUMPAD5 => VK_CLEAR,
        VK_NUMPAD6 => VK_RIGHT,
        VK_NUMPAD7 => VK_HOME,
        VK_NUMPAD8 => VK_UP,
        VK_NUMPAD9 => VK_PRIOR,
        VK_DECIMAL => VK_DELETE,
        _ => return None,
    })
}

struct Shared {
    watch: Mutex<Watch>,
    /// What the voice thread reads: whether you are talking.
    talking: Arc<AtomicBool>,
    keys: Mutex<Keys>,
    /// Told what becomes of the shortcuts in `keys`.
    heard: Heard,
}

pub type Heard = Arc<dyn Fn(GlobalHotKeyEvent) + Send + Sync>;

impl Shared {
    fn watch(&self) -> MutexGuard<'_, Watch> {
        self.watch.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets `event` happen and tells the voice thread what came of it, before anything else can
    /// happen: a late word about a key no longer listened for would leave the microphone open.
    fn change(&self, event: impl FnOnce(&mut Watch) -> Option<bool>) -> Option<bool> {
        let mut watch = self.watch();
        let change = event(&mut watch);
        if let Some(talking) = change {
            self.talking.store(talking, Ordering::Release);
        }
        change
    }

    fn release(&self) {
        self.change(|watch| {
            watch.release();
            Some(false)
        });
        self.shortcuts(|keys| keys.let_go(|_| true));
    }

    fn keys(&self) -> MutexGuard<'_, Keys> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets `event` happen to the shortcuts and passes on what came of it. Returns whether one of
    /// their keys is down.
    fn shortcuts(&self, event: impl FnOnce(&mut Keys) -> Vec<GlobalHotKeyEvent>) -> bool {
        let (events, down) = {
            let mut keys = self.keys();
            (event(&mut keys), !keys.down.is_empty())
        };
        for event in events {
            (self.heard)(event);
        }
        down
    }
}

/// The listening thread. Dropping it ends it, not talking.
pub struct Listener {
    shared: Arc<Shared>,
    /// Its window, as a number: window handles can't be sent between threads.
    window: isize,
    thread: std::thread::JoinHandle<()>,
}

impl Listener {
    pub fn start(talking: Arc<AtomicBool>, heard: Heard) -> Result<Self> {
        let shared = Arc::new(Shared {
            watch: Mutex::default(),
            talking,
            keys: Mutex::default(),
            heard,
        });
        let (ready, window) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("push-to-talk".into())
            .spawn({
                let shared = shared.clone();
                move || run(shared, &ready)
            })?;
        let window = window
            .recv_timeout(Duration::from_secs(2))
            .context("The push-to-talk thread did not start")??;
        Ok(Self {
            shared,
            window,
            thread,
        })
    }

    /// Listens for this to talk from now on, or for nothing.
    pub fn listen(&self, want: Option<Want>) -> Result<()> {
        if self.thread.is_finished() {
            bail!("The push-to-talk thread has ended");
        }
        let main = want.as_ref().map(|want| want.main);
        self.shared.change(|watch| {
            watch.listen(want);
            Some(false)
        });
        let result = self.register(main);
        // SAFETY: posting to a window that may be gone only fails.
        unsafe { PostMessageW(self.window as HWND, WM_CHANGED, 0, 0) };
        result
    }

    /// Listens for these shortcuts as well: mouse buttons, and hotkeys for when the program in
    /// front has turned those off.
    pub fn hear(&self, triggers: &[Trigger]) -> Result<()> {
        if self.thread.is_finished() {
            bail!("The push-to-talk thread has ended");
        }
        self.shared.shortcuts(|keys| keys.listen(triggers));
        let main = self.shared.watch().want.as_ref().map(|want| want.main);
        self.register(main)
    }

    /// Looked at once a second: false once the thread has ended. Raw input belongs to the whole
    /// process, and the window library's own start takes it away again, so it is asked for once
    /// more when it's gone. A key the thread should have seen released is released here as well.
    pub fn check(&self) -> bool {
        if self.thread.is_finished() {
            self.shared.talking.store(false, Ordering::Release);
            return false;
        }
        let main = match self.shared.watch.try_lock() {
            Ok(mut watch) => {
                if watch.down.is_some() && !watch.want.as_ref().is_some_and(|w| w.main.held()) {
                    watch.release();
                    self.shared.talking.store(false, Ordering::Release);
                }
                watch.want.as_ref().map(|want| want.main)
            }
            // The thread is at work this very moment.
            Err(_) => return true,
        };
        self.register(main).is_ok()
    }

    /// Has raw keyboard or mouse input sent to the thread's window, whichever push-to-talk and
    /// the shortcuts need. The mouse only for a mouse button: it is far busier.
    fn register(&self, main: Option<Main>) -> Result<()> {
        let (mut keyboard, mut mouse) = (false, false);
        let shortcuts = self.shared.keys().wanted.clone();
        for main in shortcuts.into_iter().map(|(main, ..)| main).chain(main) {
            match main {
                Main::Key(_) => keyboard = true,
                Main::Button(_) => mouse = true,
            }
        }
        self.ask_for(keyboard, mouse)
    }

    fn ask_for(&self, keyboard: bool, mouse: bool) -> Result<()> {
        const KEYBOARD: u16 = 6;
        const MOUSE: u16 = 2;
        for (usage, wanted) in [(KEYBOARD, keyboard), (MOUSE, mouse)] {
            if registered(self.window, usage) == wanted {
                continue;
            }
            let device = RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: usage,
                dwFlags: if wanted {
                    // Also while other windows are in front, and with news of unplugged devices.
                    RIDEV_INPUTSINK | RIDEV_DEVNOTIFY
                } else {
                    RIDEV_REMOVE
                },
                hwndTarget: if wanted {
                    self.window as HWND
                } else {
                    std::ptr::null_mut()
                },
            };
            // SAFETY: one device description of the size given.
            let done = unsafe {
                RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0
            };
            if wanted && !done {
                return Err(std::io::Error::last_os_error())
                    .context("Windows doesn't send keyboard and mouse input");
            }
            if wanted {
                // Which key it is stays out of the log.
                let input = if usage == MOUSE { "mouse" } else { "keyboard" };
                tracing::info!(input, "listening for push-to-talk and shortcuts");
            }
        }
        Ok(())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.ask_for(false, false);
        self.shared.release();
        // SAFETY: posting to a window that may be gone only fails.
        unsafe { PostMessageW(self.window as HWND, WM_CLOSE, 0, 0) };
    }
}

/// Whether raw input of this kind goes to `window`.
fn registered(window: isize, usage: u16) -> bool {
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
struct Silence(Arc<Shared>);

impl Drop for Silence {
    fn drop(&mut self) {
        self.0.release();
    }
}

fn run(shared: Arc<Shared>, ready: &mpsc::Sender<Result<isize>>) {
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

/// One raw event, if it is about a key or one of the buttons. A mouse sends mostly moves, which
/// end here.
fn read(handle: HRAWINPUT) -> Option<(Input, isize)> {
    // SAFETY: a zeroed RAWINPUT is a valid one to read into.
    let mut raw: RAWINPUT = unsafe { std::mem::zeroed() };
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: the buffer is the size given. Keyboard and mouse events, the only ones asked for,
    // fit in it.
    let read = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            (&raw mut raw).cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == u32::MAX || read == 0 {
        return None;
    }
    let device = raw.header.hDevice as isize;
    match raw.header.dwType {
        RIM_TYPEMOUSE => {
            // SAFETY: the type says which member of the union was filled in.
            let changed = unsafe { raw.data.mouse.Anonymous.Anonymous.usButtonFlags };
            (changed != 0).then(|| (Input::Buttons(changed.into()), device))
        }
        RIM_TYPEKEYBOARD => {
            // SAFETY: as above.
            let key = unsafe { raw.data.keyboard };
            let flags = u32::from(key.Flags);
            let extended = flags & RI_KEY_E0 != 0;
            // Part of a longer sequence, not a key.
            if key.VKey >= 0xff || (key.VKey == VK_SHIFT && extended) {
                return None;
            }
            Some((
                Input::Key {
                    vk: with_side(key.VKey, key.MakeCode, extended),
                    scan: key.MakeCode,
                    extended,
                    up: flags & RI_KEY_BREAK != 0,
                },
                device,
            ))
        }
        _ => None,
    }
}

/// Raw input gives the left and the right Shift, Ctrl and Alt one code; these are their own.
fn with_side(vk: u16, scan: u16, extended: bool) -> u16 {
    const RIGHT_SHIFT: u16 = 0x36;
    match vk {
        // The only right one without the mark of an extended key.
        VK_SHIFT if scan == RIGHT_SHIFT => VK_RSHIFT,
        VK_SHIFT => VK_LSHIFT,
        VK_CONTROL if extended => VK_RCONTROL,
        VK_CONTROL => VK_LCONTROL,
        VK_MENU if extended => VK_RMENU,
        VK_MENU => VK_LMENU,
        vk => vk,
    }
}

/// The code of Shift, Ctrl or Alt by itself, as [`with_side`] has them.
fn modifier_key(key: Code) -> Option<u16> {
    Some(match key {
        Code::ShiftLeft => VK_LSHIFT,
        Code::ShiftRight => VK_RSHIFT,
        Code::ControlLeft => VK_LCONTROL,
        Code::ControlRight => VK_RCONTROL,
        Code::AltLeft => VK_LMENU,
        Code::AltRight => VK_RMENU,
        _ => return None,
    })
}

/// The virtual key code Windows has for a key of the shortcut grammar: the same ones its hotkeys
/// are registered with, so a saved shortcut keeps meaning the same key.
pub fn virtual_key(key: Code, mods: Modifiers) -> Option<u16> {
    Some(match key {
        // With Ctrl held, this key says Break.
        Code::Pause if mods.contains(Modifiers::CONTROL) => VK_CANCEL,
        Code::KeyA => VK_A,
        Code::KeyB => VK_B,
        Code::KeyC => VK_C,
        Code::KeyD => VK_D,
        Code::KeyE => VK_E,
        Code::KeyF => VK_F,
        Code::KeyG => VK_G,
        Code::KeyH => VK_H,
        Code::KeyI => VK_I,
        Code::KeyJ => VK_J,
        Code::KeyK => VK_K,
        Code::KeyL => VK_L,
        Code::KeyM => VK_M,
        Code::KeyN => VK_N,
        Code::KeyO => VK_O,
        Code::KeyP => VK_P,
        Code::KeyQ => VK_Q,
        Code::KeyR => VK_R,
        Code::KeyS => VK_S,
        Code::KeyT => VK_T,
        Code::KeyU => VK_U,
        Code::KeyV => VK_V,
        Code::KeyW => VK_W,
        Code::KeyX => VK_X,
        Code::KeyY => VK_Y,
        Code::KeyZ => VK_Z,
        Code::Digit0 => VK_0,
        Code::Digit1 => VK_1,
        Code::Digit2 => VK_2,
        Code::Digit3 => VK_3,
        Code::Digit4 => VK_4,
        Code::Digit5 => VK_5,
        Code::Digit6 => VK_6,
        Code::Digit7 => VK_7,
        Code::Digit8 => VK_8,
        Code::Digit9 => VK_9,
        Code::Equal => VK_OEM_PLUS,
        Code::Comma => VK_OEM_COMMA,
        Code::Minus => VK_OEM_MINUS,
        Code::Period => VK_OEM_PERIOD,
        Code::Semicolon => VK_OEM_1,
        Code::Slash => VK_OEM_2,
        Code::Backquote => VK_OEM_3,
        Code::BracketLeft => VK_OEM_4,
        Code::Backslash => VK_OEM_5,
        Code::BracketRight => VK_OEM_6,
        Code::Quote => VK_OEM_7,
        Code::IntlBackslash | Code::IntlRo => VK_OEM_102,
        Code::IntlYen => VK_OEM_5,
        Code::Backspace => VK_BACK,
        Code::Tab => VK_TAB,
        Code::Space => VK_SPACE,
        Code::Enter => VK_RETURN,
        Code::CapsLock => VK_CAPITAL,
        Code::ContextMenu => VK_APPS,
        Code::Convert => VK_CONVERT,
        Code::KanaMode => VK_KANA,
        Code::NonConvert => VK_NONCONVERT,
        Code::Escape => VK_ESCAPE,
        Code::PageUp => VK_PRIOR,
        Code::PageDown => VK_NEXT,
        Code::End => VK_END,
        Code::Home => VK_HOME,
        Code::ArrowLeft => VK_LEFT,
        Code::ArrowUp => VK_UP,
        Code::ArrowRight => VK_RIGHT,
        Code::ArrowDown => VK_DOWN,
        Code::PrintScreen => VK_SNAPSHOT,
        Code::Insert => VK_INSERT,
        Code::Delete => VK_DELETE,
        Code::Help => VK_HELP,
        Code::F1 => VK_F1,
        Code::F2 => VK_F2,
        Code::F3 => VK_F3,
        Code::F4 => VK_F4,
        Code::F5 => VK_F5,
        Code::F6 => VK_F6,
        Code::F7 => VK_F7,
        Code::F8 => VK_F8,
        Code::F9 => VK_F9,
        Code::F10 => VK_F10,
        Code::F11 => VK_F11,
        Code::F12 => VK_F12,
        Code::F13 => VK_F13,
        Code::F14 => VK_F14,
        Code::F15 => VK_F15,
        Code::F16 => VK_F16,
        Code::F17 => VK_F17,
        Code::F18 => VK_F18,
        Code::F19 => VK_F19,
        Code::F20 => VK_F20,
        Code::F21 => VK_F21,
        Code::F22 => VK_F22,
        Code::F23 => VK_F23,
        Code::F24 => VK_F24,
        Code::NumLock => VK_NUMLOCK,
        Code::Numpad0 => VK_NUMPAD0,
        Code::Numpad1 => VK_NUMPAD1,
        Code::Numpad2 => VK_NUMPAD2,
        Code::Numpad3 => VK_NUMPAD3,
        Code::Numpad4 => VK_NUMPAD4,
        Code::Numpad5 => VK_NUMPAD5,
        Code::Numpad6 => VK_NUMPAD6,
        Code::Numpad7 => VK_NUMPAD7,
        Code::Numpad8 => VK_NUMPAD8,
        Code::Numpad9 => VK_NUMPAD9,
        Code::NumpadAdd => VK_ADD,
        Code::NumpadClear => VK_CLEAR,
        Code::NumpadComma => VK_SEPARATOR,
        Code::NumpadDecimal => VK_DECIMAL,
        Code::NumpadDivide => VK_DIVIDE,
        Code::NumpadEnter => VK_RETURN,
        Code::NumpadEqual => VK_OEM_NEC_EQUAL,
        Code::NumpadMultiply => VK_MULTIPLY,
        Code::NumpadSubtract => VK_SUBTRACT,
        Code::ScrollLock => VK_SCROLL,
        Code::BrowserBack => VK_BROWSER_BACK,
        Code::BrowserFavorites => VK_BROWSER_FAVORITES,
        Code::BrowserForward => VK_BROWSER_FORWARD,
        Code::BrowserHome => VK_BROWSER_HOME,
        Code::BrowserRefresh => VK_BROWSER_REFRESH,
        Code::BrowserSearch => VK_BROWSER_SEARCH,
        Code::BrowserStop => VK_BROWSER_STOP,
        Code::LaunchApp1 => VK_LAUNCH_APP1,
        Code::LaunchApp2 => VK_LAUNCH_APP2,
        Code::LaunchMail => VK_LAUNCH_MAIL,
        Code::MediaSelect => VK_LAUNCH_MEDIA_SELECT,
        Code::Sleep => VK_SLEEP,
        Code::AudioVolumeDown => VK_VOLUME_DOWN,
        Code::AudioVolumeUp => VK_VOLUME_UP,
        Code::AudioVolumeMute => VK_VOLUME_MUTE,
        Code::MediaPlay => VK_PLAY,
        Code::MediaPause => VK_PAUSE,
        Code::MediaPlayPause => VK_MEDIA_PLAY_PAUSE,
        Code::MediaStop => VK_MEDIA_STOP,
        Code::MediaTrackNext => VK_MEDIA_NEXT_TRACK,
        Code::MediaTrackPrevious => VK_MEDIA_PREV_TRACK,
        Code::Pause => VK_PAUSE,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::empty();

    fn trigger(shortcut: &str) -> Trigger {
        Trigger::parse(shortcut).unwrap()
    }

    fn watching(shortcut: &str, others: &[&str]) -> Watch {
        watching_for(trigger(shortcut), others)
    }

    fn watching_for(main: Trigger, others: &[&str]) -> Watch {
        let others: Vec<Trigger> = others.iter().map(|other| trigger(other)).collect();
        let mut watch = Watch::default();
        watch.listen(Want::new(main, &others));
        assert!(watch.want.is_some());
        watch
    }

    fn key(vk: u16, scan: u16, up: bool) -> Input {
        Input::Key {
            vk,
            scan,
            extended: false,
            up,
        }
    }

    const M: u16 = 0x32;

    #[test]
    fn more_modifiers_than_asked_for_do_not_cut_you_off() {
        let mut watch = watching("M", &["Ctrl+Shift+M"]);
        let shift = || Modifiers::SHIFT;
        assert_eq!(watch.input(key(VK_M, M, false), 1, shift), Some(true));
        // Held, it repeats; other keys come and go meanwhile.
        assert_eq!(watch.input(key(VK_M, M, false), 1, || NONE), None);
        assert_eq!(watch.input(key(VK_W, 0x11, false), 1, || NONE), None);
        assert_eq!(watch.input(key(VK_W, 0x11, true), 1, || NONE), None);
        assert_eq!(watch.input(key(VK_M, M, true), 1, || NONE), Some(false));
        assert_eq!(watch.input(key(VK_M, M, true), 1, || NONE), None);
        // The same key as part of mute's own shortcut mutes, and doesn't also talk.
        let mute = || Modifiers::CONTROL | Modifiers::SHIFT;
        assert_eq!(watch.input(key(VK_M, M, false), 1, mute), None);
    }

    #[test]
    fn its_own_modifiers_are_needed_to_start_and_not_to_go_on() {
        let mut watch = watching("Ctrl+Space", &[]);
        let space = |up| key(VK_SPACE, 0x39, up);
        assert_eq!(watch.input(space(false), 1, || Modifiers::SHIFT), None);
        let more = || Modifiers::CONTROL | Modifiers::SHIFT | Modifiers::ALT;
        assert_eq!(watch.input(space(false), 1, more), Some(true));
        // Ctrl let go first: the key itself decides.
        assert_eq!(watch.input(key(VK_CONTROL, 0x1d, true), 1, || NONE), None);
        assert_eq!(watch.input(space(true), 1, || NONE), Some(false));
    }

    #[test]
    fn a_number_pad_key_is_let_go_whatever_shift_calls_it() {
        let mut watch = watching("Numpad0", &[]);
        let pad = |vk, up| key(vk, 0x52, up);
        assert_eq!(watch.input(pad(VK_NUMPAD0, false), 1, || NONE), Some(true));
        assert_eq!(watch.input(pad(VK_INSERT, true), 1, || NONE), Some(false));
        // Pressed with Shift already held, as when running in a game.
        let shift = || Modifiers::SHIFT;
        assert_eq!(watch.input(pad(VK_INSERT, false), 1, shift), Some(true));
        assert_eq!(watch.input(pad(VK_NUMPAD0, true), 1, || NONE), Some(false));
        // The real Insert key is another one.
        let insert = Input::Key {
            vk: VK_INSERT,
            scan: 0x52,
            extended: true,
            up: false,
        };
        assert_eq!(watch.input(insert, 1, || NONE), None);
    }

    #[test]
    fn a_mouse_button_talks_and_a_release_wins_over_a_press_in_the_same_event() {
        let mut watch = watching("Mouse4", &["Ctrl+Mouse4"]);
        let shift = || Modifiers::SHIFT;
        let wheel = Input::Buttons(RI_MOUSE_WHEEL);
        assert_eq!(watch.input(wheel, 1, shift), None);
        let other = Input::Buttons(RI_MOUSE_BUTTON_5_DOWN | RI_MOUSE_MIDDLE_BUTTON_DOWN);
        assert_eq!(watch.input(other, 1, shift), None);
        // With another button in the same event.
        let down = Input::Buttons(RI_MOUSE_BUTTON_4_DOWN | RI_MOUSE_LEFT_BUTTON_UP);
        assert_eq!(watch.input(down, 1, shift), Some(true));
        let both = Input::Buttons(RI_MOUSE_BUTTON_4_DOWN | RI_MOUSE_BUTTON_4_UP);
        assert_eq!(watch.input(both, 1, shift), Some(false));
        assert_eq!(watch.input(both, 1, shift), None);
        // The same button as part of another shortcut doesn't also talk.
        assert_eq!(watch.input(down, 1, || Modifiers::CONTROL), None);
    }

    #[test]
    fn a_modifier_by_itself_talks_on_its_own_side_and_not_for_alt_gr() {
        let mut watch = watching_for(Trigger::Modifier(Code::ControlLeft), &["Ctrl+M"]);
        let ctrl = |extended, up| Input::Key {
            vk: with_side(VK_CONTROL, 0x1d, extended),
            scan: 0x1d,
            extended,
            up,
        };
        let held = || Modifiers::CONTROL;
        assert_eq!(watch.input(ctrl(true, false), 1, held), None, "the right");
        assert_eq!(watch.input(ctrl(false, false), 1, held), Some(true));
        // The other shortcuts go on working with it held.
        assert_eq!(watch.input(key(VK_M, M, false), 1, held), None);
        assert_eq!(watch.input(ctrl(true, true), 1, held), None);
        assert_eq!(watch.input(ctrl(false, true), 1, || NONE), Some(false));
        let alt_gr = || Modifiers::CONTROL | Modifiers::ALT | Modifiers::ALT_GRAPH;
        assert_eq!(watch.input(ctrl(false, false), 1, alt_gr), None);

        assert_eq!(with_side(VK_SHIFT, 0x2a, false), VK_LSHIFT);
        assert_eq!(with_side(VK_SHIFT, 0x36, false), VK_RSHIFT);
        assert_eq!(with_side(VK_MENU, 0x38, false), VK_LMENU);
        assert_eq!(with_side(VK_MENU, 0x38, true), VK_RMENU);
        assert_eq!(with_side(VK_M, M, false), VK_M);
        // No hotkey can be one, so another shortcut set to it by hand is never heard.
        assert_eq!(Main::of(trigger("ControlLeft")), None);
    }

    fn event(shortcut: &str, state: HotKeyState) -> GlobalHotKeyEvent {
        GlobalHotKeyEvent {
            id: trigger(shortcut).id(),
            state,
        }
    }

    #[test]
    fn a_shortcut_on_a_mouse_button_is_heard_like_one_on_a_key() {
        let pressed = |shortcut| event(shortcut, HotKeyState::Pressed);
        let released = |shortcut| event(shortcut, HotKeyState::Released);
        let mut keys = Keys::default();
        keys.listen(&[trigger("Mouse4"), trigger("Ctrl+Mouse4"), trigger("Mouse5")]);
        let down = Input::Buttons(RI_MOUSE_BUTTON_4_DOWN);
        let up = Input::Buttons(RI_MOUSE_BUTTON_4_UP);
        assert_eq!(keys.input(down, 1, || NONE), [pressed("Mouse4")]);
        assert_eq!(keys.input(down, 1, || NONE), [], "it is down already");
        let left = Input::Buttons(RI_MOUSE_LEFT_BUTTON_DOWN);
        assert_eq!(keys.input(left, 1, || NONE), []);
        assert_eq!(keys.input(up, 1, || NONE), [released("Mouse4")]);
        assert_eq!(keys.input(up, 1, || NONE), []);
        // AltGr is Ctrl and Alt, which neither of them has.
        let alt_gr = || Modifiers::CONTROL | Modifiers::ALT | Modifiers::ALT_GRAPH;
        assert_eq!(keys.input(down, 1, alt_gr), []);
        assert_eq!(keys.input(up, 1, || NONE), []);
        // Ctrl let go first doesn't end it.
        let ctrl = || Modifiers::CONTROL;
        assert_eq!(keys.input(down, 1, ctrl), [pressed("Ctrl+Mouse4")]);
        assert_eq!(keys.input(up, 1, || NONE), [released("Ctrl+Mouse4")]);
        // Two buttons at once, and a click so quick that one event has all of it.
        let two = Input::Buttons(RI_MOUSE_BUTTON_4_DOWN | RI_MOUSE_BUTTON_5_DOWN);
        let both = [pressed("Mouse4"), pressed("Mouse5")];
        assert_eq!(keys.input(two, 1, || NONE), both);
        assert_eq!(keys.input(up, 1, || NONE), [released("Mouse4")]);
        let click = Input::Buttons(RI_MOUSE_BUTTON_4_DOWN | RI_MOUSE_BUTTON_4_UP);
        let whole = [pressed("Mouse4"), released("Mouse4")];
        assert_eq!(keys.input(click, 1, || NONE), whole);
        // Unplugged, the mouse can't say it was let go.
        assert_eq!(keys.let_go(|down| down.device == 1), [released("Mouse5")]);
    }

    #[test]
    fn a_shortcut_is_heard_once_per_press_and_only_with_its_own_modifiers() {
        let (mute, deafen) = ("M", "Ctrl+M");
        let event = |shortcut, state| vec![event(shortcut, state)];
        let (pressed, released) = (HotKeyState::Pressed, HotKeyState::Released);
        let ctrl = || Modifiers::CONTROL;
        let mut keys = Keys::default();
        keys.listen(&[trigger(mute), trigger(deafen)]);
        let (down, up) = (key(VK_M, M, false), key(VK_M, M, true));
        assert_eq!(keys.input(down, 1, || NONE), event(mute, pressed));
        assert_eq!(keys.input(down, 1, || NONE), [], "it repeats");
        assert_eq!(keys.input(key(VK_W, 0x11, false), 1, || NONE), []);
        assert_eq!(keys.input(up, 1, || NONE), event(mute, released));
        // Ctrl let go first: neither a press of the other one nor the end of this one.
        assert_eq!(keys.input(down, 1, ctrl), event(deafen, pressed));
        assert_eq!(keys.input(down, 1, || NONE), []);
        assert_eq!(keys.input(up, 1, || NONE), event(deafen, released));
        // Shift is neither's, and letting go of it doesn't change what was pressed.
        assert_eq!(keys.input(down, 1, || Modifiers::SHIFT), []);
        assert_eq!(keys.input(down, 1, || NONE), []);
        assert_eq!(keys.input(up, 1, || NONE), []);
        // The release of a press that set off the hotkey itself.
        assert_eq!(keys.input(up, 1, || NONE), []);
        // No longer listened for while held.
        assert_eq!(keys.input(down, 1, || NONE), event(mute, pressed));
        assert_eq!(keys.listen(&[trigger(deafen)]), event(mute, released));
    }

    #[test]
    fn talking_ends_when_the_keyboard_goes_or_something_else_is_listened_for() {
        let mut watch = watching("F8", &[]);
        let f8 = key(VK_F8, 0x42, false);
        assert_eq!(watch.input(f8, 7, || NONE), Some(true));
        assert_eq!(watch.device_gone(8), None, "another one was unplugged");
        assert_eq!(watch.device_gone(7), Some(false));
        assert_eq!(watch.device_gone(7), None);
        // Windows didn't say where the key was, so any that goes may have been it.
        assert_eq!(watch.input(f8, 0, || NONE), Some(true));
        assert_eq!(watch.device_gone(8), Some(false));

        let talking = Arc::new(AtomicBool::new(false));
        let shared = Shared {
            watch: Mutex::new(watch),
            talking: talking.clone(),
            keys: Mutex::default(),
            heard: Arc::new(|_| {}),
        };
        shared.change(|watch| watch.input(f8, 7, || NONE));
        assert!(talking.load(Ordering::Acquire));
        shared.change(|watch| {
            watch.listen(None);
            Some(false)
        });
        assert!(!talking.load(Ordering::Acquire));
        assert_eq!(shared.watch().input(f8, 7, || NONE), None);
    }

    #[test]
    fn the_microphone_closes_when_the_thread_ends_for_any_reason() {
        let talking = Arc::new(AtomicBool::new(true));
        let let_go = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared {
            watch: Mutex::default(),
            talking: talking.clone(),
            keys: Mutex::default(),
            heard: Arc::new({
                let let_go = let_go.clone();
                move |event| {
                    let released = event.state == HotKeyState::Released;
                    let_go.store(released, Ordering::Release);
                }
            }),
        });
        // A key that whispers is held too.
        shared.shortcuts(|keys| {
            keys.listen(&[trigger("M")]);
            keys.input(key(VK_M, M, false), 1, || NONE)
        });
        assert!(!let_go.load(Ordering::Acquire));
        let ended = std::thread::spawn(move || {
            let _silence = Silence(shared);
            panic!("as a bug would");
        });
        assert!(ended.join().is_err());
        assert!(!talking.load(Ordering::Acquire));
        assert!(let_go.load(Ordering::Acquire));
    }

    #[test]
    fn every_key_that_can_be_recorded_has_a_code() {
        for shortcut in [
            "Ctrl+Shift+Space",
            "A",
            "7",
            "F13",
            "F24",
            "CapsLock",
            "Numpad5",
            "NumpadAdd",
            "Backquote",
            "IntlBackslash",
            "ArrowUp",
            "Insert",
            "Pause",
        ] {
            assert!(
                Want::new(trigger(shortcut), &[]).is_some(),
                "{shortcut} has no key code"
            );
        }
        // The Windows key, as recording writes it.
        let want = Want::new(trigger("Super+Pause"), &[]).unwrap();
        assert_eq!(want.mods, Modifiers::META);
        assert_eq!(want.main, Main::Key(VK_PAUSE));
    }

    /// Asks Windows for real, but presses nothing. One test, because raw input belongs to the
    /// whole process.
    #[test]
    fn only_the_kind_of_input_the_key_needs_is_asked_for_and_given_back() {
        const KEYBOARD: u16 = 6;
        const MOUSE: u16 = 2;
        let talking = Arc::new(AtomicBool::new(true));
        let listener = Listener::start(talking, Arc::new(|_| {})).unwrap();
        let window = listener.window;
        let heard = || (registered(window, KEYBOARD), registered(window, MOUSE));
        let want = |shortcut| Want::new(trigger(shortcut), &[]);
        if listener.listen(want("F24")).is_err() {
            // A session without a keyboard of its own, as some build machines have.
            return;
        }
        assert_eq!(heard(), (true, false));
        listener.listen(want("Mouse5")).unwrap();
        assert_eq!(heard(), (false, true));
        // Taken away behind its back, it is asked for again.
        listener.ask_for(false, false).unwrap();
        assert_eq!(heard(), (false, false));
        assert!(listener.check());
        assert_eq!(heard(), (false, true));
        listener.listen(None).unwrap();
        assert_eq!(heard(), (false, false));
        assert!(listener.check());
        assert_eq!(heard(), (false, false));
        // The other shortcuts need theirs whatever push-to-talk is on.
        listener.hear(&[trigger("F23")]).unwrap();
        assert_eq!(heard(), (true, false));
        listener.hear(&[trigger("Mouse4")]).unwrap();
        assert_eq!(heard(), (false, true));
        listener.listen(want("F24")).unwrap();
        assert_eq!(heard(), (true, true));
        listener.hear(&[]).unwrap();
        assert_eq!(heard(), (true, false));
        let alone = Want::new(Trigger::Modifier(Code::ShiftRight), &[]);
        listener.listen(alone).unwrap();
        assert_eq!(heard(), (true, false));
        drop(listener);
        assert_eq!(heard(), (false, false));
    }

    /// The whole way from a key press to the flag, with a key code no keyboard has and no
    /// program uses.
    #[test]
    #[ignore = "presses an unassigned key on this computer"]
    fn a_real_press_opens_the_microphone_and_its_release_closes_it() {
        const UNASSIGNED: u16 = 0xe8;
        let talking = Arc::new(AtomicBool::new(false));
        let listener = Listener::start(talking.clone(), Arc::new(|_| {})).unwrap();
        let want = Want {
            main: Main::Key(UNASSIGNED),
            mods: NONE,
            others: Vec::new(),
        };
        listener.listen(Some(want)).unwrap();
        let press = |up: bool| {
            // SAFETY: one zeroed keyboard event with its fields filled in.
            unsafe {
                let mut input: INPUT = std::mem::zeroed();
                input.r#type = INPUT_KEYBOARD;
                input.Anonymous.ki.wVk = UNASSIGNED;
                input.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
                assert_eq!(SendInput(1, &input, size_of::<INPUT>() as i32), 1);
            }
        };
        let within = |wanted: bool| {
            let start = Instant::now();
            while talking.load(Ordering::Acquire) != wanted {
                assert!(
                    start.elapsed() < Duration::from_secs(1),
                    "still {}",
                    !wanted
                );
                std::thread::yield_now();
            }
            start.elapsed()
        };
        for _ in 0..5 {
            press(false);
            let opened = within(true);
            // Long enough for the key to be looked at a few times.
            std::thread::sleep(Duration::from_millis(180));
            assert!(talking.load(Ordering::Acquire), "held, it stays open");
            press(true);
            println!("open after {opened:?}, closed after {:?}", within(false));
        }
        // Nothing more is heard once it stopped listening.
        listener.listen(None).unwrap();
        press(false);
        std::thread::sleep(Duration::from_millis(50));
        press(true);
        assert!(!talking.load(Ordering::Acquire));
    }
}
