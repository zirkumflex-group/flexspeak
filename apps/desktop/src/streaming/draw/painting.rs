//! The marks of a share as they stand on the shared screen, kept so that only what changed is
//! painted again: a line that goes on costs its new end, however much is there already.

use std::sync::Arc;
use std::time::Instant;

use super::raster::{Area, Rect, joined, whole, within};
use super::{INK, Kind, Mark, colour, shape, size};

/// Words as an image: how much of each pixel their letters cover.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mask {
    pub covered: Vec<u8>,
    pub width: usize,
    pub height: usize,
}

impl Mask {
    pub fn size(&self) -> [f32; 2] {
        [self.width as f32, self.height as f32]
    }
}

/// What turns words into an image, in letters of this size.
pub type Letters<'a> = &'a mut dyn FnMut(&str, f32) -> Mask;

/// How a mark lies on the picture.
enum Look {
    /// A line's way, and the cuts between its strokes.
    Line(Vec<[f32; 2]>, Vec<shape::Cut>),
    Ring([f32; 2]),
    Words {
        plate: [f32; 4],
        letters: Mask,
        size: f32,
    },
}

struct Painted {
    mark: Arc<Mark>,
    look: Look,
    /// How much of it was left when it was painted.
    left: f32,
    bounds: Rect,
}

/// The bounds of a line along these places.
fn along(path: &[[f32; 2]], height: f32) -> Option<Rect> {
    let [_, reach] = shape::reach(height, 1.0);
    let around = |[x, y]: [f32; 2]| [x, y, x, y];
    let all = path.iter().copied().map(around).reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })?;
    let r = reach + 1.0;
    Some(whole([all[0] - r, all[1] - r, all[2] + r, all[3] + r]))
}

impl Painted {
    fn new(mark: &Arc<Mark>, picture: [f32; 2], now: Instant, letters: Letters<'_>) -> Self {
        let height = picture[1];
        let (look, bounds) = match &mark.kind {
            Kind::Line { points, .. } => {
                let path = shape::path(points, picture);
                let bounds = along(&path, height).unwrap_or_default();
                let cuts = shape::cuts(&path);
                (Look::Line(path, cuts), bounds)
            }
            Kind::Ring { at, .. } => {
                let at = at.on(picture);
                // As large as it gets, so its bounds stay while it grows.
                let r = size::ring(height) + size::line(height) * 2.0 + 2.0;
                let bounds = whole([at[0] - r, at[1] - r, at[0] + r, at[1] + r]);
                (Look::Ring(at), bounds)
            }
            Kind::Words { at, text } => {
                let size = size::words(height);
                let letters = letters(text, size);
                let plate = shape::plate(at.on(picture), letters.size(), size, picture);
                // On whole pixels, where its letters are.
                let plate = [
                    plate[0].round(),
                    plate[1].round(),
                    plate[2].round(),
                    plate[3].round(),
                ];
                let look = Look::Words {
                    plate,
                    letters,
                    size,
                };
                (look, whole(plate))
            }
        };
        Self {
            mark: mark.clone(),
            look,
            left: mark.left(now),
            bounds,
        }
    }

    fn paint(&self, area: &mut Area<'_>, part: Rect, height: f32) {
        let paint = colour(self.mark.colour);
        match &self.look {
            Look::Line(path, cuts) => {
                for dab in shape::line(path, cuts, paint, height, self.left) {
                    area.dab(&dab, part);
                }
            }
            Look::Ring(at) => {
                for dab in shape::ring(*at, paint, height, self.left) {
                    area.dab(&dab, part);
                }
            }
            Look::Words {
                plate,
                letters,
                size,
            } => {
                let [beside, above] = size::around(*size);
                area.plate(*plate, size::corner(*size), paint, 1.0, part);
                let at = [(plate[0] + beside) as i32, (plate[1] + above) as i32];
                area.letters(at, (&letters.covered, letters.width), INK, 1.0, part);
            }
        }
    }
}

/// The marks as they were painted last, on a picture of some size.
#[derive(Default)]
pub struct Painting {
    picture: [f32; 2],
    painted: Vec<Painted>,
}

impl Painting {
    /// Takes these marks, the lowest first, for a picture this large. The parts of it that
    /// look different now, none of which overlap.
    pub fn update(
        &mut self,
        marks: &[Arc<Mark>],
        picture: [f32; 2],
        now: Instant,
        letters: Letters<'_>,
    ) -> Vec<Rect> {
        let mut parts = Vec::new();
        if self.picture != picture {
            parts.extend(self.painted.drain(..).map(|old| old.bounds));
            self.picture = picture;
        }
        let mut before = std::mem::take(&mut self.painted);
        for mark in marks {
            let same = |old: &Painted| {
                Arc::ptr_eq(&old.mark, mark)
                    || (old.mark.id == mark.id
                        && old.mark.colour == mark.colour
                        && std::mem::discriminant(&old.mark.kind)
                            == std::mem::discriminant(&mark.kind)
                        && goes_on(&old.mark, mark))
            };
            // Marks stay in their order, so what was before this one and isn't it is gone.
            let old = before.iter().position(same).map(|at| before.remove(at));
            let left = mark.left(now);
            match old {
                Some(mut old) if Arc::ptr_eq(&old.mark, mark) => {
                    if old.left != left {
                        old.left = left;
                        parts.push(old.bounds);
                    }
                    self.painted.push(old);
                }
                old => {
                    let new = Painted::new(mark, picture, now, letters);
                    parts.extend(changed(old.as_ref(), &new, picture[1]));
                    self.painted.push(new);
                }
            }
        }
        parts.extend(before.into_iter().map(|old| old.bounds));
        apart(parts)
    }

    /// All that is painted lies in here.
    pub fn bounds(&self) -> Option<Rect> {
        let all = self.painted.iter().map(|painted| painted.bounds);
        all.fold(None, |all, next| Some(joined(all, next)))
    }

    /// Paints everything that lies in `part` anew.
    pub fn paint(&self, area: &mut Area<'_>, part: Rect) {
        area.wipe(part);
        for painted in &self.painted {
            if within(painted.bounds, part).is_some() {
                painted.paint(area, part, self.picture[1]);
            }
        }
    }
}

/// Whether `new` is what became of `old`: the same line, further on.
fn goes_on(old: &Mark, new: &Mark) -> bool {
    match (&old.kind, &new.kind) {
        (Kind::Line { points: old, .. }, Kind::Line { points: new, .. }) => {
            new.first() == old.first() && new.len() >= old.len()
        }
        (Kind::Words { .. }, Kind::Words { .. }) => true,
        _ => false,
    }
}

/// The parts that look different when `new` takes the place of `old`.
fn changed(old: Option<&Painted>, new: &Painted, height: f32) -> Vec<Rect> {
    let Some(old) = old else {
        return vec![new.bounds];
    };
    let (Look::Line(was, _), Look::Line(is, _)) = (&old.look, &new.look) else {
        return vec![old.bounds, new.bounds];
    };
    if old.left != new.left {
        return vec![old.bounds, new.bounds];
    }
    let same = was.iter().zip(is).take_while(|(a, b)| a == b).count();
    let from = same.saturating_sub(1);
    let ends = [&was[from..], &is[from..]];
    ends.into_iter()
        .filter(|end| end.len() > 1 || same == 0)
        .filter_map(|end| along(end, height))
        .collect()
}

/// The same area in parts that don't overlap.
fn apart(mut parts: Vec<Rect>) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::new();
    while let Some(mut next) = parts.pop() {
        // Joined with one it overlaps it may reach another, so those are looked at again.
        while let Some(at) = out.iter().position(|other| within(*other, next).is_some()) {
            next = joined(Some(out.swap_remove(at)), next);
        }
        out.push(next);
    }
    out
}
