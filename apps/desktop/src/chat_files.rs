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

mod uploading;
mod waiting;

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use flexspeak_api::{
    CHAT_FILE_BYTES, CHAT_FILE_CHUNK, CHAT_FILE_NAME_CHARS, ChatFile, Problem, problem,
};

use crate::{backend_api, chat, folder_zip};

pub use uploading::{give_up_room, upload};
pub use waiting::{Staged, Tray, thumbnail};

/// How much the first upload request carries: a quarter of what Files takes, so one that breaks
/// on a slow line costs little.
pub const CHUNK: u64 = CHAT_FILE_CHUNK / 4;

/// How long a chunk takes, as far as the least and the most a request carries allow. Between
/// two the line stands still for a moment.
const CHUNK_FOR: Duration = Duration::from_secs(5);

/// How often the bytes handed over so far are told, and whether the file was taken off is
/// looked at.
const PROGRESS: Duration = Duration::from_millis(100);

const CANCEL: Duration = Duration::from_millis(50);

/// The speed shown is that of the last few seconds.
const SPEED_OVER: Duration = Duration::from_secs(5);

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
    /// On Files, but its line couldn't be posted; why. It can be posted again, or its link
    /// copied.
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
    /// Set to stop the upload under way.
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

    /// How many files are still being sent, those waiting their turn included. One that failed
    /// isn't, nor one that lacks only its line.
    pub fn under_way(&self) -> usize {
        let over = |file: &&Outgoing| matches!(file.state, State::Failed(_) | State::Held(_));
        self.files.iter().filter(|file| !over(file)).count()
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
                post(file)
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

    /// Takes a file off. A folder stops being zipped. A file on its way stops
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

    /// Puts a failed file back in line, to carry on where it stopped. For one that lacks only
    /// its line, the line is to be posted.
    pub fn retry(&mut self, id: u64) -> Option<Effect> {
        let file = self.files.iter_mut().find(|file| file.id == id)?;
        match file.state {
            State::Failed(_) => {
                file.state = State::Waiting;
                file.cancel = Arc::default();
                None
            }
            State::Held(_) => post(file),
            _ => None,
        }
    }

    /// The server went away: every file stops.
    pub fn clear(&mut self) {
        for file in self.files.drain(..) {
            file.cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// What posts the line of a file that is on Files.
fn post(file: &Outgoing) -> Option<Effect> {
    let room = file.room.as_ref()?;
    Some(Effect::Post {
        id: file.id,
        to: file.to.clone(),
        channel: file.channel,
        text: message(&file.name, file.size, &room.link, room.expires_at),
    })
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

/// Why the backend gave no room, in words fit to show.
fn refused(problem: &Problem) -> String {
    match problem.error.as_str() {
        backend_api::OFFLINE => "The Flexspeak server can't be reached.".into(),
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

fn cannot_read(error: &std::io::Error) -> String {
    format!("The file can't be read: {}.", crate::file_words::why(error))
}

#[cfg(test)]
mod tests;
