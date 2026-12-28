//! Settings > Whisper and whispering itself, on the app's side: the lists being edited or
//! imported, what starts a whisper, and on which server.
//!
//! A whisper that can't reach anybody is still a whisper: while its key is held, what you say
//! goes nowhere, and the card over the voice buttons says why. It never falls back to the
//! channel, which would tell everyone there what was meant for one person.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use crate::extras::Extra;
use crate::ts3_import::Found;
use crate::whisper::{self, Entry, Going, Group, GroupKind, Key, List, Scope, Target, Whom};
use crate::{App, Task, client, file_words, hub, lyl, settings, shortcuts};

/// The place the list being edited records its key under, which no saved list has.
pub const EDITOR: usize = usize::MAX;
/// What a list goes by while nobody is on it.
const NOBODY: &str = "New list";

#[derive(Debug, Clone)]
pub struct Editor {
    /// The saved list being changed; `None` for a new one.
    pub index: Option<usize>,
    /// The list as it will be saved, but for its name: that is empty while it goes by who is on
    /// it.
    pub list: List,
    /// Whom it was for as it was opened. They stay on top, so no row moves as it is ticked.
    pub before: Whom,
    /// The name it was saved with, if it went by who is on it. It stays for as long as they do.
    went_by: Option<String>,
    /// The server whose people, channels and groups it is offered, whatever is on screen by now.
    from: Option<hub::SessionId>,
    /// Its server was chosen, or saved with it. That of a new list follows what is picked.
    placed: bool,
    /// It was for one server as it opened.
    bound: bool,
    /// What it was on the other tab, to have it back.
    aside: Option<Side>,
    /// What is typed to find somebody.
    pub query: String,
    pub error: Option<String>,
    pub remove_armed: bool,
}

/// Whom a list is for on one of the editor's two tabs, and on which server.
#[derive(Debug, Clone)]
struct Side {
    to: Whom,
    server: String,
    server_uid: String,
}

#[derive(Debug, Clone, Default)]
pub struct Import {
    pub found: Vec<Candidate>,
    /// Why a file couldn't be read, or that nothing was found.
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub found: Found,
    pub picked: bool,
}

/// A whisper in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whispering {
    /// Where it goes; `None` while it can't reach anybody.
    pub server: Option<hub::SessionId>,
    /// Which list it is, or the reply. `None` for someone or a channel picked from a menu.
    pub key: Option<Key>,
    /// The list's name, or theirs.
    pub name: String,
    target: Arc<Target>,
    /// Why it can't reach anybody.
    trouble: Option<String>,
    /// Ends when its key is let go, rather than by Stop.
    pub held: bool,
}

/// Who whispered to you last, for whispering back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whisperer {
    pub server: hub::SessionId,
    id: u16,
    uid: String,
    pub name: String,
}

/// What the card over the voice buttons says while you whisper.
pub struct Status {
    pub name: String,
    pub detail: String,
    /// Somebody may hear you.
    pub reaches: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    New,
    /// A new list for these, from their menu.
    NewWith(Vec<Entry>),
    /// Puts these on a saved list or takes them off it, from their menu.
    Put {
        list: usize,
        who: Vec<Entry>,
        on: bool,
    },
    Edit(usize),
    Name(String),
    /// The address of the server the list is for; empty for any.
    Server(String),
    Toggle(bool),
    Query(String),
    /// Return in the search.
    QueryEntered,
    /// Puts somebody or a channel on the list, or takes them off it.
    Tick(Entry),
    /// Whether the channel at this path is meant with those under it.
    Subchannels(String, bool),
    /// Whispers to a group from here on, or back to people and channels.
    ToGroup(bool),
    /// This group, and the address of the server it is one of.
    Group {
        server: String,
        kind: GroupKind,
        id: u64,
    },
    Scope(usize),
    Save,
    Cancel,
    Delete,
    Accept(bool),
    Duck(bool),
    Stop,
    /// Whispers to these people until stopped, from their menu.
    To(Vec<u16>),
    /// The same for a channel.
    ToChannel(u64),
    ImportOpen,
    /// The lists in TeamSpeak's settings.
    ImportFound(Vec<Found>),
    ImportChoose,
    ImportFiles(Vec<PathBuf>),
    ImportPick(usize, bool),
    ImportConfirm,
    ImportCancel,
}

impl App {
    /// The addresses of the servers a list can be for: the saved ones, those you are on, and its
    /// own whether it's saved or not. An empty one is any server. A list for a server's group
    /// has a server, unless it is an older one without.
    pub(crate) fn whisper_servers(&self, list: &List) -> Vec<String> {
        let own = list.server.trim();
        let any = numbered_group(list).is_none_or(|id| id != 0 && own.is_empty());
        let saved = self.servers.iter().map(|server| server.address.trim());
        let on = self.sessions.iter().filter(|_| !self.loopback);
        let on = on.map(|session| session.address.trim());
        let mut servers: Vec<String> = any.then(String::new).into_iter().collect();
        for address in saved.chain(on).chain([own]) {
            let known = |known: &String| known.eq_ignore_ascii_case(address);
            if !address.is_empty() && !servers.iter().any(known) {
                servers.push(address.to_owned());
            }
        }
        servers
    }

    /// The name a list's server is shown by.
    pub(crate) fn whisper_server_name(&self, address: &str) -> String {
        let address = address.trim();
        if address.is_empty() {
            return "Any server".into();
        }
        let saved = self
            .servers
            .iter()
            .find(|server| server.address.trim().eq_ignore_ascii_case(address))
            .map(settings::Server::title);
        let on = || {
            let mut sessions = self.sessions.iter();
            sessions
                .find(|session| session.address.trim().eq_ignore_ascii_case(address))
                .map(crate::ServerSession::title)
        };
        saved.or_else(on).unwrap_or(address).to_owned()
    }

    /// The server whose people, channels and groups the list being edited is offered.
    pub(crate) fn whisper_source(&self) -> Option<&crate::ServerSession> {
        let editor = self.whisper_editor.as_ref()?;
        let up = |session: &&crate::ServerSession| {
            session.connected && !session.stopping && !self.loopback
        };
        let from = editor.from.and_then(|id| self.session(id)).filter(up);
        from.or_else(|| self.session(self.whisper_server(&editor.list)?))
    }

    /// Whether there is more than one server a list could be for.
    pub(crate) fn whisper_servers_differ(&self, list: &List) -> bool {
        let servers = self.whisper_servers(list);
        servers.iter().filter(|server| !server.is_empty()).count() > 1
    }

    /// Whether the editor asks which server its list is for. A new one goes by what is picked, so
    /// that is only a question on several at once, or if it was for one already.
    pub(crate) fn whisper_asks_server(&self, editor: &Editor) -> bool {
        let on = self.rail_sessions().filter(|session| session.connected);
        self.whisper_servers_differ(&editor.list) && (editor.bound || on.count() > 1)
    }

    /// What a list goes by while nobody has named it: who is on it, or its group.
    pub(crate) fn whisper_called(&self, list: &List) -> String {
        let called = match &list.to {
            Whom::Listed(entries) => whisper::called(entries),
            Whom::Group(group) if group.unchosen() => String::new(),
            Whom::Group(group) => {
                let server = self.whisper_server(list).and_then(|id| self.session(id));
                group_name(server.map(|server| &server.state), group)
            }
        };
        if called.is_empty() {
            NOBODY.into()
        } else {
            called
        }
    }

    /// Whether a list goes by who is on it, rather than by a name somebody gave it.
    pub(crate) fn whisper_unnamed(&self, list: &List) -> bool {
        list.name.trim() == self.whisper_called(list)
    }

    /// A list's key, or the reply's, as the shortcut rows show it.
    pub(crate) fn whisper_key(&self, binding: shortcuts::Binding) -> String {
        match binding {
            shortcuts::Binding::Whisper(Key::List(EDITOR)) => self
                .whisper_editor
                .as_ref()
                .map(|editor| editor.list.key.clone())
                .unwrap_or_default(),
            shortcuts::Binding::Whisper(key) => self.whisper.shortcut(key).to_owned(),
            other => self.keybind_draft.get(other).to_owned(),
        }
    }

    /// Another app holds this shortcut. The list being edited has its saved one, until another
    /// is recorded.
    pub(crate) fn shortcut_taken(&self, binding: shortcuts::Binding) -> bool {
        let list = |index| shortcuts::Binding::Whisper(Key::List(index));
        let editor = self.whisper_editor.as_ref();
        let edited = editor.filter(|_| binding == list(EDITOR));
        let saved = edited.and_then(|editor| editor.index).map_or(binding, list);
        let key = self.whisper_key(saved);
        self.taken_shortcuts.contains(&saved)
            && !key.trim().is_empty()
            && key == self.whisper_key(binding)
    }

    /// You are whispering on the server shown.
    pub(crate) fn whispering_here(&self) -> bool {
        let server = self.whispering.as_ref().and_then(|w| w.server);
        server.is_some() && server == self.active
    }

    /// What a list whispers to, in a few words, with its group's name if its server says it.
    pub(crate) fn whisper_summary(&self, list: &List) -> String {
        match &list.to {
            Whom::Group(group) => match self.whisper_server(list).and_then(|id| self.session(id)) {
                Some(server) => group_title(&server.state, group),
                None => group.title(),
            },
            Whom::Listed(_) => list.summary(),
        }
    }

    /// The channels a whisper goes to on the server shown, and the people there who hear it,
    /// while one is going on there.
    pub(crate) fn whisper_reach(&self) -> Option<(Vec<u64>, Vec<u16>)> {
        let whispering = self.whispering.as_ref()?;
        let server = self
            .session(whispering.server?)
            .filter(|server| Some(server.id) == self.active)
            .filter(|server| server.connected && !server.muted && !server.deafened)?;
        let (channels, clients, own) = nodes(&server.state);
        let to = whisper::resolve(&whispering.target, &channels, &clients, own);
        let people = whisper::hearers(&to, &channels, &clients, own).unwrap_or_default();
        Some(match to {
            whisper::Resolved::Listed { channels, .. } => (channels, people),
            whisper::Resolved::Group { .. } => (Vec::new(), people),
        })
    }

    /// What the whisper going on is called, and who hears it, or why nobody does.
    pub(crate) fn whisper_status(&self) -> Option<Status> {
        let whispering = self.whispering.as_ref()?;
        let status = |detail: String, reaches: bool| {
            Some(Status {
                name: whispering.name.clone(),
                detail,
                reaches,
            })
        };
        if let Some(trouble) = &whispering.trouble {
            return status(trouble.clone(), false);
        }
        let server = self.session(whispering.server?)?;
        if !server.connected {
            return status("Reconnecting…".into(), false);
        }
        if server.muted || server.deafened {
            let how = if server.deafened { "deafened" } else { "muted" };
            return status(format!("You're {how}, so nobody hears you"), false);
        }
        if let Some(missing) = server.voiceless() {
            return status(format!("{missing}, so nobody hears you"), false);
        }
        let (channels, clients, own) = nodes(&server.state);
        let to = whisper::resolve(&whispering.target, &channels, &clients, own);
        let on = if self.active == Some(server.id) {
            String::new()
        } else {
            format!(" on {}", server.title())
        };
        let Some(hearers) = whisper::hearers(&to, &channels, &clients, own) else {
            return status(format!("Channel commanders{on}"), true);
        };
        let names: Vec<&str> = server
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .filter(|member| hearers.contains(&member.id))
            .map(|member| member.name.as_str())
            .collect();
        let entries = match &*whispering.target {
            Target::List(list) => list.to.entries(),
            Target::Person { .. } | Target::Nobody => &[],
        };
        // The name right above says it already.
        let named = || {
            let person = |entry: &Entry| matches!(entry, Entry::Client { .. });
            names.len() == entries.len()
                && entries.iter().all(person)
                && names.iter().all(|name| whispering.name.contains(name))
        };
        match (names.as_slice(), &*whispering.target) {
            ([], Target::Person { .. }) => status("Not on the server right now".into(), false),
            ([], Target::List(list)) if list.to == Whom::Listed(Vec::new()) => {
                status("Nobody is on this list yet".into(), false)
            }
            ([], _) => status(format!("Nobody it reaches is here{on}"), false),
            ([_], Target::Person { .. }) => status(format!("Only they hear you{on}"), true),
            _ if named() => status(format!("Only they hear you{on}"), true),
            ([one], _) => status(format!("{one} hears you{on}"), true),
            ([one, two], _) => status(format!("{one} and {two} hear you{on}"), true),
            (more, _) => status(format!("{} people hear you{on}", more.len()), true),
        }
    }

    /// The server a list is for: the one on screen if it can be, whichever one is connected
    /// otherwise. Your voice goes to every server you are unmuted on, whatever is on screen, and
    /// so does a whisper. One for any server goes where somebody on it is.
    pub(crate) fn whisper_server(&self, list: &List) -> Option<hub::SessionId> {
        let up = |session: &&crate::ServerSession| {
            session.connected && !session.stopping && !self.loopback
        };
        let shown = self.sessions.iter().filter(|s| Some(s.id) == self.active);
        let mut servers: Vec<&crate::ServerSession> = Vec::new();
        for server in shown.chain(self.rail_sessions()).filter(up) {
            let known = servers.iter().any(|known| known.id == server.id);
            if !known && list.for_server(&server.address) {
                servers.push(server);
            }
        }
        let entries = list.to.entries();
        let there = match servers.len() {
            0 | 1 => None,
            _ => (servers.iter()).find(|server| any_there(&server.state, entries)),
        };
        there.or(servers.first()).map(|server| server.id)
    }

    /// A whisper key pressed or let go.
    pub(crate) fn whisper_shortcut(&mut self, key: Key, pressed: bool) {
        let toggle = match key {
            Key::List(index) => self.whisper.lists.get(index).is_some_and(|l| l.toggle),
            Key::Reply => false,
        };
        let same = self.whispering.as_ref().filter(|w| w.key == Some(key));
        let (same, held) = (same.is_some(), same.is_some_and(|w| w.held));
        match (toggle, pressed) {
            (true, true) if same => self.stop_whisper(),
            (true, true) => self.start_whisper(key, false),
            (true, false) => {}
            // Windows repeats the press while the key is down.
            (false, true) if !held => self.start_whisper(key, true),
            (false, false) if same => self.stop_whisper(),
            (false, _) => {}
        }
    }

    pub(crate) fn start_whisper(&mut self, key: Key, held: bool) {
        let nobody = |trouble: String| (None, Target::Nobody, Some(trouble));
        let (name, (server, target, trouble)) = match key {
            Key::Reply => match self.last_whisper.clone() {
                Some(last) if self.session(last.server).is_some_and(|s| s.connected) => {
                    let target = Target::Person {
                        id: last.id,
                        uid: last.uid,
                    };
                    (last.name, (Some(last.server), target, None))
                }
                Some(last) => {
                    let trouble = "You are no longer on their server".into();
                    (last.name, nobody(trouble))
                }
                None => {
                    let trouble = "Nobody has whispered to you yet".into();
                    ("Whisper back".into(), nobody(trouble))
                }
            },
            Key::List(index) => {
                let Some(list) = self.whisper.lists.get(index).cloned() else {
                    return;
                };
                let to = match self.whisper_server(&list) {
                    _ if numbered_group(&list) == Some(0) => nobody(list.summary()),
                    Some(server) => (Some(server), Target::List(list.clone()), None),
                    None => nobody(format!(
                        "You aren't connected to {}",
                        self.whisper_server_name(&list.server)
                    )),
                };
                (list.name, to)
            }
        };
        self.whisper_to(Whispering {
            server,
            key: Some(key),
            name,
            target: Arc::new(target),
            trouble,
            held,
        });
    }

    fn whisper_to(&mut self, whispering: Whispering) {
        // Nobody could hear you anyway, whatever you say. One that is running still changes: its
        // server may be coming back.
        let heard = !self.loopback && self.sessions.iter().any(|session| session.connected);
        if !heard && self.whispering.is_none() {
            return;
        }
        tracing::debug!(
            target: "flexspeak::whisper",
            session = whispering.server.map(|id| id.0),
            reply = whispering.key == Some(Key::Reply),
            held = whispering.held,
            "whisper started"
        );
        // Not when one that is running goes on with nobody or somebody else.
        if self.whispering.is_none() {
            self.recap_note(flexspeak_api::usage::Metric::Whispers, 1);
        }
        let going = Going {
            server: whispering.server.map_or(0, |id| id.0),
            target: whispering.target.clone(),
        };
        self.whisper_shared
            .set(Some(going), whispering.key.filter(|_| whispering.held));
        self.whispering = Some(whispering);
    }

    pub(crate) fn stop_whisper(&mut self) {
        self.whisper_shared.set(None, None);
        if self.whispering.take().is_some() {
            tracing::debug!(target: "flexspeak::whisper", "whisper ended");
        }
    }

    /// A server is gone. A whisper there reaches nobody now, and goes on all the same: ending it
    /// would let the others hear the rest.
    pub(crate) fn whisper_server_gone(&mut self, id: hub::SessionId) {
        let title = self.session(id).map(|server| server.title().to_owned());
        // One that is coming back would hear you as well.
        let others = |session: &crate::ServerSession| {
            session.id != id && !session.stopping && (session.connected || session.reconnecting)
        };
        // With the last one gone nobody is left to hear it, wherever it went.
        if !self.sessions.iter().any(others) {
            return self.stop_whisper();
        }
        let Some(whispering) = self.whispering.clone().filter(|w| w.server == Some(id)) else {
            return;
        };
        self.whisper_to(Whispering {
            server: None,
            target: Arc::new(Target::Nobody),
            trouble: Some(format!("Disconnected from {}", title.unwrap_or_default())),
            ..whispering
        });
    }

    /// The whisper going on stays with its list as the settings change from `before`: ending it
    /// would let your channel hear the rest of what you say. So does the editor with its own, and
    /// a shortcut being recorded on a list's row.
    pub(crate) fn whisper_follows(&mut self, before: &whisper::Settings) {
        if let Some(capture) = &mut self.key_capture
            && let shortcuts::Binding::Whisper(Key::List(at)) = capture.binding
            && let Some(old) = before.lists.get(at)
        {
            match (self.whisper.lists.iter()).position(|list| list.id == old.id) {
                Some(now) => capture.binding = shortcuts::Binding::Whisper(Key::List(now)),
                None => self.end_recording(),
            }
        }
        if let Some(editor) = &mut self.whisper_editor
            && let Some(old) = editor.index.and_then(|at| before.lists.get(at))
        {
            // Deleted meanwhile, it is a new list if you save it.
            editor.index = (self.whisper.lists.iter()).position(|list| list.id == old.id);
            editor.remove_armed &= editor.index.is_some();
        }
        let Some(whispering) = self.whispering.clone() else {
            return;
        };
        // The reply and what was picked from a menu are no list's.
        let Some(Key::List(at)) = whispering.key else {
            return;
        };
        let Some(old) = before.lists.get(at) else {
            return;
        };
        let lists = &self.whisper.lists;
        let Some(now) = lists.iter().position(|list| list.id == old.id) else {
            return self.whisper_to(Whispering {
                server: None,
                key: None,
                target: Arc::new(Target::Nobody),
                trouble: Some("This list was deleted".into()),
                held: false,
                ..whispering
            });
        };
        let list = &lists[now];
        if (now, list) == (at, old) {
            return;
        }
        // Letting go of another key than the one held ends nothing, so Stop has to.
        let same_key = list.key.trim() == old.key.trim() && !list.toggle;
        self.start_whisper(Key::List(now), whispering.held && same_key);
    }

    /// Who whispers to you on a server right now, and who started last.
    pub(crate) fn whispered(
        &mut self,
        server: hub::SessionId,
        from: BTreeSet<u16>,
        last: Option<u16>,
    ) {
        let Some(session) = self.session_mut(server) else {
            return;
        };
        let last = last.filter(|last| from.contains(last)).and_then(|last| {
            let mut members = session.state.channels.iter().flat_map(|c| &c.members);
            members.find(|member| member.id == last)
        });
        let last = last.map(|member| Whisperer {
            server,
            id: member.id,
            uid: member.uid.clone(),
            name: member.name.clone(),
        });
        session.whisperers = from;
        self.last_whisper = last.or(self.last_whisper.take());
    }

    /// A key recorded for the reply, a list, or the one being edited, which has it once it is
    /// saved.
    pub(crate) fn whisper_recorded(&mut self, key: Key, shortcut: String) {
        if let Err(error) = self.whisper_key_free(key, &shortcut) {
            if let Some(capture) = &mut self.key_capture {
                capture.refuse(format!("{error:#}"));
            }
            return;
        }
        self.end_recording();
        let mut next = self.whisper.clone();
        match key {
            Key::List(EDITOR) => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.list.key = shortcut;
                    editor.error = None;
                }
                return;
            }
            Key::Reply => next.reply_key = shortcut,
            Key::List(index) => match next.lists.get_mut(index) {
                Some(list) => list.key = shortcut,
                None => return,
            },
        }
        self.save_whisper(next);
    }

    /// Whether `shortcut` can be the one for `key`. The error names what has it.
    fn whisper_key_free(&self, key: Key, shortcut: &str) -> anyhow::Result<()> {
        let mut others = self.whisper.clone();
        let own = match key {
            Key::Reply => Some(&mut others.reply_key),
            Key::List(index) => {
                let edited = self.whisper_editor.as_ref().filter(|_| index == EDITOR);
                let index = edited.map_or(Some(index), |editor| editor.index);
                let list = index.and_then(|index| others.lists.get_mut(index));
                list.map(|list| &mut list.key)
            }
        };
        if let Some(own) = own {
            own.clear();
        }
        // The last one is said to be taken, by the name of what comes before it.
        others.lists.push(List {
            key: shortcut.to_owned(),
            ..List::new(String::new(), String::new())
        });
        self.keybinds.parse_with(&others).map(|_| ())
    }

    /// Applies new whisper settings, their keys, and saves them. False when they can't apply.
    pub(crate) fn save_whisper(&mut self, next: whisper::Settings) -> bool {
        let keys = self.keybinds.clone();
        let used = self.extras.whisper_in_use(&next).into_owned();
        let applied = keys.parse_with(&used).and_then(|_| {
            if self.key_capture.is_some() {
                return Ok(());
            }
            self.configure_shortcuts(&keys, &used)
        });
        if let Err(error) = applied {
            self.shortcuts_refused(&error);
            return false;
        }
        self.whisper_shared.configure(&next);
        // It stays on without a list too, now that there was one.
        if self.extra_on(Extra::Whisper) {
            self.extras.whisper = Some(true);
        }
        let extras = self.extras;
        let before = std::mem::replace(&mut self.whisper, next.clone());
        self.whisper_follows(&before);
        self.save_preference(
            |saved| {
                saved.whisper = next;
                saved.extras = extras;
            },
            "The whisper settings apply for now but were not saved",
        );
        true
    }

    pub(crate) fn update_whisper(&mut self, msg: Msg) -> Task {
        match msg {
            Msg::New => self.open_editor(None, Vec::new()),
            Msg::NewWith(who) => {
                self.open_editor(None, who);
                // Who hears it is settled, which leaves its shortcut.
                if shortcuts::supported() {
                    let key = shortcuts::Binding::Whisper(Key::List(EDITOR));
                    return self.update(crate::Message::RecordShortcut(key));
                }
            }
            Msg::Put { list, who, on } => {
                let mut next = self.whisper.clone();
                if let Some(saved) = next.lists.get_mut(list) {
                    let unnamed = self.whisper_unnamed(saved);
                    if let Whom::Listed(entries) = &mut saved.to {
                        entries.retain(|known| on || !who.iter().any(|gone| gone.same(known)));
                        for entry in who.into_iter().filter(|_| on) {
                            if !entries.iter().any(|known| known.same(&entry)) {
                                entries.push(entry);
                            }
                        }
                    }
                    if unnamed {
                        saved.name = self.whisper_called(saved);
                    }
                    self.save_whisper(next);
                }
            }
            Msg::Edit(index) => self.open_editor(Some(index), Vec::new()),
            Msg::Name(name) => {
                self.end_recording();
                if let Some(editor) = &mut self.whisper_editor {
                    editor.list.name = name.chars().take(whisper::LONGEST_NAME).collect();
                    editor.error = None;
                }
            }
            Msg::Server(address) => {
                let shown = self.whisper_source();
                let shown = shown.map(|server| server.address.trim().to_owned());
                let same = |session: &&crate::ServerSession| {
                    session.address.trim().eq_ignore_ascii_case(&address)
                };
                let from = self.sessions.iter().find(same).map(|session| session.id);
                if let Some(editor) = &mut self.whisper_editor {
                    if !address.is_empty() {
                        editor.from = from;
                    }
                    editor.set_server(&address, shown.as_deref());
                }
            }
            Msg::Toggle(toggle) => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.list.toggle = toggle;
                }
            }
            Msg::Query(query) => {
                self.end_recording();
                if let Some(editor) = &mut self.whisper_editor {
                    editor.query = query;
                }
            }
            Msg::QueryEntered => {
                let Some(editor) = &self.whisper_editor else {
                    return Task::none();
                };
                if editor.query.trim().is_empty() {
                    // Nothing was looked for, so it means what it does everywhere in a dialog.
                    let nobody = editor.list.to == Whom::Listed(Vec::new());
                    if nobody && editor.index.is_none() {
                        return Task::none();
                    }
                    return self.update_whisper(Msg::Save);
                }
                let Some((row, pick)) = crate::ui::settings::whisper_match(self) else {
                    return Task::none();
                };
                if let Some(editor) = &mut self.whisper_editor {
                    editor.query.clear();
                }
                let picked = self.update_whisper(pick);
                let shown = Task::ScrollTo(crate::ui::settings::WHISPER_ROWS, row);
                return Task::batch([picked, shown]);
            }
            Msg::Tick(entry) => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.tick(entry);
                    editor.error = None;
                }
                self.settle_editor();
            }
            Msg::Subchannels(path, on) => {
                if let Some(editor) = &mut self.whisper_editor
                    && let Whom::Listed(entries) = &mut editor.list.to
                {
                    for entry in entries {
                        if let Entry::Channel {
                            path: at,
                            subchannels,
                        } = entry
                            && *at == path
                        {
                            *subchannels = on;
                        }
                    }
                }
            }
            Msg::ToGroup(group) => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.turn(group);
                }
            }
            Msg::Group { server, kind, id } => {
                if let Some(editor) = &mut self.whisper_editor
                    && let Whom::Group(group) = &mut editor.list.to
                {
                    (group.kind, group.id) = (kind, id);
                    // Its number is another group's on every other server.
                    if kind.has_id() {
                        editor.list.server = server;
                        editor.list.server_uid.clear();
                    }
                    editor.error = None;
                }
                self.settle_editor();
            }
            Msg::Scope(index) => {
                if let Some(editor) = &mut self.whisper_editor
                    && let Whom::Group(group) = &mut editor.list.to
                    && let Some(scope) = Scope::ALL.get(index)
                {
                    group.scope = *scope;
                }
            }
            Msg::Save => self.save_editor(),
            Msg::Cancel => {
                self.end_recording();
                self.whisper_editor = None;
            }
            Msg::Delete => {
                let Some(editor) = &mut self.whisper_editor else {
                    return Task::none();
                };
                if !editor.remove_armed {
                    editor.remove_armed = true;
                    return Task::none();
                }
                if let Some(index) = editor.index {
                    let mut next = self.whisper.clone();
                    if index < next.lists.len() {
                        next.lists.remove(index);
                    }
                    if self.save_whisper(next) {
                        self.whisper_editor = None;
                    }
                }
            }
            Msg::Stop => self.stop_whisper(),
            Msg::To(ids) => {
                self.ui.close_member_menu();
                let members = self.server().state.channels.iter().flat_map(|c| &c.members);
                let there = |id: &u16| {
                    let mut others = members.clone().filter(|member| !member.is_self);
                    others.find(|member| member.id == *id)
                };
                let people: Vec<&client::Member> = ids.iter().filter_map(there).collect();
                let whisper = match people.as_slice() {
                    [] => None,
                    [one] => {
                        let (id, uid) = (one.id, one.uid.clone());
                        Some((one.name.clone(), Target::Person { id, uid }))
                    }
                    several => {
                        let entries: Vec<Entry> =
                            several.iter().filter_map(|one| person(one)).collect();
                        let name = whisper::called(&entries);
                        Some((name.clone(), Target::List(for_once(name, entries))))
                    }
                };
                if let Some((name, target)) = whisper.filter(|_| self.live()) {
                    self.whisper_once(name, target);
                }
            }
            Msg::ToChannel(id) => {
                self.ui.close_channel_menu();
                let channels = &self.server().state.channels;
                let channel = channels.iter().find(|channel| channel.id == id);
                let name = channel.map(|channel| channel.name.clone());
                let entry = channel_entry(&channel_nodes(channels), id);
                if let (Some(name), Some(entry)) = (name, entry)
                    && self.live()
                {
                    let list = for_once(name.clone(), vec![entry]);
                    self.whisper_once(name, Target::List(list));
                }
            }
            Msg::Accept(accept) => {
                let next = whisper::Settings {
                    accept,
                    ..self.whisper.clone()
                };
                self.save_whisper(next);
            }
            Msg::Duck(duck) => {
                let next = whisper::Settings {
                    duck,
                    ..self.whisper.clone()
                };
                self.save_whisper(next);
            }
            Msg::ImportOpen => {
                if !std::mem::replace(&mut self.whisper_reading, true) {
                    return Task::Perform(Box::new(|| {
                        crate::Message::Whisper(Msg::ImportFound(teamspeak_lists()))
                    }));
                }
            }
            Msg::ImportFound(found) => {
                self.whisper_reading = false;
                // You went elsewhere meanwhile.
                let waiting = self.settings_page == Some(crate::SettingsPage::Whisper);
                if !waiting || self.whisper_editor.is_some() {
                    return Task::none();
                }
                let import = self.whisper_import.get_or_insert_with(Import::default);
                import.add(found);
                // With nothing found here, a file it exported is all there is to choose.
                if import.found.is_empty() {
                    return Task::ChooseWhisperLists;
                }
            }
            Msg::ImportChoose => return Task::ChooseWhisperLists,
            Msg::ImportFiles(paths) => {
                let import = self.whisper_import.get_or_insert_with(Import::default);
                import.error = None;
                for path in paths.iter().take(32) {
                    match crate::ts3_import::read_file(path) {
                        Ok(found) => import.add(found),
                        Err(error) => import.error = Some(file_words::sentence(&error)),
                    }
                }
            }
            Msg::ImportPick(index, picked) => {
                if let Some(candidate) = self
                    .whisper_import
                    .as_mut()
                    .and_then(|import| import.found.get_mut(index))
                {
                    candidate.picked = picked;
                }
            }
            Msg::ImportConfirm => {
                let Some(import) = self.whisper_import.take() else {
                    return Task::none();
                };
                let mut next = self.whisper.clone();
                let mut added = 0;
                for candidate in import
                    .found
                    .into_iter()
                    .filter(|candidate| candidate.picked)
                {
                    let mut list = self.imported(&candidate.found);
                    let mut keyed = next.clone();
                    keyed.lists.retain(|saved| saved.id != list.id);
                    keyed.lists.push(list.clone());
                    if self.keybinds.parse_with(&keyed).is_err() {
                        list.key = String::new();
                    }
                    match next.lists.iter().position(|saved| saved.id == list.id) {
                        Some(at) => next.lists[at] = list,
                        None => next.lists.push(list),
                    }
                    added += 1;
                }
                tracing::info!(target: "flexspeak::whisper", lists = added, "imported");
                if added > 0 {
                    self.save_whisper(next);
                }
            }
            Msg::ImportCancel => self.whisper_import = None,
        }
        Task::none()
    }

    /// An imported list as it is kept here. TeamSpeak's file names its server without an address.
    /// People and channels are found on any server that has them, but a group is a number, which
    /// every server has for another one: its list never whispers anywhere else. So it keeps the
    /// ID of a server you aren't on and goes by its name, until you are (`place_lists`).
    pub(crate) fn imported(&self, found: &Found) -> List {
        let mut list = found.list.clone();
        let Whom::Group(group) = &mut list.to else {
            return list;
        };
        if !group.kind.has_id() || !list.server.is_empty() {
            return list;
        }
        let (uid, name) = (found.server_uid.as_str(), found.server_name.trim());
        let on = self.sessions.iter().find(|session| session.has_uid(uid));
        if let Some(session) = on {
            list.server = session.address.trim().to_owned();
        } else if name.is_empty() {
            // Nobody knows on which server it means which group.
            group.id = 0;
        } else {
            list.server = name.to_owned();
            list.server_uid = uid.to_owned();
        }
        list
    }

    /// You are on a server that lists were imported for before its address was known: they are
    /// for that from here on.
    pub(crate) fn place_lists(&mut self, server: hub::SessionId) {
        let Some(session) = self.session(server).filter(|_| !self.loopback) else {
            return;
        };
        let waiting = |list: &List| session.has_uid(&list.server_uid);
        let edited = self.whisper_editor.as_ref();
        let edited = edited.is_some_and(|editor| waiting(&editor.list));
        if !edited && !self.whisper.lists.iter().any(waiting) {
            return;
        }
        let address = session.address.trim().to_owned();
        let mut next = self.whisper.clone();
        for list in next.lists.iter_mut().filter(|list| waiting(list)) {
            place(list, &address);
        }
        // The one being edited is a copy, which would be saved over it as it was.
        if let Some(editor) = self.whisper_editor.as_mut().filter(|_| edited) {
            place(&mut editor.list, &address);
        }
        if next != self.whisper {
            self.save_whisper(next);
        }
    }

    /// A saved server has another address now, and the lists for it go along. One for a group
    /// stays behind unless it is only written another way: elsewhere its number may be another
    /// group's.
    pub(crate) fn whisper_server_moved(&mut self, from: &str, to: &str) {
        let same = crate::onboarding::address_key(from) == crate::onboarding::address_key(to);
        let mut next = self.whisper.clone();
        for list in &mut next.lists {
            let there = list.server.trim().eq_ignore_ascii_case(from.trim());
            if there && (same || numbered_group(list).is_none()) {
                place(list, to);
            }
        }
        if next != self.whisper {
            self.save_whisper(next);
        }
    }

    /// Whispers to what was picked from a menu on the server shown, until stopped.
    fn whisper_once(&mut self, name: String, target: Target) {
        self.whisper_to(Whispering {
            server: self.active,
            key: None,
            name,
            target: Arc::new(target),
            trouble: None,
            held: false,
        });
    }

    /// Opens the editor for the saved list at `index`, or for a new one with `who` on it: over
    /// Settings, or over what it was asked for on.
    fn open_editor(&mut self, index: Option<usize>, who: Vec<Entry>) {
        let mut list = match index {
            Some(index) => match self.whisper.lists.get(index) {
                Some(list) => list.clone(),
                None => return,
            },
            None => List {
                to: Whom::Listed(who),
                ..List::new(whisper::new_id(&self.whisper.lists), String::new())
            },
        };
        self.end_recording();
        self.ui.close_member_menu();
        self.ui.close_channel_menu();
        self.ui.open = None;
        let went_by = (index.is_some() && self.whisper_unnamed(&list))
            .then(|| std::mem::take(&mut list.name));
        self.whisper_editor = Some(Editor {
            index,
            before: list.to.clone(),
            went_by,
            from: self.whisper_server(&list),
            placed: index.is_some(),
            bound: !list.server.trim().is_empty(),
            aside: None,
            query: String::new(),
            error: None,
            remove_armed: false,
            list,
        });
        self.settle_editor();
        self.sync_fields();
    }

    /// Which server a new list is for follows from what is on it. People are found wherever they
    /// are, but another server has channels of its own, so with several it is for the one these
    /// were picked on.
    fn settle_editor(&mut self) {
        let source = self.whisper_source();
        let source = source.map(|server| server.address.trim().to_owned());
        let editor = self.whisper_editor.as_ref();
        let differ = editor.is_some_and(|editor| self.whisper_servers_differ(&editor.list));
        let Some(editor) = self.whisper_editor.as_mut().filter(|editor| !editor.placed) else {
            return;
        };
        let own = |entry: &Entry| matches!(entry, Entry::Channel { .. });
        let bound = match &editor.list.to {
            Whom::Listed(entries) => entries.iter().any(own),
            // It came with its server.
            Whom::Group(group) if group.kind.has_id() => return,
            Whom::Group(_) => true,
        };
        editor.list.server = source.filter(|_| bound && differ).unwrap_or_default();
    }

    fn save_editor(&mut self) {
        self.end_recording();
        let Some(editor) = self.whisper_editor.clone() else {
            return;
        };
        let refuse = |s: &mut Self, error: String| {
            if let Some(editor) = &mut s.whisper_editor {
                editor.error = Some(error);
            }
        };
        let mut list = editor.list;
        if numbered_group(&list) == Some(0) {
            return refuse(self, "Choose a group.".into());
        }
        list.name = list.name.trim().to_owned();
        if list.name.is_empty() {
            // Unless somebody else is on it now, it is called what it was: its group may have
            // another name today, or its server be gone.
            let saved = editor.index.and_then(|index| self.whisper.lists.get(index));
            let same = |saved: &List| saved.to == list.to && saved.server == list.server;
            let as_it_was = editor.went_by.filter(|_| saved.is_some_and(same));
            list.name = as_it_was.unwrap_or_else(|| self.whisper_called(&list));
        }
        if let Err(error) = self.whisper_key_free(Key::List(EDITOR), &list.key) {
            return refuse(self, format!("{error:#}"));
        }
        let mut next = self.whisper.clone();
        match editor.index {
            Some(index) if index < next.lists.len() => next.lists[index] = list,
            _ => next.lists.push(list),
        }
        if self.save_whisper(next) {
            self.whisper_editor = None;
        }
    }
}

/// The list is for the server at `address`, which its ID was waiting for.
fn place(list: &mut List, address: &str) {
    address.clone_into(&mut list.server);
    list.server_uid.clear();
}

impl Editor {
    /// Puts this on the list, or takes it off. What was on it as it was opened comes back as it
    /// was, in its old place.
    fn tick(&mut self, entry: Entry) {
        let Whom::Listed(entries) = &mut self.list.to else {
            return;
        };
        if entries.iter().any(|known| known.same(&entry)) {
            entries.retain(|known| !known.same(&entry));
            return;
        }
        let before = self.before.entries();
        let place = |entry: &Entry| before.iter().position(|known| known.same(entry));
        let Some(was) = place(&entry) else {
            entries.push(entry);
            return;
        };
        let after = |known: &Entry| place(known).is_none_or(|at| at > was);
        let at = entries.iter().position(after).unwrap_or(entries.len());
        entries.insert(at, before[was].clone());
    }

    /// Turns to the other tab. What was picked on this one is there again on the way back.
    fn turn(&mut self, group: bool) {
        if matches!(self.list.to, Whom::Group(_)) == group {
            return;
        }
        let new = || Side {
            to: if group {
                Whom::Group(Group {
                    kind: GroupKind::ServerGroup,
                    id: 0,
                    scope: Scope::Everywhere,
                })
            } else {
                Whom::Listed(Vec::new())
            },
            server: self.list.server.clone(),
            server_uid: self.list.server_uid.clone(),
        };
        let other = self.aside.take().unwrap_or_else(new);
        self.aside = Some(Side {
            to: std::mem::replace(&mut self.list.to, other.to),
            server: std::mem::replace(&mut self.list.server, other.server),
            server_uid: std::mem::replace(&mut self.list.server_uid, other.server_uid),
        });
        self.query.clear();
        self.error = None;
    }

    /// Makes the list one for the server at `address`, on both tabs. A group is a number, which
    /// means another one there, unless its name was `shown` from that very server.
    fn set_server(&mut self, address: &str, shown: Option<&str>) {
        let is = |known: &str| known.trim().eq_ignore_ascii_case(address);
        let place = |to: &mut Whom, server: &mut String, server_uid: &mut String| {
            if !is(server) {
                if let Whom::Group(group) = to
                    && group.kind.has_id()
                    && !shown.is_some_and(is)
                {
                    group.id = 0;
                }
                server_uid.clear();
            }
            address.clone_into(server);
        };
        let list = &mut self.list;
        place(&mut list.to, &mut list.server, &mut list.server_uid);
        if let Some(aside) = &mut self.aside {
            place(&mut aside.to, &mut aside.server, &mut aside.server_uid);
        }
        self.placed = true;
        self.error = None;
    }
}

impl Import {
    fn add(&mut self, found: Vec<Found>) {
        for found in found {
            if !self
                .found
                .iter()
                .any(|known| known.found.list.id == found.list.id)
            {
                self.found.push(Candidate {
                    found,
                    picked: true,
                });
            }
        }
    }
}

/// The number of the server or channel group a list whispers to; 0 while none is chosen.
pub(crate) fn numbered_group(list: &List) -> Option<u64> {
    match &list.to {
        Whom::Group(group) => group.kind.has_id().then_some(group.id),
        Whom::Listed(_) => None,
    }
}

/// The lists in the settings of every TeamSpeak on this computer. Waits for the disk, and up to
/// a second for a TeamSpeak that is writing.
fn teamspeak_lists() -> Vec<Found> {
    let mut all = Vec::new();
    for path in crate::identities::databases() {
        match crate::ts3_import::read_settings(&path) {
            Ok(found) => all.extend(found),
            Err(error) => {
                tracing::info!(target: "flexspeak::whisper", %error, "TeamSpeak settings unreadable")
            }
        }
    }
    all
}

/// A group whisper's target in words, with the group's name when the server has said it.
pub(crate) fn group_title(state: &client::Snapshot, group: &Group) -> String {
    match named_group(state, group) {
        Some(name) => within(format!("{} {name}", group.kind.title()), group.scope),
        None => group.title(),
    }
}

/// The same short enough to call a list by, without what kind of group it is.
fn group_name(state: Option<&client::Snapshot>, group: &Group) -> String {
    match state.and_then(|state| named_group(state, group)) {
        Some(name) => within(name, group.scope),
        None => group.title(),
    }
}

/// What the server calls one of its groups.
fn named_group(state: &client::Snapshot, group: &Group) -> Option<String> {
    let groups = match group.kind {
        GroupKind::ServerGroup => &state.server_groups,
        GroupKind::ChannelGroup => &state.channel_groups,
        GroupKind::ChannelCommanders | GroupKind::Everyone => return None,
    };
    let known = groups.iter().find(|known| known.id == group.id)?;
    Some(if lyl::is(state) {
        lyl::plain(&known.name)
    } else {
        known.name.trim().to_owned()
    })
}

fn within(who: String, scope: Scope) -> String {
    match scope {
        Scope::Everywhere => who,
        scope => format!("{who} · {}", scope.title().to_lowercase()),
    }
}

/// Whether anybody or a channel on a list is on this server.
fn any_there(state: &client::Snapshot, entries: &[Entry]) -> bool {
    let mut nodes = None;
    entries.iter().any(|entry| match entry {
        Entry::Client { uid, .. } => {
            let mut members = state.channels.iter().flat_map(|channel| &channel.members);
            !uid.is_empty() && members.any(|member| !member.is_self && member.uid == *uid)
        }
        Entry::Channel { path, .. } => {
            let nodes = nodes.get_or_insert_with(|| channel_nodes(&state.channels));
            whisper::find_channel(nodes, path).is_some()
        }
    })
}

/// Somebody as a list keeps them, if their identity is known.
pub(crate) fn person(member: &client::Member) -> Option<Entry> {
    (!member.uid.is_empty()).then(|| Entry::Client {
        uid: member.uid.clone(),
        name: member.name.clone(),
    })
}

/// A channel as a list keeps it, by itself.
pub(crate) fn channel_entry(channels: &[whisper::ChannelNode], id: u64) -> Option<Entry> {
    let path = whisper::channel_path(channels, id)?;
    Some(Entry::Channel {
        path,
        subchannels: false,
    })
}

/// A list that is never saved, for a whisper started from a menu.
fn for_once(name: String, entries: Vec<Entry>) -> List {
    List {
        to: Whom::Listed(entries),
        ..List::new(String::new(), name)
    }
}

pub(crate) fn channel_nodes(channels: &[client::Channel]) -> Vec<whisper::ChannelNode> {
    channels
        .iter()
        .map(|channel| whisper::ChannelNode {
            id: channel.id,
            parent: channel.parent,
            name: channel.name.clone(),
        })
        .collect()
}

/// The server's channels and people, and your own client ID.
pub(crate) fn nodes(
    state: &client::Snapshot,
) -> (Vec<whisper::ChannelNode>, Vec<whisper::ClientNode>, u16) {
    let mut own = 0;
    let clients = state
        .channels
        .iter()
        .flat_map(|channel| {
            channel
                .members
                .iter()
                .map(move |member| (channel.id, member))
        })
        .map(|(channel, member)| {
            if member.is_self {
                own = member.id;
            }
            whisper::ClientNode {
                id: member.id,
                uid: member.uid.clone(),
                channel,
                server_groups: member.server_groups.clone(),
                channel_group: member.channel_group,
            }
        })
        .collect();
    (channel_nodes(&state.channels), clients, own)
}
