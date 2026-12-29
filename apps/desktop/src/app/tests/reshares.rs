//! Shares that go live again after an update or a lost connection, and those that don't.

use super::*;

/// A share as it runs, for what an update's restart records of it.
fn running_share(
    kind: streaming::publishing::SourceKind,
    name: &str,
) -> streaming::publishing::Status {
    streaming::publishing::Status {
        key: 1,
        active: true,
        live: true,
        source: name.into(),
        kind: Some(kind),
        access: streaming::publishing::Access::Public,
        stop: Some(streaming::ended_share()),
        ..streaming::publishing::Status::default()
    }
}

#[test]
fn an_update_records_what_you_share_and_with_the_setting_off_nothing_of_it() {
    use streaming::publishing::{Access, Preset, Quality, SourceKind};
    let mut app = App::with_devices(audio::Devices::default(), None);
    let (_, _commands) = connection(&mut app);
    app.server_mut().connected = true;
    app.server_mut().state.current = Some(client::Channel {
        id: 4,
        ..client::Channel::default()
    });
    assert!(!app.shares_go_on());
    let own = Quality {
        video_kbps: 7000,
        ..Preset::Smooth.quality()
    };
    app.ui.shared_games = vec![SourceKind::Window(7)];
    let headset = audio::DeviceChoice {
        id: "headset".into(),
        name: "Headset".into(),
    };
    app.monitor = |place| Some(format!("monitor {place}"));
    let sharing = &mut app.server_mut().streaming.sharing;
    // Picked in the dialog for the next share: what runs keeps its own.
    sharing.audio_device = Some(audio::DeviceChoice {
        id: "speakers".into(),
        name: "Speakers".into(),
    });
    sharing.shares = vec![
        running_share(SourceKind::Screen(Some(0)), "Main screen"),
        streaming::publishing::Status {
            access: Access::Private,
            quality: own,
            // Its output went away, but its sound is still asked for.
            output: Some(headset.clone()),
            sound_lost: true,
            ..running_share(SourceKind::Window(7), "Game")
        },
        // Being stopped as the update's restart comes.
        streaming::publishing::Status {
            stop: Some(streaming::stopped_share()),
            ..running_share(SourceKind::Window(9), "Chat")
        },
        // Ended, or picked in the Mac's own picker: neither can start by itself.
        streaming::publishing::Status {
            active: false,
            ..running_share(SourceKind::Window(8), "Notes")
        },
        running_share(SourceKind::Screen(None), "Screen or window"),
    ];
    assert!(app.shares_go_on());
    let saved = app.resume_snapshot().servers.remove(0);
    // On a Mac the main screen may be another one by then.
    let screens = if cfg!(target_os = "macos") { 0 } else { 1 };
    assert_eq!(saved.shares.len(), screens + 1);
    for screen in &saved.shares[..screens] {
        assert_eq!(screen.source.kind, SourceKind::Screen(Some(0)));
        assert_eq!(screen.source.name, "Main screen");
        assert_eq!(screen.monitor.as_deref(), Some("monitor 0"));
        assert_eq!((&screen.sound, screen.game), (&None, false));
        assert_eq!(screen.access, Access::Public);
    }
    let game = &saved.shares[screens];
    assert_eq!((&game.sound, game.game), (&Some(headset), true));
    assert_eq!(game.monitor, None);
    assert_eq!((game.access, game.quality), (Access::Private, own));

    let _ = app.update(Message::ShareAfterUpdate(false));
    assert!(!app.shares_go_on());
    let saved = app.resume_snapshot().servers.remove(0);
    assert!(saved.shares.is_empty());
    assert_eq!(saved.channel, Some(4), "you still go back to the channel");
}

const NOW: std::time::Duration = std::time::Duration::ZERO;

#[test]
fn after_an_update_what_you_shared_goes_live_again_as_it_was_and_only_there() {
    // Nothing is looked for in another channel, or before the server says what it is.
    let mut back = Back::in_the_lobby(&[(0, None), (7, Some("headset")), (8, Some("speakers"))]);
    assert!(!back.looks(NOW) && back.waits());
    back.enter(4);
    back.session().state.server_version.clear();
    assert!(!back.looks(NOW));
    back.enter(4);
    assert!(back.looks(NOW));
    assert!(
        !back.looks(NOW) && !back.looks(RESHARE_LOOK),
        "one at a time"
    );
    let (screen, game, notes) = (back.screen.clone(), back.game.clone(), back.notes.clone());
    let second = back.second.clone();
    back.find(&[&second, &screen, &game, &notes]);
    let started = back.started();
    let sources: Vec<_> = started.iter().map(|share| share.source.clone()).collect();
    assert_eq!(sources, [screen, game.clone(), notes]);
    // Each takes its sound from where it did.
    let sound: Vec<_> = started.iter().map(|share| share.audio.clone()).collect();
    assert_eq!(
        sound,
        [None, Some(output("headset")), Some(output("speakers"))]
    );
    for share in &started {
        assert_eq!(share.quality, Back::quality());
        assert_eq!(share.access, streaming::publishing::Access::Private);
    }
    assert_eq!(back.app.ui.shared_games, [game.kind]);
    assert!(!back.waits() && back.told().is_none());
    assert!(
        back.app.share_defaults == Default::default(),
        "the next one's own stay"
    );
}

#[test]
fn a_screen_that_is_gone_after_an_update_is_said_and_never_replaced() {
    let mut back = Back::with(&[(0, None)]);
    let (screen, second) = (back.screen.clone(), back.second.clone());
    back.find(&[&second]);
    assert!(back.started().is_empty() && !back.waits());
    assert!(back.told().unwrap().contains("screen"));

    // Another monitor has its place in the list, and its name.
    let mut back = Back::with(&[(0, None), (1, None)]);
    back.app.monitor = |place| Some(format!("monitor {}", place + 1));
    back.find(&[&screen]);
    assert!(back.started().is_empty() && !back.waits());

    // The notice about one outlasts another one going live.
    let mut back = Back::with(&[(0, None), (1, None)]);
    back.find(&[&screen]);
    assert_eq!(back.started().len(), 1);
    let live = client::Event::Recovered(Source::StreamPublish);
    let _ = back.app.update(Message::Backend(back.id, live));
    assert!(back.told().unwrap().contains("screen"));
}

#[test]
fn a_minimized_window_is_waited_for_after_an_update_and_a_closed_one_is_not() {
    let mut back = Back::with(&[(7, None)]);
    let game = back.game.clone();
    back.find(&[]);
    assert!(back.told().unwrap().contains("minimized") && back.waits());
    // While it is hidden nothing is listed, which would cost more than asking for it.
    assert!(!back.looks(NOW) && !back.looks(RESHARE_LOOK));
    back.app.window_state = |_| streaming::WindowState::Shown;
    assert!(!back.looks(NOW), "a moment after the last look");
    assert!(back.looks(RESHARE_LOOK));
    // Said once, however often it is looked for.
    back.find(&[]);
    assert_eq!(back.app.alerts.visible()[0].reports, 1);
    back.find(&[&game]);
    assert_eq!(back.started().len(), 1);
    assert!(back.told().is_none() && !back.waits());

    // Closed, in the meantime or from the start, it can't come back.
    for waited in [false, true] {
        let mut back = Back::with(&[(7, None)]);
        if waited {
            back.find(&[]);
        }
        back.app.window_state = |_| streaming::WindowState::Closed;
        assert!(back.looks(RESHARE_LOOK));
        back.find(&[]);
        assert!(back.told().unwrap().contains("closed") && !back.waits());
    }

    // What is said of one that can't come back stays as the other one does, or doesn't.
    for (returns, closed) in [(true, false), (false, false), (false, true)] {
        let mut back = Back::with(&[(0, None), (7, None)]);
        back.find(&[]);
        assert!(back.told().unwrap().contains("screen"));
        assert!(back.told().unwrap().contains("minimized"));
        if closed {
            back.app.window_state = |_| streaming::WindowState::Closed;
            back.find(&[]);
            assert!(back.told().unwrap().contains("closed"));
        } else if returns {
            back.find(&[&game]);
            assert_eq!(back.started().len(), 1);
        } else {
            back.session().reshare.as_mut().unwrap().until = SystemTime::now();
            assert!(!back.looks(NOW));
            assert!(back.told().unwrap().contains("didn't come back"));
        }
        assert!(back.told().unwrap().contains("screen") && !back.waits());
        assert!(!back.told().unwrap().contains("minimized"));
    }

    // Too late, it is given up on, and what was promised isn't any more.
    let mut back = Back::with(&[(7, None)]);
    back.find(&[]);
    back.app.window_state = |_| streaming::WindowState::Shown;
    assert!(back.looks(RESHARE_LOOK));
    back.session().reshare.as_mut().unwrap().until = SystemTime::now();
    back.find(&[&game]);
    assert!(back.started().is_empty(), "the list came too late");
    assert!(!back.looks(NOW) && !back.waits());
    assert!(back.told().unwrap().contains("didn't come back"));
    assert!(back.started().is_empty());

    // The two minutes run from the restart, not from when the app is open again.
    let saved = resume::Server {
        channel: Some(4),
        shares: vec![resume::Share {
            source: game.clone(),
            monitor: None,
            access: streaming::publishing::Access::Public,
            quality: Back::quality(),
            sound: None,
            game: true,
        }],
        ..resume::Server::default()
    };
    back.session().reshare = Reshare::new(&saved, SystemTime::now() - RESHARE_WAIT);
    assert!(!back.looks(NOW) && !back.waits());
}

fn dropped_while_sharing(on: bool) -> Back {
    let mut back = Back::in_the_lobby(&[]);
    back.enter(4);
    back.app.share_after_update = on;
    drops_while_sharing(&mut back);
    back
}

/// The connection drops while the screen and a game are shared, and each share ends with it.
fn drops_while_sharing(back: &mut Back) {
    let tell = |back: &mut Back, event| {
        let _ = back.app.update(Message::Backend(back.id, event));
    };
    let share = |key, source: &streaming::publishing::ShareSource, lost: bool| {
        client::Event::Streaming(streaming::Event::Publishing(
            streaming::publishing::Status {
                key,
                active: !lost,
                live: !lost,
                lost,
                source: source.name.clone(),
                kind: Some(source.kind.clone()),
                quality: Back::quality(),
                // The screen's sound was switched off, which it stays.
                output: Some(output(if key == 2 { "headset" } else { "speakers" })),
                system_audio: key == 2,
                stop: (!lost).then(streaming::ended_share),
                ..Default::default()
            },
        ))
    };
    let (screen, game) = (back.screen.clone(), back.game.clone());
    for lost in [false, true] {
        if lost {
            tell(back, client::Event::Streaming(streaming::Event::Lost));
        }
        tell(back, share(1, &screen, lost));
        tell(back, share(2, &game, lost));
    }
    tell(back, client::Event::Status(client::CONNECTION_LOST.into()));
}

#[test]
fn what_a_lost_connection_ended_goes_live_again_once_it_is_back() {
    let mut back = dropped_while_sharing(true);
    assert!(back.waits() && back.told().is_none());
    assert!(!back.looks(NOW), "nothing goes on air without a server");
    // Back in the lobby first, as when the server puts you there, and then moved.
    back.session().connected = true;
    back.enter(1);
    assert!(!back.looks(NOW) && back.waits());
    back.enter(4);
    assert!(back.looks(NOW));
    let (screen, game) = (back.screen.clone(), back.game.clone());
    back.find(&[&screen, &game]);
    let started = back.started();
    let sources: Vec<_> = started.iter().map(|share| share.source.clone()).collect();
    assert_eq!(sources, [screen, game]);
    assert_eq!(started[0].quality, Back::quality());
    let sound: Vec<_> = started.iter().map(|share| share.audio.clone()).collect();
    assert_eq!(sound, [None, Some(output("headset"))]);
    assert!(!back.waits() && back.told().is_none());

    // The network goes once more right after, and again while the sources are being listed.
    drops_while_sharing(&mut back);
    assert!(back.waits() && !back.looks(NOW));
    back.session().connected = true;
    back.enter(4);
    assert!(back.looks(NOW));
    let _ = back.app.update(Message::Backend(
        back.id,
        client::Event::Status(client::CONNECTION_LOST.into()),
    ));
    let (screen, game) = (back.screen.clone(), back.game.clone());
    back.find(&[&screen, &game]);
    assert!(back.started().is_empty() && back.waits());
    back.session().connected = true;
    back.enter(4);
    assert!(back.looks(NOW));
    back.find(&[&screen, &game]);
    assert_eq!(back.started().len(), 2);
    assert!(!back.waits() && back.told().is_none());

    // Gone for too long, you are told: nothing else says that nobody sees you any more.
    let mut back = dropped_while_sharing(true);
    back.session().reshare.as_mut().unwrap().until = SystemTime::now();
    assert!(!back.looks(NOW) && !back.waits());
    assert!(back.told().unwrap().contains("connection dropped"));

    // A drop while a window is still waited for keeps waiting for it.
    let mut back = dropped_while_sharing(true);
    back.session().connected = true;
    back.enter(4);
    let screen = back.screen.clone();
    back.find(&[&screen]);
    assert_eq!(back.started().len(), 1);
    assert!(
        back.told()
            .unwrap()
            .contains("before the connection dropped")
    );
    let _ = back.app.update(Message::Backend(
        back.id,
        client::Event::Status(client::CONNECTION_LOST.into()),
    ));
    assert!(back.waits());

    // Not wanted, it only says so.
    let mut back = dropped_while_sharing(false);
    assert!(!back.waits());
    assert!(back.told().unwrap().contains("Share again"));
}

#[test]
fn what_you_do_yourself_ends_sharing_again_after_an_update() {
    // Each while a window is waited for, and while the sources are being listed.
    type End = fn(&mut Back);
    let ends: [(&str, End); 5] = [
        ("another channel", |back| back.enter(1)),
        ("the setting", |back| {
            let _ = back.app.update(Message::ShareAfterUpdate(false));
        }),
        ("the setting, synced from another computer", |back| {
            let mut saved = back.app.edited_settings();
            saved.share_after_update = false;
            back.app.apply_settings(saved);
        }),
        ("a share stopped", |back| {
            back.app.activate(Some(back.id));
            let _ = back.app.update(Message::StopSharing(Some(1)));
        }),
        ("a share of your own", |back| {
            back.app.activate(Some(back.id));
            let screen = back.screen.clone();
            let public = streaming::publishing::Access::Public;
            let _ = back.app.start_share(screen, public, false);
            let own = std::iter::from_fn(|| back.commands.try_recv().ok())
                .any(|command| matches!(command, client::Command::StartSharing(_)));
            assert!(own);
        }),
    ];
    for (what, end) in ends {
        for listing in [false, true] {
            let mut back = Back::with(&[(7, None)]);
            let game = back.game.clone();
            back.find(&[]);
            back.app.window_state = |_| streaming::WindowState::Shown;
            if listing {
                assert!(back.looks(RESHARE_LOOK));
            }
            assert!(back.waits() && back.told().is_some());
            end(&mut back);
            assert!(!back.waits() && back.told().is_none(), "{what}");
            assert!(!back.looks(RESHARE_LOOK), "{what}");
            if listing {
                back.find(&[&game]);
            }
            assert!(back.started().is_empty() && !back.waits(), "{what}");
        }
    }
    // A connection that drops for a moment doesn't.
    let mut back = Back::with(&[(0, None)]);
    let screen = back.screen.clone();
    assert!(back.looks(NOW));
    back.session().connected = false;
    back.find(&[&screen]);
    assert!(back.started().is_empty() && back.waits());
    // Back again, the server says little by little where you are.
    back.session().connected = true;
    let nowhere = client::Event::State(client::Snapshot::default());
    let _ = back.app.update(Message::Backend(back.id, nowhere.clone()));
    assert!(back.waits() && !back.looks(NOW));
    back.enter(4);
    assert!(back.looks(NOW));
    back.find(&[&screen]);
    assert_eq!(back.started().len(), 1);
    // Unless it puts you in another channel.
    let mut back = Back::with(&[(0, None)]);
    let _ = back.app.update(Message::Backend(back.id, nowhere));
    back.enter(1);
    assert!(!back.waits());
}

#[test]
fn a_share_without_its_output_after_an_update_goes_on_silent_and_says_so() {
    let mut back = Back::with(&[(0, Some("headset"))]);
    // Another one by the same name isn't it.
    back.outputs = vec![
        output("speakers"),
        audio::DeviceChoice {
            name: "headset".into(),
            ..output("other")
        },
    ];
    let screen = back.screen.clone();
    back.find(&[&screen]);
    assert_eq!(back.started()[0].audio, None, "never another one's");
    let told = back.notice(Source::StreamAudio).unwrap();
    assert!(told.contains("without sound"));
}

#[test]
fn while_a_lost_connection_is_made_again_stop_calls_the_share_off() {
    let mut back = dropped_while_sharing(true);
    assert_eq!(back.session().live_again(), Some(LiveAgain::Connected));
    // Put somewhere else, it waits for you, which it says and can be called off as well.
    back.session().connected = true;
    back.enter(1);
    let elsewhere = back.session().live_again();
    assert!(matches!(elsewhere, Some(LiveAgain::Channel(_))));

    let _ = back.app.update(Message::StayOffAir(back.id));
    assert!(back.session().live_again().is_none() && !back.waits());
    back.session().connected = true;
    back.enter(4);
    assert!(!back.looks(NOW) && back.told().is_none());

    // With the setting off nothing comes back.
    let mut unwanted = dropped_while_sharing(false);
    assert!(unwanted.session().live_again().is_none());
}

#[test]
fn a_window_waited_for_after_a_drop_can_be_called_off_even_with_its_notice_closed() {
    for by_the_notice in [true, false] {
        let mut back = dropped_while_sharing(true);
        back.session().connected = true;
        back.enter(4);
        assert!(back.looks(NOW));
        let screen = back.screen.clone();
        back.find(&[&screen]);
        assert_eq!(back.started().len(), 1, "the screen is there");
        assert_eq!(back.session().live_again(), Some(LiveAgain::Window));
        assert!(back.told().unwrap().contains("minimized"));
        if by_the_notice {
            let notice = back.app.alerts.current().unwrap().id;
            let _ = back.app.update(Message::DismissAlert(notice));
        } else {
            let _ = back.app.update(Message::StayOffAir(back.id));
        }
        assert!(back.session().live_again().is_none() && !back.waits());
        assert!(back.told().is_none());
        back.app.window_state = |_| streaming::WindowState::Shown;
        assert!(!back.looks(RESHARE_LOOK) && back.started().is_empty());
    }
}
