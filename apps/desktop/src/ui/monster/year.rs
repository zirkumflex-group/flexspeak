//! The last year as a square for each day, and the flavours you drink most, which light their
//! own days up in it when you point at them.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use rune::{Color, Cursor, El, TextStyle, Tx, col, el, row, text};

use super::super::icons;

use super::super::dispatch::send;
use super::super::theme::{Theme, motion, radius, rgb, size, ty};
use super::super::widgets::choice_with_help;
use super::cards::{dot, flavour_can, flavour_ink};
use super::figures::{ByDay, what};
use super::words::{cans, date_range, day, days, percent, short_date};
use super::{Look, Page, act, fact};
use crate::monster::{self, Board, Flavour, Rarity, Section, flavours};
use crate::trackers::habit;
use crate::{App, Message};

/// What the colour of a day says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Shading {
    /// How many cans it had.
    #[default]
    Cans,
    /// Which flavours they were.
    Flavours,
    /// The best card you pulled.
    Cards,
}

impl Shading {
    const ALL: [Self; 3] = [Self::Cans, Self::Flavours, Self::Cards];
}

const CELL_GAP: f32 = 3.0;
/// A day's square is between these, as large as the room and the weeks let it be.
const CELL: std::ops::RangeInclusive<f32> = 9.0..=18.0;
const WEEKDAYS: f32 = 34.0;
/// A month is named where its weeks leave this much, so that no two names touch.
const MONTH: f32 = 28.0;
/// The least room for the bars at the end of each row of the grid, one for each weekday, and
/// how far they are from it.
const TOTALS: f32 = 78.0;
const TOTALS_GAP: f32 = 14.0;
/// Someone who started lately sees at least half a year, in larger squares; it grows to a
/// whole one.
const WEEKS: std::ops::RangeInclusive<i64> = 26..=53;
/// The height of the line a section's title stands on, beside its controls.
const HEAD: f32 = size::CONTROL + 4.0;
/// How many of the flavours you drink most are named.
const RANKED: usize = 5;
/// From this width on, those flavours stand beside the year instead of under it.
const BESIDE: f32 = 1120.0;
const FLAVOURS_WIDTH: f32 = 380.0;

/// The year, and beside or under it the flavours drunk most: `mine`, or someone else's.
pub fn with_flavours(
    s: &App,
    t: &Theme,
    board: &Board,
    by_day: &ByDay,
    mine: bool,
    today: NaiveDate,
    room: f32,
) -> El {
    if room >= BESIDE {
        let gap = 48.0;
        row()
            .w_full()
            .gap(gap)
            .items_start()
            .child(year(
                s,
                t,
                board,
                by_day,
                None,
                today,
                room - gap - FLAVOURS_WIDTH,
            ))
            .child(most_drunk(t, board, mine).w(FLAVOURS_WIDTH))
    } else {
        col()
            .w_full()
            .gap(32.0)
            .child(year(s, t, board, by_day, None, today, room))
            .child(most_drunk(t, board, mine).w_full())
    }
}

/// The year on its own, `w` points wide: of all your cans, or of one flavour's, in its colour.
pub fn year(
    s: &App,
    t: &Theme,
    board: &Board,
    by_day: &ByDay,
    of: Option<&Flavour>,
    today: NaiveDate,
    w: f32,
) -> El {
    // One flavour's days would all be the same colour.
    let shading = match s.ui.monster.shading {
        Shading::Flavours if of.is_some() => Shading::Cans,
        shading => shading,
    };
    let ink = of.map_or(t.accent, |flavour| flavour_ink(t, flavour));
    // What the grid adds up to is about the same year, however long you have been at it.
    let days = habit::last_year(&board.days, today);
    let choice = shading_choice(t, shading, of.is_none());
    let head = row()
        .w_full()
        .min_h(HEAD)
        .gap(12.0)
        .center_y()
        .flex_wrap()
        .child(
            text(format!(
                "{} in the Last Year",
                capital(cans(board.past_year))
            ))
            .font(ty::TITLE)
            .color(t.text),
        )
        .child(el().grow(1.0))
        .child(choice);
    col()
        .key("monster-heatmap")
        .w(w)
        .gap(12.0)
        .child(head)
        .child(grid(s, t, &days, by_day, (shading, ink), today, w))
        .child(habits(t, &days, by_day, today))
}

fn capital(line: String) -> String {
    line.replace(" cans", " Cans").replace(" can", " Can")
}

fn shading_choice(t: &Theme, shading: Shading, flavours: bool) -> El {
    let offered = || {
        Shading::ALL
            .into_iter()
            .filter(move |one| flavours || *one != Shading::Flavours)
    };
    let options = offered().map(|one| {
        let (glyph, name, help) = match one {
            Shading::Cans => (&icons::CAN, "Cans", "Stronger the more cans a day had"),
            Shading::Flavours => (
                &icons::PALETTE,
                "Flavours",
                "Each day in the colours of its cans",
            ),
            Shading::Cards => (&icons::SPARKLES, "Cards", "The best card of each day"),
        };
        (glyph, name, help, Message::MonsterLook(Look::Shading(one)))
    });
    choice_with_help(
        t,
        "monster-shading",
        "What the colours of the year say",
        options.collect(),
        offered().position(|one| one == shading),
    )
}

/// How many weeks the grid shows, how large a day is, and how wide the weekday bars are: all
/// of the room is used, and in a narrow window it goes to the days.
fn measure(w: f32, since: i64) -> (i64, f32, Option<f32>) {
    let totals = (w >= 460.0).then_some(TOTALS);
    let room = w - WEEKDAYS - totals.unwrap_or(0.0) + CELL_GAP;
    let known = since.clamp(*WEEKS.start(), *WEEKS.end());
    let cell = (room / known as f32 - CELL_GAP)
        .floor()
        .clamp(*CELL.start(), *CELL.end());
    // More weeks than there are cans for fill the room, and fewer than a year have to do where
    // even the smallest squares don't fit.
    let weeks = ((room / (cell + CELL_GAP)).floor() as i64).clamp(4, *WEEKS.end());
    let left = room - weeks as f32 * (cell + CELL_GAP);
    (weeks, cell, totals.map(|least| least + left.max(0.0)))
}

/// Weeks from left to right, Monday at the top so that the weekend is together, today in the
/// last column. Every weekday's own bar closes its row.
fn grid(
    s: &App,
    t: &Theme,
    days: &BTreeMap<NaiveDate, u32>,
    by_day: &ByDay,
    (shading, ink): (Shading, Color),
    today: NaiveDate,
    w: f32,
) -> El {
    let monday =
        |day: NaiveDate| day - Duration::days(i64::from(day.weekday().num_days_from_monday()));
    let this_monday = monday(today);
    let began = by_day.keys().next().copied();
    let since = began.map_or(0, |first| (this_monday - monday(first)).num_weeks() + 1);
    let (weeks, cell, totals) = measure(w, since);
    let totals = totals.filter(|_| began.is_some());
    let step = cell + CELL_GAP;
    let first = this_monday - Duration::weeks(weeks - 1);
    let lit = s.ui.monster.lit;

    let mut columns = row().gap(CELL_GAP);
    let mut months: Vec<(NaiveDate, usize)> = Vec::new();
    for week in 0..weeks {
        let monday = first + Duration::weeks(week);
        match months.last_mut() {
            Some((month, run)) if month.month() == monday.month() => *run += 1,
            _ => months.push((monday, 1)),
        }
        // Hundreds of days, of which most stay as they are when the page is built again.
        let had: Vec<_> = by_day
            .range(monday..monday + Duration::days(7))
            .map(|(date, cans)| {
                let what = |can: &&crate::monster::Can| (can.flavour_index(), can.rarity().index());
                (*date, cans.iter().map(what).collect::<Vec<_>>())
            })
            .collect();
        let looks = (t, cell.to_bits(), shading, ink, lit);
        let version = (had, looks, today, began);
        columns = columns.child(rune::memo(format!("week-{monday}"), version, || {
            let mut column = col().gap(CELL_GAP);
            for offset in 0..7 {
                let date = monday + Duration::days(offset);
                column = column.child(if date > today {
                    el().size(cell, cell).a11y_hidden()
                } else if began.is_none_or(|began| date < began) {
                    // Before your first can there is nothing to say about a day.
                    el().size(cell, cell)
                        .radius((cell * 0.2).round())
                        .fill(t.wash(0.035))
                        .a11y_hidden()
                } else {
                    square(t, cell, date, today, by_day, (shading, ink), lit)
                });
            }
            column
        }));
    }

    let mut month_row = row().pl(WEEKDAYS).h(16.0).a11y_hidden();
    for (month, run) in months {
        let wide = run as f32 * step;
        let mut slot = el().w(wide);
        if wide >= MONTH {
            slot = slot.child(
                text(month.format("%b").to_string())
                    .font(ty::CAPTION)
                    .color(t.faint),
            );
        }
        month_row = month_row.child(slot);
    }
    if totals.is_some() {
        month_row = month_row.child(
            text("By weekday")
                .font(ty::CAPTION)
                .color(t.faint)
                .ml(TOTALS_GAP - CELL_GAP),
        );
    }

    // Every weekday is named where the rows are tall enough for it.
    let names = [
        "Mondays",
        "Tuesdays",
        "Wednesdays",
        "Thursdays",
        "Fridays",
        "Saturdays",
        "Sundays",
    ];
    let every = if cell >= 13.0 { 1 } else { 2 };
    let small = TextStyle::new(10.0, 400.0);
    let mut weekdays = col().w(WEEKDAYS).gap(CELL_GAP).a11y_hidden();
    for (n, name) in names.into_iter().enumerate() {
        weekdays = weekdays.child(
            el().h(cell)
                .center_y()
                .children((n % every == 0).then(|| text(&name[..3]).font(small).color(t.faint))),
        );
    }
    let mut line = row().child(weekdays).child(columns);
    if let Some(totals) = totals {
        let counts = habit::by_weekday(days);
        let most = counts.iter().copied().max().unwrap_or(0).max(1);
        // The longest bar leaves room for its count.
        let full = totals - TOTALS_GAP - 28.0;
        let mut bars = col().gap(CELL_GAP).ml(TOTALS_GAP);
        for (count, name) in counts.into_iter().zip(names) {
            bars = bars.child(
                row()
                    .h(cell)
                    .gap(6.0)
                    .center_y()
                    .help(format!("{} on {name}", cans(count)))
                    .child(
                        el().w((full * count as f32 / most as f32).max(2.0))
                            .h((cell * 0.5).max(4.0))
                            .radius(2.0)
                            .fill(if count == most { ink } else { ink.alpha(0.4) }),
                    )
                    .child(
                        text(count.to_string())
                            .font(small.features("'tnum' 1"))
                            .color(t.muted),
                    ),
            );
        }
        line = line.child(bars);
    }
    col()
        .w_full()
        .gap(5.0)
        .child(month_row)
        .child(line)
        .child(legend(t, (shading, ink), cell.min(12.0)))
}

/// One day. Pointing at a flavour leaves only its days lit, in its own colour.
fn square(
    t: &Theme,
    size: f32,
    date: NaiveDate,
    today: NaiveDate,
    by_day: &ByDay,
    (shading, ink): (Shading, Color),
    lit: Option<&'static str>,
) -> El {
    let drunk = by_day.get(&date).map_or(&[][..], Vec::as_slice);
    let corner = (size * 0.2).round();
    // Today and yesterday need no weekday.
    let weekday = match (today - date).num_days() {
        0 | 1 => String::new(),
        _ => date.format("%a, ").to_string(),
    };
    let mut square = el().size(size, size).radius(corner).help(format!(
        "{weekday}{}: {}",
        day(date, today),
        what(drunk)
    ));
    if date == today {
        square = square.border(1.0, t.wash(0.4));
    }
    if let Some(lit) = lit {
        let of_it = drunk.iter().find(|can| can.flavour().id == lit);
        return square.fill(match of_it {
            Some(can) => flavour_ink(t, can.flavour()),
            None if drunk.is_empty() => t.wash(0.05),
            None => t.wash(0.12),
        });
    }
    match shading {
        _ if drunk.is_empty() => square.fill(t.wash(0.07)),
        Shading::Cans => square.fill(level(t, ink, drunk.len())),
        Shading::Cards => {
            let best = drunk.iter().map(|can| can.rarity()).max();
            square.fill(rgb(best.unwrap_or(Rarity::Common).color()))
        }
        Shading::Flavours => square.clip_rounded(corner).child(
            row().size(size, size).children(
                drunk
                    .iter()
                    .take(4)
                    .map(|can| el().grow(1.0).h_full().fill(flavour_ink(t, can.flavour()))),
            ),
        ),
    }
}

/// A day's shade of `ink` by how many cans it had: four or more are the strongest. On a light
/// page a thin shade is closer to the page, so one can has more of it there.
fn level(t: &Theme, ink: Color, cans: usize) -> Color {
    let shades = if t.dark {
        [0.32, 0.55, 0.78]
    } else {
        [0.46, 0.66, 0.84]
    };
    match cans {
        0 => t.wash(0.07),
        1..=3 => ink.alpha(shades[cans - 1]),
        _ => ink,
    }
}

fn legend(t: &Theme, (shading, ink): (Shading, Color), size: f32) -> El {
    let word = |name: &str| text(name.to_owned()).font(ty::CAPTION).color(t.faint);
    let line = row().h(16.0).pl(WEEKDAYS).gap(4.0).center_y().a11y_hidden();
    match shading {
        Shading::Cans => line
            .child(word("Fewer").mr(2.0))
            .children((0..=4).map(|n| el().size(size, size).radius(2.0).fill(level(t, ink, n))))
            .child(word("More").ml(2.0)),
        Shading::Flavours => line.child(word("A stripe for each can, in its flavour's colour")),
        Shading::Cards => line
            .gap(12.0)
            .children(Rarity::ALL.into_iter().map(|rarity| {
                row()
                    .gap(5.0)
                    .center_y()
                    .child(dot(rgb(rarity.color()), 8.0))
                    .child(word(rarity.name()))
            })),
    }
}

/// What the grid adds up to: when you usually drink, your fullest day and your longest break.
fn habits(t: &Theme, in_year: &BTreeMap<NaiveDate, u32>, by_day: &ByDay, today: NaiveDate) -> El {
    let hours = by_day
        .range(habit::year_start(today)..)
        .flat_map(|(_, cans)| cans)
        .filter_map(|can| super::words::local(can.at))
        .map(|time| chrono::Timelike::hour(&time));
    let mut facts_row = row().key("monster-habits").w_full().gap(32.0).flex_wrap();
    if let Some(start) = habit::usual_hours(hours) {
        facts_row = facts_row.child(fact(
            t,
            "Usual time",
            format!(
                "{start:02}:00 to {:02}:00",
                (start + habit::USUAL_HOURS) % 24
            ),
        ));
    }
    if let Some(weekday) = habit::usual_weekday(in_year) {
        facts_row = facts_row.child(fact(t, "Usual day", weekday_name(weekday).to_owned()));
    }
    if let Some((date, count)) = habit::busiest(in_year).filter(|(_, count)| *count > 1) {
        facts_row = facts_row.child(fact(
            t,
            "Busiest day",
            format!("{}, {}", short_date(date, today), cans(count)),
        ));
    }
    let runs = habit::runs(in_year);
    if let Some(off) = habit::longest_break(&runs, today) {
        facts_row = facts_row.child(fact(
            t,
            "Longest break",
            format!(
                "{}, {}",
                days(off.days()),
                date_range(off.from, off.to, today)
            ),
        ));
    }
    facts_row
}

fn weekday_name(weekday: chrono::Weekday) -> &'static str {
    use chrono::Weekday::{Fri, Mon, Sat, Sun, Thu, Tue, Wed};
    match weekday {
        Mon => "Monday",
        Tue => "Tuesday",
        Wed => "Wednesday",
        Thu => "Thursday",
        Fri => "Friday",
        Sat => "Saturday",
        Sun => "Sunday",
    }
}

/// The flavours drunk most, best first. Pointing at one lights its days up in the year, and
/// pressing it opens its page, which is about your own cans, so on someone else's board there
/// is nothing to press.
fn most_drunk(t: &Theme, board: &Board, mine: bool) -> El {
    let mut list = col().key("monster-flavours").gap(2.0).child(
        row()
            .h(HEAD)
            .mb(8.0)
            .center_y()
            .child(text("Most Drunk Flavours").font(ty::TITLE).color(t.text)),
    );
    if board.total == 0 {
        return list.child(
            text(if mine {
                "Nothing yet. Your first can starts the list."
            } else {
                "Nothing yet."
            })
            .font(ty::BODY)
            .color(t.muted),
        );
    }
    let most = board.by_flavour.first().map_or(1, |(_, count)| *count);
    for (flavour, count) in board.by_flavour.iter().take(RANKED) {
        list = list.child(ranked(t, flavour, *count, most, board.total, mine));
    }
    let others = board.by_flavour.len().saturating_sub(RANKED);
    let left = flavours().len() - board.by_flavour.len();
    let more = match (others, left) {
        (0, _) if !mine => return list,
        (0, 0) => "See all flavours".to_owned(),
        (0, left) => format!("{left} flavours still to find"),
        (1, _) => "And one other flavour".to_owned(),
        (n, _) => format!("And {n} other flavours"),
    };
    if !mine {
        return list.child(text(more).font(ty::BODY).color(t.muted).mt(10.0));
    }
    list.child(
        act(
            t,
            "legend-others",
            more,
            send(Message::MonsterShow(Section::Flavours)),
        )
        .mt(6.0)
        // Its words on the list's edge, and its own padding outside it.
        .ml(-8.0)
        .self_start(),
    )
}

fn ranked(
    t: &Theme,
    flavour: &'static Flavour,
    count: u32,
    most: u32,
    total: u32,
    mine: bool,
) -> El {
    let index = monster::flavour_by_id(flavour.id).map_or(0, |(index, _)| index);
    let id = flavour.id;
    let line = row()
        .key(format!("legend-{id}"))
        .label(format!(
            "{}, {}, {}",
            flavour.name,
            cans(count),
            percent(count, total)
        ))
        // As wide as the list and its own padding, so that its words start on the title's edge
        // and its figures end on the section's.
        .self_stretch()
        .h(48.0)
        .mx(-8.0)
        .px(8.0)
        .gap(12.0)
        .center_y()
        .radius(radius::ROW)
        .hover(t.wash(0.06))
        .motion(motion::QUICK)
        .on_hover_change(move |s: &mut App, inside: bool, _: &mut Tx| {
            let page: &mut Page = &mut s.ui.monster;
            if inside {
                page.lit = Some(id);
            } else if page.lit == Some(id) {
                page.lit = None;
            }
        })
        .child(flavour_can(index, 38.0, false))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text(flavour.name)
                        .font(ty::BODY_STRONG)
                        .color(t.text)
                        .truncate(),
                )
                .child(
                    el().w_full().h(5.0).child(
                        el().h_full()
                            .w_frac(count as f32 / most as f32)
                            .min_w(4.0)
                            .radius(2.5)
                            .fill(flavour_ink(t, flavour)),
                    ),
                ),
        )
        .child(
            row()
                .w(84.0)
                .items_baseline()
                .justify_end()
                .child(text(count.to_string()).font(ty::BIG_VALUE).color(t.text))
                .child(
                    text(percent(count, total))
                        .font(ty::NUMERIC)
                        .color(t.faint)
                        .w(44.0)
                        .align(rune::Align::End),
                ),
        );
    if !mine {
        return line.role("img");
    }
    line.role("button")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .press_scale(0.99)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_press(send(Message::MonsterShow(Section::Flavour(index))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_history_gets_larger_squares_and_a_long_one_a_whole_year() {
        let wide = |weeks: i64, cell: f32| WEEKDAYS + weeks as f32 * (cell + CELL_GAP) - CELL_GAP;
        // Six weeks in: squares as large as they come, and as many weeks as there is room for.
        let (weeks, cell, totals) = measure(960.0, 6);
        assert_eq!((weeks, cell), (40, 18.0));
        assert_eq!(wide(weeks, cell) + totals.unwrap(), 960.0);
        // Two years in: all of the last one.
        let (weeks, cell, totals) = measure(960.0, 104);
        assert_eq!((weeks, cell), (53, 13.0));
        assert_eq!(wide(weeks, cell) + totals.unwrap(), 960.0);
        // A narrow window shows fewer weeks rather than squares too small to point at.
        let (weeks, cell, totals) = measure(430.0, 104);
        assert_eq!((weeks, cell, totals), (33, 9.0, None));
        assert!(wide(weeks, cell) <= 430.0);
        // And a wide one never more than a year.
        assert_eq!(measure(1400.0, 6).0, 53);
    }
}
