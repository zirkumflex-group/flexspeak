//! Being known again on a server, as the whole app plays it through: when the card asks, what its
//! answers do, and what it says once you are back.

use super::arrival::{install, kept, run};
use super::*;
use super::{connection, on_disk, saved_fixture};
use crate::identity_app;
use client::{Channel, Command, Event, Group, Member, Snapshot};
use identity_app::{Card, Msg};
use std::time::Duration;
use ts6_import::Program::Three;

/// Everybody is in these two; the others were given to somebody.
const GUEST: u64 = 8;
const MEMBER: u64 = 7;
const CHANNEL_ADMIN: u64 = 5;

/// A server saved here that TeamSpeak has as a bookmark, with an identity of its own there, and
/// another it knows nothing of.
const RAIDERS: &str = "raiders.example.org";

type Commands = mpsc::Receiver<Command>;

/// An app on this server, on a computer with TeamSpeak 3.
fn on_server(name: &str, address: &str) -> (App, PathBuf, hub::SessionId, Commands) {
    let (mut app, root) = saved_fixture(name);
    install(&mut app, &root, &[Three]);
    app.save_preference(
        |saved| saved.servers[0].address = address.into(),
        "not saved",
    );
    let saved = app.saved.clone().unwrap();
    app.apply_settings(saved);
    app.address = address.into();
    let (id, commands) = connection(&mut app);
    (app, root, id, commands)
}

/// The server lets you in, and tells which groups you are in.
fn arrive(app: &mut App, id: hub::SessionId, server_groups: &[u64], channel_group: u64) {
    let _ = app.update(Message::Backend(id, Event::Connected("One".into())));
    let group = |id, default| Group {
        id,
        default,
        ..Group::default()
    };
    let state = Snapshot {
        server: "One".into(),
        channels: vec![Channel {
            id: 1,
            members: vec![Member {
                id: 3,
                is_self: true,
                server_groups: server_groups.into(),
                channel_group,
                ..Member::default()
            }],
            ..Channel::default()
        }],
        server_groups: vec![group(MEMBER, false), group(GUEST, true)],
        channel_groups: vec![group(CHANNEL_ADMIN, false), group(GUEST, true)],
        ..Snapshot::default()
    };
    let _ = app.update(Message::Backend(id, Event::State(state)));
}

fn card(app: &App) -> &Card {
    &app.server().recognition.card
}

/// Lets this long pass since the server let you in.
fn after(app: &mut App, seconds: u64) {
    app.recognize(Instant::now() + Duration::from_secs(seconds));
}

fn answer(app: &mut App, msg: Msg) {
    let task = app.update(Message::Identity(msg));
    run(app, task);
}

/// The identity the connection was told to go by, if it was.
fn told(commands: &mut Commands) -> Option<tsclientlib::Identity> {
    while let Ok(command) = commands.try_recv() {
        if let Command::Identity(client::NewIdentity(identity)) = command {
            return Some(identity);
        }
    }
    None
}

#[test]
fn a_guest_is_asked_where_teamspeak_may_know_better_and_nobody_else_is() {
    let (mut app, root, id, _commands) = on_server("guest", RAIDERS);
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 1);
    assert_eq!(*card(&app), Card::None, "more groups may still come");
    after(&mut app, 3);
    assert_eq!(*card(&app), Card::Guest);
    // Closed, it stays away until being a guest stands in the way.
    answer(&mut app, Msg::Close(id));
    after(&mut app, 60);
    assert_eq!(*card(&app), Card::None);
    let _ = app.update(Message::Backend(id, Event::PermissionDenied));
    assert_eq!(*card(&app), Card::Guest);
    let _ = std::fs::remove_dir_all(root);

    let known: [(&str, &[u64], u64); 2] = [
        ("a group of the server's", &[MEMBER], GUEST),
        ("a group in the channel", &[GUEST], CHANNEL_ADMIN),
    ];
    for (why, groups, channel) in known {
        let (mut app, root, id, _commands) = on_server("known", RAIDERS);
        arrive(&mut app, id, groups, channel);
        after(&mut app, 3);
        assert_eq!(*card(&app), Card::None, "{why}");
        let _ = app.update(Message::Backend(id, Event::PermissionDenied));
        assert_eq!(
            *card(&app),
            Card::None,
            "{why}: another identity won't help"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    // Without a TeamSpeak here there is no other you could be.
    let (mut app, root, id, _commands) = on_server("no-teamspeak", RAIDERS);
    app.identities.teamspeak.clear();
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    assert_eq!(*card(&app), Card::None);
    let _ = std::fs::remove_dir_all(root);

    // A server that keeps its groups to itself isn't guessed about.
    let (mut app, root, id, _commands) = on_server("no-groups", RAIDERS);
    arrive(&mut app, id, &[], 0);
    for seconds in [3, 30] {
        after(&mut app, seconds);
        assert_eq!(*card(&app), Card::None);
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn use_my_identity_brings_it_over_and_goes_back_in_with_it() {
    let (mut app, root, id, mut commands) = on_server("use", RAIDERS);
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    assert!(app.identities.kept.is_empty(), "nothing is read unasked");
    let task = app.update(Message::Identity(Msg::Use(id)));
    assert_eq!(*card(&app), Card::Reading);
    let again = app.update(Message::Identity(Msg::Use(id)));
    assert!(matches!(again, Task::None), "it is asked once");
    run(&mut app, task);

    // Its bookmark there uses an identity of its own, which this server has from now on.
    let clan = kept(&app, "Clan");
    assert_eq!(app.servers[0].identity, clan);
    assert_eq!(on_disk(&app).servers[0].identity, clan);
    assert_eq!(*card(&app), Card::Changing);
    let theirs = app.identities.load(&clan).unwrap().key().to_pub();
    let used = told(&mut commands).expect("the connection is told");
    assert_eq!(used.key().to_pub(), theirs);
    assert_eq!(app.server().identity, Some(theirs));

    // It is no lost connection, and the server knows you again.
    let lost = Event::Status(client::CONNECTION_LOST.into());
    let _ = app.update(Message::Backend(id, lost));
    assert!(app.server().reconnecting && app.alerts.current().is_none());
    arrive(&mut app, id, &[MEMBER], GUEST);
    after(&mut app, 3);
    assert!(matches!(card(&app), Card::Known(_)));
    after(&mut app, 30);
    assert_eq!(*card(&app), Card::None, "good news doesn't stay");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_server_that_isnt_in_teamspeak_gets_its_usual_identity_and_may_not_know_that_one() {
    let (mut app, root, id, mut commands) = on_server("stranger", "new.example");
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    answer(&mut app, Msg::Use(id));
    assert_eq!(app.servers[0].identity, kept(&app, "Marlow"));
    assert!(told(&mut commands).is_some());
    let lost = Event::Status(client::CONNECTION_LOST.into());
    let _ = app.update(Message::Backend(id, lost));
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    assert_eq!(*card(&app), Card::Stranger);
    // From there it leads to the list, which has the others too.
    answer(&mut app, Msg::Choose(id));
    assert_eq!(*card(&app), Card::None);
    assert_eq!(app.server_editor.as_ref().unwrap().index, Some(0));
    assert_eq!(app.ui.open, Some(ui::settings::IDENTITY_LIST));
    // Back to Flexspeak's own on purpose, nothing is asked: there is no better one.
    let _ = app.update(Message::ServerIdentity(String::new()));
    let _ = app.update(Message::SubmitServer);
    assert!(app.server_editor.is_none() && app.servers[0].identity.is_empty());
    assert!(told(&mut commands).is_some());
    assert_eq!(app.server().identity, None);
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    assert_eq!(*card(&app), Card::None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn no_is_asked_once_on_a_server() {
    let (mut app, root, id, _commands) = on_server("no", RAIDERS);
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    answer(&mut app, Msg::NewThere(id));
    assert_eq!(*card(&app), Card::None);
    assert!(on_disk(&app).servers[0].new_there);
    let _ = app.update(Message::Backend(id, Event::PermissionDenied));
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    assert_eq!(*card(&app), Card::None);
    assert!(app.identities.kept.is_empty(), "nothing was read for it");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn what_cant_be_read_says_why_and_can_be_tried_again() {
    let (mut app, root, id, mut commands) = on_server("unread", RAIDERS);
    let there = std::mem::replace(&mut app.identities.teamspeak, vec![root.join("nowhere.db")]);
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    answer(&mut app, Msg::Use(id));
    let Card::Failed(why) = card(&app).clone() else {
        panic!("{:?}", card(&app));
    };
    assert!(why.ends_with('.'), "{why}");
    assert!(told(&mut commands).is_none() && app.servers[0].identity.is_empty());
    app.identities.teamspeak = there;
    answer(&mut app, Msg::Use(id));
    assert_eq!(*card(&app), Card::Changing);
    assert!(told(&mut commands).is_some());
    let _ = std::fs::remove_dir_all(root);
}

/// You left while TeamSpeak was being read: what it had is kept, and nobody reconnects.
#[test]
fn an_answer_that_comes_after_you_left_changes_nothing_there() {
    let (mut app, root, id, mut commands) = on_server("left", RAIDERS);
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    let task = app.update(Message::Identity(Msg::Use(id)));
    answer(&mut app, Msg::Close(id));
    run(&mut app, task);
    assert_eq!(app.identities.kept.len(), 2);
    assert!(told(&mut commands).is_none() && app.servers[0].identity.is_empty());
    assert_eq!(*card(&app), Card::None);
    let _ = std::fs::remove_dir_all(root);
}

/// Edit Server changes it on a server you are on as well, which takes a new connection.
#[test]
fn another_identity_in_edit_server_goes_back_in_at_once() {
    let (mut app, root, id, mut commands) = on_server("edit", RAIDERS);
    arrive(&mut app, id, &[GUEST], GUEST);
    after(&mut app, 3);
    let _ = app.update(Message::EditIdentity(0));
    let task = app.update(Message::ImportIdentities);
    run(&mut app, task);
    // The one TeamSpeak uses here is chosen as they come over.
    let clan = kept(&app, "Clan");
    assert_eq!(app.server_editor.as_ref().unwrap().identity, clan);
    assert!(told(&mut commands).is_none(), "not before it is saved");
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers[0].identity, clan);
    assert!(told(&mut commands).is_some());
    assert_eq!(*card(&app), Card::Changing);

    // On the way there for the first time it can't be changed: that isn't started over.
    app.server_mut().connected = false;
    assert!(!app.identity_changeable(0));
    let _ = app.update(Message::EditServer(0));
    let _ = app.update(Message::ServerIdentity(String::new()));
    let _ = app.update(Message::SubmitServer);
    assert_eq!(app.servers[0].identity, clan);
    assert!(told(&mut commands).is_none());
    let _ = std::fs::remove_dir_all(root);
}

/// Who goes back to Flexspeak's own chose that, connected or not, and isn't asked the next time.
/// Who chooses another one wants to be known, whatever they said before.
#[test]
fn choosing_who_you_are_there_answers_the_card() {
    for connected in [true, false] {
        let (mut app, root, id, _commands) = on_server("chosen", RAIDERS);
        arrive(&mut app, id, &[GUEST], GUEST);
        after(&mut app, 3);
        answer(&mut app, Msg::Use(id));
        let clan = kept(&app, "Clan");
        assert_eq!(app.servers[0].identity, clan);
        if !connected {
            app.sessions.clear();
        }
        let mut choose = |identity: &str| {
            let _ = app.update(Message::EditServer(0));
            let _ = app.update(Message::ServerIdentity(identity.into()));
            let _ = app.update(Message::SubmitServer);
            assert_eq!(app.servers[0].identity, identity, "{connected}");
            app.servers[0].new_there
        };
        assert!(choose(""), "{connected}");
        // Saved again for something else, it stays as it was.
        assert!(choose(""), "{connected}");
        assert!(!choose(&clan), "{connected}");
        assert!(choose(""), "{connected}");
        assert!(on_disk(&app).servers[0].new_there);
        if connected {
            // The next time you arrive there as a guest.
            app.server_mut().recognition = identity_app::Recognition::default();
            arrive(&mut app, id, &[GUEST], GUEST);
            after(&mut app, 3);
            assert_eq!(*card(&app), Card::None);
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
