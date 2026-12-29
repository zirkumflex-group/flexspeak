//! Shortcuts and whispering as the whole app plays them through: which server a list is for, a
//! whisper that goes on while its list changes, and what you're told while nobody hears you.

use super::connection;
use super::*;
use shortcuts::Binding;
use ts3_import::Found;
use whisper::{Entry, Group, GroupKind, Key, List, Scope, Target, Whom};
use whisper_app::{EDITOR, Msg, numbered_group};

/// On two servers, First on screen. Each has a room with someone in it, and a server group 12
/// of its own.
pub(super) struct Desk {
    pub app: App,
    pub first: hub::SessionId,
    pub second: hub::SessionId,
    _commands: [mpsc::Receiver<client::Command>; 2],
}

fn server(
    app: &mut App,
    name: &str,
    uid: &str,
) -> (hub::SessionId, mpsc::Receiver<client::Command>) {
    let connected = connection(app);
    let server = app.server_mut();
    server.connected = true;
    server.name = name.into();
    server.address = format!("{}.example", name.to_lowercase());
    server.state.server_uid = format!("uid of {name}");
    server.state.channels = vec![client::Channel {
        id: 1,
        name: format!("Room of {name}"),
        members: vec![client::Member {
            id: 3,
            uid: uid.into(),
            name: uid.to_uppercase(),
            ..Default::default()
        }],
        ..Default::default()
    }];
    server.state.server_groups = vec![client::Group {
        id: 12,
        name: format!("Officers of {name}"),
        default: false,
        named: false,
        icon: 0,
    }];
    connected
}

pub(super) fn desk() -> Desk {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (first, of_first) = server(&mut app, "First", "mara");
    let (second, of_second) = server(&mut app, "Second", "theo");
    let _ = app.update(Message::SwitchServer(first));
    Desk {
        app,
        first,
        second,
        _commands: [of_first, of_second],
    }
}

/// A list for one person, whom Second has.
pub(super) fn list(name: &str, server: &str) -> List {
    let person = Entry::Client {
        uid: "theo".into(),
        name: "Theo".into(),
    };
    List {
        server: server.into(),
        to: Whom::Listed(vec![person]),
        ..List::new(name.into(), name.into())
    }
}

/// A list for a server's group 12.
pub(super) fn officers(name: &str, server: &str) -> List {
    List {
        to: Whom::Group(Group {
            kind: GroupKind::ServerGroup,
            id: 12,
            scope: Scope::Everywhere,
        }),
        ..list(name, server)
    }
}

/// What a TeamSpeak had, with the server as its own settings name it.
fn found(list: List, server_uid: &str, server_name: &str) -> Found {
    Found {
        list,
        server_uid: server_uid.into(),
        server_name: server_name.into(),
        unmapped_key: None,
    }
}

impl Desk {
    pub fn tell(&mut self, msg: Msg) -> Task {
        self.app.update(Message::Whisper(msg))
    }

    pub fn key(&mut self, key: Key, pressed: bool) {
        let action = shortcuts::Action::Whisper(key, pressed);
        let _ = self.app.update(Message::Shortcut(action));
    }

    pub fn gone(&mut self, server: hub::SessionId) {
        let stopped = client::Event::Stopped(None);
        let _ = self.app.update(Message::Backend(server, stopped));
    }

    /// The server what you say goes to instead of the channel, and to whom there.
    pub fn going(&self) -> Option<(u64, Target)> {
        let going = self.app.whisper_shared.going()?;
        Some((going.server, (*going.target).clone()))
    }

    /// That it goes on to one of the saved lists, as that is now.
    pub fn goes_to(&self, server: hub::SessionId, list: usize) -> bool {
        let list = self.app.whisper.lists[list].clone();
        self.going() == Some((server.0, Target::List(list)))
    }

    pub fn detail(&self) -> String {
        self.app.whisper_status().expect("a whisper").detail
    }

    pub fn edited(&self) -> &List {
        &self.app.whisper_editor.as_ref().expect("the editor").list
    }

    fn servers(&self) -> Vec<String> {
        self.app.whisper_servers(self.edited())
    }

    /// The server whose people, channels and groups the editor offers.
    pub fn source(&self) -> Option<hub::SessionId> {
        self.app.whisper_source().map(|server| server.id)
    }
}

/// Group 12 as the editor offers it from a server.
pub(super) fn group_12(server: &str) -> Msg {
    Msg::Group {
        server: server.into(),
        kind: GroupKind::ServerGroup,
        id: 12,
    }
}

#[test]
fn a_whisper_list_is_offered_what_its_own_server_has() {
    let mut desk = desk();
    assert_eq!(desk.app.active, Some(desk.first), "the other one is shown");
    desk.app.whisper.lists = vec![list("raid", "second.example")];
    desk.tell(Msg::Edit(0));
    assert_eq!(desk.source(), Some(desk.second));

    // Both servers have a group 12.
    desk.tell(Msg::ToGroup(true));
    assert_eq!(numbered_group(desk.edited()), Some(0), "none is chosen yet");
    desk.tell(group_12("second.example"));
    assert_eq!(desk.edited().server, "second.example");
    let summary = desk.app.whisper_summary(desk.edited());
    assert!(summary.contains("Officers of Second"), "{summary}");

    // Nobody says what a server has that you aren't on.
    desk.tell(Msg::Server("third.example".into()));
    assert_eq!(desk.source(), None);
}

/// Its number means another group on every server.
#[test]
fn a_whisper_list_for_a_group_is_for_one_server() {
    let mut desk = desk();
    desk.tell(Msg::New);
    assert!(desk.servers().contains(&String::new()), "any server");
    desk.tell(Msg::ToGroup(true));
    desk.tell(group_12("first.example"));
    assert_eq!(numbered_group(desk.edited()), Some(12));
    assert_eq!(desk.edited().server, "first.example", "as it's offered");
    assert_eq!(desk.servers(), ["first.example", "second.example"]);

    // On another server it has to be chosen there.
    desk.tell(Msg::Server("second.example".into()));
    assert_eq!(numbered_group(desk.edited()), Some(0));
    desk.tell(Msg::Save);
    let error = desk.app.whisper_editor.as_ref().unwrap().error.clone();
    assert_eq!(error.as_deref(), Some("Choose a group."));
    desk.tell(group_12("second.example"));
    // Choosing the tab it is on already changes nothing.
    desk.tell(Msg::ToGroup(true));
    assert_eq!(numbered_group(desk.edited()), Some(12));
    desk.tell(Msg::Save);
    let saved = &desk.app.whisper.lists[0];
    assert_eq!(saved.server, "second.example");

    // Back at people and channels, it is for any server again.
    desk.tell(Msg::New);
    desk.tell(Msg::ToGroup(true));
    desk.tell(group_12("first.example"));
    desk.tell(Msg::ToGroup(false));
    assert_eq!(desk.edited().server, "");

    // One saved without a server goes where it did, until another is chosen.
    let old = officers("old", "");
    assert!(desk.app.whisper_servers(&old).contains(&String::new()));
}

#[test]
fn an_imported_whisper_list_stays_with_its_server() {
    let mut desk = desk();
    let mut raid = settings::Server::new("raid.example");
    raid.own_name = "Night Raiders".into();
    desk.app.servers = vec![settings::Server::new("one.example"), raid];
    desk.app.session_mut(desk.first).unwrap().state.server_uid6 = "6 of First".into();
    desk.app.open_settings(SettingsPage::Whisper);
    let people = list("people", "");
    desk.tell(Msg::ImportFound(
        vec![
            found(officers("address", "clan.example"), "", ""),
            found(officers("known", ""), "uid of Second", "Clan"),
            found(officers("unknown", ""), "uid of nobody", "Clan"),
            found(people, "uid of nobody", "Clan"),
            found(officers("six", ""), "6 of First", "Clan"),
            found(officers("saved", ""), "uid of raid", "Night Raiders"),
            found(officers("nowhere", ""), "", ""),
        ],
        Vec::new(),
    ));
    desk.tell(Msg::ImportConfirm);
    assert_eq!(
        desk.app.whisper_note.as_deref(),
        Some("7 whisper lists added.")
    );
    let lists = &desk.app.whisper.lists;
    let servers: Vec<&str> = lists.iter().map(|list| list.server.as_str()).collect();
    // The fourth one's people are found on any server.
    let known = ["clan.example", "second.example", "Clan", ""];
    assert_eq!(servers[..4], known);
    // Another server may have that name too, so the saved one isn't taken for it.
    assert_eq!(servers[4..], ["first.example", "Night Raiders", ""]);
    let groups: Vec<_> = lists.iter().map(numbered_group).collect();
    assert_eq!(
        groups[4..],
        [Some(12), Some(12), Some(0)],
        "which one is it?"
    );

    // The servers you are on have a group 12 too, which isn't meant.
    for (index, told) in [
        (0, "You aren't connected to clan.example"),
        (2, "You aren't connected to Clan"),
        (6, "No server group chosen"),
    ] {
        desk.key(Key::List(index), true);
        assert_eq!(desk.going(), Some((0, Target::Nobody)));
        assert_eq!(desk.detail(), told);
        desk.key(Key::List(index), false);
    }

    // The editor offers and keeps a server that isn't saved here.
    desk.tell(Msg::Edit(0));
    assert!(desk.servers().contains(&"clan.example".to_owned()));
    desk.tell(Msg::Save);
    assert_eq!(desk.app.whisper.lists[0].server, "clan.example");

    // Another server of that name isn't it, whatever address it has.
    let second = desk.second;
    let called = |desk: &mut Desk, uid: &str| {
        let mut state = desk.app.session(second).unwrap().state.clone();
        state.server = "Clan".into();
        state.server_uid = uid.into();
        let _ = desk
            .app
            .update(Message::Backend(second, client::Event::State(state)));
    };
    called(&mut desk, "uid of Second");
    assert_eq!(desk.app.whisper.lists[2].server, "Clan");
    desk.app.session_mut(second).unwrap().address = "Clan".into();
    desk.key(Key::List(2), true);
    assert_eq!(desk.going(), Some((0, Target::Nobody)));
    desk.key(Key::List(2), false);
    desk.app.session_mut(second).unwrap().address = "second.example".into();

    // Once you are on the one that is meant, the list is for its address, also where it is being
    // edited.
    desk.tell(Msg::Edit(2));
    assert_eq!(desk.source(), None);
    called(&mut desk, "uid of nobody");
    assert_eq!(desk.edited(), &desk.app.whisper.lists[2]);
    assert_eq!(desk.source(), Some(second));
    desk.tell(Msg::Save);
    let placed = &desk.app.whisper.lists[2];
    assert_eq!(
        (&*placed.server, &*placed.server_uid),
        ("second.example", "")
    );
    desk.key(Key::List(2), true);
    assert!(desk.goes_to(second, 2));
}

/// The settings file was edited, or another computer's settings came.
#[test]
fn a_whisper_and_its_editor_stay_with_their_list_in_settings_from_elsewhere() {
    let mut desk = desk();
    let raid = List {
        key: "F20".into(),
        ..list("raid", "second.example")
    };
    desk.app.whisper.lists = vec![list("others", ""), raid.clone()];
    let next = |desk: &Desk, lists: Vec<List>| {
        let whisper = whisper::Settings {
            lists,
            ..desk.app.whisper.clone()
        };
        settings::Settings {
            whisper,
            ..desk.app.edited_settings()
        }
    };
    desk.key(Key::List(1), true);
    desk.tell(Msg::Edit(1));
    let moved = next(&desk, vec![raid, list("others", "")]);
    desk.app.go_by(moved, |_| {});
    let second = desk.second;
    assert!(desk.goes_to(second, 0));
    assert_eq!(desk.app.whisper_editor.as_ref().unwrap().index, Some(0));
    desk.key(Key::List(0), false);
    assert_eq!(desk.going(), None, "its key ends it");

    let gone = next(&desk, vec![list("others", "")]);
    desk.app.go_by(gone, |_| {});
    assert_eq!(desk.app.whisper_editor.as_ref().unwrap().index, None);
    desk.tell(Msg::Save);
    let names = desk.app.whisper.lists.iter().map(|list| &*list.name);
    assert_eq!(names.collect::<Vec<_>>(), ["others", "raid"]);
}

/// Unlike a key another app holds, which is said once.
#[test]
fn a_key_that_cant_be_used_is_refused_each_time_it_is_chosen() {
    let mut desk = desk();
    let clash = whisper::Settings {
        reply_key: "F21".into(),
        lists: vec![List {
            key: "F21".into(),
            ..list("raid", "")
        }],
        ..Default::default()
    };
    for _ in 0..2 {
        assert!(!desk.app.save_whisper(clash.clone()));
        let card = desk.app.alerts.current().unwrap();
        assert_eq!(card.source, Source::Shortcuts);
        let id = card.id;
        desk.app.alerts.dismiss(id);
    }
    assert!(desk.app.whisper.lists.is_empty());
}

#[test]
fn a_whisper_goes_on_while_the_whisper_settings_change() {
    let mut desk = desk();
    let raid = List {
        toggle: true,
        ..list("raid", "second.example")
    };
    desk.app.whisper.lists = vec![list("others", ""), raid];
    desk.key(Key::List(1), true);
    let second = desk.second;
    assert!(desk.goes_to(second, 1));

    let mara = Entry::Client {
        uid: "mara".into(),
        name: "Mara".into(),
    };
    let add = |list| Msg::Put {
        list,
        who: vec![mara.clone()],
        on: true,
    };
    for msg in [Msg::Duck(true), Msg::Accept(false), add(0)] {
        desk.tell(msg);
        assert!(desk.goes_to(second, 1));
    }
    // Who is added to it hears the rest.
    desk.tell(add(1));
    let to = &desk.app.whisper.lists[1].to;
    assert!(matches!(to, Whom::Listed(entries) if entries.len() == 2));
    assert!(desk.goes_to(second, 1));

    // The list above it is deleted. Its key still ends it.
    let delete = |desk: &mut Desk| {
        desk.tell(Msg::Edit(0));
        desk.tell(Msg::Delete);
        // The second half of a double-click is no answer.
        desk.tell(Msg::Delete);
        let editor = desk.app.whisper_editor.as_mut().expect("it still asks");
        assert!(editor.remove_armed.on());
        editor.remove_armed = crate::armed::Armed::asked();
        desk.tell(Msg::Delete);
    };
    delete(&mut desk);
    assert!(desk.goes_to(second, 0));
    desk.key(Key::List(0), true);
    assert_eq!(desk.going(), None);

    // Deleted itself, it keeps what you say from the channel until you press Stop.
    desk.key(Key::List(0), true);
    delete(&mut desk);
    assert!(desk.app.whisper.lists.is_empty());
    assert_eq!(desk.going(), Some((0, Target::Nobody)));
    assert_eq!(desk.detail(), "This list was deleted");
    desk.tell(Msg::Stop);
    assert_eq!(desk.going(), None);
}

#[test]
fn a_whisper_whose_key_is_changed_while_held_waits_for_stop() {
    let mut desk = desk();
    let raid = List {
        key: "F9".into(),
        ..list("raid", "second.example")
    };
    desk.app.whisper.lists = vec![raid.clone()];
    let held = |desk: &Desk| desk.app.whispering.as_ref().map(|whisper| whisper.held);
    let save = |desk: &mut Desk, list: List| {
        let mut next = desk.app.whisper.clone();
        next.lists = vec![list];
        assert!(desk.app.save_whisper(next));
    };
    desk.key(Key::List(0), true);
    save(
        &mut desk,
        List {
            name: "Raid leads".into(),
            ..raid.clone()
        },
    );
    assert_eq!(held(&desk), Some(true), "it still ends with its key");
    // The key held down is no longer the list's, so letting go of it ends nothing.
    save(
        &mut desk,
        List {
            key: "F10".into(),
            ..raid
        },
    );
    assert_eq!(held(&desk), Some(false));
    let second = desk.second;
    assert!(desk.goes_to(second, 0));
}

#[test]
fn a_whisper_ends_with_the_last_server_wherever_it_went() {
    let raid = List {
        toggle: true,
        ..list("raid", "second.example")
    };
    // Its server goes first, then the last one, whose others would have heard the rest. One
    // whose connection is coming back would hear it too.
    for coming_back in [false, true] {
        let mut desk = desk();
        let (first, second) = (desk.first, desk.second);
        desk.app.whisper.lists = vec![raid.clone()];
        desk.key(Key::List(0), true);
        let other = desk.app.session_mut(first).unwrap();
        (other.connected, other.reconnecting) = (!coming_back, coming_back);
        desk.gone(second);
        assert_eq!(desk.going(), Some((0, Target::Nobody)));
        assert_eq!(desk.detail(), "Disconnected from Second");
        desk.gone(first);
        assert!(desk.app.whispering.is_none());
        assert_eq!(desk.going(), None, "the next server hears you");
    }
}

#[test]
fn recording_a_shortcut_ends_only_a_whisper_whose_key_is_held() {
    let mut desk = desk();
    let raid = list("raid", "second.example");
    let toggled = List {
        toggle: true,
        ..list("toggled", "second.example")
    };
    desk.app.whisper.lists = vec![raid, toggled];
    let record = Message::RecordShortcut(Binding::Mute);
    desk.key(Key::List(1), true);
    let _ = desk.app.update(record.clone());
    let second = desk.second;
    assert!(desk.goes_to(second, 1));
    let _ = desk.app.update(Message::CancelRecording);
    desk.key(Key::List(1), true);

    // Nothing says when this one's key is let go while the shortcuts are off.
    desk.key(Key::List(0), true);
    let _ = desk.app.update(record);
    assert_eq!(desk.going(), None);
}

/// The shortcuts are off while one is recorded, and in a game nothing would say so.
#[test]
fn a_recording_ends_as_the_window_is_left_or_hidden() {
    let left = |app: &mut App| {
        let _ = app.update(Message::WindowFocus(false));
    };
    for leave in [left, App::hide_window] {
        let mut app = App::with_devices(audio::Devices::default(), None);
        let before = app.keybind_draft.clone();
        let _ = app.update(Message::RecordShortcut(Binding::Mute));
        assert!(app.key_capture.is_some() && app.ui.key_capture.focused);
        leave(&mut app);
        assert!(app.key_capture.is_none() && !app.ui.key_capture.focused);
        assert_eq!(app.keybind_draft, before);
    }
}

#[test]
fn a_whisper_key_another_app_holds_is_marked_where_it_is_changed() {
    let mut desk = desk();
    let row = |index| Binding::Whisper(Key::List(index));
    let raid = List {
        key: "F9".into(),
        ..list("raid", "")
    };
    desk.app.whisper.lists = vec![list("others", ""), raid];
    desk.app.taken_shortcuts = vec![row(1)];
    assert!(desk.app.shortcut_taken(row(1)) && !desk.app.shortcut_taken(row(0)));
    desk.tell(Msg::Edit(1));
    assert!(desk.app.shortcut_taken(row(EDITOR)));
    // Another key was recorded, which is asked for once the list is saved.
    desk.app.whisper_editor.as_mut().unwrap().list.key = "F10".into();
    assert!(!desk.app.shortcut_taken(row(EDITOR)));
    desk.tell(Msg::Cancel);
    desk.tell(Msg::New);
    assert!(!desk.app.shortcut_taken(row(EDITOR)));
}

/// What the card about push-to-talk says, once all a message brings has happened.
fn cards(app: &mut App) -> Vec<String> {
    app.sync_push_to_talk();
    let cards = app.alerts.visible();
    let cards = cards
        .iter()
        .filter(|card| card.source == Source::PushToTalk);
    cards.map(|card| card.detail.clone()).collect()
}

fn talk_by(app: &mut App, mode: transmission::Mode) {
    let settings = transmission::Settings {
        mode,
        ..Default::default()
    };
    let _ = app.update(Message::Transmission(settings));
}

fn push_to_talk_key(app: &mut App, key: &str) {
    app.keybind_draft.push_to_talk = key.into();
    app.save_keybinds();
}

/// In push-to-talk mode and without a key for it.
fn unheard() -> App {
    let mut app = App::with_devices(audio::Devices::default(), None);
    push_to_talk_key(&mut app, "");
    talk_by(&mut app, transmission::Mode::PushToTalk);
    app
}

#[test]
fn push_to_talk_without_a_key_says_so_once_nobody_is_setting_it_up() {
    const SAYS: &str = "Push-to-talk has no key.";
    let mut app = unheard();
    assert!(cards(&mut app).is_empty(), "nobody is there to hear you");
    let (_, _commands) = connection(&mut app);
    assert!(cards(&mut app).is_empty(), "not connected yet");
    app.server_mut().connected = true;
    assert_eq!(cards(&mut app), [SAYS]);
    // Closed, it stays closed.
    let card = app.alerts.current().unwrap().id;
    let _ = app.update(Message::DismissAlert(card));
    assert!(cards(&mut app).is_empty() && cards(&mut app).is_empty());

    // The mode and its key are two steps, which it doesn't come between.
    app.open_settings(SettingsPage::Shortcuts);
    push_to_talk_key(&mut app, "F9");
    assert!(cards(&mut app).is_empty());
    push_to_talk_key(&mut app, "");
    assert!(cards(&mut app).is_empty());
    let _ = app.update(Message::CloseSettings);
    assert_eq!(cards(&mut app), [SAYS]);
    app.open_settings(SettingsPage::Shortcuts);
    assert_eq!(cards(&mut app), [SAYS], "until it's mended");
    push_to_talk_key(&mut app, "F9");
    assert!(cards(&mut app).is_empty());
}

#[test]
fn the_card_about_a_missing_push_to_talk_key_goes_with_what_it_is_about() {
    let mended: [fn(&mut App); 3] = [
        |app| push_to_talk_key(app, "F9"),
        |app| talk_by(app, transmission::Mode::Continuous),
        |app| {
            let id = app.active.unwrap();
            let stopped = client::Event::Stopped(None);
            let _ = app.update(Message::Backend(id, stopped));
        },
    ];
    for (index, mend) in mended.into_iter().enumerate() {
        let mut app = unheard();
        let (_, _commands) = connection(&mut app);
        app.server_mut().connected = true;
        assert_eq!(cards(&mut app).len(), 1);
        mend(&mut app);
        assert!(cards(&mut app).is_empty(), "{index}");
        assert!(!app.unheard);
    }
}

/// Reading them waits for a TeamSpeak that is writing its settings, which the window doesn't.
#[test]
fn teamspeaks_lists_are_read_aside_and_open_where_you_wait_for_them() {
    let mut desk = desk();
    let one = || vec![found(list("raid", ""), "", "")];
    desk.app.open_settings(SettingsPage::Whisper);
    // The task isn't run: it would read the TeamSpeak on this computer.
    assert!(matches!(desk.tell(Msg::ImportOpen), Task::Perform(_)));
    assert!(matches!(desk.tell(Msg::ImportOpen), Task::None), "once");
    assert!(desk.app.whisper_import.is_none());
    assert!(matches!(
        desk.tell(Msg::ImportFound(one(), Vec::new())),
        Task::None
    ));
    assert_eq!(desk.app.whisper_import.as_ref().unwrap().found.len(), 1);
    desk.tell(Msg::ImportCancel);

    // Without any there, a file TeamSpeak exported is all there is to choose.
    assert!(matches!(desk.tell(Msg::ImportOpen), Task::Perform(_)));
    let none = desk.tell(Msg::ImportFound(Vec::new(), Vec::new()));
    assert!(matches!(none, Task::ChooseWhisperLists));
    assert!(desk.app.whisper_import.is_some());
    desk.tell(Msg::ImportCancel);

    // Settings that couldn't be read may hold some, so nobody is sent looking for a file.
    desk.tell(Msg::ImportOpen);
    let unread = desk.tell(Msg::ImportFound(Vec::new(), vec![ts6_import::Program::Six]));
    assert!(matches!(unread, Task::None));
    assert_eq!(
        desk.app.whisper_import.as_ref().unwrap().error.as_deref(),
        Some("TeamSpeak 6's settings couldn't be read.")
    );
    desk.tell(Msg::ImportCancel);

    // By then you may be editing a list, or gone from the page.
    let elsewhere: [fn(&mut Desk); 2] = [
        |desk| {
            desk.tell(Msg::New);
        },
        |desk| {
            let _ = desk.app.update(Message::CloseSettings);
        },
    ];
    for go in elsewhere {
        desk.tell(Msg::ImportOpen);
        go(&mut desk);
        assert!(matches!(
            desk.tell(Msg::ImportFound(one(), Vec::new())),
            Task::None
        ));
        assert!(desk.app.whisper_import.is_none() && !desk.app.whisper_reading);
        desk.tell(Msg::Cancel);
    }
}
