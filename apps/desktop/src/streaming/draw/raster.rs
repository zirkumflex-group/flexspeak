//! Paints marks into plain memory, for the windows that show them on a shared screen. The
//! processor does it: a line is a few thousand pixels, and a graphics device of our own would
//! take tens of megabytes beside a game to paint those.

use super::Dab;

/// A part of the screen in memory, each pixel as Windows wants it: blue, green, red and how
/// much covers, with the colours already multiplied by that.
pub struct Area<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    /// Where its first pixel is, in the space [`Dab`]s are given in.
    pub origin: [i32; 2],
}

/// Whole pixels: left, top, right and bottom, the last two outside of it.
pub type Rect = [i32; 4];

/// `rect` as whole pixels, all it touches.
pub fn whole([left, top, right, bottom]: [f32; 4]) -> Rect {
    [
        left.floor() as i32,
        top.floor() as i32,
        right.ceil() as i32,
        bottom.ceil() as i32,
    ]
}

pub fn joined(a: Option<Rect>, b: Rect) -> Rect {
    a.map_or(b, |a| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })
}

pub fn within(a: Rect, b: Rect) -> Option<Rect> {
    let both = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (both[0] < both[2] && both[1] < both[3]).then_some(both)
}

/// A colour that covers this much, over what is there.
fn over(under: u32, colour: [u8; 3], alpha: f32) -> u32 {
    let keep = 1.0 - alpha;
    let part = |n: u32, of: f32| {
        let below = (under >> (n * 8) & 0xff) as f32;
        ((of * alpha + below * keep + 0.5) as u32).min(255) << (n * 8)
    };
    let [r, g, b] = colour.map(f32::from);
    part(0, b) | part(1, g) | part(2, r) | part(3, 255.0)
}

impl Area<'_> {
    pub fn rect(&self) -> Rect {
        let height = self.pixels.len().checked_div(self.width).unwrap_or(0);
        let [x, y] = self.origin;
        [x, y, x + self.width as i32, y + height as i32]
    }

    /// The pixels from `left` to `right` of a row, both inside the area.
    fn row(&mut self, y: i32, left: i32, right: i32) -> &mut [u32] {
        let start = (y - self.origin[1]) as usize * self.width;
        let [x, _] = self.origin;
        &mut self.pixels[start + (left - x) as usize..start + (right - x) as usize]
    }

    /// Nothing covers this part any more.
    pub fn wipe(&mut self, part: Rect) {
        let Some([left, top, right, bottom]) = within(part, self.rect()) else {
            return;
        };
        for y in top..bottom {
            self.row(y, left, right).fill(0);
        }
    }

    /// Paints `dab` where it lies within `part`.
    pub fn dab(&mut self, dab: &Dab, part: Rect) {
        let Some(part) = within(part, self.rect()) else {
            return;
        };
        let Some([left, top, right, bottom]) = within(whole(dab.bounds()), part) else {
            return;
        };
        let ([ax, ay], [bx, by]) = (dab.a, dab.b);
        let (dx, dy) = (bx - ax, by - ay);
        let square = dx * dx + dy * dy;
        let around = dab.ring + dab.reach + 1.0;
        let [[sx, sy, start], [ex, ey, end]] = dab.cuts;
        for y in top..bottom {
            let py = y as f32 + 0.5 - ay;
            // The cuts as they are everywhere on this row.
            let (start, end) = (start - sy * (y as f32 + 0.5), end - ey * (y as f32 + 0.5));
            // Where on this row the stroke can be, so a long one across the screen costs its
            // own pixels and not the whole square around it.
            let (mut from, mut to) = (left, right);
            if dy.abs() > 0.01 {
                let ends = [(py - around) / dy, (py + around) / dy].map(|t| t.clamp(0.0, 1.0) * dx);
                from = from.max((ax + ends[0].min(ends[1]) - around).floor() as i32);
                to = to.min((ax + ends[0].max(ends[1]) + around).ceil() as i32);
            }
            if from >= to {
                continue;
            }
            for (x, pixel) in (from..to).zip(self.row(y, from, to)) {
                let here = x as f32 + 0.5;
                if sx * here <= start || ex * here > end {
                    continue;
                }
                let px = here - ax;
                let t = if square > 0.0 {
                    ((px * dx + py * dy) / square).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (ox, oy) = (px - t * dx, py - t * dy);
                let away = ((ox * ox + oy * oy).sqrt() - dab.ring).abs() - dab.reach;
                let covered = (0.5 - away).clamp(0.0, 1.0) * dab.alpha;
                if covered > 0.002 {
                    *pixel = over(*pixel, dab.colour, covered);
                }
            }
        }
    }

    /// Paints a plate with round corners, where it lies within `part`.
    pub fn plate(&mut self, rect: [f32; 4], corner: f32, colour: [u8; 3], alpha: f32, part: Rect) {
        let part = within(part, self.rect());
        let Some([left, top, right, bottom]) = part.and_then(|part| within(whole(rect), part))
        else {
            return;
        };
        let half = [(rect[2] - rect[0]) * 0.5, (rect[3] - rect[1]) * 0.5];
        let middle = [rect[0] + half[0], rect[1] + half[1]];
        let corner = corner.min(half[0]).min(half[1]);
        for y in top..bottom {
            let qy = (y as f32 + 0.5 - middle[1]).abs() - half[1] + corner;
            for (x, pixel) in (left..right).zip(self.row(y, left, right)) {
                let qx = (x as f32 + 0.5 - middle[0]).abs() - half[0] + corner;
                let away = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner;
                let covered = (0.5 - away).clamp(0.0, 1.0) * alpha;
                if covered > 0.002 {
                    *pixel = over(*pixel, colour, covered);
                }
            }
        }
    }

    /// Paints `colour` through a mask of this width at `at`, where it lies within `part`: how
    /// much of each pixel a letter covers.
    pub fn letters(
        &mut self,
        at: [i32; 2],
        (mask, width): (&[u8], usize),
        colour: [u8; 3],
        alpha: f32,
        part: Rect,
    ) {
        if width == 0 {
            return;
        }
        let [x, y] = at;
        let rect = [x, y, x + width as i32, y + (mask.len() / width) as i32];
        let part = within(part, self.rect());
        let Some([left, top, right, bottom]) = part.and_then(|part| within(rect, part)) else {
            return;
        };
        for row in top..bottom {
            let start = (row - y) as usize * width;
            let mask = &mask[start + (left - x) as usize..start + (right - x) as usize];
            for (pixel, covered) in self.row(row, left, right).iter_mut().zip(mask) {
                if *covered > 0 {
                    *pixel = over(*pixel, colour, f32::from(*covered) / 255.0 * alpha);
                }
            }
        }
    }
}
