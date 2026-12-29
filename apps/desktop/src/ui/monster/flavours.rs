//! Every flavour there is, on the shelves of a cooler, and one flavour's own page.

use std::collections::BTreeMap;
use std::rc::Rc;

use chrono::NaiveDate;
use rune::{Color, El, TextStyle, col, el, row, text};
use rune_kit::Kit;

use super::super::dispatch::send;
use super::super::icons;
use super::super::theme::{Theme, motion, radius, rgb, ty};
use super::super::widgets::{Variant, button, choice, error_text, muted, search_field};
use super::add::{aliases_info, failure};
use super::cards::{CARD_RATIO, CORNER, SMALL_CARD, cabinet, dot, flavour_can, hovering};
use super::collection::{Stack, Viewing, grid, more, tile};
use super::figures::{ByDay, UNKNOWN, share_bar};
use super::words::{cans as cans_text, days, local_date, percent, short_date};
use super::{Look, fact, stage, year};
use crate::monster::{self, Board, Can, Flavour, Rarity, Section, facts, flavours};
use crate::{App, Message};

/// Which flavours the album shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Album {
    #[default]
    All,
    Found,
    Missing,
}

impl Album {
    const ALL: [Self; 3] = [Self::All, Self::Found, Self::Missing];

    fn shows(self, cans: &[&Can]) -> bool {
        match self {
            Self::All => true,
            Self::Found => !cans.is_empty(),
            Self::Missing => cans.is_empty(),
        }
    }
}

/// A can on its shelf, the room it has there, and the shelf's own edge under it.
const CAN: f32 = 96.0;
const SPOT: f32 = 84.0;
const SPOT_H: f32 = CAN + 14.0;
const EDGE: f32 = 3.0;
/// The room between two lines' shelves.
const BETWEEN: f32 = 26.0;

/// The album: a cooler with a shelf for each line of flavours. Every flavour has its place on
/// it whether you have found it or not, so all of them are in sight at once.
pub fn album(s: &App, t: &Theme, k: &Kit, room: f32, reduced: bool) -> Vec<El> {
    let counted = s.monster.counted();
    let mut cans: Vec<Vec<&Can>> = vec![Vec::new(); flavours().len()];
    for can in counted.iter() {
        cans[can.flavour_index()].push(can);
    }
    let found = cans.iter().filter(|cans| !cans.is_empty()).count();
    let unread = s.monster.unread();
    let page = &s.ui.monster;
    let album = page.album;
    let query = page.album_query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();

    let head = row()
        .key("monster-album-head")
        .w_full()
        .gap(16.0)
        .center_y()
        .flex_wrap()
        .child(
            col()
                .gap(6.0)
                .child(
                    row()
                        .gap(8.0)
                        .items_baseline()
                        .child(
                            text(if unread {
                                UNKNOWN.to_owned()
                            } else {
                                found.to_string()
                            })
                            .font(ty::FIGURE)
                            .color(if unread {
                                t.faint
                            } else {
                                t.text
                            }),
                        )
                        .child(
                            text(format!("of {} flavours found", flavours().len()))
                                .font(ty::TITLE)
                                .color(t.muted),
                        ),
                )
                .child(share_bar(t, found as f32 / flavours().len() as f32, t.accent).w(280.0)),
        )
        .child(el().grow(1.0))
        .child(
            search_field(
                k,
                &s.ui.monster_album_search,
                |s: &mut App| &mut s.ui.monster_album_search,
                "Search flavours",
                Message::MonsterAlbumSearch,
                None,
            )
            .key("monster-album-search")
            .w(220.0),
        )
        .child(choice(
            t,
            "monster-album",
            "Which flavours to show",
            [&icons::LAYOUT_GRID, &icons::CHECK, &icons::EYE_OFF]
                .into_iter()
                .zip(["All", "Found", "Missing"])
                .zip(Album::ALL)
                .map(|((glyph, name), album)| {
                    (glyph, name, Message::MonsterLook(Look::Album(album)))
                })
                .collect(),
            Album::ALL.iter().position(|one| *one == album),
        ));

    let across = (((room - 32.0) / SPOT) as usize).max(1);
    // The long lines first, so that the short ones stand beside each other.
    let mut lines = facts::lines();
    lines.sort_by_key(|(_, of_line)| std::cmp::Reverse(*of_line));
    let mut shelves = Vec::new();
    for (line, of_line) in lines {
        let in_line = || (0..flavours().len()).filter(|index| flavours()[*index].line == line);
        let shown: Vec<usize> = in_line()
            .filter(|index| album.shows(&cans[*index]) && flavours()[*index].matches(&words))
            .collect();
        if shown.is_empty() {
            continue;
        }
        let have = in_line().filter(|index| !cans[*index].is_empty()).count();
        let places: Vec<El> = shown
            .iter()
            .map(|index| place(s, t, *index, &cans[*index], reduced))
            .collect();
        // A line of one can still has room for its name.
        let w = (places.len().min(across) as f32 * SPOT).max(120.0);
        let have = if unread {
            UNKNOWN.to_owned()
        } else {
            have.to_string()
        };
        shelves.push((line, format!("{have} of {of_line}"), places, w));
    }
    let widths: Vec<f32> = shelves.iter().map(|(.., w)| *w).collect();
    let edges = edges(&widths, across as f32 * SPOT);
    let cooler = if shelves.is_empty() {
        muted(
            t,
            if words.is_empty() {
                "Nothing here yet."
            } else {
                "No flavour by that name here."
            },
        )
        .key("monster-album-none")
    } else {
        cabinet()
            .key("monster-cooler")
            .w_full()
            .py(24.0)
            .center()
            .child(
                row()
                    .w(across as f32 * SPOT)
                    .gap(BETWEEN)
                    .items_start()
                    .flex_wrap()
                    .children(shelves.into_iter().zip(edges).map(
                        |((line, found, places, w), edge)| {
                            shelf(line, found, places, across, w, edge)
                        },
                    )),
            )
    };
    // Without the collection the figures are unknown, and this is why.
    let why = unread
        .then(|| failure(s, t))
        .flatten()
        .or_else(|| closed(s, t));
    std::iter::once(head).chain(why).chain([cooler]).collect()
}

/// Why the collection kept on this computer can't be read, so that no can can be added.
fn closed(s: &App, t: &Theme) -> Option<El> {
    let error = s.monster.load_error.as_ref()?;
    Some(error_text(t, error.clone()).key("monster-closed"))
}

/// How long the edge under each line's cans is. Lines stand next to each other while there is
/// room for them in `full`, and the edges of those that do join into one shelf across all of it.
fn edges(widths: &[f32], full: f32) -> Vec<f32> {
    let mut from = 0.0;
    widths
        .iter()
        .enumerate()
        .map(|(n, w)| {
            let next = from + w + BETWEEN;
            let last = widths.get(n + 1).is_none_or(|after| next + after > full);
            let edge = if last { full - from } else { w + BETWEEN };
            from = if last { 0.0 } else { next };
            edge
        })
        .collect()
}

/// A line's cans `w` points wide on their shelf, with as many more under it as they need at
/// `across` side by side.
fn shelf(line: &str, found: String, places: Vec<El>, across: usize, w: f32, edge: f32) -> El {
    let head = row()
        .pl(6.0)
        .gap(8.0)
        .items_baseline()
        .child(text(line.to_owned()).font(ty::TITLE).color(Color::WHITE))
        .child(
            text(found)
                .font(ty::NUMERIC)
                .color(Color::WHITE.alpha(0.55)),
        );
    let mut shelf = col()
        .key(format!("monster-album-{}", line.to_lowercase()))
        .w(w)
        .gap(12.0)
        .child(head);
    let rows = places.len().div_ceil(across);
    let mut places = places.into_iter();
    for n in 0..rows {
        let edge = el()
            .absolute(0.0, SPOT_H)
            .w(edge)
            .h(EDGE)
            .fill(Color::WHITE.alpha(0.2))
            .a11y_hidden();
        let on_it = row().items_start().children(places.by_ref().take(across));
        shelf = shelf.child(el().key(format!("shelf-{n}")).w(w).child(edge).child(on_it));
    }
    shelf
}

/// A flavour's place on the shelf: its can lit in its own colour, with how many you had and a
/// dot for each rarity you've pulled, or the can in the dark until you find it.
fn place(s: &App, t: &Theme, index: usize, cans: &[&Can], reduced: bool) -> El {
    let flavour = &flavours()[index];
    let key = format!("flavour-{}", flavour.id);
    let pointed = s.ui.can_hover.as_deref() == Some(key.as_str());
    let found = !cans.is_empty();
    let mut spot = el().size(SPOT, SPOT_H).items_end().justify_center();
    if found {
        // A light in the shelf under it.
        let light = rgb(flavour.palette[1]);
        let lit = if pointed { 0.75 } else { 0.5 };
        spot = spot.child(
            el().absolute(0.0, 0.0)
                .size(SPOT, SPOT_H)
                .radial_gradient(
                    [0.5, 1.0],
                    SPOT * 0.62,
                    [
                        (0.0, light.alpha(lit)),
                        (0.5, light.alpha(lit * 0.45)),
                        (1.0, light.alpha(0.0)),
                    ],
                )
                .a11y_hidden(),
        );
    }
    spot = spot.child(
        flavour_can(index, CAN, pointed && !reduced)
            .opacity(match (found, pointed) {
                (true, _) => 1.0,
                (false, true) => 0.85,
                (false, false) => 0.26,
            })
            .offset(0.0, if pointed { -4.0 } else { 0.0 })
            .motion(motion::QUICK),
    );
    let mut place = col()
        .key(key.clone())
        .role("button")
        .label(match cans.len() {
            0 => format!("{}, not found yet", flavour.name),
            n => format!("{}, {}", flavour.name, cans_text(n as u32)),
        })
        .w(SPOT)
        .pb(6.0)
        .radius(radius::ROW)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .press_scale(0.97)
        .motion(motion::QUICK)
        .on_hover_change(hovering(key))
        .on_press(send(Message::MonsterShow(Section::Flavour(index))))
        .child(spot)
        .child(
            el().w(SPOT).pt(EDGE + 7.0).center().child(
                text(flavour.name)
                    .w(SPOT - 6.0)
                    .font(TextStyle::new(10.5, if found { 600.0 } else { 450.0 }))
                    .color(Color::WHITE.alpha(match (found, pointed) {
                        (true, _) | (_, true) => 0.95,
                        _ => 0.5,
                    }))
                    .align(rune::Align::Center)
                    .wrap()
                    .max_lines(3),
            ),
        );
    if found {
        let pulled = |rarity: Rarity| cans.iter().any(|can| can.rarity() == rarity);
        let dots = Rarity::ALL.map(|rarity| {
            dot(
                if pulled(rarity) {
                    rgb(rarity.color())
                } else {
                    Color::WHITE.alpha(0.18)
                },
                5.0,
            )
        });
        place = place.child(
            row()
                .w(SPOT)
                .pt(5.0)
                .gap(3.0)
                .center()
                .children(dots)
                .child(
                    text(format!("×{}", cans.len()))
                        .font(TextStyle::new(10.0, 600.0).features("'tnum' 1"))
                        .color(Color::WHITE.alpha(0.7))
                        .ml(3.0),
                )
                .a11y_hidden(),
        );
    }
    place
}

/// One flavour's page: its best card, what you've pulled of it, when, and every card.
pub fn page(
    s: &App,
    t: &Theme,
    index: usize,
    room: f32,
    today: NaiveDate,
    reduced: bool,
) -> Vec<El> {
    let Some(flavour) = flavours().get(index) else {
        return Vec::new();
    };
    let tracker = &s.monster;
    let cans: Vec<Can> = tracker
        .counted()
        .iter()
        .filter(|can| can.flavour_index() == index)
        .cloned()
        .collect();
    // While one of these is being opened it is the one on show; it isn't counted yet.
    let opened = tracker
        .reveal
        .as_ref()
        .and_then(|reveal| {
            tracker
                .cans
                .iter()
                .find(|can| can.identity() == reveal.identity)
        })
        .filter(|can| can.flavour_index() == index);
    // The card you put in the cabinet, if it's one of these; otherwise the best of them.
    let hero = opened
        .or_else(|| {
            let selected = tracker.selected.as_deref()?;
            cans.iter().find(|can| can.identity() == selected)
        })
        .or_else(|| monster::best(&cans));
    let board = Board::new(&cans, today, |at| local_date(at).unwrap_or(today));
    let mut by_day: ByDay = BTreeMap::new();
    for can in &cans {
        by_day
            .entry(local_date(can.at).unwrap_or(today))
            .or_default()
            .push(can);
    }
    let beside = if room >= stage::BESIDE {
        room - stage::WIDTH - stage::GAP
    } else {
        room
    };
    let within = beside >= RARITIES;
    let pulled = rarities(
        s,
        t,
        flavour,
        &cans,
        if within { beside } else { room },
        reduced,
    );
    let mut pulled = Some(pulled);
    let facts = col()
        .key("flavour-facts")
        .gap(22.0)
        .child(heading(s, t, index, flavour))
        .children(failure(s, t).or_else(|| closed(s, t)))
        .child(figures(t, s, flavour, &cans, &board, today))
        .children(pulled.take_if(|_| within));
    let mut parts = vec![stage::top(
        s,
        t,
        room,
        hero,
        // The can as it stands in the cooler until it is found.
        col()
            .gap(14.0)
            .center()
            .child(flavour_can(index, 176.0, false).opacity(0.26))
            .child(stage::note("None of these yet")),
        facts,
        reduced,
    )];
    parts.extend(pulled);
    if cans.is_empty() {
        return parts;
    }
    parts.push(year::year(
        s,
        t,
        &board,
        &by_day,
        Some(flavour),
        today,
        room,
    ));
    let among: Rc<[String]> = cans.iter().rev().map(Can::identity).collect();
    let card = |(at, top): (usize, &Can)| {
        tile(
            t,
            format!("card-{}", top.identity()),
            SMALL_CARD,
            &Stack { top, count: 1 },
            Viewing {
                whose: None,
                at,
                among: among.clone(),
            },
            s.ui.can_hover.as_deref(),
            reduced,
        )
    };
    let newest = cans.iter().rev().take(tracker.shown);
    let tiles = newest.enumerate().map(card).collect();
    parts.push(
        col()
            .key("flavour-cards")
            .w_full()
            .gap(12.0)
            .child(
                text(format!("Every {}", flavour.name))
                    .font(ty::TITLE)
                    .color(t.text),
            )
            .child(grid(tiles, room))
            .children(more(t, cans.len(), tracker.shown)),
    );
    parts
}

/// The flavour by name and line, with the way to add another can of it.
fn heading(s: &App, t: &Theme, index: usize, flavour: &'static Flavour) -> El {
    let tracker = &s.monster;
    let free = tracker.reveal.is_none() && !tracker.adding && !tracker.loading;
    row()
        .w_full()
        .gap(16.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(flavour.name).font(ty::DISPLAY).color(t.text).wrap())
                .child(
                    row()
                        .gap(6.0)
                        .center_y()
                        .child(muted(t, flavour.line))
                        .children(
                            flavour
                                .also_known_as()
                                .map(|aka| aliases_info(t, flavour, aka)),
                        ),
                ),
        )
        .child(button(
            t,
            "flavour-add",
            "Add a Can",
            Some(&icons::PLUS),
            Variant::Primary,
            (free && tracker.load_error.is_none()).then_some(Message::MonsterConfirm(Some(index))),
        ))
}

fn figures(
    t: &Theme,
    s: &App,
    flavour: &Flavour,
    cans: &[Can],
    board: &Board,
    today: NaiveDate,
) -> El {
    let everything = s.monster.counted().len() as u32;
    if cans.is_empty() {
        return muted(
            t,
            format!("Add a can of {} and its card lands here.", flavour.name),
        )
        .key("flavour-stats");
    }
    let date = |can: Option<&Can>| {
        can.and_then(|can| local_date(can.at))
            .map_or_else(String::new, |date| short_date(date, today))
    };
    row()
        .key("flavour-stats")
        .w_full()
        .gap(36.0)
        .items_end()
        .flex_wrap()
        .child(
            row()
                .gap(8.0)
                .items_baseline()
                .child(text(board.total.to_string()).font(ty::FIGURE).color(t.text))
                .child(
                    text(if board.total == 1 { "can" } else { "cans" })
                        .font(ty::TITLE)
                        .color(t.muted),
                ),
        )
        .child(fact(
            t,
            "Of all your cans",
            percent(board.total, everything),
        ))
        .child(fact(t, "First", date(cans.first())))
        .child(fact(t, "Latest", date(cans.last())))
        .child(fact(t, "Longest streak", days(board.longest_streak)))
        .child(fact(t, "Drunk", format!("{:.1} litres", board.litres)))
}

/// The width from which the five rarities stand beside the cabinet, on cards of 126 pt at least.
const RARITIES: f32 = 700.0;

/// A place for the flavour's card at each rarity: the newest you pulled with how many there
/// are, or the odds of the one still missing. All five in one row, `w` points wide.
fn rarities(s: &App, t: &Theme, flavour: &Flavour, cans: &[Can], w: f32, reduced: bool) -> El {
    let gap = ((w - (SMALL_CARD + 6.0) * 5.0) / 4.0)
        .floor()
        .clamp(10.0, 40.0);
    let card = ((w - gap * 4.0) / 5.0 - 6.0)
        .floor()
        .clamp(60.0, SMALL_CARD);
    let mut places = row().w_full().gap(gap);
    let among: Rc<[String]> = Rarity::ALL
        .into_iter()
        .filter_map(|rarity| cans.iter().rev().find(|can| can.rarity() == rarity))
        .map(Can::identity)
        .collect();
    for rarity in Rarity::ALL {
        let count = cans.iter().filter(|can| can.rarity() == rarity).count() as u32;
        let newest = cans.iter().rev().find(|can| can.rarity() == rarity);
        let face = match newest {
            Some(top) => {
                let at = among.iter().position(|one| *one == top.identity());
                tile(
                    t,
                    format!("variant-{}", rarity.name()),
                    card,
                    &Stack { top, count },
                    Viewing {
                        whose: None,
                        at: at.unwrap_or(0),
                        among: among.clone(),
                    },
                    s.ui.can_hover.as_deref(),
                    reduced,
                )
            }
            None => el()
                .key(format!("variant-empty-{}", rarity.name()))
                .role("img")
                .label(format!("No {} {} yet", rarity.name(), flavour.name))
                .padding(3.0)
                .child(
                    el().size(card, card * CARD_RATIO)
                        .radius(card * CORNER)
                        .border(1.0, t.wash(0.14))
                        .center()
                        .child(text("Not yet").font(ty::SMALL).color(t.faint)),
                ),
        };
        places = places.child(
            col().gap(6.0).center().child(face).child(
                row()
                    .gap(5.0)
                    .center_y()
                    .child(dot(rgb(rarity.color()), 8.0))
                    .child(text(rarity.name()).font(ty::SMALL_STRONG).color(t.text))
                    .child(
                        text(match rarity.permille() {
                            share if share >= 100 => format!("{}%", share / 10),
                            share => format!("1 in {}", 1000 / share),
                        })
                        .font(ty::SMALL)
                        .color(t.faint),
                    )
                    .help(format!(
                        "{}% of cans are {}",
                        rarity.permille() as f32 / 10.0,
                        rarity.name()
                    )),
            ),
        );
    }
    places.key("flavour-rarities")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_beside_each_other_stand_on_one_shelf_as_long_as_the_cooler() {
        let full = SPOT * 16.0;
        let w = |cans: f32| cans * SPOT;
        // Sixteen fill it, thirteen don't but nothing fits behind them, and then three that do.
        let widths = [w(16.0), w(13.0), w(5.0), w(3.0), 120.0];
        let edges = edges(&widths, full);
        assert_eq!(edges[..2], [full, full]);
        assert_eq!(edges[2..4], [w(5.0) + BETWEEN, w(3.0) + BETWEEN]);
        assert_eq!(edges[2..].iter().sum::<f32>(), full);
        assert!(edges[4] > 120.0);
        // One line that a search found is on a whole shelf too.
        assert_eq!(super::edges(&[w(2.0)], full), [full]);
    }
}
