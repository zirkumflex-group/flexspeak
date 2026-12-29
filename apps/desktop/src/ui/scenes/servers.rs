//! Several servers at once, and those that are away or on their way back.

use std::time::{Duration, Instant};

use super::connected::{add_session, connected, connected_quiet, member};
use super::dialogs::microphone_missing;
use crate::{App, client, hub, settings};

/// One more server, connected, with nothing on screen for it yet.
pub fn another_server(s: &mut App, name: &str, address: &str) -> hub::SessionId {
    let id = add_session(s, name, address);
    let session = s.session_mut(id).expect("just added");
    session.connected = true;
    session.state.server = name.into();
    session.state.server_version = "6.0.0".into();
    id
}

/// Four servers at once, showing each kind of state the rail draws.
pub fn servers(s: &mut App) -> [hub::SessionId; 3] {
    connected(s);
    let mine = s.server_mut();
    mine.muted = false;
    mine.talking = [2].into();
    let raid = another_server(s, "Raid Night", "raid.example");
    if let Some(session) = s.session_mut(raid) {
        session.muted = true;
    }
    let work = another_server(s, "Work", "work.example");
    if let Some(session) = s.session_mut(work) {
        session.muted = true;
        session.deafened = true;
    }
    let friends = add_session(s, "Friends", "friends.example");
    if let Some(session) = s.session_mut(friends) {
        session.status = "Connecting…".into();
    }
    [raid, work, friends]
}

/// One server has no rail: its name in the sidebar opens the servers, the saved ones to
/// connect to and the way to add one.
pub fn server_switch(s: &mut App) {
    connected_quiet(s);
    s.server_mut().talking.clear();
    s.ui.servers_menu = Some(super::super::state::ServersMenu::Name);
}

/// On two servers the rail stands, and the name lists both above the saved ones.
pub fn server_switch_two(s: &mut App) {
    server_switch(s);
    let friday = another_server(s, "Friday Squad", "voice.friday.gg:9988");
    if let Some(session) = s.session_mut(friday) {
        session.muted = true;
    }
}

/// Eight saved servers: a small window has room for the whole list, down to the way out.
pub fn server_switch_saved(s: &mut App) {
    server_switch(s);
    for (name, address) in [
        ("Raid Night", "raid.example"),
        ("Work", "work.example"),
        ("Minecraft", "craft.example"),
        ("Uni", "uni.example"),
        ("Beta", "beta.example"),
    ] {
        s.servers.push(settings::Server {
            name: name.into(),
            ..settings::Server::new(address)
        });
    }
}

/// On eight servers, one of them down: what waits on each stands beside it, as on the rail.
pub fn server_switch_several(s: &mut App) {
    servers_eight(s);
    s.ui.servers_menu = Some(super::super::state::ServersMenu::Name);
}

pub fn server_switch_light(s: &mut App) {
    server_switch(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

pub fn servers_rail(s: &mut App) {
    servers(s);
}

/// Someone poked you twice on a server you aren't looking at.
pub fn servers_poked(s: &mut App) {
    let [_, work, _] = servers(s);
    if let Some(session) = s.session_mut(work) {
        session.unseen_pokes = 2;
    }
}

/// Eight servers, each in a colour of its own, with every kind of thing that can wait there.
pub fn servers_eight(s: &mut App) {
    let [raid, work, _] = servers(s);
    let names = [
        ("Friday Squad", "friday.example"),
        ("Minecraft", "craft.example"),
        ("Uni", "uni.example"),
        ("Beta", "beta.example"),
    ];
    let more = names.map(|(name, address)| another_server(s, name, address));
    s.session_mut(raid).expect("raid").unseen_mentions = 3;
    s.session_mut(work).expect("work").unseen_pokes = 1;
    let friday = s.session_mut(more[0]).expect("friday");
    friday.muted = false;
    friday.unseen_mentions = 12;
    let craft = s.session_mut(more[1]).expect("craft");
    craft.connected = false;
    craft.reconnecting = true;
    craft.muted = false;
    craft.outage = Some(crate::Outage {
        cause: client::Cause::ServerStopped,
        next_try: Instant::now() + Duration::from_millis(11_500),
    });
}

pub fn servers_eight_light(s: &mut App) {
    servers_eight(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// You speak and two servers hear you; on one of them, off screen, somebody answers.
pub fn servers_heard(s: &mut App) {
    let [raid, ..] = servers(s);
    let me = s.server().own_id().expect("you are in the channel");
    s.server_mut().talking = [me].into();
    let session = s.session_mut(raid).expect("raid");
    session.muted = false;
    let lobby = client::Channel {
        id: 1,
        name: "Raid night".into(),
        members: vec![
            member(1, "Jan", true, false),
            member(2, "Theo", false, false),
        ],
        members_visible: true,
        ..client::Channel::default()
    };
    session.state.channels = vec![lobby.clone()];
    session.state.current = Some(lobby);
    session.talking = [1, 2].into();
}

pub fn servers_heard_light(s: &mut App) {
    servers_heard(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// Muted on each of them: every mark on the rail is struck, and the button with them.
pub fn servers_nobody_hears(s: &mut App) {
    servers_heard(s);
    for session in &mut s.sessions {
        session.muted = true;
        session.talking.clear();
    }
}

/// Without a microphone nobody hears you on the servers you are unmuted on either.
pub fn servers_no_microphone(s: &mut App) {
    servers_heard(s);
    for session in &mut s.sessions {
        session.talking.remove(&1);
    }
    microphone_missing(s);
}

/// Your screen goes out on a server that isn't on screen, and two watch it.
pub fn servers_live_elsewhere(s: &mut App) {
    let [raid, ..] = servers(s);
    let session = s.session_mut(raid).expect("raid");
    session.muted = false;
    let sharing = &mut session.streaming.sharing;
    sharing.update(crate::streaming::publishing::Status {
        key: 1,
        active: true,
        live: true,
        viewers: vec![(2, "Theo".into(), true), (3, "Ines".into(), true)],
        ..Default::default()
    });
}

/// The server on screen dropped out: its page is dimmed, the rail beside it isn't.
pub fn servers_reconnecting(s: &mut App) {
    servers(s);
    drop_connection(s, client::Cause::Restarting, Duration::from_millis(11_500));
}

/// The connection to the server on screen drops, as the app hears of it: tried again after
/// `wait`, or at once.
pub fn drop_connection(s: &mut App, cause: client::Cause, wait: Duration) {
    let Some(id) = s.active else { return };
    // The line about it would have the time of day in it.
    let log = std::mem::take(&mut s.server_mut().log);
    for event in [
        client::Event::Status(client::CONNECTION_LOST.into()),
        client::Event::Reconnecting { wait, cause },
    ] {
        let _ = s.update(crate::Message::Backend(id, event));
    }
    s.server_mut().log = log;
}

/// A right-click on a server in the rail, while you share there.
pub fn servers_rail_menu(s: &mut App) {
    servers_live_elsewhere(s);
    let raid = s.rail_sessions().nth(1).expect("raid").id;
    many_channels(s, raid);
    s.ui.rail_menu = Some((raid, rune::PointerPress { x: 40.0, y: 150.0 }));
}

/// The same on one that never got through and waits for its next try.
pub fn servers_rail_menu_waiting(s: &mut App) {
    let [.., friends] = servers(s);
    s.servers.push(settings::Server {
        name: "Friends".into(),
        ..settings::Server::new("friends.example")
    });
    s.session_mut(friends).expect("friends").outage = Some(crate::Outage {
        cause: client::Cause::NoAnswer,
        next_try: Instant::now() + Duration::from_millis(8_500),
    });
    // Saved, it stands right under the first one on the rail.
    s.ui.rail_menu = Some((friends, rune::PointerPress { x: 40.0, y: 150.0 }));
}

/// Find Me was just picked: your own row is marked for a moment.
pub fn servers_found_me(s: &mut App) {
    let [raid, ..] = servers(s);
    many_channels(s, raid);
    s.activate(Some(raid));
    let session = s.server_mut();
    session.collapsed_channels.clear();
    // From a little above it on, as it is scrolled to.
    session.state.channels.drain(..90);
    s.ui.finds = 1;
    s.ui.found_me = true;
}

/// A server with 120 channels in groups of ten, every group folded. You are in the 95th.
pub fn many_channels(s: &mut App, id: hub::SessionId) {
    let session = s.session_mut(id).expect("the server");
    let channels = (1..=120).map(|id| {
        let group = id % 10 == 1;
        client::Channel {
            id,
            name: if group {
                format!("Squadron {}", id / 10 + 1)
            } else {
                format!("Flight {id}")
            },
            depth: usize::from(!group),
            members: match id {
                95 => vec![
                    member(1, "Jan", true, false),
                    member(2, "Theo", false, false),
                ],
                97 => vec![member(3, "Ines", false, true)],
                _ => Vec::new(),
            },
            members_visible: true,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        }
    });
    session.state.channels = channels.collect();
    session.state.current = session.state.channels.get(94).cloned();
    session.collapsed_channels = (0..12).map(|group| group * 10 + 1).collect();
}

/// Switched to a server where the mic is off, and the button with it: the marks on the rail say
/// who still hears you.
pub fn servers_switched(s: &mut App) {
    let [raid, ..] = servers(s);
    s.activate(Some(raid));
    if let Some(session) = s.session_mut(raid) {
        let lobby = client::Channel {
            id: 1,
            name: "Raid night".into(),
            members: vec![
                member(1, "Jan", true, true),
                member(2, "Theo", false, false),
            ],
            members_visible: true,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        };
        session.state.channels = vec![lobby.clone()];
        session.state.current = Some(lobby);
        session.server_controls = Some(crate::command_flow::AudioState {
            muted: true,
            deafened: false,
        });
    }
}

/// Unmuted there, but the channel doesn't let you talk: a lock, not the strike of a muted one.
pub fn servers_blocked(s: &mut App) {
    servers_switched(s);
    let session = s.server_mut();
    session.muted = false;
    session.state.silenced = true;
    session.server_controls = Some(crate::command_flow::AudioState {
        muted: false,
        deafened: false,
    });
}

/// A second server still connecting, chosen from the rail.
pub fn servers_connecting(s: &mut App) {
    let [.., friends] = servers(s);
    s.activate(Some(friends));
}

/// A server that connects at sign-in, beside one that is there already: it says why it isn't
/// yet and when it is tried next.
pub fn servers_connecting_waiting(s: &mut App) {
    servers_connecting(s);
    s.server_mut().outage = Some(crate::Outage {
        cause: client::Cause::NoAnswer,
        next_try: Instant::now() + Duration::from_millis(8_500),
    });
}

/// The server shut down: the last known channels and chat stay, dimmed, under one line, while
/// an attempt to reconnect is under way. The buttons under the channels go on working.
pub fn server_reconnecting(s: &mut App) {
    connected(s);
    drop_connection(s, client::Cause::ServerStopped, Duration::ZERO);
}

/// Between two attempts: the line says why the server isn't back and when it is tried next,
/// and Try Now doesn't wait.
pub fn server_reconnecting_waiting(s: &mut App) {
    connected(s);
    drop_connection(s, client::Cause::Restarting, Duration::from_millis(11_500));
}

/// The same with problems to read: the cards start below the line, clear of its buttons.
pub fn server_reconnecting_notices(s: &mut App) {
    server_reconnecting_waiting(s);
    s.alerts.raise(
        crate::alerts::Source::Audio,
        "No headphones or speakers are connected.",
    );
}

/// Reconnect Now, from the Connection unstable strip: a new connection is on its way, and there
/// is nothing to explain.
pub fn server_reconnecting_requested(s: &mut App) {
    connected(s);
    drop_connection(s, client::Cause::Requested, Duration::ZERO);
}

pub fn server_reconnecting_waiting_light(s: &mut App) {
    server_reconnecting_waiting(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme = settings::ThemeName::Ocean;
}

/// Still connected, but the server has answered nothing for a while: a strip with an amber dot
/// over the window, which stays usable, and the ping says so.
pub fn server_unstable(s: &mut App) {
    connected(s);
    s.server_mut().connection_usage.server_silent_seconds = Some(8);
}

/// The server has been quiet for over half the time before the connection gives up: the dot
/// turns red.
pub fn server_unstable_severe(s: &mut App) {
    connected(s);
    s.server_mut().connection_usage.server_silent_seconds = Some(18);
}

pub fn server_unstable_severe_light(s: &mut App) {
    server_unstable_severe(s);
    s.appearance.scheme = settings::ColorScheme::Light;
}

/// The rail's +: the saved servers you aren't on, beside it.
pub fn servers_add(s: &mut App) {
    servers(s);
    s.ui.servers_menu = Some(super::super::state::ServersMenu::Rail);
}
