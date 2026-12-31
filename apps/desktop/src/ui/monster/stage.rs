//! The cabinet the large card stands in, which is also where a can is opened. The cabinet widens
//! over the page's top row, a can walks out of the dark in it and opens, what was in it forms
//! the card, and the cabinet closes in around that again. `monster::Beat` names the steps, and
//! `opening` draws the can and its drink.
//!
//! Every part has a key, and the card at rest is the element that was opened: a part that
//! moved to another place in its list would be a new one to Rune, and fade instead of move.

use rune::{Anim, Color, Drag, El, Transition, Tx, col, el, row, text};

use super::super::can3d::SHOWCASE;
use super::super::dispatch::send;
use super::super::icons;
use super::super::opening;
use super::super::theme::{Theme, motion, radius, rgb, ty};
use super::super::widgets::{Variant, icon_button};
use super::cards::{CARD_RATIO, LARGE_CARD, cabinet, card, card_label, slot};
use super::leaderboard::month_name;
use super::words::{moment, ordinal};
use crate::monster::places::Gain;
use crate::monster::{Beat, Can, Rarity, Reveal, clues, facts::thousands};
use crate::{App, Message};

/// The cabinet around one card at rest, and the room between it and what is beside it.
pub const WIDTH: f32 = 300.0;
pub const GAP: f32 = 28.0;
/// From how much room on, the cabinet has the rest of the row beside it instead of over it.
pub const BESIDE: f32 = 680.0;
/// From how much room beside it on, what is there is about as tall as the cabinet, which then
/// ends where it does. In less it has to stack up, and the cabinet keeps its own height.
const LEVEL: f32 = 640.0;
const CARD_H: f32 = LARGE_CARD * CARD_RATIO;
/// The room above the card, and below it to the caption.
const MARGIN: f32 = 26.0;
/// The part of the cabinet the card stands in the middle of; the caption is under it.
const FLOOR: f32 = CARD_H + MARGIN * 2.0;
pub const HEIGHT: f32 = FLOOR + 38.0;

/// The page's top row, `room` points wide: the cabinet, with `beside` next to it, or over it
/// in a narrow window. While a can is being opened the cabinet covers all of it, so nothing on
/// the page moves for the opening or after it.
pub fn top(
    s: &App,
    t: &Theme,
    room: f32,
    can: Option<&Can>,
    empty: El,
    beside: El,
    reduced: bool,
) -> El {
    let reveal = can.and_then(|can| being_opened(s, can, reduced));
    let level = room - WIDTH - GAP >= LEVEL;
    let cabinet = stage(s, t, room, can, reveal, empty, reduced);
    let mut beside = beside.key("monster-beside").grow(1.0).min_w(0.0);
    if reveal.is_some() {
        beside = beside.inert();
    }
    let edge = Some(0.0);
    if room >= BESIDE {
        let cabinet = match reveal {
            Some(_) => cabinet.pin(edge, edge, edge, edge),
            None if level => cabinet.pin(edge, edge, None, edge).w(WIDTH),
            None => cabinet.pin(edge, edge, None, None).size(WIDTH, HEIGHT),
        };
        return row()
            .key("monster-top")
            .w_full()
            .min_h(HEIGHT)
            .pl(WIDTH + GAP)
            .child(beside)
            .child(cabinet);
    }
    let cabinet = cabinet.w_full().h(HEIGHT);
    let below = match reveal {
        // Its place is kept while it is at the top.
        Some(_) => vec![
            el().key("stage-place").w_full().h(HEIGHT),
            cabinet.absolute(0.0, 0.0),
        ],
        None => vec![cabinet],
    };
    col()
        .key("monster-top")
        .w_full()
        .gap(20.0)
        .child(beside.w_full())
        .children(below)
}

/// The large card in its cabinet, or `empty` in its place: at the top, so that it stays where it
/// is as the cabinet grows with what is beside it. While `can` is being opened all of the cabinet
/// takes the press that skips it.
fn stage(
    s: &App,
    t: &Theme,
    room: f32,
    can: Option<&Can>,
    reveal: Option<&Reveal>,
    empty: El,
    reduced: bool,
) -> El {
    let frame = cabinet()
        .key("monster-stage")
        .clip_rounded(radius::CARD)
        .motion(motion::SETTLE)
        .items_start();
    // What is in the cabinet keeps its height, however tall the row is.
    let mut band = el().key("stage-band").w_full().h(HEIGHT);
    let Some(can) = can else {
        let place = slot(LARGE_CARD).center().child(empty);
        return frame.child(band.child(floor("stage-floor").child(place)));
    };
    let beat = reveal.map(|reveal| reveal.beat);
    band = band.child(floor("stage-floor").child(shown(can, reveal, reduced)));
    if beat.is_none_or(Beat::face_up) {
        band = band.child(caption(s, can, reveal));
    }
    let Some(beat) = beat else {
        return frame.child(band).child(replay(t, can));
    };
    frame
        .child(
            opening::light(FLOOR / 2.0, radius::CARD, room)
                .key("stage-light")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full(),
        )
        .child(band.child(skip_hint(beat)))
        .role("img")
        .label(if beat.face_up() {
            card_label(can)
        } else {
            "Opening a card".to_owned()
        })
        .cursor(rune::Cursor::Pointer)
        .on_press(send(Message::MonsterRevealSkip))
}

/// Words in the cabinet while no card is in it.
pub fn note(line: &str) -> El {
    text(line.to_owned())
        .font(ty::SMALL)
        .color(Color::WHITE.alpha(0.6))
}

/// The can and its drink while a card is being opened, over the page: a Legendary's splashes
/// out of the cabinet. It takes no presses; those are the cabinet's.
pub fn drink(s: &App, reduced: bool) -> Option<El> {
    let can = s.monster.featured()?;
    being_opened(s, can, reduced)?;
    Some(
        opening::drink()
            .key("stage-drink")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full(),
    )
}

/// The opening of this card, if it is being opened now. With animations off there is none.
fn being_opened<'a>(s: &'a App, can: &Can, reduced: bool) -> Option<&'a Reveal> {
    let reveal = s.monster.reveal.as_ref().filter(|_| !reduced)?;
    (reveal.identity == can.identity()).then_some(reveal)
}

/// The cabinet's upper part, with what is in it in its middle.
fn floor(key: &'static str) -> El {
    el().key(key).absolute(0.0, 0.0).w_full().h(FLOOR).center()
}

/// The card on show. At rest, dragging it spins the can. While it is being opened it stays out
/// of sight until the drink has formed it.
fn shown(can: &Can, reveal: Option<&Reveal>, reduced: bool) -> El {
    let (w, h) = (LARGE_CARD, CARD_H);
    let holder = el()
        .key(format!("showcase-{}", can.identity()))
        .size(w, h)
        .motion(motion::SETTLE)
        .transition(Transition::scale(0.92))
        .child(card(can, w, SHOWCASE, reduced));
    let Some(reveal) = reveal else {
        return holder
            .role("img")
            .label(card_label(can))
            .cursor(rune::Cursor::Grab)
            .help("Drag to spin the can")
            .on_drag(|s: &mut App, drag: &mut Drag, tx: &mut Tx| {
                tx.instant();
                s.ui.can_spin.drag(drag);
            });
    };
    let up = reveal.beat.face_up();
    holder
        .opacity(if up { 1.0 } else { 0.0 })
        // The drink covers the card as it comes; a Common has too little of it for that.
        .opacity_motion(if up && reveal.rarity == Rarity::Common {
            motion::QUICK.into()
        } else {
            Anim::INSTANT
        })
}

fn skip_hint(beat: Beat) -> El {
    el().key("reveal-skip")
        .absolute(0.0, FLOOR - 4.0)
        .w_full()
        .center()
        .opacity(if beat.face_up() { 0.0 } else { 1.0 })
        .motion(motion::QUICK)
        .child(
            text("Click or press Esc to skip")
                .font(ty::CAPTION)
                .color(Color::WHITE.alpha(0.6)),
        )
}

/// What the card on show is to you, under it: whether it was new, and when you drank it. As it
/// comes out of its can it says instead what the clues before it meant, so that you know them
/// the next time, and after that what the can did for you on the leaderboard.
fn caption(s: &App, can: &Can, reveal: Option<&Reveal>) -> El {
    let (line, about) = about(&s.monster.cans, can, true);
    let quiet = |line: String| {
        text(line)
            .font(ty::SMALL)
            .color(Color::WHITE.alpha(0.6))
            .min_w(0.0)
            .truncate()
    };
    let detail = match (reveal, s.monster.gain(can)) {
        (Some(reveal), _) => quiet(clues::told(reveal)).key("stage-clues"),
        (None, Some(gain)) => row()
            .key("stage-points")
            .max_w(WIDTH - 24.0)
            .gap(5.0)
            .child(
                text(format!("+{}", thousands(gain.points)))
                    .font(ty::SMALL_STRONG)
                    .color(rgb(can.rarity().color())),
            )
            .child(quiet(gained(&gain))),
        (None, None) => quiet(about).key("stage-about"),
    };
    col()
        .key(format!("stage-caption-{}", can.identity()))
        .absolute(0.0, FLOOR - 12.0)
        .w_full()
        .px(12.0)
        .gap(2.0)
        .center()
        .transition(Transition::opacity().combined(Transition::offset(0.0, 8.0)))
        .motion(motion::SETTLE)
        .child(text(line).font(ty::HEADING).color(Color::WHITE).truncate())
        .child(detail)
}

/// What a new can did for you on the leaderboard, after its points.
fn gained(gain: &Gain) -> String {
    let place = gain.place.map(ordinal);
    match (place, &gain.passed) {
        (Some(place), Some(passed)) => format!("points · {place} now, past {passed}"),
        (Some(place), None) => {
            format!("points · {place} in {}", month_name(gain.month))
        }
        (None, _) => format!("points in {}", month_name(gain.month)),
    }
}

/// Which can of its flavour it was to its owner, or the first of its card; and when, with how
/// rare that is. `mine` when that is you.
pub fn about(cans: &[Can], can: &Can, mine: bool) -> (String, String) {
    let earlier = || cans.iter().filter(|other| other.id <= can.id);
    let of_flavour = earlier()
        .filter(|other| other.flavour == can.flavour)
        .count();
    let copies = earlier()
        .filter(|other| other.flavour == can.flavour && other.rarity == can.rarity)
        .count();
    let whose = if mine { "Your" } else { "Their" };
    let line = match (of_flavour, copies) {
        (0 | 1, _) => format!("{whose} first {}", can.flavour().name),
        (_, 0 | 1) => format!(
            "{whose} first {} {}",
            can.rarity().name(),
            can.flavour().name
        ),
        (n, _) => format!("{whose} {} {}", ordinal(n), can.flavour().name),
    };
    let share = can.rarity().permille();
    let odds = if share >= 500 {
        format!("{}% of cans are", share / 10)
    } else {
        format!("1 in {} cans is", 1000 / share)
    };
    (
        line,
        format!("{} · {odds} {}", moment(can.at), can.rarity().name()),
    )
}

/// Watches a card being opened once more. It is only the show: nothing is added or told.
fn replay(t: &Theme, can: &Can) -> El {
    el().pin(None, Some(8.0), Some(8.0), None).child(
        icon_button(
            // On the dark cabinet in every theme.
            &Theme::new(crate::settings::ThemeName::Flexspeak, true),
            "monster-replay",
            &icons::ROTATE_CW,
            "Watch it open again",
            Variant::Ghost,
            Some(Message::MonsterReplay(can.identity())),
        )
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn can(id: i64, flavour: &str, rarity: Rarity) -> Can {
        Can {
            id,
            flavour: flavour.into(),
            at: 0,
            rarity,
            seed: 0,
        }
    }

    #[test]
    fn a_caption_says_what_the_card_was_to_you_when_it_came() {
        let cans = [
            can(1, "ultra-white", Rarity::Common),
            can(2, "ultra-white", Rarity::Common),
            can(3, "ultra-white", Rarity::Legendary),
            can(4, "khaotic", Rarity::Rare),
        ];
        let line = |n: usize| about(&cans, &cans[n], true).0;
        assert_eq!(line(0), "Your first Ultra White");
        assert_eq!(line(1), "Your 2nd Ultra White");
        assert_eq!(line(2), "Your first Legendary Ultra White");
        assert_eq!(line(3), "Your first Khaotic");
        assert_eq!(about(&cans, &cans[1], false).0, "Their 2nd Ultra White");
        let odds = |n: usize| about(&cans, &cans[n], true).1;
        assert!(odds(0).ends_with("60% of cans are Common"));
        assert!(odds(2).ends_with("1 in 100 cans is Legendary"));
        assert!(odds(3).ends_with("1 in 10 cans is Rare"));
    }
}
