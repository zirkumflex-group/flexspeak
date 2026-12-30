//! Streams on a server: watching other people's and sharing your own.

mod adapters;
#[cfg(target_os = "ios")]
pub mod broadcast;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod camera;
pub mod draw;
pub mod duck;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod games;
pub mod health;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
mod pace;
mod playout;
#[cfg(target_os = "windows")]
mod process_audio;
mod protocol;
mod publish_media;
pub mod publishing;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
mod room;
mod rtc;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
mod sdp;
mod session;
mod signals;
mod surface;
mod sync;
mod view;
#[cfg(target_os = "windows")]
mod wgc;

#[cfg(target_os = "windows")]
pub use games::window_state;
pub use publish_media::Live as LiveShare;
#[cfg(target_os = "windows")]
pub use publish_media::monitor;
pub use publish_media::quick_sources as quick_share_sources;
#[cfg(target_os = "macos")]
pub use publish_media::request_system_audio_access;
pub use publish_media::sources as share_sources;
pub use publish_media::still as share_still;
pub(crate) use rtc::Output as MediaEvent;
pub use session::{SESSION_ENDED, Session, ended_as_expected, publisher_said_no};
pub use surface::{Image, Surface, Surfaces};
pub(crate) use surface::{PlaneData, Planes, moving_picture};
pub use view::{Arrangement, SLOTS, Strip, View, Watching};

pub const AVAILABLE: bool = cfg!(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "ios"
));

pub const MAX_SDP_BYTES: usize = 64 * 1024;

pub const MAX_CANDIDATES: usize = 256;

/// The handle of a share you stopped.
#[cfg(test)]
pub fn stopped_share() -> publish_media::Stop {
    let stop = ended_share();
    stop.stop();
    stop
}

/// The handle of a share whose capture is over, as the window has it by the time it hears that
/// the share ended.
#[cfg(test)]
pub fn ended_share() -> publish_media::Stop {
    let (worker, ..) = publish_media::test_worker();
    worker.stop.clone()
}

/// What a window you shared is up to, for sharing it again after an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum WindowState {
    Closed,
    /// Open, but minimized or on another desktop, so it can't be captured.
    Hidden,
    Shown,
}

/// Elsewhere no screen is shared again: a Mac's main one is whichever is the main one then.
#[cfg(not(target_os = "windows"))]
#[cfg_attr(target_os = "ios", allow(dead_code))]
pub fn monitor(_: u64) -> Option<String> {
    None
}

/// Only Windows can say cheaply; elsewhere the list of sources has to.
#[cfg(not(target_os = "windows"))]
#[cfg_attr(target_os = "ios", allow(dead_code))]
pub fn window_state(_: u64) -> WindowState {
    WindowState::Shown
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamInfo {
    pub id: String,
    pub publisher: u16,
    pub name: String,
    pub viewers: u32,
    pub has_audio: bool,
    pub server_relayed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Requesting,
    Negotiating,
    Receiving,
    Stopped,
    Failed,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Requesting => "Waiting to be let in",
            Self::Negotiating => "Connecting video",
            Self::Receiving => "Receiving video",
            Self::Stopped => "Not watching",
            Self::Failed => "Stream unavailable",
        }
    }
    pub fn active(self) -> bool {
        matches!(self, Self::Requesting | Self::Negotiating | Self::Receiving)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub publisher_version: String,
    pub codec: String,
    pub codec_parameters: String,
    pub decoder: String,
    pub ice_path: String,
    pub packets: u64,
    pub bytes: u64,
    pub decoded_frames: u64,
    /// The pictures the window painted since the watch began, for the log: far fewer than
    /// `decoded_frames` on a stream in view means frames arrive but never reach the screen.
    pub shown_frames: u64,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    /// Whether the picture is in trouble, from its own counters (see [`health`]).
    pub media: health::Media,
    /// Whether stream audio arrives, so its volume control shows even when the share was
    /// announced without audio and turned it on later.
    pub audio: bool,
    /// Nobody has seen the picture for a while, so its frames aren't decoded. They count as
    /// dropped below, and as one freeze once it is seen again.
    pub resting: bool,
    /// How the video arrives, as running totals since the watch began, for the log.
    pub receive: Receive,
    /// How the sound arrives and is played, for the log.
    pub sound: Sound,
}

/// A watched stream's video on the way in: what went missing and what was done about it.
/// Totals since the watch began, except `buffer_ms`, `jitter_ms` and `rtt_ms`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Receive {
    /// Packets lost on the way.
    pub lost: i64,
    /// Lost packets asked for again (NACK), and the packets on the resend stream: those
    /// answers, and the bandwidth probes sent there too.
    pub nacks: u32,
    pub retransmitted: u64,
    /// Keyframes asked for (PLI and FIR), when what arrived couldn't be decoded, and decoded.
    pub keyframe_requests: u32,
    pub keyframes: u32,
    /// Frames dropped instead of shown.
    pub frames_dropped: u32,
    /// Freezes the receiver counted, and how long the picture stood still in all, which the
    /// app measures itself (see [`health::Stillness`]).
    pub freezes: u32,
    pub freeze_seconds: f64,
    /// How long pictures lately waited in the receiver's own buffer.
    pub buffer_ms: f64,
    /// Packet arrival jitter, and the round trip to the streamer.
    pub jitter_ms: f64,
    pub rtt_ms: f64,
}

/// A watched stream's sound on the way in and through the app's own queue. Totals since the
/// watch began, except `buffer_ms` and `queue_ms`. Sound that broke up on the way shows in
/// `lost` and `concealed_ms`; what broke up in the app shows in `holes` and `skips`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sound {
    /// Packets that arrived, and packets lost on the way.
    pub packets: u64,
    pub lost: i64,
    /// Sound the receiver made up because none had come, without the silence it leaves while
    /// the streamer sends nothing.
    pub concealed_ms: f64,
    /// How long sound lately waited in the receiver's own buffer.
    pub buffer_ms: f64,
    /// How much later than the picture belonging to it the sound is heard, by the publisher's
    /// clocks and what the output device says about itself; negative is earlier. `None` while
    /// there is nothing to go by, and while the picture isn't kept with it, as on a stream
    /// nobody hears.
    pub behind_ms: Option<f64>,
    /// How long the picture is made to wait for the sound, 0 when it isn't (see [`sync`]).
    pub hold_ms: f64,
    /// Times the app's queue ran dry, and times it had grown too long and skipped ahead.
    pub holes: u32,
    pub skips: u32,
    /// How long sound waits in that queue.
    pub queue_ms: f32,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// The connection to the server was lost. Comes before the events that end your shares and
    /// each watched stream for it, and before the empty list of streams.
    Lost,
    Publishing(publishing::Status),
    Catalog(Vec<StreamInfo>),
    /// Everyone the server says is streaming, in any channel you can see, so the channel tree
    /// can mark them without asking for their streams.
    Streamers(Vec<u16>),
    Notice(String),
    /// One watched stream's progress. `slot` is the [`Surfaces`] entry its picture goes to.
    State {
        generation: u64,
        slot: usize,
        stream: StreamInfo,
        phase: Phase,
        detail: String,
    },
    Stats {
        generation: u64,
        stats: Stats,
    },
    /// What you may draw on a watched stream has changed, or what somebody wrote on one. The
    /// marks themselves are on its [`Surface::sheet`].
    Drawing,
}

/// The loudest a stream can be turned up, in percent.
pub const MAX_VOLUME: u16 = 300;

/// The most streams watched at once; each has its own picture and audio.
pub const MAX_WATCHES: usize = 5;

/// Why no further stream can be watched while that many are.
pub fn watching_the_most() -> String {
    format!("You can watch {MAX_WATCHES} streams at once. Stop one first.")
}

/// Why a stream can't be watched that doesn't come straight from the streamer's computer.
pub const THROUGH_THE_SERVER: &str =
    "This stream goes through the server, which Flexspeak can't play yet";

/// The most streams you share at once on one server, such as a screen and a camera. Each
/// is its own stream, with its own viewers.
pub const MAX_SHARES: usize = 3;

#[cfg(test)]
mod tests;
