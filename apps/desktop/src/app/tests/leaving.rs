//! Closing the window, quitting and disconnecting: what is asked first, and what goes on.

use super::*;

#[test]
fn leaving_a_server_you_send_files_to_asks_about_that_one() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    let source = chat_files::Source::Bytes(Arc::from([0; 4]));
    let files = &mut app.session_mut(second).unwrap().files;
    let clip = files.add(chat::Scope::Channel, 1, source, "clip.mp4".into(), 4);
    assert!(clip.is_ok());
    let stopping = |app: &App, id| app.session(id).is_none_or(|session| session.stopping);
    let _ = app.update(Message::StopServer(second));
    assert_eq!(app.disconnect_prompt, Some(second));
    assert!(!stopping(&app, second));
    // Thrown out meanwhile, there is nothing left to ask, and the other isn't left instead.
    let _ = app.update(Message::Backend(second, client::Event::Stopped(None)));
    assert_eq!(app.disconnect_prompt, None);
    let _ = app.update(Message::ConfirmDisconnect(true));
    assert!(!stopping(&app, first));
    let _ = app.update(Message::StopServer(first));
    assert!(stopping(&app, first), "nothing is sent there, so at once");
}

#[test]
fn disconnecting_activates_another_server_or_returns_home() {
    let (mut app, (first, mut first_commands), (second, _b)) = two_servers();
    let _ = app.update(Message::Stop);
    assert!(matches!(
        first_commands.try_recv(),
        Ok(client::Command::Stop)
    ));
    assert_eq!(
        app.active,
        Some(second),
        "the other server takes over at once"
    );
    assert!(
        app.rail_sessions().all(|session| session.id != first),
        "one being disconnected leaves the rail"
    );
    let _ = app.update(Message::Backend(first, client::Event::Stopped(None)));
    let _ = app.update(Message::Stop);
    assert_eq!(
        app.active,
        Some(second),
        "the last one stays on screen as it stops"
    );
    let _ = app.update(Message::Backend(second, client::Event::Stopped(None)));
    assert_eq!(app.active, None);
    assert!(app.idle());
    assert_eq!(app.server().status, "Disconnected");
}

#[test]
fn quitting_waits_for_every_server_to_stop() {
    let (mut app, (first, mut a), (second, mut b)) = two_servers();
    assert!(matches!(app.update(Message::Quit), Task::None));
    assert!(matches!(a.try_recv(), Ok(client::Command::Stop)));
    assert!(matches!(b.try_recv(), Ok(client::Command::Stop)));
    assert!(matches!(
        app.update(Message::Backend(first, client::Event::Stopped(None))),
        Task::None
    ));
    assert!(matches!(
        app.update(Message::Backend(second, client::Event::Stopped(None))),
        Task::Exit
    ));
}

/// Set to ask each time.
#[test]
fn closing_while_connected_can_ask_and_can_hide_and_stay() {
    let (mut app, mut commands) = session_fixture();
    app.saved = Some(settings::Settings {
        close_button: settings::CloseButton::Ask,
        ..Default::default()
    });
    let _ = app.update(Message::Close);
    assert!(app.close_prompt);
    assert!(commands.try_recv().is_err(), "Nothing ends while it asks");
    let _ = app.update(Message::CloseChoice(None));
    assert!(!app.close_prompt && !app.closing);
    let _ = app.update(Message::Close);
    let _ = app.update(Message::CloseChoice(Some(
        settings::CloseButton::HideToTray,
    )));
    assert!(!app.close_prompt && !app.closing && !app.window_focused);
    assert!(commands.try_recv().is_err(), "Still connected");
    let _ = app.update(Message::WindowFocus(true));
    assert!(!app.window_hidden);
    let _ = app.update(Message::Close);
    let _ = app.update(Message::CloseChoice(Some(settings::CloseButton::Quit)));
    assert!(app.closing);
    assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
    let mut idle = App::with_devices(audio::Devices::default(), None);
    assert!(matches!(idle.update(Message::Close), Task::Exit));
}

#[test]
fn closing_just_closes_also_while_you_talk_and_share() {
    for message in [Message::Close, Message::TrayQuit] {
        for sharing in [false, true] {
            let (mut app, mut commands) = session_fixture();
            if sharing {
                share_running(&mut app);
            }
            let _ = app.update(message.clone());
            assert!(app.closing && !app.close_prompt);
            assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
        }
    }
    // So does Disconnect, from the window and the tray.
    for message in [Message::Stop, Message::TrayDisconnect] {
        let (mut app, mut commands) = session_fixture();
        share_running(&mut app);
        let _ = app.update(message);
        assert!(app.disconnect_prompt.is_none() && app.server().stopping);
        assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
    }
}

/// An update's restart ends a file on its way like quitting does, so it asks as well, before
/// anything is installed.
#[test]
fn a_restart_to_update_asks_only_while_files_are_on_their_way() {
    let ready = |app: &mut App| {
        app.updater = updater::Updater::new(None, Ok(updater::Package::MacApp), true);
        app.updater.phase = updater::Phase::Ready;
        app.updater.staged = Some("/tmp/Flexspeak.app".into());
    };
    let restart = || Message::Updater(updater::Event::Restart);
    let (mut app, _commands) = session_fixture();
    share_running(&mut app);
    ready(&mut app);
    let _ = app.update(restart());
    assert!(!app.close_prompt);
    assert_eq!(app.updater.phase, updater::Phase::Installing);

    let (mut app, _commands) = session_fixture();
    ready(&mut app);
    let running = chat_preview::Download {
        shared: None,
        name: "clip.mp4".into(),
        path: None,
        got: 1,
        total: 4,
        state: chat_preview::Saving::Running(Default::default()),
    };
    app.previews.show_download("a", running);
    let _ = app.update(restart());
    assert!(app.close_prompt && app.close_restarts);
    let _ = app.update(Message::CloseChoice(None));
    assert!(!app.close_prompt);
    assert_eq!(
        app.updater.phase,
        updater::Phase::Ready,
        "nothing is installed"
    );
    // Closing the window meanwhile asks about quitting.
    let _ = app.update(restart());
    let _ = app.update(Message::Close);
    assert!(app.close_prompt && !app.close_restarts);
    let _ = app.update(restart());
    let _ = app.update(Message::RestartAnyway);
    assert!(!app.close_prompt);
    assert_eq!(app.updater.phase, updater::Phase::Installing);
}

/// The question about a restart, with a file on its way and an update in place.
fn asked_to_restart(app: &mut App) {
    app.updater = updater::Updater::new(None, Ok(updater::Package::MacApp), true);
    app.updater.phase = updater::Phase::Ready;
    app.updater.staged = Some("/tmp/Flexspeak.app".into());
    let running = chat_preview::Download {
        shared: None,
        name: "clip.mp4".into(),
        path: None,
        got: 1,
        total: 4,
        state: chat_preview::Saving::Running(Default::default()),
    };
    app.previews.show_download("a", running);
    let _ = app.update(Message::Updater(updater::Event::Restart));
    assert!(app.close_prompt && app.close_restarts);
}

/// Restart was pressed, and only the files held it up: without them and any server it goes on.
#[test]
fn a_restart_that_waited_for_files_goes_on_once_nothing_is_left() {
    let (mut app, _commands) = session_fixture();
    asked_to_restart(&mut app);
    let _ = app.update(Message::Stop);
    assert!(app.close_prompt, "the file is still on its way");
    app.previews = chat_preview::Previews::new(true);
    let _ = app.update(Message::UsageTick);
    assert!(!app.close_prompt);
    assert_eq!(app.updater.phase, updater::Phase::Installing);

    // Cancelled, nothing restarts later.
    let (mut app, _commands) = session_fixture();
    asked_to_restart(&mut app);
    let _ = app.update(Message::CloseChoice(None));
    app.previews = chat_preview::Previews::new(true);
    let _ = app.update(Message::Stop);
    assert_eq!(app.updater.phase, updater::Phase::Ready);
}

/// The update it asked about was superseded: Restart Anyway would do nothing.
#[test]
fn the_restart_question_goes_when_a_newer_release_is_found() {
    let (mut app, _commands) = session_fixture();
    asked_to_restart(&mut app);
    let found = updater::Found {
        release: updater::Release {
            tag: "v0.1.0-build.9999".into(),
            build: updater::Build::parse_tag("v0.1.0-build.9999").unwrap(),
            asset: updater::Asset {
                name: updater::MACOS_DMG.into(),
                url: String::new(),
                size: 1,
                digest: None,
                mirror: None,
            },
            checksums_url: String::new(),
            notes: Default::default(),
        },
        staged: None,
    };
    let checked = updater::Event::Checked(Ok(Some(found)));
    let _ = app.update(Message::Updater(checked));
    assert!(!app.updater.can_restart());
    assert!(!app.close_prompt);
}

/// A download goes on without any server, but not without Flexspeak.
#[test]
fn quitting_asks_while_a_file_is_being_downloaded() {
    let download = |state| chat_preview::Download {
        shared: None,
        name: "clip.mp4".into(),
        path: None,
        got: 1,
        total: 4,
        state,
    };
    let running = || download(chat_preview::Saving::Running(Default::default()));
    for message in [Message::Close, Message::TrayQuit] {
        let mut app = App::with_devices(audio::Devices::default(), None);
        app.previews.show_download("a", running());
        let _ = app.update(message);
        assert!(app.close_prompt && !app.closing);
        let _ = app.update(Message::CloseChoice(None));
        app.previews.stop("a");
        assert!(matches!(app.update(Message::Close), Task::Exit));
    }
    // Leaving a server doesn't stop it, and doesn't take the question about it back.
    let (mut app, _commands) = session_fixture();
    app.previews.show_download("a", running());
    let _ = app.update(Message::Close);
    assert!(app.close_prompt);
    let _ = app.update(Message::TrayDisconnect);
    assert!(app.disconnect_prompt.is_none() && app.server().stopping);
    assert!(app.close_prompt && !app.closing);
    let _ = app.update(Message::CloseChoice(Some(settings::CloseButton::Quit)));
    assert!(app.closing);
    // Hiding the window answers the question as well, so it isn't there when you come back.
    let (mut app, _commands) = session_fixture();
    app.saved = Some(settings::Settings {
        close_button: settings::CloseButton::HideToTray,
        ..Default::default()
    });
    app.previews.show_download("a", running());
    let _ = app.update(Message::TrayQuit);
    assert!(app.close_prompt);
    let _ = app.update(Message::Close);
    assert!(!app.close_prompt && !app.closing && !app.window_focused);
    // One that is over is nothing to wait for.
    let (mut app, _commands) = session_fixture();
    app.previews
        .show_download("a", download(chat_preview::Saving::Done));
    let _ = app.update(Message::Close);
    assert!(app.closing && !app.close_prompt);
}

#[test]
fn the_question_goes_with_the_last_server() {
    let (mut app, _commands) = session_fixture();
    app.saved = Some(settings::Settings {
        close_button: settings::CloseButton::Ask,
        ..Default::default()
    });
    let id = app.active.unwrap();
    let _ = app.update(Message::Close);
    assert!(app.close_prompt);
    let _ = app.update(Message::Backend(id, client::Event::Stopped(None)));
    assert!(app.sessions.is_empty() && !app.close_prompt && !app.closing);
}

#[test]
fn disconnect_waits_for_the_answer() {
    let (mut app, mut commands) = session_fixture();
    let source = chat_files::Source::Bytes(Arc::from([0; 4]));
    let files = &mut app.server_mut().files;
    let clip = files.add(chat::Scope::Channel, 1, source, "clip.mp4".into(), 4);
    assert!(clip.is_ok());
    let _ = app.update(Message::Stop);
    assert!(app.disconnect_prompt.is_some());
    assert!(commands.try_recv().is_err());
    let _ = app.update(Message::ConfirmDisconnect(false));
    assert!(app.disconnect_prompt.is_none() && !app.server().stopping);
    let _ = app.update(Message::Stop);
    let _ = app.update(Message::ConfirmDisconnect(true));
    assert!(app.server().stopping);
    let (mut app, mut commands) = session_fixture();
    let _ = app.update(Message::Stop);
    assert!(app.disconnect_prompt.is_none() && app.server().stopping);
    assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
}
