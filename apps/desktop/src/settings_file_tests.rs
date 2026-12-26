//! The settings file as somebody else changes it: edited by hand while the app runs, damaged, and
//! repaired.

use std::path::Path;
use std::time::Duration;

use super::tests::{connection, on_disk, saved_fixture};
use super::*;

const LONG: Duration = Duration::from_secs(30);

/// An app whose settings are on the disk, and the writer that puts them there.
fn saved(name: &str) -> (App, PathBuf, Arc<settings_writer::Writer>) {
    let (mut app, root) = saved_fixture(name);
    let writer = Arc::new(settings_writer::Writer::new(settings::save_over));
    app.settings_writer = Some(writer.clone());
    app.save_preference(|saved| saved.muted_notice = true, "Kept for now");
    writer.finish(LONG);
    (app, root, writer)
}

/// Changes the file as an editor does.
fn edit(path: &Path, change: impl FnOnce(&mut serde_json::Value)) {
    let mut file = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    change(&mut file);
    std::fs::write(path, format!("{file:#}")).unwrap();
}

fn shown(app: &App) -> Option<&str> {
    let current = app.alerts.current()?;
    assert_eq!(current.source, Source::SettingsLoad);
    Some(current.detail.as_str())
}

#[test]
fn an_edit_holds_at_once_and_neither_a_save_nor_sync_undoes_it() {
    let (mut app, root, writer) = saved("edit-holds");
    let path = root.join("settings.json");
    app.save_preference(
        |saved| {
            saved.backend_session = Some("sealed".into());
            saved.settings_sync_version = 4;
        },
        "Kept for now",
    );
    writer.finish(LONG);
    let (id, mut commands) = connection(&mut app);
    let session = app.session_mut(id).unwrap();
    (session.connected, session.nickname) = (true, "Alex".into());
    let mut called = || match commands.try_recv() {
        Ok(client::Command::Rename(name)) => Some(name),
        other => panic!("{other:?}"),
    };
    edit(&path, |file| {
        file["nickname"] = "Robin".into();
        file["muted_notice"] = false.into();
        file["playback_volume_percent"] = 40.into();
        file["keybinds"]["toggle_mute"] = "F20".into();
        file["servers"][0]["name"] = "Harbour".into();
        // What the app keeps there for itself isn't for others to change.
        file["backend_session"] = "another".into();
        file["settings_sync_version"] = 90.into();
    });
    app.take_edits();
    assert!(!app.muted_notice);
    assert_eq!(app.playback_volume.percent(), 40);
    assert_eq!(app.keybinds.toggle_mute, "F20");
    assert_eq!(
        app.shortcuts_given.toggle_mute, "F20",
        "listened for as well"
    );
    assert_eq!(app.servers[0].name, "Harbour");
    assert_eq!(app.settings_message.as_deref(), Some("Settings reloaded"));
    app.open_settings(SettingsPage::Servers);
    assert_eq!(app.settings_message, None, "it was then");
    assert!(app.session(id).unwrap().connected, "you stay on the server");
    assert_eq!(called().as_deref(), Some("Robin"), "which calls you that");

    // Something saved here, or sent by the account, in the same second as an edit.
    edit(&path, |file| file["muted_notice"] = true.into());
    app.save_preference(|saved| saved.mic_on_notice = false, "Kept for now");
    writer.finish(LONG);
    edit(&path, |file| file["playback_volume_percent"] = 60.into());
    let mut elsewhere = settings::Synced::from_settings(app.saved.as_ref().unwrap());
    elsewhere.sound_cues = Some(false);
    elsewhere.nickname = Some("Kit".into());
    app.apply_synced(elsewhere);
    assert_eq!(called().as_deref(), Some("Kit"));
    writer.finish(LONG);
    let stored = settings::load(&path).unwrap().unwrap();
    assert!(stored.muted_notice && !stored.mic_on_notice && !stored.sound_cues);
    assert_eq!(stored.playback_volume_percent, 60);
    assert_eq!(stored.servers[0].name, "Harbour");
    assert_eq!(stored.backend_session.as_deref(), Some("sealed"));
    assert_eq!(stored.settings_sync_version, 4);
    assert_eq!(app.playback_volume.percent(), 60);
    assert!(!app.sound_cues && app.muted_notice);
    let _ = std::fs::remove_dir_all(root);
}

/// Chosen on another computer it comes the same way.
#[test]
fn how_you_leave_a_server_counts_from_the_edit_that_asks_for_it() {
    let (mut app, root, writer) = saved("edit-mic-start");
    let (id, _commands) = connection(&mut app);
    let session = app.session_mut(id).unwrap();
    session.address = "one.example".into();
    (session.connected, session.muted) = (true, false);
    edit(&root.join("settings.json"), |file| {
        file["mic_start"] = "as_left".into();
    });
    app.take_edits();
    writer.finish(LONG);
    assert!(!on_disk(&app).mic_left["one.example"].muted);
    let _ = std::fs::remove_dir_all(root);
}

/// A slider is saved once Settings closes, and a nickname once its field is left.
#[test]
fn what_isnt_saved_yet_stays_when_an_edit_is_taken_over() {
    let (mut app, root, writer) = saved("edit-held");
    let path = root.join("settings.json");
    let _ = app.update(Message::PlaybackVolume(70));
    app.sounds.volume = 35;
    app.sounds_unsaved = true;
    (app.caffeine_weight, app.caffeine_unsaved) = (Some(80), true);
    app.ui.nickname.focused = true;
    app.nickname = "Rob".into();
    edit(&path, |file| {
        file["muted_notice"] = false.into();
        file["caffeine_weight_kg"] = 90.into();
    });
    app.take_edits();
    assert!(!app.muted_notice);
    assert_eq!((app.playback_volume.percent(), app.sounds.volume), (70, 35));
    assert_eq!(app.caffeine_weight, Some(90), "changed in the file as well");
    assert_eq!(app.nickname, "Rob", "it is still being typed");
    assert_eq!(app.usual_nickname(), "Alex");
    app.nickname = "Robin".into();
    app.save_rest();
    writer.finish(LONG);
    let stored = on_disk(&app);
    assert_eq!(stored.playback_volume_percent, 70);
    assert_eq!((stored.sounds.volume, stored.muted_notice), (35, false));
    assert_eq!(stored.caffeine_weight_kg, Some(90));
    assert_eq!(stored.nickname, "Robin");

    // One that was given up as too short goes with a nickname from elsewhere.
    app.ui.nickname.focused = false;
    app.nickname = "R".into();
    app.commit_nickname();
    assert!(app.nickname_error.is_some());
    edit(&path, |file| file["nickname"] = "Blake".into());
    app.take_edits();
    assert_eq!(app.nickname, "Blake");
    assert_eq!(app.nickname_error, None);
    let _ = std::fs::remove_dir_all(root);
}

/// As long as it is as at first, the file leaves a group of settings out.
#[test]
fn a_slider_moved_here_stays_as_its_group_first_comes_into_the_file() {
    let (mut app, root, writer) = saved("edit-group");
    let path = root.join("settings.json");
    app.sounds.volume = 35;
    app.sounds_unsaved = true;
    (app.caffeine.low_mg, app.caffeine_unsaved) = (90, true);
    edit(&path, |file| {
        assert!(file.get("sounds").is_none() && file.get("caffeine").is_none());
        file["sounds"] = serde_json::json!({"off": ["talking_while_muted"]});
        file["caffeine"] = serde_json::json!({"beside_names": false});
    });
    app.take_edits();
    let off = |app: &App| !app.sounds.plays(sounds::Sound::TalkingWhileMuted);
    assert_eq!((app.sounds.volume, off(&app)), (35, true));
    assert_eq!(
        (app.caffeine.low_mg, app.caffeine.beside_names),
        (90, false)
    );
    app.save_rest();
    writer.finish(LONG);
    let stored = on_disk(&app);
    assert_eq!(stored.sounds, app.sounds);
    assert_eq!(stored.caffeine, app.caffeine);
    let _ = std::fs::remove_dir_all(root);
}

/// It is saved as its card closes.
#[test]
fn a_persons_volume_being_set_outlasts_settings_from_elsewhere_and_a_quit() {
    let (mut app, root, writer) = saved("edit-volume");
    let path = root.join("settings.json");
    app.ui.user_volume = Some(ui::UserVolumeTarget {
        uid: "mara".into(),
        name: "Mara".into(),
    });
    let _ = app.update(Message::UserVolume(60));
    edit(&path, |file| file["muted_notice"] = false.into());
    app.take_edits();
    assert!(!app.muted_notice);
    assert_eq!(app.user_audio("mara").volume_percent, 60);

    let mut other = app.saved.clone().unwrap();
    other.sound_cues = false;
    app.apply_synced(settings::Synced::from_settings(&other));
    assert!(!app.sound_cues);
    assert_eq!(app.user_audio("mara").volume_percent, 60);

    let _ = app.update(Message::UserVolume(70));
    app.save_rest();
    writer.finish(LONG);
    assert_eq!(on_disk(&app).user_audio["mara"].volume_percent, 70);
    let _ = std::fs::remove_dir_all(root);
}

/// It is looked at once a second, so a change made here can come first.
#[test]
fn a_change_made_here_joins_an_edit_that_is_found_only_then() {
    let (mut app, root, writer) = saved("edit-joined");
    let path = root.join("settings.json");
    let two = serde_json::json!({"address": "two.example", "name": "Two"});
    edit(&path, |file| {
        let servers = file["servers"].as_array_mut().unwrap();
        servers[0]["nickname"] = "Robin".into();
        servers.push(two);
        file["sound_cues"] = false.into();
    });
    let mut servers = app.servers.clone();
    servers[0].name = "Harbour".into();
    app.set_servers(servers);
    writer.finish(LONG);
    for servers in [&app.servers, &on_disk(&app).servers] {
        let says: Vec<_> = servers.iter().map(|s| (&*s.name, &*s.nickname)).collect();
        assert_eq!(says, [("Harbour", "Robin"), ("Two", "")]);
    }
    assert!(!app.sound_cues);

    // What is running goes by the change too, and not by what the file had.
    edit(&path, |file| file["sound_cues"] = true.into());
    app.sounds.volume = 20;
    app.save_sounds();
    assert_eq!((app.sounds.volume, app.sound_cues), (20, true));

    // You come from editing it.
    writer.finish(LONG);
    edit(&path, |file| file["muted_notice"] = false.into());
    let _ = app.update(Message::WindowFocus(true));
    assert!(!app.muted_notice);
    let _ = std::fs::remove_dir_all(root);
}

/// A newer copy from another computer is joined with what changed here, which an edit that
/// nobody has looked at yet is as well.
#[test]
fn an_edit_and_another_computers_settings_in_the_same_second_both_count() {
    use settings_sync::Answer;
    let (mut app, root, writer) = saved("edit-synced");
    let path = root.join("settings.json");
    app.monster.server = Some("https://collection.example".into());
    app.monster.session = Some("s1".into());
    app.monster.session_read = true;
    let copy = |version, settings: &settings::Settings| backend_api::SyncedSettings {
        version,
        updated_at: 5,
        data: serde_json::to_value(settings::Synced::from_settings(settings)).unwrap(),
    };
    let fetched = |app: &mut App, copy| {
        let answer = Answer::Fetched(app.settings_sync.generation(), Ok(Some(copy)));
        let _ = app.update(Message::SettingsSyncAnswer(answer));
    };
    let _ = app.update(Message::UsageTick);
    let here = app.saved.clone().unwrap();
    fetched(&mut app, copy(6, &here));
    writer.finish(LONG);
    assert_eq!(on_disk(&app).settings_sync_version, 6);

    let theirs = settings::Settings {
        sound_cues: false,
        ..here
    };
    edit(&path, |file| file["even_out_voices"] = true.into());
    fetched(&mut app, copy(7, &theirs));
    writer.finish(LONG);
    let stored = on_disk(&app);
    assert!(stored.even_out_voices && !stored.sound_cues);
    assert!(app.even_out_voices && !app.sound_cues);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_edit_that_cant_be_read_says_so_and_is_kept_beside_the_next_save() {
    let (mut app, root, writer) = saved("edit-unread");
    let path = root.join("settings.json");
    std::fs::write(&path, "{\n\"nickname\": }").unwrap();
    app.take_edits();
    assert_eq!(shown(&app), None, "it may be half written");
    app.take_edits();
    let told = shown(&app).unwrap();
    assert!(
        told.contains("line 2") && told.ends_with("goes on with the settings it has."),
        "{told}"
    );
    // Closed, the card stays closed while nothing changes.
    let card = app.alerts.current().unwrap().id;
    app.alerts.dismiss(card);
    app.take_edits();
    assert_eq!(shown(&app), None);
    assert!(
        app.settings_edit_problem.is_some(),
        "the page says it still"
    );
    app.save_preference(|saved| saved.muted_notice = false, "Kept for now");
    writer.finish(LONG);
    let kept = std::fs::read_to_string(root.join("settings.damaged.json")).unwrap();
    assert_eq!(kept, "{\n\"nickname\": }");
    assert!(!settings::load(&path).unwrap().unwrap().muted_notice);
    app.take_edits();
    assert_eq!(app.settings_edit_problem, None);

    // Put right in time, it is taken over and the card goes.
    std::fs::write(&path, "{ oops").unwrap();
    app.take_edits();
    app.take_edits();
    assert!(shown(&app).is_some());
    settings::save(&path, app.saved.as_ref().unwrap()).unwrap();
    edit(&path, |file| file["nickname"] = "Robin".into());
    app.take_edits();
    assert_eq!(app.nickname, "Robin");
    assert!(shown(&app).is_none() && app.settings_edit_problem.is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_file_damaged_at_launch_is_read_once_it_is_repaired() {
    let (mut app, root, writer) = saved("damaged-repaired");
    let path = root.join("settings.json");
    app.keep_backend_session(Some("s1".into()));
    writer.finish(LONG);
    let good = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, "{\n\"nickname\": }").unwrap();
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.settings_writer = Some(writer);
    app.load_settings(path.clone());
    assert!(shown(&app).unwrap().contains("line 2"));
    let card = app.alerts.current().unwrap().id;
    app.alerts.dismiss(card);
    app.take_edits();
    assert_eq!(shown(&app), None, "nobody touched it");
    // Another mistake is news.
    std::fs::write(&path, "{\n\n\n\"nickname\": }").unwrap();
    app.take_edits();
    assert!(shown(&app).unwrap().contains("line 4"));
    assert!(app.settings_damaged.as_ref().unwrap().contains("line 4"));
    std::fs::write(&path, good).unwrap();
    // The Account page, open meanwhile, asks to sign in.
    app.monster.gate = Some(monster::Gate::Email);
    app.monster_warmed = true;
    app.take_edits();
    assert_eq!(app.nickname, "Alex");
    assert!(app.saved.is_some() && app.settings_damaged.is_none());
    assert_eq!(shown(&app), None);
    assert_eq!(app.monster.session.as_deref(), Some("s1"), "signed in");
    assert!(app.monster.gate.is_none() && !app.monster_warmed);

    // Deleted instead, there is nothing to put aside.
    std::fs::write(&path, "{").unwrap();
    let mut app = App::with_devices(audio::Devices::default(), None);
    app.load_settings(path.clone());
    std::fs::remove_file(&path).unwrap();
    let _ = app.update(Message::StartOver);
    assert_eq!(app.onboarding, Some(onboarding::Step::Username));
    assert!(app.alerts.current().is_none());
    let _ = std::fs::remove_dir_all(root);
}

/// Setup writes what it collected as a whole, so an edit made meanwhile would be lost.
#[test]
fn an_edit_made_during_setup_is_kept_beside_what_setup_saves() {
    let (mut app, root, writer) = saved("edit-setup");
    let path = root.join("settings.json");
    let _ = app.update(Message::RedoSetup);
    edit(&path, |file| file["playback_volume_percent"] = 40.into());
    app.take_edits();
    assert_eq!(app.playback_volume.percent(), 100);
    assert!(app.save_setup());
    writer.finish(LONG);
    let kept = std::fs::read_to_string(root.join("settings.damaged.json")).unwrap();
    assert!(kept.contains("\"playback_volume_percent\": 40"), "{kept}");
    let _ = std::fs::remove_dir_all(root);
}

/// Windows signing out ends the app without its usual close.
#[test]
fn what_waits_to_be_saved_is_saved_as_the_app_ends() {
    let (mut app, root, writer) = saved("save-rest");
    app.sounds.volume = 35;
    app.sounds_unsaved = true;
    app.nickname = "Robin".into();
    app.save_rest();
    writer.finish(LONG);
    let stored = settings::load(&root.join("settings.json"))
        .unwrap()
        .unwrap();
    assert_eq!(stored.nickname, "Robin");
    assert_eq!(stored.sounds.volume, 35);
    assert!(!app.sounds_unsaved);
    let _ = std::fs::remove_dir_all(root);
}
