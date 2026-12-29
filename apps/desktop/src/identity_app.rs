//! Being known again on a server. A server knows you by your identity, and somebody who comes
//! from TeamSpeak has their groups and permissions there under the one TeamSpeak uses. Under
//! Flexspeak's own they are a guest, and nothing about that says why.
//!
//! So a server that has you in no group but everybody's is looked at a moment after you arrive.
//! Where TeamSpeak is on this computer, or identities were brought over from it before, a card
//! asks whether you used it there, brings the right identity over and goes back in with it. What
//! came of that is said on the same card. Nothing of TeamSpeak's is read before you ask for it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tsclientlib::Identity;

use crate::hub::SessionId;
use crate::onboarding::address_key;
use crate::{
    App, Message, ServerSession, Task, alerts::Source, client, file_words, identities, settings,
    ts6_import,
};

/// How long after arriving a server has told which groups you are in, all of them.
const SETTLED: Duration = Duration::from_secs(2);
/// How long it is waited for where it takes longer.
const PATIENCE: Duration = Duration::from_secs(20);
/// How long the good news stays.
const GOOD_NEWS: Duration = Duration::from_secs(12);

#[derive(Debug, Clone)]
pub enum Msg {
    /// Goes back in with the identity TeamSpeak uses on this server.
    Use(SessionId),
    Found(SessionId, Result<Found, String>, Vec<identities::Kept>),
    /// You haven't used TeamSpeak there, and aren't asked again.
    NewThere(SessionId),
    /// Opens the server's dialog on the list of identities.
    Choose(SessionId),
    Close(SessionId),
}

/// The identities brought over, and which of them is yours on the server that was asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub imported: identities::Imported,
    /// The one its bookmark uses, else the one TeamSpeak uses where none is chosen.
    pub yours: Option<String>,
}

/// Whether a server knows you, and where the interface is with that.
#[derive(Debug, Default)]
pub struct Recognition {
    /// Since when it is looked at which groups you are in there.
    since: Option<Instant>,
    pub card: Card,
}

/// What the card about it says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Card {
    #[default]
    None,
    /// You are a guest there, and may not have to be.
    Guest,
    /// What TeamSpeak has is being read.
    Reading,
    /// It couldn't be, and why.
    Failed(String),
    /// You are on the way back in as somebody else. The strip over the server says so.
    Changing,
    /// The server knows you again. Closes by itself.
    Known(Instant),
    /// It doesn't, under the identity you came back with either.
    Stranger,
}

impl Recognition {
    /// You arrived: what the server has you as is looked at in a moment. After a dropped
    /// connection it is what it was before, unless you came back as somebody else.
    pub(crate) fn arrived(&mut self, back: bool, now: Instant) {
        if !back || self.changing() {
            self.since = Some(now);
        }
    }

    /// The new connection is there because you go by another identity from now on.
    pub fn changing(&self) -> bool {
        self.card == Card::Changing
    }
}

/// Whether the card stays away from a server you go by this identity on from now on. Choosing
/// one answers what it asks: under Flexspeak's own there is nobody else you'd be, and under
/// another you want to be known.
pub(crate) fn new_there_as(server: &settings::Server, identity: &str) -> bool {
    if server.identity == identity {
        server.new_there
    } else {
        identity.is_empty()
    }
}

/// Which of these identities is yours on this server: the one its bookmark in TeamSpeak uses,
/// else the one TeamSpeak uses where none is chosen.
pub(crate) fn yours_at(
    databases: &[PathBuf],
    imported: &identities::Imported,
    address: &str,
) -> Option<String> {
    let (taken, _) = ts6_import::read(databases);
    let mut bookmarks = taken.bookmarks.iter().map(|(_, bookmark)| bookmark);
    let bookmark = bookmarks.find(|bookmark| bookmark.address == address);
    bookmark
        .and_then(|bookmark| imported.items.get(&bookmark.identity))
        .or(imported.usual.as_ref())
        .cloned()
}

/// Brings over every identity these databases have, and tells which is yours on this server.
fn find(databases: &[PathBuf], folder: &Path, address: &str) -> Result<Found, String> {
    let imported = identities::from_databases(databases)
        .and_then(|found| identities::keep(folder, found))
        .map_err(|error| file_words::sentence(&error))?;
    if imported.added.is_empty() && imported.known.is_empty() {
        return Err(identities::NONE_THERE.into());
    }
    let yours = yours_at(databases, &imported, address);
    Ok(Found { imported, yours })
}

impl ServerSession {
    /// Whether the server has you in no group but the ones everybody is in. `None` until it has
    /// said, and on one that doesn't show its groups.
    pub(crate) fn guest(&self) -> Option<bool> {
        let mut members = self.state.channels.iter().flat_map(|c| &c.members);
        let me = members.find(|member| member.is_self)?;
        let everybodys = |groups: &[client::Group], id: u64| {
            let group = groups.iter().find(|group| group.id == id)?;
            Some(group.default)
        };
        if me.server_groups.is_empty() {
            return None;
        }
        for id in &me.server_groups {
            if !everybodys(&self.state.server_groups, *id)? {
                return Some(false);
            }
        }
        // A group in the channel you arrive in is one it gave you too.
        Some(everybodys(&self.state.channel_groups, me.channel_group).unwrap_or(true))
    }
}

impl App {
    pub(crate) fn update_identity(&mut self, msg: Msg) -> Task {
        match msg {
            Msg::Use(id) => return self.find_yours(id),
            Msg::Found(id, found, kept) => self.yours_found(id, found, kept),
            Msg::NewThere(id) => {
                self.new_there(id);
                self.close_recognition(id);
            }
            Msg::Choose(id) => {
                self.close_recognition(id);
                self.choose_identity(id);
            }
            Msg::Close(id) => self.close_recognition(id),
        }
        Task::none()
    }

    fn close_recognition(&mut self, id: SessionId) {
        if let Some(session) = self.session_mut(id) {
            session.recognition.card = Card::None;
        }
    }

    /// Whether you may be known on this server under another identity than the one in use, so
    /// that asking is worth it.
    fn may_be_known(&self, session: &ServerSession) -> bool {
        let kept = self.identities.kept.len();
        let others = if session.identity.is_none() {
            kept > 0 || !self.identities.teamspeak.is_empty()
        } else {
            kept > 1
        };
        others
            && !self.loopback
            && !session.stopping
            && self
                .saved_at(&session.address)
                .is_some_and(|server| !server.new_there)
    }

    /// Looks at the servers you have just arrived on, each second.
    pub(crate) fn recognize(&mut self, now: Instant) {
        for index in 0..self.sessions.len() {
            let session = &self.sessions[index];
            if let Card::Known(until) = session.recognition.card
                && now >= until
            {
                self.sessions[index].recognition.card = Card::None;
                continue;
            }
            let Some(since) = session.recognition.since.filter(|_| session.connected) else {
                continue;
            };
            let waited = now.saturating_duration_since(since);
            if waited < SETTLED {
                continue;
            }
            let guest = session.guest();
            if guest.is_none() && waited < PATIENCE {
                continue;
            }
            let card = match (&session.recognition.card, guest) {
                // Back under Flexspeak's own on purpose, there is nothing to choose better.
                (Card::Changing, Some(true)) if session.identity.is_none() => Card::None,
                (Card::Changing, Some(true)) => Card::Stranger,
                (Card::Changing, Some(false)) => Card::Known(now + GOOD_NEWS),
                (Card::Changing, None) => Card::None,
                (Card::None, Some(true)) if self.may_be_known(session) => Card::Guest,
                (card, _) => card.clone(),
            };
            tracing::info!(
                target: "flexspeak::connection",
                session = session.id.0,
                guest = ?guest,
                own_identity = session.identity.is_none(),
                asked = card == Card::Guest,
                "who the server has you as"
            );
            let recognition = &mut self.sessions[index].recognition;
            recognition.since = None;
            recognition.card = card;
        }
    }

    /// The server didn't let you do something. As a guest it is worth asking again whether you
    /// have to be one, though the card was closed.
    pub(crate) fn denied(&mut self, id: SessionId) {
        let Some(session) = self.session(id) else {
            return;
        };
        if session.recognition.card == Card::None
            && session.guest() == Some(true)
            && self.may_be_known(session)
            && let Some(session) = self.session_mut(id)
        {
            session.recognition.card = Card::Guest;
        }
    }

    /// Reads which identity TeamSpeak uses on this server. With no TeamSpeak here, or an
    /// identity from it in use already, you choose from those there are.
    fn find_yours(&mut self, id: SessionId) -> Task {
        let databases = self.identities.teamspeak.clone();
        let folder = self.identities.folder.clone();
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        if session.recognition.card == Card::Reading {
            return Task::none();
        }
        let (Some(folder), false, None) = (folder, databases.is_empty(), &session.identity) else {
            return self.update_identity(Msg::Choose(id));
        };
        session.recognition.card = Card::Reading;
        let address = address_key(&session.address);
        Task::Perform(Box::new(move || {
            let found = find(&databases, &folder, &address);
            let kept = identities::list(&folder);
            Message::Identity(Msg::Found(id, found, kept))
        }))
    }

    fn yours_found(
        &mut self,
        id: SessionId,
        found: Result<Found, String>,
        kept: Vec<identities::Kept>,
    ) {
        self.identities.kept = kept;
        let found = match found {
            Ok(found) => found,
            Err(why) => {
                tracing::warn!("TeamSpeak's identity for a server can't be brought over: {why}");
                if let Some(session) = self.reading(id) {
                    session.recognition.card = Card::Failed(why);
                }
                return;
            }
        };
        tracing::info!(
            added = found.imported.added.len(),
            known = found.imported.known.len(),
            yours = found.yours.is_some(),
            "TeamSpeak identities brought over for a server"
        );
        self.identities.items.extend(found.imported.items);
        self.relink();
        if self.reading(id).is_none() {
            return;
        }
        match found.yours {
            Some(yours) => self.come_back_as(id, &yours),
            None => {
                self.close_recognition(id);
                self.choose_identity(id);
            }
        }
    }

    /// The server whose card waits for what TeamSpeak has.
    fn reading(&mut self, id: SessionId) -> Option<&mut ServerSession> {
        self.session_mut(id)
            .filter(|session| session.recognition.card == Card::Reading)
    }

    /// Saves this identity for the server, and goes back in with it.
    fn come_back_as(&mut self, id: SessionId, identity: &str) {
        self.change_server(id, |server| identity.clone_into(&mut server.identity));
        self.change_identity(id, identity);
    }

    /// Doesn't ask on this server again.
    fn new_there(&mut self, id: SessionId) {
        self.change_server(id, |server| server.new_there = true);
    }

    fn change_server(&mut self, id: SessionId, change: impl FnOnce(&mut settings::Server)) {
        let Some(address) = self
            .session(id)
            .map(|session| address_key(&session.address))
        else {
            return;
        };
        let mut servers = self.servers.clone();
        let mut all = servers.iter_mut();
        if let Some(server) = all.find(|server| address_key(&server.address) == address) {
            change(server);
            self.set_servers(servers);
        }
    }

    /// Opens the dialog of the server this connection is to, with the list of identities open.
    fn choose_identity(&mut self, id: SessionId) {
        let session = self.session(id);
        let index = session.and_then(|session| self.saved_index(&session.address));
        if let Some(index) = index {
            let _ = self.update(Message::EditIdentity(index));
        }
    }

    /// The identity with this id to connect with; Flexspeak's own for an empty one.
    fn identity_named(&self, id: &str) -> anyhow::Result<Identity> {
        if !id.is_empty() {
            return self.identities.load(id);
        }
        // Tests don't make an identity in this computer's own folder.
        if cfg!(test) {
            return Ok(Identity::create());
        }
        client::load_identity()
    }

    /// Goes by this identity on a server you are on, which takes a new connection. The window
    /// stays as it is meanwhile, and you come back to the channel you are in.
    pub(crate) fn change_identity(&mut self, id: SessionId, identity: &str) {
        let loaded = match self.identity_named(identity) {
            Ok(loaded) => loaded,
            Err(error) => {
                tracing::warn!("An identity can't be used: {error:#}");
                let why = file_words::sentence(&error);
                if let Some(session) = self.session_mut(id) {
                    session.recognition.card = Card::Failed(why);
                }
                return;
            }
        };
        let key = (!identity.is_empty()).then(|| loaded.key().to_pub());
        tracing::info!(
            target: "flexspeak::connection",
            session = id.0,
            own_identity = key.is_none(),
            "changing the identity"
        );
        self.alerts.begin(Source::Worker);
        let sent = self.send_to(id, client::Command::Identity(client::NewIdentity(loaded)));
        if let Some(session) = self.session_mut(id).filter(|_| sent) {
            session.identity = key;
            session.recognition = Recognition {
                since: None,
                card: Card::Changing,
            };
        }
    }

    /// What the identity you use on a server is called.
    pub(crate) fn identity_on(&self, session: &ServerSession) -> String {
        self.saved_at(&session.address)
            .and_then(|server| self.identities.name(&server.identity))
            .unwrap_or_else(|| identities::OWN.into())
    }
}
