//! Lines that come in: from people, from the server, and pokes.

use chrono::Local;

use super::records::Kept;
use super::text::plain;
use super::{Chat, Entry, Incoming, Kind, LIMIT, Room, Scope, Sent, clock};

impl Chat {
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
    pub(super) fn addressee(&self, key: &str, text: &str) -> String {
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
    pub(super) fn add_in(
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
        if self.entries.len() > LIMIT + self.extra {
            self.entries.pop_front();
        }
        self.entries.back_mut().expect("just pushed")
    }
}
