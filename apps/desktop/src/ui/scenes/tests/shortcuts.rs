//! Recording shortcuts, the cards about them, and the Whisper page with its dialogs.

use super::*;
use crate::shortcuts::Binding;

const LARGE: (f32, f32) = (1100.0, 900.0);

/// Whether these words stand somewhere in the window.
fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.text)
        .any(|text| text.contains(words))
}

/// Presses a modifier or lets go of it, as Windows reports one: first what is held, then the key.
#[cfg(windows)]
fn modifier(rt: &mut Runtime<App>, key: rune::PhysicalKeyCode, mods: rune::Mods, pressed: bool) {
    use rune::PhysicalInput;
    let input = PhysicalInput::Key {
        key,
        mods,
        pressed,
        repeat: false,
        text: None,
        consumed_mods: rune::Mods::default(),
    };
    for input in [PhysicalInput::Modifiers(mods), input] {
        rt.physical_key_input_with_modifier(input, None, None, None);
    }
    settle(rt);
}

#[cfg(windows)]
#[test]
fn a_modifier_by_itself_is_push_to_talks_and_only_the_start_of_the_others() {
    use rune::PhysicalKeyCode::ControlLeft;
    let none = rune::Mods::default();
    let ctrl = rune::Mods { ctrl: true, ..none };
    let held = |rt: &Runtime<App>| rt.state.key_capture.as_ref()?.held.shown();
    let mut rt = runtime(settings_shortcuts, LARGE);
    rt.state.settings_path = None;
    settle(&mut rt);
    click(&mut rt, "change-Mute");
    modifier(&mut rt, ControlLeft, ctrl, true);
    assert_eq!(held(&rt).as_deref(), Some("Ctrl + …"), "a key is missing");
    modifier(&mut rt, ControlLeft, none, false);
    assert_eq!(held(&rt), None);
    assert!(rt.state.key_capture.is_some(), "it still listens");

    click(&mut rt, "cancel-recording");
    click(&mut rt, "change-PushToTalk");
    modifier(&mut rt, ControlLeft, ctrl, true);
    assert_eq!(held(&rt).as_deref(), Some("Left Ctrl"));
    modifier(&mut rt, ControlLeft, none, false);
    assert!(rt.state.key_capture.is_none());
    assert_eq!(rt.state.keybind_draft.push_to_talk, "ControlLeft");
    assert!(says(&rt, "Left Ctrl"), "on its row");
}

#[cfg(windows)]
#[test]
fn a_mouse_button_pressed_over_the_list_editor_becomes_the_lists_key() {
    let mut rt = runtime(settings_whisper_edit_many, LARGE);
    settle(&mut rt);
    let change = format!(
        "change-{:?}",
        Binding::Whisper(WhisperKey::List(crate::whisper_app::EDITOR))
    );
    click(&mut rt, &change);
    let (x, y) = rt.find("whisper-entries").expect("its people");
    rt.button_down(x, y, rune::PointerButton::Forward);
    rt.button_up(x, y, rune::PointerButton::Forward);
    settle(&mut rt);
    assert!(rt.state.key_capture.is_none());
    let editor = rt.state.whisper_editor.as_ref().expect("still open");
    assert_eq!(editor.list.key, "Mouse5");
}

#[test]
fn import_and_new_list_are_offered_once() {
    let scenes = [
        (settings_whisper_empty as fn(&mut App), true),
        (settings_whisper, false),
    ];
    for (scene, empty) in scenes {
        let mut rt = runtime(scene, LARGE);
        settle(&mut rt);
        for (in_the_row, by_the_title) in [
            ("import-whisper-first", "import-whisper"),
            ("new-whisper-first", "new-whisper"),
        ] {
            assert_eq!(rt.find(in_the_row).is_some(), empty, "{in_the_row}");
            assert_eq!(rt.find(by_the_title).is_some(), !empty, "{by_the_title}");
        }
    }
}

#[test]
fn a_card_about_a_taken_key_opens_the_page_with_that_key() {
    fn taken(s: &mut App) {
        settings_whisper_taken(s);
        s.settings_page = None;
        s.alerts
            .raise(Source::Shortcuts, "Another app is using it.");
    }
    let mut rt = runtime(taken, LARGE);
    settle(&mut rt);
    let action = format!("notice-action-{}", rt.state.alerts.visible()[0].id);
    click(&mut rt, &action);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Whisper));
    assert!(says(&rt, "In use by another app"));

    // Mute's is on the page all the others are on.
    rt.state.taken_shortcuts.push(Binding::Mute);
    rt.state.settings_page = None;
    rt.invalidate();
    settle(&mut rt);
    click(&mut rt, &action);
    assert_eq!(rt.state.settings_page, Some(SettingsPage::Shortcuts));
}

#[test]
fn long_lists_in_the_whisper_dialogs_scroll_and_leave_the_buttons_in_reach() {
    let dialogs = [
        (
            settings_whisper_edit_many as fn(&mut App),
            "whisper-entries",
            "whisper-entry-11",
            "save-whisper",
        ),
        (
            settings_whisper_import_many,
            "whisper-import-list",
            "whisper-import-15",
            "whisper-import-confirm",
        ),
    ];
    for (scene, list, last, button) in dialogs {
        for size in [crate::MIN_SIZE, LARGE] {
            let mut rt = runtime(scene, size);
            settle(&mut rt);
            let place = rect(&rt, button);
            assert!(place[1] + place[3] <= size.1, "{button}: {place:?}");
            let [_, top, _, tall] = rect(&rt, list);
            assert!(top + tall <= place[1], "{list} ends above {button}");
            scroll_into_view(&mut rt, list, last);
            assert_eq!(rect(&rt, button), place, "{button} stays where it was");
        }
    }
}

#[test]
fn an_import_that_found_nothing_only_asks_for_a_file() {
    let mut rt = runtime(settings_whisper_import, LARGE);
    settle(&mut rt);
    assert!(says(&rt, "Pick the lists"));
    assert!(rt.find("whisper-import-confirm").is_some());
    let mut rt = runtime(settings_whisper_import_empty, LARGE);
    settle(&mut rt);
    assert!(!says(&rt, "Pick the lists"));
    assert!(rt.find("whisper-import-confirm").is_none());
    assert!(rt.find("whisper-import-file").is_some());
}

/// A list for a server that isn't saved here, which an import brings.
#[test]
fn the_list_editor_shows_and_keeps_a_server_it_doesnt_know() {
    const SERVER: &str = "ts.altis-life.example:9988";
    let mut rt = runtime(settings_whisper_group_away, LARGE);
    rt.state.settings_path = None;
    settle(&mut rt);
    assert!(says(&rt, SERVER));
    click(&mut rt, "save-whisper");
    assert!(rt.state.whisper_editor.is_none());
    assert_eq!(rt.state.whisper.lists[2].server, SERVER);
}
