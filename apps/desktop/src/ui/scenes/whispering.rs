//! Push-to-talk and whisper lists: the pages, the editor, and a whisper under way.

use super::connected::{connected, member};
use super::servers::{another_server, servers};
use super::settings_pages::settings_at;
use super::tree::{channel_tree, channel_tree_large};
use crate::whisper::Key as WhisperKey;
use crate::{App, SettingsPage, client, transmission};

scenes! {
    push_to_talk_page, push_to_talk_connected, push_to_talk_no_key, settings_whisper_empty,
    settings_whisper, settings_whisper_taken, settings_whisper_recording, settings_whisper_edit,
    settings_whisper_edit_many, settings_whisper_edit_away, settings_whisper_edit_servers,
    settings_whisper_new, settings_whisper_new_picked, settings_whisper_search,
    settings_whisper_search_none, settings_whisper_group, settings_whisper_group_new,
    settings_whisper_group_away, settings_whisper_import, settings_whisper_import_many,
    settings_whisper_import_unread, settings_whisper_imported, settings_whisper_edit_taken,
    settings_whisper_import_empty, connected_whispering, connected_whisper_toggled,
    connected_whisper_nobody, connected_whisper_muted, connected_whisper_elsewhere,
    connected_whisper_deleted, whispered, member_menu_whisper, member_menu_whisper_several,
    channel_menu_whisper, whisper_new_from_menu,
}

/// Settings with push-to-talk chosen and its key set.
pub fn push_to_talk_page(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    s.transmission = transmission::Settings {
        mode: transmission::Mode::PushToTalk,
        ptt_release_ms: 200,
        ..transmission::Settings::default()
    };
    s.keybinds.push_to_talk = "Ctrl+Shift+Space".into();
    s.keybind_draft.push_to_talk = "Ctrl+Shift+Space".into();
    s.sync_fields();
}

/// Connected in push-to-talk with the key up: the voice panel waits instead of lighting up.
pub fn push_to_talk_connected(s: &mut App) {
    connected(s);
    s.transmission = transmission::Settings {
        mode: transmission::Mode::PushToTalk,
        ..transmission::Settings::default()
    };
    s.server_mut().transmitting = false;
    s.server_mut().talking = [2].into();
}

/// Connected in push-to-talk without a key for it: a card says that nobody hears you.
pub fn push_to_talk_no_key(s: &mut App) {
    push_to_talk_connected(s);
    s.keybinds.push_to_talk.clear();
    s.check_push_to_talk();
}

/// The list TeamSpeak 3 exported (tests/fixtures), as imported.
fn exported_whisper_list() -> crate::whisper::List {
    crate::ts3_import::parse_file(include_bytes!(
        "../../../tests/fixtures/POL20THW.whisperlist"
    ))
    .remove(0)
    .list
}

fn whisper_lists() -> crate::whisper::Settings {
    use crate::whisper::{Entry, Group, GroupKind, List, Scope, Whom};
    let person = |id: u16, name: &str| Entry::Client {
        uid: format!("uid-{id}"),
        name: name.into(),
    };
    crate::whisper::Settings {
        lists: vec![
            List {
                key: "Ctrl+Shift+1".into(),
                ..exported_whisper_list()
            },
            List {
                server: "ts.zirkumflex.io".into(),
                key: "Ctrl+Shift+2".into(),
                to: Whom::Listed(vec![
                    person(12, "Mara"),
                    person(13, "Theo"),
                    person(14, "Ines"),
                ]),
                ..List::new("raid".into(), "Raid leads".into())
            },
            List {
                server: "ts.zirkumflex.io".into(),
                toggle: true,
                to: Whom::Group(Group {
                    kind: GroupKind::ServerGroup,
                    id: 12,
                    scope: Scope::Everywhere,
                }),
                ..List::new("officers".into(), "Officers".into())
            },
        ],
        reply_key: "Ctrl+Shift+R".into(),
        ..Default::default()
    }
}

pub fn settings_whisper_empty(s: &mut App) {
    settings_at(s, SettingsPage::Whisper);
}

pub fn settings_whisper(s: &mut App) {
    settings_at(s, SettingsPage::Whisper);
    s.whisper = whisper_lists();
}

/// Another app holds the shortcut of the second list.
pub fn settings_whisper_taken(s: &mut App) {
    settings_whisper(s);
    let list = WhisperKey::List(1);
    s.taken_shortcuts = vec![crate::shortcuts::Binding::Whisper(list)];
}

/// The editor of that list: the shortcut can still be made one to press once.
pub fn settings_whisper_edit_taken(s: &mut App) {
    connected_altis(s);
    whisper_page(s, [crate::whisper_app::Msg::Edit(1)]);
    s.taken_shortcuts = vec![crate::shortcuts::Binding::Whisper(WhisperKey::List(1))];
}

/// A server whose channels the exported list names, with people in them.
fn connected_altis(s: &mut App) {
    connected(s);
    s.whisper = whisper_lists();
    let channel = |id: u64, parent: u64, depth: usize, name: &str, members: Vec<client::Member>| {
        client::Channel {
            id,
            parent,
            depth,
            name: name.into(),
            members,
            members_visible: true,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        }
    };
    let lobby = channel(
        1,
        0,
        0,
        "Lobby",
        vec![
            member(1, "Jan", true, false),
            member(15, "Lena", false, false),
        ],
    );
    s.server_mut().state.channels = vec![
        lobby.clone(),
        channel(20, 0, 0, "[cspacer42]Polizeistreifen - ALTIS", Vec::new()),
        channel(
            21,
            20,
            1,
            "Leitstelle - Altis",
            vec![
                member(12, "Mara", false, false),
                member(13, "Theo", false, false),
            ],
        ),
        channel(
            22,
            20,
            1,
            "Streife 1",
            vec![member(16, "Kai", false, false)],
        ),
        channel(30, 0, 0, "[cspacer46]THW Einsatz", Vec::new()),
        channel(
            31,
            30,
            1,
            "Einsatzleitung - ALTIS",
            vec![member(14, "Ines", false, false)],
        ),
        channel(40, 0, 0, "AFK", Vec::new()),
    ];
    s.server_mut().state.current = Some(lobby);
    s.server_mut().talking = [1].into();
    // Lena is the one you're with here who could be live.
    let stream = &mut s.server_mut().streaming.catalog[0];
    stream.publisher = 15;
    stream.name = "Lena’s screen".into();
    s.server_mut().state.server_groups = vec![client::Group {
        id: 12,
        name: "Officers".into(),
        icon: 0,
        default: false,
        named: false,
    }];
    for channel in &mut s.server_mut().state.channels {
        for member in &mut channel.members {
            if matches!(member.id, 12 | 14 | 15) {
                member.server_groups.push(12);
            }
        }
    }
}

/// The page about whispering, as these left it.
fn whisper_page(s: &mut App, done: impl IntoIterator<Item = crate::whisper_app::Msg>) {
    // A preview takes no keys from the system.
    s.shortcuts = None;
    s.open_settings(SettingsPage::Whisper);
    for msg in done {
        let _ = s.update(crate::Message::Whisper(msg));
    }
    s.sync_fields();
}

/// The second list goes by who is on it, and the third one's shortcut is being recorded: the one
/// that was pressed is the first one's.
pub fn settings_whisper_recording(s: &mut App) {
    connected_altis(s);
    s.whisper.lists[1].name = "Mara, Theo and Ines".into();
    whisper_page(s, []);
    let third = WhisperKey::List(2);
    let record = crate::shortcuts::Binding::Whisper(third);
    let _ = s.update(crate::Message::RecordShortcut(record));
    s.whisper_recorded(third, "Ctrl+Shift+1".into());
}

/// Editing the imported list on the server it is for: both channels are found.
pub fn settings_whisper_edit(s: &mut App) {
    connected_altis(s);
    whisper_page(s, [crate::whisper_app::Msg::Edit(0)]);
}

/// Twelve people on the list: they scroll, and the buttons stay.
pub fn settings_whisper_edit_many(s: &mut App) {
    connected_altis(s);
    if let crate::whisper::Whom::Listed(entries) = &mut s.whisper.lists[1].to {
        entries.extend((1..=9).map(|n| crate::whisper::Entry::Client {
            uid: format!("uid-squad-{n}"),
            name: format!("Squad member {n}"),
        }));
    }
    whisper_page(s, [crate::whisper_app::Msg::Edit(1)]);
}

/// Editing a list for another server than the one you are on: nobody can be added.
pub fn settings_whisper_edit_away(s: &mut App) {
    connected_altis(s);
    s.whisper.lists[1].server = "voice.friday.gg:9988".into();
    whisper_page(s, [crate::whisper_app::Msg::Edit(1)]);
}

/// On several servers. Theo is on the other one, and Ines is nowhere.
pub fn settings_whisper_edit_servers(s: &mut App) {
    connected_altis(s);
    let raid = another_server(s, "Raid Night", "raid.example");
    let theo = member(13, "Theo", false, false);
    s.session_mut(raid).expect("raid").state.channels = vec![client::Channel {
        id: 1,
        name: "Raid night".into(),
        members: vec![theo],
        ..client::Channel::default()
    }];
    for channel in &mut s.server_mut().state.channels {
        channel
            .members
            .retain(|member| !matches!(member.id, 13 | 14));
    }
    s.whisper.lists[1].server.clear();
    whisper_page(s, [crate::whisper_app::Msg::Edit(1)]);
}

pub fn settings_whisper_new(s: &mut App) {
    connected_altis(s);
    whisper_page(s, [crate::whisper_app::Msg::New]);
}

/// Somebody and a channel with what is under it were ticked, and nobody gave it a name.
pub fn settings_whisper_new_picked(s: &mut App) {
    use crate::whisper::Entry;
    use crate::whisper_app::Msg;
    channel_tree(s);
    let channels = &mut s.server_mut().state.channels;
    channels.retain(|channel| matches!(channel.id, 1..=4));
    channels[3].parent = 3;
    let night = "Raid night";
    let done = [
        Msg::New,
        Msg::Tick(Entry::Client {
            uid: "uid-3".into(),
            name: "Theo".into(),
        }),
        Msg::Tick(Entry::Channel {
            path: night.into(),
            subchannels: false,
        }),
        Msg::Subchannels(night.into(), true),
    ];
    whisper_page(s, done);
}

/// Looking for a channel among a hundred.
pub fn settings_whisper_search(s: &mut App) {
    use crate::whisper_app::Msg;
    channel_tree_large(s);
    whisper_page(s, [Msg::New, Msg::Query("lounge".into())]);
}

pub fn settings_whisper_search_none(s: &mut App) {
    use crate::whisper_app::Msg;
    channel_tree_large(s);
    whisper_page(s, [Msg::New, Msg::Query("nobody".into())]);
}

pub fn settings_whisper_group(s: &mut App) {
    connected_altis(s);
    whisper_page(s, [crate::whisper_app::Msg::Edit(2)]);
}

/// A new list turned to a group, and saved before one was chosen.
pub fn settings_whisper_group_new(s: &mut App) {
    use crate::whisper_app::Msg;
    connected_altis(s);
    whisper_page(s, [Msg::New, Msg::ToGroup(true), Msg::Save]);
}

/// The same for a group: its name is only known there. The server isn't saved here.
pub fn settings_whisper_group_away(s: &mut App) {
    connected_altis(s);
    s.whisper.lists[2].server = "ts.altis-life.example:9988".into();
    whisper_page(s, [crate::whisper_app::Msg::Edit(2)]);
}

/// The exported list, and lists TeamSpeak's settings had, one for a server that isn't saved here.
pub fn settings_whisper_import(s: &mut App) {
    use crate::whisper::{Entry, List, Whom};
    settings_at(s, SettingsPage::Whisper);
    let found = |list: List, unmapped: Option<&str>| crate::whisper_app::Candidate {
        found: crate::ts3_import::Found {
            list,
            server_uid: String::new(),
            server_name: String::new(),
            unmapped_key: unmapped.map(str::to_owned),
        },
        picked: true,
    };
    s.whisper_import = Some(crate::whisper_app::Import {
        found: vec![
            found(exported_whisper_list(), None),
            found(
                List {
                    server: "ts.zirkumflex.io".into(),
                    key: "F5".into(),
                    to: Whom::Listed(vec![
                        Entry::Client {
                            uid: "uid-12".into(),
                            name: "Mara".into(),
                        },
                        Entry::Client {
                            uid: "uid-13".into(),
                            name: "Theo".into(),
                        },
                    ]),
                    ..List::new("leads".into(), "Raid leads".into())
                },
                None,
            ),
            found(
                List {
                    to: Whom::Listed(vec![Entry::Channel {
                        path: "Ops/Briefing".into(),
                        subchannels: true,
                    }]),
                    ..List::new("briefing".into(), "Briefing".into())
                },
                Some("Mouse:4"),
            ),
            found(
                List {
                    server: "ts.altis-life.example:9988".into(),
                    ..whisper_lists().lists.remove(2)
                },
                None,
            ),
        ],
        error: None,
    });
}

/// More lists than the window has room for.
pub fn settings_whisper_import_many(s: &mut App) {
    settings_whisper_import(s);
    let import = s.whisper_import.as_mut().expect("the import");
    let template = import.found[1].clone();
    import.found.extend((1..=12).map(|n| {
        let mut more = template.clone();
        more.found.list.id = format!("squad-{n}");
        more.found.list.name = format!("Squad {n}");
        more.found.list.key = String::new();
        more
    }));
}

pub fn settings_whisper_import_empty(s: &mut App) {
    settings_at(s, SettingsPage::Whisper);
    s.whisper_import = Some(crate::whisper_app::Import::default());
}

/// TeamSpeak was there, but its settings couldn't be read.
pub fn settings_whisper_import_unread(s: &mut App) {
    settings_at(s, SettingsPage::Whisper);
    let unread = vec![crate::ts6_import::Program::Three];
    let found = crate::whisper_app::Msg::ImportFound(Vec::new(), unread);
    let _ = s.update(crate::Message::Whisper(found));
}

/// The page right after an import.
pub fn settings_whisper_imported(s: &mut App) {
    settings_whisper(s);
    s.whisper_note = Some("2 whisper lists added, 1 replaced.".into());
}

/// Holding the exported list's key: both its channels hear you.
pub fn connected_whispering(s: &mut App) {
    connected_altis(s);
    s.start_whisper(WhisperKey::List(0), true);
}

/// Whispering to a group, started with one press of its key: Stop ends it too.
pub fn connected_whisper_toggled(s: &mut App) {
    connected_altis(s);
    s.start_whisper(WhisperKey::List(2), false);
}

/// Everyone on the list is away, so what you say goes nowhere.
pub fn connected_whisper_nobody(s: &mut App) {
    connected_altis(s);
    for channel in &mut s.server_mut().state.channels {
        channel.members.retain(|member| member.is_self);
    }
    s.start_whisper(WhisperKey::List(1), true);
}

/// Your microphone is off, which a whisper doesn't change.
pub fn connected_whisper_muted(s: &mut App) {
    connected_altis(s);
    s.server_mut().muted = true;
    s.start_whisper(WhisperKey::List(1), false);
}

/// A whisper on one server while another is on screen.
pub fn connected_whisper_elsewhere(s: &mut App) {
    servers(s);
    s.whisper = whisper_lists();
    let raid = s.rail_sessions().nth(1).expect("raid").id;
    let channels = s.server().state.channels.clone();
    let session = s.session_mut(raid).expect("raid");
    session.muted = false;
    session.state.channels = channels;
    let address = session.address.clone();
    let list = &mut s.whisper.lists[1];
    list.server = address;
    list.to = crate::whisper::Whom::Group(crate::whisper::Group {
        kind: crate::whisper::GroupKind::Everyone,
        id: 0,
        scope: crate::whisper::Scope::Everywhere,
    });
    s.start_whisper(WhisperKey::List(1), true);
}

/// The list was deleted while you whisper to it: nobody hears the rest, until you press Stop.
pub fn connected_whisper_deleted(s: &mut App) {
    connected_altis(s);
    // A preview takes no keys from the system.
    s.shortcuts = None;
    s.start_whisper(WhisperKey::List(1), false);
    let mut next = s.whisper.clone();
    next.lists.remove(1);
    s.save_whisper(next);
}

/// Someone is whispering to you.
pub fn whispered(s: &mut App) {
    connected_altis(s);
    let here = s.active.expect("connected");
    s.whispered(here, [14].into(), Some(14));
    s.server_mut().talking = [14].into();
}

pub fn member_menu_whisper(s: &mut App) {
    connected_altis(s);
    s.ui.member_menu = Some((15, rune::PointerPress { x: 150.0, y: 120.0 }));
    s.ui.whisper_menu = true;
}

/// For two people at once, both on the second list.
pub fn member_menu_whisper_several(s: &mut App) {
    connected_altis(s);
    s.server_mut().selected_members = [12, 13].into();
    s.ui.member_menu = Some((13, rune::PointerPress { x: 150.0, y: 220.0 }));
    s.ui.whisper_menu = true;
}

pub fn channel_menu_whisper(s: &mut App) {
    connected_altis(s);
    s.ui.channel_menu = Some((21, rune::PointerPress { x: 150.0, y: 180.0 }));
    s.ui.whisper_menu = true;
}

/// New List… was picked in Lena's menu: who hears it is settled, and it waits for its shortcut.
pub fn whisper_new_from_menu(s: &mut App) {
    connected_altis(s);
    s.shortcuts = None;
    let mut members = s.server().state.channels.iter().flat_map(|c| &c.members);
    let lena = members.find(|member| member.id == 15);
    let lena = lena.and_then(crate::whisper_app::person);
    let new = crate::whisper_app::Msg::NewWith(lena.into_iter().collect());
    let _ = s.update(crate::Message::Whisper(new));
    s.sync_fields();
}
