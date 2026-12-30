//! What stands on a stream's picture besides its lines: words, the field you type them in, and
//! the names beside other people's pointers.

use std::time::Instant;

use rune::{El, Tx, el, text};

use super::super::super::marks::{self, fitted, name_style};
use super::super::super::state::Words;
use super::hand::Spot;
use super::{meets_bar, on, paint};
use crate::App;
use crate::streaming::Watching;
use crate::streaming::draw::{self, INK, Kind, MAX_WORDS, ME, Point, Sheet};

/// What the field says while it is empty.
const EMPTY: &str = "Type…";
/// The room for the caret behind the last letter.
const CARET: f32 = 2.0;

/// The letters of words on a picture this high. On the shared screen Windows draws the same
/// ones, so words are as wide there and here.
fn style(height: f32) -> rune::TextStyle {
    let size = draw::size::words(height);
    let style = rune::TextStyle::new(size, 600.0);
    if cfg!(windows) {
        // Its lines are this high.
        style
            .family(rune::Family::Named("Segoe UI"))
            .lh(size * 1.33)
    } else {
        style
    }
}

/// Where the plate of words at `at` lies: left, top, right and bottom.
pub(super) fn plate(at: Point, words: &str, picture: [f32; 2]) -> [f32; 4] {
    plate_of(at, words, 0.0, picture)
}

fn plate_of(at: Point, words: &str, more: f32, picture: [f32; 2]) -> [f32; 4] {
    let style = style(picture[1]);
    let (w, h) = rune::text::measure(words, &[], style, None);
    draw::plate(at.on(picture), [w + more, h], style.size, picture)
}

/// Words of yours with their name and place, the first that `is` right.
fn first(sheet: &Sheet, is: impl Fn(u16, Point, &str) -> bool) -> Option<(u16, Point, String)> {
    sheet.look(Instant::now(), |board| {
        // The last lie on top.
        board.person(ME)?.marks.iter().rev().find_map(|mark| {
            let Kind::Words { at, text } = &mark.kind else {
                return None;
            };
            is(mark.id, *at, text).then(|| (mark.id, *at, text.clone()))
        })
    })
}

/// Your words there, if there are any.
pub(super) fn under(sheet: &Sheet, spot: &Spot) -> Option<(u16, Point, String)> {
    let [x, y] = spot.here;
    first(sheet, |_, at, text| {
        let [left, top, right, bottom] = plate(at, text, spot.picture);
        (left..=right).contains(&x) && (top..=bottom).contains(&y)
    })
}

pub(super) fn find(sheet: &Sheet, id: u16) -> Option<(u16, Point, String)> {
    first(sheet, |known, _, _| known == id)
}

/// Moves your words to where the mouse holds them. Whether they are there to be moved.
pub(super) fn shift(sheet: &Sheet, id: u16, spot: &Spot, off: [f32; 2]) -> bool {
    let Some((id, _, text)) = find(sheet, id) else {
        return false;
    };
    let at = [spot.here[0] + off[0], spot.here[1] + off[1]];
    sheet.words(Some(id), spot.point(at), &text);
    true
}

/// All that is drawn on a stream you watch, over its picture in a box this large. A `small` one
/// has only what the GPU paints.
pub(in super::super) fn over(s: &App, watch: &Watching, room: [f32; 2], small: bool) -> Vec<El> {
    let surface = s.server().streaming.surfaces.get(watch.slot);
    let (Some(terms), Some(frame)) = (surface.sheet().terms(), &watch.frame) else {
        return Vec::new();
    };
    let marks = marks::marks(watch.slot)
        .key("marks")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .a11y_hidden();
    if small {
        return vec![marks];
    }
    let [left, top, w, h] = fitted((frame.width, frame.height), room);
    let (picture, now) = ([w, h], Instant::now());
    let typing = (s.ui.drawing.words.as_ref()).filter(|_| on(s, &watch.stream.id));
    let mut words = Vec::new();
    let mut names = Vec::new();
    surface.sheet().look(now, |board| {
        // Yours last, so they lie on top as they do for you alone.
        let (mine, theirs): (Vec<_>, Vec<_>) = (board.people().iter()).partition(|p| p.who == ME);
        for person in theirs.into_iter().chain(mine) {
            let me = person.who == ME;
            // On a shared screen other people's are in the picture already.
            if !me && terms.in_picture {
                continue;
            }
            for mark in &person.marks {
                let typed = typing.is_some_and(|words| me && words.id == Some(mark.id));
                if let Kind::Words { at, text: said } = &mark.kind
                    && !typed
                {
                    let place = plate(*at, said, picture);
                    let words_on = plated(place, picture[1], mark.colour)
                        .child(text(said.clone()).font(style(h)).color(paint(INK)));
                    words.push(words_on.key(format!("words-{}-{}", person.who, mark.id)));
                }
            }
            if !me {
                let tag = s.ui.tags.of(watch.slot, picture, person, now);
                let style = name_style(h);
                let [beside, above] = draw::size::around(style.size);
                names.push(
                    el().key(format!("name-{}", person.who))
                        .absolute(0.0, 0.0)
                        .live_offset(&tag.at)
                        .live_opacity(&tag.shown)
                        .px(beside)
                        .py(above)
                        .radius(draw::size::corner(style.size))
                        .fill(paint(draw::colour(person.colour)))
                        .inert()
                        .child(text(person.name.to_string()).font(style).color(paint(INK))),
                );
            }
        }
    });
    let field = typing.map(|words| field(s, words, surface.sheet().colour(), picture));
    let over = el()
        .key("marks-over")
        .absolute(left, top)
        .size(w, h)
        .children(words)
        .children(names)
        .children(field);
    vec![marks, over]
}

/// A plate for words in one of the colours, at this place on a picture this high.
fn plated([left, top, right, bottom]: [f32; 4], height: f32, colour: u8) -> El {
    let size = draw::size::words(height);
    let [beside, above] = draw::size::around(size);
    el().absolute(left, top)
        .size(right - left, bottom - top)
        .pl(beside)
        .pt(above)
        .radius(draw::size::corner(size))
        .fill(paint(draw::colour(colour)))
}

/// Where you type, on a plate as the words will have it.
fn field(s: &App, words: &Words, colour: u8, picture: [f32; 2]) -> El {
    let typed = &s.ui.drawing.typed;
    let shown = if typed.text.is_empty() {
        EMPTY
    } else {
        &typed.text
    };
    let place = plate_of(words.at, shown, CARET, picture);
    let time = words.time;
    let input = rune::text_input(typed, style(picture[1]))
        .key("words")
        .w_full()
        .color(paint(INK))
        .placeholder(EMPTY, paint(INK).alpha(0.5))
        .caret(paint(INK), paint(INK).alpha(0.24))
        .label("Words on the picture")
        .single_line()
        .max_len(MAX_WORDS)
        .on_edit(|s: &mut App| &mut s.ui.drawing.typed)
        .on_input_change(|s: &mut App, _: &mut Tx| {
            let said = s.ui.drawing.typed.text.clone();
            say(s, &said);
        })
        .on_input_key(|s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            let done = key.key == rune::Key::Enter;
            if key.key == rune::Key::Escape {
                let before = (s.ui.drawing.words.as_ref()).map(|words| words.before.clone());
                say(s, &before.unwrap_or_default());
            } else if !done {
                return false;
            }
            s.end_words();
            // Rune gives the keyboard of a field that goes to what is beside it.
            tx.blur();
            true
        })
        // The keyboard went elsewhere in the window, so these are done.
        .on_focus_change(move |s: &mut App, focused, _: &mut Tx| {
            let words = s.ui.drawing.words.as_ref();
            if !focused && words.is_some_and(|words| words.time == time) {
                s.end_words();
            }
        });
    plated(place, picture[1], colour)
        .key(format!("words-field-{time}"))
        .child(input)
        // Typed where the bar is, they have it step aside.
        .on_drawn_layout_tx(|s: &mut App, [x, y, w, h], tx: &mut Tx| {
            let aside = s.ui.drawing.aside || meets_bar(s, [x, y, x + w, y + h]);
            if aside == s.ui.drawing.aside {
                tx.live_only();
            }
            s.ui.drawing.aside = aside;
        })
}

/// The words you are typing say this now, for everybody.
fn say(s: &mut App, said: &str) {
    let Some(surface) = s.drawing_on().cloned() else {
        return;
    };
    if let Some(words) = &mut s.ui.drawing.words {
        words.id = Some(surface.sheet().words(words.id, words.at, said));
    }
}
