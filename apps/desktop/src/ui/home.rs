//! The window shell, the saved-server home and the connected sidebar.

mod channel_menu;
mod channels;
mod connecting;
mod headings;
mod member_rows;
mod passing_name;
mod saved_servers;
mod sidebar;
mod voice_controls;

use rune::{Cx, El, Transition, col, el, icon, row, text};
use rune_kit::Kit;

use super::theme::{Theme, motion, size, ty};
use super::widgets::{Variant, icon_button, lead};
use super::{chat, connection, icons, monster, rail, statistics, streams};
use crate::{App, Message, Tab};

#[cfg(test)]
pub(super) use channels::FOLD;
#[cfg(test)]
pub(super) use channels::ROW_EDGE;
pub(super) use channels::Watched;
#[cfg(test)]
pub(super) use channels::tree_rows;
pub use channels::{Sight, people_shown};
pub(super) use connecting::{connect_status, reconnect_detail, strip_height, unstable};
use connecting::{connecting_pane, needs_connection, reconnecting_strip, unstable_strip};
pub(super) use headings::{indent, plain};
pub(super) use saved_servers::{SERVERS_RAIL, initials, saved_tile};
use saved_servers::{narrowed, saved_servers, server_name, servers_overlay};
pub(super) use sidebar::WORDS;
use sidebar::{EDGE_LINE, side_handle, sidebar};
pub(super) use voice_controls::{
    VOICE_BUTTON, deafen_help, microphone_glyph, microphone_help, sound_glyph, with_key,
};

pub fn normal(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    // Full screen, the streams are all there is: no title bar and no sidebar.
    if streams::fullscreen(s) {
        // On black, as the monitor's own edge is, so the gaps between streams don't light up
        // in a light palette.
        return pane(t)
            .fill(rune::Color::BLACK)
            .key("main-pane")
            .w_full()
            .h_full()
            .child(streams::view(s, cx, t, k, layer))
            .children(chat::corner(s, cx, t, k, layer));
    }
    let page = match s.tab {
        Tab::Home => home(s, cx, t, k, layer),
        Tab::Statistics => row().w_full().h_full().child(
            pane(t)
                .grow(1.0)
                .min_w(0.0)
                .child(statistics::view(s, cx, t, k)),
        ),
        // Connected, the collection takes the stage and leaves the channels and chat beside it.
        Tab::Monster if server_window(s) => home(s, cx, t, k, layer),
        Tab::Monster => row().w_full().h_full().child(
            pane(t)
                .grow(1.0)
                .min_w(0.0)
                .child(monster::view(s, cx, t, k)),
        ),
    };
    let key = match s.tab {
        Tab::Home => "page-home",
        Tab::Statistics => "page-statistics",
        Tab::Monster => "page-monster",
    };
    connection::card(s, t, layer);
    col().w_full().h_full().child(header(s, cx, t, k)).child(
        el().key("pages").grow(1.0).min_h(0.0).w_full().child(
            col()
                .key(key)
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                // Pages swap with a short cross-fade, as a window's panes do.
                .transition(Transition::opacity())
                .motion(motion::SETTLE)
                .child(page),
        ),
    )
}

/// The title bar: where you are on the left, how the connection is and the two pages that aren't
/// about the server on the right. One tone with the sidebar, so the two frame the stage.
fn header(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit) -> El {
    // The logo stands over the rail while that shows, and the title over the sidebar; without
    // the rail both keep to the sidebar's own columns.
    let (start, gap) = if rail_shown(s) {
        let start = (rail::RAIL - size::LEAD) / 2.0;
        (start, rail::RAIL + size::EDGE - start - size::LEAD)
    } else {
        (size::EDGE, size::LEAD_GAP)
    };
    let mut bar = row()
        .key("header")
        .h(size::HEADER)
        .w_full()
        .pl(start + cx.titlebar_inset())
        .pr(if cfg!(windows) { 150.0 } else { 12.0 })
        .gap(size::GAP)
        .center_y()
        .window_drag();
    // On a page of its own the way back takes the logo's place, so the title stays put.
    let mark = if s.tab == Tab::Home {
        icon(&icons::FLEXSPEAK, 18.0).color(t.accent).a11y_hidden()
    } else {
        icon_button(
            t,
            "back",
            &icons::ARROW_LEFT,
            if s.tab == Tab::Monster && s.monster.section.parent().is_some() {
                "Back · Esc"
            } else {
                "Back to server · Esc"
            },
            Variant::Ghost,
            Some(s.back()),
        )
        // Centred on the column, which is narrower than the button.
        .mx((size::LEAD - size::ICON_BUTTON) / 2.0)
    };
    bar = bar.child(lead(mark).mr(gap - size::GAP));
    // With a server's window up, its name is the title, and where the servers are.
    bar = match s.tab {
        Tab::Home if server_window(s) && s.active.is_some() => bar
            .child(server_name(s, t, k, s.server().title().to_owned()))
            .children(narrowed(s, t)),
        _ => {
            let title = match s.tab {
                Tab::Home => "Flexspeak",
                Tab::Statistics => "Statistics",
                Tab::Monster => monster::header_title(s),
            };
            bar.child(text(title).font(ty::HEADING).color(t.text).truncate())
        }
    };
    // Without a server there is no connection to speak of.
    let reading = (!s.sessions.is_empty()).then(|| connection::reading(s, t).mr(4.0));
    bar = bar.child(el().grow(1.0)).children(reading);
    bar = bar.children(trackers(s, t));
    let open = s.settings_page.is_some();
    bar = bar.child(icon_button(
        t,
        "Settings",
        &icons::SETTINGS_THIN,
        if cfg!(target_os = "macos") {
            "Settings · ⌘,"
        } else {
            "Settings · Ctrl+,"
        },
        if open {
            Variant::Active
        } else {
            Variant::Ghost
        },
        Some(if open {
            Message::CloseSettings
        } else {
            Message::OpenSettings(s.settings_recent)
        }),
    ));
    bar
}

/// The way to what you track, for those that are switched on (Settings > Extras).
fn trackers(s: &App, t: &Theme) -> Option<El> {
    let open = s.tab == Tab::Monster;
    s.monster_on().then(|| {
        icon_button(
            t,
            "Monster",
            &icons::CAN,
            "Monster collection",
            if open {
                Variant::Active
            } else {
                Variant::Ghost
            },
            Some(Message::ShowTab(if open {
                Tab::Home
            } else {
                Tab::Monster
            })),
        )
    })
}

/// Whether a server's window (rail, channels, stage, chat) is up rather than the saved list.
fn server_window(s: &App) -> bool {
    !s.loopback
        && s.sessions
            .iter()
            .any(|session| session.connected || session.reconnecting)
}

/// Whether a server's window with its stage is up: connected or coming back, on Home or the
/// collection.
pub(super) fn stage_window(s: &App) -> bool {
    let session = s.server();
    server_window(s) && (session.connected || session.reconnecting) && s.tab != Tab::Statistics
}

/// Whether that stage is in view, with neither Settings nor setup over it.
pub(super) fn stage_showing(s: &App) -> bool {
    stage_window(s) && s.settings_page.is_none() && s.onboarding.is_none()
}

/// Whether the rail stands at the window's left edge: beside a first connect, and once there
/// are two servers to switch between. With one, the server's name in the title bar has the rest.
fn rail_shown(s: &App) -> bool {
    let connecting = !s.server().connected && !s.server().reconnecting;
    s.tab != Tab::Statistics && server_window(s) && (connecting || rail::stands(s))
}

fn home(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    rail::menu(s, t, k, layer);
    servers_overlay(s, t, k, layer);
    // A server coming back from a dropped connection keeps its window: only a first connect
    // shows the connecting pane.
    if server_window(s) {
        let lost = s.server().coming_back();
        if !s.server().connected && !lost {
            return row().w_full().h_full().child(rail::view(s, t, k)).child(
                pane(t)
                    .fill(t.stage)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(connecting_pane(s, t)),
            );
        }
        let window = row()
            .w_full()
            .h_full()
            .child(sidebar(s, cx, t, k, layer))
            // The two tones part the sidebar from the stage; the line keeps a picture off it.
            .child(
                el().key("sidebar-edge")
                    .w(EDGE_LINE)
                    .h_full()
                    .fill(t.stage)
                    .a11y_hidden(),
            )
            .child(
                if s.tab == Tab::Monster {
                    // Your collection needs no connection.
                    pane(t).child(monster::view(s, cx, t, k))
                } else {
                    pane(t)
                        .fill(t.stage)
                        .child(needs_connection(s, streams::view(s, cx, t, k, layer)))
                }
                .key("main-pane")
                .grow(1.0)
                .min_w(0.0)
                // Over the stage's corner, so opening it never moves what is on the stage.
                .children(
                    chat::corner(s, cx, t, k, layer).map(|corner| needs_connection(s, corner)),
                ),
            )
            .children(s.large_chat().then(|| side_handle(s, t)));
        let strip = if lost {
            Some(reconnecting_strip(s, t))
        } else {
            unstable(s).map(|silence| unstable_strip(s, t, silence))
        };
        // One server has nothing to switch between, so there is no rail: its name in the
        // title bar lists the others. The rail stands outside what one server's trouble dims
        // and moves: the others are as they were.
        return row()
            .w_full()
            .h_full()
            .children(rail::stands(s).then(|| rail::view(s, t, k)))
            .child(
                col().grow(1.0).min_w(0.0).h_full().children(strip).child(
                    // The same place in the window with a strip and without, so the channels
                    // stay where you had scrolled them.
                    el().key("server-window")
                        .grow(1.0)
                        .min_h(0.0)
                        .w_full()
                        .child(window),
                ),
            );
    }
    saved_servers(s, t, k)
}

/// The gap between the window's edge and its cards, and between the cards.
pub const INSET: f32 = 8.0;

/// A panel beside or in place of the sidebar. The frame's own tone; the stage takes a darker one.
fn pane(t: &Theme) -> El {
    col().h_full().fill(t.canvas)
}
