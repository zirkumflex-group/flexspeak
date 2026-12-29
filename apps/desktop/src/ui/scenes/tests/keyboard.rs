//! The keyboard on the shared controls: what Return and Space press, where a dialog starts, and
//! what Escape does in a search.

use super::*;
use rune::Key;

const LARGE: (f32, f32) = (1100.0, 900.0);

/// The key of what the keyboard is on.
fn focused(rt: &Runtime<App>) -> Option<String> {
    let on = rt.elements().into_iter().find(|e| e.focused && !e.exiting);
    on.and_then(|e| e.key)
}

/// Puts the keyboard on `on`, as Tab does.
fn focus(rt: &mut Runtime<App>, on: &'static str) {
    rt.update(|_, tx| tx.focus(on, true));
    settle(rt);
    assert_eq!(focused(rt).as_deref(), Some(on));
}

fn space(rt: &mut Runtime<App>) {
    key(rt, Key::Text(" ".into()), false);
    settle(rt);
}

fn enter(rt: &mut Runtime<App>) {
    key(rt, Key::Enter, false);
    settle(rt);
}

/// Return is the answer the dialog is for, until the keyboard is on another button.
#[cfg(not(target_os = "macos"))]
#[test]
fn return_presses_the_button_the_keyboard_is_on() {
    let mut rt = runtime(disconnect_files, LARGE);
    settle(&mut rt);
    assert_eq!(focused(&rt).as_deref(), Some("disconnect-confirm"));
    focus(&mut rt, "disconnect-cancel");
    enter(&mut rt);
    assert!(rt.state.disconnect_prompt.is_none());
    assert!(!rt.state.server().stopping, "still there");

    let mut rt = runtime(disconnect_files, LARGE);
    settle(&mut rt);
    enter(&mut rt);
    assert!(rt.state.disconnect_prompt.is_none());
    assert!(rt.state.server().stopping, "it is what was asked");

    let mut rt = runtime(server_edit, LARGE);
    let root = temp_settings(&mut rt, "edit-return");
    settle(&mut rt);
    let _ = rt.state.update(crate::Message::ServerName("Other".into()));
    rt.invalidate();
    focus(&mut rt, "cancel-server");
    enter(&mut rt);
    assert!(rt.state.server_editor.is_none());
    assert!(rt.state.servers.iter().all(|one| one.name != "Other"));
    let _ = std::fs::remove_dir_all(root);

    // The same in the window, where nothing waits for a Return.
    let mut rt = runtime(connected, LARGE);
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    enter(&mut rt);
    assert!(asked(&mut commands).is_empty());
    let muted = rt.state.server().muted;
    focus(&mut rt, "mute");
    enter(&mut rt);
    assert_ne!(rt.state.server().muted, muted);
}

/// A box ticked with the pointer has the keyboard, and Return still answers the dialog.
#[test]
fn return_after_ticking_a_box_is_still_the_dialogs_answer() {
    let mut rt = runtime(server_password, LARGE);
    rt.state.settings_path = None;
    settle(&mut rt);
    rt.state.ui.server_password.focused = true;
    rt.invalidate();
    typed(&mut rt, "secret");
    click(&mut rt, "prompt-remember");
    enter(&mut rt);
    assert!(rt.state.server_password_prompts.is_empty(), "answered");
}

/// What can't be undone waits for its own button.
#[test]
fn a_stray_return_deletes_and_kicks_nobody() {
    let mut rt = runtime(member_menu, LARGE);
    let mut commands = commands(&mut rt);
    settle(&mut rt);
    click(&mut rt, "member-menu-manage");
    click(&mut rt, "member-menu-kick-channel");
    assert!(rt.state.ui.moderation_reason.focused);
    enter(&mut rt);
    assert!(rt.state.server().moderation.is_some());
    assert!(asked(&mut commands).is_empty());

    // Remove was pressed with the pointer: a Return after it isn't the second press.
    let mut rt = runtime(server_edit, LARGE);
    let root = temp_settings(&mut rt, "remove-return");
    settle(&mut rt);
    let servers = rt.state.servers.len();
    click(&mut rt, "remove-server");
    assert!(rt.state.server_editor.as_ref().unwrap().remove_armed.on());
    enter(&mut rt);
    assert_eq!(rt.state.servers.len(), servers);
    assert!(rt.state.server_editor.is_some(), "nor is it Save");
    rt.state.server_editor.as_mut().unwrap().remove_armed = crate::armed::Armed::asked();
    rt.invalidate();
    focus(&mut rt, "remove-server");
    space(&mut rt);
    assert_eq!(rt.state.servers.len(), servers - 1);
    let _ = std::fs::remove_dir_all(root);

    // The same for a friend in Settings.
    let mut rt = runtime(settings_contacts_removing, LARGE);
    settle(&mut rt);
    let (uid, _) = rt.state.contacts_removing.clone().unwrap();
    rt.state.contacts_removing = Some((uid.clone(), crate::armed::Armed::asked()));
    rt.invalidate();
    focus(&mut rt, "forget-contact-uid-2");
    enter(&mut rt);
    assert!(rt.state.contacts.standing(&uid).is_some());
    space(&mut rt);
    assert!(rt.state.contacts.standing(&uid).is_none());
}

/// The chosen one says that it is, and keeps the keyboard: another Space changes nothing.
#[test]
fn a_choice_picked_with_the_keyboard_keeps_it_and_says_it_is_chosen() {
    let mut rt = runtime(member_ban_forever, LARGE);
    settle(&mut rt);
    let chosen = |rt: &Runtime<App>| -> Vec<String> {
        let tree = rt.accessibility_tree();
        let nodes = tree.nodes.iter().map(|(_, node)| node);
        nodes
            .filter(|node| format!("{:?}", node.role()) == "RadioButton")
            .filter(|node| format!("{:?}", node.toggled()) == "Some(True)")
            .filter_map(|node| node.label().map(|label| label.to_string()))
            .collect()
    };
    assert_eq!(chosen(&rt), ["Forever"]);
    let ban = |rt: &Runtime<App>| rt.state.server().moderation.as_ref().unwrap().action;
    focus(&mut rt, "ban-length-2");
    for _ in 0..2 {
        space(&mut rt);
        assert_eq!(ban(&rt), client::Moderation::Ban(Some(604_800)));
        assert_eq!(focused(&rt).as_deref(), Some("ban-length-2"));
        assert_eq!(chosen(&rt), ["1 Week"]);
    }
}

/// The keyboard starts on none of the dialog's controls, so Return goes live once there is
/// something to share, and Tab still goes through them.
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn return_goes_live_only_with_something_to_share() {
    let mut rt = runtime(share, LARGE);
    rt.state.server_mut().streaming.sharing.selected = None;
    rt.invalidate();
    settle(&mut rt);
    enter(&mut rt);
    assert!(rt.state.server().streaming.share_open, "nothing is picked");
    key(&mut rt, Key::Tab, false);
    settle(&mut rt);
    assert!(focused(&rt).is_some_and(|on| on != "start-sharing"));
}

/// Escape empties a search first and only then closes what it is in; the log's, which says that
/// it closes the search, does so at once.
#[test]
fn escape_empties_a_search_before_it_closes_anything() {
    let mut rt = runtime(lyl::lyl, (1100.0, 720.0));
    let id = rt.state.server().state.current_members()[1].id;
    let _ = rt.state.update(crate::Message::OpenGroups(vec![id]));
    rt.state.sync_fields();
    rt.invalidate();
    rt.state.ui.group_search.focused = true;
    settle(&mut rt);
    typed(&mut rt, "bka");
    settle(&mut rt);
    key(&mut rt, Key::Escape, false);
    settle(&mut rt);
    assert!(rt.state.server().group_edit.is_some(), "still open");
    assert_eq!(rt.state.ui.group_search.text, "");
    assert!(rt.state.ui.group_search.focused);
    for _ in 0..2 {
        key(&mut rt, Key::Escape, false);
        settle(&mut rt);
    }
    assert!(rt.state.server().group_edit.is_none());

    let mut rt = runtime(server_log, (900.0, 790.0));
    settle(&mut rt);
    click(&mut rt, "log-search-open");
    settle(&mut rt);
    typed(&mut rt, "mara");
    settle(&mut rt);
    assert!(rt.state.ui.log_search.focused);
    key(&mut rt, Key::Escape, false);
    settle(&mut rt);
    assert!(!rt.state.server().log.searching);

    let mut rt = runtime(monster_signed_in, (1100.0, 1500.0));
    settle(&mut rt);
    click(&mut rt, "monster-search");
    typed(&mut rt, "ultra");
    settle(&mut rt);
    key(&mut rt, Key::Escape, false);
    settle(&mut rt);
    assert_eq!(rt.state.ui.monster_search.text, "");
    assert_eq!(rt.state.monster.query, "");
    assert_eq!(rt.state.tab, Tab::Monster);
}

/// What a form folds away is told as open or shut, and its line stays where it is.
#[test]
fn folds_say_whether_they_are_open() {
    for (scene, line) in [
        (server_add as fn(&mut App), "server-more"),
        (update_settings, "changelog-earlier"),
        (share, "share-advanced"),
    ] {
        let mut rt = runtime(scene, LARGE);
        settle(&mut rt);
        let open = |rt: &Runtime<App>| {
            let mut all = rt.elements().into_iter();
            let one = all.find(|e| e.key.as_deref() == Some(line) && !e.exiting);
            one.unwrap_or_else(|| panic!("no {line}")).expanded.unwrap()
        };
        let (before, left) = (open(&rt), rect(&rt, line)[0]);
        rt.update(|_, tx| tx.focus(line, true));
        settle(&mut rt);
        space(&mut rt);
        assert_ne!(open(&rt), before, "{line}");
        assert_eq!(rect(&rt, line)[0], left, "{line}");
    }
}

/// What had the keyboard is gone or disabled, which leaves it on the dialog's ×: Return is still
/// the dialog's answer, and only Space closes it.
#[test]
fn return_on_a_dialogs_close_button_answers_the_dialog() {
    let edited = |name: &str| {
        let mut rt = runtime(server_edit, LARGE);
        let root = temp_settings(&mut rt, name);
        settle(&mut rt);
        focus(&mut rt, "pick-server-icon");
        let editor = rt.state.server_editor.as_mut().unwrap();
        (editor.name, editor.reading) = ("Other".into(), true);
        rt.invalidate();
        settle(&mut rt);
        assert_eq!(focused(&rt).as_deref(), Some("close"), "Rune's choice");
        (rt, root)
    };
    let named = |rt: &Runtime<App>| rt.state.servers.iter().any(|one| one.name == "Other");

    let (mut rt, root) = edited("close-return");
    // Save waits for the picture, and so does Return.
    enter(&mut rt);
    assert!(rt.state.server_editor.is_some() && !named(&rt));
    rt.state.server_editor.as_mut().unwrap().reading = false;
    rt.invalidate();
    settle(&mut rt);
    enter(&mut rt);
    assert!(rt.state.server_editor.is_none() && named(&rt), "saved");
    let _ = std::fs::remove_dir_all(root);

    let (mut rt, root) = edited("close-space");
    space(&mut rt);
    assert!(rt.state.server_editor.is_none() && !named(&rt), "closed");
    let _ = std::fs::remove_dir_all(root);
}

/// A dialog that has no answer for Return is closed by it from its ×, like by any button.
#[cfg(not(target_os = "macos"))]
#[test]
fn return_on_the_close_button_of_a_dialog_without_an_answer_closes_it() {
    let mut rt = runtime(member_ban, LARGE);
    settle(&mut rt);
    focus(&mut rt, "close");
    enter(&mut rt);
    assert!(rt.state.server().moderation.is_none());
}

thread_local! {
    /// For each dialog's × in the last view, whether it leaves Return to a default button.
    static CLOSES: std::cell::RefCell<Vec<(bool, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The window's view, noting what its dialogs' × do on Return.
fn noted_view(s: &App, cx: &mut rune::Cx<App>) -> rune::El {
    fn any(el: &rune::El, is: &dyn Fn(&rune::El) -> bool) -> bool {
        is(el) || el.children.iter().any(|child| any(child, is))
    }
    fn dialogs(el: &rune::El, found: &mut Vec<(bool, bool)>) {
        if el
            .key
            .as_deref()
            .is_some_and(|key| key.ends_with("-dialog"))
        {
            let close = |one: &rune::El| one.key.as_deref() == Some("close");
            let leaves = |one: &rune::El| one.cold.focus.press_on_return == Some(false);
            if any(el, &close) {
                let default = any(el, &|one| one.cold.focus.default);
                found.push((default, any(el, &|one| close(one) && leaves(one))));
            }
        }
        el.children.iter().for_each(|child| dialogs(child, found));
    }
    let view = crate::ui::view(s, cx);
    CLOSES.with_borrow_mut(|found| dialogs(&view, found));
    view
}

/// All of them: chat, sharing, whisper, imports, groups and whatever comes next.
#[test]
fn every_dialog_with_an_answer_keeps_return_for_it() {
    let mut seen = 0;
    for (name, scene) in crate::ui::scenes::SCENES {
        let mut app = App::with_devices(crate::audio::Devices::default(), None);
        scene(&mut app);
        CLOSES.with_borrow_mut(Vec::clear);
        let env = Env::new(true, 1.0);
        let mut rt = match TEXT.take() {
            Some(text) => Runtime::with_text(app, noted_view, LARGE, env, text),
            None => Runtime::new(app, noted_view, LARGE, env),
        };
        rt.frame(0.0);
        put_away(rt);
        CLOSES.with_borrow(|found| {
            for (default, leaves) in found {
                assert_eq!(default, leaves, "{name}");
                seen += usize::from(*default);
            }
        });
    }
    assert!(seen > 30, "{seen} dialogs looked at");
}

/// With nobody to tick there is no search or row to start in: Save has the keyboard, not the ×.
#[test]
fn a_whisper_list_with_nobody_to_show_opens_on_save() {
    let mut rt = runtime(settings_whisper, LARGE);
    rt.state.server_mut().state.channels.clear();
    let new = || crate::Message::Whisper(crate::whisper_app::Msg::New);
    deliver(&mut rt, new());
    settle(&mut rt);
    assert!(rt.state.whisper_editor.is_some());
    assert!(!rt.elements().iter().any(|e| {
        let key = e.key.as_deref().unwrap_or_default();
        key.starts_with("whisper-entry-")
    }));
    assert!(rt.state.key_capture.is_none());
    assert_eq!(focused(&rt).as_deref(), Some("save-whisper"));
}
