//! Channel history kept by the backend for its own TeamSpeak server: what is said in a channel
//! is sent there, and whoever comes in later reads it back. The `flexspeak_api` crate has the
//! rules, under "Saved channel chat".
//!
//! Only channel messages travel, and only on the server the backend names, while you are signed
//! in with the identity you're connected with linked and Settings › Chat › Share Channel History
//! is on. Private and server messages and pokes never leave this computer.
//!
//! As in `settings_sync`, nothing here touches the network or the clock: each call takes the time
//! and returns what `main` should send. Tests feed in made-up answers.

use std::time::{Duration, Instant};

use flexspeak_api::{
    CHAT_LINE_BYTES, CHAT_SAVE_LINES, CHAT_SAVE_WITHIN_MS, ChatLine, ChatLines, ChatSaved,
    ChatServer, NewChatLine,
};

use crate::backend_api::{OFFLINE, Problem, problem};

/// How long a line waits before it is sent, so a burst of lines goes as one save.
pub const SAVE_DELAY: Duration = Duration::from_millis(1500);
/// How long you stay in a channel before what it kept is read, so hopping through channels
/// reads only the one you stop in.
pub const READ_DELAY: Duration = Duration::from_secs(1);
/// How soon a request that didn't reach the backend, or that it couldn't answer, is tried again.
pub const RETRY: Duration = Duration::from_secs(30);
/// How soon a read refused because the server didn't list you in the channel is tried again,
/// once: it can list you there a moment after you joined.
pub const ABSENT_RETRY: Duration = Duration::from_secs(3);
/// How soon the backend is asked again which server it keeps, after it named none.
pub const ASK_AGAIN: Duration = Duration::from_secs(10 * 60);
/// How long what the backend said holds before it is asked again: it may have started or
/// stopped taking files since, as a backend update does.
pub const RECHECK: Duration = Duration::from_secs(10 * 60);
/// How many times a read that failed for a passing reason is tried again.
const READ_TRIES: u8 = 3;
/// A line not sent by then is let go: the backend keeps none seen longer ago than
/// [`CHAT_SAVE_WITHIN_MS`], and this leaves a minute for the trip.
const SEND_WITHIN: Duration = Duration::from_millis(CHAT_SAVE_WITHIN_MS as u64 - 60_000);
/// The most lines waiting to be sent for one connection; the oldest go first.
const WAITING: usize = 200;
/// The longest writer's name or uid the backend takes, in characters.
const FIELD_CHARS: usize = 64;

/// A failure that may pass: the backend wasn't reached, was busy, or couldn't ask the
/// TeamSpeak server just then.
fn passing(problem: &Problem) -> bool {
    matches!(
        problem.error.as_str(),
        OFFLINE | problem::SERVER | problem::UNAVAILABLE | problem::SLOW_DOWN
    )
}

/// Which TeamSpeak server the backend keeps channel history for, and whether it takes files:
/// asked after signing in, again later if it named none or couldn't be asked, and every
/// [`RECHECK`] while known.
#[derive(Debug, Default)]
pub struct Server {
    /// Moves on with every sign-in and sign-out, so an answer from before is dropped.
    generation: u64,
    state: Lookup,
    /// What it last named, and whether that takes files, as logged: it is asked again and
    /// again, and mostly says the same.
    logged: Option<Option<(String, bool)>>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum Lookup {
    #[default]
    Unknown,
    Asking,
    /// The backend keeps the channels of the server with this uid, as its WebQuery writes it
    /// (the way TeamSpeak 6 writes uids, or 3), and takes files sent there if `files`. Asked
    /// again from `until`.
    Known {
        uid: String,
        files: bool,
        until: Instant,
    },
    /// Known, and being asked again: what was known holds meanwhile.
    Rechecking {
        uid: String,
        files: bool,
    },
    /// It named none, or couldn't be asked: ask again from then.
    Again(Instant),
}

impl Server {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The uid of the server whose channels the backend keeps, once it has named one.
    pub fn uid(&self) -> Option<&str> {
        match &self.state {
            Lookup::Known { uid, .. } | Lookup::Rechecking { uid, .. } => Some(uid),
            _ => None,
        }
    }

    /// Whether the backend takes files sent in that server's chat.
    pub fn files(&self) -> bool {
        matches!(
            self.state,
            Lookup::Known { files: true, .. } | Lookup::Rechecking { files: true, .. }
        )
    }

    /// The backend turned a file away as taking none: no more are offered until it is asked
    /// again.
    pub fn no_files(&mut self) {
        if let Lookup::Known { files, .. } | Lookup::Rechecking { files, .. } = &mut self.state {
            *files = false;
        }
    }

    /// Forgets what the backend said, as signing in or out does.
    pub fn reset(&mut self) {
        self.generation += 1;
        self.state = Lookup::Unknown;
        self.logged = None;
    }

    /// Whether to ask the backend now. `wanted` when the answer matters: signed in, sharing
    /// switched on and connected to a server.
    pub fn due(&mut self, wanted: bool, now: Instant) -> bool {
        let due = wanted
            && match self.state {
                Lookup::Unknown => true,
                Lookup::Again(at) => now >= at,
                Lookup::Known { until, .. } => now >= until,
                Lookup::Asking | Lookup::Rechecking { .. } => false,
            };
        if due {
            self.state = match std::mem::take(&mut self.state) {
                Lookup::Known { uid, files, .. } => Lookup::Rechecking { uid, files },
                _ => Lookup::Asking,
            };
        }
        due
    }

    /// The backend answered the request sent in `generation`: the server it keeps, `None` for
    /// none. True when it said the session has ended.
    pub fn answer(
        &mut self,
        generation: u64,
        answer: Result<Option<ChatServer>, Problem>,
        now: Instant,
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        self.log(&answer);
        let held = match &self.state {
            Lookup::Rechecking { uid, files } => Some((uid.clone(), *files)),
            _ => None,
        };
        let (state, ended) = match answer {
            Ok(Some(server)) if !server.uid.trim().is_empty() => (
                Lookup::Known {
                    uid: server.uid.trim().to_owned(),
                    files: server.files,
                    until: now + RECHECK,
                },
                false,
            ),
            Ok(_) => (Lookup::Again(now + ASK_AGAIN), false),
            Err(problem) if problem.error == problem::SIGNED_OUT => (Lookup::Unknown, true),
            // A recheck that failed keeps what was known, and asks again later.
            Err(problem) => {
                let wait = if passing(&problem) { RETRY } else { ASK_AGAIN };
                match held {
                    Some((uid, files)) => (
                        Lookup::Known {
                            uid,
                            files,
                            until: now + wait,
                        },
                        false,
                    ),
                    None => (Lookup::Again(now + wait), false),
                }
            }
        };
        self.state = state;
        ended
    }

    fn log(&mut self, answer: &Result<Option<ChatServer>, Problem>) {
        let named = match answer {
            Ok(server) => server
                .as_ref()
                .map(|server| (server.uid.clone(), server.files)),
            Err(problem) => {
                tracing::debug!(
                    "The backend didn't say whose channel history it keeps: {}",
                    problem.error
                );
                return;
            }
        };
        if self.logged.as_ref() == Some(&named) {
            return;
        }
        match &named {
            Some((_, files)) => tracing::info!(
                files,
                "The backend keeps channel history for one TeamSpeak server"
            ),
            None => tracing::info!("The backend keeps no channel history"),
        }
        self.logged = Some(named);
    }
}

/// One connection's sharing: the lines waiting to be sent, and the channel to read.
#[derive(Debug, Default)]
pub struct Share {
    /// Sharing was on at the last look.
    on: bool,
    /// Moves on whenever sharing stops, so answers to requests from before are dropped.
    generation: u64,
    /// The channel to read once its time comes.
    read: Option<Read>,
    /// A read on its way.
    reading: Option<Read>,
    /// Lines seen and not sent yet, oldest first.
    waiting: Vec<Line>,
    /// When the waiting lines go.
    send_at: Option<Instant>,
    /// After a save that failed for now, none goes before this, whatever else happens.
    retry_at: Option<Instant>,
    /// Lines on their way, in the order sent.
    sending: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Read {
    channel: u64,
    at: Instant,
    /// Tries made already, after the first.
    tries: u8,
    /// Tried again once already after the server didn't list you there.
    absent: bool,
}

impl Read {
    fn new(channel: u64, at: Instant) -> Self {
        Self {
            channel,
            at,
            tries: 0,
            absent: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    channel: u64,
    key: u128,
    seen: Instant,
    uid: String,
    name: String,
    text: String,
}

impl Line {
    fn sent(&self, now: Instant) -> NewChatLine {
        NewChatLine {
            key: format!("{:032x}", self.key),
            ago_ms: u32::try_from(now.saturating_duration_since(self.seen).as_millis())
                .unwrap_or(u32::MAX),
            uid: self.uid.clone(),
            name: self.name.clone(),
            text: self.text.clone(),
        }
    }
}

/// Something for `main` to send, under the identity you're connected with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Read what the backend keeps of this channel.
    Read(u64),
    /// Keep these lines, said in this channel.
    Save {
        channel: u64,
        lines: Vec<NewChatLine>,
    },
}

/// What the backend answered.
#[derive(Debug, Clone)]
pub enum Answer {
    /// To reading this channel.
    Read(u64, Result<ChatLines, Problem>),
    /// To the save that was on its way.
    Saved(Result<ChatSaved, Problem>),
}

/// What an answer means for the conversation.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// What the backend keeps of this channel, oldest first, while you're still in it.
    pub read: Option<(u64, Vec<ChatLine>)>,
    /// The lines sent, by key: the number the backend keeps each under, or none if it didn't.
    pub kept: Vec<(u128, Option<i64>)>,
    /// The backend said the session has ended.
    pub signed_out: bool,
}

/// Whether the backend would take a line: it refuses the whole save for one that doesn't fit.
fn fits(uid: &str, name: &str, text: &str) -> bool {
    let field =
        |value: &str| value.chars().count() <= FIELD_CHARS && !value.chars().any(char::is_control);
    field(uid)
        && field(name)
        && !(uid.trim().is_empty() && name.trim().is_empty())
        && !text.trim().is_empty()
        && text.len() <= CHAT_LINE_BYTES
        && !text.contains('\0')
}

impl Share {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Sharing starts or stops in the channel you're in (`here`). Starting reads it after a
    /// moment; stopping lets go of whatever waits, and the answers on their way. True when
    /// that changed anything.
    pub fn set(&mut self, on: bool, here: u64, now: Instant) -> bool {
        if on == self.on {
            return false;
        }
        if on {
            self.on = true;
            self.read = Some(Read::new(here, now + READ_DELAY));
        } else {
            *self = Self {
                generation: self.generation + 1,
                ..Self::default()
            };
        }
        true
    }

    /// You're in another channel: what was said in the one you left goes at once, and the new
    /// one is read once you've stayed a moment.
    pub fn entered(&mut self, channel: u64, now: Instant) {
        if !self.on {
            return;
        }
        if !self.waiting.is_empty() {
            self.send_at = Some(self.retry_at.map_or(now, |at| at.max(now)));
        }
        self.read = Some(Read::new(channel, now + READ_DELAY));
    }

    /// A line said in `channel`, the one you're in: its writer's uid as the server shows it
    /// (empty if unknown), their name and the text as the server sent it. `key` is what its
    /// entry carries until the backend answers. False when it isn't sent: sharing is off, or
    /// the backend wouldn't take it.
    pub fn heard(
        &mut self,
        key: u128,
        channel: u64,
        uid: &str,
        name: &str,
        text: &str,
        now: Instant,
    ) -> bool {
        if !self.on || !fits(uid, name, text) {
            return false;
        }
        if self.waiting.len() >= WAITING {
            self.waiting.remove(0);
        }
        self.waiting.push(Line {
            channel,
            key,
            seen: now,
            uid: uid.to_owned(),
            name: name.to_owned(),
            text: text.to_owned(),
        });
        self.send_at.get_or_insert(now + SAVE_DELAY);
        true
    }

    /// What is due at `now`.
    pub fn tick(&mut self, now: Instant) -> Vec<Effect> {
        let mut due = Vec::new();
        if !self.on {
            return due;
        }
        self.waiting
            .retain(|line| now.saturating_duration_since(line.seen) < SEND_WITHIN);
        if self.reading.is_none()
            && let Some(read) = self.read.filter(|read| now >= read.at)
        {
            self.read = None;
            self.reading = Some(read);
            due.push(Effect::Read(read.channel));
        }
        if self.waiting.is_empty() {
            self.send_at = None;
        } else if self.sending.is_empty() && self.send_at.is_some_and(|at| now >= at) {
            // One channel's lines at a time, oldest first.
            let channel = self.waiting[0].channel;
            let (mut batch, mut rest) = (Vec::new(), Vec::new());
            for line in self.waiting.drain(..) {
                if line.channel == channel && batch.len() < CHAT_SAVE_LINES {
                    batch.push(line);
                } else {
                    rest.push(line);
                }
            }
            self.waiting = rest;
            // The rest go as soon as this save is answered.
            self.send_at = (!self.waiting.is_empty()).then_some(now);
            due.push(Effect::Save {
                channel,
                lines: batch.iter().map(|line| line.sent(now)).collect(),
            });
            self.sending = batch;
        }
        due
    }

    /// The backend answered a request sent in `generation`; `here` is the channel you're in now.
    pub fn answer(&mut self, generation: u64, answer: Answer, here: u64, now: Instant) -> Outcome {
        let mut outcome = Outcome::default();
        if generation != self.generation || !self.on {
            return outcome;
        }
        match answer {
            Answer::Read(channel, result) => {
                let Some(read) = self.reading.take_if(|read| read.channel == channel) else {
                    return outcome;
                };
                match result {
                    Ok(lines) if channel == here => outcome.read = Some((channel, lines.lines)),
                    Ok(_) => {}
                    Err(problem) => {
                        outcome.signed_out = problem.error == problem::SIGNED_OUT;
                        // Tried again while you stay, unless another channel is to be read.
                        let again = if problem.error == problem::ABSENT && !read.absent {
                            Some(Read {
                                at: now + ABSENT_RETRY,
                                absent: true,
                                ..read
                            })
                        } else if passing(&problem) && read.tries < READ_TRIES {
                            Some(Read {
                                at: now + RETRY,
                                tries: read.tries + 1,
                                ..read
                            })
                        } else {
                            None
                        };
                        if channel == here && self.read.is_none() {
                            self.read = again;
                        }
                    }
                }
            }
            Answer::Saved(result) => {
                let sent = std::mem::take(&mut self.sending);
                match result {
                    Ok(saved) => {
                        let mut ids = saved.ids.into_iter();
                        outcome.kept = sent
                            .iter()
                            .map(|line| (line.key, ids.next().flatten()))
                            .collect();
                    }
                    Err(problem) if passing(&problem) => {
                        // Tried again ahead of what came since; lines too old by then go.
                        let mut lines = sent;
                        lines.append(&mut self.waiting);
                        self.waiting = lines;
                        self.retry_at = Some(now + RETRY);
                        self.send_at = self.retry_at;
                    }
                    Err(problem) => {
                        outcome.signed_out = problem.error == problem::SIGNED_OUT;
                        outcome.kept = sent.iter().map(|line| (line.key, None)).collect();
                    }
                }
            }
        }
        outcome
    }
}

/// A key no other line from this computer will carry: the backend matches a line sent again
/// by it, for an hour.
pub fn key() -> u128 {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        // No randomness: the time to the nanosecond and a count, still unique on this computer.
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos() as u64);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        return (u128::from(nanos) << 64) | u128::from(count);
    }
    u128::from_le_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(error: &str) -> Problem {
        Problem {
            error: error.into(),
            message: String::new(),
            tries_left: None,
        }
    }

    fn line(id: i64, text: &str) -> ChatLine {
        ChatLine {
            id,
            at: 1_000 * id,
            uid: "uid".into(),
            name: "Ada".into(),
            text: text.into(),
        }
    }

    /// Sharing on in channel 5, its first read sent and answered with nothing.
    fn sharing(now: Instant) -> Share {
        let mut share = Share::default();
        assert!(share.set(true, 5, now));
        assert_eq!(share.tick(now), [], "the read waits a moment");
        assert_eq!(share.tick(now + READ_DELAY), [Effect::Read(5)]);
        let generation = share.generation();
        share.answer(
            generation,
            Answer::Read(5, Ok(ChatLines { lines: vec![] })),
            5,
            now,
        );
        share
    }

    fn saved(effects: &[Effect]) -> Vec<(u64, Vec<String>)> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Save { channel, lines } => Some((
                    *channel,
                    lines.iter().map(|line| line.text.clone()).collect(),
                )),
                Effect::Read(_) => None,
            })
            .collect()
    }

    #[test]
    fn the_server_is_asked_once_and_again_only_after_a_failure() {
        let now = Instant::now();
        let mut server = Server::default();
        assert!(!server.due(false, now), "nothing to ask for");
        assert!(server.due(true, now));
        assert!(!server.due(true, now), "already asking");
        let generation = server.generation();
        assert!(!server.answer(generation, Err(problem(OFFLINE)), now));
        assert!(!server.due(true, now + RETRY - Duration::from_secs(1)));
        assert!(server.due(true, now + RETRY));
        assert!(!server.answer(generation, Ok(None), now));
        assert!(!server.due(true, now + ASK_AGAIN - Duration::from_secs(1)));
        assert!(server.due(true, now + ASK_AGAIN));
        let uid = ChatServer {
            uid: "abc=".into(),
            files: true,
        };
        assert!(!server.answer(generation, Ok(Some(uid.clone())), now));
        assert_eq!(server.uid(), Some("abc="));
        assert!(server.files());
        assert!(
            !server.due(true, now + RECHECK - Duration::from_secs(1)),
            "known"
        );

        // Asked again while known: what was known holds, and a failed recheck keeps it.
        assert!(server.due(true, now + RECHECK));
        assert!(!server.due(true, now + RECHECK), "already asking");
        assert_eq!(server.uid(), Some("abc="));
        assert!(server.files());
        assert!(!server.answer(generation, Err(problem(OFFLINE)), now + RECHECK));
        assert_eq!(server.uid(), Some("abc="));
        assert!(server.due(true, now + RECHECK + RETRY));
        // It stopped taking files, as a backend update can.
        let without = ChatServer {
            uid: "abc=".into(),
            files: false,
        };
        assert!(!server.answer(generation, Ok(Some(without)), now + RECHECK + RETRY));
        assert_eq!(server.uid(), Some("abc="));
        assert!(!server.files());
        // And started again; a file turned away as taken nowhere ends it until the next ask.
        assert!(server.due(true, now + RECHECK * 2 + RETRY));
        assert!(!server.answer(generation, Ok(Some(uid.clone())), now));
        assert!(server.files());
        server.no_files();
        assert!(!server.files());
        assert_eq!(server.uid(), Some("abc="));

        // Signing out forgets it, and an answer from before is dropped.
        server.reset();
        assert_eq!(server.uid(), None);
        assert!(!server.files());
        assert!(!server.answer(generation, Ok(Some(uid)), now));
        assert_eq!(server.uid(), None);
        assert!(server.due(true, now));
        assert!(server.answer(server.generation(), Err(problem(problem::SIGNED_OUT)), now));
    }

    #[test]
    fn lines_go_together_after_a_moment_and_come_back_with_their_numbers() {
        let now = Instant::now();
        let mut share = sharing(now);
        assert!(share.heard(1, 5, "uid-a", "Ada", "hello", now));
        assert!(share.heard(2, 5, "", "Bob", "hi", now + Duration::from_millis(500)));
        assert_eq!(
            share.tick(now + Duration::from_secs(1)),
            [],
            "waits for more"
        );
        let effects = share.tick(now + SAVE_DELAY);
        let [Effect::Save { channel: 5, lines }] = effects.as_slice() else {
            panic!("one save: {effects:?}");
        };
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].key, format!("{:032x}", 1));
        assert_eq!((lines[0].ago_ms, lines[1].ago_ms), (1500, 1000));
        assert_eq!((lines[1].uid.as_str(), lines[1].name.as_str()), ("", "Bob"));
        assert_eq!(share.tick(now + SAVE_DELAY * 2), [], "one save at a time");

        let generation = share.generation();
        let outcome = share.answer(
            generation,
            Answer::Saved(Ok(ChatSaved {
                ids: vec![Some(7), None],
            })),
            5,
            now,
        );
        assert_eq!(outcome.kept, [(1, Some(7)), (2, None)]);
        assert_eq!(share.tick(now + SAVE_DELAY * 3), []);
    }

    #[test]
    fn a_line_the_backend_would_refuse_never_goes() {
        let now = Instant::now();
        let mut share = sharing(now);
        let long = "x".repeat(CHAT_LINE_BYTES + 1);
        assert!(!share.heard(1, 5, "uid", "Ada", &long, now));
        assert!(!share.heard(2, 5, "uid", "Ada", "  \n", now));
        assert!(!share.heard(3, 5, "uid", "Ada", "a\0b", now));
        assert!(
            !share.heard(4, 5, "", " ", "hi", now),
            "nobody to keep it under"
        );
        assert!(!share.heard(5, 5, &"u".repeat(65), "Ada", "hi", now));
        assert!(!share.heard(6, 5, "uid", "Ada\u{7}", "hi", now));
        assert!(share.heard(7, 5, "uid", "Ada", &"x".repeat(CHAT_LINE_BYTES), now));
        assert_eq!(saved(&share.tick(now + SAVE_DELAY)).len(), 1);
    }

    #[test]
    fn nothing_is_sent_or_read_while_sharing_is_off() {
        let now = Instant::now();
        let mut share = Share::default();
        assert!(!share.heard(1, 5, "uid", "Ada", "hello", now));
        share.entered(6, now);
        assert_eq!(share.tick(now + RETRY), []);

        // Stopping drops what waits, and the answers to what was on its way.
        let mut share = sharing(now);
        assert!(share.heard(1, 5, "uid", "Ada", "hello", now));
        assert_eq!(saved(&share.tick(now + SAVE_DELAY)).len(), 1);
        assert!(share.heard(2, 5, "uid", "Ada", "again", now));
        let generation = share.generation();
        assert!(share.set(false, 5, now));
        assert!(!share.set(false, 5, now));
        let outcome = share.answer(
            generation,
            Answer::Saved(Ok(ChatSaved { ids: vec![Some(1)] })),
            5,
            now,
        );
        assert_eq!(outcome, Outcome::default());
        assert_eq!(share.tick(now + RETRY), []);
    }

    #[test]
    fn leaving_a_channel_sends_its_lines_at_once_and_reads_the_next() {
        let now = Instant::now();
        let mut share = sharing(now);
        assert!(share.heard(1, 5, "uid", "Ada", "bye", now));
        share.entered(6, now);
        assert_eq!(saved(&share.tick(now)), [(5, vec!["bye".to_owned()])]);
        assert!(share.heard(2, 6, "uid", "Ada", "hi", now));
        let generation = share.generation();
        share.answer(
            generation,
            Answer::Saved(Ok(ChatSaved { ids: vec![Some(1)] })),
            6,
            now,
        );
        let effects = share.tick(now + SAVE_DELAY);
        assert_eq!(effects[0], Effect::Read(6));
        assert_eq!(saved(&effects), [(6, vec!["hi".to_owned()])]);
    }

    #[test]
    fn hopping_through_channels_reads_only_where_you_stay() {
        let now = Instant::now();
        let mut share = sharing(now);
        share.entered(6, now);
        share.entered(7, now + Duration::from_millis(500));
        assert_eq!(share.tick(now + READ_DELAY), []);
        assert_eq!(
            share.tick(now + Duration::from_millis(500) + READ_DELAY),
            [Effect::Read(7)]
        );
    }

    #[test]
    fn a_read_for_a_channel_you_left_is_dropped() {
        let now = Instant::now();
        let mut share = sharing(now);
        share.entered(6, now);
        assert_eq!(share.tick(now + READ_DELAY), [Effect::Read(6)]);
        share.entered(7, now + READ_DELAY);
        let generation = share.generation();
        let outcome = share.answer(
            generation,
            Answer::Read(
                6,
                Ok(ChatLines {
                    lines: vec![line(1, "old")],
                }),
            ),
            7,
            now,
        );
        assert_eq!(outcome.read, None);
        assert_eq!(
            share.tick(now + READ_DELAY * 2),
            [Effect::Read(7)],
            "the channel you're in is read next"
        );
        let outcome = share.answer(
            generation,
            Answer::Read(
                7,
                Ok(ChatLines {
                    lines: vec![line(2, "here")],
                }),
            ),
            7,
            now,
        );
        assert_eq!(outcome.read, Some((7, vec![line(2, "here")])));
    }

    #[test]
    fn a_read_refused_as_absent_is_tried_once_more_and_failures_a_few_times() {
        let now = Instant::now();
        let mut share = sharing(now);
        share.entered(6, now);
        assert_eq!(share.tick(now + READ_DELAY), [Effect::Read(6)]);
        let generation = share.generation();
        let absent = || Answer::Read(6, Err(problem(problem::ABSENT)));
        share.answer(generation, absent(), 6, now);
        assert_eq!(share.tick(now + ABSENT_RETRY), [Effect::Read(6)]);
        share.answer(generation, absent(), 6, now);
        assert_eq!(share.tick(now + RETRY * 10), [], "absent twice: given up");

        share.entered(7, now);
        let mut at = now + READ_DELAY;
        for _ in 0..=READ_TRIES {
            assert_eq!(share.tick(at), [Effect::Read(7)]);
            share.answer(generation, Answer::Read(7, Err(problem(OFFLINE))), 7, at);
            at += RETRY;
        }
        assert_eq!(share.tick(at + RETRY), [], "tried {READ_TRIES} more times");
    }

    #[test]
    fn a_save_that_failed_for_now_goes_again_and_too_old_lines_are_let_go() {
        let now = Instant::now();
        let mut share = sharing(now);
        assert!(share.heard(1, 5, "uid", "Ada", "one", now));
        assert_eq!(saved(&share.tick(now + SAVE_DELAY)).len(), 1);
        assert!(share.heard(2, 5, "uid", "Ada", "two", now + SAVE_DELAY));
        let generation = share.generation();
        let outcome = share.answer(
            generation,
            Answer::Saved(Err(problem(problem::UNAVAILABLE))),
            5,
            now + SAVE_DELAY,
        );
        assert_eq!(outcome.kept, []);
        assert_eq!(share.tick(now + SAVE_DELAY * 2), [], "waits to try again");
        // Coming into another channel sends what waits at once, but not before the wait is over.
        share.entered(6, now + SAVE_DELAY * 2);
        assert!(saved(&share.tick(now + SAVE_DELAY * 2 + READ_DELAY)).is_empty());
        assert_eq!(
            saved(&share.tick(now + SAVE_DELAY + RETRY)),
            [(5, vec!["one".to_owned(), "two".to_owned()])]
        );
        share.answer(
            generation,
            Answer::Saved(Err(problem(OFFLINE))),
            5,
            now + SAVE_DELAY + RETRY,
        );
        assert_eq!(
            share.tick(now + SAVE_DELAY + SEND_WITHIN),
            [],
            "too old to keep"
        );
    }

    #[test]
    fn a_refused_save_is_dropped_and_its_lines_kept_nowhere() {
        let now = Instant::now();
        let mut share = sharing(now);
        assert!(share.heard(1, 5, "uid", "Ada", "one", now));
        assert_eq!(saved(&share.tick(now + SAVE_DELAY)).len(), 1);
        let generation = share.generation();
        let outcome = share.answer(
            generation,
            Answer::Saved(Err(problem(problem::ABSENT))),
            5,
            now,
        );
        assert_eq!(outcome.kept, [(1, None)]);
        assert!(!outcome.signed_out);
        assert_eq!(share.tick(now + RETRY * 2), []);

        assert!(share.heard(2, 5, "uid", "Ada", "two", now));
        assert_eq!(saved(&share.tick(now + SAVE_DELAY)).len(), 1);
        let outcome = share.answer(
            generation,
            Answer::Saved(Err(problem(problem::SIGNED_OUT))),
            5,
            now,
        );
        assert!(outcome.signed_out);
    }

    #[test]
    fn a_save_carries_one_channel_and_at_most_its_share_of_lines() {
        let now = Instant::now();
        let mut share = sharing(now);
        for key in 0..CHAT_SAVE_LINES as u128 + 5 {
            assert!(share.heard(key, 5, "uid", "Ada", "x", now));
        }
        assert!(share.heard(999, 6, "uid", "Ada", "elsewhere", now));
        let effects = share.tick(now + SAVE_DELAY);
        let [Effect::Save { channel: 5, lines }] = effects.as_slice() else {
            panic!("one save: {effects:?}");
        };
        assert_eq!(lines.len(), CHAT_SAVE_LINES);
        let generation = share.generation();
        share.answer(
            generation,
            Answer::Saved(Ok(ChatSaved { ids: vec![] })),
            5,
            now,
        );
        let effects = share.tick(now + SAVE_DELAY);
        let [Effect::Save { channel: 5, lines }] = effects.as_slice() else {
            panic!("the rest of channel 5: {effects:?}");
        };
        assert_eq!(lines.len(), 5);
        share.answer(
            generation,
            Answer::Saved(Ok(ChatSaved { ids: vec![] })),
            5,
            now,
        );
        assert_eq!(
            saved(&share.tick(now + SAVE_DELAY)),
            [(6, vec!["elsewhere".to_owned()])]
        );
    }

    #[test]
    fn keys_differ() {
        assert_ne!(key(), key());
    }
}
