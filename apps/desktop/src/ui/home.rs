//! The window shell, the saved-server home and the connected sidebar.

use std::time::Instant;

use rune::{Cx, El, PointerPress, Transition, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Menu, MenuItem, Placement, context_menu};

use super::sections::{Gap, Head, Line, Look, Shown};
use super::theme::{Theme, motion, radius, size, ty};
use super::widgets::{
    Variant, blocked_microphone, button, card, divider, faint, heading, icon_button,
    icon_button_with, lead, lit_dot, live_meter, muted, pulse, scroll_page, struck,
    vertical_divider,
};
use super::{
    ServersMenu, chat, connection, dispatch, icons, log, members, monster, rail, send, statistics,
    streams,
};
use crate::whisper_app::Msg;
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
    s.tab != Tab::Statistics && server_window(s) && (connecting || rail::stands(s))
}

fn home(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    rail::menu(s, k, layer);
    servers_overlay(s, k, layer);
    // A server coming back from a dropped connection keeps its window: only a first connect
    // shows the connecting pane.
    if server_window(s) {
        let reconnecting = !s.server().connected && s.server().reconnecting;
        if !s.server().connected && !reconnecting {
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
        let window = if reconnecting {
            reconnecting_window(s, t, window)
        } else if let Some(silence) = unstable(s) {
            unstable_window(t, silence, window)
        } else {
            window
        };
        // One server has nothing to switch between, so there is no rail: its name in the
        // title bar lists the others. The rail stands outside what one server's trouble dims
        // and moves: the others are as they were.
        return row()
            .w_full()
            .h_full()
            .children(rail::stands(s).then(|| rail::view(s, t, k)))
            .child(window.grow(1.0).min_w(0.0));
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
pub(super) fn reconnect_detail(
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
            list = list.child(server_row(s, t, index, server, session, busy, ready));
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
    s: &App,
    t: &Theme,
    index: usize,
    server: &crate::settings::Server,
    session: Option<&crate::ServerSession>,
    busy: bool,
    ready: bool,
) -> El {
    let mine = session.is_some();
    let mut names = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(server.title().to_owned())
            .font(ty::BODY_STRONG)
            .color(t.text)
            .truncate_fade(),
    );
    // The card's heading says who you connect as; a server where you are someone else says so.
    let nickname = server.own_nickname().map(|name| format!("as {name}"));
    let known: Vec<_> = server.subtitle().into_iter().chain(nickname).collect();
    if !known.is_empty() {
        names = names.child(
            text(known.join(" · "))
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
        .child(saved_tile(s, server.title(), &server.address))
        .child(names)
        .child(connect)
}

/// The tile that leads a saved server's row, here and in Settings.
pub(super) fn saved_tile(s: &App, title: &str, address: &str) -> El {
    rail::face(s, title, address, 32.0, ty::SMALL_STRONG)
        .radius(radius::CONTROL)
        .a11y_hidden()
}

/// The saved servers' fade-in. It starts just above nothing: a press lands where the last painted
/// frame had something to press, and a sequence that starts at zero paints nothing there until
/// the pointer moves, so a tap right after the start would be lost.
const ENTRANCE: &[rune::Beat] = &[rune::Beat::new(0.0).opacity(0.01), rune::Beat::new(0.25)];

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

/// The servers' menu under the server's name, and beside the rail's +.
const SERVERS: &str = "servers";
pub(super) const SERVERS_RAIL: &str = "servers-rail";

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
            .lead(rail::small_tile(s, &name, &session.address, size::LEAD))
            .checked(active);
        if unread > 0 && !active {
            item = item.badge(unread.min(99).to_string());
        }
        if let Some(own) = session.also_called() {
            item = item.description(own);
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
            .lead(rail::small_tile(s, &name, &server.address, size::LEAD).opacity(0.75))
            .shortcut("Connect")
            .disabled(busy);
        // Under a name you gave it, what it calls itself; its address is the tooltip.
        if let Some(own) = server.also_called() {
            item = item.description(own);
        }
        if server.title() != server.address {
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
        // Those that aren't for you stay closed until opened by hand, and say nothing here.
        let heads = s.server().tree(all).heads;
        let mut heads = heads.values().filter(|head| head.starts_open).peekable();
        if heads.peek().is_some() {
            let shown = heads.all(|head| head.open);
            menu = menu.item(pick(
                MenuItem::new("Show Empty Channels")
                    .icon(&icons::VOLUME)
                    .key("servers-empty")
                    .checked(shown),
                Message::ShowEmptyChannels(!shown),
            ));
        }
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
        .help({
            let switch = match online(s) {
                Some(online) => format!("{online} · switch server or connect to another"),
                None => "Switch server or connect to another".to_owned(),
            };
            match s.server().also_called() {
                Some(own) => format!("{own}\n{switch}"),
                None => switch,
            }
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
pub(super) fn connect_status(session: &crate::ServerSession) -> String {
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
    channel_menu(s, t, k, layer);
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
    // They show the server on screen and always change it. With several servers, muting and
    // deafening go for all of them; the marks on the rail switch one.
    let enabled = !s.switchable().is_empty();
    let mut controls = row().w_full().gap(6.0).center_y();
    for (key, glyph, label, message) in [
        (
            "mute",
            microphone_glyph(s, t),
            microphone_help(s),
            Message::Mute,
        ),
        ("deafen", sound_glyph(s, t), deafen_help(s), Message::Deafen),
    ] {
        controls = controls.child(voice_button(icon_button_with(
            t,
            key,
            glyph,
            label,
            Variant::Quiet,
            enabled.then_some(message),
        )));
    }
    // The way out stands apart from what you switch while you talk, as on a stream's bar.
    controls = controls
        .child(vertical_divider(t, 18.0).mx(1.0))
        .child(voice_button(icon_button(
            t,
            "disconnect",
            &icons::DISCONNECT,
            if s.rail_sessions().count() > 1 {
                format!("Disconnect from {}", s.server().title())
            } else {
                "Disconnect".to_owned()
            },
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
        .children(divider_over(s, t))
        .children(whisper_bar(s, t));
    if s.server().streaming.sharing.active() {
        panel = panel.child(streams::live_bar(s, t, k));
    }
    panel
        .children(share_row(s, t))
        .child(controls)
        .child(live_meter(t, "mic-level", s.microphone_meter(), t.good))
}

/// Over your controls while you whisper: to whom, and who hears it. Laid out as the live bar is,
/// in `private`; in `fair` once nobody hears you, since what you say then goes nowhere at all.
fn whisper_bar(s: &App, t: &Theme) -> Option<El> {
    let status = s.whisper_status()?;
    let ink = if status.reaches { t.private } else { t.fair };
    let words = col()
        .key("whisper-words")
        .grow(1.0)
        .min_w(0.0)
        .py(6.0)
        .gap(1.0)
        .child(
            text(status.name.clone())
                .font(ty::BODY_STRONG)
                .color(t.text)
                .truncate_fade()
                .a11y_hidden(),
        )
        // Who hears you is worth a second line; the end of a long name isn't.
        .child(
            text(status.detail.clone())
                .font(ty::CAPTION)
                .color(if status.reaches { t.muted } else { t.fair })
                .wrap()
                .a11y_hidden(),
        );
    let mut bar = row()
        .key("whisper-bar")
        .w_full()
        .pr(3.0)
        .center_y()
        .radius(radius::CONTROL)
        .fill(ink.alpha(if t.dark { 0.14 } else { 0.10 }))
        .motion(motion::QUICK)
        .live_region(rune::LiveRegion::Polite)
        .label(format!("Whispering to {}. {}", status.name, status.detail))
        .child(
            // The words start where the channels' names do.
            el().w(size::LEAD + size::LEAD_GAP)
                .center()
                .child(icon(&icons::WHISPER, 15.0).color(ink).a11y_hidden()),
        )
        .child(words);
    // One you hold a key for ends as you let go, so there is nothing to press.
    if s.whispering.as_ref().is_some_and(|w| !w.held) {
        bar = bar.child(icon_button_with(
            t,
            "stop-whisper",
            icon(&icons::STOP, 16.0).color(t.muted).a11y_hidden(),
            "Stop whispering",
            Variant::Leave,
            Some(Message::Whisper(Msg::Stop)),
        ));
    }
    Some(bar)
}

/// The hairline over your controls, while the log stands open above them.
fn divider_over(s: &App, t: &Theme) -> Option<El> {
    (!s.log_pane.collapsed).then(|| divider(t).mt(-10.0).mb(2.0))
}

/// Your microphone on its button, for the server on screen. Off is drawn as the tree and the rail
/// draw it: the glyph plain, only its strike red. The button itself stays plain, so red beside it
/// can mean one thing, a live share. Where the channel doesn't let you talk, it has a lock.
pub(super) fn microphone_glyph(s: &App, t: &Theme) -> El {
    match s.microphone_icon() {
        crate::Icon::MicOff if s.blocked_here() => blocked_microphone(t, 16.0),
        crate::Icon::MicOff => struck(t, &icons::MIC_OFF_GLYPH, &icons::STRIKE, 16.0),
        open => icon(open.glyph(), 16.0).color(t.text).a11y_hidden(),
    }
}

/// Your sound on its button, drawn the same way.
pub(super) fn sound_glyph(s: &App, t: &Theme) -> El {
    match s.playback_icon() {
        crate::Icon::HeadphoneOff => struck(t, &icons::HEADPHONE_OFF_GLYPH, &icons::STRIKE, 16.0),
        on => icon(on.glyph(), 16.0).color(t.text).a11y_hidden(),
    }
}

/// The microphone button's tooltip: why it is on or off, what a click does with its global
/// key, and how you talk in push-to-talk or voice activation. With several servers it names
/// those that hear you, and those a click opens again.
pub(super) fn microphone_help(s: &App) -> String {
    let session = s.server();
    let (servers, mutes) = s.mute_button();
    let (state, action) = if s.switchable().len() > 1 {
        let heard = s.switchable().into_iter().filter(|s| s.hears_you());
        let heard: Vec<_> = heard.map(|session| session.id).collect();
        let blocked = format!("Your channel on {} doesn't let you talk", session.title());
        (
            match (s.blocked_here(), heard.is_empty()) {
                (true, true) => blocked,
                (true, false) => format!("{blocked}\nHeard on {}", s.named(&heard)),
                (false, true) => "Nobody hears you".to_owned(),
                (false, false) => format!("Heard on {}", s.named(&heard)),
            },
            if mutes && s.mute_here().is_some() {
                format!(
                    "Mute on {} · it stays off there while you're deafened",
                    session.title()
                )
            } else if mutes {
                "Mute everywhere".to_owned()
            } else {
                format!("Unmute on {}", s.named(&servers))
            },
        )
    } else {
        (
            if s.blocked_here() {
                "Your channel doesn't let you talk".to_owned()
            } else {
                format!("Microphone: {}", s.microphone_status())
            },
            // Deafening keeps the microphone off, but the button still changes your own mute,
            // which is what you get back once you undeafen.
            if session.muted {
                "Unmute microphone"
            } else if session.deafened && !session.state.silenced {
                "Mute microphone · it stays off while you're deafened"
            } else {
                "Mute microphone"
            }
            .to_owned(),
        )
    };
    // The key is named only where it does the same.
    let action = if s.mute_key() == (servers, mutes) {
        with_key(action, &s.keybinds.toggle_mute)
    } else {
        action
    };
    let mut help = format!("{state}\n{action}");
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

/// The sound button's tooltip: what a click does, with its global key.
pub(super) fn deafen_help(s: &App) -> String {
    let (servers, deafens) = s.deafen_button();
    let action = match (s.switchable().len() > 1, deafens) {
        (false, _) if s.server().deafened => "Undeafen".to_owned(),
        (false, _) => "Deafen".to_owned(),
        (true, true) => "Deafen everywhere".to_owned(),
        (true, false) => format!("Undeafen on {}", s.named(&servers)),
    };
    if s.deafen_key() == (servers, deafens) {
        with_key(action, &s.keybinds.toggle_deafen)
    } else {
        action
    }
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
/// The space before a section of a large server's tree, in place of the lines and empty spacers
/// the server parts them with.
const SECTION_GAP: f32 = 14.0;
/// A label and an empty channel in such a tree: lower than a row with someone in it, so a
/// hundred of them stay a background to those.
const QUIET_ROW: f32 = 24.0;

fn channel_tree(s: &App, t: &Theme) -> El {
    let mut tree = col().key("channels").w_full().gap(2.0);
    let channels = &s.server().state.channels;
    let everyone = s.subscribe_all.load(std::sync::atomic::Ordering::Relaxed);
    // Who a whisper going on reaches, and who is whispering to you.
    let reach = s.whisper_reach().unwrap_or_default();
    let whispering = s.whispering_here();
    let laid_out = s.server().tree(everyone);
    let names = &laid_out.names;
    for line in laid_out.lines {
        let (index, look, level, gap) = match line {
            Line::Channel {
                place,
                look,
                step,
                gap,
            } => (place, look, step, gap),
            Line::Run {
                name,
                numbers,
                step,
                gap,
            } => {
                tree = tree.child(channel_run(s, t, &name, &numbers, step, gap, &reach.0));
                continue;
            }
            Line::Area { id, head, gap } => {
                let shown = names.get(&id).cloned().unwrap_or_default();
                let heading = heading_row(t, id, &shown, Hall::Empty, head, 0, false);
                let area = col().key(format!("area-{id}")).w_full();
                tree = tree.child(area.mt(space_above(gap)).child(heading));
                continue;
            }
        };
        let channel = &channels[index];
        let among = |ids: &dyn Fn(u16) -> bool| -> Vec<u16> {
            let ids = channel.members.iter().map(|m| m.id).filter(|id| ids(*id));
            ids.collect()
        };
        let whisper = Whisper {
            channel: reach.0.contains(&channel.id),
            hearing: among(&|id| reach.1.contains(&id)),
            to_you: among(&|id| s.server().whisperers.contains(&id)),
            yours: whispering && channel.members.iter().any(|member| member.is_self),
        };
        // Only a channel with people or subchannels under it has anything to fold away.
        let foldable = !channel.members.is_empty()
            || channels
                .get(index + 1)
                .is_some_and(|next| next.depth > channel.depth);
        // A spacer has nothing to unfold it with, so it never hides what is under it.
        let spacer = channel.spacer();
        let foldable = foldable && spacer.is_none();
        let collapsed = spacer.is_none() && s.server().collapsed_channels.contains(&channel.id);
        let people = !collapsed && !channel.members.is_empty();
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
                    member.is_self && s.ui.found_me,
                    s.ui.drag
                        .as_ref()
                        .is_some_and(|drag| drag.ids.contains(&member.id)),
                    s.is_streaming(member),
                    s.user_audio(&member.uid).muted,
                    // The row's tooltip names the volume you set.
                    s.user_audio(&member.uid).volume_percent,
                    private_unread(s, member),
                    // The tooltip names the roles, the row has the pictures that are here.
                    (
                        s.server().role_icons.of(member).to_vec(),
                        s.server().role_icons.drawn(member).count(),
                    ),
                )
            })
            .collect();
        let can_join = s.server().can_request_join_channel(s.loopback, channel);
        let shown = names.get(&channel.id);
        let title = shown.map_or(channel.title(), |shown| &shown.name);
        let node = rune::memo(
            // The memo keys what it returns, so its id is the channel's own key.
            format!("channel-{}", channel.id),
            (
                channel,
                (collapsed, foldable, look, level, gap, shown),
                current,
                member_versions,
                t,
                can_join,
                s.server().stopping,
                s.server().connected,
                s.loopback,
                s.server().deafened,
                (s.loopback || s.server().hears_you(), s.blocked_here()),
                (
                    s.ui.drag.as_ref().and_then(|drag| drag.target),
                    whisper.clone(),
                ),
            ),
            || {
                // Every row runs the tree's full width, so its highlight does too; only what it
                // holds steps in.
                let step = indent(level);
                let node = col()
                    .key(format!("channel-{}", channel.id))
                    .w_full()
                    .gap(2.0)
                    .mt(space_above(gap));
                let members = people.then(|| {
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
                            member_row(s, t, member, current, step + CHANNEL_INDENT, &whisper),
                        ));
                    }
                    members
                });
                match (look, &spacer) {
                    (Look::Spacer, Some(spacer)) => {
                        return node
                            .child(spacer_row(t, channel, spacer, current, whisper.channel))
                            .children(members);
                    }
                    (Look::Heading(head), _) => {
                        let hall = match (current, channel.members.is_empty()) {
                            (true, _) => Hall::Yours,
                            (_, false) => Hall::Used,
                            _ => Hall::Empty,
                        };
                        let plain = || Shown::from(plain(channel.title()));
                        let shown = shown.cloned().unwrap_or_else(plain);
                        return node
                            .child(heading_row(
                                t,
                                channel.id,
                                &shown,
                                hall,
                                head,
                                level,
                                whisper.channel,
                            ))
                            .children(members);
                    }
                    _ => {}
                }
                let quiet = look == Look::Quiet;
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
                        // A hall everyone arrives in, say: nobody goes there by hand.
                        _ if spacer.is_some() => "You can't join this one yourself",
                        _ if channel.has_password => "Click to join · a password will be requested",
                        _ => "Click to join · right-click for options",
                    }
                };
                // The full name leads, since a long one is cut on the row.
                let hint = format!("{}\n{hint}", channel.title());
                let joinable = (!s.server().stopping && current) || can_join;
                // Where people are reads first: an empty channel steps back, one you can't
                // join further still.
                let ink = if current {
                    t.accent
                } else if !joinable && (spacer.is_none() || channel.members.is_empty()) {
                    t.faint
                } else if channel.members.is_empty() {
                    t.muted
                } else {
                    t.text
                };
                // Weight says the same in a second voice: yours strongest, then one with people
                // in it, then an empty one, so the server above stays the only heading.
                let weight = if quiet {
                    ty::BODY
                } else if current {
                    ty::TREE_STRONG
                } else if channel.members.is_empty() {
                    ty::TREE
                } else {
                    ty::TREE_MEDIUM
                };
                let mut name = row()
                    .key("name")
                    .role("button")
                    .label(channel.title().to_owned())
                    .help(hint)
                    .w_full()
                    .h(if quiet { QUIET_ROW } else { size::TREE_ROW })
                    .pl(step + FOLD)
                    .pr(ROW_END)
                    .gap(TREE_GLYPH_GAP)
                    .center_y()
                    .radius(radius::ROW)
                    .motion(motion::QUICK)
                    .child(if quiet && !channel.has_password {
                        // A hundred speakers say nothing; the names keep their column.
                        el().w(TREE_GLYPH)
                    } else {
                        icon(
                            if channel.has_password {
                                &icons::LOCK
                            } else {
                                &icons::VOLUME
                            },
                            TREE_GLYPH,
                        )
                        .color(if current { t.accent } else { t.faint })
                        .a11y_hidden()
                    })
                    .child(
                        text(title.to_owned())
                            .font(weight)
                            .color(ink)
                            .truncate_fade()
                            .grow(1.0)
                            .min_w(0.0)
                            .a11y_hidden(),
                    );
                if !channel.members_visible {
                    name = name.child(unseen(t));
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
                // The people's own marks are folded away with them.
                if whisper.channel || (collapsed && !whisper.hearing.is_empty()) {
                    name = name.child(whisper_mark(t, &icons::EAR, "Hears your whisper"));
                }
                if collapsed && !whisper.to_you.is_empty() {
                    name = name.child(whisper_mark(
                        t,
                        &icons::WHISPER,
                        "Someone here whispers to you",
                    ));
                }
                let dropping =
                    s.ui.drag
                        .as_ref()
                        .is_some_and(|drag| drag.target == Some(channel.id));
                if dropping {
                    name = name
                        .fill(t.accent.alpha(0.24))
                        .border(1.0, t.accent.alpha(0.6));
                } else if whisper.channel {
                    name = name.fill(t.private.alpha(0.14));
                } else if current {
                    name = name.fill(t.accent.alpha(0.11));
                }
                // A click joins; Return joins the focused row.
                let id = channel.id;
                if joinable && spacer.is_none() {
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
                let menus = s.server().connected && !s.loopback && !s.server().stopping;
                if menus && spacer.is_none() {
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
                        .size(
                            ROW_EDGE + FOLD,
                            if quiet { QUIET_ROW } else { size::TREE_ROW },
                        )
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
                node.child(el().w_full().child(name).children(disclosure))
                    .children(members)
            },
        );
        tree = tree.child(node);
    }
    tree
}

/// How far a row's contents step in.
fn indent(level: usize) -> f32 {
    level.min(8) as f32 * CHANNEL_INDENT
}

fn space_above(gap: Gap) -> f32 {
    match gap {
        Gap::None => 0.0,
        Gap::People => CHANNEL_GAP,
        Gap::Section => SECTION_GAP,
    }
}

/// Empty channels that differ only in their number, on a large server: the name they share, and
/// under it a number for each. Every number is that channel's row in small: a click joins it, a
/// right-click has its menu, and people can be dropped on it.
fn channel_run(
    s: &App,
    t: &Theme,
    name: &str,
    numbers: &[(usize, String)],
    level: usize,
    gap: Gap,
    whispered_to: &[u64],
) -> El {
    let session = s.server();
    let channels = &session.state.channels;
    let first = &channels[numbers[0].0];
    let menus = session.connected && !s.loopback && !session.stopping;
    let step = indent(level);
    // They are alike in this, or they wouldn't share a row (`sections`).
    let ink = if session.can_request_join_channel(s.loopback, first) {
        t.muted
    } else {
        t.faint
    };
    let mut title = row()
        .w_full()
        .h(QUIET_ROW)
        .pl(step + FOLD)
        .pr(ROW_END)
        .gap(TREE_GLYPH_GAP)
        .center_y()
        .child(if first.has_password {
            icon(&icons::LOCK, TREE_GLYPH)
                .color(t.faint)
                .help("These need a password")
        } else {
            el().w(TREE_GLYPH)
        })
        .child(
            text(name.to_owned())
                .font(ty::BODY)
                .color(ink)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        );
    if !first.members_visible {
        title = title.child(unseen(t));
    }
    // All as wide as the longest number needs, so they stand in columns.
    let digits = numbers.iter().map(|(_, number)| number.len()).max();
    let cell_width = (digits.unwrap_or(1) as f32 * DIGIT + 2.0 * NUMBER_PAD).max(QUIET_ROW);
    let cells = numbers.iter().map(|(place, number)| {
        let channel = &channels[*place];
        let id = channel.id;
        let joinable = session.can_request_join_channel(s.loopback, channel);
        let hint = match channel.join_access {
            client::JoinAccess::Denied => "You do not have permission to join this channel",
            client::JoinAccess::UnsupportedCodec => "This channel uses an unsupported audio codec",
            _ if channel.has_password => "Click to join · a password will be requested",
            _ => "Click to join · right-click for options",
        };
        let hears = whispered_to.contains(&id);
        let heard = if hears { "\nHears your whisper" } else { "" };
        let mut cell = el()
            .key("name")
            .role("button")
            .label(channel.name.clone())
            .help(format!("{}{heard}\n{hint}", channel.name))
            .size(cell_width, QUIET_ROW)
            .center()
            .radius(radius::ROW)
            .motion(motion::QUICK)
            .child(
                text(number.clone())
                    .font(ty::RUN_NUMBER)
                    .color(ink)
                    .a11y_hidden(),
            );
        let dropping =
            s.ui.drag
                .as_ref()
                .is_some_and(|drag| drag.target == Some(id));
        if dropping {
            cell = cell
                .fill(t.accent.alpha(0.24))
                .border(1.0, t.accent.alpha(0.6));
        } else if hears {
            cell = cell.fill(t.private.alpha(0.14));
        }
        if joinable {
            cell = cell
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .hover(t.wash(0.09))
                .press(t.wash(0.14))
                .on_press(send(Message::Join(id)))
                .on_key(move |s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
                    if key.key != rune::Key::Enter {
                        return false;
                    }
                    dispatch(s, tx, Message::Join(id));
                    true
                });
        }
        if menus {
            cell = cell.on_secondary_press(move |s: &mut App, point: PointerPress, _: &mut Tx| {
                s.ui.member_menu = None;
                s.ui.channel_menu = Some((id, point));
            });
        }
        // Keyed as the channel's row is, for what looks for it: a drop, a test.
        el().key(format!("channel-{id}")).child(cell)
    });
    col()
        .key(format!("run-{}", first.id))
        .w_full()
        .mt(space_above(gap))
        .child(title)
        .child(
            row()
                .w_full()
                // The first number, short as a rule, stands under the name's first letter.
                .pl(step + FOLD + TREE_GLYPH + TREE_GLYPH_GAP - (cell_width - DIGIT) / 2.0)
                .flex_wrap()
                .children(cells),
        )
}

/// A digit of a number in a run, and the least room beside the number.
const DIGIT: f32 = 8.0;
const NUMBER_PAD: f32 = 5.0;

/// Marks a channel whose people the server doesn't show you, so it doesn't pass for empty.
fn unseen(t: &Theme) -> El {
    el().help("You can't see who is in this channel")
        .label("Members not visible")
        .child(icon(&icons::EYE_OFF, 13.0).color(t.faint))
}

/// A label of a large server's tree: the words alone, level with the log's own heading. It opens
/// and closes the section under it (`sections`). The chevron shows while that is closed, and
/// otherwise under the pointer.
fn heading_row(
    t: &Theme,
    id: u64,
    shown: &Shown,
    hall: Hall,
    head: Option<Head>,
    level: usize,
    whispered_to: bool,
) -> El {
    let name = &shown.name;
    let ink = match hall {
        Hall::Yours => t.accent,
        Hall::Used => t.text,
        Hall::Empty => t.faint,
    };
    let mut help = vec![name.to_owned()];
    if !shown.note.is_empty() {
        help.push(shown.note.clone());
    }
    if hall == Hall::Yours {
        help.push("Current channel".into());
    }
    if whispered_to {
        help.push("Hears your whisper".into());
    }
    if let Some(head) = head {
        let channels = match head.quiet {
            1 => "1 channel".to_owned(),
            more => format!("{more} channels"),
        };
        help.push(match head {
            Head {
                sections: true,
                open,
                ..
            } => {
                let what = if open { "Hide" } else { "Show" };
                format!("{what} its sections, with {channels} nobody is in")
            }
            Head { open: true, .. } => format!("Hide {channels} with nobody to see in them"),
            Head { joinable: true, .. } => {
                format!("Show {channels} more, with nobody to see in them")
            }
            _ => format!("Show {channels} more, which you can't join"),
        });
    }
    let mut line = row()
        .key("name")
        .w_full()
        .h(QUIET_ROW)
        // One under another heading stands in from it, on the column of the channels' glyphs.
        .pl(if level > 0 { FOLD } else { ROW_END })
        .pr(ROW_END)
        .gap(4.0)
        .center_y()
        .radius(radius::ROW)
        .motion(motion::QUICK)
        .label(name.to_owned())
        .help(help.join("\n"))
        .child(
            text(name.to_owned())
                .font(if level > 0 {
                    ty::SMALL
                } else {
                    ty::SMALL_STRONG
                })
                .color(ink)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden(),
        )
        .children((!shown.note.is_empty()).then(|| {
            text(shown.note.clone())
                .font(ty::CAPTION)
                .color(t.faint)
                .a11y_hidden()
        }));
    if whispered_to {
        line = line.fill(t.private.alpha(0.14));
    } else if hall == Hall::Yours {
        line = line.fill(t.accent.alpha(0.11));
    }
    let Some(head) = head else {
        return line;
    };
    line.role("button")
        .expanded(head.open)
        .hover_group()
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.05))
        .press(t.wash(0.09))
        .on_press(send(Message::ToggleSection(id)))
        .children((!head.open).then(|| {
            text(head.quiet.to_string())
                .font(ty::NUMERIC)
                .color(t.faint)
                .a11y_hidden()
        }))
        .child(chevron(t, !head.open).group_opacity(if head.open { 0.0 } else { 1.0 }, 1.0))
}

/// Whether anyone is in a label itself, which a server can put people in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hall {
    Empty,
    Used,
    Yours,
}

/// A label without what was drawn around it to make it stand out: `━━ Games ━━` is `Games`.
fn plain(label: &str) -> &str {
    let drawn = |c: char| {
        c.is_whitespace()
            || "-–—=_*~|•·»«>".contains(c)
            // Box drawing, blocks and geometric shapes.
            || ('\u{2500}'..='\u{25ff}').contains(&c)
    };
    let words = label.trim_matches(drawn);
    if words.is_empty() { label } else { words }
}

/// A spacer channel's own row: a section label across the tree, not somewhere to join. Only its
/// look differs from a channel's: a server can put people in one, such as a lobby everyone
/// arrives in, so it is lit while you are there and stands out while anyone is.
fn spacer_row(
    t: &Theme,
    channel: &client::Channel,
    spacer: &client::Spacer,
    current: bool,
    whispered_to: bool,
) -> El {
    let name = spacer.text.trim();
    let label = text(match spacer.align {
        // Enough copies to cross the widest sidebar; the row clips the rest.
        client::SpacerAlign::Repeat if !spacer.text.is_empty() => spacer
            .text
            .repeat(160 / spacer.text.chars().count().max(1) + 1),
        // Many are named `[cspacer] Games`, and that space would push the label aside.
        _ => name.to_owned(),
    })
    .font(ty::SMALL_STRONG)
    .color(if current {
        t.accent
    } else if !channel.members.is_empty() {
        t.text
    } else {
        t.faint
    })
    .min_w(0.0)
    .a11y_hidden();
    let mut help = vec![name.to_owned()];
    if current {
        help.push("Current channel".into());
    }
    if whispered_to {
        help.push("Hears your whisper".into());
    }
    help.retain(|line| !line.is_empty());
    let mut line = row()
        .key("name")
        .w_full()
        .h(size::TREE_ROW)
        // On the column of the channels' glyphs.
        .pl(FOLD)
        .pr(ROW_END)
        .center_y()
        .radius(radius::ROW)
        .motion(motion::QUICK)
        .label(name.to_owned())
        .help(help.join("\n"));
    if whispered_to {
        line = line.fill(t.private.alpha(0.14));
    } else if current {
        line = line.fill(t.accent.alpha(0.11));
    }
    match spacer.align {
        client::SpacerAlign::Left => line.child(label.truncate_fade()),
        client::SpacerAlign::Center => line.justify_center().child(label.truncate_fade()),
        client::SpacerAlign::Right => line.justify_end().child(label.truncate_fade()),
        client::SpacerAlign::Repeat => line.child(label.truncate_fade_width(0.0).grow(1.0)),
    }
}

/// Right-clicking a channel: join it, fold it, or make it the one you join on connecting.
fn channel_menu(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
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
    // Your own channel hears you anyway.
    if !current {
        menu = menu.item(
            MenuItem::new("Whisper to Channel")
                .key("channel-whisper")
                .lead(icon(&icons::WHISPER, 14.0).color(t.muted))
                .help("Only the people in it hear you, until you stop")
                .disabled(!s.live())
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    s.ui.channel_menu = None;
                    dispatch(s, tx, Message::Whisper(Msg::ToChannel(id)));
                }),
        );
    }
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
fn member_row(
    s: &App,
    t: &Theme,
    member: &client::Member,
    current: bool,
    step: f32,
    whisper: &Whisper,
) -> El {
    let blocked = member.is_self && s.blocked_here();
    let quiet = member.is_self && !s.loopback && !s.server().hears_you();
    let sound_muted = member.sound_muted || (member.is_self && s.server().deafened);
    let talking = s.server().talking.contains(&member.id);
    let mic = if blocked {
        Mic::Blocked
    } else if member.mic_muted || quiet {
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
    // Whispers are what you need to know this second, so they stand right after the name.
    if whisper.to_you.contains(&member.id) {
        entry = entry.child(whisper_mark(t, &icons::WHISPER, "Whispers to you"));
    } else if member.is_self && whisper.yours {
        entry = entry.child(whisper_mark(t, &icons::WHISPER, "You're whispering"));
    }
    if whisper.hearing.contains(&member.id) {
        entry = entry.child(whisper_mark(t, &icons::EAR, "Hears your whisper"));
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
    // Who they are on this server comes right after the name; what they are doing after that.
    entry = entry.children(role_marks(s, member));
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
    let mut line = col()
        .key(format!("member-{}", member.id))
        .w_full()
        .radius(radius::ROW);
    // Find Me brought it into view, and says which one it is.
    if member.is_self {
        line = line
            .fill(t.accent.alpha(if s.ui.found_me { 0.3 } else { 0.0 }))
            .motion(motion::QUICK);
    }
    line.transition(Transition::opacity().combined(Transition::offset(-6.0, 0.0)))
        .children(glow)
        .child(entry)
        .children(level)
}

/// The pictures of the roles that say who someone is, on a server Flexspeak knows (`lyl`).
const ROLE_ICON: f32 = 16.0;

fn role_marks(s: &App, member: &client::Member) -> Option<El> {
    let mut drawn = s.server().role_icons.drawn(member).peekable();
    drawn.peek()?;
    let marks = drawn.map(|(role, picture)| {
        el().size(ROLE_ICON, ROLE_ICON)
            .pixels_fit(picture, rune::SurfaceFit::Fit)
            .help(role.name.clone())
            .label(role.name.clone())
    });
    Some(row().key("roles").gap(3.0).center_y().children(marks))
}

/// What the whispers going on mean for one channel's row and its people.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Whisper {
    /// The channel itself is whispered to, with whoever is in it.
    channel: bool,
    /// Its people who hear your whisper.
    hearing: Vec<u16>,
    /// Its people who whisper to you.
    to_you: Vec<u16>,
    /// You are in it, whispering.
    yours: bool,
}

/// A whisper's mark at the end of a row, in the colour of what is private.
fn whisper_mark(t: &Theme, glyph: &'static rune::Icon, help: &'static str) -> El {
    el().help(help)
        .label(help)
        .child(icon(glyph, 14.0).color(t.private))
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
    /// Yours, on in a channel that doesn't let you talk.
    Blocked,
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
            Mic::Blocked => {
                let help = "This channel doesn't let you talk";
                return slot
                    .help(help)
                    .label(help)
                    .child(blocked_microphone(t, 14.0).key("blocked"));
            }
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
