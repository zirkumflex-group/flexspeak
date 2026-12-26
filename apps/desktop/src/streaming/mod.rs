mod adapters;
#[cfg(target_os = "ios")]
pub mod broadcast;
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
mod sync;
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
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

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

/// Every picture the stage can show: the watched streams' first, then your own shares'.
pub const SLOTS: usize = MAX_WATCHES + MAX_SHARES;

/// Where the other streams go while one is on the stage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Strip {
    #[default]
    Below,
    Beside,
}

/// Where everything on the stage was, to put it back once full screen gives it up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Arrangement {
    focused: Option<String>,
    grid: bool,
    pub others_hidden: bool,
    order: Vec<String>,
    grid_order: Vec<String>,
}

/// One stream being watched, as the view knows it.
#[derive(Debug, Clone)]
pub struct Watching {
    pub stream: StreamInfo,
    pub slot: usize,
    pub generation: u64,
    pub phase: Phase,
    pub detail: String,
    pub stats: Stats,
    pub frame: Option<Frame>,
    /// One of your own shares, by key, shown to you: nothing is received, nothing heard.
    pub own: Option<u64>,
    pub comeback: Comeback,
}

/// What it takes to bring a watch back that broke off by itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct Comeback {
    /// When the streamer's app was asked to let you watch, until it answers.
    asked: Option<Instant>,
    /// The streamer let you in by hand, so every request to watch asks them.
    pub by_hand: bool,
    /// It broke off, and no picture has arrived since.
    under_way: bool,
    /// Nothing runs until the next try, and its slot may show another stream meanwhile.
    waiting: bool,
}

/// An app that admits viewers by itself answers well within this; a person takes longer.
const ANSWERS_BY_ITSELF: Duration = Duration::from_millis(1500);

impl Watching {
    /// What it is doing, for where its picture will be.
    pub fn label(&self) -> &'static str {
        if self.comeback.under_way {
            "Reconnecting"
        } else {
            self.phase.label()
        }
    }
}

pub struct View {
    pub sharing: publishing::Ui,
    pub catalog: Vec<StreamInfo>,
    /// Who is streaming in any visible channel; [`Self::catalog`] has only your own channel's.
    pub streamers: std::collections::HashSet<u16>,
    /// Watched streams in the order they are shown: oldest first until you drag them around.
    pub watching: Vec<Watching>,
    /// The stream filling the stage, by ID; the others shrink to a strip.
    pub focused: Option<String>,
    /// You chose the grid, so streams that join share it. Otherwise the first one you watch
    /// stays large and the rest start small.
    grid: bool,
    /// The stream last made large, to go back to from the grid.
    last_focused: Option<String>,
    /// The grid's order from before one stream was made large, so that trading the large stream
    /// with the small ones leaves the grid as it was.
    grid_order: Vec<String>,
    pub strip: Strip,
    /// The other streams are folded away so the one on the stage fills the pane; the handle at
    /// the edge they went to brings them back.
    pub others_hidden: bool,
    /// Streams put away one at a time, by ID, watched or on offer. One you watch plays on; the
    /// ones still showing share its room.
    hidden: Vec<String>,
    /// How the stage was before you went to another server, for as long as its streams are on
    /// their way back.
    back_to: Option<Arrangement>,
    /// Codec, resolution and transport details over each picture.
    pub show_stats: bool,
    /// The share dialog is open.
    pub share_open: bool,
    /// Each stream's volume in percent, by stream ID, so two streams of one person can play
    /// at their own. The app seeds a stream from the volume saved for its publisher.
    pub volumes: std::collections::HashMap<String, u16>,
    /// The volume a muted stream had, to go back to when it is unmuted.
    unmuted: std::collections::HashMap<String, u16>,
    /// Streams evened out, or not, by their own button, by stream ID. The others do as
    /// Settings > Streaming > Even out streams says.
    evened: std::collections::HashMap<String, bool>,
    /// Generations stopped from this window, so a late state from them can't bring them back.
    stopped: u64,
    pub notice: String,
    pub surfaces: Arc<Surfaces>,
    pub visible: Arc<AtomicBool>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            sharing: publishing::Ui::default(),
            catalog: Vec::new(),
            streamers: std::collections::HashSet::new(),
            watching: Vec::new(),
            focused: None,
            grid: false,
            last_focused: None,
            grid_order: Vec::new(),
            strip: Strip::default(),
            others_hidden: false,
            hidden: Vec::new(),
            back_to: None,
            show_stats: false,
            share_open: false,
            volumes: std::collections::HashMap::new(),
            unmuted: std::collections::HashMap::new(),
            evened: std::collections::HashMap::new(),
            stopped: 0,
            notice: String::new(),
            surfaces: Arc::new(Surfaces::default()),
            visible: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl View {
    /// A view for one more server, on the same pictures and visibility as the others.
    pub fn sharing(surfaces: Arc<Surfaces>, visible: Arc<AtomicBool>) -> Self {
        Self {
            surfaces,
            visible,
            ..Self::default()
        }
    }

    /// Whether the stage shows any picture, your own shares' included.
    pub fn active(&self) -> bool {
        !self.watching.is_empty()
    }
    /// The streams of others you watch, without your own pictures.
    pub fn watches(&self) -> impl Iterator<Item = &Watching> {
        self.watching.iter().filter(|watch| watch.own.is_none())
    }
    /// How many streams of others you watch.
    pub fn watched(&self) -> usize {
        self.watches().count()
    }
    /// The tile ID of one of your own shares' pictures.
    pub fn own_id(key: u64) -> String {
        format!("own-{key}")
    }
    /// Puts each share's own picture on the stage while it shows, and takes it off once it
    /// doesn't. The publisher owns those pictures, so none is ended here.
    fn sync_own(&mut self) {
        let shown: Vec<(u64, usize, u64, String)> = self
            .sharing
            .shares
            .iter()
            .filter_map(|share| {
                let (slot, generation) = share.shown?;
                Some((share.key, slot, generation, share.source.clone()))
            })
            .collect();
        self.watching.retain(|watch| {
            watch.own.is_none_or(|key| {
                shown
                    .iter()
                    .any(|(own, _, generation, _)| *own == key && *generation == watch.generation)
            })
        });
        self.keep_one_large();
        for (key, slot, generation, source) in shown {
            if let Some(watch) = self
                .watching
                .iter_mut()
                .find(|watch| watch.own == Some(key))
            {
                watch.stream.name = source;
                continue;
            }
            self.watching.push(Watching {
                stream: StreamInfo {
                    id: Self::own_id(key),
                    publisher: 0,
                    name: source,
                    viewers: 0,
                    has_audio: false,
                    server_relayed: false,
                },
                slot,
                generation,
                phase: Phase::Receiving,
                detail: String::new(),
                stats: Stats::default(),
                frame: None,
                own: Some(key),
                comeback: Comeback::default(),
            });
        }
        self.start_small();
    }
    pub fn watching(&self, id: &str) -> Option<&Watching> {
        self.watching.iter().find(|watch| watch.stream.id == id)
    }
    /// The stream on the stage: the focused one, or the only one.
    pub fn stage(&self) -> Option<&Watching> {
        match &self.focused {
            Some(id) => self.watching(id),
            None => {
                let mut shown = self.shown();
                shown.next().filter(|_| shown.next().is_none())
            }
        }
    }
    /// The watched streams that aren't put away, in the order they are shown.
    pub fn shown(&self) -> impl Iterator<Item = &Watching> {
        self.watching
            .iter()
            .filter(|watch| !self.is_hidden(&watch.stream.id))
    }
    /// Whether this stream, watched or on offer, is put away. While none you watch would show,
    /// none is: the stage is never empty with something to see.
    pub fn is_hidden(&self, id: &str) -> bool {
        let put_away = |id: &str| self.hidden.iter().any(|hidden| hidden == id);
        put_away(id) && !self.watching.iter().all(|w| put_away(&w.stream.id))
    }
    /// Puts one small stream away. The large one stays: it is what the others stand around.
    pub fn hide(&mut self, id: &str) {
        let large = self.stage().is_some_and(|large| large.stream.id == id);
        if !large && !self.hidden.iter().any(|hidden| hidden == id) {
            self.hidden.push(id.to_owned());
        }
    }
    /// Brings a stream back that was put away.
    pub fn unhide(&mut self, id: &str) {
        self.hidden.retain(|hidden| hidden != id);
    }
    /// Brings back every stream that was put away.
    pub fn unhide_all(&mut self) {
        self.hidden.clear();
    }
    /// Makes a watched stream the large one. From the grid the others line up around it; with
    /// one large already, the two trade places, so nothing else on the stage moves and the same
    /// click again trades them back.
    pub fn focus(&mut self, id: &str) {
        if self.watching(id).is_none() || self.focused.as_deref() == Some(id) {
            return;
        }
        self.unhide(id);
        self.grid = false;
        match self.focused.clone() {
            Some(large) => self.swap(&large, id),
            None => {
                self.grid_order = self.order();
                self.focused = Some(id.to_owned());
            }
        }
        self.last_focused = self.focused.clone();
    }
    /// Makes a stream large without naming it: the one that last was, else the first you watch.
    pub fn focus_any(&mut self) {
        let last = self.last_focused.as_deref();
        let id = last
            .and_then(|id| self.watching(id))
            .filter(|watch| !self.is_hidden(&watch.stream.id))
            .or_else(|| self.first())
            .map(|watch| watch.stream.id.clone());
        if let Some(id) = id {
            self.focus(&id);
        }
    }
    /// The first stream you watch that shows, or your own picture if there is no other.
    fn first(&self) -> Option<&Watching> {
        let theirs = self.shown().find(|watch| watch.own.is_none());
        theirs.or_else(|| self.shown().next())
    }
    /// Back to the grid, with every stream where it was before one was made large. One you put
    /// away stays away.
    pub fn show_grid(&mut self) {
        self.focused = None;
        self.grid = true;
        self.others_hidden = false;
        let order = std::mem::take(&mut self.grid_order);
        self.put_in_order(&order);
    }
    /// After a stream left: if it was the large one, another takes its place, so one ending
    /// doesn't change the layout. The others come back, since it was this stream they were
    /// hidden for. A stream left alone needs no focus to fill the stage.
    fn keep_one_large(&mut self) {
        // Those put away are out for good once they are all that is left, not only until the
        // next one joins.
        let hidden = |watch: &Watching| self.hidden.contains(&watch.stream.id);
        if self.watching.iter().all(hidden) {
            let watching = &self.watching;
            self.hidden
                .retain(|id| watching.iter().all(|watch| watch.stream.id != *id));
        }
        // The only one you watched, large with no focus of its own.
        if self.watching.is_empty() {
            self.others_hidden = false;
        }
        let Some(id) = self.focused.take() else {
            return;
        };
        if self.watching(&id).is_some() {
            self.focused = Some(id);
            return;
        }
        self.others_hidden = false;
        if self.watching.len() > 1 {
            self.focused = self.first().map(|watch| watch.stream.id.clone());
        } else {
            self.grid_order.clear();
        }
    }
    /// After a stream joined one that had the stage to itself: the one you were watching stays
    /// large and the new one starts small beside it, unless you chose the grid. Your own
    /// picture gives the stage to a stream you watch.
    fn start_small(&mut self) {
        if self.grid || self.focused.is_some() || self.watching.len() < 2 {
            return;
        }
        if let Some(id) = self.first().map(|watch| watch.stream.id.clone()) {
            self.focus(&id);
        }
        // Hidden before it joined, so the new one would be too.
        self.others_hidden = false;
    }
    fn order(&self) -> Vec<String> {
        let ids = self.watching.iter().map(|watch| watch.stream.id.clone());
        ids.collect()
    }
    /// Sorts the watched streams as `order` has them; ones it doesn't know keep their order
    /// after the rest.
    fn put_in_order(&mut self, order: &[String]) {
        self.watching.sort_by_key(|watch| {
            let place = order.iter().position(|id| *id == watch.stream.id);
            place.unwrap_or(usize::MAX)
        });
    }
    /// How the stage is arranged now, for [`Self::arrange`].
    pub fn arrangement(&self) -> Arrangement {
        Arrangement {
            focused: self.focused.clone(),
            grid: self.grid,
            others_hidden: self.others_hidden,
            order: self.order(),
            grid_order: self.grid_order.clone(),
        }
    }
    /// Puts the stage back as it was. If the stream that was large has ended since, the one
    /// that is large now stays so.
    pub fn arrange(&mut self, was: Arrangement) {
        self.put_in_order(&was.order);
        self.grid = was.grid;
        self.grid_order = was.grid_order;
        self.others_hidden = was.others_hidden;
        match was.focused {
            Some(id) if self.watching(&id).is_none() => self.others_hidden = false,
            focused => self.focused = focused,
        }
        // One had the stage to itself then, and others have joined since.
        self.start_small();
    }
    /// Keeps the layout for when this server is on screen again and its streams are back:
    /// those that `comes_back` says are watched again by themselves.
    pub fn leave(&mut self, comes_back: impl Fn(&Watching) -> bool) {
        let gone: Vec<_> = self.watches().filter(|watch| !comes_back(watch)).collect();
        if self.watched() > gone.len() && self.back_to.is_none() {
            let gone: Vec<_> = gone.iter().map(|watch| watch.stream.id.clone()).collect();
            let mut layout = self.arrangement();
            layout.order.retain(|id| !gone.contains(id));
            self.back_to = Some(layout);
        }
    }
    /// Whether a stream was on the stage as you left it, and is to go back to its place there.
    pub fn had_a_place(&self, id: &str) -> bool {
        let back = self.back_to.as_ref();
        back.is_some_and(|back| back.order.iter().any(|other| other == id))
    }
    /// You asked for a stream while the others are folded away: they come back, or it would
    /// join them out of sight.
    pub fn unfold(&mut self) {
        self.others_hidden = false;
        if let Some(back) = &mut self.back_to {
            back.others_hidden = false;
        }
    }
    /// The layout from before you went to another server no longer counts: you made a new one,
    /// or whoever is missing isn't coming back.
    pub fn settle(&mut self) {
        self.back_to = None;
    }
    /// A stream is back after you went to another server: the stage is laid out as it was, as
    /// far as its streams are there.
    fn come_back(&mut self) {
        let Some(back) = self.back_to.clone() else {
            return;
        };
        if back.order.iter().all(|id| self.watching(id).is_some()) {
            self.back_to = None;
        }
        self.arrange(back);
    }
    /// Trades two watched streams' places. If one was on the stage, the other takes it.
    pub fn swap(&mut self, from: &str, to: &str) {
        let place = |id: &str| self.watching.iter().position(|w| w.stream.id == id);
        let (Some(a), Some(b)) = (place(from), place(to)) else {
            return;
        };
        self.watching.swap(a, b);
        let replacement = match self.focused.as_deref() {
            Some(id) if id == from => to,
            Some(id) if id == to => from,
            _ => {
                // Two small streams rearranged by hand: the grid keeps that too.
                let place = |id: &str| self.grid_order.iter().position(|other| other == id);
                if let (Some(a), Some(b)) = (place(from), place(to)) {
                    self.grid_order.swap(a, b);
                }
                return;
            }
        };
        self.focused = Some(replacement.to_owned());
        self.last_focused = self.focused.clone();
    }
    /// A watched stream's volume in percent, by stream ID; streams start at 100%.
    pub fn volume(&self, stream: &str) -> u16 {
        self.volumes.get(stream).copied().unwrap_or(100)
    }
    /// Mutes a stream, or brings it back to the volume it had. The publisher's other streams
    /// keep theirs.
    pub fn toggle_mute(&mut self, stream: &str) {
        match self.volume(stream) {
            0 => {
                let back = self.unmuted.remove(stream).unwrap_or(100);
                self.set_volume(stream, back);
            }
            volume => {
                self.set_volume(stream, 0);
                self.unmuted.insert(stream.to_owned(), volume);
            }
        }
    }
    /// Whether a stream is muted with a volume to come back to, rather than turned down to
    /// nothing.
    pub fn muted(&self, stream: &str) -> bool {
        self.volume(stream) == 0 && self.unmuted.contains_key(stream)
    }
    /// Starts a stream muted, as its publisher's streams were left, with `volume` to come back
    /// to.
    pub fn start_muted(&mut self, stream: &str, volume: u16) {
        self.set_volume(stream, 0);
        if volume > 0 {
            self.unmuted
                .insert(stream.to_owned(), volume.min(MAX_VOLUME));
        }
    }
    /// Sets one stream's volume, up to [`MAX_VOLUME`]; above 100% it is amplified.
    pub fn set_volume(&mut self, stream: &str, percent: u16) {
        let percent = percent.min(MAX_VOLUME);
        self.unmuted.remove(stream);
        self.volumes.insert(stream.to_owned(), percent);
        if let Some(surface) = self.surface(stream) {
            surface.set_volume(f32::from(percent) / 100.0);
        }
    }
    /// The streams of `publisher` you watch that have sound, each with its volume.
    pub fn heard_from(&self, publisher: u16) -> impl Iterator<Item = (&Watching, u16)> {
        self.watches()
            .filter(move |watch| {
                watch.stream.publisher == publisher && (watch.stream.has_audio || watch.stats.audio)
            })
            .map(|watch| (watch, self.volume(&watch.stream.id)))
    }
    /// Whether a stream's sound is evened out: as its own button left it, else as Settings >
    /// Streaming > Even out streams says.
    pub fn evened(&self, stream: &str) -> bool {
        self.evened
            .get(stream)
            .copied()
            .unwrap_or_else(|| self.surfaces.even_out())
    }
    /// Evens out one stream's sound, or stops, for as long as that share runs or until the
    /// setting changes. Your other streams stay as they are.
    pub fn toggle_even_out(&mut self, stream: &str) {
        let on = !self.evened(stream);
        self.evened.insert(stream.to_owned(), on);
        if let Some(surface) = self.surface(stream) {
            surface.set_even_out(on);
        }
    }
    /// The surface a stream of someone else's plays on, if it has one.
    fn surface(&self, stream: &str) -> Option<&Surface> {
        self.watches()
            .find(|watch| watch.stream.id == stream && !watch.comeback.waiting)
            .map(|watch| &**self.surfaces.get(watch.slot))
    }
    /// Every stream does as Settings > Streaming > Even out streams says again, as it was just
    /// changed, the ones switched by their own button too.
    pub fn follow_even_out(&mut self) {
        self.evened.clear();
        let on = self.surfaces.even_out();
        for watch in self.watches().filter(|watch| !watch.comeback.waiting) {
            self.surfaces.get(watch.slot).set_even_out(on);
        }
    }
    pub fn reset(&mut self) {
        self.sharing.shares.clear();
        self.close_share();
        self.clear_picture();
        self.sync_own();
        self.catalog.clear();
        self.streamers.clear();
        self.notice.clear();
    }
    /// Takes the share dialog away, whatever it shows.
    pub fn close_share(&mut self) {
        self.share_open = false;
        self.sharing.editing = None;
        self.sharing.audio_device = None;
        self.sharing.previews.clear();
    }
    /// Ends every watched stream's picture and forgets them; the session stops them too.
    /// Your own shares' pictures stay.
    pub fn clear_picture(&mut self) {
        let (own, watched) = std::mem::take(&mut self.watching)
            .into_iter()
            .partition(|watch| watch.own.is_some());
        self.watching = own;
        for watch in watched {
            self.surfaces.get(watch.slot).end(watch.generation);
            self.stopped = self.stopped.max(watch.generation);
        }
        self.keep_one_large();
    }
    /// Forgets one watched stream at once, before the session confirms it stopped.
    pub fn forget(&mut self, id: &str) {
        if let Some(index) = self
            .watching
            .iter()
            .position(|watch| watch.stream.id == id && watch.own.is_none())
        {
            let watch = self.watching.remove(index);
            self.surfaces.get(watch.slot).end(watch.generation);
            self.stopped = self.stopped.max(watch.generation);
        }
        self.keep_one_large();
    }
    /// Whether the watch this event ends broke off by itself: it had shown a picture, or is on
    /// its way back from an earlier break.
    pub fn broke_off(&self, event: &Event) -> bool {
        let Event::State {
            generation,
            phase: Phase::Failed,
            ..
        } = event
        else {
            return false;
        };
        self.watches().any(|watch| {
            watch.generation == *generation
                && (watch.phase == Phase::Receiving || watch.comeback.under_way)
        })
    }
    /// Keeps the place of a watch that broke off until it is tried again; its next state takes
    /// the place over.
    pub fn hold(&mut self, id: &str) {
        let watch = self
            .watching
            .iter_mut()
            .find(|watch| watch.own.is_none() && watch.stream.id == id);
        if let Some(watch) = watch {
            self.surfaces.get(watch.slot).end(watch.generation);
            watch.phase = Phase::Requesting;
            watch.detail.clear();
            watch.stats = Stats::default();
            watch.frame = None;
            watch.comeback = Comeback {
                asked: None,
                under_way: true,
                waiting: true,
                ..watch.comeback
            };
        }
    }
    /// The watches that broke off and wait to be tried again.
    pub fn held(&self) -> impl Iterator<Item = &Watching> {
        self.watching.iter().filter(|watch| watch.comeback.waiting)
    }
    pub fn update(&mut self, event: Event) {
        match event {
            // The app notes what ran, to take it up again.
            Event::Lost => {}
            Event::Publishing(status) => {
                self.sharing.update(status);
                self.sync_own();
            }
            Event::Catalog(catalog) => {
                self.catalog = catalog;
                // One that broke off has nothing to come back to once its stream is over.
                let live = |id: &str| self.catalog.iter().any(|stream| stream.id == id);
                let over: Vec<String> = self
                    .held()
                    .map(|watch| watch.stream.id.clone())
                    .filter(|id| !live(id))
                    .collect();
                for id in over {
                    self.forget(&id);
                }
            }
            Event::Streamers(streamers) => self.streamers = streamers.into_iter().collect(),
            Event::Notice(notice) => self.notice = notice,
            Event::State {
                generation,
                slot,
                stream,
                phase,
                detail,
            } => {
                let index = self.watching.iter().position(|watch| {
                    watch.own.is_none()
                        && (watch.generation == generation || watch.stream.id == stream.id)
                });
                if let Some(index) = index
                    && self.watching[index].generation > generation
                {
                    return;
                }
                if !phase.active() {
                    if let Some(index) = index {
                        self.watching.remove(index);
                        self.keep_one_large();
                    }
                    return;
                }
                if index.is_none() && generation <= self.stopped {
                    return;
                }
                let volume = self.volume(&stream.id);
                let evened = self.evened(&stream.id);
                let mut comeback =
                    index.map_or_else(Comeback::default, |index| self.watching[index].comeback);
                comeback.waiting = false;
                match phase {
                    Phase::Requesting => comeback.asked = Some(Instant::now()),
                    Phase::Receiving => comeback.under_way = false,
                    _ => {
                        if let Some(asked) = comeback.asked.take() {
                            comeback.by_hand = asked.elapsed() >= ANSWERS_BY_ITSELF;
                        }
                    }
                }
                let entry = Watching {
                    stream,
                    slot,
                    generation,
                    phase,
                    detail,
                    stats: Stats::default(),
                    frame: None,
                    own: None,
                    comeback,
                };
                match index {
                    Some(index) if self.watching[index].generation == generation => {
                        let watch = &mut self.watching[index];
                        watch.stream = entry.stream;
                        watch.phase = phase;
                        watch.detail = entry.detail;
                        watch.comeback = comeback;
                    }
                    Some(index) => self.watching[index] = entry,
                    None => {
                        self.watching.push(entry);
                        self.start_small();
                        self.come_back();
                    }
                }
                let surface = self.surfaces.get(slot);
                surface.set_volume(f32::from(volume) / 100.0);
                surface.set_even_out(evened);
            }
            Event::Stats { generation, stats } => {
                if let Some(watch) = self
                    .watching
                    .iter_mut()
                    .find(|watch| watch.generation == generation)
                {
                    watch.stats = stats;
                }
            }
        }
    }
    /// Notes the newest frame each decoder showed. Planes reach the GPU without the UI thread;
    /// this tracks what the view describes, and which new pictures the window still has to paint.
    pub fn sync_frame(&mut self) -> Synced {
        let mut synced = Synced::default();
        for watch in &mut self.watching {
            let surface = self.surfaces.get(watch.slot);
            let Some(frame) = surface.latest() else {
                continue;
            };
            if frame.generation != watch.generation {
                continue;
            }
            let previous = watch.frame;
            if previous.is_some_and(|previous| frame.sequence <= previous.sequence) {
                continue;
            }
            watch.frame = Some(frame);
            synced.reshaped |= previous.is_none_or(|previous| {
                (previous.width, previous.height, previous.rotation)
                    != (frame.width, frame.height, frame.rotation)
            });
            synced.fresh |= surface.shown();
        }
        synced
    }
}

/// What [`View::sync_frame`] found since it last ran.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Synced {
    /// A picture appeared or changed shape: the view lays it out again.
    pub reshaped: bool,
    /// A stream on screen has a newer picture. Rune paints a wake only when the poll asks for
    /// something, so the window asks for its next frame, which uploads the picture.
    pub fresh: bool,
}

/// One surface per watched stream, shared with the session and the audio callback.
pub struct Surfaces {
    slots: [Arc<Surface>; SLOTS],
    /// Settings > Streaming > Even out streams: whether streams start evened out, on every
    /// server.
    even_out: AtomicBool,
    /// Settings > Streaming > Lower streams while someone talks, and how far down they are.
    lower: AtomicBool,
    duck: Mutex<duck::Duck>,
}

impl Default for Surfaces {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| Arc::new(Surface::default())),
            even_out: AtomicBool::new(false),
            lower: AtomicBool::new(false),
            duck: Mutex::default(),
        }
    }
}

impl Surfaces {
    pub fn get(&self, slot: usize) -> &Arc<Surface> {
        &self.slots[slot.min(SLOTS - 1)]
    }
    pub fn set_waker(&self, waker: rune::Waker) {
        for surface in &self.slots {
            surface.set_waker(waker.clone());
        }
    }
    pub fn set_audio_enabled(&self, enabled: bool) {
        for surface in &self.slots {
            surface.set_audio_enabled(enabled);
        }
    }
    /// Drops what is queued of every stream's audio and learns their levels anew.
    pub fn restart_audio(&self) {
        for surface in &self.slots {
            let mut audio = surface.audio();
            audio.playout = Default::default();
            audio.leveler = flexspeak_leveler::Leveler::new(flexspeak_leveler::STREAMS);
        }
    }
    /// The window is in the tray or minimized: no stream shows until a painter draws it again.
    pub fn set_unseen(&self) {
        for surface in &self.slots {
            surface.set_shown(false);
        }
    }
    /// Whether streams start evened out. Each view puts the streams it shows on it
    /// ([`View::follow_even_out`]).
    pub fn set_even_out(&self, on: bool) {
        self.even_out.store(on, Ordering::Relaxed);
    }
    pub fn even_out(&self) -> bool {
        self.even_out.load(Ordering::Relaxed)
    }
    /// Whether streams are lowered while someone talks. Switched off, they come back as they do
    /// after the last word.
    pub fn set_lower(&self, on: bool) {
        self.lower.store(on, Ordering::Relaxed);
    }
    pub fn lower(&self) -> bool {
        self.lower.load(Ordering::Relaxed)
    }
    /// How long what is mixed now takes to the ear, for each block that is mixed.
    pub fn set_output_delay(&self, delay: std::time::Duration) {
        for surface in &self.slots {
            surface.set_output_delay(delay);
        }
    }
    /// Says whether someone talks in this block of the mix, before [`Self::mix_audio`] adds the
    /// streams to it.
    pub fn voices(&self, stereo: &[f32], talking: bool) {
        let lowered = self.duck.lock().unwrap().step(talking, stereo);
        for surface in &self.slots {
            surface.lowered.set(lowered);
        }
    }
    #[cfg(test)]
    pub fn lowered(&self) -> f32 {
        self.slots[0].lowered.get()
    }
    /// Adds every watched stream's audio, each at its own volume and, while that stream is
    /// evened out, at the gain that evens it out. `heard` gets each stream's slot, its audio as
    /// it arrived and how it was played, for the log.
    pub fn mix_audio(
        &self,
        stereo: &mut [f32],
        mut heard: impl FnMut(usize, &[f32], crate::voice_levels::Played),
    ) {
        for (slot, surface) in self.slots.iter().enumerate() {
            surface.mix_audio(stereo, &mut |samples, played| heard(slot, samples, played));
        }
    }
}

/// Generations are unique across surfaces, so a stream's events can't reach another's view.
static NEXT_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// RGBA scene fixture (rows top first), converted once to I420 when published.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Image {
    /// The picture as a decoder hands one over.
    pub(crate) fn planes(&self) -> Arc<dyn Planes> {
        let (w, h) = (self.width as usize, self.height as usize);
        let cw = w.div_ceil(2);
        let mut planes = [
            vec![0; w * h],
            vec![0; cw * h.div_ceil(2)],
            vec![0; cw * h.div_ceil(2)],
        ];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let [r, g, b] =
                    [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2]].map(i32::from);
                planes[0][y * w + x] =
                    (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8;
            }
        }
        for y in (0..h).step_by(2) {
            for x in (0..w).step_by(2) {
                let mut rgb = [0i32; 3];
                let mut count = 0;
                for yy in y..(y + 2).min(h) {
                    for xx in x..(x + 2).min(w) {
                        for (c, sum) in rgb.iter_mut().enumerate() {
                            *sum += i32::from(self.pixels[(yy * w + xx) * 4 + c]);
                        }
                        count += 1;
                    }
                }
                let [r, g, b] = rgb.map(|v| (v + count / 2) / count);
                let i = (y / 2) * cw + x / 2;
                planes[1][i] =
                    (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                planes[2][i] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
            }
        }
        Arc::new(Packed {
            planes,
            strides: [w, cw, cw],
        })
    }
}

/// Picture metadata; the planar pixels live in the surface mailbox.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub generation: u64,
    pub sequence: u64,
    pub rotation: f32,
    pub width: u32,
    pub height: u32,
}

/// A picture's planes, each with its row stride in bytes. Rows may run past the visible width
/// (decoders pad them), and the last one may end with its pixels.
#[derive(Clone, Copy)]
pub(crate) enum PlaneData<'a> {
    I420([(&'a [u8], usize); 3]),
    /// Brightness, then both colours side by side.
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "windows", target_os = "ios")),
        allow(dead_code)
    )]
    Nv12([(&'a [u8], usize); 2]),
}

pub(crate) trait Planes: Send + Sync {
    fn planes(&self) -> PlaneData<'_>;
}

/// Tightly packed planes, built from a synthetic scene picture.
struct Packed {
    planes: [Vec<u8>; 3],
    strides: [usize; 3],
}

impl Planes for Packed {
    fn planes(&self) -> PlaneData<'_> {
        PlaneData::I420(std::array::from_fn(|n| {
            (self.planes[n].as_slice(), self.strides[n])
        }))
    }
}

/// The `n`th picture of a moving 1080p pattern, for the `stream-playing` scene.
pub(crate) fn moving_picture(n: usize) -> Arc<dyn Planes> {
    let plane = |w: usize, h: usize, base: usize| {
        (0..w * h)
            .map(|i| (base + ((i % w + i / w + n * 24) / 16 % 8) * 12) as u8)
            .collect()
    };
    Arc::new(Packed {
        planes: [
            plane(1920, 1080, 60),
            plane(960, 540, 90),
            plane(960, 540, 110),
        ],
        strides: [1920, 960, 960],
    })
}

#[derive(Default)]
struct SurfaceState {
    generation: u64,
    active: bool,
    sequence: u64,
    frame: Option<Frame>,
    /// The newest picture's planes, shared with the painter uploading them. Received video
    /// keeps the decoder's own buffer here, so publishing swaps a pointer instead of copying.
    picture: Option<Arc<dyn Planes>>,
    #[cfg(test)]
    image: Option<Image>,
    /// Whether the picture was taken by a test already.
    #[cfg(test)]
    taken: bool,
}

/// Stream audio, apart from the pictures: the voice tick that mixes it never waits behind a
/// frame copy.
struct AudioState {
    generation: u64,
    active: bool,
    playout: playout::Playout,
    disabled: bool,
    /// This stream's level and the gain evening it out, learned anew for each watch.
    leveler: flexspeak_leveler::Leveler,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            generation: 0,
            active: false,
            playout: Default::default(),
            disabled: false,
            leveler: flexspeak_leveler::Leveler::new(flexspeak_leveler::STREAMS),
        }
    }
}

/// A stream's own volume, 0–300%, as `f32` bits.
struct Volume(std::sync::atomic::AtomicU32);

impl Default for Volume {
    fn default() -> Self {
        Self(std::sync::atomic::AtomicU32::new(1.0_f32.to_bits()))
    }
}

impl Volume {
    fn set(&self, volume: f32) {
        self.0.store(volume.to_bits(), Ordering::Relaxed);
    }
    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// One latest frame, never a queue of image buffers. Old sessions cannot publish into new ones.
#[derive(Default)]
pub struct Surface {
    state: Mutex<SurfaceState>,
    audio: Mutex<AudioState>,
    waker: Mutex<Option<rune::Waker>>,
    volume: Volume,
    /// What it is turned down by while someone talks, the same for every stream.
    lowered: Volume,
    /// How long the mix takes from here to the ear, in microseconds, the same for every stream.
    output_delay: std::sync::atomic::AtomicU32,
    /// This stream's sound is brought to one level with the others (`flexspeak_leveler::STREAMS`).
    even_out: std::sync::atomic::AtomicBool,
    /// Set while no painter draws this stream: a new frame of the same shape then doesn't
    /// wake the window, which would redraw everything for a picture nobody sees.
    hidden: std::sync::atomic::AtomicBool,
    /// Told when a painter draws this stream again.
    seen: tokio::sync::Notify,
    /// Frames this session uploaded to the GPU for drawing.
    presented: std::sync::atomic::AtomicU64,
}

impl Surface {
    /// The audio, even after a panic while it was being mixed: the audio thread starts it over
    /// then ([`Surfaces::restart_audio`]), and the stream's own thread should not fall with it.
    fn audio(&self) -> std::sync::MutexGuard<'_, AudioState> {
        self.audio
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    /// Wakes the window for each new planar upload.
    pub fn set_waker(&self, waker: rune::Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }
    /// This stream's playback volume, 0–3, on top of the app's playback volume. The playback
    /// mix eases what goes past full scale back in (see `audio::soft_limit`).
    pub fn set_volume(&self, volume: f32) {
        let most = f32::from(MAX_VOLUME) / 100.0;
        self.volume.set(volume.clamp(0.0, most));
    }
    pub fn volume(&self) -> f32 {
        self.volume.get()
    }
    /// The queue before the sound card goes up and down by a whole block, so this is averaged
    /// over about a second.
    fn set_output_delay(&self, delay: std::time::Duration) {
        let delay = u32::try_from(delay.as_micros()).unwrap_or(u32::MAX);
        let last = self.output_delay.load(Ordering::Relaxed);
        let next = if last.abs_diff(delay) > 50_000 {
            delay
        } else {
            last.saturating_add_signed((delay as i32 - last as i32) / 100)
        };
        self.output_delay.store(next, Ordering::Relaxed);
    }
    /// Whether this stream's sound is evened out; switched off, its gain eases back to none.
    pub fn set_even_out(&self, on: bool) {
        self.even_out.store(on, Ordering::Relaxed);
    }
    #[cfg(test)]
    pub fn even_out(&self) -> bool {
        self.even_out.load(Ordering::Relaxed)
    }
    pub fn begin(&self) -> u64 {
        let mut state = self.state.lock().unwrap();
        state.generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        state.active = true;
        state.sequence = 0;
        state.frame = None;
        // The previous session's picture may still hold one of its decoder's buffers.
        let previous = state.picture.take();
        #[cfg(test)]
        {
            state.image = None;
        }
        let generation = state.generation;
        drop(state);
        drop(previous);
        let mut audio = self.audio();
        audio.generation = generation;
        audio.active = true;
        audio.playout.begin();
        audio.leveler = flexspeak_leveler::Leveler::new(flexspeak_leveler::STREAMS);
        drop(audio);
        self.presented.store(0, Ordering::Relaxed);
        generation
    }
    pub fn end(&self, generation: u64) {
        let mut state = self.state.lock().unwrap();
        let mut previous = None;
        if state.generation == generation {
            state.active = false;
            state.frame = None;
            // A stopped 4K stream would otherwise keep its 12 MiB of planes.
            previous = state.picture.take();
            #[cfg(test)]
            {
                state.image = None;
            }
        }
        drop(state);
        drop(previous);
        let mut audio = self.audio();
        if audio.generation == generation {
            audio.active = false;
            audio.playout.stop();
        }
    }
    /// Whether any painter draws this stream; see `hidden`.
    pub(crate) fn set_shown(&self, shown: bool) {
        if self.hidden.swap(!shown, Ordering::Relaxed) && shown {
            self.seen.notify_one();
        }
    }
    /// Returns once a painter draws this stream again after a time out of sight.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
    pub(crate) async fn seen(&self) {
        self.seen.notified().await;
    }
    /// Whether a painter drew this stream last time.
    pub(crate) fn shown(&self) -> bool {
        !self.hidden.load(Ordering::Relaxed)
    }
    pub(crate) fn note_presented(&self) {
        self.presented.fetch_add(1, Ordering::Relaxed);
    }
    /// Frames this session drew, as opposed to the ones it decoded.
    pub fn presented(&self) -> u64 {
        self.presented.load(Ordering::Relaxed)
    }
    /// Puts a picture in the latest-frame mailbox: a pointer swap under the lock, never a
    /// copy. The previous picture goes once the painter, if it is uploading it, lets go.
    pub(crate) fn publish_planes(
        &self,
        generation: u64,
        size: (u32, u32),
        picture: Arc<dyn Planes>,
        rotation: f32,
    ) {
        let mut state = self.state.lock().unwrap();
        if !state.active || state.generation != generation {
            return;
        }
        let (width, height) = size;
        #[cfg(test)]
        {
            state.image = None;
            state.taken = false;
        }
        let previous = state.picture.replace(picture);
        state.sequence += 1;
        let reshaped = state
            .frame
            .is_none_or(|f| (f.width, f.height, f.rotation) != (width, height, rotation));
        state.frame = Some(Frame {
            generation,
            sequence: state.sequence,
            rotation,
            width,
            height,
        });
        drop(state);
        // Released outside the lock: a decoder buffer goes back to its pool from here.
        drop(previous);
        // A new shape changes the view, so it wakes the window even while nothing draws it.
        if (reshaped || !self.hidden.load(Ordering::Relaxed))
            && let Some(waker) = self.waker.lock().unwrap().as_ref()
        {
            waker();
        }
    }
    /// The newest frame and a handle to its planes. Only the clone happens under the lock;
    /// the caller reads the planes after it is released.
    pub(crate) fn picture(&self) -> Option<(Frame, Arc<dyn Planes>)> {
        let state = self.state.lock().unwrap();
        Some((state.frame?, state.picture.clone()?))
    }
    /// Shows a picture and keeps it for `take`. It takes the same GPU path as received video.
    #[cfg(test)]
    pub fn publish(&self, generation: u64, image: Image, rotation: f32) {
        self.publish_planes(
            generation,
            (image.width, image.height),
            image.planes(),
            rotation,
        );
        let mut state = self.state.lock().unwrap();
        if state.active && state.generation == generation {
            state.image = Some(image);
        }
    }
    /// The newest frame's description, if a session is showing one.
    pub fn latest(&self) -> Option<Frame> {
        self.state.lock().unwrap().frame
    }
    /// The newest decoded image, once. Test builds keep a copy for checking decoded pixels.
    #[cfg(test)]
    pub fn take(&self) -> Option<Image> {
        let mut state = self.state.lock().unwrap();
        if std::mem::replace(&mut state.taken, true) {
            return None;
        }
        if let Some(image) = state.image.take() {
            return Some(image);
        }
        // Converted only now: for a large picture that takes longer than it is shown.
        let (frame, picture) = (state.frame?, state.picture.clone()?);
        drop(state);
        let (width, height) = (frame.width, frame.height);
        // Where a chroma sample lies in its row, by plane format.
        let ([(y, sy), (u, su), (v, sv)], step) = match picture.planes() {
            PlaneData::I420(planes) => (planes, 1),
            PlaneData::Nv12([luma, (uv, stride)]) => ([luma, (uv, stride), (&uv[1..], stride)], 2),
        };
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height as usize {
            for x in 0..width as usize {
                let chroma = row / 2;
                pixels.extend(i601_pixel(
                    y[row * sy + x],
                    u[chroma * su + x / 2 * step],
                    v[chroma * sv + x / 2 * step],
                ));
            }
        }
        Some(Image {
            width,
            height,
            pixels,
        })
    }
    pub fn set_audio_enabled(&self, enabled: bool) {
        let mut audio = self.audio();
        if !enabled && !audio.disabled {
            audio.playout.stop();
        }
        audio.disabled = !enabled;
    }
    /// What the queue between the receiver and the mix did since the watch began.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
    pub(crate) fn playout(&self) -> playout::Report {
        self.audio().playout.report()
    }
    /// How long sound takes from the receiver to the ear, in milliseconds: this stream's queue,
    /// then the way of the whole mix.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios"))]
    pub(crate) fn to_ear_ms(&self) -> f64 {
        f64::from(self.playout().queue_ms)
            + f64::from(self.output_delay.load(Ordering::Relaxed)) / 1000.0
    }
    /// Queues sound for the mix. Whether there is any in it that somebody hears.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
    pub fn publish_audio(&self, generation: u64, pcm: &[i16]) -> bool {
        let mut audio = self.audio();
        if !audio.active || audio.generation != generation || audio.disabled {
            return false;
        }
        audio.playout.push(pcm);
        // Under -66 dB is a silent stream's noise.
        self.volume() > 0.0 && pcm.iter().any(|sample| sample.unsigned_abs() > 16)
    }
    /// Adds the next of this stream's audio at its volume and, while it is evened out, at the
    /// gain evening it out; that gain then rests back to none. Sound that was just stopped or
    /// deafened still dies away.
    fn mix_audio(
        &self,
        stereo: &mut [f32],
        heard: &mut dyn FnMut(&[f32], crate::voice_levels::Played),
    ) {
        let even_out = self.even_out.load(Ordering::Relaxed);
        let mut audio = self.audio();
        let AudioState {
            active,
            disabled,
            playout,
            leveler,
            ..
        } = &mut *audio;
        if !*active || *disabled {
            return playout.fade_out(stereo);
        }
        playout.mix(stereo, |samples| {
            if even_out {
                leveler.hear(samples);
            } else {
                leveler.rest(samples.len() / 2);
            }
            let volume = self.volume();
            heard(
                samples,
                crate::voice_levels::Played {
                    volume,
                    evened: even_out.then(|| leveler.gain_db()),
                    music: false,
                },
            );
            let gain = leveler.gain();
            leveler.limit(samples, gain);
            volume * gain * self.lowered.get()
        });
    }
}

/// CPU transcription of video.wgsl's fixed-point conversion, for the colour oracle.
#[cfg(test)]
pub(crate) fn i601_pixel(y: u8, u: u8, v: u8) -> [u8; 4] {
    let l = ((i32::from(y) * 257 * 18997) >> 16) - 1160;
    let u = i32::from(u) - 128;
    let v = i32::from(v) - 128;
    let [r, g, b] =
        [l + 102 * v, l - 25 * u - 52 * v, l + 128 * u].map(|c| (c >> 6).clamp(0, 255) as u8);
    [r, g, b, 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mixes one surface as the voice tick does.
    fn mix(surface: &Surface, stereo: &mut [f32]) {
        surface.mix_audio(stereo, &mut |_, _| {});
    }

    /// Whether anything of this stream is heard in the next 10 ms.
    fn audible(surface: &Surface) -> bool {
        let mut stereo = [0.0; 960];
        mix(surface, &mut stereo);
        stereo.iter().any(|sample| *sample != 0.0)
    }

    #[test]
    fn stream_audio_is_scoped_and_deafen_discards_backlog() {
        // Enough to start playing with a block to spare.
        let some = [16384; 4 * 960];
        let surface = Surface::default();
        let first = surface.begin();
        surface.publish_audio(first, &some);
        let mut mixed = vec![0.25; 960];
        mix(&surface, &mut mixed);
        assert!((mixed[958] - 0.75).abs() < 1e-3, "added to what is there");
        surface.set_audio_enabled(false);
        surface.publish_audio(first, &some);
        assert!(audible(&surface), "the last of it dies away");
        assert!(!audible(&surface));
        surface.set_audio_enabled(true);
        assert!(!audible(&surface), "what came while deafened is gone");
        surface.publish_audio(first, &some);
        assert!(audible(&surface));
        let next = surface.begin();
        assert!(audible(&surface));
        surface.publish_audio(first, &some);
        assert!(
            !audible(&surface),
            "an old watch can't be heard in a new one"
        );
        surface.publish_audio(next, &some);
        surface.end(next);
        assert!(!audible(&surface));
        let last = surface.begin();
        surface.publish_audio(last, &some);
        assert!(audible(&surface));
        surface.end(last);
        assert!(audible(&surface), "it dies away after Stop, too");
        assert!(!audible(&surface));
    }

    #[test]
    fn every_stream_is_lowered_while_someone_talks_and_comes_back() {
        let surfaces = Surfaces::default();
        let watched: Vec<_> = [0, 1]
            .into_iter()
            .map(|slot| (slot, surfaces.get(slot).begin()))
            .collect();
        surfaces.get(1).set_volume(0.5);
        // The level 10 ms on, over what it is with nobody talking.
        let hear = |talking: bool| {
            for (slot, generation) in &watched {
                surfaces.get(*slot).publish_audio(*generation, &[8192; 960]);
            }
            let mut stereo = [0.0; 960];
            surfaces.voices(&stereo, talking);
            surfaces.mix_audio(&mut stereo, |_, _, _| {});
            stereo
        };
        let mut before = 0.0;
        for _ in 0..5 {
            before = hear(false)[959];
        }
        assert!((before - 0.375).abs() < 1e-3, "{before}");
        let mut last = before;
        for _ in 0..8 {
            let block = hear(true);
            // No step anywhere: each frame is at most a little quieter than the one before.
            let left: Vec<f32> = block.iter().step_by(2).copied().collect();
            assert!(last >= left[0] && last - left[0] < 0.001);
            assert!(
                left.windows(2)
                    .all(|pair| pair[0] >= pair[1] && pair[0] - pair[1] < 0.001)
            );
            last = left[479];
        }
        let down = 20.0 * (last / before).log10();
        assert!((down + 10.0).abs() < 0.1, "{down} dB after 80 ms");
        for _ in 0..200 {
            last = hear(false)[959];
        }
        assert!((last - before).abs() < 1e-3, "{last} after {before}");
    }

    /// 10 ms of a 1 kHz tone at about −12 dBFS RMS, as a stream's decoder hands it over.
    fn tone_block(block: usize) -> Vec<i16> {
        (0..480)
            .flat_map(|frame| {
                let time = (block * 480 + frame) as f32 / 48_000.0;
                let sample =
                    (0.35 * (std::f32::consts::TAU * 1000.0 * time).sin() * 32767.0) as i16;
                [sample, sample]
            })
            .collect()
    }

    #[test]
    fn a_loud_stream_is_evened_out_only_while_that_is_on() {
        let surfaces = Surfaces::default();
        let generation = surfaces.get(0).begin();
        surfaces.get(0).set_volume(0.5);
        let mut block = 0;
        // Plays `seconds` of the tone; returns the last block's gain over what arrived, and
        // what the log was told.
        let mut play = |surfaces: &Surfaces, seconds: usize| {
            let mut last = (0.0, None);
            for _ in 0..seconds * 100 {
                surfaces
                    .get(0)
                    .publish_audio(generation, &tone_block(block));
                block += 1;
                let mut stereo = [0.0; 960];
                let mut told = None;
                let mut heard = Vec::new();
                surfaces.mix_audio(&mut stereo, |slot, samples, played| {
                    assert_eq!(slot, 0);
                    heard.extend_from_slice(samples);
                    told = Some(played);
                });
                // The first blocks wait until enough is queued.
                if told.is_none() {
                    continue;
                }
                let level = |samples: &[f32]| {
                    let energy: f32 = samples.iter().map(|s| s * s).sum();
                    (energy / samples.len() as f32).sqrt()
                };
                let arrived = 0.35 * std::f32::consts::FRAC_1_SQRT_2;
                assert!(
                    (level(&heard) - arrived).abs() < 1e-3,
                    "as it arrived, before any gain"
                );
                last = (level(&stereo) / level(&heard), told);
            }
            last
        };
        let (gain, told) = play(&surfaces, 1);
        assert!(
            (gain - 0.5).abs() < 1e-6,
            "off: only the stream's volume, {gain}"
        );
        assert_eq!(told.unwrap().evened, None);
        assert_eq!(told.unwrap().volume, 0.5);

        surfaces.get(0).set_even_out(true);
        let (gain, told) = play(&surfaces, 3);
        let evened = told.unwrap().evened.unwrap();
        assert!(evened < -6.0, "a loud stream is turned down: {evened} dB");
        let expected = 0.5 * 10f32.powf(evened / 20.0);
        assert!((gain - expected).abs() < 1e-3, "{gain} against {expected}");

        // Off again, it eases back to its own level rather than jumping there.
        surfaces.get(0).set_even_out(false);
        let (gain, told) = play(&surfaces, 1);
        assert!(gain > expected && gain < 0.5, "{gain}");
        assert_eq!(told.unwrap().evened, None);
        let (gain, _) = play(&surfaces, 5);
        assert!((gain - 0.5).abs() < 1e-6, "{gain}");

        // A new watch on the slot learns its level anew.
        surfaces.get(0).set_even_out(true);
        let _ = play(&surfaces, 2);
        let next = surfaces.get(0).begin();
        assert!(next > generation);
        assert_eq!(surfaces.get(0).audio.lock().unwrap().leveler.gain_db(), 0.0);
    }

    #[test]
    fn a_loud_moment_in_a_boosted_stream_stays_under_full_scale() {
        let surfaces = Surfaces::default();
        let generation = surfaces.get(0).begin();
        surfaces.get(0).set_even_out(true);
        let mut peak = 0f32;
        for block in 0..350 {
            // Three seconds 40 dB under the tone, then the tone: 0.35 in each sample.
            let tone = tone_block(block);
            let quiet = tone.iter().map(|sample| sample / 100);
            let pcm: Vec<i16> = if block < 300 { quiet.collect() } else { tone };
            surfaces.get(0).publish_audio(generation, &pcm);
            let mut stereo = [0.0; 960];
            surfaces.mix_audio(&mut stereo, |_, _, _| {});
            if block > 300 {
                peak = stereo
                    .iter()
                    .fold(peak, |peak, sample| peak.max(sample.abs()));
            }
        }
        let boost = surfaces.get(0).audio().leveler.gain();
        assert!(boost > 5.0, "{boost}");
        assert!((0.6..0.75).contains(&peak), "{peak}");
    }

    #[test]
    fn two_streams_of_one_publisher_keep_their_own_volumes() {
        let mut view = View::default();
        for (slot, id) in ["a", "b"].into_iter().enumerate() {
            let generation = view.surfaces.get(slot).begin();
            view.update(Event::State {
                generation,
                slot,
                stream: StreamInfo {
                    has_audio: true,
                    ..info(id, 7)
                },
                phase: Phase::Receiving,
                detail: String::new(),
            });
        }
        view.toggle_mute("b");
        assert_eq!((view.volume("a"), view.volume("b")), (100, 0));
        assert_eq!(view.surfaces.get(0).volume(), 1.0);
        assert_eq!(view.surfaces.get(1).volume(), 0.0);
        view.set_volume("a", 40);
        assert_eq!(view.surfaces.get(0).volume(), 0.4);
        assert_eq!(
            view.surfaces.get(1).volume(),
            0.0,
            "the muted one stays muted"
        );
        let heard: Vec<_> = view
            .heard_from(7)
            .map(|(watch, volume)| (watch.stream.id.as_str(), volume))
            .collect();
        assert_eq!(heard, [("a", 40), ("b", 0)]);
        assert_eq!(view.heard_from(8).count(), 0);

        // A later state of one stream keeps that stream's own volume.
        let generation = view.watching[1].generation;
        view.update(Event::State {
            generation,
            slot: 1,
            stream: info("b", 7),
            phase: Phase::Receiving,
            detail: "again".into(),
        });
        assert_eq!(view.surfaces.get(1).volume(), 0.0);
        view.toggle_mute("b");
        assert_eq!(view.volume("b"), 100);
        assert_eq!(view.surfaces.get(1).volume(), 1.0);
        assert_eq!(view.volume("a"), 40);

        // Starting muted remembers the volume to come back to.
        view.start_muted("a", 60);
        assert_eq!(view.surfaces.get(0).volume(), 0.0);
        view.toggle_mute("a");
        assert_eq!(view.volume("a"), 60);
    }

    #[test]
    fn each_stream_is_evened_out_on_its_own_until_the_setting_changes() {
        let mut view = View::default();
        let evened = |view: &View| [0, 1].map(|slot| view.surfaces.get(slot).even_out());
        receiving(&mut view, "a", 0);
        receiving(&mut view, "b", 1);
        assert_eq!(evened(&view), [false, false], "the setting is off");

        view.toggle_even_out("b");
        assert!(view.evened("b") && !view.evened("a"));
        assert_eq!(evened(&view), [false, true]);
        // A later state of the stream keeps what its button said.
        let generation = view.watching[1].generation;
        view.update(Event::State {
            generation,
            slot: 1,
            stream: info("b", 7),
            phase: Phase::Receiving,
            detail: "again".into(),
        });
        assert_eq!(evened(&view), [false, true]);

        // Turning the setting on evens out every stream, and a new one starts that way.
        view.surfaces.set_even_out(true);
        view.follow_even_out();
        assert_eq!(evened(&view), [true, true]);
        receiving(&mut view, "c", 2);
        assert!(view.surfaces.get(2).even_out());
        view.toggle_even_out("a");
        assert_eq!(evened(&view), [false, true]);
        assert!(view.evened("c"));

        // Off again, every stream follows, the one switched by its button too.
        view.surfaces.set_even_out(false);
        view.follow_even_out();
        assert_eq!(evened(&view), [false, false]);
        assert!(!view.surfaces.get(2).even_out());
        assert!(!view.evened("a"));
    }

    fn info(id: &str, publisher: u16) -> StreamInfo {
        StreamInfo {
            id: id.into(),
            publisher,
            name: "Window".into(),
            viewers: 1,
            has_audio: false,
            server_relayed: false,
        }
    }

    fn receiving(view: &mut View, id: &str, slot: usize) -> u64 {
        let generation = view.surfaces.get(slot).begin();
        view.update(Event::State {
            generation,
            slot,
            stream: info(id, 7),
            phase: Phase::Receiving,
            detail: String::new(),
        });
        generation
    }

    #[test]
    fn a_stream_put_away_never_leaves_the_stage_empty() {
        let shown = |view: &View| -> Vec<String> {
            view.shown().map(|watch| watch.stream.id.clone()).collect()
        };
        let mut view = View::default();
        for (slot, id) in ["a", "b", "c"].into_iter().enumerate() {
            receiving(&mut view, id, slot);
        }
        view.focus("a");
        view.hide("a");
        assert_eq!(shown(&view), ["a", "b", "c"], "the large one stays");
        view.hide("b");
        assert_eq!(shown(&view), ["a", "c"]);
        // In the grid too, until one is left, which has the stage to itself.
        view.show_grid();
        assert_eq!(shown(&view), ["a", "c"]);
        view.hide("c");
        assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("a"));
        view.hide("a");
        assert_eq!(shown(&view), ["a"]);
        // The last one showing ends: the others come out, and stay out when one joins.
        view.forget("a");
        assert_eq!(shown(&view), ["b", "c"]);
        receiving(&mut view, "d", 0);
        assert_eq!(shown(&view), ["b", "c", "d"]);
        // With one large and one away, its end makes the one that shows large.
        view.focus("b");
        view.hide("c");
        view.forget("b");
        assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("d"));
        // Making one large that is away shows it.
        view.focus("c");
        assert!(!view.is_hidden("c"));
    }

    #[test]
    fn a_watch_that_broke_off_keeps_its_place_but_not_its_surface() {
        let mut view = View::default();
        let first = receiving(&mut view, "a", 0);
        receiving(&mut view, "b", 1);
        view.focus("a");
        let failed = |generation| Event::State {
            generation,
            slot: 0,
            stream: info("a", 7),
            phase: Phase::Failed,
            detail: String::new(),
        };
        assert!(view.broke_off(&failed(first)));
        assert!(!view.broke_off(&failed(first + 100)), "some other watch");
        view.hold("a");
        assert_eq!(view.watching("a").unwrap().label(), "Reconnecting");
        assert_eq!(view.focused.as_deref(), Some("a"), "still the large one");
        assert_eq!(view.held().count(), 1);

        // Its slot goes to another stream meanwhile, which its volume must not touch.
        let other = receiving(&mut view, "c", 0);
        view.set_volume("a", 30);
        view.toggle_even_out("a");
        assert_eq!(view.surfaces.get(0).volume(), 1.0);
        assert!(!view.surfaces.get(0).even_out());
        view.surfaces.get(0).publish(
            other,
            Image {
                width: 1,
                height: 1,
                pixels: vec![0; 4],
            },
            0.0,
        );
        view.sync_frame();
        assert!(view.watching("a").unwrap().frame.is_none());

        // The next try takes the place over, with the volume you gave it meanwhile.
        let again = view.surfaces.get(2).begin();
        let state = |phase| Event::State {
            generation: again,
            slot: 2,
            stream: info("a", 7),
            phase,
            detail: String::new(),
        };
        view.update(state(Phase::Requesting));
        assert_eq!(view.held().count(), 0);
        assert_eq!(view.watching("a").unwrap().label(), "Reconnecting");
        assert!((view.surfaces.get(2).volume() - 0.3).abs() < 1e-6);
        assert!(view.surfaces.get(2).even_out());
        view.update(state(Phase::Receiving));
        assert_eq!(
            view.watching("a").unwrap().label(),
            Phase::Receiving.label()
        );
        assert_eq!(view.focused.as_deref(), Some("a"));
    }

    #[test]
    fn a_streamer_who_took_time_to_answer_let_you_in_by_hand() {
        let mut view = View::default();
        let generation = view.surfaces.get(0).begin();
        let state = |phase| Event::State {
            generation,
            slot: 0,
            stream: info("a", 7),
            phase,
            detail: String::new(),
        };
        view.update(state(Phase::Requesting));
        view.update(state(Phase::Negotiating));
        assert!(!view.watching[0].comeback.by_hand, "answered at once");
        view.update(state(Phase::Requesting));
        view.watching[0].comeback.asked = Instant::now().checked_sub(ANSWERS_BY_ITSELF);
        view.update(state(Phase::Negotiating));
        // The connection coming up is no second answer.
        view.update(state(Phase::Negotiating));
        assert!(view.watching[0].comeback.by_hand);
    }

    #[test]
    fn the_view_tracks_the_newest_frame_and_wakes_for_every_shown_upload() {
        let mut view = View::default();
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = wakes.clone();
        view.surfaces.set_waker(Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));
        let generation = receiving(&mut view, "a", 0);
        let surface = view.surfaces.get(0).clone();
        let image = |w: u32, h: u32| Image {
            width: w,
            height: h,
            pixels: vec![255; (w * h * 4) as usize],
        };
        let (reshaped, fresh) = (
            Synced {
                reshaped: true,
                fresh: true,
            },
            Synced {
                reshaped: false,
                fresh: true,
            },
        );
        assert_eq!(
            view.sync_frame(),
            Synced::default(),
            "No picture before the first frame"
        );
        surface.publish(generation, image(4, 2), 0.0);
        assert_eq!(
            view.sync_frame(),
            reshaped,
            "The first frame shows the picture"
        );
        assert_eq!(surface.latest().map(|f| (f.width, f.height)), Some((4, 2)));
        for _ in 0..3 {
            surface.publish(generation, image(4, 2), 0.0);
        }
        assert_eq!(
            view.sync_frame(),
            fresh,
            "Same-shape frames ask for a frame, not the view"
        );
        assert_eq!(
            view.sync_frame(),
            Synced::default(),
            "A picture is painted once"
        );
        assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 4);
        surface.publish(generation, image(2, 4), 0.0);
        assert_eq!(view.sync_frame(), reshaped);
        assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 5);
        // Off screen, only a change of shape wakes the window, and nothing asks for a frame.
        surface.set_shown(false);
        surface.publish(generation, image(2, 4), 0.0);
        assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 5);
        assert_eq!(view.sync_frame(), Synced::default());
        surface.publish(generation, image(4, 2), 0.0);
        assert_eq!(wakes.load(std::sync::atomic::Ordering::Relaxed), 6);
        assert_eq!(
            view.sync_frame(),
            Synced {
                reshaped: true,
                fresh: false,
            }
        );
        surface.set_shown(true);
        // A stale end leaves the session's pictures; its own end frees them.
        surface.end(generation + 1000);
        assert!(surface.latest().is_some());
        view.clear_picture();
        assert!(view.watching.is_empty());
        assert_eq!(surface.latest(), None);
        assert!(surface.state.lock().unwrap().picture.is_none());
        surface.publish(generation, image(4, 2), 0.0);
        assert_eq!(
            view.sync_frame(),
            Synced::default(),
            "A closed session cannot bring the picture back"
        );
    }

    #[test]
    fn several_streams_play_side_by_side_and_one_can_take_the_stage() {
        let mut view = View::default();
        let a = receiving(&mut view, "a", 0);
        let b = receiving(&mut view, "b", 1);
        assert_ne!(a, b, "Generations are unique across surfaces");
        assert_eq!(view.watching.len(), 2);
        assert_eq!(
            view.stage().map(|w| w.generation),
            Some(a),
            "The second starts small"
        );
        view.show_grid();
        assert!(view.stage().is_none(), "Two streams share the stage");
        view.focus("b");
        assert_eq!(view.stage().map(|w| w.generation), Some(b));
        view.surfaces.get(0).publish(
            a,
            Image {
                width: 2,
                height: 2,
                pixels: vec![0; 16],
            },
            0.0,
        );
        assert!(view.sync_frame().reshaped);
        assert!(view.watching[0].frame.is_some() && view.watching[1].frame.is_none());
        view.forget("b");
        assert!(view.focused.is_none());
        assert_eq!(view.stage().map(|w| w.generation), Some(a));
        // A late state from the forgotten stream can't bring it back.
        view.update(Event::State {
            generation: b,
            slot: 1,
            stream: info("b", 7),
            phase: Phase::Receiving,
            detail: String::new(),
        });
        assert_eq!(view.watching.len(), 1);
    }

    #[test]
    fn your_own_pictures_join_the_stage_without_counting_as_watched() {
        let mut view = View::default();
        let watched = view.surfaces.get(0).begin();
        let slot = MAX_WATCHES;
        let own = view.surfaces.get(slot).begin();
        assert!(own > watched);
        let share = |shown: Option<(usize, u64)>| publishing::Status {
            key: 3,
            active: true,
            source: "Camera".into(),
            shown,
            ..Default::default()
        };
        view.update(Event::Publishing(share(Some((slot, own)))));
        assert_eq!(view.watching.len(), 1);
        assert_eq!(view.watched(), 0);
        assert_eq!(
            view.stage().and_then(|w| w.own),
            Some(3),
            "it fills the stage alone"
        );
        // A watch started before it still arrives: hiding or showing it stops nothing.
        view.update(Event::State {
            generation: watched,
            slot: 0,
            stream: info("a", 7),
            phase: Phase::Receiving,
            detail: String::new(),
        });
        assert_eq!(view.watched(), 1);
        view.focused = Some(View::own_id(3));
        view.clear_picture();
        assert_eq!(view.watched(), 0);
        assert_eq!(view.watching.len(), 1, "Stop All leaves your own picture");
        view.update(Event::Publishing(share(None)));
        assert!(view.watching.is_empty());
        assert!(view.focused.is_none());
        view.update(Event::Publishing(share(Some((slot, own)))));
        view.update(Event::Publishing(publishing::Status {
            key: 3,
            ..Default::default()
        }));
        assert!(
            view.watching.is_empty(),
            "an ended share takes its picture along"
        );
        assert!(!view.sharing.active());
    }

    #[test]
    fn a_stream_that_joins_starts_small_unless_you_chose_the_grid() {
        let large = |view: &View| view.stage().map(|w| w.stream.id.clone());
        let mut view = View::default();
        receiving(&mut view, "a", 0);
        view.others_hidden = true;
        receiving(&mut view, "b", 1);
        assert_eq!(large(&view).as_deref(), Some("a"));
        assert!(!view.others_hidden, "the one that joined shows");
        receiving(&mut view, "c", 2);
        assert_eq!(large(&view).as_deref(), Some("a"));
        // The grid, once chosen, outlasts a stream that ends and comes back.
        view.show_grid();
        view.forget("b");
        view.forget("c");
        assert_eq!(large(&view).as_deref(), Some("a"), "alone on the stage");
        receiving(&mut view, "b", 1);
        assert_eq!(large(&view), None, "the grid again");
        // Until one is made large.
        view.focus("b");
        view.forget("a");
        view.forget("b");
        receiving(&mut view, "d", 0);
        receiving(&mut view, "e", 1);
        assert_eq!(large(&view).as_deref(), Some("d"));
    }

    #[test]
    fn the_only_stream_ending_takes_the_fold_with_it() {
        let mut view = View::default();
        receiving(&mut view, "a", 0);
        assert_eq!(view.focused, None, "large without being made so");
        view.others_hidden = true;
        view.forget("a");
        receiving(&mut view, "b", 0);
        assert!(
            !view.others_hidden,
            "nothing was folded away around this one"
        );
    }

    #[test]
    fn a_stream_that_joined_during_full_screen_is_small_after_it() {
        let mut view = View::default();
        receiving(&mut view, "a", 0);
        let before = view.arrangement();
        view.focus("a");
        view.others_hidden = true;
        receiving(&mut view, "b", 1);
        assert!(view.others_hidden, "full screen keeps to its stream");
        view.arrange(before);
        assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("a"));
        assert!(!view.others_hidden);
    }

    #[test]
    fn the_large_stream_ending_hands_the_stage_to_the_next() {
        let mut view = View::default();
        for (slot, id) in ["a", "b", "c"].into_iter().enumerate() {
            receiving(&mut view, id, slot);
        }
        view.focus("b");
        view.others_hidden = true;
        view.forget("b");
        assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("a"));
        assert!(
            !view.others_hidden,
            "they were hidden for the one that ended"
        );
        view.forget("a");
        assert_eq!(view.focused, None, "one left needs no focus");
        assert_eq!(view.stage().map(|w| w.stream.id.as_str()), Some("c"));
    }

    #[test]
    fn an_arrangement_comes_back_unless_its_large_stream_ended() {
        let mut view = View::default();
        for (slot, id) in ["a", "b", "c"].into_iter().enumerate() {
            receiving(&mut view, id, slot);
        }
        view.show_grid();
        let grid = view.arrangement();
        view.focus("c");
        view.focus("a");
        view.others_hidden = true;
        view.arrange(grid.clone());
        assert_eq!(view.arrangement(), grid);
        view.focus("b");
        view.others_hidden = true;
        let alone = view.arrangement();
        view.forget("b");
        view.arrange(alone);
        assert_eq!(view.focused.as_deref(), Some("a"), "still one large");
        assert!(!view.others_hidden);
    }

    #[test]
    fn each_stream_mixes_at_its_own_volume() {
        let surfaces = Surfaces::default();
        let a = surfaces.get(0).begin();
        let b = surfaces.get(1).begin();
        surfaces.get(0).publish_audio(a, &[16384; 4 * 960]);
        surfaces.get(1).publish_audio(b, &[16384; 4 * 960]);
        surfaces.get(1).set_volume(0.5);
        let mut mixed = [0.0; 960];
        surfaces.mix_audio(&mut mixed, |_, _, _| {});
        // The block fades in, so its last frame is at full volume.
        assert!(mixed[958..].iter().all(|s| (s - 0.75).abs() < 1e-3));
    }

    #[test]
    fn latest_frame_replaces_backlog_and_rejects_closed_or_old_sessions() {
        let surface = Surface::default();
        let frame = || Image {
            width: 1,
            height: 1,
            pixels: vec![0, 0, 0, 255],
        };
        let first = surface.begin();
        surface.publish(first, frame(), 0.0);
        surface.publish(first, frame(), 0.0);
        assert_eq!(surface.latest().unwrap().sequence, 2);
        assert!(surface.take().is_some());
        assert!(surface.take().is_none());
        let second = surface.begin();
        surface.publish(first, frame(), 0.0);
        surface.end(first);
        surface.publish(second, frame(), 0.0);
        assert_eq!(surface.latest().unwrap().generation, second);
        surface.end(second);
        surface.publish(second, frame(), 0.0);
        assert!(surface.latest().is_none());
    }

    #[test]
    fn stopped_and_previous_receivers_cannot_replace_the_current_picture_or_stats() {
        let mut view = View::default();
        view.update(Event::State {
            generation: 20,
            slot: 0,
            stream: info("stream", 7),
            phase: Phase::Receiving,
            detail: String::new(),
        });
        view.update(Event::Stats {
            generation: 10,
            stats: Stats {
                packets: 99,
                ..Default::default()
            },
        });
        view.update(Event::State {
            generation: 10,
            slot: 0,
            stream: info("stream", 7),
            phase: Phase::Failed,
            detail: "Old session".into(),
        });
        assert_eq!(view.watching[0].phase, Phase::Receiving);
        assert_eq!(view.watching[0].stats.packets, 0);
        view.update(Event::State {
            generation: 20,
            slot: 0,
            stream: info("stream", 7),
            phase: Phase::Stopped,
            detail: "Stopped".into(),
        });
        view.update(Event::Stats {
            generation: 20,
            stats: Stats {
                packets: 99,
                ..Default::default()
            },
        });
        assert!(!view.active());
    }
}
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod camera;
