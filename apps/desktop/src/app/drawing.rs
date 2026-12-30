//! Drawing on streams, for whoever has that on (`Extra::Drawing`): who may draw on what you
//! share, and the tools you draw with on what you watch. The marks themselves go from the picture
//! straight to `streaming::draw`, without a message.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::contacts::{self, Standing};
use crate::extras::Extra;
use crate::streaming::draw::{Lets, ME, Tool};
use crate::streaming::{Phase, Surface};
use crate::{App, ServerSession, Tab, ui};

#[derive(Debug, Clone)]
pub enum Msg {
    /// Viewers can draw on what you share from now on, or no longer. What they drew goes then.
    Let(bool),
    /// The other of the two, by its shortcut, while you share something they can draw on.
    Toggle,
    /// Takes away what viewers drew on one of your shares.
    Clear(u64),
    /// Draw on this stream you watch, by its ID, or stop.
    On(Option<String>),
    Tool(Tool),
    /// Opens the colours, or closes them.
    Colours(bool),
    Colour(u8),
    Undo,
    Redo,
    /// Takes away all you drew on the stream.
    ClearMine,
}

/// How long a picture says that whoever shares it has turned drawing off.
const CLOSED: Duration = Duration::from_secs(3);

impl App {
    pub(crate) fn update_drawing(&mut self, msg: Msg) {
        match msg {
            Msg::Let(on) => {
                self.drawing.open = on;
                self.save_preference(
                    |saved| saved.drawing.open = on,
                    "Whether viewers can draw applies for now but was not saved",
                );
                self.drawing_changed();
            }
            Msg::Toggle => {
                if self.extra_on(Extra::Drawing) && self.canvases().next().is_some() {
                    self.update_drawing(Msg::Let(!self.drawing.open));
                }
            }
            Msg::Clear(key) => {
                let share = self.server().streaming.sharing.share(key);
                if let Some(canvas) = share.and_then(|share| share.canvas.as_ref()) {
                    canvas.clear();
                }
            }
            Msg::On(id) => {
                self.stop_drawing();
                self.ui.drawing.closed = None;
                self.ui.drawing.on = id.filter(|id| self.can_draw(id));
            }
            Msg::Tool(tool) => {
                self.end_words();
                self.ui.drawing.tool = tool;
                self.ui.drawing.colours = false;
            }
            Msg::Colours(open) => self.ui.drawing.colours = open,
            Msg::Colour(colour) => {
                self.ui.drawing.colours = false;
                self.drawing.colour = Some(colour);
                self.save_preference(
                    |saved| saved.drawing.colour = Some(colour),
                    "Your colour applies for now but was not saved",
                );
                self.drawing_changed();
            }
            Msg::Undo | Msg::Redo | Msg::ClearMine => {
                self.end_words();
                let Some(surface) = self.drawing_on() else {
                    return;
                };
                let sheet = surface.sheet();
                match msg {
                    Msg::Undo => sheet.undo(),
                    Msg::Redo => sheet.redo(),
                    _ => sheet.clear(),
                };
            }
        }
    }

    /// What viewers of your shares can do, for a share that starts now.
    pub(super) fn viewers_draw(&self) -> Lets {
        Lets {
            offered: self.extra_on(Extra::Drawing),
            open: self.drawing.open,
        }
    }

    /// What is drawn on, of all your shares.
    fn canvases(&self) -> impl Iterator<Item = &crate::streaming::draw::Canvas> {
        (self.sessions.iter())
            .flat_map(|session| &session.streaming.sharing.shares)
            .filter_map(|share| share.canvas.as_deref())
    }

    /// Has every stream go by the switch in Settings > Extras, by who may draw and by your colour,
    /// after one of them changed.
    pub(crate) fn drawing_changed(&mut self) {
        let lets = self.viewers_draw();
        for canvas in self.canvases() {
            canvas.set(lets);
        }
        let surfaces = &self.home.streaming.surfaces;
        for surface in surfaces.all() {
            surface.sheet().set(lets.offered, self.drawing.colour);
        }
        self.bar_blocked();
        if !lets.offered {
            self.ui.drawing = ui::Drawing::default();
        }
    }

    /// Keeps the people you blocked from drawing on what you share.
    pub(crate) fn bar_blocked(&self) {
        for session in &self.sessions {
            session.bar_blocked(&self.contacts);
        }
    }

    /// The picture of a stream you watch on the server on screen, by the stream's ID, while
    /// there is a way to draw on it at all.
    fn drawable(&self, id: &str) -> Option<&Arc<Surface>> {
        let streaming = &self.server().streaming;
        let watch = streaming.watching(id).filter(|watch| {
            // Only a phone turns its picture, and none of those can be drawn on.
            let upright = (watch.frame.as_ref()).is_some_and(|frame| frame.rotation == 0.0);
            watch.own.is_none() && watch.phase == Phase::Receiving && upright
        })?;
        let surface = streaming.surfaces.get(watch.slot);
        surface.sheet().terms().map(|_| surface)
    }

    /// Whether you can draw on this stream now: whoever shares it lets you, and it has more room
    /// than the small ones beside a large one.
    pub(crate) fn can_draw(&self, id: &str) -> bool {
        let streaming = &self.server().streaming;
        let large = streaming.stage().is_none_or(|stage| stage.stream.id == id);
        let terms = || self.drawable(id)?.sheet().terms();
        self.tab == Tab::Home
            && large
            && !streaming.is_hidden(id)
            && terms().is_some_and(|terms| terms.open)
    }

    /// The picture you draw on, with the tools beside it.
    pub(crate) fn drawing_on(&self) -> Option<&Arc<Surface>> {
        self.drawable(self.ui.drawing.on.as_deref()?)
    }

    /// Puts the tools away. What you drew stays.
    pub(crate) fn stop_drawing(&mut self) {
        self.end_words();
        if let Some(surface) = self.drawing_on() {
            surface.sheet().end_line();
            surface.sheet().away();
        }
        let drawing = &mut self.ui.drawing;
        (drawing.on, drawing.hold) = (None, None);
        (drawing.colours, drawing.over) = (false, false);
    }

    /// The words you were typing on a picture stay as they are.
    pub(crate) fn end_words(&mut self) {
        self.ui.drawing.words = None;
        self.ui.drawing.aside = false;
    }

    /// Puts the tools away once their stream can't be drawn on any more, and lets go of words
    /// that whoever shares it took away while you typed them. Whether any of that changed what
    /// the window shows.
    pub(crate) fn settle_drawing(&mut self, now: Instant) -> bool {
        let said = |closed: &mut (String, Instant)| now >= closed.1;
        let mut changed = self.ui.drawing.closed.take_if(said).is_some();
        let Some(id) = self.ui.drawing.on.clone() else {
            return changed;
        };
        if !self.can_draw(&id) {
            let terms = || self.drawable(&id)?.sheet().terms();
            let closed = terms().is_some_and(|terms| !terms.open);
            self.stop_drawing();
            self.ui.drawing.closed = closed.then_some((id, now + CLOSED));
            return true;
        }
        let words = (self.ui.drawing.words.as_ref())
            .filter(|_| !self.ui.drawing.typed.text.trim().is_empty())
            .and_then(|words| words.id);
        let gone = words.zip(self.drawing_on()).is_some_and(|(id, surface)| {
            surface.sheet().look(now, |board| {
                let mine = board.person(ME).map_or(&[][..], |me| &me.marks);
                !mine.iter().any(|mark| mark.id == id)
            })
        });
        if gone {
            self.end_words();
            changed = true;
        }
        changed
    }
}

impl ServerSession {
    /// Keeps whom you blocked from drawing on what you share here.
    pub(crate) fn bar_blocked(&self, contacts: &contacts::Settings) {
        let blocked = |id: u16| {
            let channels = self.state.channels.iter();
            let mut members = channels.flat_map(|channel| &channel.members);
            let member = members.find(|member| member.id == id);
            member.is_some_and(|member| contacts.standing(&member.uid) == Some(Standing::Blocked))
        };
        for share in &self.streaming.sharing.shares {
            let Some(canvas) = &share.canvas else {
                continue;
            };
            for (id, ..) in &share.viewers {
                canvas.bar(*id, blocked(*id));
            }
        }
    }
}
