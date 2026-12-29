//! Which conversations there are, which one you read and write in, and what is unread in each.

use std::collections::HashSet;

use super::text::mentions;
use super::{Chat, Filter, Kind, Layout, Parked, Peer, Room, Scope, Unread};

impl Chat {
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
        for Unread { scope, .. } in &mut self.unread {
            if *scope == Scope::Channel {
                *scope = Scope::Past(left);
            } else if *scope == Scope::Past(id) {
                *scope = Scope::Channel;
            }
        }
        // What is being written to the channel goes to the new one now, which the box then says.
        let waits = (self.target == Scope::Channel && !self.box_empty())
            || self.parked().any(|scope| *scope == Scope::Channel);
        self.written_in = self
            .written_in
            .or((left != 0).then_some(left))
            .filter(|_| waits);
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
        self.unread.retain(|unread| unread.scope != Scope::Past(id));
        if self.target == Scope::Past(id) {
            self.park(&Scope::Channel);
            self.target = Scope::Channel;
        }
        if self.filter == Filter::Only(Scope::Past(id)) {
            self.filter = Filter::Channel;
        }
        self.version += 1;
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

    /// Your name on the server now. Lines said before keep whether they named you then.
    pub fn set_me(&mut self, name: &str) {
        if self.me != name {
            self.me = name.to_owned();
            self.version += 1;
        }
    }

    /// Whether a line names you: someone else's message to the channel or the server.
    pub(super) fn names_me(&self, scope: &Scope, kind: Kind, own: bool, text: &str) -> bool {
        !own && kind == Kind::Message && !scope.is_private() && !mentions(text, &self.me).is_empty()
    }

    /// Keeps a tab for this person, under the name they go by now.
    pub(super) fn remember(&mut self, key: &str, name: &str) {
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
    pub(super) fn name_of(&self, key: &str) -> String {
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

    /// Shows a conversation and points the message box at it. A private one gets its tab. What
    /// was in the box waits with the conversation it was for, and what waited for this one
    /// comes back; only [`Chat::aim`] takes words along.
    pub fn open(&mut self, scope: Scope, name: &str) {
        self.list(&scope, name);
        // A narrowed feed widens rather than hide the conversation just asked for.
        if !self.filter.shows(&scope) {
            self.filter = Filter::All;
        }
        self.park(&scope);
        self.target = scope;
        self.everything = false;
    }

    /// Points the message box back at your channel, leaving what is shown as it is. What was in
    /// it waits with whom it was for.
    pub fn back_to_channel(&mut self) {
        self.park(&Scope::Channel);
        self.target = Scope::Channel;
    }

    /// Something is about to be written in the box: in an empty one it is for the channel you
    /// are in now.
    pub fn begin(&mut self) {
        if self.box_empty() && !self.parked().any(|scope| *scope == Scope::Channel) {
            self.written_in = None;
        }
    }

    /// Whether the box holds something for your channel that was begun in another one.
    pub fn moved(&self) -> bool {
        self.target == Scope::Channel
            && !self.box_empty()
            && self.here != 0
            && self.written_in.is_some_and(|room| room != self.here)
    }

    /// Puts text back in the empty box that was begun on an earlier connection, in channel
    /// `room` if it was for the channel.
    pub fn bring_back(&mut self, scope: Scope, name: &str, text: String, room: u64) {
        if !self.box_empty() {
            return;
        }
        if scope == Scope::Channel {
            self.written_in = (room != 0).then_some(room);
        }
        self.list(&scope, name);
        self.target = scope;
        self.draft = text;
    }

    /// Whether nothing waits in the message box, neither words nor files.
    pub fn box_empty(&self) -> bool {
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

    /// Points the box of One Feed, or of Tabs' All tab, at a conversation chosen for it. Whatever
    /// is in it goes along: that is how you choose where it goes. Empty, the box takes up what
    /// was put aside for that conversation. Nothing goes along to a channel you have left, which
    /// can't be written to: it waits for whoever it was for.
    pub(super) fn point(&mut self, scope: Scope) {
        if self.box_empty() || matches!(scope, Scope::Past(_)) {
            self.park(&scope);
        } else if scope != self.target {
            // It is for them now, and no longer what was put aside for somebody.
            self.returned = None;
        }
        self.target = scope;
    }

    /// Puts the box's text and files aside for the conversation they were for, and takes out
    /// what was put aside for `next`.
    pub(super) fn park(&mut self, next: &Scope) {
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
            self.park(&to);
            self.target = to;
        }
        self.filter = filter;
    }

    /// One Feed shows this conversation alone, and writes to it where it can be written to and
    /// nothing is being written to someone else.
    pub fn narrow(&mut self, scope: Scope) {
        if matches!(scope, Scope::Channel | Scope::Private(_)) && self.unwritten() {
            self.park(&scope);
            self.target = scope.clone();
        }
        self.filter = Filter::Only(scope);
    }

    pub fn close_peer(&mut self, key: &str) {
        self.peers.retain(|peer| peer.key != key);
        self.unread
            .retain(|unread| unread.scope != Scope::Private(key.to_owned()));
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
            .find(|unread| unread.scope == *scope)
            .map_or(0, |unread| unread.count)
    }

    pub fn unread_private(&self) -> u32 {
        self.unread
            .iter()
            .filter(|unread| unread.scope.is_private())
            .map(|unread| unread.count)
            .sum()
    }

    pub fn unread_public(&self) -> u32 {
        self.unread
            .iter()
            .filter(|unread| !unread.scope.is_private())
            .map(|unread| unread.count)
            .sum()
    }

    /// Counts the newest line of a conversation as unread.
    pub fn mark_unread(&mut self, scope: &Scope) {
        match self.unread.iter_mut().find(|unread| unread.scope == *scope) {
            Some(unread) => unread.count = unread.count.saturating_add(1),
            None => {
                let newest = self.entries.iter().rev();
                let first = newest
                    .filter(|entry| entry.scope == *scope)
                    .map(|entry| entry.id)
                    .next()
                    .unwrap_or(self.next);
                self.unread.push(Unread {
                    scope: scope.clone(),
                    count: 1,
                    first,
                });
            }
        }
    }

    /// The line what is new on screen starts with: the first unread one, or the one that was
    /// when it was last read ([`Chat::mark_seen`]).
    pub fn new_line(&self, layout: Layout) -> Option<u64> {
        let first: Vec<u64> = (self.unread.iter())
            .filter(|unread| self.shows(layout, &unread.scope))
            .map(|unread| unread.first)
            .collect();
        if first.is_empty() {
            return self.fresh;
        }
        self.entries
            .iter()
            .map(|entry| entry.id)
            .find(|id| first.contains(id))
    }

    /// Nothing on screen is new any more: you wrote there, or turned to something else.
    pub fn all_known(&mut self) {
        self.fresh = None;
    }

    /// The first unread private line `layout` has on screen.
    pub fn first_private(&self, layout: Layout) -> Option<u64> {
        let first: Vec<u64> = (self.unread.iter())
            .filter(|unread| unread.scope.is_private() && self.shows(layout, &unread.scope))
            .map(|unread| unread.first)
            .collect();
        self.entries
            .iter()
            .map(|entry| entry.id)
            .find(|id| first.contains(id))
    }

    /// Unread lines among what `layout` has on screen: those that came while you read back.
    pub fn unread_shown(&self, layout: Layout) -> u32 {
        self.unread
            .iter()
            .filter(|unread| self.shows(layout, &unread.scope))
            .map(|unread| unread.count)
            .sum()
    }

    /// Clears what `layout` has on screen. True when that changed a count.
    pub fn mark_seen(&mut self, layout: Layout) -> bool {
        if !(self.unread.iter()).any(|unread| self.shows(layout, &unread.scope)) {
            return false;
        }
        self.fresh = self.new_line(layout);
        let mut unread = std::mem::take(&mut self.unread);
        unread.retain(|unread| !self.shows(layout, &unread.scope));
        self.unread = unread;
        true
    }
}
