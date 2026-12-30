//! On a server, with its people: the window most other scenes start from.

use std::time::{Duration, Instant};

use super::saved;
use crate::{App, ServerSession, Tab, client, hub, settings, usage};

scenes! {
    home, connected, connected_quiet, connected_system_clients, connected_deafened, member_states,
    streaming_elsewhere, live_elsewhere, own_channel_only, limited, connection_card, statistics,
    statistics_internals, microphone_on, talking_while_muted,
}

pub fn home(s: &mut App) {
    saved(s);
    s.server_mut().status = "Ready to connect".into();
}

pub fn member(id: u16, name: &str, is_self: bool, mic_muted: bool) -> client::Member {
    client::Member {
        uid: format!("uid-{id}"),
        id,
        name: name.into(),
        is_self,
        mic_muted,
        mic_deactivated: false,
        sound_muted: false,
        away: None,
        can_poke: None,
        can_move: (!is_self).then_some(id != 3),
        can_kick_channel: (!is_self).then_some(id != 3),
        can_kick_server: (!is_self).then_some(id != 3),
        can_ban: (!is_self).then_some(id != 3),
        server_groups: match id {
            3 => vec![12],
            4 => vec![8, 9],
            _ => vec![8],
        },
        channel_group: if id == 4 { 5 } else { 7 },
        talk_power: 0,
        system: false,
    }
}

/// A session as `connected` needs it, without a real connection behind it.
pub fn add_session(s: &mut App, name: &str, address: &str) -> hub::SessionId {
    let id = hub::SessionId(s.next_session);
    s.next_session += 1;
    s.sessions.push(ServerSession::new(
        id,
        name.into(),
        address.into(),
        String::new(),
        s.home.streaming.surfaces.clone(),
        s.home.streaming.visible.clone(),
    ));
    id
}

pub fn connected(s: &mut App) {
    saved(s);
    let id = add_session(s, "Zirkumflex", "ts.zirkumflex.io");
    s.activate(Some(id));
    s.server_mut().connected = true;
    s.server_mut().muted = false;
    s.level = 0.3;
    s.server_mut().transmitting = true;
    s.server_mut().state.server = "Zirkumflex".into();
    s.server_mut().state.server_version = "6.0.0".into();
    let lobby = client::Channel {
        id: 1,
        name: "Lobby".into(),
        members: vec![
            member(1, "Jan", true, false),
            member(2, "Mara", false, false),
            member(3, "Theo", false, true),
        ],
        members_visible: true,
        join_access: client::JoinAccess::Allowed,
        ..client::Channel::default()
    };
    let channels = vec![
        lobby.clone(),
        client::Channel {
            id: 2,
            name: "Raid night".into(),
            depth: 1,
            members: vec![member(4, "Ines", false, false)],
            members_visible: true,
            join_access: client::JoinAccess::Allowed,
            ..client::Channel::default()
        },
        client::Channel {
            id: 3,
            name: "Focus room".into(),
            has_password: true,
            members_visible: false,
            join_access: client::JoinAccess::Unknown,
            ..client::Channel::default()
        },
        client::Channel {
            id: 4,
            name: "AFK".into(),
            members_visible: true,
            join_access: client::JoinAccess::Denied,
            ..client::Channel::default()
        },
    ];
    s.server_mut().state.channels = channels;
    s.server_mut().state.current = Some(lobby);
    s.server_mut().talking = [2].into();
    s.server_mut().server_controls = Some(crate::command_flow::AudioState {
        muted: false,
        deafened: false,
    });
    s.server_mut().controls_pending = false;
    let now = Instant::now();
    for i in 0..60u64 {
        let wave = (i as f64 * 0.35).sin();
        s.server_mut().connection_history.push(
            now - Duration::from_secs(60 - i),
            usage::ConnectionUsage {
                packet_loss_in: Some((0.4 + 0.4 * wave).max(0.0) as f32),
                packet_loss_out: Some(if (40..44).contains(&i) { 2.5 } else { 0.1 }),
                ping_ms: Some(32.0 + 6.0 * wave),
                ping_deviation_ms: Some(4.0 + 2.0 * wave.abs()),
                idle_seconds: Some(i % 20),
                ..Default::default()
            },
        );
    }
    s.server_mut().connection_usage = usage::ConnectionUsage {
        packet_loss_in: Some(0.3),
        packet_loss_out: Some(0.1),
        ping_ms: Some(31.0),
        ping_deviation_ms: Some(4.0),
        idle_seconds: Some(3),
        ..Default::default()
    };
    s.server_mut().streaming.catalog = vec![crate::streaming::StreamInfo {
        id: "s1".into(),
        publisher: 2,
        name: "Mara’s screen".into(),
        viewers: 2,
        has_audio: true,
        server_relayed: false,
    }];
}

/// No one is sharing, and you are muted and deafened: the channel header over the empty state.
pub fn connected_quiet(s: &mut App) {
    connected(s);
    s.server_mut().streaming.catalog.clear();
    s.server_mut().muted = true;
    s.server_mut().deafened = true;
    s.server_mut().server_controls = Some(crate::command_flow::AudioState {
        muted: true,
        deafened: true,
    });
    s.level = 0.0;
    s.server_mut().transmitting = false;
}

/// Seeing only your own channel: the toggle beside the server's name is lit, and the other
/// channels keep their people to themselves.
pub fn own_channel_only(s: &mut App) {
    connected(s);
    s.server_mut()
        .subscribe_all
        .store(false, std::sync::atomic::Ordering::Relaxed);
    for channel in s.server_mut().state.channels.iter_mut().skip(1) {
        channel.members.clear();
        channel.members_visible = false;
    }
}

/// The server is refusing requests for a while: the footer says so, with no dialog.
pub fn limited(s: &mut App) {
    connected(s);
    s.server_mut().limited = true;
}

/// Every member row state: you quiet, Mara speaking, Theo muted on a poor connection, Ines
/// with her sound off.
pub fn member_states(s: &mut App) {
    connected(s);
    let now = Instant::now();
    s.server_mut().client_usage.insert(
        3,
        Ok(usage::ServerUsage::preview(
            usage::ConnectionUsage {
                ping_ms: Some(240.0),
                ping_deviation_ms: Some(12.0),
                packet_loss_in: Some(6.0),
                packet_loss_out: Some(0.0),
                ..Default::default()
            },
            now,
        )),
    );
    for channel in &mut s.server_mut().state.channels {
        for member in &mut channel.members {
            if member.id == 4 {
                member.mic_muted = true;
                member.sound_muted = true;
            }
        }
    }
    // Theo turned down to 30%, which his row doesn't show: only muting him would.
    s.user_audio.insert(
        "uid-3".into(),
        settings::UserAudio {
            volume_percent: 30,
            ..settings::UserAudio::default()
        },
    );
    s.server_mut().talking = [2].into();
}

/// Ines streams in Raid night while you sit in the Lobby: the tree marks her there too,
/// from the server's flag, with no stream to watch from here.
pub fn streaming_elsewhere(s: &mut App) {
    connected(s);
    s.server_mut().streaming.streamers = [4].into_iter().collect();
}

/// No one shares in your channel, but Ines is live in Raid night: the empty stage lists her,
/// with Join.
pub fn live_elsewhere(s: &mut App) {
    connected(s);
    s.server_mut().streaming.catalog.clear();
    s.server_mut().streaming.streamers = [4].into_iter().collect();
}

/// Deafened with the microphone left unmuted: the mute button shows the mic as off, since
/// nothing is sent, and its tooltip says why. The CPU reads to one decimal.
pub fn connected_deafened(s: &mut App) {
    connected_quiet(s);
    s.server_mut().muted = false;
    s.server_mut().server_controls = Some(crate::command_flow::AudioState {
        muted: false,
        deafened: true,
    });
    s.process_usage.cpu_percent = Some(23.415);
}

/// The reading in the title bar opened: packet loss and ping with their sparklines, then CPU
/// (one decimal, red under load) and memory (amber).
pub fn connection_card(s: &mut App) {
    connected(s);
    s.process_usage.cpu_percent = Some(64.0);
    s.process_usage.memory_bytes = Some(812 * 1024 * 1024);
    s.process_usage.memory_detail_bytes = Some(590 * 1024 * 1024);
    s.ui.connection_card.pinned = true;
}

pub fn statistics(s: &mut App) {
    connected(s);
    s.tab = Tab::Statistics;
    let now = Instant::now();
    s.cpu_history = usage::MetricHistory::new(now);
    s.ram_history = usage::MetricHistory::new(now);
    for i in 0..300u64 {
        let at = now - Duration::from_secs(300 - i);
        let x = i as f64;
        s.cpu_history.push(
            at,
            Some(2.0 + 1.5 * (x * 0.07).sin() + if i % 47 == 0 { 4.0 } else { 0.0 }),
        );
        s.ram_history
            .push(at, Some(92e6 + 4e6 * (x * 0.02).sin() + x * 2e4));
    }
    s.process_usage = usage::ProcessUsage {
        // Where the curve ends.
        memory_bytes: Some(96_800_000),
        memory_detail_bytes: Some(61 * 1024 * 1024),
        cpu_percent: Some(2.4),
    };
    s.heap_usage = crate::memory::HeapUsage {
        live: 36 * 1024 * 1024,
        peak: 71 * 1024 * 1024,
    };
    s.server_mut().connection_usage.loss_in = usage::LossIn {
        voice: Some(0.2),
        keepalive: Some(0.0),
        control: Some(0.0),
    };
    s.voice_playback = crate::audio::VoicePlayback {
        played: 184_302,
        concealed: 412,
        recovered: 38,
        dropped: 6,
        timed_out: 1,
        queued: 2,
    };
}

/// Its last line opened, on a server without company so it isn't below the fold.
pub fn statistics_internals(s: &mut App) {
    statistics(s);
    if let Some(channel) = &mut s.server_mut().state.current {
        channel.members.retain(|member| member.is_self);
    }
    s.ui.app_internals = true;
}

/// Connected with the microphone on, as it was left there.
pub fn microphone_on(s: &mut App) {
    connected(s);
    s.server_mut().muted = false;
    s.ui.mic_open = Some(super::super::MicOpen {
        servers: s.active.into_iter().collect(),
        until: Instant::now() + super::super::MIC_NOTICE * 60,
    });
}

/// Said something while muted.
pub fn talking_while_muted(s: &mut App) {
    connected(s);
    s.server_mut().muted = true;
    s.ui.muted_talk = Some(Instant::now() + super::super::MIC_NOTICE * 60);
}

/// Hide system clients turned off: the server's query login sits in the Lobby. With it on,
/// as by default, the connection leaves them out and the tree reads as `connected`.
pub fn connected_system_clients(s: &mut App) {
    connected(s);
    s.hide_system_clients
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let admin = client::Member {
        system: true,
        can_move: None,
        can_kick_channel: None,
        can_kick_server: None,
        can_ban: None,
        server_groups: vec![2],
        ..member(9, "serveradmin", false, false)
    };
    let state = &mut s.server_mut().state;
    state.channels[0].members.insert(2, admin);
    state.current = Some(state.channels[0].clone());
}
