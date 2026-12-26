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
use crate::{App, Task, client, file_words, hub, settings, shortcuts};

/// The place the list being edited records its key under, which no saved list has.
pub const EDITOR: usize = usize::MAX;

#[derive(Debug, Clone)]
pub struct Editor {
    /// The saved list being changed; `None` for a new one.
    pub index: Option<usize>,
    pub list: List,
    /// Its people and channels, and the server they are for, while "Whisper to" is a group, to
    /// have them back.
    aside: Option<(Vec<Entry>, String)>,
    pub error: Option<String>,
    pub remove_armed: bool,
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
    /// A new list for one person, from their menu.
    NewWith {
        uid: String,
        name: String,
    },
    /// Adds a person to a saved list, from their menu.
    AddTo {
        list: usize,
        uid: String,
        name: String,
    },
    Edit(usize),
    Name(String),
    /// The address of the server the list is for; empty for any.
    Server(String),
    Toggle(bool),
    AddPerson {
        uid: String,
        name: String,
    },
    /// By its path.
    AddChannel(String),
    Remove(usize),
    Subchannels(usize, bool),
    /// Whisper to a group instead of people and channels, or back.
    GroupKind(Option<GroupKind>),
    /// One of a server's groups, with that server's address.
    GroupId {
        server: String,
        id: u64,
    },
    Scope(usize),
    Save,
    Cancel,
    Delete,
    Accept(bool),
    Duck(bool),
    Stop,
    /// Whispers to one person until stopped, from their menu.
    To(u16),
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

/// People and channels on a server, as the editor offers them.
pub struct Offer {
    /// The server's address.
    pub server: String,
    pub people: Vec<(String, String)>,
    pub channels: Vec<String>,
    pub server_groups: Vec<(u64, String)>,
    pub channel_groups: Vec<(u64, String)>,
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

    /// Who and what a list's server has to add to it, while you are connected there.
    pub(crate) fn whisper_offer(&self, list: &List) -> Option<Offer> {
        let server = self.session(self.whisper_server(list)?)?;
        let state = &server.state;
        let nodes = channel_nodes(&state.channels);
        let mut people: Vec<(String, String)> = state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .filter(|member| !member.is_self && !member.uid.is_empty())
            .map(|member| (member.uid.clone(), member.name.clone()))
            .collect();
        people.sort_by_cached_key(|(_, name)| name.to_lowercase());
        people.dedup_by(|a, b| a.0 == b.0);
        let channels = state
            .channels
            .iter()
            // A label is only somewhere to whisper to where the server puts people in it.
            .filter(|channel| channel.spacer().is_none() || !channel.members.is_empty())
            .filter_map(|channel| whisper::channel_path(&nodes, channel.id))
            .collect();
        let groups = |groups: &[client::Group]| {
            groups
                .iter()
                .map(|group| (group.id, group.name.clone()))
                .collect()
        };
        Some(Offer {
            server: server.address.trim().to_owned(),
            people,
            channels,
            server_groups: groups(&state.server_groups),
            channel_groups: groups(&state.channel_groups),
        })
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
        match (names.as_slice(), &*whispering.target) {
            ([], Target::Person { .. }) => status("Not on the server right now".into(), false),
            ([], _) => status(format!("Nobody it reaches is here{on}"), false),
            // Their name is right above.
            ([_], Target::Person { .. }) => status(format!("Only they hear you{on}"), true),
            ([one], _) => status(format!("{one} hears you{on}"), true),
            ([one, two], _) => status(format!("{one} and {two} hear you{on}"), true),
            (more, _) => status(format!("{} people hear you{on}", more.len()), true),
        }
    }

    /// The server a list is for: the one on screen if it can be, whichever one is connected
    /// otherwise. Your voice goes to every server you are unmuted on, whatever is on screen, and
    /// so does a whisper.
    pub(crate) fn whisper_server(&self, list: &List) -> Option<hub::SessionId> {
        let up = |session: &&crate::ServerSession| {
            session.connected && !session.stopping && !self.loopback
        };
        let shown = self.sessions.iter().filter(|s| Some(s.id) == self.active);
        shown
            .chain(self.rail_sessions())
            .filter(up)
            .find(|session| list.for_server(&session.address))
            .map(|session| session.id)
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
    /// would let your channel hear the rest of what you say. So does the editor with its own.
    pub(crate) fn whisper_follows(&mut self, before: &whisper::Settings) {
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

    /// A key recorded for the reply or the list being edited.
    pub(crate) fn whisper_recorded(&mut self, binding: shortcuts::Binding, shortcut: String) {
        let mut next = self.whisper.clone();
        match binding {
            shortcuts::Binding::Whisper(Key::Reply) => next.reply_key = shortcut.clone(),
            _ => {
                let Some(editor) = &self.whisper_editor else {
                    self.end_recording();
                    return;
                };
                let mut list = editor.list.clone();
                list.key = shortcut.clone();
                match editor.index {
                    Some(index) if index < next.lists.len() => next.lists[index] = list,
                    _ => next.lists.push(list),
                }
            }
        }
        if let Err(error) = self.keybinds.parse_with(&next) {
            if let Some(capture) = &mut self.key_capture {
                capture.refuse(format!("{error:#}"));
            }
            return;
        }
        self.end_recording();
        match binding {
            shortcuts::Binding::Whisper(Key::Reply) => {
                self.save_whisper(next);
            }
            _ => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.list.key = shortcut;
                    editor.error = None;
                }
            }
        }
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
            Msg::New => self.open_editor(
                None,
                List::new(whisper::new_id(&self.whisper.lists), "New list".into()),
            ),
            Msg::NewWith { uid, name } => {
                let mut list = List::new(whisper::new_id(&self.whisper.lists), name.clone());
                list.server = self.server().address.trim().to_owned();
                list.to = Whom::Listed(vec![Entry::Client { uid, name }]);
                self.open_editor(None, list);
            }
            Msg::AddTo { list, uid, name } => {
                let mut next = self.whisper.clone();
                if let Some(saved) = next.lists.get_mut(list) {
                    if let Whom::Listed(entries) = &mut saved.to
                        && !entries.iter().any(|entry| matches!(entry, Entry::Client { uid: known, .. } if *known == uid))
                    {
                        entries.push(Entry::Client { uid, name });
                    }
                    self.save_whisper(next);
                }
                self.ui.member_menu = None;
                self.ui.open = None;
            }
            Msg::Edit(index) => {
                if let Some(list) = self.whisper.lists.get(index).cloned() {
                    self.open_editor(Some(index), list);
                }
            }
            Msg::Name(name) => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.list.name = name.chars().take(64).collect();
                    editor.error = None;
                }
            }
            Msg::Server(address) => {
                let offer = self.editor_offer();
                if let Some(editor) = &mut self.whisper_editor {
                    editor.set_server(address, offer);
                }
            }
            Msg::Toggle(toggle) => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.list.toggle = toggle;
                }
            }
            Msg::AddPerson { uid, name } => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.add(Entry::Client { uid, name });
                }
            }
            Msg::AddChannel(path) => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.add(Entry::Channel {
                        path,
                        subchannels: false,
                    });
                }
            }
            Msg::Remove(index) => {
                if let Some(editor) = &mut self.whisper_editor
                    && let Whom::Listed(entries) = &mut editor.list.to
                    && index < entries.len()
                {
                    entries.remove(index);
                }
            }
            Msg::Subchannels(index, on) => {
                if let Some(editor) = &mut self.whisper_editor
                    && let Whom::Listed(entries) = &mut editor.list.to
                    && let Some(Entry::Channel { subchannels, .. }) = entries.get_mut(index)
                {
                    *subchannels = on;
                }
            }
            Msg::GroupKind(kind) => {
                let offer = self.editor_offer();
                if let Some(editor) = &mut self.whisper_editor {
                    editor.error = None;
                    match kind {
                        Some(kind) => editor.aim_at_group(kind, offer),
                        None => editor.aim_at_people(),
                    }
                }
            }
            Msg::GroupId { server, id } => {
                if let Some(editor) = &mut self.whisper_editor
                    && let Whom::Group(group) = &mut editor.list.to
                {
                    group.id = id;
                    editor.list.server = server;
                    editor.list.server_uid.clear();
                    editor.error = None;
                }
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
            Msg::To(id) => {
                self.ui.member_menu = None;
                self.ui.whisper_menu = false;
                let members = self.server().state.channels.iter().flat_map(|c| &c.members);
                let person = members.filter(|member| !member.is_self);
                let person = person.clone().find(|member| member.id == id);
                if let Some(person) = person.filter(|_| self.live()) {
                    let target = Target::Person {
                        id,
                        uid: person.uid.clone(),
                    };
                    self.whisper_once(person.name.clone(), target);
                }
            }
            Msg::ToChannel(id) => {
                self.ui.channel_menu = None;
                let nodes = channel_nodes(&self.server().state.channels);
                let channel = nodes.iter().find(|channel| channel.id == id);
                if let (Some(channel), Some(path)) = (channel, whisper::channel_path(&nodes, id))
                    && self.live()
                {
                    let entry = Entry::Channel {
                        path,
                        subchannels: false,
                    };
                    let list = List {
                        to: Whom::Listed(vec![entry]),
                        ..List::new(String::new(), channel.name.clone())
                    };
                    self.whisper_once(channel.name.clone(), Target::List(list));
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

    /// What the list being edited can be given.
    fn editor_offer(&self) -> Option<Offer> {
        self.whisper_offer(&self.whisper_editor.as_ref()?.list)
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

    fn open_editor(&mut self, index: Option<usize>, list: List) {
        self.end_recording();
        self.ui.member_menu = None;
        self.ui.open = None;
        self.whisper_editor = Some(Editor {
            index,
            list,
            aside: None,
            error: None,
            remove_armed: false,
        });
        if self.settings_page.is_none() {
            self.open_settings(crate::SettingsPage::Whisper);
        }
        self.sync_fields();
    }

    fn save_editor(&mut self) {
        self.end_recording();
        let Some(editor) = self.whisper_editor.clone() else {
            return;
        };
        let mut list = editor.list;
        list.name = list.name.trim().to_owned();
        if list.name.is_empty() {
            if let Some(editor) = &mut self.whisper_editor {
                editor.error = Some("Give the list a name.".into());
            }
            return;
        }
        if let Whom::Group(group) = &list.to
            && group.kind.has_id()
            && group.id == 0
        {
            if let Some(editor) = &mut self.whisper_editor {
                editor.error = Some("Choose a group.".into());
            }
            return;
        }
        let mut next = self.whisper.clone();
        match editor.index {
            Some(index) if index < next.lists.len() => next.lists[index] = list,
            _ => next.lists.push(list),
        }
        if let Err(error) = self.keybinds.parse_with(&next) {
            if let Some(editor) = &mut self.whisper_editor {
                editor.error = Some(format!("{error:#}"));
            }
            return;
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

impl Offer {
    /// The groups a whisper of this kind can go to, by their number.
    pub fn groups(&self, kind: GroupKind) -> &[(u64, String)] {
        match kind {
            GroupKind::ServerGroup => &self.server_groups,
            GroupKind::ChannelGroup => &self.channel_groups,
            GroupKind::ChannelCommanders | GroupKind::Everyone => &[],
        }
    }
}

impl Editor {
    /// Whispers to a group from here on, of the server `offer` is from if it's one a server has.
    fn aim_at_group(&mut self, kind: GroupKind, offer: Option<Offer>) {
        let scope = match &self.list.to {
            Whom::Group(now) if now.kind == kind => return,
            Whom::Group(now) => now.scope,
            Whom::Listed(_) => Scope::Everywhere,
        };
        let first = offer.as_ref().and_then(|offer| offer.groups(kind).first());
        let group = Whom::Group(Group {
            kind,
            id: first.map_or(0, |(id, _)| *id),
            scope,
        });
        let server = self.list.server.clone();
        if first.is_some() {
            self.list.server = offer.map(|offer| offer.server).unwrap_or_default();
        }
        if let Whom::Listed(entries) = std::mem::replace(&mut self.list.to, group) {
            self.aside = Some((entries, server));
        }
    }

    /// Goes back to people and channels, as they were.
    fn aim_at_people(&mut self) {
        if matches!(self.list.to, Whom::Listed(_)) {
            return;
        }
        let mut entries = Vec::new();
        if let Some((aside, server)) = self.aside.take() {
            (entries, self.list.server) = (aside, server);
        }
        self.list.to = Whom::Listed(entries);
    }

    /// Makes the list one for this server. A group is a number, which means another one there,
    /// unless `offer`, which its name was shown from, is that server's.
    fn set_server(&mut self, address: String, offer: Option<Offer>) {
        let same = |known: &str| known.trim().eq_ignore_ascii_case(&address);
        if let Whom::Group(group) = &mut self.list.to
            && group.kind.has_id()
            && !same(&self.list.server)
            && !offer.is_some_and(|offer| same(&offer.server))
        {
            group.id = 0;
        }
        if let Some((_, server)) = &mut self.aside {
            server.clone_from(&address);
        }
        if !same(&self.list.server) {
            self.list.server_uid.clear();
        }
        self.list.server = address;
    }

    fn add(&mut self, entry: Entry) {
        let Whom::Listed(entries) = &mut self.list.to else {
            return;
        };
        if !entries.contains(&entry)
            && !entries.iter().any(|known| match (known, &entry) {
                (Entry::Client { uid: a, .. }, Entry::Client { uid: b, .. }) => a == b,
                (Entry::Channel { path: a, .. }, Entry::Channel { path: b, .. }) => a == b,
                _ => false,
            })
        {
            entries.push(entry);
        }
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
    if group.unchosen() {
        return group.title();
    }
    let named = |groups: &[client::Group], kind: &str| {
        groups
            .iter()
            .find(|known| known.id == group.id)
            .map_or_else(
                || format!("{kind} {}", group.id),
                |known| format!("{kind} {}", known.name),
            )
    };
    let who = match group.kind {
        GroupKind::ServerGroup => named(&state.server_groups, "Server group"),
        GroupKind::ChannelGroup => named(&state.channel_groups, "Channel group"),
        kind => kind.title().to_owned(),
    };
    match group.scope {
        Scope::Everywhere => who,
        scope => format!("{who} · {}", scope.title().to_lowercase()),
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
