//! What you hear of when the window is elsewhere: notifications, sounds, and the log.

use super::*;

#[test]
fn a_line_for_you_on_another_server_sounds_and_waits_on_its_tile() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    app.window_focused = true;
    app.chat_options.hidden = false;
    let chat = &mut app.server_mut().chat;
    let line = chat.add(
        chat::Scope::Channel,
        chat::Kind::Message,
        false,
        "Mara".into(),
        "Lobby".into(),
        "hey you",
        "21:04".into(),
    );
    let line = line.clone();
    let line = |mention| chat::Entry {
        mention,
        ..line.clone()
    };
    for (id, mention, sounds, waiting) in [
        (second, false, 0, 0),
        (second, true, 1, 1),
        (first, true, 0, 1),
    ] {
        app.played_sounds.clear();
        app.chat_arrived(id, line(mention));
        assert_eq!(app.played_sounds.len(), sounds, "{id:?} {mention}");
        assert_eq!(app.session(second).unwrap().unseen_mentions, waiting);
    }
    let _ = app.update(Message::SwitchServer(second));
    assert_eq!(app.server().unseen_mentions, 0);
}

#[test]
fn a_background_error_names_its_server_and_leaves_the_active_view_alone() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    app.server_mut().talking = BTreeSet::from([2]);
    let _ = app.update(Message::Backend(
        second,
        client::Event::Warning {
            source: Source::Join,
            detail: "No room".into(),
        },
    ));
    let alert = app.alerts.current().unwrap();
    assert_eq!(alert.server.as_deref(), Some("Second"));
    assert_eq!(alert.source, Source::Join);
    let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
    // Its connection dropping takes it off the rail and nothing else.
    let _ = app.update(Message::Backend(
        second,
        client::Event::Status("Lost".into()),
    ));
    let _ = app.update(Message::Backend(
        second,
        client::Event::Stopped(Some((Source::Connection, "Kicked".into()))),
    ));
    assert_eq!(app.active, Some(first));
    assert_eq!(app.server().talking, BTreeSet::from([2]));
    assert!(app.server().connected);
    assert_eq!(
        app.alerts.current().unwrap().server.as_deref(),
        Some("Second")
    );
    assert!(app.session(second).is_none());
    // An event from a server that has gone is dropped.
    let _ = app.update(Message::Backend(
        second,
        client::Event::Status("Late".into()),
    ));
    assert_eq!(app.sessions.len(), 1);
}

#[test]
fn a_poke_on_a_background_server_counts_and_clears_on_switch() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    for from in ["Mara", "Theo"] {
        let _ = app.update(Message::Backend(
            second,
            client::Event::Poked {
                key: "uid-9".into(),
                from: from.into(),
                sender: 9,
                message: String::new(),
            },
        ));
    }
    assert_eq!(app.session(second).unwrap().unseen_pokes, 2);
    assert!(
        app.server().pokes.is_empty(),
        "no card over the active view"
    );
    let _ = app.update(Message::SwitchServer(second));
    assert_eq!(app.session(second).unwrap().unseen_pokes, 0);
    assert_eq!(app.server().pokes.len(), 2, "still there to read");
    // On the active server it's the usual notification, with no marker.
    let _ = app.update(Message::Backend(
        second,
        client::Event::Poked {
            key: "uid-9".into(),
            from: "Noor".into(),
            sender: 9,
            message: String::new(),
        },
    ));
    assert_eq!(app.session(second).unwrap().unseen_pokes, 0);
    let _ = app.update(Message::SwitchServer(first));
    assert_eq!(app.session(first).unwrap().unseen_pokes, 0);
}

#[test]
fn joining_and_being_moved_sound_different_and_connecting_is_silent() {
    use sounds::Sound::{JoinedChannel, MovedChannel};
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let channels = app.server().state.channels.clone();
    let home = app.server().state.current.clone().unwrap();
    let other = channels.iter().find(|c| c.id != home.id).unwrap().clone();
    let arrive = |app: &mut App, channel: Option<client::Channel>| {
        let mut state = app.server().state.clone();
        state.current = channel;
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
    };

    arrive(&mut app, Some(other.clone()));
    assert_eq!(app.played_sounds, [MovedChannel], "nobody asked for this");
    app.played_sounds.clear();

    app.server_mut().expected_channel = Some(home.id);
    arrive(&mut app, Some(home.clone()));
    assert_eq!(app.played_sounds, [JoinedChannel]);
    app.played_sounds.clear();

    arrive(&mut app, Some(home.clone()));
    assert!(app.played_sounds.is_empty(), "no change");
    arrive(&mut app, None);
    arrive(&mut app, Some(other.clone()));
    assert!(app.played_sounds.is_empty(), "connecting isn't a move");

    app.server_mut().quiet_channel_change = true;
    arrive(&mut app, Some(home));
    assert!(app.played_sounds.is_empty(), "returning after an update");
}

#[test]
fn being_kicked_from_your_channel_is_not_heard_as_a_move_as_well() {
    use sounds::Sound::{KickedFromChannel, MovedChannel};
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let home = app.server().state.current.clone().unwrap();
    let channels = app.server().state.channels.clone();
    let other = channels.iter().find(|c| c.id != home.id).unwrap().clone();
    let arrive = |app: &mut App, channel: client::Channel| {
        let mut state = app.server().state.clone();
        state.current = Some(channel);
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
    };
    let kicked = client::Activity {
        kind: client::ActivityKind::KickedFromChannel,
        name: "Jan".into(),
        uid: String::new(),
        by: client::By::default(),
        channel: other.name.clone(),
        is_self: true,
        entered_yours: false,
        left_yours: true,
    };
    let _ = app.update(Message::Backend(id, client::Event::Activity(vec![kicked])));
    arrive(&mut app, other);
    assert_eq!(app.played_sounds, [KickedFromChannel]);
    arrive(&mut app, home);
    assert_eq!(
        app.played_sounds,
        [KickedFromChannel, MovedChannel],
        "the next move is heard again"
    );
}

#[test]
fn a_request_to_watch_sounds_and_in_the_background_flashes_and_toasts() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let publish = |app: &mut App, requests: &[u16]| {
        let status = streaming::publishing::Status {
            key: 1,
            active: true,
            live: true,
            requests: requests.iter().map(|r| (*r, format!("R{r}"))).collect(),
            ..Default::default()
        };
        let event = streaming::Event::Publishing(status);
        let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
    };
    publish(&mut app, &[]);
    app.played_sounds.clear();
    publish(&mut app, &[4]);
    assert_eq!(app.played_sounds, [sounds::Sound::WatchRequested]);
    assert!(app.shown_toasts.is_empty(), "The window is in front");
    app.played_sounds.clear();
    publish(&mut app, &[4]);
    assert!(app.played_sounds.is_empty(), "Only a new request sounds");
    let _ = app.update(Message::WindowFocus(false));
    publish(&mut app, &[4, 5]);
    assert_eq!(app.shown_toasts, ["R5 asked to watch your stream"]);
}

#[test]
fn every_poke_notifies_in_front_or_in_the_background() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let poke = |app: &mut App| {
        let _ = app.update(Message::Backend(
            id,
            client::Event::Poked {
                from: "Mara".into(),
                key: "uid-2".into(),
                sender: 2,
                message: "look".into(),
            },
        ));
    };
    poke(&mut app);
    assert_eq!(app.shown_toasts, ["Mara poked you"], "in front too");
    let _ = app.update(Message::WindowFocus(false));
    poke(&mut app);
    poke(&mut app);
    assert_eq!(app.shown_toasts.len(), 3, "no wait between pokes");
}

#[test]
fn one_notification_a_conversation_says_who_wrote_while_the_window_is_away() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let mara = chat::Scope::Private("uid-2".into());
    let theo = chat::Scope::Private("uid-3".into());
    let write = |app: &mut App, scope: &chat::Scope, from: &str| {
        let _ = app.update(Message::Backend(
            id,
            chat_event(scope.clone(), from, "the words stay here", false),
        ));
    };
    let unread = |app: &App| app.tray_status().map_or(0, |status| status.unread);
    // In front there is nothing to say, and behind other windows its taskbar button flashes.
    write(&mut app, &mara, "Mara");
    assert_eq!(unread(&app), 0);
    let _ = app.update(Message::WindowFocus(false));
    write(&mut app, &mara, "Mara");
    assert!(app.shown_toasts.is_empty());
    // In the tray it has none.
    app.window_hidden = true;
    write(&mut app, &mara, "Mara");
    write(&mut app, &mara, "Mara");
    write(&mut app, &theo, "Theo");
    write(&mut app, &chat::Scope::Channel, "Lukas");
    assert_eq!(
        app.shown_toasts,
        ["Mara sent you a message", "Theo sent you a message"],
        "each at once, whatever the last notification was, and nobody twice"
    );
    if tray::SUPPORTED {
        assert_eq!(
            unread(&app),
            4,
            "the channel's own lines aren't for you alone"
        );
    }
    // Someone names you in the channel.
    let mut entry = app.server().chat.entries().last().unwrap().clone();
    entry.mention = true;
    app.chat_arrived(id, entry);
    assert_eq!(app.shown_toasts.last().unwrap(), "Lukas mentioned you");
    // Back at the window it starts over, and the notifications go.
    assert_eq!(app.toast_links.len(), 3);
    let _ = app.update(Message::WindowFocus(true));
    assert_eq!(unread(&app), 0);
    assert!(app.toast_links.is_empty());
    app.hide_window();
    write(&mut app, &mara, "Mara");
    assert_eq!(app.shown_toasts.len(), 4);
    // Switched off, the tray's mark stays.
    let _ = app.update(Message::TellOfMessages(false));
    write(&mut app, &theo, "Theo");
    assert_eq!(app.shown_toasts.len(), 4);
    if tray::SUPPORTED {
        assert_eq!(unread(&app), 2);
    }
    // Nothing waits on a server you've left, and what it left in the notification centre
    // goes when you're back.
    let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    assert_eq!(unread(&app), 0);
    assert_eq!(app.toast_links.len(), 1);
    let _ = app.update(Message::WindowFocus(true));
    assert!(app.toast_links.is_empty());
}

#[test]
fn a_notification_goes_once_what_it_said_is_dealt_with() {
    use streaming::publishing::Status;
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::WindowFocus(false));
    let poke = |app: &mut App, from: &str, key: &str| {
        let _ = app.update(Message::Backend(
            id,
            client::Event::Poked {
                from: from.into(),
                key: key.into(),
                sender: 2,
                message: String::new(),
            },
        ));
    };
    poke(&mut app, "Mara", "uid-2");
    poke(&mut app, "Theo", "uid-3");
    let [mara, theo] = <[String; 2]>::try_from(app.toast_links.clone()).unwrap();
    // Back at the window, its card is still to be closed.
    let _ = app.update(Message::WindowFocus(true));
    assert_eq!(app.toast_links, [mara, theo.clone()]);
    let _ = app.update(Message::DismissPoke("uid-2".into()));
    assert_eq!(app.toast_links, [theo]);
    let _ = app.update(Message::OpenPokeChat("uid-3".into()));
    assert!(app.toast_links.is_empty());

    // The server went away meanwhile, and the card with it: it waits until you are back.
    let _ = app.update(Message::WindowFocus(false));
    poke(&mut app, "Mara", "uid-2");
    let (_other, _more) = connection(&mut app);
    let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    assert_eq!(app.toast_links.len(), 1);
    let _ = app.update(Message::WindowFocus(true));
    assert!(app.toast_links.is_empty());

    // A request to watch, answered or withdrawn.
    let id = app.active.unwrap();
    let asking = |app: &mut App, who: &[u16]| {
        let status = Status {
            key: 1,
            active: true,
            live: true,
            requests: who.iter().map(|who| (*who, format!("R{who}"))).collect(),
            ..Default::default()
        };
        let event = client::Event::Streaming(streaming::Event::Publishing(status));
        let _ = app.update(Message::Backend(id, event));
    };
    let _ = app.update(Message::WindowFocus(false));
    app.last_toast = None;
    asking(&mut app, &[4, 5]);
    assert_eq!(app.toast_links.len(), 1);
    asking(&mut app, &[5]);
    assert_eq!(app.toast_links.len(), 1, "the other still waits");
    asking(&mut app, &[]);
    assert!(app.toast_links.is_empty());

    // Your microphone, muted from the tray, and a can you have had.
    app.hide_window();
    app.server_mut().connected = true;
    let _ = app.update(Message::Mute);
    assert!(!app.server().muted);
    app.microphone_came_on(id);
    app.caffeine_low = true;
    app.show_toast(Toast {
        title: String::new(),
        body: String::new(),
        about: notify::About::Caffeine,
    });
    assert_eq!(app.toast_links.len(), 2);
    let _ = app.update(Message::Mute);
    assert_eq!(app.toast_links.len(), 1);
    let _ = app.update(Message::CaffeineLowClose(false));
    assert!(app.toast_links.is_empty());
}

#[test]
fn a_click_on_a_notification_opens_what_it_was_about() {
    let (mut app, _commands) = session_fixture();
    let first = app.active.unwrap();
    let mara = chat::Scope::Private("uid-2".into());
    app.hide_window();
    let _ = app.update(Message::Backend(
        first,
        chat_event(mara.clone(), "Mara", "psst", false),
    ));
    // Meanwhile another server is on screen, on a page without a chat, under Settings.
    let (second, _more) = connection(&mut app);
    app.server_mut().connected = true;
    let _ = app.update(Message::ShowTab(Tab::Statistics));
    app.open_settings(SettingsPage::Audio);
    for made_up in ["flexspeak-notice://open/0/1", "nonsense"] {
        let _ = app.update(Message::OpenNotice(made_up.into()));
        assert_eq!(app.active, Some(second));
        assert!(app.settings_page.is_some(), "only the window comes forward");
    }
    let link = app.toast_links[0].clone();
    let _ = app.update(Message::OpenNotice(link.clone()));
    assert_eq!(app.active, Some(first));
    assert!(app.tab == Tab::Home && app.settings_page.is_none());
    assert_eq!(app.server().chat.target, mara);

    // A poke's card comes up over whatever is open, before those that came earlier.
    for (from, key) in [("Theo", "uid-3"), ("Mara", "uid-2")] {
        let _ = app.update(Message::Backend(
            second,
            client::Event::Poked {
                from: from.into(),
                key: key.into(),
                sender: 2,
                message: String::new(),
            },
        ));
    }
    let _ = app.update(Message::OpenNotice(app.toast_links[2].clone()));
    assert_eq!(app.active, Some(second));
    let waiting: Vec<_> = app.server().pokes.iter().map(|poke| &poke.from).collect();
    assert_eq!(waiting, ["Mara", "Theo"]);

    // The server it came from is gone: nothing to go to.
    let _ = app.update(Message::Backend(first, client::Event::Stopped(None)));
    let _ = app.update(Message::OpenNotice(link));
    assert_eq!(app.active, Some(second));
}

#[test]
fn a_click_on_a_request_to_watch_or_on_the_caffeine_notice_goes_to_its_page() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let click = |app: &mut App, about| {
        app.show_toast(Toast {
            title: String::new(),
            body: String::new(),
            about,
        });
        let link = app.toast_links.last().unwrap().clone();
        let _ = app.update(Message::OpenNotice(link));
    };
    app.extras.monster = Some(true);
    app.caffeine_low = true;
    click(&mut app, notify::About::Caffeine);
    assert!(app.tab == Tab::Monster && !app.caffeine_low);
    app.open_settings(SettingsPage::Audio);
    click(&mut app, notify::About::Watch(id));
    assert!(app.tab == Tab::Home && app.settings_page.is_none());
}

#[test]
fn people_arriving_and_leaving_are_logged_with_their_sounds() {
    use client::{Activity, ActivityKind};
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let person = |kind, entered_yours, left_yours| Activity {
        kind,
        name: "Mara".into(),
        uid: "uid-mara".into(),
        by: client::By::default(),
        channel: "Lobby".into(),
        is_self: false,
        entered_yours,
        left_yours,
    };
    let list = vec![
        person(ActivityKind::Moved, true, false),
        person(ActivityKind::Disconnected, false, true),
        person(ActivityKind::Connected, false, false),
    ];
    let _ = app.update(Message::Backend(id, client::Event::Activity(list)));
    assert_eq!(
        app.played_sounds,
        [
            sounds::Sound::PersonMovedIn,
            sounds::Sound::PersonDisconnected
        ],
        "nothing for someone elsewhere on the server"
    );
    let log = &app.server().log;
    assert_eq!(log.len(), 3);
    assert_eq!(log.get(0).unwrap().action, "was moved to Lobby");
    assert_eq!(log.get(1).unwrap().tone, server_log::Tone::Left);
    assert_eq!(log.get(2).unwrap().action, "connected");
}

#[test]
fn the_log_says_who_moved_kicked_or_banned_someone_and_why() {
    use client::ActivityKind::*;
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let mut line = |kind, is_self, reason: &str, ban| {
        let done = client::Activity {
            kind,
            name: "Jan".into(),
            uid: String::new(),
            by: client::By {
                name: "Mara".into(),
                reason: client::Typed(reason.into()),
                ban,
            },
            channel: "Lobby".into(),
            is_self,
            entered_yours: false,
            left_yours: true,
        };
        let _ = app.update(Message::Backend(id, client::Event::Activity(vec![done])));
        let log = &app.server().log;
        log.get(log.len() - 1).unwrap().words()
    };
    assert_eq!(
        line(Moved, false, "", None),
        "Jan was moved to Lobby by Mara"
    );
    assert_eq!(
        line(MovedAway, true, "", None),
        "You were moved out of Lobby by Mara"
    );
    assert_eq!(
        line(KickedFromChannel, true, "Wrong one", None),
        "You were kicked from the channel by Mara: Wrong one"
    );
    assert_eq!(
        line(KickedFromServer, false, "", None),
        "Jan was kicked by Mara"
    );
    let hours = std::time::Duration::from_secs(2 * 60 * 60);
    assert_eq!(
        line(Banned, false, "Spam", Some(hours)),
        "Jan was banned by Mara for 2 hours: Spam"
    );
}

/// The interface shows what people typed; the log file, which can go to somebody else with a
/// problem report, gets none of it.
#[test]
fn nothing_that_was_typed_reaches_the_log_file() {
    use client::{Description, Event, Typed};
    #[derive(Clone, Default)]
    struct Lines(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let secret = || "Marzipan".to_owned();
    let by = || client::By {
        name: secret(),
        reason: Typed(secret()),
        ban: None,
    };
    let hear = |events: Vec<Event>| {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        for event in events {
            let _ = app.update(Message::Backend(id, event));
        }
        app
    };
    let mut state = session_fixture().0.server().state.clone();
    state.channels[0].topic = Typed(secret());
    state.channels[0].members[1].away = Some(Typed(secret()));
    let events = vec![
        Event::State(state),
        Event::ChannelDescription {
            channel: 1,
            description: Description::Text(Typed(secret())),
        },
        Event::NameRefused {
            wanted: secret(),
            still: secret(),
            taken: true,
        },
        // People's names are in there, with debug logging on.
        Event::Activity(vec![client::Activity {
            kind: client::ActivityKind::KickedFromServer,
            name: "Jan".into(),
            uid: String::new(),
            by: client::By {
                name: "Mara".into(),
                ..by()
            },
            channel: "Lobby".into(),
            is_self: true,
            entered_yours: false,
            left_yours: true,
        }]),
        Event::Refused(client::Refusal::Kicked(by())),
        Event::Stopped(Some((Source::Connection, "connection closed".into()))),
    ];
    let logged = |events: Vec<Event>| {
        let lines = Lines::default();
        let writer = lines.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let app = tracing::subscriber::with_default(subscriber, || hear(events));
        let written = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
        (app, written)
    };
    // A line that another test is the first to log, while this one listens, stays off until
    // the next one listens. So this one does so twice.
    logged(events.clone());
    let (app, written) = logged(events);
    for line in [
        "channel description",
        "name refused",
        "activity",
        "refused",
        "stopped",
    ] {
        assert!(written.contains(line), "{line} in {written}");
    }
    assert!(written.contains("Kicked"), "{written}");
    assert!(!written.contains("Marzipan"), "{written}");
    // The card and the Error Log have them.
    assert!(app.alerts.history_text().contains("Marzipan"));
}

#[test]
fn each_thing_that_happens_in_your_channel_has_its_own_sound() {
    use client::ActivityKind::*;
    use sounds::Sound;
    let heard = |kind, is_self, entered_yours, left_yours| {
        activity_sound(&client::Activity {
            kind,
            name: "Mara".into(),
            uid: String::new(),
            by: client::By::default(),
            channel: "Lobby".into(),
            is_self,
            entered_yours,
            left_yours,
        })
    };
    for (kind, sound) in [
        (Connected, Sound::PersonConnected),
        (Moved, Sound::PersonMovedIn),
        (Switched, Sound::PersonJoinedChannel),
        (KickedFromChannel, Sound::PersonKickedIntoChannel),
    ] {
        assert_eq!(heard(kind, false, true, false), Some(sound));
    }
    for (kind, sound) in [
        (Disconnected, Sound::PersonDisconnected),
        (LostConnection, Sound::PersonLostConnection),
        (Moved, Sound::PersonMovedOut),
        (Switched, Sound::PersonLeftChannel),
        (MovedAway, Sound::PersonMovedOut),
        (SwitchedAway, Sound::PersonLeftChannel),
        (KickedFromChannel, Sound::PersonKickedFromChannel),
        (KickedFromServer, Sound::PersonKickedFromServer),
        (Banned, Sound::PersonBanned),
    ] {
        assert_eq!(heard(kind, false, false, true), Some(sound));
    }
    for (kind, sound) in [
        (RecordingStarted, Sound::PersonRecordingStarted),
        (RecordingStopped, Sound::PersonRecordingStopped),
        (Whispered, Sound::WhisperReceived),
    ] {
        assert_eq!(heard(kind, false, true, false), Some(sound));
    }
    for (kind, sound) in [
        (TalkPowerGranted, Sound::TalkPowerGranted),
        (TalkPowerRevoked, Sound::TalkPowerRevoked),
        (ServerGroupAssigned, Sound::ServerGroupAssigned),
        (ServerGroupRevoked, Sound::ServerGroupRevoked),
        (ChannelGroupChanged, Sound::ChannelGroupChanged),
    ] {
        assert_eq!(heard(kind, true, false, false), Some(sound));
    }
    assert_eq!(heard(Banned, false, false, false), None, "somewhere else");
    assert_eq!(
        heard(KickedFromChannel, true, false, true),
        Some(Sound::KickedFromChannel)
    );
    assert_eq!(
        heard(KickedFromServer, true, false, true),
        Some(Sound::Kicked)
    );
    assert_eq!(
        heard(Moved, true, true, false),
        None,
        "has its channel sound"
    );
}

#[test]
fn a_poke_on_any_server_plays_its_sound() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let poke = client::Event::Poked {
        key: "uid-9".into(),
        from: "Mara".into(),
        sender: 9,
        message: String::new(),
    };
    let _ = app.update(Message::Backend(id, poke));
    assert_eq!(app.played_sounds, [sounds::Sound::Poke]);
}

#[test]
fn teamspeak_sounds_are_available_without_loading_settings_or_an_install() {
    let (mut app, _commands) = session_fixture();
    let _ = app.update(Message::SoundPack(sounds::Pack::TeamSpeak));
    app.sound_bank = Arc::new(sounds::Bank::with(sounds::Sound::Poke, vec![0.5]));
    app.played_sounds.clear();
    app.play_sound(sounds::Sound::Poke);
    assert_eq!(app.played_sounds, [sounds::Sound::Poke]);
}
