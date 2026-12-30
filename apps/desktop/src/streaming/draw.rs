//! What viewers put on a shared picture: a pointer with their name, lines and words. Here is
//! what a mark is, how large and in which colours; [`wire`] sends it and [`board`] keeps it.
//!
//! A viewer has a [`Sheet`] for each stream they watch and whoever shares a [`Canvas`], joined
//! by [`Channels`] beside picture and sound. On Windows the marks then show on the shared
//! screen itself, in windows of our own above everything else. Those are ordinary windows:
//! nothing reaches into another program, and nothing is hidden from a capture.
// Linux neither watches nor shares, and the iPhone app doesn't draw.
#![cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    allow(dead_code, unused_imports)
)]

mod board;
mod canvas;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
mod channels;
#[cfg(target_os = "windows")]
mod overlay;
#[cfg(any(target_os = "windows", test))]
mod painting;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod raster;
mod shape;
mod sheet;
mod wire;

use std::time::Duration;

use super::publishing::SourceKind;

pub use super::publish_media::PeerKey;
pub use board::{Board, Kind, ME, Mark, Next, Person, Pointer};
pub use canvas::{Canvas, Lets};
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
pub use channels::Channels;
pub use raster::Area;
pub use shape::{Dab, dabs, dot, plate, tag};
pub use sheet::{Sheet, Tool};
pub use wire::{Act, News, Terms};

/// Whether the viewers of a share can draw on it here.
pub const TAKES: bool = cfg!(target_os = "windows");

/// What viewers draw on a share of this. A camera's picture is nowhere on your screen, and
/// only Windows shows marks there so far.
pub fn canvas_for(source: &SourceKind, lets: Lets) -> Option<std::sync::Arc<Canvas>> {
    let in_picture = match source {
        SourceKind::Screen(Some(_)) => true,
        SourceKind::Window(_) => false,
        SourceKind::Screen(None) | SourceKind::Camera(_) => return None,
    };
    if !TAKES {
        return None;
    }
    let canvas = Canvas::new(lets, in_picture);
    #[cfg(target_os = "windows")]
    overlay::attach(&canvas, source);
    Some(canvas)
}

/// A place on the picture, in parts of its width and its height, so it is the same place
/// however large either end shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    pub x: u16,
    pub y: u16,
}

impl Point {
    /// Kept on the picture, whatever is given.
    pub fn new(x: f32, y: f32) -> Self {
        let part = |v: f32| (v.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16;
        Self {
            x: part(x),
            y: part(y),
        }
    }

    /// Where it is on a picture this large.
    pub fn on(self, [w, h]: [f32; 2]) -> [f32; 2] {
        let part = |v: u16| f32::from(v) / f32::from(u16::MAX);
        [part(self.x) * w, part(self.y) * h]
    }
}

/// The colours to draw in, all light enough for dark words on them. The first ones differ the
/// most, as they go to viewers in the order they come.
pub const COLOURS: [(&str, [u8; 3]); 8] = [
    ("Orange", [0xff, 0x9f, 0x2e]),
    ("Blue", [0x4c, 0xc2, 0xff]),
    ("Green", [0x5b, 0xe0, 0x7a]),
    ("Pink", [0xff, 0x7a, 0xc8]),
    ("Yellow", [0xff, 0xe0, 0x4a]),
    ("Violet", [0xb7, 0x9b, 0xff]),
    ("Red", [0xff, 0x6b, 0x5e]),
    ("White", [0xf4, 0xf5, 0xf7]),
];

/// A colour by its number, whatever number another app sends.
pub fn colour(n: u8) -> [u8; 3] {
    COLOURS[usize::from(n) % COLOURS.len()].1
}

/// What stands on a colour: words, and the edge around a line.
pub const INK: [u8; 3] = [0x10, 0x11, 0x14];

/// The sizes of marks, in parts of the picture's height, with the least each may be in pixels
/// where the picture is small.
pub mod size {
    /// Half a line's width, and how much its dark edge adds.
    pub const LINE: f32 = 0.0019;
    pub const EDGE: f32 = 0.0009;
    /// The dot at a pointer's place, and how far a click's ring grows.
    pub const DOT: f32 = 0.0042;
    pub const RING: f32 = 0.034;
    /// Words that were typed, and a name beside a pointer.
    pub const WORDS: f32 = 0.024;
    pub const NAME: f32 = 0.0125;

    pub fn line(height: f32) -> f32 {
        (height * LINE).max(1.4)
    }
    pub fn edge(height: f32) -> f32 {
        (height * EDGE).max(0.8)
    }
    pub fn dot(height: f32) -> f32 {
        (height * DOT).max(3.5)
    }
    pub fn ring(height: f32) -> f32 {
        (height * RING).max(16.0)
    }
    pub fn words(height: f32) -> f32 {
        (height * WORDS).max(12.0)
    }
    pub fn name(height: f32) -> f32 {
        (height * NAME).max(11.0)
    }
    /// The space around words of this size on their plate, beside and above.
    pub fn around(words: f32) -> [f32; 2] {
        [(words * 0.42).round(), (words * 0.2).round()]
    }
    /// How round that plate is.
    pub fn corner(words: f32) -> f32 {
        words * 0.36
    }
}

/// How long marks that go by themselves stay.
pub mod time {
    use super::Duration;

    /// A pointer that doesn't move, then its fading.
    pub const POINTER: Duration = Duration::from_millis(2500);
    /// A line drawn with the pointer, once its button is let go, then its fading.
    pub const LINE: Duration = Duration::from_millis(2000);
    pub const FADE: Duration = Duration::from_millis(450);
    /// Such a line whose button is held, but that doesn't grow.
    pub const HELD: Duration = Duration::from_secs(30);
    /// A click's ring, which goes out twice.
    pub const RING: Duration = Duration::from_millis(1500);
}

/// The longest text on a picture, in characters. That long, it still fits a wide one.
pub const MAX_WORDS: usize = 100;

#[cfg(test)]
mod tests;
