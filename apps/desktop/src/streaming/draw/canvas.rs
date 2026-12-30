//! A share's marks: what its viewers draw on it comes in here, within limits, and goes on to
//! the shared screen and to each other. The share, its connections' threads and whatever shows
//! the marks all use it, each for a moment.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use tokio::sync::Notify;

use super::board::Next;
use super::wire::Said;
use super::{Act, Board, COLOURS, Mark, News, Pointer, Terms, wire};
use crate::streaming::publish_media::PeerKey;

/// How many packets a second one viewer may send, and how many at once after a pause. The app
/// sends 250 at the very most; each hundred bytes count as one more.
const STEADY: f32 = 500.0;
const AT_ONCE: f32 = 1000.0;

/// What one viewer has left of that.
struct Allowance {
    left: f32,
    at: Instant,
}

impl Allowance {
    fn takes(&mut self, bytes: usize, now: Instant) -> bool {
        let since = now.saturating_duration_since(self.at).as_secs_f32();
        self.at = now;
        self.left = (self.left + since * STEADY).min(AT_ONCE);
        let cost = 1.0 + bytes as f32 / 100.0;
        let enough = self.left >= cost;
        if enough {
            self.left -= cost;
        }
        enough
    }
}

struct Viewer {
    key: PeerKey,
    /// The number everybody else knows them by, from 1.
    who: u8,
    name: String,
    /// Nothing of theirs is shown: you blocked them.
    barred: bool,
    /// They said that they draw.
    draws: bool,
    allowance: Allowance,
    /// What waits to be sent to them, in order.
    waiting: Vec<u8>,
    /// Somebody else's pointer, which may get lost.
    pointer: Vec<u8>,
}

/// What whoever shares lets their viewers do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Lets {
    /// They use drawing at all, so viewers hear of it. Whoever joined before that has no way
    /// to draw until they join again.
    pub offered: bool,
    /// Viewers can draw now.
    pub open: bool,
}

impl Lets {
    fn now(self) -> bool {
        self.offered && self.open
    }
}

struct Inner {
    lets: Lets,
    in_picture: bool,
    viewers: Vec<Viewer>,
    board: Board,
}

/// What a viewer is sent next.
#[derive(Debug, PartialEq, Eq)]
pub struct ToViewer {
    pub key: PeerKey,
    pub marks: Vec<u8>,
    pub pointer: Vec<u8>,
}

/// What to show, and when it will look different by itself.
pub struct Shown {
    /// The lowest first.
    pub marks: Vec<Arc<Mark>>,
    pub pointers: Vec<Pointing>,
    pub next: Next,
}

/// Whose pointer is where.
#[derive(Debug, Clone)]
pub struct Pointing {
    pub who: u8,
    pub name: Arc<str>,
    pub colour: u8,
    pub pointer: Pointer,
}

pub struct Canvas {
    inner: Mutex<Inner>,
    /// Something waits to be sent.
    out: Notify,
    /// Has whatever shows the marks look at them.
    show: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for Canvas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let lets = self.lets();
        f.debug_struct("Canvas").field("lets", &lets).finish()
    }
}

impl Canvas {
    /// The marks of a share whose picture has them in it, as a screen's does, or doesn't, as a
    /// window's.
    pub fn new(lets: Lets, in_picture: bool) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                lets,
                in_picture,
                viewers: Vec::new(),
                board: Board::default(),
            }),
            out: Notify::new(),
            show: OnceLock::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    /// `show` is called whenever the marks change, from whichever thread changed them.
    pub fn shown_by(&self, show: impl Fn() + Send + Sync + 'static) {
        let _ = self.show.set(Box::new(show));
    }

    fn changed(&self, inner: MutexGuard<'_, Inner>, drawn: bool) {
        let waiting = inner
            .viewers
            .iter()
            .any(|viewer| !viewer.waiting.is_empty() || !viewer.pointer.is_empty());
        drop(inner);
        if waiting {
            self.out.notify_one();
        }
        if drawn && let Some(show) = self.show.get() {
            show();
        }
    }

    /// This viewer was let in, so what comes from them is theirs.
    pub fn expect(&self, key: PeerKey, nickname: &str) {
        let mut inner = self.lock();
        if inner.viewers.iter().any(|viewer| viewer.key == key) {
            return;
        }
        let Some(who) = (1..=u8::MAX).find(|n| inner.viewers.iter().all(|v| v.who != *n)) else {
            return;
        };
        inner.viewers.push(Viewer {
            key,
            who,
            name: wire::name(nickname),
            barred: false,
            draws: false,
            allowance: Allowance {
                left: AT_ONCE,
                at: Instant::now(),
            },
            waiting: Vec::new(),
            pointer: Vec::new(),
        });
    }

    /// A viewer goes by this name now.
    pub fn rename(&self, key: PeerKey, nickname: &str) {
        let mut inner = self.lock();
        let name = wire::name(nickname);
        let Some(viewer) = inner.viewers.iter_mut().find(|viewer| viewer.key == key) else {
            return;
        };
        if viewer.name == name {
            return;
        }
        viewer.name.clone_from(&name);
        let (who, seen) = (viewer.who, viewer.draws && !viewer.barred);
        let mut drawn = false;
        if seen {
            drawn = inner.board.join(who, &name, 0);
            inner.tell_others(who, &News::Person { who, name });
        }
        self.changed(inner, drawn);
    }

    /// Whether this viewer, by their client number, is somebody you blocked: then nothing of
    /// theirs is shown, and to them it looks as if drawing were off.
    pub fn bar(&self, client: u16, barred: bool) {
        let mut inner = self.lock();
        let viewers = &mut inner.viewers;
        let Some(viewer) = viewers
            .iter_mut()
            .find(|viewer| viewer.key.client == client)
        else {
            return;
        };
        if std::mem::replace(&mut viewer.barred, barred) == barred || !viewer.draws {
            return;
        }
        let (key, who) = (viewer.key, viewer.who);
        let drawn = inner.part(who);
        inner.welcome(key);
        self.changed(inner, drawn);
    }

    /// This viewer left, and their marks with them.
    pub fn leave(&self, key: PeerKey) {
        let mut inner = self.lock();
        let Some(at) = inner.viewers.iter().position(|viewer| viewer.key == key) else {
            return;
        };
        let who = inner.viewers[at].who;
        let drawn = inner.part(who);
        inner.viewers.remove(at);
        self.changed(inner, drawn);
    }

    pub fn lets(&self) -> Lets {
        self.lock().lets
    }

    /// What viewers may do from now on. What they drew goes when they no longer can.
    pub fn set(&self, lets: Lets) {
        let mut inner = self.lock();
        let was = std::mem::replace(&mut inner.lets, lets);
        if was.now() == lets.now() {
            return;
        }
        let drawn = !lets.now() && inner.board.clear();
        let keys: Vec<_> = inner
            .viewers
            .iter()
            .filter(|viewer| viewer.draws)
            .map(|viewer| viewer.key)
            .collect();
        for key in keys {
            inner.greet(key);
        }
        self.changed(inner, drawn);
    }

    /// Takes every mark away. Viewers can go on drawing.
    pub fn clear(&self) {
        let mut inner = self.lock();
        let drawn = inner.board.clear();
        for viewer in inner.viewers.iter_mut().filter(|viewer| viewer.draws) {
            News::Cleared.write(&mut viewer.waiting);
        }
        self.changed(inner, drawn);
    }

    /// Whether there are marks that stay until somebody takes them away.
    pub fn has_marks(&self) -> bool {
        let inner = self.lock();
        let mut people = inner.board.people().iter();
        people.any(|person| person.marks.iter().any(|mark| mark.stays()))
    }

    /// Takes a packet from a viewer.
    pub fn heard(&self, key: PeerKey, packet: &[u8]) {
        let now = Instant::now();
        let mut inner = self.lock();
        let Some(viewer) = inner.viewers.iter_mut().find(|viewer| viewer.key == key) else {
            return;
        };
        if !viewer.allowance.takes(packet.len(), now) {
            tracing::trace!(target: "flexspeak::stream", viewer = key.client, "too much drawn at once");
            return;
        }
        let who = viewer.who;
        let mut drawn = false;
        for said in wire::said(packet) {
            match said {
                Said::Hello { draws } => {
                    let Some(viewer) = inner.viewers.iter_mut().find(|v| v.key == key) else {
                        return;
                    };
                    let was = std::mem::replace(&mut viewer.draws, draws);
                    if was && !draws {
                        drawn |= inner.part(who);
                    } else if draws && !was {
                        tracing::info!(target: "flexspeak::stream", viewer = key.client, "viewer can draw");
                        inner.welcome(key);
                    }
                }
                Said::Act(act) => drawn |= inner.act(who, act, now),
            }
        }
        self.changed(inner, drawn);
    }

    /// Ends once something may wait to be sent.
    pub async fn waiting(&self) {
        self.out.notified().await;
    }

    /// What waits to be sent, for each viewer there is something for.
    pub fn take(&self) -> Vec<ToViewer> {
        self.lock()
            .viewers
            .iter_mut()
            .filter(|viewer| !viewer.waiting.is_empty() || !viewer.pointer.is_empty())
            .map(|viewer| ToViewer {
                key: viewer.key,
                marks: std::mem::take(&mut viewer.waiting),
                pointer: std::mem::take(&mut viewer.pointer),
            })
            .collect()
    }

    /// What to show now, without what has faded.
    pub fn look(&self, now: Instant) -> Shown {
        let mut inner = self.lock();
        inner.board.tidy(now);
        let people = inner.board.people();
        Shown {
            marks: people
                .iter()
                .flat_map(|person| person.marks.iter().cloned())
                .collect(),
            pointers: people
                .iter()
                .filter_map(|person| {
                    Some(Pointing {
                        who: person.who,
                        name: person.name.clone(),
                        colour: person.colour,
                        pointer: person.pointer?,
                    })
                })
                .collect(),
            next: inner.board.next(now),
        }
    }
}

impl Inner {
    /// Tells a viewer what they may do.
    fn greet(&mut self, key: PeerKey) {
        let taken: Vec<u8> = self.board.people().iter().map(|p| p.colour).collect();
        let Some(viewer) = self.viewers.iter_mut().find(|viewer| viewer.key == key) else {
            return;
        };
        let own = self.board.person(viewer.who).map(|person| person.colour);
        let colour = own.unwrap_or_else(|| {
            let free = (0..COLOURS.len() as u8).find(|n| !taken.contains(n));
            free.unwrap_or(viewer.who % COLOURS.len() as u8)
        });
        let terms = Terms {
            open: self.lets.now() && !viewer.barred,
            in_picture: self.in_picture,
            colour,
        };
        News::Terms(terms).write(&mut viewer.waiting);
        if !viewer.barred {
            let (who, name) = (viewer.who, viewer.name.clone());
            self.board.join(who, &name, colour);
        }
    }

    /// A viewer draws from now on: they hear what they may do and, where the picture doesn't
    /// show it, what is there already.
    fn welcome(&mut self, key: PeerKey) {
        self.greet(key);
        if self.in_picture {
            return;
        }
        let Some(at) = self.viewers.iter().position(|viewer| viewer.key == key) else {
            return;
        };
        let mut there = Vec::new();
        for person in self.board.people() {
            let who = person.who;
            if who == self.viewers[at].who {
                continue;
            }
            News::Person {
                who,
                name: person.name.to_string(),
            }
            .write(&mut there);
            for act in person.acts() {
                News::Theirs { who, act }.write(&mut there);
            }
        }
        let viewer = &mut self.viewers[at];
        viewer.waiting.append(&mut there);
        if viewer.barred {
            return;
        }
        let (who, name) = (viewer.who, viewer.name.clone());
        self.tell_others(who, &News::Person { who, name });
        if let Some(colour) = self.board.person(who).map(|person| person.colour) {
            let act = Act::Colour(colour);
            self.tell_others(who, &News::Theirs { who, act });
        }
    }

    /// A viewer no longer draws. Whether that takes marks away.
    fn part(&mut self, who: u8) -> bool {
        let known = self.board.person(who).is_some();
        let drawn = self.board.leave(who);
        if known {
            let name = String::new();
            self.tell_others(who, &News::Person { who, name });
        }
        drawn
    }

    /// Sends what is about `who` to everybody else who draws, unless their picture shows it.
    fn tell_others(&mut self, who: u8, news: &News) {
        if self.in_picture {
            return;
        }
        for viewer in &mut self.viewers {
            if viewer.who != who && viewer.draws {
                news.write(&mut viewer.waiting);
            }
        }
    }

    /// What a viewer does. Whether anything looks different for it.
    fn act(&mut self, who: u8, act: Act, now: Instant) -> bool {
        // Somebody blocked isn't on the board, so nothing of theirs is taken.
        if !self.lets.now() || !self.board.act(who, &act, now) {
            return false;
        }
        let looks = !matches!(act, Act::Colour(_));
        if self.in_picture {
            return looks;
        }
        let pointer = matches!(act, Act::Point { .. });
        let news = News::Theirs { who, act };
        if !pointer {
            self.tell_others(who, &news);
            return looks;
        }
        for viewer in &mut self.viewers {
            if viewer.who != who && viewer.draws {
                // One that waits too long would only show where the pointer was.
                if viewer.pointer.len() > 256 {
                    viewer.pointer.clear();
                }
                news.write(&mut viewer.pointer);
            }
        }
        looks
    }
}
