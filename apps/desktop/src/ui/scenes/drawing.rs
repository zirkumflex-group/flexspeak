//! Drawing on a stream you watch: the tools on its bar, words being typed, and what others drew.

use std::sync::Arc;

use super::evening::evening_watching;
use super::multiview::watching_grid_live;
use super::watching::watching_solo_hover;
use crate::App;
use crate::streaming::draw::{Canvas, Lets, PeerKey, Point, Sheet, Tool};

scenes! {
    drawing, drawing_typing, drawing_colours, drawing_closed,
}

/// Whoever shares the stream on a slot, whose app passes on what is drawn there.
pub struct Streamer {
    pub canvas: Arc<Canvas>,
    viewers: Vec<(PeerKey, u64, Viewer)>,
}

/// A viewer's side of it: yours, by the stream's slot, or somebody else's.
enum Viewer {
    You(usize),
    Other(Box<Sheet>),
}

impl Streamer {
    /// Whoever shares the stream on this slot lets you draw on it. What is drawn on a screen is
    /// in its picture, and on a window it isn't.
    pub fn new(s: &mut App, slot: usize, in_picture: bool) -> Self {
        s.drawing_changed();
        let lets = Lets {
            offered: true,
            open: true,
        };
        let watches = &s.server().streaming.watching;
        let watch = watches.iter().find(|watch| watch.slot == slot);
        let generation = watch.expect("a stream on this slot").generation;
        let mut streamer = Self::of(Canvas::new(lets, in_picture));
        streamer.join(s, "You", generation, Viewer::You(slot));
        streamer
    }

    /// Whoever shares something with these marks, which may be you, and nobody watches yet.
    pub fn of(canvas: Arc<Canvas>) -> Self {
        Self {
            canvas,
            viewers: Vec::new(),
        }
    }

    fn join(&mut self, s: &App, name: &str, generation: u64, viewer: Viewer) {
        let key = PeerKey {
            client: self.viewers.len() as u16 + 1,
            serial: 1,
        };
        self.canvas.expect(key, name);
        self.viewers.push((key, generation, viewer));
        self.pass(s);
    }

    /// Somebody else watches as well, and does this on the picture.
    pub fn also(&mut self, s: &App, name: &str, does: impl FnOnce(&Sheet)) {
        let sheet = Sheet::default();
        sheet.set(true, None);
        sheet.begin(1);
        self.join(s, name, 1, Viewer::Other(Box::new(sheet)));
        if let Some((.., Viewer::Other(sheet))) = self.viewers.last() {
            does(sheet);
        }
        self.pass(s);
    }

    /// Everything on its way arrives.
    pub fn pass(&self, s: &App) {
        let surfaces = &s.server().streaming.surfaces;
        let sheet = |viewer: &'_ Viewer, does: &dyn Fn(&Sheet)| match viewer {
            Viewer::You(slot) => does(surfaces.get(*slot).sheet()),
            Viewer::Other(sheet) => does(sheet),
        };
        // What one says first reaches the others in the second round.
        for _ in 0..3 {
            for (key, generation, viewer) in &self.viewers {
                sheet(viewer, &|sheet| {
                    let said = sheet.take(*generation);
                    self.canvas.heard(*key, &said.marks);
                    self.canvas.heard(*key, &said.pointer);
                });
            }
            for to in self.canvas.take() {
                let found = self.viewers.iter().find(|(key, ..)| *key == to.key);
                let (_, generation, viewer) = found.expect("one of them");
                sheet(viewer, &|sheet| {
                    sheet.heard(*generation, &to.marks);
                    sheet.heard(*generation, &to.pointer);
                });
            }
        }
    }
}

/// The picture the lines of a scene are drawn on.
const PICTURE: [f32; 2] = [1600.0, 900.0];

fn line(sheet: &Sheet, points: impl IntoIterator<Item = (f32, f32)>) {
    for (n, (x, y)) in points.into_iter().enumerate() {
        let at = Point::new(x, y);
        if n == 0 {
            sheet.begin_line(at, false);
        } else {
            sheet.line_to(at, PICTURE);
        }
    }
    sheet.end_line();
}

/// A circle as a hand draws one, not quite round and a little more than once.
pub fn circle(sheet: &Sheet, (x, y): (f32, f32), size: f32) {
    line(
        sheet,
        (0..=46).map(|n| {
            let turn = n as f32 / 43.0 * std::f32::consts::TAU - 1.9;
            let size = size * (1.0 + 0.05 * (turn * 2.0).sin() + 0.002 * n as f32);
            (x + turn.cos() * size * 0.5625, y + turn.sin() * size)
        }),
    );
}

/// An arrow from one place to another.
fn arrow(sheet: &Sheet, (x, y): (f32, f32), (tx, ty): (f32, f32)) {
    let bend = |n: i32| {
        let t = n as f32 / 24.0;
        let lift = (t * std::f32::consts::PI).sin() * 0.03;
        (x + (tx - x) * t, y + (ty - y) * t - lift)
    };
    line(sheet, (0..=24).map(bend));
    // Its head stands to both sides of the way it came.
    let [w, h] = PICTURE;
    let (cx, cy) = bend(21);
    let back = ((cy - ty) * h).atan2((cx - tx) * w);
    let side = |turn: f32| {
        let (sin, cos) = (back + turn).sin_cos();
        (tx + cos * 48.0 / w, ty + sin * 48.0 / h)
    };
    let (from, to) = (side(-0.6), side(0.6));
    // The mouse gives many places on the way, and the tip is one of them.
    let stroke = |(ax, ay): (f32, f32), (bx, by): (f32, f32)| {
        (0..=8).map(move |n| {
            let t = n as f32 / 8.0;
            (ax + (bx - ax) * t, ay + (by - ay) * t)
        })
    };
    line(
        sheet,
        stroke(from, (tx, ty)).chain(stroke((tx, ty), to).skip(1)),
    );
}

/// The tools out on a friend's screen, with a few things drawn. Render at `--size 2560x1440
/// --scale 1` as well as at the usual size.
pub fn drawing(s: &mut App) {
    evening_watching(s);
    let streamer = Streamer::new(s, 0, true);
    s.ui.drawing.on = Some("s1".into());
    s.ui.drawing.tool = Tool::Pen;
    let surface = s.server().streaming.surfaces.get(0).clone();
    circle(surface.sheet(), (0.7, 0.34), 0.11);
    arrow(surface.sheet(), (0.42, 0.56), (0.6, 0.42));
    let at = Point::new(0.3, 0.6);
    surface
        .sheet()
        .words(None, at, "third window, behind the crates");
    streamer.pass(s);
}

/// Words being typed on a friend's window, where Theo has drawn as well and points.
pub fn drawing_typing(s: &mut App) {
    watching_solo_hover(s);
    let mut streamer = Streamer::new(s, 0, false);
    streamer.also(s, "Theo", |sheet| {
        circle(sheet, (0.3, 0.3), 0.12);
        sheet.words(None, Point::new(0.4, 0.2), "here?");
        sheet.point(Point::new(0.36, 0.42));
    });
    s.ui.drawing.on = Some("s1".into());
    s.ui.drawing.tool = Tool::Words;
    let surface = s.server().streaming.surfaces.get(0).clone();
    let (at, said) = (Point::new(0.5, 0.62), "no, the one below");
    let id = surface.sheet().words(None, at, said);
    s.ui.drawing.typed = rune::TextEdit::new(said);
    s.ui.drawing.typed.focused = true;
    s.ui.drawing.words = Some(super::super::state::Words {
        at,
        id: Some(id),
        before: String::new(),
        time: 1,
    });
    streamer.pass(s);
}

/// The colours open over the tools, on one of several streams.
pub fn drawing_colours(s: &mut App) {
    watching_grid_live(s);
    let streamer = Streamer::new(s, 0, true);
    s.ui.streams_hover = true;
    s.ui.stream_hover = Some("s1".into());
    s.ui.drawing.on = Some("s1".into());
    s.ui.drawing.tool = Tool::Eraser;
    s.ui.drawing.colours = true;
    let surface = s.server().streaming.surfaces.get(0).clone();
    arrow(surface.sheet(), (0.2, 0.5), (0.5, 0.3));
    streamer.pass(s);
}

/// The streamer has just turned drawing off while you had the tools out.
pub fn drawing_closed(s: &mut App) {
    watching_solo_hover(s);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3600);
    s.ui.drawing.closed = Some(("s1".into(), until));
}
