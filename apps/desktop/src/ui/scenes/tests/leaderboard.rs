//! The leaderboard and other people's boards.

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
        Some(&Effect::Leaderboard(Ranking::Collection)),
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
    assert_eq!(rt.state.monster.ranking, Ranking::Legendary);
    assert_eq!(
        rt.state.monster.sent,
        [Effect::Leaderboard(Ranking::Legendary)]
    );
}

#[test]
fn the_leaderboard_never_ranks_by_cans_drunk() {
    use crate::monster::{Can, Person, Ranking, ranked, standing};
    let can = |flavour: &str, n: i64| Can {
        id: n,
        flavour: flavour.into(),
        at: 0,
        rarity: crate::monster::Rarity::Common,
        seed: 0,
    };
    // A hundred cans of one flavour against three different flavours.
    let heavy: Vec<Can> = (0..100).map(|n| can("original", n)).collect();
    let varied: Vec<Can> = ["original", "ultra-gold", "mango-loco"]
        .iter()
        .enumerate()
        .map(|(n, flavour)| can(flavour, n as i64))
        .collect();
    let people = [
        Person {
            user: 1,
            name: "Heavy".into(),
            you: false,
            standing: standing(&heavy),
        },
        Person {
            user: 2,
            name: "Varied".into(),
            you: false,
            standing: standing(&varied),
        },
    ];
    assert_eq!(ranked(&people, Ranking::Flavours, true)[0].user, 2);
}

/// The server lists every account, also those that only keep settings.
#[test]
fn only_people_with_a_card_are_on_the_leaderboard() {
    fn scene(s: &mut App) {
        monster_leaderboard(s);
        for person in &mut s.monster.people {
            if matches!(person.user, 1 | 4) {
                person.standing = crate::monster::standing(&[]);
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
    click(&mut rt, "monster-share");
    settle(&mut rt);
    assert_eq!(rt.state.monster.sent, [Effect::Hide(true)]);
    assert!(rt.find("monster-person-1").is_none(), "at once");
    assert!(says(&rt, "You're hidden."));
    click(&mut rt, "monster-share");
    settle(&mut rt);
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
