//! What is held down, out of what the keyboard and the mouse report.

use global_hotkey::hotkey::Modifiers;
use global_hotkey::{GlobalHotKeyEvent, HotKeyState};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::keys::{Main, number_pad, plain_mods};
use crate::shortcuts::{MouseButton, Trigger};

/// What to listen for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub(super) main: Main,
    /// Must be held as the key goes down. More than these may be.
    pub(super) mods: Modifiers,
    /// The other shortcuts, whose own combination of the same key isn't talking.
    pub(super) others: Vec<(Main, Modifiers)>,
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

/// What one raw event says about a key or button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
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
pub(super) struct Down {
    /// The physical key, whose release counts whatever name it then has: Shift renames the
    /// number pad's keys while they are held.
    pub(super) key: Option<(u16, bool)>,
    /// The keyboard or mouse it is on; 0 when Windows doesn't say.
    pub(super) device: isize,
}

/// Turns raw events into talking and not talking. Everything here is told to it, so it can be
/// tested without a keyboard.
#[derive(Default)]
pub(super) struct Watch {
    pub(super) want: Option<Want>,
    pub(super) down: Option<Down>,
}

impl Watch {
    /// Listens for something else from here on, and starts out not talking.
    pub(super) fn listen(&mut self, want: Option<Want>) {
        self.want = want;
        self.down = None;
    }

    /// The new state, if this event changed it. `mods` is asked only when it matters.
    pub(super) fn input(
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

    pub(super) fn release(&mut self) -> Option<bool> {
        self.down.take().map(|_| false)
    }

    /// A keyboard or mouse was unplugged. Its keys stay down as far as Windows is concerned.
    pub(super) fn device_gone(&mut self, device: isize) -> Option<bool> {
        match self.down {
            Some(down) if down.device == device || down.device == 0 => self.release(),
            _ => None,
        }
    }
}

/// Hears the shortcuts that are mouse buttons, and those that are hotkeys when the program in
/// front has turned hotkeys off.
#[derive(Default)]
pub(super) struct Keys {
    /// Each with the id of its [`Trigger`].
    pub(super) wanted: Vec<(Main, Modifiers, u32)>,
    pub(super) down: Vec<KeyDown>,
}

impl Keys {
    /// Listens for these from here on. Returns the shortcuts let go by that.
    pub(super) fn listen(&mut self, triggers: &[Trigger]) -> Vec<GlobalHotKeyEvent> {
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

    pub(super) fn input(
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
    pub(super) fn let_go(&mut self, gone: impl Fn(&KeyDown) -> bool) -> Vec<GlobalHotKeyEvent> {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct KeyDown {
    pub(super) main: Main,
    /// The physical key and what it is on, as in [`Down`].
    key: Option<(u16, bool)>,
    pub(super) device: isize,
    /// The shortcut it set off. None if its modifiers weren't held as it went down: repeating
    /// itself after one is let go doesn't make it a press.
    id: Option<u32>,
}
