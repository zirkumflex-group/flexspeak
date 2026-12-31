//! The leaderboard with its months and podium, and other people's boards.

use super::*;

#[test]
fn a_leaderboard_row_opens_that_persons_board_and_back_returns() {
    use crate::monster::{Answer, Effect, Ranking, Section, api};
    let mut rt = runtime(monster_leaderboard, (1100.0, 1200.0));
    settle(&mut rt);
    click(&mut rt, "monster-person-3");
    settle(&mut rt);
    assert_eq!(rt.state.monster.section, Section::Person(3));
    assert_eq!(rt.state.monster.sent, [Effect::Person(3)]);
    assert!(rt.find("monster-person-loading").is_some());
    let cans = scene_cans(3);
    deliver(
        &mut rt,
        crate::Message::MonsterAnswer(Answer::Person(
            3,
            Ok(api::Collection {
                user: 3,
                name: "Kai".into(),
                cans: cans
                    .iter()
                    .map(|can| api::Can {
                        id: can.id,
                        flavour: can.flavour.clone(),
                        at: can.at,
                        rarity: can.rarity,
                        seed: can.seed,
                        legacy: false,
                    })
                    .collect(),
            }),
        )),
    );
    settle(&mut rt);
    assert!(rt.find("monster-person-loading").is_none());
    assert!(rt.find("monster-person").is_some());
    // Someone else's cards open large too, but can't be put in your cabinet.
    let selected = rt.state.monster.selected.clone();
    let card = format!("card-{}", cans.last().unwrap().identity());
    scroll_into_view(&mut rt, "monster-scroll-person-3", &card);
    click(&mut rt, &card);
    assert!(viewer_open(&rt));
    assert!(rt.find("viewer-on").is_some(), "on to the next one");
    assert!(rt.find("viewer-feature").is_none());
    assert!(rt.find("viewer-replay").is_none());
    key(&mut rt, rune::Key::Escape, false);
    settle(&mut rt);
    assert!(rt.state.ui.monster.viewing.is_none());
    assert_eq!(rt.state.monster.section, Section::Person(3));
    assert_eq!(rt.state.monster.selected, selected);
    let back = rt.state.back();
    rt.state.update(back);
    settle(&mut rt);
    assert_eq!(rt.state.monster.section, Section::Leaderboard);
    assert_eq!(
        rt.state.monster.sent.last(),
        Some(&Effect::Leaderboard(Ranking::Month)),
        "back to a fresh leaderboard"
    );
}

#[test]
fn changing_the_ranking_asks_the_server_again() {
    use crate::monster::{Effect, Ranking};
    let mut rt = runtime(monster_leaderboard, (1100.0, 1200.0));
    settle(&mut rt);
    click(&mut rt, "monster-rank-1");
    settle(&mut rt);
    assert_eq!(rt.state.monster.ranking, Ranking::Total);
    assert_eq!(rt.state.monster.sent, [Effect::Leaderboard(Ranking::Total)]);
}

/// A month looked at stays through a visit to somebody's board, and no longer than that.
#[test]
fn an_earlier_month_is_a_press_away_and_stays_for_a_visit() {
    use crate::monster::points::Day;
    let title = |rt: &Runtime<App>| {
        let all = rt.elements().into_iter();
        let mut titles = all.filter(|e| e.key.as_deref() == Some("monster-leaderboard-title"));
        titles.next().and_then(|e| e.text).expect("a title")
    };
    let mut rt = runtime(monster_leaderboard, (1100.0, 1200.0));
    settle(&mut rt);
    assert_eq!(title(&rt), "December");
    // By its own calendar: the scene's evening is the 9th there, west of here.
    let today = Day::of(crate::clock::timestamp()).day;
    assert!(says(&rt, &format!("{} days left", 31 - today)));
    click(&mut rt, "monster-month-back");
    settle(&mut rt);
    assert_eq!(title(&rt), "November");
    assert!(says(&rt, "Won by Sam"));
    click(&mut rt, "monster-person-3");
    settle(&mut rt);
    assert!(says(&rt, "in November"));
    click(&mut rt, "monster-tab-leaderboard");
    settle(&mut rt);
    assert_eq!(title(&rt), "November");
    click(&mut rt, "monster-month-on");
    settle(&mut rt);
    assert_eq!(title(&rt), "December");
    // A winner's can leads to their month, from another ranking too.
    click(&mut rt, "monster-rank-1");
    settle(&mut rt);
    assert_eq!(title(&rt), "All Time");
    scroll_into_view(&mut rt, "monster-scroll-leaderboard", "monster-won-2026-10");
    click(&mut rt, "monster-won-2026-10");
    settle(&mut rt);
    assert_eq!(title(&rt), "October");
    let top = |key: &str| rt.presented(key).expect(key).0[1];
    let (view, head) = (
        top("monster-scroll-leaderboard"),
        top("monster-leaderboard-head"),
    );
    assert!(head >= view, "and to the top, where the month is");
    // Anywhere else on the page and back again, it is this month.
    for tab in ["monster-tab-overview", "monster-tab-leaderboard"] {
        click(&mut rt, tab);
        settle(&mut rt);
    }
    assert_eq!(title(&rt), "December");
}

/// Days are read off the race by the pointer, or by the arrow keys.
#[test]
fn the_race_says_who_had_how_many_on_a_day() {
    let mut rt = runtime(monster_leaderboard_past, (1100.0, 1400.0));
    rt.state.ui.monster.race_day = None;
    rt.invalidate();
    settle(&mut rt);
    scroll_into_view(&mut rt, "monster-scroll-leaderboard", "monster-race");
    assert!(rt.find("monster-race-reading").is_none());
    let ([x, y, _, _], _) = rt.presented("monster-race").unwrap();
    rt.pointer_move(x + 2.0, y + 60.0);
    settle(&mut rt);
    assert_eq!(rt.state.ui.monster.race_day, Some(1));
    assert!(says(&rt, "1 October"));
    rt.pointer_down(x + 2.0, y + 60.0);
    rt.pointer_up(x + 2.0, y + 60.0);
    key(&mut rt, rune::Key::Right, false);
    settle(&mut rt);
    assert_eq!(rt.state.ui.monster.race_day, Some(2));
    key(&mut rt, rune::Key::End, false);
    settle(&mut rt);
    assert!(says(&rt, "31 October"));
    rt.pointer_move(1.0, 1.0);
    settle(&mut rt);
    assert!(rt.find("monster-race-reading").is_none());
}

#[test]
fn the_first_three_stand_on_the_podium_and_a_step_without_anybody_is_open() {
    let mut rt = runtime(monster_leaderboard, (1100.0, 1200.0));
    settle(&mut rt);
    let left = |rt: &Runtime<App>, key: &str| rt.presented(key).expect(key).0[0];
    // Robin is second, on the left of you, and Noor third.
    let [second, first, third] = ["2", "1", "4"].map(|n| left(&rt, &format!("monster-person-{n}")));
    assert!(second < first && first < third);
    assert!(rt.find("monster-podium-1").is_none());

    let mut rt = runtime(monster_leaderboard_begun, (1100.0, 1200.0));
    settle(&mut rt);
    assert!(rt.find("monster-podium-1").is_some());
    assert!(rt.find("monster-podium-2").is_some());
    assert!(
        says(&rt, "No points yet"),
        "you are in the list all the same"
    );
    assert!(rt.find("monster-race").is_none(), "no race on one's own");
}

#[test]
fn a_new_cans_points_wait_for_its_card() {
    let mut rt = runtime(monster_points, (1100.0, 1200.0));
    settle(&mut rt);
    assert!(says(&rt, "+2,500"));
    assert!(says(&rt, "points · 1st now, past Robin"));
    // While it is being opened they would give it away.
    let newest = rt.state.monster.cans.last().unwrap().identity();
    rt.state.monster.start_reveal(newest, false);
    rt.invalidate();
    run(&mut rt, 2, 1.0 / 30.0);
    assert!(!says(&rt, "+2,500"));
}

/// The server lists every account, also those that only keep settings.
#[test]
fn only_people_with_a_card_are_on_the_leaderboard() {
    fn scene(s: &mut App) {
        monster_leaderboard(s);
        for person in &mut s.monster.people {
            if matches!(person.user, 1 | 4) {
                person.standing = crate::monster::standing(&[]);
                person.months.clear();
            }
        }
    }
    let mut rt = runtime(scene, (1100.0, 1200.0));
    settle(&mut rt);
    assert!(rt.find("monster-person-3").is_some());
    assert!(rt.find("monster-person-4").is_none());
    assert!(rt.find("monster-person-1").is_some(), "you are, to hide");
}

#[test]
fn hiding_takes_you_off_the_leaderboard() {
    use crate::monster::Effect;
    let mut rt = runtime(monster_leaderboard, (1100.0, 1200.0));
    settle(&mut rt);
    assert!(rt.find("monster-person-1").is_some());
    // By the name the same switch has in Settings.
    assert!(says(&rt, "Share what you track"));
    let share = |rt: &mut Runtime<App>| {
        scroll_into_view(rt, "monster-scroll-leaderboard", "monster-share");
        click(rt, "monster-share");
        settle(rt);
    };
    share(&mut rt);
    assert_eq!(rt.state.monster.sent, [Effect::Hide(true)]);
    assert!(rt.find("monster-person-1").is_none(), "at once");
    assert!(says(&rt, "You're hidden."));
    share(&mut rt);
    assert_eq!(rt.state.monster.sent.last(), Some(&Effect::Hide(false)));
    assert!(rt.find("monster-person-1").is_some());
}

#[test]
fn someone_elses_flavours_light_their_days_but_lead_nowhere() {
    use crate::monster::Section;
    let mut rt = runtime(monster_person, (1400.0, 1500.0));
    settle(&mut rt);
    let visit = rt.state.monster.visit.as_ref().unwrap();
    let (favourite, _) = crate::monster::favourites(visit.cans.as_ref().unwrap(), "")[0];
    let id = crate::monster::flavours()[favourite].id;
    let row = format!("legend-{id}");
    hover(&mut rt, &row);
    assert_eq!(rt.state.ui.monster.lit, Some(id));
    // A flavour's page is about your own cans.
    click(&mut rt, &row);
    assert_eq!(rt.state.monster.section, Section::Person(3));
    assert!(rt.find("legend-others").is_none());
    // Nothing here speaks to you as if the cans were yours.
    let said: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(said.iter().any(|line| line == "Most Drunk Flavours"));
    for line in &said {
        let yours = ["You're on it", "Your first", "Add one"];
        assert!(!yours.iter().any(|with| line.contains(with)), "{line}");
    }
}

/// Nothing is known of who is on it then.
#[test]
fn a_leaderboard_that_failed_to_load_only_says_that() {
    let mut rt = runtime(monster_leaderboard_failed, (1100.0, 900.0));
    settle(&mut rt);
    assert!(says(&rt, "Can't reach the Flexspeak server."));
    assert!(!says(&rt, "Nobody shows on the leaderboard yet."));
}

/// A rarity picked in your own collection says nothing about somebody else's.
#[test]
fn another_persons_collection_opens_unfiltered() {
    let mut rt = runtime(monster_leaderboard, (1100.0, 1200.0));
    rt.state.ui.monster.rarity = Some(crate::monster::Rarity::Legendary);
    settle(&mut rt);
    click(&mut rt, "monster-person-3");
    assert_eq!(rt.state.ui.monster.rarity, None);
}
