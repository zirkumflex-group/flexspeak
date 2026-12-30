use super::*;

fn pressed(key: Key, mods: rune::Mods) -> KeyEvent {
    KeyEvent { key, mods }
}

#[test]
fn recording_names_the_physical_key_with_its_modifiers() {
    let ctrl_shift = rune::Mods {
        ctrl: true,
        shift: true,
        ..rune::Mods::default()
    };
    let shortcut = |key, physical, mods| record(&pressed(key, mods), Some(physical), false);
    assert_eq!(
        shortcut(Key::Text("f".into()), PhysicalKeyCode::KeyF, ctrl_shift),
        Recorded::Shortcut("Ctrl+Shift+F".into()),
    );
    // Shift+7 types "/" on a German layout; the shortcut is still the 7 key.
    assert_eq!(
        shortcut(Key::Text("/".into()), PhysicalKeyCode::Digit7, ctrl_shift),
        Recorded::Shortcut("Ctrl+Shift+7".into()),
    );
    let Recorded::Shortcut(spoken) =
        shortcut(Key::Text(" ".into()), PhysicalKeyCode::Space, ctrl_shift)
    else {
        panic!("Space is a key");
    };
    assert_eq!(spoken, "Ctrl+Shift+Space");
    assert!(spoken.parse::<HotKey>().is_ok());
}

#[test]
fn recording_takes_a_single_key_and_keeps_its_ways_out() {
    let plain = rune::Mods::default();
    let single = |key, physical| record(&pressed(key, plain), Some(physical), false);
    assert_eq!(
        single(Key::Text("f".into()), PhysicalKeyCode::KeyF),
        Recorded::Shortcut("F".into()),
    );
    assert_eq!(
        single(Key::Function(8), PhysicalKeyCode::F8),
        Recorded::Shortcut("F8".into()),
    );
    assert_eq!(
        single(Key::Text(" ".into()), PhysicalKeyCode::Space),
        Recorded::Shortcut("Space".into()),
    );
    for shortcut in ["F", "F8", "Space"] {
        assert!(shortcut.parse::<HotKey>().is_ok());
    }
    assert_eq!(
        single(Key::Escape, PhysicalKeyCode::Escape),
        Recorded::Cancel
    );
    assert_eq!(
        single(Key::Backspace, PhysicalKeyCode::Backspace),
        Recorded::Clear,
    );
}

fn down(key: PhysicalKeyCode) -> PhysicalInput {
    PhysicalInput::Key {
        key,
        mods: rune::Mods::default(),
        pressed: true,
        repeat: false,
        text: None,
        consumed_mods: rune::Mods::default(),
    }
}

#[test]
fn a_key_is_recorded_before_it_types_only_where_the_layout_decides_what_it_is() {
    // A dead key arrives this way alone.
    for key in [PhysicalKeyCode::Backquote, PhysicalKeyCode::Equal] {
        let recorded = record_physical(&down(key), false).unwrap();
        assert_ne!(recorded, Recorded::Ignored, "{key:?}");
        let same = record(
            &pressed(Key::Text("x".into()), rune::Mods::default()),
            Some(key),
            false,
        );
        assert_eq!(recorded, same, "both ways agree");
    }
    // Escape, Backspace and modifiers have a meaning of their own while recording.
    for key in [
        PhysicalKeyCode::Escape,
        PhysicalKeyCode::Backspace,
        PhysicalKeyCode::ShiftLeft,
        PhysicalKeyCode::AltRight,
        PhysicalKeyCode::Space,
        PhysicalKeyCode::F8,
    ] {
        assert_eq!(record_physical(&down(key), false), None, "{key:?}");
    }
    let mut release = down(PhysicalKeyCode::Backquote);
    if let PhysicalInput::Key { pressed, .. } = &mut release {
        *pressed = false;
    }
    assert_eq!(record_physical(&release, false), None);
    assert_eq!(record_physical(&PhysicalInput::FocusLost, false), None);
}

/// Older builds saved the number pad's Enter by a name of its own, and to Windows' hotkeys it
/// is the other one.
#[cfg(windows)]
#[test]
fn a_key_with_two_names_is_one_key() {
    let enter = pressed(Key::Enter, rune::Mods::default());
    let pad = Some(PhysicalKeyCode::NumpadEnter);
    let old = Keybinds {
        push_to_talk: "NumpadEnter".into(),
        ..Keybinds::default()
    };
    assert!(old.talks(&enter, pad, false), "it still only talks");
    let Recorded::Shortcut(again) = record(&enter, pad, false) else {
        panic!("Enter is a key");
    };
    let refused = old.with(Binding::Mute, again).parse().unwrap_err();
    assert!(refused.to_string().contains("different"), "{refused}");
    for (old, new) in [
        ("Ctrl+IntlRo", "Ctrl+IntlBackslash"),
        ("IntlYen", "Backslash"),
    ] {
        assert_eq!(Trigger::parse(old).unwrap(), Trigger::parse(new).unwrap());
    }
}

#[test]
fn a_key_no_hotkey_can_have_says_so() {
    let key = pressed(Key::Text("x".into()), rune::Mods::default());
    let lang = record(&key, Some(PhysicalKeyCode::Lang1), false);
    #[cfg(windows)]
    assert_eq!(lang, Recorded::Unusable);
    #[cfg(not(windows))]
    assert_ne!(lang, Recorded::Ignored);
}

/// AltGr+E types € on a German keyboard, and to Windows' hotkeys it is Ctrl+Alt+E. It was
/// recorded as a plain E.
#[cfg(windows)]
#[test]
fn alt_gr_is_recorded_as_the_ctrl_and_alt_windows_hears() {
    let plain = rune::Mods::default();
    let euro = pressed(Key::Text("€".into()), plain);
    let recorded = record(&euro, Some(PhysicalKeyCode::F8), true);
    assert_eq!(recorded, Recorded::Shortcut("Ctrl+Alt+F8".into()));
    assert_eq!(
        record_button(PointerButton::Back, plain, true),
        Recorded::Shortcut("Ctrl+Alt+Mouse4".into()),
    );
    // With AltGr held, Escape is no way out but a key like any other.
    let escape = pressed(Key::Escape, plain);
    assert_eq!(
        record(&escape, Some(PhysicalKeyCode::Escape), true),
        Recorded::Shortcut("Ctrl+Alt+Escape".into()),
    );
    let keys = Keybinds {
        push_to_talk: "Ctrl+Alt+F8".into(),
        ..Keybinds::default()
    };
    assert!(keys.talks(&euro, Some(PhysicalKeyCode::F8), true));
    assert!(!keys.talks(&euro, Some(PhysicalKeyCode::F8), false));
}

/// Presses every key whose meaning the layout decides, the way a keyboard does, and hears
/// each one as the shortcut recorded for it. All of them are taken as hotkeys first, so
/// nothing is typed anywhere, and it stops at the first that isn't heard.
#[cfg(windows)]
#[test]
#[ignore = "takes and presses most keys on this computer for about a second"]
fn every_key_sets_off_the_shortcut_recorded_for_it() {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, SendInput,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    };

    fn press(scan: u16, up: bool) {
        // SAFETY: one zeroed keyboard event with its fields filled in.
        unsafe {
            let mut input: INPUT = std::mem::zeroed();
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous.ki.wScan = scan;
            input.Anonymous.ki.dwFlags = KEYEVENTF_SCANCODE | if up { KEYEVENTF_KEYUP } else { 0 };
            assert_eq!(SendInput(1, &input, size_of::<INPUT>() as i32), 1);
        }
    }

    let (sender, heard) = std::sync::mpsc::channel();
    GlobalHotKeyEvent::set_event_handler(Some(move |event| {
        let _ = sender.send(event);
    }));
    let manager = GlobalHotKeyManager::new().unwrap();
    let keys: Vec<(u16, HotKey)> = (0x02..=0x56)
        .filter_map(|scan| Some((scan, keyboard::key_with_scan_code(scan)?)))
        .map(|(scan, key)| (scan, keyboard::name(key).parse().unwrap()))
        .collect();
    assert!(keys.len() > 40, "only {} keys", keys.len());
    for (_, key) in &keys {
        manager.register(*key).unwrap();
    }
    for (scan, key) in &keys {
        press(*scan, false);
        press(*scan, true);
        let start = Instant::now();
        let pressed = loop {
            // SAFETY: reads and dispatches this thread's own messages, where hotkeys arrive.
            unsafe {
                let mut message: MSG = std::mem::zeroed();
                while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&message);
                }
            }
            let mut presses = heard
                .try_iter()
                .filter(|event: &GlobalHotKeyEvent| event.state == HotKeyState::Pressed);
            if let Some(event) = presses.next() {
                break Some(event.id);
            }
            if start.elapsed() > Duration::from_millis(300) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(pressed, Some(key.id()), "{key} for scan code {scan:#x}");
    }
}

#[test]
fn a_mouse_button_is_recorded_saved_and_read_back_for_every_shortcut() {
    let shift = rune::Mods {
        shift: true,
        ..rune::Mods::default()
    };
    let plain = rune::Mods::default();
    for (button, mods, shortcut) in [
        (PointerButton::Middle, plain, "Mouse3"),
        (PointerButton::Back, plain, "Mouse4"),
        (PointerButton::Forward, shift, "Shift+Mouse5"),
    ] {
        let recorded = record_button(button, mods, false);
        assert_eq!(recorded, Recorded::Shortcut(shortcut.into()));
        let expected = if mods.shift {
            Modifiers::SHIFT
        } else {
            Modifiers::empty()
        };
        for binding in [Binding::Mute, Binding::Deafen, Binding::PushToTalk] {
            let keys = Keybinds::default().with(binding, shortcut.into());
            let read = keys.parse().unwrap();
            assert!(read.iter().any(|read| matches!(
                read,
                (on, Trigger::Mouse(_, mods)) if *on == binding && *mods == expected
            )));
            assert_eq!(hotkeys(&read).len(), 2, "never registered as a hotkey");
        }
        let mut whisper = whispering_on(shortcut);
        let read = Keybinds::default().parse_with(&whisper).unwrap();
        let list = Binding::Whisper(WhisperKey::List(0));
        assert!(matches!(read[3], (binding, Trigger::Mouse(..)) if binding == list));
        // One button is one shortcut's, as one key is.
        whisper.reply_key = shortcut.into();
        assert!(Keybinds::default().parse_with(&whisper).is_err());
    }
    // The buttons that work the window stay out of it.
    for button in [PointerButton::Primary, PointerButton::Secondary] {
        assert_eq!(record_button(button, plain, false), Recorded::Ignored);
    }
    for broken in ["Mouse1", "Mouse6", "Nonsense+Mouse4", "+Mouse4"] {
        assert!(Trigger::parse(broken).is_err(), "{broken}");
    }
}

/// The settings with one whisper list on this key.
fn whispering_on(key: &str) -> crate::whisper::Settings {
    let mut list = crate::whisper::List::new("list".into(), "Officers".into());
    list.key = key.into();
    crate::whisper::Settings {
        lists: vec![list],
        ..Default::default()
    }
}

#[test]
fn mouse_buttons_have_ids_no_hotkey_has() {
    let mut ids = Vec::new();
    for shortcut in ["Mouse3", "Mouse4", "Mouse5", "Shift+Mouse4", "M", "Shift+M"] {
        ids.push(trigger(shortcut).id());
    }
    for (at, id) in ids.iter().enumerate() {
        assert!(!ids[..at].contains(id));
    }
    assert_eq!(trigger("Shift+M").id(), hotkey("Shift+M").id());
    // Far from the number of any key.
    assert!((Code::F35 as u32) < 0xff00);
}

/// Only push-to-talk is ever set to one. Written into the file for another by hand, it stays
/// what it was: a hotkey the system doesn't have, and no reason to refuse the file.
#[test]
fn a_modifier_by_itself_is_push_to_talks_alone() {
    for (saved, key) in [
        ("ControlLeft", Code::ControlLeft),
        ("ShiftRight", Code::ShiftRight),
        ("AltRight", Code::AltRight),
    ] {
        let keys = Keybinds::default().with(Binding::PushToTalk, saved.into());
        let read = keys.parse().unwrap();
        assert_eq!(read[2], (Binding::PushToTalk, Trigger::Modifier(key)));
        assert_eq!(hotkeys(&read).len(), 2, "never registered as a hotkey");
        assert_eq!(
            with_extra_modifiers(vec![read[2]]),
            [read[2]],
            "it is no combination"
        );
        let mute = Keybinds::default().with(Binding::Mute, saved.into());
        let read = mute.parse().unwrap();
        assert!(matches!(read[0], (Binding::Mute, Trigger::Key(_))));
    }
    let with_shift = Keybinds::default().with(Binding::PushToTalk, "Shift+ControlLeft".into());
    assert!(matches!(
        with_shift.parse().unwrap()[2],
        (_, Trigger::Key(_))
    ));
}

fn key_input(key: PhysicalKeyCode, mods: rune::Mods, pressed: bool) -> PhysicalInput {
    PhysicalInput::Key {
        key,
        mods,
        pressed,
        repeat: false,
        text: None,
        consumed_mods: rune::Mods::default(),
    }
}

#[test]
fn a_modifier_let_go_by_itself_is_recorded_where_it_can_be_the_shortcut() {
    use PhysicalKeyCode::*;
    let none = rune::Mods::default();
    let ctrl = rune::Mods { ctrl: true, ..none };
    let ctrl_shift = rune::Mods {
        shift: true,
        ..ctrl
    };
    let mut held = Held::default();
    let went = Some(Recorded::Ignored);
    assert_eq!(held.shown(), None);
    // The modifiers are news before the key is.
    assert_eq!(
        held.follow(&PhysicalInput::Modifiers(ctrl), false, true),
        went
    );
    let down = key_input(ControlRight, ctrl, true);
    assert_eq!(held.follow(&down, false, true), went);
    assert_eq!(held.shown().as_deref(), Some("Right Ctrl"));
    assert_eq!(
        held.follow(&PhysicalInput::Modifiers(none), false, true),
        went
    );
    let up = key_input(ControlRight, none, false);
    assert_eq!(
        held.follow(&up, false, true),
        Some(Recorded::Shortcut("ControlRight".into()))
    );
    assert_eq!(held.shown(), None);

    // For the other shortcuts a key is still missing.
    assert_eq!(held.follow(&down, false, false), went);
    assert_eq!(held.shown().as_deref(), Some("Ctrl + …"));
    assert_eq!(held.follow(&up, false, false), went);

    // Two of them are the start of a combination, whichever is let go first.
    held.follow(&down, false, true);
    held.follow(&key_input(ShiftLeft, ctrl_shift, true), false, true);
    assert_eq!(held.shown().as_deref(), Some("Ctrl + Shift + …"));
    held.follow(&key_input(ShiftLeft, ctrl, false), false, true);
    assert_eq!(held.follow(&up, false, true), went);

    // So is one with a key or a button pressed along with it, which is recorded elsewhere.
    held.follow(&down, false, true);
    let key = key_input(KeyM, ctrl, true);
    assert_eq!(held.follow(&key, false, true), None, "left to `record`");
    assert_eq!(held.follow(&up, false, true), went);
    held.follow(&down, false, true);
    held.used();
    assert_eq!(held.follow(&up, false, true), went);
    assert_eq!(held.follow(&PhysicalInput::FocusLost, false, true), None);
    assert_eq!(held.shown(), None);
}

/// AltGr is one key and two modifiers, and Windows sometimes shows its Ctrl as a key as well.
#[cfg(windows)]
#[test]
fn alt_gr_by_itself_is_the_right_alt() {
    use PhysicalKeyCode::*;
    let none = rune::Mods::default();
    let ctrl = rune::Mods { ctrl: true, ..none };
    let mut held = Held::default();
    held.follow(&key_input(ControlLeft, ctrl, true), false, true);
    held.follow(&key_input(AltRight, none, true), true, true);
    assert_eq!(held.shown().as_deref(), Some("Right Alt"));
    held.follow(&key_input(ControlLeft, none, false), true, true);
    assert_eq!(
        held.follow(&key_input(AltRight, none, false), false, true),
        Some(Recorded::Shortcut("AltRight".into()))
    );
    held.follow(&key_input(AltRight, none, true), true, false);
    assert_eq!(held.shown().as_deref(), Some("Ctrl + Alt + …"));
}

#[test]
fn rejects_invalid_or_equivalent_shortcuts() {
    assert!(Keybinds::default().parse().is_ok());
    assert!(
        Keybinds {
            push_to_talk: "Ctrl+Shift+M".into(),
            ..Keybinds::default()
        }
        .parse()
        .is_err()
    );
    let old: Keybinds =
        serde_json::from_str(r#"{"toggle_mute":"Ctrl+Shift+Space","toggle_deafen":"F9"}"#).unwrap();
    assert!(old.push_to_talk.is_empty());
    assert_eq!(old.parse().unwrap().len(), 2);
    assert!(
        Keybinds {
            toggle_mute: "Ctrl++M".into(),
            ..Keybinds::default()
        }
        .parse()
        .is_err()
    );
    assert!(
        Keybinds {
            toggle_deafen: "Shift+Control+KeyM".into(),
            ..Keybinds::default()
        }
        .parse()
        .is_err()
    );
    assert!(
        Keybinds {
            toggle_mute: "F8".into(),
            toggle_deafen: "F9".into(),
            ..Keybinds::default()
        }
        .parse()
        .is_ok()
    );
    // Any shortcut may be left empty.
    let cleared = Keybinds {
        toggle_mute: String::new(),
        ..Keybinds::default()
    }
    .parse()
    .unwrap();
    assert_eq!(
        cleared
            .iter()
            .map(|(binding, _)| *binding)
            .collect::<Vec<_>>(),
        [Binding::Deafen, Binding::PushToTalk]
    );
}

fn hotkey(shortcut: &str) -> HotKey {
    shortcut.parse().unwrap()
}

fn trigger(shortcut: &str) -> Trigger {
    Trigger::parse(shortcut).unwrap()
}

/// Keys for mute, deafen and push-to-talk, in that order.
fn bound(keys: &[&str]) -> Vec<(Binding, Trigger)> {
    [Binding::Mute, Binding::Deafen, Binding::PushToTalk]
        .into_iter()
        .zip(keys.iter().map(|key| trigger(key)))
        .collect()
}

fn event(shortcut: &str, state: HotKeyState) -> GlobalHotKeyEvent {
    let id = trigger(shortcut).id();
    GlobalHotKeyEvent { id, state }
}

#[test]
fn a_held_key_toggles_once_and_unrelated_keys_are_ignored() {
    let mut edges = Edges::default();
    edges.bind(bound(&["F8", "F9", "F10"]));
    assert_eq!(
        edges.event(event("F8", HotKeyState::Pressed)),
        Some(Action::Mute)
    );
    #[cfg(not(windows))]
    for _ in 0..20 {
        assert_eq!(edges.event(event("F8", HotKeyState::Pressed)), None);
    }
    assert_eq!(edges.event(event("F12", HotKeyState::Pressed)), None);
    assert_eq!(edges.event(event("F8", HotKeyState::Released)), None);
    assert_eq!(
        edges.event(event("F8", HotKeyState::Pressed)),
        Some(Action::Mute)
    );
    assert_eq!(
        edges.event(event("F9", HotKeyState::Pressed)),
        Some(Action::Deafen)
    );
    edges.bind(bound(&["F9", "F8", "F10"]));
    #[cfg(not(windows))]
    assert_eq!(edges.event(event("F8", HotKeyState::Pressed)), None);
    assert_eq!(edges.event(event("F8", HotKeyState::Released)), None);
    assert_eq!(
        edges.event(event("F8", HotKeyState::Pressed)),
        Some(Action::Deafen)
    );
}

#[test]
fn push_to_talk_emits_both_edges_without_repeated_releases() {
    let mut edges = Edges::default();
    edges.bind(bound(&["F8", "F9", "F10"]));
    let event = |state| event("F10", state);
    assert_eq!(edges.event(event(HotKeyState::Released)), None);
    assert_eq!(
        edges.event(event(HotKeyState::Pressed)),
        Some(Action::PushToTalk(true))
    );
    #[cfg(not(windows))]
    assert_eq!(edges.event(event(HotKeyState::Pressed)), None);
    assert_eq!(
        edges.event(event(HotKeyState::Released)),
        Some(Action::PushToTalk(false))
    );
    assert_eq!(edges.event(event(HotKeyState::Released)), None);
    assert_eq!(
        edges.event(event(HotKeyState::Pressed)),
        Some(Action::PushToTalk(true))
    );
    edges.bind(bound(&["F8", "F9"]));
    assert_eq!(edges.event(event(HotKeyState::Released)), None);
}

#[test]
fn letting_go_of_shift_while_the_key_repeats_is_not_a_second_press() {
    let mut edges = Edges::default();
    edges.bind(with_extra_modifiers(bound(&["Slash", "F9", "Ctrl+F10"])));
    let press = |key| event(key, HotKeyState::Pressed);
    let release = |key| event(key, HotKeyState::Released);
    assert_eq!(edges.event(press("Shift+Slash")), Some(Action::Mute));
    assert_eq!(edges.event(press("Slash")), None, "muted once");
    // Another key is another press, whatever is held.
    assert_eq!(edges.event(press("Shift+F9")), Some(Action::Deafen));
    assert_eq!(edges.event(release("Shift+Slash")), None);
    assert_eq!(edges.event(release("Slash")), None);
    assert_eq!(edges.event(press("Slash")), Some(Action::Mute));
    // Held keys go on until the key itself is let go.
    let talk = |on| Some(Action::PushToTalk(on));
    assert_eq!(edges.event(press("Ctrl+Shift+F10")), talk(true));
    assert_eq!(edges.event(press("Ctrl+F10")), None);
    assert_eq!(edges.event(release("Ctrl+Shift+F10")), talk(false));
    assert_eq!(edges.event(release("Ctrl+F10")), None);
}

#[cfg(windows)]
#[test]
fn a_mouse_button_sets_off_whatever_it_is_set_to() {
    let press = |key| event(key, HotKeyState::Pressed);
    let release = |key| event(key, HotKeyState::Released);
    let list = WhisperKey::List(0);
    let mut keys = bound(&["Mouse4", "Ctrl+Mouse4"]);
    keys.push((Binding::Whisper(list), trigger("Mouse5")));
    let mut edges = Edges::default();
    edges.bind(with_extra_modifiers(keys));
    assert_eq!(edges.heard(press("Mouse4")), Some(Action::Mute));
    assert_eq!(edges.heard(press("Mouse4")), None);
    assert_eq!(edges.heard(release("Mouse4")), None);
    // Shift held for something else, as extra modifiers allow.
    assert_eq!(edges.heard(press("Shift+Mouse4")), Some(Action::Mute));
    assert_eq!(edges.heard(release("Shift+Mouse4")), None);
    assert_eq!(edges.heard(press("Ctrl+Mouse4")), Some(Action::Deafen));
    assert_eq!(edges.heard(release("Ctrl+Mouse4")), None);
    let whisper = |on| Some(Action::Whisper(list, on));
    assert_eq!(edges.heard(press("Mouse5")), whisper(true));
    assert_eq!(edges.heard(release("Mouse5")), whisper(false));
}

/// The whole way from a press to the action, as Windows has it: Shift held, the key repeating
/// as it does when held, and Shift let go first.
#[cfg(windows)]
#[test]
#[ignore = "takes and presses F22 on this computer"]
fn a_real_press_with_shift_held_mutes_once() {
    use std::time::Duration;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, SendInput, VK_F22, VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    };

    let press = |vk: u16, up: bool| {
        // SAFETY: one zeroed keyboard event with its fields filled in.
        unsafe {
            let mut input: INPUT = std::mem::zeroed();
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous.ki.wVk = vk;
            input.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
            assert_eq!(SendInput(1, &input, size_of::<INPUT>() as i32), 1);
        }
    };
    let (mut shortcuts, mut heard) = Shortcuts::new(Arc::default(), Arc::default());
    let mut actions = || {
        for _ in 0..60 {
            // SAFETY: reads and dispatches this thread's own messages, where hotkeys arrive.
            unsafe {
                let mut message: MSG = std::mem::zeroed();
                while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        std::iter::from_fn(|| heard.try_recv().ok()).collect::<Vec<_>>()
    };
    let mut keys = Keybinds {
        toggle_mute: "F22".into(),
        toggle_deafen: String::new(),
        push_to_talk: String::new(),
        toggle_drawing: String::new(),
        extra_modifiers: true,
    };
    let whisper = crate::whisper::Settings::default();
    shortcuts.configure(&keys, &whisper).unwrap();
    assert!(shortcuts.taken.is_empty(), "another app uses F22");
    for _ in 0..3 {
        press(VK_SHIFT, false);
        press(VK_F22, false);
        press(VK_F22, false);
        assert_eq!(actions(), [Action::Mute]);
        press(VK_SHIFT, true);
        press(VK_F22, false);
        press(VK_F22, false);
        assert_eq!(actions(), [], "still the same press");
        press(VK_F22, true);
        assert_eq!(actions(), []);
    }
    press(VK_F22, false);
    press(VK_F22, true);
    assert_eq!(actions(), [Action::Mute], "without Shift as before");
    // Off again, only the key by itself is left. Shift+F22 isn't pressed then, as it would
    // reach the window in front.
    keys.extra_modifiers = false;
    shortcuts.configure(&keys, &whisper).unwrap();
    assert_eq!(shortcuts.watched, [(Binding::Mute, trigger("F22"))]);
    press(VK_F22, false);
    press(VK_F22, true);
    assert_eq!(actions(), [Action::Mute]);
}

/// Push-to-talk is heard with any modifiers on Windows, so a mute shortcut on the same key
/// leaves it those with its own in them, but only while it is how you talk.
#[cfg(windows)]
#[test]
fn extra_modifiers_leave_push_to_talk_its_combinations_while_it_is_used() {
    let keys = Keybinds {
        toggle_mute: "F21".into(),
        toggle_deafen: String::new(),
        push_to_talk: "Shift+F21".into(),
        toggle_drawing: String::new(),
        extra_modifiers: true,
    };
    let bindings = keys.parse().unwrap();
    let (mut shortcuts, _heard) = Shortcuts::new(Arc::default(), Arc::default());
    shortcuts.extra_modifiers = true;
    let mutes = |shortcuts: &Shortcuts, key| {
        let keys = shortcuts.combinations(&bindings);
        keys.contains(&(Binding::Mute, trigger(key)))
    };
    assert!(mutes(&shortcuts, "Shift+F21"));
    shortcuts.ptt_used = true;
    assert!(!mutes(&shortcuts, "Shift+F21"));
    assert!(!mutes(&shortcuts, "Ctrl+Shift+F21"));
    assert!(mutes(&shortcuts, "Ctrl+F21"));
}

/// Another app that holds one of the extra combinations doesn't make the shortcut a taken one.
#[test]
fn only_the_shortcut_as_it_was_set_can_be_in_use_by_another_app() {
    let (mut shortcuts, _heard) = Shortcuts::new(Arc::default(), Arc::default());
    let set = bound(&["F8", "F9"]);
    shortcuts.bindings = set.clone();
    shortcuts.watched = with_extra_modifiers(set);
    shortcuts.taken = vec![hotkey("Shift+F8")];
    assert_eq!(shortcuts.taken(), []);
    shortcuts.taken.push(hotkey("F9"));
    assert_eq!(shortcuts.taken(), [Binding::Deafen]);
}

#[test]
fn extra_modifiers_leave_every_combination_that_was_set_to_its_own_action() {
    let whose = |keys: &[&str], shortcut: &str| {
        let all = with_extra_modifiers(bound(keys));
        let found: Vec<Binding> = all
            .iter()
            .filter(|(_, key)| *key == trigger(shortcut))
            .map(|(binding, _)| *binding)
            .collect();
        assert!(found.len() < 2, "{shortcut} is registered twice");
        found.first().copied()
    };
    let one = ["Slash"];
    for shortcut in ["Slash", "Shift+Slash", "Ctrl+Slash", "Ctrl+Alt+Shift+Slash"] {
        assert_eq!(whose(&one, shortcut), Some(Binding::Mute), "{shortcut}");
    }
    for system in ["Super+Slash", "Super+Shift+Slash"] {
        assert_eq!(whose(&one, system), None, "{system}");
    }
    // Its own modifiers are still needed.
    let default = ["Ctrl+Shift+M"];
    assert_eq!(whose(&default, "Shift+M"), None);
    assert_eq!(whose(&default, "Ctrl+Alt+Shift+M"), Some(Binding::Mute));
    // The same key twice: the closer one gets what neither was set to.
    let both = ["M", "Ctrl+M"];
    assert_eq!(whose(&both, "Ctrl+M"), Some(Binding::Deafen));
    assert_eq!(whose(&both, "Ctrl+Shift+M"), Some(Binding::Deafen));
    assert_eq!(whose(&both, "Shift+M"), Some(Binding::Mute));
    // Alt+F4 closes windows, unless it was asked for.
    assert_eq!(whose(&["F4"], "Shift+F4"), Some(Binding::Mute));
    assert_eq!(whose(&["F4"], "Alt+F4"), None);
    assert_eq!(whose(&["Alt+F4"], "Alt+F4"), Some(Binding::Mute));
    assert_eq!(whose(&["Alt+F4"], "Alt+Shift+F4"), Some(Binding::Mute));
}

#[test]
fn extra_modifiers_are_off_and_unwritten_until_chosen() {
    let plain = serde_json::to_string(&Keybinds::default()).unwrap();
    // A build from before it refuses a file that names it.
    assert!(!plain.contains("extra_modifiers"), "{plain}");
    let chosen = Keybinds {
        extra_modifiers: true,
        ..Keybinds::default()
    };
    let written = serde_json::to_string(&chosen).unwrap();
    assert_eq!(serde_json::from_str::<Keybinds>(&written).unwrap(), chosen);
    assert!(chosen.trimmed().extra_modifiers);
}
