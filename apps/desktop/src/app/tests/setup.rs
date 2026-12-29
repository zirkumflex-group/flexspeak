//! Setup: its steps, what it saves and when, and going through it again.

use super::*;

#[test]
fn setup_passes_over_permissions_with_nothing_to_do_and_keeps_dont_ask_again() {
    let (mut app, root) = setup_fixture("skip-permissions");
    let path = root.join("settings.json");
    assert!(
        app.ui.nickname.focused,
        "the first field takes the keyboard"
    );
    let _ = app.update(Message::DeclineInstall(true));
    app.permissions.status = [
        permissions::Status::Granted,
        permissions::Status::NotRequired,
        permissions::Status::NotRequired,
    ];
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding_error.as_deref(), Some("Enter a nickname."));
    assert!(app.ui.nickname.focused, "where it is missing");
    let _ = app.update(Message::Nickname("Al".into()));
    assert!(app.onboarding_error.is_none(), "typing clears it");
    let _ = app.update(Message::SetupNext);
    assert!(app.onboarding_error.is_some(), "too short");
    let _ = app.update(Message::Nickname("Alex".into()));
    let _ = app.update(Message::Address("voice example".into()));
    let _ = app.update(Message::SetupNext);
    assert!(app.onboarding_error.is_some(), "no address has a space");
    assert!(app.ui.address.focused && !app.ui.nickname.focused);
    assert_eq!(app.onboarding, Some(onboarding::Step::Start));
    let _ = app.update(Message::Address(
        "ts3server://Voice.Example?port=9987".into(),
    ));
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(onboarding::Step::Audio));
    assert_eq!(app.address, "voice.example");
    let _ = app.update(Message::SetupBack);
    assert_eq!(app.onboarding, Some(onboarding::Step::Start));
    assert!(!path.exists(), "nothing is saved before setup ends");
    assert!(
        app.edited_settings().skip_install_prompt,
        "\"Don't ask again\" reaches the first save"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn first_run_only_saves_at_its_end_and_restores_devices_without_connecting() {
    let (mut app, root) = setup_fixture("complete");
    let path = root.join("settings.json");
    assert_eq!(app.onboarding, Some(onboarding::Step::Start));
    assert!(app.nickname.is_empty() && app.address.is_empty() && !path.exists());
    // Someone new sounds good to others, and hears everyone at one level.
    let first = audio_processing::Settings::first_run();
    assert_eq!(first.suppression(), audio_processing::Suppression::Strong);
    assert_eq!(app.audio_processing, first);
    assert_eq!(
        app.transmission.mode == transmission::Mode::VoiceActivation,
        audio_processing::AVAILABLE
    );
    assert!(app.even_out_voices && app.listening.even_out.load(Ordering::Relaxed));
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(onboarding::Step::Start));
    assert!(app.onboarding_error.is_some());
    let _ = app.update(Message::Nickname("Alex".into()));
    let _ = app.update(Message::Address(" voice.example:9987 ".into()));
    let _ = app.update(Message::Password("temporary-test-password".into()));
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(onboarding::Step::Permissions));
    // Permission decisions are made by the OS; denied/deferred access never becomes a fake grant.
    app.permissions.pending = Some(permissions::Kind::Microphone);
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(onboarding::Step::Permissions));
    let _ = app.update(Message::PermissionDone(
        permissions::Kind::Microphone,
        Ok("Access denied".into()),
    ));
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(onboarding::Step::Audio));
    let _ = app.update(Message::Input(Some(app.devices.inputs[1].clone())));
    let _ = app.update(Message::AudioProcessing(
        first.with_suppression(audio_processing::Suppression::Off),
    ));
    let (sender, _) = mpsc::channel(4);
    live(&mut app, sender);
    app.loopback = true;
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(onboarding::Step::Audio));
    app.sessions.clear();
    app.active = None;
    app.loopback = false;
    assert!(!path.exists());
    app.keybind_draft.toggle_mute = "F8".into();
    app.keybind_draft.toggle_deafen = "F9".into();
    let _ = app.update(Message::SetupNext);
    assert!(app.onboarding.is_none() && app.server().session.is_none());
    assert_eq!(app.password, "temporary-test-password");
    let saved = settings::load(&path).unwrap().unwrap();
    assert_eq!(saved.nickname, "Alex");
    assert_eq!(saved.servers, [settings::Server::new("voice.example")]);
    assert_eq!(
        app.server_passwords
            .get("voice.example")
            .map(String::as_str),
        Some("temporary-test-password"),
        "the setup password is remembered for the session"
    );
    assert_eq!(saved.input_device_id.as_deref(), Some("mic-b"));
    assert_eq!(saved.output_device_id, None, "nobody chose one");
    assert_eq!(
        saved.audio_processing.suppression(),
        audio_processing::Suppression::Off
    );
    assert_eq!(
        saved.audio_processing.automatic_gain,
        audio_processing::AVAILABLE
    );
    assert_eq!(saved.transmission, transmission::Settings::first_run());
    assert!(saved.even_out_voices);
    assert_eq!(saved.keybinds.toggle_mute, "F8");
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("temporary-test-password")
    );
    let mut restarted = App::with_devices(app.devices.clone(), None);
    restarted.load_settings(path);
    assert!(restarted.onboarding.is_none());
    assert_eq!(restarted.input.as_ref().unwrap().id, "mic-b");
    assert_eq!(restarted.output, None, "the system's default");
    assert!(restarted.password.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

/// With a backend, setup ends with the account step: setup is saved on the way in, the
/// sign-in starts there, and skipping it only closes setup.
#[test]
fn setup_ends_with_an_account_step_that_saves_first_and_can_be_skipped() {
    let (mut app, root) = setup_fixture("account-step");
    app.monster
        .set_server(Some("https://collection.example".into()));
    app.nickname = "Alex".into();
    app.address = "voice.example".into();
    app.onboarding = Some(onboarding::Step::Audio);
    app.keybind_draft = shortcuts::Keybinds {
        toggle_mute: "F8".into(),
        toggle_deafen: "F9".into(),
        ..shortcuts::Keybinds::default()
    };
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(onboarding::Step::Account));
    let saved = settings::load(&root.join("settings.json"))
        .unwrap()
        .unwrap();
    assert_eq!(saved.nickname, "Alex", "saved before the account step");
    assert_eq!(app.monster.gate, Some(monster::Gate::Email));
    // Back and forth keeps it working.
    let _ = app.update(Message::SetupBack);
    assert_eq!(app.onboarding, Some(onboarding::Step::Audio));
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(onboarding::Step::Account));
    // Skip.
    let _ = app.update(Message::SetupNext);
    assert!(app.onboarding.is_none());
    assert_eq!(app.tab, Tab::Home);
    std::fs::remove_dir_all(root).unwrap();
}

/// Signed in on the account step, Finish Setup closes setup the same way.
#[test]
fn signing_in_on_the_account_step_then_finishing_closes_setup() {
    let (mut app, root) = setup_fixture("account-signed-in");
    app.monster
        .set_server(Some("https://collection.example".into()));
    app.nickname = "Alex".into();
    app.address = "voice.example".into();
    app.onboarding = Some(onboarding::Step::Audio);
    app.keybind_draft = shortcuts::Keybinds {
        toggle_mute: "F8".into(),
        toggle_deafen: "F9".into(),
        ..shortcuts::Keybinds::default()
    };
    let _ = app.update(Message::SetupNext);
    app.monster.session = Some("s1".into());
    app.monster.gate = None;
    let _ = app.update(Message::SetupNext);
    assert!(app.onboarding.is_none());
    std::fs::remove_dir_all(root).unwrap();
}

/// An account with other settings asks which to keep on the step you signed in on, and a
/// step back and on again brings nothing of this computer's back.
#[test]
fn the_account_step_asks_which_settings_to_keep() {
    use settings_sync::{Answer, Choice, Effect};
    let (mut app, root) = setup_fixture("account-sync");
    app.monster
        .set_server(Some("https://collection.example".into()));
    app.monster.session = Some("s1".into());
    app.monster.session_read = true;
    app.nickname = "Alex".into();
    app.address = "voice.example".into();
    app.teamspeak.taken = Some(bookmarked(&["three.example"]));
    app.onboarding = Some(onboarding::Step::Audio);
    app.keybind_draft = shortcuts::Keybinds {
        toggle_mute: "F8".into(),
        toggle_deafen: "F9".into(),
        ..shortcuts::Keybinds::default()
    };
    let _ = app.update(Message::UsageTick);
    assert_eq!(app.settings_sync_sent, [], "setup isn't saved yet");
    let _ = app.update(Message::SetupNext);
    assert_eq!(app.onboarding, Some(onboarding::Step::Account));
    let _ = app.update(Message::UsageTick);
    assert_eq!(app.settings_sync_sent, [Effect::Fetch]);

    let theirs = settings::Settings {
        nickname: "Sam".into(),
        servers: ["one.example", "two.example"]
            .map(settings::Server::new)
            .into(),
        ..settings::Settings::default()
    };
    let copy = backend_api::SyncedSettings {
        version: 6,
        updated_at: 5,
        data: serde_json::to_value(settings::Synced::from_settings(&theirs)).unwrap(),
    };
    let generation = app.settings_sync.generation();
    let answer = Answer::Fetched(generation, Ok(Some(copy)));
    let _ = app.update(Message::SettingsSyncAnswer(answer));
    assert!(app.settings_sync.choice.is_some());
    assert_eq!(app.nickname, "Alex", "nothing changes before the choice");

    let _ = app.update(Message::SettingsSyncChoice(Choice::Account));
    assert_eq!(app.onboarding, Some(onboarding::Step::Account));
    let _ = app.update(Message::SetupBack);
    let _ = app.update(Message::SetupNext);
    let _ = app.update(Message::SetupNext);
    assert!(app.onboarding.is_none());
    let saved = settings::load(&root.join("settings.json"))
        .unwrap()
        .unwrap();
    assert_eq!(saved.nickname, "Sam");
    let addresses = saved.servers.iter().map(|server| server.address.as_str());
    assert_eq!(
        addresses.collect::<Vec<_>>(),
        ["one.example", "two.example"]
    );
    assert_eq!(saved.settings_sync_version, 6);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn interrupted_setup_restarts_and_bad_hotkeys_or_failed_writes_do_not_finish_it() {
    let (mut app, root) = setup_fixture("incomplete");
    let _ = app.update(Message::Nickname("Draft".into()));
    let _ = app.update(Message::SetupNext);
    assert!(!root.exists());
    let mut restarted = App::with_devices(app.devices.clone(), None);
    restarted.load_settings(root.join("settings.json"));
    assert_eq!(restarted.onboarding, Some(onboarding::Step::Start));
    assert!(restarted.nickname.is_empty());
    app.address = "voice.example".into();
    app.onboarding = Some(onboarding::Step::Audio);
    app.keybind_draft.toggle_deafen = app.keybind_draft.toggle_mute.clone();
    let _ = app.update(Message::SetupNext);
    assert!(app.onboarding.is_some() && !root.exists());
    app.keybind_draft = shortcuts::Keybinds {
        toggle_mute: "F8".into(),
        toggle_deafen: "F9".into(),
        ..shortcuts::Keybinds::default()
    };
    std::fs::write(&root, "not a directory").unwrap();
    let _ = app.update(Message::SetupNext);
    assert!(app.onboarding.is_some() && app.saved.is_none());
    assert_eq!(
        app.keybinds, app.keybind_draft,
        "The UI must describe the applied shortcuts even if saving fails"
    );
    std::fs::remove_file(root).unwrap();
}

#[test]
fn setup_runs_again_over_saved_settings_and_cancel_restores_them() {
    let (mut app, root) = saved_fixture("redo");
    let _ = app.update(Message::RedoSetup);
    assert_eq!(app.onboarding, Some(onboarding::Step::Start));
    assert_eq!(app.nickname, "Alex", "Setup starts from what was saved");
    assert_eq!(app.address, "", "The field is for one more server");
    assert_eq!(app.setup_servers(), app.servers);
    let _ = app.update(Message::Nickname("Blake".into()));
    let _ = app.update(Message::CancelSetup);
    assert!(app.onboarding.is_none());
    assert_eq!(app.nickname, "Alex");
    let _ = app.update(Message::RedoSetup);
    let _ = app.update(Message::Nickname("Blake".into()));
    let _ = app.update(Message::Address("two.example".into()));
    for _ in 0..3 {
        let _ = app.update(Message::SetupNext);
    }
    assert!(app.onboarding.is_none() && !app.redoing_setup);
    let saved = settings::load(&root.join("settings.json"))
        .unwrap()
        .unwrap();
    assert_eq!(saved.nickname, "Blake");
    assert_eq!(
        saved
            .servers
            .iter()
            .map(|server| server.address.as_str())
            .collect::<Vec<_>>(),
        ["two.example", "one.example"],
        "A new address joins the list instead of replacing it"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_install_offer_can_be_declined_for_good() {
    let (mut app, root) = saved_fixture("install");
    app.install_offer = Some(install::Offer {
        from: "/tmp/Flexspeak.exe".into(),
        to: "/tmp/installed/Flexspeak.exe".into(),
    });
    app.install_prompt = true;
    let _ = app.update(Message::DeclineInstall(false));
    assert!(!app.install_prompt);
    assert!(!app.saved.as_ref().unwrap().skip_install_prompt);
    app.install_prompt = true;
    let _ = app.update(Message::DeclineInstall(true));
    let saved = settings::load(&root.join("settings.json"))
        .unwrap()
        .unwrap();
    assert!(saved.skip_install_prompt);
    // What went wrong is on a card, which the dialog would cover.
    app.install_prompt = true;
    app.installing = true;
    let failed = updater::Stopped::Failed("Disk full".into());
    let _ = app.update(Message::Installed(Err(failed)));
    assert!(!app.installing && !app.install_prompt);
    assert_eq!(app.alerts.current().unwrap().source, Source::Install);
    // In place but not opened, there is nothing to install any more, only to quit.
    app.alerts.begin(Source::Install);
    app.installing = true;
    let _ = app.update(Message::Installed(Err(updater::Stopped::NotReopened)));
    assert!(!app.installing && app.install_offer.is_none());
    assert_eq!(app.alerts.current().unwrap().source, Source::Installed);
    let _ = std::fs::remove_dir_all(root);
}
