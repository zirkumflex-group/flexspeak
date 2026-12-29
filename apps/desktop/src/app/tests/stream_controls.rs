//! The streams you watch: their volume, where they stand, and what is heard as they come and go.

use super::*;

#[test]
fn tucked_away_streams_come_back_with_the_grid_or_a_layout_choice() {
    let (mut app, _first, _second) = two_servers();
    let _ = app.update(Message::HideOtherStreams(true));
    assert!(app.server().streaming.others_hidden);
    let _ = app.update(Message::StreamLayout(None));
    assert!(
        !app.server().streaming.others_hidden,
        "the grid shows every stream"
    );
    let _ = app.update(Message::HideOtherStreams(true));
    let _ = app.update(Message::StreamLayout(Some(streaming::Strip::Beside)));
    assert!(
        !app.server().streaming.others_hidden,
        "choosing where the others go shows them"
    );
}

#[test]
fn switching_servers_reports_streaming_from_the_new_one() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    app.server_mut()
        .streaming
        .watching
        .push(streaming::Watching {
            stream: streaming::StreamInfo {
                id: "a".into(),
                publisher: 7,
                name: "Window".into(),
                viewers: 1,
                has_audio: false,
                server_relayed: false,
            },
            slot: 0,
            generation: 1,
            phase: streaming::Phase::Receiving,
            detail: String::new(),
            stats: streaming::Stats::default(),
            frame: None,
            own: None,
            comeback: Default::default(),
        });
    share_running(&mut app);
    let _ = app.update(Message::StreamLayout(Some(streaming::Strip::Beside)));
    let _ = app.update(Message::SwitchServer(second));
    assert!(app.server().streaming.watching.is_empty());
    assert_eq!(app.server().streaming.strip, streaming::Strip::Beside);
    assert!(app.session(first).unwrap().streaming.watching.is_empty());
    assert!(
        app.session(first).unwrap().streaming.sharing.active(),
        "a share in the background is left running"
    );
}

#[test]
fn someone_else_going_live_or_stopping_has_a_sound() {
    use sounds::Sound::{PersonStreamStarted, PersonStreamStopped};
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    app.server_mut().catalog_quiet = None;
    let stream = |publisher: u16| streaming::StreamInfo {
        id: format!("stream-{publisher}"),
        publisher,
        name: "Screen".into(),
        viewers: 0,
        has_audio: true,
        server_relayed: false,
    };
    let list = |app: &mut App, streams: Vec<streaming::StreamInfo>| {
        let event = streaming::Event::Catalog(streams);
        let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
        std::mem::take(&mut app.played_sounds)
    };
    assert!(
        list(&mut app, vec![stream(2)]).is_empty(),
        "already live when you arrived"
    );
    assert_eq!(
        list(&mut app, vec![stream(2), stream(3)]),
        [PersonStreamStarted]
    );
    assert!(list(&mut app, vec![stream(2), stream(3)]).is_empty());
    assert_eq!(list(&mut app, vec![stream(3)]), [PersonStreamStopped]);
    assert!(
        list(&mut app, vec![stream(3), stream(1)]).is_empty(),
        "your own stream has its own sounds"
    );
    let _ = app.update(Message::SoundOn(PersonStreamStarted, false));
    assert!(list(&mut app, vec![stream(1), stream(2), stream(3)]).is_empty());
    assert_eq!(
        list(&mut app, vec![stream(1), stream(2)]),
        [PersonStreamStopped]
    );
    // A stream ends as whoever shares it leaves for another channel, or the server.
    for (gone, line) in [(false, Some("Mara stopped sharing")), (true, None)] {
        let _ = list(&mut app, vec![stream(1), stream(2)]);
        let state = &mut app.server_mut().state;
        let lobby = state.current.as_mut().unwrap();
        let mara = lobby.members.iter().position(|person| person.id == 2);
        let mara = lobby.members.remove(mara.unwrap());
        state.channels[0] = lobby.clone();
        if !gone {
            state.channels[1].members.push(mara.clone());
        }
        let lines = app.server().log.len();
        assert_eq!(list(&mut app, vec![stream(1)]), [PersonStreamStopped]);
        let log = &app.server().log;
        let said = (lines..log.len()).map(|index| log.get(index).unwrap().words());
        assert_eq!(said.collect::<Vec<_>>(), Vec::from_iter(line));
        // Back in the lobby.
        let state = &mut app.server_mut().state;
        state.current.as_mut().unwrap().members.push(mara);
        state.channels[0] = state.current.clone().unwrap();
        state.channels[1].members.clear();
    }
    // On a server you have just come to the list fills up over a moment, and nothing in it
    // is new.
    let _ = app.update(Message::SoundOn(PersonStreamStarted, true));
    app.server_mut().catalog_quiet = Some(Instant::now() + ALREADY_LIVE);
    let lines = app.server().log.len();
    assert!(list(&mut app, vec![stream(2), stream(3)]).is_empty());
    assert_eq!(app.server().log.len(), lines);
}

#[test]
fn streams_that_end_with_the_connection_are_neither_heard_nor_logged() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    app.server_mut().catalog_quiet = None;
    let tell = |app: &mut App, event| {
        let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
    };
    let own = |live| {
        streaming::Event::Publishing(streaming::publishing::Status {
            key: 1,
            active: live,
            live,
            lost: !live,
            ..Default::default()
        })
    };
    let theirs = streaming::StreamInfo {
        id: "stream-2".into(),
        publisher: 2,
        name: "Screen".into(),
        viewers: 0,
        has_audio: true,
        server_relayed: false,
    };
    tell(&mut app, streaming::Event::Catalog(Vec::new()));
    tell(&mut app, streaming::Event::Catalog(vec![theirs]));
    tell(&mut app, own(true));
    assert_eq!(app.played_sounds.len(), 2);
    app.played_sounds.clear();
    let lines = app.server().log.len();
    assert!(lines >= 2);
    tell(&mut app, streaming::Event::Lost);
    tell(&mut app, own(false));
    tell(&mut app, streaming::Event::Catalog(Vec::new()));
    assert!(app.server().streaming.catalog.is_empty());
    assert!(app.played_sounds.is_empty());
    assert_eq!(app.server().log.len(), lines);
}

fn watch_event(publisher: u16, generation: u64) -> client::Event {
    client::Event::Streaming(streaming::Event::State {
        generation,
        slot: 0,
        stream: streaming::StreamInfo {
            id: format!("stream-{publisher}"),
            publisher,
            name: "Screen".into(),
            viewers: 1,
            has_audio: true,
            server_relayed: false,
        },
        phase: streaming::Phase::Receiving,
        detail: String::new(),
    })
}

#[test]
fn stream_volume_goes_to_300_percent_and_is_remembered_per_streamer() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::Backend(id, watch_event(2, 900)));
    let _ = app.update(Message::StreamVolume("stream-2".into(), 1000));
    assert_eq!(
        app.server().streaming.volume("stream-2"),
        streaming::MAX_VOLUME
    );
    assert!((app.server().streaming.surfaces.get(0).volume() - 3.0).abs() < 1e-6);
    let _ = app.update(Message::StreamVolume("stream-2".into(), 250));
    assert_eq!(app.stream_volumes.get("uid-2"), Some(&250));
    assert!(app.stream_volumes_changed.is_some(), "saved a moment later");

    // Unmuting brings 250% back, and the saved volume stays through a mute.
    let _ = app.update(Message::ToggleStreamMute("stream-2".into()));
    assert_eq!(app.server().streaming.volume("stream-2"), 0);
    assert_eq!(app.stream_volumes.get("uid-2"), Some(&250));
    assert!(app.stream_muted.contains("uid-2"));
    let _ = app.update(Message::ToggleStreamMute("stream-2".into()));
    assert_eq!(app.server().streaming.volume("stream-2"), 250);
    assert!(app.stream_muted.is_empty());

    // A later session starts Mara's stream at her saved volume, even under a new client id.
    let (mut later, _commands) = session_fixture();
    later.stream_volumes = app.stream_volumes.clone();
    let id = later.active.unwrap();
    let _ = later.update(Message::Backend(id, watch_event(2, 901)));
    assert_eq!(later.server().streaming.volume("stream-2"), 250);
    assert!((later.server().streaming.surfaces.get(0).volume() - 2.5).abs() < 1e-6);
    // Back at 100% the streamer is forgotten again.
    let _ = later.update(Message::StreamVolume("stream-2".into(), 100));
    assert!(later.stream_volumes.is_empty());
}

#[test]
fn a_stream_turned_down_to_nothing_is_kept_as_muted_at_the_volume_before() {
    let (mut app, _commands) = session_fixture();
    app.stream_volumes.insert("uid-2".into(), 30);
    let id = app.active.unwrap();
    let _ = app.update(Message::Backend(id, watch_event(2, 900)));
    for percent in [20, 10, 0] {
        let _ = app.update(Message::StreamVolume("stream-2".into(), percent));
    }
    assert_eq!(app.stream_volumes.get("uid-2"), Some(&30));
    assert!(app.stream_muted.contains("uid-2"));

    let (mut later, _commands) = session_fixture();
    later.stream_volumes = app.stream_volumes.clone();
    later.stream_muted = app.stream_muted.clone();
    let id = later.active.unwrap();
    let _ = later.update(Message::Backend(id, watch_event(2, 901)));
    assert_eq!(later.server().streaming.volume("stream-2"), 0);
    let _ = later.update(Message::ToggleStreamMute("stream-2".into()));
    assert_eq!(later.server().streaming.volume("stream-2"), 30);
}

/// One of a streamer's streams, in its own slot, with or without sound.
fn stream_event(id: &str, publisher: u16, slot: usize, has_audio: bool) -> client::Event {
    client::Event::Streaming(streaming::Event::State {
        generation: 900 + slot as u64,
        slot,
        stream: streaming::StreamInfo {
            id: id.into(),
            publisher,
            name: "Screen share".into(),
            viewers: 1,
            has_audio,
            server_relayed: false,
        },
        phase: streaming::Phase::Receiving,
        detail: String::new(),
    })
}

#[test]
fn two_streams_of_one_streamer_keep_their_own_volumes() {
    let (mut app, _commands) = session_fixture();
    app.stream_volumes.insert("uid-2".into(), 60);
    let id = app.active.unwrap();
    // Mara shares two windows with sound, and her camera without.
    for (slot, (stream, sound)) in [("a", true), ("b", true), ("camera", false)]
        .into_iter()
        .enumerate()
    {
        let _ = app.update(Message::Backend(id, stream_event(stream, 2, slot, sound)));
    }
    let volume = |app: &App, stream: &str| app.server().streaming.volume(stream);
    assert_eq!(
        (volume(&app, "a"), volume(&app, "b")),
        (60, 60),
        "where hers start"
    );

    // Muting one leaves the other playing. It isn't kept for her: her next stream
    // shouldn't start muted because one of two was.
    let _ = app.update(Message::ToggleStreamMute("b".into()));
    assert_eq!((volume(&app, "a"), volume(&app, "b")), (60, 0));
    assert_eq!(app.server().streaming.surfaces.get(0).volume(), 0.6);
    assert_eq!(app.server().streaming.surfaces.get(1).volume(), 0.0);
    assert!(app.stream_muted.is_empty());
    let _ = app.update(Message::StreamVolume("a".into(), 150));
    assert_eq!(volume(&app, "b"), 0, "moving one doesn't unmute the other");
    assert_eq!(
        app.stream_volumes.get("uid-2"),
        Some(&60),
        "not kept while they differ"
    );

    // Once both agree, that is kept; her silent camera has no say.
    let _ = app.update(Message::StreamVolume("b".into(), 150));
    assert_eq!(app.stream_volumes.get("uid-2"), Some(&150));
    let _ = app.update(Message::ToggleStreamMute("a".into()));
    assert!(app.stream_muted.is_empty());
    let _ = app.update(Message::ToggleStreamMute("b".into()));
    assert!(app.stream_muted.contains("uid-2"));
    let _ = app.update(Message::ToggleStreamMute("a".into()));
    assert!(
        app.stream_muted.contains("uid-2"),
        "kept until both are unmuted"
    );
    assert_eq!(volume(&app, "a"), 150);
    let _ = app.update(Message::ToggleStreamMute("b".into()));
    assert!(app.stream_muted.is_empty());
    assert_eq!(
        app.edited_settings().stream_volumes.get("uid-2"),
        Some(&150)
    );
}

#[test]
fn streams_are_evened_out_from_settings_and_the_switch() {
    let (mut app, _commands) = session_fixture();
    assert!(!app.home.streaming.surfaces.even_out());
    let _ = app.update(Message::EvenOutStreams(true));
    assert!(app.home.streaming.surfaces.even_out());
    assert!(
        app.server().streaming.surfaces.even_out(),
        "one switch for every server"
    );
    assert!(app.edited_settings().even_out_streams);
    assert!(!app.edited_settings().even_out_voices);
    let _ = app.update(Message::EvenOutStreams(false));
    assert!(!app.home.streaming.surfaces.even_out());

    let mut saved = app.edited_settings();
    saved.even_out_streams = true;
    app.apply_settings(saved);
    assert!(app.even_out_streams);
    assert!(app.home.streaming.surfaces.even_out());
}

#[test]
fn streams_are_lowered_for_voices_only_once_that_is_switched_on() {
    let (mut app, _commands) = session_fixture();
    assert!(!app.home.streaming.surfaces.lower(), "off unless chosen");
    let _ = app.update(Message::LowerStreams(true));
    assert!(
        app.server().streaming.surfaces.lower(),
        "one switch for every server"
    );
    let saved = app.edited_settings();
    assert!(saved.lower_streams);
    let _ = app.update(Message::LowerStreams(false));
    assert!(!app.edited_settings().lower_streams);
    app.apply_settings(saved);
    assert!(app.home.streaming.surfaces.lower());
}

#[test]
fn a_stream_is_evened_out_by_its_own_button() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    for (slot, stream) in ["a", "b"].into_iter().enumerate() {
        let _ = app.update(Message::Backend(id, stream_event(stream, 2, slot, true)));
    }
    let evened = |app: &App| {
        let streaming = &app.server().streaming;
        [0, 1].map(|slot| streaming.surfaces.get(slot).even_out())
    };
    let _ = app.update(Message::ToggleStreamEvenOut("b".into()));
    assert_eq!(evened(&app), [false, true]);
    assert!(app.server().streaming.evened("b"));
    assert!(
        !app.edited_settings().even_out_streams,
        "one stream's button leaves the setting"
    );

    // Settings loaded again without a change keep the stream's own choice.
    app.apply_settings(app.edited_settings());
    assert_eq!(evened(&app), [false, true]);

    // The setting puts every stream on it.
    let _ = app.update(Message::EvenOutStreams(true));
    assert_eq!(evened(&app), [true, true]);
    let _ = app.update(Message::ToggleStreamEvenOut("a".into()));
    assert_eq!(evened(&app), [false, true]);
    let _ = app.update(Message::EvenOutStreams(false));
    assert_eq!(evened(&app), [false, false]);
    assert!(!app.server().streaming.evened("a"));
}

#[test]
fn a_muted_stream_starts_muted_the_next_time_its_streamer_shares() {
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let _ = app.update(Message::Backend(id, watch_event(2, 900)));
    let _ = app.update(Message::StreamVolume("stream-2".into(), 60));
    let _ = app.update(Message::ToggleStreamMute("stream-2".into()));
    assert!(app.stream_muted.contains("uid-2"));
    assert!(app.edited_settings().stream_muted.contains("uid-2"));

    // A later session: Mara's stream starts muted, and unmuting goes back to her volume.
    let (mut later, _commands) = session_fixture();
    later.stream_volumes = app.stream_volumes.clone();
    later.stream_muted = app.stream_muted.clone();
    let id = later.active.unwrap();
    let _ = later.update(Message::Backend(id, watch_event(2, 901)));
    assert_eq!(later.server().streaming.volume("stream-2"), 0);
    assert!(later.server().streaming.surfaces.get(0).volume().abs() < 1e-6);
    let _ = later.update(Message::ToggleStreamMute("stream-2".into()));
    assert_eq!(later.server().streaming.volume("stream-2"), 60);
    assert!(later.stream_muted.is_empty());

    // Someone muted with no volume of their own comes back at 100%.
    let (mut plain, _commands) = session_fixture();
    plain.stream_muted.insert("uid-2".into());
    let id = plain.active.unwrap();
    let _ = plain.update(Message::Backend(id, watch_event(2, 902)));
    assert_eq!(plain.server().streaming.volume("stream-2"), 0);
    // Moving the volume unmutes, and that is remembered too.
    let _ = plain.update(Message::StreamVolume("stream-2".into(), 80));
    assert!(plain.stream_muted.is_empty());
    let _ = plain.update(Message::ToggleStreamMute("stream-2".into()));
    let _ = plain.update(Message::ToggleStreamMute("stream-2".into()));
    assert_eq!(plain.server().streaming.volume("stream-2"), 80);
}

#[test]
fn several_streams_are_watched_focused_and_stopped_one_at_a_time() {
    let (mut app, mut commands) = session_fixture();
    let id = app.active.unwrap();
    let session = id;
    for (slot, id) in ["a", "b"].into_iter().enumerate() {
        let _ = app.update(Message::Backend(
            session,
            client::Event::Streaming(streaming::Event::State {
                generation: 900 + slot as u64,
                slot,
                stream: streaming::StreamInfo {
                    id: id.into(),
                    publisher: 2 + slot as u16,
                    name: id.into(),
                    viewers: 1,
                    has_audio: true,
                    server_relayed: false,
                },
                phase: streaming::Phase::Receiving,
                detail: String::new(),
            }),
        ));
    }
    assert_eq!(app.server().streaming.watching.len(), 2);
    assert_eq!(app.server().streaming.stage().unwrap().stream.id, "a");
    let _ = app.update(Message::FocusStream("missing".into()));
    assert_eq!(app.server().streaming.stage().unwrap().stream.id, "a");
    let _ = app.update(Message::FocusStream("b".into()));
    assert_eq!(app.server().streaming.stage().unwrap().stream.id, "b");
    let _ = app.update(Message::StreamVolume("b".into(), 30));
    assert_eq!(app.server().streaming.volume("b"), 30);
    assert_eq!(
        app.server().streaming.volume("a"),
        100,
        "the other keeps its own"
    );
    assert!((app.server().streaming.surfaces.get(1).volume() - 0.3).abs() < 1e-6);
    let _ = app.update(Message::StopWatching(Some("b".into())));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::StopWatching(Some(id))) if id == "b"
    ));
    assert_eq!(app.server().streaming.stage().unwrap().stream.id, "a");
    let _ = app.update(Message::ToggleStreamStats);
    assert!(app.server().streaming.show_stats);
}

#[test]
fn the_eye_changes_and_remembers_only_the_server_on_screen() {
    let (mut app, root) = saved_app("own-channel-only");
    app.address = "two.example".into();
    let (second, _commands) = connection(&mut app);
    app.address = "one.example".into();
    let (first, _commands) = connection(&mut app);
    let everyone = |app: &App| [first, second].map(|id| app.session(id).unwrap().sees_everyone());
    assert_eq!(everyone(&app), [true, true], "TeamSpeak's default");

    let _ = app.update(Message::ToggleSubscribeAll);
    assert_eq!(everyone(&app), [false, true]);
    // What the next connection there starts with.
    assert_eq!(
        on_disk(&app).own_channel_only,
        ["one.example".into()].into()
    );
    assert!(!app.everyone_shows_at("one.example"));
    assert!(app.everyone_shows_at("two.example"));
    // Saving everything else leaves it as it is.
    assert_eq!(
        app.edited_settings().own_channel_only,
        on_disk(&app).own_channel_only
    );

    let _ = app.update(Message::ToggleSubscribeAll);
    assert_eq!(everyone(&app), [true, true]);
    assert!(app.everyone_shows_at("one.example"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn unified_home_drives_streaming_and_statistics_keep_peer_details() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let _ = app.update(Message::ShowTab(Tab::Home));
    assert!(app.server().streaming.visible.load(Ordering::Relaxed));
    assert!(app.channel_health_visible.load(Ordering::Relaxed));
    let _ = app.update(Message::ShowTab(Tab::Statistics));
    assert!(app.server().streaming.visible.load(Ordering::Relaxed));
    assert!(app.channel_health_visible.load(Ordering::Relaxed));
    let _ = app.update(Message::ShowTab(Tab::Monster));
    assert!(app.server().streaming.visible.load(Ordering::Relaxed));
    assert!(app.channel_health_visible.load(Ordering::Relaxed));
    // Settings floats over the page, so it leaves what that page shows running.
    let _ = app.update(Message::OpenSettings(SettingsPage::Audio));
    assert!(app.channel_health_visible.load(Ordering::Relaxed));
    let _ = app.update(Message::CloseSettings);
    assert_eq!(app.settings_page, None);
    app.begin_setup();
    let _ = app.update(Message::ShowTab(Tab::Home));
    assert!(!app.server().streaming.visible.load(Ordering::Relaxed));
    assert!(!app.channel_health_visible.load(Ordering::Relaxed));
}
