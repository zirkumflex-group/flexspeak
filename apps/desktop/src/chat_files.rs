//! Files sent in chat (#118). On the server the backend keeps channel chat for, a file dropped
//! on the chat, pasted into the message box or picked with the paperclip waits in the message
//! box ([`Tray`]) until the message is sent; nothing about it leaves this computer before then.
//! Sent, it goes to Zirkumflex Files, and the conversation gets its link, which anyone can open
//! in a browser. Files keeps it for a week.
//!
//! Each file waits its turn, asks the backend for room (`POST /v1/chat/files`), goes to Files
//! in tus chunks, and once the last byte is in, its line is posted where it was sent. One file
//! goes at a time on each server. [`Queue`] decides, as `chat_share` does: it hands out
//! [`Effect`]s and takes answers, so tests feed it answers. [`upload`] moves the bytes.
//!
//! A folder (#130) waits in the message box too, once what it holds is counted. Sent, it is
//! zipped first (`folder_zip`), beside the upload of whatever else can go, and its zip goes up
//! as any file does.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use chrono::{Local, TimeZone};
use flexspeak_api::{
    CHAT_FILE_BYTES, CHAT_FILE_CHUNK, CHAT_FILE_NAME_CHARS, ChatFile, Problem, problem,
};
use reqwest::{StatusCode, Url, header};

use crate::{backend_api, chat, folder_zip};

/// How much one upload request carries: a quarter of what Files takes, so the bar moves often
/// even on a slow line.
pub const CHUNK: u64 = CHAT_FILE_CHUNK / 4;
/// Files listed on one server at once, the failed ones included.
pub const LISTED: usize = 20;
/// The waits before asking Files about a broken request again, in [`RETRY_UNIT`]s; then the
/// file fails.
const RETRIES: [u32; 5] = [1, 2, 4, 8, 16];
/// A second; a few milliseconds in tests.
const RETRY_UNIT: Duration = if cfg!(test) {
    Duration::from_millis(5)
} else {
    Duration::from_secs(1)
};
/// The longest one chunk may take, about 14 KB a second.
const CHUNK_TIME: Duration = Duration::from_secs(300);
/// How long a file stays at hand once its line is posted, in case the server refuses the line.
const REFUSAL: Duration = Duration::from_secs(60);

/// Where a file's bytes come from.
#[derive(Debug, Clone)]
pub enum Source {
    /// A file on disk, read as it goes.
    Path(PathBuf),
    /// Bytes from the clipboard: a pasted screenshot.
    Bytes(Arc<[u8]>),
    /// A folder on disk, to be zipped before it can go.
    Folder(PathBuf),
    /// A folder's zip, which goes from the disk with the last of these.
    Zip(Arc<File>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Waiting,
    /// A folder being zipped: how many of its bytes are in so far.
    Zipping(u64),
    /// Room is being asked of the backend.
    Asking,
    /// On its way to Files: the bytes in so far, and bytes a second while it goes.
    Sending {
        sent: u64,
        speed: Option<f64>,
    },
    /// Stopped short; why, in words fit to show.
    Failed(String),
    /// On Files, but its line couldn't be posted; why. Its link can be copied instead.
    Held(String),
}

#[derive(Debug, Clone)]
pub struct Outgoing {
    pub id: u64,
    /// The conversation it was sent to, where its line goes.
    pub to: chat::Scope,
    /// For the channel: the one you were in, so its line isn't posted in another.
    pub channel: u64,
    pub source: Source,
    pub name: String,
    /// What there is to send; for a folder not zipped yet, what it holds.
    pub size: u64,
    pub state: State,
    /// Where it goes on Files, once given: kept after a break to carry on from there.
    room: Option<ChatFile>,
    /// Set to stop the upload under way at its next chunk.
    cancel: Arc<AtomicBool>,
}

impl Outgoing {
    /// The page to share, once the file is on Files.
    pub fn link(&self) -> Option<&str> {
        match self.state {
            State::Held(_) => self.room.as_ref().map(|room| room.link.as_str()),
            _ => None,
        }
    }
}

/// What the app does for the queue.
#[derive(Debug, Clone)]
pub enum Effect {
    /// Zip this folder; then [`Queue::zipped`].
    Zip {
        id: u64,
        folder: PathBuf,
        cancel: Arc<AtomicBool>,
    },
    /// Ask the backend for room for this file.
    Ask { id: u64, name: String, size: u64 },
    /// Send the file to Files: from the start, or from where Files has it when `resume`.
    Upload {
        id: u64,
        room: ChatFile,
        source: Source,
        size: u64,
        resume: bool,
        cancel: Arc<AtomicBool>,
    },
    /// Post the file's line in its conversation; then [`Queue::posted`] or [`Queue::held`].
    Post {
        id: u64,
        to: chat::Scope,
        channel: u64,
        text: String,
    },
    /// Give room on Files back that no file will use: an unfinished upload taken off.
    GiveUp { room: ChatFile },
}

/// How an upload ended short.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// Taken off while on its way.
    Stopped,
    /// Files no longer has room for it, in words fit to show: a retry asks for new room.
    Gone(String),
    /// Anything else, in words fit to show: a retry carries on where it stopped.
    Broke(String),
}

/// The files one server is sending, in the order they were added. Dropped, it stops them.
#[derive(Debug, Default)]
pub struct Queue {
    files: Vec<Outgoing>,
    next: u64,
    /// Files whose lines were just posted, and when: one whose line is refused comes back.
    posted: Vec<(Outgoing, Instant)>,
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.clear();
    }
}

impl Queue {
    pub fn files(&self) -> &[Outgoing] {
        &self.files
    }

    /// How many more files can be listed now.
    pub fn room(&self) -> usize {
        LISTED.saturating_sub(self.files.len())
    }

    /// Adds a file for `to` (in `channel`, for the channel), or says why it can't go, in words
    /// fit to show. A folder is listed as the zip it becomes.
    pub fn add(
        &mut self,
        to: chat::Scope,
        channel: u64,
        source: Source,
        name: String,
        size: u64,
    ) -> Result<u64, String> {
        let name = if matches!(source, Source::Folder(_)) {
            let room = CHAT_FILE_NAME_CHARS - ".zip".len();
            name.chars().take(room).chain(".zip".chars()).collect()
        } else {
            fits(&name, size)?;
            name
        };
        if self.files.len() >= LISTED {
            return Err(format!(
                "{LISTED} files are listed already. Send {name} once some are through."
            ));
        }
        self.next += 1;
        self.files.push(Outgoing {
            id: self.next,
            to,
            channel,
            source,
            name,
            size,
            state: State::Waiting,
            room: None,
            cancel: Arc::default(),
        });
        Ok(self.next)
    }

    /// The next step that can start now, if any; there can be another after it. The first file
    /// waiting asks for room, or carries on with the room it has, when no other is on its way.
    /// Beside that the first folder waiting is zipped, so the line isn't idle meanwhile; one at a
    /// time, and one ahead, so zips don't fill the disk.
    pub fn next(&mut self) -> Option<Effect> {
        let any = |test: fn(&Outgoing) -> bool| self.files.iter().any(test);
        let sending = any(|file| matches!(file.state, State::Asking | State::Sending { .. }));
        let zipping = any(|file| match file.state {
            State::Zipping(_) => true,
            State::Waiting => matches!(file.source, Source::Zip(_)),
            _ => false,
        });
        let file = self.files.iter_mut().find(|file| {
            let busy = match file.source {
                Source::Folder(_) => zipping,
                _ => sending,
            };
            file.state == State::Waiting && !busy
        })?;
        if let Source::Folder(folder) = &file.source {
            file.state = State::Zipping(0);
            return Some(Effect::Zip {
                id: file.id,
                folder: folder.clone(),
                cancel: file.cancel.clone(),
            });
        }
        match &file.room {
            Some(room) => {
                file.state = State::Sending {
                    sent: 0,
                    speed: None,
                };
                Some(Effect::Upload {
                    id: file.id,
                    room: room.clone(),
                    source: file.source.clone(),
                    size: file.size,
                    resume: true,
                    cancel: file.cancel.clone(),
                })
            }
            None => {
                file.state = State::Asking;
                Some(Effect::Ask {
                    id: file.id,
                    name: file.name.clone(),
                    size: file.size,
                })
            }
        }
    }

    /// How much of a folder is zipped.
    pub fn zipping(&mut self, id: u64, done: u64) {
        if let Some(file) = self.files.iter_mut().find(|file| file.id == id)
            && matches!(file.state, State::Zipping(_))
        {
            file.state = State::Zipping(done);
        }
    }

    /// The folder's zip is done and waits its turn, or it fails, to be zipped anew when tried
    /// again. One taken off meanwhile lets go of its zip here.
    pub fn zipped(&mut self, id: u64, zipped: Result<folder_zip::Zipped, String>) {
        let Some(file) = self
            .files
            .iter_mut()
            .find(|file| file.id == id && matches!(file.state, State::Zipping(_)))
        else {
            return;
        };
        let fitting = zipped.and_then(|zip| fits(&file.name, zip.size).map(|()| zip));
        file.state = match fitting {
            Ok(zip) => {
                file.size = zip.size;
                file.source = Source::Zip(zip.file);
                State::Waiting
            }
            Err(why) => State::Failed(why),
        };
    }

    /// The backend's answer to [`Effect::Ask`]: the upload, or the file fails. True in the
    /// second place when the backend said the session has ended.
    pub fn asked(&mut self, id: u64, answer: Result<ChatFile, Problem>) -> (Option<Effect>, bool) {
        let Some(file) = self
            .files
            .iter_mut()
            .find(|file| file.id == id && file.state == State::Asking)
        else {
            // Taken off while its room was asked for: the room goes back.
            return (answer.ok().map(|room| Effect::GiveUp { room }), false);
        };
        match answer {
            Ok(room) => {
                file.state = State::Sending {
                    sent: 0,
                    speed: None,
                };
                file.room = Some(room.clone());
                let upload = Effect::Upload {
                    id,
                    room,
                    source: file.source.clone(),
                    size: file.size,
                    resume: false,
                    cancel: file.cancel.clone(),
                };
                (Some(upload), false)
            }
            Err(problem) => {
                file.state = State::Failed(refused(&problem));
                (None, problem.error == problem::SIGNED_OUT)
            }
        }
    }

    /// How far the upload got.
    pub fn progress(&mut self, id: u64, sent: u64, speed: Option<f64>) {
        if let Some(file) = self.files.iter_mut().find(|file| file.id == id)
            && matches!(file.state, State::Sending { .. })
        {
            file.state = State::Sending { sent, speed };
        }
    }

    /// The upload's end. Once the file is all on Files, its line is to be posted.
    pub fn sent(&mut self, id: u64, result: Result<(), Failure>) -> Option<Effect> {
        let at = self
            .files
            .iter()
            .position(|file| file.id == id && matches!(file.state, State::Sending { .. }))?;
        let file = &mut self.files[at];
        match result {
            Ok(()) => {
                // It isn't read again, so a pasted picture or a zip needn't be kept.
                file.source = Source::Bytes(Arc::default());
                let room = file.room.as_ref()?;
                Some(Effect::Post {
                    id,
                    to: file.to.clone(),
                    channel: file.channel,
                    text: message(&file.name, file.size, &room.link, room.expires_at),
                })
            }
            Err(Failure::Stopped) => {
                self.files.remove(at);
                None
            }
            Err(Failure::Gone(why)) => {
                file.room = None;
                file.state = State::Failed(why);
                None
            }
            Err(Failure::Broke(why)) => {
                file.state = State::Failed(why);
                None
            }
        }
    }

    /// Its line was handed to the server: the file is done, unless the server refuses the line
    /// (see [`Queue::refused`]).
    pub fn posted(&mut self, id: u64, now: Instant) {
        self.posted
            .retain(|(_, at)| now.saturating_duration_since(*at) < REFUSAL);
        if let Some(at) = self.files.iter().position(|file| file.id == id) {
            let file = self.files.remove(at);
            self.posted.push((file, now));
        }
    }

    /// The server refused a posted file's line: the file is listed again, held for this
    /// reason, with its link to copy.
    pub fn refused(&mut self, id: u64, why: String) {
        if let Some(at) = self.posted.iter().position(|(file, _)| file.id == id) {
            let (mut file, _) = self.posted.remove(at);
            file.state = State::Held(why);
            self.files.push(file);
        }
    }

    /// Its line couldn't be posted, for this reason; the link stays to be copied.
    pub fn held(&mut self, id: u64, why: String) {
        if let Some(file) = self.files.iter_mut().find(|file| file.id == id) {
            file.state = State::Held(why);
        }
    }

    /// Takes a file off. A folder stops being zipped. A file on its way stops at its next chunk
    /// and gives its room up itself; one that failed, or waits to carry on, hands its room back
    /// to be given up. A held file is all on Files, and stays there.
    pub fn cancel(&mut self, id: u64) -> Option<Effect> {
        let at = self.files.iter().position(|file| file.id == id)?;
        let file = self.files.remove(at);
        file.cancel.store(true, Ordering::SeqCst);
        match file.state {
            State::Failed(_) | State::Waiting => file.room.map(|room| Effect::GiveUp { room }),
            _ => None,
        }
    }

    /// Puts a failed file back in line, to carry on where it stopped.
    pub fn retry(&mut self, id: u64) {
        if let Some(file) = self.files.iter_mut().find(|file| file.id == id)
            && matches!(file.state, State::Failed(_))
        {
            file.state = State::Waiting;
            file.cancel = Arc::default();
        }
    }

    /// The server went away: every file stops.
    pub fn clear(&mut self) {
        for file in self.files.drain(..) {
            file.cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// Whether Files would take a file this size, or why not, in words fit to show.
pub fn fits(name: &str, size: u64) -> Result<(), String> {
    if size == 0 {
        return Err(format!("{name} is empty."));
    }
    if size > CHAT_FILE_BYTES {
        return Err(format!(
            "{name} is over {} GB, the most Zirkumflex Files takes.",
            CHAT_FILE_BYTES / 1_000_000_000
        ));
    }
    Ok(())
}

/// Whether a counted folder can go, or why not, in words fit to show. Files of nothing are fine:
/// their zip isn't.
pub fn folder_fits(name: &str, count: folder_zip::Count) -> Result<(), String> {
    if count.files == 0 {
        return Err(format!("{name} has no files in it."));
    }
    fits(name, count.bytes.max(1))
}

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
/// goes, is the chat's ([`chat::Chat::attached`]); this holds what each one is.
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

/// Why the backend gave no room, in words fit to show.
fn refused(problem: &Problem) -> String {
    match problem.error.as_str() {
        backend_api::OFFLINE => "The collection server can't be reached.".into(),
        problem::SIGNED_OUT => "Sign in again to send files.".into(),
        problem::ABSENT => {
            "The server doesn't show you in your channel yet. Try again in a moment.".into()
        }
        problem::NOT_FOUND => "This server takes no files.".into(),
        _ => problem.message.clone(),
    }
}

/// The line posted for a file: its name, size, how long it's kept, and its link, within
/// TeamSpeak's message size once the link is tagged.
pub fn message(name: &str, size: u64, link: &str, expires_at: i64) -> String {
    let until = Local
        .timestamp_opt(expires_at, 0)
        .single()
        .map_or_else(String::new, |when| {
            format!(", kept until {}", when.format("%-d %b"))
        });
    let tail = format!(" ({}{until}) {link}", size_text(size));
    // Brackets in a name would read as BBCode in TeamSpeak's clients.
    let name: String = name
        .chars()
        .map(|c| match c {
            '[' => '(',
            ']' => ')',
            c => c,
        })
        .collect();
    let mut room = chat::MAX_BYTES.saturating_sub(tail.len());
    loop {
        let line = format!("{}{tail}", shorten(&name, room));
        // `[URL]` and `[/URL]` go around each address when it is sent, one in the name too.
        let tagged = line.len() + 11 * chat::links(&line).len();
        if tagged <= chat::MAX_BYTES || room == 0 {
            return line;
        }
        room = room.saturating_sub(tagged - chat::MAX_BYTES);
    }
}

/// A name cut to at most `room` bytes, ending in an ellipsis when it was cut.
fn shorten(name: &str, room: usize) -> String {
    if name.len() <= room {
        return name.to_owned();
    }
    let mut end = room.saturating_sub('…'.len_utf8());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &name[..end])
}

/// A size as people read it: 812 KB, 12.3 MB, 4.1 GB.
pub fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.0} KB", b / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", b / 1e6),
        _ => format!("{:.1} GB", b / 1e9),
    }
}

/// Sends `source` to Files as `room` says, [`CHUNK`] bytes at a time, from the start or, when
/// `resume`, from where Files has it. `on_progress` hears the bytes in so far and the speed.
/// After a request breaks, nothing more is sent until Files says where the file ends
/// ([`where_it_ends`]); the file fails once that has happened five times in a row with nothing
/// more getting there. `cancel` stops it at the next chunk and gives the room up.
pub async fn upload(
    room: &ChatFile,
    source: &Source,
    size: u64,
    resume: bool,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(u64, Option<f64>),
) -> Result<(), Failure> {
    if !safe(&room.upload_url) || !safe(&room.link) {
        return Err(Failure::Gone(
            "Zirkumflex Files gave an address that isn't safe to send to.".into(),
        ));
    }
    let client =
        backend_api::sending_client().map_err(|problem| Failure::Broke(problem.message))?;
    let mut reader = Reader::open(source).map_err(Failure::Broke)?;
    let mut offset = 0;
    let mut tries = 0;
    if resume {
        offset = match head(&client, room).await {
            Ok(at) if at <= size => at,
            Ok(_) => return Err(Failure::Gone(odd())),
            Err(Broken::Again(why)) => where_it_ends(&client, room, size, &mut tries, why).await?,
            Err(Broken::Final(why)) => return Err(Failure::Gone(why)),
        };
        on_progress(offset, None);
    }
    let (started, from) = (Instant::now(), offset);
    let speed = |offset: u64| {
        let seconds = started.elapsed().as_secs_f64();
        (seconds >= 1.0).then(|| offset.saturating_sub(from) as f64 / seconds)
    };
    while offset < size {
        if cancel.load(Ordering::SeqCst) {
            give_up(&client, room).await;
            return Err(Failure::Stopped);
        }
        let length = CHUNK.min(size - offset);
        let chunk = reader.read(offset, length).map_err(Failure::Broke)?;
        match patch(&client, room, offset, chunk).await {
            Ok(Some(at)) if at > offset && at <= size => {
                offset = at;
                tries = 0;
                on_progress(offset, speed(offset));
            }
            Ok(_) => return Err(Failure::Gone(odd())),
            Err(Broken::Final(why)) => return Err(Failure::Gone(why)),
            Err(Broken::Again(why)) => {
                let at = where_it_ends(&client, room, size, &mut tries, why).await?;
                if at > offset {
                    // Some of it got there: the line is slow, not broken.
                    tries = 0;
                    on_progress(at, speed(at));
                }
                offset = at;
            }
        }
    }
    Ok(())
}

/// Where Files has the file end, asked after a request broke: all or part of the broken chunk
/// may have arrived. Nothing more is sent until Files answers, because once it holds the whole
/// file it turns a chunk away (404), and while it takes a whole file in, which for a big one
/// can outlast the last chunk's answer, `HEAD` answers 503 until it's done. Waits [`RETRIES`]
/// between askings, counting on from `tries`.
async fn where_it_ends(
    client: &reqwest::Client,
    room: &ChatFile,
    size: u64,
    tries: &mut usize,
    mut why: String,
) -> Result<u64, Failure> {
    loop {
        let Some(wait) = RETRIES.get(*tries) else {
            tracing::warn!(
                target: "flexspeak::chat",
                tries = RETRIES.len(),
                "A chat file stopped on its way to Zirkumflex Files: {why}"
            );
            return Err(Failure::Broke(
                "The connection to Zirkumflex Files keeps breaking. Try again to carry on.".into(),
            ));
        };
        *tries += 1;
        tokio::time::sleep(RETRY_UNIT * *wait).await;
        match head(client, room).await {
            Ok(at) if at <= size => return Ok(at),
            Ok(_) => return Err(Failure::Gone(odd())),
            Err(Broken::Final(gone)) => return Err(Failure::Gone(gone)),
            Err(Broken::Again(again)) => why = again,
        }
    }
}

fn odd() -> String {
    "Zirkumflex Files took the file in a way this app can't follow. Try again.".into()
}

/// Why a request broke: worth trying again, or not.
enum Broken {
    Again(String),
    Final(String),
}

/// Whether an address Files gave may be sent to: https, or plain http to this computer for a
/// test server.
fn safe(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| match url.scheme() {
        "https" => url.host().is_some(),
        "http" => matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        _ => false,
    })
}

/// What an answer's status means for the upload.
fn status_of(status: StatusCode) -> Result<(), Broken> {
    match status {
        status if status.is_success() => Ok(()),
        // Files has a different end than this chunk started from: ask, then carry on there.
        StatusCode::CONFLICT => Err(Broken::Again("the offsets disagree".into())),
        StatusCode::NOT_FOUND | StatusCode::GONE => Err(Broken::Final(
            "Zirkumflex Files no longer holds room for it. Try again.".into(),
        )),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Broken::Final(
            "Zirkumflex Files turned the upload down. Try again.".into(),
        )),
        StatusCode::PAYLOAD_TOO_LARGE => Err(Broken::Final(
            "Zirkumflex Files took no more of it. Try again.".into(),
        )),
        status if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS => {
            Err(Broken::Again(format!("Files answered {}", status.as_u16())))
        }
        status => Err(Broken::Final(format!(
            "Zirkumflex Files turned the upload down ({}).",
            status.as_u16()
        ))),
    }
}

/// One chunk at `offset`; Files answers where the file now ends.
async fn patch(
    client: &reqwest::Client,
    room: &ChatFile,
    offset: u64,
    chunk: Vec<u8>,
) -> Result<Option<u64>, Broken> {
    let response = client
        .patch(&room.upload_url)
        .bearer_auth(&room.upload_token)
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Offset", offset.to_string())
        .header(header::CONTENT_TYPE, "application/offset+octet-stream")
        .timeout(CHUNK_TIME)
        .body(chunk)
        .send()
        .await
        .map_err(|error| Broken::Again(backend_api::describe(&error.without_url())))?;
    status_of(response.status())?;
    Ok(offset_of(&response))
}

/// How much of the file Files holds.
async fn head(client: &reqwest::Client, room: &ChatFile) -> Result<u64, Broken> {
    let response = client
        .head(&room.upload_url)
        .bearer_auth(&room.upload_token)
        .header("Tus-Resumable", "1.0.0")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|error| Broken::Again(backend_api::describe(&error.without_url())))?;
    status_of(response.status())?;
    offset_of(&response).ok_or_else(|| Broken::Final(odd()))
}

/// Gives back the room of an upload taken off while it wasn't on its way.
pub async fn give_up_room(room: &ChatFile) {
    if !safe(&room.upload_url) {
        return;
    }
    if let Ok(client) = backend_api::client() {
        give_up(&client, room).await;
    }
}

/// A stopped upload's room goes back; if Files can't be told, it lets the room go in a day.
async fn give_up(client: &reqwest::Client, room: &ChatFile) {
    let _ = client
        .delete(&room.upload_url)
        .bearer_auth(&room.upload_token)
        .header("Tus-Resumable", "1.0.0")
        .timeout(Duration::from_secs(10))
        .send()
        .await;
}

fn offset_of(response: &reqwest::Response) -> Option<u64> {
    response
        .headers()
        .get("Upload-Offset")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Reads a file's chunks where they fall, so a broken chunk can be read again.
enum Reader<'a> {
    File(File),
    Bytes(&'a [u8]),
}

impl<'a> Reader<'a> {
    fn open(source: &'a Source) -> Result<Self, String> {
        let file = match source {
            Source::Bytes(bytes) => return Ok(Reader::Bytes(bytes)),
            Source::Path(path) => File::open(path),
            // The same open file: it has no name to open it by, and one upload at a time reads it.
            Source::Zip(zip) => zip.try_clone(),
            Source::Folder(_) => Err(std::io::ErrorKind::IsADirectory.into()),
        };
        file.map(Reader::File)
            .map_err(|error| format!("The file can't be read: {error}"))
    }

    fn read(&mut self, offset: u64, length: u64) -> Result<Vec<u8>, String> {
        let changed = || "The file changed while it was being sent.".to_owned();
        match self {
            Reader::File(file) => {
                let mut chunk = vec![0; usize::try_from(length).map_err(|_| changed())?];
                file.seek(SeekFrom::Start(offset))
                    .and_then(|_| file.read_exact(&mut chunk))
                    .map_err(|error| match error.kind() {
                        std::io::ErrorKind::UnexpectedEof => changed(),
                        _ => format!("The file can't be read: {error}"),
                    })?;
                Ok(chunk)
            }
            Reader::Bytes(bytes) => {
                let start = usize::try_from(offset).map_err(|_| changed())?;
                let end = start + usize::try_from(length).map_err(|_| changed())?;
                bytes
                    .get(start..end)
                    .map(<[u8]>::to_vec)
                    .ok_or_else(changed)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn room() -> ChatFile {
        ChatFile {
            upload_url: "https://files.example/api/v1/chat/uploads/u1".into(),
            upload_token: "token".into(),
            link: "https://files.example/share#secret".into(),
            expires_at: 0,
        }
    }

    fn add(queue: &mut Queue, name: &str, size: u64) -> u64 {
        queue
            .add(
                chat::Scope::Channel,
                5,
                Source::Bytes(Arc::from(vec![0; 4])),
                name.into(),
                size,
            )
            .unwrap()
    }

    fn problem(error: &str, message: &str) -> Problem {
        Problem {
            error: error.into(),
            message: message.into(),
            tries_left: None,
        }
    }

    #[test]
    fn one_file_goes_at_a_time_and_its_line_is_posted_where_it_was_sent() {
        let mut queue = Queue::default();
        let first = add(&mut queue, "a.zip", 10);
        let second = queue
            .add(
                chat::Scope::Server,
                0,
                Source::Path("b.png".into()),
                "b.png".into(),
                2_500_000,
            )
            .unwrap();
        let Some(Effect::Ask { id, name, size }) = queue.next() else {
            panic!("the first file asks for room");
        };
        assert_eq!((id, name.as_str(), size), (first, "a.zip", 10));
        assert!(queue.next().is_none(), "one at a time");

        let (
            Some(Effect::Upload {
                id,
                room: given,
                resume,
                ..
            }),
            false,
        ) = queue.asked(first, Ok(room()))
        else {
            panic!("room given, the bytes go");
        };
        assert_eq!((id, given, resume), (first, room(), false));
        queue.progress(first, 4, Some(2.0));
        assert_eq!(
            queue.files()[0].state,
            State::Sending {
                sent: 4,
                speed: Some(2.0)
            }
        );
        let Some(Effect::Post {
            id,
            to,
            channel,
            text,
        }) = queue.sent(first, Ok(()))
        else {
            panic!("done, its line is posted");
        };
        assert_eq!((id, to, channel), (first, chat::Scope::Channel, 5));
        assert!(text.starts_with("a.zip (10 B"), "{text}");
        assert!(
            text.ends_with(" https://files.example/share#secret"),
            "{text}"
        );
        assert!(queue.next().is_none(), "not before it's posted");
        queue.posted(first, Instant::now());

        // The next goes to its own conversation.
        let Some(Effect::Ask { id, .. }) = queue.next() else {
            panic!("then the second");
        };
        assert_eq!(id, second);
        queue.asked(second, Ok(room()));
        let Some(Effect::Post { to, .. }) = queue.sent(second, Ok(())) else {
            panic!();
        };
        assert_eq!(to, chat::Scope::Server);
        queue.posted(second, Instant::now());
        assert!(queue.files().is_empty());
    }

    /// A folder's zip `size` bytes long, and whether it is still held anywhere.
    fn zip_of(size: u64) -> (folder_zip::Zipped, Weak<File>) {
        let file = Arc::new(File::open(std::env::current_exe().unwrap()).unwrap());
        let held = Arc::downgrade(&file);
        let zipped = folder_zip::Zipped {
            file,
            size,
            held: folder_zip::Count {
                files: 3,
                bytes: 900,
            },
            took: Duration::from_millis(5),
        };
        (zipped, held)
    }

    fn add_folder(queue: &mut Queue, name: &str, bytes: u64) -> u64 {
        let source = Source::Folder(name.into());
        queue
            .add(chat::Scope::Channel, 5, source, name.into(), bytes)
            .unwrap()
    }

    #[test]
    fn a_folder_is_zipped_beside_an_upload_and_its_zip_goes_as_a_file() {
        let mut queue = Queue::default();
        let folder = add_folder(&mut queue, "raid logs", 900);
        let next = add_folder(&mut queue, "screens", 50);
        let file = add(&mut queue, "a.png", 10);
        assert_eq!(queue.files()[0].name, "raid logs.zip");
        // The file doesn't wait for the folder's zip, and one folder is zipped at a time.
        assert!(matches!(queue.next(), Some(Effect::Zip { id, .. }) if id == folder));
        assert!(matches!(queue.next(), Some(Effect::Ask { id, .. }) if id == file));
        assert!(queue.next().is_none());
        queue.zipping(folder, 300);
        assert_eq!(queue.files()[0].state, State::Zipping(300));

        let (zip, held) = zip_of(400);
        queue.zipped(folder, Ok(zip));
        assert_eq!(queue.files()[0].state, State::Waiting);
        assert!(queue.next().is_none(), "one zip ahead is enough");
        queue.asked(file, Ok(room()));
        queue.sent(file, Ok(()));
        queue.posted(file, Instant::now());
        // Its room is asked for at the zip's size, and the next folder's turn comes.
        assert!(
            matches!(queue.next(), Some(Effect::Ask { id, name, size: 400 }) if id == folder && name == "raid logs.zip")
        );
        assert!(matches!(queue.next(), Some(Effect::Zip { id, .. }) if id == next));
        let (Some(Effect::Upload { source, .. }), _) = queue.asked(folder, Ok(room())) else {
            panic!("the zip goes");
        };
        assert!(matches!(source, Source::Zip(_)));
        drop(source);
        // A break keeps the zip for another try; once it's on Files it is let go.
        queue.sent(folder, Err(Failure::Broke("The connection broke.".into())));
        assert!(held.upgrade().is_some());
        queue.retry(folder);
        assert!(matches!(
            queue.next(),
            Some(Effect::Upload { resume: true, .. })
        ));
        let Some(Effect::Post { text, .. }) = queue.sent(folder, Ok(())) else {
            panic!("done, its line is posted");
        };
        assert!(text.starts_with("raid logs.zip (400 B"), "{text}");
        assert!(held.upgrade().is_none());
    }

    #[test]
    fn a_folder_taken_off_or_too_big_leaves_no_zip_behind() {
        let mut queue = Queue::default();
        let folder = add_folder(&mut queue, "raid logs", 900);
        let Some(Effect::Zip { cancel, .. }) = queue.next() else {
            panic!("it is zipped");
        };
        assert!(queue.cancel(folder).is_none(), "no room to give back");
        assert!(cancel.load(Ordering::SeqCst), "the zipping hears it");
        let (zip, held) = zip_of(400);
        queue.zipped(folder, Ok(zip));
        assert!(queue.files().is_empty() && held.upgrade().is_none());

        // One that couldn't be zipped, or came out too big, is zipped anew when tried again.
        let folder = add_folder(&mut queue, "raid logs", 900);
        queue.next();
        queue.zipped(folder, Err("a.log can't be read".into()));
        assert_eq!(
            queue.files()[0].state,
            State::Failed("a.log can't be read".into())
        );
        queue.retry(folder);
        assert!(matches!(queue.next(), Some(Effect::Zip { .. })));
        let (zip, held) = zip_of(CHAT_FILE_BYTES + 1);
        queue.zipped(folder, Ok(zip));
        assert!(matches!(&queue.files()[0].state, State::Failed(why) if why.contains("25 GB")));
        assert!(held.upgrade().is_none());
    }

    #[test]
    fn a_folders_zip_keeps_a_name_the_backend_takes() {
        let mut queue = Queue::default();
        add_folder(&mut queue, &"名".repeat(255), 900);
        let name = &queue.files()[0].name;
        assert_eq!(name.chars().count(), CHAT_FILE_NAME_CHARS);
        assert!(name.ends_with("名.zip"));
    }

    #[test]
    fn a_waiting_folder_is_counted_for_as_long_as_it_waits() {
        let count = |files, bytes| folder_zip::Count { files, bytes };
        let mut tray = Tray::default();
        let id = tray
            .add(Source::Folder("raid logs".into()), "raid logs".into(), 0)
            .unwrap();
        let wanted = tray.wanted(id);
        tray.counted(id, count(3, 900), false);
        let held = |tray: &Tray| {
            let file = tray.get(id).unwrap();
            let folder = file.folder.as_ref().unwrap();
            (folder.files, file.size, folder.counted)
        };
        assert_eq!(held(&tray), (3, 900, false));
        tray.counted(id, count(4, 1000), true);
        assert_eq!(held(&tray), (4, 1000, true));
        assert_eq!(wanted.strong_count(), 1);
        tray.take(id);
        assert_eq!(wanted.strong_count(), 0, "the counting hears it");
        assert_eq!(tray.wanted(id).strong_count(), 0);

        assert_eq!(folder_fits("raid logs", count(2, 0)), Ok(()));
        assert!(folder_fits("raid logs", count(0, 0)).is_err());
        let big = folder_fits("raid logs", count(1, CHAT_FILE_BYTES + 1));
        assert!(big.unwrap_err().contains("25 GB"));
    }

    #[test]
    fn a_failed_upload_taken_off_gives_its_room_back() {
        let mut queue = Queue::default();
        let id = add(&mut queue, "a.zip", 10);
        queue.next();
        queue.asked(id, Ok(room()));
        queue.sent(id, Err(Failure::Broke("The connection broke.".into())));
        assert!(matches!(
            queue.cancel(id),
            Some(Effect::GiveUp { room: given }) if given == room()
        ));
        // One that never got room, or is all on Files, has none to give.
        let waiting = add(&mut queue, "b.zip", 10);
        assert!(queue.cancel(waiting).is_none());
        let held = add(&mut queue, "c.zip", 10);
        queue.next();
        queue.asked(held, Ok(room()));
        queue.sent(held, Ok(()));
        queue.held(held, "You left the channel it was for.".into());
        assert!(queue.cancel(held).is_none());
        // Room that comes after its file was taken off goes back too.
        let late = add(&mut queue, "d.zip", 10);
        queue.next();
        assert!(queue.cancel(late).is_none(), "no room yet");
        assert!(matches!(
            queue.asked(late, Ok(room())),
            (Some(Effect::GiveUp { .. }), false)
        ));
    }

    #[test]
    fn a_posted_file_whose_line_is_refused_comes_back_for_a_minute() {
        let now = Instant::now();
        let mut queue = Queue::default();
        let posted = |queue: &mut Queue, name: &str, at: Instant| {
            let id = add(queue, name, 10);
            queue.next();
            queue.asked(id, Ok(room()));
            assert!(matches!(queue.sent(id, Ok(())), Some(Effect::Post { .. })));
            queue.posted(id, at);
            id
        };
        let a = posted(&mut queue, "a.zip", now);
        assert!(queue.files().is_empty());
        queue.refused(a, "The server didn't take its line.".into());
        let [file] = queue.files() else {
            panic!("listed again");
        };
        assert_eq!(
            file.state,
            State::Held("The server didn't take its line.".into())
        );
        assert_eq!(file.link(), Some("https://files.example/share#secret"));
        queue.cancel(a);

        // Past the minute it's gone for good: a refusal then is someone else's line.
        let b = posted(&mut queue, "b.zip", now);
        let _ = posted(&mut queue, "c.zip", now + REFUSAL);
        queue.refused(b, "The server didn't take its line.".into());
        assert!(queue.files().is_empty());
    }

    #[test]
    fn a_refusal_fails_the_file_until_it_is_tried_again() {
        let mut queue = Queue::default();
        let id = add(&mut queue, "a.zip", 10);
        queue.next();
        let slow = problem(problem::SLOW_DOWN, "Files sent in a day can come to 50 GB.");
        assert!(matches!(queue.asked(id, Err(slow)), (None, false)));
        assert_eq!(
            queue.files()[0].state,
            State::Failed("Files sent in a day can come to 50 GB.".into())
        );
        // A failed file holds nobody up.
        let other = add(&mut queue, "b.zip", 10);
        assert!(matches!(queue.next(), Some(Effect::Ask { id, .. }) if id == other));
        let ended = problem(problem::SIGNED_OUT, "");
        assert!(matches!(queue.asked(other, Err(ended)), (None, true)));
        assert_eq!(
            queue.files()[1].state,
            State::Failed("Sign in again to send files.".into())
        );

        queue.retry(id);
        assert_eq!(queue.files()[0].state, State::Waiting);
        assert!(matches!(queue.next(), Some(Effect::Ask { id: again, .. }) if again == id));
        queue.cancel(other);
        assert_eq!(queue.files().len(), 1);
    }

    #[test]
    fn a_broken_upload_carries_on_where_it_stopped_and_a_lost_room_is_asked_again() {
        let mut queue = Queue::default();
        let id = add(&mut queue, "a.zip", 10);
        queue.next();
        queue.asked(id, Ok(room()));
        assert!(
            queue
                .sent(id, Err(Failure::Broke("The connection broke.".into())))
                .is_none()
        );
        assert_eq!(
            queue.files()[0].state,
            State::Failed("The connection broke.".into())
        );
        queue.retry(id);
        let Some(Effect::Upload {
            resume, room: kept, ..
        }) = queue.next()
        else {
            panic!("no need to ask again");
        };
        assert_eq!((resume, kept), (true, room()));

        queue.sent(id, Err(Failure::Gone("Files lost it.".into())));
        queue.retry(id);
        assert!(
            matches!(queue.next(), Some(Effect::Ask { .. })),
            "room asked again"
        );
    }

    #[test]
    fn a_line_that_cant_be_posted_keeps_its_link_to_copy() {
        let mut queue = Queue::default();
        let id = add(&mut queue, "a.zip", 10);
        queue.next();
        queue.asked(id, Ok(room()));
        assert_eq!(queue.files()[0].link(), None, "not while it goes");
        queue.sent(id, Ok(()));
        queue.held(id, "You left the channel it was for.".into());
        assert_eq!(
            queue.files()[0].link(),
            Some("https://files.example/share#secret")
        );
        // It holds nobody up, and goes when taken off.
        let other = add(&mut queue, "b.zip", 10);
        assert!(matches!(queue.next(), Some(Effect::Ask { id, .. }) if id == other));
        queue.cancel(id);
        assert_eq!(queue.files().len(), 1);
    }

    #[test]
    fn taking_a_file_off_stops_its_upload_and_a_late_answer_is_dropped() {
        let mut queue = Queue::default();
        let id = add(&mut queue, "a.zip", 10);
        queue.next();
        let (Some(Effect::Upload { cancel, .. }), _) = queue.asked(id, Ok(room())) else {
            panic!();
        };
        queue.cancel(id);
        assert!(cancel.load(Ordering::SeqCst), "the upload hears it");
        assert!(queue.sent(id, Err(Failure::Stopped)).is_none());
        assert!(queue.sent(id, Ok(())).is_none(), "nothing is posted");
        assert!(queue.files().is_empty());

        // Leaving the server stops everything, and so does closing it.
        let a = add(&mut queue, "a.zip", 10);
        queue.next();
        let (Some(Effect::Upload { cancel, .. }), _) = queue.asked(a, Ok(room())) else {
            panic!();
        };
        add(&mut queue, "b.zip", 10);
        queue.clear();
        assert!(cancel.load(Ordering::SeqCst));
        assert!(queue.files().is_empty());

        let mut queue = Queue::default();
        let a = add(&mut queue, "a.zip", 10);
        queue.next();
        let (Some(Effect::Upload { cancel, .. }), _) = queue.asked(a, Ok(room())) else {
            panic!();
        };
        drop(queue);
        assert!(cancel.load(Ordering::SeqCst));
    }

    #[test]
    fn empty_huge_and_too_many_files_are_turned_away() {
        let mut queue = Queue::default();
        let path = || Source::Path("x".into());
        let empty = queue.add(chat::Scope::Channel, 5, path(), "e.txt".into(), 0);
        assert_eq!(empty, Err("e.txt is empty.".into()));
        let huge = queue.add(
            chat::Scope::Channel,
            5,
            path(),
            "h.iso".into(),
            CHAT_FILE_BYTES + 1,
        );
        assert!(huge.unwrap_err().contains("25 GB"));
        for n in 0..LISTED {
            add(&mut queue, &format!("{n}.txt"), 1);
        }
        assert!(
            queue
                .add(chat::Scope::Channel, 5, path(), "x.txt".into(), 1)
                .is_err()
        );
    }

    #[test]
    fn a_files_line_fits_a_message_with_its_link_tagged() {
        assert_eq!(size_text(999), "999 B");
        assert_eq!(size_text(812_400), "812 KB");
        assert_eq!(size_text(12_340_000), "12.3 MB");
        assert_eq!(size_text(4_100_000_000), "4.1 GB");
        let link = "https://files.zirkumflex.io/share#abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG";
        let expires = Local::now().timestamp() + 7 * 24 * 3600;
        let text = message("clip.mp4", 5_000_000, link, expires);
        assert!(text.starts_with("clip.mp4 (5.0 MB, kept until "), "{text}");
        let long = "名".repeat(400);
        let text = message(&long, 5_000_000, link, expires);
        let sent = chat::outgoing(&text).unwrap();
        assert!(sent.len() <= chat::MAX_BYTES, "{} bytes", sent.len());
        assert!(text.contains('…'));
        // The link is tagged for TeamSpeak's own clients.
        assert!(sent.ends_with(&format!("[URL]{link}[/URL]")), "{sent}");

        // A name that is an address gets tags too, and still leaves the link whole.
        let address = format!("www.example.{}", "a".repeat(1000));
        let sent = chat::outgoing(&message(&address, 10, link, expires)).unwrap();
        assert!(sent.len() <= chat::MAX_BYTES, "{} bytes", sent.len());
        assert!(sent.starts_with("[URL]www.example.aaa"), "{sent}");
        assert!(sent.ends_with(&format!("[URL]{link}[/URL]")), "{sent}");
        // Brackets would be BBCode.
        let text = message("[1080p] raid.mkv", 10, link, expires);
        assert!(text.starts_with("(1080p) raid.mkv (10 B"), "{text}");
    }

    #[test]
    fn only_https_addresses_are_sent_to() {
        assert!(safe("https://files.zirkumflex.io/api/v1/chat/uploads/u1"));
        assert!(safe("http://127.0.0.1:3014/api/v1/chat/uploads/u1"));
        assert!(!safe("http://files.zirkumflex.io/api/v1/chat/uploads/u1"));
        assert!(!safe("file:///C:/secret"));
        assert!(!safe("/api/v1/chat/uploads/u1"));
    }

    #[test]
    fn a_chunk_is_read_where_it_falls_and_a_shrunken_file_is_noticed() {
        let bytes: Arc<[u8]> = Arc::from((0u8..10).collect::<Vec<_>>());
        let source = Source::Bytes(bytes);
        let mut reader = Reader::open(&source).unwrap();
        assert_eq!(reader.read(4, 3).unwrap(), vec![4, 5, 6]);
        assert!(reader.read(8, 4).is_err());

        let path = std::env::temp_dir().join(format!("flexspeak-chat-file-{}", std::process::id()));
        std::fs::write(&path, b"0123456789").unwrap();
        let source = Source::Path(path.clone());
        let mut reader = Reader::open(&source).unwrap();
        assert_eq!(reader.read(6, 4).unwrap(), b"6789");
        assert_eq!(
            reader.read(8, 4).unwrap_err(),
            "The file changed while it was being sent."
        );
        drop(reader);
        let _ = std::fs::remove_file(path);
    }

    /// A Files stand-in on this computer. It answers one request per connection with
    /// `answers` in turn, `None` losing the answer (the request arrives, then the connection
    /// drops), and notes each request's method.
    fn files_server(answers: Vec<Option<&'static str>>) -> (ChatFile, Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let room = ChatFile {
            upload_url: format!("http://{address}/api/v1/chat/uploads/u1"),
            ..room()
        };
        let heard = Arc::new(Mutex::new(Vec::new()));
        let log = heard.clone();
        std::thread::spawn(move || {
            for (answer, stream) in answers.into_iter().zip(listener.incoming()) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                        break;
                    }
                    let header = header.to_ascii_lowercase();
                    if let Some(value) = header.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                reader.read_exact(&mut vec![0; length]).unwrap();
                log.lock()
                    .unwrap()
                    .push(line.split(' ').next().unwrap().to_owned());
                if let Some(answer) = answer {
                    let answer =
                        format!("{answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    stream.write_all(answer.as_bytes()).unwrap();
                }
            }
        });
        (room, heard)
    }

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn a_file_files_is_still_taking_in_is_asked_about_not_sent_again() {
        // The last chunk's answer is lost while Files takes the whole file in, and HEAD answers
        // 503 until it's done. Sending the chunk again would meet 404 and fail a file that went
        // through.
        let busy = "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 1";
        let done = "HTTP/1.1 200 OK\r\nUpload-Offset: 4\r\nUpload-Length: 4";
        let source = Source::Bytes(Arc::from(vec![1; 4]));
        let send = |room: &ChatFile, resume| {
            let cancel = AtomicBool::new(false);
            run(upload(room, &source, 4, resume, &cancel, &|_: u64,
                                                            _: Option<
                f64,
            >| {}))
        };

        let (room, heard) = files_server(vec![None, Some(busy), Some(done)]);
        assert!(send(&room, false).is_ok());
        assert_eq!(*heard.lock().unwrap(), ["PATCH", "HEAD", "HEAD"]);

        // Carrying on later waits the same way.
        let (room, heard) = files_server(vec![Some(busy), Some(done)]);
        assert!(send(&room, true).is_ok());
        assert_eq!(*heard.lock().unwrap(), ["HEAD", "HEAD"]);

        // A file Files never finishes fails after the five waits, to be tried again, and its
        // chunk isn't sent a second time.
        let (room, heard) = files_server(vec![
            None,
            Some(busy),
            Some(busy),
            Some(busy),
            Some(busy),
            Some(busy),
        ]);
        assert!(matches!(send(&room, false), Err(Failure::Broke(_))));
        assert_eq!(
            *heard.lock().unwrap(),
            ["PATCH", "HEAD", "HEAD", "HEAD", "HEAD", "HEAD"]
        );
    }

    #[test]
    fn a_slow_line_that_breaks_every_chunk_still_gets_there() {
        // Every chunk breaks, but each time Files has a byte more: that's a slow line, so the
        // tries start again instead of running out after five.
        let answers = (1..=6)
            .flat_map(|at| {
                let end = format!("HTTP/1.1 200 OK\r\nUpload-Offset: {at}\r\nUpload-Length: 6");
                [None, Some(&*end.leak())]
            })
            .collect();
        let (room, heard) = files_server(answers);
        let source = Source::Bytes(Arc::from(vec![1; 6]));
        let cancel = AtomicBool::new(false);
        let progress = Mutex::new(Vec::new());
        let note = |at: u64, _: Option<f64>| progress.lock().unwrap().push(at);
        let sent = run(upload(&room, &source, 6, false, &cancel, &note));
        assert!(sent.is_ok());
        assert_eq!(heard.lock().unwrap().len(), 12);
        assert_eq!(*progress.lock().unwrap(), [1, 2, 3, 4, 5, 6]);
    }
}
