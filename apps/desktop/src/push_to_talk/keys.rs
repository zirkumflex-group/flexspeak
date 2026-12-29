//! Keyboard keys as Windows reports them, and the shortcut key each one stands for.

use global_hotkey::hotkey::{Code, Modifiers};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTHEADER, RID_INPUT, RIM_TYPEKEYBOARD,
    RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::watching::Input;
use crate::shortcuts::{MouseButton, Trigger};

/// The key or button to hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Main {
    /// By its virtual key code. Shift, Ctrl and Alt have those that tell left from right.
    Key(u16),
    Button(MouseButton),
}

impl Main {
    /// What raw input calls it, and the modifiers it needs. `None` for a key Windows has no
    /// code for.
    pub(super) fn of(trigger: Trigger) -> Option<(Self, Modifiers)> {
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
    pub(super) fn held(self) -> bool {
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

pub(super) fn down(vk: u16) -> bool {
    // SAFETY: takes a key code and only reads the keyboard's state.
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

/// What is held on the keyboard. AltGr counts as the Ctrl and Alt it is to hotkeys, and is there
/// by its own name as well.
pub(super) fn held_mods() -> Modifiers {
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, down(VK_CONTROL));
    mods.set(Modifiers::SHIFT, down(VK_SHIFT));
    mods.set(Modifiers::ALT, down(VK_MENU));
    mods.set(Modifiers::META, down(VK_LWIN) || down(VK_RWIN));
    mods.set(Modifiers::ALT_GRAPH, down(VK_RMENU));
    mods
}

/// The modifiers a shortcut can have.
pub(super) fn plain_mods(mods: Modifiers) -> Modifiers {
    mods & (Modifiers::CONTROL | Modifiers::SHIFT | Modifiers::ALT | Modifiers::META)
}

/// The scan code of a number pad key, which it keeps while Shift or Num Lock renames it.
pub(super) fn number_pad(vk: u16) -> Option<u16> {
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

/// One raw event, if it is about a key or one of the buttons. A mouse sends mostly moves, which
/// end here.
pub(super) fn read(handle: HRAWINPUT) -> Option<(Input, isize)> {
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
pub(super) fn with_side(vk: u16, scan: u16, extended: bool) -> u16 {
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
