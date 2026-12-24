use crate::audio::{AudioEngine, DeviceChoice, PlaybackVolume};
use crate::hub::{self, AudioHub, Link, SessionId, Voice};
use crate::profiler::{self, Category};
use crate::usage::{self, ConnectionUsage, NetworkUsage, ServerUsage, TrafficMeter};
use crate::{
    alerts::Source,
    command_flow::{AudioState, Controls, Flow, Operation, Ticket},
    streaming,
};
use anyhow::{Context, Result, bail};
use futures::StreamExt;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::mpsc;
use tsclientlib::{
    ChannelGroupId, ChannelId, ChannelPermissionHint, ClientDbId, ClientId, ClientPermissionHint,
    Codec, Connection, DisconnectOptions, GroupType, Identity, ServerGroupId, StreamItem,
    events::{Event as BookEvent, PropertyId, PropertyValue},
    messages::c2s,
    prelude::*,
};
use tsproto_packets::packets::{AudioData, CodecType, InAudioBuf, OutCommand, OutPacket};
use tsproto_types::crypto::EccKeyPrivP256;

/// One person's playback on this computer.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct UserAudio {
    pub volume_percent: u16,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// Whether "Even out voices" applies to them; off for a music bot it didn't recognise.
    #[serde(skip_serializing_if = "is_true")]
    pub even_out: bool,
}

impl Default for UserAudio {
    fn default() -> Self {
        Self {
            volume_percent: 100,
            muted: false,
            even_out: true,
        }
    }
}

impl UserAudio {
    pub const MAX_PERCENT: u16 = 200;

    pub fn gain(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            f32::from(self.volume_percent.min(Self::MAX_PERCENT)) / 100.0
        }
    }
}

fn is_true(value: &bool) -> bool {
    *value
}

/// How the people you hear are played, shared between the window and the voice threads.
#[derive(Debug, Default)]
pub struct Listening {
    /// What you've set for people, by identity. Anyone absent plays as the default.
    pub people: Mutex<HashMap<String, UserAudio>>,
    /// Settings > Audio > Even out voices.
    pub even_out: AtomicBool,
}

/// A TeamSpeak identity as text, for settings and lookups.
pub fn uid_key(uid: &[u8]) -> String {
    uid.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A uid as a server writes it: the base64 it was sent in. [`uid_key`] is this app's own form.
pub fn uid_text(uid: &[u8]) -> String {
    use base64::prelude::*;
    BASE64_STANDARD.encode(uid)
}

/// A public key's uid as TeamSpeak 6 writes it: base64 of the SHA-256 of the key as TeamSpeak
/// writes that. TeamSpeak 3 uses the SHA-1 (`EccKeyPubP256::get_uid`).
pub fn uid6(key: &tsproto_types::crypto::EccKeyPubP256) -> String {
    use base64::prelude::*;
    use sha2::Digest;
    BASE64_STANDARD.encode(sha2::Sha256::digest(key.to_ts().as_bytes()))
}

/// Tells one identity from another in a number, for [`hub::Playback::who`]. It is kept in a
/// file, so it has to be the same in every build. A uid is a digest, and so is the start of it.
fn uid_number(uid: &[u8]) -> u64 {
    uid.iter()
        .take(8)
        .fold(0, |number, byte| number << 8 | u64::from(*byte))
}

pub struct Config {
    pub listening: Arc<Listening>,
    pub id: SessionId,
    pub hub: Arc<AudioHub>,
    pub channel_health_visible: Arc<AtomicBool>,
    /// See every channel's members (subscribe to all), or only your own channel's.
    pub subscribe_all: Arc<AtomicBool>,
    /// Settings > Server > Hide system clients: server query logins (`serveradmin`, bots run
    /// over the query port) stay out of the tree and the activity feed.
    pub hide_system_clients: Arc<AtomicBool>,
    pub streaming_visible: Arc<AtomicBool>,
    pub video_surfaces: Arc<streaming::Surfaces>,
    pub playback_volume: Arc<PlaybackVolume>,
    pub audio_processing: crate::audio_processing::Settings,
    pub transmission: crate::transmission::Settings,
    pub ptt: Arc<AtomicBool>,
    pub whisper: Arc<crate::whisper::Shared>,
    pub address: String,
    pub nickname: String,
    pub password: String,
    /// Who to be there: an identity brought over from TeamSpeak, or `None` for Flexspeak's own.
    pub identity: Option<Identity>,
    /// The channel to be placed in on arrival, with its password: the server puts you there
    /// instead of its default channel, or in that one when it can't.
    pub channel: Option<(u64, String)>,
    /// Nobody pressed Connect just now: a first connect that gets nowhere is tried again like
    /// one that dropped, until it works or someone cancels it. The computer may have started
    /// faster than its network.
    pub unattended: bool,
    pub input: DeviceChoice,
    pub output: DeviceChoice,
}

#[derive(Debug)]
pub enum Command {
    Stop,
    Mute(bool),
    Deafen(bool),
    Join(u64, String),
    RefreshStreams,
    WatchStream(String),
    StartSharing(streaming::publishing::Options),
    /// Takes up a share that ran in this channel before an update's restart. Unlike a new one it
    /// may start on a server that isn't the one on screen, where it ran as well.
    ResumeSharing(u64, streaming::publishing::Options),
    /// Changes system audio and quality of the running share.
    /// Changes one share's system audio and quality while it runs.
    ConfigureSharing(u64, streaming::LiveShare),
    /// Stops one share, or every one.
    StopSharing(Option<u64>),
    DecideViewer(u64, u16, bool),
    /// Shows or hides your own picture of one share, or of every one.
    PreviewSharing(Option<u64>, bool),
    /// Stops the stream with this ID, or every watched stream.
    StopWatching(Option<String>),
    /// Pokes a client with a message.
    Poke(u16, String),
    /// Sends a text message to your channel, the whole server, or one client, with the number
    /// the chat gave it (`chat::Chat::number`), which [`Event::ChatRefused`] names if the server
    /// refuses it; `None` for a message the chat isn't waiting on.
    Chat(ChatTarget, String, Option<u64>),
    /// Moves these clients into a channel.
    Move(Vec<u16>, u64),
    /// Kicks or bans these clients, with an optional reason.
    Moderate(Vec<u16>, Moderation, String),
    /// Applies one set of group changes to each of these clients.
    SetGroups(Vec<u16>, GroupEdit),
    /// Asks for the group lists, for servers that haven't sent them.
    RequestGroups,
    /// Asks what the server keeps about one client, for their Stats page.
    MemberStats(u16),
    /// New devices or voice settings for the microphone test; a server takes them from the hub.
    Retune(hub::Retune),
    /// Drops the connection and connects again now, instead of waiting for it to time out.
    Reconnect,
    /// Sends the tree again, after a setting that shapes it changed.
    Refresh,
    /// Fetches these icons from the server, the first one first. Each comes as [`Event::Icon`].
    Icons(Vec<u32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatTarget {
    Channel,
    Server,
    /// One client by its number, in the channel tree or not: someone it doesn't show, such as
    /// a server query client, can be written back to. The server says if they have gone.
    Client(u16),
}

/// What private conversations with someone are filed under: their identity, or their client
/// number until the server has sent it.
pub fn chat_key(uid: &str, id: u16) -> String {
    if uid.is_empty() {
        format!("#{id}")
    } else {
        uid.to_owned()
    }
}

/// What a server says to everyone who connects ([`Event::Welcome`]): its welcome message, and
/// its host message unless it asks for that not to be shown.
fn welcome(state: &tsclientlib::data::Connection) -> Vec<String> {
    let server = &state.server;
    let mut lines = vec![server.welcome_message.clone()];
    if !matches!(server.hostmessage_mode, tsclientlib::HostMessageMode::None) {
        lines.push(server.hostmessage.clone());
    }
    lines.retain(|line| !line.trim().is_empty());
    lines
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moderation {
    KickChannel,
    KickServer,
    /// For this many seconds, or forever.
    Ban(Option<u64>),
}

/// Server groups to add and remove, and the channel group to set in each client's channel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupEdit {
    pub add: Vec<u64>,
    pub remove: Vec<u64>,
    pub channel_group: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum JoinAccess {
    Allowed,
    Denied,
    #[default]
    Unknown,
    UnsupportedCodec,
}

impl JoinAccess {
    pub fn can_request(self) -> bool {
        matches!(self, Self::Allowed | Self::Unknown)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Member {
    pub id: u16,
    /// Their identity as text; empty until the server has sent it.
    pub uid: String,
    pub name: String,
    pub is_self: bool,
    pub mic_muted: bool,
    /// Their microphone is switched off in their client (TeamSpeak's "input deactivated"),
    /// as opposed to muted; both can be true at once.
    pub mic_deactivated: bool,
    pub sound_muted: bool,
    /// Whether the server says you may poke and move this client; `None` when it hasn't said.
    pub can_poke: Option<bool>,
    pub can_move: Option<bool>,
    pub can_kick_channel: Option<bool>,
    pub can_kick_server: Option<bool>,
    pub can_ban: Option<bool>,
    /// Sorted server group ids.
    pub server_groups: Vec<u64>,
    pub channel_group: u64,
    /// A server query login rather than a person: `serveradmin`, or a bot on the query port.
    pub system: bool,
}

/// What the server tells about one person when asked (`clientgetvariables` and
/// `getconnectioninfo`), as the member menu's Stats page shows it. Anything the server left out
/// stays `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemberStats {
    /// How long they had been connected when the server answered.
    pub online: Option<Duration>,
    /// How long they had been inactive when the server answered.
    pub idle: Option<Duration>,
    /// When the server first saw their identity, in Unix seconds.
    pub first_seen: Option<i64>,
    /// When they last connected, in Unix seconds: on the servers seen so far, for this visit.
    pub last_connected: Option<i64>,
    pub connections: Option<u32>,
    /// Their client's version without its build, and the system it runs on.
    pub version: Option<String>,
    pub platform: Option<String>,
    /// Two letters, as the server reports them.
    pub country: Option<String>,
    pub month_down: Option<u64>,
    pub month_up: Option<u64>,
    /// Both questions are answered or refused, so what is still `None` stays so.
    pub complete: bool,
}

/// One of the two questions a Stats page asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatsPart {
    /// `clientgetvariables`: history and client.
    Variables,
    /// `getconnectioninfo`: online and idle time.
    Connection,
}

/// Which answers a Stats request has, and which of them carry data rather than a refusal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct StatsRequest {
    variables: Option<bool>,
    connection: Option<bool>,
}

impl StatsRequest {
    fn slot(&mut self, part: StatsPart) -> &mut Option<bool> {
        match part {
            StatsPart::Variables => &mut self.variables,
            StatsPart::Connection => &mut self.connection,
        }
    }
    /// The server answered with data.
    fn answer(&mut self, part: StatsPart) {
        *self.slot(part) = Some(true);
    }
    /// The server refused, or the question couldn't be asked; an answer already in stands.
    fn mark(&mut self, part: StatsPart) {
        self.slot(part).get_or_insert(false);
    }
    fn unanswered(&mut self, part: StatsPart) -> bool {
        self.slot(part).is_none()
    }
    fn complete(&self) -> bool {
        self.variables.is_some() && self.connection.is_some()
    }
}

/// A Stats page's figures from the book, taking only what this request has had answered, so a
/// connection reading from an earlier poll doesn't pass for a fresh one.
fn member_stats(client: &tsclientlib::data::Client, asked: &StatsRequest) -> MemberStats {
    let span = |time: time::Duration| Duration::try_from(time).ok();
    let unix = |at: time::OffsetDateTime| Some(at.unix_timestamp()).filter(|at| *at > 0);
    let mut stats = MemberStats {
        country: Some(client.country_code.trim().to_owned()).filter(|code| !code.is_empty()),
        complete: asked.complete(),
        ..MemberStats::default()
    };
    if asked.connection == Some(true)
        && let Some(data) = &client.connection_data
    {
        stats.online = data.connected_time.and_then(span);
        stats.idle = span(data.idle_time);
    }
    if asked.variables == Some(true)
        && let Some(data) = &client.optional_data
    {
        stats.first_seen = unix(data.created);
        stats.last_connected = unix(data.last_connected);
        stats.connections = Some(data.connections_total);
        stats.version = Some(version_name(&data.version)).filter(|version| !version.is_empty());
        stats.platform = Some(data.platform.trim().to_owned()).filter(|name| !name.is_empty());
        stats.month_down = Some(data.bytes_downloaded_month);
        stats.month_up = Some(data.bytes_uploaded_month);
    }
    // The signed version every Flexspeak sends reads "3.?.?"; its own build rides in the metadata.
    if let Some(version) = flexspeak_version(&client.metadata) {
        stats.version = Some(version);
    }
    stats
}

/// Ends the wait for one part of a Stats page the server refused or never answered: the page as
/// it is without it, or `None` when that part is in or nobody waits for it.
fn stats_without(
    requests: &mut HashMap<ClientId, StatsRequest>,
    id: ClientId,
    part: StatsPart,
    state: &tsclientlib::data::Connection,
) -> Option<MemberStats> {
    let asked = requests.get_mut(&id)?;
    if !asked.unanswered(part) {
        return None;
    }
    asked.mark(part);
    let mut stats = state
        .clients
        .get(&id)
        .map(|client| member_stats(client, asked))
        .unwrap_or_default();
    stats.complete = asked.complete();
    if stats.complete {
        requests.remove(&id);
    }
    Some(stats)
}

/// What Flexspeak puts in `client_meta_data`, so other Flexspeak clients can name its build:
/// "flexspeak/0.1.0+412", or "flexspeak/0.1.0" for a development build.
fn own_metadata() -> String {
    let version = env!("CARGO_PKG_VERSION");
    match option_env!("NATIVE_VOICE_BUILD_NUMBER") {
        Some(build) => format!("{METADATA_PREFIX}{version}+{build}"),
        None => format!("{METADATA_PREFIX}{version}"),
    }
}

const METADATA_PREFIX: &str = "flexspeak/";

/// The Flexspeak build another client announced in its metadata, as the Stats page shows it:
/// "Flexspeak build 412". Anything else in the field is someone else's.
fn flexspeak_version(metadata: &str) -> Option<String> {
    let rest = metadata.trim().strip_prefix(METADATA_PREFIX)?;
    let token: String = rest
        .split_whitespace()
        .next()?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
        .take(32)
        .collect();
    let (version, build) = match token.split_once('+') {
        Some((version, build)) => (version, Some(build).filter(|build| !build.is_empty())),
        None => (token.as_str(), None),
    };
    if version.is_empty() {
        return None;
    }
    Some(match build {
        Some(build) => format!("Flexspeak build {build}"),
        None => format!("Flexspeak {version}"),
    })
}

/// A client version without its build: "6.0.0-beta3 [Build: 1749...]" reads "6.0.0-beta3".
fn version_name(version: &str) -> String {
    version
        .split(" [")
        .next()
        .unwrap_or(version)
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect()
}

/// A server or channel group someone can be put in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: u64,
    pub name: String,
    /// Shown, but nobody can be added to or removed from it.
    pub fixed: bool,
    /// The number of its icon, or 0.
    pub icon: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Channel {
    pub id: u64,
    pub name: String,
    pub parent: u64,
    pub order: u64,
    pub depth: usize,
    pub join_access: JoinAccess,
    pub has_password: bool,
    pub members_visible: bool,
    pub members: Vec<Member>,
}

/// How a spacer channel lays out its text across the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpacerAlign {
    Left,
    Center,
    Right,
    /// The text repeats across the whole row, as a rule.
    Repeat,
}

/// A spacer channel's look: a top-level channel named `[cspacer]Games`, `[lspacer0]Text`,
/// `[rspacer]Text`, `[*spacer1]─` or `[spacer0]` is a section divider. It is still a channel to
/// the server, which can put people in one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spacer<'a> {
    pub align: SpacerAlign,
    pub text: &'a str,
}

impl Channel {
    /// The divider this channel draws instead of a joinable row.
    pub fn spacer(&self) -> Option<Spacer<'_>> {
        Spacer::read(&self.name, self.parent)
    }

    /// The name to call it by.
    pub fn title(&self) -> &str {
        channel_title(&self.name, self.parent)
    }
}

/// The name to call a channel by: a spacer's without the tag that makes it one.
fn channel_title(name: &str, parent: u64) -> &str {
    Spacer::read(name, parent)
        .map(|spacer| spacer.text.trim())
        .filter(|text| !text.is_empty())
        .unwrap_or(name)
}

impl<'a> Spacer<'a> {
    /// Reads a channel's name as TeamSpeak does: only top-level channels are spacers.
    fn read(name: &'a str, parent: u64) -> Option<Self> {
        if parent != 0 {
            return None;
        }
        let (tag, text) = name.strip_prefix('[')?.split_once(']')?;
        let (align, rest) = match tag.chars().next()? {
            'c' | 'C' => (SpacerAlign::Center, &tag[1..]),
            'l' | 'L' => (SpacerAlign::Left, &tag[1..]),
            'r' | 'R' => (SpacerAlign::Right, &tag[1..]),
            '*' => (SpacerAlign::Repeat, &tag[1..]),
            _ => (SpacerAlign::Left, tag),
        };
        let counter = rest
            .get(..6)
            .filter(|word| word.eq_ignore_ascii_case("spacer"))
            .and_then(|_| rest.get(6..))?;
        // TeamSpeak keeps names unique with a trailing counter: `[spacer0]`, `[cspacer12]`.
        if !counter.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(Self { align, text })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub server: String,
    /// The server's own identity, as TeamSpeak 3 writes a uid (base64 of the SHA-1 of its
    /// public key): the same whichever address it was reached by.
    pub server_uid: String,
    /// The same identity as TeamSpeak 6 writes it ([`uid6`]).
    pub server_uid6: String,
    pub server_version: String,
    pub channels: Vec<Channel>,
    pub current: Option<Channel>,
    /// The channel you are in asks for more talk power than you have, muted or not.
    pub silenced: bool,
    pub server_groups: Vec<Group>,
    pub channel_groups: Vec<Group>,
}

impl Snapshot {
    pub fn current_members(&self) -> &[Member] {
        self.current
            .as_ref()
            .map_or(&[], |channel| &channel.members)
    }
}

/// A quiet gap longer than this makes the next whisper a new one.
const WHISPER_GAP: Duration = Duration::from_secs(3);

/// The server's channels and people as a whisper needs them.
fn whisper_nodes(
    state: &tsclientlib::data::Connection,
) -> (
    Vec<crate::whisper::ChannelNode>,
    Vec<crate::whisper::ClientNode>,
) {
    let channels = state.channels.values();
    let channels = channels.map(|channel| crate::whisper::ChannelNode {
        id: channel.id.0,
        parent: channel.parent.0,
        name: channel.name.clone(),
    });
    let clients = state.clients.values();
    let clients = clients.map(|client| crate::whisper::ClientNode {
        id: client.id.0,
        uid: client
            .uid
            .as_ref()
            .map_or_else(String::new, |uid| uid_key(&uid.0)),
        channel: client.channel.0,
        // The server works out who is in a group.
        ..Default::default()
    });
    (channels.collect(), clients.collect())
}

/// The IDs a whisper goes to on this server as it is now.
fn resolve_whisper(
    state: &tsclientlib::data::Connection,
    target: &crate::whisper::Target,
) -> crate::whisper::Resolved {
    let (channels, clients) = whisper_nodes(state);
    crate::whisper::resolve(target, &channels, &clients, state.own_client.0)
}

/// Whether the server takes a whisper from you. Unlike your voice, it gets out of a channel you
/// may not talk in; the server checks the permission for it alone.
fn can_whisper(state: &tsclientlib::data::Connection) -> bool {
    state.clients.get(&state.own_client).is_some_and(|own| {
        !own.input_muted
            && own.input_hardware_enabled
            && !own.output_muted
            && own.output_hardware_enabled
            && own.away_message.is_none()
    })
}

/// Where your voice goes on this connection.
#[derive(Default)]
struct Outgoing {
    /// The whisper last sent, with its IDs until the tree may have changed.
    whisper: Option<(Arc<crate::whisper::Target>, crate::whisper::Resolved)>,
    /// Whom the utterance under way goes to: your channel (`None`), or a whisper. `None` too
    /// while there is none.
    under_way: Option<Option<crate::whisper::Resolved>>,
}

impl Outgoing {
    fn tree_changed(&mut self) {
        self.whisper = None;
    }

    /// The packets for one frame. One ends the utterance for those who no longer hear it, and
    /// there is none for a whisper nobody here gets: it never goes to the channel instead.
    fn packets(
        &mut self,
        voice: &hub::Voice,
        resolve: impl Fn(&crate::whisper::Target) -> crate::whisper::Resolved,
    ) -> Vec<OutPacket> {
        let packet = |to: Option<&crate::whisper::Resolved>, data: &[u8]| {
            crate::whisper::voice_packet(to, voice.codec, data)
        };
        if voice.data.is_empty() {
            let to = self.under_way.take();
            return to.map(|to| packet(to.as_ref(), &[])).into_iter().collect();
        }
        let to = voice.to.as_ref().map(|target| {
            if self
                .whisper
                .as_ref()
                .is_none_or(|(known, _)| known != target)
            {
                self.whisper = Some((target.clone(), resolve(target)));
            }
            self.whisper.as_ref().expect("just resolved").1.clone()
        });
        let mut packets = Vec::new();
        if self.under_way.as_ref().is_some_and(|before| *before != to) {
            let before = self.under_way.take().expect("just seen");
            packets.push(packet(before.as_ref(), &[]));
        }
        if to.as_ref().is_none_or(|to| !to.is_empty()) {
            packets.push(packet(to.as_ref(), &voice.data));
            self.under_way = Some(to);
        }
        packets
    }
}

/// Who whispers to you, and who did last.
#[derive(Default)]
struct Whisperers {
    heard: BTreeMap<u16, Instant>,
    last: Option<u16>,
    reported: (BTreeSet<u16>, Option<u16>),
}

impl Whisperers {
    /// Someone counts as whispering through a pause this long.
    const HOLD: Duration = Duration::from_secs(1);
    /// A shorter gap than this is one of the network's, inside what they say.
    const TURN: Duration = Duration::from_millis(300);

    fn packet(&mut self, id: u16, now: Instant) {
        let before = self.heard.insert(id, now);
        if before.is_none_or(|at| now.saturating_duration_since(at) >= Self::TURN) {
            self.last = Some(id);
        }
    }

    /// Hands both to `send` when they differ from what was last delivered.
    fn report(&mut self, now: Instant, send: impl FnOnce(BTreeSet<u16>, Option<u16>) -> bool) {
        self.heard
            .retain(|_, at| now.saturating_duration_since(*at) < Self::HOLD);
        let current: BTreeSet<u16> = self.heard.keys().copied().collect();
        if (&current, &self.last) != (&self.reported.0, &self.reported.1)
            && send(current.clone(), self.last)
        {
            self.reported = (current, self.last);
        }
    }
}

/// What the status says when the connection dropped and is being re-established.
pub const CONNECTION_LOST: &str = "Connection lost. Reconnecting…";

/// Why a dropped connection isn't back yet, in the reconnecting strip's words: what ended it,
/// then what each attempt since ran into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The server said it was shutting down.
    ServerStopped,
    /// The server stopped answering, or hasn't answered an attempt.
    NoAnswer,
    /// The server answered that it is starting or stopping.
    Restarting,
    /// The network refused to send, or no socket could be opened.
    Network,
    /// The computer moved to another network, and the server stopped answering.
    NetworkChanged,
    /// The server's name didn't resolve, as happens while the internet is down.
    Lookup,
    Full,
    /// Any other answer that turned the attempt away; the library's words are in the log.
    Refused,
    /// You asked for a new connection.
    Requested,
}

impl Cause {
    pub fn sentence(self) -> &'static str {
        match self {
            Self::ServerStopped => "The server shut down",
            Self::NoAnswer => "The server isn't answering",
            Self::Restarting => "The server is restarting",
            Self::Network => "The network isn't available",
            Self::NetworkChanged => "The network changed",
            Self::Lookup => "The server's address can't be looked up",
            Self::Full => "The server is full",
            Self::Refused => "The server turned the connection away",
            Self::Requested => "Starting a new connection",
        }
    }

    fn of_loss(reason: tsclientlib::TemporaryDisconnectReason) -> Self {
        use tsclientlib::TemporaryDisconnectReason as Reason;
        match reason {
            Reason::Serverstop => Self::ServerStopped,
            Reason::Timeout(_) => Self::NoAnswer,
            Reason::Network(_) => Self::Network,
            Reason::Requested => Self::Requested,
        }
    }

    fn of_attempt(error: &tsclientlib::Error) -> Self {
        use tsclientlib::{Error, TsError};
        match error {
            Error::ConnectTs(
                TsError::ServerIsBooting
                | TsError::ServerIsNotRunning
                | TsError::ServerIsShuttingDown
                | TsError::ServerDeploymentActive
                | TsError::AccountingNotStarted,
            ) => Self::Restarting,
            Error::ConnectTs(TsError::ServerMaxclientsReached) => Self::Full,
            Error::ConnectTs(_) => Self::Refused,
            Error::ResolveAddress(_) => Self::Lookup,
            Error::ConnectFailed { errors, .. } => match errors.as_slice() {
                [] => Self::Lookup,
                // Each address failed its own way; the last one says it.
                [.., last] => Self::of_attempt(last),
            },
            other => {
                // A socket that couldn't be opened, or a send the network refused, wherever it
                // sits in the chain.
                let mut source: Option<&(dyn std::error::Error + 'static)> = Some(other);
                while let Some(error) = source {
                    if error.is::<std::io::Error>() {
                        return Self::Network;
                    }
                    source = error.source();
                }
                Self::NoAnswer
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    Connected,
    Disconnected,
    LostConnection,
    /// Moved by someone else.
    Moved,
    /// Changed channel themselves.
    Switched,
    /// Moved by someone else to a channel you can't see into. `channel` is the one they left.
    MovedAway,
    /// Went themselves to a channel you can't see into. `channel` is the one they left.
    SwitchedAway,
    KickedFromChannel,
    KickedFromServer,
    Banned,
    RecordingStarted,
    RecordingStopped,
    TalkPowerGranted,
    TalkPowerRevoked,
    Whispered,
    ServerGroupAssigned,
    ServerGroupRevoked,
    ChannelGroupChanged,
}

/// Something a person did on the server, for the log and its sounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub kind: ActivityKind,
    pub name: String,
    /// Whose it is, as [`uid_key`] has it. Empty for your own and where it isn't known.
    pub uid: String,
    /// The channel it happened in, or the group for a group change.
    pub channel: String,
    pub is_self: bool,
    pub entered_yours: bool,
    pub left_yours: bool,
}

use tsclientlib::Reason;

/// How someone left, or `None` when they only went out of view. Going to a channel you can't
/// see into is told like leaving, but isn't a disconnect: those have a reason of their own.
fn leaving(reason: Option<Reason>) -> Option<ActivityKind> {
    match reason {
        Some(Reason::LostConnection) => Some(ActivityKind::LostConnection),
        Some(Reason::KickChannel) => Some(ActivityKind::KickedFromChannel),
        Some(Reason::KickServer) => Some(ActivityKind::KickedFromServer),
        Some(Reason::KickServerBan) => Some(ActivityKind::Banned),
        Some(Reason::None) => Some(ActivityKind::SwitchedAway),
        Some(Reason::Moved) => Some(ActivityKind::MovedAway),
        Some(Reason::Subscription | Reason::Channelupdate | Reason::Channeledit) => None,
        _ => Some(ActivityKind::Disconnected),
    }
}

/// How someone arrived, or `None` when they only came into view. `was_here` is whether they
/// came from a channel you can't see into, rather than from outside the server.
fn arriving(reason: Option<Reason>, was_here: bool) -> Option<ActivityKind> {
    match reason {
        None | Some(Reason::None) if was_here => Some(ActivityKind::Switched),
        None | Some(Reason::None) => Some(ActivityKind::Connected),
        Some(Reason::KickChannel) => Some(ActivityKind::KickedFromChannel),
        Some(Reason::Moved) => Some(ActivityKind::Moved),
        _ => None,
    }
}

/// What a change was, for the log and its sound. `were_here` are the people coming into view in
/// this batch who were on the server already.
fn activity(
    state: &tsclientlib::data::Connection,
    change: &BookEvent,
    were_here: &BTreeSet<u16>,
) -> Option<Activity> {
    let clean = |text: &str| {
        text.chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect::<String>()
    };
    let channel_name = |id| {
        state
            .channels
            .get(&id)
            .map_or_else(String::new, |c: &tsclientlib::data::Channel| {
                clean(channel_title(&c.name, c.parent.0))
            })
    };
    let yours = state
        .clients
        .get(&state.own_client)
        .map(|client| client.channel);
    let server_group_name = |group: &ServerGroupId| {
        state
            .server_groups
            .get(group)
            .map_or_else(String::new, |group| clean(&group.name))
    };
    let identity = |client: &tsclientlib::data::Client| {
        (client.uid.as_ref()).map_or_else(String::new, |uid| uid_key(&uid.0))
    };
    let own_change = |kind, channel| Activity {
        kind,
        name: String::new(),
        uid: String::new(),
        channel,
        is_self: true,
        entered_yours: false,
        left_yours: false,
    };
    match change {
        BookEvent::PropertyAdded {
            id: PropertyId::Client(id),
            extra,
            ..
        } if *id != state.own_client => {
            let client = state.clients.get(id)?;
            Some(Activity {
                kind: arriving(extra.reason, were_here.contains(&id.0))?,
                name: clean(&client.name),
                uid: identity(client),
                channel: channel_name(client.channel),
                is_self: false,
                entered_yours: Some(client.channel) == yours,
                left_yours: false,
            })
        }
        BookEvent::PropertyChanged {
            id: PropertyId::ClientChannel(id),
            old: PropertyValue::ChannelId(old),
            extra,
            ..
        } => {
            let client = state.clients.get(id)?;
            Some(Activity {
                kind: match extra.reason {
                    Some(Reason::KickChannel) => ActivityKind::KickedFromChannel,
                    Some(Reason::Moved) => ActivityKind::Moved,
                    _ => ActivityKind::Switched,
                },
                name: clean(&client.name),
                uid: identity(client),
                channel: channel_name(client.channel),
                is_self: *id == state.own_client,
                entered_yours: Some(client.channel) == yours,
                left_yours: Some(*old) == yours,
            })
        }
        BookEvent::PropertyRemoved {
            id: PropertyId::Client(id),
            old: PropertyValue::Client(client),
            extra,
            ..
        } => Some(Activity {
            kind: leaving(extra.reason)?,
            name: clean(&client.name),
            uid: identity(client),
            channel: channel_name(client.channel),
            is_self: *id == state.own_client,
            entered_yours: false,
            left_yours: Some(client.channel) == yours,
        }),
        BookEvent::PropertyChanged {
            id: PropertyId::ClientIsRecording(id),
            old: PropertyValue::Bool(was),
            ..
        } if *id != state.own_client => {
            let client = state.clients.get(id)?;
            (Some(client.channel) == yours).then(|| Activity {
                kind: if *was {
                    ActivityKind::RecordingStopped
                } else {
                    ActivityKind::RecordingStarted
                },
                name: clean(&client.name),
                uid: identity(client),
                channel: channel_name(client.channel),
                is_self: false,
                entered_yours: true,
                left_yours: false,
            })
        }
        BookEvent::PropertyChanged {
            id: PropertyId::ClientTalkPowerGranted(id),
            old: PropertyValue::Bool(was),
            ..
        } if *id == state.own_client => Some(own_change(
            if *was {
                ActivityKind::TalkPowerRevoked
            } else {
                ActivityKind::TalkPowerGranted
            },
            String::new(),
        )),
        BookEvent::PropertyAdded {
            id: PropertyId::ClientServerGroup(id, group),
            ..
        } if *id == state.own_client && *group != state.server.default_server_group => Some(
            own_change(ActivityKind::ServerGroupAssigned, server_group_name(group)),
        ),
        BookEvent::PropertyRemoved {
            id: PropertyId::ClientServerGroup(id, group),
            ..
        } if *id == state.own_client && *group != state.server.default_server_group => Some(
            own_change(ActivityKind::ServerGroupRevoked, server_group_name(group)),
        ),
        // Joining a channel also reports your group there, from the server rather than a person.
        BookEvent::PropertyChanged {
            id: PropertyId::ClientChannelGroup(id),
            invoker: Some(invoker),
            ..
        } if *id == state.own_client && invoker.id != ClientId(0) => {
            let group = state.clients.get(id)?.channel_group;
            Some(own_change(
                ActivityKind::ChannelGroupChanged,
                state
                    .channel_groups
                    .get(&group)
                    .map_or_else(String::new, |group| clean(&group.name)),
            ))
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    /// People arriving, moving and leaving since the last update.
    Activity(Vec<Activity>),
    /// Who is whispering to you now, and who was the last to start.
    Whispers {
        from: BTreeSet<u16>,
        last: Option<u16>,
    },
    Status(String),
    /// The connection dropped and comes back by itself: the next attempt starts in `wait` (with
    /// none, one is being made now), and `cause` says why it isn't back yet. Sent after the
    /// [`CONNECTION_LOST`] status and after every attempt that failed.
    Reconnecting {
        wait: Duration,
        cause: Cause,
    },
    Connected(String),
    State(Snapshot),
    /// The clients heard right now, sent whenever the set changes.
    Talking(BTreeSet<u16>),
    /// Everyone heard since connecting whose last sound was a music bot's, sent when that set
    /// changes.
    MusicBots(BTreeSet<u16>),
    /// Whether the microphone gate (push-to-talk or voice activation) is open.
    Transmitting(bool),
    Streaming(streaming::Event),
    Meter {
        level: f32,
        sent: u64,
        received: u64,
        audio_buffer_bytes: usize,
    },
    Usage {
        network: NetworkUsage,
        connection: ConnectionUsage,
    },
    ClientUsage {
        id: u16,
        result: Result<ServerUsage, &'static str>,
    },
    /// What has come back so far for a Stats page; sent again as each answer arrives.
    MemberStats {
        id: u16,
        stats: MemberStats,
    },
    Warning {
        source: Source,
        detail: String,
    },
    Recovered(Source),
    /// The server refused a command as flooding; `Recovered(Source::Flood)` ends it.
    Limited,
    Controls {
        confirmed: Option<AudioState>,
        pending: bool,
    },
    ChannelPasswordRequired(u64),
    /// Why the connection is about to stop, in plain words; `Stopped` follows.
    Refused(Refusal),
    /// The server refused something for lack of permission.
    PermissionDenied,
    /// Someone poked you.
    Poked {
        from: String,
        /// What their private conversation is filed under (`chat_key`).
        key: String,
        /// Their client number, which Reply writes to if the tree doesn't show them.
        sender: u16,
        message: String,
    },
    /// A text message arrived, your own included: the server sends those back.
    Chat(crate::chat::Incoming),
    /// The server refused a text message: the number it was sent with ([`Command::Chat`]), and
    /// why, in plain words.
    ChatRefused(Option<u64>, String),
    /// What the server says to everyone who connects: its welcome message, then its host
    /// message where it asks for one to be shown, as it sent them, BBCode and all. Sent on
    /// every connection, a dropped one that comes back included.
    Welcome {
        /// The server's name.
        server: String,
        lines: Vec<String>,
    },
    /// An icon asked for ([`Command::Icons`]): its file, or nothing if the server has none.
    Icon(u32, Option<Vec<u8>>),
    /// The server accepted a poke or move you asked for.
    Done(Source),
    Stopped(Option<(Source, String)>),
}

#[derive(Debug)]
struct AudioFailure(anyhow::Error);
impl std::fmt::Display for AudioFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for AudioFailure {}

/// Every voice session still running, so the app can say goodbye to each server when it is
/// about to be torn down without the usual close: a crash, or Windows signing out or shutting
/// down. A process killed outright runs nothing; the server drops it after its own timeout.
static SESSIONS: std::sync::Mutex<Vec<mpsc::Sender<Command>>> = std::sync::Mutex::new(Vec::new());
static RUNNING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Asks every running session to disconnect and waits until they have, or `limit` passes.
/// Safe from any thread but a voice session's own.
pub fn stop_all(limit: Duration) {
    use std::sync::atomic::Ordering;
    if let Ok(sessions) = SESSIONS.lock() {
        for session in sessions.iter() {
            let _ = session.try_send(Command::Stop);
        }
    }
    let deadline = Instant::now() + limit;
    while RUNNING.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn start(
    config: Config,
    loopback: bool,
) -> Result<(mpsc::Sender<Command>, mpsc::Receiver<Event>)> {
    use std::sync::atomic::Ordering;
    let (commands, receiver) = mpsc::channel(16);
    let (events, output) = mpsc::channel(64);
    if let Ok(mut sessions) = SESSIONS.lock() {
        sessions.retain(|session| !session.is_closed());
        sessions.push(commands.clone());
    }
    RUNNING.fetch_add(1, Ordering::AcqRel);
    std::thread::Builder::new()
        .name("voice-session".into())
        .spawn(move || {
            /// Counts the session out however its thread ends.
            struct Running;
            impl Drop for Running {
                fn drop(&mut self) {
                    RUNNING.fetch_sub(1, Ordering::AcqRel);
                }
            }
            let running = Running;
            let result = (|| -> Result<()> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(async {
                    if loopback {
                        run_loopback(config, receiver, &events).await
                    } else {
                        run_connection(config, receiver, &events).await
                    }
                })
            })();
            // Disconnected by now: count it out before telling the app, which may quit on it.
            drop(running);
            if let Some(refusal) = result
                .as_ref()
                .err()
                .and_then(|error| error.downcast_ref::<Refusal>())
            {
                let _ = events.blocking_send(Event::Refused(refusal.clone()));
            }
            let _ = events.blocking_send(Event::Stopped(result.err().map(|error| {
                let source = if error.downcast_ref::<AudioFailure>().is_some() {
                    Source::Audio
                } else {
                    Source::Connection
                };
                (source, format!("{error:#}"))
            })));
        })
        .inspect_err(|_| {
            RUNNING.fetch_sub(1, Ordering::AcqRel);
        })?;
    Ok((commands, output))
}

/// Tells the app what is wrong with the devices now, clearing what no longer is. False if the
/// app's queue was full, to try again on the next tick.
fn report_trouble(events: &mpsc::Sender<Event>, trouble: Option<&hub::Trouble>) -> bool {
    let (warning, cleared): (Option<(Source, &str)>, &[Source]) = match trouble {
        None => (None, &[Source::Audio, Source::AudioFallback]),
        Some(hub::Trouble::Fallback(detail)) => {
            (Some((Source::AudioFallback, detail)), &[Source::Audio])
        }
        Some(hub::Trouble::Unavailable(detail)) => {
            (Some((Source::Audio, detail)), &[Source::AudioFallback])
        }
    };
    let mut sent = cleared
        .iter()
        .all(|source| events.try_send(Event::Recovered(*source)).is_ok());
    if let Some((source, detail)) = warning {
        sent &= events
            .try_send(Event::Warning {
                source,
                detail: detail.to_owned(),
            })
            .is_ok();
    }
    sent
}

fn report_transmission(events: &mpsc::Sender<Event>, reported: &mut bool, transmitting: bool) {
    if *reported != transmitting && events.try_send(Event::Transmitting(transmitting)).is_ok() {
        *reported = transmitting;
    }
}

pub fn identity_path() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("io", "Venator", "TeamSpeakNative")
        .context("Cannot locate your application data directory")?;
    Ok(dirs.data_local_dir().join("identity.txt"))
}

/// One identity file: two connections starting together must not race to create it.
static IDENTITY_FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn load_identity() -> Result<Identity> {
    let _guard = IDENTITY_FILE.lock().unwrap();
    let path = identity_path()?;
    match fs::read_to_string(&path) {
        Ok(value) => return parse_identity(&value),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("Cannot read saved TeamSpeak identity"),
    }
    fs::create_dir_all(path.parent().context("Identity path has no parent")?)?;
    let identity = new_identity();
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(mut file) => {
            write!(file, "{}", encode_identity(&identity))?;
            file.sync_all()?;
            Ok(identity)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            parse_identity(&fs::read_to_string(&path)?)
        }
        Err(error) => Err(error).context("Cannot save TeamSpeak identity"),
    }
}

/// The saved form: the hash cash counter, `V`, and the key as TeamSpeak's base64 DER.
pub(crate) fn encode_identity(identity: &Identity) -> String {
    format!("{}V{}", identity.counter(), identity.key().to_ts())
}

/// A new identity whose saved form loads again. tsproto-types writes the private key as a
/// DER integer, which drops leading zero bytes, and then refuses to read anything shorter
/// than 32 bytes, so about one random key in 256 could never be loaded back.
fn new_identity() -> Identity {
    loop {
        let identity = Identity::create();
        if Identity::new_from_ts_str(&encode_identity(&identity)).is_ok() {
            return identity;
        }
    }
}

fn parse_identity(saved: &str) -> Result<Identity> {
    let saved = saved.trim();
    match Identity::new_from_ts_str(saved) {
        Ok(identity) => Ok(identity),
        // Identities saved before `new_identity` took care: the same key, read by hand.
        Err(error) => recover_identity(saved)
            .ok_or(error)
            .context("Saved TeamSpeak identity is invalid; back it up before replacing it"),
    }
}

/// Reads a saved identity whose private key lost its leading zero bytes. The key is
/// libtomcrypt's DER `SEQUENCE { BIT STRING flags, INTEGER 32, INTEGER x, INTEGER y,
/// INTEGER private }`, or TS3AudioBot's `{ BIT STRING, INTEGER 32, INTEGER private }`.
pub(crate) fn recover_identity(saved: &str) -> Option<Identity> {
    use base64::prelude::*;
    let (counter, key) = saved.split_once('V')?;
    let counter = counter.parse().ok()?;
    let der = BASE64_STANDARD.decode(key).ok()?;
    let (0x30, mut body, []) = der_element(&der)? else {
        return None;
    };
    let mut elements = Vec::new();
    while !body.is_empty() {
        let (tag, content, rest) = der_element(body)?;
        elements.push((tag, content));
        body = rest;
    }
    // A bit string starts with its count of unused bits; the first bit marks a private key.
    let (0x03, [unused, flags, ..]) = *elements.first()? else {
        return None;
    };
    if flags & 0x80 == 0 {
        return None;
    }
    let (index, has_public) = match unused {
        7 => (4, true),
        6 => (2, false),
        _ => return None,
    };
    let (0x02, scalar) = *elements.get(index)? else {
        return None;
    };
    if scalar.first()? & 0x80 != 0 {
        return None;
    }
    let scalar = &scalar[scalar.iter().position(|byte| *byte != 0)?..];
    let mut short = [0; 32];
    short
        .get_mut(32usize.checked_sub(scalar.len())?..)?
        .copy_from_slice(scalar);
    let key = EccKeyPrivP256::from_short(&short).ok()?;
    // The public key saved next to it must be this key's, so the user keeps their identity.
    if has_public && key.to_tomcrypt() != der {
        return None;
    }
    Some(Identity::new(key, counter))
}

/// Splits one DER element off the front: its tag, its content and what follows.
fn der_element(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = data.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let mut length = usize::from(first);
    if first >= 0x80 {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 2 {
            return None;
        }
        let bytes = rest.get(..count)?;
        length = bytes
            .iter()
            .fold(0, |sum, byte| sum << 8 | usize::from(*byte));
        rest = &rest[count..];
    }
    let content = rest.get(..length)?;
    Some((tag, content, &rest[length..]))
}

/// Who is heard right now. A client talks from its first voice packet until it sends the
/// empty end-of-speech packet, or until no packet arrived for [`Speakers::HOLD`].
#[derive(Debug, Default)]
struct Speakers {
    heard: BTreeMap<u16, Instant>,
    reported: BTreeSet<u16>,
}

impl Speakers {
    /// Voice packets arrive every 20 ms; this rides out jitter without lingering after speech.
    const HOLD: Duration = Duration::from_millis(300);

    fn packet(&mut self, id: u16, end_of_speech: bool, now: Instant) {
        if end_of_speech {
            self.heard.remove(&id);
        } else {
            self.heard.insert(id, now);
        }
    }

    fn clear(&mut self) {
        self.heard.clear();
    }

    /// Hands the talking set to `send` when it differs from the last one delivered; a failed
    /// send is retried on the next call.
    fn report(&mut self, now: Instant, send: impl FnOnce(BTreeSet<u16>) -> bool) {
        self.heard
            .retain(|_, at| now.saturating_duration_since(*at) < Self::HOLD);
        if self.heard.len() == self.reported.len() && self.heard.keys().eq(self.reported.iter()) {
            return;
        }
        let talking: BTreeSet<u16> = self.heard.keys().copied().collect();
        if send(talking.clone()) {
            self.reported = talking;
        }
    }
}

/// Whether a voice is evened out: the setting is on, you left it on for them, and they are
/// not a music bot. Bots that encode their own audio send the music codec whatever the channel
/// is set to, while people's clients send the channel's codec; in a music channel everyone
/// does, so there the codec says nothing and the switch for each person decides.
fn evened_out(setting: bool, person: bool, sent: CodecType, channel: Option<Codec>) -> bool {
    setting && person && !music_bot(sent, channel)
}

/// Whether the codec gives a music bot away, as [`evened_out`] has it.
fn music_bot(sent: CodecType, channel: Option<Codec>) -> bool {
    sent == CodecType::OpusMusic && channel != Some(Codec::OpusMusic)
}

/// Whether the voice this client sends with that codec is a music bot's.
fn from_music_bot(connection: &Connection, from: u16, sent: CodecType) -> bool {
    // Most voices aren't music, and need no look at the channel.
    sent == CodecType::OpusMusic
        && connection.get_state().is_ok_and(|state| {
            let client = state.clients.get(&ClientId(from));
            let channel = client.and_then(|client| state.channels.get(&client.channel));
            channel.is_some_and(|channel| music_bot(sent, Some(channel.codec)))
        })
}

/// Whether someone who was taken for a music bot, or wasn't, is one after this packet. A person
/// who leaves a music channel while talking sends one or two that look like a bot's; the next
/// one says otherwise. A packet without sound says nothing.
fn still_music_bot(
    known: bool,
    silent: bool,
    sent: CodecType,
    looks_like_one: impl FnOnce() -> bool,
) -> bool {
    if silent {
        return known;
    }
    sent == CodecType::OpusMusic && (known || looks_like_one())
}

/// How the sender of this packet should play.
fn sender_playback(
    connection: &Connection,
    listening: &Listening,
    packet: &InAudioBuf,
) -> hub::Playback {
    let (AudioData::S2C { from, codec, .. } | AudioData::S2CWhisper { from, codec, .. }) =
        packet.data().data()
    else {
        return hub::Playback::default();
    };
    let state = connection.get_state().ok();
    let client = state.and_then(|state| state.clients.get(&ClientId(*from)));
    let uid = client.and_then(|client| client.uid.as_ref());
    let person = {
        let people = listening.people.lock().unwrap();
        uid.filter(|_| !people.is_empty())
            .and_then(|uid| people.get(&uid_key(&uid.0)).copied())
            .unwrap_or_default()
    };
    let channel = client
        .and_then(|client| state?.channels.get(&client.channel))
        .map(|channel| channel.codec);
    hub::Playback {
        gain: person.gain(),
        music: *codec == CodecType::OpusMusic,
        bot: !person.even_out || music_bot(*codec, channel),
        even_out: evened_out(
            listening.even_out.load(Ordering::Relaxed),
            person.even_out,
            *codec,
            channel,
        ),
        who: uid.map(|uid| uid_number(&uid.0)),
    }
}

/// Whether this client is a server query login rather than someone in a TeamSpeak client.
fn is_system(client: &tsclientlib::data::Client) -> bool {
    matches!(client.client_type, tsclientlib::ClientType::Query { .. })
}

/// Whether a change is about a system client, so it says nothing while they are hidden.
fn about_system_client(state: &tsclientlib::data::Connection, change: &BookEvent) -> bool {
    match change {
        BookEvent::PropertyAdded {
            id: PropertyId::Client(id),
            ..
        }
        | BookEvent::PropertyChanged {
            id: PropertyId::ClientChannel(id) | PropertyId::ClientIsRecording(id),
            ..
        } => state.clients.get(id).is_some_and(is_system),
        BookEvent::PropertyRemoved {
            old: PropertyValue::Client(client),
            ..
        } => is_system(client),
        _ => false,
    }
}

/// The tree as the window shows it; with `hide_system`, server query logins are left out.
fn snapshot(connection: &Connection, hide_system: bool) -> Result<Snapshot> {
    let state = connection.get_state()?;
    let current_id = state
        .clients
        .get(&state.own_client)
        .map(|client| client.channel);
    let mut members: BTreeMap<u64, Vec<Member>> = BTreeMap::new();
    for client in state.clients.values() {
        let system = is_system(client);
        if hide_system && system {
            continue;
        }
        let hint = |flag| client.permission_hints.map(|hints| hints.contains(flag));
        let mut server_groups: Vec<u64> = client.server_groups.iter().map(|id| id.0).collect();
        server_groups.sort_unstable();
        members.entry(client.channel.0).or_default().push(Member {
            id: client.id.0,
            uid: client
                .uid
                .as_ref()
                .map_or_else(String::new, |uid| uid_key(&uid.0)),
            name: client.name.clone(),
            is_self: client.id == state.own_client,
            mic_muted: client.input_muted || client.output_muted,
            mic_deactivated: !client.input_hardware_enabled,
            sound_muted: client.output_muted
                || client.output_only_muted
                || !client.output_hardware_enabled,
            can_poke: hint(ClientPermissionHint::POKE),
            can_move: hint(ClientPermissionHint::MOVE_CLIENT),
            can_kick_channel: hint(ClientPermissionHint::KICK_CHANNEL),
            can_kick_server: hint(ClientPermissionHint::KICK_SERVER),
            can_ban: hint(ClientPermissionHint::BAN),
            server_groups,
            channel_group: client.channel_group.0,
            system,
        });
    }
    for clients in members.values_mut() {
        clients
            .sort_by_cached_key(|client| (!client.is_self, client.name.to_lowercase(), client.id));
    }
    let channels = order_channels(
        state
            .channels
            .values()
            .map(|c| {
                let members = members.remove(&c.id.0).unwrap_or_default();
                Channel {
                    id: c.id.0,
                    name: c.name.clone(),
                    parent: c.parent.0,
                    order: c.order.0,
                    join_access: channel_join_access(c),
                    has_password: c.has_password.unwrap_or(false),
                    // The channel you just left can still be sent to you while its subscribed
                    // flag reads false; anyone listed is someone you can see.
                    members_visible: c.subscribed
                        || Some(c.id) == current_id
                        || !members.is_empty(),
                    members,
                    depth: 0,
                }
            })
            .collect(),
    );
    let current = channels
        .iter()
        .find(|c| Some(ChannelId(c.id)) == current_id)
        .cloned();
    Ok(Snapshot {
        server: state.server.name.clone(),
        server_uid: state.server.public_key.get_uid(),
        server_uid6: uid6(&state.server.public_key),
        server_version: state.server.version.clone(),
        channels,
        current,
        silenced: silenced(state),
        server_groups: sorted_groups(state.server_groups.values().filter_map(|group| {
            (group.group_type == GroupType::Regular).then_some((
                group.sort_id,
                group.id.0,
                group.name.as_str(),
                // Everyone without another group is in this one; the server won't change that.
                group.id == state.server.default_server_group,
                group.icon.0,
            ))
        })),
        channel_groups: sorted_groups(state.channel_groups.values().filter_map(|group| {
            (group.group_type == GroupType::Regular).then_some((
                group.sort_id,
                group.id.0,
                group.name.as_str(),
                false,
                group.icon.0,
            ))
        })),
    })
}

fn sorted_groups<'a>(groups: impl Iterator<Item = (i32, u64, &'a str, bool, u32)>) -> Vec<Group> {
    let mut groups: Vec<_> = groups.collect();
    groups.sort_unstable();
    groups
        .into_iter()
        .map(|(_, id, name, fixed, icon)| Group {
            id,
            name: name.to_owned(),
            fixed,
            icon,
        })
        .collect()
}

fn moderation_packet(id: ClientId, action: Moderation, reason: &str) -> OutCommand {
    let message = (!reason.is_empty()).then(|| reason.into());
    let kick = |reason| {
        c2s::OutClientKickMessage::new(&mut std::iter::once(c2s::OutClientKickPart {
            client_id: id,
            reason,
            reason_message: message.clone(),
        }))
    };
    match action {
        Moderation::KickChannel => kick(Reason::KickChannel),
        Moderation::KickServer => kick(Reason::KickServer),
        Moderation::Ban(seconds) => {
            c2s::OutBanClientMessage::new(&mut std::iter::once(c2s::OutBanClientPart {
                client_id: id,
                time: seconds.map(|seconds| time::Duration::seconds(seconds as i64)),
                ban_reason: message.clone(),
            }))
        }
    }
}

/// What it takes to bring this client in line with the edit; already-applied changes are skipped.
fn group_packets(client: &tsclientlib::data::Client, edit: &GroupEdit) -> Vec<OutCommand> {
    let db = ClientDbId(client.database_id.0);
    let held = |id: &u64| client.server_groups.contains(&ServerGroupId(*id));
    let added = edit.add.iter().filter(|id| !held(id)).map(|id| {
        c2s::OutServerGroupAddClientMessage::new(&mut std::iter::once(
            c2s::OutServerGroupAddClientPart {
                server_group_id: ServerGroupId(*id),
                client_db_id: db,
            },
        ))
    });
    let removed = edit.remove.iter().filter(|id| held(id)).map(|id| {
        c2s::OutServerGroupDelClientMessage::new(&mut std::iter::once(
            c2s::OutServerGroupDelClientPart {
                server_group_id: ServerGroupId(*id),
                client_db_id: db,
            },
        ))
    });
    let channel = edit
        .channel_group
        .filter(|id| *id != client.channel_group.0)
        .map(|id| {
            c2s::OutSetClientChannelGroupMessage::new(&mut std::iter::once(
                c2s::OutSetClientChannelGroupPart {
                    channel_group: ChannelGroupId(id),
                    channel_id: client.channel,
                    client_db_id: db,
                },
            ))
        });
    added.chain(removed).chain(channel).collect()
}

/// How long a server's layout may still be arriving before it goes to the log.
const LAYOUT_SETTLES: Duration = Duration::from_secs(1);

const NO_PERMISSION: &str = "The server denied it: you don't have the permission.";

/// Whether the server refused something for want of a permission. The log gets its own name for
/// the error and the permission, which say nothing to the person who reads the message.
fn refused(session: u64, error: &tsclientlib::CommandError) -> bool {
    tracing::info!(target: "flexspeak::connection", session, error = ?error.error, missing_permission = ?error.missing_permission, "request refused");
    error.missing_permission.is_some()
        || error.error == tsclientlib::TsError::PermissionsClientInsufficient
}

/// Why you couldn't join a channel, under a heading that says you couldn't.
fn join_refusal(error: &tsclientlib::CommandError, denied: bool) -> String {
    use tsclientlib::TsError::{ChannelMaxclientsReached, ChannelMaxfamilyReached};
    match error.error {
        _ if denied => "You don't have permission to join this channel.".to_owned(),
        ChannelMaxclientsReached | ChannelMaxfamilyReached => "The channel is full.".to_owned(),
        _ => format!("The server refused it: {error}"),
    }
}

/// Whether the channel you are in doesn't let you talk, whatever your microphone is set to.
fn silenced(state: &tsclientlib::data::Connection) -> bool {
    let Some(me) = state.clients.get(&state.own_client) else {
        return false;
    };
    let needed = state
        .channels
        .get(&me.channel)
        .and_then(|channel| channel.needed_talk_power);
    needed.is_some_and(|needed| !me.talk_power_granted && me.talk_power < needed)
}

fn channel_join_access(channel: &tsclientlib::data::Channel) -> JoinAccess {
    if !matches!(channel.codec, Codec::OpusVoice | Codec::OpusMusic) {
        return JoinAccess::UnsupportedCodec;
    }
    match channel.permission_hints {
        Some(hints) if hints.contains(ChannelPermissionHint::JOIN) => JoinAccess::Allowed,
        Some(_) => JoinAccess::Denied,
        None => JoinAccess::Unknown,
    }
}

#[derive(Default)]
struct PeerPoll {
    last_request: Option<Instant>,
    disabled: bool,
}

#[derive(Default)]
struct ChannelPolls {
    channel: Option<ChannelId>,
    peers: HashMap<ClientId, PeerPoll>,
}

impl ChannelPolls {
    fn sync(&mut self, channel: Option<ChannelId>, ids: impl Iterator<Item = ClientId>) {
        if self.channel != channel {
            self.peers.clear();
            self.channel = channel;
        }
        let ids: HashSet<_> = ids.collect();
        self.peers.retain(|id, _| ids.contains(id));
        for id in ids {
            self.peers.entry(id).or_default();
        }
    }

    fn next_due(&self, now: Instant) -> Option<ClientId> {
        self.peers
            .iter()
            .filter(|(_, peer)| {
                !peer.disabled
                    && peer.last_request.is_none_or(|at| {
                        now.saturating_duration_since(at) >= usage::SERVER_REFRESH_INTERVAL
                    })
            })
            .min_by_key(|(id, peer)| (peer.last_request, id.0))
            .map(|(id, _)| *id)
    }

    fn requested(&mut self, id: ClientId, now: Instant) {
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.last_request = Some(now);
        }
    }

    fn disable(&mut self, id: ClientId, channel: Option<ChannelId>) -> bool {
        if self.channel == channel
            && let Some(peer) = self.peers.get_mut(&id)
        {
            peer.disabled = true;
            true
        } else {
            false
        }
    }
}

fn order_channels(channels: Vec<Channel>) -> Vec<Channel> {
    let mut groups: BTreeMap<u64, Vec<Channel>> = BTreeMap::new();
    for channel in channels {
        groups.entry(channel.parent).or_default().push(channel);
    }
    for siblings in groups.values_mut() {
        let mut remaining: BTreeMap<_, _> = siblings
            .drain(..)
            .map(|channel| (channel.id, channel))
            .collect();
        let mut successors: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for channel in remaining.values() {
            successors
                .entry(channel.order)
                .or_default()
                .push(channel.id);
        }
        let mut previous = 0;
        while !remaining.is_empty() {
            let id = successors
                .get(&previous)
                .and_then(|ids| ids.iter().find(|id| remaining.contains_key(id)))
                .copied()
                .unwrap_or_else(|| *remaining.first_key_value().unwrap().0);
            siblings.push(remaining.remove(&id).unwrap());
            previous = id;
        }
    }
    let mut ordered = Vec::new();
    let mut stack: Vec<_> = groups
        .remove(&0)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|channel| (channel, 0))
        .collect();
    while !stack.is_empty() || !groups.is_empty() {
        // Missing parents and malformed cycles still appear once, without recursion.
        if stack.is_empty() {
            let (_, orphaned) = groups.pop_first().unwrap();
            stack.extend(orphaned.into_iter().rev().map(|channel| (channel, 0)));
        }
        let (mut channel, depth) = stack.pop().unwrap();
        if let Some(children) = groups.remove(&channel.id) {
            stack.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
        }
        channel.depth = depth;
        ordered.push(channel);
    }
    ordered
}

/// Whether the server put a number behind the name we asked for, as it does while the
/// connection we just lost still holds it.
fn numbered(own: &str, wanted: &str) -> bool {
    own.strip_prefix(wanted)
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// How often to ask for the name again, ten seconds apart. The server drops a lost connection
/// after about thirty.
const RENAMES: u8 = 5;

fn update_codec(connection: &Connection, link: &Link) -> Result<()> {
    let state = connection.get_state()?;
    if let Some(client) = state.clients.get(&state.own_client)
        && let Some(channel) = state.channels.get(&client.channel)
    {
        let codec = match channel.codec {
            Codec::OpusVoice => CodecType::OpusVoice,
            Codec::OpusMusic => CodecType::OpusMusic,
            _ => bail!(
                "The current channel uses a legacy codec. This prototype requires an Opus channel."
            ),
        };
        link.set_codec(codec, channel.codec_quality.unwrap_or(7));
    }
    Ok(())
}

async fn close(connection: &mut Connection) {
    // A failed connection future must not be polled again during cleanup.
    if connection.get_state().is_err() {
        return;
    }
    let _ = connection.disconnect(DisconnectOptions::new());
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while connection.events().next().await.is_some() {}
    })
    .await;
}

/// Why a connection ended, as one plain sentence for the notice. The library's own words stay
/// in the error chain beneath it, for the Error Log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    HostNotFound,
    TimedOut,
    /// The server password was missing or wrong.
    Password,
    Full,
    /// The server lets an identity connect only so often at the same time.
    IdentityInUse,
    /// Kicked from the server.
    Kicked,
    Banned,
}

/// [`Refusal::IdentityInUse`] with an identity brought over from TeamSpeak.
pub const IDENTITY_ELSEWHERE: &str = "This server has your identity connected already: in \
     TeamSpeak, or from an earlier connection that hasn't ended there yet. Disconnect in \
     TeamSpeak, or try again in half a minute.";

impl Refusal {
    pub fn sentence(&self) -> &'static str {
        match self {
            Self::HostNotFound => {
                "The server's address wasn't found. Check its spelling, or enter an IP address."
            }
            Self::TimedOut => {
                "The server didn't answer. Check the address and UDP port, or try again later."
            }
            Self::Password => "The server password is wrong.",
            Self::Full => "The server is full. Try again when someone leaves.",
            Self::IdentityInUse => {
                "This server has you connected already. An earlier connection may not have ended \
                 there yet: try again in half a minute."
            }
            Self::Kicked => "You were kicked from the server.",
            Self::Banned => "You are banned from this server.",
        }
    }

    /// The server sent you away on purpose, so connecting straight back isn't offered.
    pub fn deliberate(&self) -> bool {
        matches!(self, Self::Kicked | Self::Banned)
    }

    /// Reads the cause out of what the library reported.
    fn of(error: &tsclientlib::Error) -> Option<Self> {
        use tsclientlib::{Error, TsError};
        Some(match error {
            Error::ConnectFailed { errors, .. } if errors.is_empty() => Self::HostNotFound,
            Error::ConnectFailed { errors, .. } => return errors.iter().find_map(Self::of),
            Error::ResolveAddress(_) => Self::HostNotFound,
            Error::InitserverTimeout => Self::TimedOut,
            Error::ConnectTs(TsError::ServerInvalidPassword) => Self::Password,
            Error::ConnectTs(TsError::ServerMaxclientsReached) => Self::Full,
            Error::ConnectTs(TsError::ClientTooManyClonesConnected) => Self::IdentityInUse,
            Error::ConnectTs(TsError::ConnectFailedBanned | TsError::BanFlooding) => Self::Banned,
            other => {
                let text = other.to_string().to_lowercase();
                if text.contains("timeout") || text.contains("timed out") {
                    Self::TimedOut
                } else {
                    return None;
                }
            }
        })
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.sentence())
    }
}

fn connection_error(error: tsclientlib::Error) -> anyhow::Error {
    let refusal = Refusal::of(&error);
    let error = anyhow::Error::from(error);
    match refusal {
        Some(refusal) => error.context(refusal),
        None => error,
    }
}

async fn run_connection(
    config: Config,
    mut commands: mpsc::Receiver<Command>,
    events: &mpsc::Sender<Event>,
) -> Result<()> {
    let hide_system = config.hide_system_clients.clone();
    let _ = events.try_send(Event::Status(
        "Opening audio devices — allow microphone access if prompted…".into(),
    ));
    // Native permission dialogs may block device initialization. Finish them
    // before connecting so they cannot stall TeamSpeak's network event loop.
    let mut audio = config
        .hub
        .attach(
            config.id,
            hub::Open {
                input: config.input.clone(),
                output: config.output.clone(),
                volume: config.playback_volume.clone(),
                processing: config.audio_processing.for_session(false),
                transmission: config.transmission,
                ptt: config.ptt.clone(),
                whisper: config.whisper.clone(),
                surfaces: config.video_surfaces.clone(),
            },
        )
        .map_err(AudioFailure)?;
    if commands.is_closed()
        || events.is_closed()
        || matches!(commands.try_recv(), Ok(Command::Stop))
    {
        return Ok(());
    }
    let _ = events.try_send(Event::Status("Resolving server and connecting…".into()));
    let identity = match config.identity {
        Some(identity) => identity,
        None => load_identity()?,
    };
    let mut options = Connection::build(config.address)
        .name(config.nickname.clone())
        .identity(identity)
        .password(config.password)
        .metadata(own_metadata())
        .keep_trying(config.unattended)
        .input_muted(true);
    #[cfg(windows)]
    {
        options = options.on_socket(crate::network::mark_voice);
    }
    if let Some((channel, password)) = config.channel {
        options = options.channel_id(ChannelId(channel));
        if !password.is_empty() {
            options = options.channel_password(password);
        }
    }
    let mut connection = options.connect()?;
    let mut traffic = TrafficMeter::new(Instant::now());
    let mut reported_transmission = false;
    let flow = Rc::new(RefCell::new(Flow::default()));
    let mut streams = streaming::Session::new(
        events.clone(),
        config.video_surfaces.clone(),
        config.streaming_visible.clone(),
        hub::Foreground::new(config.hub.clone(), config.id),
        flow.clone(),
    );
    // Names this connection in the log, as the app's own lines do.
    let session = config.id.0;
    let result = async {
        let mut controls = Controls::new(Instant::now());
        // The request in flight, and the subscription the server last settled on.
        let mut subscription: Option<(Ticket, bool)> = None;
        let mut subscribed: Option<bool> = None;
        let mut connected = false;
        // Whether a connection was ever made: only a first connect gives up after a while. One
        // that dropped keeps coming back for as long as the library keeps trying.
        let mut been_connected = false;
        // Why a dropped connection isn't back yet, for the reconnecting strip.
        let mut cause = Cause::NoAnswer;
        // The server kicked or banned you, which it says just before it closes the connection.
        let mut sent_away: Option<Refusal> = None;
        let deadline = Instant::now();
        let mut sent = 0;
        let mut received = 0;
        let mut last_meter = Instant::now();
        let mut meter = MeterDelivery::default();
        let mut last_usage = Instant::now();
        // Whether the server has gone quiet; logged when that starts and ends.
        let mut unstable = false;
        let mut last_server_request = Instant::now() - usage::SERVER_REFRESH_INTERVAL;
        let mut server_usage: Option<ServerUsage> = None;
        let mut pending_info: Option<(Ticket, ClientId, Option<ChannelId>, Instant)> = None;
        let mut channel_polls = ChannelPolls::default();
        let mut layout = crate::server_layout::Recorder::default();
        // When the layout goes to the log: a moment after a change, as joining a large server
        // brings its channels and roles in dozens of batches.
        let mut layout_due: Option<Instant> = None;
        let mut icons = crate::icon_downloads::Downloads::default();
        // Those the app waits for; the rest are for the log.
        let mut icons_wanted: HashSet<u32> = HashSet::new();
        let mut last_info_check = Instant::now() - usage::REFRESH_INTERVAL;
        let mut pending_join: Option<(Ticket, u64, Instant)> = None;
        // The password that join came with, kept apart from it so nothing prints it.
        let mut join_password = String::new();
        let mut watch = crate::network::Watch::default();
        watch.begin(crate::network::local_address(None));
        // Whether this computer had a way to the server at the last look; logged when it changes.
        let reachable = Cell::new(true);
        // When to ask for your own name again after a reconnect, and how often still.
        let mut rename: Option<(Instant, u8)> = None;
        let mut pending_rename: Option<Ticket> = None;
        let mut server_info_enabled = true;
        let mut last_voice = None;
        let mut last_whisper: Option<Instant> = None;
        // Who the next batch brings into view from a channel that can't be seen into.
        let mut were_here = BTreeSet::new();
        let mut whisperers = Whisperers::default();
        let mut outgoing = Outgoing::default();
        let mut speakers = Speakers::default();
        let mut music_bots = BTreeSet::new();
        // What this server last told the app about the shared devices; `None` until it has.
        let mut reported_trouble: Option<Option<hub::Trouble>> = None;
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        enum Step { Network(Option<Result<StreamItem, tsclientlib::Error>>), Command(Option<Command>), Media(u64, Option<streaming::MediaEvent>), Voice(Option<Voice>), Tick }
        // Pokes and moves in flight, so their replies can be reported.
        let mut requests: HashMap<Ticket, Source> = HashMap::new();
        // Text messages in flight, with the chat's number for each, so a refusal names the
        // message it refuses.
        let mut chats: HashMap<Ticket, Option<u64>> = HashMap::new();
        // Stats pages waiting on the server: each question asked, and what has come back.
        let mut stats_tickets: HashMap<Ticket, (ClientId, StatsPart)> = HashMap::new();
        let mut stats_requests: HashMap<ClientId, StatsRequest> = HashMap::new();
        // The connection dropped and the library is making a new one, so whatever belonged to the
        // old one goes: when the library says it dropped, or at once when we asked it to, before
        // anything else here can read a state that is no longer there.
        macro_rules! lose {
            ($cause:expr) => {{
                cause = $cause;
                unstable = false;
                layout_due = None;
                streams.reset();
                *flow.borrow_mut() = Flow::default();
                // The new connection numbers its commands afresh, so nothing still waiting on an
                // old one may take a new one's reply.
                chats.clear();
                requests.clear();
                stats_tickets.clear();
                stats_requests.clear();
                controls.reconnect(Instant::now());
                subscription = None;
                subscribed = None;
                connected = false;
                audio.set_can_send(false, false);
                audio.set_silent(true);
                audio.clear_playback();
                server_usage = None;
                pending_info = None;
                channel_polls = ChannelPolls::default();
                icons.again();
                pending_join = None;
                join_password.clear();
                watch.begin(crate::network::local_address(connection.get_server_address()));
                rename = None;
                pending_rename = None;
                last_voice = None;
                speakers.clear();
                music_bots.clear();
                whisperers.heard.clear();
                outgoing = Outgoing::default();
                let network = traffic.reset_transport(Instant::now());
                let _ = events.try_send(Event::Usage { network, connection: ConnectionUsage::default() });
                let _ = events.try_send(Event::Status(CONNECTION_LOST.into()));
            }};
        }
        loop {
            let step = {
                let mut stream = connection.events();
                let next_event = futures::future::poll_fn(|context| {
                    // Time individual polls, not the wait between network events.
                    let _trace = profiler::scope(Category::Network, "network.poll");
                    stream.poll_next_unpin(context)
                });
                tokio::select! {
                    command = commands.recv() => Step::Command(command),
                    event = next_event => Step::Network(event),
                    (generation, event) = streams.next_media() => Step::Media(generation, event),
                    voice = audio.next_voice() => Step::Voice(voice),
                    _ = tick.tick() => Step::Tick,
                }
            };
            match step {
                Step::Command(None | Some(Command::Stop)) => break,
                // A mute or deafen holds here at once, and reaches the server as soon as there is
                // one: now, or when a dropped connection is back. The tree changes only when the
                // server says so.
                Step::Command(Some(Command::Mute(value))) => {
                    controls.desired.muted = value;
                    if value { audio.set_can_send(false, false); }
                    controls.changed(&mut flow.borrow_mut(), Instant::now());
                    let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending: controls.pending.is_some() || controls.confirmed != Some(controls.desired) });
                },
                Step::Command(Some(Command::Deafen(value))) => {
                    controls.desired.deafened = value;
                    audio.set_silent(value || !connected);
                    audio.clear_playback();
                    audio.set_can_send(false, false);
                    controls.changed(&mut flow.borrow_mut(), Instant::now());
                    let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending: controls.pending.is_some() || controls.confirmed != Some(controls.desired) });
                },
                // Connected, a new connection; waiting for the next attempt, that attempt now.
                Step::Command(Some(Command::Reconnect)) => {
                    connection.reconnect();
                    if connected && connection.get_state().is_err() {
                        lose!(Cause::Requested);
                    }
                },
                Step::Command(Some(command)) => {
                    if !connected { continue; }
                    let state = connection.get_state()?;
                    // These only queue a packet: nothing the tree shows can have changed yet.
                    let tree_unchanged = matches!(command, Command::Chat(..) | Command::Poke(..) | Command::RequestGroups | Command::MemberStats(_) | Command::Retune(_) | Command::Icons(_));
                    let resumed_in = match &command {
                        Command::ResumeSharing(channel, _) => Some(*channel),
                        _ => None,
                    };
                    match command {
                        // Handled above, whether connected or not.
                        Command::Mute(_) | Command::Deafen(_) | Command::Reconnect => {},
                        Command::Join(id, password) => {
                            if flow.borrow().cooling_down(Instant::now()) {
                                let _ = events.try_send(Event::Warning { source: Source::Flood, detail: flow.borrow().flood_detail(Operation::Join, Instant::now()) });
                                continue;
                            }
                            if pending_join.is_some() {
                                let _ = events.try_send(Event::Warning { source: Source::Join, detail: "A channel join is already in progress.".into() });
                                continue;
                            }
                            let access = state.channels.get(&ChannelId(id)).map(channel_join_access);
                            if !access.is_some_and(JoinAccess::can_request) {
                                let _ = events.try_send(Event::Warning { source: Source::Join, detail: "Cannot join: channel access is unavailable or denied.".into() });
                                continue;
                            }
                            if let Some(client) = state.clients.get(&state.own_client) {
                                let handle = flow.borrow_mut().enqueue(client.client_move(ChannelId(id)).set_password(&password).to_packet(), Operation::Join)?;
                                pending_join = Some((handle, id, Instant::now()));
                                join_password = password;
                            }
                        },
                        Command::RefreshStreams => streams.refresh(&mut connection),
                        Command::Refresh => {}
                        Command::Icons(asked) => for icon in asked.into_iter().rev() {
                            icons.want(icon, true);
                            icons_wanted.insert(icon);
                        },
                        Command::WatchStream(id) => {
                            if flow.borrow().cooling_down(Instant::now()) {
                                let _ = events.try_send(Event::Warning { source: Source::Flood, detail: flow.borrow().flood_detail(Operation::StreamJoin, Instant::now()) });
                                continue;
                            }
                            if let Err(error) = streams.watch(&mut connection, &id) {
                                let _ = events.try_send(Event::Warning { source: Source::StreamWatch, detail: error.to_string() });
                            }
                        },
                        Command::StopWatching(id) => streams.stop(&mut connection, id.as_deref(), streaming::Phase::Stopped, "Stopped watching"),
                        Command::Poke(id, message) => {
                            let Some(client) = state.clients.get(&ClientId(id)) else {
                                let _ = events.try_send(Event::Warning { source: Source::Poke, detail: "That client is no longer on the server.".into() });
                                continue;
                            };
                            let message: String = message.chars().filter(|c| !c.is_control()).take(100).collect();
                            match flow.borrow_mut().enqueue(client.poke(&message), Operation::Poke) {
                                Ok(ticket) => { requests.insert(ticket, Source::Poke); },
                                Err(error) => { let _ = events.try_send(Event::Warning { source: Source::Poke, detail: error.to_string() }); },
                            }
                        },
                        Command::Chat(target, text, number) => {
                            // A client the tree doesn't show, such as a server query client, is
                            // written to all the same: the server says if they have gone.
                            let target = match target {
                                ChatTarget::Channel => tsclientlib::MessageTarget::Channel,
                                ChatTarget::Server => tsclientlib::MessageTarget::Server,
                                ChatTarget::Client(id) => tsclientlib::MessageTarget::Client(ClientId(id)),
                            };
                            match flow.borrow_mut().enqueue(state.send_message(target, &text), Operation::Chat) {
                                Ok(ticket) => { chats.insert(ticket, number); },
                                Err(error) => { let _ = events.try_send(Event::ChatRefused(number, error.to_string())); },
                            }
                        },
                        Command::Move(ids, channel) => {
                            if !state.channels.contains_key(&ChannelId(channel)) {
                                let _ = events.try_send(Event::Warning { source: Source::Move, detail: "That channel no longer exists.".into() });
                                continue;
                            }
                            for id in ids {
                                let Some(client) = state.clients.get(&ClientId(id)) else { continue; };
                                if client.channel == ChannelId(channel) { continue; }
                                match flow.borrow_mut().enqueue(client.client_move(ChannelId(channel)).to_packet(), Operation::Move) {
                                    Ok(ticket) => { requests.insert(ticket, Source::Move); },
                                    Err(error) => { let _ = events.try_send(Event::Warning { source: Source::Move, detail: error.to_string() }); },
                                }
                            }
                        },
                        Command::Moderate(ids, action, reason) => {
                            let reason: String = reason.chars().filter(|c| !c.is_control()).take(80).collect();
                            for id in ids.into_iter().map(ClientId).filter(|id| *id != state.own_client && state.clients.contains_key(id)) {
                                match flow.borrow_mut().enqueue(moderation_packet(id, action, &reason), Operation::Moderate) {
                                    Ok(ticket) => { requests.insert(ticket, Source::Moderate); },
                                    Err(error) => { let _ = events.try_send(Event::Warning { source: Source::Moderate, detail: error.to_string() }); },
                                }
                            }
                        },
                        Command::SetGroups(ids, edit) => {
                            for client in ids.into_iter().filter_map(|id| state.clients.get(&ClientId(id))) {
                                for packet in group_packets(client, &edit) {
                                    match flow.borrow_mut().enqueue(packet, Operation::Groups) {
                                        Ok(ticket) => { requests.insert(ticket, Source::Groups); },
                                        Err(error) => { let _ = events.try_send(Event::Warning { source: Source::Groups, detail: error.to_string() }); },
                                    }
                                }
                            }
                        },
                        Command::RequestGroups => {
                            for packet in [c2s::OutServerGroupListRequestMessage::new(), c2s::OutChannelGroupListRequestMessage::new()] {
                                if let Err(error) = flow.borrow_mut().enqueue(packet, Operation::Groups) {
                                    let _ = events.try_send(Event::Warning { source: Source::Groups, detail: error.to_string() });
                                }
                            }
                        },
                        Command::MemberStats(id) => {
                            let Some(client) = state.clients.get(&ClientId(id)) else { continue; };
                            let mut asked = StatsRequest::default();
                            // Asked again: what became of the last time's questions is no matter.
                            stats_tickets.retain(|_, (asked, _)| *asked != ClientId(id));
                            for (packet, part) in [(client.variables().to_packet(), StatsPart::Variables), (client.connection_info().to_packet(), StatsPart::Connection)] {
                                match flow.borrow_mut().enqueue(packet, Operation::MemberStats) {
                                    Ok(ticket) => { stats_tickets.insert(ticket, (ClientId(id), part)); },
                                    Err(_) => asked.mark(part),
                                }
                            }
                            if asked.complete() {
                                let _ = events.try_send(Event::MemberStats { id, stats: MemberStats { complete: true, ..MemberStats::default() } });
                            } else {
                                stats_requests.insert(ClientId(id), asked);
                            }
                        },
                        Command::StartSharing(options) | Command::ResumeSharing(_, options) => {
                            streams.sync(&mut connection);
                            let state = connection.get_state()?;
                            let channel = state.clients.get(&state.own_client).map(|own| own.channel.0);
                            // Moved since the window last heard: nothing goes live elsewhere.
                            if resumed_in.is_some() && resumed_in != channel {
                                tracing::info!(target: "flexspeak::stream", "not sharing again: the channel changed");
                                continue;
                            }
                            let result = if !connected || !(resumed_in.is_some() || streams.foreground()) {
                                Err(anyhow::anyhow!("Open your connected server view to share"))
                            } else if !connection.get_state()?.server.version.starts_with("6.") {
                                Err(anyhow::anyhow!("Sharing requires a TeamSpeak 6 server"))
                            } else {
                                streams.publisher.start(options)
                            };
                            if let Err(error) = result { let _ = events.try_send(Event::Warning { source: Source::StreamPublish, detail: error.to_string() }); }
                        },
                        Command::ConfigureSharing(key, live) => if let Err(error) = streams.publisher.configure(key, live) {
                            let _ = events.try_send(Event::Warning { source: Source::StreamPublish, detail: error.to_string() });
                        },
                        Command::StopSharing(key) => streams.publisher.stop(key, "Stopped sharing"),
                        Command::PreviewSharing(key, on) => streams.publisher.set_preview(key, on),
                        Command::DecideViewer(key, id, allow) => if let Err(error) = streams.publisher.decide(key, id, allow) {
                            let _ = events.try_send(Event::Warning { source: Source::StreamPublish, detail: error.to_string() });
                        },
                        // The shared devices take new settings from the hub, not from here.
                        Command::Retune(_) => {}
                        Command::Stop => break,
                    }
                    if !tree_unchanged {
                        let _ = events.try_send(Event::State(snapshot(&connection, hide_system.load(Ordering::Relaxed))?));
                    }
                },
                // Between connections only news of getting one back is read. Anything else came
                // from the lost one, and would look for a state that is gone.
                Step::Network(Some(Ok(event))) if connection.get_state().is_err() && !matches!(event,
                    StreamItem::DisconnectedTemporarily(_) | StreamItem::NextReconnect { .. }
                    | StreamItem::IdentityLevelIncreasing(_) | StreamItem::IdentityLevelIncreased) => {
                    tracing::debug!(target: "flexspeak::connection", session, "dropped an event from a lost connection");
                },
                Step::Network(Some(Ok(event))) => match event {
                    StreamItem::CameFromChannel(client) => { were_here.insert(client.0); },
                    StreamItem::BookEvents(changes) => {
                        let were_here = std::mem::take(&mut were_here);
                        outgoing.tree_changed();
                        // The first batch is everyone already here, not people arriving.
                        let first_batch = !connected;
                        if !connected {
                            connected = true;
                            if !been_connected {
                                // Every voice packet passes this thread, so it runs ahead of
                                // ordinary work like the audio thread does. Not before: the
                                // server's puzzle can take a while.
                                hub::prioritize_audio_thread();
                            }
                            rename = been_connected.then(|| (Instant::now() + Duration::from_secs(1), RENAMES));
                            been_connected = true;
                            watch.begin(crate::network::local_address(connection.get_server_address()));
                            traffic.reset_transport(Instant::now());
                            last_usage = Instant::now();
                            server_info_enabled = true;
                            last_server_request = Instant::now() - usage::SERVER_REFRESH_INTERVAL;
                            let _ = events.try_send(Event::Connected(audio.description().to_owned()));
                            if let Ok(state) = connection.get_state() {
                                let _ = events.try_send(Event::Welcome { server: state.server.name.clone(), lines: welcome(state) });
                            }
                            controls.reconnect(Instant::now());
                            subscribed = None;
                            subscription = None;
                        }
                        let state = connection.get_state()?;
                        let own_channel = state.clients.get(&state.own_client).map(|client| client.channel);
                        channel_polls.sync(own_channel, state.clients.values()
                            .filter(|client| client.id != state.own_client && Some(client.channel) == own_channel)
                            .map(|client| client.id));
                        // What happened goes before the membership it led to, so a kick is known
                        // by the time your change of channel arrives and isn't heard as a move too.
                        if !first_batch {
                            let hide = hide_system.load(Ordering::Relaxed);
                            let happened: Vec<_> = changes.iter()
                                .filter(|change| !(hide && about_system_client(state, change)))
                                .filter_map(|change| activity(state, change, &were_here)).collect();
                            sent_away = sent_away.or_else(|| happened.iter().find(|done| done.is_self).and_then(|done| match done.kind {
                                ActivityKind::KickedFromServer => Some(Refusal::Kicked),
                                ActivityKind::Banned => Some(Refusal::Banned),
                                _ => None,
                            }));
                            if !happened.is_empty() {
                                let _ = events.try_send(Event::Activity(happened));
                            }
                        }
                        // Deliver membership first so new-channel samples cannot populate the old view.
                        // A batch of nothing but chat lines leaves the tree as it was.
                        if first_batch || !changes.iter().all(|change| matches!(change, BookEvent::Message { .. })) {
                            let snapshot = snapshot(&connection, hide_system.load(Ordering::Relaxed))?;
                            if crate::server_layout::wanted() {
                                layout_due.get_or_insert(Instant::now() + LAYOUT_SETTLES);
                            }
                            let _ = events.try_send(Event::State(snapshot));
                        }
                        for change in &changes {
                            if let BookEvent::Message { target, invoker, message } = change {
                                let clean = |text: &str, limit: usize| text.chars().filter(|c| !c.is_control()).take(limit).collect::<String>();
                                // Filed under the identity the channel tree shows for them, so a
                                // click on their row finds the same conversation.
                                let key_of = |id: ClientId, fallback: Option<&tsclientlib::UidBuf>| {
                                    let uid = state.clients.get(&id).and_then(|client| client.uid.as_ref()).or(fallback);
                                    chat_key(&uid.map_or_else(String::new, |uid| uid_key(&uid.0)), id.0)
                                };
                                let from = clean(&invoker.name, 64);
                                let sender = key_of(invoker.id, invoker.uid.as_ref());
                                let own = invoker.id == state.own_client;
                                let (scope, peer) = match target {
                                    tsclientlib::MessageTarget::Poke(_) => {
                                        let _ = events.try_send(Event::Poked { from, key: sender, sender: invoker.id.0, message: clean(message, 200) });
                                        continue;
                                    },
                                    tsclientlib::MessageTarget::Server => (crate::chat::Scope::Server, String::new()),
                                    tsclientlib::MessageTarget::Channel => (crate::chat::Scope::Channel, String::new()),
                                    // Your own private message comes back addressed to them.
                                    tsclientlib::MessageTarget::Client(to) if own => (
                                        crate::chat::Scope::Private(key_of(*to, None)),
                                        state.clients.get(to).map_or_else(String::new, |client| clean(&client.name, 64)),
                                    ),
                                    tsclientlib::MessageTarget::Client(_) => (crate::chat::Scope::Private(sender.clone()), from.clone()),
                                };
                                // The writer's uid as the server wrote it, for shared channel history.
                                let uid = invoker.uid.as_ref()
                                    .or_else(|| state.clients.get(&invoker.id).and_then(|client| client.uid.as_ref()))
                                    .map_or_else(String::new, |uid| uid_text(&uid.0));
                                // Where you are as of this batch, which the tree on screen may not
                                // show yet if its update was dropped on the way.
                                let channel = state.clients.get(&state.own_client).map_or(0, |client| client.channel.0);
                                let _ = events.try_send(Event::Chat(crate::chat::Incoming { scope, own, sender: invoker.id.0, who: sender, uid, channel, from, peer, text: message.clone() }));
                                continue;
                            }
                            if let BookEvent::PropertyAdded { id: PropertyId::ConnectionClientData(id), .. }
                                | BookEvent::PropertyChanged { id: PropertyId::ConnectionClientData(id), .. } = change
                                && let Some(data) = state.clients.get(id).and_then(|client| client.connection_data.as_ref()) {
                                let sample = ServerUsage::new(data, Instant::now());
                                if *id == state.own_client {
                                    server_usage = Some(sample);
                                } else if channel_polls.peers.contains_key(id) {
                                    let _ = events.try_send(Event::ClientUsage { id: id.0, result: Ok(sample) });
                                }
                            }
                            let answered = match change {
                                BookEvent::PropertyAdded { id: PropertyId::OptionalClientData(id), .. }
                                    | BookEvent::PropertyChanged { id: PropertyId::OptionalClientData(id), .. } => Some((*id, StatsPart::Variables)),
                                BookEvent::PropertyAdded { id: PropertyId::ConnectionClientData(id), .. }
                                    | BookEvent::PropertyChanged { id: PropertyId::ConnectionClientData(id), .. } => Some((*id, StatsPart::Connection)),
                                _ => None,
                            };
                            if let Some((id, part)) = answered && let Some(asked) = stats_requests.get_mut(&id) {
                                asked.answer(part);
                                let stats = state.clients.get(&id).map(|client| member_stats(client, asked)).unwrap_or_default();
                                if asked.complete() { stats_requests.remove(&id); }
                                let _ = events.try_send(Event::MemberStats { id: id.0, stats });
                            }
                        }
                        update_codec(&connection, &audio)?;
                        streams.sync(&mut connection);
                    },
                    StreamItem::Audio(packet) => {
                        received += 1;
                        let whisper = matches!(packet.data().data(), AudioData::S2CWhisper { .. });
                        // Whispers turned off in Settings are dropped unheard, with no cue.
                        if whisper && !config.whisper.accept.load(Ordering::Acquire) {
                            continue;
                        }
                        if let AudioData::S2CWhisper { from, data, .. } = packet.data().data()
                            && !data.is_empty()
                            && !controls.desired.deafened
                        {
                            let now = Instant::now();
                            // One cue for a whisper, however many packets it takes.
                            if last_whisper.is_none_or(|at| now.saturating_duration_since(at) >= WHISPER_GAP) {
                                let name = connection.get_state()?.clients.get(&ClientId(*from)).map_or_else(String::new, |client| client.name.chars().filter(|c| !c.is_control()).take(64).collect());
                                let _ = events.try_send(Event::Activity(vec![Activity { kind: ActivityKind::Whispered, name, uid: String::new(), channel: String::new(), is_self: false, entered_yours: true, left_yours: false }]));
                            }
                            last_whisper = Some(now);
                            whisperers.packet(*from, now);
                            config.whisper.hear(now);
                        }
                        if let AudioData::S2C { from, data, codec, .. } | AudioData::S2CWhisper { from, data, codec, .. } = packet.data().data() {
                            speakers.packet(*from, data.is_empty(), Instant::now());
                            let known = music_bots.contains(from);
                            let bot = still_music_bot(known, data.is_empty(), *codec, || from_music_bot(&connection, *from, *codec));
                            if bot != known {
                                let mut bots = music_bots.clone();
                                if bot {
                                    bots.insert(*from);
                                } else {
                                    bots.remove(from);
                                }
                                if events.try_send(Event::MusicBots(bots.clone())).is_ok() {
                                    music_bots = bots;
                                }
                            }
                        }
                        if !controls.desired.deafened && connection.can_receive_audio() {
                            let mut playback = sender_playback(&connection, &config.listening, &packet);
                            if !whisper {
                                playback.gain *= config.whisper.others(Instant::now());
                            }
                            audio.receive(packet, playback);
                        }
                    },
                    StreamItem::IdentityLevelIncreasing(level) => { let _ = events.try_send(Event::Status(format!("Preparing server identity (security level {level})…"))); },
                    // One we asked for was handled when we asked.
                    StreamItem::DisconnectedTemporarily(reason) => if connected { lose!(Cause::of_loss(reason)); },
                    StreamItem::NextReconnect { delay, failed } => {
                        if let Some(error) = &failed {
                            cause = Cause::of_attempt(error);
                        }
                        let _ = events.try_send(Event::Reconnecting { wait: delay, cause });
                    },
                    StreamItem::MessageResult(handle, result) => {
                        let reply = flow.borrow_mut().result(handle, result, Instant::now());
                        if let Some(reply) = reply {
                            let ticket = reply.ticket;
                            if reply.flooded {
                                let _ = events.try_send(Event::Limited);
                                // What Flexspeak resends by itself only shows in the footer;
                                // something you asked for that didn't happen gets a message. A
                                // text message is refused below as any other refusal is, so its
                                // text goes back to its box rather than show as sent.
                                if !reply.operation.retried() && !chats.contains_key(&ticket) {
                                    let seconds = flow.borrow().wait_seconds(Instant::now());
                                    let detail = format!("The server asked Flexspeak to slow down, so the {} didn't go through. Try again in about {seconds} seconds.", reply.operation.label());
                                    let _ = events.try_send(Event::Warning { source: Source::Flood, detail });
                                }
                            }
                            if reply.recovered { let _ = events.try_send(Event::Recovered(Source::Flood)); }
                            if controls.reply(ticket, reply.result.is_ok(), reply.flooded) {
                                let pending = controls.confirmed != Some(controls.desired) && (reply.flooded || reply.result.is_ok());
                                let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending });
                                if reply.result.is_ok() && !pending {
                                    let _ = events.try_send(Event::Recovered(Source::Controls));
                                } else if !reply.flooded && let Err(error) = &reply.result {
                                    let _ = events.try_send(Event::Warning { source: Source::Controls, detail: format!("Server rejected the mute/deafen update: {error}. Your local audio choice is still applied.") });
                                }
                            } else if let Some((_, wanted)) = subscription.filter(|(pending, _)| *pending == ticket) {
                                subscription = None;
                                if !reply.flooded { subscribed = Some(wanted); }
                                if reply.result.is_ok() { let _ = events.try_send(Event::Recovered(Source::Subscription)); }
                                else if !reply.flooded && let Err(error) = &reply.result {
                                    let _ = events.try_send(Event::Warning { source: Source::Subscription, detail: format!("Channel subscription: {error}") });
                                }
                            } else if let Some(number) = chats.remove(&ticket) {
                                match &reply.result {
                                    Ok(()) => { let _ = events.try_send(Event::Done(Source::Chat)); },
                                    Err(error) => {
                                        let detail = if reply.flooded {
                                            let seconds = flow.borrow().wait_seconds(Instant::now());
                                            format!("The server asked Flexspeak to slow down. Try again in about {seconds} seconds.")
                                        } else if error.error == tsclientlib::TsError::ClientInvalidId {
                                            "They are no longer on the server.".to_owned()
                                        } else if refused(session, error) {
                                            let _ = events.try_send(Event::PermissionDenied);
                                            NO_PERMISSION.to_owned()
                                        } else {
                                            format!("The server rejected it: {error}")
                                        };
                                        let _ = events.try_send(Event::ChatRefused(number, detail));
                                    },
                                }
                            } else if let Some(source) = requests.remove(&ticket) {
                                match &reply.result {
                                    Ok(()) => { let _ = events.try_send(Event::Done(source)); },
                                    Err(error) if !reply.flooded => {
                                        let detail = if refused(session, error) {
                                            let _ = events.try_send(Event::PermissionDenied);
                                            NO_PERMISSION.to_owned()
                                        } else {
                                            format!("The server rejected it: {error}")
                                        };
                                        let _ = events.try_send(Event::Warning { source, detail });
                                    },
                                    Err(_) => {},
                                }
                            } else if icons.asked(ticket) {
                                // Taken, the file itself is on its way.
                                if reply.flooded {
                                    icons.again();
                                } else if let Err(error) = &reply.result && let Some(icon) = icons.refused() {
                                    layout.missing(icon, &error.to_string());
                                    if icons_wanted.remove(&icon) { let _ = events.try_send(Event::Icon(icon, None)); }
                                }
                            } else if streams.message_result(&mut connection, ticket, &reply.result) {
                            } else if pending_rename == Some(ticket) {
                                // Refused, the lost connection still holds it.
                                pending_rename = None;
                                rename = rename.filter(|_| reply.result.is_err());
                            } else if pending_join.is_some_and(|(pending, _, _)| pending == ticket) {
                                let (_, id, _) = pending_join.take().unwrap();
                                let password = std::mem::take(&mut join_password);
                                if reply.result.is_ok() && !password.is_empty() {
                                    let state = connection.get_state()?;
                                    if state.clients.get(&state.own_client).is_some_and(|client| client.channel.0 == id) {
                                        // A connection that drops comes back to this channel.
                                        connection.remember_channel_password(ChannelId(id), password);
                                    }
                                }
                                if let Err(error) = reply.result {
                                    if error.error == tsclientlib::TsError::ChannelAlreadyIn {
                                        // Being there is what the join was for.
                                        let _ = events.try_send(Event::Recovered(Source::Join));
                                    } else if error.error == tsclientlib::TsError::ChannelInvalidPassword {
                                        let _ = events.try_send(Event::ChannelPasswordRequired(id));
                                    } else if !reply.flooded {
                                        let denied = refused(session, &error);
                                        if denied {
                                            let _ = events.try_send(Event::PermissionDenied);
                                        }
                                        let _ = events.try_send(Event::Warning { source: Source::Join, detail: join_refusal(&error, denied) });
                                    }
                                } else { let _ = events.try_send(Event::Recovered(Source::Join)); }
                            } else if let Some((id, part)) = stats_tickets.remove(&ticket) {
                                // An answer arrives as a book change before its acknowledgement.
                                // Without one (refused, or a reply the book couldn't take whole)
                                // that part stays unknown, so the page stops waiting for it.
                                if let Some(stats) = stats_without(&mut stats_requests, id, part, connection.get_state()?) {
                                    let _ = events.try_send(Event::MemberStats { id: id.0, stats });
                                }
                            } else if pending_info.is_some_and(|(pending, _, _, _)| pending == ticket) {
                                let (_, id, channel, _) = pending_info.take().unwrap();
                                if reply.result.is_err() && !reply.flooded {
                                    if id == connection.get_state()?.own_client {
                                        server_info_enabled = false;
                                        server_usage = None;
                                    } else if channel_polls.disable(id, channel) {
                                        let _ = events.try_send(Event::ClientUsage { id: id.0, result: Err("Server denied connection details.") });
                                    }
                                }
                            }
                        }
                    },
                    StreamItem::AudioChange(_) => { let _ = events.try_send(Event::State(snapshot(&connection, hide_system.load(Ordering::Relaxed))?)); },
                    StreamItem::StreamCommand { name, content } => streams.notification(&mut connection, &name, &content),
                    StreamItem::FileDownload(handle, file) => if let Some((icon, request)) = icons.answered(handle) {
                        if flow.borrow_mut().answered(request, Instant::now()) { let _ = events.try_send(Event::Recovered(Source::Flood)); }
                        let keep = layout.keep(connection.get_state()?, icon);
                        let events = icons_wanted.remove(&icon).then(|| events.clone());
                        // Beside the connection, which carries your voice.
                        tokio::spawn(async move {
                            let read = crate::icon_downloads::read(file).await;
                            if let Err(error) = &read {
                                tracing::debug!(target: "flexspeak::connection", session, icon, %error, "icon not read");
                            }
                            let bytes = read.ok();
                            if let (Some(folder), Some(bytes)) = (keep, bytes.clone()) {
                                tokio::task::spawn_blocking(move || crate::server_layout::save(&folder, icon, &bytes));
                            }
                            if let Some(events) = events {
                                let _ = events.send(Event::Icon(icon, bytes)).await;
                            }
                        });
                    },
                    StreamItem::FiletransferFailed(handle, error) => if let Some((icon, request)) = icons.answered(handle) {
                        if flow.borrow_mut().answered(request, Instant::now()) { let _ = events.try_send(Event::Recovered(Source::Flood)); }
                        layout.missing(icon, &error.to_string());
                        if icons_wanted.remove(&icon) { let _ = events.try_send(Event::Icon(icon, None)); }
                    },
                    _ => {},
                },
                Step::Network(Some(Err(error))) => {
                    let error = connection_error(error);
                    let error = match sent_away.take() { Some(refusal) => error.context(refusal), None => error };
                    return Err(error).context("TeamSpeak connection failed");
                },
                Step::Network(None) => {
                    let error = anyhow::anyhow!("The server closed the connection.");
                    return Err(match sent_away.take() { Some(refusal) => error.context(refusal), None => error });
                },
                Step::Media(generation, event) => streams.media_event(&mut connection, generation, event),
                Step::Voice(None) => {}
                Step::Voice(Some(voice)) => {
                    if !connected { continue; }
                    let state = connection.get_state()?;
                    let can_send = controls.capture_allowed() && if voice.to.is_some() { can_whisper(state) } else { connection.can_send_audio() };
                    // Empty packets end an utterance when push-to-talk or voice activation closes.
                    let packets = if can_send || voice.data.is_empty() { outgoing.packets(&voice, |target| resolve_whisper(state, target)) } else { Vec::new() };
                    if packets.is_empty() { continue; }
                    let own = state.own_client.0;
                    if !voice.data.is_empty() {
                        if audio.level().sqrt() > crate::audio::SPEAKING_METER {
                            speakers.packet(own, false, Instant::now());
                        }
                        sent += 1;
                        last_voice = Some(Instant::now());
                    }
                    let _trace = profiler::scope(Category::Network, "network.send_voice");
                    for packet in packets {
                        connection.send_audio(packet)?;
                    }
                },
                Step::Tick => {
                    if events.is_closed() { break; }
                    // A first connect that gets nowhere gives up; a dropped one doesn't.
                    if !connected && !been_connected && !config.unattended && deadline.elapsed() > Duration::from_secs(40) { return Err(anyhow::anyhow!("Connection timed out after 40 seconds.").context(Refusal::TimedOut)); }
                    {
                        // A device going away is reported, never a reason to disconnect.
                        let trouble = audio.trouble();
                        if reported_trouble.as_ref() != Some(&trouble) && report_trouble(events, trouble.as_ref()) {
                            reported_trouble = Some(trouble);
                        }
                        streams.publisher.set_voice_output(audio.output());
                        let can_send = connected && controls.capture_allowed() && connection.can_send_audio();
                        let can_whisper = connected && controls.capture_allowed() && connection.get_state().is_ok_and(can_whisper);
                        audio.set_can_send(can_send, can_whisper);
                        audio.set_silent(controls.desired.deafened || !connected);
                        report_transmission(events, &mut reported_transmission, (can_send || can_whisper) && audio.transmitting());
                        let now = Instant::now();
                        speakers.report(now, |talking| events.try_send(Event::Talking(talking)).is_ok());
                        whisperers.report(now, |from, last| events.try_send(Event::Whispers { from, last }).is_ok());
                        let expired = flow.borrow_mut().expired(now);
                        for (ticket, operation) in expired {
                            if controls.unanswered(ticket) {
                                let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending: true });
                                let _ = events.try_send(Event::Warning { source: Source::Controls, detail: "The server did not acknowledge the mute/deafen update, so it is sent again. Local audio protection remains applied.".into() });
                            } else if let Some((_, wanted)) = subscription.filter(|(pending, _)| *pending == ticket) {
                                subscription = None;
                                subscribed = Some(wanted);
                                let _ = events.try_send(Event::Warning { source: Source::Subscription, detail: "Channel subscription timed out.".into() });
                            } else if chats.remove(&ticket).is_some() {
                                // Unanswered, it may still have gone: its line stays as shown.
                                let _ = events.try_send(Event::Warning { source: Source::Chat, detail: "The server did not answer the message.".into() });
                            } else if let Some(source) = requests.remove(&ticket) {
                                let _ = events.try_send(Event::Warning { source, detail: format!("The server did not answer the {}.", operation.label()) });
                            } else if let Some((id, part)) = stats_tickets.remove(&ticket) {
                                if let Some(stats) = stats_without(&mut stats_requests, id, part, connection.get_state()?) {
                                    let _ = events.try_send(Event::MemberStats { id: id.0, stats });
                                }
                            } else if streams.timeout(&mut connection, ticket) {
                            } else if pending_rename == Some(ticket) {
                                pending_rename = None;
                            } else if pending_join.is_some_and(|(pending, _, _)| pending == ticket) {
                                pending_join = None;
                                let _ = events.try_send(Event::Warning { source: Source::Join, detail: "Channel join timed out. Try joining again.".into() });
                            } else if pending_info.is_some_and(|(pending, _, _, _)| pending == ticket) {
                                let (_, id, channel, _) = pending_info.take().unwrap();
                                if id == connection.get_state()?.own_client { server_info_enabled = false; server_usage = None; }
                                else if channel_polls.disable(id, channel) { let _ = events.try_send(Event::ClientUsage { id: id.0, result: Err("Connection details timed out.") }); }
                            } else {
                                tracing::debug!(operation = operation.label(), "Expired obsolete command");
                            }
                        }
                        let address = connection.get_server_address();
                        let local = || {
                            let local = crate::network::local_address(address);
                            if reachable.replace(local.is_some()) != local.is_some() {
                                if local.is_some() {
                                    tracing::info!(target: "flexspeak::connection", session, "this computer has a way to the server again");
                                } else {
                                    tracing::warn!(target: "flexspeak::connection", session, "this computer has no way to the server: its network is gone");
                                }
                            }
                            local
                        };
                        if connected {
                            // Packets that no longer reach the server: connect anew now, not when
                            // half a minute without answers has made it certain.
                            if let Ok(silence) = connection.get_server_silence()
                                && let Some(change) = watch.connected(now, SystemTime::now(), silence, local) {
                                tracing::warn!(target: "flexspeak::connection", session, ?change, silent_ms = silence.as_millis() as u64, "connecting anew");
                                connection.reconnect();
                                if connection.get_state().is_err() {
                                    lose!(match change {
                                        crate::network::Change::Address => Cause::NetworkChanged,
                                        crate::network::Change::Woke => Cause::NoAnswer,
                                    });
                                    continue;
                                }
                            }
                        } else if (been_connected || config.unattended) && watch.waiting(now, SystemTime::now(), local) {
                            tracing::info!(target: "flexspeak::connection", session, "the network is back or another one; trying now");
                            connection.reconnect();
                        }
                        if connected && pending_rename.is_none() && let Some((at, left)) = rename && now >= at {
                            let state = connection.get_state()?;
                            let own = state.clients.get(&state.own_client).map_or("", |client| client.name.as_str());
                            if left == 0 || !numbered(own, &config.nickname) {
                                rename = None;
                            } else if state.clients.values().any(|client| client.name == config.nickname) {
                                rename = Some((now + Duration::from_secs(1), left));
                            } else {
                                let command = state.client_update().set_name(&config.nickname);
                                // No room among the commands is no reason to disconnect.
                                pending_rename = flow.borrow_mut().enqueue(command.to_packet(), Operation::Rename).ok();
                                rename = Some((now + Duration::from_secs(10), left - 1));
                            }
                        }
                        // Debug logging was switched off: what is left to fetch for it isn't needed.
                        if !crate::server_layout::wanted() && layout.stop() { icons.only(&icons_wanted); }
                        if connected && layout_due.is_some_and(|due| now >= due) {
                            layout_due = None;
                            if crate::server_layout::wanted() {
                                let snapshot = snapshot(&connection, hide_system.load(Ordering::Relaxed))?;
                                for icon in layout.record(connection.get_state()?, &snapshot.channels) {
                                    icons.want(icon, false);
                                }
                            }
                        }
                        if connected && let Some(icon) = icons.tick(&mut flow.borrow_mut(), now) {
                            layout.missing(icon, "the server did not offer it");
                            if icons_wanted.remove(&icon) { let _ = events.try_send(Event::Icon(icon, None)); }
                        }
                        if connected && controls.needs_send(now) {
                            let desired = controls.desired;
                            let command = connection.get_state()?.client_update().set_input_muted(desired.muted).set_output_muted(desired.deafened);
                            let ticket = flow.borrow_mut().enqueue(command.to_packet(), Operation::Controls)?;
                            controls.pending = Some((ticket, desired));
                            let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending: true });
                        }
                        let wanted = config.subscribe_all.load(Ordering::Relaxed);
                        if connected && subscribed != Some(wanted) && subscription.is_none() && !flow.borrow().cooling_down(now) {
                            let command = connection.get_state()?.server.set_subscribed(wanted);
                            subscription = Some((flow.borrow_mut().enqueue(command, Operation::Subscribe)?, wanted));
                        }
                        if pending_join.is_some_and(|(_, _, at)| now.duration_since(at) > Duration::from_secs(10)) {
                            if let Some((ticket, _, _)) = pending_join.take() { flow.borrow_mut().cancel(ticket); }
                            let _ = events.try_send(Event::Warning { source: Source::Join, detail: "Channel join timed out. You can try again.".into() });
                        }
                        if now.duration_since(last_usage) >= usage::REFRESH_INTERVAL {
                            if let Ok(stats) = connection.get_network_stats() {
                                let network = traffic.sample(&stats.total_bytes, now);
                                let mut quality = usage::connection_usage(stats, server_usage.as_ref(), last_voice, now);
                                quality.server_silent_seconds = connection.get_server_silence().ok().map(|silence| silence.as_secs());
                                audio.set_loss(quality.packet_loss_out);
                                if quality.unstable() != unstable {
                                    unstable = quality.unstable();
                                    if unstable {
                                        tracing::warn!(target: "flexspeak::connection", session, silent_seconds = quality.server_silent_seconds, "unstable");
                                    } else {
                                        tracing::info!(target: "flexspeak::connection", session, "stable again");
                                    }
                                }
                                let _ = events.try_send(Event::Usage { network, connection: quality });
                            }
                            last_usage = now;
                        }
                        // One request per second at most, shared by ourselves and current-channel peers.
                        if let Some((ticket, _, _, at)) = &mut pending_info && flow.borrow().queued(*ticket) {
                            // Not sent yet, it can't be late: an icon goes first, or the server wants a pause.
                            *at = now;
                        }
                        if pending_info.is_some_and(|(_, _, _, at)| now.duration_since(at) > Duration::from_secs(10)) {
                            let (ticket, id, channel, _) = pending_info.take().unwrap();
                            flow.borrow_mut().cancel(ticket);
                            if id == connection.get_state()?.own_client {
                                server_info_enabled = false;
                                server_usage = None;
                            } else if channel_polls.disable(id, channel) {
                                let _ = events.try_send(Event::ClientUsage { id: id.0, result: Err("Connection details timed out.") });
                            }
                        }
                        if connected && pending_info.is_none()
                            && flow.borrow().optional_ready(Operation::Statistics, now)
                            && now.duration_since(last_info_check) >= usage::REFRESH_INTERVAL {
                            last_info_check = now;
                            let state = connection.get_state()?;
                            let own = state.own_client;
                            let target = if server_info_enabled && now.duration_since(last_server_request) >= usage::SERVER_REFRESH_INTERVAL {
                                Some(own)
                            } else if config.channel_health_visible.load(Ordering::Relaxed) {
                                channel_polls.next_due(now)
                            } else { None };
                            if let Some(id) = target && let Some(client) = state.clients.get(&id) {
                                match flow.borrow_mut().enqueue(client.connection_info().to_packet(), Operation::Statistics) {
                                    Ok(handle) => pending_info = Some((handle, id, channel_polls.channel, now)),
                                    Err(_) if id == own => { server_info_enabled = false; server_usage = None; },
                                    Err(_) => {
                                        channel_polls.disable(id, channel_polls.channel);
                                        let _ = events.try_send(Event::ClientUsage { id: id.0, result: Err("Cannot request connection details.") });
                                    },
                                }
                                if id == own { last_server_request = now; } else { channel_polls.requested(id, now); }
                            }
                        }
                        if last_meter.elapsed() >= Duration::from_millis(100) {
                            meter.send(events, audio.level(), sent, received, audio.buffer_bytes());
                            last_meter = Instant::now();
                        }
                        if connected {
                            streams.tick(&mut connection);
                            flow.borrow_mut().flush(&mut connection, now)?;
                        }
                    }
                },
            }
        }
        Ok(())
    }.await;
    streams.publisher.stop(None, "Disconnected");
    streams.stop(
        &mut connection,
        None,
        streaming::Phase::Stopped,
        streaming::SESSION_ENDED,
    );
    close(&mut connection).await;
    if let Ok(stats) = connection.get_network_stats() {
        traffic.sample(&stats.total_bytes, Instant::now());
    }
    let _ = events.try_send(Event::Usage {
        network: traffic.reset_transport(Instant::now()),
        connection: ConnectionUsage::default(),
    });
    result
}

async fn run_loopback(
    config: Config,
    mut commands: mpsc::Receiver<Command>,
    events: &mpsc::Sender<Event>,
) -> Result<()> {
    let mut audio = AudioEngine::open(
        &config.input,
        &config.output,
        config.playback_volume.clone(),
        config.audio_processing.for_session(true),
        config.transmission,
    )
    .map_err(AudioFailure)?;
    let mut ptt_gate = crate::transmission::PttGate::default();
    let mut opened = hub::Retune {
        input: config.input.clone(),
        output: config.output.clone(),
        processing: config.audio_processing,
        transmission: config.transmission,
    };
    let mut transmission = config.transmission;
    let mut reported_transmission = false;
    let _ = events.try_send(Event::Connected(audio.description.clone()));
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_meter = Instant::now();
    let mut meter = MeterDelivery::default();
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                None | Some(Command::Stop) => break,
                // The test hears itself with the new choices straight away.
                Some(Command::Retune(retune)) => {
                    let same_devices = retune.input == opened.input
                        && retune.output == opened.output
                        && retune.processing == opened.processing;
                    transmission = retune.transmission;
                    if !(same_devices && audio.tune_transmission(transmission)) {
                        // Let the old streams go before the same devices open again.
                        drop(audio);
                        audio = AudioEngine::open(
                            &retune.input,
                            &retune.output,
                            config.playback_volume.clone(),
                            retune.processing.for_session(true),
                            transmission,
                        )
                        .map_err(AudioFailure)?;
                        let _ = events.try_send(Event::Connected(audio.description.clone()));
                    }
                    opened = retune;
                }

                Some(_) => {}
            },
            _ = tick.tick() => {
                if events.is_closed() { break; }
                let capture = ptt_gate.allows(true, config.ptt.load(Ordering::Acquire), Instant::now(), transmission);

                audio.set_capture(capture).map_err(AudioFailure)?;
                audio.tick(true, |_| {}).map_err(AudioFailure)?;
                report_transmission(events, &mut reported_transmission, audio.transmitting());
                if last_meter.elapsed() >= Duration::from_millis(100) {
                    meter.send(events, audio.level(), 0, 0, audio.buffer_bytes());
                    last_meter = Instant::now();
                }
            }
        }
    }
    Ok(())
}

/// Network-only check: never opens audio devices or transmits microphone audio. It has an
/// identity of its own, made up for the run, so the server never sees you twice while your
/// client is connected. `RUST_LOG=tsproto=debug` prints every packet header.
pub fn probe(address: &str) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let identity = new_identity();
            let started = Instant::now();
            let mut connection = Connection::build(address.to_owned())
                .name("Flexspeak Check")
                .identity(identity)
                .input_muted(true)
                .output_muted(true)
                .log_udp_packets(true)
                .connect()?;
            let result = tokio::time::timeout(Duration::from_secs(40), async {
                loop {
                    let event = connection.events().next().await;
                    match event {
                        Some(Ok(StreamItem::BookEvents(_))) => {
                            let state = snapshot(&connection, false)?;
                            let Some(current) = state.current else {
                                continue;
                            };
                            println!("Connected to: {}", state.server);
                            println!("Connected after: {} ms", started.elapsed().as_millis());
                            println!("Visible channels: {}", state.channels.len());
                            println!("Channel: {}", current.name);
                            println!("Probe is muted and deafened. No microphone was opened.");
                            return Ok::<_, anyhow::Error>(());
                        }
                        Some(Ok(_)) => {}
                        Some(Err(error)) => return Err(connection_error(error)),
                        None => bail!("Connection closed before initialization"),
                    }
                }
            })
            .await
            .context("Connection probe timed out")?;
            close(&mut connection).await;
            result
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_reconnect_says_why_in_words() {
        use tsclientlib::{Error, TsError};
        let cause = |error: Error| Cause::of_attempt(&error);
        assert_eq!(
            cause(Error::ConnectTs(TsError::ServerIsBooting)),
            Cause::Restarting
        );
        assert_eq!(
            cause(Error::ConnectTs(TsError::ServerMaxclientsReached)),
            Cause::Full
        );
        assert_eq!(
            cause(Error::ConnectTs(TsError::ClientTooManyClonesConnected)),
            Cause::Refused
        );
        assert_eq!(cause(Error::InitserverTimeout), Cause::NoAnswer);
        assert_eq!(
            cause(Error::Io(std::io::Error::from_raw_os_error(10055))),
            Cause::Network
        );
        // A name that resolved to nothing, as while the internet is down.
        assert_eq!(
            cause(Error::ConnectFailed {
                address: "ts.example.org".into(),
                errors: Vec::new(),
            }),
            Cause::Lookup
        );
        // Each address failed its own way: the last one tried says it.
        assert_eq!(
            cause(Error::ConnectFailed {
                address: "ts.example.org".into(),
                errors: vec![
                    Error::InitserverTimeout,
                    Error::ConnectTs(TsError::ServerIsShuttingDown),
                ],
            }),
            Cause::Restarting
        );
        assert_eq!(
            Cause::of_loss(tsclientlib::TemporaryDisconnectReason::Serverstop),
            Cause::ServerStopped
        );
    }

    #[test]
    fn a_frame_goes_to_whom_it_was_said_to_or_nowhere() {
        use crate::whisper::{Resolved, Target};
        use tsproto_packets::packets::PacketType;
        let person = |id: u16| {
            let uid = id.to_string();
            Some(Arc::new(Target::Person { id, uid }))
        };
        let voice = |to: &Option<Arc<Target>>, data: &[u8]| hub::Voice {
            codec: CodecType::OpusVoice,
            data: data.to_vec(),
            to: to.clone(),
        };
        // Client 9 is on the list but not on the server.
        let resolve = |target: &Target| match target {
            Target::Person { id, .. } if *id != 9 => Resolved::Listed {
                channels: Vec::new(),
                clients: vec![*id],
            },
            _ => Resolved::default(),
        };
        // To whom each packet goes, and how much of your voice is in it.
        let sent = |packets: Vec<OutPacket>| -> Vec<(Option<u8>, usize)> {
            let read = |packet: &OutPacket| {
                let content = packet.content();
                match packet.header().packet_type() {
                    PacketType::Voice => (None, content.len() - 3),
                    _ => (Some(content[6]), content.len() - 7),
                }
            };
            packets.iter().map(read).collect()
        };
        let mut outgoing = Outgoing::default();
        let mut say = |to: &Option<Arc<Target>>, data: &[u8]| {
            sent(outgoing.packets(&voice(to, data), resolve))
        };
        let (mara, away) = (person(3), person(9));
        assert_eq!(say(&None, &[1, 2]), [(None, 2)]);
        // The channel hears that you stopped, and nothing of the whisper.
        assert_eq!(say(&mara, &[1]), [(None, 0), (Some(3), 1)]);
        assert_eq!(say(&mara, &[1]), [(Some(3), 1)]);
        assert_eq!(say(&away, &[1]), [(Some(3), 0)]);
        assert_eq!(say(&away, &[1]), []);
        assert_eq!(say(&away, &[]), []);
        assert_eq!(say(&mara, &[1]), [(Some(3), 1)]);
        assert_eq!(say(&mara, &[]), [(Some(3), 0)]);
        assert_eq!(say(&None, &[]), [], "nothing was under way");
    }

    #[test]
    fn two_whisperers_are_told_once_and_the_last_to_start_is_the_one_to_answer() {
        let mut whisperers = Whisperers::default();
        let start = Instant::now();
        let told = |whisperers: &mut Whisperers, now| {
            let mut told = None;
            whisperers.report(now, |from, last| {
                told = Some((from.into_iter().collect::<Vec<_>>(), last));
                true
            });
            told
        };
        let mut now = start;
        whisperers.packet(1, now);
        assert_eq!(told(&mut whisperers, now), Some((vec![1], Some(1))));
        whisperers.packet(2, now);
        assert_eq!(told(&mut whisperers, now), Some((vec![1, 2], Some(2))));
        // Both go on: packet by packet nothing changes.
        for _ in 0..20 {
            now += Duration::from_millis(20);
            whisperers.packet(1, now);
            whisperers.packet(2, now);
            assert_eq!(told(&mut whisperers, now), None);
        }
        now += Whisperers::HOLD;
        assert_eq!(told(&mut whisperers, now), Some((vec![], Some(2))));
    }

    #[test]
    fn a_number_behind_the_name_is_the_servers_doing() {
        assert!(numbered("Alex1", "Alex"));
        assert!(numbered("Alex12", "Alex"));
        assert!(!numbered("Alex", "Alex"));
        // Another name, given by someone else, is left alone.
        assert!(!numbered("Alexa", "Alex"));
        assert!(!numbered("Sam1", "Alex"));
        assert!(!numbered("", "Alex"));
        assert!(!numbered("Alex 1", "Alex"));
    }

    #[test]
    fn a_server_uid_as_teamspeak_6_writes_it() {
        use base64::prelude::*;
        use sha2::Digest;
        let key = tsclientlib::Identity::create().key().to_pub();
        let uid = uid6(&key);
        assert_eq!(uid.len(), 44);
        assert_eq!(
            BASE64_STANDARD.decode(&uid).unwrap(),
            sha2::Sha256::digest(key.to_ts().as_bytes()).to_vec()
        );
        assert_ne!(uid, key.get_uid(), "not TeamSpeak 3's");
    }

    #[test]
    fn a_refused_join_says_why_in_words() {
        use tsclientlib::TsError;
        let refusal = |error, missing_permission| {
            let error = tsclientlib::CommandError {
                error,
                missing_permission,
            };
            join_refusal(&error, refused(1, &error))
        };
        assert_eq!(
            refusal(TsError::PermissionsClientInsufficient, None),
            "You don't have permission to join this channel."
        );
        assert_eq!(
            refusal(TsError::ChannelMaxclientsReached, None),
            "The channel is full."
        );
    }

    #[test]
    fn a_stats_request_is_done_once_both_questions_are_settled() {
        let mut asked = StatsRequest::default();
        assert!(!asked.complete());
        asked.answer(StatsPart::Connection);
        // The acknowledgement after an answer doesn't take the answer back.
        assert!(!asked.unanswered(StatsPart::Connection));
        asked.mark(StatsPart::Connection);
        assert_eq!(asked.connection, Some(true));
        assert!(!asked.complete());
        assert!(asked.unanswered(StatsPart::Variables));
        asked.mark(StatsPart::Variables);
        assert_eq!(asked.variables, Some(false));
        assert!(asked.complete());
    }

    #[test]
    fn a_client_version_loses_its_build() {
        assert_eq!(
            version_name("6.0.0-beta3 [Build: 1749556733]"),
            "6.0.0-beta3"
        );
        assert_eq!(version_name("3.6.2"), "3.6.2");
        assert_eq!(version_name(" "), "");
    }

    #[test]
    fn flexspeak_names_its_build_in_the_metadata() {
        assert!(own_metadata().starts_with(METADATA_PREFIX));
        assert_eq!(
            flexspeak_version(&own_metadata())
                .as_deref()
                .map(|v| v.starts_with("Flexspeak ")),
            Some(true)
        );
        assert_eq!(
            flexspeak_version("flexspeak/0.1.0+412").as_deref(),
            Some("Flexspeak build 412")
        );
        assert_eq!(
            flexspeak_version("flexspeak/0.1.0").as_deref(),
            Some("Flexspeak 0.1.0")
        );
        assert_eq!(flexspeak_version(""), None);
        assert_eq!(flexspeak_version("some plugin data"), None);
        assert_eq!(flexspeak_version("flexspeak/"), None);
    }

    #[test]
    fn spacer_names_become_dividers_only_at_the_top_level() {
        let spacer = |name: &str, parent| {
            Channel {
                name: name.into(),
                parent,
                ..Channel::default()
            }
            .spacer()
            .map(|spacer| (spacer.align, spacer.text.to_owned()))
        };
        assert_eq!(
            spacer("[cspacer]━━ Games ━━", 0),
            Some((SpacerAlign::Center, "━━ Games ━━".into()))
        );
        assert_eq!(
            spacer("[lspacer0]Text", 0),
            Some((SpacerAlign::Left, "Text".into()))
        );
        assert_eq!(
            spacer("[rspacer]Text", 0),
            Some((SpacerAlign::Right, "Text".into()))
        );
        assert_eq!(
            spacer("[*spacer1]─", 0),
            Some((SpacerAlign::Repeat, "─".into()))
        );
        assert_eq!(
            spacer("[spacer0]", 0),
            Some((SpacerAlign::Left, String::new()))
        );
        assert_eq!(
            spacer("[CSPACER2]Loud", 0),
            Some((SpacerAlign::Center, "Loud".into()))
        );
        // A subchannel keeps its name, as do names that only look a little like one.
        // It is called by its words, and by its whole name when it has none.
        assert_eq!(
            channel_title("[cspacer38] Entrance hall", 0),
            "Entrance hall"
        );
        assert_eq!(
            channel_title("[cspacer38] Entrance hall", 4),
            "[cspacer38] Entrance hall"
        );
        assert_eq!(channel_title("[spacer0]", 0), "[spacer0]");
        assert_eq!(spacer("[cspacer]Games", 4), None);
        assert_eq!(spacer("[clan] Raid", 0), None);
        assert_eq!(spacer("[spacer-x]Text", 0), None);
        assert_eq!(spacer("Lobby", 0), None);
    }

    #[test]
    fn speakers_start_on_voice_and_stop_on_end_packet_or_silence() {
        fn report(
            speakers: &mut Speakers,
            sent: &mut Vec<BTreeSet<u16>>,
            at: Instant,
            delivered: bool,
        ) {
            speakers.report(at, |talking| {
                sent.push(talking);
                delivered
            });
        }
        let now = Instant::now();
        let ms = Duration::from_millis;
        let mut speakers = Speakers::default();
        let mut sent = Vec::new();
        report(&mut speakers, &mut sent, now, true);
        assert!(sent.is_empty(), "nothing changed, nothing to send");
        speakers.packet(2, false, now);
        speakers.packet(3, false, now);
        report(&mut speakers, &mut sent, now, true);
        assert_eq!(sent.pop(), Some(BTreeSet::from([2, 3])));
        report(&mut speakers, &mut sent, now + ms(20), true);
        assert!(sent.is_empty(), "an unchanged set is not resent");
        speakers.packet(2, true, now + ms(40));
        // A full queue keeps the change pending until it is delivered.
        report(&mut speakers, &mut sent, now + ms(40), false);
        report(&mut speakers, &mut sent, now + ms(50), true);
        assert_eq!(sent, [BTreeSet::from([3]), BTreeSet::from([3])]);
        sent.clear();
        report(&mut speakers, &mut sent, now + Speakers::HOLD, true);
        assert_eq!(sent.pop(), Some(BTreeSet::new()), "silence ends speech");
    }

    #[test]
    fn leaving_tells_kicks_and_bans_from_going_out_of_view() {
        use ActivityKind::*;
        assert_eq!(leaving(Some(Reason::KickServer)), Some(KickedFromServer));
        assert_eq!(leaving(Some(Reason::KickServerBan)), Some(Banned));
        assert_eq!(leaving(Some(Reason::LostConnection)), Some(LostConnection));
        assert_eq!(leaving(Some(Reason::Clientdisconnect)), Some(Disconnected));
        assert_eq!(
            leaving(Some(Reason::Subscription)),
            None,
            "only out of view"
        );
        assert_eq!(leaving(Some(Reason::Moved)), Some(MovedAway));
        assert_eq!(
            leaving(Some(Reason::None)),
            Some(SwitchedAway),
            "still on the server"
        );
        assert_eq!(arriving(Some(Reason::None), false), Some(Connected));
        assert_eq!(
            arriving(Some(Reason::None), true),
            Some(Switched),
            "from a channel out of view"
        );
        assert_eq!(arriving(Some(Reason::Moved), true), Some(Moved));
        assert_eq!(
            arriving(Some(Reason::KickChannel), true),
            Some(KickedFromChannel)
        );
        assert_eq!(
            arriving(Some(Reason::Subscription), true),
            None,
            "only came into view"
        );
    }

    #[test]
    fn transmit_status_retries_a_full_ui_queue_and_does_not_need_meter_sampling() {
        let (events, mut receiver) = mpsc::channel(1);
        events.try_send(Event::Status("busy".into())).unwrap();
        let mut reported = false;
        report_transmission(&events, &mut reported, true);
        assert!(!reported);
        receiver.try_recv().unwrap();
        report_transmission(&events, &mut reported, true);
        assert!(matches!(receiver.try_recv(), Ok(Event::Transmitting(true))));
        report_transmission(&events, &mut reported, true);
        assert!(receiver.try_recv().is_err());
        report_transmission(&events, &mut reported, false);
        assert!(matches!(
            receiver.try_recv(),
            Ok(Event::Transmitting(false))
        ));
    }

    #[test]
    fn channel_health_polling_rotates_fairly_and_stops_retrying_denied_peers() {
        let now = Instant::now();
        let mut polls = ChannelPolls::default();
        polls.sync(
            Some(ChannelId(1)),
            [ClientId(2), ClientId(3), ClientId(4)].into_iter(),
        );
        for (second, id) in [(0, 2), (1, 3), (2, 4)] {
            let at = now + Duration::from_secs(second);
            assert_eq!(polls.next_due(at), Some(ClientId(id)));
            polls.requested(ClientId(id), at);
        }
        assert_eq!(polls.next_due(now + Duration::from_secs(4)), None);
        assert_eq!(
            polls.next_due(now + Duration::from_secs(5)),
            Some(ClientId(2))
        );
        assert!(!polls.disable(ClientId(2), Some(ChannelId(9))));
        assert!(polls.disable(ClientId(2), Some(ChannelId(1))));
        assert_eq!(
            polls.next_due(now + Duration::from_secs(6)),
            Some(ClientId(3))
        );
        // A departed client is removed; a new channel resets denials and schedules fresh samples.
        polls.sync(Some(ChannelId(1)), [ClientId(2), ClientId(4)].into_iter());
        assert_eq!(
            polls.next_due(now + Duration::from_secs(20)),
            Some(ClientId(4))
        );
        polls.sync(Some(ChannelId(2)), [ClientId(2), ClientId(5)].into_iter());
        assert_eq!(
            polls.next_due(now + Duration::from_secs(20)),
            Some(ClientId(2))
        );
        assert!(!polls.disable(ClientId(2), Some(ChannelId(1))));
        polls.sync(None, std::iter::empty());
        assert!(polls.peers.is_empty());
        assert_eq!(polls.next_due(now), None);
    }

    #[tokio::test]
    #[ignore = "Explicit network-only QA; set NATIVE_VOICE_TEST_SERVER"]
    async fn server_tree_probe_stays_muted_in_lobby() -> Result<()> {
        let address = std::env::var("NATIVE_VOICE_TEST_SERVER")?;
        let mut connection = Connection::build(address)
            .name("Flexspeak Tree Check")
            .identity(Identity::create())
            .channel_id(ChannelId(1))
            .input_muted(true)
            .output_muted(true)
            .connect()?;
        let result = tokio::time::timeout(Duration::from_secs(20), async {
            let mut flow = Flow::default();
            let mut pending = HashSet::new();
            let mut initialized = false;
            let mut tick = tokio::time::interval(Duration::from_millis(25));
            loop {
                let event = {
                    let mut stream = connection.events();
                    tokio::select! {
                        event = stream.next() => Some(event),
                        _ = tick.tick() => None,
                    }
                };
                let Some(event) = event else {
                    flow.flush(&mut connection, Instant::now())?;
                    continue;
                };
                match event {
                    Some(Ok(StreamItem::BookEvents(_))) if !initialized => {
                        let state = connection.get_state()?;
                        if let Some(own) = state.clients.get(&state.own_client) {
                            assert_eq!(own.channel, ChannelId(1));
                            pending.insert(
                                flow.enqueue(
                                    state
                                        .client_update()
                                        .set_input_muted(true)
                                        .set_output_muted(true)
                                        .to_packet(),
                                    Operation::Controls,
                                )?,
                            );
                            pending.insert(flow.enqueue(
                                state.server.set_subscribed(true),
                                Operation::Subscribe,
                            )?);
                            pending.insert(flow.enqueue(
                                own.connection_info().to_packet(),
                                Operation::Statistics,
                            )?);
                            initialized = true;
                        }
                    }
                    Some(Ok(StreamItem::MessageResult(handle, result))) => {
                        if let Some(reply) = flow.result(handle, result, Instant::now()) {
                            reply.result?;
                            assert!(pending.remove(&reply.ticket));
                            println!("Paced acknowledgement: {}", reply.operation.label());
                            if pending.is_empty() {
                                let server = &connection.get_state()?.server;
                                println!(
                                    "Server version: {} · platform: {} · protocol: {}",
                                    server.version, server.platform, server.protocol_version
                                );
                                return snapshot(&connection, false);
                            }
                        }
                    }
                    Some(Err(error)) => return Err(error.into()),
                    None => bail!("Disconnected before receiving paced command acknowledgements"),
                    _ => {}
                }
            }
        })
        .await
        .context("Server tree probe timed out")
        .and_then(|result| result);
        close(&mut connection).await;
        let state = result?;
        assert_eq!(state.current.as_ref().map(|channel| channel.id), Some(1));
        let own = state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| member.is_self)
            .context("Own client missing")?;
        assert!(own.mic_muted && own.sound_muted);
        // Flexspeak never switches its own microphone off, so the server mustn't say it has.
        assert!(!own.mic_deactivated);
        println!(
            "Tree probe: {} channels, {} visible clients, {} subscribed channels; join hints: {} allowed / {} denied / {} unavailable. Muted/deafened in Lobby; no audio devices opened.",
            state.channels.len(),
            state
                .channels
                .iter()
                .map(|channel| channel.members.len())
                .sum::<usize>(),
            state
                .channels
                .iter()
                .filter(|channel| channel.members_visible)
                .count(),
            state
                .channels
                .iter()
                .filter(|channel| channel.join_access == JoinAccess::Allowed)
                .count(),
            state
                .channels
                .iter()
                .filter(|channel| channel.join_access == JoinAccess::Denied)
                .count(),
            state
                .channels
                .iter()
                .filter(|channel| channel.join_access == JoinAccess::Unknown)
                .count()
        );
        Ok(())
    }

    /// Drives every connection for a while. Returns how much of `from`'s voice each one got, as
    /// their channel's and whispered.
    async fn heard_by(
        connections: &mut [Connection],
        from: u16,
        time: Duration,
    ) -> Result<Vec<(usize, usize)>> {
        let listening = connections.iter_mut().map(|connection| async move {
            let mut heard = (0, 0);
            let until = tokio::time::Instant::now() + time;
            loop {
                let mut events = connection.events();
                let Ok(event) = tokio::time::timeout_at(until, events.next()).await else {
                    return Ok(heard);
                };
                let event = event.context("Disconnected")??;
                let StreamItem::Audio(packet) = event else {
                    continue;
                };
                match packet.data().data() {
                    AudioData::S2C {
                        from: who, data, ..
                    } if *who == from => {
                        heard.0 += usize::from(!data.is_empty());
                    }
                    AudioData::S2CWhisper {
                        from: who, data, ..
                    } if *who == from => {
                        heard.1 += usize::from(!data.is_empty());
                    }
                    _ => {}
                }
            }
        });
        futures::future::join_all(listening)
            .await
            .into_iter()
            .collect()
    }

    /// Needs the channels Lobby > Raid night and AFK, and makes no sound anywhere.
    #[tokio::test]
    #[ignore = "Explicit network-only QA; set NATIVE_VOICE_TEST_SERVER to a server of your own"]
    async fn a_server_brings_whispers_to_whom_the_app_says_and_to_nobody_else() -> Result<()> {
        use crate::whisper::{self, Entry, Group, GroupKind, List, Resolved, Scope, Target, Whom};
        /// What it is, who speaks, to whom, and who gets it unless the app has to say.
        type Case = (String, usize, Option<Target>, Option<Vec<usize>>);
        let address = std::env::var("NATIVE_VOICE_TEST_SERVER")?;
        // One after another, slowly: a server bans an address that connects too often.
        let settle = Duration::from_secs(6);
        let mut connections = Vec::new();
        let mut rooms = Vec::new();
        // You and a neighbour in the lobby, two in the raid below it, and one who is away.
        for (name, room) in [
            ("You", 0),
            ("Neighbour", 0),
            ("Mara", 1),
            ("Theo", 1),
            ("Away", 2),
        ] {
            let mut build = Connection::build(address.clone())
                .name(format!("Whisper {name}"))
                .identity(Identity::create());
            if let Some(room) = rooms.get(room) {
                build = build.channel_id(ChannelId(*room));
            }
            connections.push(build.connect()?);
            heard_by(&mut connections, 0, settle).await?;
            if rooms.is_empty() {
                let channels = &connections[0].get_state()?.channels;
                for name in ["Lobby", "Raid night", "AFK"] {
                    let channel = channels.values().find(|channel| channel.name == name);
                    rooms.push(channel.with_context(|| format!("no {name}"))?.id.0);
                }
                let state = connections[0].get_state()?;
                state
                    .server
                    .set_subscribed(true)
                    .send(&mut connections[0])?;
            }
        }
        for connection in &mut connections {
            let subscribe = connection.get_state()?.server.set_subscribed(true);
            subscribe.send(connection)?;
        }
        heard_by(&mut connections, 0, settle).await?;

        let ids: Vec<u16> = connections
            .iter()
            .map(|connection| Ok(connection.get_state()?.own_client.0))
            .collect::<Result<_>>()?;
        let uid = |connections: &[Connection], who: usize| -> Result<String> {
            let state = connections[0].get_state()?;
            let client = state.clients.get(&ClientId(ids[who])).context("not seen")?;
            Ok(uid_key(&client.uid.as_ref().context("no identity")?.0))
        };
        let listed = |entries: Vec<Entry>| {
            Target::List(List {
                to: Whom::Listed(entries),
                ..List::new("live".into(), "Live".into())
            })
        };
        let channel = |path: &str, subchannels| Entry::Channel {
            path: path.into(),
            subchannels,
        };
        let mara = uid(&connections, 2)?;
        let mut cases: Vec<Case> = vec![
            ("your channel".into(), 0, None, Some(vec![1])),
            (
                "one person".into(),
                0,
                Some(Target::Person {
                    id: ids[2],
                    uid: mara.clone(),
                }),
                Some(vec![2]),
            ),
            (
                "a person and a channel".into(),
                0,
                Some(listed(vec![
                    Entry::Client {
                        uid: mara,
                        name: String::new(),
                    },
                    channel("AFK", false),
                ])),
                Some(vec![2, 4]),
            ),
            (
                "a channel and those below".into(),
                4,
                Some(listed(vec![channel("Lobby", true)])),
                Some(vec![0, 1, 2, 3]),
            ),
            (
                "nobody".into(),
                0,
                Some(listed(vec![channel("Gone", false)])),
                Some(vec![]),
            ),
        ];
        for sender in [0, 2] {
            for scope in Scope::ALL {
                let group = Group {
                    kind: GroupKind::Everyone,
                    id: 0,
                    scope,
                };
                let target = Target::List(List {
                    to: Whom::Group(group),
                    ..List::new("live".into(), "Live".into())
                });
                cases.push((format!("everyone, {scope:?}"), sender, Some(target), None));
            }
        }
        let mut wrong = Vec::new();
        for (name, sender, target, expected) in cases {
            let mut outgoing = Outgoing::default();
            let state = connections[sender].get_state()?;
            // What the app's window says about who hears it.
            let expected = expected.unwrap_or_else(|| {
                let (channels, clients) = whisper_nodes(state);
                let own = state.own_client.0;
                let to = whisper::resolve(target.as_ref().unwrap(), &channels, &clients, own);
                let hearers = whisper::hearers(&to, &channels, &clients, own).unwrap();
                (0..ids.len())
                    .filter(|who| hearers.contains(&ids[*who]))
                    .collect()
            });
            let to = target.map(Arc::new);
            let mut packets = Vec::new();
            for data in [&[1u8, 2, 3][..]; 5].into_iter().chain([&[][..]]) {
                let voice = hub::Voice {
                    codec: CodecType::OpusVoice,
                    data: data.to_vec(),
                    to: to.clone(),
                };
                packets.extend(outgoing.packets(&voice, |target| resolve_whisper(state, target)));
            }
            for packet in packets {
                connections[sender].send_audio(packet)?;
            }
            let heard = heard_by(&mut connections, ids[sender], Duration::from_millis(600)).await?;
            let whispered = to.is_some();
            let got: Vec<usize> = (0..ids.len()).filter(|who| heard[*who] != (0, 0)).collect();
            let as_said = heard.iter().all(|(voice, whisper)| {
                if whispered {
                    *voice == 0
                } else {
                    *whisper == 0
                }
            });
            println!("from {sender}, {name}: heard by {got:?}, expected {expected:?}");
            if got != expected || !as_said {
                wrong.push(name);
            }
        }
        // The longest one the app sends: only channels, the last of them real. TeamSpeak 6 took
        // 100 as well (6.0.0-beta14), so the limit is TeamSpeak 3's.
        let mut channels: Vec<u64> = (1..whisper::MOST_TARGETS as u64)
            .map(|n| 5000 + n)
            .collect();
        channels.push(rooms[1]);
        let to = Resolved::Listed {
            channels,
            clients: Vec::new(),
        };
        connections[0].send_audio(whisper::voice_packet(
            Some(&to),
            CodecType::OpusVoice,
            &[7; 160],
        ))?;
        let heard = heard_by(&mut connections, ids[0], Duration::from_millis(600)).await?;
        if heard[2].1 != 1 {
            wrong.push("the longest".into());
        }
        for connection in &mut connections {
            close(connection).await;
        }
        assert!(wrong.is_empty(), "{wrong:?}");
        Ok(())
    }

    #[test]
    fn tree_preserves_parent_hierarchy_and_linked_sibling_order() {
        let channels = [
            (3, 0, 7),
            (2, 10, 8),
            (4, 2, 0),
            (7, 0, 10),
            (8, 10, 0),
            (10, 0, 0),
        ]
        .into_iter()
        .map(|(id, parent, order)| Channel {
            id,
            parent,
            order,
            ..Channel::default()
        })
        .collect();
        let ordered = order_channels(channels);
        assert_eq!(
            ordered
                .iter()
                .map(|channel| (channel.id, channel.depth))
                .collect::<Vec<_>>(),
            [(10, 0), (8, 1), (2, 1), (4, 2), (7, 0), (3, 0)]
        );
    }

    #[test]
    fn tree_keeps_orphans_and_cycles_once_without_recursing() {
        let channels = [(1, 2, 2), (2, 1, 1), (3, 999, 777), (4, 0, 4)]
            .into_iter()
            .map(|(id, parent, order)| Channel {
                id,
                parent,
                order,
                ..Channel::default()
            })
            .collect();
        let ordered = order_channels(channels);
        let mut ids: Vec<_> = ordered.iter().map(|channel| channel.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 3, 4]);
    }

    #[test]
    fn voices_are_evened_out_unless_switched_off_or_a_music_bot() {
        use CodecType::{OpusMusic, OpusVoice};
        let voice_channel = Some(Codec::OpusVoice);
        assert!(evened_out(true, true, OpusVoice, voice_channel));
        assert!(!evened_out(false, true, OpusVoice, voice_channel), "off");
        assert!(
            !evened_out(true, false, OpusVoice, voice_channel),
            "not them"
        );
        // A bot sends music into a voice channel; a person never does.
        assert!(!evened_out(true, true, OpusMusic, voice_channel));
        assert!(!evened_out(true, true, OpusMusic, None));
        assert!(music_bot(OpusMusic, voice_channel) && !music_bot(OpusVoice, voice_channel));
        assert!(!music_bot(OpusMusic, Some(Codec::OpusMusic)));
        // Taken for one on the way out of a music channel, a person is none a packet later.
        assert!(still_music_bot(false, false, OpusMusic, || true));
        assert!(still_music_bot(true, false, OpusMusic, || false));
        assert!(still_music_bot(true, true, OpusVoice, || false));
        assert!(!still_music_bot(true, false, OpusVoice, || true));
        assert!(!still_music_bot(false, true, OpusMusic, || true));
        // In a music channel everyone sends the music codec.
        assert!(evened_out(true, true, OpusMusic, Some(Codec::OpusMusic)));
    }

    #[test]
    fn join_access_requires_a_positive_server_hint_and_supported_codec() {
        let mut channel: tsclientlib::data::Channel = serde_json::from_value(serde_json::json!({
            "id": 1, "parent": 0, "name": "Lobby", "order": 0, "codec": "OpusVoice",
            "channel_type": "Permanent", "forced_silence": false, "subscribed": true
        }))
        .unwrap();
        assert_eq!(channel_join_access(&channel), JoinAccess::Unknown);
        channel.permission_hints = Some(ChannelPermissionHint::SUBSCRIBE);
        assert_eq!(channel_join_access(&channel), JoinAccess::Denied);
        channel.permission_hints = Some(ChannelPermissionHint::JOIN);
        assert_eq!(channel_join_access(&channel), JoinAccess::Allowed);
        channel.codec = Codec::SpeexNarrowband;
        assert_eq!(channel_join_access(&channel), JoinAccess::UnsupportedCodec);
    }

    #[tokio::test]
    async fn cancelling_an_unconnected_session_does_not_drive_the_handshake() -> Result<()> {
        let address: std::net::SocketAddr = "127.0.0.1:0".parse()?;
        let mut connection = Connection::build(address)
            .identity(Identity::create())
            .connect()?;
        tokio::time::timeout(Duration::from_millis(50), close(&mut connection)).await?;
        Ok(())
    }

    /// What a build before the fix wrote for a private key starting with a zero byte
    /// (00 a1 a2 ... bf), and that key's public half. Made outside this code, with
    /// plain P-256 arithmetic and DER, so it does not depend on what it tests.
    const BROKEN_IDENTITY: &str = "41VMG4DAgeAAgEgAiBGcYBL7WNUI2ncYyoBOnJFCYa2Rd3FemxQ7gzdMiAe3gIhAJoOjdLQpGfvPBG0eJvjnMM7FTlAi1Ee8PGU29INDrGqAiAAoaKjpKWmp6ipqqusra6vsLGys7S1tre4ubq7vL2+vw==";
    const BROKEN_IDENTITY_PUBLIC_KEY: &str = "MEwDAgcAAgEgAiBGcYBL7WNUI2ncYyoBOnJFCYa2Rd3FemxQ7gzdMiAe3gIhAJoOjdLQpGfvPBG0eJvjnMM7FTlAi1Ee8PGU29INDrGq";

    fn public_key(identity: &Identity) -> String {
        identity.key().to_pub().to_ts()
    }

    #[test]
    fn identity_roundtrip_keeps_the_same_public_identity() -> Result<()> {
        // A plain `Identity::create()` cannot be loaded back about once in 256 times.
        let identity = new_identity();
        let restored = parse_identity(&encode_identity(&identity))?;
        assert_eq!(public_key(&identity), public_key(&restored));
        assert_eq!(identity.counter(), restored.counter());
        Ok(())
    }

    #[test]
    fn a_key_with_leading_zero_bytes_saves_and_loads_as_the_same_identity() -> Result<()> {
        // One and two zero bytes, and a second byte whose high bit makes DER add a sign
        // byte, so the saved integer is 32 bytes long and still one short once read.
        for start in [&[0, 0x12][..], &[0, 0, 0x34], &[0, 0x80]] {
            let mut scalar = [0x5a; 32];
            scalar[..start.len()].copy_from_slice(start);
            let identity = Identity::new(EccKeyPrivP256::from_short(&scalar)?, 7);
            let encoded = encode_identity(&identity);
            for restored in [
                recover_identity(&encoded).context("not recovered")?,
                parse_identity(&format!("{encoded}\n"))?,
            ] {
                assert_eq!(&restored.key().to_short()[..], scalar);
                assert_eq!(public_key(&restored), public_key(&identity));
                assert_eq!(restored.counter(), 7);
            }
        }
        Ok(())
    }

    #[test]
    fn an_identity_file_written_before_the_fix_is_recovered() -> Result<()> {
        // If tsclientlib ever loads this itself, `recover_identity` has done its job.
        assert!(Identity::new_from_ts_str(BROKEN_IDENTITY).is_err());
        let restored = parse_identity(BROKEN_IDENTITY)?;
        assert_eq!(public_key(&restored), BROKEN_IDENTITY_PUBLIC_KEY);
        assert_eq!(restored.counter(), 41);
        Ok(())
    }

    #[test]
    fn recovery_reads_the_short_ts3audiobot_form() -> Result<()> {
        use base64::prelude::*;
        // SEQUENCE { BIT STRING (2 bits) 0b11, INTEGER 32, INTEGER 31-byte private key }
        let mut der = vec![0x30, 40, 0x03, 2, 6, 0xc0, 0x02, 1, 32, 0x02, 31];
        der.extend([0x5a; 31]);
        let restored = recover_identity(&format!("3V{}", BASE64_STANDARD.encode(der)))
            .context("not recovered")?;
        let mut scalar = [0x5a; 32];
        scalar[0] = 0;
        assert_eq!(&restored.key().to_short()[..], scalar);
        assert_eq!(restored.counter(), 3);
        Ok(())
    }

    #[test]
    fn a_damaged_identity_is_rejected_rather_than_read_as_another_key() -> Result<()> {
        use base64::prelude::*;
        let (counter, key) = BROKEN_IDENTITY.split_once('V').unwrap();
        let der = BASE64_STANDARD.decode(key)?;
        // A changed private key no longer belongs to the saved public key.
        let mut changed = der.clone();
        *changed.last_mut().unwrap() ^= 1;
        for damaged in [&changed[..], &der[..der.len() - 1], &der[..2], &[]] {
            let saved = format!("{counter}V{}", BASE64_STANDARD.encode(damaged));
            assert!(recover_identity(&saved).is_none());
            assert!(parse_identity(&saved).is_err());
        }
        assert!(parse_identity(key).is_err());
        assert!(parse_identity("").is_err());
        Ok(())
    }
}

// Cache only delivered samples: a full channel must not swallow a final zero.
#[derive(Default)]
struct MeterDelivery(Option<(f32, u64, u64, usize)>);
impl MeterDelivery {
    fn send(
        &mut self,
        events: &tokio::sync::mpsc::Sender<Event>,
        level: f32,
        sent: u64,
        received: u64,
        audio_buffer_bytes: usize,
    ) {
        let sample = (level, sent, received, audio_buffer_bytes);
        if self.0 != Some(sample)
            && events
                .try_send(Event::Meter {
                    level,
                    sent,
                    received,
                    audio_buffer_bytes,
                })
                .is_ok()
        {
            self.0 = Some(sample);
        }
    }
}
#[cfg(test)]
mod meter_delivery_tests {
    use super::*;
    #[test]
    fn unchanged_samples_are_skipped_and_final_zero_is_retried() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let mut meter = MeterDelivery::default();
        meter.send(&tx, 1.0, 0, 0, 0);
        meter.send(&tx, 0.0, 0, 0, 0);
        assert!(matches!(rx.try_recv(), Ok(Event::Meter { level: 1.0, .. })));
        meter.send(&tx, 0.0, 0, 0, 0);
        assert!(matches!(rx.try_recv(), Ok(Event::Meter { level: 0.0, .. })));
        meter.send(&tx, 0.0, 0, 0, 0);
        assert!(rx.try_recv().is_err());
    }
}
