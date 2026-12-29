//! What pages and dialogs are laid out with: cards, groups, titles, rows of a form, scrolling.

use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::send;
use super::super::icons;
use super::super::theme::{Theme, motion, radius, size, ty};
use super::words::faint;
use crate::{App, Message};

/// A grouped box for one task: flat, with a hairline edge. Shadows belong to things that float
/// above the window (menus, dialogs), not to content.
pub fn card(t: &Theme) -> El {
    col()
        .w_full()
        .padding(size::CARD_PAD)
        .gap(12.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
}

/// A settings-style group: rows separated by inset hairlines, no padding of its own.
pub fn group(t: &Theme, rows: impl IntoIterator<Item = El>) -> El {
    let mut g = col()
        .w_full()
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .clip_rounded(radius::CARD);
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 {
            g = g.child(el().h(1.0).w_full().px(size::CARD_PAD).child(divider(t)));
        }
        g = g.child(r);
    }
    g
}

/// A line in a box of its own that opens and folds what stands under it: `words` say what that
/// is, `trailing` how much of it there is or whom it is for.
pub fn fold_row(
    t: &Theme,
    key: &str,
    words: String,
    trailing: String,
    open: bool,
    toggle: impl Fn(&mut App) + 'static,
) -> El {
    let trailing = Some(faint(t, trailing));
    group(t, [fold_line(t, key, words, None, trailing, open, toggle)])
}

/// The same line without the box, as one of a group's rows. `inside` says under its words what it
/// opens to, for as long as it is folded.
pub fn fold_line(
    t: &Theme,
    key: &str,
    words: String,
    inside: Option<String>,
    trailing: Option<El>,
    open: bool,
    toggle: impl Fn(&mut App) + 'static,
) -> El {
    // As tall open as it is folded, so what is under it comes out from under it.
    let height = if inside.is_some() { 52.0 } else { 44.0 };
    row()
        .key(key.to_owned())
        .role("button")
        .label(words.clone())
        .expanded(open)
        .w_full()
        .min_h(height)
        .px(size::CARD_PAD)
        .gap(10.0)
        .center_y()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.04))
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .on_press(toggle)
        .child(chevron(t, open))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .a11y_hidden()
                .child(
                    text(words)
                        .font(ty::BODY)
                        .color(t.text)
                        .truncate_fade()
                        .w_full(),
                )
                .children(inside.filter(|_| !open).map(|inside| {
                    text(inside)
                        .font(ty::CAPTION)
                        .color(t.faint)
                        .truncate_fade()
                        .w_full()
                })),
        )
        .children(trailing.map(El::a11y_hidden))
}

/// The same as a small button, for what a form folds away: no row of its own to fill, and as
/// quiet as the words beside it.
pub fn fold_button(
    t: &Theme,
    key: &str,
    words: &str,
    open: bool,
    toggle: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    row()
        .key(key.to_owned())
        .role("button")
        .label(words.to_owned())
        .expanded(open)
        .h(size::CONTROL)
        .px(6.0)
        .gap(6.0)
        .center_y()
        .radius(radius::CONTROL)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .on_press(toggle)
        .child(chevron(t, open))
        .child(
            text(words.to_owned())
                .font(ty::BODY)
                .color(t.muted)
                .a11y_hidden(),
        )
}

/// Leads what opens and folds, and turns down while it is open.
fn chevron(t: &Theme, open: bool) -> El {
    icon(&icons::CHEVRON_RIGHT, 14.0)
        .color(t.faint)
        .rotate(if open {
            std::f32::consts::FRAC_PI_2
        } else {
            0.0
        })
        .motion(motion::QUICK)
        .a11y_hidden()
}

/// [`group`] for a list in a dialog: as tall as its rows while the window has room for them, and
/// scrolling inside its frame once it hasn't, so the dialog's buttons stay in reach. It stands
/// in a [`dialog_body`].
pub fn scroll_group(t: &Theme, k: &Kit, key: &str, rows: impl IntoIterator<Item = El>) -> El {
    let mut list = col().w_full();
    for (index, line) in rows.into_iter().enumerate() {
        if index > 0 {
            list = list.child(el().h(1.0).w_full().px(size::CARD_PAD).child(divider(t)));
        }
        list = list.child(line);
    }
    col()
        .w_full()
        .shrink()
        .min_h(0.0)
        .radius(radius::CARD)
        .fill(t.surface)
        .border(1.0, t.hairline)
        .clip_rounded(radius::CARD)
        .child(
            k.scroll_bar(
                col()
                    .key(key.to_owned())
                    .w_full()
                    .shrink()
                    .min_h(0.0)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .scroll_edge_fade(12.0)
                    .child(list),
            ),
        )
}

/// A dialog's title with somebody's or something's name in it. The toolkit breaks a title only
/// after a space or a hyphen, so a piece of it no dialog has room for can break after a dot or an
/// underscore as well, and one that is still too long after any of its letters.
pub fn title_with(name: &str) -> String {
    const BREAK: char = '\u{200b}';
    let mut title = String::with_capacity(name.len());
    for piece in name.split_inclusive([' ', '-']) {
        if fits_a_title(piece) {
            title.push_str(piece);
            continue;
        }
        for part in piece.split_inclusive(['.', '_', ':', '/', '@']) {
            let whole = fits_a_title(part);
            let mut letters = part.chars().peekable();
            while let Some(letter) = letters.next() {
                title.push(letter);
                if !whole
                    && stands_alone(letter)
                    && letters.peek().copied().is_some_and(stands_alone)
                {
                    title.push(BREAK);
                }
            }
            title.push(BREAK);
        }
    }
    title
}

/// Whether the narrowest dialog has room for this on one line of its title, by about how wide the
/// letters are there, rather more than less.
fn fits_a_title(piece: &str) -> bool {
    let width = |letter| match letter {
        'f' | 'i' | 'j' | 'l' | 'r' | 't' | 'I' | '1' | ' ' | '-' | '_' | '.' | ':' | '/' => 6.7,
        'm' | 'w' => 12.7,
        'a'..='z' => 8.9,
        'M' | 'W' => 14.4,
        'A'..='Z' | '0'..='9' => 10.9,
        _ => 14.4,
    };
    piece.chars().map(width).sum::<f32>() <= 330.0
}

/// Whether this is drawn by itself, so that a line can end between two of them: plain, accented,
/// Greek and Cyrillic letters are, and emoji and joined scripts may not be.
fn stands_alone(letter: char) -> bool {
    letter.is_ascii_graphic()
        || matches!(letter, '\u{c0}'..='\u{2ff}' | '\u{370}'..='\u{482}' | '\u{48a}'..='\u{52f}')
}

/// What a dialog holds under its title. It gives way in a window too short for all of it, which
/// a [`scroll_group`] in it takes up.
pub fn dialog_body() -> El {
    col()
        .w_full()
        .shrink()
        .min_h(0.0)
        .px(16.0)
        .pb(16.0)
        .gap(12.0)
}

/// A group's title, above it.
pub fn group_title(t: &Theme, label: impl Into<String>) -> El {
    text(label.into())
        .font(ty::HEADING)
        .color(t.text)
        .px(2.0)
        .pt(6.0)
}

/// A footnote under a group.
pub fn group_note(t: &Theme, label: impl Into<String>) -> El {
    faint(t, label).px(2.0)
}

/// One row of a group: the label (and an optional explanation) leads, the control trails.
pub fn form_row(t: &Theme, label: impl Into<String>, detail: Option<&str>, control: El) -> El {
    // A folder's path can be one word that is longer than the row has room for.
    let detail = detail.map(|detail| faint(t, detail));
    form_row_with(t, label, detail, control)
}

/// [`form_row`] with an explanation in a look of its own, such as a warning's colour.
pub fn form_row_with(t: &Theme, label: impl Into<String>, detail: Option<El>, control: El) -> El {
    let mut lead = col()
        .grow(1.0)
        .min_w(size::FORM_LABEL)
        .gap(2.0)
        .child(text(label.into()).font(ty::BODY).color(t.text).wrap());
    if let Some(detail) = detail {
        lead = lead.child(detail);
    }
    row()
        .w_full()
        .min_h(44.0)
        .px(size::CARD_PAD)
        .py(8.0)
        .gap(16.0)
        .center_y()
        .flex_wrap()
        .child(lead)
        .child(control)
}

/// Where the fields of a dialog start: past the longest of the names before them.
pub const LINE_LABEL: f32 = 100.0;

pub const LINE_GAP: f32 = 12.0;

/// A field of a dialog with its name before it.
pub fn line(t: &Theme, label: &str, control: El) -> El {
    row()
        .w_full()
        .shrink_by(0.0)
        .gap(LINE_GAP)
        .items_start()
        .child(
            row().w(LINE_LABEL).h(size::CONTROL).center_y().child(
                text(label.to_owned())
                    .font(ty::BODY)
                    .color(t.muted)
                    .truncate(),
            ),
        )
        .child(col().grow(1.0).min_w(0.0).gap(6.0).child(control))
}

/// The box before a row that can be ticked, or the ring where only one of them can be picked.
pub fn tick(t: &Theme, on: Option<bool>, one: bool) -> El {
    const SIDE: f32 = 16.0;
    let filled = on != Some(false);
    let inside = match (on, one) {
        (Some(false), _) => None,
        (Some(true), true) => Some(el().size(6.0, 6.0).radius(3.0).fill(t.on_accent)),
        (Some(true), false) => Some(icon(&icons::CHECK, 12.0).color(t.on_accent)),
        // Some of what it stands for is, and some isn't.
        (None, _) => Some(el().size(8.0, 2.0).radius(1.0).fill(t.on_accent)),
    };
    el().size(SIDE, SIDE)
        .shrink_by(0.0)
        .center()
        .radius(if one { SIDE / 2.0 } else { 4.0 })
        .fill(if filled { t.accent } else { t.recess })
        .border(1.0, if filled { t.accent } else { t.faint.alpha(0.6) })
        .motion(motion::PRESS)
        .a11y_hidden()
        .children(inside)
}

/// A row of a list to tick from, its box or ring first. What follows it is hidden from screen
/// readers, as `label` says it all.
pub fn tick_row(t: &Theme, key: String, label: String, on: Option<bool>, one: bool) -> El {
    row()
        .key(key)
        .role(if one { "radio" } else { "checkbox" })
        .label(label)
        .checked(on == Some(true))
        .w_full()
        .px(size::CARD_PAD)
        .gap(10.0)
        .center_y()
        .child(tick(t, on, one))
}

/// Has a press anywhere on a row of a list do this. Return is for the dialog's own button.
pub fn pressed_whole(t: &Theme, row: El, message: Message) -> El {
    row.focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .on_press(send(message))
        .no_press_on_return()
}

/// A recessed well: charts, readings and code-like details sit in one.
pub fn well(t: &Theme) -> El {
    col()
        .w_full()
        .radius(radius::ROW)
        .fill(t.recess)
        .border(1.0, t.hairline)
}

pub fn divider(t: &Theme) -> El {
    el().h(1.0).w_full().fill(t.hairline).a11y_hidden()
}

pub fn vertical_divider(t: &Theme, height: f32) -> El {
    el().w(1.0).h(height).fill(t.hairline).a11y_hidden()
}

/// A vertical page that scrolls inside the space its parent gives it, with Rune's overlay
/// scroll bar and soft edges where content is hidden.
///
/// The viewport is a column: in a row (`el()`), the content stretches to the viewport's own
/// height, nothing overflows and the wheel does nothing.
pub fn scroll_page(k: &Kit, key: &str, content: El) -> El {
    k.scroll_bar(page(key, content))
}

/// A [`scroll_page`] whose rows come and go by themselves: what you have scrolled to stays where
/// it is while they do above it. A row brought into view is clear of the faded edge, and of a
/// heading that stays there. While something is `dragged` over it, it scrolls at its edges.
/// `scrolled` hears of every frame in which somebody scrolls it.
pub fn scroll_list(
    k: &Kit,
    key: &str,
    content: El,
    dragged: bool,
    scrolled: fn(&mut App, &Tx),
) -> El {
    let mut list = page(key, content).scroll_anchor().scroll_margin(30.0);
    if dragged {
        list = list.scroll_drag_auto_scroll(rune::DragAutoScroll::default().on_pointer_drag(true));
    }
    k.scroll_bar(
        list.on_scroll_offset_state(move |s: &mut App, at, tx: &mut Tx| {
            use rune::ScrollSource::{Direct, EdgeReturn, Momentum};
            if matches!(at.source, Direct | Momentum | EdgeReturn) {
                scrolled(s, tx);
            }
            tx.live_only();
        }),
    )
}

fn page(key: &str, content: El) -> El {
    col()
        .key(key.to_owned())
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(18.0)
        .child(content)
}
