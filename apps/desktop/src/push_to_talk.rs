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

mod keys;
mod watching;
mod window;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use global_hotkey::GlobalHotKeyEvent;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::{
    RAWINPUTDEVICE, RIDEV_DEVNOTIFY, RIDEV_INPUTSINK, RIDEV_REMOVE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::shortcuts::Trigger;

use keys::Main;
pub use keys::virtual_key;
pub use watching::Want;
use watching::{Keys, Watch};
use window::{registered, run};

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

#[cfg(test)]
mod tests;
