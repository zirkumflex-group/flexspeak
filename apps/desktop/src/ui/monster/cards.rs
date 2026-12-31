//! A card and what it is drawn from. A card is a stack of rune-fx layers (see `fx::CardFx`)
//! around a can in real 3D (`can3d`), and it sits on a fixed dark cabinet in every theme,
//! because its glow and fire are light.

use rune::{Color, El, TextStyle, Tx, col, el, text};

use super::super::can3d::{self, HOVERED, REDUCED};
use super::super::fx::{CardFx, card_fx, card_layers};
use super::super::theme::{Theme, motion, radius, rgb, ty};
use crate::App;
use crate::monster::{Can, Flavour, OTHER, Rarity, flavour_index};

const CABINET: u32 = 0x0b0c10;
pub const LARGE_CARD: f32 = 236.0;
pub const SMALL_CARD: f32 = 150.0;
pub const CARD_RATIO: f32 = 1.4;
/// A card's corner, as a share of its width.
pub const CORNER: f32 = 0.075;

pub fn cabinet() -> El {
    el().radius(radius::CARD).fill(rgb(CABINET))
}

/// A full-size effect layer filling its card.
fn wash(part: CardFx, can: &Can, reduced: bool, corner: f32) -> El {
    card_fx(part, can.flavour_index(), can.rarity(), can.seed(), reduced)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .radius(corner)
        .a11y_hidden()
}

/// One card, `w` points wide. Its can, name and number are the same at every rarity; what
/// changes is how many shaders it takes to draw.
/// `look` is what the can in the middle should know: `SHOWCASE`, `HOVERED` or neither.
pub fn card(can: &Can, w: f32, look: u32, reduced: bool) -> El {
    let h = w * CARD_RATIO;
    let corner = w * CORNER;
    let rarity = can.rarity();
    let flavour = can.flavour();
    let (behind, over) = card_layers(rarity);
    let large = w >= LARGE_CARD;
    let inset = w * 0.05;

    let mut e = el().size(w, h).radius(corner);
    for part in behind {
        e = e.child(wash(*part, can, reduced, corner));
    }
    e = e.child(drink(can, w, h, look, reduced));
    for part in over {
        e = e.child(wash(*part, can, reduced, corner));
    }
    let name_style = if large {
        ty::SUBTITLE
    } else {
        ty::SMALL_STRONG
    };
    let number_style = if large {
        ty::NUMERIC
    } else {
        TextStyle::new(10.0, 500.0)
    };
    let from_edge = Some(inset * 1.4);
    e.child(
        el().absolute(inset * 1.4, inset * 1.4)
            .h(if large { 22.0 } else { 18.0 })
            .px(if large { 9.0 } else { 7.0 })
            .center_y()
            .radius(radius::PILL)
            .fill(Color::BLACK.alpha(0.66))
            .child(
                text(rarity.name())
                    .font(if large {
                        ty::SMALL_STRONG
                    } else {
                        TextStyle::new(10.0, 600.0)
                    })
                    .color(rgb(rarity.color())),
            ),
    )
    .child(
        // The longest names take a second line, and the plate grows up over the can for it.
        col()
            .pin(from_edge, None, from_edge, from_edge)
            .min_h(h * 0.2)
            .px(inset * 1.4)
            .py(if large { 9.0 } else { 6.0 })
            .gap(if large { 3.0 } else { 1.0 })
            .justify_center()
            .radius(corner * 0.7)
            .fill(Color::BLACK.alpha(0.8))
            .child(
                text(flavour.name)
                    .font(name_style)
                    .color(Color::WHITE)
                    .w_full()
                    .wrap()
                    .max_lines(2),
            )
            .child(
                text(can.number())
                    .font(number_style)
                    .color(Color::WHITE.alpha(0.74))
                    .truncate(),
            ),
    )
}

/// Where the can sits on a card `w` by `h`: x, y, width and height.
pub fn can_box(w: f32, h: f32) -> [f32; 4] {
    let (box_w, box_h) = (w * 0.6, h * 0.615);
    [(w - box_w) / 2.0, h * 0.12, box_w, box_h]
}

/// The can in the middle of a card, in real 3D.
fn drink(can: &Can, w: f32, h: f32, look: u32, reduced: bool) -> El {
    let [x, y, box_w, box_h] = can_box(w, h);
    let look = look | if reduced { REDUCED } else { 0 };
    can3d::can(can.flavour_index(), can.rarity(), can.seed(), look)
        .absolute(x, y)
        .size(box_w, box_h)
        .a11y_hidden()
}

/// A flavour's can on its own, `h` points tall. It stands still, so a list of them costs
/// nothing between frames, and turns while `lively`.
pub fn flavour_can(index: usize, h: f32, lively: bool) -> El {
    let look = if lively { HOVERED } else { REDUCED };
    can3d::can(index, Rarity::Common, index as u16, look)
        .size(h * can3d::WIDTH_RATIO, h)
        .a11y_hidden()
}

/// This very can on its own, `h` points tall, as rare as it is: a Legendary's is gold. It stands
/// still but for what `look` says.
pub fn own_can(can: &Can, h: f32, look: u32) -> El {
    can3d::can(can.flavour_index(), can.rarity(), can.seed(), look)
        .size(h * can3d::WIDTH_RATIO, h)
        .a11y_hidden()
}

/// A can in the dark, where there is none yet.
pub fn no_can(h: f32) -> El {
    flavour_can(flavour_index(OTHER), h, false).opacity(0.12)
}

/// The outline of a card that isn't there.
pub fn slot(w: f32) -> El {
    el().size(w, w * CARD_RATIO)
        .radius(w * CORNER)
        .border(1.0, Color::WHITE.alpha(0.14))
}

pub fn card_label(can: &Can) -> String {
    format!(
        "{} {}, can {}",
        can.rarity().name(),
        can.flavour().name,
        can.number()
    )
}

pub fn dot(color: Color, diameter: f32) -> El {
    el().size(diameter, diameter)
        .radius(diameter / 2.0)
        .fill(color)
        .a11y_hidden()
}

/// A flavour's main colour as ink on the page, held off its background: the palest flavours
/// would vanish on a light page and the darkest on a dark one.
pub fn flavour_ink(t: &Theme, flavour: &Flavour) -> Color {
    let main = rgb(flavour.palette[1]);
    let light = 0.2126 * main.r + 0.7152 * main.g + 0.0722 * main.b;
    if t.dark && light < 0.07 {
        main.mix(Color::WHITE, 0.28)
    } else if !t.dark && light > 0.5 {
        main.mix(Color::BLACK, 0.3 + (light - 0.5) * 0.95)
    } else {
        main
    }
}

/// Remembers which card the pointer is over, so its can can lean toward it.
pub fn hovering(key: String) -> impl Fn(&mut App, bool, &mut Tx) {
    move |s: &mut App, inside: bool, _: &mut Tx| {
        if inside {
            s.ui.can_hover = Some(key.clone());
        } else if s.ui.can_hover.as_deref() == Some(key.as_str()) {
            s.ui.can_hover = None;
        }
    }
}

/// Makes a card in a grid something to press, with the ring that shows the keyboard is on it.
pub fn pressable(t: &Theme, tile: El, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    tile.role("button")
        .radius(SMALL_CARD * CORNER + 3.0)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .press_scale(0.97)
        .motion(motion::QUICK)
        .on_press(press)
}
