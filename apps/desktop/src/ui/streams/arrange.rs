//! Where each picture goes: the arithmetic of the grid and of one large stream over small ones.

use rune::{Cx, El};

use super::stage::STAGE_PAD;
use crate::App;
use crate::streaming::{Strip, Watching};

/// Tiles that fit beneath the stage; further streams on offer become "Also live" chips.
pub(super) const MAX_STRIP: usize = 4;

/// The least height the streams under the large one get: a picture this tall.
const STRIP_HEIGHT: f32 = 120.0;

pub(super) const GRID_GAP: f32 = 10.0;

/// Below this picture width the grid stops squeezing streams in and scrolls instead.
pub(super) const MIN_PICTURE_WIDTH: f32 = 200.0;

/// Everything around several streams in the window: the title bar, their header and margins.
const CHROME_HEIGHT: f32 = 108.0;

/// The room the streams have. Reading its layout re-runs the view when the window resizes;
/// until it has been laid out, estimate from the window.
pub(super) fn pane_size(s: &App, cx: &mut Cx<App>) -> (f32, f32) {
    cx.layout_size("tiles").map_or_else(
        || {
            let (width, height) = s.window_size;
            (
                width - s.side_width() - 2.0 * STAGE_PAD,
                height - CHROME_HEIGHT,
            )
        },
        |[width, height]| (width, height),
    )
}

/// The shape a box is laid out for until a picture says otherwise: 16:9, as most screens and
/// games are.
pub(super) const WIDE: f32 = 16.0 / 9.0;

/// A watched stream's picture shape, width over height: its own once a frame has arrived
/// (turned when the picture is turned a quarter), 16:9 before that.
pub(super) fn aspect(watch: &Watching) -> f32 {
    watch
        .frame
        .as_ref()
        .filter(|frame| frame.width > 0 && frame.height > 0)
        .map_or(WIDE, |frame| {
            let (width, height) = (frame.width as f32, frame.height as f32);
            let quarters = (frame.rotation / std::f32::consts::FRAC_PI_2).round() as i32;
            if quarters % 2 == 0 {
                width / height
            } else {
                height / width
            }
        })
}

/// How the grid lays its streams out: how many boxes each row holds, the size of each row's
/// boxes, and whether it all fits the pane or scrolls.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct GridLayout {
    rows: Vec<usize>,
    cells: Vec<(f32, f32)>,
    pub(super) fitted: bool,
}

/// The arrangement that makes the smallest picture largest, with every box hugging a 16:9
/// picture so the pane has no bands beside the pictures. Each column count from one to all of
/// them is tried; a short row comes last, centred, its boxes the size of the others. In two
/// rows a short row leads instead, wider than the rest, where the pane has the height for it
/// (one over two, two over three). When even the best leaves pictures too small to share the
/// pane, the grid scrolls in pairs. Chosen from the count and the pane only, so the streams
/// don't reshuffle as their pictures arrive.
pub(super) fn grid_layout(count: usize, (width, height): (f32, f32)) -> GridLayout {
    let count = count.max(1);
    let across = |columns: usize| (width - GRID_GAP * (columns as f32 - 1.0)) / columns as f32;
    let mut best: Option<(f32, f32, GridLayout)> = None;
    for columns in 1..=count {
        let lines = count.div_ceil(columns);
        let tall = (height - GRID_GAP * (lines as f32 - 1.0)) / lines as f32;
        let picture = (across(columns) / WIDE).min(tall);
        if picture <= 0.0 {
            continue;
        }
        let mut rows = vec![columns; count / columns];
        if !count.is_multiple_of(columns) {
            rows.push(count % columns);
        }
        let mut cells = vec![(picture * WIDE, picture); rows.len()];
        if rows.len() == 2 && rows[1] < rows[0] {
            let lead = (across(rows[1]) / WIDE).min(height - GRID_GAP - picture);
            // Barely larger would read as crooked rather than as the large one.
            if lead > picture * 1.15 {
                rows.swap(0, 1);
                cells[0] = (lead * WIDE, lead);
            }
        }
        let area: f32 = rows
            .iter()
            .zip(&cells)
            .map(|(boxes, (w, h))| *boxes as f32 * w * h)
            .sum();
        let better = best.as_ref().is_none_or(|(smallest, total, _)| {
            picture > smallest + 0.5 || (picture > smallest - 0.5 && area > *total)
        });
        if better {
            best = Some((
                picture,
                area,
                GridLayout {
                    rows,
                    cells,
                    fitted: true,
                },
            ));
        }
    }
    match best {
        Some((picture, _, layout)) if picture * WIDE >= MIN_PICTURE_WIDTH => layout,
        // Too many to share the pane: pairs, each as large as half the width allows.
        _ => {
            let columns = count.min(2);
            let cell = (across(columns), across(columns) / WIDE);
            let mut rows = vec![columns; count / columns];
            if !count.is_multiple_of(columns) {
                rows.push(count % columns);
            }
            let cells = vec![cell; rows.len()];
            GridLayout {
                rows,
                cells,
                fitted: false,
            }
        }
    }
}

/// A box on the stage: its left and top on the canvas, its width and its height.
pub(super) type Place = [f32; 4];

/// Puts a box at its place on the canvas.
pub(super) fn placed(content: El, [x, y, width, height]: Place) -> El {
    content.absolute(x, y).size(width, height)
}

/// The largest box of this shape that fits a room, in its middle.
fn fitted([x, y, width, height]: Place, aspect: f32) -> Place {
    let wide = width.min(height * aspect);
    let tall = wide / aspect;
    let (left, top) = ((width - wide) / 2.0, (height - tall) / 2.0);
    [x + left, y + top, wide, tall]
}

/// Where the grid puts each box, rows centred in the pane, and how tall they are together. A
/// fitted grid sits in the middle of the pane; one that doesn't fit starts at its top.
pub(super) fn grid_places(
    shapes: &[f32],
    layout: &GridLayout,
    (width, height): (f32, f32),
) -> (Vec<Place>, f32) {
    let gaps = GRID_GAP * (layout.cells.len() as f32 - 1.0);
    let tall = layout.cells.iter().map(|cell| cell.1).sum::<f32>() + gaps;
    let mut y = if layout.fitted {
        (height - tall) / 2.0
    } else {
        0.0
    };
    let mut places = Vec::with_capacity(shapes.len());
    let mut shapes = shapes.iter();
    for (&boxes, &(wide, high)) in layout.rows.iter().zip(&layout.cells) {
        let across = boxes as f32 * (wide + GRID_GAP) - GRID_GAP;
        let left = (width - across) / 2.0;
        for (index, shape) in shapes.by_ref().take(boxes).enumerate() {
            let x = left + index as f32 * (wide + GRID_GAP);
            places.push(fitted([x, y, wide, high], *shape));
        }
        y += high + GRID_GAP;
    }
    (places, tall)
}

/// Where the large stream goes and where the small ones do. The large one takes all it can use
/// and at least two thirds of the pane; the others share what it leaves, at least a strip's
/// worth, and no more than fills the pane's width or height with them. They sit side by side
/// with even gaps whatever their shapes, and the two are centred together, so what neither can
/// use gathers at the pane's edges rather than between them.
pub(super) fn strip_places(
    strip: Strip,
    shape: f32,
    small: &[f32],
    (width, height): (f32, f32),
) -> (Place, Vec<Place>) {
    let count = small.len().max(1) as f32;
    let gaps = GRID_GAP * (count - 1.0);
    // Each small box as large as the strip lets it be, then all shrunk alike if they are
    // together longer than the pane.
    let sized = |room: (f32, f32), along: fn(&Place) -> f32, length: f32| -> Vec<Place> {
        let boxes = small
            .iter()
            .map(|shape| fitted([0.0, 0.0, room.0, room.1], *shape));
        let boxes: Vec<Place> = boxes.collect();
        let total: f32 = boxes.iter().map(along).sum();
        let scale = ((length - gaps) / total.max(1.0)).clamp(0.0, 1.0);
        let shrunk = boxes
            .iter()
            .map(|[_, _, w, h]| [0.0, 0.0, w * scale, h * scale]);
        shrunk.collect()
    };
    match strip {
        Strip::Below => {
            let across = (width - gaps) / count;
            let strip = (height - GRID_GAP - width / shape)
                .min(across / WIDE)
                .min((height - GRID_GAP) / 3.0)
                .max(STRIP_HEIGHT);
            let stage = (height - GRID_GAP - strip).min(width / shape).max(0.0);
            let top = (height - stage - GRID_GAP - strip) / 2.0;
            let mut places = sized((strip * WIDE, strip), |place| place[2], width);
            let total = places.iter().map(|place| place[2]).sum::<f32>() + gaps;
            let mut x = (width - total) / 2.0;
            for place in &mut places {
                place[0] = x;
                place[1] = top + stage + GRID_GAP + (strip - place[3]) / 2.0;
                x += place[2] + GRID_GAP;
            }
            (fitted([0.0, top, width, stage], shape), places)
        }
        Strip::Beside => {
            let down = (height - gaps) / count;
            let least = (width * 0.2).clamp(160.0, 320.0);
            let strip = (width - GRID_GAP - height * shape)
                .min(down * WIDE)
                .min((width - GRID_GAP) / 3.0)
                .max(least);
            let stage = (width - GRID_GAP - strip).min(height * shape).max(0.0);
            let left = (width - stage - GRID_GAP - strip) / 2.0;
            let mut places = sized((strip, strip / WIDE), |place| place[3], height);
            let total = places.iter().map(|place| place[3]).sum::<f32>() + gaps;
            let mut y = (height - total) / 2.0;
            for place in &mut places {
                place[0] = left + stage + GRID_GAP + (strip - place[2]) / 2.0;
                place[1] = y;
                y += place[3] + GRID_GAP;
            }
            (fitted([left, 0.0, stage, height], shape), places)
        }
    }
}
