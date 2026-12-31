use super::*;
use crate::monster::Rarity::{self, Common, Legendary, Rare, Uncommon};
use crate::monster::points::months;

/// 8 December 2026, 12:00 in Central Europe.
const NOON: i64 = 1_796_727_600;
const DAY: i64 = 86_400;

fn december() -> Month {
    Month::of(NOON)
}

fn person(user: i64, name: &str, cans: &[(i64, Rarity)]) -> Person {
    let rolled: Vec<api::Can> = (1..)
        .zip(cans)
        .map(|(id, (at, rarity))| api::Can {
            id,
            flavour: "original".into(),
            at: *at,
            rarity: *rarity,
            seed: 0,
            legacy: false,
        })
        .collect();
    let own: Vec<Can> = rolled.iter().cloned().map(Can::from).collect();
    Person {
        user,
        name: name.into(),
        you: user == 1,
        standing: standing(&own),
        months: months(&rolled),
    }
}

fn ranked_by(people: &[Person], by: Ranking) -> Vec<(Option<usize>, i64, usize)> {
    places(people, by, december(), true)
        .iter()
        .map(|one| (one.place, one.person.user, one.score))
        .collect()
}

/// What the page is for people who mostly have two a day, of the same flavour.
#[test]
fn every_can_of_a_day_counts_also_of_one_flavour() {
    let day = |cans: usize| -> Vec<(i64, Rarity)> {
        (0..5)
            .flat_map(|ago| (0..cans).map(move |n| (NOON - ago * DAY + n as i64 * 60, Common)))
            .collect()
    };
    let people = [
        person(2, "One", &day(1)),
        person(3, "Two", &day(2)),
        person(4, "Three", &day(3)),
    ];
    assert_eq!(
        ranked_by(&people, Ranking::Month),
        [(Some(1), 4, 1_500), (Some(2), 3, 1_000), (Some(3), 2, 500)]
    );
}

#[test]
fn a_month_starts_at_zero_and_all_time_keeps_what_was() {
    let people = [
        person(2, "Kai", &[(NOON - 30 * DAY, Legendary), (NOON, Common)]),
        person(3, "Noor", &[(NOON, Uncommon)]),
        person(4, "Alex", &[(NOON - 30 * DAY, Common)]),
    ];
    assert_eq!(
        ranked_by(&people, Ranking::Month),
        [(Some(1), 3, 250), (Some(2), 2, 100), (None, 4, 0)]
    );
    assert_eq!(
        ranked_by(&people, Ranking::Total),
        [(Some(1), 2, 2_600), (Some(2), 3, 250), (Some(3), 4, 100)]
    );
    let won = won(&people, december(), true);
    assert_eq!(won.len(), 1, "this month isn't won yet");
    assert_eq!(won[0].month.to_string(), "2026-11");
    assert_eq!(won[0].winners, [&people[0]]);
    assert_eq!((won[0].points, won[0].best.rarity), (2_500, Legendary));
    // Their best can is of the month that is shown.
    let best = |by| people[0].best(by, december()).unwrap().rarity;
    assert_eq!(best(Ranking::Month), Common);
    assert_eq!(best(Ranking::Total), Legendary);
}

#[test]
fn ties_share_a_place_and_the_distance_goes_to_the_next_one_up() {
    let people = [
        person(1, "Sam", &[(NOON, Legendary)]),
        person(2, "Robin", &[(NOON, Rare)]),
        person(3, "Kai", &[(NOON, Rare)]),
        person(4, "Noor", &[(NOON, Common)]),
        person(5, "Alex", &[(NOON - 40 * DAY, Common)]),
    ];
    let board = places(&people, Ranking::Month, december(), true);
    let said = |at| distance(&board, at);
    let placed: Vec<_> = board.iter().map(|one| one.place).collect();
    assert_eq!(placed, [Some(1), Some(2), Some(2), Some(4), None]);
    assert_eq!(said(0).as_deref(), Some("2,000 ahead"));
    assert_eq!(said(1).as_deref(), Some("2,000 behind Sam"));
    assert_eq!(said(2).as_deref(), Some("2,000 behind Sam"));
    assert_eq!(said(3).as_deref(), Some("400 behind Kai"));
    assert_eq!(said(4), None);

    let shared = places(&people[1..3], Ranking::Month, december(), true);
    assert_eq!(distance(&shared, 0).as_deref(), Some("Shares the lead"));
    assert_eq!(distance(&shared, 1).as_deref(), Some("Shares the lead"));
    let alone = places(&people[..1], Ranking::Month, december(), true);
    assert_eq!(distance(&alone, 0), None);
}

/// Your collection with these cans, the last of them just added.
fn added(cans: &[(i64, Rarity)]) -> Tracker {
    let mut tracker = Tracker {
        server: Some("https://example.com".into()),
        ..Tracker::default()
    };
    for (id, (at, rarity)) in (1..).zip(cans) {
        tracker.cans.push(Can {
            id,
            flavour: "original".into(),
            at: *at,
            rarity: *rarity,
            seed: 0,
        });
        tracker.notice = Some(Notice::Added(*rarity));
    }
    tracker
}

#[test]
fn a_new_can_says_its_points_and_whom_they_took_you_past() {
    let before = [(NOON, Common), (NOON + 60, Common)];
    let after = [before[0], before[1], (NOON + 120, Rare)];
    let others = [
        person(2, "Robin", &[(NOON, Rare), (NOON, Uncommon)]),
        person(3, "Kai", &[(NOON, Uncommon)]),
        person(4, "Noor", &[(NOON, Common), (NOON, Common)]),
    ];
    let mut tracker = added(&after);
    let gain = |tracker: &Tracker| tracker.gain(tracker.cans.last().unwrap()).unwrap();
    assert_eq!((gain(&tracker).points, gain(&tracker).place), (500, None));

    // A list from before the can says nothing of where you are now.
    tracker.people = vec![person(1, "Sam", &before)];
    tracker.people.extend(others.clone());
    assert_eq!(gain(&tracker).place, None);

    tracker.people[0] = person(1, "Sam", &after);
    let now = gain(&tracker);
    assert_eq!((now.points, now.place), (500, Some(2)));
    assert_eq!(now.passed.as_deref(), Some("Kai"), "the first of two");

    // Only the newest one tells, and only while it is news.
    assert_eq!(tracker.gain(&tracker.cans[0]), None);
    tracker.hidden = true;
    assert_eq!(gain(&tracker).place, None, "hidden people have no place");
    tracker.notice = None;
    assert_eq!(tracker.gain(tracker.cans.last().unwrap()), None);
}
