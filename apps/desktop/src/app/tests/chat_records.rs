//! Conversations that come back after a restart, and the chat's layout.

use super::*;

#[test]
fn conversations_come_back_after_a_restart_until_history_is_off_or_cleared() {
    let (mut app, root) = saved_fixture("chat-history");
    let settings_file = root.join("settings.json");
    let mara = chat::Scope::Private("uid-2".into());
    // The first tree says who the server is, and its history is filed under that. Without
    // it, lines go under the address, as every version before did.
    let connect = |app: &mut App, uid: &str| {
        let (sender, commands) = mpsc::channel(16);
        let id = live(app, sender);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected("test".into()),
        ));
        let state = client::Snapshot {
            server_uid: uid.into(),
            ..Default::default()
        };
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        (id, commands)
    };
    let uid = "c2VydmVyLXVpZA==";
    let restart = || {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.load_settings(settings_file.clone());
        app
    };
    let (id, _commands) = connect(&mut app, "");
    assert!(app.server().chat.shown(chat::Layout::Feed).is_empty());
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "see you tomorrow", false),
    ));
    let _ = app.update(Message::Backend(
        id,
        chat_event(mara.clone(), "Mara", "psst", false),
    ));
    assert!(root.join(chat_store::FILE).exists());

    // The next launch has both lines again, and Mara's tab, with nothing unread: what was
    // filed under the address moves to the server's identity.
    let mut app = restart();
    let (id, _commands) = connect(&mut app, uid);
    let texts = |app: &App| -> Vec<String> {
        let lines = app.server().chat.shown(chat::Layout::Feed);
        lines.iter().map(|line| line.text.clone()).collect()
    };
    assert_eq!(texts(&app), ["see you tomorrow", "psst"]);
    assert_eq!(app.server().chat.peers[0].name, "Mara");
    assert_eq!(app.server().chat.unread_private(), 0);
    // A reconnect in the same run doesn't bring them a second time.
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected("test".into()),
    ));
    let state = app.server().state.clone();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert_eq!(texts(&app).len(), 2);
    // A closed tab stays closed after a restart.
    let _ = app.update(Message::Chat(chat::Action::ClosePeer("uid-2".into())));
    // With history off, what is said now is gone after a restart.
    let _ = app.update(Message::Chat(chat::Action::Options(settings::Chat {
        history: false,
        ..app.chat_options
    })));
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "off the record", false),
    ));
    let mut app = restart();
    assert!(!app.chat_options.history);
    let (id, _commands) = connect(&mut app, uid);
    assert!(
        texts(&app).is_empty(),
        "Nothing is read while it is off either"
    );
    // Switched on again mid-connection, nothing is loaded under what was said meanwhile,
    // and that isn't written afterwards either.
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "still off", false),
    ));
    let _ = app.update(Message::Chat(chat::Action::Options(settings::Chat {
        history: true,
        ..app.chat_options
    })));
    let state = app.server().state.clone();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert_eq!(texts(&app), ["still off"]);
    let mut app = restart();
    let (_id, _commands) = connect(&mut app, uid);
    assert_eq!(texts(&app), ["see you tomorrow", "psst"]);
    assert!(app.server().chat.peers.is_empty(), "Mara's tab was closed");

    // Clearing empties the file and the window.
    let _ = app.update(Message::Chat(chat::Action::ClearHistory));
    assert!(texts(&app).is_empty());
    let mut app = restart();
    let (_id, _commands) = connect(&mut app, uid);
    assert!(texts(&app).is_empty());
    assert!(app.alerts.visible().is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_search_looks_through_all_that_is_kept_and_not_only_what_came_back() {
    let (mut app, root) = saved_fixture("chat-older");
    let settings_file = root.join("settings.json");
    let connect = |app: &mut App| {
        let (sender, commands) = mpsc::channel(16);
        let id = live(app, sender);
        let up = client::Event::Connected("test".into());
        let _ = app.update(Message::Backend(id, up));
        let state = client::Snapshot {
            server_uid: "c2VydmVyLXVpZA==".into(),
            ..Default::default()
        };
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        (id, commands)
    };
    let (id, _commands) = connect(&mut app);
    let mut say = |text: String| {
        let line = chat_event(chat::Scope::Channel, "Theo", &text, false);
        let _ = app.update(Message::Backend(id, line));
    };
    say("the vault code is 4711".into());
    for n in 0..260 {
        say(format!("pull {n}"));
    }
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.load_settings(settings_file);
    let (_id, _commands) = connect(&mut app);
    let had = app.server().chat.entries().count();
    assert!(had < 261, "only the latest come back: {had}");
    let read = app.update(Message::Chat(chat::Action::Search(true)));
    let _ = app.update(Message::Chat(chat::Action::Query("vault".into())));
    assert!(app.server().chat.found().is_empty());
    assert_eq!(app.server().chat.older(), chat::Older::Reading);
    let Task::Perform(read) = read else {
        panic!("the older lines are read off the window's thread");
    };
    let _ = app.update(read());
    let found = app.server().chat.found();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].text, "the vault code is 4711");
    assert_eq!(app.server().chat.entries().count(), 261, "none twice");
    // Once is enough.
    let _ = app.update(Message::Chat(chat::Action::Search(false)));
    let again = app.update(Message::Chat(chat::Action::Search(true)));
    assert!(matches!(again, Task::None));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_history_that_cant_be_cleared_stays_and_says_so() {
    let (mut app, root) = saved_fixture("chat-clear");
    // Something else holds its place.
    let file = root.join(chat_store::FILE);
    std::fs::create_dir(&file).unwrap();
    let (sender, _commands) = mpsc::channel(16);
    let id = live(&mut app, sender);
    app.server_mut().connected = true;
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "see you", false),
    ));
    let _ = app.update(Message::Chat(chat::Action::Draft("me too".into())));
    let clear = |app: &mut App| {
        let _ = app.update(Message::ChatClearAsk(true));
        let _ = app.update(Message::Chat(chat::Action::ClearHistory));
    };
    clear(&mut app);
    assert!(app.ui.chat_clear_failed && app.settings_message.is_none());
    assert!(app.ui.chat_clear_asked, "the question says so");
    assert_eq!(app.server().chat.entries().count(), 1);
    assert_eq!(
        app.alerts.current().map(|alert| alert.source),
        Some(Source::ChatHistory)
    );
    // It is tried again once asked again, and what is being written stays.
    std::fs::remove_dir(&file).unwrap();
    clear(&mut app);
    assert!(!app.ui.chat_clear_failed && !app.ui.chat_clear_asked);
    assert_eq!(
        app.settings_message.as_deref(),
        Some("Chat history cleared")
    );
    assert_eq!(app.server().chat.entries().count(), 0);
    assert_eq!(app.server().chat.draft, "me too");
    // From here on messages are kept again.
    assert!(app.alerts.current().is_none());
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "bye", false),
    ));
    assert!(file.is_file());
    assert!(!app.server().chat.has_unsaved());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_chat_layout_and_hiding_are_saved_straight_away() {
    let (mut app, root) = saved_fixture("chat");
    app.chat_options.hidden = false;
    let path = root.join("settings.json");
    let _ = app.update(Message::Chat(chat::Action::Layout(chat::Layout::Feed)));
    let (sender, _commands) = mpsc::channel(4);
    live(&mut app, sender);
    app.server_mut().connected = true;
    let _ = app.update(Message::Chat(chat::Action::Toggle));
    let saved = settings::load(&path).unwrap().unwrap();
    assert_eq!(saved.chat.layout, chat::Layout::Feed);
    assert!(saved.chat.hidden);
    let _ = app.update(Message::Chat(chat::Action::Toggle));
    assert!(!settings::load(&path).unwrap().unwrap().chat.hidden);
    // It is one chat, in the window and in full screen.
    app.ui.fullscreen = Some(app.server().streaming.arrangement());
    let _ = app.update(Message::Chat(chat::Action::Toggle));
    assert!(app.chat_options.hidden);
    assert!(settings::load(&path).unwrap().unwrap().chat.hidden);
    let _ = std::fs::remove_dir_all(root);
}
