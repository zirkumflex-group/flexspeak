//! Whisper lists as people keep them: those from before go on as they were, and new ones ask for
//! little more than who hears you.

use super::shortcut_tests::{Desk, desk, group_12, list, officers};
use super::*;
use shortcuts::Binding;
use whisper::{Entry, GroupKind, Key, List, Resolved, Target, Whom};
use whisper_app::Msg;

/// The settings file of somebody with a list of every kind, as build 186 wrote it.
const BEFORE: &str = include_str!("../tests/fixtures/settings-build-186.json");

/// On two servers with the lists from before: First is on screen, and has what most of them name.
fn with_lists_from_before() -> Desk {
    let saved: settings::Settings = serde_json::from_str(BEFORE).expect("it is read");
    let saved = saved.migrate();
    saved.validate().expect("and its shortcuts too");
    let mut desk = desk();
    let first = desk.first;
    let channels = &mut desk.app.session_mut(first).unwrap().state.channels;
    let channel = |id, parent, name: &str| client::Channel {
        id,
        parent,
        name: name.into(),
        ..Default::default()
    };
    channels.extend([
        channel(2, 1, "Below"),
        channel(3, 0, "[cspacer42]Polizeistreifen - ALTIS"),
        channel(4, 3, "Leitstelle - Altis"),
    ]);
    desk.app.whisper = saved.whisper;
    desk
}

fn written(whisper: &whisper::Settings) -> serde_json::Value {
    serde_json::to_value(whisper).unwrap()
}

#[test]
fn lists_from_before_are_the_same_after_an_update_and_after_being_looked_at() {
    let mut desk = with_lists_from_before();
    let file: serde_json::Value = serde_json::from_str(BEFORE).unwrap();
    assert_eq!(written(&desk.app.whisper), file["whisper"]);
    for index in 0..desk.app.whisper.lists.len() {
        let before = desk.app.whisper.lists[index].clone();
        desk.tell(Msg::Edit(index));
        desk.tell(Msg::Cancel);
        assert_eq!(desk.app.whisper.lists[index], before);
        desk.tell(Msg::Edit(index));
        desk.tell(Msg::Save);
        // One whose group nobody knows can't be saved without choosing it.
        let unknown = whisper_app::numbered_group(&before) == Some(0);
        assert_eq!(desk.app.whisper_editor.is_some(), unknown);
        desk.tell(Msg::Cancel);
        assert_eq!(desk.app.whisper.lists[index], before, "{}", before.name);
    }
    // An older version still reads what this one writes: nothing is in it that wasn't before.
    assert_eq!(written(&desk.app.whisper), file["whisper"]);
}

#[test]
fn lists_from_before_whisper_to_whom_they_did() {
    let mut desk = with_lists_from_before();
    let (first, second) = (desk.first.0, desk.second.0);
    let listed = |channels: &[u64], clients: &[u16]| Resolved::Listed {
        channels: channels.into(),
        clients: clients.into(),
    };
    let group = |kind, scope, id| Resolved::Group { kind, scope, id };
    let nobody = || (0, listed(&[], &[]));
    let expected = [
        ("Raid leads", (first, listed(&[], &[3]))),
        ("MARA", (first, listed(&[], &[3]))),
        ("New list", (first, listed(&[], &[]))),
        ("New Whisperlist", (first, listed(&[4, 3], &[3]))),
        ("Lobby and below", (first, listed(&[1, 2], &[]))),
        ("Officers", (second, group(0, 0, 12))),
        ("Leads here", (first, group(1, 1, 5))),
        ("Commanders", (first, group(2, 0, 0))),
        ("All of us", (first, group(3, 5, 0))),
        ("From before groups had a server", (first, group(0, 6, 12))),
        ("Waits for its server", nobody()),
        ("No group is known", nobody()),
        ("More than one whisper names", (first, listed(&[], &[]))),
        (
            "A name from TeamSpeak that is longer than the 64 letters there is room to type here",
            nobody(),
        ),
    ];
    let lists: Vec<List> = desk.app.whisper.lists.clone();
    assert_eq!(lists.len(), expected.len());
    for (index, (list, (name, goes))) in lists.iter().zip(expected).enumerate() {
        assert_eq!(list.name, name);
        desk.key(Key::List(index), true);
        let (server, target) = desk.going().expect("it whispers");
        let to = match desk.app.session(hub::SessionId(server)) {
            Some(session) => {
                let (channels, clients, own) = whisper_app::nodes(&session.state);
                whisper::resolve(&target, &channels, &clients, own)
            }
            None => whisper::resolve(&target, &[], &[], 0),
        };
        assert_eq!((server, to), goes, "{name}");
        if server == 0 {
            assert_eq!(target, Target::Nobody);
        }
        desk.key(Key::List(index), false);
        // One press more ends the ones a press started.
        if list.toggle {
            desk.key(Key::List(index), true);
            desk.key(Key::List(index), false);
        }
        assert_eq!(desk.going(), None, "{name}");
    }
}

fn person(uid: &str) -> Entry {
    Entry::Client {
        uid: uid.into(),
        name: uid.to_uppercase(),
    }
}

fn channel(path: &str) -> Entry {
    Entry::Channel {
        path: path.into(),
        subchannels: false,
    }
}

/// Whom a whisper going on reaches there, by their client IDs, with the channels it goes to.
fn reached(desk: &Desk) -> (u64, Resolved) {
    let (server, target) = desk.going().expect("a whisper");
    let session = desk.app.session(hub::SessionId(server)).expect("a server");
    let (channels, clients, own) = whisper_app::nodes(&session.state);
    let to = whisper::resolve(&target, &channels, &clients, own);
    (server, to)
}

#[test]
fn a_list_goes_by_who_is_on_it_until_somebody_names_it() {
    let mut desk = desk();
    let name = |desk: &Desk| desk.app.whisper.lists[0].name.clone();
    let put = |desk: &mut Desk, who: &str, on: bool| {
        let who = vec![person(who)];
        desk.tell(Msg::Put { list: 0, who, on });
        desk.app.whisper.lists[0].name.clone()
    };
    desk.tell(Msg::New);
    desk.tell(Msg::Tick(person("mara")));
    desk.tell(Msg::Save);
    assert_eq!(name(&desk), "MARA");
    assert_eq!(put(&mut desk, "theo", true), "MARA and THEO");
    // The field is empty and shows it as what it will be.
    desk.tell(Msg::Edit(0));
    assert_eq!(desk.edited().name, "");
    assert_eq!(desk.app.whisper_called(desk.edited()), "MARA and THEO");
    desk.tell(Msg::Tick(person("mara")));
    desk.tell(Msg::Save);
    assert_eq!(name(&desk), "THEO");
    assert_eq!(put(&mut desk, "theo", false), "New list");

    // A name somebody gave it stays, until they take it back.
    let rename = |desk: &mut Desk, name: &str| {
        desk.tell(Msg::Edit(0));
        desk.tell(Msg::Name(name.into()));
        desk.tell(Msg::Save);
    };
    rename(&mut desk, " Raid ");
    assert_eq!(put(&mut desk, "theo", true), "Raid");
    desk.tell(Msg::Edit(0));
    assert_eq!(desk.edited().name, "Raid");
    rename(&mut desk, "");
    assert_eq!(name(&desk), "THEO");

    // A group's name is only known on its server, which may be gone by the time it is saved.
    desk.tell(Msg::New);
    desk.tell(Msg::ToGroup(true));
    desk.tell(group_12("first.example"));
    desk.tell(Msg::Save);
    assert_eq!(desk.app.whisper.lists[1].name, "Officers of First");
    desk.tell(Msg::Edit(1));
    assert_eq!(desk.edited().name, "");
    let first = desk.first;
    desk.gone(first);
    desk.tell(Msg::Save);
    assert_eq!(desk.app.whisper.lists[1].name, "Officers of First");
}

#[test]
fn who_was_taken_off_a_list_comes_back_as_they_were() {
    let mut desk = desk();
    let room = Entry::Channel {
        path: "Room of First".into(),
        subchannels: true,
    };
    let mara = Entry::Client {
        uid: "mara".into(),
        name: "What she was called".into(),
    };
    let raid = List {
        to: Whom::Listed(vec![person("ines"), room, mara]),
        ..list("Raid", "")
    };
    desk.app.whisper.lists = vec![raid.clone()];
    desk.tell(Msg::Edit(0));
    // Its rows have them as they are today, and a channel without those under it.
    let rows = [person("mara"), channel("Room of First"), person("ines")];
    for row in rows.clone() {
        desk.tell(Msg::Tick(row));
    }
    assert_eq!(desk.edited().to.entries(), []);
    for row in rows {
        desk.tell(Msg::Tick(row));
    }
    assert_eq!(desk.edited(), &raid);
    desk.tell(Msg::Tick(person("theo")));
    assert_eq!(desk.edited().to.entries()[3..], [person("theo")]);
}

#[test]
fn a_new_list_is_for_one_server_once_something_only_that_has_is_on_it() {
    let mut desk = desk();
    let server = |desk: &Desk| desk.edited().server.clone();
    let room = || Msg::Tick(channel("Room of First"));
    desk.tell(Msg::New);
    desk.tell(Msg::Tick(person("mara")));
    assert_eq!(server(&desk), "", "people are found wherever they are");
    desk.tell(room());
    assert_eq!(server(&desk), "first.example");
    desk.tell(room());
    assert_eq!(server(&desk), "");
    desk.tell(Msg::ToGroup(true));
    desk.tell(Msg::Group {
        server: "first.example".into(),
        kind: GroupKind::Everyone,
        id: 0,
    });
    assert_eq!(server(&desk), "first.example", "everyone there");

    // The one you choose stays, and so does that of a saved list.
    desk.tell(Msg::ToGroup(false));
    desk.tell(Msg::Server("second.example".into()));
    desk.tell(room());
    assert_eq!(server(&desk), "second.example");
    desk.app.whisper.lists = vec![list("raid", "")];
    desk.tell(Msg::Edit(0));
    desk.tell(room());
    assert_eq!(server(&desk), "");
}

#[test]
fn which_server_a_list_is_for_is_asked_only_where_it_matters() {
    let mut desk = desk();
    desk.app.whisper.lists = vec![list("any", ""), list("one", "first.example")];
    let asked = |desk: &mut Desk| {
        [Msg::New, Msg::Edit(0), Msg::Edit(1)].map(|open| {
            desk.tell(open);
            let editor = desk.app.whisper_editor.as_ref().unwrap();
            desk.app.whisper_asks_server(editor)
        })
    };
    assert_eq!(asked(&mut desk), [true; 3], "on two servers at once");
    let second = desk.second;
    desk.gone(second);
    assert_eq!(asked(&mut desk), [false; 3], "there is no other");
    // Nothing is ticked that isn't on the one you are on, unless the list was for one before.
    desk.app.servers = vec![settings::Server::new("third.example")];
    assert_eq!(asked(&mut desk), [false, false, true]);
}

/// The one on screen goes first where it can.
#[test]
fn a_list_for_any_server_goes_where_somebody_on_it_is() {
    let mut desk = desk();
    let (first, second) = (desk.first.0, desk.second.0);
    let on = |who: &[&str]| List {
        to: Whom::Listed(who.iter().map(|uid| person(uid)).collect()),
        ..list("raid", "")
    };
    let below = |path: &str| List {
        to: Whom::Listed(vec![channel(path)]),
        ..list("raid", "")
    };
    for (list, server) in [
        (on(&["mara"]), first),
        (on(&["theo"]), second),
        (on(&["theo", "mara"]), first),
        (on(&["ines"]), first),
        (below("Room of Second"), second),
    ] {
        desk.app.whisper.lists = vec![list];
        desk.key(Key::List(0), true);
        assert_eq!(desk.going().unwrap().0, server);
        desk.key(Key::List(0), false);
    }
}

#[test]
fn a_shortcut_recorded_on_a_lists_row_is_saved_at_once() {
    let mut desk = desk();
    let raid = List {
        key: "F20".into(),
        ..list("raid", "")
    };
    desk.app.whisper.lists = vec![list("others", ""), raid];
    let record = |desk: &mut Desk, list: usize| {
        let row = Binding::Whisper(Key::List(list));
        let _ = desk.app.update(Message::RecordShortcut(row));
    };
    record(&mut desk, 0);
    desk.app.whisper_recorded(Key::List(0), "F20".into());
    let error = desk.app.key_capture.as_ref().unwrap().error.clone();
    let error = error.expect("why not");
    assert!(error.contains("raid"), "{error}");
    assert_eq!(desk.app.whisper.lists[0].key, "");
    desk.app.whisper_recorded(Key::List(0), "F21".into());
    assert!(desk.app.key_capture.is_none());
    assert_eq!(desk.app.whisper.lists[0].key, "F21");
    // Its own is no clash, and Backspace clears it.
    for key in ["F21", ""] {
        record(&mut desk, 0);
        desk.app.whisper_recorded(Key::List(0), key.into());
        assert!(desk.app.key_capture.is_none());
        assert_eq!(desk.app.whisper.lists[0].key, key);
    }

    // The lists change elsewhere meanwhile: it is still for the same one, or for none.
    record(&mut desk, 1);
    let next = |desk: &mut Desk, lists: Vec<List>| {
        let mut settings = desk.app.edited_settings();
        settings.whisper.lists = lists;
        desk.app.go_by(settings, |_| {});
        let capture = desk.app.key_capture.as_ref();
        capture.map(|capture| capture.binding)
    };
    let mut lists = desk.app.whisper.lists.clone();
    lists.reverse();
    let first = Some(Binding::Whisper(Key::List(0)));
    assert_eq!(next(&mut desk, lists.clone()), first);
    assert_eq!(next(&mut desk, lists[1..].to_vec()), None);
}

#[test]
fn several_people_from_a_menu_hear_you_at_once() {
    let mut desk = desk();
    let first = desk.first;
    let server = desk.app.session_mut(first).unwrap();
    server.muted = false;
    server.state.channels[0].members.push(client::Member {
        id: 5,
        uid: "ines".into(),
        name: "INES".into(),
        ..Default::default()
    });
    // One of them has left by now.
    desk.tell(Msg::To(vec![3, 9, 5]));
    let both = Resolved::Listed {
        channels: Vec::new(),
        clients: vec![3, 5],
    };
    assert_eq!(reached(&desk), (first.0, both));
    let status = desk.app.whisper_status().unwrap();
    assert_eq!(status.name, "MARA and INES");
    assert_eq!(status.detail, "Only they hear you");
    desk.tell(Msg::Stop);
    desk.tell(Msg::To(vec![9]));
    assert_eq!(desk.going(), None);
}

/// It was never found by its path, so a whisper to it reached nobody.
#[test]
fn a_channel_with_a_slash_in_its_name_can_be_whispered_to() {
    let mut desk = desk();
    let first = desk.first;
    let channels = &mut desk.app.session_mut(first).unwrap().state.channels;
    channels.push(client::Channel {
        id: 7,
        parent: 1,
        name: "Gate 1/2".into(),
        ..Default::default()
    });
    let gate = Resolved::Listed {
        channels: vec![7],
        clients: Vec::new(),
    };
    desk.tell(Msg::ToChannel(7));
    assert_eq!(reached(&desk), (first.0, gate.clone()));
    desk.tell(Msg::Stop);
    // A list from before has it as it is written.
    desk.app.whisper.lists = vec![List {
        to: Whom::Listed(vec![channel("Room of First/Gate 1/2")]),
        ..list("gate", "first.example")
    }];
    desk.key(Key::List(0), true);
    assert_eq!(reached(&desk), (first.0, gate));
}

#[test]
fn lists_follow_a_saved_server_to_its_new_address() {
    let (mut app, root) = super::tests::saved_fixture("whisper-moved");
    app.servers[0].address = "one.example:9987".into();
    app.whisper.lists = vec![
        list("people", "one.example:9987"),
        officers("officers", "One.example:9987"),
        list("elsewhere", "two.example"),
        list("anywhere", ""),
    ];
    let mut moved = |address: &str| {
        let _ = app.update(Message::EditServer(0));
        let _ = app.update(Message::ServerAddress(address.into()));
        let _ = app.update(Message::SubmitServer);
        assert!(app.server_editor.is_none());
        let saved = settings::load(&root.join("settings.json"));
        let saved = saved.unwrap().unwrap().whisper;
        assert_eq!(saved, app.whisper);
        saved.lists.into_iter().map(|list| list.server)
    };
    // The same server, only written another way.
    let servers: Vec<_> = moved("one.example").collect();
    assert_eq!(servers, ["one.example", "one.example", "two.example", ""]);
    // Its groups may have other numbers now.
    let servers: Vec<_> = moved("new.example").collect();
    assert_eq!(servers, ["new.example", "one.example", "two.example", ""]);
    let _ = std::fs::remove_dir_all(root);
}
