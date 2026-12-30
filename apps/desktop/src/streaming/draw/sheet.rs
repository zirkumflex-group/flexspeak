//! A watched stream's marks: what you draw on it shows here at once and goes out from here,
//! and what others drew comes in. The window, the thread that receives the stream and WebRTC's
//! own all use it, each for a moment, so drawing waits for nothing.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use tokio::sync::Notify;

use super::board::{MAX_LINE, ME};
use super::{Act, Board, Kind, Mark, News, Next, Point, Terms, shape, wire};

/// What the pointer does on a picture you draw on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Shows where you point; a click is a ring, and a line drawn with it goes by itself.
    #[default]
    Pointer,
    Pen,
    Eraser,
    Words,
}

impl Tool {
    pub const ALL: [Self; 4] = [Self::Pointer, Self::Pen, Self::Eraser, Self::Words];
}

/// Places closer than this, in pixels of the picture as you see it, are one place.
const STEP: f32 = 1.5;
/// The most steps you can take back.
const MAX_STEPS: usize = 100;

/// Something you did that can be taken back.
enum Step {
    Drew(Vec<u16>),
    Gone(Vec<Arc<Mark>>),
}

/// What waited to be sent.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outgoing {
    /// All of this arrives, in order.
    pub marks: Vec<u8>,
    /// Where the pointer is, which is old news a moment later and may get lost.
    pub pointer: Vec<u8>,
}

/// What came in.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Came {
    /// The picture looks different now.
    pub drawn: bool,
    /// And so does what the window builds for it: what you may do, or somebody's words.
    pub told: bool,
}

#[derive(Default)]
struct Inner {
    /// Which watch this is, as its [`Surface`] counts them.
    ///
    /// [`Surface`]: crate::streaming::Surface
    generation: u64,
    /// You draw on streams at all.
    wanted: bool,
    /// Whoever shares has been told that.
    said: bool,
    terms: Option<Terms>,
    /// The colour you picked, which goes for every stream.
    picked: Option<u8>,
    board: Board,
    waiting: Vec<Act>,
    point: Option<Point>,
    count: u16,
    id: u16,
    /// The line being drawn.
    line: Option<u16>,
    done: Vec<Step>,
    undone: Vec<Step>,
    /// Counts what happened to the marks.
    changes: u64,
}

#[derive(Default)]
pub struct Sheet {
    inner: Mutex<Inner>,
    /// Something waits to be sent.
    out: Notify,
}

impl Sheet {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    /// Does something to your own marks, and has it sent.
    fn change<T>(&self, change: impl FnOnce(&mut Inner, Instant) -> T) -> T {
        let done = change(&mut self.lock(), Instant::now());
        self.out.notify_one();
        done
    }

    /// Another stream is watched here from now on.
    pub fn begin(&self, generation: u64) {
        let mut inner = self.lock();
        *inner = Inner {
            generation,
            wanted: inner.wanted,
            picked: inner.picked,
            changes: inner.changes + 1,
            ..Default::default()
        };
    }

    /// The stream with this `generation` isn't watched any more, and its marks go with it.
    pub fn end(&self, generation: u64) {
        if self.lock().generation == generation {
            self.begin(0);
        }
    }

    /// Whether you draw on streams at all, and in which colour you chose to.
    pub fn set(&self, wanted: bool, picked: Option<u8>) {
        self.change(|inner, now| {
            if inner.wanted && !wanted {
                inner.clear(now);
                inner.board.clear();
                (inner.done, inner.undone) = Default::default();
            }
            inner.wanted = wanted;
            inner.picked = picked;
            inner.adopt(false, now);
        });
    }

    /// What you may do on this stream. `None` while there is no way to draw on it: whoever
    /// shares can't have that, or you don't want it.
    pub fn terms(&self) -> Option<Terms> {
        let inner = self.lock();
        inner.terms.filter(|_| inner.wanted)
    }

    pub fn colour(&self) -> u8 {
        self.lock().colour()
    }

    /// Looks at the marks, once what has faded is gone.
    pub fn look<T>(&self, now: Instant, look: impl FnOnce(&Board) -> T) -> T {
        let mut inner = self.lock();
        if inner.board.tidy(now) {
            inner.changes += 1;
        }
        look(&inner.board)
    }

    /// Different after every change to the marks.
    pub fn changes(&self) -> u64 {
        self.lock().changes
    }

    /// The same, once what has faded is gone, and when the marks look different by themselves.
    pub fn next(&self, now: Instant) -> (u64, Next) {
        let next = self.look(now, |board| board.next(now));
        (self.changes(), next)
    }

    /// Your pointer is here.
    pub fn point(&self, at: Point) {
        self.change(|inner, _| {
            if inner.open() {
                inner.point = Some(at);
            }
        });
    }

    /// Your pointer isn't on the picture any more.
    pub fn away(&self) {
        self.change(|inner, now| {
            inner.point = None;
            if inner.open() {
                let away = Act::Away { count: inner.count };
                inner.board.act(ME, &away, now);
                inner.send(away);
            }
        });
    }

    /// A click with the pointer: look here.
    pub fn ring(&self, at: Point) {
        self.change(|inner, now| {
            inner.point = None;
            inner.act(Act::Ring { at }, now);
        });
    }

    /// A line starts here. One that `fades` goes by itself.
    pub fn begin_line(&self, at: Point, fades: bool) {
        self.change(|inner, now| inner.begin_line(at, fades, now));
    }

    /// The line goes on to here, on a picture shown at this size.
    pub fn line_to(&self, at: Point, picture: [f32; 2]) {
        self.change(|inner, now| inner.line_to(at, picture, now));
    }

    pub fn end_line(&self) {
        self.change(Inner::end_line);
    }

    /// The line being drawn was none after all.
    pub fn drop_line(&self) {
        self.change(|inner, now| {
            if let Some(id) = inner.line.take() {
                inner.act(Act::Remove { ids: vec![id] }, now);
                inner
                    .done
                    .retain(|step| !matches!(step, Step::Drew(ids) if *ids == [id]));
            }
        });
    }

    /// Takes away your marks within `reach` of here. `plate` says where words stand, as only
    /// whoever shows them knows how wide they are. Whether there were any.
    pub fn erase(
        &self,
        at: Point,
        reach: f32,
        picture: [f32; 2],
        plate: impl Fn(Point, &str) -> [f32; 4],
    ) -> bool {
        self.change(|inner, now| {
            let here = at.on(picture);
            let hit = |mark: &&Arc<Mark>| match &mark.kind {
                Kind::Words { at, text } => {
                    let [left, top, right, bottom] = plate(*at, text);
                    (left - reach..=right + reach).contains(&here[0])
                        && (top - reach..=bottom + reach).contains(&here[1])
                }
                Kind::Line { fades, .. } => !fades && shape::touches(mark, here, reach, picture),
                Kind::Ring { .. } => false,
            };
            let marks = inner.mine().iter().filter(hit).cloned().collect();
            inner.remove(marks, now)
        })
    }

    /// Words stand here: new ones, or `id`'s, which now say this. Their name, for the next
    /// time. Without any text they are gone.
    pub fn words(&self, id: Option<u16>, at: Point, text: &str) -> u16 {
        self.change(|inner, now| {
            let text = wire::clean(text, super::MAX_WORDS);
            let id = id.unwrap_or_else(|| inner.next_id());
            let known = inner.mine().iter().any(|mark| mark.id == id);
            if text.trim().is_empty() {
                if known {
                    inner.act(Act::Remove { ids: vec![id] }, now);
                    inner
                        .done
                        .retain(|step| !matches!(step, Step::Drew(ids) if *ids == [id]));
                }
            } else {
                inner.act(Act::Words { id, at, text }, now);
                if !known {
                    inner.did(Step::Drew(vec![id]));
                }
            }
            id
        })
    }

    /// Takes back the last thing you did. Whether there was one.
    pub fn undo(&self) -> bool {
        self.change(|inner, now| {
            let Some(step) = inner.done.pop() else {
                return false;
            };
            let back = inner.flip(step, now);
            inner.undone.push(back);
            true
        })
    }

    /// Does again what was taken back last.
    pub fn redo(&self) -> bool {
        self.change(|inner, now| {
            let Some(step) = inner.undone.pop() else {
                return false;
            };
            let back = inner.flip(step, now);
            inner.done.push(back);
            true
        })
    }

    /// Whether there is something to take back, or to do again.
    pub fn steps(&self) -> (bool, bool) {
        let inner = self.lock();
        (!inner.done.is_empty(), !inner.undone.is_empty())
    }

    /// Takes away all your marks. Whether there were any that stay by themselves.
    pub fn clear(&self) -> bool {
        self.change(|inner, now| {
            let marks = inner
                .mine()
                .iter()
                .filter(|mark| !matches!(mark.kind, Kind::Ring { .. }))
                .cloned()
                .collect();
            inner.remove(marks, now)
        })
    }

    /// Whether you have marks on the picture that stay.
    pub fn has_mine(&self) -> bool {
        self.lock().mine().iter().any(|mark| mark.stays())
    }

    /// Takes a packet from whoever shares the stream with this `generation`.
    pub fn heard(&self, generation: u64, packet: &[u8]) -> Came {
        let mut inner = self.lock();
        if inner.generation != generation {
            return Came::default();
        }
        let now = Instant::now();
        let mut came = Came::default();
        for news in wire::news(packet) {
            inner.hear(news, now, &mut came);
        }
        if came.drawn {
            inner.changes += 1;
        }
        drop(inner);
        self.out.notify_one();
        came
    }

    /// Ends once something may wait to be sent.
    pub async fn waiting(&self) {
        self.out.notified().await;
    }

    /// There is a way to send it now.
    pub fn ready(&self) {
        self.out.notify_one();
    }

    /// Everything that waits to go to whoever shares the stream with this `generation`.
    pub fn take(&self, generation: u64) -> Outgoing {
        let mut inner = self.lock();
        let mut out = Outgoing::default();
        if inner.generation != generation {
            return out;
        }
        if inner.wanted != inner.said {
            inner.said = inner.wanted;
            wire::hello(&mut out.marks, inner.wanted);
        }
        for act in inner.waiting.drain(..) {
            act.write(&mut out.marks);
        }
        if let Some(at) = inner.point.take() {
            inner.count = inner.count.wrapping_add(1);
            let count = inner.count;
            Act::Point { count, at }.write(&mut out.pointer);
        }
        out
    }
}

impl Inner {
    fn open(&self) -> bool {
        self.wanted && self.terms.is_some_and(|terms| terms.open)
    }

    fn colour(&self) -> u8 {
        let given = self.terms.map_or(0, |terms| terms.colour);
        self.picked.unwrap_or(given)
    }

    fn mine(&self) -> &[Arc<Mark>] {
        self.board.person(ME).map_or(&[], |me| &me.marks)
    }

    fn next_id(&mut self) -> u16 {
        // Not 0, which rings have.
        self.id = self.id.checked_add(1).unwrap_or(1);
        self.id
    }

    /// Does `act` here and has it sent.
    fn act(&mut self, act: Act, now: Instant) {
        if self.open() && self.board.act(ME, &act, now) {
            self.changes += 1;
            self.send(act);
        }
    }

    /// Has `act` sent, joined with what already waits where that is about the same mark.
    fn send(&mut self, act: Act) {
        match (self.waiting.last_mut(), act) {
            (
                Some(Act::Line { id, points, .. }),
                Act::Line {
                    id: more,
                    begins: false,
                    points: next,
                    ..
                },
            ) if *id == more => points.extend(next),
            (
                Some(Act::Words { id, at, text }),
                Act::Words {
                    id: same,
                    at: to,
                    text: now,
                },
            ) if *id == same => {
                (*at, *text) = (to, now);
            }
            (_, act) => self.waiting.push(act),
        }
    }

    /// You draw in your colour from now on. Whoever shares hears of it when it is another one,
    /// or when they have just `given` you one of theirs.
    fn adopt(&mut self, given: bool, now: Instant) {
        if !self.open() {
            return;
        }
        let colour = Act::Colour(self.colour());
        let new = self.board.person(ME).is_none();
        self.board.join(ME, "", self.colour());
        if self.board.act(ME, &colour, now) || new || given {
            self.changes += 1;
            self.send(colour);
        }
    }

    fn did(&mut self, step: Step) {
        self.undone.clear();
        self.done.push(step);
        if self.done.len() > MAX_STEPS {
            self.done.remove(0);
        }
    }

    fn begin_line(&mut self, at: Point, fades: bool, now: Instant) {
        self.end_line(now);
        if !self.open() {
            return;
        }
        let id = self.next_id();
        self.line = Some(id);
        self.point = None;
        let points = vec![at];
        self.act(
            Act::Line {
                id,
                begins: true,
                fades,
                points,
            },
            now,
        );
        if !fades {
            self.did(Step::Drew(vec![id]));
        }
    }

    fn line_to(&mut self, at: Point, picture: [f32; 2], now: Instant) {
        let Some(id) = self.line else {
            return;
        };
        let line = self.mine().iter().rev().find(|mark| mark.id == id);
        let Some(Kind::Line { points, fades, .. }) = line.map(|mark| &mark.kind) else {
            // It went, by the hand of whoever shares.
            self.line = None;
            return;
        };
        let (fades, long) = (*fades, points.len() >= MAX_LINE);
        let last = points.last().copied().unwrap_or(at);
        let ([x, y], [lx, ly]) = (at.on(picture), last.on(picture));
        if (x - lx).hypot(y - ly) < STEP {
            return;
        }
        if long {
            self.begin_line(last, fades, now);
        }
        let Some(id) = self.line else {
            return;
        };
        self.act(
            Act::Line {
                id,
                begins: false,
                fades,
                points: vec![at],
            },
            now,
        );
    }

    fn end_line(&mut self, now: Instant) {
        if let Some(id) = self.line.take() {
            self.act(Act::Done { id }, now);
        }
    }

    fn clear(&mut self, now: Instant) {
        self.line = None;
        self.act(Act::Clear, now);
    }

    /// Takes these marks of yours away, which can be taken back. Whether there are any.
    fn remove(&mut self, marks: Vec<Arc<Mark>>, now: Instant) -> bool {
        if marks.is_empty() {
            return false;
        }
        let ids = marks.iter().map(|mark| mark.id).collect();
        self.act(Act::Remove { ids }, now);
        let marks: Vec<_> = marks.into_iter().filter(|mark| mark.stays()).collect();
        if !marks.is_empty() {
            self.did(Step::Gone(marks));
        }
        true
    }

    /// Turns a step around, and gives back the one that turns it around again.
    fn flip(&mut self, step: Step, now: Instant) -> Step {
        self.line = None;
        match step {
            Step::Drew(ids) => {
                let marks = self
                    .mine()
                    .iter()
                    .filter(|mark| ids.contains(&mark.id))
                    .cloned()
                    .collect();
                self.act(Act::Remove { ids }, now);
                Step::Gone(marks)
            }
            Step::Gone(marks) => {
                let mut ids = Vec::with_capacity(marks.len());
                for mark in marks {
                    self.act(Act::Colour(mark.colour), now);
                    ids.push(mark.id);
                    match &mark.kind {
                        Kind::Line { points, .. } => {
                            self.act(
                                Act::Line {
                                    id: mark.id,
                                    begins: true,
                                    fades: false,
                                    points: points.clone(),
                                },
                                now,
                            );
                            self.act(Act::Done { id: mark.id }, now);
                        }
                        Kind::Words { at, text } => self.act(
                            Act::Words {
                                id: mark.id,
                                at: *at,
                                text: text.clone(),
                            },
                            now,
                        ),
                        Kind::Ring { .. } => {}
                    }
                }
                let colour = self.colour();
                self.act(Act::Colour(colour), now);
                Step::Drew(ids)
            }
        }
    }

    fn hear(&mut self, news: News, now: Instant, came: &mut Came) {
        match news {
            News::Terms(terms) => {
                let goes_on = self.open() && terms.open;
                came.told |= self.terms != Some(terms);
                self.terms = Some(terms);
                if !goes_on {
                    came.drawn |= self.forget();
                }
                self.adopt(true, now);
            }
            News::Cleared => {
                came.drawn |= self.forget();
                came.told = true;
                self.adopt(true, now);
            }
            // Nobody else's marks without the means to have some of your own.
            _ if !self.wanted => {}
            News::Person { who, .. } | News::Theirs { who, .. } if who == ME => {}
            News::Person { who, name } => {
                if name.is_empty() {
                    came.drawn |= self.board.leave(who);
                } else {
                    self.board.join(who, &wire::name(&name), 0);
                }
                came.told = true;
            }
            News::Theirs { who, act } => {
                let words = matches!(act, Act::Words { .. } | Act::Remove { .. } | Act::Clear);
                if self.board.act(who, &act, now) {
                    came.drawn = true;
                    came.told |= words;
                }
            }
        }
    }

    /// Whoever shares took every mark away, and with them goes what could be taken back. Whether
    /// there were any.
    fn forget(&mut self) -> bool {
        self.line = None;
        self.point = None;
        self.waiting.clear();
        (self.done, self.undone) = Default::default();
        if self.open() {
            // One that was on its way there just then is still to be taken away.
            self.send(Act::Clear);
        }
        self.board.clear()
    }
}
