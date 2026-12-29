//! Text chat on one server: channel, server and private messages, and pokes, as one history.
//!
//! TeamSpeak sends text to one of three places. Both layouts read the same history: Tabs shows
//! one conversation at a time, One Feed shows them all under the places they were said in.
//! A TeamSpeak server keeps no history: `chat_store` keeps it on this computer, and on the
//! server the backend names, `chat_share` brings back what was said in a channel before you
//! came in.

#[path = "chat/arriving.rs"]
mod arriving;
#[path = "chat/conversations.rs"]
mod conversations;
#[path = "chat/demo.rs"]
mod demo;
#[path = "chat/records.rs"]
mod records;
#[path = "chat/sending.rs"]
mod sending;
#[path = "chat/text.rs"]
mod text;

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};

pub use demo::demo;
pub use records::{Kept, KeptLine, Loaded, Stored};
pub(crate) use text::unescape;
pub use text::{address, fitting, links, mentions, outgoing, plain, plain_up_to, untabbed};

/// Lines held per server while the app runs; the oldest go first. The history on disk keeps
/// more (`chat_store`).
pub const LIMIT: usize = 2000;

/// The longest message a TeamSpeak server takes, in bytes.
pub const MAX_BYTES: usize = 1024;

/// How long a sent message waits for the server to send it back before it is shown anyway.
/// TeamSpeak servers return your own lines, and those are what the history shows; this only
/// covers one that doesn't.
const ECHO_WAIT: Duration = Duration::from_secs(2);

/// A late copy of a line already shown that way is recognised for this long.
const ECHO_LATE: Duration = Duration::from_secs(60);

/// Longer incoming text is cut here.
const MAX_RECEIVED: usize = 4096;

/// The most lines one read of the backend's channel history brings in: as many as a
/// conversation brings back from disk, so a long channel doesn't push the others out.
const MERGED: usize = 200;

/// How far apart, in seconds, a line read from the backend and one seen said here may be and
/// still be the same line: the backend dates lines by its own clock, this computer by its own.
const SAME_LINE_SECONDS: i64 = 120;

/// How the chat lays conversations out (Settings › Chat).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// One tab per conversation.
    #[default]
    Tabs,
    /// Everything in one stream.
    Feed,
}

/// How Tabs fits many conversations into its bar (Settings › Chat).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TabBar {
    /// Every conversation is a tab; the bar scrolls sideways.
    #[default]
    Scroll,
    /// One tab per kind: channels, the server, people. Pointing at one lists its conversations.
    Grouped,
}

impl Layout {
    pub const ALL: [Self; 2] = [Self::Tabs, Self::Feed];

    pub fn title(self) -> &'static str {
        match self {
            Self::Tabs => "Tabs",
            Self::Feed => "One Feed",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Tabs => "A tab for each conversation.",
            Self::Feed => "Everything together, grouped by where it was sent.",
        }
    }
}

/// How text chat shows, and what happens while it is folded away (Settings > Chat).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub layout: Layout,
    /// The chat is folded away, leaving its button on the stage's corner.
    pub hidden: bool,
    /// A new message shows for a moment while the chat is folded away.
    pub popups: bool,
    /// Only private messages pop up; channel and server ones just light the dot.
    pub popups_private_only: bool,
    /// The chat hid itself while a stream was watched, in the versions where it stood beside the
    /// stage. It never takes room from a stream now; kept so older files still load.
    pub hide_while_watching: bool,
    /// How Tabs fits many conversations into its bar.
    pub tab_bar: TabBar,
    /// Messages and pokes are kept in `chat.db` beside this file and come back after a restart.
    pub history: bool,
    /// On the TeamSpeak server your account's backend keeps channel history for, what is said
    /// in your channel is sent there, and what was said before you came is read back
    /// (`chat_share`).
    pub shared_history: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            layout: Layout::Tabs,
            hidden: true,
            popups: true,
            popups_private_only: false,
            hide_while_watching: false,
            tab_bar: TabBar::Scroll,
            history: true,
            shared_history: true,
        }
    }
}

impl Settings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Where a message goes. A private one is keyed by the other person's identity, so the
/// conversation survives them reconnecting under a new client number.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum Scope {
    /// The channel you are in, wherever that is.
    #[default]
    Channel,
    Server,
    Private(String),
    /// What was said in a channel you have since left, by its number. To read, not to write to.
    Past(u64),
}

impl Scope {
    pub fn is_private(&self) -> bool {
        matches!(self, Self::Private(_))
    }

    pub fn is_channel(&self) -> bool {
        matches!(self, Self::Channel | Self::Past(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Message,
    /// A poke, kept as history: drawn faded, never a chat line.
    Poke,
    /// The server's own words when you connect: its welcome message, or its host message. A
    /// line of the server's conversation, never saved and never unread.
    Notice,
    /// A message of yours the server turned away while something else was in the box. It stays
    /// in its conversation as it was typed, until you send it again or take it out.
    Unsent,
}

/// What One Feed is narrowed to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum Filter {
    #[default]
    All,
    /// Every channel, the ones you left included.
    Channel,
    Server,
    /// Every private conversation.
    Private,
    /// One conversation: the channel you are in, one you left, or one person.
    Only(Scope),
}

impl Filter {
    pub const ALL: [Self; 4] = [Self::All, Self::Channel, Self::Server, Self::Private];

    /// Whether a conversation's lines pass. `Scope::Channel` is the channel you are in, so a
    /// feed narrowed to one you left shows nothing that arrives.
    pub fn shows(&self, scope: &Scope) -> bool {
        match self {
            Self::All => true,
            Self::Channel => scope.is_channel(),
            Self::Server => *scope == Scope::Server,
            Self::Private => scope.is_private(),
            Self::Only(only) => only == scope,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Entry {
    pub id: u64,
    pub scope: Scope,
    pub kind: Kind,
    /// You wrote it, or you sent the poke.
    pub own: bool,
    /// Who wrote it.
    pub from: String,
    /// Who wrote it, by the key their private conversation is filed under
    /// (`client::chat_key`): how a line finds its writer whatever they are called now, and
    /// never someone else who goes by the same name. Empty when it isn't known.
    pub who: String,
    /// A channel message: the channel's name then. A private one: the other person's name.
    pub place: String,
    /// The channel a channel message was said in; 0 for the others.
    pub room: u64,
    pub text: String,
    /// Local time, as `21:04`.
    pub time: String,
    /// The local day it was said on, for the lines between days.
    pub day: NaiveDate,
    /// Seconds since 1970, UTC.
    pub at: i64,
    /// Someone else's channel or server line that names you (`mentions`).
    pub mention: bool,
    /// A channel line's place in the channel history the backend keeps.
    pub kept: Kept,
}

impl Entry {
    /// Whom the line can be answered to, by the key their private conversation is filed under:
    /// its writer, or for a poke whoever is at the other end of it. Never by name, which someone
    /// else can take once its owner leaves. None for your own lines, the server's, and lines
    /// kept before writers were.
    pub fn other(&self) -> Option<&str> {
        let key = match (self.kind, &self.scope) {
            (Kind::Poke, Scope::Private(key)) => key,
            _ if self.own || self.kind == Kind::Notice => return None,
            (_, Scope::Private(key)) => key,
            _ => &self.who,
        };
        (!key.is_empty()).then_some(key.as_str())
    }

    /// What [`Entry::other`] was called then.
    pub fn other_name(&self) -> &str {
        match self.kind {
            Kind::Poke => &self.place,
            _ => &self.from,
        }
    }
}

/// A message as the connection reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    pub scope: Scope,
    pub own: bool,
    /// The writer's client id on the server, for their row in the channel tree.
    pub sender: u16,
    /// What the writer's private conversation is filed under (`client::chat_key`), however
    /// they are called.
    pub who: String,
    /// The writer's uid as the server wrote it (base64); empty when it didn't say.
    pub uid: String,
    /// The channel you were in when it came, as the connection knew it: the tree on screen can
    /// be a step behind. 0 when it couldn't tell.
    pub channel: u64,
    pub from: String,
    /// The other person's name, for a private message.
    pub peer: String,
    pub text: String,
}

/// Someone you have a private conversation with.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Peer {
    pub key: String,
    pub name: String,
}

/// A channel something was said in while you were there.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Room {
    pub id: u64,
    pub name: String,
}

/// What the chat asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Draft(String),
    Send,
    /// Up in the empty message box: your latest message to this conversation comes back, to
    /// send again or correct. TeamSpeak can't edit a message once it is sent.
    Recall,
    /// Shows a conversation (Tabs) and points the message box at it.
    Target(Scope),
    Filter(Filter),
    /// Starts or shows the private conversation with a client.
    Message(u16),
    /// Starts or shows the private conversation with whoever a line is from, by its id. With
    /// someone who has left it shows what was said, if there is such a conversation.
    MessageFrom(u64),
    /// Sends a line the server turned away once more, by its id.
    Retry(u64),
    /// Takes a line the server turned away out of the conversation, by its id.
    Discard(u64),
    /// Forgets a private conversation's tab; its lines come back if it is opened again.
    ClosePeer(String),
    /// Forgets a left channel's tab.
    ClosePast(u64),
    /// Shows a private conversation: one with something unread, else the latest.
    People,
    /// Tabs: shows every conversation together, as the feed does.
    Everything,
    /// Chooses who gets what is in the message box: its words go along.
    SendTo(Scope),
    /// Points the message box back at your channel. What was being written waits with whom it
    /// was for.
    BackToChannel,
    /// One Feed: narrows the stream to one conversation.
    Narrow(Scope),
    /// Forgets every server's saved conversations. A dialog asks first.
    ClearHistory,
    /// Folds the chat, or opens it again.
    Toggle,
    /// Opens the chat on this conversation with the message box ready, wherever the app is.
    Open(Scope),
    DismissToast,
    /// Opens the search over the chat's lines, or puts it away.
    Search(bool),
    /// What is searched for.
    Query(String),
    /// Draws more of the lines from before the oldest one shown.
    Earlier,
    /// Leaves the search and shows a line it found where it was said, by its id.
    Show(u64),
    Layout(Layout),
    Options(Settings),
}

#[derive(Debug, Default)]
pub struct Chat {
    entries: VecDeque<Entry>,
    next: u64,
    /// Bumped whenever the lines change, so views can skip rebuilding them.
    pub version: u64,
    /// People with a private conversation, oldest first.
    pub peers: Vec<Peer>,
    /// The channel you are in.
    pub here: u64,
    /// What it is called.
    here_name: String,
    /// Channels with lines in the history, oldest first, the current one among them.
    rooms: Vec<Room>,
    /// Where the message box sends, and in Tabs the conversation shown.
    pub target: Scope,
    pub filter: Filter,
    /// Tabs is on its All tab: every conversation together, tagged as the feed tags them.
    pub everything: bool,
    /// The search field stands in for the column's bar.
    pub searching: bool,
    /// What is searched for, as typed.
    pub query: String,
    /// What the last search that led to a line was for, offered again by the next one.
    pub last_query: String,
    /// How far reading the saved lines from before the ones brought back has come, for the
    /// search.
    older: Older,
    /// Lines the search brought in beyond `LIMIT`.
    extra: usize,
    /// The lowest number a line brought back has: those the search brings in go below it.
    lowest: u64,
    /// Lines asked for beyond the newest ones the column draws at first.
    pub earlier: usize,
    /// What the message box holds, for `target`.
    pub draft: String,
    /// The last paste didn't fit and was cut at `MAX_BYTES`; cleared by the next edit.
    pub draft_cut: bool,
    /// Files waiting in the message box to go with the next message, by their id among the
    /// session's staged files. Nothing of them leaves this computer until it is sent; they
    /// go where the box points then, and wait with the text when Tabs moves away.
    pub attached: Vec<u64>,
    /// What was being written to other conversations when Tabs moved away from them, so a
    /// tab gets its own text and files back and neither follows you to another.
    parked: Vec<Parked>,
    /// What the box was given back of it for `target`. While the box still holds just that, it
    /// goes back there when the box is pointed elsewhere.
    returned: Option<Parked>,
    /// The channel the text waiting for your channel was begun in, once you have moved on from
    /// it: the box then says who gets it now.
    written_in: Option<u64>,
    /// Your own name on this server, for the lines that mention you.
    pub me: String,
    unread: Vec<Unread>,
    /// The first line that was new when what is on screen was last read.
    fresh: Option<u64>,
    /// Sent and not yet seen coming back, oldest first.
    sent: Vec<Sent>,
    /// Shown without waiting any longer; their late copies are dropped.
    assumed: Vec<Sent>,
    /// The number the last message handed to the connection was given.
    numbered: u64,
    /// Lines taken back after the history on disk had them, to take out of it too.
    forgotten: Vec<Entry>,
    /// Lines up to this one are in the history on disk, or came from it.
    saved: u64,
    /// The history on disk has been brought back, so a reconnect doesn't bring it twice.
    restored: bool,
    /// The channels with a tab as the history on disk last had them.
    tabs_saved: Vec<u64>,
    /// The server's welcome has been shown: a connection that drops and comes back doesn't
    /// show it again.
    welcomed: bool,
    /// The first line since you came into the channel you're in: what was said there from then
    /// on, you saw said.
    visit: u64,
    /// The client number each person last wrote or poked from on this connection, by the key
    /// their conversation is filed under: how someone the tree doesn't show is written back to.
    writers: HashMap<String, u16>,
    /// Everyone the channel tree has shown as a person on this connection, by that key.
    /// Someone it showed who isn't in it any more has left, and isn't written to by the number
    /// they had.
    seen: HashSet<String>,
    /// Those of them it shows now.
    there: HashSet<String>,
}

/// What waits unread in a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unread {
    scope: Scope,
    count: u32,
    /// The first line of it.
    first: u64,
}

/// Where the search stands with the lines saved before the ones brought back on connecting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Older {
    /// Not asked for, or nothing is saved.
    #[default]
    Left,
    /// Being read.
    Reading,
    /// All of them are here.
    Here,
    /// They couldn't be read.
    Failed,
}

/// What the message box held for a conversation it moved away from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Parked {
    scope: Scope,
    text: String,
    /// As [`Chat::attached`].
    files: Vec<u64>,
}

/// A message on its way to the server.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sent {
    /// The number it went to the connection with, which a refusal of it names.
    number: u64,
    /// The line it was shown as without waiting any longer.
    shown: Option<u64>,
    scope: Scope,
    /// As [`Entry::room`] and [`Entry::place`]: you may be in another channel by the time the
    /// server answers.
    room: u64,
    place: String,
    /// As the history would show it.
    text: String,
    /// As it was typed, to put back in the box if the server refuses it.
    draft: String,
    /// For the line of a file sent in chat, the file's id in the file list.
    file: Option<u64>,
    at: Instant,
}

impl Chat {
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &Entry> {
        self.entries.iter()
    }

    #[cfg(test)]
    fn is_empty_for_tests(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether anyone has written to the whole server, its own welcome aside.
    pub fn server_talk(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.scope == Scope::Server && entry.kind != Kind::Notice)
    }

    /// The lines a layout shows, oldest first.
    pub fn shown(&self, layout: Layout) -> Vec<&Entry> {
        self.entries
            .iter()
            .filter(|entry| {
                let one = match layout {
                    Layout::Tabs if self.everything => return true,
                    Layout::Tabs => &self.target,
                    Layout::Feed => match &self.filter {
                        Filter::Only(one) => one,
                        filter => return filter.shows(&entry.scope),
                    },
                };
                match one {
                    // The channel you're in; one you left has lines of its own.
                    Scope::Channel => entry.scope == Scope::Channel && entry.room == self.here,
                    Scope::Past(room) => entry.scope == Scope::Channel && entry.room == *room,
                    one => entry.scope == *one,
                }
            })
            .collect()
    }

    /// Whether the column shows what a search found instead of a conversation. An empty search
    /// field leaves the conversation in view.
    pub fn finding(&self) -> bool {
        self.searching && !self.query.trim().is_empty()
    }

    /// The lines that hold every word searched for, in what was said or who said it, from every
    /// conversation, oldest first.
    pub fn found(&self) -> Vec<&Entry> {
        let query = self.query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        self.entries
            .iter()
            .filter(|entry| {
                let (text, from) = (entry.text.to_lowercase(), entry.from.to_lowercase());
                words
                    .iter()
                    .all(|word| text.contains(word) || from.contains(word))
            })
            .collect()
    }

    /// Leaves the search, if one is open.
    pub fn end_search(&mut self) {
        self.searching = false;
        self.query.clear();
        self.earlier = 0;
    }

    /// The conversation a line belongs to now: a channel you have left since is history.
    pub fn conversation(&self, entry: &Entry) -> Scope {
        match &entry.scope {
            Scope::Channel if entry.room != self.here => Scope::Past(entry.room),
            scope => scope.clone(),
        }
    }

    /// Whether lines are drawn as the feed draws them: under the places they were said in.
    pub fn tagged(&self, layout: Layout) -> bool {
        layout == Layout::Feed || self.everything
    }

    /// Whether a layout has this conversation on screen while the column is showing.
    pub fn shows(&self, layout: Layout, scope: &Scope) -> bool {
        match layout {
            Layout::Tabs => self.everything || *scope == self.target,
            Layout::Feed => self.filter.shows(scope),
        }
    }
}

/// The local time now, as lines are stamped with it.
fn clock() -> String {
    Local::now().format("%H:%M").to_string()
}

/// The first letter of a name, for its round tile.
pub fn initial(name: &str) -> String {
    name.trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect())
}

#[cfg(test)]
#[path = "chat/tests.rs"]
mod tests;
