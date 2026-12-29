//! Writing and reading in the chat: who a line goes to, what waits unread, and what a poke leaves.

use super::*;

#[test]
fn a_poke_is_written_sent_and_received_in_order() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::OpenPoke(1));
    assert!(app.server().poke.is_none(), "You can't poke yourself");
    assert!(matches!(
        app.update(Message::OpenPoke(2)),
        Task::Focus(ui::Field::PokeMessage)
    ));
    let _ = app.update(Message::PokeText("x".repeat(150)));
    assert_eq!(app.server().poke.as_ref().unwrap().message.len(), 100);
    let _ = app.update(Message::PokeText("Mara\tRaid".into()));
    assert_eq!(app.server().poke.as_ref().unwrap().message, "Mara    Raid");
    let _ = app.update(Message::PokeText("Raid now".into()));
    let _ = app.update(Message::SubmitPoke);
    assert!(app.server().poke.is_none());
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Poke(ids, message)) if ids == [2] && message == "Raid now"
    ));
    for (from, key) in [("Mara", "uid-8"), ("Theo", "uid-9")] {
        let _ = app.update(Message::Backend(
            id,
            client::Event::Poked {
                key: key.into(),
                from: from.into(),
                sender: 9,
                message: String::new(),
            },
        ));
    }
    assert_eq!(app.server().pokes.len(), 2);
    let _ = app.update(Message::DismissPoke("uid-8".into()));
    assert_eq!(app.server().pokes[0].from, "Theo");
    let _ = app.update(Message::OpenPoke(2));
    let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    assert!(
        app.server().poke.is_none(),
        "Disconnecting drops an unsent poke"
    );
}

#[test]
fn a_message_goes_where_the_box_points_and_links_are_marked_for_teamspeak() {
    let (mut app, mut commands) = session_fixture();
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(commands.try_recv().is_err(), "Nothing to send yet");
    let _ = app.update(Message::Chat(chat::Action::Draft(
        " notes: https://example.org/vault ".into(),
    )));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Chat(client::ChatTarget::Channel, text, Some(_)))
            if text == "notes: [URL]https://example.org/vault[/URL]"
    ));
    assert!(app.server().chat.draft.is_empty());
    // The server sends your own line back; only then does it show.
    assert!(app.server().chat.shown(chat::Layout::Tabs).is_empty());

    let _ = app.update(Message::Chat(chat::Action::Message(1)));
    assert_eq!(
        app.server().chat.target,
        chat::Scope::Channel,
        "You can't message yourself"
    );
    let _ = app.update(Message::Chat(chat::Action::Message(2)));
    assert_eq!(
        app.server().chat.target,
        chat::Scope::Private("uid-2".into())
    );
    let _ = app.update(Message::Chat(chat::Action::Draft("psst".into())));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Chat(client::ChatTarget::Client(2), text, Some(_)))
            if text == "psst"
    ));
    // Once they've left there is nobody to send to, and the draft stays.
    let mut state = app.server().state.clone();
    state.channels[0].members.retain(|member| member.id != 2);
    let id = app.active.unwrap();
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    let _ = app.update(Message::Chat(chat::Action::Draft("still there?".into())));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(commands.try_recv().is_err());
    assert_eq!(app.server().chat.draft, "still there?");
    // Each tab keeps its own text: the server's box starts empty, and hers keeps it.
    let mara = chat::Scope::Private("uid-2".into());
    let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Server)));
    assert!(app.server().chat.draft.is_empty());
    let _ = app.update(Message::Chat(chat::Action::Target(mara)));
    assert_eq!(app.server().chat.draft, "still there?");
    // One Feed has one box, and what is being written goes to whom the list there names.
    let _ = app.update(Message::Chat(chat::Action::Layout(chat::Layout::Feed)));
    let _ = app.update(Message::Chat(chat::Action::Draft("anyone there?".into())));
    let _ = app.update(Message::Chat(chat::Action::SendTo(chat::Scope::Server)));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Chat(client::ChatTarget::Server, text, Some(_)))
            if text == "anyone there?"
    ));
}

#[test]
fn a_refusal_puts_back_the_message_it_names_and_no_other() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let mut send = |app: &mut App, text: &str| {
        let _ = app.update(Message::Chat(chat::Action::Draft(text.into())));
        let _ = app.update(Message::Chat(chat::Action::Send));
        match commands.try_recv() {
            Ok(client::Command::Chat(_, _, Some(number))) => number,
            _ => panic!("The message should have gone out with its number"),
        }
    };
    let first = send(&mut app, "meet at the gate");
    let second = send(&mut app, "bring potions");
    assert_ne!(first, second);
    // Refused, something the chat didn't send, such as a card told in the channel, takes
    // back neither.
    let _ = app.update(Message::Backend(
        id,
        client::Event::ChatRefused(None, "The server rejected it: flood".into()),
    ));
    assert!(app.server().chat.draft.is_empty());
    let _ = app.update(Message::Backend(
        id,
        client::Event::ChatRefused(Some(second), "The server denied it".into()),
    ));
    assert_eq!(app.server().chat.draft, "bring potions");
    assert_eq!(
        app.alerts.current().map(|alert| alert.source),
        Some(Source::Chat)
    );
    // The first is still on its way, and shows when the server sends it back.
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Me", "meet at the gate", true),
    ));
    let lines = app.server().chat.shown(chat::Layout::Tabs);
    assert_eq!(
        lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["meet at the gate"]
    );
}

#[test]
fn someone_the_tree_leaves_out_can_be_written_back_to() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let bot = chat::Scope::Private("uid-41".into());
    let _ = app.update(Message::Backend(
        id,
        client::Event::Chat(chat::Incoming {
            scope: bot.clone(),
            own: false,
            sender: 41,
            who: "uid-41".into(),
            uid: String::new(),
            channel: 1,
            from: "Rank Bot".into(),
            peer: "Rank Bot".into(),
            text: "You reached Veteran".into(),
        }),
    ));
    let line = app.server().chat.entries().last().unwrap().id;
    let _ = app.update(Message::Chat(chat::Action::MessageFrom(line)));
    assert_eq!(app.server().chat.target, bot);
    let _ = app.update(Message::Chat(chat::Action::Draft("!rank".into())));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Chat(client::ChatTarget::Client(41), text, Some(_)))
            if text == "!rank"
    ));
    // Their poke is answered the same way.
    let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Channel)));
    let _ = app.update(Message::Backend(
        id,
        client::Event::Poked {
            from: "Rank Bot".into(),
            key: "uid-41".into(),
            sender: 41,
            message: String::new(),
        },
    ));
    let _ = app.update(Message::OpenPokeChat("uid-41".into()));
    assert_eq!(app.server().chat.target, bot);
    // Someone the tree shows has their number now: they have gone.
    let mut state = app.server().state.clone();
    state.channels[1].members.push(client::Member {
        id: 41,
        uid: "uid-50".into(),
        name: "Nora".into(),
        ..Default::default()
    });
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    let _ = app.update(Message::Chat(chat::Action::Draft("still there?".into())));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(commands.try_recv().is_err());
    assert_eq!(app.server().chat.draft, "still there?");
}

#[test]
fn a_folded_chat_opens_where_a_private_message_waits() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let mara = chat::Scope::Private("uid-2".into());
    let theo = chat::Scope::Private("uid-3".into());
    let open = |app: &mut App| {
        let _ = app.update(Message::ChatOpen(true));
        let target = app.server().chat.target.clone();
        let _ = app.update(Message::ChatOpen(false));
        target
    };
    let _ = app.update(Message::ChatOpen(false));
    let said = |scope: &chat::Scope, from: &str| {
        Message::Backend(id, chat_event(scope.clone(), from, "hi", false))
    };
    // A busy channel doesn't hide the message the button counts.
    let _ = app.update(said(&chat::Scope::Channel, "Theo"));
    let _ = app.update(said(&mara, "Mara"));
    assert_eq!(open(&mut app), mara);
    // Of two, the one that was open.
    let _ = app.update(said(&theo, "Theo"));
    let _ = app.update(said(&mara, "Mara"));
    assert_eq!(open(&mut app), mara);
    assert_eq!(open(&mut app), theo);
    // With none, what the channel has; with nothing at all it stays where it was.
    let _ = app.update(said(&chat::Scope::Channel, "Theo"));
    assert_eq!(open(&mut app), chat::Scope::Channel);
    assert_eq!(open(&mut app), chat::Scope::Channel);
}

#[test]
fn a_line_opens_a_chat_with_whoever_wrote_it_not_whoever_has_the_name() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let said_by = |who: &str, from: &str, text: &str| match chat_event(
        chat::Scope::Channel,
        from,
        text,
        false,
    ) {
        client::Event::Chat(line) => client::Event::Chat(chat::Incoming {
            who: who.into(),
            ..line
        }),
        _ => unreachable!(),
    };
    let _ = app.update(Message::Backend(id, said_by("uid-2", "Mara", "gg")));
    let mara = app.server().chat.entries().last().unwrap().clone();
    let _ = app.update(Message::Chat(chat::Action::MessageFrom(mara.id)));
    assert_eq!(
        app.server().chat.target,
        chat::Scope::Private("uid-2".into())
    );
    // An earlier Theo, who has left: the Theo in the tree now is someone else.
    let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Channel)));
    let _ = app.update(Message::Backend(id, said_by("uid-9", "Theo", "brb")));
    let theo = app.server().chat.entries().last().unwrap().clone();
    let _ = app.update(Message::Chat(chat::Action::MessageFrom(theo.id)));
    assert_eq!(app.server().chat.target, chat::Scope::Channel);
    // What the two of you wrote each other can still be read, under his name, though the
    // Theo who has his client number now can't be written to there.
    let private = chat::Scope::Private("uid-9".into());
    let _ = app.update(Message::Backend(
        id,
        client::Event::Poked {
            from: "Theo".into(),
            key: "uid-9".into(),
            sender: 3,
            message: "you there?".into(),
        },
    ));
    let _ = app.update(Message::Chat(chat::Action::MessageFrom(theo.id)));
    assert_eq!(app.server().chat.target, private);
    assert_eq!(app.server().chat.peer("uid-9").unwrap().name, "Theo");
    assert!(app.chat_target(&private).is_none());
}

#[test]
fn one_feed_shows_what_you_wrote_with_someone_who_has_left_and_keeps_your_message() {
    let (mut app, _commands) = session_fixture();
    app.chat_options.layout = chat::Layout::Feed;
    let id = app.active.unwrap();
    let gone = chat::Scope::Private("uid-9".into());
    let _ = app.update(Message::Backend(
        id,
        chat_event(gone.clone(), "Mara", "brb", false),
    ));
    let line = app.server().chat.entries().last().unwrap().id;
    let _ = app.update(Message::Chat(chat::Action::Draft("gg everyone".into())));
    for press in [
        chat::Action::MessageFrom(line),
        chat::Action::Target(gone.clone()),
    ] {
        let _ = app.update(Message::Chat(press));
        let chat = &app.server().chat;
        assert_eq!(chat.filter, chat::Filter::Only(gone.clone()));
        // The box still writes to the channel, with what was in it.
        assert_eq!(chat.target, chat::Scope::Channel);
        assert_eq!(chat.draft, "gg everyone");
        let _ = app.update(Message::Chat(chat::Action::Filter(chat::Filter::All)));
    }
    // Closed, it opens from one of its lines under the name that stands there.
    let _ = app.update(Message::Chat(chat::Action::ClosePeer("uid-9".into())));
    assert!(app.server().chat.peer("uid-9").is_none());
    let _ = app.update(Message::Chat(chat::Action::Target(gone)));
    assert_eq!(app.server().chat.peer("uid-9").unwrap().name, "Mara");
}

#[test]
fn a_poke_from_someone_who_has_left_still_opens_what_you_wrote_each_other() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    // The tree has shown Mara, so once she leaves it she has left the server.
    let mut state = app.server().state.clone();
    let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
    let _ = app.update(Message::Backend(
        id,
        client::Event::Poked {
            from: "Mara".into(),
            key: "uid-2".into(),
            sender: 2,
            message: String::new(),
        },
    ));
    for channel in state.channels.iter_mut().chain(state.current.as_mut()) {
        channel.members.retain(|member| member.id != 2);
    }
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    let _ = app.update(Message::OpenPokeChat("uid-2".into()));
    let mara = chat::Scope::Private("uid-2".into());
    assert_eq!(app.server().chat.target, mara);
    let _ = app.update(Message::Chat(chat::Action::Draft("hm?".into())));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(commands.try_recv().is_err(), "The box is locked");
    assert_eq!(app.server().chat.draft, "hm?");
}

#[test]
fn a_message_refused_while_the_next_is_written_waits_to_be_sent_again() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let mut sent = |app: &mut App, action: chat::Action| {
        let _ = app.update(Message::Chat(action));
        match commands.try_recv() {
            Ok(client::Command::Chat(client::ChatTarget::Channel, text, Some(number))) => {
                (text, number)
            }
            _ => panic!("it should have gone to the channel"),
        }
    };
    let refuse = |app: &mut App, number| {
        let refused = client::Event::ChatRefused(Some(number), "flood".into());
        let _ = app.update(Message::Backend(id, refused));
    };
    let unsent = |app: &App| -> Vec<(u64, String)> {
        let lines = app.server().chat.entries();
        lines
            .filter(|line| line.kind == chat::Kind::Unsent)
            .map(|line| (line.id, line.text.clone()))
            .collect()
    };
    let address = "logs: https://example.org/logs";
    let _ = app.update(Message::Chat(chat::Action::Draft(address.into())));
    let (_, number) = sent(&mut app, chat::Action::Send);
    let _ = app.update(Message::Chat(chat::Action::Draft("next".into())));
    refuse(&mut app, number);
    assert_eq!(app.server().chat.draft, "next");
    let lines = unsent(&app);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].1, address, "As it was typed");

    // Sent again it is on its way like any other, and turned away again it waits again.
    let (text, number) = sent(&mut app, chat::Action::Retry(lines[0].0));
    assert_eq!(text, "logs: [URL]https://example.org/logs[/URL]");
    assert!(unsent(&app).is_empty());
    refuse(&mut app, number);
    let line = unsent(&app)[0].0;
    let (_, _) = sent(&mut app, chat::Action::Retry(line));
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Me", address, true),
    ));
    let lines: Vec<_> = app.server().chat.entries().collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].kind, chat::Kind::Message);
    assert_eq!(app.server().chat.draft, "next");

    // Taken out instead, it is gone. Any other line stays where it is.
    let _ = app.update(Message::Chat(chat::Action::Draft("one".into())));
    let (_, number) = sent(&mut app, chat::Action::Send);
    let _ = app.update(Message::Chat(chat::Action::Draft("two".into())));
    refuse(&mut app, number);
    for line in app
        .server()
        .chat
        .entries()
        .map(|line| line.id)
        .collect::<Vec<_>>()
    {
        let _ = app.update(Message::Chat(chat::Action::Discard(line)));
    }
    let lines: Vec<_> = app.server().chat.entries().collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].kind, chat::Kind::Message);
}

#[test]
fn what_goes_out_of_a_narrowed_feed_is_seen() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::Chat(chat::Action::Layout(chat::Layout::Feed)));
    let (mara, theo) = (
        chat::Scope::Private("uid-2".into()),
        chat::Scope::Private("uid-3".into()),
    );
    for (scope, from) in [(&theo, "Theo"), (&mara, "Mara")] {
        let event = chat_event(scope.clone(), from, "psst", false);
        let _ = app.update(Message::Backend(id, event));
    }
    // Among the private messages the box answers the last one, not the channel.
    let _ = app.update(Message::Chat(chat::Action::Filter(chat::Filter::Private)));
    let _ = app.update(Message::Chat(chat::Action::Draft("yes?".into())));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Chat(client::ChatTarget::Client(2), _, _))
    ));
    assert_eq!(app.server().chat.filter, chat::Filter::Private);
    // A message to her sent from among the server's lines would vanish: the feed widens.
    let _ = app.update(Message::Chat(chat::Action::Filter(chat::Filter::Server)));
    let _ = app.update(Message::Chat(chat::Action::Draft("still here".into())));
    assert_eq!(app.server().chat.filter, chat::Filter::Server);
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Chat(client::ChatTarget::Client(2), _, _))
    ));
    assert_eq!(app.server().chat.filter, chat::Filter::All);
    // Looking at another conversation with a message begun: it stays hers, and the keyboard
    // isn't taken to it.
    let _ = app.update(Message::Chat(chat::Action::Draft("about tonight".into())));
    app.ui.chat_input.focused = false;
    let _ = app.update(Message::Chat(chat::Action::Narrow(theo.clone())));
    assert_eq!(app.server().chat.target, mara);
    assert!(!app.ui.chat_input.focused);
    let _ = app.update(Message::Chat(chat::Action::Draft(String::new())));
    let _ = app.update(Message::Chat(chat::Action::Narrow(theo.clone())));
    assert_eq!(app.server().chat.target, theo);
    assert!(app.ui.chat_input.focused);
}

#[test]
fn another_conversation_opens_at_its_newest_line_and_is_read() {
    let (mut app, _commands) = session_fixture();
    let first = app.active.unwrap();
    let mara = chat::Scope::Private("uid-2".into());
    let _ = app.update(Message::Backend(
        first,
        chat_event(chat::Scope::Channel, "Theo", "back", false),
    ));
    // Reading back in the channel, what arrives waits, there and in the other tabs.
    app.ui.chat_back = true;
    app.server_mut().chat.earlier = 300;
    for (scope, from) in [(chat::Scope::Channel, "Theo"), (mara.clone(), "Mara")] {
        let event = chat_event(scope, from, "hi", false);
        let _ = app.update(Message::Backend(first, event));
    }
    assert_eq!(app.server().chat.unread(&chat::Scope::Channel), 1);
    assert!(app.ui.chat_back, "More lines leave you where you read");
    let _ = app.update(Message::Chat(chat::Action::Target(mara.clone())));
    assert_eq!(app.server().chat.unread(&mara), 0);
    assert!(!app.ui.chat_back);
    assert_eq!(app.server().chat.earlier, 0);

    // The same when the chat of another server takes its place.
    app.ui.chat_back = true;
    let (sender, _other) = mpsc::channel(4);
    let second = live(&mut app, sender);
    app.server_mut().connected = true;
    assert!(!app.ui.chat_back);
    app.ui.chat_back = true;
    let event = chat_event(mara.clone(), "Mara", "still there?", false);
    let _ = app.update(Message::Backend(first, event));
    app.activate(Some(first));
    assert!(!app.ui.chat_back);
    assert_eq!(app.server().chat.unread(&mara), 0);
    assert_ne!(first, second);
}

#[test]
fn the_servers_welcome_shows_once_in_its_conversation() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let welcome = || client::Event::Welcome {
        server: "Zirkumflex".into(),
        lines: vec![
            "Welcome to [b]Zirkumflex[/b]".into(),
            "Maintenance on Sunday".into(),
        ],
    };
    let _ = app.update(Message::Backend(id, welcome()));
    // Back after a dropped connection, the server says it again.
    let _ = app.update(Message::Backend(id, welcome()));
    let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Server)));
    let lines = app.server().chat.shown(chat::Layout::Tabs);
    assert_eq!(
        lines
            .iter()
            .map(|line| (line.kind, line.from.as_str(), line.text.as_str()))
            .collect::<Vec<_>>(),
        [
            (chat::Kind::Notice, "Zirkumflex", "Welcome to Zirkumflex"),
            (chat::Kind::Notice, "Zirkumflex", "Maintenance on Sunday"),
        ]
    );
    assert!(lines[0].other().is_none(), "The server can't be written to");
}

#[test]
fn a_reply_on_a_pokes_card_goes_to_them_and_leaves_the_message_box_alone() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let poke = |app: &mut App| {
        let _ = app.update(Message::Backend(
            id,
            client::Event::Poked {
                from: "Mara".into(),
                key: "uid-2".into(),
                sender: 2,
                message: "raid?".into(),
            },
        ));
    };
    poke(&mut app);
    let _ = app.update(Message::Chat(chat::Action::Draft("gg every".into())));
    let _ = app.update(Message::SendPokeReply);
    assert!(commands.try_recv().is_err(), "nothing written yet");
    let _ = app.update(Message::PokeReply("two minutes".into()));
    let _ = app.update(Message::SendPokeReply);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Chat(client::ChatTarget::Client(2), text, Some(_)))
            if text == "two minutes"
    ));
    assert!(app.server().pokes.is_empty() && !app.ui.poke_reply.focused);
    let chat = &app.server().chat;
    assert_eq!(chat.target, chat::Scope::Channel);
    assert_eq!(chat.draft, "gg every");

    // The chat takes over what was begun on the card.
    let _ = app.update(Message::Chat(chat::Action::Draft(String::new())));
    poke(&mut app);
    let _ = app.update(Message::PokeReply("actually".into()));
    let _ = app.update(Message::OpenPokeChat("uid-2".into()));
    let chat = &app.server().chat;
    assert_eq!(chat.target, chat::Scope::Private("uid-2".into()));
    assert_eq!(chat.draft, "actually");
    assert!(app.server().pokes.is_empty());

    // Under what waits in the box for them already.
    poke(&mut app);
    let _ = app.update(Message::PokeReply("in five".into()));
    let _ = app.update(Message::OpenPokeChat("uid-2".into()));
    assert_eq!(app.server().chat.draft, "actually\nin five");
    assert!(app.server().pokes.is_empty());

    // With no room for it there, the card keeps it.
    let long = "a".repeat(chat::MAX_BYTES);
    let _ = app.update(Message::Chat(chat::Action::Draft(long.clone())));
    poke(&mut app);
    let _ = app.update(Message::PokeReply("in ten".into()));
    let _ = app.update(Message::OpenPokeChat("uid-2".into()));
    assert_eq!(app.server().chat.draft, long);
    assert_eq!(app.server().pokes.draft(), "in ten");
}

#[test]
fn a_poke_reads_as_the_chat_shows_it() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::Backend(
        id,
        client::Event::Poked {
            from: "Mara".into(),
            key: "uid-2".into(),
            sender: 2,
            message: "[b]raid[/b] at [URL=https://example.org/raid]the gate[/URL]".into(),
        },
    ));
    let words = "raid at the gate (https://example.org/raid)";
    assert_eq!(app.server().pokes[0].message, words);
    assert_eq!(app.server().chat.entries().last().unwrap().text, words);
}

#[test]
fn up_in_the_empty_box_brings_back_your_last_message() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::Chat(chat::Action::Recall));
    assert!(app.server().chat.draft.is_empty(), "Nothing said yet");
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Me", "brb 5", true),
    ));
    let _ = app.update(Message::Chat(chat::Action::Recall));
    assert_eq!(app.server().chat.draft, "brb 5");
    // Text being written isn't replaced.
    let _ = app.update(Message::Chat(chat::Action::Draft("back".into())));
    let _ = app.update(Message::Chat(chat::Action::Recall));
    assert_eq!(app.server().chat.draft, "back");
}

#[test]
fn a_line_that_names_you_sounds_in_the_background_like_a_private_one() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let mut state = app.server().state.clone();
    for channel in state.channels.iter_mut().chain(state.current.as_mut()) {
        for member in channel.members.iter_mut().filter(|member| member.is_self) {
            member.name = "Alex Moreau".into();
        }
    }
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    let _ = app.update(Message::WindowFocus(false));
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "anyone up for a raid?", false),
    ));
    assert!(!app.played_sounds.contains(&sounds::Sound::PrivateMessage));
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "alex, you in?", false),
    ));
    assert!(app.played_sounds.contains(&sounds::Sound::PrivateMessage));
    let chat = &app.server().chat;
    let marked: Vec<_> = chat.entries().filter(|entry| entry.mention).collect();
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0].text, "alex, you in?");
}

#[test]
fn unread_counts_follow_what_the_chat_column_shows() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let mara = chat::Scope::Private("uid-2".into());
    assert!(!app.chat_options.hidden);
    // Tabs is on the channel: its lines are read as they arrive, a private one is not.
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "back", false),
    ));
    let _ = app.update(Message::Backend(
        id,
        chat_event(mara.clone(), "Mara", "psst", false),
    ));
    let chat = &app.server().chat;
    assert_eq!(
        (chat.unread(&chat::Scope::Channel), chat.unread(&mara)),
        (0, 1)
    );
    assert_eq!(chat.shown(chat::Layout::Tabs)[0].place, "Lobby");
    assert!(app.ui.chat_toast.is_none(), "The column is showing");
    // Opening her tab reads it.
    let _ = app.update(Message::Chat(chat::Action::Target(mara.clone())));
    assert_eq!(app.server().chat.unread(&mara), 0);
    // One Feed shows everything, so nothing arrives unread.
    let _ = app.update(Message::Chat(chat::Action::Layout(chat::Layout::Feed)));
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Server, "Lukas", "restart at 4", false),
    ));
    assert_eq!(app.server().chat.unread_public(), 0);
    // Narrowed to the channel, a server line waits.
    let _ = app.update(Message::Chat(chat::Action::Filter(chat::Filter::Channel)));
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Server, "Lukas", "really", false),
    ));
    assert_eq!(app.server().chat.unread(&chat::Scope::Server), 1);
}

#[test]
fn messages_in_the_background_wait_unread_and_private_ones_sound() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let mara = chat::Scope::Private("uid-2".into());
    let _ = app.update(Message::WindowFocus(false));
    assert!(!app.chat_showing());
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "back", false),
    ));
    assert_eq!(app.server().chat.unread(&chat::Scope::Channel), 1);
    assert!(
        !app.played_sounds.contains(&sounds::Sound::PrivateMessage),
        "Channel messages only wait"
    );
    let _ = app.update(Message::Backend(
        id,
        chat_event(mara.clone(), "Mara", "psst", false),
    ));
    assert_eq!(app.server().chat.unread(&mara), 1);
    assert!(app.played_sounds.contains(&sounds::Sound::PrivateMessage));
    // Back in front, the conversation on screen is read.
    let _ = app.update(Message::WindowFocus(true));
    assert!(app.chat_showing());
    assert_eq!(app.server().chat.unread(&chat::Scope::Channel), 0);
    let sounds = |app: &mut App, text: &str| {
        app.played_sounds.clear();
        let line = chat_event(mara.clone(), "Mara", text, false);
        let _ = app.update(Message::Backend(id, line));
        app.played_sounds.len()
    };
    assert_eq!(sounds(&mut app, "again"), 1, "Her tab isn't the open one");
    let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Private(
        "uid-2".into(),
    ))));
    assert_eq!(sounds(&mut app, "here"), 0, "In front, the chat shows it");
    let _ = app.update(Message::ChatOpen(false));
    assert_eq!(sounds(&mut app, "still?"), 1, "Folded away, it doesn't");
    // Hidden in the tray counts as the background too.
    app.window_hidden = true;
    assert!(!app.chat_showing());
}

#[test]
fn a_folded_chat_shows_messages_and_counts_what_waits() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let mara = chat::Scope::Private("uid-2".into());
    let _ = app.update(Message::Chat(chat::Action::Toggle));
    assert!(app.chat_options.hidden);
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Me", "my own line", true),
    ));
    assert!(app.ui.chat_toast.is_none(), "Your own lines never pop up");
    assert_eq!(app.server().chat.unread_public(), 0);
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "anyone?", false),
    ));
    assert_eq!(app.ui.chat_toast.as_ref().unwrap().entry.text, "anyone?");
    assert_eq!(app.server().chat.unread_public(), 1);
    // Only private ones pop up when asked; the rest still light the dot.
    let _ = app.update(Message::Chat(chat::Action::DismissToast));
    let _ = app.update(Message::Chat(chat::Action::Options(settings::Chat {
        popups_private_only: true,
        ..app.chat_options
    })));
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "hello?", false),
    ));
    assert!(app.ui.chat_toast.is_none());
    assert_eq!(app.server().chat.unread_public(), 2);
    let _ = app.update(Message::Backend(
        id,
        chat_event(mara.clone(), "Mara", "psst", false),
    ));
    assert_eq!(app.ui.chat_toast.as_ref().unwrap().entry.scope, mara);
    // Its card opens the chat on that conversation, ready to type.
    let _ = app.update(Message::Chat(chat::Action::Open(mara.clone())));
    assert!(app.ui.chat_toast.is_none() && app.ui.chat_input.focused);
    assert!(!app.chat_options.hidden);
    assert_eq!(app.server().chat.target, mara);
    assert_eq!(app.server().chat.unread(&mara), 0);
    assert_eq!(
        app.server().chat.unread_public(),
        2,
        "The channel tab isn't open"
    );
    let _ = app.update(Message::Chat(chat::Action::Open(chat::Scope::Channel)));
    assert!(!app.chat_options.hidden);
    assert_eq!(app.server().chat.unread_public(), 0);
}

#[test]
fn a_message_on_another_server_waits_without_a_pop_up() {
    let (mut app, _commands) = session_fixture();
    let first = app.active.unwrap();
    let (sender, _other) = mpsc::channel(4);
    let second = live(&mut app, sender);
    app.server_mut().connected = true;
    let _ = app.update(Message::Chat(chat::Action::Toggle));
    let mara = chat::Scope::Private("uid-2".into());
    let _ = app.update(Message::Backend(
        first,
        chat_event(mara.clone(), "Mara", "hi", false),
    ));
    assert!(app.ui.chat_toast.is_none());
    assert_eq!(app.session(first).unwrap().chat.unread_private(), 1);
    assert_eq!(app.session(second).unwrap().chat.unread_private(), 0);
}

#[test]
fn changing_channel_leaves_the_old_one_as_history() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    // The fixture is already in the Lobby; tell the chat as a State event would.
    let state = app.server().state.clone();
    let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
    let _ = app.update(Message::Backend(
        id,
        chat_event(chat::Scope::Channel, "Theo", "in the lobby", false),
    ));
    let mut moved = state.clone();
    moved.current = Some(moved.channels[1].clone());
    let _ = app.update(Message::Backend(id, client::Event::State(moved)));
    let chat = &app.server().chat;
    assert!(
        chat.shown(chat::Layout::Tabs).is_empty(),
        "Games starts empty"
    );
    assert_eq!(chat.past().map(|room| room.id).collect::<Vec<_>>(), [1]);
    // The Lobby's lines can be read but not added to. What was being written in the channel
    // tab waits there meanwhile.
    let _ = app.update(Message::Chat(chat::Action::Draft("hello".into())));
    let _ = app.update(Message::Chat(chat::Action::Target(chat::Scope::Past(1))));
    assert_eq!(app.server().chat.shown(chat::Layout::Tabs).len(), 1);
    assert!(app.server().chat.draft.is_empty());
    let _ = app.update(Message::Chat(chat::Action::Draft("hello".into())));
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(commands.try_recv().is_err());
    // Back in the Lobby its tab is the channel tab again, with the channel's text.
    let _ = app.update(Message::Chat(chat::Action::Draft(String::new())));
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert_eq!(app.server().chat.target, chat::Scope::Channel);
    assert_eq!(app.server().chat.shown(chat::Layout::Tabs).len(), 1);
    assert_eq!(app.server().chat.draft, "hello");
    let _ = app.update(Message::Chat(chat::Action::Send));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Chat(client::ChatTarget::Channel, text, Some(_)))
            if text == "hello"
    ));
}

#[test]
fn pokes_are_kept_in_the_conversation_both_ways() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::OpenPoke(2));
    let _ = app.update(Message::PokeText("Raid now".into()));
    let _ = app.update(Message::SubmitPoke);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Poke(ids, _)) if ids == [2]
    ));
    let _ = app.update(Message::Chat(chat::Action::Message(2)));
    assert!(
        app.server().chat.shown(chat::Layout::Tabs).is_empty(),
        "The server may still refuse it"
    );
    let _ = app.update(Message::Backend(
        id,
        client::Event::PokeSent {
            key: "uid-2".into(),
            name: "Mara".into(),
            message: "Raid now".into(),
        },
    ));
    let _ = app.update(Message::Backend(
        id,
        client::Event::Poked {
            from: "Mara".into(),
            key: "uid-2".into(),
            sender: 2,
            message: "coming".into(),
        },
    ));
    let lines = app.server().chat.shown(chat::Layout::Tabs);
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line.kind == chat::Kind::Poke));
    assert_eq!((lines[0].own, lines[0].text.as_str()), (true, "Raid now"));
    assert_eq!((lines[1].own, lines[1].from.as_str()), (false, "Mara"));
    assert_eq!(
        app.server().chat.unread_private(),
        0,
        "A poke has its own card and chime"
    );
}
