//! Text chat on one server: channel, server and private messages, and pokes, as one history.
//!
//! TeamSpeak sends text to one of three places. Both layouts read the same history: Tabs shows
//! one conversation at a time, One Feed shows them all under the places they were said in.
//! A TeamSpeak server keeps no history: `chat_store` keeps it on this computer, and on the
//! server the backend names, `chat_share` brings back what was said in a channel before you
//! came in.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};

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

/// Where a channel line stands with the channel history the backend keeps (`chat_share`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Kept {
    /// Not there, or not known to be.
    #[default]
    No,
    /// Sent to be kept under this key; the backend hasn't answered yet.
    Sending(u128),
    /// Kept there under this number.
    Yes(i64),
    /// Read from there: said before you came in. It isn't saved on this computer, which reads it
    /// again next time, and it was never unread.
    Read(i64),
}

impl Kept {
    /// Its number in the backend's history, once known.
    pub fn number(self) -> Option<i64> {
        match self {
            Self::Yes(number) | Self::Read(number) => Some(number),
            Self::No | Self::Sending(_) => None,
        }
    }
}

/// A line the backend kept, for [`Chat::merge_kept`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptLine {
    pub number: i64,
    /// When it was said, in Unix milliseconds by the backend's clock.
    pub at_ms: i64,
    /// You wrote it.
    pub own: bool,
    pub from: String,
    /// The writer's key, as [`Entry::who`]; empty when the backend didn't say.
    pub who: String,
    /// As the server sent it, BBCode and all.
    pub text: String,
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
    /// Points the message box somewhere without changing what is shown.
    SendTo(Scope),
    /// One Feed: narrows the stream to one conversation.
    Narrow(Scope),
    /// Forgets every server's saved conversations. Asked twice before it happens.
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

/// A line as it was stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub scope: Scope,
    pub kind: Kind,
    pub own: bool,
    pub from: String,
    /// As [`Entry::who`]; empty for lines kept before it was.
    pub who: String,
    pub place: String,
    /// The channel a channel line was said in; 0 for the others.
    pub room: u64,
    pub text: String,
    /// Seconds since 1970, UTC.
    pub at: i64,
}

/// What a server's history holds: its lines, oldest first, the conversations whose tab was
/// closed and has had nothing new since, and the channels whose tabs were open.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    pub lines: Vec<Stored>,
    pub closed: Vec<Scope>,
    /// The channels with a tab when the history was last written, the one you were in among
    /// them. Their lines get their tabs back; any other channel's wait in the history.
    pub tabs: Vec<u64>,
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
    /// Your own name on this server, for the lines that mention you.
    pub me: String,
    unread: Vec<(Scope, u32)>,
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

    /// You are in this channel now. Its earlier lines, if you were here before, are the
    /// channel tab's again.
    pub fn enter(&mut self, id: u64, name: &str) {
        if self.here_name != name && (self.here != id || !name.is_empty()) {
            self.here_name = name.to_owned();
        }
        if let Some(room) = self.rooms.iter_mut().find(|room| room.id == id)
            && room.name != name
            && !name.is_empty()
        {
            room.name = name.to_owned();
            self.version += 1;
        }
        if self.here == id {
            return;
        }
        let left = std::mem::replace(&mut self.here, id);
        self.visit = self.next;
        // What is unread stays with the channel it was said in: the one you left keeps its
        // count on its own tab, and one you come back to brings its count to the channel tab.
        for (scope, _) in &mut self.unread {
            if *scope == Scope::Channel {
                *scope = Scope::Past(left);
            } else if *scope == Scope::Past(id) {
                *scope = Scope::Channel;
            }
        }
        if self.target == Scope::Past(id) {
            self.park(&Scope::Channel);
            self.target = Scope::Channel;
        }
        if self.filter == Filter::Only(Scope::Past(id)) {
            self.filter = Filter::Only(Scope::Channel);
        }
        self.version += 1;
    }

    /// The connection dropped. Back in the same channel, you see what is said from then on, so
    /// what was said meanwhile goes between the two, by its time, rather than ahead of both.
    /// Client numbers start over on the new connection, so who wrote from which, and who the
    /// tree shows, is learnt again.
    pub fn rejoin(&mut self) {
        self.visit = self.next;
        self.writers.clear();
        self.seen.clear();
        self.there.clear();
    }

    /// `key` wrote or poked from client `client` on this connection. Whoever had that number
    /// before has left.
    pub fn wrote(&mut self, key: &str, client: u16) {
        if !key.is_empty() && client != 0 {
            self.writers.retain(|_, held| *held != client);
            self.writers.insert(key.to_owned(), client);
        }
    }

    /// Everyone the channel tree shows as a person now, by the key their conversation is filed
    /// under: written to there while it does, and not at all once they leave it. A conversation
    /// goes by the name they have now.
    pub fn present<'a>(&mut self, people: impl IntoIterator<Item = (String, &'a str)>) {
        let mut now = HashSet::new();
        for (key, name) in people {
            if self.peers.iter().any(|peer| peer.key == key) {
                self.remember(&key, name);
            }
            now.insert(key);
        }
        if now == self.there {
            return;
        }
        // It decides what pressing the names and tags on their lines does.
        let changed = |key: &str| now.contains(key) != self.there.contains(key);
        if self.entries.iter().any(|entry| match &entry.scope {
            Scope::Private(key) => changed(key),
            _ => changed(&entry.who),
        }) {
            self.version += 1;
        }
        self.seen.extend(now.iter().cloned());
        self.there = now;
    }

    /// The client a private message to `key` goes to while the tree doesn't show them: the one
    /// they last wrote from on this connection, as long as the tree hasn't shown them as a
    /// person (a server query client the server keeps out of it, or one Settings hides) and
    /// nobody it shows has that number now (`taken`).
    pub fn hidden_client(&self, key: &str, taken: impl Fn(u16) -> bool) -> Option<u16> {
        if self.seen.contains(key) {
            return None;
        }
        self.writers
            .get(key)
            .copied()
            .filter(|client| !taken(*client))
    }

    /// The channels you have left that still have something to read, oldest first.
    pub fn past(&self) -> impl Iterator<Item = &Room> {
        self.rooms.iter().filter(|room| room.id != self.here)
    }

    pub fn close_past(&mut self, id: u64) {
        self.rooms
            .retain(|room| room.id != id || room.id == self.here);
        self.unread.retain(|(scope, _)| *scope != Scope::Past(id));
        if self.target == Scope::Past(id) {
            self.park(&Scope::Channel);
            self.target = Scope::Channel;
        }
        if self.filter == Filter::Only(Scope::Past(id)) {
            self.filter = Filter::Channel;
        }
        self.version += 1;
    }

    /// Whether a layout has this conversation on screen while the column is showing.
    pub fn shows(&self, layout: Layout, scope: &Scope) -> bool {
        match layout {
            Layout::Tabs => self.everything || *scope == self.target,
            Layout::Feed => self.filter.shows(scope),
        }
    }

    /// A number for a message about to go to the connection, which names it if the server
    /// refuses it ([`Chat::refused`]).
    pub fn number(&mut self) -> u64 {
        self.numbered += 1;
        self.numbered
    }

    /// Notes message `number`, handed to the connection, so its return can be told from a new
    /// line.
    pub fn sent(&mut self, number: u64, scope: Scope, text: &str, now: Instant) {
        let draft = self.draft.trim().to_owned();
        self.returned = None;
        self.note_sent(number, scope, text, draft, None, now);
    }

    /// As [`Chat::sent`], for a message written elsewhere than in the box, whose draft stays:
    /// `written` is what was typed, for the box should the server refuse it.
    pub fn sent_beside(
        &mut self,
        number: u64,
        scope: Scope,
        text: &str,
        written: &str,
        now: Instant,
    ) {
        self.note_sent(number, scope, text, written.trim().to_owned(), None, now);
    }

    /// As [`Chat::sent`], for line `id`, which the server turned away before: it goes, and
    /// comes back like any other.
    pub fn sent_again(&mut self, number: u64, id: u64, text: &str, now: Instant) {
        if let Some(line) = self.take_out(id) {
            self.note_sent(number, line.scope, text, line.text, None, now);
        }
    }

    /// As [`Chat::sent`], for the line of a file sent in chat, `file` in the file list. Refused,
    /// it doesn't go in the box: [`Chat::refused`] hands the file back instead.
    pub fn sent_file(&mut self, number: u64, scope: Scope, text: &str, file: u64, now: Instant) {
        self.note_sent(number, scope, text, String::new(), Some(file), now);
    }

    fn note_sent(
        &mut self,
        number: u64,
        scope: Scope,
        text: &str,
        draft: String,
        file: Option<u64>,
        now: Instant,
    ) {
        if self.sent.len() >= 32 {
            self.sent.remove(0);
        }
        let (room, place) = match &scope {
            Scope::Channel => (self.here, self.here_name.clone()),
            Scope::Server | Scope::Past(_) => (0, String::new()),
            Scope::Private(key) => (0, self.name_of(key)),
        };
        self.sent.push(Sent {
            number,
            shown: None,
            scope,
            room,
            place,
            text: plain(text),
            draft,
            file,
            at: now,
        });
    }

    /// The server refused message `number`: it isn't coming back. Shown already, for the wait
    /// ran out first, its line is taken back. Its text goes back where it was written while
    /// nothing else is being written there: in Tabs (`tabs`) to its conversation's box, or put
    /// aside for that tab; in One Feed to the one box, pointed where it was going. Otherwise it
    /// stays in its conversation as a line that wasn't sent ([`Kind::Unsent`]). A file's line
    /// does neither: the file's id comes back, for the file list to offer its link again. A
    /// refusal of anything the chat didn't send (`None`), or of a message it has stopped waiting
    /// for, changes nothing here.
    pub fn refused(&mut self, number: Option<u64>, tabs: bool) -> Option<u64> {
        let number = number?;
        let lost = match self.sent.iter().position(|sent| sent.number == number) {
            Some(index) => self.sent.remove(index),
            None => {
                let index = self.assumed.iter().position(|sent| sent.number == number)?;
                self.assumed.remove(index)
            }
        };
        if let Some(id) = lost.shown {
            self.take_out(id);
        }
        if lost.file.is_some() {
            return lost.file;
        }
        // A conversation closed meanwhile opens again: the text would wait there unseen.
        if let Scope::Private(key) = &lost.scope
            && self.peer(key).is_none()
        {
            self.remember(key, &lost.place);
        }
        if lost.scope == self.target || !tabs {
            // Files waiting in the box keep it pointed where they were added.
            if self.draft.trim().is_empty()
                && (lost.scope == self.target || self.attached.is_empty())
            {
                self.draft = lost.draft;
                self.target = lost.scope;
                return None;
            }
        } else {
            match self.parked.iter_mut().find(|kept| kept.scope == lost.scope) {
                Some(kept) if !kept.text.trim().is_empty() => {}
                Some(kept) => {
                    kept.text = lost.draft;
                    return None;
                }
                None => {
                    self.parked.push(Parked {
                        scope: lost.scope,
                        text: lost.draft,
                        files: Vec::new(),
                    });
                    return None;
                }
            }
        }
        self.add_in(
            lost.room,
            lost.scope,
            Kind::Unsent,
            true,
            self.me.clone(),
            lost.place,
            lost.draft,
            clock(),
        );
        None
    }

    /// Takes a line out of the conversation, and out of the history on disk once it is there.
    pub fn take_out(&mut self, id: u64) -> Option<Entry> {
        let at = self.entries.iter().position(|entry| entry.id == id)?;
        let line = self.entries.remove(at)?;
        if line.id < self.saved {
            self.forgotten.push(line.clone());
        }
        self.version += 1;
        Some(line)
    }

    /// Shows the messages a server never sent back, under `own` as the name. True when it
    /// added any.
    pub fn overdue(&mut self, now: Instant, own: &str) -> bool {
        self.assumed
            .retain(|sent| now.saturating_duration_since(sent.at) < ECHO_LATE);
        let waited = |sent: &Sent| now.saturating_duration_since(sent.at) >= ECHO_WAIT;
        if !self.sent.iter().any(waited) {
            return false;
        }
        let (due, waiting) = std::mem::take(&mut self.sent).into_iter().partition(waited);
        self.sent = waiting;
        for sent in due {
            let shown = self
                .add_in(
                    sent.room,
                    sent.scope.clone(),
                    Kind::Message,
                    true,
                    own.to_owned(),
                    sent.place.clone(),
                    sent.text.clone(),
                    clock(),
                )
                .id;
            self.assumed.push(Sent {
                at: now,
                shown: Some(shown),
                ..sent
            });
        }
        true
    }

    /// The lines taken back after the history on disk had them, each handed out once.
    pub fn forgotten(&mut self) -> Vec<Entry> {
        std::mem::take(&mut self.forgotten)
    }

    /// Adds a received message and returns it; `None` for the late copy of a line of yours
    /// that is already shown.
    pub fn receive(&mut self, mut message: Incoming, channel: &str) -> Option<&Entry> {
        if message.own {
            let text = plain(&message.text);
            if let Scope::Private(key) = &message.scope {
                let key = self.addressee(key, &text);
                if message.peer.is_empty() {
                    message.peer = self.name_of(&key);
                }
                message.scope = Scope::Private(key);
            }
            let same = |sent: &Sent| sent.scope == message.scope && sent.text == text;
            if let Some(index) = self.sent.iter().position(same) {
                self.sent.remove(index);
            } else if let Some(index) = self.assumed.iter().position(same) {
                self.assumed.remove(index);
                return None;
            }
        }
        if !message.own {
            self.wrote(&message.who, message.sender);
        }
        let place = match &message.scope {
            Scope::Channel => channel.to_owned(),
            Scope::Server | Scope::Past(_) => String::new(),
            Scope::Private(_) => message.peer,
        };
        let line = self.push(
            message.scope,
            Kind::Message,
            message.own,
            message.from,
            place,
            &message.text,
        );
        line.who = message.who;
        Some(line)
    }

    /// Whose conversation your own private message belongs to. The connection knows whom it went
    /// to by their client number alone (`#17`) where the server doesn't list them, or no longer
    /// does: that is whoever last wrote from it, else whoever these words were just sent to.
    fn addressee(&self, key: &str, text: &str) -> String {
        if !key.starts_with('#') {
            return key.to_owned();
        }
        let writer = self
            .writers
            .iter()
            .find(|(_, client)| crate::client::chat_key("", **client) == key)
            .map(|(writer, _)| writer);
        let waiting = || {
            let mut sent = self.sent.iter().chain(&self.assumed);
            sent.find_map(|sent| match &sent.scope {
                Scope::Private(to) if sent.text == text => Some(to),
                _ => None,
            })
        };
        writer
            .or_else(waiting)
            .map_or_else(|| key.to_owned(), String::clone)
    }

    /// Shows the server's own words from when you connected, as lines of its conversation from
    /// `server`, its name: its welcome message, then its host message. Once: a connection that
    /// drops and comes back brings none. True when it added any.
    pub fn welcome(&mut self, server: &str, lines: &[String]) -> bool {
        if std::mem::replace(&mut self.welcomed, true) {
            return false;
        }
        let mut added = false;
        for text in lines.iter().filter(|text| !plain(text).is_empty()) {
            self.push(
                Scope::Server,
                Kind::Notice,
                false,
                server.to_owned(),
                String::new(),
                text,
            );
            added = true;
        }
        added
    }

    /// Records a poke with `peer`: one they sent you, or one you sent them when `own`.
    pub fn poke(&mut self, key: String, peer: &str, own: bool, text: &str) -> &Entry {
        let from = if own { "You" } else { peer };
        self.push(
            Scope::Private(key),
            Kind::Poke,
            own,
            from.to_owned(),
            peer.to_owned(),
            text,
        )
    }

    fn push(
        &mut self,
        scope: Scope,
        kind: Kind,
        own: bool,
        from: String,
        place: String,
        text: &str,
    ) -> &mut Entry {
        self.add(scope, kind, own, from, place, text, clock())
    }

    /// Adds a line stamped `time`; `receive` and `poke` stamp the time it is now. Who wrote
    /// it ([`Entry::who`]) is the caller's to fill in.
    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &mut self,
        scope: Scope,
        kind: Kind,
        own: bool,
        from: String,
        place: String,
        text: &str,
        time: String,
    ) -> &mut Entry {
        // A channel line belongs to the channel you're in as it arrives.
        let room = if scope == Scope::Channel {
            self.here
        } else {
            0
        };
        self.add_in(room, scope, kind, own, from, place, plain(text), time)
    }

    /// As [`Chat::add`], with the channel of a channel line named, and `text` as it is to show.
    #[allow(clippy::too_many_arguments)]
    fn add_in(
        &mut self,
        room: u64,
        scope: Scope,
        kind: Kind,
        own: bool,
        from: String,
        place: String,
        text: String,
        time: String,
    ) -> &mut Entry {
        if let Scope::Private(key) = &scope {
            self.remember(key, &place);
        }
        if scope == Scope::Channel && !self.rooms.iter().any(|known| known.id == room) {
            self.rooms.push(Room {
                id: room,
                name: place.clone(),
            });
        }
        let now = Local::now();
        let mention = self.names_me(&scope, kind, own, &text);
        self.entries.push_back(Entry {
            id: self.next,
            scope,
            kind,
            own,
            from,
            who: String::new(),
            place,
            room,
            text,
            time,
            day: now.date_naive(),
            at: now.timestamp(),
            mention,
            kept: Kept::No,
        });
        self.next += 1;
        self.version += 1;
        if self.entries.len() > LIMIT {
            self.entries.pop_front();
        }
        self.entries.back_mut().expect("just pushed")
    }

    pub fn has_unsaved(&self) -> bool {
        self.saved < self.next
    }

    /// The lines not yet in the history on disk, each handed out once. Lines read from the
    /// backend's channel history aren't saved here: they are read from there again. Nor is
    /// what the server says when you connect: it says it again next time.
    pub fn unsaved(&mut self) -> Vec<Entry> {
        let from = std::mem::replace(&mut self.saved, self.next);
        self.entries
            .iter()
            .filter(|entry| {
                entry.id >= from
                    && !matches!(entry.kept, Kept::Read(_))
                    && entry.kind != Kind::Notice
            })
            .cloned()
            .collect()
    }

    /// The channels with a tab now, the one you are in among them once something was said
    /// there, when they changed since they were last handed out: for the history on disk,
    /// which reopens those tabs. Nothing until the history has been brought back, which would
    /// otherwise lose the tabs it holds.
    pub fn tabs(&mut self) -> Option<Vec<u64>> {
        let rooms = self.rooms.iter().map(|room| room.id);
        if !self.restored || rooms.clone().eq(self.tabs_saved.iter().copied()) {
            return None;
        }
        self.tabs_saved = rooms.collect();
        Some(self.tabs_saved.clone())
    }

    /// The line `id` was sent to the backend's channel history under `key`.
    pub fn sending(&mut self, id: u64, key: u128) {
        if let Some(entry) = self.entries.iter_mut().rev().find(|entry| entry.id == id) {
            entry.kept = Kept::Sending(key);
        }
    }

    /// The backend answered for the line sent under `key`: it keeps it under `number`, or
    /// doesn't keep it.
    pub fn kept(&mut self, key: u128, number: Option<i64>) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .rev()
            .find(|entry| entry.kept == Kept::Sending(key))
        {
            entry.kept = number.map_or(Kept::No, Kept::Yes);
        }
    }

    /// Brings in what the backend kept of the channel you're in (`room`, called `name`), oldest
    /// first: what was said there before you came in, placed by when it was said and ahead of
    /// anything said since you came. A line you saw said is matched rather than added again,
    /// each at most once, so something said twice stays twice. None of it is unread or saved
    /// on this computer. Answers how many lines it added.
    pub fn merge_kept(&mut self, room: u64, name: &str, lines: Vec<KeptLine>) -> usize {
        let skip = lines.len().saturating_sub(MERGED);
        let mut added: Vec<Entry> = Vec::new();
        for line in lines.into_iter().skip(skip) {
            let text = plain(&line.text);
            if text.is_empty()
                || self
                    .entries
                    .iter()
                    .any(|entry| entry.kept.number() == Some(line.number))
            {
                continue;
            }
            let at = line.at_ms.div_euclid(1000);
            // A line seen said here: the same writer and words, at about the same time. The
            // nearest in time is the one.
            let seen = self
                .entries
                .iter_mut()
                .filter(|entry| {
                    entry.scope == Scope::Channel
                        && entry.room == room
                        && entry.kind == Kind::Message
                        && entry.kept.number().is_none()
                        && (entry.from == line.from || (entry.own && line.own))
                        && entry.text == text
                        && (entry.at - at).abs() <= SAME_LINE_SECONDS
                })
                .min_by_key(|entry| (entry.at - at).abs());
            if let Some(entry) = seen {
                entry.kept = Kept::Yes(line.number);
                continue;
            }
            let when = Local
                .timestamp_millis_opt(line.at_ms)
                .single()
                .unwrap_or_else(Local::now);
            let mention = self.names_me(&Scope::Channel, Kind::Message, line.own, &text);
            added.push(Entry {
                id: 0,
                scope: Scope::Channel,
                kind: Kind::Message,
                own: line.own,
                from: line.from,
                who: line.who,
                place: name.to_owned(),
                room,
                text,
                time: when.format("%H:%M").to_string(),
                day: when.date_naive(),
                at,
                mention,
                kept: Kept::Read(line.number),
            });
        }
        let count = added.len();
        if count == 0 {
            return 0;
        }
        if !self.rooms.iter().any(|known| known.id == room) {
            self.rooms.push(Room {
                id: room,
                name: name.to_owned(),
            });
        }
        let visit = self.visit;
        let mut added = added.into_iter().peekable();
        for entry in std::mem::take(&mut self.entries) {
            // Whatever the clocks say, what was said before you came goes ahead of what you saw.
            let seen_here = entry.scope == Scope::Channel
                && entry.room == room
                && entry.id >= visit
                && !matches!(entry.kept, Kept::Read(_));
            while let Some(mut line) = added.next_if(|line| seen_here || line.at < entry.at) {
                line.id = self.next;
                self.next += 1;
                self.entries.push_back(line);
            }
            self.entries.push_back(entry);
        }
        for mut line in added {
            line.id = self.next;
            self.next += 1;
            self.entries.push_back(line);
        }
        while self.entries.len() > LIMIT {
            self.entries.pop_front();
        }
        self.version += 1;
        count
    }

    /// Whether the history on disk still has to be brought back for this connection.
    pub fn needs_restoring(&self) -> bool {
        !self.restored
    }

    /// Brings back what the history on disk holds, ahead of anything said since connecting.
    /// A channel's lines get a tab only if it had one when the history was last written, or
    /// it is the channel you are in; the others wait in the history, for One Feed and for when
    /// you go back there. A conversation whose tab was closed keeps its lines but gets no tab.
    pub fn restore(&mut self, history: Loaded) {
        if std::mem::replace(&mut self.restored, true) {
            return;
        }
        let fresh: Vec<Entry> = self.entries.drain(..).collect();
        // Lines are numbered again below; the stay in this channel still starts at its first.
        // Lines read back from the backend take new numbers but sit ahead of it.
        let visit = fresh
            .iter()
            .position(|entry| entry.id >= self.visit && !matches!(entry.kept, Kept::Read(_)))
            .unwrap_or(fresh.len());
        for line in history.lines {
            let tab = match &line.scope {
                Scope::Channel => Scope::Past(line.room),
                scope => scope.clone(),
            };
            if !history.closed.contains(&tab) {
                match &line.scope {
                    Scope::Private(key) => self.remember(key, &line.place),
                    Scope::Channel
                        if (history.tabs.contains(&line.room) || line.room == self.here)
                            && !self.rooms.iter().any(|room| room.id == line.room) =>
                    {
                        self.rooms.push(Room {
                            id: line.room,
                            name: line.place.clone(),
                        });
                    }
                    _ => {}
                }
            }
            let when = Local
                .timestamp_opt(line.at, 0)
                .single()
                .unwrap_or_else(Local::now);
            let mention = self.names_me(&line.scope, line.kind, line.own, &line.text);
            self.entries.push_back(Entry {
                id: self.next,
                scope: line.scope,
                kind: line.kind,
                own: line.own,
                from: line.from,
                who: line.who,
                place: line.place,
                room: line.room,
                text: line.text,
                time: when.format("%H:%M").to_string(),
                day: when.date_naive(),
                at: line.at,
                mention,
                kept: Kept::No,
            });
            self.next += 1;
        }
        // What was said since connecting keeps its place after the history, still unsaved.
        self.saved = self.next;
        self.visit = self.next + visit as u64;
        for mut entry in fresh {
            // A message shown without waiting for the server keeps its line, which a refusal
            // takes back.
            for sent in &mut self.assumed {
                if sent.shown == Some(entry.id) {
                    sent.shown = Some(self.next);
                }
            }
            entry.id = self.next;
            self.next += 1;
            self.entries.push_back(entry);
        }
        while self.entries.len() > LIMIT {
            self.entries.pop_front();
        }
        self.version += 1;
    }

    /// Forgets every line and conversation, as clearing the history does. What you were still
    /// writing stays, with whom it is for, and so does what is on its way. Who is on the
    /// server, and from where they wrote, stays known.
    pub fn clear(&mut self) {
        if self.box_empty() {
            self.park(&Scope::Channel);
            self.target = Scope::Channel;
        }
        let mut peers = std::mem::take(&mut self.peers);
        peers.retain(|peer| {
            let scope = Scope::Private(peer.key.clone());
            self.target == scope || self.parked().any(|parked| *parked == scope)
        });
        let old = std::mem::take(self);
        *self = Self {
            version: old.version + 1,
            next: old.next,
            saved: old.next,
            peers,
            here: old.here,
            here_name: old.here_name,
            target: old.target,
            draft: old.draft,
            draft_cut: old.draft_cut,
            attached: old.attached,
            parked: old.parked,
            returned: old.returned,
            me: old.me,
            sent: old.sent,
            assumed: old.assumed,
            numbered: old.numbered,
            restored: old.restored,
            welcomed: old.welcomed,
            writers: old.writers,
            seen: old.seen,
            there: old.there,
            ..Self::default()
        };
    }

    /// Your name on the server now. Lines said before keep whether they named you then.
    pub fn set_me(&mut self, name: &str) {
        if self.me != name {
            self.me = name.to_owned();
            self.version += 1;
        }
    }

    /// Whether a line names you: someone else's message to the channel or the server.
    fn names_me(&self, scope: &Scope, kind: Kind, own: bool, text: &str) -> bool {
        !own && kind == Kind::Message && !scope.is_private() && !mentions(text, &self.me).is_empty()
    }

    /// Keeps a tab for this person, under the name they go by now.
    fn remember(&mut self, key: &str, name: &str) {
        match self.peers.iter_mut().find(|peer| peer.key == key) {
            Some(peer) if !name.is_empty() && peer.name != name => {
                peer.name = name.to_owned();
                self.version += 1;
            }
            Some(_) => {}
            None => {
                self.peers.push(Peer {
                    key: key.to_owned(),
                    name: name.to_owned(),
                });
                self.version += 1;
            }
        }
    }

    pub fn peer(&self, key: &str) -> Option<&Peer> {
        self.peers.iter().find(|peer| peer.key == key)
    }

    /// What someone with a private conversation is called; empty without one.
    fn name_of(&self, key: &str) -> String {
        self.peer(key)
            .map_or_else(String::new, |peer| peer.name.clone())
    }

    /// What someone was called on the newest line with them, for a conversation that was closed.
    pub fn called(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|entry| matches!(&entry.scope, Scope::Private(with) if with == key))
            .map(|entry| entry.place.as_str())
    }

    /// Whom the newest private line is to or from, among the open conversations.
    fn latest_peer(&self) -> Option<&Peer> {
        self.entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.scope {
                Scope::Private(key) => self.peer(key),
                _ => None,
            })
            .or(self.peers.last())
    }

    /// Gives a conversation its place among the tabs, or its row in the lists.
    fn list(&mut self, scope: &Scope, name: &str) {
        if let Scope::Private(key) = scope {
            self.remember(key, name);
        }
        // A channel's history opened from one of its lines gets its tab back.
        if let Scope::Past(id) = scope
            && !self.rooms.iter().any(|room| room.id == *id)
            && let Some(name) = self
                .entries
                .iter()
                .rev()
                .find(|entry| entry.scope == Scope::Channel && entry.room == *id)
                .map(|entry| entry.place.clone())
        {
            self.rooms.push(Room { id: *id, name });
            self.version += 1;
        }
    }

    /// Shows a conversation nobody can be written to in, as One Feed does it: alone. Pointing
    /// the message box there would only lock it.
    pub fn read(&mut self, scope: Scope, name: &str) {
        self.list(&scope, name);
        self.narrow(scope);
    }

    /// Shows a conversation and points the message box at it. A private one gets its tab.
    /// `park` is for Tabs, where each conversation keeps what was being written to it: the
    /// box's text waits with the conversation it was for, and this one's comes back. One Feed
    /// passes false: there the box keeps its text while you choose where it goes.
    pub fn open(&mut self, scope: Scope, name: &str, park: bool) {
        self.list(&scope, name);
        // A narrowed feed widens rather than hide the conversation just asked for.
        if !self.filter.shows(&scope) {
            self.filter = Filter::All;
        }
        if park {
            self.park(&scope);
            self.target = scope;
        } else {
            self.point(scope);
        }
        self.everything = false;
    }

    /// Whether nothing waits in the message box, neither words nor files.
    fn box_empty(&self) -> bool {
        self.draft.trim().is_empty() && self.attached.is_empty()
    }

    /// Whether nothing in the box would be carried off by pointing it elsewhere: it is empty, or
    /// holds just what was put aside for where it points, which goes back there.
    fn unwritten(&self) -> bool {
        self.box_empty()
            || self.returned.as_ref().is_some_and(|kept| {
                kept.scope == self.target && kept.text == self.draft && kept.files == self.attached
            })
    }

    /// Points the one box of One Feed, or of Tabs' All tab, at a conversation. What is being
    /// written goes along: that is how you choose where it goes. Otherwise the box takes up what
    /// was put aside for that conversation. Nothing goes along to a channel you have left, which
    /// can't be written to: it waits for whoever it was for.
    fn point(&mut self, scope: Scope) {
        if self.unwritten() || matches!(scope, Scope::Past(_)) {
            self.park(&scope);
        }
        self.target = scope;
    }

    /// Puts the box's text and files aside for the conversation they were for, and takes out
    /// what was put aside for `next`.
    fn park(&mut self, next: &Scope) {
        let empty = self.box_empty();
        if *next == self.target && !empty {
            return;
        }
        let text = std::mem::take(&mut self.draft);
        let files = std::mem::take(&mut self.attached);
        self.draft_cut = false;
        // Something may wait there already, from text that followed the box in One Feed: both
        // are kept, and the earlier one comes back first.
        if !empty {
            self.parked.push(Parked {
                scope: self.target.clone(),
                text,
                files,
            });
        }
        let kept = self.parked.iter().position(|parked| parked.scope == *next);
        self.returned = kept.map(|index| self.parked.remove(index));
        if let Some(kept) = &self.returned {
            self.draft = kept.text.clone();
            self.attached = kept.files.clone();
        }
    }

    /// The conversations with text or files put aside for them, to mark their tabs.
    pub fn parked(&self) -> impl Iterator<Item = &Scope> {
        self.parked.iter().map(|parked| &parked.scope)
    }

    /// Every file waiting in a message box, the open one's and those put aside.
    pub fn staged(&self) -> impl Iterator<Item = u64> + '_ {
        self.attached
            .iter()
            .chain(self.parked.iter().flat_map(|parked| &parked.files))
            .copied()
    }

    /// Takes a file out of whichever message box it waits in.
    pub fn unstage(&mut self, file: u64) {
        self.attached.retain(|&id| id != file);
        for parked in &mut self.parked {
            parked.files.retain(|&id| id != file);
        }
        self.parked
            .retain(|parked| !parked.text.trim().is_empty() || !parked.files.is_empty());
    }

    /// Your own latest message in the conversation the box is pointed at, to write again.
    pub fn last_own(&self) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|entry| {
                entry.own
                    && entry.kind == Kind::Message
                    && match &self.target {
                        Scope::Channel => entry.scope == Scope::Channel && entry.room == self.here,
                        scope => entry.scope == *scope,
                    }
            })
            .map(|entry| entry.text.as_str())
    }

    /// Points the message box at a conversation, leaving what is shown as it is.
    pub fn aim(&mut self, scope: Scope, name: &str) {
        if let Scope::Private(key) = &scope {
            self.remember(key, name);
        }
        self.point(scope);
    }

    /// One Feed shows this kind of conversation. The message box follows while nothing waits in
    /// it: back among the channels it writes to yours again, and among the private ones to
    /// whoever the newest line is with. Words already in it stay with whoever they were meant
    /// for, and looking at the server's lines never points it at everyone.
    pub fn show_kind(&mut self, filter: Filter) {
        let to = match &filter {
            Filter::All | Filter::Channel => Some(Scope::Channel),
            Filter::Private => self
                .latest_peer()
                .map(|peer| Scope::Private(peer.key.clone())),
            Filter::Server | Filter::Only(_) => None,
        };
        if let Some(to) = to
            && self.unwritten()
        {
            self.point(to);
        }
        self.filter = filter;
    }

    /// One Feed shows this conversation alone, and writes to it where it can be written to and
    /// nothing is being written to someone else.
    pub fn narrow(&mut self, scope: Scope) {
        if matches!(scope, Scope::Channel | Scope::Private(_)) && self.unwritten() {
            self.point(scope.clone());
        }
        self.filter = Filter::Only(scope);
    }

    pub fn close_peer(&mut self, key: &str) {
        self.peers.retain(|peer| peer.key != key);
        self.unread
            .retain(|(scope, _)| *scope != Scope::Private(key.to_owned()));
        if self.target == Scope::Private(key.to_owned()) {
            // What was being written to them waits for the tab to open again.
            self.park(&Scope::Channel);
            self.target = Scope::Channel;
        }
        if self.filter == Filter::Only(Scope::Private(key.to_owned())) {
            self.filter = Filter::Private;
        }
        self.version += 1;
    }

    pub fn unread(&self, scope: &Scope) -> u32 {
        self.unread
            .iter()
            .find(|(other, _)| other == scope)
            .map_or(0, |(_, count)| *count)
    }

    pub fn unread_private(&self) -> u32 {
        self.unread
            .iter()
            .filter(|(scope, _)| scope.is_private())
            .map(|(_, count)| count)
            .sum()
    }

    pub fn unread_public(&self) -> u32 {
        self.unread
            .iter()
            .filter(|(scope, _)| !scope.is_private())
            .map(|(_, count)| count)
            .sum()
    }

    pub fn mark_unread(&mut self, scope: &Scope) {
        match self.unread.iter_mut().find(|(other, _)| other == scope) {
            Some((_, count)) => *count = count.saturating_add(1),
            None => self.unread.push((scope.clone(), 1)),
        }
    }

    /// Unread lines among what `layout` has on screen: those that came while you read back.
    pub fn unread_shown(&self, layout: Layout) -> u32 {
        self.unread
            .iter()
            .filter(|(scope, _)| match layout {
                Layout::Tabs => self.everything || *scope == self.target,
                Layout::Feed => self.filter.shows(scope),
            })
            .map(|(_, count)| count)
            .sum()
    }

    /// Clears what `layout` has on screen. True when that changed a count.
    pub fn mark_seen(&mut self, layout: Layout) -> bool {
        let before = self.unread.len();
        let (target, filter, everything) =
            (self.target.clone(), self.filter.clone(), self.everything);
        self.unread.retain(|(scope, _)| match layout {
            Layout::Tabs => !everything && *scope != target,
            Layout::Feed => !filter.shows(scope),
        });
        self.unread.len() != before
    }
}

/// Text as people read it: BBCode tags removed, their content kept, TeamSpeak's own and the
/// common forum ones other clients send (`[quote]`, `[code]`, `[table]` …). A link written
/// `[URL=address]label[/URL]` keeps both when they differ. A TeamSpeak link to a person or a
/// channel (`client://…`, `channelid://…`) shows as the name, as TeamSpeak's own clients show
/// it, never as its address. Tabs become spaces ([`untabbed`]), and other control characters
/// than line breaks are dropped.
pub fn plain(text: &str) -> String {
    plain_up_to(text, MAX_RECEIVED)
}

/// The same for a text that may be longer than a message.
pub fn plain_up_to(text: &str, limit: usize) -> String {
    const TAGS: [&str; 26] = [
        "b", "i", "u", "s", "url", "img", "color", "size", "center", "left", "right", "list", "*",
        "hr", "table", "tr", "th", "td", "quote", "code", "font", "ul", "ol", "li", "sub", "sup",
    ];
    let mut out = String::with_capacity(text.len().min(limit));
    // An open `[URL]` or `[URL=…]`: its address, empty when the label is the address, and
    // where the label starts.
    let mut address: Option<(String, usize)> = None;
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else {
            out.push('[');
            rest = after;
            continue;
        };
        let inner = &after[..close];
        let (closing, body) = match inner.strip_prefix('/') {
            Some(body) => (true, body),
            None => (false, inner),
        };
        let (name, value) = body.split_once('=').unwrap_or((body, ""));
        if !TAGS.contains(&name.to_ascii_lowercase().as_str()) || (closing && !value.is_empty()) {
            out.push('[');
            rest = after;
            continue;
        }
        if name.eq_ignore_ascii_case("url") {
            if closing {
                if let Some((url, start)) = address.take() {
                    let label = out[start..].trim().to_owned();
                    let named = teamspeak_link(if url.is_empty() { &label } else { &url });
                    if let Some(named) = named {
                        // Its label, the name it was given, unless that is the address itself.
                        if label.is_empty() || label == url || url.is_empty() {
                            out.truncate(start);
                            out.push_str(&named);
                        }
                    } else if !url.is_empty() && label != url {
                        if !label.is_empty() {
                            out.push_str(" (");
                        }
                        out.push_str(&url);
                        if !label.is_empty() {
                            out.push(')');
                        }
                    }
                }
            } else {
                address = Some((value.trim_matches('"').to_owned(), out.len()));
            }
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    untabbed(&out)
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// As much of `text` as a message can hold.
pub fn fitting(text: &str) -> &str {
    &text[..text.floor_char_boundary(MAX_BYTES)]
}

/// `text` with each tab as four spaces: a chat line has no tab stops, and without them the
/// cells of a pasted table would run together and code would lose its indentation.
pub fn untabbed(text: &str) -> Cow<'_, str> {
    if text.contains('\t') {
        Cow::Owned(text.replace('\t', "    "))
    } else {
        Cow::Borrowed(text)
    }
}

/// Where the web addresses in `text` are, as byte ranges: those that start `http://` or
/// `https://`, and bare ones that start `www.`.
pub fn links(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = ["https://", "http://", "www."]
        .iter()
        .filter_map(|scheme| text[from..].find(scheme))
        .min()
    {
        let start = from + at;
        let bare = text[start..].starts_with("www.");
        // `www.` inside a word (`awww.`) or an address is no address of its own.
        if bare
            && text[..start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '/' | '@' | '-'))
        {
            from = start + 1;
            continue;
        }
        let mut end = text[start..]
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '[' | ']'))
            .map_or(text.len(), |length| start + length);
        // A full stop or bracket that ends the sentence isn't part of the address, but one
        // that closes a bracket inside it is (`…/wiki/Rust_(language)`).
        loop {
            let address = &text[start..end];
            let ends = match address.chars().next_back() {
                Some('.' | ',' | ';' | ':' | '!' | '?' | '\'') => true,
                Some(')') => address.matches(')').count() > address.matches('(').count(),
                _ => false,
            };
            if !ends {
                break;
            }
            end -= 1;
        }
        let address = &text[start..end];
        let whole = if bare {
            // A name after `www.` with a dot in it: `www.example.org`.
            address["www.".len()..]
                .split_once('.')
                .is_some_and(|(name, rest)| !name.is_empty() && !rest.is_empty())
        } else {
            address.contains("://") && end - start > "https://".len()
        };
        if whole {
            found.push(start..end);
        }
        from = end.max(start + 1);
    }
    found
}

/// Small words nicknames start with ("The Boss", "Der Kaiser"), which name nobody on their own:
/// articles and the like in the languages TeamSpeak is spoken in most. In lower case and without
/// apostrophes. A word that is as much a first name (Ben, Mia, Per) isn't one of them, but for
/// "don", which every "don't" would name.
#[rustfmt::skip]
const SMALL_WORDS: &[&str] = &[
    // English
    "the", "this", "that", "and", "for", "from", "with", "not", "you", "your", "our", "its",
    "his", "her", "are", "was", "who", "all", "one", "just", "only", "dont", "mrs", "sir",
    // German
    "der", "die", "das", "den", "dem", "des", "ein", "eine", "einer", "eines", "einem", "einen",
    "und", "oder", "von", "vom", "zum", "zur", "mit", "für", "auf", "aus", "ich", "bin", "ist",
    "nicht", "kein", "keine", "nur", "mein", "meine", "dein", "wir", "ihr", "sie", "wer",
    "wie", "herr", "frau",
    // French
    "les", "une", "mon", "mes", "ton", "son", "ses", "qui", "que", "pas", "est", "pour", "avec",
    "dans", "sur", "moi",
    // Spanish and Portuguese
    "los", "las", "una", "uno", "unos", "unas", "del", "con", "por", "para", "sin", "soy", "don",
    "uma", "uns", "umas", "dos", "com", "sem", "não", "nao", "sou", "meu", "minha",
    // Italian
    "gli", "dei", "della", "delle", "dello", "nel", "che", "non", "sono", "mio",
    // Dutch
    "het", "een", "van", "voor", "met", "mijn", "niet", "dit", "dat",
    // Polish
    "nie", "jest", "jak", "dla", "ten", "pan", "pani", "się",
    // Scandinavian
    "det", "ett", "och", "som", "med", "ikke",
];

/// Where `text` names someone called `name`, as byte ranges: the whole name, or its first
/// word when that has three letters or more ("Theo" for "Theo Brandt", "theo" for
/// "[TAG] theo", but "Boss" for "The Boss"), in any case, standing alone rather than inside a
/// longer word. A name with fewer than two letters or digits is never looked for.
pub fn mentions(text: &str, name: &str) -> Vec<Range<usize>> {
    let letters = |word: &str| word.chars().filter(|c| c.is_alphanumeric()).count();
    let name = name.trim();
    let mut wanted = Vec::with_capacity(2);
    if letters(name) >= 2 {
        wanted.push(name);
    }
    let small = |word: &str| {
        let letters = word.chars().filter(|c| c.is_alphanumeric());
        let word: String = letters.flat_map(char::to_lowercase).collect();
        SMALL_WORDS.contains(&word.as_str())
    };
    // A clan tag in brackets, or a word of symbols, is decoration rather than the name.
    let first = name
        .split_whitespace()
        .filter(|word| !word.starts_with(['[', '(', '{', '<', '|']))
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .find(|word| letters(word) >= 3 && !small(word));
    if let Some(first) = first
        && first != name
    {
        wanted.push(first);
    }
    let alone = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let mut found: Vec<Range<usize>> = Vec::new();
    for word in wanted {
        for (at, _) in text.char_indices() {
            let Some(end) = match_at(text, at, word) else {
                continue;
            };
            if alone(text[..at].chars().next_back()) && alone(text[end..].chars().next()) {
                found.push(at..end);
            }
        }
    }
    found.sort_by_key(|range| (range.start, std::cmp::Reverse(range.end)));
    // The first word inside a whole-name match is the same mention.
    let mut kept: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for range in found {
        if kept.last().is_none_or(|last| range.start >= last.end) {
            kept.push(range);
        }
    }
    kept
}

/// Where `word` ends if `text` holds it at byte `at`, ignoring case.
fn match_at(text: &str, at: usize, word: &str) -> Option<usize> {
    let mut rest = text[at..].char_indices();
    let mut end = at;
    for expected in word.chars() {
        let (offset, found) = rest.next()?;
        if !found.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
        end = at + offset + found.len_utf8();
    }
    Some(end)
}

/// What a TeamSpeak link to a person or a channel reads as where it has no label: a person's
/// `client://<number>/<uid>~<name>` as the name in it, a channel's `channelid://<number>` as
/// "a channel". `None` for any other address.
fn teamspeak_link(address: &str) -> Option<String> {
    let (scheme, rest) = address.trim().split_once("://")?;
    if scheme.eq_ignore_ascii_case("channelid") {
        return Some("a channel".to_owned());
    }
    if !scheme.eq_ignore_ascii_case("client") {
        return None;
    }
    let name = rest
        .split_once('~')
        .map(|(_, name)| unescape(name))
        .unwrap_or_default();
    Some(match name.trim() {
        "" => "someone".to_owned(),
        name => name.to_owned(),
    })
}

/// `%XX` escapes in a link turned back into what they stand for, when that is text.
pub(crate) fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .filter(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// What a link found by `links` opens: a bare `www.` address over https.
pub fn address(link: &str) -> String {
    if link.starts_with("www.") {
        format!("https://{link}")
    } else {
        link.to_owned()
    }
}

/// A message as it is sent: trimmed, cut to what a server takes, and its web addresses wrapped
/// in `[URL]` so TeamSpeak's own clients show them as links. `None` when nothing is left.
pub fn outgoing(text: &str) -> Option<String> {
    let text: String = untabbed(text)
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut at = 0;
    for link in links(text)
        .into_iter()
        .filter(|link| !tagged(text, link.start))
    {
        out.push_str(&text[at..link.start]);
        out.push_str("[URL]");
        out.push_str(&text[link.clone()]);
        out.push_str("[/URL]");
        at = link.end;
    }
    out.push_str(&text[at..]);
    // Too long with the tags: send it plain, cut on a character boundary.
    if out.len() > MAX_BYTES {
        let mut end = MAX_BYTES.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        out = text[..end].to_owned();
    }
    Some(out)
}

/// Whether an address at `start` is already written as BBCode: inside a tag (`[url=…]`), or
/// right after an opening `[url]` or `[img]`. Wrapping it again would break the tag.
fn tagged(text: &str, start: usize) -> bool {
    let before = &text[..start];
    let tag = |piece: Option<&str>, name: &str| {
        piece.is_some_and(|piece| piece.eq_ignore_ascii_case(name))
    };
    if let Some(open) = before.rfind('[')
        && !before[open..].contains(']')
        && tag(before[open..].get(..4), "[url")
    {
        return true;
    }
    let tail = before.get(before.len().saturating_sub(5)..);
    tag(tail, "[url]") || tag(tail, "[img]")
}

/// A short conversation that shows what a layout looks like, for setup and Settings.
pub fn demo() -> Vec<Entry> {
    let mara = || Scope::Private("mara".into());
    let line = |id, scope, own, from: &str, place: &str, text: &str, time: &str| Entry {
        id,
        scope,
        kind: Kind::Message,
        own,
        from: from.to_owned(),
        who: String::new(),
        place: place.to_owned(),
        room: 0,
        text: text.to_owned(),
        time: time.to_owned(),
        day: NaiveDate::default(),
        at: 0,
        mention: false,
        kept: Kept::No,
    };
    vec![
        line(
            0,
            Scope::Server,
            false,
            "Lukas",
            "",
            "Server restarts at 4 for the update",
            "20:58",
        ),
        line(
            1,
            Scope::Channel,
            false,
            "Theo",
            "Lobby",
            "back, had to restart my router",
            "21:04",
        ),
        line(
            2,
            Scope::Channel,
            false,
            "Mara",
            "Lobby",
            "we start the raid at half past",
            "21:05",
        ),
        line(
            3,
            mara(),
            false,
            "Mara",
            "Mara",
            "psst, can you bring the spare key?",
            "21:06",
        ),
        line(4, mara(), true, "Jan", "Mara", "yes, got it", "21:06"),
        line(
            5,
            Scope::Channel,
            false,
            "Theo",
            "Lobby",
            "can someone share the boss notes?",
            "21:07",
        ),
    ]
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
mod tests {
    use super::*;

    fn incoming(scope: Scope, from: &str, text: &str) -> Incoming {
        Incoming {
            peer: from.to_owned(),
            scope,
            own: false,
            sender: 0,
            who: String::new(),
            uid: String::new(),
            channel: 0,
            from: from.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn a_search_finds_every_word_in_what_was_said_or_who_said_it() {
        let mut chat = Chat::default();
        chat.receive(
            incoming(Scope::Channel, "Theo", "Boss notes are up"),
            "Lobby",
        );
        chat.receive(incoming(Scope::Server, "Lukas", "restart at 4"), "Lobby");
        chat.receive(
            incoming(Scope::Private("m".into()), "Mara", "notes for you"),
            "Lobby",
        );
        let found = |chat: &mut Chat, query: &str| {
            chat.query = query.into();
            chat.found()
                .iter()
                .map(|entry| entry.from.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(found(&mut chat, "NOTES"), ["Theo", "Mara"]);
        assert_eq!(found(&mut chat, "mara notes"), ["Mara"]);
        assert!(found(&mut chat, "notes restart").is_empty());

        chat.searching = true;
        chat.query = "  ".into();
        assert!(!chat.finding(), "an empty field leaves the conversation");
        chat.query = "notes".into();
        assert!(chat.finding());
        chat.end_search();
        assert!(!chat.finding() && chat.query.is_empty());
    }

    #[test]
    fn tabs_show_one_conversation_and_the_feed_shows_what_its_filter_allows() {
        let mut chat = Chat::default();
        chat.receive(incoming(Scope::Channel, "Theo", "back"), "Lobby");
        chat.receive(incoming(Scope::Server, "Lukas", "restart at 4"), "Lobby");
        chat.receive(
            incoming(Scope::Private("m".into()), "Mara", "psst"),
            "Lobby",
        );

        assert_eq!(chat.shown(Layout::Tabs).len(), 1);
        assert_eq!(chat.shown(Layout::Tabs)[0].place, "Lobby");
        assert_eq!(chat.shown(Layout::Feed).len(), 3);
        chat.filter = Filter::Private;
        assert_eq!(chat.shown(Layout::Feed)[0].from, "Mara");
        // A private message opens that person's tab.
        assert_eq!(chat.peers.len(), 1);
        chat.open(Scope::Private("m".into()), "Mara", true);
        assert_eq!(chat.shown(Layout::Tabs)[0].text, "psst");
    }

    #[test]
    fn unread_counts_clear_for_what_is_on_screen_only() {
        let mut chat = Chat::default();
        let mara = Scope::Private("m".into());
        chat.mark_unread(&Scope::Channel);
        chat.mark_unread(&mara);
        chat.mark_unread(&mara);
        assert_eq!((chat.unread_public(), chat.unread_private()), (1, 2));

        // Tabs is on the channel: Mara stays unread.
        assert!(chat.mark_seen(Layout::Tabs));
        assert_eq!((chat.unread(&Scope::Channel), chat.unread(&mara)), (0, 2));
        assert!(!chat.mark_seen(Layout::Tabs));
        // The feed shows everything.
        assert!(chat.mark_seen(Layout::Feed));
        assert_eq!(chat.unread_private(), 0);
    }

    #[test]
    fn pokes_join_the_private_conversation_both_ways() {
        let mut chat = Chat::default();
        chat.poke("m".into(), "Mara", false, "you there?");
        chat.poke("m".into(), "Mara", true, "");
        let lines: Vec<_> = chat.entries().collect();
        assert_eq!(lines[0].kind, Kind::Poke);
        assert_eq!((lines[0].from.as_str(), lines[0].own), ("Mara", false));
        assert_eq!((lines[1].from.as_str(), lines[1].own), ("You", true));
        assert_eq!(chat.peer("m").unwrap().name, "Mara");
    }

    #[test]
    fn closing_a_tab_returns_to_the_channel_and_keeps_the_lines() {
        let mut chat = Chat::default();
        chat.receive(incoming(Scope::Private("m".into()), "Mara", "hi"), "");
        chat.open(Scope::Private("m".into()), "Mara", true);
        chat.close_peer("m");
        assert_eq!(chat.target, Scope::Channel);
        assert!(chat.peers.is_empty());
        chat.open(Scope::Private("m".into()), "Mara", true);
        assert_eq!(chat.shown(Layout::Tabs).len(), 1);
    }

    /// Hands a message to the connection as the app does: numbered, then noted.
    fn send(chat: &mut Chat, scope: Scope, text: &str, at: Instant) -> u64 {
        let number = chat.number();
        chat.sent(number, scope, text, at);
        number
    }

    #[test]
    fn a_sent_message_shows_once_whether_or_not_the_server_returns_it() {
        let base = Instant::now();
        let own = |text: &str| Incoming {
            own: true,
            ..incoming(Scope::Channel, "Jan", text)
        };
        // The usual case: it comes back and is shown then.
        let mut chat = Chat::default();
        send(
            &mut chat,
            Scope::Channel,
            "see [URL]https://example.org[/URL]",
            base,
        );
        assert!(!chat.overdue(base + Duration::from_millis(500), "Jan"));
        assert!(
            chat.receive(own("see [URL]https://example.org[/URL]"), "Lobby")
                .is_some()
        );
        assert!(!chat.overdue(base + Duration::from_secs(5), "Jan"));
        assert_eq!(chat.entries().count(), 1);

        // A server that keeps it to itself: shown after the wait, and a late copy is dropped.
        let mut chat = Chat::default();
        chat.enter(1, "Lobby");
        send(&mut chat, Scope::Channel, "hello", base);
        assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
        let line = chat.entries().next().unwrap();
        assert_eq!(
            (line.from.as_str(), line.own, line.place.as_str()),
            ("Jan", true, "Lobby")
        );
        assert!(chat.receive(own("hello"), "Lobby").is_none());
        // Saying the same again later is a new line.
        assert!(chat.receive(own("hello"), "Lobby").is_some());
        assert_eq!(chat.entries().count(), 2);

        // Refused: nothing is shown, and the text goes back in the empty box.
        let mut chat = Chat {
            draft: "hi all ".into(),
            target: Scope::Server,
            ..Chat::default()
        };
        let number = send(&mut chat, Scope::Server, "hi all", base);
        chat.draft.clear();
        chat.refused(Some(number), true);
        assert!(!chat.overdue(base + Duration::from_secs(3), "Jan"));
        assert!(chat.is_empty_for_tests());
        assert_eq!(chat.draft, "hi all");
        // Something new in the box stays.
        let number = send(&mut chat, Scope::Server, "hi all", base);
        chat.draft = "next".into();
        chat.refused(Some(number), true);
        assert_eq!(chat.draft, "next");
    }

    /// The lines that say they weren't sent: where they were going, and their words.
    fn unsent(chat: &Chat) -> Vec<(Scope, &str)> {
        chat.entries()
            .filter(|entry| entry.kind == Kind::Unsent)
            .map(|entry| (chat.conversation(entry), entry.text.as_str()))
            .collect()
    }

    #[test]
    fn a_refused_message_stays_in_the_conversation_while_something_else_is_written() {
        let base = Instant::now();
        let mut chat = Chat::default();
        chat.set_me("Jan");
        chat.enter(1, "Lobby");
        // As typed, BBCode and all: that is what is sent again.
        chat.draft = "[b]pull[/b] in 5".into();
        let number = send(&mut chat, Scope::Channel, "[b]pull[/b] in 5", base);
        chat.draft = "and bring food".into();
        chat.refused(Some(number), true);
        assert_eq!(chat.draft, "and bring food");
        assert_eq!(unsent(&chat), [(Scope::Channel, "[b]pull[/b] in 5")]);
        let line = chat.entries().next().unwrap();
        assert!(line.own && line.from == "Jan" && line.place == "Lobby");
        assert_eq!(chat.last_own(), None, "It was never said");

        // Sent again it leaves, and comes back like any other line.
        let (id, number) = (line.id, chat.number());
        assert_eq!(chat.unsaved().len(), 1);
        chat.sent_again(number, id, "[b]pull[/b] in 5", base);
        assert!(chat.is_empty_for_tests());
        assert_eq!(chat.forgotten().len(), 1, "Out of the file on disk too");
        let back = Incoming {
            own: true,
            ..incoming(Scope::Channel, "Jan", "[b]pull[/b] in 5")
        };
        assert_eq!(
            chat.receive(back, "Lobby").unwrap().kind,
            Kind::Message,
            "Said now"
        );

        // Refused once more, it is a line again; gone for good only when it is taken out.
        let number = send(&mut chat, Scope::Channel, "again", base);
        chat.refused(Some(number), true);
        let id = chat.entries().last().unwrap().id;
        assert!(chat.take_out(id).is_some() && unsent(&chat).is_empty());
        assert!(chat.take_out(id).is_none());
    }

    #[test]
    fn a_refused_message_stays_with_the_channel_or_person_it_was_for() {
        let base = Instant::now();
        let mara = Scope::Private("m".into());
        let mut chat = Chat::default();
        chat.enter(1, "Lobby");
        chat.open(mara.clone(), "Mara", true);
        let say = |chat: &mut Chat, scope: &Scope, text: &str| {
            chat.draft = text.into();
            let number = send(chat, scope.clone(), text, base);
            chat.draft.clear();
            number
        };
        let (first, second) = (say(&mut chat, &mara, "one"), say(&mut chat, &mara, "two"));
        // Her tab was closed meanwhile: it opens again, with the first in its box and the
        // second, which has no room there, as a line.
        chat.close_peer("m");
        chat.refused(Some(first), true);
        chat.refused(Some(second), true);
        assert_eq!(chat.peer("m").unwrap().name, "Mara");
        assert_eq!(unsent(&chat), [(mara.clone(), "two")]);
        assert_eq!(chat.parked().collect::<Vec<_>>(), [&mara]);

        // A channel left meanwhile keeps its own, and so does a line shown without waiting.
        let number = say(&mut chat, &Scope::Channel, "bye all");
        chat.enter(2, "Games");
        assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
        let shown = chat.entries().last().unwrap();
        assert_eq!((shown.room, shown.place.as_str()), (1, "Lobby"));
        chat.draft = "hi".into();
        chat.refused(Some(number), true);
        assert_eq!(unsent(&chat)[1], (Scope::Past(1), "bye all"));
        assert_eq!(texts(&chat), ["two", "bye all"], "Not shown twice");
    }

    #[test]
    fn a_refusal_takes_back_the_message_it_names_and_no_other() {
        let base = Instant::now();
        let mut chat = Chat {
            draft: "first".into(),
            ..Chat::default()
        };
        let first = send(&mut chat, Scope::Channel, "first", base);
        chat.draft = "second".into();
        let second = send(&mut chat, Scope::Channel, "second", base);
        chat.draft.clear();
        // Something the chat didn't send, such as a Monster card's line, was refused: the
        // messages waiting stay as they are.
        assert_eq!(chat.refused(None, true), None);
        assert_eq!(chat.draft, "");
        // The second was refused, not the oldest waiting.
        chat.refused(Some(second), true);
        assert_eq!(chat.draft, "second");
        chat.draft.clear();
        assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
        assert_eq!(texts(&chat), ["first"], "The first still went");
        // A number the chat isn't waiting on any more changes nothing.
        chat.refused(Some(second), true);
        assert_eq!((chat.draft.as_str(), texts(&chat)), ("", vec!["first"]));

        // Refused after the wait ran out, its line is taken back, from the disk's history too.
        assert_eq!(chat.unsaved().len(), 1);
        chat.refused(Some(first), true);
        assert!(chat.is_empty_for_tests());
        assert_eq!(chat.draft, "first");
        let forgotten = chat.forgotten();
        assert_eq!(forgotten.len(), 1);
        assert_eq!(forgotten[0].text, "first");
        assert!(chat.forgotten().is_empty(), "Handed out once");

        // A file's line goes to no box: its file comes back for the list.
        let mut chat = Chat::default();
        let number = chat.number();
        chat.sent_file(number, Scope::Channel, "notes.pdf", 7, base);
        assert_eq!(chat.refused(Some(number), true), Some(7));
        assert_eq!(chat.draft, "");
    }

    #[test]
    fn a_line_shown_before_the_history_came_back_is_still_the_one_a_refusal_takes() {
        let base = Instant::now();
        let mut chat = Chat {
            draft: "anyone?".into(),
            ..Chat::default()
        };
        let number = send(&mut chat, Scope::Channel, "anyone?", base);
        chat.draft.clear();
        assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
        // The history numbers the lines again.
        chat.restore(Loaded {
            lines: vec![Stored {
                scope: Scope::Server,
                kind: Kind::Message,
                own: false,
                from: "Lukas".into(),
                who: String::new(),
                place: String::new(),
                room: 0,
                text: "restart at 4".into(),
                at: Local::now().timestamp() - 3600,
            }],
            ..Loaded::default()
        });
        assert_eq!(texts(&chat), ["restart at 4", "anyone?"]);
        chat.refused(Some(number), true);
        assert_eq!(texts(&chat), ["restart at 4"]);
        assert_eq!(chat.draft, "anyone?");
        assert!(chat.forgotten().is_empty(), "It never reached the disk");
    }

    #[test]
    fn a_channel_you_leave_keeps_its_lines_as_history() {
        let mut chat = Chat::default();
        chat.enter(1, "Lobby");
        chat.receive(incoming(Scope::Channel, "Theo", "in the lobby"), "Lobby");
        chat.enter(2, "Raid night");
        assert!(chat.shown(Layout::Tabs).is_empty(), "A fresh channel tab");
        chat.receive(incoming(Scope::Channel, "Ines", "pulling"), "Raid night");
        assert_eq!(chat.shown(Layout::Tabs)[0].text, "pulling");
        let past: Vec<_> = chat.past().map(|room| room.name.as_str()).collect();
        assert_eq!(past, ["Lobby"]);
        // The feed still has both, each under its own channel's name.
        let places: Vec<_> = chat
            .shown(Layout::Feed)
            .iter()
            .map(|line| line.place.as_str())
            .collect();
        assert_eq!(places, ["Lobby", "Raid night"]);
        assert!(Filter::Channel.shows(&Scope::Past(1)));

        chat.open(Scope::Past(1), "", true);
        assert_eq!(chat.shown(Layout::Tabs)[0].text, "in the lobby");
        // Going back makes it the channel tab again, with what was said before.
        chat.enter(1, "Lobby");
        assert_eq!(chat.target, Scope::Channel);
        assert_eq!(chat.shown(Layout::Tabs)[0].text, "in the lobby");
        assert_eq!(chat.past().count(), 1, "Raid night is the one left now");
        chat.close_past(2);
        assert_eq!(chat.past().count(), 0);
        // A channel nothing was said in leaves no tab.
        chat.enter(3, "AFK");
        chat.enter(1, "Lobby");
        assert_eq!(chat.past().count(), 0);
    }

    #[test]
    fn each_tab_keeps_what_was_being_written_to_it() {
        let mut chat = Chat::default();
        let mara = Scope::Private("m".into());
        chat.enter(1, "Lobby");
        chat.draft = "half a thought".into();
        chat.open(mara.clone(), "Mara", true);
        assert!(chat.draft.is_empty());
        assert_eq!(chat.parked().collect::<Vec<_>>(), [&Scope::Channel]);
        chat.draft = "psst".into();
        chat.open(Scope::Channel, "", true);
        assert_eq!(chat.draft, "half a thought");
        assert_eq!(chat.parked().collect::<Vec<_>>(), [&mara]);
        // Closing her tab keeps her text for when it opens again.
        chat.open(mara.clone(), "Mara", true);
        chat.close_peer("m");
        assert_eq!(
            (&chat.target, chat.draft.as_str()),
            (&Scope::Channel, "half a thought")
        );
        chat.open(mara.clone(), "Mara", true);
        assert_eq!(chat.draft, "psst");
        // One Feed has one box: what is being written stays while you choose where it goes.
        chat.draft = "psst, all".into();
        chat.open(Scope::Server, "", false);
        assert_eq!(
            (&chat.target, chat.draft.as_str()),
            (&Scope::Server, "psst, all")
        );
        // Blank text isn't kept.
        chat.draft = "  ".into();
        chat.open(Scope::Channel, "", true);
        assert_eq!(chat.draft, "half a thought");
        assert!(!chat.parked().any(|scope| *scope == Scope::Server));
    }

    #[test]
    fn one_feed_brings_back_what_was_started_for_someone_and_leaves_it_with_them() {
        let mut chat = Chat::default();
        let (mara, theo) = (Scope::Private("m".into()), Scope::Private("t".into()));
        chat.enter(1, "Lobby");
        // Started in Tabs, before the layout changed.
        chat.open(mara.clone(), "Mara", true);
        chat.draft = "half a thought".into();
        chat.attached = vec![7];
        chat.open(Scope::Channel, "", true);
        let held = |chat: &Chat| (chat.draft.clone(), chat.attached.clone());
        let nothing = (String::new(), vec![]);
        let hers = ("half a thought".to_owned(), vec![7]);

        chat.open(mara.clone(), "Mara", false);
        assert_eq!(held(&chat), hers);
        // Only looked at, it stays hers whoever the box goes to next.
        chat.open(theo.clone(), "Theo", false);
        assert_eq!(held(&chat), nothing);
        assert_eq!(chat.parked().collect::<Vec<_>>(), [&mara]);
        chat.aim(mara.clone(), "Mara");
        assert_eq!(held(&chat), hers);
        chat.narrow(theo.clone());
        assert_eq!((&chat.target, held(&chat)), (&theo, nothing.clone()));

        // Words written now go along: that is how One Feed's box is pointed. What waits for
        // Mara is kept beside them.
        chat.draft = "who's coming?".into();
        chat.open(mara.clone(), "Mara", false);
        assert_eq!(chat.draft, "who's coming?");
        assert_eq!(chat.parked().count(), 1);
        // Back in Tabs neither is lost.
        chat.open(theo.clone(), "Theo", true);
        assert_eq!(chat.parked().count(), 2);
        chat.open(mara.clone(), "Mara", true);
        assert_eq!(held(&chat), hers, "The earlier one first");

        // The history of a channel you left takes no words: they wait for whom they were for.
        chat.open(theo.clone(), "Theo", true);
        chat.draft = "on my way".into();
        chat.open(Scope::Past(9), "", false);
        assert_eq!(held(&chat), nothing);
        chat.open(theo, "Theo", false);
        assert_eq!(chat.draft, "on my way");
    }

    #[test]
    fn looking_somewhere_else_leaves_a_started_message_with_whom_it_is_for() {
        let mut chat = Chat::default();
        let (mara, theo) = (Scope::Private("m".into()), Scope::Private("t".into()));
        chat.enter(1, "Lobby");
        chat.receive(incoming(mara.clone(), "Mara", "psst"), "Lobby");
        chat.receive(incoming(theo.clone(), "Theo", "you there?"), "Lobby");
        chat.receive(incoming(mara.clone(), "Mara", "hello?"), "Lobby");
        chat.receive(incoming(Scope::Channel, "Ines", "gg"), "Lobby");
        // Among several private conversations the box writes to the one the newest line is
        // with, never on to the channel.
        chat.show_kind(Filter::Private);
        assert_eq!(chat.target, mara);
        chat.narrow(theo.clone());
        assert_eq!(chat.target, theo);

        chat.draft = "yes, one mi".into();
        for look in [Scope::Channel, mara.clone()] {
            chat.narrow(look.clone());
            assert_eq!(chat.filter, Filter::Only(look));
            assert_eq!(chat.target, theo, "Still for Theo");
        }
        chat.show_kind(Filter::Private);
        assert_eq!(chat.target, theo);
        // Files alone count as started too.
        chat.draft.clear();
        chat.attached = vec![1];
        chat.narrow(Scope::Channel);
        assert_eq!(chat.target, theo);
        chat.attached.clear();
        chat.narrow(Scope::Channel);
        assert_eq!(chat.target, Scope::Channel);
    }

    #[test]
    fn clearing_the_history_keeps_what_is_still_being_written() {
        let base = Instant::now();
        let mut chat = Chat::default();
        let mara = Scope::Private("m".into());
        chat.enter(1, "Lobby");
        chat.receive(incoming(mara.clone(), "Mara", "psst"), "Lobby");
        chat.receive(incoming(Scope::Private("t".into()), "Theo", "hi"), "Lobby");
        chat.draft = "for all".into();
        chat.open(mara.clone(), "Mara", true);
        chat.draft = "for you".into();
        chat.attached = vec![4];
        chat.clear();
        assert!(chat.is_empty_for_tests());
        assert_eq!((&chat.target, chat.draft.as_str()), (&mara, "for you"));
        assert_eq!(chat.staged().collect::<Vec<_>>(), [4]);
        let names: Vec<_> = chat.peers.iter().map(|peer| peer.name.as_str()).collect();
        assert_eq!(names, ["Mara"], "Nothing waits for Theo");
        chat.open(Scope::Channel, "", true);
        assert_eq!(chat.draft, "for all");

        // A message on its way still shows once, and in the channel it was sent in.
        let number = send(&mut chat, Scope::Channel, "for all", base);
        chat.draft.clear();
        chat.clear();
        assert!(chat.overdue(base + Duration::from_secs(3), "Jan"));
        assert_eq!(chat.entries().next().unwrap().place, "Lobby");
        chat.refused(Some(number), true);
        assert_eq!((texts(&chat).len(), chat.draft.as_str()), (0, "for all"));

        // With nothing in the box it goes back to the channel, and what waits there.
        let mut chat = Chat {
            draft: "later".into(),
            ..Chat::default()
        };
        chat.open(mara, "Mara", true);
        chat.clear();
        assert_eq!(
            (&chat.target, chat.draft.as_str(), chat.peers.len()),
            (&Scope::Channel, "later", 0)
        );
    }

    #[test]
    fn a_refused_message_goes_back_to_the_tab_it_was_written_in() {
        let base = Instant::now();
        let mara = Scope::Private("m".into());
        let mut chat = Chat::default();
        chat.open(mara.clone(), "Mara", true);
        chat.draft = "psst".into();
        let number = send(&mut chat, mara.clone(), "psst", base);
        chat.draft.clear();
        // By the time the server says no, the box is on the channel and has new text.
        chat.open(Scope::Channel, "", true);
        chat.draft = "hello all".into();
        chat.refused(Some(number), true);
        assert_eq!(chat.draft, "hello all");
        chat.open(mara, "Mara", true);
        assert_eq!(chat.draft, "psst");
    }

    #[test]
    fn one_feed_puts_a_refused_message_back_in_its_box_pointed_where_it_went() {
        let base = Instant::now();
        let mut chat = Chat::default();
        chat.open(Scope::Server, "", false);
        chat.draft = "restart at 5?".into();
        let number = send(&mut chat, Scope::Server, "restart at 5?", base);
        chat.draft.clear();
        chat.aim(Scope::Channel, "");
        chat.refused(Some(number), false);
        assert_eq!(
            (&chat.target, chat.draft.as_str()),
            (&Scope::Server, "restart at 5?")
        );
        assert_eq!(chat.parked().count(), 0);

        // Files waiting in the box keep it pointed where they were added, and the text stays in
        // its conversation.
        chat.draft = "restart at 6?".into();
        let number = send(&mut chat, Scope::Server, "restart at 6?", base);
        chat.draft.clear();
        chat.aim(Scope::Channel, "");
        chat.attached = vec![1];
        chat.refused(Some(number), false);
        assert_eq!(
            (&chat.target, chat.draft.as_str(), &chat.attached[..]),
            (&Scope::Channel, "", &[1][..])
        );
        assert_eq!(unsent(&chat), [(Scope::Server, "restart at 6?")]);
    }

    #[test]
    fn files_in_the_box_wait_with_their_tab_and_go_nowhere_else() {
        let mut chat = Chat::default();
        let mara = Scope::Private("m".into());
        chat.enter(1, "Lobby");
        // Files alone, with no text, are kept too.
        chat.attached = vec![1, 2];
        chat.open(mara.clone(), "Mara", true);
        assert!(chat.attached.is_empty(), "not sent to Mara");
        assert_eq!(chat.parked().collect::<Vec<_>>(), [&Scope::Channel]);
        chat.draft = "for you".into();
        chat.attached = vec![3];
        assert_eq!(chat.staged().collect::<Vec<_>>(), [3, 1, 2]);
        chat.open(Scope::Channel, "", true);
        assert_eq!(chat.attached, [1, 2]);
        assert!(chat.draft.is_empty());
        chat.open(mara.clone(), "Mara", true);
        assert_eq!(
            (chat.draft.as_str(), &chat.attached[..]),
            ("for you", &[3][..])
        );
        // Closing her tab keeps them for when it opens again.
        chat.close_peer("m");
        assert_eq!(chat.attached, [1, 2]);
        chat.open(mara, "Mara", true);
        assert_eq!(chat.attached, [3]);
        // One Feed has one box: its files stay while you choose where they go, as its text does.
        chat.attached.push(4);
        chat.open(Scope::Server, "", false);
        assert_eq!(
            (&chat.target, &chat.attached[..]),
            (&Scope::Server, &[3, 4][..])
        );
    }

    #[test]
    fn unread_lines_stay_with_the_channel_they_were_said_in() {
        let mut chat = Chat::default();
        let counts = |chat: &Chat| (chat.unread(&Scope::Channel), chat.unread(&Scope::Past(1)));
        chat.enter(1, "Lobby");
        chat.receive(incoming(Scope::Channel, "Theo", "one"), "Lobby");
        chat.mark_unread(&Scope::Channel);
        chat.enter(2, "Games");
        assert_eq!(counts(&chat), (0, 1), "On the Lobby's own tab");
        chat.enter(1, "Lobby");
        assert_eq!(counts(&chat), (1, 0), "Back on the channel tab");
        // Closing a left channel's tab drops what it had unread.
        chat.enter(2, "Games");
        chat.close_past(1);
        assert_eq!(counts(&chat), (0, 0));
    }

    #[test]
    fn lines_that_name_you_are_marked() {
        let found = |text: &str, name: &str| -> Vec<String> {
            mentions(text, name)
                .into_iter()
                .map(|range| text[range].to_owned())
                .collect()
        };
        assert_eq!(found("theo, pull now", "Theo"), ["theo"]);
        assert_eq!(
            found("Theo Brandt is late. Theo?", "Theo Brandt"),
            ["Theo Brandt", "Theo"]
        );
        assert_eq!(
            found("ask [ZX] Mara or mara", "[ZX] Mara"),
            ["[ZX] Mara", "mara"]
        );
        assert_eq!(found("JÜRGEN!", "Jürgen"), ["JÜRGEN"]);
        assert!(found("theory", "Theo").is_empty(), "Inside a longer word");
        assert!(found("j is here", "J").is_empty(), "Too short to look for");
        // An article is no name: the word after it is, and the whole name always.
        assert_eq!(
            found("the boss pulls the boss", "The Boss"),
            ["the boss"; 2]
        );
        assert_eq!(found("the raid, Boss!", "The Boss"), ["Boss"]);
        assert_eq!(found("der Raid, Kaiser?", "Der Kaiser"), ["Kaiser"]);
        assert!(found("it's just the raid", "It's Just The One").is_empty());
        assert_eq!(found("ask Das", "Das"), ["Das"]);

        let mut chat = Chat::default();
        chat.set_me("Theo Brandt");
        chat.enter(1, "Lobby");
        let mut marked = |scope: Scope, own: bool, text: &str| {
            let line = Incoming {
                own,
                ..incoming(scope, "Ines", text)
            };
            chat.receive(line, "Lobby")
                .is_some_and(|entry| entry.mention)
        };
        assert!(marked(Scope::Channel, false, "theo, pull now"));
        assert!(marked(Scope::Server, false, "Theo: restart at 4"));
        assert!(!marked(Scope::Channel, false, "theory"));
        assert!(!marked(Scope::Channel, true, "theo here"), "Your own line");
        assert!(
            !marked(Scope::Private("i".into()), false, "theo?"),
            "A private line is for you anyway"
        );
    }

    #[test]
    fn your_last_message_comes_back_for_the_conversation_it_was_said_in() {
        let mut chat = Chat::default();
        let own = |scope: Scope, text: &str| Incoming {
            own: true,
            ..incoming(scope, "Me", text)
        };
        chat.enter(1, "Lobby");
        assert_eq!(chat.last_own(), None);
        chat.receive(own(Scope::Channel, "brb 5"), "Lobby");
        chat.receive(own(Scope::Server, "restart at 4"), "Lobby");
        chat.receive(incoming(Scope::Channel, "Theo", "k"), "Lobby");
        assert_eq!(chat.last_own(), Some("brb 5"));
        chat.open(Scope::Server, "", true);
        assert_eq!(chat.last_own(), Some("restart at 4"));
        // Another channel starts without one.
        chat.open(Scope::Channel, "", true);
        chat.enter(2, "Games");
        assert_eq!(chat.last_own(), None);
    }

    #[test]
    fn the_feed_narrows_to_one_conversation_and_tabs_can_show_everything() {
        let mut chat = Chat::default();
        let mara = Scope::Private("m".into());
        chat.enter(1, "Lobby");
        chat.receive(incoming(Scope::Channel, "Theo", "lobby talk"), "Lobby");
        chat.enter(2, "Raid night");
        chat.receive(incoming(Scope::Channel, "Ines", "raid talk"), "Raid night");
        chat.receive(incoming(mara.clone(), "Mara", "psst"), "Raid night");
        chat.receive(
            incoming(Scope::Private("i".into()), "Ines", "hey"),
            "Raid night",
        );
        let texts = |chat: &Chat, layout| -> Vec<String> {
            chat.shown(layout)
                .iter()
                .map(|line| line.text.clone())
                .collect()
        };

        chat.narrow(Scope::Past(1));
        assert_eq!(texts(&chat, Layout::Feed), ["lobby talk"]);
        assert_eq!(chat.target, Scope::Channel, "Nothing to write to there");
        chat.narrow(Scope::Channel);
        assert_eq!(texts(&chat, Layout::Feed), ["raid talk"]);
        chat.narrow(mara.clone());
        assert_eq!(texts(&chat, Layout::Feed), ["psst"]);
        assert_eq!(chat.target, mara, "The box follows the person");
        // A line from someone else waits unread while narrowed.
        assert!(!chat.shows(Layout::Feed, &Scope::Private("i".into())));
        chat.close_peer("m");
        assert_eq!(chat.filter, Filter::Private);

        // Tabs' All tab shows the lot and reads the lot; opening a tab leaves it.
        chat.mark_unread(&Scope::Server);
        chat.everything = true;
        assert_eq!(chat.shown(Layout::Tabs).len(), 4);
        assert!(chat.tagged(Layout::Tabs));
        assert!(chat.mark_seen(Layout::Tabs));
        // The message box can be pointed elsewhere without leaving it.
        chat.aim(Scope::Server, "");
        assert!(chat.everything);
        chat.open(Scope::Server, "", true);
        assert!(!chat.everything && !chat.tagged(Layout::Tabs));
    }

    #[test]
    fn history_is_capped() {
        let mut chat = Chat::default();
        for index in 0..LIMIT + 5 {
            chat.receive(
                incoming(Scope::Channel, "Theo", &index.to_string()),
                "Lobby",
            );
        }
        assert_eq!(chat.entries().count(), LIMIT);
        assert_eq!(chat.entries().next().unwrap().text, "5");
    }

    #[test]
    fn bbcode_is_removed_and_link_addresses_kept() {
        assert_eq!(plain("[b]bold[/b] and [I]italic[/I]"), "bold and italic");
        assert_eq!(
            plain("[URL]https://example.org/a[/URL]"),
            "https://example.org/a"
        );
        assert_eq!(
            plain("see [url=https://example.org]the notes[/url]!"),
            "see the notes (https://example.org)!"
        );
        assert_eq!(
            plain("[URL=https://example.org]https://example.org[/URL]"),
            "https://example.org"
        );
        assert_eq!(plain("[color=#ff0000]red[/color]"), "red");
        // Brackets that aren't tags stay.
        assert_eq!(
            plain("array[0] and [not a tag]"),
            "array[0] and [not a tag]"
        );
        assert_eq!(plain("open [ only"), "open [ only");
        assert_eq!(plain("line\none\u{7}"), "line\none");
        assert_eq!(plain("tank\tMara\n\theal"), "tank    Mara\n    heal");
        // Tags other clients send lose their brackets and keep their text.
        assert_eq!(
            plain("[quote]wipe at 10%[/quote][hr][code]/dps[/code]"),
            "wipe at 10%/dps"
        );
        assert_eq!(
            plain("[table][tr][td]tank[/td][td]Ines[/td][/tr][/table]"),
            "tankInes"
        );
        assert_eq!(plain("[list][*]one[*]two[/list]"), "onetwo");
    }

    #[test]
    fn bare_www_addresses_are_links() {
        let text = "try www.example.org/raid, or awww.no and www.nodot";
        let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
        assert_eq!(found, ["www.example.org/raid"]);
        assert_eq!(address(found[0]), "https://www.example.org/raid");
        assert_eq!(address("http://a.io"), "http://a.io");
        // Inside a full address it is found once, with the scheme.
        let text = "see https://www.example.org";
        let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
        assert_eq!(found, ["https://www.example.org"]);
        assert_eq!(
            outgoing("www.example.org").unwrap(),
            "[URL]www.example.org[/URL]"
        );
    }

    #[test]
    fn links_are_found_without_trailing_punctuation() {
        let text = "notes: https://example.org/boss?id=3. and http://a.io/x)";
        let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
        assert_eq!(found, ["https://example.org/boss?id=3", "http://a.io/x"]);
        assert!(links("no links here, https:// alone").is_empty());
        // A bracket the address opened is closed in it, even before a full stop.
        let text = "(see https://en.wikipedia.org/wiki/Rust_(programming_language).)";
        let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
        assert_eq!(
            found,
            ["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
        );
    }

    #[test]
    fn outgoing_text_is_trimmed_wrapped_and_cut() {
        assert_eq!(outgoing("  \n "), None);
        assert_eq!(
            outgoing(" see https://example.org now ").unwrap(),
            "see [URL]https://example.org[/URL] now"
        );
        // Addresses already written as BBCode go as they are.
        for typed in [
            "[url=https://example.org]notes[/url]",
            "[URL]https://example.org[/URL] and [img]https://example.org/a.png[/img]",
        ] {
            assert_eq!(outgoing(typed).unwrap(), typed);
        }
        assert_eq!(
            outgoing("[b]https://example.org[/b] [note https://a.io]").unwrap(),
            "[b][URL]https://example.org[/URL][/b] [note [URL]https://a.io[/URL]]"
        );
        let long = "ä".repeat(MAX_BYTES);
        let sent = outgoing(&long).unwrap();
        assert!(sent.len() <= MAX_BYTES);
        assert!(sent.chars().all(|c| c == 'ä'));
        // Table cells and indented code keep their gaps.
        assert_eq!(
            outgoing("if up:\n\tpull()\ta\u{7}").unwrap(),
            "if up:\n    pull()    a"
        );
    }

    #[test]
    fn initials_skip_decoration() {
        assert_eq!(initial(" mara"), "M");
        assert_eq!(initial("[TAG] theo"), "T");
        assert_eq!(initial("…"), "?");
    }

    /// A line the backend kept, said `ago` seconds before now by its clock.
    fn kept_line(number: i64, ago: i64, from: &str, text: &str) -> KeptLine {
        KeptLine {
            number,
            at_ms: (Local::now().timestamp() - ago) * 1000,
            own: false,
            from: from.to_owned(),
            who: String::new(),
            text: text.to_owned(),
        }
    }

    fn texts(chat: &Chat) -> Vec<&str> {
        chat.entries().map(|entry| entry.text.as_str()).collect()
    }

    #[test]
    fn lines_said_before_you_came_go_ahead_of_what_you_saw() {
        let mut chat = Chat::default();
        chat.enter(5, "Lobby");
        chat.receive(incoming(Scope::Server, "Lukas", "restart at 4"), "Lobby");
        chat.receive(incoming(Scope::Channel, "Theo", "hi"), "Lobby");
        let version = chat.version;
        let added = chat.merge_kept(
            5,
            "Lobby",
            vec![
                kept_line(1, 3600, "Ada", "[b]an hour ago[/b]"),
                // The backend's clock runs ahead: still before what you saw.
                KeptLine {
                    own: true,
                    ..kept_line(2, -600, "Me", "just before")
                },
            ],
        );
        assert_eq!(added, 2);
        assert!(chat.version > version);
        assert_eq!(
            texts(&chat),
            ["an hour ago", "restart at 4", "just before", "hi"]
        );
        let read: Vec<_> = chat
            .entries()
            .filter(|entry| matches!(entry.kept, Kept::Read(_)))
            .collect();
        assert_eq!((read[0].place.as_str(), read[0].room), ("Lobby", 5));
        assert!(read[1].own, "your own line is yours");
        assert_eq!(
            chat.shown(Layout::Tabs).len(),
            3,
            "the channel tab shows them"
        );
        // Neither unread nor saved on this computer.
        assert_eq!(chat.unread(&Scope::Channel), 0);
        let saved: Vec<_> = chat.unsaved().into_iter().map(|entry| entry.text).collect();
        assert_eq!(saved, ["restart at 4", "hi"]);
    }

    #[test]
    fn a_line_you_saw_said_isnt_added_again_and_twice_stays_twice() {
        let mut chat = Chat::default();
        chat.enter(5, "Lobby");
        chat.receive(incoming(Scope::Channel, "Theo", "gg"), "Lobby");
        chat.receive(incoming(Scope::Channel, "Theo", "gg"), "Lobby");
        let lines = vec![
            kept_line(1, 30, "Theo", "gg"),
            kept_line(2, 0, "Theo", "gg"),
            kept_line(3, 0, "Theo", "gg"),
        ];
        // Two of them were seen here; the third was said once more before you came.
        assert_eq!(chat.merge_kept(5, "Lobby", lines.clone()), 1);
        assert_eq!(texts(&chat), ["gg", "gg", "gg"]);
        // Read again, nothing is added: every line has its number now.
        assert_eq!(chat.merge_kept(5, "Lobby", lines), 0);
        assert_eq!(chat.entries().count(), 3);
        // Another channel's lines with the same words are its own.
        chat.enter(6, "Games");
        assert_eq!(
            chat.merge_kept(6, "Games", vec![kept_line(4, 0, "Theo", "gg")]),
            1
        );
    }

    #[test]
    fn a_line_sent_to_be_kept_takes_the_number_it_was_kept_under() {
        let mut chat = Chat::default();
        chat.enter(5, "Lobby");
        let id = chat
            .receive(incoming(Scope::Channel, "Theo", "hello"), "Lobby")
            .unwrap()
            .id;
        chat.sending(id, 77);
        assert_eq!(chat.entries().last().unwrap().kept, Kept::Sending(77));
        chat.kept(77, Some(9));
        assert_eq!(chat.entries().last().unwrap().kept, Kept::Yes(9));
        // Renamed since, they're still the same line by its number.
        assert_eq!(
            chat.merge_kept(5, "Lobby", vec![kept_line(9, 0, "Theodor", "hello")]),
            0
        );
        let id = chat
            .receive(incoming(Scope::Channel, "Theo", "again"), "Lobby")
            .unwrap()
            .id;
        chat.sending(id, 78);
        chat.kept(78, None);
        assert_eq!(chat.entries().last().unwrap().kept, Kept::No);
    }

    #[test]
    fn the_order_is_the_same_after_a_restart() {
        let lines = vec![
            kept_line(1, 7200, "Ada", "before"),
            kept_line(2, 0, "Theo", "hi"),
        ];
        let mut first = Chat::default();
        first.enter(5, "Lobby");
        first.receive(incoming(Scope::Channel, "Theo", "hi"), "Lobby");
        first.merge_kept(5, "Lobby", lines.clone());
        assert_eq!(texts(&first), ["before", "hi"]);

        // What the disk kept comes back, and the backend's lines are read again.
        let stored = first
            .unsaved()
            .into_iter()
            .map(|entry| crate::chat_store::Stored {
                scope: entry.scope,
                kind: entry.kind,
                own: entry.own,
                from: entry.from,
                who: entry.who,
                place: entry.place,
                room: entry.room,
                text: entry.text,
                at: entry.at,
            })
            .collect();
        let mut second = Chat::default();
        second.enter(5, "Lobby");
        second.restore(crate::chat_store::Loaded {
            lines: stored,
            closed: vec![],
            tabs: vec![5],
        });
        assert_eq!(second.merge_kept(5, "Lobby", lines), 1);
        assert_eq!(texts(&second), ["before", "hi"]);
    }

    #[test]
    fn one_read_brings_in_a_conversations_worth() {
        let mut chat = Chat::default();
        chat.enter(5, "Lobby");
        let lines = (0..MERGED as i64 + 50)
            .map(|n| kept_line(n, 1000 - n, "Ada", &format!("line {n}")))
            .collect();
        assert_eq!(chat.merge_kept(5, "Lobby", lines), MERGED);
        assert_eq!(chat.entries().next().unwrap().text, "line 50", "the newest");
    }

    #[test]
    fn lines_missed_while_the_connection_was_down_go_between_by_their_time() {
        let mut chat = Chat::default();
        chat.enter(5, "Lobby");
        chat.receive(incoming(Scope::Channel, "Theo", "before the drop"), "Lobby");
        chat.entries.back_mut().unwrap().at -= 600;
        chat.rejoin();
        // A reconnect puts you back in the channel you were in.
        chat.enter(5, "Lobby");
        chat.receive(incoming(Scope::Channel, "Theo", "after"), "Lobby");
        let lines = vec![
            kept_line(1, 600, "Theo", "before the drop"),
            kept_line(2, 60, "Ada", "while you were gone"),
            kept_line(3, 0, "Theo", "after"),
        ];
        assert_eq!(chat.merge_kept(5, "Lobby", lines), 1);
        assert_eq!(
            texts(&chat),
            ["before the drop", "while you were gone", "after"]
        );
    }

    #[test]
    fn someone_the_tree_never_showed_is_written_back_to_by_the_client_they_wrote_from() {
        let mut chat = Chat::default();
        let bot = Incoming {
            sender: 9,
            who: "bot-uid".into(),
            ..incoming(
                Scope::Private("bot-uid".into()),
                "Rank Bot",
                "!help for commands",
            )
        };
        let line = chat.receive(bot, "Lobby").unwrap();
        assert_eq!(line.who, "bot-uid");
        let free = |_: u16| false;
        assert_eq!(chat.hidden_client("bot-uid", free), Some(9));
        // Nobody else's number: someone in the tree has it now.
        assert_eq!(chat.hidden_client("bot-uid", |client| client == 9), None);
        // A channel line says who wrote it too.
        let theo = Incoming {
            sender: 4,
            who: "theo-uid".into(),
            ..incoming(Scope::Channel, "Theo", "hi")
        };
        assert_eq!(chat.receive(theo, "Lobby").unwrap().who, "theo-uid");
        // Someone the tree showed who isn't in it any more has left.
        chat.present([("theo-uid".to_owned(), "Theo")]);
        chat.present([]);
        assert_eq!(chat.hidden_client("theo-uid", free), None);
        // A new connection numbers everyone again.
        chat.rejoin();
        assert_eq!(chat.hidden_client("bot-uid", free), None);
        chat.wrote("bot-uid", 12);
        assert_eq!(chat.hidden_client("bot-uid", free), Some(12));
        // Your own lines don't make you someone to write to.
        let own = Incoming {
            own: true,
            sender: 3,
            who: "me".into(),
            ..incoming(Scope::Channel, "Jan", "hello")
        };
        chat.receive(own, "Lobby");
        assert_eq!(chat.hidden_client("me", free), None);
    }

    #[test]
    fn your_answer_to_someone_the_server_doesnt_list_joins_their_conversation() {
        let base = Instant::now();
        let bot = Scope::Private("bot-uid".into());
        let mut chat = Chat::default();
        let line = Incoming {
            sender: 9,
            who: "bot-uid".into(),
            ..incoming(bot.clone(), "Rank Bot", "!help for commands")
        };
        chat.receive(line, "Lobby");
        // The connection knows them by their number alone, and by no name.
        let echo = |number: u16, text: &str| Incoming {
            own: true,
            peer: String::new(),
            ..incoming(Scope::Private(format!("#{number}")), "Jan", text)
        };
        send(&mut chat, bot.clone(), "!help", base);
        let line = chat.receive(echo(9, "!help"), "Lobby").unwrap();
        assert_eq!((&line.scope, line.place.as_str()), (&bot, "Rank Bot"));
        assert!(!chat.overdue(base + Duration::from_secs(3), "Jan"));
        assert_eq!((chat.entries().count(), chat.peers.len()), (2, 1));

        // Someone who left before it came back never wrote here: their words say who it was.
        let theo = Scope::Private("theo-uid".into());
        chat.open(theo.clone(), "Theo", true);
        send(&mut chat, theo.clone(), "you there?", base);
        let line = chat.receive(echo(4, "you there?"), "Lobby").unwrap();
        assert_eq!((&line.scope, line.place.as_str()), (&theo, "Theo"));

        // Their number passes to the next to write from it.
        chat.wrote("ines-uid", 9);
        assert_eq!(chat.hidden_client("bot-uid", |_| false), None);
        assert_eq!(chat.addressee("#9", "hi"), "ines-uid");
        // One who gave no uid is filed under the number itself.
        chat.wrote("#12", 12);
        assert_eq!(chat.addressee("#12", "hi"), "#12");
    }

    #[test]
    fn lines_are_drawn_again_when_someone_who_wrote_one_comes_or_goes() {
        let mut chat = Chat::default();
        let theo = Incoming {
            who: "theo-uid".into(),
            ..incoming(Scope::Channel, "Theo", "hi")
        };
        chat.receive(theo, "Lobby");
        chat.poke("mara-uid".into(), "Mara", true, "wake up");
        let mut drawn = |keys: &[&str]| {
            let before = chat.version;
            chat.present(keys.iter().map(|key| ((*key).to_owned(), "")));
            chat.version != before
        };
        assert!(!drawn(&["ines-uid"]), "Ines said nothing");
        assert!(drawn(&["ines-uid", "theo-uid"]));
        assert!(!drawn(&["theo-uid", "ines-uid"]), "Nobody moved");
        assert!(drawn(&["theo-uid", "mara-uid"]), "Whom you poked");
        assert!(drawn(&["mara-uid"]));
    }

    #[test]
    fn a_conversation_goes_by_the_name_someone_has_now() {
        let mut chat = Chat::default();
        let mara = Incoming {
            who: "mara-uid".into(),
            ..incoming(Scope::Private("mara-uid".into()), "Mara", "hi")
        };
        chat.receive(mara, "Lobby");
        let there = |name| {
            [
                ("mara-uid".to_owned(), name),
                ("theo-uid".to_owned(), "Theo"),
            ]
        };
        chat.present(there("Mara"));
        let before = chat.version;
        chat.present(there("Mara | away"));
        assert_eq!(chat.peer("mara-uid").unwrap().name, "Mara | away");
        assert_ne!(chat.version, before, "its tab is drawn again");
        assert!(
            chat.peer("theo-uid").is_none(),
            "nobody gets a tab for being there"
        );
        // Their lines keep the name they were said under.
        assert_eq!(chat.entries.iter().next().unwrap().from, "Mara");
    }

    #[test]
    fn teamspeak_links_to_people_and_channels_read_as_their_names() {
        assert_eq!(
            plain("ask [URL=client://7/l5r3Tk7NmeMVKu5Udzs+8wUVlCo=~Mara]Mara[/URL] first"),
            "ask Mara first"
        );
        assert_eq!(
            plain("meet in [URL=channelid://12]\"Raid night\"[/URL]"),
            "meet in \"Raid night\""
        );
        // Without a label, the name in the link, and never the address.
        assert_eq!(
            plain("[URL]client://7/l5r3Tk7NmeMVKu5Udzs+8wUVlCo=~Theo%20B[/URL] is here"),
            "Theo B is here"
        );
        assert_eq!(
            plain("[url=client://0/abc=~Ines][/url] joined"),
            "Ines joined"
        );
        assert_eq!(plain("[URL]channelid://3[/URL]"), "a channel");
        assert_eq!(plain("[URL=client://5/abc=][/URL]"), "someone");
        // Web links are as they were.
        assert_eq!(
            plain("[url=https://example.org]notes[/url]"),
            "notes (https://example.org)"
        );
        assert_eq!(plain("[URL]www.example.org[/URL]"), "www.example.org");
        assert_eq!(unescape("50%25 off %zz"), "50% off %zz");
    }

    #[test]
    fn a_restart_reopens_the_tabs_that_were_open_and_the_channel_you_are_in() {
        let line = |room: u64, place: &str, text: &str| Stored {
            scope: Scope::Channel,
            kind: Kind::Message,
            own: false,
            from: "Theo".into(),
            who: String::new(),
            place: place.into(),
            room,
            text: text.into(),
            at: Local::now().timestamp() - 3600,
        };
        let history = || Loaded {
            lines: vec![
                line(1, "Lobby", "a week ago"),
                line(2, "Raid night", "last night"),
                line(3, "AFK", "brb"),
                line(4, "Games", "gg"),
            ],
            closed: vec![],
            tabs: vec![2, 3],
        };
        let mut chat = Chat::default();
        chat.enter(4, "Games");
        chat.restore(history());
        let past: Vec<_> = chat.past().map(|room| room.id).collect();
        assert_eq!(past, [2, 3], "Not the Lobby: it had no tab any more");
        assert_eq!(texts(&chat).len(), 4, "Every line is still there");
        assert_eq!(
            chat.shown(Layout::Tabs)[0].text,
            "gg",
            "The channel you're in"
        );
        // What the disk gets back: the tabs now, once, and the one you're in among them.
        assert_eq!(chat.tabs(), Some(vec![2, 3, 4]));
        assert_eq!(chat.tabs(), None);
        // Going there from one of its lines in the feed brings the Lobby's tab back.
        chat.open(Scope::Past(1), "", false);
        assert_eq!(chat.past().count(), 3);
        assert_eq!(chat.tabs(), Some(vec![2, 3, 4, 1]));

        // A history from before tabs were kept opens none but the channel you're in.
        let mut chat = Chat::default();
        chat.enter(4, "Games");
        chat.restore(Loaded {
            tabs: vec![],
            ..history()
        });
        assert_eq!(chat.past().count(), 0);
        chat.enter(1, "Lobby");
        assert_eq!(chat.shown(Layout::Tabs)[0].text, "a week ago");
        // Nothing is handed to the disk before the history was brought back.
        let mut fresh = Chat::default();
        fresh.enter(1, "Lobby");
        fresh.receive(incoming(Scope::Channel, "Theo", "hi"), "Lobby");
        assert_eq!(fresh.tabs(), None);
    }

    #[test]
    fn the_server_welcome_shows_once_and_isnt_saved() {
        let mut chat = Chat::default();
        let words = vec![
            "Welcome to [B]Zirkumflex[/B], see [URL]https://zirkumflex.io/rules[/URL]".to_owned(),
            String::new(),
        ];
        assert!(chat.welcome("Zirkumflex", &words));
        let line = chat.entries().next().unwrap();
        assert_eq!(
            (line.scope.clone(), line.kind, line.own, line.from.as_str()),
            (Scope::Server, Kind::Notice, false, "Zirkumflex")
        );
        assert_eq!(
            line.text,
            "Welcome to Zirkumflex, see https://zirkumflex.io/rules"
        );
        assert!(!line.mention && line.who.is_empty());
        assert_eq!(
            chat.entries().count(),
            1,
            "An empty host message isn't a line"
        );
        // A connection that comes back says it again; it isn't shown twice.
        chat.rejoin();
        assert!(!chat.welcome("Zirkumflex", &words));
        assert_eq!(chat.entries().count(), 1);
        // It isn't kept on disk: the server says it again next time.
        chat.receive(incoming(Scope::Server, "Lukas", "restart at 4"), "Lobby");
        let saved: Vec<_> = chat.unsaved().into_iter().map(|line| line.text).collect();
        assert_eq!(saved, ["restart at 4"]);
        // The host message follows the welcome.
        let mut chat = Chat::default();
        chat.welcome(
            "Zirkumflex",
            &["hi".to_owned(), "Maintenance at 6".to_owned()],
        );
        assert_eq!(texts(&chat), ["hi", "Maintenance at 6"]);
    }
}
