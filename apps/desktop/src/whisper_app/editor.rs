//! The dialog that makes a whisper list, and lists taken over from TeamSpeak.

use super::{EDITOR, numbered_group};
use crate::armed::Armed;
use crate::ts3_import::Found;
use crate::ts6_import::Program;
use crate::whisper::{self, Entry, Group, GroupKind, Key, List, Scope, Whom};
use crate::{App, client, hub, lyl};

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
    pub(super) from: Option<hub::SessionId>,
    /// Its server was chosen, or saved with it. That of a new list follows what is picked.
    placed: bool,
    /// It was for one server as it opened.
    pub(super) bound: bool,
    /// What it was on the other tab, to have it back.
    aside: Option<Side>,
    /// What is typed to find somebody.
    pub query: String,
    pub error: Option<String>,
    pub remove_armed: Armed,
}

impl Editor {
    /// Puts this on the list, or takes it off. What was on it as it was opened comes back as it
    /// was, in its old place.
    pub(super) fn tick(&mut self, entry: Entry) {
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
    pub(super) fn turn(&mut self, group: bool) {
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
    pub(super) fn set_server(&mut self, address: &str, shown: Option<&str>) {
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
    /// Why a file or TeamSpeak's settings couldn't be read.
    pub error: Option<String>,
}

impl Import {
    pub(super) fn add(&mut self, found: Vec<Found>) {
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

#[derive(Debug, Clone)]
pub struct Candidate {
    pub found: Found,
    pub picked: bool,
}

impl App {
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

    /// Opens the editor for the saved list at `index`, or for a new one with `who` on it: over
    /// Settings, or over what it was asked for on.
    pub(super) fn open_editor(&mut self, index: Option<usize>, who: Vec<Entry>) {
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
            remove_armed: Armed::default(),
            list,
        });
        self.settle_editor();
        self.sync_fields();
    }

    /// Which server a new list is for follows from what is on it. People are found wherever they
    /// are, but another server has channels of its own, so with several it is for the one these
    /// were picked on.
    pub(super) fn settle_editor(&mut self) {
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

    pub(super) fn save_editor(&mut self) {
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
pub(super) fn place(list: &mut List, address: &str) {
    address.clone_into(&mut list.server);
    list.server_uid.clear();
}

/// The lists in the settings of every TeamSpeak on this computer, and the programs whose settings
/// can't be read. Waits for the disk, and up to a second for a TeamSpeak that is writing.
pub(super) fn teamspeak_lists() -> (Vec<Found>, Vec<Program>) {
    let (mut all, mut unread) = (Vec::new(), Vec::new());
    for path in crate::identities::databases() {
        match crate::ts3_import::read_settings(&path) {
            Ok(found) => all.extend(found),
            Err(error) => {
                tracing::info!(target: "flexspeak::whisper", %error, "TeamSpeak settings unreadable");
                unread.push(Program::of(&path));
            }
        }
    }
    (all, unread)
}

/// A group whisper's target in words, with the group's name when the server has said it.
pub(crate) fn group_title(state: &client::Snapshot, group: &Group) -> String {
    match named_group(state, group) {
        Some(name) => within(format!("{} {name}", group.kind.title()), group.scope),
        None => group.title(),
    }
}

/// The same short enough to call a list by, without what kind of group it is.
pub(super) fn group_name(state: Option<&client::Snapshot>, group: &Group) -> String {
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
pub(super) fn any_there(state: &client::Snapshot, entries: &[Entry]) -> bool {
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
pub(super) fn for_once(name: String, entries: Vec<Entry>) -> List {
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
