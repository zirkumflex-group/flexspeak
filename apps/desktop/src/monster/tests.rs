use chrono::Duration;

use super::*;
use std::collections::HashSet;
use std::path::PathBuf;

use chrono::NaiveDate;

use super::caffeine::{LEVELS_EVERY, LEVELS_SOON};

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn a_code_is_whole_with_its_six_digits_however_it_is_pasted() {
    for typed in ["482913", " 482 913 ", "482\t913\n"] {
        assert_eq!(whole_code(typed).as_deref(), Some("482913"), "{typed}");
    }
    for typed in ["", "48291", "4829131", "48291a", "482-913"] {
        assert_eq!(whole_code(typed), None, "{typed}");
    }
}

/// Cans dated by day number from 2026-01-01, so `at` is the day.
fn on_days(days: &[i64]) -> Vec<Can> {
    days.iter()
        .enumerate()
        .map(|(n, day)| Can {
            id: n as i64 + 1,
            flavour: "original".into(),
            at: *day,
            rarity: Rarity::Common,
            seed: 0,
        })
        .collect()
}

fn board(cans: &[Can], today: NaiveDate) -> Board {
    Board::new(cans, today, |at| date(2026, 1, 1) + Duration::days(at))
}

fn tracker(dir: &Path) -> Tracker {
    let mut tracker = Tracker::default();
    tracker.open(Some(&dir.join("settings.json")));
    tracker
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "flexspeak-monster-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_odds_add_up_to_a_thousand() {
    let total: u32 = Rarity::ALL.iter().map(|r| r.permille()).sum();
    assert_eq!(total, 1000);
    assert_eq!(Rarity::from_roll(0), Rarity::Common);
    assert_eq!(Rarity::from_roll(599), Rarity::Common);
    assert_eq!(Rarity::from_roll(600), Rarity::Uncommon);
    assert_eq!(Rarity::from_roll(989), Rarity::Mythic);
    assert_eq!(Rarity::from_roll(990), Rarity::Legendary);
    assert_eq!(Rarity::from_roll(999), Rarity::Legendary);
}

#[test]
fn a_large_batch_of_cans_lands_near_the_odds() {
    let key = [7; 32];
    let mut counts = [0u32; 5];
    for n in 0..50_000 {
        counts[draw(&key, "original", 1_700_000_000, n).0.index()] += 1;
    }
    for rarity in Rarity::ALL {
        let expected = rarity.permille() as f32 * 50.0;
        let got = counts[rarity.index()] as f32;
        assert!(
            (got - expected).abs() < expected * 0.15,
            "{rarity:?}: {got} against {expected}"
        );
    }
}

#[test]
fn a_rarer_card_takes_longer_to_open_and_none_keeps_you_long() {
    for pair in Rarity::ALL.windows(2) {
        for beat in [Beat::Clues, Beat::Hush, Beat::Burst] {
            assert!(beat.millis(pair[0]) < beat.millis(pair[1]), "{pair:?}");
        }
    }
    let shown = |rarity| Beat::Card.begins(rarity);
    assert!(shown(Rarity::Common) < 2000, "most cans are Common");
    assert!(shown(Rarity::Legendary) < 5500);
}

#[test]
fn only_the_first_of_its_card_is_new() {
    let mut t = Tracker::default();
    for n in 0..3 {
        t.add(n % 2, 100 + n as i64);
    }
    for (n, rarity) in [Rarity::Rare, Rarity::Rare, Rarity::Rare]
        .into_iter()
        .enumerate()
    {
        t.cans[n].rarity = rarity;
    }
    let first = |t: &mut Tracker, n: usize| {
        let identity = t.cans[n].identity();
        t.start_reveal(identity, false).unwrap().first
    };
    assert!(first(&mut t, 0));
    assert!(first(&mut t, 1), "another flavour");
    assert!(!first(&mut t, 2), "the same card again");
    t.cans[2].rarity = Rarity::Mythic;
    assert!(first(&mut t, 2), "a rarity it never had");
}

#[test]
fn a_card_shows_its_face_only_once_it_has_formed() {
    let up: Vec<Beat> = Beat::ALL.into_iter().filter(|b| b.face_up()).collect();
    assert_eq!(up, [Beat::Card]);
    assert_eq!(Beat::Card.next(), None);
    assert_eq!(Beat::Clues.begins(Rarity::Common), 0);
    assert_eq!(
        Beat::Burst.begins(Rarity::Common),
        Beat::Clues.millis(Rarity::Common) + Beat::Hush.millis(Rarity::Common)
    );
}

#[test]
fn an_opening_knows_how_far_it_is_and_a_skip_moves_it_on() {
    let mut t = Tracker::default();
    t.add(0, 1);
    let identity = t.cans[0].identity();
    let rarity = t.cans[0].rarity();
    t.start_reveal(identity, false);
    assert_eq!(t.reveal.as_ref().unwrap().at(9.0), 0.0, "not seen yet");
    t.reveal_due(5.0);
    assert!((t.reveal.as_ref().unwrap().at(5.25) - 0.25).abs() < 0.001);
    t.skip_reveal();
    t.reveal_due(5.5);
    let card = Beat::Card.begins(rarity) as f32 / 1000.0;
    assert!((t.reveal.as_ref().unwrap().at(5.6) - card - 0.1).abs() < 0.001);
}

#[test]
fn a_reveal_goes_through_every_beat_once_and_ends() {
    let mut t = Tracker::default();
    t.add(0, 1);
    let identity = t.cans[0].identity();
    assert_eq!(t.reveal_due(5.0), None, "nothing is being opened");
    assert!(t.start_reveal(identity.clone(), false).is_some());
    let (mut clock, mut begun) = (5.0, 5.0);
    let mut seen = vec![t.reveal.as_ref().unwrap().beat];
    loop {
        let beat = *seen.last().unwrap();
        assert_eq!(t.hidden_can(), Some(identity.as_str()), "{beat:?}");
        let due = t.reveal_due(clock).unwrap();
        let rarity = t.cans[0].rarity();
        assert_eq!(due, begun + f64::from(beat.millis(rarity)) / 1000.0);
        assert_eq!(t.reveal_due(clock + 0.1), Some(due), "its time runs once");
        // The frame that moves it on comes a little late, and the next beat doesn't.
        (clock, begun) = (due + 0.004, due);
        match t.advance_reveal() {
            Some(next) => seen.push(next),
            None => break,
        }
    }
    assert_eq!(seen, Beat::ALL, "the card is opened once, not twice");
    assert!(t.reveal.is_none(), "it finishes on its own");
    assert_eq!(t.hidden_can(), None);
}

#[test]
fn a_skip_goes_to_the_card_and_a_second_one_ends_it() {
    let mut t = Tracker::default();
    t.add(0, 1);
    let identity = t.cans[0].identity();
    for beat in [Beat::Clues, Beat::Hush, Beat::Burst] {
        t.start_reveal(identity.clone(), false);
        while t.reveal.as_ref().unwrap().beat < beat {
            t.advance_reveal();
        }
        assert_eq!(t.skip_reveal(), Some(Beat::Card), "from {beat:?}");
        assert_eq!(t.skip_reveal(), None);
        assert!(t.reveal.is_none());
    }
    assert_eq!(t.skip_reveal(), None, "nothing left to skip");
}

#[test]
fn only_a_saved_card_can_be_opened() {
    assert!(
        Tracker::default()
            .start_reveal("nothing".into(), false)
            .is_none()
    );
}

#[test]
fn a_can_is_saved_with_its_roll_and_comes_back_the_same() {
    let dir = temp_dir("saved");
    let mut t = tracker(&dir);
    t.add(2, 100);
    t.add(2, 100);
    assert_eq!(t.cans.len(), 2);
    assert_eq!(t.cans[0].flavour, flavours()[2].id);
    assert_ne!(
        t.cans[0].id, t.cans[1].id,
        "two cans in one second are two cans"
    );
    assert_eq!(t.notice, Some(Notice::Added(t.cans[1].rarity)));
    assert_eq!(t.featured(), t.cans.last());
    assert_eq!(tracker(&dir).cans, t.cans);
}

#[test]
fn the_roll_key_is_made_once_and_kept() {
    let dir = temp_dir("key");
    let first = tracker(&dir).key;
    assert!(first.is_some());
    assert_eq!(tracker(&dir).key, first);
    assert_ne!(
        tracker(&temp_dir("key-other")).key,
        first,
        "each collection has its own"
    );
}

#[test]
fn the_roll_depends_on_the_key_and_the_can() {
    let roll = |key: u8, flavour, at, n| draw(&[key; 32], flavour, at, n);
    let base = roll(1, "original", 100, 1);
    assert_eq!(
        roll(1, "original", 100, 1),
        base,
        "the same inputs, the same card"
    );
    // Of 64 different cans, some must differ from the first; all equal would be no roll.
    assert!((2..66).any(|n| roll(1, "original", 100, n) != base));
    assert!((2..66).any(|key| roll(key, "original", 100, 1) != base));
}

#[test]
fn a_scanned_collection_moves_across_with_its_cards() {
    let dir = temp_dir("migrate");
    let file = path(&dir.join("settings.json"));
    let old = Connection::open(&file).unwrap();
    old.execute_batch(
        "CREATE TABLE cans (id INTEGER PRIMARY KEY, barcode TEXT NOT NULL, code TEXT NOT NULL,
                 copy INTEGER NOT NULL DEFAULT 0, flavour TEXT NOT NULL, at INTEGER NOT NULL,
                 UNIQUE (barcode, code, copy));
             CREATE TABLE barcodes (barcode TEXT PRIMARY KEY, flavour TEXT NOT NULL);
             INSERT INTO cans (barcode, code, copy, flavour, at)
                 VALUES ('5901234123457', 'L24123A', 0, 'mango-loco', 10),
                        ('5901234123457', 'L24123A', 1, 'mango-loco', 20),
                        ('', 'OLDCODE1', 0, 'original', 5);
             PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(old);
    let t = tracker(&dir);
    assert_eq!(t.load_error, None);
    assert_eq!(t.cans.len(), 3);
    assert_eq!(t.cans[1].at, 20);
    assert_eq!(
        (t.cans[0].rarity, t.cans[0].seed),
        legacy_roll("5901234123457", "L24123A", 0),
        "the card it was opened with"
    );
    assert_eq!(
        (t.cans[2].rarity, t.cans[2].seed),
        legacy_roll("", "OLDCODE1", 0)
    );
    // Opening it again moves nothing twice; the old tables stay as a backup.
    assert_eq!(tracker(&dir).cans.len(), 3);
    let db = Connection::open(&file).unwrap();
    let kept: i64 = db
        .query_row("SELECT COUNT(*) FROM scanned_cans", [], |row| row.get(0))
        .unwrap();
    assert_eq!(kept, 3);
}

#[test]
fn a_damaged_file_is_reported_and_never_overwritten() {
    let dir = temp_dir("damaged");
    let file = path(&dir.join("settings.json"));
    fs::write(&file, b"this is not a database at all").unwrap();
    let mut t = tracker(&dir);
    assert!(t.load_error.is_some());
    t.add(0, 100);
    assert!(t.cans.is_empty());
    assert_eq!(fs::read(&file).unwrap(), b"this is not a database at all");
}

#[test]
fn a_can_that_cant_be_saved_isnt_counted() {
    let dir = temp_dir("unsaved");
    let mut t = tracker(&dir);
    // A database without its tables, so every write fails.
    t.db = Some(Connection::open_in_memory().unwrap());
    t.add(0, 100);
    assert!(t.cans.is_empty());
    assert!(matches!(t.notice, Some(Notice::Failed(_))));
}

#[test]
fn favourites_come_first_then_the_latest_then_the_usual_order() {
    let mut cans = on_days(&[0, 1, 2, 3]);
    cans[0].flavour = "mango-loco".into();
    cans[1].flavour = "mango-loco".into();
    cans[2].flavour = "ultra-white".into();
    cans[3].flavour = "pacific-punch".into();
    let order: Vec<&str> = favourites(&cans, "")
        .iter()
        .map(|(index, _)| flavours()[*index].id)
        .collect();
    assert_eq!(&order[..3], ["mango-loco", "pacific-punch", "ultra-white"]);
    assert_eq!(order[3], flavours()[0].id, "never drunk: as listed");
    assert_eq!(order.len(), flavours().len());
    assert_eq!(favourites(&cans, "")[0].1, 2);
}

#[test]
fn a_search_keeps_flavours_whose_name_holds_every_word() {
    let names = |query| -> Vec<&str> {
        favourites(&[], query)
            .iter()
            .map(|(index, _)| flavours()[*index].name)
            .collect()
    };
    assert_eq!(
        names("MANGO"),
        ["Maxx Mango Matic", "Ultra Fiesta Mango", "Mango Loco"]
    );
    assert_eq!(names("ultra mango"), ["Ultra Fiesta Mango"]);
    assert_eq!(names("full throttle"), ["Top Speed"], "by another name");
    assert_eq!(names("m-80"), ["Ripper"]);
    assert!(names("no such drink").is_empty());
    assert_eq!(names("  ").len(), flavours().len());
}

#[test]
fn every_common_flavour_exists_and_the_catch_all_is_one() {
    for id in COMMON {
        assert!(flavour_by_id(id).is_some(), "{id}");
    }
    assert!(common(0), "Original");
    assert!(common(flavours().len() - 1), "Another Flavour");
    assert!(!common(flavours().len()));
    assert!(COMMON.len() < flavours().len() / 4, "a short list");
}

#[test]
fn caffeine_tops_out_within_the_hour_and_then_halves_every_half_life() {
    let hour = 3600;
    let cans = on_days(&[1000]);
    let caffeine = Caffeine::new(&cans, 1000);
    assert_eq!(caffeine.mg(999), 0.0, "nothing before the can");
    assert_eq!(caffeine.mg(1000), 0.0);
    // The gut is still passing it on when the can is empty: under half is in the blood.
    let emptied = 1000 + i64::from(DRINKING_MINUTES) * 60;
    assert!(caffeine.mg(emptied) > 40.0 && caffeine.mg(emptied) < 80.0);
    let (top_at, top) = (1000..1000 + 4 * hour)
        .step_by(60)
        .map(|at| (at, caffeine.mg(at)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    let after = top_at - 1000;
    assert!(after > 45 * 60 && after < 90 * 60, "top after {after} s");
    assert!(top > 128.0 && top < 142.0, "{top}");
    // Nothing is lost on the way: what the body clears adds up to the can.
    let leaving = std::f64::consts::LN_2 / (5.0 * 3600.0);
    let cleared: f64 = (0..60 * hour)
        .map(|second| f64::from(caffeine.mg(1000 + second)) * leaving)
        .sum();
    assert!((cleared - 160.0).abs() < 1.0, "{cleared}");
    // Well past the top the gut is empty and it is a plain half-life.
    let half_life = i64::from(CAFFEINE_HALF_LIFE_HOURS) * hour;
    let (late, later) = (1000 + 6 * hour, 1000 + 6 * hour + half_life);
    let ratio = caffeine.mg(later) / caffeine.mg(late);
    assert!((ratio - 0.5).abs() < 0.0001, "{ratio}");
}

#[test]
fn a_heavier_body_holds_caffeine_a_little_longer() {
    assert_eq!(caffeine_half_life_hours(None), 5.0);
    assert_eq!(caffeine_half_life_hours(Some(CAFFEINE_WEIGHT_KG)), 5.0);
    let (light, heavy) = (
        caffeine_half_life_hours(Some(50)),
        caffeine_half_life_hours(Some(110)),
    );
    assert!(light > 4.5 && light < 4.7, "{light}");
    assert!(heavy > 5.5 && heavy < 5.7, "{heavy}");
    // A weight from a hand-edited file is kept inside what the page offers.
    assert_eq!(
        caffeine_half_life_hours(Some(900)),
        caffeine_half_life_hours(Some(*CAFFEINE_WEIGHT_RANGE.end()))
    );
    let hour = 3600;
    let now = 100 * hour;
    let cans = on_days(&[now - 8 * hour]);
    let usual = Caffeine::new(&cans, now);
    let heavy = usual.clone().weighing(Some(110));
    assert!(heavy.mg(now) > usual.mg(now));
    assert!(heavy.falls_below(50.0, now) > usual.falls_below(50.0, now));
    assert_ne!(heavy, usual, "the chart is drawn again for it");
}

#[test]
fn sugar_and_energy_follow_the_flavour_and_breaks_are_counted() {
    assert_eq!(nutrition(flavour_or_other("original")), (55, 235));
    assert_eq!(nutrition(flavour_or_other("zero-sugar")), (0, 10));
    assert_eq!(nutrition(flavour_or_other("ultra-white")), (0, 10));
    assert_eq!(nutrition(flavour_or_other("mango-loco")), (42, 180));
    let day = |n: i64| date(2026, 1, 1) + Duration::days(n);
    let mut cans = on_days(&[0, 1, 6, 7]);
    cans[1].flavour = "ultra-white".into();
    let board = Board::new(&cans, day(7), day);
    assert_eq!((board.sugar_g, board.kcal), (165, 715));
    assert_eq!(board.longest_break, 4, "days 2 to 5");
    // The days since the last can count, but not today.
    assert_eq!(Board::new(&cans, day(20), day).longest_break, 12);
    assert_eq!(Board::new(&[], day(20), day).longest_break, 0);
}

#[test]
fn caffeine_adds_up_over_cans_and_forgets_old_ones() {
    let hour = 3600;
    let now = 100 * hour;
    let one = Caffeine::new(&on_days(&[now - 2 * hour]), now);
    let two = Caffeine::new(&on_days(&[now - 2 * hour, now - 2 * hour]), now);
    assert!((two.mg(now) - 2.0 * one.mg(now)).abs() < 0.001);
    // Two days on, a can is gone from the sum; one dated ahead counts from now.
    let old = Caffeine::new(&on_days(&[now - 48 * hour, now + hour]), now);
    assert_eq!(old.opened, [now]);
    assert_eq!(old.mg(now), 0.0);
    assert!(old.mg(now + hour) > 100.0);
}

#[test]
fn the_fall_under_a_level_is_found_to_the_second() {
    let hour = 3600;
    let now = 100 * hour;
    let caffeine = Caffeine::new(&on_days(&[now - hour]), now);
    let at = caffeine.falls_below(80.0, now).unwrap();
    assert!(caffeine.mg(at) < 80.0 && caffeine.mg(at - 1) >= 80.0);
    // The top of a single can is near 138 mg, an hour in: most of a half-life from there.
    assert!((at - now - 4 * hour).abs() < hour, "{}", at - now);
    assert_eq!(caffeine.falls_below(80.0, at + 1), None, "under it already");
    assert_eq!(caffeine.falls_below(0.0, now), None);
    assert_eq!(Caffeine::new(&[], now).falls_below(80.0, now), None);
    // A can only just opened, or just emptied, is under the level but on its way over
    // it: the fall is the one after its top, never a moment while it still rises.
    for ago in [60, 5 * 60, 25 * 60] {
        let fresh = Caffeine::new(&on_days(&[now - ago]), now);
        assert!(fresh.mg(now) < 80.0, "{ago} s in");
        let at = fresh.falls_below(80.0, now).unwrap();
        assert!(at > now + 3 * hour && fresh.mg(at) < 80.0 && fresh.mg(at - 1) >= 80.0);
    }
    let fresh = Caffeine::new(&on_days(&[now - 60]), now);
    assert_eq!(
        fresh.falls_below(200.0, now),
        None,
        "one can never gets there"
    );
}

#[test]
fn a_can_about_to_be_added_pushes_the_fall_back() {
    let hour = 3600;
    let now = 100 * hour;
    let caffeine = Caffeine::new(&on_days(&[now - 2 * hour]), now);
    let before = caffeine.falls_below(50.0, now).unwrap();
    let more = caffeine.clone().and_opened(now);
    assert_eq!(more.opened(), [now - 2 * hour, now]);
    assert!(more.falls_below(50.0, now).unwrap() > before);
    // Nothing in the system yet: the can alone sets when it's under again.
    let fresh = Caffeine::new(&[], now).and_opened(now);
    assert!(fresh.falls_below(50.0, now).unwrap() > now + 3 * hour);
}

#[test]
fn levels_are_asked_for_a_new_face_then_only_now_and_then() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let start = std::time::Instant::now();
    let mut levels = Levels::default();
    assert_eq!(levels.request(&[], start), None);
    assert_eq!(levels.request(&["ab01"], start), None, "a moment for more");
    let asked = levels
        .request(&["ab01", "", "zz"], start + LEVELS_SOON)
        .unwrap();
    assert_eq!(asked.uids, [STANDARD.encode([0xab, 0x01])]);
    assert_eq!(
        levels.request(&["ab01"], start + LEVELS_SOON),
        None,
        "one at a time"
    );
    levels.answer(Ok(api::CaffeineLevels {
        people: vec![api::CaffeinePerson {
            uid: STANDARD.encode([0xab, 0x01]),
            opened: vec![100],
        }],
    }));
    assert!(levels.of("AB01", 100 + 3600).unwrap().mg(100 + 3600) > 100.0);
    assert!(levels.of("ab02", 100).is_none());
    let later = start + LEVELS_SOON + StdDuration::from_secs(60);
    assert_eq!(levels.request(&["ab01"], later), None, "nothing new");
    levels.stale(later);
    assert!(levels.request(&["ab01"], later).is_none());
    assert!(levels.request(&["ab01"], later + LEVELS_SOON).is_some());
    levels.answer(Err(api::Problem {
        error: api::problem::SERVER.into(),
        message: String::new(),
        tries_left: None,
    }));
    assert!(levels.of("ab01", 200).is_some(), "a failure keeps it");
    let much_later = later + LEVELS_SOON + LEVELS_EVERY;
    assert!(levels.request(&["ab01"], much_later).is_some());
    // An older server has no such call yet; once it is updated the next round finds it.
    levels.answer(Err(api::Problem {
        error: api::problem::NOT_FOUND.into(),
        message: String::new(),
        tries_left: None,
    }));
    assert!(
        levels
            .request(&["ab01"], much_later + LEVELS_EVERY)
            .is_some()
    );
    // What is asked for is the uid as linking writes it, and the answer maps back.
    let asked = server_uid("ab01ff10").unwrap();
    assert!(same_uid(&asked, "ab01ff10"));
    assert_eq!(member_uid(&asked).as_deref(), Some("ab01ff10"));
}

#[test]
fn a_saved_can_of_a_dropped_flavour_still_shows() {
    let can = Can {
        id: 1,
        flavour: "discontinued".into(),
        at: 0,
        rarity: Rarity::Common,
        seed: 0,
    };
    assert_eq!(can.flavour().id, "other");
    assert_eq!(can.flavour_index(), flavours().len() - 1);
}

#[test]
fn every_flavour_has_a_unique_id() {
    let ids: HashSet<_> = flavours().iter().map(|f| f.id).collect();
    assert_eq!(ids.len(), flavours().len());
}

#[test]
fn a_streak_stays_alive_until_a_whole_day_is_missed() {
    let cans = on_days(&[0, 1, 2, 5, 6]);
    let last = date(2026, 1, 7);
    assert_eq!(board(&cans, last).current_streak, 2, "drank today");
    assert_eq!(
        board(&cans, last + Duration::days(1)).current_streak,
        2,
        "today isn't over"
    );
    assert_eq!(
        board(&cans, last + Duration::days(2)).current_streak,
        0,
        "yesterday was missed"
    );
    assert_eq!(board(&cans, last).longest_streak, 3);
}

#[test]
fn the_board_totals_cans_days_and_flavours() {
    let mut cans = on_days(&[0, 0, 0, 1]);
    cans[1].flavour = "ultra-white".into();
    let b = board(&cans, date(2026, 1, 2));
    assert_eq!(b.total, 4);
    assert_eq!(b.flavours, 2);
    assert_eq!(b.best_day, 3);
    assert_eq!(b.past_year, 4);
    assert_eq!(b.litres, 2.0);
    assert_eq!(b.caffeine_g, 0.64);
    assert_eq!(b.by_flavour[0].0.id, "original");
    assert_eq!(b.by_flavour[0].1, 3);
    assert_eq!(b.by_rarity.iter().sum::<u32>(), 4);
}

#[test]
fn the_past_year_stops_at_365_days() {
    let cans = on_days(&[0, 365]);
    let today = date(2026, 1, 1) + Duration::days(365);
    assert_eq!(board(&cans, today).past_year, 1);
    assert_eq!(board(&cans, today - Duration::days(1)).past_year, 1);
}

#[test]
fn an_empty_collection_has_an_empty_board() {
    let b = board(&[], date(2026, 1, 1));
    assert_eq!((b.total, b.current_streak, b.longest_streak), (0, 0, 0));
}

fn rolling(rarity: Rarity, n: usize, at: i64) -> Can {
    Can {
        id: n as i64 + 10 * rarity.index() as i64,
        flavour: "original".into(),
        at,
        rarity,
        seed: 0,
    }
}

#[test]
fn the_best_card_is_the_rarest_and_then_the_newest() {
    assert!(best(&[]).is_none());
    let rare = rolling(Rarity::Rare, 0, 1);
    let newer_rare = rolling(Rarity::Rare, 1, 2);
    let cans = [rolling(Rarity::Common, 0, 0), rare, newer_rare.clone()];
    assert_eq!(best(&cans), Some(&newer_rare));
    let mythic = rolling(Rarity::Mythic, 0, 0);
    let cans = [mythic.clone(), newer_rare];
    assert_eq!(best(&cans), Some(&mythic), "rarity beats age");
}

#[test]
fn back_climbs_from_a_flavour_to_the_list_to_the_overview() {
    assert_eq!(Section::Flavour(3).parent(), Some(Section::Flavours));
    assert_eq!(Section::Flavours.parent(), Some(Section::Overview));
    assert_eq!(Section::Overview.parent(), None);
}

#[test]
fn rare_cards_pulse_and_glow_longer_while_the_rest_just_glow() {
    let lit = |rarity| {
        Lit::new(Unboxed {
            rarity,
            flavour: "Ultra Gold".into(),
            number: 1,
        })
    };
    let ms = StdDuration::from_millis;
    let common = lit(Rarity::Common);
    assert!(!common.card.rare());
    assert_eq!(common.glow(ms(0)), Some(1.0));
    assert_eq!(common.glow(ms(700)), Some(1.0));
    assert_eq!(common.glow(ms(6_500)), Some(0.0));
    assert_eq!(common.glow(ms(7_000)), None);
    let legendary = lit(Rarity::Legendary);
    assert!(legendary.card.rare() && lit(Rarity::Mythic).card.rare());
    assert!(!lit(Rarity::Rare).card.rare());
    assert_eq!(legendary.glow(ms(0)), Some(1.0));
    assert_eq!(legendary.glow(ms(700)), Some(0.45));
    assert_eq!(legendary.glow(ms(9_500)), Some(0.0));
    assert_eq!(legendary.glow(ms(10_000)), None);
}

#[test]
fn a_linked_uid_matches_the_member_row_it_belongs_to() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let bytes = [0xab_u8, 0x01, 0xff, 0x10];
    let linked = STANDARD.encode(bytes);
    assert!(same_uid(&linked, "ab01ff10"));
    assert!(!same_uid(&linked, "ab01ff11"));
    assert!(!same_uid(&linked, ""));
    assert!(!same_uid("not base64!", "ab01ff10"));
}

#[test]
fn your_linked_key_matches_your_row_on_teamspeak_3_and_6() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::Digest;
    let key = tsproto_types::crypto::EccKeyPrivP256::create().to_pub();
    let ts3 = crate::client::uid_key(&STANDARD.decode(key.get_uid()).unwrap());
    let ts6 = crate::client::uid_key(&sha2::Sha256::digest(key.to_ts().as_bytes()));
    let mut t = Tracker::default();
    assert!(!t.linked_key(&key, &ts6), "signed out");
    t.me = Some(api::Me {
        id: 1,
        name: "me".into(),
        needs_name: false,
        email: "me@example.com".into(),
        hidden: false,
        imported: true,
        identities: vec![api::LinkedIdentity {
            uid: key.get_uid(),
            source: OWN_SOURCE.into(),
            linked_at: 0,
        }],
    });
    assert!(t.linked_key(&key, &ts3));
    assert!(t.linked_key(&key, &ts6.to_ascii_uppercase()));
    assert!(!t.linked(&ts6), "the uid alone can't tell on TeamSpeak 6");
    assert!(!t.linked_key(&key, "ab01ff10"), "someone else's row");
    let other = tsproto_types::crypto::EccKeyPrivP256::create().to_pub();
    assert!(!t.linked_key(&other, &ts6), "not linked");
}

#[test]
fn an_opened_card_reads_back_from_its_channel_line() {
    for rarity in Rarity::ALL {
        let unboxed = Unboxed {
            rarity,
            flavour: "Ultra Fiesta Mango".into(),
            number: 487,
        };
        assert_eq!(Unboxed::parse(&unboxed.announcement()), Some(unboxed));
    }
    assert_eq!(Unboxed::parse("opened a Legendary Ultra Gold (#1)"), None);
    assert_eq!(
        Unboxed::parse("\u{1F96B} opened a Shiny Ultra Gold (#1)"),
        None
    );
}
