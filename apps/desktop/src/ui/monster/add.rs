//! Adding a can: the few flavours it is likely to be, a line of flavours at a time, or a search
//! over all of them. Each is a tile with its can on it, so the one in your hand is found by its
//! looks as much as by its name.

use rune::{Cursor, El, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::{dispatch, send};
use super::super::icons;
use super::super::theme::{Theme, motion, radius, rgb, ty};
use super::super::widgets::{Variant, button, error_text, faint, muted, search_field};
use super::cards::{dot, flavour_can};
use super::{Page, chip, set};
use crate::monster::facts::{self, Pick, Why};
use crate::monster::{self, Flavour, Notice, flavours};
use crate::{App, Message};

/// The least width of a tile, and the gap between two.
const TILE: f32 = 172.0;
const GAP: f32 = 8.0;
/// How many flavours are offered at most before you ask for more.
const PICKS: usize = 5;
/// The tiles of what you're likely to add are taller than those of a line or a search.
const TALL: f32 = 92.0;
const LOW: f32 = 60.0;

/// The panel, `w` points wide.
pub fn panel(s: &App, t: &Theme, k: &Kit, w: f32) -> El {
    let tracker = &s.monster;
    let open = tracker.load_error.is_none()
        && tracker.reveal.is_none()
        && !tracker.adding
        && !tracker.loading;
    let searching = !tracker.query.trim().is_empty();
    let line = s.ui.monster.line.filter(|_| !searching);
    let columns = (((w + GAP) / (TILE + GAP)) as usize).clamp(1, PICKS);

    let matches = if searching {
        let mut found = monster::favourites(&tracker.cans, &tracker.query);
        found.retain(|(index, _)| monster::offered(*index));
        found
    } else {
        Vec::new()
    };
    let search = search_field(
        k,
        &s.ui.monster_search,
        |s: &mut App| &mut s.ui.monster_search,
        &format!("Search all {} flavours", flavours().len()),
        Message::MonsterSearch,
        // Enter takes the first match, so a search and Enter is the quickest way in.
        matches
            .first()
            .filter(|_| open)
            .map(|(index, _)| Message::MonsterConfirm(Some(*index))),
    )
    .key("monster-search")
    .w_full();
    let beside = w >= 520.0;
    let title = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(12.0)
        .center_y()
        .child(text("Add a Can").font(ty::TITLE).color(t.text))
        .children(status(s, t));
    let failed = failure(s, t);
    let head = if beside {
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(title.children(failed.map(|error| error.grow(1.0).w(0.0))))
            .child(search.w(240.0))
    } else {
        // Too narrow for a sentence beside the title.
        col()
            .w_full()
            .gap(8.0)
            .child(title)
            .children(failed.map(|error| error.w_full()))
            .child(search)
    };

    let mut tiles = el().w_full().equal_columns(columns).gap(GAP);
    let mut none = None;
    if searching {
        if matches.is_empty() {
            none = Some(muted(t, "No flavour by that name.").key("monster-no-match"));
            // What a flavour that isn't here goes by.
            let other = monster::flavour_index(monster::OTHER);
            let of_it = tracker
                .cans
                .iter()
                .filter(|can| can.flavour_index() == other);
            let caption = had(of_it.count() as u32);
            tiles = tiles.child(tile(s, t, other, LOW, caption, open, false));
        }
        for (place, (index, count)) in matches.iter().enumerate() {
            let caption = had(*count);
            tiles = tiles.child(tile(s, t, *index, LOW, caption, open, place == 0));
        }
    } else if let Some(line) = line {
        let counts = monster::favourites(&tracker.cans, "");
        let of_line = |index: &usize| flavours()[*index].line == line && monster::offered(*index);
        for index in (0..flavours().len()).filter(of_line) {
            let count = counts
                .iter()
                .find(|(known, _)| *known == index)
                .map_or(0, |(_, count)| *count);
            tiles = tiles.child(tile(s, t, index, LOW, had(count), open, false));
        }
    } else {
        // A single row, or two where only a couple fit in one.
        let wanted = if columns >= 3 { columns } else { 4 };
        let now = chrono::Utc::now().timestamp();
        for pick in facts::picks(&tracker.cans, now, wanted) {
            tiles = tiles.child(tile(s, t, pick.flavour, TALL, why(&pick), open, false));
        }
    }

    let mut panel = col()
        .key("monster-add")
        .w_full()
        .gap(10.0)
        .child(head)
        .child(lines(t, line, searching))
        .children(none)
        .child(tiles);
    if let Some(error) = &tracker.load_error {
        panel = panel.child(error_text(
            t,
            format!("{error} You can't add cans until it opens again."),
        ));
    }
    panel
}

/// Why the last can or the collection didn't come through, with another try at the collection.
pub(super) fn failure(s: &App, t: &Theme) -> Option<El> {
    let (error, again) = match s.monster.notice.as_ref()? {
        _ if s.monster.loading => return None,
        Notice::Failed(error) => (error, false),
        Notice::NotLoaded(error) => (error, true),
        Notice::Added(_) => return None,
    };
    let retry = again.then(|| {
        button(
            t,
            "monster-try-again",
            "Try Again",
            None,
            Variant::Secondary,
            Some(Message::MonsterReload),
        )
        .shrink_by(0.0)
    });
    Some(
        row()
            .key("monster-notice")
            .gap(12.0)
            .center_y()
            .child(error_text(t, error.clone()).shrink().min_w(0.0))
            .children(retry),
    )
}

/// What is going on with the collection, beside the panel's title.
fn status(s: &App, t: &Theme) -> Option<El> {
    let tracker = &s.monster;
    if tracker.loading {
        return Some(faint(t, "Loading your collection…").key("monster-loading"));
    }
    match tracker.notice.as_ref()? {
        // Saying what it is would give a card still face down away.
        Notice::Added(_) if tracker.hidden_can().is_some() => None,
        Notice::Added(rarity) => Some(
            row()
                .key("monster-notice")
                .gap(6.0)
                .center_y()
                .child(dot(rgb(rarity.color()), 8.0))
                .child(
                    text(format!("{} card added", rarity.name()))
                        .font(ty::SMALL)
                        .color(t.muted),
                ),
        ),
        Notice::Failed(_) | Notice::NotLoaded(_) => None,
    }
}

/// Which flavours the tiles are: the likely ones, or a line of them.
fn lines(t: &Theme, line: Option<&'static str>, searching: bool) -> El {
    let choose = |name: Option<&'static str>| {
        set(move |page: &mut Page| {
            page.line = name;
            page.offered = None;
        })
    };
    let mut row = row()
        .key("monster-lines")
        .role("radiogroup")
        .label("Which flavours to choose from")
        .w_full()
        .gap(4.0)
        .flex_wrap();
    let all = std::iter::once((None, "For You".to_owned(), None)).chain(
        facts::lines()
            .into_iter()
            .map(|(name, count)| (Some(name), name.to_owned(), Some(count))),
    );
    for (name, label, count) in all {
        let on = !searching && line == name;
        let key = name.map_or_else(
            || "monster-line-yours".to_owned(),
            |name| format!("monster-line-{}", name.to_lowercase()),
        );
        let mut chip = chip(t, key, on)
            .role("radio")
            .checked(on)
            .label(match count {
                Some(count) => format!("{label}, {count}"),
                None => label.clone(),
            })
            .child(
                text(label)
                    .font(ty::LABEL)
                    .color(if on { t.text } else { t.muted })
                    .a11y_hidden(),
            )
            .children(count.map(|count| {
                text(count.to_string())
                    .font(ty::CAPTION)
                    .color(t.faint)
                    .a11y_hidden()
            }));
        chip = if searching {
            // A search looks through every line, so choosing one ends it.
            chip.on_press({
                let choose = choose(name);
                move |s: &mut App, tx: &mut Tx| {
                    dispatch(s, tx, Message::MonsterSearch(String::new()));
                    choose(s, tx);
                }
            })
        } else {
            chip.on_press(choose(name))
        };
        row = row.child(chip);
    }
    row
}

/// How often you had a flavour, under its name.
fn had(count: u32) -> String {
    match count {
        0 => "Not tried yet".to_owned(),
        1 => "1 can".to_owned(),
        n => format!("{n} cans"),
    }
}

/// Why a flavour is offered, under its name.
fn why(pick: &Pick) -> String {
    match pick.why {
        Why::Usual => format!("Your usual, {}", had(pick.count)),
        Why::Last => format!("Your last one, {}", had(pick.count)),
        Why::Yours | Why::Popular => had(pick.count),
    }
}

/// One flavour to add, `h` points tall: its can, its name and a line about it. Pressing it asks
/// before it adds one. `open` is false while a card is being opened, or the collection can't be
/// saved; `enter` marks the one the Enter key takes.
fn tile(s: &App, t: &Theme, index: usize, h: f32, caption: String, open: bool, enter: bool) -> El {
    let flavour: &Flavour = &flavours()[index];
    let key = format!("monster-flavour-{}", flavour.id);
    let pointed = s.ui.can_hover.as_deref() == Some(key.as_str());
    let aka = flavour.also_known_as();
    let label = match &aka {
        Some(aka) => format!("Add a can of {}. {aka}", flavour.name),
        None => format!("Add a can of {}", flavour.name),
    };
    let tall = h >= TALL;
    // How often you had it isn't known before the collection is.
    let caption = if s.monster.unread() {
        " ".to_owned()
    } else {
        caption
    };
    let mut name = row().w_full().gap(4.0).center_y().child(
        text(flavour.name)
            .font(ty::BODY_STRONG)
            .color(t.text)
            .shrink()
            .min_w(0.0)
            .wrap()
            .max_lines(2),
    );
    if let Some(aka) = aka {
        name = name.child(aliases_info(t, flavour, aka));
    }
    // Under the name, which has the tile's whole width that way.
    let caption = row()
        .w_full()
        .gap(6.0)
        .child(
            text(caption)
                .font(ty::CAPTION)
                .color(t.faint)
                .truncate()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .children(enter.then(|| text("Enter").font(ty::CAPTION).color(t.muted)));
    let tile = row()
        .key(key.clone())
        .role("button")
        .label(label)
        .min_h(h)
        .pl(if tall { 14.0 } else { 12.0 })
        .pr(10.0)
        .gap(if tall { 14.0 } else { 12.0 })
        .center_y()
        .radius(radius::CARD)
        .fill(if t.dark { t.recess } else { t.surface })
        .border(
            1.0,
            if enter {
                t.accent.alpha(0.7)
            } else {
                t.hairline
            },
        )
        .child(flavour_can(
            index,
            h - if tall { 22.0 } else { 16.0 },
            pointed && open,
        ))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(name)
                .child(caption)
                .a11y_hidden(),
        );
    if open {
        let over = key;
        tile.focusable(true)
            .cursor(Cursor::Pointer)
            .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
            .hover(t.wash(0.05))
            .press_scale(0.98)
            .motion(motion::QUICK)
            .on_hover_change(move |s: &mut App, inside: bool, _: &mut Tx| {
                // The can leans toward the pointer, and the caffeine chart shows what one of it
                // now would come to.
                if inside {
                    s.ui.can_hover = Some(over.clone());
                    s.ui.monster.offered = Some(index);
                } else if s.ui.can_hover.as_deref() == Some(over.as_str()) {
                    s.ui.can_hover = None;
                    s.ui.monster.offered = None;
                }
            })
            .on_press(send(Message::MonsterConfirm(Some(index))))
    } else {
        tile.disabled(true).dim(0.5)
    }
}

/// A small "i" whose tooltip names the other names a flavour is sold under.
pub fn aliases_info(t: &Theme, flavour: &Flavour, aka: String) -> El {
    el().key(format!("monster-aka-{}", flavour.id))
        .size(14.0, 16.0)
        .center()
        .help(aka)
        .child(icon(&icons::INFO, 12.0).color(t.faint).a11y_hidden())
}
