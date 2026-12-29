//! Settings > Whisper and whispering itself, on the app's side: the lists being edited or
//! imported, what starts a whisper, and on which server.
//!
//! A whisper that can't reach anybody is still a whisper: while its key is held, what you say
//! goes nowhere, and the card over the voice buttons says why. It never falls back to the
//! channel, which would tell everyone there what was meant for one person.

mod editor;
mod talking;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use crate::extras::Extra;
use crate::teamspeak_app::unread_problem;
use crate::ts3_import::Found;
use crate::ts6_import::Program;
use crate::whisper::{self, Entry, GroupKind, Key, List, Scope, Target, Whom};
use crate::{App, Task, client, file_words, hub, settings, shortcuts};

#[cfg(test)]
pub(crate) use editor::nodes;
pub use editor::{Candidate, Editor, Import};
use editor::{any_there, for_once, group_name, place, teamspeak_lists};
pub(crate) use editor::{channel_entry, channel_nodes, group_title, person};

/// The place the list being edited records its key under, which no saved list has.
pub const EDITOR: usize = usize::MAX;

/// What a list goes by while nobody is on it.
const NOBODY: &str = "New list";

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
    /// The lists in TeamSpeak's settings, and the programs whose settings couldn't be read.
    ImportFound(Vec<Found>, Vec<Program>),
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
                if !editor.remove_armed.press(Instant::now()) {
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
                    self.whisper_note = None;
                    return Task::Perform(Box::new(|| {
                        let (found, unread) = teamspeak_lists();
                        crate::Message::Whisper(Msg::ImportFound(found, unread))
                    }));
                }
            }
            Msg::ImportFound(found, unread) => {
                self.whisper_reading = false;
                // You went elsewhere meanwhile.
                let waiting = self.settings_page == Some(crate::SettingsPage::Whisper);
                if !waiting || self.whisper_editor.is_some() {
                    return Task::none();
                }
                let import = self.whisper_import.get_or_insert_with(Import::default);
                import.add(found);
                import.error = unread_problem(&unread);
                // With nothing found here, a file it exported is all there is to choose. Lists
                // that couldn't be read may still be there, which the dialog says.
                if import.found.is_empty() && import.error.is_none() {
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
                let (mut added, mut replaced) = (0, 0);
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
                        Some(at) => {
                            next.lists[at] = list;
                            replaced += 1;
                        }
                        None => {
                            next.lists.push(list);
                            added += 1;
                        }
                    }
                }
                tracing::info!(target: "flexspeak::whisper", lists = added + replaced, "imported");
                if added + replaced > 0 && self.save_whisper(next) {
                    self.whisper_note = Some(came_over(added, replaced));
                }
            }
            Msg::ImportCancel => self.whisper_import = None,
        }
        Task::none()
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
}

/// "2 whisper lists added, 1 replaced.", leaving out what there is none of.
fn came_over(added: usize, replaced: usize) -> String {
    let lists = |count: usize| match count {
        1 => "1 whisper list".to_owned(),
        n => format!("{n} whisper lists"),
    };
    match (added, replaced) {
        (added, 0) => format!("{} added.", lists(added)),
        (0, replaced) => format!("{} replaced.", lists(replaced)),
        (added, replaced) => format!("{} added, {replaced} replaced.", lists(added)),
    }
}

/// The number of the server or channel group a list whispers to; 0 while none is chosen.
pub(crate) fn numbered_group(list: &List) -> Option<u64> {
    match &list.to {
        Whom::Group(group) => group.kind.has_id().then_some(group.id),
        Whom::Listed(_) => None,
    }
}
