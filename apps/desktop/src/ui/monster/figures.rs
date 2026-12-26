//! The figures the page opens with: how many cans there are, the run you're on, the longest
//! one, and what all of it comes to. They stand large on the page itself, without boxes.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use rune::{Color, Cursor, Edge, El, TextStyle, Transition, col, el, icon, row, text};
use rune_kit::{Kit, RollingText};

use super::super::icons;
use super::super::theme::{Theme, motion, radius, rgb, ty};
use super::cards::flavour_ink;
use super::words::{date_range, day, days as days_text, short_date};
use super::{Page, set};
use crate::App;
use crate::monster::{Board, Can, facts};
use crate::trackers::habit;

/// The cans of each day, oldest first.
pub type ByDay<'a> = BTreeMap<NaiveDate, Vec<&'a Can>>;

/// How many days the row of small cans goes back.
const FORTNIGHT: i64 = 14;
/// The least room the four figures need side by side; in less they pair up.
pub const ACROSS: f32 = 760.0;
/// The height the large figures share, so that they stand on one line.
const LINE: f32 = 70.0;
/// A figure that isn't known.
pub const UNKNOWN: &str = "–";

/// How much further from its bottom a line of `font` has its baseline than one of `unit`: moved
/// down by this, a figure stands on the line its unit is written on.
pub fn drop_to(font: TextStyle, unit: TextStyle) -> f32 {
    (font.size - unit.size) * 0.261
}

/// The four of them before there is anything to count: the places they will have, so that
/// nothing moves when they come.
pub fn unknown(t: &Theme, k: &Kit, room: f32) -> El {
    let one = |key, value, unit, font, line: &str| {
        block()
            .key(key)
            .child(figure(t, k, value, UNKNOWN.to_owned(), unit, font))
            .child(label(t, line.to_owned()))
            .child(el().h(NOTE))
    };
    let blocks = [
        one(
            "figure-total",
            "figure-total-value",
            "cans",
            ty::FIGURE_LARGE,
            " ",
        ),
        one(
            "figure-current",
            "figure-current-value",
            "days",
            ty::FIGURE,
            "Current streak",
        ),
        one(
            "figure-longest",
            "figure-longest-value",
            "days",
            ty::FIGURE,
            "Longest streak",
        ),
        one(
            "figure-consumed",
            "figure-consumed-value",
            "litres",
            ty::FIGURE,
            "Drunk",
        ),
    ];
    side_by_side(blocks, room)
}

/// The four of them: `mine`, or someone else's.
#[allow(clippy::too_many_arguments)]
pub fn figures(
    s: &App,
    t: &Theme,
    k: &Kit,
    board: &Board,
    by_day: &ByDay,
    mine: bool,
    today: NaiveDate,
    room: f32,
) -> El {
    let runs = habit::runs(&board.days);
    let alive = habit::alive(&runs, today);
    let longest = habit::longest(&runs);

    let week: usize = by_day
        .range(today - Duration::days(6)..)
        .map(|(_, cans)| cans.len())
        .sum();
    let pace = match (board.total, week) {
        (0, _) => "None yet".to_owned(),
        (_, 0) => "None in the last 7 days".to_owned(),
        (_, n) => format!("{n} in the last 7 days"),
    };
    let total = block()
        .key("figure-total")
        .child(figure(
            t,
            k,
            "figure-total-value",
            facts::thousands(board.total),
            if board.total == 1 { "can" } else { "cans" },
            ty::FIGURE_LARGE,
        ))
        .child(label(t, pace))
        .children(
            by_day
                .keys()
                .next()
                .map(|first| note(t, format!("Since {}", short_date(*first, today)))),
        );

    let run = board.current_streak;
    let had_today = by_day.contains_key(&today);
    let current = block()
        .key("figure-current")
        .child(figure(
            t,
            k,
            "figure-current-value",
            facts::thousands(run),
            if run == 1 { "day" } else { "days" },
            ty::FIGURE,
        ))
        .child(label(
            t,
            match (run, had_today) {
                (0, _) => "No streak right now".to_owned(),
                (_, true) => "Current streak".to_owned(),
                (_, false) => "Current streak, none yet today".to_owned(),
            },
        ))
        .child(fortnight(t, by_day, today));

    let best = longest.map_or(0, habit::Run::days);
    let to_beat = best.saturating_sub(run);
    let longest_block = block()
        .key("figure-longest")
        .child(figure(
            t,
            k,
            "figure-longest-value",
            facts::thousands(best),
            if best == 1 { "day" } else { "days" },
            ty::FIGURE,
        ))
        .child(label(
            t,
            match longest {
                Some(longest) if alive != Some(longest) => format!(
                    "Longest streak, {}",
                    date_range(longest.from, longest.to, today)
                ),
                _ => "Longest streak".to_owned(),
            },
        ))
        .children((best > 0).then(|| {
            row()
                .h(NOTE)
                .gap(10.0)
                .center_y()
                .child(
                    share_bar(t, run as f32 / best as f32, t.accent)
                        .w(96.0)
                        .shrink()
                        .min_w(48.0),
                )
                .child(
                    text(match to_beat {
                        0 if mine => "You're on it now".to_owned(),
                        0 => "Still going".to_owned(),
                        days => format!("{} short of it", days_text(days)),
                    })
                    .font(ty::SMALL)
                    .color(t.faint),
                )
        }));

    let consumed = block()
        .key("figure-consumed")
        .child(figure(
            t,
            k,
            "figure-consumed-value",
            litres(board.litres),
            "litres",
            ty::FIGURE,
        ))
        .child(label(
            t,
            format!("Drunk, with {} of caffeine", grams(board.caffeine_g)),
        ))
        .children(comparison(s, t, board.total, today, column(room)));

    side_by_side([total, current, longest_block, consumed], room)
}

/// The room between two blocks.
const APART: f32 = 28.0;

/// How wide one of the blocks is.
fn column(room: f32) -> f32 {
    let across = if room >= ACROSS { 4.0 } else { 2.0 };
    (room - APART * (across - 1.0)) / across
}

/// The four blocks in one row, or in two where `room` is short.
fn side_by_side(blocks: [El; 4], room: f32) -> El {
    let row_of = |blocks: Vec<El>| {
        row().w_full().gap(APART).items_start().children(
            blocks
                .into_iter()
                .map(|block| block.w(0.0).grow(1.0).min_w(0.0)),
        )
    };
    let all = col().key("monster-figures").w_full().gap(22.0);
    if room >= ACROSS {
        all.child(row_of(blocks.into()))
    } else {
        let [total, current, longest, consumed] = blocks;
        all.child(row_of(vec![total, current]))
            .child(row_of(vec![longest, consumed]))
    }
}

/// The height of the last line of a block, which is words in one and small cans in another.
const NOTE: f32 = 20.0;

fn block() -> El {
    col().gap(4.0)
}

/// A figure with its unit beside it, on the line all of them stand on. It rolls when it changes.
fn figure(t: &Theme, k: &Kit, key: &'static str, value: String, unit: &str, font: TextStyle) -> El {
    let ink = if value == UNKNOWN { t.faint } else { t.text };
    row()
        .h(LINE)
        .gap(8.0)
        .items_end()
        .role("img")
        .label(format!("{value} {unit}"))
        .child(
            RollingText::new(key, value)
                .font(font)
                .color(ink)
                .build(k)
                .mb(-drop_to(font, ty::TITLE)),
        )
        .child(
            text(unit.to_owned())
                .font(ty::TITLE)
                .color(t.muted)
                .a11y_hidden(),
        )
}

fn label(t: &Theme, line: String) -> El {
    text(line).font(ty::BODY).color(t.muted).truncate()
}

fn note(t: &Theme, line: String) -> El {
    el().h(NOTE)
        .center_y()
        .child(text(line).font(ty::SMALL).color(t.faint).truncate())
}

/// A thin bar filled to `share` of its width.
pub fn share_bar(t: &Theme, share: f32, ink: Color) -> El {
    el().h(4.0)
        .radius(2.0)
        .clip_rounded(2.0)
        .fill(t.wash(0.09))
        .child(
            el().h_full()
                .w_frac(share.clamp(0.0, 1.0))
                .radius(2.0)
                .fill(ink),
        )
        .a11y_hidden()
}

/// The last two weeks as small cans, one a day in the colour of what you drank last that day,
/// today on the right. A day without one is an outline.
fn fortnight(t: &Theme, by_day: &ByDay, today: NaiveDate) -> El {
    let mut cans = row().key("figure-fortnight").h(NOTE).gap(4.0).center_y();
    let mut with_one = 0;
    for ago in (0..FORTNIGHT).rev() {
        let date = today - Duration::days(ago);
        let drunk = by_day.get(&date).map_or(&[][..], Vec::as_slice);
        with_one += usize::from(!drunk.is_empty());
        cans = cans.child(
            small_can(t, drunk.last().copied(), date == today).help(format!(
                "{}: {}",
                day(date, today),
                what(drunk)
            )),
        );
    }
    cans.role("img")
        .label(format!("Cans on {with_one} of the last {FORTNIGHT} days"))
}

/// A can drawn a few points wide, in its flavour's colour, or the outline of one.
pub fn small_can(t: &Theme, can: Option<&Can>, today: bool) -> El {
    let shape = el().size(9.0, 17.0).radius(2.5);
    match can {
        Some(can) => shape.fill(flavour_ink(t, can.flavour())).child(
            el().absolute(1.5, 1.5)
                .size(6.0, 1.5)
                .radius(0.75)
                .fill(rgb(can.flavour().palette[2]).mix(Color::WHITE, 0.4)),
        ),
        None => shape.border(
            1.0,
            if today {
                t.accent.alpha(0.8)
            } else {
                t.wash(0.16)
            },
        ),
    }
}

/// A day's cans by name: "2 Ultra White, Khaotic", or that there were none.
pub fn what(cans: &[&Can]) -> String {
    let mut names: Vec<(&'static str, u32)> = Vec::new();
    for can in cans {
        let name = can.flavour().name;
        match names.iter_mut().find(|(known, _)| *known == name) {
            Some((_, count)) => *count += 1,
            None => names.push((name, 1)),
        }
    }
    if names.is_empty() {
        return "no cans".to_owned();
    }
    names
        .into_iter()
        .map(|(name, count)| match count {
            1 => name.to_owned(),
            count => format!("{count} {name}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the cans add up to in something else, in a block `width` points wide. Pressing it shows
/// the next comparison, and each day starts with another one.
fn comparison(s: &App, t: &Theme, total: u32, today: NaiveDate, width: f32) -> Option<El> {
    /// The icon beside the words, and a letter of them at least.
    const ICON: f32 = 11.0;
    const LETTER: f32 = 6.2;
    let lines = facts::adds_up_to(total);
    let at =
        (today.num_days_from_ce() as usize + s.ui.monster.comparison).checked_rem(lines.len())?;
    // Each has the room the longest takes, so that the next one moves nothing. A second line
    // hangs into the gap under the figures: how many cans there are moves nothing either.
    let letters = lines.iter().map(|one| one.line.chars().count()).max()?;
    let second = letters as f32 * LETTER > width - ICON - 12.0;
    let hangs = if second { 14.0 } else { 0.0 };
    let facts::Comparison { line, full } = lines[at].clone();
    Some(
        row()
            .key("figure-comparison")
            .role("button")
            .label(format!("{full}. Show another comparison"))
            .help(full)
            .h(NOTE + hangs)
            .mb(-hangs)
            .ml(-6.0)
            .px(6.0)
            .gap(6.0)
            .items_start()
            .radius(radius::CONTROL)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(t.wash(0.06))
            .press_scale(0.98)
            .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
            .on_press(set(|page: &mut Page| page.comparison += 1))
            .child(
                text(line)
                    .key(format!("figure-comparison-{at}"))
                    .font(ty::SMALL)
                    .color(t.faint)
                    .shrink()
                    .min_w(0.0)
                    .pt(3.0)
                    .wrap()
                    .max_lines(if second { 2 } else { 1 })
                    .transition(Transition::roll(Edge::Bottom))
                    .motion(motion::SETTLE),
            )
            .child(
                el().h(NOTE)
                    .center_y()
                    .child(icon(&icons::REFRESH, ICON).color(t.faint))
                    .a11y_hidden(),
            ),
    )
}

/// Litres and grams with a decimal only while it says something.
fn litres(litres: f32) -> String {
    if litres == 0.0 {
        "0".to_owned()
    } else if litres < 100.0 {
        format!("{litres:.1}")
    } else {
        facts::thousands(litres.round() as u32)
    }
}

fn grams(grams: f32) -> String {
    if grams < 1.0 {
        format!("{:.0} mg", grams * 1000.0)
    } else if grams < 100.0 {
        format!("{grams:.1} g")
    } else {
        format!("{grams:.0} g")
    }
}
