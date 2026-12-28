//! Whisper lists: talking to chosen people, channels or a group instead of your own channel.
//!
//! A list is kept the way TeamSpeak 3 keeps it, so lists imported from it work unchanged:
//! people by identity, channels by their path of names from the top (`Games/Raid night`), and
//! a group by kind and ID. A list either names people and channels, or one group, because the
//! two go to the server as different packets. Nothing here touches the network; `resolve`
//! turns a list into the IDs a whisper packet carries, for the server as it is right now.

use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

/// The most people and channels one whisper names. TeamSpeak 3 servers are said to drop one
/// with more, so that nobody at all hears it; 6.0.0-beta14 takes more.
pub const MOST_TARGETS: usize = 64;

/// How many letters a list's name can have as it is typed here.
pub const LONGEST_NAME: usize = 64;

/// Settings > Whisper.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lists: Vec<List>,
    /// Held: whispers back to whoever whispered to you last.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reply_key: String,
    /// Off: whispers to you are dropped, with no cue.
    #[serde(skip_serializing_if = "is_true")]
    pub accept: bool,
    /// Everyone else is played at half volume while someone whispers to you.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub duck: bool,
}

fn is_true(value: &bool) -> bool {
    *value
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lists: Vec::new(),
            reply_key: String::new(),
            accept: true,
            duck: false,
        }
    }
}

impl Settings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The shortcut that whispers to a list, or back; empty without one.
    pub fn shortcut(&self, key: Key) -> &str {
        match key {
            Key::Reply => &self.reply_key,
            Key::List(index) => self.lists.get(index).map_or("", |list| &list.key),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct List {
    /// Stays the same when the list is renamed; TeamSpeak 3's own ID for an imported list.
    pub id: String,
    pub name: String,
    /// The saved server's address it is for; empty for any server where its targets are.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub server: String,
    /// The ID of a server whose address nobody here knows yet, which an imported list can be
    /// for: `server` is its name until you are on it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub server_uid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    /// One press starts the whisper and the next ends it, instead of holding the key.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub toggle: bool,
    pub to: Whom,
}

impl List {
    pub fn new(id: String, name: String) -> Self {
        Self {
            id,
            name,
            server: String::new(),
            server_uid: String::new(),
            key: String::new(),
            toggle: false,
            to: Whom::Listed(Vec::new()),
        }
    }

    /// Whether this list can be used on the server at `address`.
    pub fn for_server(&self, address: &str) -> bool {
        let known = self.server_uid.is_empty();
        self.server.is_empty() || known && self.server.trim().eq_ignore_ascii_case(address.trim())
    }

    /// What the list whispers to, in a few words.
    pub fn summary(&self) -> String {
        match &self.to {
            Whom::Listed(entries) if entries.is_empty() => "Nobody yet".into(),
            Whom::Listed(entries) => called(entries),
            Whom::Group(group) => group.title(),
        }
    }
}

/// People and channels in a few words, short enough to be a list's name: "Mara", "Mara and
/// Theo", "Mara, Theo and 3 more". Empty for nobody.
pub fn called(entries: &[Entry]) -> String {
    let named = |count: usize| {
        let names: Vec<String> = entries[..count].iter().map(Entry::name).collect();
        match (names.as_slice(), entries.len() - count) {
            ([rest @ .., last], 0) if !rest.is_empty() => {
                format!("{} and {last}", rest.join(", "))
            }
            (names, 0) => names.concat(),
            (names, more) => format!("{} and {more} more", names.join(", ")),
        }
    };
    let most = match entries.len() {
        0 => return String::new(),
        few @ 1..=3 => few,
        _ => 2,
    };
    let fits = |name: &String| name.chars().count() <= LONGEST_NAME;
    let shorter = || named(1).chars().take(LONGEST_NAME).collect();
    (1..=most)
        .rev()
        .map(named)
        .find(fits)
        .unwrap_or_else(shorter)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Whom {
    Listed(Vec<Entry>),
    Group(Group),
}

impl Whom {
    /// The people and channels; none for a group.
    pub fn entries(&self) -> &[Entry] {
        match self {
            Self::Listed(entries) => entries,
            Self::Group(_) => &[],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Entry {
    /// `uid` is the identity as the app keys it (`client::uid_key`); `name` was their name
    /// when added, shown while they are away.
    Client { uid: String, name: String },
    /// The channel's names from the top, separated by `/`. One in a name is written `\/`, though
    /// lists from before have it as it is.
    Channel {
        path: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        subchannels: bool,
    },
}

impl Entry {
    /// What people call it: their name, or the channel's own without where it is.
    pub fn name(&self) -> String {
        match self {
            Self::Client { name, .. } => name.trim().to_owned(),
            Self::Channel { path, .. } => {
                let names = names(path);
                names.last().map(|name| readable(name)).unwrap_or_default()
            }
        }
    }

    /// The name of what a channel is in, unless that is the server itself.
    pub fn inside(&self) -> Option<String> {
        let Self::Channel { path, .. } = self else {
            return None;
        };
        let names = names(path);
        names.iter().rev().nth(1).map(|name| readable(name))
    }

    /// Whether both are the same person or channel, whatever else is kept of them.
    pub fn same(&self, other: &Self) -> bool {
        let plain = |path: &str| path.replace(SLASH, "/");
        match (self, other) {
            (Self::Client { uid: a, .. }, Self::Client { uid: b, .. }) => a == b,
            (Self::Channel { path: a, .. }, Self::Channel { path: b, .. }) => {
                a == b || a.contains(SLASH) != b.contains(SLASH) && plain(a) == plain(b)
            }
            _ => false,
        }
    }
}

/// How a channel's path has a `/` that is part of a name.
const SLASH: &str = "\\/";

/// The names in a channel's path, from the top.
fn names(path: &str) -> Vec<String> {
    // Nobody can type this one in a name.
    let path = path.replace(SLASH, "\0");
    let names = path.split('/');
    names.map(|name| name.replace('\0', "/")).collect()
}

/// A channel's name as people read it: a spacer by its text alone (`[cspacer42]Police` reads
/// `Police`).
fn readable(name: &str) -> String {
    name.strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .filter(|(tag, text)| {
            tag.to_ascii_lowercase().contains("spacer") && !text.trim().is_empty()
        })
        .map_or(name, |(_, text)| text)
        .trim()
        .to_owned()
}

/// A whisper to a group of people, as the server works it out.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub kind: GroupKind,
    /// The server or channel group; unused for the other kinds.
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub scope: Scope,
}

impl Group {
    /// It is for one of a server's groups, and nobody has said which.
    pub fn unchosen(&self) -> bool {
        self.kind.has_id() && self.id == 0
    }

    pub fn title(&self) -> String {
        if self.unchosen() {
            return format!("No {} chosen", self.kind.title().to_lowercase());
        }
        let who = match self.kind {
            GroupKind::ServerGroup => format!("Server group {}", self.id),
            GroupKind::ChannelGroup => format!("Channel group {}", self.id),
            GroupKind::ChannelCommanders => "Channel commanders".into(),
            GroupKind::Everyone => "Everyone".into(),
        };
        match self.scope {
            Scope::Everywhere => who,
            scope => format!("{who} · {}", scope.title().to_lowercase()),
        }
    }
}

/// TeamSpeak's group whisper types, in their wire order.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    ServerGroup = 0,
    ChannelGroup = 1,
    ChannelCommanders = 2,
    Everyone = 3,
}

impl GroupKind {
    pub const ALL: [Self; 4] = [
        Self::ServerGroup,
        Self::ChannelGroup,
        Self::ChannelCommanders,
        Self::Everyone,
    ];

    pub fn from_wire(value: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| *kind as i64 == value)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::ServerGroup => "Server group",
            Self::ChannelGroup => "Channel group",
            Self::ChannelCommanders => "Channel commanders",
            Self::Everyone => "Everyone",
        }
    }

    pub fn has_id(self) -> bool {
        matches!(self, Self::ServerGroup | Self::ChannelGroup)
    }
}

/// Where a group whisper reaches, seen from your channel; TeamSpeak's wire order.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Everywhere = 0,
    MyChannel = 1,
    ParentChannel = 2,
    AllParentChannels = 3,
    MyChannelFamily = 4,
    /// From the topmost channel over yours down, everything under it.
    WholeFamily = 5,
    Subchannels = 6,
}

impl Scope {
    pub const ALL: [Self; 7] = [
        Self::Everywhere,
        Self::MyChannel,
        Self::ParentChannel,
        Self::AllParentChannels,
        Self::MyChannelFamily,
        Self::WholeFamily,
        Self::Subchannels,
    ];

    pub fn from_wire(value: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|scope| *scope as i64 == value)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Everywhere => "Everywhere",
            Self::MyChannel => "My channel",
            Self::ParentChannel => "Parent channel",
            Self::AllParentChannels => "All parent channels",
            Self::MyChannelFamily => "My channel and subchannels",
            Self::WholeFamily => "My whole channel family",
            Self::Subchannels => "Subchannels",
        }
    }

    /// The channels it covers, seen from `mine`; `None` for all of them.
    fn channels(self, channels: &[ChannelNode], mine: u64) -> Option<Vec<u64>> {
        let parent = |id: u64| {
            let channel = channels.iter().find(|channel| channel.id == id)?;
            (channel.parent != 0).then_some(channel.parent)
        };
        let mut above = Vec::new();
        let mut at = mine;
        while let Some(next) = parent(at).filter(|next| !above.contains(next)) {
            above.push(next);
            at = next;
        }
        let family = |id: u64| {
            let mut ids = vec![id];
            descendants(channels, id, &mut ids);
            ids
        };
        Some(match self {
            Self::Everywhere => return None,
            Self::MyChannel => vec![mine],
            Self::ParentChannel => above.first().copied().into_iter().collect(),
            Self::AllParentChannels => above,
            Self::MyChannelFamily => family(mine),
            Self::WholeFamily => family(above.last().copied().unwrap_or(mine)),
            Self::Subchannels => family(mine).split_off(1),
        })
    }
}

/// A channel as `resolve` needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelNode {
    pub id: u64,
    pub parent: u64,
    pub name: String,
}

/// Someone on the server as `resolve` needs them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientNode {
    pub id: u16,
    pub uid: String,
    pub channel: u64,
    pub server_groups: Vec<u64>,
    pub channel_group: u64,
}

/// What one whisper packet is addressed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    Listed {
        channels: Vec<u64>,
        clients: Vec<u16>,
    },
    Group {
        kind: u8,
        scope: u8,
        id: u64,
    },
}

impl Default for Resolved {
    fn default() -> Self {
        Self::Listed {
            channels: Vec::new(),
            clients: Vec::new(),
        }
    }
}

impl Resolved {
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Listed { channels, clients } if channels.is_empty() && clients.is_empty())
    }
}

/// The path a list keeps a channel by.
pub fn channel_path(channels: &[ChannelNode], id: u64) -> Option<String> {
    let mut names = Vec::new();
    let mut at = id;
    // A loop in a broken tree ends at its length.
    for _ in 0..=channels.len() {
        if at == 0 {
            names.reverse();
            return Some(names.join("/"));
        }
        let channel = channels.iter().find(|channel| channel.id == at)?;
        names.push(channel.name.replace('/', SLASH));
        at = channel.parent;
    }
    None
}

/// The channel at `path`. Names are compared as written; if none matches, ignoring case.
pub fn find_channel(channels: &[ChannelNode], path: &str) -> Option<u64> {
    let exact = |a: &str, b: &str| a == b;
    let alike = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    find_below(channels, 0, path, exact).or_else(|| find_below(channels, 0, path, alike))
}

/// The channel at the end of `path`, which starts in `parent`. Lists from before don't tell the
/// `/` in a name from the one after it, so what comes before each of them may be a name.
fn find_below(
    channels: &[ChannelNode],
    parent: u64,
    path: &str,
    same: fn(&str, &str) -> bool,
) -> Option<u64> {
    /// More letters than a channel's name can have.
    const LONGEST: usize = 512;
    let ends = path.match_indices('/').map(|(at, _)| at);
    let mut ends = (ends.chain([path.len()])).take_while(|end| *end <= LONGEST);
    ends.find_map(|end| {
        let name = path[..end].replace(SLASH, "/");
        let mut below = channels.iter().filter(|channel| channel.parent == parent);
        let channel = below.find(|channel| same(&channel.name, &name))?;
        match path.get(end + 1..) {
            Some(rest) => find_below(channels, channel.id, rest, same),
            None => Some(channel.id),
        }
    })
}

fn descendants(channels: &[ChannelNode], id: u64, out: &mut Vec<u64>) {
    for child in channels.iter().filter(|channel| channel.parent == id) {
        if !out.contains(&child.id) {
            out.push(child.id);
            descendants(channels, child.id, out);
        }
    }
}

/// The IDs `target` stands for on this server, leaving out yourself (`own`) and whoever isn't
/// there. People in a channel the list names are reached through the channel, and past
/// [`MOST_TARGETS`] the last ones are left out.
pub fn resolve(
    target: &Target,
    channels: &[ChannelNode],
    clients: &[ClientNode],
    own: u16,
) -> Resolved {
    let list = match target {
        Target::Nobody => return Resolved::default(),
        Target::Person { id, uid } => {
            let others = || clients.iter().filter(|client| client.id != own);
            let person = others()
                .find(|client| client.id == *id && client.uid == *uid)
                .or_else(|| others().find(|client| !uid.is_empty() && client.uid == *uid));
            return Resolved::Listed {
                channels: Vec::new(),
                clients: person.map(|client| client.id).into_iter().collect(),
            };
        }
        Target::List(list) => list,
    };
    let entries = match &list.to {
        Whom::Group(group) => {
            return Resolved::Group {
                kind: group.kind as u8,
                scope: group.scope as u8,
                id: if group.kind.has_id() { group.id } else { 0 },
            };
        }
        Whom::Listed(entries) => entries,
    };
    let mut ids = Vec::new();
    for entry in entries {
        if let Entry::Channel { path, subchannels } = entry
            && let Some(id) = find_channel(channels, path)
        {
            if !ids.contains(&id) {
                ids.push(id);
            }
            if *subchannels {
                descendants(channels, id, &mut ids);
            }
        }
    }
    let mut people = Vec::new();
    for entry in entries {
        if let Entry::Client { uid, .. } = entry
            && !uid.is_empty()
        {
            for client in clients.iter().filter(|client| client.uid == *uid) {
                if client.id != own
                    && !people.contains(&client.id)
                    && !ids.contains(&client.channel)
                {
                    people.push(client.id);
                }
            }
        }
    }
    if ids.len() + people.len() > MOST_TARGETS {
        // An empty channel is nobody's loss.
        ids.retain(|id| clients.iter().any(|client| client.channel == *id));
        ids.truncate(MOST_TARGETS);
        people.truncate(MOST_TARGETS - ids.len());
    }
    Resolved::Listed {
        channels: ids,
        clients: people,
    }
}

/// Who hears a whisper, as far as it can be told from here. `None` for channel commanders:
/// the server doesn't say who they are.
pub fn hearers(
    to: &Resolved,
    channels: &[ChannelNode],
    clients: &[ClientNode],
    own: u16,
) -> Option<Vec<u16>> {
    let others = clients.iter().filter(|client| client.id != own);
    let (kind, scope, group) = match to {
        Resolved::Listed {
            channels: ids,
            clients: people,
        } => {
            return Some(
                others
                    .filter(|client| ids.contains(&client.channel) || people.contains(&client.id))
                    .map(|client| client.id)
                    .collect(),
            );
        }
        Resolved::Group { kind, scope, id } => (
            GroupKind::from_wire(i64::from(*kind))?,
            Scope::from_wire(i64::from(*scope))?,
            *id,
        ),
    };
    if kind == GroupKind::ChannelCommanders {
        return None;
    }
    let you = clients.iter().find(|client| client.id == own);
    let within = scope.channels(channels, you.map_or(0, |you| you.channel));
    Some(
        others
            .filter(|client| {
                within
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&client.channel))
            })
            .filter(|client| match kind {
                GroupKind::ServerGroup => client.server_groups.contains(&group),
                GroupKind::ChannelGroup => client.channel_group == group,
                _ => true,
            })
            .map(|client| client.id)
            .collect(),
    )
}

/// A key that whispers while it is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// The list at this place in Settings > Whisper.
    List(usize),
    /// Whispers back to whoever whispered last.
    Reply,
}

/// What a whisper goes to. It travels with every frame of your voice, so nothing said to one
/// can come out at another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    List(List),
    /// One person. Servers hand a client ID on to someone else once it is free, so it counts
    /// only together with their identity, which also finds them again after they reconnect.
    Person {
        id: u16,
        uid: String,
    },
    /// Nobody can be reached, as when a list's server isn't connected. The key is held all the
    /// same, so what you say goes nowhere rather than to your channel.
    Nobody,
}

/// The whisper going on: on which server, and to whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Going {
    pub server: u64,
    pub target: Arc<Target>,
}

/// What the window tells the servers and the audio thread about whispering, without a message:
/// your voice must turn away from the channel at once, and before anything else is said.
#[derive(Debug)]
pub struct Shared {
    now: Mutex<Option<(Going, Option<Key>)>>,
    pub accept: AtomicBool,
    pub duck: AtomicBool,
    /// When a whisper to you last came in, on any server.
    heard: Mutex<Option<Instant>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            now: Mutex::default(),
            accept: true.into(),
            duck: false.into(),
            heard: Mutex::default(),
        }
    }
}

impl Shared {
    /// Everyone else stays quieter this long after a whisper's last packet.
    const DUCK: Duration = Duration::from_millis(600);

    /// Starts whispering, or stops. `held` is the key whose release ends it.
    pub fn set(&self, going: Option<Going>, held: Option<Key>) {
        *lock(&self.now) = going.map(|going| (going, held));
    }

    pub fn going(&self) -> Option<Going> {
        lock(&self.now).as_ref().map(|(going, _)| going.clone())
    }

    /// A key was let go. The system says so on a thread of its own, so this ends the whisper
    /// even while the window is busy.
    pub fn released(&self, key: Key) {
        let mut now = lock(&self.now);
        if now.as_ref().is_some_and(|(_, held)| *held == Some(key)) {
            *now = None;
        }
    }

    pub fn configure(&self, settings: &Settings) {
        self.accept.store(settings.accept, Ordering::Release);
        self.duck.store(settings.duck, Ordering::Release);
    }

    /// Someone whispered to you just now.
    pub fn hear(&self, now: Instant) {
        *lock(&self.heard) = Some(now);
    }

    /// What everyone else's volume is multiplied by.
    pub fn others(&self, now: Instant) -> f32 {
        let whispered = self.duck.load(Ordering::Acquire)
            && lock(&self.heard).is_some_and(|at| now.saturating_duration_since(at) < Self::DUCK);
        if whispered { 0.5 } else { 1.0 }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One encoded voice frame for the channel (`None`), or as a whisper.
pub fn voice_packet(
    target: Option<&Resolved>,
    codec: tsproto_packets::packets::CodecType,
    data: &[u8],
) -> tsproto_packets::packets::OutPacket {
    use tsproto_packets::packets::{AudioData, OutAudio};
    match target {
        None => OutAudio::new(&AudioData::C2S { id: 0, codec, data }),
        Some(Resolved::Listed { channels, clients }) => OutAudio::new(&AudioData::C2SWhisper {
            id: 0,
            codec,
            channels: channels.clone(),
            clients: clients.clone(),
            data,
        }),
        Some(Resolved::Group { kind, scope, id }) => OutAudio::new(&AudioData::C2SWhisperNew {
            id: 0,
            codec,
            whisper_type: *kind,
            target: *scope,
            target_id: *id,
            data,
        }),
    }
}

/// A new list's ID, unlike any in `taken`.
pub fn new_id(taken: &[List]) -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    let mut id: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    while taken.iter().any(|list| list.id == id) {
        id.push('0');
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u64, parent: u64, name: &str) -> ChannelNode {
        ChannelNode {
            id,
            parent,
            name: name.into(),
        }
    }

    fn tree() -> Vec<ChannelNode> {
        vec![
            node(1, 0, "Lobby"),
            node(2, 0, "[cspacer42]Polizeistreifen - ALTIS"),
            node(3, 2, "Leitstelle - Altis"),
            node(4, 3, "Funk 1"),
            node(5, 0, "[cspacer46]THW Einsatz"),
            node(6, 5, "Einsatzleitung - ALTIS"),
        ]
    }

    fn client(id: u16, uid: &str, channel: u64) -> ClientNode {
        ClientNode {
            id,
            uid: uid.into(),
            channel,
            ..ClientNode::default()
        }
    }

    fn listed(entries: Vec<Entry>) -> List {
        List {
            to: Whom::Listed(entries),
            ..List::new("id".into(), "List".into())
        }
    }

    #[test]
    fn channel_paths_go_both_ways_and_fall_back_to_any_case() {
        let channels = tree();
        assert_eq!(
            channel_path(&channels, 3).as_deref(),
            Some("[cspacer42]Polizeistreifen - ALTIS/Leitstelle - Altis")
        );
        assert_eq!(
            find_channel(
                &channels,
                "[cspacer42]Polizeistreifen - ALTIS/Leitstelle - Altis"
            ),
            Some(3)
        );
        assert_eq!(find_channel(&channels, "lobby"), Some(1));
        assert_eq!(find_channel(&channels, "Leitstelle - Altis"), None);
        assert_eq!(find_channel(&channels, "Lobby/Missing"), None);
        let read = |path: &str| {
            let entry = Entry::Channel {
                path: path.into(),
                subchannels: false,
            };
            (entry.inside().unwrap_or_default(), entry.name())
        };
        let of = |inside: &str, name: &str| (inside.to_owned(), name.to_owned());
        assert_eq!(
            read("[cspacer42]Polizeistreifen - ALTIS/Leitstelle - Altis"),
            of("Polizeistreifen - ALTIS", "Leitstelle - Altis")
        );
        assert_eq!(read("[spacer0]/A"), of("[spacer0]", "A"));
        assert_eq!(read("Talk 1\\/2/Gate"), of("Talk 1/2", "Gate"));
        assert_eq!(read("Talk 1\\/2"), of("", "Talk 1/2"));
    }

    /// Lists from before kept such a name as it is, and never found it.
    #[test]
    fn a_channel_with_a_slash_in_its_name_is_found() {
        let mut channels = tree();
        channels.extend([
            node(7, 2, "957 Golf (Staatsbankchannel/Asservatenk.)"),
            node(8, 7, "Gate 1/2"),
            node(9, 0, "957 Golf (Staatsbankchannel"),
        ]);
        for id in 1..=9 {
            let path = channel_path(&channels, id).unwrap();
            assert_eq!(find_channel(&channels, &path), Some(id), "{path}");
        }
        let from_before =
            "[cspacer42]Polizeistreifen - ALTIS/957 Golf (Staatsbankchannel/Asservatenk.)";
        assert_eq!(find_channel(&channels, from_before), Some(7));
        let entry = |path: &str| Entry::Channel {
            path: path.into(),
            subchannels: false,
        };
        let now = channel_path(&channels, 7).unwrap();
        assert!(entry(from_before).same(&entry(&now)), "it is ticked");
        assert!(!entry(&now).same(&entry("957 Golf")));
        let deeper = format!("{from_before}/gate 1/2");
        assert_eq!(find_channel(&channels, &deeper), Some(8));
        assert_eq!(
            find_channel(&channels, &format!("{from_before}/Gate 1")),
            None
        );
        assert_eq!(find_channel(&channels, "Lobby/"), None);
        assert_eq!(find_channel(&channels, ""), None);
    }

    #[test]
    fn listed_whispers_skip_yourself_the_absent_and_people_already_reached() {
        let list = listed(vec![
            Entry::Channel {
                path: "[cspacer42]Polizeistreifen - ALTIS/Leitstelle - Altis".into(),
                subchannels: true,
            },
            Entry::Channel {
                path: "Gone".into(),
                subchannels: false,
            },
            Entry::Client {
                uid: "aa".into(),
                name: "Mara".into(),
            },
            Entry::Client {
                uid: "bb".into(),
                name: "In Funk".into(),
            },
            Entry::Client {
                uid: "me".into(),
                name: "Me".into(),
            },
            Entry::Client {
                uid: "cc".into(),
                name: "Away".into(),
            },
        ]);
        let clients = [
            client(10, "aa", 1),
            client(11, "bb", 4),
            client(12, "me", 1),
        ];
        assert_eq!(
            resolve(&Target::List(list), &tree(), &clients, 12),
            Resolved::Listed {
                channels: vec![3, 4],
                clients: vec![10],
            }
        );
    }

    #[test]
    fn a_whisper_names_no_more_than_every_server_takes() {
        let person = |id: u16| Entry::Client {
            uid: id.to_string(),
            name: id.to_string(),
        };
        let mut entries: Vec<Entry> = (1..=70).map(person).collect();
        for path in ["Lobby", "[cspacer42]Polizeistreifen - ALTIS"] {
            entries.push(Entry::Channel {
                path: path.into(),
                subchannels: false,
            });
        }
        let list = Target::List(listed(entries));
        let mut clients: Vec<_> = (1..=70).map(|id| client(id, &id.to_string(), 6)).collect();
        clients.push(client(80, "80", 1));
        let Resolved::Listed { channels, clients } = resolve(&list, &tree(), &clients, 90) else {
            panic!("a list");
        };
        assert_eq!(channels, [1], "only the channel with someone in it");
        assert_eq!(clients.len(), MOST_TARGETS - 1);
    }

    #[test]
    fn a_person_is_who_they_are_and_not_their_number() {
        let mara = Target::Person {
            id: 7,
            uid: "mara".into(),
        };
        let reached = |clients: &[ClientNode]| match resolve(&mara, &tree(), clients, 1) {
            Resolved::Listed { clients, .. } => clients,
            group => panic!("{group:?}"),
        };
        assert_eq!(reached(&[client(7, "mara", 1), client(8, "mara", 1)]), [7]);
        // They reconnected, and somebody else has their old number.
        assert_eq!(reached(&[client(7, "theo", 1), client(9, "mara", 1)]), [9]);
        assert_eq!(reached(&[client(7, "theo", 1)]), [0u16; 0]);
    }

    #[test]
    fn a_group_reaches_its_people_within_the_scope_seen_from_you() {
        let with = |id: u16, channel: u64, group: u64| ClientNode {
            server_groups: vec![group],
            channel_group: group + 1,
            ..client(id, "", channel)
        };
        // You are in Leitstelle, under the first spacer and over Funk 1.
        let clients = [
            client(1, "me", 3),
            with(2, 3, 5),
            with(3, 2, 5),
            with(4, 4, 5),
            with(5, 6, 5),
            with(6, 4, 9),
        ];
        let heard = |kind: GroupKind, id: u64, scope: Scope| {
            let to = Resolved::Group {
                kind: kind as u8,
                scope: scope as u8,
                id,
            };
            hearers(&to, &tree(), &clients, 1)
        };
        let of = |scope| heard(GroupKind::ServerGroup, 5, scope).unwrap();
        assert_eq!(of(Scope::Everywhere), [2, 3, 4, 5]);
        assert_eq!(of(Scope::MyChannel), [2]);
        assert_eq!(of(Scope::ParentChannel), [3]);
        assert_eq!(of(Scope::AllParentChannels), [3]);
        assert_eq!(of(Scope::MyChannelFamily), [2, 4]);
        assert_eq!(of(Scope::WholeFamily), [2, 3, 4]);
        assert_eq!(of(Scope::Subchannels), [4]);
        let all = Resolved::Group {
            kind: GroupKind::Everyone as u8,
            scope: Scope::Everywhere as u8,
            id: 0,
        };
        let others = hearers(&all, &tree(), &clients[1..], 1);
        assert_eq!(
            others.unwrap(),
            [2, 3, 4, 5, 6],
            "before you are listed yourself"
        );
        let all = heard(GroupKind::Everyone, 0, Scope::Subchannels).unwrap();
        assert_eq!(all, [4, 6]);
        let channel_group = heard(GroupKind::ChannelGroup, 10, Scope::Everywhere).unwrap();
        assert_eq!(channel_group, [6]);
        assert_eq!(
            heard(GroupKind::ChannelCommanders, 0, Scope::Everywhere),
            None,
            "the server doesn't say who they are"
        );
    }

    #[test]
    fn only_its_own_key_ends_a_whisper() {
        let shared = Shared::default();
        let going = Going {
            server: 1,
            target: Arc::new(Target::Nobody),
        };
        shared.set(Some(going.clone()), Some(Key::List(2)));
        shared.released(Key::Reply);
        shared.released(Key::List(1));
        assert_eq!(shared.going(), Some(going.clone()));
        shared.released(Key::List(2));
        assert_eq!(shared.going(), None);
        // One started with the mouse goes on until Stop.
        shared.set(Some(going.clone()), None);
        shared.released(Key::List(2));
        assert_eq!(shared.going(), Some(going));
    }

    #[test]
    fn everyone_else_is_quieter_only_while_asked_to_be_and_whispered_to() {
        let shared = Shared::default();
        let now = Instant::now();
        shared.hear(now);
        assert_eq!(shared.others(now), 1.0);
        shared.configure(&Settings {
            duck: true,
            ..Settings::default()
        });
        assert_eq!(shared.others(now), 0.5);
        assert_eq!(shared.others(now + Shared::DUCK), 1.0);
    }

    #[test]
    fn whisper_packets_carry_their_targets() {
        use tsproto_packets::packets::{CodecType, PacketType};
        let channel = voice_packet(None, CodecType::OpusVoice, &[1, 2]);
        assert_eq!(channel.header().packet_type(), PacketType::Voice);
        let listed = voice_packet(
            Some(&Resolved::Listed {
                channels: vec![7],
                clients: vec![3, 4],
            }),
            CodecType::OpusVoice,
            &[1, 2],
        );
        assert_eq!(listed.header().packet_type(), PacketType::VoiceWhisper);
        // Codec, one channel, two clients, the channel's 8 bytes, the clients' 2 each, the voice.
        assert_eq!(
            &listed.content()[2..],
            &[4, 1, 2, 0, 0, 0, 0, 0, 0, 0, 7, 0, 3, 0, 4, 1, 2]
        );
        let group = voice_packet(
            Some(&Resolved::Group {
                kind: 0,
                scope: 1,
                id: 12,
            }),
            CodecType::OpusVoice,
            &[9],
        );
        assert_eq!(group.header().packet_type(), PacketType::VoiceWhisper);
        assert_eq!(
            &group.content()[2..],
            &[4, 0, 1, 0, 0, 0, 0, 0, 0, 0, 12, 9]
        );
    }

    #[test]
    fn groups_carry_their_wire_values() {
        let list = List {
            to: Whom::Group(Group {
                kind: GroupKind::ChannelCommanders,
                id: 9,
                scope: Scope::MyChannelFamily,
            }),
            ..List::new("id".into(), "Commanders".into())
        };
        assert_eq!(
            resolve(&Target::List(list), &tree(), &[], 1),
            Resolved::Group {
                kind: 2,
                scope: 4,
                id: 0
            }
        );
    }

    #[test]
    fn settings_round_trip_and_stay_out_of_the_file_when_default() {
        assert_eq!(serde_json::to_string(&Settings::default()).unwrap(), "{}");
        let settings = Settings {
            lists: vec![List {
                server: "ts.example.com".into(),
                key: "Ctrl+Shift+1".into(),
                ..listed(vec![Entry::Client {
                    uid: "aa".into(),
                    name: "Mara".into(),
                }])
            }],
            reply_key: "Ctrl+Shift+R".into(),
            accept: false,
            duck: true,
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
        assert!(settings.lists[0].for_server("TS.example.com "));
        assert!(!settings.lists[0].for_server("other"));
    }

    #[test]
    fn a_few_people_and_channels_are_named_and_the_rest_counted() {
        let client = |name: &str| Entry::Client {
            uid: name.into(),
            name: name.into(),
        };
        let channel = |path: &str| Entry::Channel {
            path: path.into(),
            subchannels: false,
        };
        assert_eq!(listed(vec![]).summary(), "Nobody yet");
        assert_eq!(called(&[]), "");
        assert_eq!(called(&[client(" Mara ")]), "Mara");
        assert_eq!(called(&[client("Mara"), client("Theo")]), "Mara and Theo");
        let leads = channel("[cspacer42]Police - ALTIS/Dispatch");
        assert_eq!(
            called(&[client("Mara"), leads.clone(), channel("[cspacer1]Red Clan")]),
            "Mara, Dispatch and Red Clan"
        );
        let many = [client("A"), client("B"), client("C"), leads, client("D")];
        assert_eq!(called(&many), "A, B and 3 more");
        // As a list's name it fits where names are typed, whatever they are called.
        let long = |letter: &str| client(&letter.repeat(30));
        let three = [long("a"), long("b"), long("c")];
        let first = "a".repeat(30);
        assert_eq!(called(&three[..2]), format!("{first} and 1 more"));
        assert_eq!(called(&three), format!("{first} and 2 more"));
        assert_eq!(called(&[client(&"x".repeat(90))]).len(), LONGEST_NAME);
    }
}
