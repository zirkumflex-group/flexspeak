//! The cabinet the large card stands in, which is also where a can is opened. The opening is
//! one motion over this one element: the cabinet widens over the page's top row, the reel runs
//! in it, the card it stops on comes to the middle, turns over and is cracked open, and the
//! cabinet closes in around the card again. `monster::Beat` names the steps.
//!
//! Every part has a key, and the card at rest is the element that was opened: a part that
//! moved to another place in its list would be a new one to Rune, and fade instead of move.

use std::f32::consts::PI;

use rune::{
    Anim, Beat as Pose, Color, Curve, Drag, Easing, El, Sequence, Spring, TextStyle, Transition,
    Tx, col, el, row, text,
};

use super::super::can3d::{self, SHOWCASE};
use super::super::fx::{CardFx, card_fx};
use super::super::theme::{Theme, motion, radius, rgb, size, ty};
use super::super::widgets::{Variant, icon_button};
use super::super::{icons, send};
use super::cards::{CARD_RATIO, CORNER, LARGE_CARD, cabinet, can_box, card, card_label, slot};
use super::words::{moment, ordinal};
use crate::monster::{self, Beat, Can, Rarity, Reel, Reveal};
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

/// A card on the reel, the room each takes, and the reel's height.
const REEL_CARD: f32 = 150.0;
const REEL_SLOT: f32 = 176.0;
const REEL_TILE: f32 = REEL_CARD * CARD_RATIO + 16.0;
/// How far a glow, a flame or a burst reaches past its card.
const REACH: f32 = 70.0;

/// The card turning over: quick through the edge, soft at both ends.
const FLIP: Anim = Anim::new(Curve::tween(
    monster::TURN_MS as f32 / 1000.0,
    Easing::cubic(0.45, 0.05, 0.25, 1.0),
));
/// The jolt as the mouth gives: the card kicks up and drops back into place.
const KICK: &[Pose] = &[
    Pose::new(0.0),
    Pose::new(0.07)
        .scale(1.055)
        .translate(0.0, -7.0)
        .easing(Easing::EASE_OUT),
    Pose::new(0.42).easing(Easing::cubic(0.3, 1.3, 0.5, 1.0)),
];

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
    let reveal = can.and_then(|can| opening(s, can, reduced));
    let level = room - WIDTH - GAP >= LEVEL;
    let cabinet = stage(s, t, room, can, reveal, empty, level, reduced);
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

/// The large card in its cabinet, or `empty` in its place: in the middle of it if it is `level`
/// with what is beside it, and otherwise at the top. While `can` is being opened all of the
/// cabinet takes the press that skips it.
#[allow(clippy::too_many_arguments)]
fn stage(
    s: &App,
    t: &Theme,
    room: f32,
    can: Option<&Can>,
    reveal: Option<&Reveal>,
    empty: El,
    level: bool,
    reduced: bool,
) -> El {
    let frame = cabinet()
        .key("monster-stage")
        .clip_rounded(radius::CARD)
        .motion(motion::SETTLE);
    let frame = if level {
        frame.center_y()
    } else {
        frame.items_start()
    };
    // What is in the cabinet keeps its height, however tall the row is.
    let mut band = el().key("stage-band").w_full().h(HEIGHT);
    let Some(can) = can else {
        let place = slot(LARGE_CARD).center().child(empty);
        return frame.child(band.child(floor("stage-floor").child(place)));
    };
    let beat = reveal.map(|reveal| reveal.beat);
    if let Some(reveal) = reveal {
        // Most cans are Common, and one of those comes without a fuss.
        if beat == Some(Beat::Crack) && reveal.rarity > Rarity::Common {
            band = band.child(letters(room, reveal.rarity));
        }
        if reveal.beat < Beat::Turn {
            band = band.child(reel(reveal, reduced)).child(marker(reveal.beat));
        }
    }
    band = band.child(floor("stage-floor").child(shown(can, reveal, reduced)));
    if beat.is_none_or(|beat| beat == Beat::Crack) {
        band = band.child(caption(s, can));
    }
    let Some(beat) = beat else {
        return frame.child(band).child(replay(t, can));
    };
    frame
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

/// The opening of this card, if it is being opened now. With animations off there is none.
pub fn opening<'a>(s: &'a App, can: &Can, reduced: bool) -> Option<&'a Reveal> {
    let reveal = s.monster.reveal.as_ref().filter(|_| !reduced)?;
    (reveal.identity == can.identity()).then_some(reveal)
}

/// The cabinet's upper part, with what is in it in its middle.
fn floor(key: &'static str) -> El {
    el().key(key).absolute(0.0, 0.0).w_full().h(FLOOR).center()
}

/// The card on show. At rest, dragging it spins the can. While it is being opened it comes from
/// where the reel stopped with it to the middle of the cabinet, both its sides back to back, so
/// that the turn is one.
fn shown(can: &Can, reveal: Option<&Reveal>, reduced: bool) -> El {
    let (w, h) = (LARGE_CARD, CARD_H);
    let mut face = el()
        .key("face")
        .size(w, h)
        .perspective(900.0)
        .rotate_y_motion(FLIP)
        .child(card(can, w, SHOWCASE, reduced));
    let holder = el()
        .key(format!("showcase-{}", can.identity()))
        .size(w, h)
        .motion(motion::SETTLE)
        .transition(Transition::scale(0.92));
    let Some(reveal) = reveal else {
        return holder
            .role("img")
            .label(card_label(can))
            .cursor(rune::Cursor::Grab)
            .help("Drag to spin the can")
            .on_drag(|s: &mut App, drag: &mut Drag, tx: &mut Tx| {
                tx.instant();
                s.ui.can_spin.drag(drag);
            })
            .child(face.rotate_y(0.0));
    };
    let (beat, rarity) = (reveal.beat, reveal.rarity);
    let on_reel = REEL_CARD / LARGE_CARD;
    // The marker stops a little off the card's middle, so the card starts off the cabinet's.
    let aside = -reveal.reel.stop * REEL_SLOT;
    let (seen, scale, x) = match beat {
        Beat::Spin => (0.0, on_reel, aside),
        Beat::Land => (1.0, on_reel * 1.12, aside),
        Beat::Rise | Beat::Turn | Beat::Crack => (1.0, 1.0, 0.0),
    };
    let glide = if beat == Beat::Land {
        Spring::new(0.34, 0.25)
    } else {
        // Forward in the time it has, and settled just before it turns.
        Spring::new(Beat::Rise.millis(rarity) as f32 / 1000.0 * 0.9, 0.0)
    };
    let turned = beat.face_up();
    face = face.rotate_y(if turned { 0.0 } else { -PI });
    if beat == Beat::Crack {
        face = face
            .sequence(Sequence::new(KICK))
            .child(light(CardFx::Ripple, rarity, 1.0, reduced))
            .child(light(CardFx::Burst, rarity, 1.0, reduced));
    }
    let strain = if beat == Beat::Rise { 1.0 } else { 0.2 };
    holder
        .opacity(seen)
        .opacity_motion(Anim::INSTANT)
        .offset(x, 0.0)
        .offset_motion(glide)
        .scale(scale)
        .scale_motion(glide)
        .child(
            face_down(rarity, w, strain, reduced)
                .key("back")
                .absolute(0.0, 0.0)
                .perspective(900.0)
                .rotate_y(if turned { PI } else { 0.0 })
                .rotate_y_motion(FLIP),
        )
        .child(face)
}

/// One layer of light on a card being opened, filling it and reaching past it.
fn light(part: CardFx, rarity: Rarity, level: f32, reduced: bool) -> El {
    card_fx(part, 0, rarity, (level * 100.0) as u16, reduced)
        .effect_bleed(REACH)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .radius(LARGE_CARD * CORNER)
        .a11y_hidden()
}

/// A card's back, `w` points wide, lit in the colour of its rarity, with the unprinted can on
/// it. A Common's stays plain. The can shakes with `strain`, harder the rarer the card.
fn face_down(rarity: Rarity, w: f32, strain: f32, reduced: bool) -> El {
    let h = w * CARD_RATIO;
    let corner = w * CORNER;
    let layer = |part, rung| light(part, rung, 1.0, reduced).radius(corner);
    let mut back = el().size(w, h).radius(corner);
    if rarity == Rarity::Legendary {
        back = back.child(layer(CardFx::RevealFire, rarity));
    }
    if rarity > Rarity::Common {
        back = back.child(layer(CardFx::RevealGlow, rarity));
    }
    let [x, y, box_w, box_h] = can_box(w, h);
    let rung = (rarity > Rarity::Common).then_some(rarity);
    back = back.child(layer(CardFx::Back, Rarity::Common)).child(
        can3d::mystery(rung, strain, reduced)
            .absolute(x, y)
            .size(box_w, box_h)
            .a11y_hidden(),
    );
    if rarity >= Rarity::Rare {
        back = back.child(layer(CardFx::RevealSparkles, rarity));
    }
    if rarity >= Rarity::Mythic {
        back = back.child(layer(CardFx::RevealElectric, rarity));
    }
    back
}

/// The reel of face-down cards, spinning past the marker in the middle. Once it has stopped,
/// the card under the marker is the one being opened, and the others go dark and then away.
fn reel(reveal: &Reveal, reduced: bool) -> El {
    let Reveal { beat, reel, .. } = reveal;
    let count = reel.cans.len() as f32;
    let landed = *beat > Beat::Spin;
    // The strip's left end starts at the marker; the slide is in fractions of its own width.
    let strip = row()
        .key(format!("reel-strip-{}", reveal.id))
        .absolute(0.0, 0.0)
        .size(count * REEL_SLOT, REEL_TILE)
        .looping(
            rune::LoopSpec::slide(
                monster::REEL_SPIN.as_secs_f64(),
                [-monster::REEL_START / count, 0.0],
                [-reel.end() / count, 0.0],
            )
            .easing(monster::REEL_EASING),
        )
        .loop_times(1)
        .children(reel_cards(reel, landed, reduced));
    el().key("monster-reel")
        .absolute(0.0, 0.0)
        .w_full()
        .h(FLOOR)
        .clip_fade(200.0, 0.0, 200.0, 0.0)
        .center()
        .opacity(if *beat >= Beat::Rise { 0.0 } else { 1.0 })
        .motion(motion::SETTLE)
        .child(el().size(0.0, REEL_TILE).child(strip))
}

fn reel_cards(reel: &Reel, landed: bool, reduced: bool) -> impl Iterator<Item = El> {
    reel.cans.iter().enumerate().map(move |(index, rarity)| {
        let own = index == monster::REEL_STOP;
        // Once it has stopped only the card it stopped on stays lit, and that one is drawn by
        // `shown` in the same place, free to leave the reel.
        let dark = landed && !own;
        let shown = if dark { Rarity::Common } else { *rarity };
        el().size(REEL_SLOT, REEL_TILE)
            .center()
            .opacity(if dark { 0.3 } else { 1.0 })
            .motion(motion::SETTLE)
            .child(
                face_down(shown, REEL_CARD, 0.0, reduced)
                    .opacity(if landed && own { 0.0 } else { 1.0 })
                    .opacity_motion(Anim::INSTANT),
            )
            .child(
                el().absolute((REEL_SLOT - REEL_CARD) / 2.0 + 10.0, REEL_TILE - 4.0)
                    .size(REEL_CARD - 20.0, 4.0)
                    .radius(2.0)
                    .fill(rgb(rarity.color())),
            )
    })
}

fn marker(beat: Beat) -> El {
    floor("reel-marker")
        .opacity(if beat >= Beat::Rise { 0.0 } else { 1.0 })
        .motion(motion::QUICK)
        .child(
            el().size(3.0, REEL_TILE + 28.0)
                .radius(1.5)
                .fill(Color::WHITE)
                .shadow(0.0, 12.0, Color::WHITE.alpha(0.7)),
        )
        .a11y_hidden()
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

/// The rarity in large letters, half on each side of the card: they slide out from behind it as
/// it is cracked open. `room` is the cabinet's width.
fn letters(room: f32, rarity: Rarity) -> El {
    const APART: f32 = 34.0;
    let name = rarity.name().to_uppercase();
    let (left, right) = name.split_at(name.len().div_ceil(2));
    // As large as the wider half has room for.
    let side = (room - LARGE_CARD) / 2.0 - APART - size::PAGE;
    let size = (side / breadth(left).max(breadth(right))).clamp(16.0, 148.0);
    let half = |key: &'static str, letters: &str, from: f32| {
        el().key(key)
            .transition(Transition::offset(from, 0.0).combined(Transition::opacity()))
            .motion(Spring::new(0.5, 0.12))
            .child(
                text(letters.to_owned())
                    .font(TextStyle::new(size, 800.0).tracking(size * 0.02))
                    .color(rgb(rarity.color())),
            )
    };
    let reach = LARGE_CARD * 0.7;
    floor("reveal-letters")
        .child(
            row()
                .w_full()
                .center_y()
                .child(row().w(0.0).grow(1.0).justify_end().child(half(
                    "reveal-letters-left",
                    left,
                    reach,
                )))
                .child(el().w(LARGE_CARD + APART * 2.0))
                .child(
                    row()
                        .w(0.0)
                        .grow(1.0)
                        .child(half("reveal-letters-right", right, -reach)),
                ),
        )
        .a11y_hidden()
}

/// About how wide capitals this bold are, spaced as they are here, in shares of their size.
fn breadth(letters: &str) -> f32 {
    let one = |letter| match letter {
        'M' => 0.98,
        'I' => 0.36,
        _ => 0.8,
    };
    letters.chars().map(one).sum()
}

/// What the card on show is to you, under it: whether it was new, and when you drank it.
fn caption(s: &App, can: &Can) -> El {
    let (line, detail) = about(&s.monster.cans, can, true);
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
        .child(
            text(detail)
                .font(ty::SMALL)
                .color(Color::WHITE.alpha(0.6))
                .truncate(),
        )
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
            "Watch It Open Again",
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
