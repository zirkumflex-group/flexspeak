//! Lines as they are kept: on this computer, and come back from the server's shared history.

use chrono::{Local, TimeZone};

use super::text::plain;
use super::{Chat, Entry, Kind, LIMIT, MERGED, Room, SAME_LINE_SECONDS, Scope};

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

impl Chat {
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
}
