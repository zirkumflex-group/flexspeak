//! Your own lines: sent, on their way, refused, and the files that wait to go with one.

use std::time::Instant;

use super::records::Kept;
use super::text::plain;
use super::{Chat, ECHO_LATE, ECHO_WAIT, Entry, Kind, Parked, Scope, Sent, clock};

impl Chat {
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
        // Put back, it is still for the channel you were in then.
        let begun = (lost.scope == Scope::Channel && lost.room != 0).then_some(lost.room);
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
                self.written_in = begun.or(self.written_in);
                return None;
            }
        } else {
            match self.parked.iter_mut().find(|kept| kept.scope == lost.scope) {
                Some(kept) if !kept.text.trim().is_empty() => {}
                Some(kept) => {
                    kept.text = lost.draft;
                    self.written_in = begun.or(self.written_in);
                    return None;
                }
                None => {
                    self.parked.push(Parked {
                        scope: lost.scope,
                        text: lost.draft,
                        files: Vec::new(),
                    });
                    self.written_in = begun.or(self.written_in);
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

    /// The line `id` was sent to the backend's channel history under `key`.
    pub fn sending(&mut self, id: u64, key: u128) {
        if let Some(entry) = self.entries.iter_mut().rev().find(|entry| entry.id == id) {
            entry.kept = Kept::Sending(key);
        }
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

    /// Points the message box at a conversation chosen for what is in it, which goes along.
    /// What is shown stays as it is.
    pub fn aim(&mut self, scope: Scope, name: &str) {
        if let Scope::Private(key) = &scope {
            self.remember(key, name);
        }
        self.point(scope);
    }
}
