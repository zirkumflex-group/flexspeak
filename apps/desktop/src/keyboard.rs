//! Which key a shortcut's name means on the keyboard at hand.
//!
//! Shortcuts are saved by the names of a US keyboard's keys, such as `Backslash` or `Z`. On
//! Windows each of them stands for a virtual key code: that's what a hotkey is registered with
//! and what push-to-talk listens for. Which key has a code is up to the keyboard layout. On a
//! German one `Backslash` is the `^` key, while the `#` key, which sits where a US keyboard has
//! its backslash, is `Slash`; Y and Z are swapped. So a pressed key is named by the code Windows
//! gives it and not by where it sits, and people are shown what the key types.
//!
//! On macOS a hotkey is a position, so there the key's place on a US keyboard is the right name.
//! X11 goes by the character a key types, which isn't translated yet.

use global_hotkey::hotkey::{Code, HotKey};

/// The keys whose code the layout decides, in rows of consecutive scan codes, by what they are
/// on a US keyboard. The last four are the extra keys of European, Japanese and Brazilian ones.
const ROWS: [(u16, &[Code]); 8] = {
    use Code::*;
    [
        (
            0x02,
            &[
                Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0,
                Minus, Equal,
            ],
        ),
        (
            0x10,
            &[
                KeyQ,
                KeyW,
                KeyE,
                KeyR,
                KeyT,
                KeyY,
                KeyU,
                KeyI,
                KeyO,
                KeyP,
                BracketLeft,
                BracketRight,
            ],
        ),
        (
            0x1e,
            &[
                KeyA, KeyS, KeyD, KeyF, KeyG, KeyH, KeyJ, KeyK, KeyL, Semicolon, Quote, Backquote,
            ],
        ),
        (
            0x2b,
            &[
                Backslash, KeyZ, KeyX, KeyC, KeyV, KeyB, KeyN, KeyM, Comma, Period, Slash,
            ],
        ),
        (0x56, &[IntlBackslash]),
        (0x73, &[IntlRo]),
        (0x7d, &[IntlYen]),
        (0x7e, &[NumpadComma]),
    ]
};

fn scan_code(position: Code) -> Option<u16> {
    ROWS.iter().find_map(|(first, keys)| {
        let at = keys.iter().position(|key| *key == position)?;
        Some(first + at as u16)
    })
}

/// Whether the layout decides which key is at this position.
pub fn varies(position: Code) -> bool {
    scan_code(position).is_some()
}

/// The key a shortcut has to name to mean the one at this position, or `None` if it can't: a few
/// layouts have a key no shortcut has a name for, such as `!` on a French one.
pub fn key_at(position: Code) -> Option<Code> {
    match scan_code(position) {
        Some(scan) => key_with_scan_code(scan),
        None => Some(one_name(position)),
    }
}

/// The name for a key Windows' hotkeys don't tell from another: both Enter keys, and two that
/// Japanese keyboards have in other places. Older builds saved them under names of their own.
pub fn one_name(key: Code) -> Code {
    match key {
        Code::NumpadEnter if cfg!(windows) => Code::Enter,
        Code::IntlRo if cfg!(windows) => Code::IntlBackslash,
        Code::IntlYen if cfg!(windows) => Code::Backslash,
        key => key,
    }
}

/// The same by scan code, for the keys whose code the layout decides.
#[cfg(windows)]
pub fn key_with_scan_code(scan: u16) -> Option<Code> {
    windows::key(scan, windows::virtual_key_at)
}

#[cfg(not(windows))]
pub fn key_with_scan_code(scan: u16) -> Option<Code> {
    position(scan)
}

/// What sits there on a US keyboard.
fn position(scan: u16) -> Option<Code> {
    ROWS.iter().find_map(|(first, keys)| {
        let at = scan.checked_sub(*first)?;
        keys.get(usize::from(at)).copied()
    })
}

/// A key's name as shortcuts are written: `M` and `7` rather than `KeyM` and `Digit7`.
pub fn name(key: Code) -> String {
    let name = key.to_string();
    let short = name
        .strip_prefix("Key")
        .or_else(|| name.strip_prefix("Digit"))
        .filter(|rest| rest.len() == 1);
    short.unwrap_or(&name).to_owned()
}

/// What Shift, Ctrl and Alt are called where the left one and the right one are told apart.
pub fn modifier(key: Code) -> Option<&'static str> {
    Some(match key {
        Code::ShiftLeft => "Left Shift",
        Code::ShiftRight => "Right Shift",
        Code::ControlLeft => "Left Ctrl",
        Code::ControlRight => "Right Ctrl",
        Code::AltLeft => "Left Alt",
        Code::AltRight => "Right Alt",
        _ => return None,
    })
}

/// The same for a shortcut that is one of them by itself.
fn lone_modifier(shortcut: &str) -> Option<&'static str> {
    let key = shortcut.trim().parse::<HotKey>().ok()?;
    modifier(key.key).filter(|_| key.mods.is_empty())
}

/// A saved shortcut as people read it: `Ctrl+#` for `Ctrl+Slash` on a German keyboard.
pub fn label(shortcut: &str) -> String {
    let shortcut = shortcut.trim();
    if let Some(name) = lone_modifier(shortcut) {
        return name.to_owned();
    }
    #[cfg(windows)]
    if let Some(label) = windows::label(shortcut, windows::typed) {
        return label;
    }
    shortcut.to_owned()
}

/// The same within a sentence, where a lone character would be lost: “,” rather than a comma.
pub fn in_words(shortcut: &str) -> String {
    let label = label(shortcut);
    if label == shortcut.trim() || lone_modifier(shortcut).is_some() {
        label
    } else {
        format!("“{label}”")
    }
}

/// Drops the accent a dead key left waiting for the next letter, once the key has been recorded.
/// It would land in the next text typed here.
pub fn forget_accent() {
    #[cfg(windows)]
    windows::forget_accent();
}

/// What the layout says is passed in, so that any keyboard can be tested on every computer.
#[cfg(windows)]
mod windows {
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK_EX, MapVirtualKeyExW, ToUnicodeEx,
        VK_SPACE,
    };

    use crate::push_to_talk::virtual_key;

    /// The virtual key code of the key with this scan code, in this thread's layout: the one of
    /// the window, when the window's thread asks. 0 if it has none.
    pub fn virtual_key_at(scan: u16) -> u16 {
        // SAFETY: both only read the layout's tables.
        unsafe { MapVirtualKeyExW(scan.into(), MAPVK_VSC_TO_VK_EX, GetKeyboardLayout(0)) as u16 }
    }

    /// The character a key types in the same layout with nothing held, if it types one.
    pub fn typed(vk: u16) -> Option<char> {
        // SAFETY: as above.
        let typed = unsafe { MapVirtualKeyExW(vk.into(), MAPVK_VK_TO_CHAR, GetKeyboardLayout(0)) };
        // The highest bit marks a dead key, such as ^, which waits for the next letter.
        char::from_u32(typed & 0xffff).filter(|c| !c.is_control() && !c.is_whitespace())
    }

    /// Types a space nobody sees: the accent goes with it.
    pub fn forget_accent() {
        const SPACE_BAR: u32 = 0x39;
        let nothing_held = [0u8; 256];
        let mut typed = [0u16; 8];
        // SAFETY: the state has the 256 bytes asked for, and the length is the buffer's.
        unsafe {
            ToUnicodeEx(
                VK_SPACE.into(),
                SPACE_BAR,
                nothing_held.as_ptr(),
                typed.as_mut_ptr(),
                typed.len() as i32,
                0,
                GetKeyboardLayout(0),
            )
        };
    }

    pub fn key(scan: u16, virtual_key_at: impl Fn(u16) -> u16) -> Option<Code> {
        super::position(scan)?;
        let vk = virtual_key_at(scan);
        super::ROWS
            .iter()
            .flat_map(|(_, keys)| *keys)
            .copied()
            .find(|key| virtual_key(*key, Modifiers::empty()) == Some(vk))
    }

    /// `None` if the shortcut's own name is what people read: letters, digits and every key that
    /// types nothing are called the same on all keyboards.
    pub fn label(shortcut: &str, typed: impl Fn(u16) -> Option<char>) -> Option<String> {
        let key = shortcut.parse::<HotKey>().ok()?.key;
        if !super::varies(key) || super::name(key).len() == 1 {
            return None;
        }
        let typed = typed(virtual_key(key, Modifiers::empty())?)?;
        // As printed on the key. ß has no single capital.
        let mut capital = typed.to_uppercase();
        let printed = match (capital.next(), capital.next()) {
            (Some(capital), None) => capital,
            _ => typed,
        };
        let held = shortcut.rfind('+').map_or("", |plus| &shortcut[..=plus]);
        Some(format!("{held}{printed}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_the_layout_decides_has_its_own_place() {
        assert_eq!(scan_code(Code::Backslash), Some(0x2b));
        assert_eq!(scan_code(Code::Backquote), Some(0x29));
        assert_eq!(scan_code(Code::Slash), Some(0x35));
        assert_eq!(scan_code(Code::Digit0), Some(0x0b));
        for (first, keys) in ROWS {
            for (at, key) in keys.iter().enumerate() {
                assert_eq!(position(first + at as u16), Some(*key));
                assert_eq!(scan_code(*key), Some(first + at as u16), "{key} twice");
            }
        }
        // Between the rows are Enter, Shift and the like.
        for scan in [0x00, 0x01, 0x0e, 0x1c, 0x1d, 0x2a, 0x36, 0x39, 0xffff] {
            assert_eq!(position(scan), None);
        }
        assert!(!varies(Code::F8) && !varies(Code::Space) && !varies(Code::Numpad7));
        assert_eq!(key_at(Code::F8), Some(Code::F8));
        assert_eq!(name(Code::KeyM), "M");
        assert_eq!(name(Code::Digit7), "7");
        assert_eq!(name(Code::KanaMode), "KanaMode");
    }

    #[test]
    fn what_has_no_character_keeps_its_name() {
        for shortcut in ["Ctrl+Shift+M", "7", "F13", "Shift+Mouse4", "Nonsense", ""] {
            assert_eq!(label(shortcut), shortcut);
        }
        assert_eq!(label(" F8 "), "F8");
        assert_eq!(in_words(" Ctrl+F8 "), "Ctrl+F8");
    }

    #[test]
    fn a_modifier_by_itself_says_which_side_it_is_on() {
        assert_eq!(label("ControlLeft"), "Left Ctrl");
        assert_eq!(label("AltRight"), "Right Alt");
        assert_eq!(in_words(" ShiftRight "), "Right Shift", "no quotes needed");
        assert_eq!(label("Ctrl+M"), "Ctrl+M");
    }

    #[cfg(windows)]
    mod on_windows {
        use super::super::*;
        use crate::push_to_talk::virtual_key;
        use global_hotkey::hotkey::{HotKey, Modifiers};

        /// A German keyboard's punctuation, as Windows' own layout has it: the scan code, the
        /// virtual key code and what it types.
        const GERMAN: [(u16, u16, char); 12] = [
            (0x29, 0xdc, '^'),
            (0x0c, 0xdb, 'ß'),
            (0x0d, 0xdd, '´'),
            (0x1a, 0xba, 'ü'),
            (0x1b, 0xbb, '+'),
            (0x27, 0xc0, 'ö'),
            (0x28, 0xde, 'ä'),
            (0x2b, 0xbf, '#'),
            (0x56, 0xe2, '<'),
            (0x33, 0xbc, ','),
            (0x34, 0xbe, '.'),
            (0x35, 0xbd, '-'),
        ];

        fn german_code(scan: u16) -> u16 {
            let punctuation = GERMAN.iter().find(|(at, ..)| *at == scan);
            match (punctuation, position(scan)) {
                (Some((_, vk, _)), _) => *vk,
                (None, Some(Code::KeyY)) => u16::from(b'Z'),
                (None, Some(Code::KeyZ)) => u16::from(b'Y'),
                (None, Some(key)) => virtual_key(key, Modifiers::empty()).unwrap(),
                (None, None) => 0,
            }
        }

        fn german_char(vk: u16) -> Option<char> {
            let key = GERMAN.iter().find(|(_, code, _)| *code == vk);
            key.map(|(.., typed)| *typed)
        }

        /// The report this came from: `#` was recorded as `Backslash`, which Windows takes for
        /// the `^` key, so `#` did nothing and `^` muted.
        #[test]
        fn a_german_key_is_recorded_as_itself_and_shown_as_what_it_types() {
            let recorded = |scan| windows::key(scan, german_code).unwrap();
            let shown = |key| windows::label(&format!("Ctrl+{}", name(key)), german_char);

            let hash = recorded(scan_code(Code::Backslash).unwrap());
            assert_eq!(hash, Code::Slash);
            assert_eq!(shown(hash).as_deref(), Some("Ctrl+#"));
            let circumflex = recorded(scan_code(Code::Backquote).unwrap());
            assert_eq!(circumflex, Code::Backslash);
            assert_eq!(shown(circumflex).as_deref(), Some("Ctrl+^"));
            // Where a US keyboard has its Y is the key with a Z on it.
            assert_eq!(recorded(scan_code(Code::KeyY).unwrap()), Code::KeyZ);
            assert_eq!(recorded(scan_code(Code::KeyZ).unwrap()), Code::KeyY);

            for (scan, vk, typed) in GERMAN {
                let key = recorded(scan);
                assert_eq!(virtual_key(key, Modifiers::empty()), Some(vk), "{typed}");
                let printed = match typed {
                    'ß' => "ß".to_owned(),
                    typed => typed.to_uppercase().to_string(),
                };
                assert_eq!(shown(key), Some(format!("Ctrl+{printed}")));
            }
        }

        #[test]
        fn a_key_no_shortcut_has_a_name_for_is_not_taken_for_another() {
            // `!` on a French keyboard, and a position with no key at all.
            assert_eq!(windows::key(0x35, |_| 0xdf), None);
            assert_eq!(windows::key(0x35, |_| 0), None);
        }

        #[test]
        fn a_dead_key_leaves_no_accent_behind() {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, ToUnicodeEx};
            /// How many characters a key types now: less than 0 for a dead one.
            fn types(vk: u16, scan: u16) -> (i32, u16) {
                let mut typed = [0u16; 8];
                // SAFETY: as in `forget_accent`.
                let count = unsafe {
                    let layout = GetKeyboardLayout(0);
                    let out = typed.as_mut_ptr();
                    ToUnicodeEx(
                        vk.into(),
                        scan.into(),
                        [0u8; 256].as_ptr(),
                        out,
                        8,
                        0,
                        layout,
                    )
                };
                (count, typed[0])
            }
            let dead = (0x02..=0x35).map(|scan| (windows::virtual_key_at(scan), scan));
            for (vk, scan) in dead.filter(|(vk, _)| windows::typed(*vk).is_some()) {
                if types(vk, scan).0 >= 0 {
                    continue;
                }
                forget_accent();
                let (count, typed) = types(b'E'.into(), 0x12);
                assert_eq!((count, typed), (1, b'e'.into()), "after {scan:#x}");
            }
        }

        /// Whatever keyboard this computer has.
        #[test]
        fn the_key_recorded_is_the_one_windows_hears() {
            for (first, keys) in ROWS {
                for scan in (first..).take(keys.len()) {
                    let Some(key) = key_with_scan_code(scan) else {
                        continue;
                    };
                    assert_eq!(
                        virtual_key(key, Modifiers::empty()),
                        Some(windows::virtual_key_at(scan)),
                        "{key} for scan code {scan:#x}"
                    );
                    let saved = name(key).parse::<HotKey>().unwrap();
                    assert_eq!(saved.key, key, "it is read back as the same key");
                    assert!(!label(&name(key)).is_empty());
                }
            }
        }
    }
}
