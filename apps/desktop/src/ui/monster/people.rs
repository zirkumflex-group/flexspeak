//! The leaderboard, and someone else's board as they would see their own.

use chrono::NaiveDate;
use rune::{Color, El, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::send;
use super::super::icons;
use super::super::theme::{Theme, radius, rgb, size, ty};
use super::super::widgets::{Variant, button, choice, error_text, flush_end, muted, well};
use super::cards::hovering;
use super::collection;
use super::figures::{ByDay, figures, share_bar};
use super::words::local_date;
use super::year;
use crate::monster::{self, Board, Person, Ranking, Rarity, Section, Standing};
use crate::{App, Message};

/// A round badge with someone's initial.
fn avatar(t: &Theme, name: &str, diameter: f32, you: bool) -> El {
    let initial = name
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    el().size(diameter, diameter)
        .radius(diameter / 2.0)
        .fill(if you { t.accent } else { t.raised })
        .border(1.0, t.hairline)
        .center()
        .child(
            text(initial)
                .font(rune::TextStyle::new(diameter * 0.4, 600.0))
                .color(if you { t.on_accent } else { t.text }),
        )
        .a11y_hidden()
}

/// The colour of a place: the top three in their medals', darker on a light page.
fn medal(t: &Theme, place: usize) -> Color {
    let (dark, light) = match place {
        1 => (Rarity::Legendary.color(), 0xb87400),
        2 => (0xc9ced8, 0x7d8593),
        3 => (0xc98a55, 0xa4643a),
        _ => return t.faint,
    };
    rgb(if t.dark { dark } else { light })
}

/// A score as a figure, and what it counts.
fn score(ranking: Ranking, standing: Standing) -> (usize, &'static str) {
    match ranking {
        Ranking::Collection => (standing.cards, "different cards"),
        Ranking::Legendary => (standing.legendary, "Legendary cards"),
        Ranking::Flavours => (standing.flavours, "flavours"),
    }
}

/// Everyone with their place, best first. Ties share one.
fn placed<'a>(rows: &[&'a Person], ranking: Ranking) -> Vec<(usize, &'a Person)> {
    let mut placed: Vec<(usize, &Person)> = Vec::new();
    for (position, person) in rows.iter().enumerate() {
        let place = match placed.last() {
            Some((place, before))
                if before.standing.score(ranking) == person.standing.score(ranking) =>
            {
                *place
            }
            _ => position + 1,
        };
        placed.push((place, person));
    }
    placed
}

/// What lies between someone and the next place up, or the lead the first has.
fn distance(placed: &[(usize, &Person)], at: usize, ranking: Ranking) -> Option<String> {
    let of = |person: &Person| score(ranking, person.standing).0;
    let (place, person) = placed.get(at)?;
    if *place == 1 {
        let tied = placed.iter().filter(|(place, _)| *place == 1).count() > 1;
        if tied {
            return Some("Shares the lead".to_owned());
        }
        let (_, second) = placed.get(1)?;
        return Some(format!("{} ahead", of(person).saturating_sub(of(second))));
    }
    let (_, above) = placed[..at].iter().rev().find(|(other, _)| other < place)?;
    let behind = of(above).saturating_sub(of(person));
    Some(format!("{behind} behind {}", above.name))
}

/// Where someone stands, in a line: "#2 by collection. 9 behind Robin".
fn rank(placed: &[(usize, &Person)], at: usize, ranking: Ranking) -> Option<String> {
    let (place, _) = placed.get(at)?;
    let by = match ranking {
        Ranking::Collection => "collection",
        Ranking::Legendary => "Legendary cards",
        Ranking::Flavours => "flavours",
    };
    Some(match distance(placed, at, ranking) {
        Some(distance) => format!("#{place} by {by}. {distance}"),
        None => format!("#{place} by {by}"),
    })
}

/// What the ranking counts. The server leaves out cards it didn't roll itself, so your own
/// figure can be lower than your collection's.
fn counted(ranking: Ranking) -> String {
    match ranking {
        Ranking::Collection => format!(
            "Different cards out of {}, each flavour once at each rarity.",
            monster::cards()
        ),
        Ranking::Legendary => "Legendary cards. One in a hundred cans has one.".to_owned(),
        Ranking::Flavours => format!("Different flavours out of {}.", monster::flavours().len()),
    }
}

/// Everyone who shows on the leaderboard, ranked by their collection. A row opens that
/// person's board; your own opens the overview.
pub fn leaderboard(s: &App, t: &Theme) -> Vec<El> {
    let tracker = &s.monster;
    if !tracker.online() {
        return vec![
            muted(
                t,
                "This build has no collection server, so there is no leaderboard.",
            )
            .key("monster-leaderboard-local"),
        ];
    }
    let ranking = tracker.ranking;
    let options = [&icons::LAYOUT_GRID, &icons::SPARKLES, &icons::PALETTE]
        .into_iter()
        .zip(Ranking::ALL)
        .map(|(glyph, option)| (glyph, option.name(), Message::MonsterRanking(option)))
        .collect();
    let head =
        row()
            .w_full()
            .gap(16.0)
            .center_y()
            .flex_wrap()
            .child(row().grow(1.0).child(
                muted(t, counted(ranking)).help("Cards moved over from a computer don't count"),
            ))
            .child(choice(
                t,
                "monster-rank",
                "Rank by",
                options,
                Ranking::ALL.iter().position(|one| *one == ranking),
            ));

    let rows = monster::ranked(&tracker.people, ranking, !tracker.hidden);
    let placed = placed(&rows, ranking);
    let mut list = col().key("monster-leaderboard").w_full().gap(4.0);
    if placed.is_empty() {
        list = list.child(
            muted(
                t,
                if tracker.people_loading {
                    "Loading the leaderboard…"
                } else {
                    "Nobody shows on the leaderboard yet."
                },
            )
            .py(16.0),
        );
    }
    let best = placed
        .first()
        .map_or(1, |(_, person)| score(ranking, person.standing).0)
        .max(1);
    for (at, (place, person)) in placed.iter().enumerate() {
        list = list.child(entry(
            s,
            t,
            *place,
            person,
            best,
            distance(&placed, at, ranking),
        ));
    }
    let mut parts = vec![head, list];
    if let Some(problem) = &tracker.people_problem {
        parts.push(error_text(t, problem.clone()).key("monster-leaderboard-problem"));
    }
    if let Some(me) = tracker
        .me
        .as_ref()
        .filter(|me| me.needs_name && !tracker.hidden)
    {
        parts.push(
            row()
                .key("monster-needs-name")
                .w_full()
                .gap(size::GAP * 2.0)
                .center_y()
                .flex_wrap()
                .child(muted(t, format!("Others see you as {}.", me.name)).grow(1.0))
                .child(button(
                    t,
                    "monster-choose-name",
                    "Choose Username",
                    None,
                    Variant::Secondary,
                    Some(Message::Monster(crate::monster::Action::Rename)),
                )),
        );
    }
    parts.push(privacy(t, tracker.hidden));
    parts
}

/// Someone's row: their place, how far along the leader's bar they are, and what is between
/// them and the next place.
fn entry(
    s: &App,
    t: &Theme,
    place: usize,
    person: &Person,
    best: usize,
    distance: Option<String>,
) -> El {
    let ranking = s.monster.ranking;
    let (value, unit) = score(ranking, person.standing);
    let key = format!("monster-person-{}", person.user);
    let hovered = s.ui.can_hover.as_deref() == Some(key.as_str());
    let ink = if place <= 3 {
        medal(t, place)
    } else {
        t.accent
    };
    let mut name = row().gap(8.0).center_y().child(
        text(person.name.clone())
            .font(ty::SUBTITLE)
            .color(t.text)
            .min_w(0.0)
            .truncate(),
    );
    if person.you {
        name = name.child(
            el().px(7.0)
                .py(1.0)
                .radius(radius::PILL)
                .fill(t.accent.alpha(0.18))
                .child(text("You").font(ty::CAPTION).color(t.accent)),
        );
    }
    let standing = person.standing;
    let some = |count: usize, what: &str| match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    };
    let (cards, flavours) = (
        some(standing.cards, "card"),
        some(standing.flavours, "flavour"),
    );
    let rest = match ranking {
        Ranking::Collection => format!("{flavours}, {} Legendary", standing.legendary),
        Ranking::Legendary => format!("{cards}, {flavours}"),
        Ranking::Flavours => format!("{cards}, {} Legendary", standing.legendary),
    };
    let target = if person.you {
        Section::Overview
    } else {
        Section::Person(person.user)
    };
    row()
        .key(key.clone())
        .role("button")
        .label(format!("{}, place {place}, {value} {unit}", person.name))
        .w_full()
        .min_h(76.0)
        .px(18.0)
        .gap(18.0)
        .center_y()
        .radius(radius::CARD)
        .fill(if hovered {
            t.wash(0.07)
        } else if person.you {
            t.accent.alpha(0.08)
        } else {
            t.wash(0.03)
        })
        .cursor(rune::Cursor::Pointer)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_hover_change(hovering(key))
        .on_press(send(Message::MonsterShow(target)))
        .child(
            text(place.to_string())
                .font(ty::FIGURE_SMALL)
                .color(medal(t, place))
                .w(36.0)
                .a11y_hidden(),
        )
        .child(avatar(t, &person.name, 40.0, person.you))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(7.0)
                .child(
                    row()
                        .w_full()
                        .gap(12.0)
                        .items_baseline()
                        .child(name.grow(1.0).min_w(0.0))
                        .child(text(rest).font(ty::SMALL).color(t.faint)),
                )
                .child(
                    share_bar(t, value as f32 / best as f32, ink)
                        .w_full()
                        .h(6.0),
                ),
        )
        .child(
            col()
                .w(132.0)
                .items_end()
                .child(text(value.to_string()).font(ty::FIGURE_SMALL).color(t.text))
                .children(
                    distance.map(|line| text(line).font(ty::SMALL).color(t.faint).truncate()),
                ),
        )
        .child(
            icon(&icons::CHEVRON_RIGHT, 14.0)
                .color(t.faint)
                .a11y_hidden(),
        )
}

/// Who can see your board, and the way to change that.
fn privacy(t: &Theme, hidden: bool) -> El {
    let (line, key, label, variant) = if hidden {
        (
            "You're hidden. Others can't see your place or open your board.",
            "monster-show-me",
            "Show Me",
            Variant::Secondary,
        )
    } else {
        (
            "Anyone here can open your board and see your caffeine beside your name.",
            "monster-hide-me",
            "Hide Me",
            Variant::Ghost,
        )
    };
    let change = button(
        t,
        key,
        label,
        None,
        variant,
        Some(Message::MonsterHidden(!hidden)),
    );
    row()
        .w_full()
        .gap(size::GAP * 2.0)
        .center_y()
        .flex_wrap()
        .child(muted(t, line).grow(1.0))
        .child(if hidden { change } else { flush_end(change) })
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
    let ranking = tracker.ranking;
    let rows = monster::ranked(&tracker.people, ranking, !tracker.hidden);
    let placed = placed(&rows, ranking);
    let at = placed.iter().position(|(_, person)| person.user == user);
    let header = row()
        .key("monster-person")
        .w_full()
        .gap(16.0)
        .center_y()
        .child(avatar(t, name, 56.0, false))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(name.to_owned()).font(ty::DISPLAY).color(t.text))
                .children(
                    at.and_then(|at| rank(&placed, at, ranking))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn person(user: i64, cards: usize) -> Person {
        Person {
            user,
            name: format!("P{user}"),
            you: false,
            standing: Standing {
                cards,
                legendary: 0,
                flavours: 0,
            },
        }
    }

    #[test]
    fn ties_share_a_place_and_the_distance_goes_to_the_next_one_up() {
        let people = [person(1, 30), person(2, 24), person(3, 24), person(4, 9)];
        let rows: Vec<&Person> = people.iter().collect();
        let placed = placed(&rows, Ranking::Collection);
        assert_eq!(
            placed.iter().map(|(place, _)| *place).collect::<Vec<_>>(),
            [1, 2, 2, 4]
        );
        let said = |at| distance(&placed, at, Ranking::Collection).unwrap();
        assert_eq!(said(0), "6 ahead");
        assert_eq!(said(1), "6 behind P1");
        assert_eq!(said(2), "6 behind P1");
        assert_eq!(said(3), "15 behind P3");
        let ranked = |at, by| rank(&placed, at, by).unwrap();
        assert_eq!(
            ranked(3, Ranking::Collection),
            "#4 by collection. 15 behind P3"
        );
        assert_eq!(ranked(0, Ranking::Collection), "#1 by collection. 6 ahead");
    }

    #[test]
    fn a_shared_lead_and_a_board_of_one_say_so() {
        let people = [person(1, 30), person(2, 30)];
        let rows: Vec<&Person> = people.iter().collect();
        let both = placed(&rows, Ranking::Collection);
        assert_eq!(
            distance(&both, 1, Ranking::Collection).as_deref(),
            Some("Shares the lead")
        );
        let alone = placed(&rows[..1], Ranking::Collection);
        assert_eq!(distance(&alone, 0, Ranking::Collection), None);
    }
}
