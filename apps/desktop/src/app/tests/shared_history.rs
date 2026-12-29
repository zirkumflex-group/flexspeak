//! The channel history shared through the backend: when it is read and sent, and where it never is.

use super::*;
use super::{chat_event, collecting};
use backend_api::api::{ChatLine, ChatLines, ChatSaved, ChatServer};
use std::time::Duration;

/// The backend's server, as TeamSpeak 6 writes its uid.
const SERVER6: &str = "c2VydmVyLXNpeA==";
/// "Me" (`ab01ff10`) as the server writes the uid.
const ME: &str = "qwH/EA==";

/// Connected as "Me" to the backend's server, signed in with that identity linked, in the
/// Lobby (channel 1). Sharing starts at the next tick.
fn signed_in() -> (App, hub::SessionId) {
    let (mut app, _commands) = collecting(true);
    let me = app.monster.me.take();
    app.monster
        .set_server(Some("https://collection.example".into()));
    app.monster.me = me;
    app.monster.session = Some("s1".into());
    let id = app.active.unwrap();
    let mut state = app.server().state.clone();
    state.server_uid = "c2VydmVyLXRocmVl".into();
    state.server_uid6 = SERVER6.into();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    let generation = app.chat_server.generation();
    let _ = app.update(Message::ChatServerAnswer(
        generation,
        Ok(Some(ChatServer {
            uid: SERVER6.into(),
            files: false,
        })),
    ));
    (app, id)
}

/// As [`signed_in`], with sharing on and the Lobby read: it kept nothing yet.
fn sharing() -> (App, hub::SessionId) {
    let (mut app, id) = signed_in();
    assert_eq!(tick(&mut app, Duration::ZERO), []);
    assert_eq!(
        tick(&mut app, chat_share::READ_DELAY * 2),
        [chat_share::Effect::Read(1)]
    );
    let generation = app.server().share.generation();
    let _ = app.update(Message::ChatShareAnswer(
        id,
        generation,
        chat_share::Answer::Read(1, Ok(ChatLines { lines: vec![] })),
    ));
    (app, id)
}

/// Runs shared history's tick `later` from now, and takes what it asked of the backend.
fn tick(app: &mut App, later: Duration) -> Vec<chat_share::Effect> {
    let _ = app.chat_share_tick(Instant::now() + later);
    std::mem::take(&mut app.chat_share_sent)
        .into_iter()
        .map(|(_, effect)| effect)
        .collect()
}

fn said(sender: u16, uid: &str, from: &str, text: &str, scope: chat::Scope) -> client::Event {
    client::Event::Chat(chat::Incoming {
        scope,
        own: false,
        sender,
        who: format!("#{sender}"),
        uid: uid.into(),
        channel: 1,
        from: from.into(),
        peer: from.into(),
        text: text.into(),
    })
}

#[test]
fn your_channel_is_read_and_its_lines_kept_on_the_backends_server() {
    let (mut app, id) = signed_in();
    assert_eq!(
        tick(&mut app, Duration::ZERO),
        [],
        "the read waits a moment"
    );
    assert!(app.server().share.is_on());
    assert_eq!(
        tick(&mut app, chat_share::READ_DELAY * 2),
        [chat_share::Effect::Read(1)]
    );

    // Only a channel message goes: private and server ones and pokes stay here.
    let _ = app.update(Message::Backend(
        id,
        said(3, "AQI=", "Theo", "[b]gg[/b]", chat::Scope::Channel),
    ));
    let _ = app.update(Message::Backend(
        id,
        said(
            2,
            "AwQ=",
            "Mara",
            "psst",
            chat::Scope::Private("uid-2".into()),
        ),
    ));
    let _ = app.update(Message::Backend(
        id,
        said(2, "AwQ=", "Mara", "restart at 4", chat::Scope::Server),
    ));
    let _ = app.update(Message::Backend(
        id,
        client::Event::Poked {
            from: "Mara".into(),
            key: "uid-2".into(),
            sender: 2,
            message: "hey".into(),
        },
    ));
    let effects = tick(&mut app, chat_share::SAVE_DELAY * 2);
    let [chat_share::Effect::Save { channel: 1, lines }] = effects.as_slice() else {
        panic!("one save for the Lobby: {effects:?}");
    };
    assert_eq!(lines.len(), 1);
    assert_eq!(
        (
            lines[0].uid.as_str(),
            lines[0].name.as_str(),
            lines[0].text.as_str()
        ),
        ("AQI=", "Theo", "[b]gg[/b]"),
        "as the server sent it"
    );
    let generation = app.server().share.generation();
    let _ = app.update(Message::ChatShareAnswer(
        id,
        generation,
        chat_share::Answer::Saved(Ok(ChatSaved {
            ids: vec![Some(41)],
        })),
    ));
    let theo = |app: &App| {
        app.server()
            .chat
            .entries()
            .find(|entry| entry.text == "gg")
            .map(|entry| entry.kept)
    };
    assert_eq!(theo(&app), Some(chat::Kept::Yes(41)));

    // The Lobby's history arrives: what you said before, and Theo's line once more.
    let unread = app.server().chat.unread_public();
    let at = chrono::Utc::now().timestamp_millis();
    let _ = app.update(Message::ChatShareAnswer(
        id,
        generation,
        chat_share::Answer::Read(
            1,
            Ok(ChatLines {
                lines: vec![
                    ChatLine {
                        id: 40,
                        at: at - 3_600_000,
                        uid: ME.into(),
                        name: "Me".into(),
                        text: "back in an hour".into(),
                    },
                    ChatLine {
                        id: 41,
                        at,
                        uid: "AQI=".into(),
                        name: "Theo".into(),
                        text: "[b]gg[/b]".into(),
                    },
                ],
            }),
        ),
    ));
    let lines: Vec<_> = app
        .server()
        .chat
        .shown(chat::Layout::Tabs)
        .into_iter()
        .map(|entry| (entry.text.clone(), entry.own))
        .collect();
    assert_eq!(
        lines,
        [("back in an hour".into(), true), ("gg".into(), false)]
    );
    assert_eq!(
        app.server().chat.unread_public(),
        unread,
        "nothing new to read"
    );
    assert!(app.ui.chat_toast.is_none());
}

#[test]
fn your_own_line_goes_once_the_server_sends_it_back() {
    let (mut app, id) = sharing();
    let _ = app.update(Message::Chat(chat::Action::Draft("on my way".into())));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert_eq!(
        tick(&mut app, chat_share::SAVE_DELAY * 2),
        [],
        "not back yet"
    );
    let _ = app.update(Message::Backend(
        id,
        client::Event::Chat(chat::Incoming {
            own: true,
            sender: 1,
            uid: ME.into(),
            ..match chat_event(chat::Scope::Channel, "Me", "on my way", true) {
                client::Event::Chat(line) => line,
                _ => unreachable!(),
            }
        }),
    ));
    let effects = tick(&mut app, chat_share::SAVE_DELAY * 2);
    let [chat_share::Effect::Save { lines, .. }] = effects.as_slice() else {
        panic!("your line goes: {effects:?}");
    };
    assert_eq!(
        (lines[0].uid.as_str(), lines[0].text.as_str()),
        (ME, "on my way")
    );
}

#[test]
fn nothing_is_shared_off_the_backends_server_unlinked_signed_out_or_switched_off() {
    let quiet = |app: &mut App, id: hub::SessionId| {
        let _ = app.update(Message::Backend(
            id,
            said(3, "AQI=", "Theo", "gg", chat::Scope::Channel),
        ));
        let effects = tick(app, chat_share::RETRY);
        assert_eq!(effects, [], "nothing goes");
        assert!(!app.server().share.is_on());
    };

    // Another server.
    let (mut app, id) = sharing();
    let mut state = app.server().state.clone();
    state.server_uid6 = "b3RoZXI=".into();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    quiet(&mut app, id);

    // The identity you're connected with isn't linked.
    let (mut app, id) = sharing();
    app.monster.me.as_mut().unwrap().identities.clear();
    quiet(&mut app, id);

    // Switched off in Settings.
    let (mut app, id) = sharing();
    let _ = app.update(Message::Chat(chat::Action::Options(settings::Chat {
        shared_history: false,
        ..app.chat_options
    })));
    quiet(&mut app, id);

    // Signed out: the server is asked again after the next sign-in.
    let (mut app, id) = sharing();
    assert!(app.server().share.is_on());
    let _ = app.update(Message::Monster(monster::Action::SignOut));
    assert_eq!(app.chat_server.uid(), None);
    quiet(&mut app, id);

    // The backend keeps no history.
    let (mut app, id) = sharing();
    app.chat_server.reset();
    let generation = app.chat_server.generation();
    let _ = app.update(Message::ChatServerAnswer(generation, Ok(None)));
    quiet(&mut app, id);
}

/// Which identity counts is the one you are on that server with, not Flexspeak's own.
#[test]
fn a_server_is_judged_by_the_identity_you_are_there_with() {
    let (mut app, id) = sharing();
    let own = identities::tests::made(1, 0).key().to_pub();
    let work = identities::tests::made(2, 0).key().to_pub();
    // The server shows your row by the SHA-256 of the key, as TeamSpeak 6 does, and the
    // account has the uid TeamSpeak 3 would show.
    let mut state = app.server().state.clone();
    for member in state
        .channels
        .iter_mut()
        .flat_map(|channel| &mut channel.members)
        .filter(|member| member.is_self)
    {
        use sha2::Digest;
        member.uid = client::uid_key(&sha2::Sha256::digest(work.to_ts().as_bytes()));
    }
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    app.own_key = Some(Some(own.clone()));
    app.monster.me.as_mut().unwrap().identities[0].uid = work.get_uid();
    let _ = tick(&mut app, chat_share::RETRY);
    assert!(!app.server().share.is_on(), "Flexspeak's own isn't linked");
    app.server_mut().identity = Some(work);
    let _ = tick(&mut app, chat_share::RETRY);
    assert!(app.server().share.is_on());
    // The other way round: only Flexspeak's own is linked.
    app.monster.me.as_mut().unwrap().identities[0].uid = own.get_uid();
    let _ = tick(&mut app, chat_share::RETRY);
    assert!(!app.server().share.is_on());
}

#[test]
fn a_new_channel_is_read_and_what_was_said_in_the_last_goes_at_once() {
    let (mut app, id) = sharing();
    let _ = app.update(Message::Backend(
        id,
        said(3, "AQI=", "Theo", "bye", chat::Scope::Channel),
    ));
    let mut moved = app.server().state.clone();
    moved.current = Some(moved.channels[1].clone());
    let _ = app.update(Message::Backend(id, client::Event::State(moved)));
    let effects = tick(&mut app, Duration::ZERO);
    assert!(
        matches!(
            effects.as_slice(),
            [chat_share::Effect::Save { channel: 1, .. }]
        ),
        "the Lobby's line goes at once: {effects:?}"
    );
    assert_eq!(
        tick(&mut app, chat_share::READ_DELAY),
        [chat_share::Effect::Read(2)]
    );

    // A dropped connection stops it; back, the channel is read again.
    let _ = app.update(Message::Backend(
        id,
        client::Event::Status(client::CONNECTION_LOST.into()),
    ));
    assert!(!app.server().share.is_on());
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected("test".into()),
    ));
    let state = app.server().state.clone();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert_eq!(tick(&mut app, Duration::ZERO), []);
    assert_eq!(
        tick(&mut app, chat_share::READ_DELAY),
        [chat_share::Effect::Read(2)]
    );
}

#[test]
fn the_backend_can_name_its_server_as_teamspeak_3_writes_the_uid() {
    let (mut app, _id) = signed_in();
    app.chat_server.reset();
    let generation = app.chat_server.generation();
    let _ = app.update(Message::ChatServerAnswer(
        generation,
        Ok(Some(ChatServer {
            uid: "c2VydmVyLXRocmVl".into(),
            files: false,
        })),
    ));
    let _ = tick(&mut app, Duration::ZERO);
    assert!(app.server().share.is_on());
}

#[test]
fn a_line_from_a_channel_the_tree_doesnt_show_yet_stays_here() {
    let (mut app, id) = sharing();
    let client::Event::Chat(line) = said(3, "AQI=", "Theo", "gg", chat::Scope::Channel) else {
        unreachable!()
    };
    let _ = app.update(Message::Backend(
        id,
        client::Event::Chat(chat::Incoming { channel: 2, ..line }),
    ));
    assert_eq!(tick(&mut app, chat_share::SAVE_DELAY * 2), []);
}
