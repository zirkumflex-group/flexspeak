//! The connected right pane: streams in your channel, watched on a stage that fills the pane.
//!
//! One watched stream fills the stage. With several, the first stays large and the others line
//! up below or beside it, or they share the stage in a grid once you choose that. Clicking one
//! makes it large, and dragging one onto another trades their places. Each stream has one bar,
//! over the foot of its picture while the pointer moves there: who it is, its volume (the wheel
//! over the stream turns it too), a ⋯ menu for the rest, full screen and the way out. A
//! right-click on a stream has all of that where the pointer is. For whoever has that on, a pencil
//! on the bar turns it into the tools to draw on the stream with ([`drawing`]).
//! Going live is one click in the sidebar or on the empty stage; [`share_dialog()`] has everything
//! else. You can run several shares at once, such as a screen and a camera, each with its own
//! line in the sidebar's live bar, and see each one's own picture on the stage beside the streams
//! you watch.

mod arrange;
mod controls;
mod details;
mod drawing;
mod empty;
mod live_bar;
mod moving;
mod names;
mod overlays;
mod quick_share;
mod share_dialog;
mod stage;
mod tile;
mod tools;

use rune::{Color, Cx, El, Tx, col, row};
use rune_kit::Kit;

use super::chat;
use super::theme::Theme;
use super::widgets::{Variant, button, lit_dot};
use crate::{App, Message};

use arrange::pane_size;
pub use controls::sound_key;
pub(super) use controls::text_width;
pub use drawing::key as drawing_key;
use empty::no_streams;
#[cfg(test)]
pub(super) use live_bar::other_sources;
pub(super) use live_bar::{full_words, live_bar_showing, more_asking, request_answers, share_name};
pub use live_bar::{live_again, live_bar, share_in_words, share_menu, watches_you};
pub(super) use moving::DOUBLE_CLICK;
use moving::drag_ghost;
pub use moving::step_back;
use names::{in_one_line, names, offered, publisher_name, unwatched, watch_blocked};
use overlays::{follows_keyboard, lone_bar_up, overlays, pointer_moved, show_overlays};
pub(super) use overlays::{frosted, holds_overlays};
pub use overlays::{fullscreen, fullscreen_allowed, tick};
pub use quick_share::{
    SHARE_OPTIONS, offers_share, private_mark, quick_icon, quick_share_help, quick_sources,
};
pub(super) use share_dialog::SHARE_DIALOG;
use share_dialog::share_dialog;
pub use stage::{chat_top, others};
use stage::{second_press, solo, stage, watch_help};
use tools::{open_menu, stage_header, stage_tools};

pub fn view(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    let supported = supported(s);
    share_dialog(s, cx, t, k, layer);
    drag_ghost(s, t, layer);
    open_menu(s, k, layer);
    let mut pane = col().key("streams").w_full().h_full();
    if s.chat_fills() {
        let live = live_now(s, t, supported);
        return pane.child(chat::page(s, cx, t, k, layer, live));
    }
    if on_stage(s) {
        let floating = fullscreen(s);
        let header = !floating && !solo(s);
        let room = pane_size(s, cx);
        let chat = chat::place(s, cx);
        // With the bar of a stream on its own. One you don't watch yet has no picture for the
        // button to be in the way of.
        let corner = solo(s).then(|| {
            let main = s.server().streaming.stage();
            let button = chat::corner_button(s, t, main.is_none_or(|watch| lone_bar_up(s, watch)));
            // It comes and goes with the bar, so Tab on it keeps both.
            match main {
                Some(watch) => button.map(|button| follows_keyboard(button, &watch.stream.id)),
                None => button,
            }
        });
        pane = pane.child(
            col()
                .key("stage-area")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .on_hover_change(|s: &mut App, hovering, _| {
                    s.ui.streams_hover = hovering;
                    show_overlays(s);
                })
                .on_pointer_move_local(|s: &mut App, at, tx: &mut Tx| {
                    if !pointer_moved(s, (at.x, at.y)) {
                        tx.live_only();
                    }
                })
                .children(header.then(|| stage_header(s, t, k)))
                .child(stage(s, t, k, supported, room, chat))
                .children((floating && !solo(s) && overlays(s)).then(|| stage_tools(s, t, k)))
                // Several streams have it among the stage's tools.
                .children(corner.flatten())
                .children(second_press(s)),
        );
    } else {
        let width = cx
            .layout_size("streams")
            .map_or(s.window_size.0 - s.side_width(), |[width, _]| width);
        pane = pane
            .child(no_streams(s, t, supported, width))
            .children(chat::corner_button(s, t, true));
    }
    pane
}

/// Whether streams fill the pane: one you watch, or one in the channel you could. The large chat
/// leaves it to those you watch.
pub fn on_stage(s: &App) -> bool {
    !s.chat_fills() && (s.server().streaming.active() || !offered(s).is_empty())
}

/// In the large chat's bar while somebody in your channel shares their screen all the same: the
/// way to watch each, which gives the stage back its place.
fn live_now(s: &App, t: &Theme, supported: bool) -> Option<El> {
    let live = unwatched(s);
    if live.is_empty() {
        return None;
    }
    let chips = live.into_iter().map(|stream| {
        let blocked = watch_blocked(s, supported, stream);
        let who = publisher_name(s, stream.publisher);
        let words = match &blocked {
            Some(blocked) => blocked.words.clone(),
            None => format!("Watch {who}"),
        };
        let open = blocked.is_none();
        let what = in_one_line(names(s, stream));
        let help = match watch_help(s, blocked) {
            Some(help) => format!("{what}\n{help}"),
            None => what,
        };
        button(
            t,
            &format!("watch-{}", stream.id),
            words,
            None,
            Variant::Secondary,
            open.then(|| Message::WatchStream(stream.id.clone())),
        )
        .h(24.0)
        .max_w(200.0)
        .help(help)
    });
    Some(
        row()
            .key("live-now")
            .min_w(0.0)
            .gap(6.0)
            .center_y()
            .scroll_x()
            .scroll_edge_fade(12.0)
            .child(lit_dot(t.live))
            .children(chips),
    )
}

/// Whether this server can carry streams at all: connected, and on TeamSpeak 6.
fn supported(s: &App) -> bool {
    let connected = s.server().connected && !s.loopback && !s.server().stopping;
    connected && s.server().state.server_version.starts_with("6.")
}

/// Whether the server has said it is something older than TeamSpeak 6. Not the opposite of
/// [`supported`]: while a connection is being made or has dropped, nothing is known to be missing.
pub(super) fn too_old(s: &App) -> bool {
    let version = &s.server().state.server_version;
    !version.is_empty() && !version.starts_with("6.")
}

/// What is behind a picture: black in full screen, where the monitor's own edge is black, and
/// the stage's tone in the window, so letterbox bars don't stand out from the pane.
fn backdrop(s: &App, t: &Theme) -> Color {
    if fullscreen(s) {
        Color::BLACK
    } else {
        t.screen
    }
}
