//! The extras' switches as the whole app goes by them: who has what without choosing, that one
//! switched off leaves nothing behind, and that everything is there again once it is back on.

use super::*;
use super::{chat_event, connection, on_disk, saved_fixture};
use backend_api::api;
use extras::Extra;
use whisper::List;

fn can(id: i64) -> api::Can {
    api::Can {
        id,
        flavour: "original".into(),
        at: chrono::Utc::now().timestamp() - 3600,
        rarity: monster::Rarity::Common,
        seed: 0,
        legacy: false,
    }
}

/// `saved_fixture`, signed in to an account that isn't asked for real.
fn signed_in(name: &str) -> (App, PathBuf) {
    let (mut app, root) = saved_fixture(name);
    app.monster.server = Some("https://collection.example".into());
    app.monster.session = Some("s1".into());
    app.monster.session_read = true;
    (app, root)
}

fn cans(app: &mut App, ids: std::ops::Range<i64>) {
    let answer = api::Cans {
        cans: ids.map(can).collect(),
    };
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Cans(Ok(answer))));
}

fn card() -> monster::Unboxed {
    monster::Unboxed {
        rarity: monster::Rarity::Legendary,
        flavour: "Ultra Gold".into(),
        number: 487,
    }
}

fn list(name: &str, key: &str) -> List {
    List {
        key: key.into(),
        ..List::new(name.into(), name.into())
    }
}

#[test]
fn somebody_new_has_no_extras_and_a_switch_is_kept() {
    let chosen = [
        Extra::Monster,
        Extra::Whisper,
        Extra::Friends,
        Extra::Drawing,
    ];
    let (mut app, root) = saved_fixture("extras-new");
    for extra in chosen {
        assert!(!app.extra_on(extra), "{extra:?}");
    }
    assert!(!app.lyl_known());
    let _ = app.update(Message::ShowTab(Tab::Monster));
    assert!(app.tab == Tab::Home, "there is no such page");
    for extra in chosen {
        let _ = app.update(Message::Extra(extra, true));
        assert!(app.extra_on(extra), "{extra:?}");
    }
    let _ = app.update(Message::ExtraOpen(Extra::Monster));
    assert!(app.tab == Tab::Monster && app.settings_page.is_none());
    let mut again = App::with_devices(audio::Devices::default(), None);
    again.load_settings(root.join("settings.json"));
    for extra in chosen {
        assert!(again.extra_on(extra), "{extra:?}");
    }
    drop((app, again));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_monster_page_comes_with_the_accounts_cans_and_stays() {
    let (mut app, root) = signed_in("extras-cans");
    cans(&mut app, 0..0);
    assert!(!app.monster_on());
    assert_eq!(on_disk(&app).monster_used, Some(false));
    // Added on the phone meanwhile.
    cans(&mut app, 0..2);
    assert!(app.monster_on());
    assert_eq!(on_disk(&app).monster_used, Some(true));
    // It is no choice, so nothing travels to the account as one.
    assert!(on_disk(&app).extras.is_default());
    cans(&mut app, 0..0);
    assert!(app.monster_on(), "taking the last can back doesn't hide it");
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn switched_off_the_monster_page_leaves_no_trace_and_asks_for_nothing() {
    let (mut app, root) = signed_in("extras-monster-off");
    let (id, _commands) = connection(&mut app);
    app.session_mut(id).unwrap().connected = true;
    cans(&mut app, 0..3);
    let member = |uid: &str, is_self| client::Member {
        uid: uid.into(),
        is_self,
        ..client::Member::default()
    };
    let now = chrono::Utc::now().timestamp();
    let says = |app: &mut App| {
        let line = chat_event(chat::Scope::Channel, "Mara", &card().announcement(), false);
        let _ = app.update(Message::Backend(id, line));
    };
    let _ = app.update(Message::ShowTab(Tab::Monster));
    says(&mut app);
    assert!(!app.server().unboxed.is_empty());
    assert!(app.caffeine_beside(&member("me", true), now).is_some());
    assert!(app.caffeine_low_at.is_some());

    app.open_settings(SettingsPage::Extras);
    let _ = app.update(Message::Extra(Extra::Monster, false));
    assert!(app.tab == Tab::Home);
    assert_eq!(app.settings_page, Some(SettingsPage::Extras), "still there");
    assert!(app.server().unboxed.is_empty());
    assert!(app.caffeine_beside(&member("me", true), now).is_none());
    assert!(app.caffeine_low_at.is_none() && !app.caffeine_low);
    app.close_settings();
    app.set_chat_open(false);
    app.ui.chat_toast = None;
    says(&mut app);
    assert!(app.server().unboxed.is_empty() && app.unbox_sound.is_none());
    assert!(app.ui.chat_toast.is_none(), "it is only a line in the chat");
    // Settings sync still needs the account, and nothing else is asked.
    assert_eq!(app.monster.warm(), [monster::Effect::Me]);
    // Its cans don't bring it back, and neither does a restart.
    cans(&mut app, 0..4);
    assert!(!app.monster_on());
    assert_eq!(on_disk(&app).extras.monster, Some(false));

    app.monster_warmed = true;
    let _ = app.update(Message::Extra(Extra::Monster, true));
    assert!(app.monster_on() && !app.monster_warmed, "asked for again");
    assert!(app.monster.warm().contains(&monster::Effect::Cans));
    assert_eq!(app.monster.cans.len(), 4);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn switched_off_whispering_ends_gives_its_keys_away_and_keeps_its_lists() {
    let (mut app, root) = saved_fixture("extras-whisper");
    let (id, _commands) = connection(&mut app);
    app.session_mut(id).unwrap().connected = true;
    let next = whisper::Settings {
        lists: vec![list("Raid", "F20"), list("Staff", "F21")],
        reply_key: "F22".into(),
        ..whisper::Settings::default()
    };
    assert!(app.save_whisper(next.clone()));
    assert!(app.extra_on(Extra::Whisper), "it has lists");
    app.start_whisper(whisper::Key::List(0), true);
    assert!(app.whispering.is_some());
    app.open_settings(SettingsPage::Whisper);

    let _ = app.update(Message::Extra(Extra::Whisper, false));
    assert!(app.whispering.is_none());
    assert_eq!(
        app.settings_page,
        Some(SettingsPage::Extras),
        "where its switch is"
    );
    assert_eq!(on_disk(&app).whisper, next);
    assert_eq!(app.whisper_in_use(), whisper::Settings::default());
    // Its keys are free, also in the file.
    app.keybind_draft.toggle_mute = "F20".into();
    app.save_keybinds();
    assert_eq!(on_disk(&app).keybinds.toggle_mute, "F20");
    assert!(on_disk(&app).validate().is_ok());

    let _ = app.update(Message::Extra(Extra::Whisper, true));
    let keys: Vec<&str> = app.whisper.lists.iter().map(|l| l.key.as_str()).collect();
    assert_eq!(keys, ["", "F21"], "mute has the other one now");
    assert_eq!(app.whisper.reply_key, "F22");
    assert_eq!(on_disk(&app).whisper, app.whisper);
    // Without its last list it stays on: it was used.
    assert!(app.save_whisper(whisper::Settings::default()));
    assert!(app.extra_on(Extra::Whisper));
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn switched_off_drawing_ends_on_what_you_share_and_gives_its_key_away() {
    use streaming::draw::{Canvas, Lets, Point};
    let (mut app, root) = saved_fixture("extras-drawing");
    let (_, _commands) = connection(&mut app);
    assert!(!app.viewers_draw().offered);
    let _ = app.update(Message::Extra(Extra::Drawing, true));
    app.keybind_draft.toggle_drawing = "F20".into();
    app.save_keybinds();
    assert_eq!(app.shortcuts_given.toggle_drawing, "F20");
    assert_eq!(on_disk(&app).drawing.key, "F20");

    // A viewer draws on what you share.
    let canvas = Canvas::new(app.viewers_draw(), true);
    let status = streaming::publishing::Status {
        active: true,
        live: true,
        canvas: Some(canvas.clone()),
        ..Default::default()
    };
    let shared = streaming::Event::Publishing(status);
    app.server_mut().streaming.update(shared);
    let draws = |app: &App| {
        let mut streamer = ui::scenes::drawing::Streamer::of(canvas.clone());
        streamer.also(app, "Mara", |sheet| {
            sheet.words(None, Point::new(0.5, 0.5), "here");
        });
        canvas.has_marks()
    };
    assert!(draws(&app));
    // One press stops that, and the next lets them again.
    let press = Message::Shortcut(shortcuts::Action::Drawing);
    let _ = app.update(press.clone());
    assert!(!canvas.lets().open && !canvas.has_marks());
    assert!(!on_disk(&app).drawing.open);
    let _ = app.update(press.clone());
    assert!(canvas.lets().open);

    assert!(draws(&app));
    let _ = app.update(Message::Extra(Extra::Drawing, false));
    assert!(!canvas.has_marks());
    let off = Lets {
        offered: false,
        open: true,
    };
    assert_eq!((canvas.lets(), app.viewers_draw()), (off, off));
    let _ = app.update(press);
    assert!(app.drawing.open, "it is nobody's key any more");
    assert_eq!(app.shortcuts_given.toggle_drawing, "");
    assert_eq!(on_disk(&app).drawing.key, "F20", "for when it is back on");
    // Its key is free, also in the file.
    app.keybind_draft.toggle_mute = "F20".into();
    app.save_keybinds();
    assert!(on_disk(&app).validate().is_ok());

    let _ = app.update(Message::Extra(Extra::Drawing, true));
    assert_eq!(canvas.lets(), app.viewers_draw());
    assert_eq!(app.shortcuts_given.toggle_mute, "F20");
    assert_eq!(app.shortcuts_given.toggle_drawing, "", "mute has it now");
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn who_never_whispered_can_still_say_what_happens_to_whispers_to_them() {
    let (mut app, root) = saved_fixture("extras-whisper-accept");
    let _ = app.update(Message::Whisper(whisper_app::Msg::Accept(false)));
    assert!(!app.whisper.accept && !app.extra_on(Extra::Whisper));
    assert!(on_disk(&app).extras.is_default());
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn liveyourlife_shows_as_itself_once_you_are_there_unless_switched_off() {
    let (mut app, root) = saved_fixture("extras-lyl");
    assert!(!app.lyl_known());
    let (id, _commands) = connection(&mut app);
    let people: [(u64, &'static str, &'static [u64], u64); 3] = [
        (899, "Jan", &[], 0),
        (899, "Mika", &[], 0),
        (899, "Nele", &[207], 0),
    ];
    let state = ui::scenes::lyl::state(&people);
    let names = |app: &App| -> Vec<String> {
        let members = app.session(id).unwrap().state.current_members().iter();
        members.map(|member| member.name.clone()).collect()
    };
    let _ = app.update(Message::Backend(id, client::Event::State(state)));
    assert!(app.lyl_known());
    assert!(app.session(id).unwrap().as_lyl());
    // The project's head stands over you there, and under you as on any other server.
    assert_eq!(names(&app), ["Nele", "Jan", "Mika"]);
    let _ = app.update(Message::Extra(Extra::Lyl, false));
    assert!(!app.session(id).unwrap().as_lyl());
    assert_eq!(names(&app), ["Jan", "Mika", "Nele"]);
    let _ = app.update(Message::Extra(Extra::Lyl, true));
    assert_eq!(names(&app), ["Nele", "Jan", "Mika"]);
    let _ = app.update(Message::Extra(Extra::Lyl, false));
    // Coming back there leaves it off, and its switch in reach.
    app.sessions.clear();
    app.active = None;
    assert!(app.lyl_known());
    assert_eq!(on_disk(&app).extras.lyl, Some(false));
    let _ = app.update(Message::Extra(Extra::Lyl, true));
    assert!(!app.home.lyl_off);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
    // Saved, but never visited yet.
    let (mut app, root) = saved_fixture("extras-lyl-saved");
    app.servers.push(settings::Server::new("ts.lyl.gg"));
    assert!(app.lyl_known());
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_switch_flipped_on_another_computer_is_flipped_here() {
    let (mut app, root) = saved_fixture("extras-sync");
    let next = whisper::Settings {
        lists: vec![list("Raid", "F20")],
        ..whisper::Settings::default()
    };
    assert!(app.save_whisper(next));
    let _ = app.update(Message::Extra(Extra::Monster, true));
    let _ = app.update(Message::ShowTab(Tab::Monster));
    // One from before there were extras says nothing about them.
    app.apply_synced(settings::Synced::read(&serde_json::json!({
        "sound_cues": false
    })));
    assert!(app.monster_on() && app.extra_on(Extra::Whisper));
    app.apply_synced(settings::Synced::read(&serde_json::json!({
        "extras": {"monster": false, "whisper": false}
    })));
    assert!(!app.monster_on() && app.tab == Tab::Home);
    assert!(!app.extra_on(Extra::Whisper));
    app.keybind_draft.toggle_mute = "F20".into();
    app.save_keybinds();
    // Back on there, while its key is taken here.
    app.apply_synced(settings::Synced::read(&serde_json::json!({
        "extras": {"whisper": true, "drawing": true},
        "drawing": {"open": false, "colour": 4}
    })));
    assert!(app.extra_on(Extra::Whisper) && !app.monster_on());
    assert_eq!(app.whisper.lists[0].key, "");
    assert_eq!(app.keybinds.toggle_mute, "F20");
    assert!(app.extra_on(Extra::Drawing) && !app.viewers_draw().open);
    assert_eq!(app.drawing.colour, Some(4));
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
