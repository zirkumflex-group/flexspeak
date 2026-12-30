//! The mouse's own picture over what you draw on: the dot others see, a crayon in your colour,
//! or the eraser as large as it rubs out.

use std::cell::RefCell;

use rune::{Cursor, CursorImage};

use super::hand::ERASER;
use crate::streaming::draw::{Area, Dab, INK, Tool, colour, dot};

/// Pixels for each point, more than most screens have, so it stays sharp on all of them.
const SCALE: f32 = 2.0;

/// The one drawn last, by what it was drawn from.
type Drawn = (Tool, u8, u32, CursorImage);

thread_local! {
    static LAST: RefCell<Option<Drawn>> = const { RefCell::new(None) };
}

/// The mouse with this tool in this colour, in a window whose content is `zoom` times as large.
pub(super) fn cursor(tool: Tool, paint: u8, zoom: f32) -> Cursor {
    if tool == Tool::Words {
        return Cursor::Text;
    }
    let image = LAST.with_borrow_mut(|last| {
        let same = (tool, paint, zoom.to_bits());
        if let Some((tool, paint, zoom, image)) = last
            && (*tool, *paint, *zoom) == same
        {
            return Some(*image);
        }
        let Picture { side, hot, pixels } = picture(tool, colour(paint), zoom * SCALE);
        let image = CursorImage::rgba(side, side, &pixels, hot, SCALE)?;
        *last = Some((same.0, same.1, same.2, image));
        Some(image)
    });
    // One that can't be made leaves something that points all the same.
    image.map_or(Cursor::Crosshair, Cursor::Image)
}

const WHITE: [u8; 3] = [0xff; 3];

/// A stroke from `a` to `b`, `reach` to either side.
fn stroke(a: [f32; 2], b: [f32; 2], reach: f32, colour: [u8; 3]) -> Dab {
    Dab {
        a,
        b,
        reach,
        colour,
        ..dot(a, colour, 0.0)[1]
    }
}

/// A square picture in red, green, blue and how much each pixel covers.
pub(super) struct Picture {
    pub(super) side: u32,
    /// The pixel that is where the mouse is.
    pub(super) hot: [u32; 2],
    pub(super) pixels: Vec<u8>,
}

/// The mouse with this tool, `k` pixels for each point.
pub(super) fn picture(tool: Tool, paint: [u8; 3], k: f32) -> Picture {
    let (side, hot, dabs) = match tool {
        Tool::Pointer | Tool::Words => {
            let at = [8.0, 8.0];
            let dabs = vec![stroke(at, at, 6.2, INK), stroke(at, at, 4.8, paint)];
            (16.0, at, dabs)
        }
        Tool::Pen => {
            // A crayon that comes from the right, its tip in the lower left corner.
            let (tip, neck, end) = ([2.5, 21.5], [7.2, 16.8], [17.5, 6.5]);
            let dabs = vec![
                stroke(tip, neck, 2.2, INK),
                stroke(neck, end, 5.0, INK),
                stroke(neck, end, 3.6, WHITE),
                stroke(tip, neck, 0.9, paint),
                stroke([9.6, 14.4], end, 3.6, paint),
            ];
            (24.0, tip, dabs)
        }
        Tool::Eraser => {
            let half = ERASER + 3.0;
            let ring = |reach, colour| Dab {
                ring: ERASER,
                ..stroke([half; 2], [half; 2], reach, colour)
            };
            (
                2.0 * half,
                [half; 2],
                vec![ring(1.9, INK), ring(0.9, WHITE)],
            )
        }
    };
    let width = (side * k).ceil() as usize;
    let mut pixels = vec![0; width * width];
    let mut area = Area {
        pixels: &mut pixels,
        width,
        origin: [0, 0],
    };
    let all = area.rect();
    for dab in dabs {
        let on = |[x, y]: [f32; 2]| [x * k, y * k];
        let dab = Dab {
            a: on(dab.a),
            b: on(dab.b),
            ring: dab.ring * k,
            reach: dab.reach * k,
            ..dab
        };
        area.dab(&dab, all);
    }
    Picture {
        side: width as u32,
        hot: hot.map(|at: f32| (at * k) as u32),
        pixels: pixels.into_iter().flat_map(straight).collect(),
    }
}

/// A pixel as [`Area`] has it, in red, green, blue and how much it covers, with the colours
/// whole again.
fn straight(pixel: u32) -> [u8; 4] {
    let [b, g, r, a] = pixel.to_le_bytes();
    let whole = |part: u8| match a {
        0 => 0,
        a => (u32::from(part) * 255 / u32::from(a)).min(255) as u8,
    };
    [whole(r), whole(g), whole(b), a]
}
