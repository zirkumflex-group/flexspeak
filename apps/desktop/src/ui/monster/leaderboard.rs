//! The leaderboard: the month and the way to the ones before, the podium and everybody after it,
//! how the month went, and who won the earlier ones. Points are counted in `flexspeak_api::points`.

use rune::{Color, Cx, El, col, el, icon, row, text};

use super::super::can3d::{HOVERED, REDUCED};
use super::super::dispatch::send;
use super::super::icons;
use super::super::theme::{Theme, motion, radius, rgb, size, ty};
use super::super::widgets::{
    Variant, button, choice, error_text, icon_button, muted, switch_line, title,
};
use super::cards::{cabinet, dot, hovering, no_can, own_can};
use super::figures::share_bar;
use super::podium::{LEADERS, medal, podium, trophies};
use super::race;
use crate::monster::places::{Place, Won, distance, places, won};
use crate::monster::points::{Day, Month};
use crate::monster::{self, Action, Ranking, Rarity, Section, Tally, facts::thousands};
use crate::{App, Message};

/// The month it is, by the leaderboard's calendar.
pub fn this_month() -> Month {
    Month::of(crate::clock::timestamp())
}

/// What the leaderboard shows: a ranking, and the month of it.
#[derive(Clone, Copy)]
pub struct Shown {
    pub by: Ranking,
    pub month: Month,
    /// The month isn't over.
    pub running: bool,
}

impl Shown {
    pub fn now(s: &App) -> Self {
        let month = s.ui.monster.month.unwrap_or_else(this_month);
        Self {
            by: s.monster.ranking,
            month,
            running: month >= this_month(),
        }
    }

    /// What a score is a number of.
    pub fn unit(self, score: usize) -> &'static str {
        match (self.by, score) {
            (Ranking::Month | Ranking::Total, 1) => "point",
            (Ranking::Month | Ranking::Total, _) => "points",
            (Ranking::Flavours, 1) => "flavour",
            (Ranking::Flavours, _) => "flavours",
            (_, 1) => "card",
            (_, _) => "cards",
        }
    }
}

/// A month by its name, with the year only when it isn't this one.
pub fn month_name(month: Month) -> String {
    const NAMES: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let name = NAMES[(month.month as usize - 1).min(11)];
    if month.year == this_month().year {
        name.to_owned()
    } else {
        format!("{name} {}", month.year)
    }
}

/// The winners as a sentence has them: "Robin", "Robin and Kai", "Robin, Kai and Noor".
pub fn names(won: &Won) -> String {
    let names: Vec<&str> = won.winners.iter().map(|one| one.name.as_str()).collect();
    match names.split_last() {
        Some((last, [])) => (*last).to_owned(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Everyone who shows on the leaderboard, by the ranking picked. A place opens that person's
/// board; your own opens the overview.
pub fn view(s: &App, cx: &mut Cx<App>, t: &Theme, room: f32, reduced: bool) -> Vec<El> {
    let tracker = &s.monster;
    if !tracker.online() {
        return vec![
            muted(
                t,
                "This build has no Flexspeak server, so there is no leaderboard.",
            )
            .key("monster-leaderboard-local"),
        ];
    }
    let shown = Shown::now(s);
    let listed = !tracker.hidden;
    let places = places(&tracker.people, shown.by, shown.month, listed);
    let earlier = won(&tracker.people, this_month(), listed);
    let mut parts = vec![head(t, shown, &earlier)];
    parts.extend(nameless(s, t));
    // What went wrong stands below, and says enough.
    if places.is_empty() && tracker.people_problem.is_none() {
        parts.push(
            muted(
                t,
                if tracker.people_loading {
                    "Loading the leaderboard…"
                } else {
                    "Nobody shows on the leaderboard yet."
                },
            )
            .key("monster-leaderboard-none"),
        );
    }
    if !places.is_empty() {
        let mut board = col()
            .key("monster-leaderboard")
            .w_full()
            .gap(16.0)
            .child(podium(s, t, shown, &places, &earlier, room, reduced));
        let after: Vec<El> = (0..places.len())
            .filter(|at| *at >= LEADERS || places[*at].place.is_none())
            .map(|at| entry(s, t, shown, &places, &earlier, at, reduced))
            .collect();
        if !after.is_empty() {
            board = board.child(col().w_full().gap(4.0).children(after));
        }
        if matches!(shown.by, Ranking::Month | Ranking::Total) {
            board = board.child(worth(t));
        }
        parts.push(board);
    }
    if shown.by == Ranking::Month {
        parts.extend(race::race(s, cx, t, shown, &places));
    }
    if matches!(shown.by, Ranking::Month | Ranking::Total) && !earlier.is_empty() {
        parts.push(trophies(s, t, shown, &earlier, room, reduced));
    }
    if let Some(problem) = &tracker.people_problem {
        parts.push(error_text(t, problem.clone()).key("monster-leaderboard-problem"));
    }
    parts.push(privacy(t, tracker.hidden));
    parts
}

/// What is ranked, with the way through the months, and the other rankings.
fn head(t: &Theme, shown: Shown, earlier: &[Won]) -> El {
    let (name, line) = match shown.by {
        Ranking::Month => (month_name(shown.month), about_month(shown, earlier)),
        Ranking::Total => (
            "All Time".to_owned(),
            match earlier.last() {
                Some(first) => format!("Every month together, since {}", month_name(first.month)),
                None => "Every month together. This one is the first".to_owned(),
            },
        ),
        Ranking::Collection | Ranking::Legendary | Ranking::Flavours => (
            shown.by_name().to_owned(),
            format!(
                "Different cards out of {}, each flavour once at each rarity",
                monster::cards()
            ),
        ),
    };
    let mut name = text(name)
        .key("monster-leaderboard-title")
        .font(ty::DISPLAY)
        .color(t.text);
    let mut heading = row().gap(4.0).center_y();
    if shown.by == Ranking::Month && !earlier.is_empty() {
        // Wide enough for the longest month, so the arrows stay under the pointer.
        name = name.min_w(124.0);
        heading = heading.child(name).children(steps(t, shown, earlier));
    } else {
        heading = heading.child(name);
    }
    let options = [&icons::CALENDAR, &icons::HISTORY, &icons::LAYOUT_GRID]
        .into_iter()
        .zip(Ranking::ALL)
        .map(|(glyph, by)| {
            let name = Shown { by, ..shown }.by_name();
            (glyph, name, Message::MonsterRanking(by))
        })
        .collect();
    row()
        .key("monster-leaderboard-head")
        .w_full()
        .gap(16.0)
        .center_y()
        .flex_wrap()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .child(heading)
                .child(muted(t, line).help("Cards moved over from a computer don't count")),
        )
        .child(choice(
            t,
            "monster-rank",
            "Rank by",
            options,
            Ranking::ALL.iter().position(|one| *one == shown.by),
        ))
}

impl Shown {
    fn by_name(self) -> &'static str {
        match self.by {
            Ranking::Month => "Month",
            Ranking::Total => "All Time",
            Ranking::Collection => "Collection",
            Ranking::Legendary => "Legendary",
            Ranking::Flavours => "Flavours",
        }
    }
}

/// For how many days the winner of the month before stands beside this one.
const NEWS_DAYS: u32 = 7;

/// How much of the month is left, or who won it.
fn about_month(shown: Shown, earlier: &[Won]) -> String {
    if !shown.running {
        let won = earlier.iter().find(|won| won.month == shown.month);
        return match won {
            Some(won) if won.winners.len() > 1 => {
                format!("Shared by {}", names(won))
            }
            Some(won) => format!("Won by {}", names(won)),
            None => "Nobody had a can".to_owned(),
        };
    }
    let today = Day::of(crate::clock::timestamp());
    let left = match shown.month.days().saturating_sub(today.day) {
        0 => "The last day".to_owned(),
        1 => "1 day left".to_owned(),
        days => format!("{days} days left"),
    };
    // The news of the first days is who won the one before.
    let before = earlier
        .first()
        .filter(|won| won.month.next() == shown.month);
    match before.filter(|_| today.day <= NEWS_DAYS) {
        Some(won) => format!("{left}. {} won {}", names(won), month_name(won.month)),
        None => left,
    }
}

/// To the month before and the one after, over those nobody has points in.
fn steps(t: &Theme, shown: Shown, earlier: &[Won]) -> [El; 2] {
    let months = || earlier.iter().map(|won| won.month);
    let back = months().find(|month| *month < shown.month);
    let on = (!shown.running).then(|| {
        months()
            .filter(|month| *month > shown.month)
            .min()
            .unwrap_or_else(this_month)
    });
    let step = |key: &str, glyph, help: &str, to: Option<Month>| {
        let to = to.map(Message::MonsterMonth);
        icon_button(t, key, glyph, help, Variant::Ghost, to)
    };
    [
        step(
            "monster-month-back",
            &icons::CHEVRON_LEFT,
            "The month before",
            back,
        ),
        step(
            "monster-month-on",
            &icons::CHEVRON_RIGHT,
            "The month after",
            on,
        ),
    ]
}

/// What a can is worth, which is also what the colours in the bars are.
fn worth(t: &Theme) -> El {
    let scale = Rarity::ALL.map(|rarity| {
        row()
            .gap(6.0)
            .center_y()
            .child(dot(rgb(rarity.color()), 7.0))
            .child(text(rarity.name()).font(ty::SMALL).color(t.muted))
            .child(
                text(thousands(rarity.points()))
                    .font(ty::NUMERIC)
                    .color(t.text),
            )
    });
    row()
        .key("monster-worth")
        .w_full()
        .gap(18.0)
        .center_y()
        .flex_wrap()
        .child(muted(t, "Every can counts").grow(1.0))
        .child(
            row()
                .gap(16.0)
                .center_y()
                .flex_wrap()
                .children(scale)
                .role("img")
                .label("Points for each rarity"),
        )
}

/// A bar as long as someone's share of the leader's score, in the colours of what it is from.
pub fn score_bar(t: &Theme, shown: Shown, place: &Place, best: usize, ink: Color) -> El {
    let share = place.score as f32 / best.max(1) as f32;
    if !matches!(shown.by, Ranking::Month | Ranking::Total) {
        return share_bar(t, share, ink).w_full().h(6.0);
    }
    let cans: Tally = place.person.tally(shown.by, shown.month);
    let parts = cans.parts().filter(|(_, points)| *points > 0);
    let parts = parts.map(|(rarity, points)| {
        el().h_full()
            .w(0.0)
            .grow(points as f32)
            .fill(rgb(rarity.color()))
    });
    el().w_full()
        .h(6.0)
        .radius(3.0)
        .clip_rounded(3.0)
        .fill(t.wash(0.09))
        .child(
            row()
                .h_full()
                .w_frac(share.clamp(0.0, 1.0))
                .gap(1.5)
                .children(parts)
                .motion(motion::SETTLE),
        )
        .a11y_hidden()
}

/// Which cans a score is from, in words.
pub fn made_of(cans: Tally) -> String {
    let parts: Vec<String> = Rarity::ALL
        .into_iter()
        .rev()
        .filter(|rarity| cans.0[rarity.index()] > 0)
        .map(|rarity| format!("{} {}", cans.0[rarity.index()], rarity.name()))
        .collect();
    parts.join(", ")
}

/// What stands with a score: what is between it and the next place, and over all time the months
/// won, which say more.
pub fn beside_score(shown: Shown, places: &[Place], at: usize, won: &[Won]) -> Option<String> {
    let person = places[at].person;
    let months = won.iter().filter(|won| won.winners.contains(&person));
    match (shown.by, months.count()) {
        (Ranking::Total, 1) => Some("Won 1 month".to_owned()),
        (Ranking::Total, n @ 2..) => Some(format!("Won {n} months")),
        _ => distance(places, at),
    }
}

/// A mark behind your own name.
pub fn you(t: &Theme) -> El {
    el().px(7.0)
        .py(1.0)
        .radius(radius::PILL)
        .fill(t.accent.alpha(0.18))
        .child(text("You").font(ty::CAPTION).color(t.accent))
}

/// Where pressing somebody leads.
pub fn board_of(person: &monster::Person) -> Message {
    Message::MonsterShow(if person.you {
        Section::Overview
    } else {
        Section::Person(person.user)
    })
}

/// How a place is read out.
pub fn said(shown: Shown, place: &Place) -> String {
    let (name, score) = (&place.person.name, place.score);
    match place.place {
        Some(n) => format!("{name}, place {n}, {score} {}", shown.unit(score)),
        None => format!("{name}, no {} yet", shown.unit(0)),
    }
}

/// Someone who isn't on the podium: their place, their best can, how far along the leader's bar
/// they are, and what is between them and the next place.
fn entry(
    s: &App,
    t: &Theme,
    shown: Shown,
    places: &[Place],
    won: &[Won],
    at: usize,
    reduced: bool,
) -> El {
    let own = &places[at];
    let person = own.person;
    let key = format!("monster-person-{}", person.user);
    let hovered = s.ui.can_hover.as_deref() == Some(key.as_str());
    let best = person.best(shown.by, shown.month);
    let can = cabinet()
        .size(40.0, 48.0)
        .radius(radius::ROW)
        .center()
        .child(match best.as_ref().filter(|_| own.place.is_some()) {
            Some(can) if hovered && !reduced => own_can(can, 40.0, HOVERED),
            Some(can) => own_can(can, 40.0, REDUCED),
            None => no_can(40.0),
        });
    let name = row()
        .gap(8.0)
        .center_y()
        .min_w(0.0)
        .child(
            text(person.name.clone())
                .font(ty::SUBTITLE)
                .color(if own.place.is_some() { t.text } else { t.muted })
                .min_w(0.0)
                .truncate(),
        )
        .children(person.you.then(|| you(t)));
    let nothing = if shown.running || shown.by != Ranking::Month {
        "No points yet"
    } else {
        "No points"
    };
    let middle = col().grow(1.0).min_w(0.0).gap(7.0).child(name);
    let (middle, score) = if own.place.is_some() {
        let leader = places[0].score;
        (
            middle.child(score_bar(t, shown, own, leader, t.accent)),
            col()
                .w(132.0)
                .items_end()
                .child(
                    text(thousands(own.score as u32))
                        .font(ty::FIGURE_SMALL)
                        .color(t.text),
                )
                .children(
                    beside_score(shown, places, at, won)
                        .map(|line| text(line).font(ty::SMALL).color(t.faint).truncate()),
                ),
        )
    } else {
        (
            middle,
            col().child(text(nothing).font(ty::SMALL).color(t.faint)),
        )
    };
    let entry = row()
        .key(key.clone())
        .role("button")
        .label(said(shown, own))
        .w_full()
        .min_h(64.0)
        .px(18.0)
        .gap(16.0)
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
        .on_press(send(board_of(person)))
        .child(
            text(own.place.map_or("–".to_owned(), |place| place.to_string()))
                .font(ty::FIGURE_SMALL)
                .color(own.place.map_or(t.faint, |place| medal(t, place)))
                .w(30.0)
                .a11y_hidden(),
        )
        .child(can)
        .child(middle)
        .child(score)
        .child(
            icon(&icons::CHEVRON_RIGHT, 14.0)
                .color(t.faint)
                .a11y_hidden(),
        );
    let made_of = made_of(person.tally(shown.by, shown.month));
    if made_of.is_empty() || !matches!(shown.by, Ranking::Month | Ranking::Total) {
        entry
    } else {
        entry.help(made_of)
    }
}

/// Under which name others see you while you haven't chosen one, and the way to do that.
fn nameless(s: &App, t: &Theme) -> Option<El> {
    let me = s.monster.me.as_ref();
    let me = me.filter(|me| me.needs_name && !s.monster.hidden)?;
    let line = row()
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
            Some(Message::Monster(Action::Rename)),
        ));
    Some(line)
}

/// Who can see your board, and the way to change that.
fn privacy(t: &Theme, hidden: bool) -> El {
    let line = if hidden {
        "You're hidden. Others can't see your place or open your board."
    } else {
        "Anyone here can open your board and see your caffeine beside your name."
    };
    // The same switch as in Settings, by the same name.
    let change = switch_line(
        t,
        "monster-share",
        [&icons::EYE, &icons::EYE_OFF],
        "Share what you track",
        "Also in Settings, under Extras",
        !hidden,
        Message::MonsterHidden(!hidden),
    );
    row()
        .w_full()
        .gap(size::GAP * 2.0)
        .center_y()
        .flex_wrap()
        .child(muted(t, line).grow(1.0))
        .child(change)
}

/// A part's title over it.
pub fn part(t: &Theme, name: &str, body: El) -> El {
    col().w_full().gap(14.0).child(title(t, name)).child(body)
}
