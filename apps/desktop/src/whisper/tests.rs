use super::*;

fn node(id: u64, parent: u64, name: &str) -> ChannelNode {
    ChannelNode {
        id,
        parent,
        name: name.into(),
    }
}

fn tree() -> Vec<ChannelNode> {
    vec![
        node(1, 0, "Lobby"),
        node(2, 0, "[cspacer42]Polizeistreifen - ALTIS"),
        node(3, 2, "Leitstelle - Altis"),
        node(4, 3, "Funk 1"),
        node(5, 0, "[cspacer46]THW Einsatz"),
        node(6, 5, "Einsatzleitung - ALTIS"),
    ]
}

fn client(id: u16, uid: &str, channel: u64) -> ClientNode {
    ClientNode {
        id,
        uid: uid.into(),
        channel,
        ..ClientNode::default()
    }
}

fn listed(entries: Vec<Entry>) -> List {
    List {
        to: Whom::Listed(entries),
        ..List::new("id".into(), "List".into())
    }
}

#[test]
fn channel_paths_go_both_ways_and_fall_back_to_any_case() {
    let channels = tree();
    assert_eq!(
        channel_path(&channels, 3).as_deref(),
        Some("[cspacer42]Polizeistreifen - ALTIS/Leitstelle - Altis")
    );
    assert_eq!(
        find_channel(
            &channels,
            "[cspacer42]Polizeistreifen - ALTIS/Leitstelle - Altis"
        ),
        Some(3)
    );
    assert_eq!(find_channel(&channels, "lobby"), Some(1));
    assert_eq!(find_channel(&channels, "Leitstelle - Altis"), None);
    assert_eq!(find_channel(&channels, "Lobby/Missing"), None);
    let read = |path: &str| {
        let entry = Entry::Channel {
            path: path.into(),
            subchannels: false,
        };
        (entry.inside().unwrap_or_default(), entry.name())
    };
    let of = |inside: &str, name: &str| (inside.to_owned(), name.to_owned());
    assert_eq!(
        read("[cspacer42]Polizeistreifen - ALTIS/Leitstelle - Altis"),
        of("Polizeistreifen - ALTIS", "Leitstelle - Altis")
    );
    assert_eq!(read("[spacer0]/A"), of("[spacer0]", "A"));
    assert_eq!(read("Talk 1\\/2/Gate"), of("Talk 1/2", "Gate"));
    assert_eq!(read("Talk 1\\/2"), of("", "Talk 1/2"));
}

/// Lists from before kept such a name as it is, and never found it.
#[test]
fn a_channel_with_a_slash_in_its_name_is_found() {
    let mut channels = tree();
    channels.extend([
        node(7, 2, "957 Golf (Staatsbankchannel/Asservatenk.)"),
        node(8, 7, "Gate 1/2"),
        node(9, 0, "957 Golf (Staatsbankchannel"),
    ]);
    for id in 1..=9 {
        let path = channel_path(&channels, id).unwrap();
        assert_eq!(find_channel(&channels, &path), Some(id), "{path}");
    }
    let from_before =
        "[cspacer42]Polizeistreifen - ALTIS/957 Golf (Staatsbankchannel/Asservatenk.)";
    assert_eq!(find_channel(&channels, from_before), Some(7));
    let entry = |path: &str| Entry::Channel {
        path: path.into(),
        subchannels: false,
    };
    let now = channel_path(&channels, 7).unwrap();
    assert!(entry(from_before).same(&entry(&now)), "it is ticked");
    assert!(!entry(&now).same(&entry("957 Golf")));
    let deeper = format!("{from_before}/gate 1/2");
    assert_eq!(find_channel(&channels, &deeper), Some(8));
    assert_eq!(
        find_channel(&channels, &format!("{from_before}/Gate 1")),
        None
    );
    assert_eq!(find_channel(&channels, "Lobby/"), None);
    assert_eq!(find_channel(&channels, ""), None);
}

#[test]
fn listed_whispers_skip_yourself_the_absent_and_people_already_reached() {
    let list = listed(vec![
        Entry::Channel {
            path: "[cspacer42]Polizeistreifen - ALTIS/Leitstelle - Altis".into(),
            subchannels: true,
        },
        Entry::Channel {
            path: "Gone".into(),
            subchannels: false,
        },
        Entry::Client {
            uid: "aa".into(),
            name: "Mara".into(),
        },
        Entry::Client {
            uid: "bb".into(),
            name: "In Funk".into(),
        },
        Entry::Client {
            uid: "me".into(),
            name: "Me".into(),
        },
        Entry::Client {
            uid: "cc".into(),
            name: "Away".into(),
        },
    ]);
    let clients = [
        client(10, "aa", 1),
        client(11, "bb", 4),
        client(12, "me", 1),
    ];
    assert_eq!(
        resolve(&Target::List(list), &tree(), &clients, 12),
        Resolved::Listed {
            channels: vec![3, 4],
            clients: vec![10],
        }
    );
}

#[test]
fn a_whisper_names_no_more_than_every_server_takes() {
    let person = |id: u16| Entry::Client {
        uid: id.to_string(),
        name: id.to_string(),
    };
    let mut entries: Vec<Entry> = (1..=70).map(person).collect();
    for path in ["Lobby", "[cspacer42]Polizeistreifen - ALTIS"] {
        entries.push(Entry::Channel {
            path: path.into(),
            subchannels: false,
        });
    }
    let list = Target::List(listed(entries));
    let mut clients: Vec<_> = (1..=70).map(|id| client(id, &id.to_string(), 6)).collect();
    clients.push(client(80, "80", 1));
    let Resolved::Listed { channels, clients } = resolve(&list, &tree(), &clients, 90) else {
        panic!("a list");
    };
    assert_eq!(channels, [1], "only the channel with someone in it");
    assert_eq!(clients.len(), MOST_TARGETS - 1);
}

#[test]
fn a_person_is_who_they_are_and_not_their_number() {
    let mara = Target::Person {
        id: 7,
        uid: "mara".into(),
    };
    let reached = |clients: &[ClientNode]| match resolve(&mara, &tree(), clients, 1) {
        Resolved::Listed { clients, .. } => clients,
        group => panic!("{group:?}"),
    };
    assert_eq!(reached(&[client(7, "mara", 1), client(8, "mara", 1)]), [7]);
    // They reconnected, and somebody else has their old number.
    assert_eq!(reached(&[client(7, "theo", 1), client(9, "mara", 1)]), [9]);
    assert_eq!(reached(&[client(7, "theo", 1)]), [0u16; 0]);
}

#[test]
fn a_group_reaches_its_people_within_the_scope_seen_from_you() {
    let with = |id: u16, channel: u64, group: u64| ClientNode {
        server_groups: vec![group],
        channel_group: group + 1,
        ..client(id, "", channel)
    };
    // You are in Leitstelle, under the first spacer and over Funk 1.
    let clients = [
        client(1, "me", 3),
        with(2, 3, 5),
        with(3, 2, 5),
        with(4, 4, 5),
        with(5, 6, 5),
        with(6, 4, 9),
    ];
    let heard = |kind: GroupKind, id: u64, scope: Scope| {
        let to = Resolved::Group {
            kind: kind as u8,
            scope: scope as u8,
            id,
        };
        hearers(&to, &tree(), &clients, 1)
    };
    let of = |scope| heard(GroupKind::ServerGroup, 5, scope).unwrap();
    assert_eq!(of(Scope::Everywhere), [2, 3, 4, 5]);
    assert_eq!(of(Scope::MyChannel), [2]);
    assert_eq!(of(Scope::ParentChannel), [3]);
    assert_eq!(of(Scope::AllParentChannels), [3]);
    assert_eq!(of(Scope::MyChannelFamily), [2, 4]);
    assert_eq!(of(Scope::WholeFamily), [2, 3, 4]);
    assert_eq!(of(Scope::Subchannels), [4]);
    let all = Resolved::Group {
        kind: GroupKind::Everyone as u8,
        scope: Scope::Everywhere as u8,
        id: 0,
    };
    let others = hearers(&all, &tree(), &clients[1..], 1);
    assert_eq!(
        others.unwrap(),
        [2, 3, 4, 5, 6],
        "before you are listed yourself"
    );
    let all = heard(GroupKind::Everyone, 0, Scope::Subchannels).unwrap();
    assert_eq!(all, [4, 6]);
    let channel_group = heard(GroupKind::ChannelGroup, 10, Scope::Everywhere).unwrap();
    assert_eq!(channel_group, [6]);
    assert_eq!(
        heard(GroupKind::ChannelCommanders, 0, Scope::Everywhere),
        None,
        "the server doesn't say who they are"
    );
}

#[test]
fn only_its_own_key_ends_a_whisper() {
    let shared = Shared::default();
    let going = Going {
        server: 1,
        target: Arc::new(Target::Nobody),
    };
    shared.set(Some(going.clone()), Some(Key::List(2)));
    shared.released(Key::Reply);
    shared.released(Key::List(1));
    assert_eq!(shared.going(), Some(going.clone()));
    shared.released(Key::List(2));
    assert_eq!(shared.going(), None);
    // One started with the mouse goes on until Stop.
    shared.set(Some(going.clone()), None);
    shared.released(Key::List(2));
    assert_eq!(shared.going(), Some(going));
}

#[test]
fn everyone_else_is_quieter_only_while_asked_to_be_and_whispered_to() {
    let shared = Shared::default();
    let now = Instant::now();
    shared.hear(now);
    assert_eq!(shared.others(now), 1.0);
    shared.configure(&Settings {
        duck: true,
        ..Settings::default()
    });
    assert_eq!(shared.others(now), 0.5);
    assert_eq!(shared.others(now + Shared::DUCK), 1.0);
}

#[test]
fn whisper_packets_carry_their_targets() {
    use tsproto_packets::packets::{CodecType, PacketType};
    let channel = voice_packet(None, CodecType::OpusVoice, &[1, 2]);
    assert_eq!(channel.header().packet_type(), PacketType::Voice);
    let listed = voice_packet(
        Some(&Resolved::Listed {
            channels: vec![7],
            clients: vec![3, 4],
        }),
        CodecType::OpusVoice,
        &[1, 2],
    );
    assert_eq!(listed.header().packet_type(), PacketType::VoiceWhisper);
    // Codec, one channel, two clients, the channel's 8 bytes, the clients' 2 each, the voice.
    assert_eq!(
        &listed.content()[2..],
        &[4, 1, 2, 0, 0, 0, 0, 0, 0, 0, 7, 0, 3, 0, 4, 1, 2]
    );
    let group = voice_packet(
        Some(&Resolved::Group {
            kind: 0,
            scope: 1,
            id: 12,
        }),
        CodecType::OpusVoice,
        &[9],
    );
    assert_eq!(group.header().packet_type(), PacketType::VoiceWhisper);
    assert_eq!(
        &group.content()[2..],
        &[4, 0, 1, 0, 0, 0, 0, 0, 0, 0, 12, 9]
    );
}

#[test]
fn groups_carry_their_wire_values() {
    let list = List {
        to: Whom::Group(Group {
            kind: GroupKind::ChannelCommanders,
            id: 9,
            scope: Scope::MyChannelFamily,
        }),
        ..List::new("id".into(), "Commanders".into())
    };
    assert_eq!(
        resolve(&Target::List(list), &tree(), &[], 1),
        Resolved::Group {
            kind: 2,
            scope: 4,
            id: 0
        }
    );
}

#[test]
fn settings_round_trip_and_stay_out_of_the_file_when_default() {
    assert_eq!(serde_json::to_string(&Settings::default()).unwrap(), "{}");
    let settings = Settings {
        lists: vec![List {
            server: "ts.example.com".into(),
            key: "Ctrl+Shift+1".into(),
            ..listed(vec![Entry::Client {
                uid: "aa".into(),
                name: "Mara".into(),
            }])
        }],
        reply_key: "Ctrl+Shift+R".into(),
        accept: false,
        duck: true,
    };
    let json = serde_json::to_string(&settings).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
    assert!(settings.lists[0].for_server("TS.example.com "));
    assert!(!settings.lists[0].for_server("other"));
}

#[test]
fn a_few_people_and_channels_are_named_and_the_rest_counted() {
    let client = |name: &str| Entry::Client {
        uid: name.into(),
        name: name.into(),
    };
    let channel = |path: &str| Entry::Channel {
        path: path.into(),
        subchannels: false,
    };
    assert_eq!(listed(vec![]).summary(), "Nobody yet");
    assert_eq!(called(&[]), "");
    assert_eq!(called(&[client(" Mara ")]), "Mara");
    assert_eq!(called(&[client("Mara"), client("Theo")]), "Mara and Theo");
    let leads = channel("[cspacer42]Police - ALTIS/Dispatch");
    assert_eq!(
        called(&[client("Mara"), leads.clone(), channel("[cspacer1]Red Clan")]),
        "Mara, Dispatch and Red Clan"
    );
    let many = [client("A"), client("B"), client("C"), leads, client("D")];
    assert_eq!(called(&many), "A, B and 3 more");
    // As a list's name it fits where names are typed, whatever they are called.
    let long = |letter: &str| client(&letter.repeat(30));
    let three = [long("a"), long("b"), long("c")];
    let first = "a".repeat(30);
    assert_eq!(called(&three[..2]), format!("{first} and 1 more"));
    assert_eq!(called(&three), format!("{first} and 2 more"));
    assert_eq!(called(&[client(&"x".repeat(90))]).len(), LONGEST_NAME);
}
