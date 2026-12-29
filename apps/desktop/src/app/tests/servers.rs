//! Being on servers as the whole app plays it through: losing one and coming back to it, passwords
//! it refuses, what you are told of while you are away, and what is asked before you leave.

use std::time::Duration;

use super::super::microphone::Interruption;
use super::*;
use super::{connection, saved_fixture, share_running};

type Commands = mpsc::Receiver<client::Command>;

fn app() -> App {
    App::with_devices(audio::Devices::default(), None)
}

/// A server that is being connected to for the first time, on screen.
fn tried(app: &mut App, address: &str, name: &str) -> (hub::SessionId, Commands) {
    app.address = address.into();
    let (id, commands) = connection(app);
    app.session_mut(id).unwrap().name = name.into();
    (id, commands)
}

/// One you are on.
fn on(app: &mut App, address: &str, name: &str) -> (hub::SessionId, Commands) {
    let (id, commands) = tried(app, address, name);
    app.session_mut(id).unwrap().connected = true;
    (id, commands)
}

fn told(app: &mut App, id: hub::SessionId, event: client::Event) {
    let _ = app.update(Message::Backend(id, event));
}

fn drops(app: &mut App, id: hub::SessionId) {
    let lost = client::Event::Status(client::CONNECTION_LOST.into());
    told(app, id, lost);
}

/// The next try comes after this many seconds, or is under way.
fn waits(app: &mut App, id: hub::SessionId, seconds: u64) {
    let event = client::Event::Reconnecting {
        wait: Duration::from_secs(seconds),
        cause: client::Cause::Restarting,
    };
    told(app, id, event);
}

/// The connection is over, for this reason.
fn ends(app: &mut App, id: hub::SessionId, refusal: client::Refusal) {
    told(app, id, client::Event::Refused(refusal));
    let words = "TeamSpeak connection failed: what the library says";
    let stopped = client::Event::Stopped(Some((Source::Connection, words.into())));
    told(app, id, stopped);
}

fn kick() -> client::Refusal {
    client::Refusal::Kicked(client::By {
        name: "Mara".into(),
        reason: client::Typed("Take a break".into()),
        ban: None,
    })
}

fn closes_with(app: &mut App, choice: settings::CloseButton) {
    app.saved = Some(settings::Settings {
        close_button: choice,
        ..Default::default()
    });
}

#[test]
fn a_server_that_throws_you_off_while_you_are_away_says_so_until_you_look() {
    let mut app = app();
    app.servers = vec![settings::Server::new("work.example")];
    // In front, its card says it.
    let (raid, _raid) = on(&mut app, "raid.example", "Raid Night");
    ends(&mut app, raid, kick());
    assert!(app.shown_toasts.is_empty());

    let _ = app.update(Message::WindowFocus(false));
    let (raid, _raid) = on(&mut app, "raid.example", "Raid Night");
    ends(&mut app, raid, kick());
    assert_eq!(app.shown_toasts, ["Disconnected from Raid Night"]);
    assert_eq!(app.toast_bodies, ["You were kicked by Mara: Take a break."]);
    let card = app.alerts.current().unwrap();
    assert_eq!(
        (card.heading(), &card.detail),
        (app.shown_toasts[0].clone(), &app.toast_bodies[0]),
        "in the card's words"
    );
    // Another one's isn't held back for having come right after. It asks in the window.
    let (work, _work) = on(&mut app, "work.example", "Work");
    drops(&mut app, work);
    ends(&mut app, work, client::Refusal::Password);
    assert_eq!(app.shown_toasts[1], "Disconnected from Work");
    assert_eq!(app.toast_bodies[1], "It asks for a password.");
    // You were never on this one.
    let (uni, _uni) = tried(&mut app, "uni.example", "Uni");
    ends(&mut app, uni, client::Refusal::Other("It's gone"));
    assert_eq!(app.shown_toasts[2], "Couldn't connect to Uni");
    assert_eq!(app.toast_bodies[2], "It's gone.");
    assert_eq!(app.toast_links.len(), 3);

    // Back on one, there is nothing to say of it any more; looking does away with the rest.
    let (raid, _raid) = tried(&mut app, "raid.example", "Raid Night");
    told(&mut app, raid, client::Event::Connected(String::new()));
    assert_eq!(app.toast_links.len(), 2);
    let _ = app.update(Message::WindowFocus(true));
    assert!(app.toast_links.is_empty() && app.losses_told.is_empty());
}

#[test]
fn a_minimized_window_that_still_counts_as_focused_is_nobody_looking() {
    let mut app = app();
    let (raid, _raid) = on(&mut app, "raid.example", "Raid Night");
    assert!(app.window_focused);
    app.ui.unseen = true;
    ends(&mut app, raid, kick());
    assert_eq!(app.shown_toasts, ["Disconnected from Raid Night"]);
}

#[test]
fn leaving_a_server_or_quitting_is_no_news() {
    let mut app = app();
    let _ = app.update(Message::WindowFocus(false));
    // The server's own word crosses with yours.
    let (raid, _raid) = on(&mut app, "raid.example", "Raid Night");
    let _ = app.update(Message::TrayDisconnect);
    ends(&mut app, raid, kick());
    let (raid, _raid) = on(&mut app, "raid.example", "Raid Night");
    let (_work, _commands) = on(&mut app, "work.example", "Work");
    let _ = app.update(Message::Quit);
    ends(&mut app, raid, kick());
    assert!(app.shown_toasts.is_empty(), "{:?}", app.shown_toasts);
}

#[test]
fn servers_that_refuse_their_passwords_are_asked_about_one_after_the_other() {
    let mut app = app();
    app.servers = ["one.example", "two.example", "three.example"]
        .map(settings::Server::new)
        .into();
    let refused = |app: &mut App, address: &str| {
        let (id, _commands) = tried(app, address, "");
        ends(app, id, client::Refusal::Password);
    };
    let asked = |app: &App| -> Vec<(usize, String)> {
        let prompts = app.server_password_prompts.iter();
        prompts
            .map(|prompt| (prompt.index, prompt.password.clone()))
            .collect()
    };
    refused(&mut app, "one.example");
    let _ = app.update(Message::PromptPassword("half of i".into()));
    // What the others say meanwhile, and what the same one says again, takes nothing from it.
    for address in ["two.example", "three.example", "two.example", "one.example"] {
        refused(&mut app, address);
    }
    let prompts = [(0, "half of i"), (1, ""), (2, "")].map(|(at, typed)| (at, typed.to_owned()));
    assert_eq!(asked(&app), prompts);
    assert!(app.alerts.current().is_none(), "the question says it all");

    // Without a password it would only be refused again.
    app.server_password_prompts.rotate_left(1);
    let _ = app.update(Message::SubmitPromptPassword);
    app.server_password_prompts.rotate_right(1);
    assert_eq!(asked(&app), prompts);
    // Connect goes on to the next one. It is being tried already here, so nothing new starts.
    let (_id, _commands) = tried(&mut app, "one.example", "");
    let _ = app.update(Message::SubmitPromptPassword);
    assert_eq!(app.server_passwords["one.example"], "half of i");
    assert_eq!(asked(&app), prompts[1..]);
    // So does Cancel, with the cursor in the field again.
    app.ui.prompt_password.focused = false;
    let _ = app.update(Message::CancelPromptPassword);
    assert_eq!(asked(&app), prompts[2..]);
    assert!(app.ui.prompt_password.focused);
    // The question stays with its server as a list from another computer comes in.
    let come = |app: &mut App, address: &str| {
        let servers = vec![settings::Server::new(address)];
        app.follow_servers(&servers);
        app.set_servers(servers);
    };
    come(&mut app, "three.example");
    assert_eq!(asked(&app), [(0, String::new())]);
    come(&mut app, "four.example");
    assert!(asked(&app).is_empty());
}

#[test]
fn a_new_password_brings_you_back_as_an_ordinary_drop_does() {
    let (mut app, root) = saved_fixture("password-changed");
    let (id, _commands) = on(&mut app, "one.example", "");
    let session = app.session_mut(id).unwrap();
    session.state.current = Some(client::Channel {
        id: 4,
        ..Default::default()
    });
    session.channel_secret = Some((4, "for the room".into()));
    (session.muted, session.deafened) = (false, true);
    session.reshare = Some(Reshare::none(
        Interruption::LostConnection,
        4,
        SystemTime::now(),
    ));
    drops(&mut app, id);
    ends(&mut app, id, client::Refusal::Password);

    let prompt = app.server_password_prompts.pop_front().unwrap();
    assert!(prompt.on_screen);
    let back = &prompt.back;
    assert_eq!(back.channel, Some(4));
    assert_eq!(back.channel_password, "for the room");
    assert_eq!((back.muted, back.deafened), (false, true));
    // The connection made with the new password takes it from there.
    let (id, _commands) = tried(&mut app, "one.example", "");
    let _ = app.return_to(prompt.index, prompt.back, prompt.reshare);
    let session = app.session(id).unwrap();
    let mic = session.mic.unwrap();
    assert_eq!((mic.muted, mic.deafened), (false, true));
    assert_eq!(session.resume.as_ref().unwrap().channel, Some(4));
    assert!(session.reshare.is_some());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_connection_on_its_way_is_called_the_same_in_the_title_bar_and_the_tray() {
    let mut app = app();
    let (raid, _raid) = tried(&mut app, "raid.example", "Raid Night");
    let says = |app: &App, words: &str, tooltip: &str| {
        assert_eq!(app.connection_status().1, words);
        if let Some(status) = app.tray_status() {
            assert_eq!(status.tooltip(), format!("Flexspeak · {tooltip}"));
        }
    };
    says(&app, "Connecting", "Connecting to Raid Night");
    // Whether a first attempt is under way or the next one waits makes no difference.
    waits(&mut app, raid, 10);
    says(&app, "Connecting", "Connecting to Raid Night");
    told(&mut app, raid, client::Event::Connected(String::new()));
    drops(&mut app, raid);
    says(&app, "Reconnecting", "Reconnecting to Raid Night");
    waits(&mut app, raid, 10);
    says(&app, "Connection lost", "Connection lost · Raid Night");
    waits(&mut app, raid, 0);
    says(&app, "Reconnecting", "Reconnecting to Raid Night");
    // You haven't lost one you were never on.
    let (_uni, _commands) = tried(&mut app, "uni.example", "Uni");
    waits(&mut app, raid, 10);
    says(&app, "Connecting", "Connection lost · Raid Night");
}

#[test]
fn closing_asks_only_if_told_to_and_while_there_is_a_server_to_stay_for() {
    for choice in settings::CloseButton::ALL {
        let mut app = app();
        closes_with(&mut app, choice);
        // The microphone test isn't one.
        let (_test, mut commands) = connection(&mut app);
        app.loopback = true;
        let _ = app.update(Message::Close);
        assert!(app.closing && !app.close_prompt, "{choice:?}");
        assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
    }
    // One that is still being tried is.
    let mut app = app();
    closes_with(&mut app, settings::CloseButton::Ask);
    let (_raid, _commands) = tried(&mut app, "raid.example", "Raid Night");
    let _ = app.update(Message::Close);
    assert!(app.close_prompt && !app.closing);
    // Left from the tray meanwhile, it needs no question.
    let _ = app.update(Message::TrayDisconnect);
    assert!(!app.close_prompt && !app.closing);
    let _ = app.update(Message::Close);
    assert!(app.closing);
    // Nobody told it to ask, so connecting doesn't hold it up.
    let mut app = self::app();
    let (_raid, mut commands) = tried(&mut app, "raid.example", "Raid Night");
    let _ = app.update(Message::Close);
    assert!(app.closing && !app.close_prompt);
    assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
}

#[test]
fn hiding_to_the_tray_goes_on_while_a_server_is_only_being_tried() {
    let mut app = app();
    closes_with(&mut app, settings::CloseButton::HideToTray);
    let (_raid, mut commands) = tried(&mut app, "raid.example", "Raid Night");
    let _ = app.update(Message::Close);
    assert!(!app.close_prompt && !app.closing && !app.window_focused);
    assert!(commands.try_recv().is_err(), "it is tried on");
}

#[test]
fn leaving_asks_first_while_files_are_still_being_sent() {
    let mut app = app();
    closes_with(&mut app, settings::CloseButton::Quit);
    let (raid, mut commands) = on(&mut app, "raid.example", "Raid Night");
    let files = &mut app.server_mut().files;
    let source = chat_files::Source::Bytes(Arc::from([0; 4]));
    let clip = files.add(chat::Scope::Channel, 1, source, "clip.mp4".into(), 4);
    for message in [Message::Close, Message::TrayQuit] {
        let _ = app.update(message);
        assert!(app.close_prompt && !app.closing);
        let _ = app.update(Message::CloseChoice(None));
    }
    for message in [
        Message::Stop,
        Message::StopServer(raid),
        Message::TrayDisconnect,
    ] {
        let _ = app.update(message);
        assert_eq!(app.disconnect_prompt, Some(raid));
        let _ = app.update(Message::ConfirmDisconnect(false));
    }
    assert!(commands.try_recv().is_err(), "nothing ends while it asks");
    // They have nothing to do with another server.
    let (work, _work) = on(&mut app, "work.example", "Work");
    let _ = app.update(Message::Stop);
    assert!(app.disconnect_prompt.is_none());
    assert!(app.session(work).unwrap().stopping);
    // Taken off, there is nothing left to ask about.
    let files = &mut app.session_mut(raid).unwrap().files;
    files.cancel(clip.unwrap());
    let _ = app.update(Message::StopServer(raid));
    assert!(app.disconnect_prompt.is_none());
    assert!(app.session(raid).unwrap().stopping);
}

#[test]
fn leaving_a_server_counts_what_it_cuts_off() {
    let mut app = app();
    let (raid, _raid) = on(&mut app, "raid.example", "Raid Night");
    share_running(&mut app);
    let (work, _work) = on(&mut app, "work.example", "Work");
    share_running(&mut app);
    let count = |app: &App, server| app.cut_off(server).streams;
    assert_eq!(count(&app, Some(raid)), 1);
    assert_eq!(count(&app, None), 2, "quitting leaves both");
    app.session_mut(work).unwrap().stopping = true;
    assert_eq!(count(&app, None), 1, "you left that one already");
}

/// A saved app whose connections start, with the address, password and channel each was given.
fn connecting(name: &str) -> (App, PathBuf) {
    let (mut app, root) = saved_fixture(name);
    app.start_client = |_, _| {
        let (sender, _) = mpsc::channel(4);
        let (_, events) = mpsc::channel(4);
        Ok((sender, events))
    };
    (app, root)
}

/// The connection there is: its address, its password, and the channel it goes to.
fn going(app: &App) -> (&str, &str, Option<u64>) {
    let [session] = &app.sessions[..] else {
        panic!("{} connections", app.sessions.len())
    };
    let channel = session.resume.as_ref().and_then(|back| back.channel);
    (&session.address, &session.password, channel)
}

#[test]
fn connecting_ends_the_microphone_test_first() {
    let (mut app, root) = connecting("connect-after-test");
    app.servers.push(settings::Server::new("two.example"));
    let test = |app: &mut App| {
        let (id, commands) = connection(app);
        (app.loopback, app.server_mut().connected) = (true, true);
        (id, commands)
    };
    let (id, mut commands) = test(&mut app);
    let _ = app.update(Message::Connect(0));
    assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
    assert!(app.server().stopping && app.sessions.len() == 1);
    assert_eq!(app.server().status, "Stopping the microphone test…");
    // Every one asked for counts, once each, and the test is stopped once.
    for index in [1, 0] {
        let _ = app.update(Message::Connect(index));
    }
    assert!(commands.try_recv().is_err());
    told(&mut app, id, client::Event::Stopped(None));
    assert!(!app.loopback && app.after_test.is_empty());
    let there: Vec<_> = (app.sessions.iter())
        .map(|session| session.address.as_str())
        .collect();
    assert_eq!(there, ["one.example", "two.example"]);

    // Add Server connects to the new one the same way, with what its invitation says.
    app.sessions.clear();
    app.active = None;
    let (id, _commands) = test(&mut app);
    let _ = app.update(Message::AddServer);
    let link = "ts3server://new.example?password=sesame&cid=7";
    let _ = app.update(Message::ServerAddress(link.into()));
    let _ = app.update(Message::SubmitServer);
    assert!(app.server_editor.is_none());
    told(&mut app, id, client::Event::Stopped(None));
    assert_eq!(going(&app), ("new.example", "sesame", Some(7)));

    // A test that is only stopped leads nowhere.
    app.sessions.clear();
    app.active = None;
    let (id, _commands) = test(&mut app);
    let _ = app.update(Message::Stop);
    told(&mut app, id, client::Event::Stopped(None));
    assert!(app.idle() && !app.loopback);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_connection_that_cant_be_told_to_end_can_be_ended_later() {
    let (mut app, root) = connecting("stop-undelivered");
    let (id, mut commands) = connection(&mut app);
    (app.loopback, app.server_mut().connected) = (true, true);
    while app.send_to(id, client::Command::Refresh) {}
    app.alerts.recover(Source::Worker);
    let _ = app.update(Message::Connect(0));
    assert!(!app.server().stopping && app.after_test.is_empty());
    let alerts = app.alerts.visible();
    let alert = (alerts.iter())
        .find(|alert| alert.source == Source::Worker)
        .unwrap();
    assert!(alert.detail.contains("you weren't connected"), "{alert:?}");
    // With room again, the same press works.
    while commands.try_recv().is_ok() {}
    let _ = app.update(Message::Connect(0));
    assert!(app.server().stopping);
    assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
    told(&mut app, id, client::Event::Stopped(None));
    assert_eq!(going(&app), ("one.example", "", None));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_invitation_counts_for_a_server_that_isnt_reached_yet() {
    for dropped in [false, true] {
        let (mut app, root) = connecting(&format!("invited-on-the-way-{dropped}"));
        let known = ("one.example".to_owned(), "known".to_owned());
        app.server_passwords.extend([known]);
        let _ = app.update(Message::Connect(0));
        let id = app.active.unwrap();
        if dropped {
            told(&mut app, id, client::Event::Connected(String::new()));
            drops(&mut app, id);
        }
        let _ = app.update(Message::AddServer);
        let link = "ts3server://one.example?password=sesame&cid=7";
        let _ = app.update(Message::ServerAddress(link.into()));
        let _ = app.update(Message::SubmitServer);
        assert_eq!(going(&app), ("one.example", "known", Some(7)));
        // The password it was tried with is refused, so the invitation's is next.
        ends(&mut app, id, client::Refusal::Password);
        assert!(app.server_password_prompts.is_empty());
        assert_eq!(going(&app), ("one.example", "sesame", Some(7)));
        // That one refused as well, it asks.
        let id = app.active.unwrap();
        ends(&mut app, id, client::Refusal::Password);
        assert_eq!(app.server_password_prompts.len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn what_was_set_by_hand_for_a_saved_server_isnt_thrown_away() {
    let (mut app, root) = connecting("saved-with-changes");
    let changes = [
        Message::ServerName("Raid Night".into()),
        Message::ServerNickname("Janine".into()),
        Message::ServerIdentity("a".repeat(40)),
        Message::ServerAutoConnect(true),
    ];
    for change in changes {
        let _ = app.update(Message::AddServer);
        let link = "ts3server://one.example?nickname=Guest";
        let _ = app.update(Message::ServerAddress(link.into()));
        let _ = app.update(change);
        let _ = app.update(Message::SubmitServer);
        let error = app.server_editor.as_ref().unwrap().error.as_deref();
        assert!(error.unwrap().contains("saved already"));
        assert!(app.idle());
        let _ = app.update(Message::CancelServer);
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_invitation_to_a_saved_server_connects_there() {
    const LINK: &str = "ts3server://one.example?password=sesame&cid=7";
    let (mut app, root) = connecting("invited-again");
    let invited = |app: &mut App| {
        let _ = app.update(Message::AddServer);
        let _ = app.update(Message::ServerAddress(LINK.into()));
        let _ = app.update(Message::SubmitServer);
    };
    // The password known for it stays: the invitation's may be an old one.
    let known = ("one.example".to_owned(), "known".to_owned());
    app.server_passwords.extend([known]);
    invited(&mut app);
    assert!(app.server_editor.is_none());
    assert_eq!(app.servers.len(), 1);
    assert_eq!(going(&app), ("one.example", "sesame", Some(7)));
    assert_eq!(app.server_passwords["one.example"], "known");
    assert!(app.servers[0].default_channel.is_none());

    // On its way there already, it only goes to that channel instead.
    app.server_mut().resume = None;
    invited(&mut app);
    assert_eq!(going(&app).2, Some(7));

    // On it, it is shown and the channel joined.
    app.sessions.clear();
    app.active = None;
    let (one, mut commands) = on(&mut app, "one.example", "One");
    let channel = client::Channel {
        id: 7,
        name: "Raid night".into(),
        join_access: client::JoinAccess::Allowed,
        ..Default::default()
    };
    app.server_mut().state.channels = vec![channel];
    let (_two, _commands) = on(&mut app, "two.example", "Two");
    invited(&mut app);
    assert_eq!((app.active, app.sessions.len()), (Some(one), 2));
    let join = |command| matches!(command, client::Command::Join(7, _));
    assert!(std::iter::from_fn(|| commands.try_recv().ok()).any(join));

    // Leaving it, the dialog says so. From Settings it only adds to the list, where it is.
    app.session_mut(one).unwrap().stopping = true;
    invited(&mut app);
    let refused = |app: &App| app.server_editor.as_ref().unwrap().error.clone().unwrap();
    assert!(refused(&app).starts_with("Still disconnecting"));
    let _ = app.update(Message::CancelServer);
    app.open_settings(SettingsPage::Servers);
    invited(&mut app);
    assert_eq!(refused(&app), "This server is already in the list.");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_connection_that_never_was_is_cancelled_and_not_disconnected() {
    let mut app = app();
    let (raid, _raid) = tried(&mut app, "raid.example", "Raid Night");
    app.stop_session(raid);
    assert_eq!(app.session(raid).unwrap().status, "Cancelling…");
    for reconnecting in [false, true] {
        let (work, _work) = on(&mut app, "work.example", "Work");
        let session = app.session_mut(work).unwrap();
        (session.connected, session.reconnecting) = (!reconnecting, reconnecting);
        app.stop_session(work);
        assert_eq!(app.session(work).unwrap().status, "Disconnecting…");
    }
}
