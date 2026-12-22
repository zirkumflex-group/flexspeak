mod adapters;
#[cfg(target_os = "ios")]
pub mod broadcast;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod games;
pub mod health;
#[cfg(target_os = "windows")]
mod process_audio;
mod protocol;
mod publish_media;
pub mod publishing;
mod rtc;
mod session;
mod signals;
#[cfg(target_os = "windows")]
mod wgc;
pub use publish_media::Live as LiveShare;
pub use publish_media::quick_sources as quick_share_sources;
#[cfg(target_os = "macos")]
pub use publish_media::request_system_audio_access;
pub use publish_media::sources as share_sources;
pub use publish_media::still as share_still;

pub(crate) use rtc::Output as MediaEvent;
pub use session::{Session, ended_as_expected, publisher_said_no};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub const AVAILABLE: bool = cfg!(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "ios"
));
pub const MAX_SDP_BYTES: usize = 64 * 1024;
pub const MAX_CANDIDATES: usize = 256;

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
            Self::Requesting => "Waiting for the publisher",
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
}

/// A watched stream's video on the way in: what went missing and what was done about it.
/// Totals since the watch began, except `jitter_ms` and `rtt_ms`.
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
    /// Freezes the receiver counted, and how long they lasted together.
    pub freezes: u32,
    pub freeze_seconds: f64,
    /// Packet arrival jitter, and the round trip to the streamer.
    pub jitter_ms: f64,
    pub rtt_ms: f64,
}

#[derive(Debug, Clone)]
pub enum Event {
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
    /// The other streams are tucked away so the one on the stage fills the pane; a tab at its
    /// foot brings them back.
    pub others_hidden: bool,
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
            None if self.watching.len() == 1 => self.watching.first(),
            None => None,
        }
    }
    /// Makes a watched stream the large one. From the grid the others line up around it; with
    /// one large already, the two trade places, so nothing else on the stage moves and the same
    /// click again trades them back.
    pub fn focus(&mut self, id: &str) {
        if self.watching(id).is_none() || self.focused.as_deref() == Some(id) {
            return;
        }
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
            .or_else(|| self.watches().next())
            .or_else(|| self.watching.first())
            .map(|watch| watch.stream.id.clone());
        if let Some(id) = id {
            self.focus(&id);
        }
    }
    /// Back to the grid, with every stream showing and where it was before one was made large.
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
        let Some(id) = self.focused.take() else {
            return;
        };
        if self.watching(&id).is_some() {
            self.focused = Some(id);
            return;
        }
        self.others_hidden = false;
        if self.watching.len() > 1 {
            let next = self.watches().next().or_else(|| self.watching.first());
            self.focused = next.map(|watch| watch.stream.id.clone());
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
        let large = self.watches().next().or_else(|| self.watching.first());
        if let Some(id) = large.map(|watch| watch.stream.id.clone()) {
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
        if let Some(watch) = self
            .watching
            .iter()
            .find(|watch| watch.own.is_none() && watch.stream.id == stream)
        {
            self.surfaces
                .get(watch.slot)
                .set_volume(f32::from(percent) / 100.0);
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
        if let Some(watch) = self
            .watching
            .iter()
            .find(|watch| watch.own.is_none() && watch.stream.id == stream)
        {
            self.surfaces.get(watch.slot).set_even_out(on);
        }
    }
    /// Every stream does as Settings > Streaming > Even out streams says again, as it was just
    /// changed, the ones switched by their own button too.
    pub fn follow_even_out(&mut self) {
        self.evened.clear();
        let on = self.surfaces.even_out();
        for watch in self.watches() {
            self.surfaces.get(watch.slot).set_even_out(on);
        }
    }
    pub fn reset(&mut self) {
        self.sharing.shares.clear();
        self.sharing.editing = None;
        self.clear_picture();
        self.sync_own();
        self.catalog.clear();
        self.streamers.clear();
        self.notice.clear();
        self.share_open = false;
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
    pub fn update(&mut self, event: Event) {
        match event {
            Event::Publishing(status) => {
                self.sharing.update(status);
                self.sync_own();
            }
            Event::Catalog(catalog) => self.catalog = catalog,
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
                let entry = Watching {
                    stream,
                    slot,
                    generation,
                    phase,
                    detail,
                    stats: Stats::default(),
                    frame: None,
                    own: None,
                };
                match index {
                    Some(index) if self.watching[index].generation == generation => {
                        let watch = &mut self.watching[index];
                        watch.stream = entry.stream;
                        watch.phase = phase;
                        watch.detail = entry.detail;
                    }
                    Some(index) => self.watching[index] = entry,
                    None => {
                        self.watching.push(entry);
                        self.start_small();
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
}

impl Default for Surfaces {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| Arc::new(Surface::default())),
            even_out: AtomicBool::new(false),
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
}

/// Stream audio, apart from the pictures: the voice tick that mixes it never waits behind a
/// frame copy.
struct AudioState {
    generation: u64,
    active: bool,
    samples: std::collections::VecDeque<[f32; 2]>,
    disabled: bool,
    /// This stream's level and the gain evening it out, learned anew for each watch.
    leveler: crate::leveler::Leveler,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            generation: 0,
            active: false,
            samples: Default::default(),
            disabled: false,
            leveler: crate::leveler::Leveler::new(crate::leveler::STREAMS),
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

/// One latest frame, never a queue of image buffers. Old sessions cannot publish into new ones.
#[derive(Default)]
pub struct Surface {
    state: Mutex<SurfaceState>,
    audio: Mutex<AudioState>,
    waker: Mutex<Option<rune::Waker>>,
    volume: Volume,
    /// This stream's sound is brought to one level with the others (`crate::leveler::STREAMS`).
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
    /// Wakes the window for each new planar upload.
    pub fn set_waker(&self, waker: rune::Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }
    /// This stream's playback volume, 0–3, on top of the app's playback volume. The playback
    /// mix eases what goes past full scale back in (see `audio::soft_limit`).
    pub fn set_volume(&self, volume: f32) {
        let most = f32::from(MAX_VOLUME) / 100.0;
        self.volume
            .0
            .store(volume.clamp(0.0, most).to_bits(), Ordering::Relaxed);
    }
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.0.load(Ordering::Relaxed))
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
        let mut audio = self.audio.lock().unwrap();
        audio.generation = generation;
        audio.active = true;
        audio.samples.clear();
        audio.leveler = crate::leveler::Leveler::new(crate::leveler::STREAMS);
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
        let mut audio = self.audio.lock().unwrap();
        if audio.generation == generation {
            audio.active = false;
            audio.samples = Default::default();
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
            // Where a chroma sample lies in its row, by plane format.
            let ([(y, sy), (u, su), (v, sv)], step) = match picture.planes() {
                PlaneData::I420(planes) => (planes, 1),
                PlaneData::Nv12([luma, (uv, stride)]) => {
                    ([luma, (uv, stride), (&uv[1..], stride)], 2)
                }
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
            state.image = Some(Image {
                width,
                height,
                pixels,
            });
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
    /// Synthetic scene pictures take the same GPU path as received video.
    pub fn publish(&self, generation: u64, image: Image, rotation: f32) {
        let (w, h) = (image.width as usize, image.height as usize);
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
                    [image.pixels[i], image.pixels[i + 1], image.pixels[i + 2]].map(i32::from);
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
                            *sum += i32::from(image.pixels[(yy * w + xx) * 4 + c]);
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
        self.publish_planes(
            generation,
            (image.width, image.height),
            Arc::new(Packed {
                planes,
                strides: [w, cw, cw],
            }),
            rotation,
        );
        #[cfg(test)]
        {
            let mut state = self.state.lock().unwrap();
            if state.active && state.generation == generation {
                state.image = Some(image);
            }
        }
    }
    /// The newest frame's description, if a session is showing one.
    pub fn latest(&self) -> Option<Frame> {
        self.state.lock().unwrap().frame
    }
    /// The newest decoded image, once. Test builds keep a copy for checking decoded pixels.
    #[cfg(test)]
    pub fn take(&self) -> Option<Image> {
        self.state.lock().unwrap().image.take()
    }
    pub fn set_audio_enabled(&self, enabled: bool) {
        let mut audio = self.audio.lock().unwrap();
        audio.disabled = !enabled;
        if !enabled {
            audio.samples.clear();
        }
    }
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "ios", test))]
    pub fn publish_audio(&self, generation: u64, pcm: &[i16]) {
        let mut audio = self.audio.lock().unwrap();
        if !audio.active || audio.generation != generation || audio.disabled {
            return;
        }
        for frame in pcm.as_chunks::<2>().0 {
            if audio.samples.len() == 3840 {
                audio.samples.pop_front();
            }
            audio
                .samples
                .push_back([f32::from(frame[0]) / 32768.0, f32::from(frame[1]) / 32768.0]);
        }
    }
    /// Adds what has arrived of this stream's audio, up to `stereo`'s length, at its volume and,
    /// while it is evened out, at the gain evening it out; that gain then rests back to none.
    fn mix_audio(
        &self,
        stereo: &mut [f32],
        heard: &mut dyn FnMut(&[f32], crate::voice_levels::Played),
    ) {
        let even_out = self.even_out.load(Ordering::Relaxed);
        let mut audio = self.audio.lock().unwrap();
        if !audio.active || audio.disabled {
            return;
        }
        let AudioState {
            samples, leveler, ..
        } = &mut *audio;
        let frames = samples.len().min(stereo.len() / 2);
        if frames == 0 {
            return;
        }
        // The queue may wrap: its oldest frames come in up to two pieces.
        let (front, back) = samples.as_slices();
        let front = &front[..front.len().min(frames)];
        let pieces = [front, &back[..frames - front.len()]];
        let pieces = pieces.into_iter().filter(|piece| !piece.is_empty());
        for piece in pieces.clone() {
            if even_out {
                leveler.hear(piece.as_flattened());
            } else {
                leveler.rest(piece.len());
            }
        }
        let volume = self.volume();
        let played = crate::voice_levels::Played {
            volume,
            evened: even_out.then(|| leveler.gain_db()),
            music: false,
        };
        for piece in pieces {
            heard(piece.as_flattened(), played);
        }
        let gain = volume * leveler.gain();
        for (frame, [left, right]) in stereo
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(samples.drain(..frames))
        {
            frame[0] += left * gain;
            frame[1] += right * gain;
        }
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

    #[test]
    fn stream_audio_is_bounded_scoped_and_deafen_discards_backlog() {
        let surface = Surface::default();
        let first = surface.begin();
        surface.publish_audio(first, &vec![16384; 20000]);
        assert_eq!(surface.audio.lock().unwrap().samples.len(), 3840);
        let mut mixed = [0.25, -0.25];
        mix(&surface, &mut mixed);
        assert_eq!(mixed, [0.75, 0.25]);
        surface.set_audio_enabled(false);
        surface.publish_audio(first, &[16384; 4]);
        surface.set_audio_enabled(true);
        let mut silent = [0.0; 2];
        mix(&surface, &mut silent);
        assert_eq!(silent, [0.0; 2]);
        let next = surface.begin();
        surface.publish_audio(first, &[16384; 4]);
        mix(&surface, &mut silent);
        assert_eq!(silent, [0.0; 2]);
        surface.publish_audio(next, &[16384; 4]);
        surface.end(next);
        mix(&surface, &mut silent);
        assert_eq!(silent, [0.0; 2]);
    }

    #[test]
    fn a_queue_that_wrapped_mixes_in_order() {
        let surface = Surface::default();
        let generation = surface.begin();
        // Filled to the bound, then one frame more: the oldest goes and the queue wraps.
        surface.publish_audio(generation, &vec![0; 3840 * 2]);
        surface.publish_audio(generation, &[16384, -16384]);
        let mut mixed = vec![0.0; 3840 * 2];
        mix(&surface, &mut mixed);
        assert_eq!(mixed[mixed.len() - 2..], [0.5, -0.5]);
        assert!(mixed[..mixed.len() - 2].iter().all(|sample| *sample == 0.0));
        assert!(surface.audio.lock().unwrap().samples.is_empty());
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
                let pcm = tone_block(block);
                block += 1;
                surfaces.get(0).publish_audio(generation, &pcm);
                let mut stereo = [0.0; 960];
                let mut told = None;
                let mut heard = Vec::new();
                surfaces.mix_audio(&mut stereo, |slot, samples, played| {
                    assert_eq!(slot, 0);
                    heard.extend_from_slice(samples);
                    told = Some(played);
                });
                let arrived: Vec<f32> = pcm.iter().map(|s| f32::from(*s) / 32768.0).collect();
                assert_eq!(heard, arrived, "as it arrived, before any gain");
                let peak = |samples: &[f32]| samples.iter().fold(0f32, |m, s| m.max(s.abs()));
                last = (peak(&stereo) / peak(&arrived), told);
            }
            last
        };
        let (gain, told) = play(&surfaces, 1);
        assert_eq!(gain, 0.5, "off: only the stream's volume");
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
        surfaces.get(0).publish_audio(a, &[16384, 16384]);
        surfaces.get(1).publish_audio(b, &[16384, 16384]);
        surfaces.get(1).set_volume(0.5);
        let mut mixed = [0.0; 2];
        surfaces.mix_audio(&mut mixed, |_, _, _| {});
        assert_eq!(mixed, [0.75, 0.75]);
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
