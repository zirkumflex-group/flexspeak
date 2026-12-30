//! The shapes marks are drawn with, in pixels. The viewer's window and the shared screen both
//! draw these, so a line looks the same on either end.

use std::time::Instant;

use super::{INK, Kind, Mark, Point, colour, size};

/// A straight cut across the picture: which way it faces, and how far out it lies.
pub type Cut = [f32; 3];

/// Everything lies past this one, and nothing past the other.
const NO_START: Cut = [0.0, 0.0, -1.0];
const NO_END: Cut = [0.0, 0.0, 0.0];

/// The cuts of a stroke that is one by itself.
pub const WHOLE: [Cut; 2] = [NO_START, NO_END];

/// One stroke with round ends from `a` to `b`, or a circle around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dab {
    pub a: [f32; 2],
    pub b: [f32; 2],
    /// It paints what lies past the first and not past the second. Strokes of one line that
    /// follow each other share a cut where they meet, so no pixel is painted by both: the soft
    /// edges of many short ones would add up to hard steps.
    pub cuts: [Cut; 2],
    /// How far from there the paint lies: 0 for a stroke, a circle's radius for that.
    pub ring: f32,
    /// Half the width of the paint.
    pub reach: f32,
    pub colour: [u8; 3],
    /// How much covers what's under it, from 0 to 1.
    pub alpha: f32,
}

impl Dab {
    /// What it may touch, with its soft edge: left, top, right and bottom.
    pub fn bounds(&self) -> [f32; 4] {
        let r = self.ring + self.reach + 1.0;
        [
            self.a[0].min(self.b[0]) - r,
            self.a[1].min(self.b[1]) - r,
            self.a[0].max(self.b[0]) + r,
            self.a[1].max(self.b[1]) + r,
        ]
    }
}

/// How far `p` is from the stroke between `a` and `b`.
pub fn distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (px, py) = (p[0] - a[0], p[1] - a[1]);
    let length = dx * dx + dy * dy;
    let t = if length > 0.0 {
        ((px * dx + py * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (px - t * dx).hypot(py - t * dy)
}

fn between(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

/// The places of a line with its corners rounded: a mouse says where it is so seldom that a
/// quick circle would have edges. Between two places it runs from middle to middle, bent
/// towards the place they share.
fn rounded(places: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let [first, .., last] = places else {
        return places.to_vec();
    };
    let mut out = Vec::with_capacity(places.len() * 2);
    out.push(*first);
    for three in places.windows(3) {
        let (from, over, to) = (
            between(three[0], three[1]),
            three[1],
            between(three[1], three[2]),
        );
        let bend = (from[0] - 2.0 * over[0] + to[0]).hypot(from[1] - 2.0 * over[1] + to[1]);
        // As few pieces as keep it within a quarter of a pixel.
        let pieces = bend.sqrt().ceil().clamp(1.0, 12.0) as u32;
        // Where the last bend ended, the next begins.
        if out.len() == 1 {
            out.push(from);
        }
        for n in 1..=pieces {
            let t = n as f32 / pieces as f32;
            let s = 1.0 - t;
            out.push([0, 1].map(|i| s * s * from[i] + 2.0 * s * t * over[i] + t * t * to[i]));
        }
    }
    out.push(*last);
    out
}

/// Where a line runs on a picture this large, corners rounded.
pub fn path(points: &[Point], picture: [f32; 2]) -> Vec<[f32; 2]> {
    let places: Vec<_> = points.iter().map(|at| at.on(picture)).collect();
    rounded(&places)
}

/// The cuts between the strokes of a line along `path`, one for each of its places. Halfway
/// between the two directions there, either side is nearer to its own stroke.
pub fn cuts(path: &[[f32; 2]]) -> Vec<Cut> {
    let way = |from: [f32; 2], to: [f32; 2]| {
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let length = dx.hypot(dy).max(1e-6);
        [dx / length, dy / length]
    };
    let mut out = vec![NO_START; path.len()];
    for (three, cut) in path.windows(3).zip(out.iter_mut().skip(1)) {
        let (into, on) = (way(three[0], three[1]), way(three[1], three[2]));
        let facing = [into[0] + on[0], into[1] + on[1]];
        // A line that turns right back has none.
        if facing[0].hypot(facing[1]) > 0.01 {
            let at = three[1];
            *cut = [facing[0], facing[1], facing[0] * at[0] + facing[1] * at[1]];
        }
    }
    out
}

/// How far a line's paint reaches, with its dark edge, when this much of it is left. It thins
/// out rather than turning see-through, which would show every joint.
pub fn reach(height: f32, left: f32) -> [f32; 2] {
    let thin = left.sqrt();
    let paint = size::line(height) * thin;
    [paint, paint + size::edge(height) * thin]
}

/// What a line along `path` with these [`cuts`] is drawn with, its dark edge first.
pub fn line(
    path: &[[f32; 2]],
    cuts: &[Cut],
    paint: [u8; 3],
    height: f32,
    left: f32,
) -> impl Iterator<Item = Dab> {
    let [inner, outer] = reach(height, left);
    let edge = if left < 1.0 { left } else { 0.8 };
    [(outer, INK, edge), (inner, paint, 1.0)]
        .into_iter()
        .flat_map(move |(reach, colour, alpha)| {
            let dab = move |a, b, cuts| Dab {
                a,
                b,
                cuts,
                ring: 0.0,
                reach,
                colour,
                alpha,
            };
            // A single place is a dot.
            let only = match path {
                [only] => Some(dab(*only, *only, WHOLE)),
                _ => None,
            };
            let along = path.windows(2).zip(cuts.windows(2));
            let along = along.map(move |(two, cuts)| {
                let end = if cuts[1] == NO_START { NO_END } else { cuts[1] };
                dab(two[0], two[1], [cuts[0], end])
            });
            only.into_iter().chain(along)
        })
}

/// What a click's ring is drawn with. It runs outwards twice, the second time fainter.
pub fn ring(at: [f32; 2], paint: [u8; 3], height: f32, left: f32) -> [Dab; 2] {
    let gone = 1.0 - left;
    let (part, strength) = if gone < 0.5 {
        (gone * 2.0, 1.0)
    } else {
        (gone * 2.0 - 1.0, 0.7)
    };
    let ease = 1.0 - (1.0 - part).powi(3);
    let alpha = (1.0 - part * part) * strength;
    let ring = size::ring(height) * (0.18 + 0.82 * ease);
    let reach = size::line(height) * (1.25 - 0.5 * part);
    let dab = |reach, colour, alpha| Dab {
        a: at,
        b: at,
        cuts: WHOLE,
        ring,
        reach,
        colour,
        alpha,
    };
    [
        dab(reach + size::edge(height), INK, alpha * 0.55),
        dab(reach, paint, alpha),
    ]
}

/// Adds what `mark` is drawn with on a picture this large, the lowest first. Words aren't
/// drawn with these.
pub fn dabs(out: &mut Vec<Dab>, mark: &Mark, picture: [f32; 2], now: Instant) {
    let (left, paint, height) = (mark.left(now), colour(mark.colour), picture[1]);
    match &mark.kind {
        Kind::Line { points, .. } => {
            let path = path(points, picture);
            out.extend(line(&path, &cuts(&path), paint, height, left));
        }
        Kind::Ring { at, .. } => out.extend(ring(at.on(picture), paint, height, left)),
        Kind::Words { .. } => {}
    }
}

/// The dot where somebody's pointer is, `reach` large.
pub fn dot(at: [f32; 2], paint: [u8; 3], height: f32) -> [Dab; 2] {
    let reach = size::dot(height);
    let dab = |reach, colour, alpha| Dab {
        a: at,
        b: at,
        cuts: WHOLE,
        ring: 0.0,
        reach,
        colour,
        alpha,
    };
    [
        dab(reach + size::edge(height) * 1.4, INK, 0.8),
        dab(reach, paint, 1.0),
    ]
}

/// `start` moved as little as it takes for `length` from there to lie on the picture.
fn kept(start: f32, length: f32, most: f32) -> f32 {
    start.min(most - length).max(0.0)
}

/// The plate of words this wide and high, in letters of this `size`, that stand at `at`: they
/// begin there, at half their height, or as near to it as the picture has room for them.
pub fn plate(at: [f32; 2], words: [f32; 2], size: f32, picture: [f32; 2]) -> [f32; 4] {
    let [beside, above] = size::around(size);
    let (w, h) = (words[0] + 2.0 * beside, words[1] + 2.0 * above);
    let left = kept(at[0] - beside, w, picture[0]);
    let top = kept(at[1] - h * 0.5, h, picture[1]);
    [left, top, left + w, top + h]
}

/// The plate of a name beside the pointer at `at`: below it on the right, or on the other
/// side where the picture ends.
pub fn tag(at: [f32; 2], words: [f32; 2], size: f32, picture: [f32; 2]) -> [f32; 4] {
    let [beside, above] = size::around(size);
    let (w, h) = (words[0] + 2.0 * beside, words[1] + 2.0 * above);
    let away = size::dot(picture[1]) * 1.7;
    let side = |at: f32, length: f32, most: f32| {
        if at + away + length <= most {
            at + away
        } else {
            at - away - length
        }
    };
    let (left, top) = (side(at[0], w, picture[0]), side(at[1], h, picture[1]));
    [left, top, left + w, top + h]
}

/// Whether a line comes within `reach` of `at`, both on a picture this large. Nothing else is
/// asked: a ring is gone before one could, and words are as wide as their font makes them.
pub fn touches(mark: &Mark, at: [f32; 2], reach: f32, picture: [f32; 2]) -> bool {
    let Kind::Line { points, .. } = &mark.kind else {
        return false;
    };
    let reach = reach + size::line(picture[1]);
    match points.as_slice() {
        [] => false,
        [only] => distance(at, only.on(picture), only.on(picture)) <= reach,
        points => points
            .windows(2)
            .any(|two| distance(at, two[0].on(picture), two[1].on(picture)) <= reach),
    }
}
