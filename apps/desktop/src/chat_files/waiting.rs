//! Files that wait in the message box, with a thumbnail of each picture and a count of a folder.

use std::io::Read;
use std::sync::{Arc, Weak};

use super::{Source, fits};
use crate::folder_zip;

/// The longest side, in pixels, of a waiting picture's thumbnail: twice what the box draws.
pub const THUMBNAIL: u32 = 96;

/// A file waiting in a message box: added, and not sent.
#[derive(Debug, Clone)]
pub struct Staged {
    pub id: u64,
    pub source: Source,
    pub name: String,
    pub size: u64,
    /// A picture's thumbnail, once decoded, so the box shows what is about to go.
    pub thumbnail: Option<rune::Pixels>,
    /// For a folder, what is known of what it holds.
    pub folder: Option<Held>,
}

/// What a folder waiting in a message box holds; its bytes are [`Staged::size`].
#[derive(Debug, Clone)]
pub struct Held {
    pub files: u64,
    /// Whether all of it is counted. Until then it can't be sent.
    pub counted: bool,
    /// Gone with the folder, which stops the counting.
    wanted: Arc<()>,
}

/// The files waiting in one server's message boxes. Which box each waits in, and so where it
/// goes, is the chat's ([`crate::chat::Chat::attached`]); this holds what each one is.
#[derive(Debug, Default)]
pub struct Tray {
    files: Vec<Staged>,
    next: u64,
}

impl Tray {
    /// Adds a file to wait in a message box, or says why it couldn't go, in words fit to show.
    pub fn add(&mut self, source: Source, name: String, size: u64) -> Result<u64, String> {
        let folder = if matches!(source, Source::Folder(_)) {
            Some(Held {
                files: 0,
                counted: false,
                wanted: Arc::default(),
            })
        } else {
            fits(&name, size)?;
            None
        };
        self.next += 1;
        self.files.push(Staged {
            id: self.next,
            source,
            name,
            size,
            thumbnail: None,
            folder,
        });
        Ok(self.next)
    }

    /// What a waiting folder is counted for: gone once it is sent or removed.
    pub fn wanted(&self, id: u64) -> Weak<()> {
        self.get(id)
            .and_then(|file| file.folder.as_ref())
            .map_or_else(Weak::new, |held| Arc::downgrade(&held.wanted))
    }

    /// What a waiting folder holds, as far as it is counted.
    pub fn counted(&mut self, id: u64, count: folder_zip::Count, done: bool) {
        if let Some(file) = self.files.iter_mut().find(|file| file.id == id)
            && let Some(held) = &mut file.folder
        {
            file.size = count.bytes;
            held.files = count.files;
            held.counted = done;
        }
    }

    pub fn get(&self, id: u64) -> Option<&Staged> {
        self.files.iter().find(|file| file.id == id)
    }

    /// Takes a file out, to send it or because it was removed.
    pub fn take(&mut self, id: u64) -> Option<Staged> {
        let at = self.files.iter().position(|file| file.id == id)?;
        Some(self.files.remove(at))
    }

    /// Lets go of the files no message box holds any more.
    pub fn keep(&mut self, held: impl IntoIterator<Item = u64>) {
        let held: std::collections::HashSet<u64> = held.into_iter().collect();
        self.files.retain(|file| held.contains(&file.id));
    }

    /// A waiting picture's thumbnail was decoded. One removed meanwhile is dropped.
    pub fn thumbnail(&mut self, id: u64, picture: crate::chat_preview::Picture) {
        if let Some(file) = self.files.iter_mut().find(|file| file.id == id) {
            let pixels = rune::Pixels::new();
            pixels.set(picture.width, picture.height, picture.rgba);
            file.thumbnail = Some(pixels);
        }
    }
}

/// Decodes a waiting picture's thumbnail, on a worker: the bytes pasted, or the file read once
/// it is small enough to preview. `None` for anything else, which keeps its kind's glyph.
pub fn thumbnail(source: &Source, name: &str, size: u64) -> Option<crate::chat_preview::Picture> {
    use crate::chat_preview::{IMAGE_BYTES, Kind, decode};
    /// One picture is read and decoded at a time, so twenty dropped at once never hold twenty
    /// files' bytes together.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if Kind::of(name) != Kind::Image || size > IMAGE_BYTES {
        return None;
    }
    let _one = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let decoded = match source {
        Source::Bytes(bytes) => decode(bytes, THUMBNAIL),
        Source::Path(path) => {
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .ok()?
                .take(IMAGE_BYTES)
                .read_to_end(&mut bytes)
                .ok()?;
            decode(&bytes, THUMBNAIL)
        }
        Source::Folder(_) | Source::Zip(_) => None,
    };
    decoded.map(|(picture, _)| picture)
}
