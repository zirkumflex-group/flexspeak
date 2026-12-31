//! Someone else's board, as they would see their own.

use chrono::NaiveDate;
use rune::{El, col, row, text};
use rune_kit::Kit;

use super::super::can3d::REDUCED;
use super::super::theme::{Theme, ty};
use super::super::widgets::{error_text, muted, well};
use super::cards::{cabinet, own_can};
use super::collection;
use super::figures::{ByDay, figures};
use super::leaderboard::{Shown, month_name};
use super::words::{local_date, ordinal};
use super::year;
use crate::App;
use crate::monster::places::{Place, distance, places};
use crate::monster::{Board, Ranking};

/// Where someone stands, in a line: "2nd in December, 45 behind Robin".
fn rank(shown: Shown, places: &[Place], at: usize) -> Option<String> {
    let place = ordinal(places.get(at)?.place?);
    let of = match shown.by {
        Ranking::Month => format!("in {}", month_name(shown.month)),
        Ranking::Total => "of all time".to_owned(),
        Ranking::Collection => "by collection".to_owned(),
        Ranking::Legendary => "by Legendary cards".to_owned(),
        Ranking::Flavours => "by flavours".to_owned(),
    };
    Some(match distance(places, at) {
        Some(distance) => format!("{place} {of}, {}", distance.replacen("Shares", "shares", 1)),
        None => format!("{place} {of}"),
    })
}

/// Someone else's board and cards, as they'd see their own, without anything to change.
pub fn person(
    s: &App,
    t: &Theme,
    k: &Kit,
    user: i64,
    room: f32,
    today: NaiveDate,
    reduced: bool,
) -> Vec<El> {
    let tracker = &s.monster;
    let Some(visit) = tracker.visit.as_ref().filter(|visit| visit.user == user) else {
        return vec![muted(t, "This person is no longer on the leaderboard.")];
    };
    let known = tracker.people.iter().find(|person| person.user == user);
    let name = if visit.name.is_empty() {
        known.map_or("Someone", |person| person.name.as_str())
    } else {
        visit.name.as_str()
    };
    // Only where they stand: what the leaderboard counts of theirs can be less than the cards
    // below, which say themselves how many there are.
    let shown = Shown::now(s);
    let places = places(&tracker.people, shown.by, shown.month, !tracker.hidden);
    let at = places.iter().position(|one| one.person.user == user);
    // The can they have on the leaderboard.
    let best = known.and_then(|person| {
        person
            .best(shown.by, shown.month)
            .or_else(|| person.best(Ranking::Total, shown.month))
    });
    let can = best.map(|can| {
        cabinet()
            .size(56.0, 64.0)
            .center()
            .child(own_can(&can, 52.0, REDUCED))
    });
    let header = row()
        .key("monster-person")
        .w_full()
        .gap(16.0)
        .center_y()
        .children(can)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(name.to_owned()).font(ty::DISPLAY).color(t.text))
                .children(
                    at.and_then(|at| rank(shown, &places, at))
                        .map(|line| muted(t, line)),
                ),
        );
    if let Some(problem) = &visit.problem {
        return vec![
            header,
            error_text(t, problem.clone()).key("monster-person-problem"),
        ];
    }
    let Some(cans) = &visit.cans else {
        return vec![
            header,
            well(t)
                .key("monster-person-loading")
                .w_full()
                .padding(16.0)
                .child(muted(t, format!("Loading {name}'s board…"))),
        ];
    };
    let board = Board::new(cans, today, |at| local_date(at).unwrap_or(today));
    let mut by_day = ByDay::new();
    for can in cans {
        by_day
            .entry(local_date(can.at).unwrap_or(today))
            .or_default()
            .push(can);
    }
    vec![
        header,
        figures(s, t, k, &board, &by_day, false, today, room),
        year::with_flavours(s, t, &board, &by_day, false, today, room),
        collection::collection(s, t, cans, Some(user), room, reduced),
    ]
}
