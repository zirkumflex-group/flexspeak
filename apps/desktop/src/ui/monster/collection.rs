//! The cards themselves: the ones alike in a stack or each on its own, filtered by rarity and
//! put in order, and one at a time in a viewer that steps through them.

use std::rc::Rc;

use rune::{Color, Cursor, Drag, El, TextStyle, Tx, col, el, row, text};
use rune_kit::{Dialog, Kit};

use super::super::can3d::{HOVERED, SHOWCASE};
use super::super::icons;
use super::super::theme::{Theme, radius, rgb, size, ty};
use super::super::widgets::{Variant, button, choice_of, icon_button, muted};
use super::cards::{
    CARD_RATIO, CORNER, LARGE_CARD, SMALL_CARD, cabinet, card, card_label, dot, hovering, pressable,
};
use super::figures::share_bar;
use super::stage;
use super::words::cans as cans_text;
use super::{Look, Page, chip, set};
use crate::monster::{self, Can, Rarity, Section, facts};
use crate::{App, Message};

/// What the cards are sorted by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Newest,
    Rarest,
    /// By flavour, the one drunk most first.
    Flavour,
}

impl Order {
    const ALL: [Self; 3] = [Self::Newest, Self::Rarest, Self::Flavour];
}

/// A card opened in the viewer, and the ones it steps through.
#[derive(Debug, Clone, PartialEq)]
pub struct Viewing {
    /// Whose card it is: someone on the leaderboard, or you.
    pub whose: Option<i64>,
    /// The card on show, by its place in `among`.
    pub at: usize,
    /// The cards that were on the page when it was opened, in their order.
    pub among: Rc<[String]>,
}

impl Viewing {
    /// The card before or after, going round at the ends.
    pub fn step(&mut self, by: isize) {
        let count = self.among.len().max(1) as isize;
        self.at = (self.at as isize + by).rem_euclid(count) as usize;
    }
}

/// A card's tile, which is a little larger than the card, and the gap between two.
const TILE: f32 = SMALL_CARD + TILE_PAD * 2.0;
const TILE_PAD: f32 = 3.0;
const TILE_GAP: f32 = 12.0;
/// With less room than this the two choices over the cards go without their icons, which has
/// them share a line still.
const ICONS: f32 = 530.0;

/// Cards that are alike: one flavour at one rarity.
pub struct Stack<'a> {
    /// The newest of them.
    pub top: &'a Can,
    pub count: u32,
}

/// The cards in the order asked for; `every` keeps those alike apart.
fn stacks(cans: &[Can], only: Option<Rarity>, order: Order, every: bool) -> Vec<Stack<'_>> {
    let mut stacks: Vec<Stack> = Vec::new();
    let mut places = std::collections::HashMap::new();
    for can in cans.iter().rev() {
        if only.is_some_and(|only| only != can.rarity()) {
            continue;
        }
        if every {
            stacks.push(Stack { top: can, count: 1 });
            continue;
        }
        let place = *places
            .entry((can.flavour_index(), can.rarity().index()))
            .or_insert_with(|| {
                stacks.push(Stack { top: can, count: 0 });
                stacks.len() - 1
            });
        stacks[place].count += 1;
    }
    // Both sorts are stable, so equals stay newest first.
    match order {
        Order::Newest => {}
        Order::Rarest => stacks.sort_by_key(|stack| std::cmp::Reverse(stack.top.rarity())),
        Order::Flavour => {
            let drunk = monster::favourites(cans, "");
            let place = |can: &Can| {
                let index = can.flavour_index();
                drunk.iter().position(|(known, _)| *known == index)
            };
            stacks.sort_by_key(|stack| (place(stack.top), std::cmp::Reverse(stack.top.rarity())));
        }
    }
    stacks
}

/// The collection, `room` points wide: `cans` are yours, or `whose`.
pub fn collection(
    s: &App,
    t: &Theme,
    cans: &[Can],
    whose: Option<i64>,
    room: f32,
    reduced: bool,
) -> El {
    let page = &s.ui.monster;
    let cards = monster::standing(cans).cards;
    let all = monster::cards();
    let head = row()
        .w_full()
        .gap(16.0)
        .center_y()
        .flex_wrap()
        .child(text("Collection").font(ty::TITLE).color(t.text))
        .child(
            row()
                .key("monster-progress")
                .gap(10.0)
                .center_y()
                .help(format!(
                    "Each flavour comes in five rarities, which makes {all} different cards"
                ))
                .child(share_bar(t, cards as f32 / all as f32, t.accent).w(120.0))
                .child(muted(t, format!("{cards} of {all} different cards"))),
        )
        .children(luck(t, cans));
    let section = col()
        .key("monster-collection")
        .w_full()
        .gap(12.0)
        .child(head);
    if cans.is_empty() {
        return section.child(muted(
            t,
            if whose.is_some() {
                "No cards yet."
            } else {
                "Cards you collect are kept here."
            },
        ));
    }
    let only = page.rarity;
    let stacks = stacks(cans, only, page.order, page.every);
    let among: Rc<[String]> = stacks.iter().map(|stack| stack.top.identity()).collect();
    // On a line of its own what comes second starts at the left too.
    let controls = row()
        .key("monster-sorting")
        .w_full()
        .gap(12.0)
        .center_y()
        .justify_between()
        .flex_wrap()
        .child(rarities(t, cans, only).shrink().min_w(0.0))
        .child(
            row()
                .gap(12.0)
                .child(order_choice(t, page.order, room >= ICONS))
                .child(every_choice(t, page.every, room >= ICONS)),
        );
    let shown = s.monster.shown;
    let tiles = tiles(s, t, &stacks, &among, whose, shown, reduced);
    section
        .child(controls)
        .child(if stacks.is_empty() {
            el().key("monster-no-cards")
                .w_full()
                .py(28.0)
                .center()
                .child(muted(
                    t,
                    format!("No {} card yet.", only.map_or("", |rarity| rarity.name())),
                ))
        } else {
            grid(tiles, room)
        })
        .children(more(t, stacks.len(), shown))
}

/// How the cards came out against what chance would have made of as many cans.
fn luck(t: &Theme, cans: &[Can]) -> Option<El> {
    let luck = facts::luck(&by_rarity(cans))?;
    let line = match luck.ahead_of {
        50 => "Exactly as lucky as the odds".to_owned(),
        ahead @ 51.. => format!("Luckier than {ahead}% of collections"),
        ahead => format!("Unluckier than {}% of collections", 100 - ahead),
    };
    Some(muted(t, line).key("monster-luck").help(format!(
        "{} of these cards are Rare or better. By the odds, {} would have about {:.0}.",
        luck.hits,
        cans_text(cans.len() as u32),
        luck.expected
    )))
}

fn by_rarity(cans: &[Can]) -> [u32; 5] {
    let mut counts = [0; 5];
    for can in cans {
        counts[can.rarity().index()] += 1;
    }
    counts
}

/// How many cards there are of each rarity; pressing one leaves only those.
fn rarities(t: &Theme, cans: &[Can], only: Option<Rarity>) -> El {
    let counts = by_rarity(cans);
    let mut chips = row()
        .key("monster-odds")
        .role("radiogroup")
        .label("Which cards to show")
        .gap(4.0)
        .flex_wrap();
    let all = std::iter::once(None).chain(Rarity::ALL.into_iter().map(Some));
    for rarity in all {
        let on = only == rarity;
        let (key, name, count) = match rarity {
            None => ("all", "All", cans.len() as u32),
            Some(rarity) => (rarity.name(), rarity.name(), counts[rarity.index()]),
        };
        let mut chip = chip(t, format!("monster-rarity-{}", key.to_lowercase()), on)
            .role("radio")
            .checked(on)
            .label(format!("{name}, {}", cans_text(count)))
            .children(rarity.map(|rarity| dot(rgb(rarity.color()), 8.0)))
            .child(
                text(name)
                    .font(ty::LABEL)
                    .color(if on { t.text } else { t.muted })
                    .a11y_hidden(),
            )
            .child(
                text(count.to_string())
                    .font(ty::NUMERIC)
                    .color(if on { t.muted } else { t.faint })
                    .a11y_hidden(),
            )
            .on_press(set(move |page: &mut Page| page.rarity = rarity));
        if let Some(rarity) = rarity {
            chip = chip.help(format!("{} of cans are {name}", odds(rarity)));
        }
        chips = chips.child(chip);
    }
    chips
}

/// How likely a rarity is: "60%".
fn odds(rarity: Rarity) -> String {
    format!("{}%", rarity.permille() as f32 / 10.0)
}

fn order_choice(t: &Theme, order: Order, icons: bool) -> El {
    let option = |glyph, name: &str, help, order| {
        let message = Message::MonsterLook(Look::Order(order));
        (icons.then_some(glyph), name.to_owned(), help, message)
    };
    choice_of(
        t,
        "monster-order",
        "Sort cards by",
        vec![
            option(&icons::CLOCK, "Newest", "", Order::Newest),
            option(&icons::SPARKLES, "Rarest", "", Order::Rarest),
            option(
                &icons::CAN,
                "Flavour",
                "The flavours drunk most first",
                Order::Flavour,
            ),
        ],
        Order::ALL.iter().position(|one| *one == order),
    )
}

fn every_choice(t: &Theme, every: bool, icons: bool) -> El {
    let option = |glyph, name: &str, help, every| {
        let message = Message::MonsterLook(Look::Every(every));
        (icons.then_some(glyph), name.to_owned(), help, message)
    };
    choice_of(
        t,
        "monster-every",
        "Cards that are alike",
        vec![
            option(
                &icons::COPY,
                "Stacked",
                "Cards that are alike lie on one another",
                false,
            ),
            option(
                &icons::LAYOUT_GRID,
                "Every Can",
                "A card for each can",
                true,
            ),
        ],
        Some(usize::from(every)),
    )
}

fn tiles(
    s: &App,
    t: &Theme,
    stacks: &[Stack],
    among: &Rc<[String]>,
    whose: Option<i64>,
    shown: usize,
    reduced: bool,
) -> Vec<El> {
    let hover = s.ui.can_hover.as_deref();
    let tile = |(at, stack): (usize, &Stack)| {
        let viewing = Viewing {
            whose,
            at,
            among: among.clone(),
        };
        let key = format!("card-{}", stack.top.identity());
        tile(t, key, SMALL_CARD, stack, viewing, hover, reduced)
    };
    stacks.iter().take(shown).enumerate().map(tile).collect()
}

/// Tiles in a cabinet `room` points wide, in rows from the left. The rows together stand in its
/// middle, so what they leave free is as wide on one side as on the other.
pub fn grid(tiles: Vec<El>, room: f32) -> El {
    let columns = columns(room);
    let width = columns as f32 * (TILE + TILE_GAP) - TILE_GAP;
    cabinet()
        .key("monster-cards")
        .w_full()
        .py(20.0)
        .center()
        .child(row().w(width).gap(TILE_GAP).flex_wrap().children(tiles))
}

/// How many tiles stand side by side in a cabinet `room` points wide.
fn columns(room: f32) -> usize {
    (((room - 24.0 + TILE_GAP) / (TILE + TILE_GAP)) as usize).max(1)
}

/// A card `w` points wide in a grid, lying on more of its kind when there are any. Pressing it
/// opens it large.
pub fn tile(
    t: &Theme,
    key: String,
    w: f32,
    &Stack { top: can, count }: &Stack,
    viewing: Viewing,
    hover: Option<&str>,
    reduced: bool,
) -> El {
    let look = if hover == Some(key.as_str()) {
        HOVERED
    } else {
        0
    };
    let h = w * CARD_RATIO;
    let mut face = el().size(w, h);
    // The ones under it show at its upper edge.
    for under in (1..count.min(3)).rev() {
        let by = under as f32 * 4.0;
        face = face.child(
            el().absolute(by, -by)
                .size(w - by * 2.0, h)
                .radius(w * CORNER)
                .fill(rgb(can.flavour().palette[1]).mix(Color::BLACK, 0.45 + 0.15 * under as f32))
                .border(1.0, Color::WHITE.alpha(0.16))
                .a11y_hidden(),
        );
    }
    // There are dozens of them, and most stay as they are when the page is built again.
    let version = (
        (can.id, can.flavour.as_str(), can.rarity.index(), can.seed),
        (count, w.to_bits(), look, reduced),
    );
    face = face.child(rune::memo(format!("face-{key}"), version, || {
        let card = card(can, w, look, reduced);
        if count > 1 {
            card.child(count_badge(count, w))
        } else {
            card
        }
    }));
    let label = match count {
        0 | 1 => card_label(can),
        n => format!("{} {}, {n} cards", can.rarity().name(), can.flavour().name),
    };
    pressable(
        t,
        el().key(key.clone())
            .on_hover_change(hovering(key))
            .label(label)
            .padding(TILE_PAD),
        move |s: &mut App, _: &mut Tx| s.ui.monster.viewing = Some(viewing.clone()),
    )
    .child(face)
}

/// "×31" in a card's upper right corner.
fn count_badge(count: u32, w: f32) -> El {
    row()
        .absolute(0.0, 0.0)
        .w(w)
        .justify_end()
        .pt(10.5)
        .pr(10.5)
        .child(
            el().h(18.0)
                .px(7.0)
                .center_y()
                .radius(radius::PILL)
                .fill(Color::BLACK.alpha(0.66))
                .child(
                    text(format!("×{count}"))
                        .font(TextStyle::new(10.0, 600.0).features("'tnum' 1"))
                        .color(Color::WHITE),
                ),
        )
        .a11y_hidden()
}

pub fn more(t: &Theme, total: usize, shown: usize) -> Option<El> {
    (total > shown).then(|| {
        row()
            .key("monster-more-row")
            .w_full()
            .justify_center()
            .child(button(
                t,
                "monster-more",
                "Show More",
                None,
                Variant::Secondary,
                Some(Message::MonsterMore),
            ))
    })
}

/// The cans the viewer steps through: yours, or those of the person whose page is open.
fn cans_of(s: &App, whose: Option<i64>) -> &[Can] {
    match whose {
        None => &s.monster.cans,
        Some(user) => s
            .monster
            .visit
            .as_ref()
            .filter(|visit| visit.user == user)
            .and_then(|visit| visit.cans.as_deref())
            .unwrap_or_default(),
    }
}

/// A card large over the page, with what it is to its owner and the way to the next one.
pub fn viewer(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some(viewing) = &s.ui.monster.viewing else {
        return;
    };
    let cans = cans_of(s, viewing.whose);
    let identity = viewing.among.get(viewing.at).map(String::as_str);
    let Some(can) = identity.and_then(|one| cans.iter().find(|can| can.identity() == one)) else {
        return;
    };
    let reduced = s.ui.reduced_motion;
    let mine = viewing.whose.is_none();
    let (h, rarity) = (LARGE_CARD * CARD_RATIO, can.rarity());
    let show = cabinet()
        .w(stage::WIDTH)
        .h(h + 48.0)
        .center()
        .clip_rounded(radius::CARD)
        .child(
            el().key(format!("viewer-{}", can.identity()))
                .role("img")
                .label(card_label(can))
                .size(LARGE_CARD, h)
                .cursor(Cursor::Grab)
                .on_drag(|s: &mut App, drag: &mut Drag, tx: &mut Tx| {
                    tx.instant();
                    s.ui.can_spin.drag(drag);
                })
                .child(card(can, LARGE_CARD, SHOWCASE, reduced)),
        );
    let (line, detail) = stage::about(cans, can, mine);
    let alike = cans
        .iter()
        .filter(|other| other.flavour == can.flavour && other.rarity == rarity)
        .count();
    let words = col()
        .gap(6.0)
        .child(
            row()
                .gap(7.0)
                .center_y()
                .child(dot(rgb(rarity.color()), 9.0))
                .child(text(rarity.name()).font(ty::SUBTITLE).color(t.text)),
        )
        .child(text(line).font(ty::BODY_STRONG).color(t.text).wrap())
        .child(muted(t, detail).wrap())
        .children((alike > 1).then(|| {
            muted(
                t,
                if mine {
                    format!("You have {alike} of this card.")
                } else {
                    format!("There are {alike} of this card.")
                },
            )
        }));
    let mut actions = col().gap(size::GAP);
    if mine {
        let index = can.flavour_index();
        actions = actions
            .child(button(
                t,
                "viewer-feature",
                "Show in the Cabinet",
                Some(&icons::EYE),
                Variant::Secondary,
                Some(Message::MonsterSelect(can.identity())),
            ))
            // Where the card is in the cabinet, so is its opening.
            .children(s.monster.opens_here(&can.identity()).then(|| {
                button(
                    t,
                    "viewer-replay",
                    "Watch It Open Again",
                    Some(&icons::ROTATE_CW),
                    Variant::Ghost,
                    Some(Message::MonsterReplay(can.identity())),
                )
            }))
            .children((s.monster.section != Section::Flavour(index)).then(|| {
                button(
                    t,
                    "viewer-flavour",
                    "Open Flavour",
                    Some(&icons::CAN),
                    Variant::Ghost,
                    Some(Message::MonsterShow(Section::Flavour(index))),
                )
            }));
    }
    let count = viewing.among.len();
    let steps = row()
        .gap(size::GAP)
        .center_y()
        .child(step(t, "viewer-back", "Previous card", true))
        .child(
            text(format!("{} of {count}", viewing.at + 1))
                .font(ty::NUMERIC)
                .color(t.muted),
        )
        .child(step(t, "viewer-on", "Next card", false));
    let body = row()
        .w_full()
        .px(16.0)
        .pb(16.0)
        .gap(20.0)
        .child(show)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(18.0)
                .child(words)
                .child(actions)
                .child(el().grow(1.0))
                .children((count > 1).then_some(steps)),
        );
    Dialog::new("card-viewer", can.flavour().name)
        .open(true)
        .fit()
        .width(640.0)
        .on_close(|s: &mut App| s.ui.monster.viewing = None)
        .child(body)
        .build(k, layer);
}

/// An arrow to the card before or after.
fn step(t: &Theme, key: &str, help: &str, back: bool) -> El {
    icon_button(
        t,
        key,
        if back {
            &icons::CHEVRON_LEFT
        } else {
            &icons::CHEVRON_RIGHT
        },
        help,
        Variant::Secondary,
        Some(Message::MonsterLook(Look::Step(if back { -1 } else { 1 }))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn can(id: i64, flavour: &str, rarity: Rarity) -> Can {
        Can {
            id,
            flavour: flavour.into(),
            at: id,
            rarity,
            seed: 0,
        }
    }

    fn collected() -> Vec<Can> {
        vec![
            can(1, "ultra-white", Rarity::Common),
            can(2, "khaotic", Rarity::Legendary),
            can(3, "ultra-white", Rarity::Rare),
            can(4, "ultra-white", Rarity::Common),
            can(5, "bad-apple", Rarity::Common),
        ]
    }

    fn ids(stacks: &[Stack]) -> Vec<(i64, u32)> {
        stacks
            .iter()
            .map(|stack| (stack.top.id, stack.count))
            .collect()
    }

    #[test]
    fn cards_alike_lie_in_one_stack_under_their_newest() {
        let cans = collected();
        assert_eq!(
            ids(&stacks(&cans, None, Order::Newest, false)),
            [(5, 1), (4, 2), (3, 1), (2, 1)]
        );
        assert_eq!(
            ids(&stacks(&cans, None, Order::Newest, true)),
            [(5, 1), (4, 1), (3, 1), (2, 1), (1, 1)]
        );
    }

    #[test]
    fn cards_sort_by_rarity_or_by_the_flavour_drunk_most() {
        let cans = collected();
        assert_eq!(
            ids(&stacks(&cans, None, Order::Rarest, false)),
            [(2, 1), (3, 1), (5, 1), (4, 2)]
        );
        // Ultra White first, its Rare before its Commons, then the later of the other two.
        assert_eq!(
            ids(&stacks(&cans, None, Order::Flavour, false)),
            [(3, 1), (4, 2), (5, 1), (2, 1)]
        );
    }

    #[test]
    fn a_rarity_leaves_only_its_cards() {
        let cans = collected();
        assert_eq!(
            ids(&stacks(&cans, Some(Rarity::Common), Order::Newest, false)),
            [(5, 1), (4, 2)]
        );
        assert!(stacks(&cans, Some(Rarity::Mythic), Order::Newest, false).is_empty());
    }

    #[test]
    fn the_viewer_goes_round_at_both_ends() {
        let mut viewing = Viewing {
            whose: None,
            at: 0,
            among: ["a", "b", "c"].map(String::from).into(),
        };
        viewing.step(-1);
        assert_eq!(viewing.at, 2);
        viewing.step(1);
        assert_eq!(viewing.at, 0);
        viewing.step(1);
        assert_eq!(viewing.at, 1);
    }
}
