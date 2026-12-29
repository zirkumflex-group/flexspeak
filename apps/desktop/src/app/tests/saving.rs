//! What is saved as it changes, what a restart brings back, and a settings file that is damaged.

use super::*;

#[test]
fn a_damaged_file_says_so_and_starting_over_keeps_it() {
    let (_, root) = saved_fixture("damaged");
    let path = root.join("settings.json");
    std::fs::write(&path, "{\n\"nickname\": }").unwrap();
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.load_settings(path.clone());
    assert!(app.onboarding.is_none() && app.saved.is_none());
    assert_eq!(app.settings_page, Some(SettingsPage::General));
    let shown = app.alerts.current().unwrap();
    assert_eq!(shown.source, Source::SettingsLoad);
    assert!(shown.detail.contains("line 2"), "{}", shown.detail);
    // A change says that it won't last, once the first card is closed.
    app.save_preference(|saved| saved.muted_notice = false, "Kept for now");
    assert_eq!(app.alerts.visible().len(), 1);
    let first = shown_id(&app);
    app.alerts.dismiss(first);
    app.save_preference(|saved| saved.muted_notice = false, "Kept for now");
    assert_eq!(app.alerts.current().unwrap().source, Source::SettingsSave);
    assert!(path.exists(), "nothing touches the file by itself");
    let _ = app.update(Message::StartOver);
    assert_eq!(app.onboarding, Some(onboarding::Step::Start));
    assert!(app.settings_damaged.is_none() && app.alerts.current().is_none());
    assert!(!path.exists());
    let kept = std::fs::read_to_string(root.join("settings.damaged.json")).unwrap();
    assert_eq!(kept, "{\n\"nickname\": }");
    let _ = std::fs::remove_dir_all(root);
}

fn shown_id(app: &App) -> u64 {
    app.alerts.current().unwrap().id
}

#[test]
fn themes_added_to_the_file_by_hand_show_at_once_and_survive_the_next_save() {
    let (mut app, root) = saved_fixture("edited");
    let path = root.join("settings.json");
    let writer = Arc::new(settings_writer::Writer::new(settings::save_over));
    app.settings_writer = Some(writer.clone());
    app.save_preference(|saved| saved.muted_notice = false, "Kept for now");
    writer.finish(std::time::Duration::from_secs(30));
    let edit = |themes: &str| {
        let mut file: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        file["custom_themes"] = serde_json::from_str(themes).unwrap();
        std::fs::write(&path, file.to_string()).unwrap();
    };
    let mine = r##"[{"id": "mine", "label": "Mine", "appearance": "dark", "colors": {
            "canvas": "#000", "surface": "#111", "text": "#fff", "accent": "#f0f"}}]"##;
    edit(mine);
    app.take_edits();
    assert!(app.theme_library.find("mine").is_some());
    // Taken over by the next save as well, should that come first.
    edit(&mine.replace("mine", "other"));
    app.save_preference(|saved| saved.muted_notice = true, "Kept for now");
    writer.finish(std::time::Duration::from_secs(30));
    let stored = settings::load(&path).unwrap().unwrap();
    assert_eq!(stored.custom_themes[0]["id"], "other");
    assert!(stored.muted_notice && app.theme_library.find("other").is_some());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_slow_disk_holds_nothing_up_and_one_that_refuses_still_raises_the_alert() {
    let (mut app, root) = saved_fixture("slow-disk");
    let (writer, disk) = settings_writer::tests::slow_disk();
    let mut reports = writer.reports();
    app.settings_writer = Some(writer.clone());
    let rename = |app: &mut App, name: &str| {
        app.save_preference(|saved| saved.nickname = name.into(), "Kept for now");
        app.saved.as_ref().unwrap().nickname.clone()
    };
    let long = std::time::Duration::from_secs(30);
    // Nobody answers the disk yet, so a save that waited for it would hang here.
    assert_eq!(rename(&mut app, "Robin"), "Robin");
    assert_eq!(disk.begun.recv_timeout(long).unwrap(), "Robin");
    assert!(app.alerts.visible().is_empty());
    disk.answer.send(false).unwrap();
    let report = reports.blocking_recv().unwrap();
    let _ = app.update(Message::SettingsWritten(report));
    assert_eq!(app.alerts.visible().len(), 1);
    // The next change is on its way, but nothing has reached the disk yet.
    rename(&mut app, "Kim");
    assert_eq!(app.alerts.visible().len(), 1);
    disk.answer.send(true).unwrap();
    let _ = app.update(Message::SettingsWritten(reports.blocking_recv().unwrap()));
    assert!(app.alerts.visible().is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn corrupt_existing_settings_are_preserved_and_missing_saved_devices_are_not_replaced() {
    let (mut app, root) = setup_fixture("preserve");
    let path = root.join("settings.json");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&path, "{ broken").unwrap();
    app.onboarding = None;
    app.load_settings(path.clone());
    assert!(app.onboarding.is_none());
    assert_eq!(app.settings_page, Some(SettingsPage::General));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ broken");
    app.apply_settings(settings::Settings {
        input_device_id: Some("unplugged-microphone".into()),
        input_device_name: Some("Desk Microphone".into()),
        ..Default::default()
    });
    // Still chosen, so connecting works: the hub stands in for it until it's back.
    assert_eq!(
        app.input,
        Some(audio::DeviceChoice {
            id: "unplugged-microphone".into(),
            name: "Desk Microphone".into(),
        })
    );
    assert_eq!(app.output, None, "never chosen, it is the system's default");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn saved_devices_are_found_by_name_under_a_new_id_and_kept_while_unplugged() {
    let (mut app, root) = setup_fixture("device-names");
    let path = root.join("settings.json");
    std::fs::create_dir_all(&root).unwrap();
    // Saved before names were: ids only, one of them gone for good.
    let saved = settings::Settings {
        input_device_id: Some("mic-b".into()),
        output_device_id: Some("old-speaker-id".into()),
        ..Default::default()
    };
    settings::save(&path, &saved).unwrap();
    app.load_settings(path.clone());
    assert_eq!(app.input.as_ref().unwrap().name, "Microphone B");
    assert_eq!(
        app.output.as_ref().unwrap().name,
        "Your saved headphones or speakers",
        "unplugged and unnamed, it stays chosen"
    );
    let stored = settings::load(&path).unwrap().unwrap();
    assert_eq!(stored.input_device_name.as_deref(), Some("Microphone B"));
    assert_eq!(stored.output_device_id.as_deref(), Some("old-speaker-id"));
    assert_eq!(stored.output_device_name, None, "nothing is made up for it");
    assert!(
        app.input.is_some() && app.output.is_some(),
        "a missing device doesn't stop a session"
    );

    // Windows gave the microphone a new id; its name finds it, and the new id is kept.
    let mut renamed = stored.clone();
    renamed.input_device_id = Some("mic-b-before".into());
    settings::save(&path, &renamed).unwrap();
    let (mut restarted, _) = setup_fixture("device-names-restart");
    restarted.load_settings(path.clone());
    assert_eq!(restarted.input.as_ref().unwrap().id, "mic-b");
    assert_eq!(
        settings::load(&path)
            .unwrap()
            .unwrap()
            .input_device_id
            .as_deref(),
        Some("mic-b")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_log_and_the_chat_open_apart_and_survive_a_restart() {
    let (mut app, root) = setup_fixture("log-chat");
    let path = root.join("settings.json");
    let saved = settings::Settings {
        nickname: "Saved name".into(),
        // From a version whose status bar could be folded.
        footer_hidden: true,
        // And from one whose sidebar could be dragged.
        sidebar_width: Some(280),
        // And from one whose share listed who watches under it.
        share_viewers_open: true,
        ..Default::default()
    };
    settings::save(&path, &saved).unwrap();
    app.load_settings(path.clone());
    assert!(app.chat_options.hidden, "the chat starts folded");
    let _ = app.update(Message::ChatOpen(true));
    let _ = app.update(Message::LogOpen(true));
    assert!(!app.chat_options.hidden && !app.log_pane.collapsed);
    app.chat_height = Some(321);
    let _ = app.update(Message::SaveChatHeight);
    let stored = settings::load(&path).unwrap().unwrap();
    assert!(!stored.chat.hidden && !stored.log_pane.collapsed);
    assert_eq!(stored.chat_height, Some(321));
    assert_eq!(
        stored.nickname, "Saved name",
        "the rest of the file is untouched"
    );
    assert!(stored.footer_hidden, "older versions keep theirs");
    assert_eq!(stored.sidebar_width, Some(280));
    assert!(stored.share_viewers_open);
    let _ = app.update(Message::ChatOpen(false));
    let (mut restarted, _) = setup_fixture("log-chat-restart");
    restarted.load_settings(path.clone());
    assert!(restarted.chat_options.hidden && !restarted.log_pane.collapsed);
    assert_eq!(restarted.chat_height, Some(321));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn automatic_update_downloads_save_at_once_and_survive_a_restart() {
    let (mut app, root) = setup_fixture("auto-update");
    let path = root.join("settings.json");
    settings::save(&path, &settings::Settings::default()).unwrap();
    app.load_settings(path.clone());
    assert!(app.updater.auto_download, "on by default");
    let _ = app.update(Message::Updater(updater::Event::AutoDownload(false)));
    assert!(!app.updater.auto_download);
    let stored = settings::load(&path).unwrap().unwrap();
    assert!(!stored.auto_download_updates);
    assert_eq!(
        stored.nickname, "Flexspeak",
        "the rest of the file is untouched"
    );
    let (mut restarted, _) = setup_fixture("auto-update-restart");
    restarted.load_settings(path.clone());
    assert!(!restarted.updater.auto_download);
    assert!(!restarted.edited_settings().auto_download_updates);
    let _ = restarted.update(Message::Updater(updater::Event::AutoDownload(true)));
    assert!(
        settings::load(&path)
            .unwrap()
            .unwrap()
            .auto_download_updates
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_collection_server_typed_before_it_was_built_in_is_retired() {
    let built_in = "https://collection.zirkumflex.io";
    // A file as older versions wrote it, with the server typed in Settings › WIP.
    let file = |typed: &str| {
        let mut json = serde_json::to_value(settings::Settings::default()).unwrap();
        let fields = json.as_object_mut().unwrap();
        fields.insert("monster_server".into(), typed.into());
        fields.insert("monster_session".into(), "sealed".into());
        fields.insert("settings_sync".into(), false.into());
        fields.insert("settings_sync_version".into(), 5.into());
        json.to_string()
    };
    // The same server, typed with a slash: the session and version still hold.
    let (mut app, root) = setup_fixture("retired-server-same");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("settings.json");
    std::fs::write(&path, file(&format!("{built_in}/"))).unwrap();
    app.monster.set_server(Some(built_in.into()));
    app.load_settings(path.clone());
    let saved = app.saved.clone().unwrap();
    assert_eq!(saved.backend_session.as_deref(), Some("sealed"));
    assert_eq!(app.settings_sync.seen, 5);
    assert_eq!(saved.retired_server, None);
    let edited = app.edited_settings();
    assert_eq!(
        edited.retired_server, saved.retired_server,
        "nothing looks unsaved"
    );
    assert_eq!(edited.retired_settings_sync, saved.retired_settings_sync);
    assert_eq!(edited.backend_session, saved.backend_session);
    // Another server: its session and the version that account saw are dropped.
    let (mut other, other_root) = setup_fixture("retired-server-other");
    std::fs::create_dir_all(&other_root).unwrap();
    let other_path = other_root.join("settings.json");
    std::fs::write(&other_path, file("https://collection.example.com")).unwrap();
    other.monster.set_server(Some(built_in.into()));
    other.load_settings(other_path.clone());
    assert_eq!(other.saved.as_ref().unwrap().backend_session, None);
    assert_eq!(other.settings_sync.seen, 0);
    // The next save leaves the old fields out.
    let _ = other.update(Message::Appearance(settings::Appearance {
        disable_animations: true,
        ..settings::Appearance::default()
    }));
    let text = std::fs::read_to_string(&other_path).unwrap();
    assert!(!text.contains("monster_server"), "{text}");
    assert!(!text.contains("\"settings_sync\""), "{text}");
    assert!(!text.contains("monster_session"), "{text}");
    assert!(!text.contains("backend_session"), "{text}");
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(other_root).unwrap();
}

#[test]
fn appearance_choices_save_alone_and_survive_a_restart() {
    let (mut app, root) = setup_fixture("appearance");
    let path = root.join("settings.json");
    settings::save(&path, &settings::Settings::default()).unwrap();
    app.load_settings(path.clone());
    let chosen = settings::Appearance {
        scheme: settings::ColorScheme::Light,
        light_theme: settings::ThemeName::Ocean,
        dark_theme: settings::ThemeName::Ember,
        disable_animations: true,
        dark_theme_id: Some("catppuccin-mocha".into()),
        ..settings::Appearance::default()
    };
    let _ = app.update(Message::Appearance(chosen.clone()));
    let stored = settings::load(&path).unwrap().unwrap();
    assert_eq!(stored.appearance, chosen);
    assert_eq!(stored.nickname, settings::Settings::default().nickname);
    let (mut restarted, _) = setup_fixture("appearance-restart");
    restarted.load_settings(path);
    assert_eq!(restarted.appearance, chosen);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn settings_save_as_they_change_without_a_save_button() {
    let (mut app, root) = saved_app("save-on-change");
    let _ = app.update(Message::Transmission(transmission::Settings {
        mode: transmission::Mode::PushToTalk,
        ..app.transmission
    }));
    assert_eq!(
        on_disk(&app).transmission.mode,
        transmission::Mode::PushToTalk
    );
    // Sliders wait for Settings to close, or the app to quit, before writing the file.
    let _ = app.update(Message::PlaybackVolume(40));
    let _ = app.update(Message::SoundVolume(30));
    assert_ne!(on_disk(&app).playback_volume_percent, 40);
    let _ = app.update(Message::Close);
    let saved = on_disk(&app);
    assert_eq!(saved.playback_volume_percent, 40);
    assert_eq!(saved.sounds.volume, 30);
    std::fs::remove_dir_all(root).unwrap();
}
