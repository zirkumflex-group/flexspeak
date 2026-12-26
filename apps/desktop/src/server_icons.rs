//! The pictures servers are known by on their tiles: one you chose in Edit Server, or the one
//! Flexspeak brings along for the servers it knows. Any other server keeps its initials.
//!
//! A chosen picture is made into a small square tile once and kept in a folder of its own under
//! the hash of what it shows, so a file there never changes and one is never read twice.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use image::{Rgba, RgbaImage, imageops};

use crate::chat_preview::{IMAGE_BYTES, Picture, decode};
use crate::file_words::why;
use crate::settings::Server;

/// A tile's width and height in pixels: the rail's 40 points at three times the size, and a bit.
const SIZE: u32 = 128;
/// How much of the circle's width a logo without a background of its own may span, corner to
/// corner.
const LOGO: f32 = 0.86;
/// What such a logo stands on: dark, or light if the logo itself is dark.
const DARK: Rgba<u8> = Rgba([32, 34, 42, 255]);
const LIGHT: Rgba<u8> = Rgba([244, 245, 248, 255]);

const LYL: &str = "lyl.gg";
/// The servers Flexspeak brings a picture for, by the domain their address is in.
/// Zirkumflex's is its brand's tile, LYL's the mark on lyl.gg.
const KNOWN: [(&str, &[u8]); 2] = [
    (
        "zirkumflex.io",
        include_bytes!("../assets/servers/zirkumflex.png"),
    ),
    (LYL, include_bytes!("../assets/servers/lyl.png")),
];

/// A picture made ready in Edit Server, and not saved yet.
#[derive(Debug, Clone)]
pub struct Tile {
    png: Arc<[u8]>,
    pub pixels: rune::Pixels,
}

/// The pictures read so far, by file name or known domain; `None` for one that isn't there.
#[derive(Debug, Default)]
pub struct Icons {
    /// Where the chosen ones are kept. `None` in tests and tooling runs.
    pub folder: Option<PathBuf>,
    read: RefCell<HashMap<String, Option<rune::Pixels>>>,
}

impl Icons {
    /// The picture for a server: the one chosen (`icon`, a file's name), else the one Flexspeak
    /// has for its address. A chosen one that is gone from the disk falls back the same way.
    pub fn of(&self, icon: &str, address: &str) -> Option<rune::Pixels> {
        let chosen = plain(icon).then_some(icon).and_then(|icon| {
            self.once(icon, || {
                let png = std::fs::read(self.folder.as_ref()?.join(icon)).ok()?;
                pixels(&png)
            })
        });
        chosen.or_else(|| {
            let (domain, png) = known(address)?;
            self.once(domain, || pixels(png))
        })
    }

    fn once(&self, key: &str, read: impl FnOnce() -> Option<rune::Pixels>) -> Option<rune::Pixels> {
        if let Some(found) = self.read.borrow().get(key) {
            return found.clone();
        }
        let found = read();
        self.read.borrow_mut().insert(key.to_owned(), found.clone());
        found
    }

    /// Keeps a new tile and returns its file's name.
    pub fn keep(&self, tile: &Tile) -> Result<String> {
        use sha2::Digest;
        let folder = self.folder.as_ref().context("There is no folder for it")?;
        let hash = sha2::Sha256::digest(&tile.png);
        let name: String = hash[..12].iter().map(|b| format!("{b:02x}")).collect();
        let name = name + ".png";
        std::fs::create_dir_all(folder)?;
        std::fs::write(folder.join(&name), &tile.png)?;
        self.read
            .borrow_mut()
            .insert(name.clone(), Some(tile.pixels.clone()));
        Ok(name)
    }

    /// Removes the pictures no server uses any more. For the start, with the settings as they
    /// were read: a file that goes as its server changes would be missing if that change then
    /// isn't saved.
    pub fn tidy(&self, servers: &[Server]) {
        let files = self.folder.as_ref().map(std::fs::read_dir);
        for file in files.into_iter().flatten().flatten().flatten() {
            let name = file.file_name();
            let unused = name.to_str().is_some_and(|name| {
                plain(name) && !servers.iter().any(|server| server.icon == name)
            });
            if unused {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
}

/// Where the pictures chosen in the settings file at `settings` are kept: beside it, under its
/// name. Another settings file has its own, so tidying up for one never takes the other's.
pub fn folder(settings: &Path) -> PathBuf {
    let name = settings.file_stem().unwrap_or_default().to_string_lossy();
    settings.with_file_name(format!("{name}-icons"))
}

/// Whether this is a name [`Icons::keep`] gave out, and not a path that leads elsewhere.
fn plain(icon: &str) -> bool {
    icon.strip_suffix(".png")
        .is_some_and(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The domain and picture Flexspeak has for an address, whatever its port or subdomain.
/// Whether this is the address of LiveYourLife's server, which `lyl` knows more about.
pub fn is_lyl(address: &str) -> bool {
    known(address).is_some_and(|(domain, _)| domain == LYL)
}

fn known(address: &str) -> Option<(&'static str, &'static [u8])> {
    let host = address.trim().split(':').next()?.trim_end_matches('.');
    let host = host.to_ascii_lowercase();
    KNOWN.into_iter().find(|(domain, _)| {
        host.strip_suffix(domain)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

fn pixels(png: &[u8]) -> Option<rune::Pixels> {
    let (picture, _) = decode(png, SIZE)?;
    Some(rune::Pixels::from_rgba(
        picture.width,
        picture.height,
        picture.rgba,
    ))
}

/// Reads a picture someone chose and makes a tile of it. For a worker thread.
pub fn read(path: &Path) -> Result<Tile, String> {
    let unreadable = "That picture can't be opened. Choose a PNG, JPEG, WebP, GIF or BMP file.";
    let closed = |error: std::io::Error| format!("That picture can't be read: {}.", why(&error));
    let size = std::fs::metadata(path).map_err(closed)?;
    if size.len() > IMAGE_BYTES {
        return Err("That picture is larger than 16 MB.".into());
    }
    let bytes = std::fs::read(path).map_err(closed)?;
    // Larger than the tile, so what is left after cutting or trimming it still has its detail.
    let (picture, _) = decode(&bytes, 4 * SIZE).ok_or(unreadable)?;
    let tile = tile(picture).ok_or(unreadable)?;
    let mut png = Vec::new();
    tile.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|error| {
            tracing::warn!(%error, "a server icon can't be made");
            unreadable
        })?;
    Ok(Tile {
        png: png.into(),
        pixels: rune::Pixels::from_rgba(SIZE, SIZE, tile.into_raw()),
    })
}

/// A picture as a square that fills the tile. A logo with nothing behind it is fitted into the
/// circle the rail shows and gets a plain background; any other picture is cut to its middle.
fn tile(picture: Picture) -> Option<RgbaImage> {
    let picture = RgbaImage::from_raw(picture.width, picture.height, picture.rgba)?;
    let solid = |pixel: &Rgba<u8>| pixel[3] >= 128;
    let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0, 0);
    let (mut light, mut drawn) = (0.0_f64, 0_u32);
    for (x, y, pixel) in picture.enumerate_pixels().filter(|(_, _, p)| solid(p)) {
        (left, top) = (left.min(x), top.min(y));
        (right, bottom) = (right.max(x), bottom.max(y));
        light +=
            0.299 * f64::from(pixel[0]) + 0.587 * f64::from(pixel[1]) + 0.114 * f64::from(pixel[2]);
        drawn += 1;
    }
    if drawn == 0 {
        return None;
    }
    let dark_logo = light / f64::from(drawn) < 90.0;
    let mut tile = RgbaImage::from_pixel(SIZE, SIZE, if dark_logo { LIGHT } else { DARK });
    let drawing =
        imageops::crop_imm(&picture, left, top, right - left + 1, bottom - top + 1).to_image();
    let (width, height) = (drawing.width() as f32, drawing.height() as f32);
    // An icon that is round already, or has round corners, has its own background: only the
    // corners the circle cuts off anyway are empty.
    let round = |x: u32, y: u32| {
        let along = (x as f32 + 0.5) / width * 2.0 - 1.0;
        let down = (y as f32 + 0.5) / height * 2.0 - 1.0;
        along * along + down * down < 0.94
    };
    let (mut within, mut filled) = (0_u32, 0_u32);
    for (_, _, pixel) in drawing.enumerate_pixels().filter(|(x, y, _)| round(*x, *y)) {
        within += 1;
        filled += u32::from(solid(pixel));
    }
    let logo = f64::from(filled) < 0.97 * f64::from(within);
    let scale = if logo {
        SIZE as f32 * LOGO / width.hypot(height)
    } else {
        SIZE as f32 / width.min(height)
    };
    let fitted = |side: f32| ((side * scale).round() as u32).max(1);
    let drawing = imageops::resize(
        &drawing,
        fitted(width),
        fitted(height),
        imageops::FilterType::CatmullRom,
    );
    let middle = |side: u32| (i64::from(SIZE) - i64::from(side)) / 2;
    let (x, y) = (middle(drawing.width()), middle(drawing.height()));
    imageops::overlay(&mut tile, &drawing, x, y);
    Some(tile)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(image: RgbaImage) -> Picture {
        Picture {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        }
    }

    #[test]
    fn known_servers_have_their_picture_at_any_port_and_others_none() {
        let icons = Icons::default();
        for address in [
            "ts.zirkumflex.io",
            "TS.lyl.gg:9987",
            "lyl.gg",
            " ts.lyl.gg. ",
        ] {
            assert!(icons.of("", address).is_some(), "{address}");
        }
        for address in ["", "voice.example", "notlyl.gg", "lyl.gg.example"] {
            assert!(icons.of("", address).is_none(), "{address}");
        }
        // One chosen that isn't there any more leaves the known one.
        assert!(icons.of("ab12.png", "ts.lyl.gg").is_some());
        assert!(icons.of("ab12.png", "voice.example").is_none());
    }

    #[test]
    fn a_chosen_picture_is_kept_read_again_and_removed() {
        let root = std::env::temp_dir().join(format!("flexspeak-icons-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("photo.png");
        RgbaImage::from_pixel(300, 200, Rgba([200, 40, 40, 255]))
            .save(&source)
            .unwrap();
        let icons = Icons {
            folder: Some(folder(&root.join("settings.json"))),
            ..Icons::default()
        };
        let made = read(&source).unwrap();
        let name = icons.keep(&made).unwrap();
        assert!(plain(&name));
        let again = Icons {
            folder: icons.folder.clone(),
            ..Icons::default()
        };
        let shown = again
            .of(&name, "voice.example")
            .expect("read from the disk");
        assert_eq!(shown.size(), (SIZE, SIZE));
        assert_eq!(shown.to_rgba(), made.pixels.to_rgba());
        // At the next start it stays while a server has it. What isn't one is left alone.
        let folder = icons.folder.clone().unwrap();
        std::fs::write(folder.join("notes.txt"), "").unwrap();
        let mut server = Server::new("voice.example");
        server.icon.clone_from(&name);
        icons.tidy(std::slice::from_ref(&server));
        assert!(folder.join(&name).exists());
        server.icon.clear();
        icons.tidy(&[server]);
        assert!(!folder.join(&name).exists() && folder.join("notes.txt").exists());
        assert_ne!(super::folder(&root.join("other.json")), folder);

        std::fs::write(&source, "no picture").unwrap();
        assert!(read(&source).is_err());
        // Nothing outside the folder is ever read.
        assert!(icons.of("../photo.png", "").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_photo_fills_the_tile_and_a_bare_logo_gets_a_background_it_shows_on() {
        let red = Rgba([200, 40, 40, 255]);
        let photo = tile(picture(RgbaImage::from_pixel(300, 100, red))).unwrap();
        assert!(photo.pixels().all(|pixel| *pixel == red));

        // A bar across an empty picture, in a light and a dark colour.
        let logo = |ink: Rgba<u8>| {
            let mut image = RgbaImage::from_pixel(200, 200, Rgba([0, 0, 0, 0]));
            for (x, y) in (20..180).flat_map(|x| (20..60).map(move |y| (x, y))) {
                image.put_pixel(x, y, ink);
            }
            for (x, y) in (20..60).flat_map(|x| (20..180).map(move |y| (x, y))) {
                image.put_pixel(x, y, ink);
            }
            tile(picture(image)).unwrap()
        };
        let (orange, black) = (Rgba([240, 145, 30, 255]), Rgba([10, 10, 10, 255]));
        assert_eq!(*logo(orange).get_pixel(0, 0), DARK);
        assert_eq!(*logo(black).get_pixel(0, 0), LIGHT);

        // Round already: it reaches the edges as it is.
        let mut round = RgbaImage::from_pixel(100, 100, Rgba([0, 0, 0, 0]));
        for (x, y, pixel) in round.enumerate_pixels_mut() {
            let (x, y) = (x as f32 - 49.5, y as f32 - 49.5);
            if x.hypot(y) <= 50.0 {
                *pixel = red;
            }
        }
        let round = tile(picture(round)).unwrap();
        assert_eq!(round.get_pixel(SIZE / 2, 1)[0], red[0]);
        // Nothing to see is no picture.
        assert!(tile(picture(RgbaImage::new(10, 10))).is_none());
    }
}
