//! The channel tree, a channel's menu, and the log below.

use super::connected::{add_session, connected, member};
use super::people::go_away;
use super::sharing::share_quick_no_game;
use crate::{App, client, settings};

scenes! {
    server_log, server_log_tall, server_log_by, server_log_folded, server_log_search,
    server_log_search_line, server_log_people, server_log_person, server_log_none, channel_tree,
    channel_tree_folded_below, channel_tree_away, channel_tree_spacers, channel_tree_spacer_lobby,
    channel_tree_large, channel_tree_large_open, channel_tree_large_narrowed,
    channel_tree_large_menu, channel_tree_mic_deactivated, channel_menu, channel_menu_default,
    channel_menu_full, channel_menu_denied, channel_menu_everyone, channel_tree_range, passing_name,
    passing_name_short, passing_name_lyl, channel_codec, channel_about, channel_about_long,
    channel_about_loading, channel_about_none, channel_about_refused, channel_about_failed,
}

/// A fuller server, as an evening looks: people in some channels and none in others, most of
/// them muted, and a subchannel. You are muted and deafened and no one is sharing.
pub fn channel_tree(s: &mut App) {
    share_quick_no_game(s);
    let person = |id, name: &str, mic_muted, sound_muted| client::Member {
        sound_muted,
        ..member(id, name, false, mic_muted)
    };
    let room = |id, name: &str, depth, members| client::Channel {
        id,
        name: name.into(),
        depth,
        members,
        members_visible: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let lobby = room(
        1,
        "Lobby",
        0,
        vec![
            member(1, "Jan", true, true),
            person(2, "Mara", true, true),
            person(3, "Theo", true, false),
        ],
    );
    s.server_mut().state.channels = vec![
        lobby.clone(),
        room(2, "War room", 0, Vec::new()),
        room(3, "Raid night", 0, vec![person(4, "Ines", true, false)]),
        room(4, "Scrims", 1, Vec::new()),
        room(5, "Strategy", 0, Vec::new()),
        room(
            6,
            "Late shift",
            0,
            vec![
                person(5, "Noor", true, false),
                person(6, "Kofi", false, false),
                person(7, "Lena", true, true),
            ],
        ),
    ];
    s.server_mut().state.current = Some(lobby);
    s.server_mut().talking.clear();
}

/// Folded over the people in the channels under them: a channel nobody is in itself, one with
/// someone of its own, one you are in two levels down, and one with nobody at all.
pub fn channel_tree_folded_below(s: &mut App) {
    channel_tree(s);
    let room = |id, name: &str, depth, members| client::Channel {
        id,
        name: name.into(),
        depth,
        members,
        members_visible: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let person = |id, name: &str| member(id, name, false, false);
    let yours = room(
        9,
        "Quiet corner",
        2,
        vec![member(1, "Jan", true, false), person(2, "Mara")],
    );
    s.server_mut().state.channels = vec![
        room(1, "Lobby", 0, vec![person(3, "Theo")]),
        room(2, "Games", 0, Vec::new()),
        room(
            3,
            "Raid night",
            1,
            vec![person(4, "Ines"), person(5, "Noor")],
        ),
        room(4, "Scrims", 1, vec![person(6, "Kofi")]),
        room(5, "Music", 0, vec![person(7, "Lena")]),
        room(6, "Requests", 1, vec![person(8, "Lukas")]),
        room(7, "Late shift", 0, Vec::new()),
        room(8, "Upstairs", 1, Vec::new()),
        yours.clone(),
        room(10, "War room", 0, Vec::new()),
        room(11, "Strategy", 1, Vec::new()),
        room(12, "Reading room", 0, Vec::new()),
    ];
    s.server_mut().state.current = Some(yours);
    s.server_mut().collapsed_channels = [2, 5, 7, 10].into();
}

/// Some of them away, with a message and without, one of them you.
pub fn channel_tree_away(s: &mut App) {
    channel_tree(s);
    for (id, message) in [(1, ""), (3, "back at 8"), (4, ""), (7, "Dinner")] {
        go_away(s, id, message);
    }
    s.server_mut().away = Some(String::new());
}

/// The evening tree with Kofi's microphone switched off in their client rather than muted, beside
/// Noor and Lena who muted theirs, so the two marks compare in one column.
pub fn channel_tree_mic_deactivated(s: &mut App) {
    channel_tree(s);
    for channel in &mut s.server_mut().state.channels {
        for member in &mut channel.members {
            if member.id == 6 {
                member.mic_deactivated = true;
            }
        }
    }
}

/// A server that parts its tree into sections with spacer channels: centred, left, right and
/// repeated labels and an empty one, none of them joinable.
pub fn channel_tree_spacers(s: &mut App) {
    channel_tree(s);
    let spacer = |id, name: &str| client::Channel {
        id,
        name: name.into(),
        members_visible: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let channels = &mut s.server_mut().state.channels;
    channels.insert(1, spacer(101, "[cspacer]━━ Games ━━"));
    channels.insert(4, spacer(102, "[*spacer1]─"));
    channels.insert(6, spacer(103, "[lspacer0]Quiet rooms"));
    channels.push(spacer(104, "[spacer0]"));
    channels.push(spacer(105, "[rspacer]AFK"));
}

/// A server whose entrance is a spacer: everyone arrives in it, you too, and it lists its people
/// under its label as any channel does. A second one has people without you.
pub fn channel_tree_spacer_lobby(s: &mut App) {
    channel_tree(s);
    let server = s.server_mut();
    let channels = &mut server.state.channels;
    channels[0].name = "[cspacer38] Entrance hall".into();
    channels[5].name = "[cspacer]Away".into();
    server.state.current = Some(channels[0].clone());
    let rule = |id| client::Channel {
        id,
        name: format!("[*spacer{id}]─"),
        members_visible: true,
        ..client::Channel::default()
    };
    channels.insert(1, rule(101));
    channels.insert(0, rule(102));
}

/// A big community server beside your own: over a hundred channels under labels, parted by lines
/// and empty spacers, and a handful with people in them. The offices, the police and the VIPs are
/// closed to you.
pub fn channel_tree_large(s: &mut App) {
    connected(s);
    s.server_mut().muted = false;
    let id = add_session(s, "", "ts.lyl.gg");
    let mut next = 1;
    let mut channels: Vec<client::Channel> = Vec::new();
    let mut label = 0;
    let mut add = |name: String, visible: bool, people: &[&str]| {
        let members = people
            .iter()
            .enumerate()
            .map(|(place, name)| client::Member {
                can_move: Some(false),
                ..member(
                    next * 10 + place as u16,
                    name,
                    *name == "Jan",
                    *name == "Kofi",
                )
            });
        // Everything under a label is in it.
        let spacer = name.starts_with('[') && name.contains("spacer");
        if spacer {
            label = u64::from(next);
        }
        channels.push(client::Channel {
            id: u64::from(next),
            name,
            parent: if spacer { 0 } else { label },
            depth: usize::from(!spacer),
            members: members.collect(),
            members_visible: visible,
            join_access: if visible {
                client::JoinAccess::Allowed
            } else {
                client::JoinAccess::Denied
            },
            ..client::Channel::default()
        });
        next += 1;
    };
    add("[*spacer1]─".into(), true, &[]);
    add("[cspacer2] Entrance hall".into(), true, &["Jan"]);
    add("[*spacer3]─".into(), true, &[]);
    add("[cspacer4]Team offices".into(), true, &[]);
    for name in [
        "Management",
        "Administration",
        "Developers",
        "Artists",
        "Moderation",
        "Mapping",
        "Meeting (please knock)",
        "Support briefing",
    ] {
        add(name.into(), false, &[]);
    }
    add("[cspacer5]Lounges".into(), true, &[]);
    for number in 1..=7 {
        let people: &[&str] = match number {
            2 => &["Mara", "Theo", "Noor"],
            5 => &["Kofi"],
            _ => &[],
        };
        add(format!("Lounge {number}"), true, people);
    }
    add("[*spacer6]─".into(), true, &[]);
    add("[cspacer7]Support".into(), true, &[]);
    for number in 1..=10 {
        add(format!("Support desk {number}"), true, &[]);
    }
    add("[cspacer8]Waiting for support".into(), true, &[]);
    add("[cspacer9]Daily from 12 to 24".into(), true, &[]);
    for name in ["Projects", "Accounts", "Bans", "Refunds", "Questions"] {
        let people: &[&str] = if name == "Bans" { &["Ines"] } else { &[] };
        add(format!("Waiting room – {name}"), true, people);
    }
    add("[cspacer10]Factions".into(), true, &[]);
    for number in 1..=16 {
        add(format!("Faction {number}"), true, &[]);
    }
    add("[spacer11]".into(), true, &[]);
    add("[cspacer12]Diplomacy".into(), true, &[]);
    for (number, seats) in [(1, 2), (2, 2), (3, 4)] {
        let people: &[&str] = if number == 1 { &["Lena"] } else { &[] };
        add(format!("Talk {number} - [{seats} seats]"), true, people);
    }
    add("[*spacer13]_".into(), true, &[]);
    add("[cspacer14]Rules".into(), true, &[]);
    add("[*spacer15]- ".into(), true, &[]);
    add("[cspacer16]Events".into(), true, &[]);
    for name in ["Stage", "Backstage", "Quiz night", "Cinema"] {
        add(name.into(), true, &[]);
    }
    for number in 1..=4 {
        add(format!("Team {number}"), true, &[]);
    }
    add("[*spacer17]_".into(), true, &[]);
    add("[cspacer18]━━ VIP ━━".into(), true, &[]);
    for number in 1..=4 {
        add(format!("VIP {number}"), false, &[]);
    }
    add("[cspacer19]Streamers".into(), true, &[]);
    for name in ["Live", "Recording", "Break"] {
        add(name.into(), true, &[]);
    }
    add("[*spacer20]_".into(), true, &[]);
    add("[cspacer21]Police command".into(), true, &[]);
    for number in 1..=13 {
        add(format!("Patrol {number:02}"), false, &[]);
    }
    add("[cspacer22]Police liaison".into(), true, &[]);
    for number in 1..=5 {
        add(format!("Interview {number}"), true, &[]);
    }
    let session = s.session_mut(id).expect("just added");
    session.connected = true;
    session.muted = true;
    session.state = client::Snapshot {
        server: "LiveYourLife".into(),
        server_version: "6.0.0".into(),
        current: channels.get(1).cloned(),
        channels,
        ..client::Snapshot::default()
    };
    let _ = s.update(crate::Message::SwitchServer(id));
}

/// The same with the offices opened, which you can't join, and the lounges closed.
pub fn channel_tree_large_open(s: &mut App) {
    channel_tree_large(s);
    let _ = s.update(crate::Message::ToggleSection(4));
    let _ = s.update(crate::Message::ToggleSection(13));
}

/// A large server where you see only your own channel's people: nothing is folded away, since
/// nothing says which of the others are empty.
pub fn channel_tree_large_narrowed(s: &mut App) {
    channel_tree_large(s);
    s.server_mut()
        .subscribe_all
        .store(false, std::sync::atomic::Ordering::Relaxed);
}

/// The servers' menu there: both servers with their pictures, a saved one you named yourself, and
/// the switch for every section at once.
pub fn channel_tree_large_menu(s: &mut App) {
    channel_tree_large(s);
    s.servers = vec![
        settings::Server::new("ts.zirkumflex.io"),
        settings::Server::new("ts.lyl.gg"),
        settings::Server {
            name: "Friday Squad".into(),
            own_name: "The Friday Night Raiders".into(),
            ..settings::Server::new("voice.friday.gg:9988")
        },
    ];
    s.ui.servers_menu = Some(super::super::state::ServersMenu::Name);
}

/// Right-clicking a channel you can join: Join, and fold it away.
pub fn channel_menu(s: &mut App) {
    channel_tree(s);
    s.ui.channel_menu = Some((3, rune::PointerPress { x: 150.0, y: 170.0 }));
}

/// The same menu on the channel this server joins on connecting.
pub fn channel_menu_default(s: &mut App) {
    channel_menu(s);
    let address = s.server().address.trim().to_owned();
    if let Some(server) = s
        .servers
        .iter_mut()
        .find(|server| server.address.trim() == address)
    {
        server.default_channel = Some(settings::DefaultChannel {
            id: 3,
            name: "Raid night".into(),
        });
    }
}

/// The channel the menu scenes are about: Raid night.
fn raid_night(s: &mut App) -> &mut client::Channel {
    &mut s.server_mut().state.channels[2]
}

/// It turned you away for being full, and still is.
pub fn channel_menu_full(s: &mut App) {
    channel_menu(s);
    let channel = raid_night(s);
    channel.limit = Some(1);
    channel.join_access = client::JoinAccess::Full;
}

/// The menu on a channel you may not join, which says so, on a server that isn't saved.
pub fn channel_menu_denied(s: &mut App) {
    channel_menu(s);
    raid_night(s).join_access = client::JoinAccess::Denied;
    let address = s.server().address.trim().to_owned();
    s.servers.retain(|server| server.address.trim() != address);
}

/// You were put in a channel with one of TeamSpeak's old codecs, which carries no voice for you.
pub fn channel_codec(s: &mut App) {
    channel_tree(s);
    let session = s.server_mut();
    (session.muted, session.deafened) = (false, false);
    session.state.silenced = true;
    session.server_controls = Some(crate::command_flow::AudioState {
        muted: false,
        deafened: false,
    });
    let id = s.active.expect("a server");
    let _ = s.update(crate::Message::Backend(
        id,
        client::Event::Warning {
            source: crate::alerts::Source::Codec,
            detail: client::NO_CODEC.into(),
        },
    ));
}

/// About Channel, with what its owner wrote for TeamSpeak: a banner, a heading, a line, a list
/// and a link.
pub fn channel_about(s: &mut App) {
    channel_about_loading(s);
    describe(
        s,
        "[center][img]https://example.org/banner.png[/img][/center]\n[center][size=14][b]Bring \
         food and a flask[/b][/size][/center]\n[hr]\nWe start on time.\n[list]\n[*]Tank: \
         Noor\n[*]Healer: Kofi\n[/list]\nThe plan: [url]https://example.org/raids/plan[/url]",
    );
}

/// Everything about it is long, and it needs a password.
pub fn channel_about_long(s: &mut App) {
    channel_about_loading(s);
    let rules = (1..=24).map(|n| format!("{n}. Be kind to whoever joins, they may be new here.\n"));
    describe(s, &rules.collect::<String>());
    let channel = raid_night(s);
    channel.name = "Raid night with everyone who has ever been on a boss with us".into();
    channel.topic = client::Typed(
        "Wednesdays and Sundays at 20:00, on Fridays only if Mara has the evening off".into(),
    );
    channel.has_password = true;
}

/// While the server is still asked for the description.
pub fn channel_about_loading(s: &mut App) {
    channel_menu(s);
    s.ui.channel_about = true;
    let channel = raid_night(s);
    channel.topic = client::Typed("Wednesdays and Sundays at 20:00".into());
    channel.limit = Some(10);
}

/// The server sent this as the description of [`raid_night`].
fn describe(s: &mut App, source: &str) {
    let words = client::Typed(super::super::channel_info::readable(source));
    s.server_mut().description = Some((3, client::Description::Text(words)));
}

/// A channel with nothing to say about itself.
pub fn channel_about_none(s: &mut App) {
    channel_menu(s);
    s.ui.channel_about = true;
    describe(s, "");
}

pub fn channel_about_refused(s: &mut App) {
    channel_about_loading(s);
    s.server_mut().description = Some((3, client::Description::Denied));
}

pub fn channel_about_failed(s: &mut App) {
    channel_about_loading(s);
    s.server_mut().description = Some((3, client::Description::Failed));
}

/// Ten hours of a busy server, running past midnight.
pub fn server_log(s: &mut App) {
    connected(s);
    s.chat_options.hidden = true;
    server_log_lines(s);
}

pub fn server_log_lines(s: &mut App) {
    use crate::server_log::Tone;
    use chrono::{Duration, NaiveDate};
    let start = NaiveDate::from_ymd_opt(2026, 11, 8)
        .unwrap()
        .and_hms_opt(14, 16, 0)
        .unwrap();
    let people = ["Mara", "Theo", "Ines", "Lukas", "Priya with a long name"];
    let happenings = [
        (Tone::Arrived, "connected"),
        (Tone::Moved, "joined Raid night"),
        (Tone::Stream, "started sharing"),
        (Tone::Moved, "was moved to Lobby"),
        (Tone::Stream, "stopped sharing"),
        (Tone::Left, "lost connection"),
        (Tone::Arrived, "connected"),
        (Tone::Left, "disconnected"),
    ];
    let log = &mut s.server_mut().log;
    log.add_at(start, Tone::Arrived, "", "Connected");
    for index in 0..240 {
        let (tone, action) = happenings[index % happenings.len()];
        let at = start + Duration::minutes(index as i64 * 5 / 2 + 2);
        log.add_at(at, tone, people[index * 3 % people.len()], action);
    }
}

/// The log dragged up to take more of the sidebar.
pub fn server_log_tall(s: &mut App) {
    server_log(s);
    s.log_pane.height = 300;
}

/// The log folded down to its heading, giving the channels the sidebar.
pub fn server_log_folded(s: &mut App) {
    server_log(s);
    s.log_pane.collapsed = true;
}

pub fn server_log_search(s: &mut App) {
    server_log(s);
    s.server_mut().log.searching = true;
    s.server_mut().log.set_query("raid".into());
    s.sync_fields();
}

/// Searched for what a line says, from the name into what they did.
pub fn server_log_search_line(s: &mut App) {
    server_log_search(s);
    s.server_mut().log.set_query("mara conn".into());
    s.sync_fields();
}

/// Who moved, kicked or banned someone, and what they gave as the reason.
pub fn server_log_by(s: &mut App) {
    use crate::server_log::Tone;
    server_log_tall(s);
    let night = chrono::NaiveDate::from_ymd_opt(2026, 11, 9)
        .unwrap()
        .and_hms_opt(0, 21, 0)
        .unwrap();
    let log = &mut s.server_mut().log;
    for (minute, tone, name, action) in [
        (0, Tone::Moved, "Theo", "was moved to Raid night by Mara"),
        (2, Tone::Moved, "You", "were moved to Raid night by Mara"),
        (5, Tone::Left, "Lukas", "was kicked by Mara"),
        (
            9,
            Tone::Left,
            "Priya with a long name",
            "was kicked from the channel by Mara: Wrong one, try the lobby",
        ),
        (
            12,
            Tone::Left,
            "Lukas",
            "was banned by Mara for 2 hours: Take a break",
        ),
    ] {
        log.add_at(
            night + chrono::Duration::minutes(minute),
            tone,
            name,
            action,
        );
    }
}

pub fn server_log_people(s: &mut App) {
    server_log(s);
    s.server_mut().log.searching = true;
    s.ui.log_people = true;
}

pub fn server_log_person(s: &mut App) {
    server_log(s);
    s.server_mut().log.searching = true;
    s.server_mut().log.set_person(Some("Mara".into()));
}

pub fn server_log_none(s: &mut App) {
    server_log(s);
    s.server_mut().log.searching = true;
    s.server_mut().log.set_query("zzz".into());
    s.sync_fields();
}

/// Right-clicking a channel while you may move everybody in yours.
pub fn channel_menu_everyone(s: &mut App) {
    channel_menu(s);
    for member in &mut s.server_mut().state.channels[0].members {
        member.can_move = (!member.is_self).then_some(true);
    }
    s.server_mut().state.current = Some(s.server().state.channels[0].clone());
}

/// A Shift-click on Noor after one on Theo: everybody between them, across channels.
pub fn channel_tree_range(s: &mut App) {
    channel_tree(s);
    let _ = s.update(crate::Message::SelectMember(3, crate::Pick::Only));
    let _ = s.update(crate::Message::SelectMember(5, crate::Pick::Range));
}

/// Another name being typed on your own row.
pub fn passing_name(s: &mut App) {
    channel_tree(s);
    let _ = s.update(crate::Message::OpenPassingName);
    let _ = s.update(crate::Message::PassingName("Jan (eating)".into()));
    s.ui.passing_name.focused = true;
    s.sync_fields();
}

/// One too short to be used.
pub fn passing_name_short(s: &mut App) {
    passing_name(s);
    let _ = s.update(crate::Message::PassingName("Jo".into()));
    let _ = s.update(crate::Message::SubmitPassingName);
    s.sync_fields();
}

/// The same on a server whose tree is a dense one.
pub fn passing_name_lyl(s: &mut App) {
    super::lyl::lyl(s);
    let _ = s.update(crate::Message::OpenPassingName);
    s.ui.passing_name.focused = true;
    s.sync_fields();
}
