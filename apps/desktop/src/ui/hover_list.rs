//! A list that opens under a resting pointer, and forgives a slip on the way into it.

use std::time::{Duration, Instant};

use rune::Tx;

/// A list that hangs open while the pointer rests on what opens it, or on the list: the chat's
/// grouped tabs, its To line and the title bar's connection card. Derived from when the pointer
/// last came or went, so views stay pure.
#[derive(Debug, Clone, Copy, Default)]
pub struct HoverList {
    /// The pointer is over what opens it.
    pub(super) strip: bool,
    /// The pointer is over the open list.
    pub(super) card: bool,
    /// Opened from the keyboard, so no pointer will close it.
    pub(super) pinned: bool,
    pace: Pace,
    was_open: bool,
    pub(super) changed: Option<Instant>,
    /// What the view last drew, so `poll` redraws when a delay runs out.
    drawn: bool,
}

impl HoverList {
    /// One that opens the moment it is pointed at: a reading you look up, off every path the
    /// pointer usually takes. It is often only crossed, so it goes sooner too.
    pub fn at_once() -> Self {
        Self::paced(0, 150)
    }

    /// One you pick from all the time: open as soon as the pointer stops on it, though not while
    /// it only flies across.
    pub fn quick() -> Self {
        Self::paced(50, 200)
    }

    fn paced(open: u64, close: u64) -> Self {
        Self {
            pace: Pace {
                open: Duration::from_millis(open),
                close: Duration::from_millis(close),
            },
            ..Self::default()
        }
    }

    /// Closes it, wherever the pointer is.
    pub fn close(&mut self) {
        *self = Self {
            pace: self.pace,
            ..Self::default()
        };
    }

    /// The pointer came or went: notes it, and wakes the window just past either delay so the
    /// list is redrawn in its new state.
    pub(super) fn pointed(&mut self, tx: &mut Tx, change: impl FnOnce(&mut Self)) {
        self.hover(Instant::now(), change);
        for delay in [self.pace.open, self.pace.close] {
            tx.wake_after(delay + Duration::from_millis(10));
        }
    }

    pub(super) fn inside(&self) -> bool {
        self.strip || self.card
    }

    pub fn open(&self, now: Instant) -> bool {
        let waited = self
            .changed
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        self.pinned
            || if self.inside() {
                self.was_open || waited >= self.pace.open
            } else {
                self.was_open && waited < self.pace.close
            }
    }

    pub(super) fn hover(&mut self, now: Instant, change: impl FnOnce(&mut Self)) {
        let (open, inside) = (self.open(now), self.inside());
        change(self);
        if self.inside() != inside {
            self.was_open = open;
            self.changed = Some(now);
        }
    }

    /// A click opens it at once; from the keyboard it stays until it's pressed again.
    pub(super) fn press(&mut self) {
        if self.inside() {
            self.was_open = true;
        } else {
            self.pinned = !self.pinned;
        }
    }

    /// Whether the list's delay has run out since the last draw.
    pub(super) fn expired(&mut self, now: Instant) -> bool {
        let open = self.open(now);
        std::mem::replace(&mut self.drawn, open) != open
    }

    pub(super) fn unpin(&mut self) {
        self.pinned = false;
    }

    /// Closes it for Escape, if it is open. Under the pointer it stays away until that has left
    /// and come back.
    pub(super) fn put_away(&mut self) -> bool {
        let open = self.open(Instant::now());
        if open {
            self.close();
        }
        open
    }
}

/// How long the pointer rests on what opens a [`HoverList`] before it opens, and how long the
/// list outlasts the pointer leaving, which forgives a slip and the gap between the two.
#[derive(Debug, Clone, Copy)]
struct Pace {
    open: Duration,
    close: Duration,
}

impl Default for Pace {
    /// For what lies on the pointer's way to something else: crossing it opens nothing.
    fn default() -> Self {
        Self {
            open: Duration::from_millis(160),
            close: Duration::from_millis(280),
        }
    }
}
