//! Connections that are refused, drop and come back, and where an update's restart takes you.

use super::*;

#[test]
fn a_refused_password_asks_for_one_and_other_refusals_say_why() {
    let (mut app, root) = saved_fixture("refused");
    app.address = "one.example".into();
    let (id, _commands) = connection(&mut app);
    let _ = app.update(Message::Backend(
        id,
        client::Event::Refused(client::Refusal::Password),
    ));
    let _ = app.update(Message::Backend(
        id,
        client::Event::Stopped(Some((Source::Connection, "invalid server password".into()))),
    ));
    let prompt = app
        .server_password_prompts
        .front()
        .expect("the prompt opens");
    assert_eq!(prompt.index, 0);
    assert!(prompt.error.is_none(), "no password was tried yet");
    assert!(app.ui.prompt_password.focused);
    assert!(app.alerts.current().is_none(), "no failure is reported");
    let _ = app.update(Message::CancelPromptPassword);
    assert!(app.server_password_prompts.is_empty());

    // A kick says so, and doesn't offer to go straight back.
    let (id, _commands) = connection(&mut app);
    app.session_mut(id).unwrap().connected = true;
    let _ = app.update(Message::Backend(
        id,
        client::Event::Refused(client::Refusal::Kicked(client::By {
            name: "Mara".into(),
            reason: client::Typed("Take a break".into()),
            ban: None,
        })),
    ));
    let _ = app.update(Message::Backend(
        id,
        client::Event::Stopped(Some((Source::Connection, "connection closed".into()))),
    ));
    let alert = app.alerts.current().unwrap();
    assert_eq!(alert.source, Source::Dropped);
    assert_eq!(alert.detail, "You were kicked by Mara: Take a break.");
    assert_eq!(alert.address, None, "no Reconnect");
    assert!(
        app.alerts.history_text().contains("connection closed"),
        "the library's words stay in the Error Log"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn mute_changes_while_the_connection_comes_back() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.address = "ts.example.org".into();
    let (id, mut commands) = connection(&mut app);
    app.session_mut(id).unwrap().connected = true;
    let _ = app.update(Message::Backend(
        id,
        client::Event::Status(client::CONNECTION_LOST.into()),
    ));
    while commands.try_recv().is_ok() {}
    let muted = app.server().muted;
    let _ = app.update(Message::Mute);
    assert_eq!(app.server().muted, !muted);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Mute(value)) if value == !muted
    ));
}

#[test]
fn a_session_lost_while_reconnecting_is_reported_as_dropped() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.address = "ts.example.org".into();
    let (id, _commands) = connection(&mut app);
    app.session_mut(id).unwrap().connected = true;
    let _ = app.update(Message::Backend(
        id,
        client::Event::Status(client::CONNECTION_LOST.into()),
    ));
    assert!(!app.session_mut(id).unwrap().connected);
    let _ = app.update(Message::Backend(
        id,
        client::Event::Stopped(Some((Source::Connection, "timed out".into()))),
    ));
    assert_eq!(app.alerts.current().unwrap().source, Source::Dropped);
}

#[test]
fn being_away_is_for_one_server_and_lasts_until_you_are_back() {
    let (mut app, (first, mut to_first), (second, mut to_second)) = two_servers();
    let away = |app: &App, id| app.session(id).unwrap().away.clone();
    assert!(matches!(
        app.update(Message::OpenAway),
        Task::Focus(ui::Field::AwayMessage)
    ));
    let _ = app.update(Message::AwayText("x".repeat(100)));
    assert_eq!(
        app.server().away_draft.as_deref(),
        Some("x".repeat(AWAY_LENGTH).as_str())
    );
    let _ = app.update(Message::CancelAway);
    assert_eq!(app.server().away_draft, None);
    assert!(to_first.try_recv().is_err());

    let _ = app.update(Message::OpenAway);
    let _ = app.update(Message::AwayText(" back at 8 ".into()));
    let _ = app.update(Message::SubmitAway);
    assert_eq!(app.server().away_draft, None);
    assert_eq!(away(&app, first).as_deref(), Some("back at 8"));
    assert!(matches!(
        to_first.try_recv(),
        Ok(client::Command::Away(Some(message))) if message == "back at 8"
    ));
    assert_eq!(away(&app, second), None);
    assert!(to_second.try_recv().is_err());

    let _ = app.update(Message::ComeBack);
    assert_eq!(away(&app, first), None);
    assert!(matches!(
        to_first.try_recv(),
        Ok(client::Command::Away(None))
    ));
    // Without a message, too.
    let _ = app.update(Message::OpenAway);
    let _ = app.update(Message::SubmitAway);
    assert_eq!(away(&app, first).as_deref(), Some(""));

    // The server won't have it: you are there, and told so.
    let _ = app.update(Message::Backend(
        first,
        client::Event::Warning {
            source: Source::Away,
            detail: "You don't have permission to do that.".into(),
        },
    ));
    assert_eq!(away(&app, first), None);
    assert_eq!(app.alerts.current().unwrap().source, Source::Away);

    // A dropped connection changes nothing about it; there is nobody to tell while it is
    // down.
    let _ = app.update(Message::OpenAway);
    let _ = app.update(Message::SubmitAway);
    let _ = app.update(Message::Backend(
        first,
        client::Event::Status(client::CONNECTION_LOST.into()),
    ));
    assert_eq!(away(&app, first).as_deref(), Some(""));
    app.server_mut().connected = false;
    let _ = app.update(Message::OpenAway);
    assert_eq!(app.server().away_draft, None);
}

#[test]
fn an_update_brings_you_back_away_where_you_were() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    for (id, address) in [(first, "a.example"), (second, "b.example")] {
        app.session_mut(id).unwrap().address = address.into();
    }
    app.session_mut(first).unwrap().away = Some("back at 8".into());
    let saved = |app: &App| {
        let servers = app.resume_snapshot().servers;
        servers
            .into_iter()
            .map(|server| server.away)
            .collect::<Vec<_>>()
    };
    assert_eq!(saved(&app), [Some("back at 8".to_owned()), None]);
    // While the connection is down, too.
    let session = app.session_mut(first).unwrap();
    (session.connected, session.reconnecting) = (false, true);
    assert_eq!(saved(&app), [Some("back at 8".to_owned()), None]);

    // The new app tells the connection it makes there.
    let mut back = App::with_devices(audio::Devices::default(), None);
    back.saved = Some(settings::Settings::default());
    back.servers = vec![settings::Server::new("a.example")];
    back.address = "a.example".into();
    let (id, mut commands) = connection(&mut back);
    back.resume = Some(app.resume_snapshot());
    let _ = back.update(Message::Resume);
    assert_eq!(back.session(id).unwrap().away.as_deref(), Some("back at 8"));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Away(Some(message))) if message == "back at 8"
    ));
}

#[test]
fn a_channels_description_is_asked_for_each_time_you_open_its_page() {
    use client::{Description, Typed};
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let answer = |app: &mut App, channel, description| {
        let event = client::Event::ChannelDescription {
            channel,
            description,
        };
        let _ = app.update(Message::Backend(id, event));
    };
    let shown = |app: &App| app.server().description.clone();
    let text = |words: &str| Description::Text(Typed(words.into()));

    let _ = app.update(Message::AboutChannel(2));
    assert!(app.ui.channel_about);
    assert_eq!(shown(&app), None, "it's loading");
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::ChannelDescription(2))
    ));
    answer(
        &mut app,
        2,
        text("[b]Rules[/b]\n[img]https://a.example/b.png[/img]"),
    );
    assert_eq!(shown(&app), Some((2, text("Rules"))));

    // Opened again, it stands there while the server is asked, and stays if that fails.
    let _ = app.update(Message::AboutChannel(2));
    assert_eq!(shown(&app), Some((2, text("Rules"))));
    answer(&mut app, 2, Description::Failed);
    assert_eq!(shown(&app), Some((2, text("Rules"))));
    // Not once you may no longer read it.
    answer(&mut app, 2, Description::Denied);
    assert_eq!(shown(&app), Some((2, Description::Denied)));
    // Another try or another channel starts afresh.
    let _ = app.update(Message::AboutChannel(2));
    assert_eq!(shown(&app), None);
    answer(&mut app, 2, Description::Failed);
    assert_eq!(shown(&app), Some((2, Description::Failed)));
    let _ = app.update(Message::AboutChannel(1));
    assert_eq!(shown(&app), None);

    // Without a connection nobody can be asked.
    app.server_mut().connected = false;
    let _ = app.update(Message::AboutChannel(1));
    assert_eq!(shown(&app), Some((1, Description::Failed)));
    // Another server's menu doesn't open on the page.
    app.activate(None);
    assert!(!app.ui.channel_about);
}

/// Find Me, from the menu of a server off screen: it is shown, and nothing stays folded over
/// the channel you are in. What else you folded stays so.
#[test]
fn finding_yourself_unfolds_only_what_hides_you() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    let room = |id, depth, members| client::Channel {
        id,
        depth,
        members,
        ..client::Channel::default()
    };
    let me = client::Member {
        id: 9,
        is_self: true,
        ..client::Member::default()
    };
    let session = app.session_mut(second).unwrap();
    session.state.channels = vec![
        room(1, 0, Vec::new()),
        room(2, 1, Vec::new()),
        room(3, 0, Vec::new()),
        room(4, 1, Vec::new()),
        room(5, 2, Vec::new()),
        room(6, 1, vec![me.clone()]),
        room(7, 0, Vec::new()),
    ];
    session.collapsed_channels = [1, 3, 4, 6, 7].into();
    // Nowhere yet: it is shown all the same.
    let _ = app.update(Message::FindMe(second));
    assert_eq!(app.active, Some(second));
    assert!(!app.ui.found_me);
    let _ = app.update(Message::SwitchServer(first));

    app.session_mut(second).unwrap().state.current = Some(room(6, 1, vec![me]));
    let _ = app.update(Message::FindMe(second));
    assert_eq!(app.active, Some(second));
    assert_eq!(app.server().collapsed_channels, [1, 4, 7].into());
    // Asked again, the first one's end leaves the mark on.
    let find = app.ui.finds;
    let _ = app.update(Message::FindMe(second));
    let _ = app.update(Message::FoundMeSeen(find));
    assert!(app.ui.found_me);
    let _ = app.update(Message::FoundMeSeen(find + 1));
    assert!(!app.ui.found_me);
    // The mark is about the server on screen.
    let _ = app.update(Message::FindMe(second));
    let _ = app.update(Message::SwitchServer(first));
    assert!(!app.ui.found_me);
}

#[test]
fn a_finished_update_install_records_every_server_then_closes() {
    let (mut app, root) = setup_fixture("resume-write");
    let path = root.join("settings.json");
    settings::save(&path, &settings::Settings::default()).unwrap();
    app.load_settings(path.clone());
    let (first, _a) = connection(&mut app);
    let session = app.session_mut(first).unwrap();
    session.connected = true;
    session.muted = false;
    session.password = "server secret".into();
    session.address = "ts.zirkumflex.io".into();
    session.state.current = Some(client::Channel {
        id: 9,
        ..client::Channel::default()
    });
    session.channel_secret = Some((9, "channel secret".into()));
    let (second, _b) = connection(&mut app);
    let session = app.session_mut(second).unwrap();
    session.connected = true;
    session.deafened = true;
    session.address = "two.example".into();
    app.tab = Tab::Statistics;
    app.updater = updater::Updater::new(
        updater::Build::parse_tag("v0.1.0-build.6"),
        Ok(updater::Package::MacApp),
        true,
    );
    app.updater.phase = updater::Phase::Installing;
    let _ = app.update(Message::Updater(updater::Event::Installed(Ok(()))));
    assert!(
        app.closing && app.sessions.iter().all(|session| session.stopping),
        "every session ends before exit"
    );
    let saved = resume::take(&resume::path(&path), SystemTime::now()).unwrap();
    assert_eq!(saved.page, resume::Page::Statistics);
    assert_eq!(saved.active.as_deref(), Some("two.example"));
    assert_eq!(saved.servers.len(), 2);
    assert_eq!(saved.servers[0].address, "ts.zirkumflex.io");
    assert_eq!(saved.servers[0].password, "server secret");
    assert_eq!(saved.servers[0].channel, Some(9));
    assert_eq!(saved.servers[0].channel_password, "channel secret");
    assert_eq!(
        (saved.servers[0].muted, saved.servers[0].deafened),
        (false, false)
    );
    assert!(saved.servers[1].deafened);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_update_comes_back_to_the_page_you_were_on() {
    for tab in [Tab::Home, Tab::Statistics, Tab::Monster] {
        let mut app = monster_fan();
        app.tab = tab;
        let back = app.resume_snapshot();
        app.tab = Tab::Home;
        app.resume = Some(back);
        let _ = app.update(Message::Resume);
        assert!(app.tab == tab && app.resume.is_none());
    }
}

#[test]
fn after_an_update_each_server_rejoins_its_channel_with_the_same_microphone() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.saved = Some(settings::Settings::default());
    app.servers = vec![settings::Server::new("ts.zirkumflex.io")];
    app.resume = Some(resume::Resume::new(
        resume::Page::Settings,
        vec![resume::Server {
            address: "ts.zirkumflex.io".into(),
            password: "server secret".into(),
            channel: Some(4),
            channel_password: "channel secret".into(),
            muted: false,
            deafened: true,
            ..resume::Server::default()
        }],
        None,
    ));
    // Without devices the reconnect can't start, so the resume ends there, on its page.
    let _ = app.update(Message::Resume);
    assert_eq!(app.settings_page, Some(SettingsPage::General));
    assert_eq!(app.password, "server secret");
    assert!(app.resume.is_none());

    // With a session under way: controls on connect, then one join once channels arrive.
    let (id, mut commands) = connection(&mut app);
    app.server_mut().resume = Some(resume::Server {
        address: "ts.zirkumflex.io".into(),
        channel: Some(4),
        channel_password: "channel secret".into(),
        ..resume::Server::default()
    });
    app.server_mut().mic = Some(MicBack {
        deafened: true,
        ..MicBack::default()
    });
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    assert!(!app.server().muted && app.server().deafened);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Mute(false))
    ));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Deafen(true))
    ));
    let lobby = client::Channel {
        id: 1,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let room = client::Channel {
        id: 4,
        has_password: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let _ = app.update(Message::Backend(
        id,
        client::Event::State(client::Snapshot {
            channels: vec![lobby.clone(), room],
            current: Some(lobby),
            ..client::Snapshot::default()
        }),
    ));
    match commands.try_recv() {
        Ok(client::Command::Join(4, password)) => assert_eq!(password, "channel secret"),
        other => panic!("expected a join, got {other:?}"),
    }
    assert!(app.server().resume.is_none(), "only once");
    assert_eq!(
        app.server().channel_secret,
        Some((4, "channel secret".into()))
    );
}

#[test]
fn the_channel_to_go_to_is_waited_for_while_the_list_arrives_in_parts() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (id, mut commands) = connection(&mut app);
    app.server_mut().join_on_connect(2);
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    let room = |id| client::Channel {
        id,
        join_access: client::JoinAccess::Unknown,
        ..client::Channel::default()
    };
    // As the server sends it: you're placed in the lobby while it's the only channel known.
    for channels in [vec![room(1)], vec![room(1), room(2), room(3)]] {
        let _ = app.update(Message::Backend(
            id,
            client::Event::State(client::Snapshot {
                channels,
                current: Some(room(1)),
                ..client::Snapshot::default()
            }),
        ));
    }
    match commands.try_recv() {
        Ok(client::Command::Join(2, password)) => assert!(password.is_empty()),
        other => panic!("expected a join once the channel was listed, got {other:?}"),
    }
    assert!(app.server().resume.is_none());

    // A channel that never shows up is given up on, and nothing is asked for.
    app.server_mut().join_on_connect(9);
    let lobby = client::Snapshot {
        channels: vec![room(1), room(2)],
        current: Some(room(1)),
        ..client::Snapshot::default()
    };
    let _ = app.update(Message::Backend(id, client::Event::State(lobby.clone())));
    assert!(app.server().resume.is_some(), "still waiting");
    app.server_mut().resume_until = Some(Instant::now() - std::time::Duration::from_secs(1));
    let _ = app.update(Message::Backend(id, client::Event::State(lobby)));
    assert!(app.server().resume.is_none());
    assert!(commands.try_recv().is_err());
}

#[test]
fn a_saved_server_joins_its_default_channel_on_connect() {
    let (mut app, root) = saved_fixture("default-channel");
    let path = app.settings_path.clone().unwrap();
    let (id, mut commands) = connection(&mut app);
    let room = |id, name: &str| client::Channel {
        id,
        name: name.into(),
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let state = client::Snapshot {
        channels: vec![
            room(1, "Lobby"),
            room(4, "Raid night"),
            room(5, "[cspacer]Games"),
        ],
        current: Some(room(1, "Lobby")),
        ..client::Snapshot::default()
    };
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
    assert!(app.server_saved() && app.default_channel().is_none());
    assert!(commands.try_recv().is_err(), "nothing to join without one");

    // A spacer is never one; a channel is saved with its name, and survives an edit.
    let _ = app.update(Message::DefaultChannel(Some(5)));
    assert!(app.default_channel().is_none());
    let _ = app.update(Message::DefaultChannel(Some(4)));
    assert_eq!(app.default_channel(), Some(4));
    let chosen = Some(settings::DefaultChannel {
        id: 4,
        name: "Raid night".into(),
    });
    assert_eq!(
        settings::load(&path).unwrap().unwrap().servers[0].default_channel,
        chosen
    );

    // The next connection starts muted in the lobby and asks for the channel once.
    app.sessions.clear();
    app.active = None;
    let (id, mut commands) = connection(&mut app);
    app.server_mut().join_on_connect(4);
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    assert!(app.server().muted && !app.server().deafened);
    let _ = app.update(Message::Backend(id, client::Event::State(state.clone())));
    match commands.try_recv() {
        Ok(client::Command::Join(4, password)) => assert!(password.is_empty()),
        other => panic!("expected a join, got {other:?}"),
    }
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert!(commands.try_recv().is_err(), "only once");

    // Editing the name keeps it; another address is another server, without one.
    app.sessions.clear();
    app.active = None;
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::ServerName("Home".into()));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers[0].default_channel, chosen);
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::ServerAddress("elsewhere.example".into()));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers[0].address, "elsewhere.example");
    assert_eq!(app.servers[0].default_channel, None);
    // The session's chat history may still be open, so the folder is removed if it can be.
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_channel_you_may_not_join_says_so() {
    let (mut app, mut commands) = session_fixture();
    let said = |app: &App| {
        let card = app.alerts.current();
        card.map(|card| (card.source, card.detail.clone()))
    };
    let _ = app.update(Message::Join(1));
    assert_eq!(said(&app), None, "you are in it");
    app.server_mut().state.channels[1].join_access = client::JoinAccess::Denied;
    // As when you drop yourself on it.
    let _ = app.update(Message::MoveMembers(vec![1], 2));
    let denied = "You don't have permission to join this channel.";
    assert_eq!(said(&app), Some((Source::Join, denied.into())));
    let _ = app.update(Message::Join(7));
    let gone = "The channel no longer exists.";
    assert_eq!(said(&app), Some((Source::Join, gone.into())));
    assert!(commands.try_recv().is_err());
}

#[test]
fn a_join_that_came_to_nothing_is_forgotten() {
    use sounds::Sound::{JoinedChannel, MovedChannel};
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let [home, other] = [0, 1].map(|at| app.server().state.channels[at].clone());
    let arrive = |app: &mut App, channel: &client::Channel| {
        let mut state = app.server().state.clone();
        state.current = Some(channel.clone());
        let _ = app.update(Message::Backend(id, client::Event::State(state)));
        std::mem::take(&mut app.played_sounds)
    };
    let _ = app.update(Message::Join(other.id));
    assert_eq!(arrive(&mut app, &other), [JoinedChannel]);
    let _ = arrive(&mut app, &home);
    let refused = client::Event::Warning {
        source: Source::Join,
        detail: "The channel is full.".into(),
    };
    for end in [
        Message::Backend(id, refused),
        Message::Backend(id, client::Event::ChannelPasswordRequired(other.id)),
        Message::CancelChannelPassword,
    ] {
        let _ = app.update(Message::Join(other.id));
        let _ = app.update(end);
        app.played_sounds.clear();
        let sounds = arrive(&mut app, &other);
        assert_eq!(sounds, [MovedChannel], "somebody else's doing");
        let _ = arrive(&mut app, &home);
    }
}

#[test]
fn being_kicked_and_losing_the_connection_are_logged_and_heard() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let kicked = client::Activity {
        kind: client::ActivityKind::KickedFromServer,
        name: "Jan".into(),
        uid: String::new(),
        by: client::By::default(),
        channel: "Lobby".into(),
        is_self: true,
        entered_yours: false,
        left_yours: true,
    };
    let _ = app.update(Message::Backend(id, client::Event::Activity(vec![kicked])));
    assert_eq!(app.played_sounds, [sounds::Sound::Kicked]);
    app.played_sounds.clear();
    let lost = || client::Event::Status(client::CONNECTION_LOST.into());
    let _ = app.update(Message::Backend(id, lost()));
    let _ = app.update(Message::Backend(id, lost()));
    assert_eq!(app.played_sounds, [sounds::Sound::ConnectionLost], "once");
    app.played_sounds.clear();
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    assert_eq!(app.played_sounds, [sounds::Sound::Reconnected]);
    let log = &app.server().log;
    assert_eq!(log.get(0).unwrap().name, "You");
    assert_eq!(log.get(1).unwrap().action, "Connection lost");
    assert_eq!(log.get(2).unwrap().action, "Reconnected");
}

#[test]
fn a_server_that_stays_away_is_tried_again_quietly_and_counted_down() {
    use std::time::Duration;
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::Backend(
        id,
        client::Event::Status(client::CONNECTION_LOST.into()),
    ));
    app.played_sounds.clear();
    let entries = app.server().log.len();
    let failed = |wait: u64| client::Event::Reconnecting {
        wait: Duration::from_secs(wait),
        cause: client::Cause::Restarting,
    };
    for wait in [10, 15, 20] {
        let _ = app.update(Message::Backend(id, failed(wait)));
    }
    assert!(app.played_sounds.is_empty(), "an attempt makes no sound");
    assert!(app.alerts.current().is_none(), "nor a card");
    assert_eq!(app.server().log.len(), entries, "nor a line in the log");
    let outage = app.server().outage.unwrap();
    assert_eq!(outage.cause, client::Cause::Restarting);
    let wait = app.server().retry_in(Instant::now()).unwrap();
    assert!(wait > Duration::from_secs(19) && wait <= Duration::from_secs(20));
    // The wait is over: the strip says an attempt is under way.
    assert_eq!(
        app.server()
            .retry_in(Instant::now() + Duration::from_secs(21)),
        None
    );

    while commands.try_recv().is_ok() {}
    let _ = app.update(Message::Reconnect(id));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Reconnect)
    ));

    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    assert_eq!(app.played_sounds, [sounds::Sound::Reconnected]);
    assert!(app.server().outage.is_none());
    assert_eq!(app.server().retry_in(Instant::now()), None);
}

#[test]
fn a_countdown_shows_only_while_the_server_is_away() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    // Still connected, a stray report changes nothing.
    let _ = app.update(Message::Backend(
        id,
        client::Event::Reconnecting {
            wait: std::time::Duration::from_secs(10),
            cause: client::Cause::NoAnswer,
        },
    ));
    assert!(app.server().outage.is_none());
    assert_eq!(app.server().retry_in(Instant::now()), None);
}

#[test]
fn servers_that_connect_by_themselves_say_when_they_are_tried_next() {
    let (mut app, _commands) = session_fixture();
    let connected = app.active.unwrap();
    let _ = app.update(Message::Backend(connected, client::Event::Stopped(None)));
    let waits = [(4, client::Cause::Lookup), (9, client::Cause::NoAnswer)];
    let mut waiting = Vec::new();
    for (wait, cause) in waits {
        let (id, commands) = connection(&mut app);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Reconnecting {
                wait: std::time::Duration::from_secs(wait),
                cause,
            },
        ));
        waiting.push((id, commands));
    }
    for ((id, _), (wait, cause)) in waiting.iter().zip(waits) {
        let session = app.session(*id).unwrap();
        assert_eq!(session.outage.unwrap().cause, cause);
        let left = session.retry_in(Instant::now()).unwrap();
        assert!(left.as_secs() == wait - 1 || left.as_secs() == wait);
        assert!(!session.reconnecting, "it had never connected");
    }
    // Each has its own Try Now, whichever is on screen.
    for at in [1, 0] {
        let _ = app.update(Message::Reconnect(waiting[at].0));
        let tried = |waiting: &mut Vec<Connection>, at: usize| {
            matches!(waiting[at].1.try_recv(), Ok(client::Command::Reconnect))
        };
        assert!(tried(&mut waiting, at) && !tried(&mut waiting, 1 - at));
    }
    // Connected at last, it is a first connection like any other.
    app.played_sounds.clear();
    let id = waiting[0].0;
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    assert_eq!(app.played_sounds, [sounds::Sound::Connected]);
    assert!(app.session(id).unwrap().outage.is_none());
}

#[test]
fn resuming_waits_to_learn_your_channel_and_skips_the_join_if_you_are_there() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (sender, mut commands) = mpsc::channel(8);
    let id = live(&mut app, sender);
    app.server_mut().resume = Some(resume::Server {
        channel: Some(1),
        ..resume::Server::default()
    });
    app.server_mut().connected = true;
    let lobby = client::Channel {
        id: 1,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let _ = app.update(Message::Backend(
        id,
        client::Event::State(client::Snapshot {
            channels: vec![lobby.clone()],
            current: None,
            ..client::Snapshot::default()
        }),
    ));
    assert!(
        app.server().resume.is_some(),
        "still waiting to learn the channel"
    );
    let _ = app.update(Message::Backend(
        id,
        client::Event::State(client::Snapshot {
            channels: vec![lobby.clone()],
            current: Some(lobby),
            ..client::Snapshot::default()
        }),
    ));
    assert!(app.server().resume.is_none());
    assert!(commands.try_recv().is_err(), "already there, so no join");
}

#[test]
fn a_dropped_server_is_named_and_cleared_by_connecting_there_again() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.address = "ts.example.org".into();
    let (id, _commands) = connection(&mut app);
    app.session_mut(id).unwrap().connected = true;
    let _ = app.update(Message::Backend(
        id,
        client::Event::Stopped(Some((Source::Connection, "Kicked: Take a break".into()))),
    ));
    let alert = app.alerts.current().unwrap();
    assert_eq!(alert.source, Source::Dropped);
    assert_eq!(alert.heading(), "Disconnected from ts.example.org");
    assert_eq!(alert.address.as_deref(), Some("ts.example.org"));
    // A device problem the last server reported closes with it.
    let (other, _more) = connection(&mut app);
    let _ = app.update(Message::Backend(other, output_away()));
    let of_devices = |app: &App| {
        let shown = app.alerts.visible();
        let of_devices = shown
            .iter()
            .filter(|alert| alert.source == Source::AudioFallback);
        of_devices.count()
    };
    assert_eq!(of_devices(&app), 1);
    let _ = app.update(Message::Backend(other, client::Event::Stopped(None)));
    assert_eq!(of_devices(&app), 0);
    // Coming back clears why it ended.
    let (again, _commands) = connection(&mut app);
    let _ = app.update(Message::Backend(
        again,
        client::Event::Connected(String::new()),
    ));
    assert!(app.alerts.current().is_none());
}

#[test]
fn a_device_problem_never_ends_the_connection() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (id, _commands) = connection(&mut app);
    let _ = app.update(Message::Backend(id, output_away()));
    assert_eq!(app.alerts.current().unwrap().source, Source::AudioFallback);
    assert!(app.session(id).is_some());
    let _ = app.update(Message::Backend(
        id,
        client::Event::Devices(Default::default()),
    ));
    assert!(app.alerts.current().is_none());
}

/// The chosen headphones went and the speakers stand in for them.
fn output_away() -> client::Event {
    client::Event::Devices(hub::Devices {
        ends: hub::Ends::default(),
        trouble: Some(hub::Trouble {
            problem: hub::Problem::OutputAway,
            what: "“Headphones” isn't connected".into(),
            so: "You hear everyone through “Speakers” until it's back.".into(),
            cause: None,
        }),
    })
}

#[test]
fn background_flooding_shows_in_the_footer_without_a_dialog() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (id, _commands) = connection(&mut app);
    let _ = app.update(Message::Backend(id, client::Event::Limited));
    assert!(app.server().limited);
    assert!(app.alerts.current().is_none());
    let _ = app.update(Message::Backend(
        id,
        client::Event::Recovered(Source::Flood),
    ));
    assert!(!app.server().limited);
}

#[test]
fn modal_dismissal_retry_and_recovery_follow_the_specific_operation() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (id, _commands) = connection(&mut app);
    let warning = || {
        Message::Backend(
            id,
            client::Event::Warning {
                source: Source::Flood,
                detail: "Cooldown".into(),
            },
        )
    };
    let _ = app.update(warning());
    let _ = app.update(warning());
    assert_eq!(app.alerts.current().unwrap().reports, 2);
    let _ = app.update(Message::Backend(
        id,
        client::Event::Recovered(Source::Controls),
    ));
    assert_eq!(app.alerts.current().unwrap().source, Source::Flood);
    let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
    let _ = app.update(warning());
    assert!(app.alerts.current().is_none());
    let _ = app.update(Message::Backend(
        id,
        client::Event::Recovered(Source::Flood),
    ));
    let _ = app.update(warning());
    assert_eq!(app.alerts.current().unwrap().reports, 1);
    let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
    app.keybind_draft.toggle_mute = "Nonsense+Key".into();
    app.save_keybinds();
    assert_eq!(app.alerts.current().unwrap().source, Source::Shortcuts);
    let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
    app.save_keybinds();
    assert_eq!(app.alerts.current().unwrap().source, Source::Shortcuts);
}

#[test]
fn joining_blocks_known_denials_and_lets_the_server_check_unknown_access() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (sender, mut commands) = mpsc::channel(16);
    live(&mut app, sender);
    app.server_mut().connected = true;
    app.server_mut().channel_password = "channel secret".into();
    app.server_mut().state.channels = [
        client::JoinAccess::Allowed,
        client::JoinAccess::Denied,
        client::JoinAccess::Unknown,
        client::JoinAccess::UnsupportedCodec,
    ]
    .into_iter()
    .enumerate()
    .map(|(index, join_access)| client::Channel {
        id: index as u64 + 1,
        join_access,
        ..client::Channel::default()
    })
    .collect();
    for id in [2, 4, 999] {
        let _ = app.update(Message::Join(id));
        assert!(commands.try_recv().is_err());
    }
    for id in [1, 3] {
        let _ = app.update(Message::Join(id));
        assert!(
            matches!(commands.try_recv(), Ok(client::Command::Join(sent_id, password)) if sent_id == id && password.is_empty())
        );
    }
    app.server_mut().state.current = Some(app.server().state.channels[0].clone());
    let _ = app.update(Message::Join(1));
    assert!(commands.try_recv().is_err());
    app.server_mut().state.current = None;
    app.server_mut().stopping = true;
    let _ = app.update(Message::Join(1));
    assert!(commands.try_recv().is_err());
    app.server_mut().stopping = false;
    app.server_mut().connected = false;
    let _ = app.update(Message::Join(1));
    assert!(commands.try_recv().is_err());
}

#[test]
fn channel_password_is_prompted_on_join_and_cleared_after_submit_or_cancel() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (sender, mut commands) = mpsc::channel(16);
    let id = live(&mut app, sender);
    app.server_mut().connected = true;
    app.server_mut().state.channels = vec![client::Channel {
        id: 2,
        has_password: true,
        join_access: client::JoinAccess::Unknown,
        ..client::Channel::default()
    }];
    let _ = app.update(Message::Join(2));
    assert_eq!(app.server().password_channel, Some(2));
    assert!(commands.try_recv().is_err());
    let _ = app.update(Message::ChannelPassword("secret".into()));
    let _ = app.update(Message::SubmitChannelPassword);
    assert!(
        matches!(commands.try_recv(), Ok(client::Command::Join(2, password)) if password == "secret")
    );
    assert!(app.server().password_channel.is_none() && app.server().channel_password.is_empty());
    let _ = app.update(Message::Backend(
        id,
        client::Event::ChannelPasswordRequired(2),
    ));
    assert_eq!(app.server().password_channel, Some(2));
    assert!(app.server().password_error.is_some());
    let _ = app.update(Message::ChannelPassword("discard me".into()));
    let _ = app.update(Message::CancelChannelPassword);
    assert!(app.server().password_channel.is_none() && app.server().channel_password.is_empty());
    assert!(commands.try_recv().is_err());
}
