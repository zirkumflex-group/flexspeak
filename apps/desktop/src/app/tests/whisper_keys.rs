//! Whisper keys: holding and toggling them, whispering back, and switching a list to a group.

use super::*;

fn whisper_key(app: &mut App, key: whisper::Key, pressed: bool) {
    let _ = app.update(Message::Shortcut(shortcuts::Action::Whisper(key, pressed)));
}

fn whisper_target(app: &App) -> Option<(u64, whisper::Target)> {
    let going = app.whisper_shared.going()?;
    Some((going.server, (*going.target).clone()))
}

#[test]
fn a_whisper_key_holds_or_toggles_and_finds_its_server_wherever_you_look() {
    use whisper::{Key, List, Target};
    let (mut app, (first, _a), (second, _b)) = two_servers();
    app.session_mut(first).unwrap().address = "one.example".into();
    app.session_mut(second).unwrap().address = "two.example".into();
    let list = |name: &str, server: &str, toggle| List {
        server: server.into(),
        toggle,
        ..List::new(name.into(), name.into())
    };
    let held = list("held", "", false);
    let toggled = list("toggled", "two.example", true);
    let elsewhere = list("elsewhere", "three.example", false);
    app.whisper.lists = vec![held.clone(), toggled.clone(), elsewhere];

    // The press starts it and the release ends it.
    whisper_key(&mut app, Key::List(0), true);
    assert_eq!(whisper_target(&app), Some((first.0, Target::List(held))));
    whisper_key(&mut app, Key::List(0), true);
    whisper_key(&mut app, Key::List(0), false);
    assert_eq!(whisper_target(&app), None);
    assert!(app.whispering.is_none());

    // One press starts this one, for a server that isn't on screen, and the next ends it.
    // Looking at another server meanwhile changes nothing.
    let going = Some((second.0, Target::List(toggled)));
    whisper_key(&mut app, Key::List(1), true);
    whisper_key(&mut app, Key::List(1), false);
    assert_eq!(whisper_target(&app), going);
    let _ = app.update(Message::SwitchServer(second));
    let _ = app.update(Message::SwitchServer(first));
    assert_eq!(whisper_target(&app), going);
    whisper_key(&mut app, Key::List(1), true);
    assert_eq!(whisper_target(&app), None);

    // You aren't on that server: the key still keeps what you say from the channel.
    whisper_key(&mut app, Key::List(2), true);
    assert_eq!(whisper_target(&app), Some((0, Target::Nobody)));
    let status = app.whisper_status().unwrap();
    assert!(!status.reaches && status.detail.contains("three.example"));
    whisper_key(&mut app, Key::List(2), false);

    // The server goes while you whisper there: nobody hears the rest, least of all here.
    whisper_key(&mut app, Key::List(1), true);
    app.whisper_server_gone(second);
    assert_eq!(whisper_target(&app), Some((0, Target::Nobody)));
    assert!(app.whisper_status().unwrap().detail.contains("Second"));
    app.whisper_server_gone(first);
    assert!(whisper_target(&app).is_some(), "it wasn't there any more");
    let _ = app.update(Message::Whisper(whisper_app::Msg::Stop));
    assert_eq!(whisper_target(&app), None);
}

#[test]
fn whispering_back_stays_with_whoever_it_was_when_you_pressed_the_key() {
    use whisper::{Key, Target};
    let (mut app, (first, _a), (second, _b)) = two_servers();
    person(&mut app, first, 3, "mara");
    person(&mut app, second, 3, "theo");
    let to = |server: hub::SessionId, uid: &str| {
        let uid = uid.to_owned();
        Some((server.0, Target::Person { id: 3, uid }))
    };
    let whispers = |app: &mut App, server, from: &[u16], last| {
        let from = from.iter().copied().collect();
        app.whispered(server, from, last);
    };
    whisper_key(&mut app, Key::Reply, true);
    assert_eq!(whisper_target(&app), Some((0, Target::Nobody)));
    whisper_key(&mut app, Key::Reply, false);

    whispers(&mut app, first, &[3], Some(3));
    whispers(&mut app, first, &[], Some(3));
    whisper_key(&mut app, Key::Reply, true);
    assert_eq!(
        whisper_target(&app),
        to(first, "mara"),
        "after they stopped"
    );
    // Someone else whispers while you answer.
    whispers(&mut app, second, &[3], Some(3));
    whisper_key(&mut app, Key::Reply, true);
    assert_eq!(whisper_target(&app), to(first, "mara"));
    whisper_key(&mut app, Key::Reply, false);
    whisper_key(&mut app, Key::Reply, true);
    assert_eq!(whisper_target(&app), to(second, "theo"));
    whisper_key(&mut app, Key::Reply, false);

    // Letting go of a key you didn't start it with doesn't end what you started by hand.
    let _ = app.update(Message::Whisper(whisper_app::Msg::To(vec![3])));
    whisper_key(&mut app, Key::Reply, false);
    assert_eq!(whisper_target(&app), to(first, "mara"));
}

#[test]
fn going_to_a_group_and_back_keeps_the_people_on_the_list() {
    use whisper::{Entry, Whom};
    use whisper_app::Msg;
    let mut app = App::with_devices(audio::Devices::default(), None);
    let tell = |app: &mut App, msg| {
        let _ = app.update(Message::Whisper(msg));
    };
    let mara = Entry::Client {
        uid: "mara".into(),
        name: "Mara".into(),
    };
    tell(&mut app, Msg::NewWith(vec![mara.clone()]));
    let to = |app: &App| app.whisper_editor.as_ref().unwrap().list.to.clone();
    let people = Whom::Listed(vec![mara]);
    assert_eq!(to(&app), people);
    for _ in 0..2 {
        tell(&mut app, Msg::ToGroup(true));
        assert!(matches!(to(&app), Whom::Group(_)));
    }
    // No group is chosen, as no server is connected to choose one from.
    tell(&mut app, Msg::Save);
    assert!(app.whisper_editor.as_ref().unwrap().error.is_some());
    for _ in 0..2 {
        tell(&mut app, Msg::ToGroup(false));
        assert_eq!(to(&app), people);
    }
}
