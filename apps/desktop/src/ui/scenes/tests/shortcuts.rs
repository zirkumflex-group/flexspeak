//! Recording shortcuts, the cards about them, and the Whisper page with its dialogs.

use super::*;
use crate::shortcuts::Binding;
use crate::whisper::Key as WhisperKey;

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
            "whisper-import-pick-15",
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
    assert!(says(&rt, "No lists found."));
    // What couldn't be read may hold some.
    let mut rt = runtime(settings_whisper_import_unread, LARGE);
    settle(&mut rt);
    assert!(!says(&rt, "No lists found."));
    assert!(says(&rt, "TeamSpeak 3's settings couldn't be read."));
}

#[test]
fn a_taken_shortcut_leaves_the_choice_to_press_it_once() {
    let mut rt = runtime(settings_whisper_edit_taken, LARGE);
    settle(&mut rt);
    assert!(says(&rt, "In use by another app"));
    click(&mut rt, "whisper-toggle");
    assert!(editor(&rt).list.toggle);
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

/// The key of the field that takes a list's shortcut, or of the button that starts it.
fn change(list: usize) -> String {
    format!("change-{:?}", Binding::Whisper(WhisperKey::List(list)))
}

#[track_caller]
fn editor(rt: &Runtime<App>) -> &crate::whisper_app::Editor {
    rt.state.whisper_editor.as_ref().expect("the dialog")
}

/// The key of what the keyboard is on.
fn focused(rt: &Runtime<App>) -> Option<String> {
    let on = rt.elements().into_iter().find(|e| e.focused && !e.exiting);
    on.and_then(|e| e.key)
}

/// Who hears it is known from the menu, so a key and Return are all it takes.
#[test]
fn a_list_from_somebodys_menu_waits_for_its_key_and_is_saved_with_return() {
    let mut rt = runtime(member_menu_whisper, LARGE);
    rt.state.settings_path = None;
    settle(&mut rt);
    click(&mut rt, "whisper-new");
    assert!(rt.state.ui.member_menu.is_none());
    assert_eq!(rt.state.settings_page, None, "over the channels");
    assert!(rt.state.ui.key_capture.focused);
    key(&mut rt, rune::Key::Text("j".into()), false);
    assert_eq!(editor(&rt).list.key, "J");
    // Not the Close button, where Space would throw the list away.
    let shortcut = change(crate::whisper_app::EDITOR);
    assert_eq!(focused(&rt), Some(shortcut));
    key(&mut rt, rune::Key::Enter, false);
    assert!(rt.state.whisper_editor.is_none());
    let saved = rt.state.whisper.lists.last().unwrap();
    assert_eq!((&*saved.name, &*saved.key), ("Lena", "J"));

    // It can do without one: Return is the answer, not the shortcut.
    let mut rt = runtime(whisper_new_from_menu, LARGE);
    rt.state.settings_path = None;
    settle(&mut rt);
    key(&mut rt, rune::Key::Enter, false);
    let saved = rt.state.whisper.lists.last().unwrap();
    assert_eq!((&*saved.name, &*saved.key), ("Lena", ""));

    // Escape leaves the shortcut first and the dialog next.
    let mut rt = runtime(whisper_new_from_menu, LARGE);
    settle(&mut rt);
    let lists = rt.state.whisper.lists.len();
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.key_capture.is_none() && rt.state.whisper_editor.is_some());
    key(&mut rt, rune::Key::Escape, false);
    assert!(rt.state.whisper_editor.is_none());
    assert_eq!(rt.state.whisper.lists.len(), lists);
}

#[test]
fn a_menu_puts_people_on_one_list_after_another() {
    let mut rt = runtime(member_menu_whisper_several, LARGE);
    rt.state.settings_path = None;
    settle(&mut rt);
    let on = |rt: &Runtime<App>, list: usize| rt.state.whisper.lists[list].to.entries().len();
    let before = [on(&rt, 0), on(&rt, 1)];
    click(&mut rt, "whisper-put-1");
    assert_eq!(on(&rt, 1), before[1] - 2, "both were on it");
    click(&mut rt, "whisper-put-1");
    click(&mut rt, "whisper-put-0");
    assert_eq!([on(&rt, 0), on(&rt, 1)], [before[0] + 2, before[1]]);
    // A list for a group has nobody to put on it.
    assert!(rt.find("whisper-put-2").is_none());
    click(&mut rt, "whisper-now");
    assert!(rt.state.ui.member_menu.is_none());
    let whispering = rt.state.whispering.as_ref().expect("a whisper");
    assert_eq!(whispering.name, "Mara and Theo");
}

#[test]
fn a_search_in_the_list_editor_picks_with_return() {
    fn new(s: &mut App) {
        settings_whisper_search(s);
        let clear = crate::whisper_app::Msg::Query(String::new());
        let _ = s.update(crate::Message::Whisper(clear));
        s.sync_fields();
    }
    let mut rt = runtime(new, LARGE);
    rt.state.settings_path = None;
    settle(&mut rt);
    let on = |rt: &Runtime<App>| editor(rt).list.to.entries().len();
    // Its cursor is there already. Several go by this, so Return picks none of them.
    typed(&mut rt, "a");
    key(&mut rt, rune::Key::Enter, false);
    assert_eq!((on(&rt), &*editor(&rt).query), (0, "a"));
    // Escape takes the words back, not the dialog.
    key(&mut rt, rune::Key::Escape, false);
    assert_eq!(editor(&rt).query, "");
    let name = {
        let channels = rt.state.server().state.channels.iter();
        let mut people = channels.flat_map(|channel| &channel.members);
        let other = people.find(|member| !member.is_self);
        other.expect("somebody").name.clone()
    };
    typed(&mut rt, &name);
    key(&mut rt, rune::Key::Enter, false);
    assert_eq!((on(&rt), &*editor(&rt).query), (1, ""));
    assert_eq!(rt.state.ui.whisper_search.text, "");
    // With nothing left to look for it means what it does in every dialog.
    key(&mut rt, rune::Key::Enter, false);
    assert!(rt.state.whisper_editor.is_none());
    assert_eq!(rt.state.whisper.lists.last().unwrap().name, name);
}

#[test]
fn a_lists_shortcut_is_set_on_its_row() {
    let mut rt = runtime(settings_whisper, LARGE);
    rt.state.settings_path = None;
    settle(&mut rt);
    let press = |rt: &mut Runtime<App>, letter: &str| {
        key(rt, rune::Key::Text(letter.into()), false);
    };
    click(&mut rt, &change(2));
    press(&mut rt, "j");
    assert_eq!(rt.state.whisper.lists[2].key, "J");
    assert!(rt.state.whisper_editor.is_none(), "without its dialog");
    assert_eq!(focused(&rt), Some(change(2)));
    // The next one can't have the same, and is told whose it is.
    click(&mut rt, &change(1));
    press(&mut rt, "j");
    assert!(says(&rt, "Officers"), "and it still waits");
    press(&mut rt, "k");
    assert_eq!(rt.state.whisper.lists[1].key, "K");
    // Here Return is a key like others.
    click(&mut rt, &change(1));
    key(&mut rt, rune::Key::Enter, false);
    assert_eq!(rt.state.whisper.lists[1].key, "Enter");
}

#[test]
fn the_list_editor_asks_for_a_server_only_on_several() {
    for (scene, asks) in [
        (settings_whisper_edit_servers as fn(&mut App), true),
        (settings_whisper_new, false),
        (settings_whisper_edit, false),
    ] {
        let mut rt = runtime(scene, LARGE);
        settle(&mut rt);
        assert_eq!(rt.find("whisper-server-trigger").is_some(), asks);
    }
}
