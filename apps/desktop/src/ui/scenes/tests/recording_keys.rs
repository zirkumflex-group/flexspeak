//! Recording a shortcut, and what a key does while a button has the focus.

use super::*;

#[test]
fn pressing_change_records_the_next_key_combination() {
    use crate::shortcuts::Binding;
    let ctrl_shift = rune::Mods {
        ctrl: true,
        shift: true,
        ..rune::Mods::default()
    };
    let mut rt = runtime(settings_shortcuts, (900.0, 790.0));
    settle(&mut rt);
    let root = std::env::temp_dir().join(format!("flexspeak-record-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("settings.json");
    rt.state.settings_path = Some(path.clone());
    let before = rt.state.keybind_draft.clone();

    click(&mut rt, "change-Mute");
    assert!(
        rt.state.ui.key_capture.focused,
        "the recorder takes the keys"
    );
    rt.key(rune::KeyEvent {
        key: rune::Key::Text("j".into()),
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    assert_eq!(
        rt.state.keybind_draft.toggle_mute, "J",
        "a single key is enough"
    );
    assert!(
        rt.state.ui.key_capture.text.is_empty(),
        "keys aren't typed in"
    );

    click(&mut rt, "change-Mute");
    rt.key(rune::KeyEvent {
        key: rune::Key::Text("k".into()),
        mods: ctrl_shift,
    });
    settle(&mut rt);
    assert_eq!(rt.state.keybind_draft.toggle_mute, "Ctrl+Shift+K");
    assert!(rt.state.key_capture.is_none());
    let saved = crate::settings::load(&path).unwrap().unwrap();
    assert_eq!(
        saved.keybinds.toggle_mute, "Ctrl+Shift+K",
        "saved right away"
    );

    // A combination already in use is refused and the recorder keeps listening.
    click(&mut rt, "change-Deafen");
    rt.key(rune::KeyEvent {
        key: rune::Key::Text("k".into()),
        mods: ctrl_shift,
    });
    settle(&mut rt);
    assert_eq!(rt.state.keybind_draft.toggle_deafen, before.toggle_deafen);
    assert!(rt.state.key_capture.as_ref().unwrap().error.is_some());

    // Escape stops listening and leaves the shortcut alone, without closing Settings.
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    assert!(rt.state.key_capture.is_none());
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Shortcuts));
    assert_eq!(
        rt.state.keybind_draft.get(Binding::Deafen),
        before.toggle_deafen
    );

    // Only push-to-talk may be emptied.
    click(&mut rt, "change-PushToTalk");
    rt.key(rune::KeyEvent {
        key: rune::Key::Backspace,
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    assert!(rt.state.keybind_draft.push_to_talk.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn extra_modifiers_are_chosen_on_the_page_and_saved_with_the_shortcuts() {
    let mut rt = runtime(settings_shortcuts, (900.0, 790.0));
    settle(&mut rt);
    let root = std::env::temp_dir().join(format!("flexspeak-extra-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("settings.json");
    rt.state.settings_path = Some(path.clone());
    let saved = || crate::settings::load(&path).unwrap().unwrap().keybinds;

    // Pressed while a key is being recorded, it ends that instead of taking the keys back.
    click(&mut rt, "change-Mute");
    click(&mut rt, "extra-modifiers");
    assert!(rt.state.key_capture.is_none());
    assert!(rt.state.keybinds.extra_modifiers && saved().extra_modifiers);
    assert_eq!(saved().toggle_mute, "Ctrl+Shift+M");

    // Recording another key keeps the choice.
    click(&mut rt, "change-Mute");
    rt.key(rune::KeyEvent {
        key: rune::Key::Text("j".into()),
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    assert!(saved().extra_modifiers && saved().toggle_mute == "J");
    click(&mut rt, "extra-modifiers");
    assert!(!rt.state.keybinds.extra_modifiers && !saved().extra_modifiers);
    let _ = std::fs::remove_dir_all(root);
}

/// A dead key, `^` on a German keyboard, reaches the window only as a physical key: it types
/// nothing until the next letter.
#[test]
fn a_dead_key_is_recorded_and_shown_as_what_is_printed_on_it() {
    use crate::keyboard;
    use global_hotkey::hotkey::Code;
    use rune::{PhysicalInput, PhysicalKeyCode};
    let mut rt = runtime(settings_shortcuts, (900.0, 790.0));
    settle(&mut rt);
    let press = |rt: &mut Runtime<App>, key| {
        let input = PhysicalInput::Key {
            key,
            mods: rune::Mods::default(),
            pressed: true,
            repeat: false,
            text: None,
            consumed_mods: rune::Mods::default(),
        };
        rt.physical_key_input_with_modifier(input, None, None, None);
        settle(rt);
    };
    click(&mut rt, "change-Mute");
    press(&mut rt, PhysicalKeyCode::Backquote);
    let Some(key) = keyboard::key_at(Code::Backquote) else {
        // Not on this computer's keyboard.
        assert!(rt.state.key_capture.as_ref().unwrap().error.is_some());
        return;
    };
    assert!(rt.state.key_capture.is_none(), "it was heard");
    let saved = rt.state.keybind_draft.toggle_mute.clone();
    assert_eq!(saved, keyboard::name(key));
    // The push-to-talk hint and the buttons' tooltips call it what the row does.
    rt.state.keybinds.toggle_mute = saved.clone();
    let help = crate::ui::home::microphone_help(&rt.state);
    assert!(help.contains(&keyboard::label(&saved)), "{help}");
}

#[cfg(windows)]
#[test]
fn the_push_to_talk_key_only_talks_and_does_not_press_the_button_used_last() {
    let mut rt = runtime(settings_sounds, (1100.0, 1900.0));
    rt.hooks.on_key_capture = Some(crate::ui::keys::on_key_capture);
    // The server on screen may be on its way while another one hears you.
    let shown = add_session(&mut rt.state, "One", "one.example");
    let other = add_session(&mut rt.state, "Two", "two.example");
    rt.state.activate(Some(shown));
    rt.state.session_mut(other).unwrap().connected = true;
    rt.state.transmission.mode = crate::transmission::Mode::PushToTalk;
    rt.state.keybinds.push_to_talk = "Space".into();
    settle(&mut rt);
    scroll_into_view(&mut rt, "settings-body-Notifications", "message-notices");
    click(&mut rt, "message-notices");
    let chosen = rt.state.message_notices;
    let space = |rt: &mut Runtime<App>, mods| {
        rt.key(rune::KeyEvent {
            key: rune::Key::Text(" ".into()),
            mods,
        });
        settle(rt);
    };
    space(&mut rt, rune::Mods::default());
    space(
        &mut rt,
        rune::Mods {
            shift: true,
            ..Default::default()
        },
    );
    assert_eq!(rt.state.message_notices, chosen);
    // Any other key still works, and so does this one while it isn't for talking.
    rt.state.keybinds.push_to_talk = "Ctrl+Shift+Space".into();
    space(&mut rt, rune::Mods::default());
    assert_eq!(rt.state.message_notices, !chosen);
    rt.state.keybinds.push_to_talk = "Space".into();
    rt.state.transmission.mode = crate::transmission::Mode::VoiceActivation;
    space(&mut rt, rune::Mods::default());
    assert_eq!(rt.state.message_notices, chosen);
    // In a text field it types.
    rt.state.transmission.mode = crate::transmission::Mode::PushToTalk;
    key(&mut rt, rune::Key::Text("/".into()), false);
    assert!(rt.state.ui.settings_search.focused);
    key(&mut rt, rune::Key::Text("a".into()), false);
    space(&mut rt, rune::Mods::default());
    assert_eq!(rt.state.settings_query, "a ");
}

#[cfg(windows)]
#[test]
fn a_mouse_button_pressed_anywhere_becomes_the_shortcut_being_recorded() {
    use crate::shortcuts::Binding;
    use rune::PointerButton;
    fn setup_ptt(s: &mut App) {
        devices(s);
        s.transmission.mode = crate::transmission::Mode::PushToTalk;
        let _ = s.update(crate::Message::RecordShortcut(Binding::PushToTalk));
        s.sync_fields();
    }
    for scene in [setup_ptt, settings_audio_ptt_recording] {
        // On its row, and elsewhere: over Settings' sidebar, or beside setup's page.
        for at in [None, Some((150.0, 700.0))] {
            let mut rt = runtime(scene, (1100.0, 900.0));
            settle(&mut rt);
            let (x, y) = at.or_else(|| rt.find("cancel-recording")).expect("the row");
            rt.button_down(x, y, PointerButton::Back);
            rt.button_up(x, y, PointerButton::Back);
            settle(&mut rt);
            assert!(rt.state.key_capture.is_none(), "recorded at {x} {y}");
            assert_eq!(rt.state.keybind_draft.push_to_talk, "Mouse4");
        }
    }
    let mut rt = runtime(settings_shortcuts_recording, (1100.0, 900.0));
    settle(&mut rt);
    rt.button_down(500.0, 400.0, PointerButton::Back);
    settle(&mut rt);
    assert!(rt.state.key_capture.is_none());
    assert_eq!(rt.state.keybind_draft.toggle_deafen, "Mouse4");
}
