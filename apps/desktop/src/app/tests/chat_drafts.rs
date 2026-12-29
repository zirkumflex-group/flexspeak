//! What is half written in the chat: whom it stays for, and that no server but the one it was
//! begun on gets it.

use super::*;
use chat::{Action, Scope};

fn mara() -> Scope {
    Scope::Private("uid-2".into())
}

fn act(app: &mut App, action: Action) {
    let _ = app.update(Message::Chat(action));
}

#[test]
fn one_feed_takes_words_along_only_from_its_list_of_who_gets_them() {
    let (mut app, _commands) = session_fixture();
    act(&mut app, Action::Layout(chat::Layout::Feed));
    act(&mut app, Action::Target(mara()));
    act(&mut app, Action::Draft("don't tell".into()));
    // Leaving her, or answering in the channel from its pop-up, keeps them with her.
    for leave in [Action::BackToChannel, Action::Open(Scope::Channel)] {
        act(&mut app, leave);
        assert_eq!(app.server().chat.target, Scope::Channel);
        assert_eq!(app.server().chat.draft, "");
        act(&mut app, Action::Target(mara()));
        assert_eq!(app.server().chat.draft, "don't tell");
    }
    // Picked in the list, the channel gets what is being written.
    act(&mut app, Action::SendTo(Scope::Channel));
    assert_eq!(app.server().chat.target, Scope::Channel);
    assert_eq!(app.server().chat.draft, "don't tell");
}

#[test]
fn a_server_that_connects_while_you_write_waits_on_the_rail() {
    let connects = |draft: &str| {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        app.session_mut(second).unwrap().activate_on_connect = true;
        app.ui.chat_input.focused = true;
        act(&mut app, Action::Draft(draft.into()));
        let up = client::Event::Connected(String::new());
        let _ = app.update(Message::Backend(second, up));
        assert_eq!(app.session(first).unwrap().chat.draft, draft);
        assert_eq!(app.session(second).unwrap().chat.draft, "");
        (app.active == Some(second), app.ui.chat_input.focused)
    };
    assert_eq!(connects("see you at"), (false, true));
    // With nothing written it comes on screen, but what is typed next goes nowhere yet.
    assert_eq!(connects(""), (true, false));
}

#[test]
fn a_server_that_takes_the_place_of_one_that_ended_doesnt_get_your_typing() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    app.chat_options.hidden = false;
    app.window_focused = true;
    app.ui.chat_input.focused = true;
    let _ = app.update(Message::Backend(
        first,
        client::Event::Stopped(Some((Source::Connection, "Kicked".into()))),
    ));
    assert_eq!(app.active, Some(second));
    assert!(!app.ui.chat_input.focused);
    // Your own switch keeps the caret in the box.
    let (mut app, _first, (second, _b)) = two_servers();
    app.chat_options.hidden = false;
    app.window_focused = true;
    app.ui.chat_input.focused = true;
    let _ = app.update(Message::SwitchServer(second));
    assert!(app.ui.chat_input.focused);
}

#[test]
fn a_chat_open_only_for_writing_reads_nothing_on_the_next_server() {
    let (mut app, _first, (second, _b)) = two_servers();
    app.window_focused = true;
    // As the large chat leaves it once a stream has its place.
    app.chat_options.hidden = false;
    app.ui.chat_lent = true;
    let line = chat_event(Scope::Channel, "Theo", "anyone?", false);
    let _ = app.update(Message::Backend(second, line));
    let _ = app.update(Message::SwitchServer(second));
    assert!(app.chat_options.hidden && !app.ui.chat_lent);
    assert_eq!(app.server().chat.unread(&Scope::Channel), 1);
}

#[test]
fn what_you_were_writing_is_back_once_that_server_is() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.address = "ts.example.org".into();
    let start = |app: &mut App| {
        let (id, commands) = connection(app);
        let up = client::Event::Connected(String::new());
        let _ = app.update(Message::Backend(id, up));
        let lobby = client::Channel {
            id: 1,
            name: "Lobby".into(),
            ..client::Channel::default()
        };
        let state = client::Snapshot {
            channels: vec![lobby.clone()],
            current: Some(lobby),
            ..client::Snapshot::default()
        };
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        (id, commands)
    };
    let (id, _commands) = start(&mut app);
    act(&mut app, Action::Draft("the raid starts at".into()));
    let _ = app.update(Message::Backend(
        id,
        client::Event::Stopped(Some((Source::Connection, "Kicked: break".into()))),
    ));
    assert!(app.session(id).is_none());
    let (id, _commands) = start(&mut app);
    assert_eq!(app.server().chat.draft, "the raid starts at");
    assert!(!app.server().chat.moved(), "in the same channel");
    // Left by your own wish, it is yours to drop.
    app.session_mut(id).unwrap().stopping = true;
    let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    let (_id, _commands) = start(&mut app);
    assert_eq!(app.server().chat.draft, "");
}

#[test]
fn opening_all_conversations_goes_to_the_private_line_that_waits() {
    for layout in [chat::Layout::Tabs, chat::Layout::Feed] {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        act(&mut app, Action::Layout(layout));
        app.server_mut().chat.everything = true;
        let _ = app.update(Message::ChatOpen(false));
        let mut said = |scope: Scope, from: &str, text: &str| {
            let line = chat_event(scope, from, text, false);
            let _ = app.update(Message::Backend(id, line));
            app.server().chat.entries().last().unwrap().id
        };
        said(Scope::Channel, "Theo", "gg");
        let psst = said(mara(), "Mara", "psst");
        for n in 0..40 {
            said(Scope::Channel, "Theo", &format!("pull {n}"));
        }
        let _ = app.update(Message::ChatOpen(true));
        assert_eq!(app.ui.chat_reveal, Some(psst), "{layout:?}");
        assert_eq!(app.server().chat.unread(&mara()), 0);
        // Nothing private waits: it opens at the newest line.
        app.ui.chat_reveal = None;
        let _ = app.update(Message::ChatOpen(false));
        let _ = app.update(Message::ChatOpen(true));
        assert_eq!(app.ui.chat_reveal, None);
    }
}

#[test]
fn answering_from_the_monster_page_leaves_the_folded_chat_folded_where_the_large_one_is() {
    let (mut app, root) = saved_fixture("chat-from-monster");
    let (_id, _commands) = connection(&mut app);
    app.server_mut().connected = true;
    app.server_mut().address = app.servers[0].address.clone();
    app.servers[0].large_chat = true;
    app.chat_options.hidden = true;
    app.tab = Tab::Monster;
    act(&mut app, Action::Open(Scope::Channel));
    assert_eq!(app.tab, Tab::Home);
    assert!(app.chat_fills() && app.ui.chat_input.focused);
    assert!(app.chat_options.hidden);
    let _ = std::fs::remove_dir_all(root);
}
