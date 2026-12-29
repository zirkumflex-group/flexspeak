use super::*;
use std::time::Instant;

use global_hotkey::HotKeyState;
use global_hotkey::hotkey::{Code, Modifiers};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

use super::keys::with_side;
use super::watching::Input;
use super::window::Silence;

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
