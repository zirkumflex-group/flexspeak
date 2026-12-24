//! Settings > Whisper and whispering itself, on the app's side: the lists being edited or
//! imported, what starts a whisper, and on which server.
//!
//! A whisper that can't reach anybody is still a whisper: while its key is held, what you say
//! goes nowhere, and the card over the voice buttons says why. It never falls back to the
//! channel, which would tell everyone there what was meant for one person.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use crate::alerts::Source;
use crate::ts3_import::Found;
use crate::whisper::{self, Entry, Going, Group, GroupKind, Key, List, Scope, Target, Whom};
use crate::{App, Task, client, hub, shortcuts};

/// The place the list being edited records its key under, which no saved list has.
pub const EDITOR: usize = usize::MAX;

#[derive(Debug, Clone)]
pub struct Editor {
    /// The saved list being changed; `None` for a new one.
    pub index: Option<usize>,
    pub list: List,
    /// Its people and channels while "Whisper to" is a group, to have them back.
    entries: Vec<Entry>,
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
    Server(usize),
    Toggle(bool),
    AddPerson(usize),
    AddChannel(usize),
    Remove(usize),
    Subchannels(usize, bool),
    /// Whisper to a group instead of people and channels, or back.
    GroupKind(Option<GroupKind>),
    GroupId(usize),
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
    ImportChoose,
    ImportFiles(Vec<PathBuf>),
    ImportPick(usize, bool),
    ImportConfirm,
    ImportCancel,
}

/// People and channels on a server, as the editor offers them.
pub struct Offer {
    pub people: Vec<(String, String)>,
    pub channels: Vec<String>,
    pub server_groups: Vec<(u64, String)>,
    pub channel_groups: Vec<(u64, String)>,
}

impl App {
    /// The saved servers a list can be for, after "Any server".
    pub(crate) fn whisper_servers(&self) -> Vec<(String, String)> {
        self.servers
            .iter()
            .map(|server| {
                let address = server.address.trim().to_owned();
                (address, server.title().to_owned())
            })
            .collect()
    }

    /// The name a list's server is shown by.
    pub(crate) fn whisper_server_name(&self, address: &str) -> String {
        if address.is_empty() {
            return "Any server".into();
        }
        self.whisper_servers()
            .into_iter()
            .find(|(saved, _)| saved.eq_ignore_ascii_case(address))
            .map_or_else(|| address.to_owned(), |(_, name)| name)
    }

    /// Who and what the connected server has to add to a list.
    pub(crate) fn whisper_offer(&self) -> Option<Offer> {
        if !self.live() {
            return None;
        }
        let state = &self.server().state;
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
            people,
            channels,
            server_groups: groups(&state.server_groups),
            channel_groups: groups(&state.channel_groups),
        })
    }

    /// A list's key, or the reply's, as the shortcut rows show it.
    pub(crate) fn whisper_key(&self, binding: shortcuts::Binding) -> String {
        match binding {
            shortcuts::Binding::Whisper(Key::Reply) => self.whisper.reply_key.clone(),
            shortcuts::Binding::Whisper(Key::List(EDITOR)) => self
                .whisper_editor
                .as_ref()
                .map(|editor| editor.list.key.clone())
                .unwrap_or_default(),
            shortcuts::Binding::Whisper(Key::List(index)) => self
                .whisper
                .lists
                .get(index)
                .map(|list| list.key.clone())
                .unwrap_or_default(),
            other => self.keybind_draft.get(other).to_owned(),
        }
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
    fn whisper_server(&self, list: &List) -> Option<hub::SessionId> {
        let up = |session: &&crate::ServerSession| session.connected && !session.stopping;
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
        // Nobody could hear you anyway, whatever you say.
        if self.loopback || !self.sessions.iter().any(|session| session.connected) {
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
        let others = |session: &crate::ServerSession| session.id != id && session.connected;
        let Some(whispering) = self.whispering.clone().filter(|w| w.server == Some(id)) else {
            return;
        };
        if !self.sessions.iter().any(others) {
            return self.stop_whisper();
        }
        self.whisper_to(Whispering {
            server: None,
            target: Arc::new(Target::Nobody),
            trouble: Some(format!("Disconnected from {}", title.unwrap_or_default())),
            ..whispering
        });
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
                capture.error = Some(format!("{error:#}"));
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
        self.alerts.begin(Source::Shortcuts);
        if let Err(error) = self.keybinds.parse_with(&next) {
            self.alerts.raise(Source::Shortcuts, format!("{error:#}"));
            return false;
        }
        // A whisper going on stops when its list changes under it.
        self.stop_whisper();
        let keys = self.keybinds.clone();
        if self.key_capture.is_none()
            && let Err(error) = self.configure_shortcuts(&keys, &next)
        {
            self.alerts.raise(Source::Shortcuts, format!("{error:#}"));
            return false;
        }
        self.whisper_shared.configure(&next);
        self.whisper = next.clone();
        self.save_preference(
            |saved| saved.whisper = next,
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
            Msg::Server(index) => {
                let servers = self.whisper_servers();
                if let Some(editor) = &mut self.whisper_editor {
                    editor.list.server = match index {
                        0 => String::new(),
                        index => servers
                            .get(index - 1)
                            .map(|(address, _)| address.clone())
                            .unwrap_or_default(),
                    };
                }
            }
            Msg::Toggle(toggle) => {
                if let Some(editor) = &mut self.whisper_editor {
                    editor.list.toggle = toggle;
                }
            }
            Msg::AddPerson(index) => {
                let person = self
                    .whisper_offer()
                    .and_then(|offer| offer.people.get(index).cloned());
                if let (Some((uid, name)), Some(editor)) = (person, &mut self.whisper_editor) {
                    editor.add(Entry::Client { uid, name });
                }
            }
            Msg::AddChannel(index) => {
                let path = self
                    .whisper_offer()
                    .and_then(|offer| offer.channels.get(index).cloned());
                if let (Some(path), Some(editor)) = (path, &mut self.whisper_editor) {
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
                let first = self.whisper_offer().map(|offer| {
                    (
                        offer.server_groups.first().map(|g| g.0),
                        offer.channel_groups.first().map(|g| g.0),
                    )
                });
                if let Some(editor) = &mut self.whisper_editor {
                    editor.error = None;
                    let group = kind.map(|kind| Group {
                        kind,
                        id: match (kind, first) {
                            (GroupKind::ServerGroup, Some((Some(id), _))) => id,
                            (GroupKind::ChannelGroup, Some((_, Some(id)))) => id,
                            _ => 0,
                        },
                        scope: match &editor.list.to {
                            Whom::Group(group) => group.scope,
                            Whom::Listed(_) => Scope::Everywhere,
                        },
                    });
                    // The people and channels are set aside, for when you come back to them.
                    match (group, &mut editor.list.to) {
                        (Some(group), Whom::Listed(entries)) => {
                            editor.entries = std::mem::take(entries);
                            editor.list.to = Whom::Group(group);
                        }
                        (Some(group), Whom::Group(now)) => *now = group,
                        (None, Whom::Group(_)) => {
                            editor.list.to = Whom::Listed(std::mem::take(&mut editor.entries));
                        }
                        (None, Whom::Listed(_)) => {}
                    }
                }
            }
            Msg::GroupId(index) => {
                let offer = self.whisper_offer();
                if let Some(editor) = &mut self.whisper_editor
                    && let Whom::Group(group) = &mut editor.list.to
                    && let Some(offer) = offer
                {
                    let groups = if group.kind == GroupKind::ServerGroup {
                        &offer.server_groups
                    } else {
                        &offer.channel_groups
                    };
                    if let Some((id, _)) = groups.get(index) {
                        group.id = *id;
                    }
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
                let mut import = Import::default();
                for path in crate::identities::databases() {
                    match crate::ts3_import::read_settings(&path) {
                        Ok(found) => import.add(found),
                        Err(error) => {
                            tracing::info!(target: "flexspeak::whisper", %error, "TeamSpeak settings unreadable")
                        }
                    }
                }
                // With nothing found here, a file it exported is all there is to choose.
                let nothing = import.found.is_empty();
                self.whisper_import = Some(import);
                if nothing {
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
                        Err(error) => import.error = Some(format!("{error:#}")),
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
                    let mut list = candidate.found.list;
                    if !list.server.is_empty()
                        && !self
                            .servers
                            .iter()
                            .any(|server| server.address.trim().eq_ignore_ascii_case(&list.server))
                    {
                        list.server = String::new();
                    }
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
            entries: Vec::new(),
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
                editor.error = Some("Choose a group. Its server has to be connected.".into());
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

impl Editor {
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

/// A group whisper's target in words, with the group's name when the server has said it.
pub(crate) fn group_title(state: &client::Snapshot, group: &Group) -> String {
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
