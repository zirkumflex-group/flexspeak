//! What the mouse does on a picture you draw on. All of it goes from here straight to the
//! picture's marks: a line grows with every move of the mouse, and the window is built again
//! only where one of its own parts changes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{Drag, El, Phase, PointerEvent, TextEdit, Tx};

use super::super::super::marks::fitted;
use super::super::super::state::{Hold, Words};
use super::super::super::style::interface_zoom;
use super::super::overlays::show_overlays;
use super::{cursor, meets_bar, words};
use crate::App;
use crate::streaming::Surface;
use crate::streaming::draw::{Point, Tool};

/// How far the mouse travels with its button held before that is a line, or moves something,
/// and no click.
const CLICK: f32 = 3.0;

/// How far around the mouse the eraser rubs out.
pub(super) const ERASER: f32 = 11.0;

/// A place in a stream's box, and the picture there.
pub(super) struct Spot {
    surface: Arc<Surface>,
    /// From the picture's top left corner, in points.
    pub(super) here: [f32; 2],
    pub(super) picture: [f32; 2],
}

impl Spot {
    fn new(s: &App, [x, y]: [f32; 2], room: [f32; 2]) -> Option<Self> {
        let surface = s.drawing_on()?.clone();
        let frame = surface.latest()?;
        let [left, top, w, h] = fitted((frame.width, frame.height), room);
        Some(Self {
            surface,
            here: [x - left, y - top],
            picture: [w, h],
        })
    }

    /// On the picture, and not on the black beside it.
    fn inside(&self) -> bool {
        let [x, y] = self.here;
        let [w, h] = self.picture;
        (0.0..=w).contains(&x) && (0.0..=h).contains(&y)
    }

    fn at(&self) -> Point {
        self.point(self.here)
    }

    pub(super) fn point(&self, [x, y]: [f32; 2]) -> Point {
        Point::new(x / self.picture[0], y / self.picture[1])
    }

    /// Rubs out from `from` to here, as the mouse may have come far since the last move.
    fn erase(&self, from: [f32; 2]) -> bool {
        let (dx, dy) = (self.here[0] - from[0], self.here[1] - from[1]);
        let steps = (dx.hypot(dy) / (ERASER * 0.5)).ceil().max(1.0) as u32;
        let picture = self.picture;
        let plate = |at, text: &str| words::plate(at, text, picture);
        let sheet = self.surface.sheet();
        // Every step, not up to the first that hits something.
        (1..=steps).fold(false, |any, n| {
            let part = n as f32 / steps as f32;
            let at = self.point([from[0] + dx * part, from[1] + dy * part]);
            sheet.erase(at, ERASER, picture, plate) | any
        })
    }
}

/// What of all this the window itself shows, besides the marks the GPU paints.
#[derive(PartialEq)]
struct Shown {
    undo: bool,
    mine: bool,
    colours: bool,
    over: bool,
    aside: bool,
    typing: Option<u32>,
}

impl Shown {
    fn of(s: &App) -> Self {
        let drawing = &s.ui.drawing;
        let sheet = s.drawing_on().map(|surface| surface.sheet());
        Self {
            undo: sheet.is_some_and(|sheet| sheet.steps().0),
            mine: sheet.is_some_and(|sheet| sheet.has_mine()),
            colours: drawing.colours,
            over: drawing.over,
            aside: drawing.aside,
            typing: drawing.words.as_ref().map(|words| words.time),
        }
    }
}

/// Lets the mouse draw on a stream's picture.
pub(in super::super) fn hand(s: &App, video: El) -> El {
    let drawing = &s.ui.drawing;
    let colour = s.drawing_on().map_or(0, |surface| surface.sheet().colour());
    video
        .cursor(match drawing.hold {
            Some(Hold::Words { .. }) => rune::Cursor::Grabbing,
            _ if drawing.tool == Tool::Words && drawing.over => rune::Cursor::Grab,
            _ => cursor::cursor(drawing.tool, colour, interface_zoom(s)),
        })
        .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| {
            let before = Shown::of(s);
            let rebuild = drag(s, d);
            if !rebuild && before == Shown::of(s) {
                tx.live_only();
            }
            tx.wake_after(Duration::ZERO);
        })
        .on_pointer_move_local(|s: &mut App, at: PointerEvent, tx: &mut Tx| {
            let before = s.ui.drawing.over;
            if s.ui.drawing.hold.is_none() && !at.pressing {
                hover(s, Some(([at.x, at.y], [at.w, at.h])));
            }
            if before == s.ui.drawing.over {
                tx.live_only();
            }
        })
        .on_hover_change(|s: &mut App, inside, tx: &mut Tx| {
            let before = s.ui.drawing.over;
            if !inside && s.ui.drawing.hold.is_none() {
                hover(s, None);
            }
            if before == s.ui.drawing.over {
                tx.live_only();
            }
        })
}

/// The mouse is here in a box this large, with no button held, or not over it any more.
fn hover(s: &mut App, at: Option<([f32; 2], [f32; 2])>) {
    let spot = at.and_then(|(at, room)| Spot::new(s, at, room));
    let spot = spot.filter(Spot::inside);
    let over = match (&spot, s.ui.drawing.tool) {
        (Some(spot), Tool::Pointer) => {
            spot.surface.sheet().point(spot.at());
            true
        }
        (Some(spot), Tool::Words) => words::under(spot.surface.sheet(), spot).is_some(),
        _ => false,
    };
    if s.ui.drawing.over && !over && s.ui.drawing.tool == Tool::Pointer {
        away(s);
    }
    s.ui.drawing.over = over;
}

/// Your pointer isn't on the picture any more.
fn away(s: &App) {
    if let Some(surface) = s.drawing_on() {
        surface.sheet().away();
    }
}

/// The button went down, moved or came up. Whether words of yours are elsewhere by it, which
/// the window has to show.
fn drag(s: &mut App, d: &Drag) -> bool {
    let room = [d.w, d.h];
    let Some(spot) = Spot::new(s, [d.x, d.y], room) else {
        s.ui.drawing.hold = None;
        return true;
    };
    let sheet = spot.surface.sheet();
    let tool = s.ui.drawing.tool;
    let mut rebuild = false;
    match d.phase {
        Phase::Down => {
            s.ui.drawing.colours = false;
            show_overlays(s);
            s.ui.drawing.hold = spot.inside().then(|| match tool {
                Tool::Pointer => {
                    sheet.point(spot.at());
                    Hold::Press
                }
                Tool::Pen => {
                    sheet.begin_line(spot.at(), false);
                    Hold::Line
                }
                Tool::Eraser => {
                    rebuild = spot.erase(spot.here);
                    Hold::Erase(spot.here)
                }
                Tool::Words => match words::under(sheet, &spot) {
                    Some((id, at, _)) => {
                        let [x, y] = at.on(spot.picture);
                        Hold::Words {
                            id,
                            off: [x - spot.here[0], y - spot.here[1]],
                            moved: false,
                        }
                    }
                    None => Hold::Press,
                },
            });
        }
        Phase::Move => {
            // Neither the bar nor the mouse itself hides in the middle of a long line.
            s.ui.streams_moved = Instant::now();
            let far = d.dx.hypot(d.dy) >= CLICK;
            match s.ui.drawing.hold {
                Some(Hold::Press) if tool == Tool::Pointer && far => {
                    if let Some(start) = Spot::new(s, [d.start_x, d.start_y], room) {
                        sheet.begin_line(start.at(), true);
                        sheet.line_to(spot.at(), spot.picture);
                        s.ui.drawing.hold = Some(Hold::Line);
                    }
                }
                Some(Hold::Line) => sheet.line_to(spot.at(), spot.picture),
                Some(Hold::Erase(from)) => {
                    rebuild = spot.erase(from);
                    s.ui.drawing.hold = Some(Hold::Erase(spot.here));
                }
                Some(Hold::Words { id, off, moved }) if moved || far => {
                    rebuild = !moved | words::shift(sheet, id, &spot, off);
                    let moved = true;
                    s.ui.drawing.hold = Some(Hold::Words { id, off, moved });
                }
                _ => {}
            }
        }
        Phase::Up => {
            let hold = s.ui.drawing.hold.take();
            match hold {
                Some(Hold::Line) if d.escaped() => sheet.drop_line(),
                Some(Hold::Line) => sheet.end_line(),
                _ if d.cancelled() => {}
                Some(Hold::Press) if tool == Tool::Pointer => sheet.ring(spot.at()),
                Some(Hold::Press) if tool == Tool::Words => {
                    begin_words(s, spot.at(), None, String::new());
                }
                Some(Hold::Words {
                    id, moved: false, ..
                }) => {
                    if let Some((id, at, text)) = words::find(sheet, id) {
                        begin_words(s, at, Some(id), text);
                    }
                }
                _ => {}
            }
            rebuild = matches!(hold, Some(Hold::Words { .. }));
        }
    }
    // The bar steps aside for what is drawn where it is, until that is done.
    let [x, y] = d.window_point();
    let held = s.ui.drawing.hold.is_some();
    s.ui.drawing.aside = held && (s.ui.drawing.aside || meets_bar(s, [x, y, x, y]));
    rebuild
}

/// Has you type on the picture: new words, or what these said so far.
fn begin_words(s: &mut App, at: Point, id: Option<u16>, text: String) {
    let drawing = &mut s.ui.drawing;
    drawing.typed = TextEdit::new(text.clone());
    drawing.typed.focused = true;
    drawing.fields = drawing.fields.wrapping_add(1);
    drawing.words = Some(Words {
        at,
        id,
        before: text,
        time: drawing.fields,
    });
}
