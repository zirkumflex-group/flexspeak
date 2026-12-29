//! Muting, deafening and talking, on one server and on several, and what you are told of it.

use super::*;

fn deafened(app: &App, ids: [hub::SessionId; 2]) -> [bool; 2] {
    ids.map(|id| app.session(id).unwrap().deafened)
}

#[test]
fn the_server_you_are_deafened_on_is_quiet_about_who_comes_and_goes() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    let _ = app.update(Message::DeafenOn(second));
    app.played_sounds.clear();
    app.play_sound_from(second, sounds::Sound::PersonJoinedChannel);
    assert!(app.played_sounds.is_empty());
    app.play_sound_from(second, sounds::Sound::Poke);
    app.play_sound_from(first, sounds::Sound::PersonJoinedChannel);
    assert_eq!(app.played_sounds.len(), 2);
}

#[test]
fn a_servers_mark_switches_that_server_alone() {
    let (mut app, (first, mut to_first), (second, mut to_second)) = two_servers();
    let _ = app.update(Message::MuteOn(first));
    assert!(matches!(
        to_first.try_recv(),
        Ok(client::Command::Mute(false))
    ));
    assert!(to_second.try_recv().is_err());
    assert_eq!(muted(&app, [first, second]), [false, true]);
    // Off screen it does the same, and nothing moves.
    let _ = app.update(Message::MuteOn(second));
    assert!(matches!(
        to_second.try_recv(),
        Ok(client::Command::Mute(false))
    ));
    assert_eq!(muted(&app, [first, second]), [false, false]);
    assert_eq!(app.active, Some(first));
    let _ = app.update(Message::DeafenOn(second));
    assert_eq!(deafened(&app, [first, second]), [false, true]);
    let _ = app.update(Message::DeafenOn(first));
    assert_eq!(deafened(&app, [first, second]), [true, true]);
}

/// The buttons, their keys and the tray are about what you are looking at, and about nothing
/// else, whoever hears you elsewhere.
#[test]
fn muting_changes_the_server_on_screen_alone() {
    for press in [Message::Mute, Message::Shortcut(shortcuts::Action::Mute)] {
        let (mut app, (first, _a), (second, mut to_second)) = two_servers();
        let both = [first, second];
        let _ = app.update(Message::MuteOn(first));
        let _ = app.update(Message::SwitchServer(second));
        assert_eq!(muted(&app, both), [false, true]);
        assert_eq!(app.microphone_icon(), Icon::MicOff, "not heard here");
        assert!(app.microphone_open_anywhere());

        let _ = app.update(press.clone());
        assert_eq!(muted(&app, both), [false, false]);
        assert_eq!(app.microphone_icon(), Icon::Mic);
        let _ = app.update(press.clone());
        assert_eq!(muted(&app, both), [false, true], "still heard on the first");
        assert!(!app.muted_everywhere(), "so you talk to somebody");
        assert!(matches!(
            to_second.try_recv(),
            Ok(client::Command::Mute(false))
        ));
        assert!(matches!(
            to_second.try_recv(),
            Ok(client::Command::Mute(true))
        ));

        // Muted by its mark, the other stays so.
        let _ = app.update(Message::MuteOn(first));
        assert!(app.muted_everywhere());
        let _ = app.update(press.clone());
        assert_eq!(muted(&app, both), [true, false]);

        // Deafened here you aren't heard, but you would be once you undeafen.
        let _ = app.update(Message::MuteOn(first));
        let _ = app.update(Message::DeafenOn(second));
        assert_eq!(app.microphone_icon(), Icon::MicOff);
        assert!(app.heard_elsewhere());
        let _ = app.update(press.clone());
        assert_eq!(muted(&app, both), [false, true]);
        let _ = app.update(press.clone());
        assert_eq!(muted(&app, both), [false, false]);

        // One that isn't through yet has no microphone to switch; the others keep theirs.
        app.session_mut(second).unwrap().connected = false;
        assert!(app.microphone_open_anywhere());
        assert_eq!(app.microphone_icon(), Icon::MicOff, "not heard here yet");
        app.played_sounds.clear();
        let _ = app.update(press);
        assert_eq!(muted(&app, both), [false, false]);
        assert!(app.played_sounds.is_empty());
    }
}

#[test]
fn deafening_changes_the_server_on_screen_alone() {
    for press in [
        Message::Deafen,
        Message::Shortcut(shortcuts::Action::Deafen),
    ] {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        let both = [first, second];
        let _ = app.update(press.clone());
        assert_eq!(deafened(&app, both), [true, false]);
        assert_eq!(app.playback_icon(), Icon::HeadphoneOff);
        let _ = app.update(Message::SwitchServer(second));
        assert_eq!(app.playback_icon(), Icon::Headphones, "you hear this one");
        let _ = app.update(press.clone());
        assert_eq!(deafened(&app, both), [true, true]);
        let _ = app.update(press);
        assert_eq!(deafened(&app, both), [true, false]);
    }
}

/// Each server comes back from an update's restart as you had it there, whichever is first.
#[test]
fn an_update_keeps_each_servers_microphone_and_one_that_never_got_through() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    for (id, address) in [(first, "a.example"), (second, "b.example")] {
        app.session_mut(id).unwrap().address = address.into();
        app.set_muted(id, false);
    }
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::DeafenOn(second));
    // One more waits for the network since sign-in, on its way to a channel.
    let (waiting, _c) = connection(&mut app);
    let session = app.session_mut(waiting).unwrap();
    session.address = "c.example".into();
    session.join_on_connect(9);
    session.outage = Some(Outage {
        cause: client::Cause::NoAnswer,
        next_try: Instant::now(),
    });
    let saved = app.resume_snapshot().servers;
    assert_eq!(saved.len(), 3);
    assert!(saved[0].muted && !saved[0].untouched);
    assert!(saved[2].untouched && saved[2].channel == Some(9));
    assert_eq!(MicBack::new(&saved[2]), None);

    let (mut back, (first, _a), (second, _b)) = two_servers();
    for (id, saved) in [(first, &saved[0]), (second, &saved[1])] {
        let session = back.session_mut(id).unwrap();
        session.connected = false;
        session.muted = true;
        session.mic = MicBack::new(saved);
    }
    for id in [first, second] {
        let _ = back.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
    }
    assert_eq!(muted(&back, [first, second]), [true, false]);
    assert_eq!(deafened(&back, [first, second]), [false, true]);
}

#[test]
fn a_default_channel_doesnt_keep_the_microphone_from_being_as_you_left_it() {
    let (mut app, root) = saved_fixture("mic-default-channel");
    app.mic_start = settings::MicStart::AsLeft;
    app.address = "one.example".into();
    let open = settings::MicLeft {
        muted: false,
        deafened: false,
    };
    let saved = app.saved.as_mut().unwrap();
    saved.mic_left.insert("one.example".into(), open);
    let (id, _commands) = connection(&mut app);
    app.server_mut().join_on_connect(3);
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    assert!(!app.server().muted);
    // Muted by an update that never let it hear you, it stays so the next time as well.
    app.server_mut().connected = false;
    app.server_mut().muted = true;
    app.server_mut().mic = Some(MicBack {
        muted: true,
        ..MicBack::default()
    });
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    assert!(app.saved.as_ref().unwrap().mic_left["one.example"].muted);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn talking_only_on_one_server_mutes_the_others() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    let both = [first, second];
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::DeafenOn(second));
    let _ = app.update(Message::TalkOnlyOn(second));
    assert_eq!(muted(&app, both), [true, false]);
    assert_eq!(deafened(&app, both), [false, false]);
    assert_eq!(app.active, Some(first), "you stay where you are");
}

/// One still on its way, after an update or at sign-in, was to come up as it was left: open.
#[test]
fn talking_only_on_one_server_mutes_those_still_connecting() {
    let open = settings::MicLeft {
        muted: false,
        deafened: false,
    };
    for mic in [Some(MicBack::default()), None] {
        let (mut app, (first, _a), (second, _b)) = two_servers();
        app.mic_start = settings::MicStart::AsLeft;
        let mut saved = settings::Settings::default();
        saved.mic_left.insert("a.example".into(), open);
        app.saved = Some(saved);
        let session = app.session_mut(first).unwrap();
        session.address = "a.example".into();
        (session.connected, session.muted, session.mic) = (false, true, mic);
        let _ = app.update(Message::TalkOnlyOn(second));
        let connected = client::Event::Connected(String::new());
        let _ = app.update(Message::Backend(first, connected));
        assert_eq!(muted(&app, [first, second]), [true, false]);
    }
}

#[test]
fn only_the_active_server_sets_what_the_mic_meter_shows() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    let meter = |level| client::Event::Meter {
        level,
        sent: 3,
        received: 4,
        audio_buffer_bytes: 9,
    };
    let _ = app.update(Message::Backend(second, meter(0.9)));
    assert_eq!(app.level, 0.0);
    assert_eq!(app.session(second).unwrap().sent, 3);
    let _ = app.update(Message::Backend(first, meter(0.4)));
    assert_eq!(app.level, 0.4);
    // Each server says for itself whether it hears you.
    let _ = app.update(Message::Backend(second, client::Event::Transmitting(true)));
    assert!(!app.server().transmitting);
    let _ = app.update(Message::SwitchServer(second));
    assert!(app.server().transmitting, "looking there changes nothing");
}

#[test]
fn a_microphone_test_and_server_connections_exclude_each_other() {
    let (mut app, _root) = setup_fixture("exclusive");
    let (sender, _commands) = mpsc::channel(4);
    live(&mut app, sender);
    app.loopback = true;
    assert!(!app.idle());
    // The running test holds the fields and blocks connecting.
    let _ = app.update(Message::Connect(0));
    assert_eq!(app.sessions.len(), 1);
}

#[test]
fn muting_and_deafening_play_their_sounds_unless_turned_off() {
    use sounds::Sound::{Deafened, MicOff, MicOn, Undeafened};
    let (mut app, _commands) = session_fixture();
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::Deafen);
    let _ = app.update(Message::Deafen);
    let mut played = std::mem::take(&mut app.played_sounds);
    played.sort();
    let mut expected = vec![MicOff, MicOn, Deafened, Undeafened];
    expected.sort();
    assert_eq!(played, expected);

    let _ = app.update(Message::SoundOn(MicOff, false));
    app.server_mut().muted = false;
    let _ = app.update(Message::Mute);
    assert!(app.played_sounds.is_empty(), "this sound is off");
    let _ = app.update(Message::Mute);
    assert_eq!(
        app.played_sounds,
        [MicOn],
        "the others in its group still play"
    );
    let _ = app.update(Message::SoundGroup(sounds::Group::Controls, false));
    let _ = app.update(Message::Deafen);
    assert_eq!(app.played_sounds, [MicOn], "its whole group is off");
    let _ = app.update(Message::SoundGroup(sounds::Group::Controls, true));
    let _ = app.update(Message::Deafen);
    assert_eq!(app.played_sounds.len(), 2, "and back on");
    app.played_sounds.clear();
    let _ = app.update(Message::SoundCues(false));
    let _ = app.update(Message::Deafen);
    assert!(app.played_sounds.is_empty(), "all sounds are off");
}

#[test]
fn the_tray_says_whether_anyone_hears_you() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    assert_eq!(
        app.tray_status().map(|status| status.state),
        tray::SUPPORTED.then_some(tray::State::Offline)
    );
    if !tray::SUPPORTED {
        return;
    }
    let _connection = connection(&mut app);
    let server = app.server_mut();
    server.connected = true;
    server.muted = false;
    server.state.channels = vec![client::Channel {
        id: 1,
        members: vec![client::Member {
            id: 7,
            is_self: true,
            ..Default::default()
        }],
        ..Default::default()
    }];
    assert_eq!(app.tray_status().unwrap().state, tray::State::Open);
    app.server_mut().talking = BTreeSet::from([7]);
    assert_eq!(app.tray_status().unwrap().state, tray::State::Talking);
    app.server_mut().talking = BTreeSet::from([8]);
    assert_eq!(
        app.tray_status().unwrap().state,
        tray::State::Open,
        "someone else talking"
    );
    app.server_mut().muted = true;
    assert_eq!(app.tray_status().unwrap().state, tray::State::Muted);
    app.server_mut().deafened = true;
    let status = app.tray_status().unwrap();
    assert_eq!(status.state, tray::State::Deafened);
    assert!(status.muted && status.deafened);
    assert_eq!(status.shown, None);
    // Another server hears you while the one on screen doesn't: that is what counts.
    let shown = app.active;
    let _other = connection(&mut app);
    app.server_mut().connected = true;
    app.server_mut().name = "Raid Night".into();
    let other = app.server().id;
    app.activate(shown);
    app.server_mut().name = "Zirkumflex".into();
    let status = app.tray_status().unwrap();
    assert_eq!(status.state, tray::State::Muted, "deafened on one alone");
    assert!(status.muted && status.deafened);
    assert_eq!(status.server, "Zirkumflex and Raid Night");
    assert_eq!(status.shown.as_deref(), Some("Zirkumflex"));
    // The ticks are the server on screen's, however the other has you.
    let (one, two) = (shown.unwrap(), other);
    let set = |app: &mut App, id, muted, deafened| {
        let session = app.session_mut(id).unwrap();
        (session.muted, session.deafened) = (muted, deafened);
    };
    set(&mut app, one, true, false);
    set(&mut app, two, false, true);
    assert!(app.tray_status().unwrap().muted);
    set(&mut app, two, false, false);
    assert!(app.tray_status().unwrap().muted);
    // On its way back it can be switched all the same.
    set(&mut app, one, false, false);
    set(&mut app, two, true, true);
    app.server_mut().connected = false;
    app.server_mut().reconnecting = true;
    let status = app.tray_status().unwrap();
    assert!(!status.muted && !status.deafened && status.switchable);
    // With no other server up, the icon says that it is on its way.
    app.session_mut(two).unwrap().stopping = true;
    let status = app.tray_status().unwrap();
    assert_eq!(status.state, tray::State::Reconnecting);
    assert_eq!(status.server, "Zirkumflex");
    assert!(status.switchable && status.leavable);
    // On its way for the first time it can be left, not switched.
    app.server_mut().reconnecting = false;
    let status = app.tray_status().unwrap();
    assert_eq!(status.state, tray::State::Connecting);
    assert!(!status.switchable && status.leavable);
    app.session_mut(two).unwrap().stopping = false;
    app.server_mut().reconnecting = true;
    set(&mut app, one, true, false);
    set(&mut app, two, true, false);
    // The microphone test is no server, and nothing is deafened by it.
    app.loopback = true;
    assert!(!app.tray_status().unwrap().deafened);
    app.loopback = false;
    // Down for a moment, it is still the one Disconnect leaves.
    assert_eq!(
        app.tray_status().unwrap().shown.as_deref(),
        Some("Zirkumflex")
    );
    app.server_mut().connected = true;
    app.session_mut(other).unwrap().muted = false;
    let status = app.tray_status().unwrap();
    assert_eq!(status.state, tray::State::Open);
    assert_eq!(status.server, "Raid Night");
    assert!(status.muted, "on the one on screen");
    app.closing = true;
    assert!(
        app.tray_status().is_none(),
        "the icon goes as the window does"
    );
}

#[test]
fn the_microphone_starts_muted_or_as_you_left_it_and_an_open_one_is_said() {
    use settings::MicStart;
    let (mut app, root) = saved_fixture("mic-start");
    app.address = "one.example".into();
    let connect = |app: &mut App| {
        let (id, commands) = connection(app);
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        (id, commands)
    };
    let leave = |app: &mut App, id| {
        let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    };
    let state = |app: &App| (app.server().muted, app.server().deafened);
    // As it always was: muted, however it was left.
    let (id, _commands) = connect(&mut app);
    assert_eq!(state(&app), (true, false));
    assert!(app.server().status.contains("starts muted"));
    let _ = app.update(Message::Mute);
    assert!(app.saved.as_ref().unwrap().mic_left.is_empty(), "not kept");
    leave(&mut app, id);
    let (id, _commands) = connect(&mut app);
    assert_eq!(state(&app), (true, false));
    assert!(app.ui.mic_open.is_none());

    // Chosen while connected, it counts from how it is now.
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::MicStart(MicStart::AsLeft));
    leave(&mut app, id);
    let (id, mut commands) = connect(&mut app);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Mute(false))
    ));
    assert_eq!(state(&app), (false, false));
    assert!(app.server().status.contains("starts on"));
    assert_eq!(said(&app), [id]);
    assert!(app.shown_toasts.is_empty(), "the window says it");
    // The notice's button mutes, and the notice goes.
    let _ = app.update(Message::Mute);
    assert!(app.ui.mic_open.is_none());
    // What the server restarting brings back is as you set it, not as you left it before.
    let _ = app.update(Message::Mute);
    app.server_mut().reconnecting = true;
    app.server_mut().muted = true;
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    assert!(app.server().muted);
    assert!(app.ui.mic_open.is_none());
    app.server_mut().muted = false;

    // Out of sight, a notification says it.
    leave(&mut app, id);
    app.hide_window();
    let (id, _commands) = connect(&mut app);
    assert_eq!(app.shown_toasts, ["Your microphone is on"]);
    // Deafened counts as well, and somewhere new it starts muted.
    let _ = app.update(Message::Deafen);
    leave(&mut app, id);
    let (id, _commands) = connect(&mut app);
    assert_eq!(state(&app), (false, true));
    assert!(app.ui.mic_open.is_none(), "nobody hears you deafened");
    let _ = app.update(Message::Deafen);
    leave(&mut app, id);
    app.address = "two.example".into();
    let (id, _commands) = connect(&mut app);
    assert_eq!(state(&app), (true, false));
    leave(&mut app, id);

    // With push-to-talk nobody hears you until you hold the key.
    app.address = "one.example".into();
    app.transmission.mode = transmission::Mode::PushToTalk;
    let _connected = connect(&mut app);
    assert_eq!(state(&app), (false, false));
    assert!(app.server().status.contains("push-to-talk"));
    assert!(app.ui.mic_open.is_none());
    assert_eq!(app.shown_toasts.len(), 1);

    // It is all in the file for the next start.
    let saved = settings::load(app.settings_path.as_ref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(saved.mic_start, MicStart::AsLeft);
    assert_eq!(
        saved.mic_left.get("one.example"),
        Some(&settings::MicLeft {
            muted: false,
            deafened: false
        })
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn with_its_notice_off_an_open_microphone_is_not_said() {
    let (mut app, root) = saved_fixture("mic-on-notice");
    app.address = "one.example".into();
    app.mic_start = settings::MicStart::AsLeft;
    let _ = app.update(Message::MicOnNotice(false));
    for away in [false, true] {
        let (id, _commands) = connection(&mut app);
        app.server_mut().mic = Some(MicBack::default());
        if away {
            app.hide_window();
        }
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        assert!(app.microphone_open(id));
        assert!(app.ui.mic_open.is_none() && app.shown_toasts.is_empty());
        let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    }
    // It stays off after a restart, and Settings turns it on again.
    let path = app.settings_path.clone().unwrap();
    assert!(!settings::load(&path).unwrap().unwrap().mic_on_notice);
    let (mut restarted, _) = setup_fixture("mic-on-notice-restart");
    restarted.load_settings(path.clone());
    assert!(!restarted.mic_on_notice && !restarted.edited_settings().mic_on_notice);
    let _ = restarted.update(Message::MicOnNotice(true));
    assert!(settings::load(&path).unwrap().unwrap().mic_on_notice);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_microphone_that_comes_on_is_said_at_once_for_every_server_that_hears_you() {
    use settings::MicStart;
    let (mut app, root) = saved_fixture("mic-second");
    app.mic_start = MicStart::AsLeft;
    let open = settings::MicLeft {
        muted: false,
        deafened: false,
    };
    let saved = app.saved.as_mut().unwrap();
    for address in ["one.example", "two.example"] {
        saved.mic_left.insert(address.into(), open);
    }
    let mut ids = Vec::new();
    let mut kept = Vec::new();
    for address in ["one.example", "two.example", "three.example"] {
        app.address = address.into();
        let (id, commands) = connection(&mut app);
        ids.push(id);
        kept.push(commands);
    }
    app.activate(Some(ids[0]));
    for id in &ids {
        let _ = app.update(Message::Backend(
            *id,
            client::Event::Connected(String::new()),
        ));
    }
    assert_eq!(said(&app), ids[..2], "muted on the third");

    // Its button mutes you on those, and on no other.
    let _ = app.update(Message::MuteOn(ids[2]));
    app.ui.mic_open = Some(ui::MicOpen {
        servers: ids[..2].to_vec(),
        until: Instant::now() + ui::MIC_NOTICE,
    });
    let _ = app.update(Message::MicNoticeMute);
    let muted: Vec<_> = app.sessions.iter().map(|session| session.muted).collect();
    assert_eq!(muted, [true, true, false]);
    assert!(app.ui.mic_open.is_none());

    // Out of sight it is said for a server off screen too, and going there is no news.
    app.hide_window();
    app.shown_toasts.clear();
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::MuteOn(ids[1]));
    let _ = app.update(Message::Backend(ids[1], client::Event::Stopped(None)));
    app.address = "two.example".into();
    let (again, _commands) = connection(&mut app);
    app.activate(Some(ids[0]));
    let _ = app.update(Message::Backend(
        again,
        client::Event::Connected(String::new()),
    ));
    assert_eq!(said(&app), [again]);
    assert_eq!(app.shown_toasts, ["Your microphone is on"]);
    app.activate(Some(again));
    assert_eq!(app.shown_toasts.len(), 1);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_microphone_that_is_found_only_later_is_said_to_be_on_then() {
    let found = client::Event::Devices(hub::Devices::default());
    let gone = client::Event::Devices(hub::Devices {
        ends: hub::Ends {
            microphone: false,
            output: true,
        },
        trouble: Some(hub::Trouble {
            problem: hub::Problem::NoMicrophone,
            what: "There is no microphone".into(),
            so: "Plug one in.".into(),
            cause: None,
        }),
    });
    for muted in [false, true] {
        let (mut app, _commands) = session_fixture();
        let id = app.active.unwrap();
        app.server_mut().muted = false;
        let _ = app.update(Message::Backend(id, gone.clone()));
        let _ = app.update(Message::Backend(
            id,
            client::Event::Connected(String::new()),
        ));
        app.server_mut().muted = false;
        app.microphone_came_on(id);
        assert!(app.ui.mic_open.is_none(), "nobody hears you yet");
        if muted {
            let _ = app.update(Message::Mute);
        }
        let _ = app.update(Message::Backend(id, found.clone()));
        let there = app.ui.mic_open.take().map(|on| on.servers);
        assert_eq!(there, (!muted).then(|| vec![id]));
        // Pulled out and plugged in again, it is no news.
        let _ = app.update(Message::Backend(id, gone.clone()));
        let _ = app.update(Message::Backend(id, found.clone()));
        assert!(app.ui.mic_open.is_none());
    }

    // Plugged in while the connection is coming back, it is said once that is there.
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let connected = client::Event::Connected(String::new());
    app.server_mut().muted = false;
    let _ = app.update(Message::Backend(id, gone));
    app.microphone_came_on(id);
    for (found, said) in [
        (found, true),
        (client::Event::Devices(Default::default()), false),
    ] {
        app.server_mut().connected = false;
        app.server_mut().reconnecting = true;
        let _ = app.update(Message::Backend(id, found));
        assert!(app.ui.mic_open.is_none(), "nobody hears you yet");
        let _ = app.update(Message::Backend(id, connected.clone()));
        let there = app.ui.mic_open.take().map(|on| on.servers);
        assert_eq!(there, said.then(|| vec![id]), "and only once");
    }
}

#[test]
fn a_synced_way_of_talking_that_opens_the_microphone_is_said() {
    let (mut app, root) = saved_fixture("mic-synced");
    let (id, _commands) = connection(&mut app);
    let saved = app.saved.as_mut().unwrap();
    saved.transmission.mode = transmission::Mode::PushToTalk;
    app.transmission.mode = transmission::Mode::PushToTalk;
    let _ = app.update(Message::Backend(
        id,
        client::Event::Connected(String::new()),
    ));
    let from_elsewhere = |app: &App, mode| {
        let mut other = app.saved.clone().unwrap();
        other.transmission.mode = mode;
        settings::Synced::from_settings(&other)
    };
    // Muted, it opens nothing.
    let synced = from_elsewhere(&app, transmission::Mode::VoiceActivation);
    app.apply_synced(synced);
    assert_eq!(app.transmission.mode, transmission::Mode::VoiceActivation);
    assert!(app.ui.mic_open.is_none());

    let synced = from_elsewhere(&app, transmission::Mode::PushToTalk);
    app.apply_synced(synced);
    let _ = app.update(Message::Mute);
    assert!(!app.microphone_open(id));
    let synced = from_elsewhere(&app, transmission::Mode::Continuous);
    app.apply_synced(synced);
    assert!(app.microphone_open(id));
    assert_eq!(said(&app), [id]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn talking_while_muted_is_said_once_a_minute_and_not_to_whoever_just_muted() {
    let (mut app, _commands) = session_fixture();
    assert!(app.server().muted);
    let start = Instant::now();
    let second = std::time::Duration::from_secs(1);
    // The hub hears you all along; the first tick asks it to.
    let talk = |app: &mut App, at: Instant| {
        app.hub.talk_while_muted();
        app.watch_muted_talk(at, false)
    };
    assert!(talk(&mut app, start));
    assert!(app.hub.talk_while_muted(), "it is listened for");
    assert!(app.ui.muted_talk.is_some());
    assert!(!talk(&mut app, start + 30 * second));
    assert!(!app.hub.talk_while_muted(), "nor listened for meanwhile");
    assert!(talk(&mut app, start + ui::MUTED_TALK_GAP));
    // Unmuting takes the notice away; muting again is no accident.
    let _ = app.update(Message::Mute);
    assert!(app.ui.muted_talk.is_none());
    assert!(!talk(&mut app, start + 200 * second), "everyone hears you");
    let _ = app.update(Message::Mute);
    app.ui.muted_talk_after = Some(start + 300 * second);
    assert!(!talk(&mut app, start + 299 * second));
    assert!(talk(&mut app, start + 300 * second));
    // Not deafened, not without a microphone, and not once switched off.
    let later = start + 900 * second;
    let _ = app.update(Message::Deafen);
    assert!(!talk(&mut app, later));
    let _ = app.update(Message::Deafen);
    app.server_mut().devices = hub::Devices {
        ends: hub::Ends {
            microphone: false,
            output: true,
        },
        trouble: Some(hub::Trouble {
            problem: hub::Problem::NoMicrophone,
            what: "No microphone is connected".into(),
            so: String::new(),
            cause: None,
        }),
    };
    assert!(!talk(&mut app, later));
    app.server_mut().devices = hub::Devices::default();
    let _ = app.update(Message::MutedNotice(false));
    assert!(app.ui.muted_talk.is_none());
    assert!(!talk(&mut app, later));
    let _ = app.update(Message::MutedNotice(true));
    // Not where you couldn't talk if you did unmute.
    app.server_mut().state.silenced = true;
    assert!(!talk(&mut app, later));
    app.server_mut().state.silenced = false;
    // Heard on another server, you are talking to them.
    let shown = app.active;
    let (other, _commands) = connection(&mut app);
    app.server_mut().connected = true;
    app.activate(shown);
    app.session_mut(other).unwrap().muted = false;
    assert!(!talk(&mut app, later));
    app.session_mut(other).unwrap().muted = true;
    assert!(talk(&mut app, later));
}

#[test]
fn out_of_sight_talking_while_muted_is_heard_instead_as_often_as_the_notice() {
    use sounds::Sound::{MicOff, TalkingWhileMuted};
    let (mut app, _commands) = session_fixture();
    assert!(
        !app.sounds.plays(TalkingWhileMuted),
        "nobody asked for it yet"
    );
    let _ = app.update(Message::SoundOn(TalkingWhileMuted, true));
    let start = Instant::now();
    let gap = ui::MUTED_TALK_GAP;
    let talk = |app: &mut App, at: Instant, covered: bool| {
        app.played_sounds.clear();
        app.hub.talk_while_muted();
        let noticed = app.watch_muted_talk(at, covered);
        (noticed, std::mem::take(&mut app.played_sounds))
    };
    let nothing = (false, vec![]);
    let notice = (true, vec![]);
    let sound = (false, vec![TalkingWhileMuted]);
    // Minimized.
    app.ui.unseen = true;
    assert_eq!(talk(&mut app, start, false), sound);
    assert!(app.ui.muted_talk.is_none(), "nobody would see it");
    app.ui.unseen = false;
    let soon = talk(&mut app, start + gap / 2, false);
    assert_eq!(soon, nothing, "one minute for both");
    assert_eq!(talk(&mut app, start + gap, false), notice);
    // In the tray.
    app.window_hidden = true;
    assert_eq!(talk(&mut app, start + 3 * gap / 2, false), nothing);
    assert_eq!(talk(&mut app, start + 2 * gap, false), sound);
    // Left open behind a full-screen game.
    app.window_hidden = false;
    assert_eq!(talk(&mut app, start + 3 * gap, true), sound);

    // Off alone, as it is at first, the notice still comes, and the microphone isn't listened
    // to while there is nothing it could lead to.
    let _ = app.update(Message::SoundOn(TalkingWhileMuted, false));
    assert_eq!(talk(&mut app, start + 4 * gap, true), nothing);
    assert!(!app.hub.talk_while_muted());
    assert!(app.sounds.sound_on(MicOff));
    assert_eq!(talk(&mut app, start + 4 * gap, false), notice);

    // So does the sound without the notice.
    let _ = app.update(Message::SoundOn(TalkingWhileMuted, true));
    let _ = app.update(Message::MutedNotice(false));
    assert_eq!(talk(&mut app, start + 9 * gap, false), nothing);
    app.window_hidden = true;
    assert_eq!(talk(&mut app, start + 9 * gap, false), sound);
}

#[test]
fn lists_read_as_sentences() {
    let words =
        |items: &[&str]| -> Vec<String> { items.iter().map(|item| (*item).to_owned()).collect() };
    assert_eq!(spoken_list(&words(&["mute"])), "mute");
    assert_eq!(spoken_list(&words(&["mute", "deafen"])), "mute and deafen");
    assert_eq!(
        spoken_list(&words(&["mute", "deafen", "push-to-talk"])),
        "mute, deafen and push-to-talk"
    );
}

#[test]
fn mute_and_deafen_toggles_preserve_state_and_ignore_inactive_sessions() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.sound_cues = false;
    let (sender, mut commands) = mpsc::channel(16);
    live(&mut app, sender);
    let _ = app.update(Message::Shortcut(shortcuts::Action::Mute));
    assert!(commands.try_recv().is_err());
    app.server_mut().connected = true;
    let _ = app.update(Message::Shortcut(shortcuts::Action::Deafen));
    assert!(app.server().deafened && app.server().muted);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Deafen(true))
    ));
    let _ = app.update(Message::Mute);
    assert!(!app.server().muted && app.server().deafened);
    assert_eq!(app.microphone_status(), "Muted (deafened)");
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Mute(false))
    ));
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::Deafen);
    assert!(app.server().muted && !app.server().deafened);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Mute(true))
    ));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::Deafen(false))
    ));
    app.server_mut().stopping = true;
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::Deafen);
    assert!(app.server().muted && !app.server().deafened);
    assert!(commands.try_recv().is_err());
}

#[test]
fn failed_control_delivery_does_not_report_a_false_mute_state() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (sender, _commands) = mpsc::channel(1);
    sender.try_send(client::Command::Mute(true)).unwrap();
    live(&mut app, sender);
    app.server_mut().connected = true;
    let _ = app.update(Message::Mute);
    let _ = app.update(Message::Deafen);
    assert!(app.server().muted && !app.server().deafened);
    assert_eq!(app.alerts.current().unwrap().source, Source::Worker);
}

#[test]
fn volume_and_portable_settings_do_not_change_microphone_state() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.server_mut().connected = true;
    app.server_mut().muted = false;
    let worker_volume = app.playback_volume.clone();
    let _ = app.update(Message::PlaybackVolume(0));
    assert_eq!(worker_volume.percent(), 0);
    assert!(!app.server().muted && !app.server().deafened);
    assert_eq!(app.edited_settings().playback_volume_percent, 0);
    app.server_mut().connected = false;
    app.password = "old-server-password".into();
    app.server_mut().channel_password = "old-channel-password".into();
    app.apply_settings(settings::Settings {
        servers: vec![settings::Server::new("voice.example:9987")],
        nickname: "Portable name".into(),
        playback_volume_percent: 42,
        ..settings::Settings::default()
    });
    assert_eq!(app.address, "voice.example:9987");
    assert_eq!(app.nickname, "Portable name");
    assert_eq!(worker_volume.percent(), 42);
    assert!(app.password.is_empty());
}

#[test]
fn processing_settings_are_saved_and_reach_the_devices_of_an_active_session() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let chosen = audio_processing::Settings {
        noise_suppression: true,
        automatic_gain: true,
        echo_cancellation: true,
        ..crate::audio_processing::Settings::default()
    };
    let _ = app.update(Message::AudioProcessing(chosen));
    assert_eq!(
        app.audio_processing,
        if audio_processing::AVAILABLE {
            chosen
        } else {
            audio_processing::Settings::default()
        }
    );
    app.apply_settings(settings::Settings {
        audio_processing: chosen,
        ..settings::Settings::default()
    });
    assert_eq!(app.edited_settings().audio_processing, chosen);
    // Another suppressor can be chosen beside effects this computer can't run.
    let strong = chosen.with_suppression(audio_processing::Suppression::Strong);
    let _ = app.update(Message::AudioProcessing(strong));
    assert_eq!(app.audio_processing, strong);
    let (sender, _commands) = mpsc::channel(1);
    live(&mut app, sender);
    app.server_mut().muted = true;
    app.server_mut().deafened = true;
    let device = audio::DeviceChoice {
        id: "speakers".into(),
        name: "Speakers".into(),
    };
    app.input = Some(device.clone());
    app.output = Some(device);
    let _ = app.update(Message::AudioProcessing(
        audio_processing::Settings::default(),
    ));
    assert_eq!(app.audio_processing, audio_processing::Settings::default());
    assert_eq!(
        app.hub.pending_retune().map(|retune| retune.processing),
        Some(audio_processing::Settings::default()),
        "the open devices take the change"
    );
    assert!(app.server().muted && app.server().deafened);
}

#[test]
fn transmission_ui_preserves_safety_gates_and_requires_a_ptt_binding() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let settings = transmission::Settings {
        mode: transmission::Mode::PushToTalk,
        ptt_release_ms: 75,
        voice_threshold_db: -35,
    };
    let _ = app.update(Message::Transmission(settings));
    assert_eq!(app.edited_settings().transmission, settings);
    // You would only hear silence. On a server you hear everyone, so that isn't refused:
    // all it lacks here is an address.
    for (loopback, lacking) in [(true, Source::Shortcuts), (false, Source::Connection)] {
        let _ = app.start(loopback);
        assert!(app.sessions.is_empty());
        let card = app.alerts.current().unwrap();
        assert_eq!(card.source, lacking);
        app.alerts.dismiss(card.id);
    }
    app.ptt.store(false, Ordering::Release);
    let _ = app.update(Message::Shortcut(shortcuts::Action::PushToTalk(true)));
    assert!(
        !app.ptt.load(Ordering::Acquire),
        "Delayed UI messages must not reopen a released key"
    );
    let (sender, _commands) = mpsc::channel(1);
    let id = live(&mut app, sender);
    app.server_mut().connected = true;
    app.server_mut().muted = false;
    assert_eq!(app.microphone_status(), "Waiting for push-to-talk");
    app.server_mut().transmitting = true;
    assert_eq!(app.microphone_status(), "Sending your voice");
    let _ = app.update(Message::Backend(id, client::Event::Transmitting(false)));
    assert_eq!(app.microphone_status(), "Waiting for push-to-talk");
    app.server_mut().muted = true;
    assert_eq!(app.microphone_status(), "Muted");
    // The mode can change during a session too.
    let _ = app.update(Message::Transmission(transmission::Settings::default()));
    assert_eq!(app.transmission, transmission::Settings::default());
}

#[test]
fn microphone_status_and_meter_reflect_effective_capture_state() {
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (id, _commands) = connection(&mut app);
    let meter = |app: &App| app.microphone_meter_level(app.microphone_open_anywhere());
    app.level = 0.25; // A queued meter event must not show activity after capture stops.
    assert_eq!(app.microphone_status(), "Not in use");
    assert_eq!(app.microphone_icon(), Icon::MicOff);
    assert_eq!(meter(&app), 0.0);
    assert_eq!(app.playback_icon(), Icon::Headphones);
    app.server_mut().connected = true;
    assert_eq!(app.microphone_status(), "Muted");
    assert_eq!(app.microphone_icon(), Icon::MicOff);
    assert_eq!(meter(&app), 0.0);
    app.server_mut().muted = false;
    app.server_mut().state.silenced = true;
    assert_eq!(app.microphone_status(), "Your channel doesn't let you talk");
    assert_eq!(app.microphone_icon(), Icon::MicOff);
    assert_eq!(meter(&app), 0.0);
    app.server_mut().state.silenced = false;
    assert_eq!(app.microphone_status(), "Unmuted");
    assert_eq!(app.microphone_icon(), Icon::Mic);
    assert_eq!(meter(&app), 0.5);
    app.server_mut().deafened = true;
    assert_eq!(app.microphone_status(), "Muted (deafened)");
    assert_eq!(app.microphone_icon(), Icon::MicOff);
    assert_eq!(meter(&app), 0.0);
    assert_eq!(app.playback_icon(), Icon::HeadphoneOff);
    app.loopback = true;
    assert_eq!(app.microphone_status(), "Only you hear yourself");
    assert_eq!(app.microphone_icon(), Icon::Mic);
    assert_eq!(meter(&app), 0.5);
    app.server_mut().stopping = true;
    assert_eq!(app.microphone_status(), "Not in use");
    assert_eq!(app.microphone_icon(), Icon::MicOff);
    assert_eq!(meter(&app), 0.0);
    let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    assert_eq!(app.microphone_status(), "Not in use");
    assert_eq!(meter(&app), 0.0);
}
