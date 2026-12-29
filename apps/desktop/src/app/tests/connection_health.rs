//! How your connection and other people's do, as the footer and the channel list tell it.

use super::*;

#[test]
fn footer_health_only_reports_live_channel_metrics_and_marks_paused_sampling() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.server_mut().state.current = Some(client::Channel::default());
    app.server_mut().connection_usage = usage::ConnectionUsage {
        packet_loss_in: Some(6.0),
        packet_loss_out: Some(0.0),
        ping_ms: Some(23.0),
        ping_deviation_ms: Some(5.0),
        ..Default::default()
    };
    assert_eq!(app.connection_status().1, "Offline");
    app.server_mut().connected = true;
    // A problem shows once it has held, as readings arriving each second make it do.
    let reading = app.server().connection_usage.health();
    let start = Instant::now();
    app.server_mut().connection_health.update(reading, start);
    assert_eq!(app.connection_status().0, usage::Health::Good);
    app.server_mut()
        .connection_health
        .update(reading, start + usage::HEALTH_HOLD);
    let (health, label, details) = app.connection_status();
    assert_eq!(health, usage::Health::Poor);
    assert_eq!(label, "Poor");
    assert_eq!(details, "Incoming packet loss: 6.0%");
    app.loopback = true;
    assert_eq!(app.connection_status().1, "Microphone test");
    app.server_mut().stopping = true;
    assert_eq!(app.connection_status().1, "Disconnecting");
}

fn peer_sample(loss: f32, now: Instant) -> usage::ServerUsage {
    let data = serde_json::from_value(serde_json::json!({
        "client_id": 11, "ping": [0, 23_000_000], "ping_deviation": [0, 11_200_000],
        "idle_time": [60, 0], "server_to_client_packetloss_total": loss,
        "client_to_server_packetloss_speech": 0.0, "client_to_server_packetloss_keepalive": 0.0,
        "client_to_server_packetloss_control": 0.0, "client_to_server_packetloss_total": 0.0
    }))
    .unwrap();
    usage::ServerUsage::new(&data, now)
}

fn health_test_state() -> client::Snapshot {
    let mut state = client::Snapshot {
        channels: [1, 2]
            .into_iter()
            .map(|id| client::Channel {
                id,
                members: vec![client::Member {
                    id: id as u16 + 10,
                    uid: String::new(),
                    name: format!("Client {id}"),
                    is_self: false,
                    mic_muted: true,
                    sound_muted: false,
                    can_poke: None,
                    can_move: None,
                    ..Default::default()
                }],
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    state.current = Some(state.channels[0].clone());
    state
}

#[test]
fn member_indicators_share_own_health_and_do_not_invent_remote_health() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.server_mut().connected = true;
    app.server_mut().state = health_test_state();
    let now = Instant::now();
    let mut member = app.server().state.current.as_ref().unwrap().members[0].clone();
    app.server_mut()
        .client_usage
        .insert(member.id, Ok(peer_sample(0.02, now)));
    let (health, detail) = app.member_health(&member, true);
    assert_eq!(health, usage::Health::Fair);
    assert_eq!(detail, "Incoming packet loss: 2.0%");
    let (health, detail) = app.member_health(&member, false);
    assert_eq!(health, usage::Health::Unknown);
    assert!(detail.contains("current channel"));
    app.server_mut()
        .client_usage
        .insert(member.id, Err("Permission denied"));
    assert_eq!(
        app.member_health(&member, true),
        (usage::Health::Unknown, "Permission denied".into())
    );
    app.server_mut().client_usage.insert(
        member.id,
        Ok(peer_sample(0.0, now - std::time::Duration::from_secs(16))),
    );
    assert_eq!(app.member_health(&member, true).0, usage::Health::Unknown);
    member.is_self = true;
    app.server_mut().connection_usage = peer_sample(0.06, now).sample(now);
    let (health, _, detail) = app.connection_status();
    assert_eq!(app.member_health(&member, true), (health, detail));
}

#[test]
fn collapsed_health_updates_without_expansion_and_expires_without_false_good() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (id, _commands) = connection(&mut app);
    app.server_mut().connected = true;
    app.server_mut().state = health_test_state();
    let now = Instant::now();
    assert_eq!(app.client_quality(11, now).health(), usage::Health::Unknown);
    for (loss, health) in [
        (0.0, usage::Health::Good),
        (0.02, usage::Health::Fair),
        (0.06, usage::Health::Poor),
    ] {
        let _ = app.update(Message::Backend(
            id,
            client::Event::ClientUsage {
                id: 11,
                result: Ok(peer_sample(loss, now)),
            },
        ));
        assert_eq!(app.server().expanded_client, None);
        assert_eq!(app.client_quality(11, now).health(), health);
    }
    let _ = app.update(Message::ToggleClient(11));
    assert_eq!(app.server().expanded_client, Some(11));
    let _ = app.update(Message::ToggleClient(11));
    assert_eq!(app.server().expanded_client, None);
    assert_eq!(app.client_quality(11, now).health(), usage::Health::Poor);
    assert_eq!(
        app.client_quality(11, now + std::time::Duration::from_secs(16))
            .health(),
        usage::Health::Unknown
    );
    let _ = app.update(Message::Backend(
        id,
        client::Event::ClientUsage {
            id: 11,
            result: Err("Denied"),
        },
    ));
    assert_eq!(app.client_quality(11, now).health(), usage::Health::Unknown);
    let _ = app.update(Message::ShowTab(Tab::Statistics));
    assert!(app.channel_health_visible.load(Ordering::Relaxed));
    let _ = app.update(Message::ShowTab(Tab::Home));
    assert!(app.channel_health_visible.load(Ordering::Relaxed));
}

#[test]
fn client_health_cache_is_scoped_to_current_members_and_clears_on_channel_moves() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (session, _commands) = connection(&mut app);
    app.server_mut().connected = true;
    let mut state = health_test_state();
    app.server_mut().state = state.clone();
    let now = Instant::now();
    for id in [12, 99] {
        let _ = app.update(Message::ToggleClient(id));
        let _ = app.update(Message::Backend(
            session,
            client::Event::ClientUsage {
                id,
                result: Ok(peer_sample(0.0, now)),
            },
        ));
    }
    assert!(app.server().client_usage.is_empty());
    assert_eq!(app.server().expanded_client, None);
    let _ = app.update(Message::Backend(
        session,
        client::Event::ClientUsage {
            id: 11,
            result: Ok(peer_sample(0.0, now)),
        },
    ));
    let _ = app.update(Message::ToggleClient(11));
    let peer = state.channels[0].members.pop().unwrap();
    state.channels[1].members.push(peer);
    state.current = Some(state.channels[0].clone());
    let _ = app.update(Message::Backend(
        session,
        client::Event::State(state.clone()),
    ));
    assert!(app.server().client_usage.is_empty());
    assert_eq!(app.server().expanded_client, None);
    state.current = Some(state.channels[1].clone());
    let _ = app.update(Message::Backend(
        session,
        client::Event::State(state.clone()),
    ));
    let _ = app.update(Message::ToggleClient(12));
    let _ = app.update(Message::Backend(
        session,
        client::Event::ClientUsage {
            id: 12,
            result: Ok(peer_sample(0.0, now)),
        },
    ));
    assert_eq!(app.server().expanded_client, Some(12));
    state.current = Some(state.channels[0].clone());
    let _ = app.update(Message::Backend(session, client::Event::State(state)));
    assert!(app.server().client_usage.is_empty());
    assert_eq!(app.server().expanded_client, None);
    let _ = app.update(Message::Backend(
        session,
        client::Event::ClientUsage {
            id: 12,
            result: Err("Late response"),
        },
    ));
    assert!(app.server().client_usage.is_empty());
}
