//! The streams as the page has them: watched, large or small, hidden, and how loud each is.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use super::draw::Next;
use super::surface::{Frame, Surface, Surfaces, Synced};
use super::{Event, MAX_SHARES, MAX_VOLUME, MAX_WATCHES, Phase, Stats, StreamInfo, publishing};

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
    pub(super) asked: Option<Instant>,
    /// The streamer let you in by hand, so every request to watch asks them.
    pub by_hand: bool,
    /// It broke off, and no picture has arrived since.
    under_way: bool,
    /// Nothing runs until the next try, and its slot may show another stream meanwhile.
    waiting: bool,
}

/// An app that admits viewers by itself answers well within this; a person takes longer.
pub(super) const ANSWERS_BY_ITSELF: Duration = Duration::from_millis(1500);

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
    /// The volume a stream had before you last turned it, and when that last moved it. Turned
    /// down to nothing, it comes back at that one.
    turned: std::collections::HashMap<String, (u16, Instant)>,
    /// Streams evened out, or not, by their own button, by stream ID. The others do as
    /// Settings > Streaming > Even out streams says.
    evened: std::collections::HashMap<String, bool>,
    /// Generations stopped from this window, so a late state from them can't bring them back.
    stopped: u64,
    /// What had happened to the marks on each picture when the window last asked
    /// ([`Self::sync_marks`]).
    marks: [u64; SLOTS],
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
            turned: std::collections::HashMap::new(),
            evened: std::collections::HashMap::new(),
            stopped: 0,
            marks: [0; SLOTS],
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
                let back = self.back_at(stream);
                self.set_volume(stream, back);
            }
            volume => {
                self.set_volume(stream, 0);
                self.unmuted.insert(stream.to_owned(), volume);
            }
        }
    }
    /// The volume a silent stream comes back at: what it had when it was muted, or before it was
    /// turned down to nothing.
    pub fn back_at(&self, stream: &str) -> u16 {
        let turned = self.turned.get(stream).map(|(before, _)| *before);
        self.unmuted
            .get(stream)
            .copied()
            .or(turned)
            .filter(|volume| *volume > 0)
            .unwrap_or(100)
    }
    /// Turns a stream to `percent`, as the slider, the wheel and the keys do, in one step of
    /// several: those close to each other count as one turn.
    pub fn turn(&mut self, stream: &str, percent: u16, now: Instant) {
        const ONE_TURN: std::time::Duration = std::time::Duration::from_secs(1);
        let before = match self.turned.get(stream) {
            Some((before, last))
                if self.volume(stream) == 0 && !self.muted(stream)
                    || now.saturating_duration_since(*last) < ONE_TURN =>
            {
                *before
            }
            _ if self.muted(stream) => self.back_at(stream),
            _ => self.volume(stream),
        };
        self.turned.insert(stream.to_owned(), (before, now));
        self.set_volume(stream, percent);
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
            // The app notes what ran, to take it up again. What is drawn is on the surfaces.
            Event::Lost | Event::Drawing => {}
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

    /// When the window has to paint again for what is drawn on the streams it shows: at once
    /// after a change, and while something fades.
    pub fn sync_marks(&mut self, now: Instant) -> Next {
        let mut next = Next::Never;
        for (surface, seen) in self.surfaces.all().iter().zip(&mut self.marks) {
            if !surface.shown() {
                continue;
            }
            let (changes, by_itself) = surface.sheet().next(now);
            next = next.min(by_itself);
            if std::mem::replace(seen, changes) != changes {
                next = Next::Now;
            }
        }
        next
    }
}
