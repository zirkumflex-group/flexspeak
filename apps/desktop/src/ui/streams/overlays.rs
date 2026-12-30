//! The controls that lie over a picture: when they show, how long they stay, and full screen.

use rune::{Color, El, Transition, Tx};

use super::super::icons;
use super::super::state::{BarHold, StreamMenu};
use super::super::theme::{Theme, motion, shadow};
use super::super::widgets::{Variant, icon_button};
use super::live_bar::has_share_menu;
use super::moving::DOUBLE_CLICK;
use super::tools::has_menu;
use crate::streaming::{self, Watching};
use crate::{App, Message};

/// How long the pointer rests on the streams before their toolbar and bar step aside.
pub const OVERLAY_IDLE: std::time::Duration = std::time::Duration::from_secs(3);

/// How far a resting pointer has to move before they come back, so a nudged desk doesn't bring
/// them up over what is being watched.
const WAKE_DISTANCE: f32 = 4.0;

/// How long a stream's bar stays once its menu closes. The pointer was over the menu, and is
/// only known to be over the picture again a frame later.
const MENU_HOLD: std::time::Duration = std::time::Duration::from_millis(300);

/// How long it stays after the wheel or a key turned its sound.
pub(super) const VOLUME_HOLD: std::time::Duration = std::time::Duration::from_millis(1500);

/// Whether the overlays over the streams show: the pointer is over them and has moved lately.
pub(super) fn overlays(s: &App) -> bool {
    s.ui.stream_menu.is_some()
        || s.ui.bar_hold.is_some()
        || (s.ui.streams_hover && (!s.ui.streams_idle || s.ui.streams_bar_hover.is_some()))
}

/// Keeps the overlays up while the pointer is on one of them, even resting. `name` tells them
/// apart: which of two hears of the pointer first, as it goes from one to the other, varies.
pub fn holds_overlays(name: &'static str, bar: El) -> El {
    bar.on_hover_change(move |s: &mut App, hovering, _| {
        if hovering {
            s.ui.streams_bar_hover = Some(name);
        } else if s.ui.streams_bar_hover == Some(name) {
            s.ui.streams_bar_hover = None;
            // Back on the picture, not resting there.
            show_overlays(s);
        }
    })
}

/// Starts the overlays' time over.
pub(super) fn show_overlays(s: &mut App) {
    s.ui.streams_moved = std::time::Instant::now();
    s.ui.streams_idle = false;
}

/// The pointer moved over the streams. Whether that brought their overlays back.
pub(super) fn pointer_moved(s: &mut App, at: (f32, f32)) -> bool {
    let from = s.ui.streams_at;
    if s.ui.streams_idle && (at.0 - from.0).hypot(at.1 - from.1) < WAKE_DISTANCE {
        return false;
    }
    let woke = s.ui.streams_idle;
    s.ui.streams_at = at;
    show_overlays(s);
    woke
}

/// Keeps a stream's bar up for a moment, wherever the pointer is.
pub(super) fn hold_bar(s: &mut App, of: StreamMenu, time: std::time::Duration, volume: bool) {
    s.ui.bar_hold = Some(BarHold {
        of,
        until: std::time::Instant::now() + time,
        volume,
    });
}

/// Keeps a stream's bar up while the keyboard is on `part` or in it. A click there doesn't, as the
/// pointer has the bar anyway.
pub(super) fn follows_keyboard(part: El, id: &str) -> El {
    let id = id.to_owned();
    part.on_focus_within_change(move |s: &mut App, within, tx: &mut Tx| {
        if within && tx.focus_visible() {
            s.ui.stream_focus = Some(id.clone());
        } else if !within {
            s.ui.stream_focus.take_if(|focus| *focus == id);
        }
    })
}

/// Closes the stage's open menu. The bar it belongs to stays where it was.
pub(super) fn close_menu(s: &mut App) {
    s.ui.stream_menu_at = None;
    if let Some(of) = s.ui.stream_menu.take() {
        hold_bar(s, of, MENU_HOLD, false);
        show_overlays(s);
    }
}

/// What time does to the overlays, with every poll: they step aside once the pointer rests on
/// the picture, and the menu of a stream or a share that ended goes with it, as the tools go
/// from one that can't be drawn on any more. Whether anything changed, and when to come back.
pub fn tick(s: &mut App, now: std::time::Instant) -> (bool, Option<std::time::Instant>) {
    let mut changed = s.settle_drawing(now);
    if s.ui
        .stream_menu
        .as_ref()
        .is_some_and(|menu| !has_menu(s, menu))
    {
        s.ui.stream_menu = None;
        s.ui.stream_menu_at = None;
        changed = true;
    }
    if s.ui.share_menu.is_some_and(|menu| !has_share_menu(s, menu)) {
        s.ui.share_menu = None;
        changed = true;
    }
    if s.ui.bar_hold.as_ref().is_some_and(|hold| now >= hold.until) {
        s.ui.bar_hold = None;
        changed = true;
    }
    let unfolded = s.ui.streams_unfolded.map(|(at, _)| at + DOUBLE_CLICK);
    if unfolded.is_some_and(|until| now >= until) {
        s.ui.streams_unfolded = None;
        changed = true;
    }
    let rests = (s.ui.streams_hover && !s.ui.streams_idle && s.ui.stream_menu.is_none())
        .then(|| s.ui.streams_moved + OVERLAY_IDLE);
    if rests.is_some_and(|until| now >= until) {
        s.ui.streams_idle = true;
        changed = true;
    }
    let next = [
        s.ui.bar_hold.as_ref().map(|hold| hold.until),
        s.ui.drawing.closed.as_ref().map(|(_, until)| *until),
        rests.filter(|until| now < *until),
        unfolded.filter(|until| now < *until),
    ]
    .into_iter()
    .flatten()
    .min();
    (changed, next)
}

/// Whether the pointer itself is out of the way: in full screen it goes with the overlays.
pub(super) fn hides_pointer(s: &App) -> bool {
    fullscreen(s) && s.ui.streams_hover && s.ui.streams_idle && !overlays(s)
}

/// Whether a stream's own bar is up: the pointer is over it, the keyboard is on it, or something
/// holds the bar.
pub(super) fn bar_up(s: &App, id: &str) -> bool {
    let is = |menu: &StreamMenu| matches!(menu, StreamMenu::Stream(of) if of == id);
    s.ui.stream_menu.as_ref().is_some_and(is)
        || s.ui.bar_hold.as_ref().is_some_and(|hold| is(&hold.of))
        || s.ui.stream_focus.as_deref() == Some(id)
        || (overlays(s) && s.ui.stream_hover.as_deref() == Some(id))
}

/// Whether the bar over a stream on its own is up: also while it connects, so that Stop is
/// always at hand.
pub(super) fn lone_bar_up(s: &App, watch: &Watching) -> bool {
    overlays(s)
        || s.ui.stream_focus.as_deref() == Some(watch.stream.id.as_str())
        || watch.phase != streaming::Phase::Receiving
}

/// Whether a stream could fill the screen: you watch one, on the server's own page.
pub fn fullscreen_allowed(s: &App) -> bool {
    s.tab == crate::Tab::Home
        && s.onboarding.is_none()
        && s.server().connected
        && !s.server().streaming.watching.is_empty()
}

/// Whether the stream pane is all the window shows.
pub fn fullscreen(s: &App) -> bool {
    s.ui.fullscreen.is_some() && fullscreen_allowed(s)
}

/// A bar that floats over a picture, in the frame's own tone as the chat beside it is: nearly
/// solid and frosted, so what it holds stays readable over anything.
pub fn frosted(t: &Theme, bar: El) -> El {
    bar.fill(t.canvas.alpha(0.94))
        .border(1.0, t.hairline)
        .backdrop_blur(12.0)
        .box_shadow(shadow(0.0, 4.0, 16.0, Color::BLACK.alpha(0.28)))
}

/// How a bar comes over a picture and goes again: quickly, rising a little into its place.
pub(super) fn bar_transition() -> Transition {
    Transition::opacity()
        .combined(Transition::offset(0.0, 4.0))
        .springs(motion::BAR)
}

/// The full screen button on a stream's bar.
pub(super) fn fullscreen_button(s: &App, t: &Theme, id: &str) -> El {
    let on = fullscreen(s);
    icon_button(
        t,
        "fullscreen",
        if on {
            &icons::MINIMIZE
        } else {
            &icons::MAXIMIZE
        },
        if on {
            "Leave full screen · Esc"
        } else if s.server().streaming.watching.len() > 1 {
            // F takes every stream full screen; this button takes only this one.
            "This stream alone, full screen · double-click"
        } else {
            "Full screen · F or double-click"
        },
        Variant::Floating,
        Some(if on {
            Message::LeaveFullscreen
        } else {
            Message::StreamAlone(id.to_owned())
        }),
    )
}
