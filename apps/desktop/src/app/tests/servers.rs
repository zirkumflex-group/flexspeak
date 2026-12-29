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
