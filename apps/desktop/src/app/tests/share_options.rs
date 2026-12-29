//! The share dialog's choices, and changing a share while it runs.

use super::*;

#[test]
fn a_share_on_another_server_ends_from_its_own_menu() {
    let (mut app, (first, mut to_first), (second, mut to_second)) = two_servers();
    while to_first.try_recv().is_ok() || to_second.try_recv().is_ok() {}
    let _ = app.update(Message::StopSharingOn(second));
    assert!(matches!(
        to_second.try_recv(),
        Ok(client::Command::StopSharing(None))
    ));
    assert!(to_first.try_recv().is_err());
    assert_eq!(app.active, Some(first));
}

/// The dialog's list arrives a moment after it was asked for, on whichever server is shown
/// by then. The one it was opened on went on waiting for it.
#[test]
fn switching_servers_while_the_screens_are_listed_leaves_no_dialog_waiting() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    let loading = |app: &App, id| app.session(id).unwrap().streaming.sharing.loading;
    let _ = app.update(Message::RefreshShareSources);
    assert!(loading(&app, first));
    let _ = app.update(Message::SwitchServer(second));
    assert!(!loading(&app, first) && !loading(&app, second));
    let _ = app.update(Message::ShareSources(Err("no screens".into())));
    assert!(app.alerts.current().is_none(), "this one never asked");
    let _ = app.update(Message::SwitchServer(first));
    let _ = app.update(Message::RefreshShareSources);
    assert!(loading(&app, first), "it looks again");
}

#[test]
fn share_settings_are_remembered_when_the_dialog_closes() {
    use streaming::publishing::{Access, Preset};
    let (mut app, _commands) = session_fixture();
    let _ = app.update(Message::ShareQuality(Preset::Performance.quality()));
    let _ = app.update(Message::ShareAccess(Access::Public));
    assert_ne!(
        app.share_defaults.quality,
        Preset::Performance.quality(),
        "not while dragging"
    );
    let _ = app.update(Message::CloseShare);
    assert_eq!(app.share_defaults.quality, Preset::Performance.quality());
    assert_eq!(app.share_defaults.access, Access::Public);
    assert!(app.share_defaults.audio);
}

#[test]
fn screens_cameras_and_games_each_keep_their_own_quality() {
    use streaming::publishing::{CAMERA_QUALITY, Preset, Quality, ShareSource, SourceKind, Status};
    let (mut app, mut commands) = moderation_app();
    app.share_defaults.audio = false;
    let source = |kind, name: &str| ShareSource {
        kind,
        name: name.into(),
    };
    let screen = source(SourceKind::Screen(Some(0)), "Main screen");
    let window = source(SourceKind::Window(1), "Notes");
    let game = source(SourceKind::Window(2), "Game");
    let camera = source(SourceKind::Camera("desk".into()), "Camera · Desk");
    app.ui.quick_sources = vec![screen.clone(), game.clone()];
    let started = |commands: &mut tokio::sync::mpsc::Receiver<client::Command>| loop {
        if let client::Command::StartSharing(options) = commands.try_recv().unwrap() {
            break options.quality;
        }
    };
    let mut quick = |app: &mut App, source: &ShareSource| {
        let _ = app.update(Message::QuickShare(source.clone()));
        started(&mut commands)
    };
    let standard = Preset::Quality.quality();
    assert_eq!(quick(&mut app, &screen), standard);
    assert_eq!(quick(&mut app, &window), standard);
    assert_eq!(quick(&mut app, &game), Preset::Smooth.quality());
    assert_eq!(quick(&mut app, &camera), CAMERA_QUALITY);
    assert!(app.edited_settings().share.camera.is_none());

    // The dialog shows what is kept for the source picked in it, and keeps a change for
    // that kind alone.
    let shown = |app: &App| app.server().streaming.sharing.quality;
    app.server_mut().streaming.sharing.sources =
        vec![screen.clone(), window.clone(), game.clone(), camera.clone()];
    app.server_mut().streaming.sharing.selected = Some(screen.clone());
    let _ = app.update(Message::OpenShare(None));
    assert_eq!(shown(&app), standard);
    let _ = app.update(Message::ShareSource(camera.clone()));
    assert_eq!(shown(&app), CAMERA_QUALITY);
    assert!(!app.server().streaming.sharing.audio);
    let _ = app.update(Message::ShareVideoBitrate(2000));
    let own = Quality {
        video_kbps: 2000,
        ..CAMERA_QUALITY
    };
    let _ = app.update(Message::ShareSource(window.clone()));
    assert_eq!(shown(&app), standard);
    let _ = app.update(Message::ShareQuality(Preset::Performance.quality()));
    let _ = app.update(Message::ShareSource(screen.clone()));
    assert_eq!(
        shown(&app),
        Preset::Performance.quality(),
        "screens and windows are one"
    );
    let _ = app.update(Message::ShareSource(game.clone()));
    assert_eq!(
        shown(&app),
        Preset::Performance.quality(),
        "yours, until you choose one for games"
    );
    let _ = app.update(Message::ShareQuality(Preset::Smooth.quality()));
    let _ = app.update(Message::CloseShare);
    let saved = app.edited_settings().share;
    assert_eq!(saved.quality, Preset::Performance.quality());
    assert_eq!(saved.camera, Some(own));
    assert_eq!(saved.game, Some(Preset::Smooth.quality()));
    assert_eq!(quick(&mut app, &screen), Preset::Performance.quality());
    assert_eq!(quick(&mut app, &game), Preset::Smooth.quality());
    assert_eq!(quick(&mut app, &camera), own);

    // Changed while the camera runs, it is kept for cameras, too.
    app.server_mut()
        .streaming
        .update(streaming::Event::Publishing(Status {
            key: 7,
            active: true,
            kind: Some(camera.kind.clone()),
            quality: own,
            ..Default::default()
        }));
    let _ = app.update(Message::OpenShare(Some(7)));
    assert_eq!(shown(&app), own);
    let _ = app.update(Message::ShareVideoBitrate(4000));
    let _ = app.update(Message::CloseShare);
    assert_eq!(app.share_defaults.camera.unwrap().video_kbps, 4000);
    assert_eq!(app.share_defaults.quality, Preset::Performance.quality());
    // And the next dialog starts on what it has chosen.
    app.server_mut().streaming.sharing.selected = Some(screen.clone());
    let _ = app.update(Message::OpenShare(None));
    assert_eq!(shown(&app), Preset::Performance.quality());
}

#[test]
fn a_closed_dialog_leaves_what_another_server_chose_since() {
    use streaming::publishing::{CAMERA_QUALITY, ShareSource, SourceKind};
    let (mut app, _first, second) = two_servers();
    let source = |kind, name: &str| ShareSource {
        kind,
        name: name.into(),
    };
    let screen = source(SourceKind::Screen(Some(0)), "Main screen");
    let camera = source(SourceKind::Camera("desk".into()), "Camera · Desk");
    let choose = |app: &mut App, source: &ShareSource| {
        let _ = app.update(Message::ShareSource(source.clone()));
    };
    app.share_defaults.audio = false;
    // Each server's dialog was last left on another kind.
    let _ = app.update(Message::SwitchServer(second.0));
    for sharing in app.sessions.iter_mut().map(|s| &mut s.streaming.sharing) {
        sharing.sources = vec![screen.clone(), camera.clone()];
    }
    let _ = app.update(Message::OpenShare(None));
    choose(&mut app, &camera);
    let _ = app.update(Message::CloseShare);
    assert_eq!(app.share_defaults.camera, None);
    let first = app.sessions[0].id;
    let _ = app.update(Message::SwitchServer(first));
    let _ = app.update(Message::OpenShare(None));
    choose(&mut app, &camera);
    let _ = app.update(Message::ShareVideoBitrate(2000));
    choose(&mut app, &screen);
    let _ = app.update(Message::CloseShare);
    let chosen = app.share_defaults.camera.unwrap();
    assert_eq!(chosen.video_kbps, 2000);
    assert_ne!(chosen, CAMERA_QUALITY);
    // Back on the other one, the + looks again for what there is, and the camera is gone.
    let _ = app.update(Message::SwitchServer(second.0));
    let _ = app.update(Message::ShareSources(Ok(vec![screen])));
    assert_eq!(app.share_defaults.camera, Some(chosen));
}

#[test]
fn viewers_arriving_and_leaving_your_stream_have_sounds() {
    use sounds::Sound::{ViewerJoined, ViewerLeft};
    let (mut app, _commands) = session_fixture();
    let id = app.active.unwrap();
    let publish = |app: &mut App, live: bool, viewers: &[u16]| {
        let status = streaming::publishing::Status {
            key: 1,
            active: live,
            live,
            viewers: viewers
                .iter()
                .map(|v| (*v, format!("V{v}"), true))
                .collect(),
            ..Default::default()
        };
        let event = streaming::Event::Publishing(status);
        let _ = app.update(Message::Backend(id, client::Event::Streaming(event)));
    };
    publish(&mut app, true, &[]);
    assert_eq!(app.played_sounds, [sounds::Sound::StreamStarted]);
    app.played_sounds.clear();
    publish(&mut app, true, &[7]);
    assert_eq!(app.played_sounds, [ViewerJoined]);
    app.played_sounds.clear();
    publish(&mut app, true, &[]);
    assert_eq!(app.played_sounds, [ViewerLeft]);
    app.played_sounds.clear();
    publish(&mut app, true, &[7]);
    app.played_sounds.clear();
    publish(&mut app, false, &[]);
    assert_eq!(
        app.played_sounds,
        [sounds::Sound::StreamStopped],
        "not a viewer leaving as well"
    );
}

#[test]
fn one_click_goes_live_publicly_and_leaves_the_dialogs_choices() {
    use streaming::publishing::{Access, ShareSource, SourceKind};
    let (mut app, mut commands) = moderation_app();
    // A camera dialog left the sound off, which says nothing about the next screen.
    app.devices.output = Some(audio::DeviceChoice {
        id: "speakers".into(),
        name: "Speakers".into(),
    });
    app.share_defaults.audio = true;
    app.server_mut().streaming.sharing.audio = false;
    app.server_mut().streaming.sharing.access = Access::Private;
    let defaults = app.share_defaults;
    let source = ShareSource {
        kind: SourceKind::Screen(Some(0)),
        name: "Main screen".into(),
    };
    let _ = app.update(Message::QuickShare(source.clone()));
    match commands.try_recv().unwrap() {
        client::Command::StartSharing(options) => {
            assert_eq!(options.source, source);
            assert_eq!(options.access, Access::Public);
            assert!(options.audio.is_some(), "with the PC's sound, as chosen");
        }
        other => panic!("Unexpected command: {other:?}"),
    }
    assert_eq!(app.server().streaming.sharing.access, Access::Private);
    assert!(app.server().streaming.sharing.selected.is_none());
    assert_eq!(app.share_defaults, defaults);
}

#[test]
fn a_camera_joins_your_screen_without_its_sound_while_the_list_still_loads() {
    use streaming::publishing::{Access, ShareSource, SourceKind, Status};
    let (mut app, mut commands) = moderation_app();
    app.devices.output = Some(audio::DeviceChoice {
        id: "speakers".into(),
        name: "Speakers".into(),
    });
    app.share_defaults.audio = true;
    // Your screen runs with its sound switched off, so nothing else sends any.
    app.server_mut()
        .streaming
        .update(streaming::Event::Publishing(Status {
            key: 1,
            active: true,
            live: true,
            kind: Some(SourceKind::Screen(Some(0))),
            access: Access::Private,
            ..Default::default()
        }));
    let camera = ShareSource {
        kind: SourceKind::Camera("desk".into()),
        name: "Camera · Desk".into(),
    };
    // Opening the menu looks for cameras again; one it already knows can be pressed.
    app.server_mut().streaming.sharing.loading = true;
    let _ = app.update(Message::QuickShare(camera.clone()));
    match commands.try_recv().unwrap() {
        client::Command::StartSharing(options) => {
            assert_eq!(options.source, camera);
            assert!(options.audio.is_none(), "a camera starts without sound");
            assert_eq!(options.access, Access::Private, "as your screen is");
        }
        other => panic!("Unexpected command: {other:?}"),
    }
    // So can the dialog's own button.
    app.server_mut().streaming.sharing.selected = Some(camera.clone());
    let _ = app.update(Message::StartSharing);
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::StartSharing(options)) if options.source == camera
    ));
}

#[test]
fn changing_quality_or_audio_while_sharing_reaches_the_running_share() {
    let (mut app, mut commands) = session_fixture();
    let _ = app.update(Message::ShareFrameRate(24));
    assert!(
        commands.try_recv().is_err(),
        "nothing runs before going live"
    );
    share_running(&mut app);
    // The dialog shows the running share.
    app.server_mut().streaming.sharing.editing = Some(1);
    app.server_mut().streaming.sharing.audio = false;
    let _ = app.update(Message::ShareFrameRate(48));
    match commands.try_recv() {
        Ok(client::Command::ConfigureSharing(1, live)) => {
            assert_eq!(live.quality.frame_rate, 48);
            assert!(live.audio.is_none());
        }
        other => panic!("Unexpected command: {other:?}"),
    }
    let output = audio::DeviceChoice {
        id: "speakers".into(),
        name: "Speakers".into(),
    };
    let _ = app.update(Message::ShareAudioOutput(output.clone()));
    let _ = commands.try_recv();
    let _ = app.update(Message::ShareAudio(true));
    match commands.try_recv() {
        Ok(client::Command::ConfigureSharing(1, live)) => assert_eq!(live.audio, Some(output)),
        other => panic!("Unexpected command: {other:?}"),
    }
}

#[test]
fn the_share_audio_button_reads_the_devices_again_or_says_why_it_cannot() {
    // Launched before any output was ready: the list has no default.
    let (mut app, mut commands) = session_fixture();
    share_running(&mut app);
    let no_device = |app: &App| {
        app.alerts.current().is_some_and(|alert| {
            alert.source == Source::StreamAudio && alert.detail == NO_SYSTEM_AUDIO_DEVICE
        })
    };
    let _ = app.update(Message::ShareSystemAudio(1, true));
    assert!(commands.try_recv().is_err(), "no device, nothing to send");
    assert!(no_device(&app));
    // Closed and pressed again, it says so again.
    let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
    assert!(app.alerts.current().is_none());
    let _ = app.update(Message::ShareSystemAudio(1, true));
    assert!(no_device(&app));
    // The dialog's switch on the running share says the same and stays off.
    app.server_mut().streaming.sharing.editing = Some(1);
    let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
    let _ = app.update(Message::ShareAudio(true));
    assert!(no_device(&app));
    assert!(!app.server().streaming.sharing.audio);
    while commands.try_recv().is_ok() {}

    // The headset is ready now; the button finds it without a trip to Settings.
    app.list_devices = || {
        let headset = audio::DeviceChoice {
            id: "headset".into(),
            name: "Headset".into(),
        };
        Ok(audio::Devices {
            outputs: vec![headset.clone()],
            output: Some(headset),
            ..Default::default()
        })
    };
    let _ = app.update(Message::ShareSystemAudio(1, true));
    match commands.try_recv() {
        Ok(client::Command::ConfigureSharing(1, live)) => {
            assert_eq!(
                live.audio.map(|device| device.id).as_deref(),
                Some("headset")
            );
        }
        other => panic!("Unexpected command: {other:?}"),
    }
    assert!(app.alerts.current().is_none(), "the old message is gone");
    assert!(
        app.server().streaming.sharing.audio,
        "the open dialog follows"
    );
    assert_eq!(
        app.devices.outputs.len(),
        1,
        "the share dialog lists it too"
    );

    // Turning it off needs no device.
    let _ = app.update(Message::ShareSystemAudio(1, false));
    assert!(matches!(
        commands.try_recv(),
        Ok(client::Command::ConfigureSharing(1, live)) if live.audio.is_none()
    ));
}

#[test]
fn a_share_that_lost_its_sound_still_asks_for_it_whatever_else_changes() {
    let (mut app, mut commands) = session_fixture();
    share_running(&mut app);
    app.tab = Tab::Home;
    app.devices.output = Some(audio::DeviceChoice {
        id: "headset".into(),
        name: "Headset".into(),
    });
    let share = &mut app.server_mut().streaming.sharing.shares[0];
    (share.system_audio, share.sound_lost) = (false, true);
    let _ = app.update(Message::OpenShare(Some(1)));
    while commands.try_recv().is_ok() {}
    assert!(app.server().streaming.sharing.audio, "it is on, not off");
    let _ = app.update(Message::ShareFrameRate(48));
    match commands.try_recv() {
        Ok(client::Command::ConfigureSharing(1, live)) => assert!(live.audio.is_some()),
        other => panic!("Unexpected command: {other:?}"),
    }
}
