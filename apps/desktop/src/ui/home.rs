//! The window shell, the saved-server home and the connected sidebar.

use std::time::Instant;

use rune::{Cx, El, PointerPress, Transition, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Menu, MenuItem, Placement, context_menu};

use super::theme::{Theme, motion, radius, size, ty};
use super::widgets::{
    Variant, button, card, divider, faint, heading, icon_button, icon_button_with, lead, lit_dot,
    live_meter, muted, pulse, scroll_page, struck, vertical_divider,
};
use super::{
    ServersMenu, chat, connection, dispatch, icons, log, members, monster, send, statistics,
    streams,
};
use crate::{App, Message, Tab, client, usage};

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
        let start = (RAIL - size::LEAD) / 2.0;
        (start, RAIL + size::EDGE - start - size::LEAD)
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
    // Connected, the server's name is the title, and where the servers are.
    let session = s.server();
    let on_server = server_window(s) && (session.connected || session.reconnecting);
    bar = match s.tab {
        Tab::Home if on_server => bar
            .child(server_name(s, t, k, session.title().to_owned()))
            .children(narrowed(s, t)),
        _ => {
            let title = match s.tab {
                Tab::Home => "Flexspeak",
                Tab::Statistics => "Usage & Statistics",
                Tab::Monster => monster::header_title(s),
            };
            bar.child(text(title).font(ty::HEADING).color(t.text).truncate())
        }
    };
    bar = bar
        .child(el().grow(1.0))
        .child(connection::reading(s, t).mr(4.0));
    let monster = s.tab == Tab::Monster;
    bar = bar.child(icon_button(
        t,
        "Monster",
        &icons::CAN,
        "Monster collection",
        if monster {
            Variant::Active
        } else {
            Variant::Ghost
        },
        Some(Message::ShowTab(if monster {
            Tab::Home
        } else {
            Tab::Monster
        })),
    ));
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
    s.tab != Tab::Statistics && server_window(s) && (connecting || s.rail_sessions().count() > 1)
}

fn home(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    rail_menu(s, k, layer);
    servers_overlay(s, k, layer);
    // A server coming back from a dropped connection keeps its window: only a first connect
    // shows the connecting pane.
    if server_window(s) {
        let reconnecting = !s.server().connected && s.server().reconnecting;
        if !s.server().connected && !reconnecting {
            return row().w_full().h_full().child(server_rail(s, t, k)).child(
                pane(t)
                    .fill(t.stage)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(connecting_pane(s, t)),
            );
        }
        // One server has nothing to switch between, so there is no rail: its name in the
        // title bar lists the others.
        let hidden = s.rail_sessions().count() < 2;
        let window = row()
            .w_full()
            .h_full()
            .children((!hidden).then(|| server_rail(s, t, k)))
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
                    pane(t).child(monster::view(s, cx, t, k))
                } else {
                    pane(t)
                        .fill(t.stage)
                        .child(streams::view(s, cx, t, k, layer))
                }
                .key("main-pane")
                .grow(1.0)
                .min_w(0.0)
                // Over the stage's corner, so opening it never moves what is on the stage.
                .children(chat::corner(s, cx, t, k, layer)),
            );
        if reconnecting {
            return reconnecting_window(s, t, window);
        }
        if let Some(silence) = unstable(s) {
            return unstable_window(t, silence, window);
        }
        return window;
    }
    saved_servers(s, t, k)
}

/// How long a connected server has answered nothing and how bad that is, once it is long enough
/// to say so.
pub(super) fn unstable(s: &App) -> Option<(u64, usage::Health)> {
    let session = s.server();
    let quality = session.connection_usage;
    if !session.connected {
        return None;
    }
    Some((quality.server_silent_seconds?, quality.silence_health()?))
}

/// The server's window as it is, under a band saying the server has stopped answering, coloured
/// by how long. It stays usable: the connection may come back by itself before it times out.
fn unstable_window(t: &Theme, (seconds, health): (u64, usage::Health), window: El) -> El {
    let color = t.health(health);
    let band = row()
        .key("unstable-band")
        .w_full()
        .h(40.0)
        .pl(size::EDGE)
        .gap(size::LEAD_GAP)
        .center_y()
        .fill(t.chrome.mix(color, 0.16))
        .child(
            el().absolute(0.0, 0.0)
                .w(3.0)
                .h_full()
                .fill(color)
                .a11y_hidden(),
        )
        .child(lead(pulse(color)))
        .child(text("Connection unstable").font(ty::BODY_STRONG).color(t.text))
        .child(
            muted(
                t,
                format!(
                    "No answer from the server for {seconds} s · reconnects by itself if it doesn't come back"
                ),
            )
            .grow(1.0)
            .min_w(0.0),
        )
        .child(
            el().pr(size::EDGE).child(button(
                t,
                "reconnect-now",
                "Reconnect Now",
                None,
                Variant::Secondary,
                Some(Message::Reconnect),
            )),
        );
    col()
        .w_full()
        .h_full()
        .child(band)
        .child(
            el().w_full()
                .h(1.0)
                .fill(t.chrome.mix(color, 0.4))
                .a11y_hidden(),
        )
        .child(
            el().key("unstable-window")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(window),
        )
}

/// The server's last known channels and chat, dimmed and out of reach, under one line saying
/// the connection is coming back, why it isn't yet, and when it is next tried. The dot pulses
/// only while an attempt is under way, so a server that stays away for hours doesn't keep the
/// window drawing.
fn reconnecting_window(s: &App, t: &Theme, window: El) -> El {
    let session = s.server();
    let wait = session.retry_in(Instant::now());
    let strip = row()
        .key("reconnecting-strip")
        .w_full()
        .h(40.0)
        .px(size::EDGE)
        .gap(size::LEAD_GAP)
        .center_y()
        .fill(t.chrome)
        .child(lead(if wait.is_some() {
            lit_dot(t.fair)
        } else {
            pulse(t.fair)
        }))
        .child(text("Connection lost").font(ty::BODY_STRONG).color(t.text))
        .child(
            muted(
                t,
                reconnect_detail(
                    session.outage.map(|outage| outage.cause),
                    wait,
                    "reconnecting…",
                ),
            )
            .grow(1.0)
            .min_w(0.0),
        )
        .child(button(
            t,
            "reconnect-now",
            "Try Now",
            None,
            Variant::Secondary,
            (!session.stopping).then_some(Message::Reconnect),
        ))
        .child(button(
            t,
            "cancel-reconnecting",
            if session.stopping {
                "Stopping…"
            } else {
                "Disconnect"
            },
            None,
            Variant::Ghost,
            (!session.stopping).then_some(Message::Stop),
        ));
    col().w_full().h_full().child(strip).child(
        el().key("reconnecting-window")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .child(window.opacity(0.45).a11y_hidden())
            // Takes the presses meant for what is behind it, which can't act until it's back.
            .child(
                el().absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .on_press(|_: &mut App| {}),
            ),
    )
}

/// What the reconnecting strip says after "Connection lost": why it isn't back yet, then when it
/// is tried next, in whole seconds rounded up so it never reads 0 while it still waits. `trying`
/// stands there while an attempt is under way.
fn reconnect_detail(
    cause: Option<client::Cause>,
    wait: Option<std::time::Duration>,
    trying: &str,
) -> String {
    let next = match wait {
        Some(wait) => {
            let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
            format!("trying again in {seconds} s")
        }
        None => trying.to_owned(),
    };
    match cause {
        // Asked for, there is nothing to explain.
        None | Some(client::Cause::Requested) => {
            let mut next = next;
            next[..1].make_ascii_uppercase();
            next
        }
        Some(cause) => format!("{} · {next}", cause.sentence()),
    }
}

/// The saved servers, each with its own Connect. Only a microphone test holds them back.
/// The gap between the window's edge and its cards, and between the cards.
pub const INSET: f32 = 8.0;

/// A panel beside or in place of the sidebar. The frame's own tone; the stage takes a darker one.
fn pane(t: &Theme) -> El {
    col().h_full().fill(t.canvas)
}

fn saved_servers(s: &App, t: &Theme, k: &Kit) -> El {
    let busy = s.loopback && !s.idle();
    let mut content = col().w_full().gap(14.0);
    if let Some(saved) = s.saved.as_ref().filter(|_| !s.servers.is_empty()) {
        content = content.child(
            // Steps in by the rows' own padding, so the heading stands over their tiles.
            row()
                .w_full()
                .px(8.0)
                .gap(8.0)
                .center_y()
                .child(heading(t, "Saved Servers").grow(1.0))
                // Who you connect as: a plain caption, not a control.
                .child(
                    text(format!("Connect as {}", saved.nickname))
                        .font(ty::SMALL)
                        .color(t.muted)
                        .truncate_fade()
                        .min_w(0.0),
                )
                .child(icon_button(
                    t,
                    "add-server",
                    &icons::PLUS,
                    "Add server",
                    Variant::Ghost,
                    Some(Message::AddServer),
                )),
        );
        let ready = s.permissions.pending.is_none();
        let mut list = col().key("server-list").w_full().gap(2.0);
        for (index, server) in s.servers.iter().enumerate() {
            let session = s.session_at(&server.address);
            if index > 0 {
                // Inset by the rows' own padding, so it ends where the Connect buttons do.
                list = list.child(el().h(1.0).w_full().px(8.0).child(divider(t)));
            }
            list = list.child(server_row(t, index, server, session, busy, ready));
        }
        content = content.child(
            k.scroll_bar(
                col()
                    .key("servers-scroll")
                    .w_full()
                    .max_h(300.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .scroll_edge_fade(12.0)
                    .child(list),
            ),
        );
        // Only while something is under way: idle, the buttons say all there is.
        let mut status = row().w_full().px(8.0).gap(8.0).center_y();
        if !s.server().stopping {
            status = status.child(if s.loopback {
                pulse(t.live)
            } else {
                attempt_dot(s.server(), t)
            });
        }
        status = status
            .child(muted(t, connect_status(s.server())).grow(1.0).min_w(0.0))
            .children(try_now(s.server(), t));
        if busy && s.loopback {
            status = status.child(button(
                t,
                "stop-test",
                if s.server().stopping {
                    "Stopping…"
                } else {
                    "Stop Test"
                },
                Some(&icons::STOP),
                Variant::Secondary,
                (!s.server().stopping).then_some(Message::Stop),
            ));
        }
        content = content.children((!s.idle()).then(|| {
            status
                .key("status")
                .pt(4.0)
                .transition(Transition::opacity())
        }));
    } else {
        content = content
            .px(8.0)
            .child(super::widgets::title(t, "No saved server yet"))
            .child(
                button(
                    t,
                    "open-settings",
                    "Add Server",
                    Some(&icons::PLUS),
                    Variant::Primary,
                    Some(Message::AddServer),
                )
                .self_end(),
            );
    }
    let hero = card(t)
        .key("saved-server")
        .max_w(560.0)
        .padding(12.0)
        .py(16.0)
        .child(content);
    // A snapshot is one frame: it shows the card settled, not the first frame of its fade.
    let hero = if super::snapping() {
        hero
    } else {
        hero.sequence(rune::Sequence::new(ENTRANCE).delay(0.05))
    };
    col()
        .w_full()
        .h_full()
        .padding(size::PAGE)
        .center()
        .child(hero)
}

/// One saved server: its name and address, and Connect — or Cancel while it connects.
fn server_row(
    t: &Theme,
    index: usize,
    server: &crate::settings::Server,
    session: Option<&crate::ServerSession>,
    busy: bool,
    ready: bool,
) -> El {
    let mine = session.is_some();
    let named = !server.name.trim().is_empty();
    let mut names = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(server.title().to_owned())
            .font(ty::BODY_STRONG)
            .color(t.text)
            .truncate_fade(),
    );
    if named {
        names = names.child(
            text(server.address.clone())
                .font(ty::SMALL)
                .color(t.muted)
                .truncate_fade(),
        );
    }
    let (label, action) = if let Some(session) = session {
        (
            if session.stopping {
                "Stopping…"
            } else {
                "Cancel"
            },
            (!session.stopping).then_some(Message::StopServer(session.id)),
        )
    } else {
        (
            "Connect",
            (!busy && ready).then_some(Message::Connect(index)),
        )
    };
    // The first server is the window's default button, so Return connects to it.
    let default = index == 0 && !busy;
    let mut connect = button(
        t,
        &format!("connect-{index}"),
        label,
        Some(if mine {
            &icons::DISCONNECT
        } else {
            &icons::CONNECT
        }),
        if default {
            Variant::Primary
        } else {
            Variant::Secondary
        },
        action,
    )
    .help(if mine {
        format!("Cancel connecting to {}", server.title())
    } else if busy {
        "Stop the microphone test first".to_owned()
    } else {
        format!("Connect to {}", server.title())
    });
    if default {
        connect = connect.default_button();
    }
    // A plain list row, led by the same coloured tile the server has on the rail and in the
    // sidebar; only the server being connected is tinted.
    row()
        .key(format!("server-{index}"))
        .w_full()
        .min_h(52.0)
        .px(8.0)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .radius(radius::ROW)
        .fill(if mine {
            t.accent.alpha(0.10)
        } else {
            t.accent.alpha(0.0)
        })
        .motion(motion::QUICK)
        .child(saved_tile(server.title()))
        .child(names)
        .child(connect)
}

/// The tile that leads a saved server's row, here and in Settings.
pub(super) fn saved_tile(title: &str) -> El {
    el().size(32.0, 32.0)
        .radius(radius::CONTROL)
        .center()
        .fill(tile_colour(title))
        .child(
            text(initials(title))
                .font(ty::SMALL_STRONG)
                .color(rune::Color::WHITE),
        )
        .a11y_hidden()
}

/// The saved servers' fade-in. It starts just above nothing: a press lands where the last painted
/// frame had something to press, and a sequence that starts at zero paints nothing there until
/// the pointer moves, so a tap right after the start would be lost.
const ENTRANCE: &[rune::Beat] = &[rune::Beat::new(0.0).opacity(0.01), rune::Beat::new(0.25)];

const RAIL_TILE: f32 = 44.0;
/// The rail's width: the tile with `INSET` either side, as wide as the gap between the cards.
pub const RAIL: f32 = RAIL_TILE + 2.0 * INSET;

/// Up to two letters that stand for a server: its first two words, or its first two letters.
pub(super) fn initials(name: &str) -> String {
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let first = words.next().unwrap_or_default();
    let letters: Vec<char> = match words.next() {
        Some(second) => first
            .chars()
            .take(1)
            .chain(second.chars().take(1))
            .collect(),
        None => first.chars().take(2).collect(),
    };
    letters
        .into_iter()
        .flat_map(char::to_uppercase)
        .take(2)
        .collect()
}

/// The hues a server or a person may get: eight, evenly apart at one lightness and strength,
/// so tiles sit together as a set and none passes for a status colour.
const TILE_HUES: [f32; 8] = [20.0, 65.0, 110.0, 165.0, 210.0, 255.0, 300.0, 340.0];

/// A colour of its own for each server, the same every time it's connected.
pub(super) fn tile_colour(name: &str) -> rune::Color {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    rune::oklch(0.55, 0.12, TILE_HUES[hash as usize % TILE_HUES.len()])
}

/// A tile's marker for pokes that arrived while another server was active.
fn poke_marker(t: &Theme, pokes: u32) -> El {
    let mut marker = row()
        .absolute(20.0, -6.0)
        .h(20.0)
        .px(5.0)
        .gap(2.0)
        .center()
        .radius(radius::PILL)
        .fill(t.accent)
        .border(2.0, t.canvas)
        .a11y_hidden()
        .child(icon(&icons::HAND, 11.0).color(t.on_accent));
    if pokes > 1 {
        marker = marker.child(
            text(pokes.min(99).to_string())
                .font(ty::CAPTION)
                .color(t.on_accent),
        );
    }
    marker
}

/// One server on the rail: its tile, and beneath it your microphone or sound there while
/// either is off, struck through as the tree draws everyone's. On is the usual state and
/// shows nothing.
fn rail_entry(t: &Theme, session: &crate::ServerSession, active: bool) -> El {
    let name = session.title().to_owned();
    let mut tile = el()
        .size(RAIL_TILE, RAIL_TILE)
        .radius(RAIL_TILE / 2.0)
        .center()
        .fill(tile_colour(&name))
        .motion(motion::QUICK)
        .child(
            text(initials(&name))
                .font(ty::BODY_STRONG)
                .color(rune::Color::WHITE),
        );
    if !session.talking.is_empty() {
        tile = tile.border(2.0, t.good);
    }
    // The server on screen wears a ring; the tile keeps its shape.
    if active {
        tile = tile.outline(2.0, 2.0, t.accent);
    }
    let unread = session.chat.unread_private();
    if session.unseen_pokes > 0 {
        tile = tile.child(poke_marker(t, session.unseen_pokes));
    } else if unread > 0 && !active {
        // Private messages waiting on a server that isn't on screen.
        tile = tile.child(
            chat::badge(t, unread, t.private)
                .absolute(22.0, -5.0)
                .border(2.0, t.canvas)
                .h(20.0)
                .min_w(20.0)
                .radius(10.0),
        );
    }
    if !session.connected && !session.stopping {
        tile = tile.child(
            el().absolute(32.0, 32.0)
                .size(14.0, 14.0)
                .radius(7.0)
                .center()
                .fill(t.canvas)
                .child(pulse(t.fair)),
        );
    }
    let off = [
        (session.microphone_off(), &icons::MIC_OFF_GLYPH),
        (session.deafened, &icons::HEADPHONE_OFF_GLYPH),
    ];
    let status = off.iter().any(|(is_off, _)| *is_off).then(|| {
        row().gap(4.0).center_y().children(
            off.iter()
                .filter(|(is_off, _)| *is_off)
                .map(|(_, glyph)| struck(t, glyph, &icons::STRIKE, 13.0)),
        )
    });
    // Global shortcuts act on the server on screen, which the tooltip says where it matters.
    let help = if active {
        format!("{name}\nShortcuts control this server")
    } else {
        name.clone()
    };
    row()
        .key(format!("rail-{}", session.id.0))
        .role("button")
        .w_full()
        .center()
        .help(help)
        .label(name)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(send(Message::SwitchServer(session.id)))
        .on_secondary_press({
            let id = session.id;
            move |s: &mut App, point: PointerPress, _: &mut Tx| {
                s.ui.rail_menu = Some((id, point));
            }
        })
        .child(col().gap(5.0).center().child(tile).children(status))
}

/// Right-clicking a server in the rail.
fn rail_menu(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some((id, point)) = s.ui.rail_menu else {
        return;
    };
    let Some(session) = s.rail_sessions().find(|session| session.id == id) else {
        return;
    };
    let saved = s
        .servers
        .iter()
        .position(|server| server.address.trim() == session.address.trim());
    let mut menu = context_menu("rail-menu", el(), Some(point))
        .min_width(180.0)
        .on_close(|s: &mut App| s.ui.rail_menu = None)
        .group_label(session.title().to_owned());
    if let Some(index) = saved {
        menu = menu.item(
            MenuItem::new("Edit Server…")
                .icon(&icons::PENCIL)
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    s.ui.rail_menu = None;
                    dispatch(s, tx, Message::EditServer(index));
                }),
        );
    }
    let menu = menu.item(
        MenuItem::new("Disconnect")
            .icon(&icons::DISCONNECT)
            .danger(true)
            .disabled(session.stopping)
            .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                s.ui.rail_menu = None;
                dispatch(s, tx, Message::StopServer(id));
            }),
    );
    let _ = menu.build(k, layer);
}

/// The servers you're connected to, down the left of the window.
fn server_rail(s: &App, t: &Theme, k: &Kit) -> El {
    let mut tiles = col().w_full().pt(10.0).pb(12.0).gap(12.0);
    for session in s.rail_sessions() {
        tiles = tiles.child(rail_entry(t, session, s.active == Some(session.id)));
    }
    tiles = tiles
        .child(
            row()
                .w_full()
                .center()
                .child(el().w(32.0).h(1.0).fill(t.hairline)),
        )
        .child(
            row().w_full().center().child(
                Menu::new(SERVERS_RAIL)
                    .open(s.ui.servers_menu == Some(ServersMenu::Rail))
                    .trigger(
                        el().key("rail-add")
                            .role("button")
                            .label("Connect to another server")
                            .help("Connect to another server")
                            .size(RAIL_TILE, RAIL_TILE)
                            .radius(RAIL_TILE / 2.0)
                            .center()
                            .fill(t.surface)
                            .border(1.0, t.hairline)
                            .focusable(true)
                            .cursor(rune::Cursor::Pointer)
                            .hover(t.wash(0.08))
                            .on_press(|s: &mut App| {
                                s.ui.servers_menu = match s.ui.servers_menu {
                                    Some(ServersMenu::Rail) => None,
                                    _ => Some(ServersMenu::Rail),
                                };
                            })
                            .child(icon(&icons::PLUS, 18.0).color(t.muted).a11y_hidden()),
                    )
                    .build_trigger(k),
            ),
        );
    col()
        .key("server-rail")
        .w(RAIL)
        .h_full()
        .child(scroll_page(k, "rail-scroll", tiles))
}

/// The servers' menu under the server's name, and beside the rail's +.
const SERVERS: &str = "servers";
const SERVERS_RAIL: &str = "servers-rail";

/// A server's round initials at a menu row's size, in the hue its rail tile has.
fn server_tile(name: &str, size: f32) -> El {
    el().size(size, size)
        .radius(size / 2.0)
        .center()
        .fill(tile_colour(name))
        .child(
            text(initials(name))
                .font(rune::TextStyle::new((size * 0.44).round(), 650.0))
                .color(rune::Color::WHITE),
        )
        .a11y_hidden()
}

/// What the servers' menu lists: under the name, the ones you are on while there are several,
/// to switch between (`joined`; the rail's + stands beside their tiles); the saved ones, which
/// a press connects to; and the way to add one.
fn servers_menu(s: &App, key: &str, joined: bool) -> Menu {
    let mut menu = Menu::new(key)
        .label("Servers")
        .min_width(220.0)
        .on_close(|s: &mut App| s.ui.servers_menu = None);
    let pick = |item: MenuItem, message: Message| {
        item.on_select_tx(move |s: &mut App, tx: &mut Tx| {
            s.ui.servers_menu = None;
            dispatch(s, tx, message.clone());
        })
    };
    let several = joined && s.rail_sessions().count() > 1;
    for session in s.rail_sessions().filter(|_| several) {
        let name = session.title().to_owned();
        let active = s.active == Some(session.id);
        let unread = session.chat.unread_private();
        let mut item = MenuItem::new(name.clone())
            .key(format!("servers-on-{}", session.id.0))
            .lead(server_tile(&name, size::LEAD))
            .checked(active);
        if unread > 0 && !active {
            item = item.badge(unread.min(99).to_string());
        }
        menu = menu.item(pick(item, Message::SwitchServer(session.id)));
    }
    let saved: Vec<_> = s
        .servers
        .iter()
        .enumerate()
        .filter(|(_, server)| s.session_at(&server.address).is_none())
        .collect();
    if several && !saved.is_empty() {
        menu = menu.separator();
    }
    let rows = several || !saved.is_empty();
    // One connection is asked for at a time.
    let busy = s.permissions.pending.is_some();
    for (index, server) in saved {
        let name = server.title().to_owned();
        let mut item = MenuItem::new(name.clone())
            .key(format!("servers-saved-{index}"))
            .lead(server_tile(&name, size::LEAD).opacity(0.75))
            .shortcut("Connect")
            .disabled(busy);
        // A named server's address is its tooltip: the row has room for the name only.
        if !server.name.trim().is_empty() {
            item = item.help(server.address.clone());
        }
        menu = menu.item(pick(item, Message::Connect(index)));
    }
    if rows {
        menu = menu.separator();
    }
    menu = menu.item(pick(
        MenuItem::new("Add Server…")
            .key("servers-add")
            .icon(&icons::PLUS),
        Message::AddServer,
    ));
    // The server on screen: what of it the tree shows. The rail's + is about the others.
    if joined && s.live() {
        let all = s.subscribe_all.load(std::sync::atomic::Ordering::Relaxed);
        menu = menu.separator().item(pick(
            MenuItem::new("Show Every Channel's People")
                .icon(&icons::USER)
                .key("servers-everyone")
                .checked(all),
            Message::ToggleSubscribeAll,
        ));
    }
    menu
}

/// The open servers' menu: hanging under the server's name, or beside the rail's +.
fn servers_overlay(s: &App, k: &Kit, layer: &mut Vec<El>) {
    match s.ui.servers_menu {
        Some(ServersMenu::Name) => {
            // Until the name has been laid out, where it stands.
            let [x, y, _, tall] = rune::memo::layout("server-switch").unwrap_or([
                WORDS - 6.0,
                (size::HEADER - size::CONTROL) / 2.0,
                0.0,
                size::CONTROL,
            ]);
            servers_menu(s, SERVERS, true)
                .open(true)
                .at(x, y + tall + 4.0)
                .min_width(248.0)
                .max_width(320.0)
                .build_overlay(k, layer);
        }
        Some(ServersMenu::Rail) => servers_menu(s, SERVERS_RAIL, false)
            .open(true)
            .placement(Placement::RightStart)
            .gutter(10.0)
            .build_overlay(k, layer),
        None => {}
    }
}

/// While the tree shows only your own channel's people, a lit eye beside the server's name says
/// so and undoes it. Seeing everyone is the usual state, and shows nothing.
fn narrowed(s: &App, t: &Theme) -> Option<El> {
    let all = s.subscribe_all.load(std::sync::atomic::Ordering::Relaxed);
    (!all).then(|| {
        icon_button(
            t,
            "subscribe-all",
            &icons::EYE_OFF,
            "You see only your own channel's people · show everyone",
            Variant::Active,
            Some(Message::ToggleSubscribeAll),
        )
    })
}

/// How many people are on this server. Nothing while you see only your own channel's.
fn online(s: &App) -> Option<String> {
    if !s.subscribe_all.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let count: usize = s
        .server()
        .state
        .channels
        .iter()
        .map(|channel| channel.members.len())
        .sum();
    Some(format!("{count} online"))
}

/// The server's name in the title bar, which is also where the servers are: pressed,
/// it lists the saved ones to connect to and, with several joined, the others to switch to. A
/// right-click has this server's own menu, as its tile in the rail has.
fn server_name(s: &App, t: &Theme, k: &Kit, name: String) -> El {
    let open = s.ui.servers_menu == Some(ServersMenu::Name);
    let id = s.server().id;
    let mut switch = row()
        .key("server-switch")
        .role("button")
        .label(format!("{name}, servers"))
        .help(match online(s) {
            Some(online) => format!("{online} · switch server or connect to another"),
            None => "Switch server or connect to another".to_owned(),
        })
        .expanded(open)
        .shrink()
        .min_w(0.0)
        .h(size::CONTROL)
        .ml(-6.0)
        .px(6.0)
        .gap(5.0)
        .center_y()
        .radius(radius::ROW)
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .on_press(|s: &mut App| {
            s.ui.servers_menu = match s.ui.servers_menu {
                Some(ServersMenu::Name) => None,
                _ => Some(ServersMenu::Name),
            };
        })
        .on_secondary_press(move |s: &mut App, point: PointerPress, _: &mut Tx| {
            s.ui.rail_menu = Some((id, point));
        })
        .child(
            text(name)
                .font(ty::SERVER)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0),
        )
        .child(
            icon(&icons::CHEVRON_DOWN, 12.0)
                .color(if open { t.text } else { t.faint })
                .a11y_hidden(),
        );
    if open {
        switch = switch.fill(t.wash(0.07));
    }
    Menu::new(SERVERS)
        .open(open)
        .at(0.0, 0.0)
        .trigger(switch)
        .build_trigger(k)
        .shrink()
        .min_w(0.0)
        .max_w(360.0)
}

/// What a server that isn't connected yet is doing. One that connects by itself, at sign-in or
/// after an update, says why it isn't there yet and when it is tried next.
fn connect_status(session: &crate::ServerSession) -> String {
    match session.outage.filter(|_| !session.stopping) {
        Some(outage) => reconnect_detail(
            Some(outage.cause),
            session.retry_in(Instant::now()),
            "trying again…",
        ),
        None => session.status.clone(),
    }
}

/// It pulses only while an attempt is under way, as the reconnecting strip's does.
fn attempt_dot(session: &crate::ServerSession, t: &Theme) -> El {
    if session.retry_in(Instant::now()).is_some() {
        lit_dot(t.fair)
    } else if session.outage.is_some() {
        pulse(t.fair)
    } else {
        pulse(t.accent)
    }
}

/// Makes the next attempt of a server that keeps trying now.
fn try_now(session: &crate::ServerSession, t: &Theme) -> Option<El> {
    (session.outage.is_some() && !session.stopping).then(|| {
        button(
            t,
            "reconnect-now",
            "Try Now",
            None,
            Variant::Secondary,
            Some(Message::Reconnect),
        )
    })
}

/// The main pane while the server on screen is still connecting.
fn connecting_pane(s: &App, t: &Theme) -> El {
    let session = s.server();
    col()
        .key("server-connecting")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .padding(size::PAGE)
        .center()
        .gap(12.0)
        .child(heading(t, session.title().to_owned()).truncate_fade())
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(attempt_dot(session, t))
                .child(muted(t, connect_status(session))),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .children(try_now(session, t))
                .child(button(
                    t,
                    "cancel-connecting",
                    if session.stopping {
                        "Stopping…"
                    } else {
                        "Cancel"
                    },
                    Some(&icons::DISCONNECT),
                    Variant::Secondary,
                    (!session.stopping).then_some(Message::Stop),
                )),
        )
}

/// The sidebar, always `size::SIDEBAR` wide: the channels and who is in them, then the log, then
/// what is yours: your share and your voice.
fn sidebar(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    members::menu(s, t, k, layer);
    channel_menu(s, k, layer);
    streams::share_menu(s, t, k, layer);
    members::ghost(s, t, layer);
    let log = log::view(s, cx, t, k);
    pane(t)
        .key("sidebar")
        .w(size::SIDEBAR)
        // The channel list takes the free height, so the voice controls sit at the bottom. Its
        // scroll bar runs along the sidebar's edge, past whatever a row ends in.
        .child(col().grow(1.0).min_h(0.0).w_full().child(scroll_page(
            k,
            "channel-scroll",
            channel_tree(s, t).px(ROW_EDGE).pt(2.0).pb(8.0),
        )))
        .children(selection_bar(s, t))
        .child(log)
        .child(voice_controls(s, t, k))
}

/// The line between the sidebar and the stage.
const EDGE_LINE: f32 = 1.0;
/// Where words start in the sidebar, from its left edge.
pub(super) const WORDS: f32 = size::EDGE + size::LEAD + size::LEAD_GAP;

/// The chevron that folds a channel, turned down while it is open.
fn chevron(t: &Theme, collapsed: bool) -> El {
    icon(&icons::CHEVRON_RIGHT, 12.0)
        .color(t.faint)
        .rotate(if collapsed {
            0.0
        } else {
            std::f32::consts::FRAC_PI_2
        })
        .motion(motion::QUICK)
        .a11y_hidden()
}

/// While several members are picked: how many, and how to drop the selection.
fn selection_bar(s: &App, t: &Theme) -> Option<El> {
    if s.server().selected_members.len() < 2 {
        return None;
    }
    Some(
        row()
            .key("selection")
            .mx(size::EDGE)
            .mb(8.0)
            .gap(8.0)
            .px(10.0)
            .py(6.0)
            .center_y()
            .radius(radius::ROW)
            .fill(t.accent.alpha(0.10))
            .transition(Transition::opacity())
            .child(
                faint(
                    t,
                    format!(
                        "{} selected · drag onto a channel or right-click",
                        s.server().selected_members.len()
                    ),
                )
                .grow(1.0),
            )
            .child(icon_button(
                t,
                "clear-selection",
                &icons::X,
                "Clear selection · Esc",
                Variant::Ghost,
                Some(Message::ClearSelection),
            )),
    )
}

/// What is yours, at the very foot of the sidebar: going live or what you share, your
/// microphone, your sound and the way out, then your microphone's level.
fn voice_controls(s: &App, t: &Theme, k: &Kit) -> El {
    let enabled = s.server().connected && !s.loopback && !s.server().stopping;
    // Deafening keeps the microphone off, but the mute button still changes your own mute,
    // which is what you get back once you undeafen. The icon shows what is sent: nothing.
    let deafened_open = s.server().deafened && !s.server().muted && s.server().state.can_talk;
    let mut controls = row().w_full().gap(6.0).center_y();
    for (key, glyph, label, message, off, on) in [
        (
            "mute",
            s.microphone_icon().glyph(),
            microphone_help(s, deafened_open),
            Message::Mute,
            (s.microphone_icon() == crate::Icon::MicOff).then_some(&icons::MIC_OFF_GLYPH),
            enabled,
        ),
        (
            "deafen",
            s.playback_icon().glyph(),
            with_key(
                if s.server().deafened {
                    "Undeafen"
                } else {
                    "Deafen"
                }
                .to_owned(),
                &s.keybinds.toggle_deafen,
            ),
            Message::Deafen,
            s.server().deafened.then_some(&icons::HEADPHONE_OFF_GLYPH),
            enabled,
        ),
    ] {
        // Off is drawn as the tree and the rail draw it: the glyph plain, only its strike red.
        // The button itself stays plain, so red beside it can mean one thing, a live share.
        let glyph = match off {
            Some(off) => struck(t, off, &icons::STRIKE, 16.0),
            None => icon(glyph, 16.0).color(t.text).a11y_hidden(),
        };
        controls = controls.child(voice_button(icon_button_with(
            t,
            key,
            glyph,
            label,
            Variant::Quiet,
            on.then_some(message),
        )));
    }
    // The way out stands apart from what you switch while you talk, as on a stream's bar.
    controls = controls
        .child(vertical_divider(t, 18.0).mx(1.0))
        .child(voice_button(icon_button(
            t,
            "disconnect",
            &icons::DISCONNECT,
            "Disconnect",
            Variant::Hangup,
            (!s.server().stopping).then_some(Message::Stop),
        )));
    // No frames inside, so it reads as one place rather than a stack of boxes. Your
    // microphone's meter runs under the whole row, its track always there so nothing moves when
    // you mute: it fills while you are heard.
    let mut panel = col()
        .key("voice-panel")
        .w_full()
        .px(size::EDGE)
        .pt(10.0)
        .pb(size::EDGE)
        .gap(8.0)
        .children(divider_over(s, t));
    if s.server().streaming.sharing.active() {
        panel = panel.child(streams::live_bar(s, t, k));
    }
    panel
        .children(share_row(s, t))
        .child(controls)
        .child(live_meter(t, "mic-level", s.microphone_meter(), t.good))
}

/// The hairline over your controls, while the log stands open above them.
fn divider_over(s: &App, t: &Theme) -> Option<El> {
    (!s.log_pane.collapsed).then(|| divider(t).mt(-10.0).mb(2.0))
}

/// The microphone button's tooltip: why it is on or off, what a click does with its global
/// key, and how you talk in push-to-talk or voice activation.
fn microphone_help(s: &App, deafened_open: bool) -> String {
    let action = if s.server().muted {
        "Unmute microphone"
    } else if deafened_open {
        "Mute microphone · it stays off while you're deafened"
    } else {
        "Mute microphone"
    };
    let mut help = format!(
        "Microphone: {}
{}",
        s.microphone_status(),
        with_key(action.to_owned(), &s.keybinds.toggle_mute)
    );
    match s.transmission.mode {
        crate::transmission::Mode::PushToTalk => {
            let key = s.keybinds.push_to_talk.trim();
            help.push_str(if key.is_empty() {
                "
Push-to-talk · no key set"
            } else {
                "
Push-to-talk · hold "
            });
            help.push_str(key);
        }
        crate::transmission::Mode::VoiceActivation => help.push_str(
            "
Voice activation",
        ),
        crate::transmission::Mode::Continuous => {}
    }
    help
}

/// A control's help with the global key bound to it, as "Settings · Ctrl+," reads.
fn with_key(mut help: String, key: &str) -> String {
    let key = key.trim();
    if !key.is_empty() {
        help.push_str(" · ");
        help.push_str(key);
    }
    help
}

/// Going live, always over the voice buttons: your main screen with one click, whether its sound
/// goes along, and the dialog that chooses everything about a share. The three are one control,
/// since the two small ones say how the large one goes live. A game you are playing gets a line
/// of its own. Once you share, the live bar takes this one's place. Plain until then; the live
/// colour belongs to streams that are running.
fn share_row(s: &App, t: &Theme) -> Option<El> {
    if !streams::can_share(s) || s.server().streaming.sharing.active() {
        return None;
    }
    let sources = streams::quick_sources(s);
    let mut lines = col().key("share").w_full().gap(6.0);
    for (index, source) in sources.iter().enumerate().skip(1) {
        lines = lines.child(share_button(
            t,
            &format!("share-{index}"),
            streams::quick_icon(source),
            &source.name,
            streams::quick_share_help(s, source),
            Message::QuickShare(source.clone()),
        ));
    }
    let main = match sources.first() {
        Some(source) => share_button(
            t,
            "share-screen",
            streams::quick_icon(source),
            if crate::streaming::publishing::SourceGroup::of(&source.kind)
                == crate::streaming::publishing::SourceGroup::Screen
            {
                "Share"
            } else {
                &source.name
            },
            streams::quick_share_help(s, source),
            Message::QuickShare(source.clone()),
        ),
        None => share_button(
            t,
            "share-screen",
            &icons::SCREEN_SHARE,
            "Share",
            "Choose what to share".to_owned(),
            Message::OpenShare(None),
        ),
    };
    let sound = s.share_defaults.audio;
    let rule = || vertical_divider(t, 16.0);
    Some(
        lines.child(
            row()
                .key("share-bar")
                .w_full()
                .center_y()
                .radius(radius::CONTROL)
                .fill(t.wash(0.07))
                .child(main.fill(rune::Color::TRANSPARENT).grow(1.0).min_w(0.0))
                .child(rule())
                .child(share_side(icon_button(
                    t,
                    "share-sound",
                    if sound {
                        &icons::VOLUME_2
                    } else {
                        &icons::VOLUME_OFF
                    },
                    if sound {
                        "Your PC's sound goes along when you share · leave it out"
                    } else {
                        "Only the picture goes out when you share · send your PC's sound along"
                    },
                    if sound {
                        Variant::Active
                    } else {
                        Variant::Ghost
                    },
                    Some(Message::ShareSound(!sound)),
                )))
                .child(rule())
                .child(share_side(icon_button(
                    t,
                    "share-options",
                    &icons::SLIDERS,
                    "Share options: a window or camera, the quality, and who may watch",
                    Variant::Ghost,
                    Some(Message::OpenShare(None)),
                ))),
        ),
    )
}

/// The height of what you press at the sidebar's foot, a little taller than the rest.
pub(super) const VOICE_BUTTON: f32 = 34.0;

/// One thing to go live with, as wide as it can be.
fn share_button(
    t: &Theme,
    key: &str,
    glyph: &'static rune::Icon,
    label: &str,
    help: String,
    message: Message,
) -> El {
    row()
        .key(key.to_owned())
        .role("button")
        .label(help.clone())
        .help(help)
        .h(VOICE_BUTTON)
        .px(8.0)
        .gap(7.0)
        .center()
        .radius(radius::CONTROL)
        .fill(t.wash(0.07))
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .on_press(send(message))
        .child(icon(glyph, 15.0).color(t.text).a11y_hidden())
        .child(
            text(label.to_owned())
                .font(ty::BODY_STRONG)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0)
                .a11y_hidden(),
        )
}

/// What belongs to the share button beside it.
fn share_side(button: El) -> El {
    button.w(32.0).h(VOICE_BUTTON)
}

/// The voice buttons share the sidebar's width evenly.
fn voice_button(button: El) -> El {
    button.grow(1.0).h(VOICE_BUTTON)
}

/// How far a channel's subchannels and its people step in: one level, so both line up below it.
const CHANNEL_INDENT: f32 = 14.0;
/// The glyph that leads a name in the tree, and the gap after it: a channel's speaker, or
/// someone's voice dot.
const TREE_GLYPH: f32 = 15.0;
const TREE_GLYPH_GAP: f32 = 6.0;
/// What a lit row of the tree keeps clear of the sidebar's edges. It reaches past the buttons
/// below on both sides, so what the row holds can stand level with them.
pub(super) const ROW_EDGE: f32 = 6.0;
/// The column before a channel's glyph, for the chevron that folds it. As wide as it can be with
/// the names under the server's, in the title bar.
pub(super) const FOLD: f32 = WORDS - ROW_EDGE - TREE_GLYPH - TREE_GLYPH_GAP;
/// What a row keeps clear inside its right edge, so it ends level with the buttons below.
const ROW_END: f32 = size::EDGE - ROW_EDGE;
/// The extra space around a channel whose people show, on top of the tree's own gap, so they
/// sit closer to it than to the channel after them. Empty channels follow one another evenly.
const CHANNEL_GAP: f32 = 6.0;

fn channel_tree(s: &App, t: &Theme) -> El {
    let mut tree = col().key("channels").w_full().gap(2.0);
    let mut hidden_below = None;
    let mut people_above = false;
    let channels = &s.server().state.channels;
    for (index, channel) in channels.iter().enumerate() {
        if hidden_below.is_some_and(|depth| channel.depth > depth) {
            continue;
        }
        // Only a channel with people or subchannels under it has anything to fold away.
        let foldable = !channel.members.is_empty()
            || channels
                .get(index + 1)
                .is_some_and(|next| next.depth > channel.depth);
        hidden_below = None;
        let collapsed = s.server().collapsed_channels.contains(&channel.id);
        if collapsed {
            hidden_below = Some(channel.depth);
        }
        let people = !collapsed && !channel.members.is_empty();
        let spaced = index > 0 && (people || people_above || channel.spacer().is_some());
        people_above = people;
        let current = s
            .server()
            .state
            .current
            .as_ref()
            .is_some_and(|value| value.id == channel.id);
        let member_versions: Vec<_> = channel
            .members
            .iter()
            .map(|member| {
                // Elsewhere the reading is one fixed sentence: nothing to compare, or allocate.
                let (health, detail) = if current {
                    s.member_health(member, current)
                } else {
                    (usage::Health::Unknown, String::new())
                };
                (
                    health as u8,
                    detail,
                    s.server().talking.contains(&member.id),
                    s.server().selected_members.contains(&member.id),
                    s.ui.drag
                        .as_ref()
                        .is_some_and(|drag| drag.ids.contains(&member.id)),
                    s.is_streaming(member),
                    s.user_audio(&member.uid).muted,
                    // The row's tooltip names the volume you set.
                    s.user_audio(&member.uid).volume_percent,
                    private_unread(s, member),
                )
            })
            .collect();
        let can_join = s.server().can_request_join_channel(s.loopback, channel);
        let node = rune::memo(
            // The memo keys what it returns, so its id is the channel's own key.
            format!("channel-{}", channel.id),
            (
                channel,
                (collapsed, foldable, spaced),
                current,
                member_versions,
                t,
                can_join,
                s.server().stopping,
                s.server().connected,
                s.loopback,
                s.server().deafened,
                s.microphone_icon() == crate::Icon::MicOff,
                s.ui.drag.as_ref().and_then(|drag| drag.target),
            ),
            || {
                let gap = if spaced { CHANNEL_GAP } else { 0.0 };
                if let Some(spacer) = channel.spacer() {
                    return spacer_row(t, channel.id, &spacer).mt(gap);
                }
                // Every row runs the tree's full width, so its highlight does too; only what it
                // holds steps in.
                let step = channel.depth.min(8) as f32 * CHANNEL_INDENT;
                let hint = if current {
                    "Current channel"
                } else {
                    match channel.join_access {
                        client::JoinAccess::Denied => {
                            "You do not have permission to join this channel"
                        }
                        client::JoinAccess::UnsupportedCodec => {
                            "This channel uses an unsupported audio codec"
                        }
                        _ if channel.has_password => {
                            "Double-click to join · a password will be requested"
                        }
                        _ => "Double-click to join · right-click for options",
                    }
                };
                // The full name leads, since a long one is cut on the row.
                let hint = format!("{}\n{hint}", channel.name);
                let joinable = (!s.server().stopping && current) || can_join;
                // Where people are reads first: an empty channel steps back, one you can't
                // join further still.
                let ink = if current {
                    t.accent
                } else if !joinable {
                    t.faint
                } else if channel.members.is_empty() {
                    t.muted
                } else {
                    t.text
                };
                // Weight says the same in a second voice: yours strongest, then one with people
                // in it, then an empty one, so the server above stays the only heading.
                let weight = if current {
                    ty::TREE_STRONG
                } else if channel.members.is_empty() {
                    ty::TREE
                } else {
                    ty::TREE_MEDIUM
                };
                let mut name = row()
                    .key("name")
                    .role("button")
                    .label(channel.name.clone())
                    .help(hint)
                    .w_full()
                    .h(size::TREE_ROW)
                    .pl(step + FOLD)
                    .pr(ROW_END)
                    .gap(TREE_GLYPH_GAP)
                    .center_y()
                    .radius(radius::ROW)
                    .motion(motion::QUICK)
                    .child(
                        icon(
                            if channel.has_password {
                                &icons::LOCK
                            } else {
                                &icons::VOLUME
                            },
                            TREE_GLYPH,
                        )
                        .color(if current { t.accent } else { t.faint })
                        .a11y_hidden(),
                    )
                    .child(
                        text(channel.name.clone())
                            .font(weight)
                            .color(ink)
                            .truncate_fade()
                            .grow(1.0)
                            .min_w(0.0)
                            .a11y_hidden(),
                    );
                if !channel.members_visible {
                    name = name.child(
                        el().help("You can't see who is in this channel")
                            .label("Members not visible")
                            .child(icon(&icons::EYE_OFF, 13.0).color(t.faint)),
                    );
                }
                // Folded, it still says how many people it holds.
                if collapsed && !channel.members.is_empty() {
                    let count = channel.members.len();
                    let people = if count == 1 { "person" } else { "people" };
                    name = name.child(
                        text(count.to_string())
                            .font(ty::NUMERIC)
                            .color(if current { t.accent } else { t.muted })
                            .help(format!("{count} {people} in this channel"))
                            .label(format!("{count} {people}")),
                    );
                }
                let dropping =
                    s.ui.drag
                        .as_ref()
                        .is_some_and(|drag| drag.target == Some(channel.id));
                if dropping {
                    name = name
                        .fill(t.accent.alpha(0.24))
                        .border(1.0, t.accent.alpha(0.6));
                } else if current {
                    name = name.fill(t.accent.alpha(0.11));
                }
                // A click joins; Return joins the focused row.
                let id = channel.id;
                if joinable {
                    name = name
                        .focusable(true)
                        .cursor(rune::Cursor::Pointer)
                        .hover(t.wash(0.05))
                        .press(t.wash(0.09))
                        .on_press(send(Message::Join(id)))
                        .on_key(move |s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
                            if key.key != rune::Key::Enter {
                                return false;
                            }
                            dispatch(s, tx, Message::Join(id));
                            true
                        });
                }
                if s.server().connected && !s.loopback && !s.server().stopping {
                    name = name.on_secondary_press(
                        move |s: &mut App, point: PointerPress, _: &mut Tx| {
                            s.ui.member_menu = None;
                            s.ui.channel_menu = Some((id, point));
                        },
                    );
                }
                // Over the row's leading edge, so the row is one piece; nothing on a channel with
                // nothing to fold. It takes presses from the margin before it as well: a press
                // that misses it joins the channel.
                let disclosure = foldable.then(|| {
                    el().key("disclosure")
                        .role("button")
                        .label(if collapsed {
                            "Expand channel"
                        } else {
                            "Collapse channel"
                        })
                        .expanded(!collapsed)
                        .absolute(step - ROW_EDGE, 0.0)
                        .size(ROW_EDGE + FOLD, size::TREE_ROW)
                        .pl(ROW_EDGE)
                        .center()
                        .radius(6.0)
                        .focusable(true)
                        .cursor(rune::Cursor::Pointer)
                        .on_press(send(Message::ToggleChannel(channel.id)))
                        .child(
                            el().size(FOLD, 20.0)
                                .center()
                                .radius(4.0)
                                .hover(t.wash(0.08))
                                .child(chevron(t, collapsed)),
                        )
                });
                let mut node = col()
                    .key(format!("channel-{}", channel.id))
                    .w_full()
                    .gap(2.0)
                    .mt(gap)
                    .child(el().w_full().child(name).children(disclosure));
                if people {
                    let mut members = col()
                        .key("members")
                        .w_full()
                        .gap(2.0)
                        .transition(Transition::opacity());
                    for member in &channel.members {
                        members = members.child(members::interactive(
                            s,
                            t,
                            member,
                            member_row(s, t, member, current, step + CHANNEL_INDENT),
                        ));
                    }
                    node = node.child(members);
                }
                node
            },
        );
        tree = tree.child(node);
    }
    tree
}

/// A spacer channel: a section label across the tree, with nothing to join or click.
fn spacer_row(t: &Theme, id: u64, spacer: &client::Spacer) -> El {
    let label = text(match spacer.align {
        // Enough copies to cross the widest sidebar; the row clips the rest.
        client::SpacerAlign::Repeat if !spacer.text.is_empty() => spacer
            .text
            .repeat(160 / spacer.text.chars().count().max(1) + 1),
        _ => spacer.text.clone(),
    })
    .font(ty::SMALL_STRONG)
    .color(t.faint)
    .min_w(0.0)
    .a11y_hidden();
    let line = row()
        .key("name")
        .w_full()
        .h(size::TREE_ROW)
        // On the column of the channels' glyphs.
        .pl(FOLD)
        .pr(ROW_END)
        .center_y()
        .label(spacer.text.clone())
        .help(spacer.text.clone());
    let line = match spacer.align {
        client::SpacerAlign::Left => line.child(label.truncate_fade()),
        client::SpacerAlign::Center => line.justify_center().child(label.truncate_fade()),
        client::SpacerAlign::Right => line.justify_end().child(label.truncate_fade()),
        client::SpacerAlign::Repeat => line.child(label.truncate_fade_width(0.0).grow(1.0)),
    };
    col().key(format!("channel-{id}")).w_full().child(line)
}

/// Right-clicking a channel: join it, fold it, or make it the one you join on connecting.
fn channel_menu(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some((id, point)) = s.ui.channel_menu else {
        return;
    };
    let channels = &s.server().state.channels;
    let Some(index) = channels.iter().position(|channel| channel.id == id) else {
        return;
    };
    let channel = &channels[index];
    let current = s
        .server()
        .state
        .current
        .as_ref()
        .is_some_and(|value| value.id == id);
    let foldable = !channel.members.is_empty()
        || channels
            .get(index + 1)
            .is_some_and(|next| next.depth > channel.depth);
    let collapsed = s.server().collapsed_channels.contains(&id);
    let default = s.default_channel() == Some(id);
    let mut join = MenuItem::new("Join")
        .icon(&icons::CONNECT)
        .disabled(current || !s.can_request_join(id))
        .on_select_tx(move |s: &mut App, tx: &mut Tx| {
            s.ui.channel_menu = None;
            dispatch(s, tx, Message::Join(id));
        });
    if current {
        join = join.description("You're in this channel");
    }
    let mut menu = context_menu("channel-menu", el(), Some(point))
        .min_width(180.0)
        .on_close(|s: &mut App| s.ui.channel_menu = None)
        .group_label(channel.name.clone())
        .item(join)
        .item(
            MenuItem::new(if collapsed { "Expand" } else { "Collapse" })
                .icon(if collapsed {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                })
                .disabled(!foldable)
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    s.ui.channel_menu = None;
                    dispatch(s, tx, Message::ToggleChannel(id));
                }),
        );
    // Streams are announced by themselves; this is for the rare one that went unnoticed.
    if current {
        menu = menu.item(
            MenuItem::new("Look for Streams Again")
                .icon(&icons::REFRESH)
                .on_select_tx(|s: &mut App, tx: &mut Tx| {
                    s.ui.channel_menu = None;
                    dispatch(s, tx, Message::RefreshStreams);
                }),
        );
    }
    let menu = menu.separator().item(
        MenuItem::new("Join on Connect")
            .icon(&icons::HISTORY)
            .checked(default)
            .disabled(!s.server_saved())
            .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                s.ui.channel_menu = None;
                dispatch(s, tx, Message::DefaultChannel((!default).then_some(id)));
            }),
    );
    let _ = menu.build(k, layer);
}

/// The height of the caffeine level's line under a name.
const LEVEL_LINE: f32 = 13.0;

/// One person, `step` in from where a channel's row starts.
fn member_row(s: &App, t: &Theme, member: &client::Member, current: bool, step: f32) -> El {
    let mic_muted =
        member.mic_muted || (member.is_self && s.microphone_icon() == crate::Icon::MicOff);
    let sound_muted = member.sound_muted || (member.is_self && s.server().deafened);
    let talking = s.server().talking.contains(&member.id);
    let mic = if mic_muted {
        Mic::Muted
    } else if member.mic_deactivated {
        Mic::Deactivated
    } else {
        Mic::On
    };
    let glyph = step + FOLD;
    let mut entry = row()
        .w_full()
        .h(size::TREE_ROW)
        .pl(glyph)
        .pr(ROW_END)
        .gap(TREE_GLYPH_GAP)
        .center_y()
        .child(voice_icon(t, talking, mic, sound_muted));
    // Your own row is one of them, with nothing to tell it apart but its tooltip: you know your
    // name, and a note after it cost a long one its end.
    entry = entry.child(
        text(member.name.clone())
            // Someone talking reads in a heavier weight as well as by the ring.
            .font(if talking { ty::TREE_MEDIUM } else { ty::TREE })
            .color(t.text)
            .truncate_fade()
            .grow(1.0)
            // Gives way to the marks after it when the name is long.
            .min_w(0.0),
    );
    // The caffeine estimate is a note about the person too, quieter still, in whole milligrams.
    // It gets a line of its own under the name, so a long name gives up no room for it. The row
    // grows by that line, and what stands beside the name stays level with the name.
    let level = s
        .caffeine_beside(member, chrono::Utc::now().timestamp())
        .map(|mg| {
            let level = crate::monster::caffeine_text(mg);
            let whose = if member.is_self { "your" } else { "their" };
            row()
                .h(LEVEL_LINE)
                .mt(-4.0)
                .mb(4.0)
                .pl(glyph + TREE_GLYPH + TREE_GLYPH_GAP)
                .child(
                    text(level.clone())
                        .key(format!("member-caffeine-{}", member.id))
                        .font(ty::NUMERIC)
                        .color(t.faint)
                        .help(format!(
                            "About {level} of caffeine, estimated from {whose} cans"
                        ))
                        .label(format!("about {level} of caffeine")),
                )
        });
    let mut glow = None;
    if let Some(lit) = s.server().unboxed.get(&member.id)
        && let Some(level) = lit.glow(Instant::now() - lit.at)
    {
        glow = Some(monster::unboxed_glow(t, member.id, &lit.card, level));
        entry = entry.child(monster::unboxed_chip(t, &lit.card));
    }
    // Connection health only earns a place on the row when something is wrong; your own is
    // also in the title bar.
    let (health, detail) = s.member_health(member, current);
    let signal = match health {
        usage::Health::Fair => Some((2, t.fair)),
        usage::Health::Poor => Some((1, t.poor)),
        _ => None,
    };
    if let Some((lit, colour)) = signal {
        let help = format!("{} connection\n{detail}", health.label());
        entry = entry.child(signal_bars(t, lit, colour).help(help.clone()).label(help));
    }
    // Who watches you is marked where their names already are, so no list has to unfold for it.
    if let Some(help) = streams::watches_you(s, member.id) {
        entry = entry.child(
            el().key(format!("watches-you-{}", member.id))
                .help(help.clone())
                .label(help)
                .child(icon(&icons::EYE, 13.0).color(t.faint)),
        );
    }
    if s.is_streaming(member) {
        entry = entry.child(
            el().help("Sharing")
                .label("Sharing")
                .child(icon(&icons::SCREEN_SHARE, 13.0).color(t.live)),
        );
    }
    let unread = private_unread(s, member);
    if unread > 0 {
        entry = entry
            .child(chat::badge(t, unread, t.private).help("Private messages you haven't read"));
    }
    // A volume you set for someone stays off the row, in their tooltip only: it changes nothing
    // about them, and a speaker at the end of the row read as a channel's. Muting them does
    // show, since then you hear nothing.
    if !member.is_self && s.user_audio(&member.uid).muted {
        entry = entry.child(
            el().help("Muted by you")
                .label("Muted by you")
                .child(struck(
                    t,
                    &icons::VOLUME_OFF_GLYPH,
                    &icons::VOLUME_OFF_CROSS,
                    13.0,
                )),
        );
    }
    col()
        .key(format!("member-{}", member.id))
        .w_full()
        .radius(radius::ROW)
        .transition(Transition::opacity().combined(Transition::offset(-6.0, 0.0)))
        .children(glow)
        .child(entry)
        .children(level)
}

/// Private messages from this person you haven't read.
fn private_unread(s: &App, member: &client::Member) -> u32 {
    if member.is_self {
        return 0;
    }
    s.server()
        .chat
        .unread(&crate::chat::Scope::Private(client::chat_key(
            &member.uid,
            member.id,
        )))
}

/// Three rising bars, the first `lit` of them in `colour`: a weak signal reads as one.
fn signal_bars(t: &Theme, lit: usize, colour: rune::Color) -> El {
    let mut bars = row().key("signal").h(12.0).gap(2.0).items_end().px(2.0);
    for (index, height) in [5.0, 8.5, 12.0].into_iter().enumerate() {
        bars = bars.child(el().w(3.0).h(height).radius(1.0).fill(if index < lit {
            colour
        } else {
            t.faint.alpha(0.35)
        }));
    }
    bars
}

/// Someone's microphone as the tree shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mic {
    On,
    /// Muted, by them or because their sound is off.
    Muted,
    /// Switched off in their client, so there is nothing to unmute until they turn it back on.
    Deactivated,
}

/// What you'll hear from someone, in one place, where TeamSpeak puts it: headphones struck
/// through when their sound is off, a microphone struck through when muted, a microphone with a
/// cross beside it when it's deactivated, otherwise a dim dot that grows and glows green while
/// they talk.
fn voice_icon(t: &Theme, talking: bool, mic: Mic, sound_muted: bool) -> El {
    // As wide as a channel's glyph, so it stands under one.
    let slot = el().key("voice").size(TREE_GLYPH, 20.0).center();
    let muted = if sound_muted {
        Some((&icons::HEADPHONE_OFF_GLYPH, &icons::STRIKE, "Sound muted"))
    } else {
        match mic {
            Mic::Muted => Some((&icons::MIC_OFF_GLYPH, &icons::STRIKE, "Microphone muted")),
            Mic::Deactivated => Some((
                &icons::MIC_DEACTIVATED_GLYPH,
                &icons::MIC_DEACTIVATED_CROSS,
                "Microphone deactivated",
            )),
            Mic::On => None,
        }
    };
    if let Some((glyph, mark, help)) = muted {
        return slot
            .help(help)
            .label(help)
            .child(struck(t, glyph, mark, 14.0).key("muted"));
    }
    // Quiet, a small dim dot, filled so it reads as a status light (a hollow ring read as a
    // checkbox) and so every name has the same anchor; talking, it grows and glows green.
    let (diameter, fill, glow) = if talking {
        (10.0, t.good, t.good.alpha(0.55))
    } else {
        (8.0, t.faint.alpha(0.7), t.good.alpha(0.0))
    };
    let help = if talking { "Speaking" } else { "Not speaking" };
    slot.help(help).label(help).child(
        el().key("dot")
            .size(diameter, diameter)
            .radius(diameter / 2.0)
            .fill(fill)
            .shadow(0.0, 9.0, glow)
            .motion(motion::QUICK)
            .a11y_hidden(),
    )
}
