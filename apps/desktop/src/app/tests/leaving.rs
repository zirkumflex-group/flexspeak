//! Closing the window, quitting and disconnecting: what is asked first, and what goes on.

use super::*;

#[test]
fn leaving_a_server_you_share_on_asks_about_that_one() {
    let (mut app, (first, _a), (second, _b)) = two_servers();
    streaming(
        &mut app,
        second,
        streaming::Event::Publishing(streaming::publishing::Status {
            key: 1,
            active: true,
            ..Default::default()
        }),
    );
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
    assert!(stopping(&app, first), "not live there, so at once");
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
    // So does the tray's Disconnect, unlike the button right beside mute and deafen.
    let (mut app, mut commands) = session_fixture();
    share_running(&mut app);
    let _ = app.update(Message::Stop);
    assert!(app.disconnect_prompt.is_some() && !app.server().stopping);
    let _ = app.update(Message::TrayDisconnect);
    assert!(app.disconnect_prompt.is_none() && app.server().stopping);
    assert!(matches!(commands.try_recv(), Ok(client::Command::Stop)));
}

/// A download goes on without any server, but not without Flexspeak.
#[test]
fn quitting_asks_while_a_file_is_being_downloaded() {
    let download = |state| chat_preview::Download {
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
fn disconnect_asks_first_only_while_sharing() {
    let (mut app, mut commands) = session_fixture();
    share_running(&mut app);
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
