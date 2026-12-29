//! Cans and caffeine: a card opened and told once, and the notice when your level runs low.

use super::*;

fn drank(app: &mut App, minutes_ago: i64) {
    let id = app.monster.cans.len() as i64 + 1;
    app.monster.cans.push(monster::Can {
        id,
        flavour: "original".into(),
        at: chrono::Utc::now().timestamp() - minutes_ago * 60,
        rarity: monster::Rarity::Common,
        seed: 0,
    });
    app.watch_caffeine();
}

#[test]
fn the_low_caffeine_notice_comes_once_on_the_way_down_and_never_at_launch() {
    let tick = |app: &mut App| app.caffeine_tick(Instant::now());
    // Launched already under the mark: nothing to say.
    let mut app = monster_fan();
    drank(&mut app, 6 * 60);
    assert_eq!(app.caffeine_low_at, None);
    assert!(tick(&mut app).is_empty() && !app.caffeine_low);

    // Above it, the fall is ahead, and nothing shows before its time.
    let mut app = monster_fan();
    drank(&mut app, 60);
    let now = chrono::Utc::now().timestamp();
    assert!(app.caffeine_low_at.is_some_and(|at| at > now + 3600));
    assert!(tick(&mut app).is_empty());
    // Told too early (the clock was set back), it only works the time out again.
    let _ = app.update(Message::CaffeineLow);
    assert!(!app.caffeine_low && app.caffeine_low_at.is_some());

    // Its time has come: the notice, and a system one while the window is behind others.
    let mut app = monster_fan();
    app.window_focused = false;
    drank(&mut app, 6 * 60);
    app.caffeine_low_at = Some(now - 1);
    assert!(matches!(tick(&mut app)[..], [Message::CaffeineLow]));
    let _ = app.update(Message::CaffeineLow);
    assert!(app.caffeine_low);
    assert_eq!(app.shown_toasts, ["Caffeine running dangerously low"]);
    assert!(tick(&mut app).is_empty(), "once");
    // A can puts it away, and sets the next fall.
    drank(&mut app, 0);
    assert!(!app.caffeine_low && app.caffeine_low_at.is_some());

    // Switched off, nothing is waited for and a notice still up goes.
    app.caffeine_low = true;
    let _ = app.update(Message::CaffeineOptions(settings::Caffeine {
        low_notice: false,
        ..app.caffeine
    }));
    assert!(!app.caffeine_low && app.caffeine_low_at.is_none());
    // A higher mark moves the fall earlier.
    let _ = app.update(Message::CaffeineOptions(settings::Caffeine::default()));
    let at_80 = app.caffeine_low_at.unwrap();
    let _ = app.update(Message::CaffeineOptions(settings::Caffeine {
        low_mg: 120,
        ..app.caffeine
    }));
    assert!(app.caffeine_low_at.unwrap() < at_80);
    assert_eq!(app.edited_settings().caffeine.low_mg, 120);
}

#[test]
fn caffeine_beside_a_name_is_yours_from_your_cans_and_theirs_from_the_server() {
    let mut app = monster_fan();
    let now = chrono::Utc::now().timestamp();
    let member = |uid: &str, is_self| client::Member {
        uid: uid.into(),
        is_self,
        ..client::Member::default()
    };
    assert_eq!(app.caffeine_beside(&member("aa", true), now), None, "none");
    drank(&mut app, 60);
    assert!(app.caffeine_beside(&member("aa", true), now).unwrap() > 100.0);
    assert_eq!(app.caffeine_beside(&member("bb", false), now), None);
    app.levels.set("bb", vec![now - 3600, now - 3600]);
    assert!(app.caffeine_beside(&member("bb", false), now).unwrap() > 200.0);
    // Long gone reads as nothing, not as 0 mg.
    app.levels.set("cc", vec![now - 39 * 3600]);
    assert_eq!(app.caffeine_beside(&member("cc", false), now), None);
    let _ = app.update(Message::CaffeineOptions(settings::Caffeine {
        beside_names: false,
        ..app.caffeine
    }));
    assert_eq!(app.caffeine_beside(&member("aa", true), now), None);
    assert_eq!(app.caffeine_beside(&member("bb", false), now), None);
}

/// Runs what is being opened to its end, beat by beat, as the clock does.
fn see_it_open(app: &mut App) {
    for _ in 0..10 {
        let _ = app.update(Message::MonsterRevealTick);
    }
    assert!(app.monster.reveal.is_none());
}

#[test]
fn an_opened_card_is_told_in_your_channel_once_it_is_open() {
    let (mut app, mut commands) = collecting(true);
    app.tab = Tab::Monster;
    let _ = app.update(Message::MonsterAdd(0));
    let card = app.monster.cans.last().unwrap().unboxed();
    // Nothing before the end: it would give the card away to everyone but you.
    while app.monster.reveal.is_some() {
        assert_eq!(told(&mut commands), [""; 0]);
        assert!(app.server().unboxed.is_empty());
        let _ = app.update(Message::MonsterRevealTick);
    }
    let lines = told(&mut commands);
    assert_eq!(lines.len(), 1);
    assert_eq!(monster::Unboxed::parse(&lines[0]), Some(card));
    // Your own row lights up at once, and only once is it told.
    assert!(app.server().unboxed.contains_key(&1));
    see_it_open(&mut app);
    assert_eq!(told(&mut commands), [""; 0]);
}

#[test]
fn skipping_goes_to_the_card_and_then_to_the_end_and_tells_it_once() {
    let (mut app, mut commands) = collecting(true);
    app.tab = Tab::Monster;
    let _ = app.update(Message::MonsterAdd(0));
    let _ = app.update(Message::MonsterRevealSkip);
    let beat = app.monster.reveal.as_ref().map(|reveal| reveal.beat);
    assert_eq!(beat, Some(monster::Beat::Card));
    assert_eq!(told(&mut commands), [""; 0]);
    let _ = app.update(Message::MonsterRevealSkip);
    assert!(app.monster.reveal.is_none());
    assert_eq!(told(&mut commands).len(), 1);
    // One press too many does nothing.
    let _ = app.update(Message::MonsterRevealSkip);
    assert_eq!(told(&mut commands), [""; 0]);
}

#[test]
fn leaving_a_card_half_open_finishes_it_and_tells_it_once() {
    type Leave = fn(&mut App);
    let ways: [(&str, Leave); 6] = [
        ("another page", |app| {
            let _ = app.update(Message::ShowTab(Tab::Home));
        }),
        ("another part of the page", |app| {
            let _ = app.update(Message::MonsterShow(monster::Section::Leaderboard));
        }),
        ("another flavour's page", |app| {
            let _ = app.update(Message::MonsterShow(monster::Section::Flavour(5)));
        }),
        ("Settings", |app| {
            let _ = app.update(Message::OpenSettings(SettingsPage::Audio));
        }),
        ("the window put away", |app| {
            app.ui.unseen = true;
            let _ = app.update(Message::UsageTick);
        }),
        ("the can gone from the collection", |app| {
            app.monster.cans.clear();
            let _ = app.update(Message::UsageTick);
        }),
    ];
    for (way, leave) in ways {
        // While the can tells its clues, holds still and opens, and with the card out.
        for beats in 0..monster::Beat::ALL.len() {
            let (mut app, mut commands) = collecting(true);
            app.tab = Tab::Monster;
            let _ = app.update(Message::MonsterAdd(0));
            for _ in 0..beats {
                let _ = app.update(Message::MonsterRevealTick);
            }
            assert!(app.monster.reveal.is_some(), "{way} after {beats}");
            assert_eq!(told(&mut commands), [""; 0], "{way} after {beats}");
            leave(&mut app);
            assert!(app.monster.reveal.is_none(), "{way} after {beats}");
            assert!(app.reveal_sound.is_none(), "{way} after {beats}");
            assert_eq!(told(&mut commands).len(), 1, "{way} after {beats}");
            // Coming back starts nothing and tells nothing.
            app.ui.unseen = false;
            app.close_settings();
            let _ = app.update(Message::ShowTab(Tab::Monster));
            let _ = app.update(Message::MonsterShow(monster::Section::Overview));
            see_it_open(&mut app);
            assert_eq!(told(&mut commands), [""; 0], "{way} after {beats}");
        }
    }
}

/// Signed in to a collection server, which answers when the test says so.
fn collecting_online() -> (App, mpsc::Receiver<client::Command>) {
    let (mut app, commands) = collecting(true);
    app.monster.server = Some("https://collection.example.com".into());
    app.monster.session = Some("s1".into());
    app.monster.session_read = true;
    (app, commands)
}

/// The server's answer to a can added, as number `id`.
pub(super) fn added(id: i64) -> Message {
    Message::MonsterAnswer(monster::Answer::Added(Ok(monster::api::Can {
        id,
        flavour: "khaotic".into(),
        at: id,
        rarity: monster::Rarity::Rare,
        seed: 5,
        legacy: false,
    })))
}

#[test]
fn a_card_that_comes_while_you_are_elsewhere_is_told_at_once() {
    let (mut app, mut commands) = collecting_online();
    app.tab = Tab::Monster;
    let _ = app.update(Message::MonsterAdd(0));
    assert_eq!(app.monster.sent.len(), 1, "on its way");
    let _ = app.update(Message::ShowTab(Tab::Home));
    assert_eq!(told(&mut commands), [""; 0]);
    let _ = app.update(added(9));
    assert!(app.monster.reveal.is_none(), "it would play to nobody");
    assert_eq!(told(&mut commands).len(), 1);
    // Back on the page, the card is there and nothing starts.
    let _ = app.update(Message::ShowTab(Tab::Monster));
    see_it_open(&mut app);
    assert_eq!(app.monster.featured().map(|can| can.id), Some(9));
    assert_eq!(told(&mut commands), [""; 0]);
}

#[test]
fn a_can_that_comes_before_the_last_one_was_open_loses_neither() {
    let (mut app, mut commands) = collecting_online();
    app.tab = Tab::Monster;
    let _ = app.update(added(9));
    assert!(app.monster.reveal.is_some());
    let _ = app.update(added(10));
    let opening = app.monster.reveal.as_ref().map(|r| r.identity.clone());
    assert_eq!(opening.as_deref(), Some("can-10"));
    let first = told(&mut commands);
    assert_eq!(first.len(), 1, "the first is told as the second begins");
    assert_eq!(monster::Unboxed::parse(&first[0]).unwrap().number, 9);
    see_it_open(&mut app);
    let second = told(&mut commands);
    assert_eq!(second.len(), 1);
    assert_eq!(monster::Unboxed::parse(&second[0]).unwrap().number, 10);
}

#[test]
fn a_can_whose_answer_got_lost_opens_its_card_once_the_collection_has_it() {
    let (mut app, mut commands) = collecting_online();
    app.tab = Tab::Monster;
    let _ = app.update(Message::MonsterAdd(0));
    let lost = backend_api::Problem {
        error: backend_api::OFFLINE.into(),
        message: "Can't reach the Flexspeak server.".into(),
        tries_left: None,
    };
    app.monster.sent.clear();
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Added(Err(lost))));
    assert_eq!(app.monster.sent, [monster::Effect::Cans]);
    assert!(app.monster.reveal.is_none());
    assert_eq!(told(&mut commands), [""; 0]);
    // It had arrived all the same.
    let can = monster::api::Can {
        id: 9,
        flavour: monster::flavours()[0].id.into(),
        at: chrono::Utc::now().timestamp(),
        rarity: monster::Rarity::Rare,
        seed: 5,
        legacy: false,
    };
    let cans = monster::api::Cans { cans: vec![can] };
    let _ = app.update(Message::MonsterAnswer(monster::Answer::Cans(Ok(cans))));
    let opening = app.monster.reveal.as_ref().map(|r| r.identity.clone());
    assert_eq!(opening.as_deref(), Some("can-9"));
    see_it_open(&mut app);
    assert_eq!(told(&mut commands).len(), 1);
}

#[test]
fn without_animations_a_card_is_open_at_once() {
    let (mut app, mut commands) = collecting(true);
    app.tab = Tab::Monster;
    app.appearance.disable_animations = true;
    let _ = app.update(Message::MonsterAdd(0));
    assert!(app.monster.reveal.is_none());
    assert!(app.reveal_sound.is_some(), "heard all the same");
    assert_eq!(told(&mut commands).len(), 1);
}

#[test]
fn watching_a_card_open_again_tells_nobody() {
    let (mut app, mut commands) = collecting(true);
    app.tab = Tab::Monster;
    let _ = app.update(Message::MonsterAdd(0));
    see_it_open(&mut app);
    assert_eq!(told(&mut commands).len(), 1);
    let identity = app.monster.cans[0].identity();
    app.ui.monster.viewing = Some(ui::monster::collection::Viewing {
        whose: None,
        at: 0,
        among: [identity.clone()].into(),
    });
    let _ = app.update(Message::MonsterReplay(identity.clone()));
    assert!(app.monster.reveal.is_some());
    assert!(app.ui.monster.viewing.is_none(), "the viewer makes way");
    assert_eq!(app.monster.hidden_can(), None, "you know it already");
    assert_eq!(app.monster.counted().len(), 1);
    see_it_open(&mut app);
    assert_eq!(told(&mut commands), [""; 0]);
    // Where the page shows another flavour there is no cabinet to open it in.
    let _ = app.update(Message::MonsterShow(monster::Section::Flavour(5)));
    let _ = app.update(Message::MonsterReplay(identity));
    assert!(app.monster.reveal.is_none());
}

#[test]
fn a_card_stays_quiet_without_a_linked_identity() {
    let (mut app, mut commands) = collecting(false);
    app.tab = Tab::Monster;
    let _ = app.update(Message::MonsterAdd(0));
    see_it_open(&mut app);
    assert_eq!(told(&mut commands), [""; 0], "Not linked: nothing told");
}

#[test]
fn your_channel_hears_of_no_card_with_that_switched_off() {
    let (mut app, mut commands) = collecting(true);
    let (_, root) = setup_fixture("announce-cards");
    let path = root.join("settings.json");
    app.settings_path = Some(path.clone());
    app.saved = Some(settings::Settings::default());
    app.tab = Tab::Monster;
    let _ = app.update(Message::AnnounceCards(false));
    assert!(!settings::load(&path).unwrap().unwrap().announce_cards);
    let _ = app.update(Message::MonsterAdd(0));
    see_it_open(&mut app);
    assert_eq!(told(&mut commands), [""; 0]);
    // Back on, it is about the next one, not the one before.
    let _ = app.update(Message::AnnounceCards(true));
    assert!(settings::load(&path).unwrap().unwrap().announce_cards);
    let _ = app.update(Message::MonsterAdd(0));
    see_it_open(&mut app);
    assert_eq!(told(&mut commands).len(), 1);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_card_line_lights_its_writer_until_it_is_over() {
    let (mut app, _commands) = session_fixture();
    app.extras.monster = Some(true);
    let id = app.active.unwrap();
    let card = monster::Unboxed {
        rarity: monster::Rarity::Legendary,
        flavour: "Ultra Gold".into(),
        number: 487,
    };
    let line = chat::Incoming {
        scope: chat::Scope::Server,
        own: false,
        sender: 2,
        who: "uid-2".into(),
        uid: String::new(),
        channel: 1,
        from: "Mara".into(),
        peer: String::new(),
        text: card.announcement(),
    };
    let _ = app.update(Message::Backend(id, client::Event::Chat(line)));
    assert_eq!(
        app.server().unboxed.get(&2).map(|lit| &lit.card),
        Some(&card)
    );
    assert!(app.unbox_ticking);
    let _ = app.update(Message::UnboxTick);
    assert!(app.server().unboxed.contains_key(&2), "Still lit");
    app.server_mut().unboxed.get_mut(&2).unwrap().at -= std::time::Duration::from_secs(11);
    let _ = app.update(Message::UnboxTick);
    assert!(app.server().unboxed.is_empty());
    assert!(!app.unbox_ticking);
}

/// Somebody else's card chimes with the app's sounds: as loud as they are, and not at all
/// without them.
#[test]
fn a_card_somebody_opened_chimes_only_with_the_sounds() {
    let heard = |change: fn(&mut App)| {
        let (mut app, _commands) = session_fixture();
        app.extras.monster = Some(true);
        app.server_mut().connected = true;
        change(&mut app);
        let id = app.active.unwrap();
        let card = monster::Unboxed {
            rarity: monster::Rarity::Legendary,
            flavour: "Ultra Gold".into(),
            number: 487,
        };
        let line = chat_event(chat::Scope::Channel, "Mara", &card.announcement(), false);
        let _ = app.update(Message::Backend(id, line));
        assert!(!app.server().unboxed.is_empty(), "their row lights up");
        app.unbox_sound.is_some()
    };
    assert!(heard(|_| {}));
    assert!(!heard(|app| app.sound_cues = false));
    assert!(!heard(|app| app.sounds.volume = 0));
}
