//! The podium: the first three with the best can each has had, on steps by their place; and the
//! shelf with the winners of the months before, which is the same cabinet.

use rune::{Align, Color, El, TextStyle, col, el, row, text};

use super::super::can3d::{HOVERED, REDUCED};
use super::super::dispatch::send;
use super::super::theme::{Theme, motion, radius, rgb, ty};
use super::cards::{cabinet, hovering, no_can, own_can};
use super::leaderboard::{
    Shown, beside_score, board_of, made_of, month_name, names, part, said, score_bar, you,
};
use crate::monster::places::{Place, Won};
use crate::monster::{Can, Ranking, Rarity, facts::thousands};
use crate::settings::ThemeName;
use crate::{App, Message};

/// How many stand on it.
pub const LEADERS: usize = 3;
/// It is no wider than this, in the middle of its cabinet.
const WIDTH: f32 = 860.0;
const GAP: f32 = 6.0;
/// The height of the steps and of the cans on them, for the first, second and third.
const STEP: [f32; LEADERS] = [160.0, 136.0, 120.0];
const CAN: [f32; LEADERS] = [196.0, 156.0, 156.0];
/// The room over the first one's can.
const OVER: f32 = 26.0;
/// Where the places stand from left to right.
const ORDER: [usize; LEADERS] = [1, 0, 2];

/// The colour of a place: the top three in their medals', darker on a light page.
pub fn medal(t: &Theme, place: usize) -> Color {
    let (dark, light) = match place {
        1 => (Rarity::Legendary.color(), 0xb87400),
        2 => (0xc9ced8, 0x7d8593),
        3 => (0xc98a55, 0xa4643a),
        _ => return t.faint,
    };
    rgb(if t.dark { dark } else { light })
}

/// The first three. A step nobody has reached yet stands empty.
pub fn podium(
    s: &App,
    t: &Theme,
    shown: Shown,
    places: &[Place],
    won: &[Won],
    room: f32,
    reduced: bool,
) -> El {
    // The cabinet is dark in every theme, and so is what is written in it.
    let dark = &Theme::new(ThemeName::Flexspeak, true);
    let w = ((room - 48.0).min(WIDTH) - GAP * 2.0) / LEADERS as f32;
    let steps = ORDER.map(|step| {
        let taken = places.get(step).filter(|one| one.place.is_some());
        match taken {
            Some(_) => leader(s, t, dark, shown, places, won, step, w, reduced),
            None => vacant(dark, shown, step, w),
        }
    });
    cabinet()
        .key("monster-podium")
        .w_full()
        .clip_rounded(radius::CARD)
        .center()
        .child(
            row()
                .pt(OVER)
                .gap(GAP)
                .items_end()
                .justify_center()
                .children(steps),
        )
}

/// One of the first three: their can in the light of its rarity, on their step.
#[allow(clippy::too_many_arguments)]
fn leader(
    s: &App,
    t: &Theme,
    dark: &Theme,
    shown: Shown,
    places: &[Place],
    won: &[Won],
    step: usize,
    w: f32,
    reduced: bool,
) -> El {
    let own = &places[step];
    let person = own.person;
    let place = own.place.unwrap_or(step + 1);
    let ink = medal(dark, place);
    let key = format!("monster-person-{}", person.user);
    let hovered = s.ui.can_hover.as_deref() == Some(key.as_str());
    let first = step == 0;
    let best = person.best(shown.by, shown.month);
    let cans = person.tally(shown.by, shown.month);
    let figure = if first { ty::FIGURE } else { ty::FIGURE_SMALL };
    let words = col()
        .w_full()
        .h(STEP[step])
        .px(16.0)
        .pt(14.0)
        .gap(3.0)
        .items_center()
        .child(
            row()
                .max_w(w - 32.0)
                .gap(7.0)
                .center_y()
                .child(text(place.to_string()).font(ty::TITLE).color(ink))
                .child(
                    text(person.name.clone())
                        .font(ty::SUBTITLE)
                        .color(dark.text)
                        .min_w(0.0)
                        .truncate(),
                )
                .children(person.you.then(|| you(dark))),
        )
        .child(
            row()
                .gap(6.0)
                .items_baseline()
                .child(
                    text(thousands(own.score as u32))
                        .font(figure)
                        .color(dark.text),
                )
                .child(
                    text(shown.unit(own.score))
                        .font(ty::SMALL)
                        .color(dark.muted),
                ),
        )
        .children(beside_score(shown, places, step, won).map(|line| {
            text(line)
                .font(ty::SMALL)
                .color(dark.faint)
                .max_w(w - 32.0)
                .truncate()
        }))
        .child(el().grow(1.0))
        .child(
            el().w_full()
                .pb(16.0)
                .child(score_bar(dark, shown, own, places[0].score, ink)),
        );
    let mut column = col()
        .key(key.clone())
        .role("button")
        .label(said(shown, own))
        .w(w)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .on_hover_change(hovering(key))
        .on_press(send(board_of(person)))
        .child(stand(best.as_ref(), step, w, hovered, reduced))
        .child(plinth(ink, hovered).child(words));
    if matches!(shown.by, Ranking::Month | Ranking::Total) {
        column = column.help(made_of(cans));
    }
    column
}

/// Somebody's best can over their step, in the light of its rarity. The first one's turns.
fn stand(can: Option<&Can>, step: usize, w: f32, hovered: bool, reduced: bool) -> El {
    let h = CAN[step];
    let stand = el().size(w, h).items_end().justify_center();
    let Some(can) = can else {
        return stand;
    };
    let light = rgb(can.rarity().color());
    let lit = if hovered { 0.62 } else { 0.42 };
    let look = match (reduced, hovered, step) {
        (true, ..) => REDUCED,
        (_, true, _) => HOVERED,
        (_, _, 0) => 0,
        _ => REDUCED,
    };
    stand
        .child(
            el().absolute(0.0, 0.0)
                .size(w, h)
                .radial_gradient(
                    [0.5, 1.0],
                    // It is out before the next one's place begins.
                    (w * 0.5).min(h * 0.95),
                    [
                        (0.0, light.alpha(lit)),
                        (0.45, light.alpha(lit * 0.42)),
                        (1.0, light.alpha(0.0)),
                    ],
                )
                .a11y_hidden(),
        )
        .child(
            own_can(can, h, look)
                .offset(0.0, if hovered && !reduced { -4.0 } else { 0.0 })
                .motion(motion::QUICK),
        )
}

/// A step's front, with its edge in the light.
fn plinth(ink: Color, hovered: bool) -> El {
    let lit = if hovered { 0.32 } else { 0.22 };
    col()
        .w_full()
        .linear_gradient(
            std::f32::consts::PI,
            [(0.0, ink.alpha(lit)), (1.0, ink.alpha(0.03))],
        )
        .child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h(3.0)
                .fill(ink)
                .a11y_hidden(),
        )
}

/// A step nobody stands on, with a can in the dark.
fn vacant(dark: &Theme, shown: Shown, step: usize, w: f32) -> El {
    col()
        .key(format!("monster-podium-{step}"))
        .w(w)
        .child(
            el().size(w, CAN[step])
                .items_end()
                .justify_center()
                .child(no_can(CAN[step])),
        )
        .child(
            plinth(Color::WHITE.alpha(0.3), false).child(
                col()
                    .w_full()
                    .h(STEP[step])
                    .pt(14.0)
                    .gap(4.0)
                    .items_center()
                    .child(
                        text((step + 1).to_string())
                            .font(ty::TITLE)
                            .color(dark.faint),
                    )
                    .child(
                        text(if shown.running {
                            "Still open"
                        } else {
                            "Nobody"
                        })
                        .font(ty::SMALL)
                        .color(dark.faint),
                    ),
            ),
        )
}

/// A place on the winners' shelf.
const SPOT: f32 = 112.0;
const TROPHY: f32 = 92.0;

/// The most shelves of them. The arrows beside the month lead to those before.
const SHELVES: usize = 2;

/// Who won the months before, the latest first, each by the best can they had in it. One of them
/// shows its month on the podium.
pub fn trophies(s: &App, t: &Theme, shown: Shown, won: &[Won], room: f32, reduced: bool) -> El {
    let across = (((room - 40.0) / SPOT) as usize).max(1);
    let mut shelves = col().w(across as f32 * SPOT).gap(20.0);
    for (n, months) in won.chunks(across).take(SHELVES).enumerate() {
        let places = months
            .iter()
            .map(|won| trophy(s, t, shown, won, reduced))
            .collect::<Vec<_>>();
        shelves = shelves.child(
            el().key(format!("trophies-{n}"))
                .w_full()
                .child(
                    el().absolute(0.0, TROPHY + 10.0)
                        .w_full()
                        .h(3.0)
                        .fill(Color::WHITE.alpha(0.2))
                        .a11y_hidden(),
                )
                .child(row().items_start().children(places)),
        );
    }
    part(
        t,
        "Past Winners",
        cabinet()
            .key("monster-trophies")
            .w_full()
            .py(20.0)
            .center()
            .child(shelves),
    )
}

fn trophy(s: &App, t: &Theme, shown: Shown, won: &Won, reduced: bool) -> El {
    let key = format!("monster-won-{}", won.month);
    let hovered = s.ui.can_hover.as_deref() == Some(key.as_str());
    let here = shown.by == Ranking::Month && shown.month == won.month;
    let light = rgb(won.best.rarity().color());
    let lit = if hovered || here { 0.7 } else { 0.42 };
    let short = match &won.winners[..] {
        [one] => one.name.clone(),
        [one, rest @ ..] => format!("{} +{}", one.name, rest.len()),
        [] => String::new(),
    };
    let points = format!("{} points", thousands(won.points as u32));
    let line = |words: String, font: TextStyle, alpha: f32| {
        text(words)
            .font(font)
            .color(Color::WHITE.alpha(alpha))
            .w(SPOT - 12.0)
            .align(Align::Center)
            .truncate()
    };
    let month = month_name(won.month);
    col()
        .key(key.clone())
        .role("button")
        .label(format!("{month}, won by {} with {points}", names(won)))
        .w(SPOT)
        .pb(6.0)
        .items_center()
        .gap(2.0)
        .radius(radius::ROW)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_hover_change(hovering(key))
        .on_press(send(Message::MonsterMonth(won.month)))
        .child(
            el().size(SPOT, TROPHY + 10.0)
                .items_end()
                .justify_center()
                .child(
                    el().absolute(0.0, 0.0)
                        .size(SPOT, TROPHY + 10.0)
                        .radial_gradient(
                            [0.5, 1.0],
                            SPOT * 0.5,
                            [
                                (0.0, light.alpha(lit)),
                                (0.5, light.alpha(lit * 0.42)),
                                (1.0, light.alpha(0.0)),
                            ],
                        )
                        .a11y_hidden(),
                )
                .child(own_can(
                    &won.best,
                    TROPHY,
                    if hovered && !reduced {
                        HOVERED
                    } else {
                        REDUCED
                    },
                )),
        )
        .child(el().h(8.0))
        .child(line(month, ty::SMALL_STRONG, if here { 1.0 } else { 0.92 }))
        .child(line(short, ty::SMALL, 0.8))
        .child(line(points, ty::CAPTION, 0.55))
}
