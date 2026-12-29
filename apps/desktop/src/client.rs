//! One server's connection as the app sees it: what the app asks for ([`Command`]), what comes
//! back ([`Event`]), and starting the thread that does the work (`connection`).

#[path = "client/activity.rs"]
mod activity;
#[path = "client/connection.rs"]
mod connection;
#[path = "client/identity.rs"]
mod identity;
#[path = "client/member_stats.rs"]
mod member_stats;
#[path = "client/refusal.rs"]
mod refusal;
#[path = "client/requests.rs"]
mod requests;
#[path = "client/tree.rs"]
mod tree;
#[path = "client/voices.rs"]
mod voices;

use crate::alerts::Source;
use crate::audio::{DeviceChoice, PlaybackVolume};
use crate::command_flow::AudioState;
use crate::hub::{self, AudioHub, SessionId};
use crate::streaming;
use crate::usage::{ConnectionUsage, NetworkUsage, ServerUsage};
use anyhow::Result;
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tsclientlib::Identity;

pub use activity::{Activity, ActivityKind, By, Cause};
pub use connection::probe;
use connection::{run_connection, run_loopback};
pub use identity::{NewIdentity, identity_path};
pub(crate) use identity::{encode_identity, load_identity, recover_identity};
pub use member_stats::MemberStats;
pub use refusal::{IDENTITY_ELSEWHERE, Refusal};
use requests::MAY_NOT_JOIN;
pub use requests::{
    GONE, NO_ANSWER, NO_CHANNEL, NO_CODEC, TOO_MANY, denied, log_refusal, refusal, sentence,
};
pub use tree::{Channel, Description, Group, Snapshot, Spacer, SpacerAlign};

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
    /// Settings > Appearance > Hide system clients: server query logins (`serveradmin`, bots run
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
    /// The devices chosen in Settings; `None` for the system's default.
    pub input: Option<DeviceChoice>,
    pub output: Option<DeviceChoice>,
}

#[derive(Debug)]
pub enum Command {
    Stop,
    Mute(bool),
    Deafen(bool),
    /// You want to go by this name here from now on. [`Event::NameRefused`] says if you can't.
    Rename(String),
    /// You are away, with a message that may be empty, or back.
    Away(Option<String>),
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
    /// Pokes these clients with a message. Each poke the server takes comes back as
    /// [`Event::PokeSent`].
    Poke(Vec<u16>, String),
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
    /// Asks for a channel's description, which comes as [`Event::ChannelDescription`], and again
    /// each time it is changed until another channel's is asked for.
    ChannelDescription(u64),
    /// Drops the connection and connects again now, instead of waiting for it to time out.
    Reconnect,
    /// Be somebody else there from now on, which takes a new connection.
    Identity(NewIdentity),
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
    /// It turned you away because it is full, and nobody has left since
    /// ([`FullChannels`](tree::FullChannels)).
    Full,
}

impl JoinAccess {
    pub fn can_request(self) -> bool {
        self.refusal().is_none()
    }

    /// Why a channel can't be joined, for its tooltip and for whoever tries all the same.
    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Self::Allowed | Self::Unknown => None,
            Self::Denied => Some(MAY_NOT_JOIN),
            Self::UnsupportedCodec => {
                Some("This channel uses an audio codec Flexspeak doesn't support")
            }
            Self::Full => Some("It's full"),
        }
    }

    /// Whether you may go in while there is room.
    pub fn open_to_you(self) -> bool {
        self.can_request() || self == Self::Full
    }
}

/// Text somebody typed, on its way to the window. Its debug form, which is what the log gets of
/// an event, tells only how long it is.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Typed(pub String);

impl Typed {
    /// As one line of at most `limit` characters.
    fn line(text: &str, limit: usize) -> Self {
        let words: Vec<_> = text.split_whitespace().collect();
        Self(clean(&words.join(" "), limit).trim_end().to_owned())
    }
}

impl std::fmt::Debug for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} characters", self.0.chars().count())
    }
}

impl std::ops::Deref for Typed {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

/// The start of a text without line breaks and other control characters.
fn clean(text: &str, limit: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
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
    /// Their message while they are away, which can be empty; `None` while they are there.
    pub away: Option<Typed>,
    /// Whether the server says you may poke and move this client; `None` when it hasn't said.
    pub can_poke: Option<bool>,
    pub can_move: Option<bool>,
    pub can_kick_channel: Option<bool>,
    pub can_kick_server: Option<bool>,
    pub can_ban: Option<bool>,
    /// Sorted server group ids.
    pub server_groups: Vec<u64>,
    pub channel_group: u64,
    /// What they have where they are. TeamSpeak lists the people in a channel by it.
    pub talk_power: i32,
    /// A server query login rather than a person: `serveradmin`, or a bot on the query port.
    pub system: bool,
}

/// What the status says when the connection dropped and is being re-established.
pub const CONNECTION_LOST: &str = "Connection lost. Reconnecting…";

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
    /// A channel's description, or what became of asking for it.
    ChannelDescription {
        channel: u64,
        description: Description,
    },
    /// You can't have the name you chose ([`Command::Rename`]), as somebody there goes by it if
    /// it's `taken`, so you are `still` called what you were.
    NameRefused {
        wanted: String,
        still: String,
        taken: bool,
    },
    Warning {
        source: Source,
        detail: String,
    },
    Recovered(Source),
    /// The devices every server shares, once connected and whenever that changes.
    Devices(hub::Devices),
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
    /// The server took a poke of yours, one for each person it went to.
    PokeSent {
        /// What your private conversation with them is filed under (`chat_key`).
        key: String,
        name: String,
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
    /// What you asked for worked, for everybody it was for.
    Done(Source),
    /// The server was asked for its groups and keeps at least one of the lists to itself.
    GroupsHidden,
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
                // A sentence of ours in front gives its full stop up to the colon.
                (source, format!("{error:#}").replace(".: ", ": "))
            })));
        })
        .inspect_err(|_| {
            RUNNING.fetch_sub(1, Ordering::AcqRel);
        })?;
    Ok((commands, output))
}

/// Joins the shared audio devices, which open with what is chosen in Settings.
fn attach(config: &Config, loopback: bool) -> Result<hub::Link> {
    let open = hub::Open {
        input: config.input.clone(),
        output: config.output.clone(),
        volume: config.playback_volume.clone(),
        processing: config.audio_processing.for_session(loopback),
        transmission: config.transmission,
        ptt: config.ptt.clone(),
        whisper: config.whisper.clone(),
        surfaces: config.video_surfaces.clone(),
        loopback,
    };
    Ok(config.hub.attach(config.id, open).map_err(AudioFailure)?)
}

fn report_transmission(events: &mpsc::Sender<Event>, reported: &mut bool, transmitting: bool) {
    if *reported != transmitting && events.try_send(Event::Transmitting(transmitting)).is_ok() {
        *reported = transmitting;
    }
}

#[cfg(test)]
#[path = "client/book_tests.rs"]
mod book_tests;

#[cfg(test)]
#[path = "client/tests.rs"]
mod tests;
