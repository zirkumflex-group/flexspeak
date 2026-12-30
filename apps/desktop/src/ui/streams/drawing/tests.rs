use rune::Cursor;

use super::cursor::{cursor, picture};
use super::*;
use crate::streaming::draw::INK;

/// The pixel at a place given in points, with `k` of them for each.
fn pixel(tool: Tool, paint: [u8; 3], k: f32, off: [f32; 2]) -> [u8; 4] {
    let picture = picture(tool, paint, k);
    let [x, y] = [0, 1].map(|n| (picture.hot[n] as f32 + off[n] * k) as u32);
    let at = ((y * picture.side + x) * 4) as usize;
    picture.pixels[at..at + 4].try_into().unwrap()
}

#[test]
fn the_mouse_shows_the_tool_its_colour_and_how_much_the_eraser_takes() {
    let paint = colour(1);
    let [r, g, b] = paint;
    for k in [1.0, 2.0, 3.0, 5.0] {
        assert_eq!(pixel(Tool::Pointer, paint, k, [0.0, 0.0]), [r, g, b, 255]);
        // The crayon writes with its tip, and has the colour higher up as well.
        let [.., covers] = pixel(Tool::Pen, paint, k, [0.4, -0.4]);
        assert!(covers > 200, "{covers} at {k}");
        assert_eq!(pixel(Tool::Pen, paint, k, [11.0, -11.0]), [r, g, b, 255]);
        // The eraser's ring is as far around as it rubs out, and nothing hides what it is over.
        assert_eq!(pixel(Tool::Eraser, paint, k, [0.0, 0.0])[3], 0);
        assert_eq!(pixel(Tool::Eraser, paint, k, [11.0, 0.0])[3], 255);
        assert_eq!(pixel(Tool::Eraser, paint, k, [0.0, -11.0])[3], 255);
    }
    let edge = pixel(Tool::Pointer, paint, 4.0, [5.5, 0.0]);
    assert_eq!(
        edge,
        [INK[0], INK[1], INK[2], 255],
        "dark, so it shows on anything"
    );
    // Windows takes all of them, however large the window's content is.
    for zoom in [0.5, 1.0, 1.75, 3.0] {
        for tool in Tool::ALL {
            let shown = cursor(tool, 1, zoom);
            match tool {
                Tool::Words => assert_eq!(shown, Cursor::Text),
                _ => assert!(matches!(shown, Cursor::Image(_)), "{tool:?} at {zoom}"),
            }
            assert_eq!(shown, cursor(tool, 1, zoom));
        }
    }
}

#[test]
fn a_bar_dragged_away_stays_in_its_box() {
    let bar = [0.0, 0.0, 400.0, 36.0];
    let ways = ways(bar, [1000.0, 600.0]);
    assert_eq!(ways, [300.0, 564.0]);
    assert_eq!(moved([0.0, 0.0], ways), [0.0, 0.0]);
    assert_eq!(moved([1.0, 1.0], ways), [300.0, -564.0]);
    assert_eq!(moved([-0.5, 0.0], ways)[0], -150.0);
    // One that has no room to move doesn't.
    let none = super::ways(bar, [380.0, 20.0]);
    assert_eq!(none, [0.0, 0.0]);
}
