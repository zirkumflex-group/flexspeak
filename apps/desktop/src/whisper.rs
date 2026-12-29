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
#[path = "whisper/tests.rs"]
mod tests;
