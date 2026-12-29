//! The window shell, the saved-server home and the connected sidebar.

use std::time::Instant;

use rune::{
    Cx, Drag, El, Phase, PointerPress, Span, Transition, Tx, col, el, icon, rich, row, text,
};
use rune_kit::{Kit, Menu, MenuItem, Placement};

use super::sections::{self, Gap, Head, Line, Look, Shown};
use super::theme::{Theme, motion, radius, size, ty};
use super::widgets::{
    Variant, blocked_microphone, button, card, divider, heading, icon_button, icon_button_with,
    lead, live_meter, muted, pulse, scroll_list, struck, vertical_divider,
};
use super::{
    ServersMenu, channel_info, chat, connection, dispatch, icons, log, members, menus, monster,
    rail, send, settings, statistics, streams,
};
use crate::extras::Extra;
use crate::whisper_app::Msg;
use crate::{App, Message, Tab, client, usage, whisper_app};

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

/// A part of the server's window that is about the connection. While that is on its way back the
/// part stays where it is, dimmed and out of reach: what it shows is how things last were. Your
/// microphone, your sound and the way out are left bright beside it.
fn needs_connection(s: &App, part: El) -> El {
    if s.server().coming_back() {
        part.opacity(0.45).inert()
    } else {
        part
    }
}

/// How tall the strip over a server's window is.
const STRIP: f32 = 40.0;

/// How much of the window under the title bar that strip takes now. What lies over the window
/// starts below it, so its buttons stay in reach.
pub(super) fn strip_height(s: &App) -> f32 {
    let shown = s.tab != Tab::Statistics
        && server_window(s)
        && (s.server().coming_back() || unstable(s).is_some());
    if shown { STRIP } else { 0.0 }
}

/// The strip over a server's window while something is wrong with its connection: a dot in the
/// colour of how bad it is, what it is, and more about it.
fn strip(t: &Theme, key: &'static str, dot: El, title: &'static str, detail: String) -> El {
    row()
        .key(key)
        .w_full()
        .h(STRIP)
        .px(size::EDGE)
        .gap(size::LEAD_GAP)
        .center_y()
        .fill(t.chrome)
        .child(lead(dot))
        .child(text(title).font(ty::BODY_STRONG).color(t.text))
        .child(muted(t, detail).grow(1.0).min_w(0.0))
}

/// Says that the server has stopped answering. Its window stays usable under it: the connection
/// may come back by itself before it times out.
fn unstable_strip(s: &App, t: &Theme, (seconds, health): (u64, usage::Health)) -> El {
    strip(
        t,
        "unstable-band",
        pulse(t.health(health)),
        "Connection unstable",
        format!(
            "No answer from the server for {seconds} s · reconnects by itself if it doesn't come back"
        ),
    )
    .child(button(
        t,
        "reconnect-now",
        "Reconnect Now",
        None,
        Variant::Secondary,
        Some(Message::Reconnect(s.server().id)),
    ))
}

/// Says that the connection is coming back, why it isn't yet, and when it is next tried. The dot
/// pulses only while an attempt is under way, so a server that stays away for hours doesn't keep
/// the window drawing.
fn reconnecting_strip(s: &App, t: &Theme) -> El {
    let session = s.server();
    let wait = session.retry_in(Instant::now());
    let cause = session.outage.map(|outage| outage.cause);
    let asked = matches!(cause, None | Some(client::Cause::Requested));
    // Nothing was lost where you wanted a new connection yourself.
    let (title, detail) = if asked && wait.is_none() {
        let detail = if session.recognition.changing() {
            let whose = if session.identity.is_some() {
                "your TeamSpeak"
            } else {
                "Flexspeak's own"
            };
            format!("With {whose} identity…")
        } else {
            "Starting a new connection…".into()
        };
        ("Reconnecting", detail)
    } else {
        let detail = reconnect_detail(cause, wait, "reconnecting…");
        ("Connection lost", detail)
    };
    strip(
        t,
        "reconnecting-strip",
        rail::down_dot(t, session),
        title,
        detail,
    )
    .child(button(
        t,
        "reconnect-now",
        "Try Now",
        None,
        Variant::Secondary,
        (!session.stopping).then_some(Message::Reconnect(session.id)),
    ))
    .child(button(
        t,
        "cancel-reconnecting",
        if session.stopping {
            "Disconnecting…"
        } else {
            "Disconnect"
        },
        None,
        Variant::Ghost,
        (!session.stopping).then_some(Message::Stop),
    ))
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

/// The gap between the window's edge and its cards, and between the cards.
pub const INSET: f32 = 8.0;

/// A panel beside or in place of the sidebar. The frame's own tone; the stage takes a darker one.
fn pane(t: &Theme) -> El {
    col().h_full().fill(t.canvas)
}

/// Who you connect as, which leads to where that is changed.
fn connect_as(t: &Theme, nickname: &str) -> El {
    row()
        .key("home-nickname")
        .role("button")
        .label(format!("Connect as {nickname}. Change your nickname"))
        .help("Change your nickname")
        .h(size::CONTROL)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .min_w(0.0)
        .radius(radius::CONTROL)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.06))
        .press(t.wash(0.10))
        .on_press(settings::change_nickname)
        .child(
            text(format!("Connect as {nickname}"))
                .font(ty::SMALL)
                .color(t.muted)
                .truncate_fade()
                .min_w(0.0)
                .a11y_hidden(),
        )
        .child(icon(&icons::PENCIL, 12.0).color(t.faint).a11y_hidden())
}

/// The saved servers, each with its own Connect. Only a microphone test holds them back. The card
/// is as tall as they are; where the window hasn't the room for all of them, the list scrolls.
fn saved_servers(s: &App, t: &Theme, k: &Kit) -> El {
    let busy = s.loopback && !s.idle();
    let mut content = col().w_full().shrink().min_h(0.0).gap(14.0);
    if let Some(saved) = s.saved.as_ref().filter(|_| !s.servers.is_empty()) {
        content = content.child(
            // Steps in by the rows' own padding, so the heading stands over their tiles.
            row()
                .w_full()
                .px(8.0)
                .gap(8.0)
                .center_y()
                .child(heading(t, "Servers").shrink_by(0.0))
                .child(el().grow(1.0))
                .child(connect_as(t, &saved.nickname))
                .child(settings::add_button(t, "add-server").shrink_by(0.0)),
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
                    .shrink()
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .scroll_edge_fade(12.0)
                    .child(list),
            ),
        );
        // The microphone test belongs to none of them.
        content = content.children(busy.then(|| {
            let stopping = s.server().stopping;
            row()
                .key("status")
                .w_full()
                .px(8.0)
                .pt(4.0)
                .gap(8.0)
                .center_y()
                .transition(Transition::opacity())
                .children((!stopping).then(|| pulse(t.live)))
                .child(muted(t, s.server().status.clone()).grow(1.0).min_w(0.0))
                .child(button(
                    t,
                    "stop-test",
                    if stopping { "Stopping…" } else { "Stop Test" },
                    Some(&icons::STOP),
                    Variant::Secondary,
                    (!stopping).then_some(Message::Stop),
                ))
        }));
    } else {
        content = content
            .px(8.0)
            .child(super::widgets::title(t, "Add Your First Server"))
            .child(muted(
                t,
                "All you need is its address, such as voice.example.org.",
            ))
            .child(
                row()
                    .w_full()
                    .gap(size::GAP)
                    .justify_end()
                    .children(settings::import_button(s, t, "home-import-servers"))
                    .child(button(
                        t,
                        "open-settings",
                        "Add Server…",
                        Some(&icons::PLUS),
                        Variant::Primary,
                        Some(Message::AddServer),
                    )),
            );
    }
    // How bringing over TeamSpeak's went, where the list alone doesn't tell.
    content = content.children(settings::servers_note(s, t).map(|note| note.px(8.0)));
    let hero = card(t)
        .key("saved-server")
        .max_w(560.0)
        .shrink()
        .min_h(0.0)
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

/// One saved server: its name, its address and who you are there where that isn't as everywhere,
/// the way to all of it, and Connect. While it connects, how that is going stands in the
/// address's place, with the ways to try at once and to cancel.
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
    let identity = settings::identity_fact(s, server).filter(|_| !server.identity.is_empty());
    let you: Vec<_> = nickname.into_iter().chain(identity).collect();
    if let Some(session) = session.filter(|session| !session.stopping) {
        names = names.child(attempt_line(session, t).key(format!("server-status-{index}")));
    } else if settings::identity_gone(s, server) {
        names = names.child(
            text("Its identity isn't on this computer")
                .font(ty::SMALL)
                .color(t.fair)
                .truncate_fade(),
        );
    } else {
        names = names.children(known_line(index, server.subtitle(), &you, t));
    }
    let (label, action) = if let Some(session) = session {
        (
            if session.stopping {
                "Cancelling…"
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
    let default = index == 0 && !busy && !mine;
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
    );
    if busy && !mine {
        connect = connect.help("Stop the microphone test first");
    }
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
        .children(session.and_then(|session| try_now(session, t, &format!("try-now-{index}"))))
        .children((!mine).then(|| settings::edit_button(t, "home-edit", index, server).mr(-4.0)))
        .child(connect)
}

/// Where the server at `index` is and who you are there, on one line of its row. A long address
/// gives way to who you are.
fn known_line(index: usize, place: Option<String>, you: &[String], t: &Theme) -> Option<El> {
    let words = |key: &str, words: String, whole: String| {
        text(words)
            .key(format!("server-{key}-{index}"))
            .font(ty::SMALL)
            .color(t.muted)
            .truncate_fade()
            .min_w(0.0)
            .help_when_truncated(whole)
    };
    let you = you.join(" · ");
    let (Some(place), false) = (&place, you.is_empty()) else {
        let one = place.or_else(|| (!you.is_empty()).then_some(you));
        return one.map(|one| words("place", one.clone(), one));
    };
    let place = words("place", place.clone(), place.clone());
    let you = words("you", format!("· {you}"), you);
    Some(
        row()
            .w_full()
            .gap(3.0)
            .child(place.shrink())
            .child(you.shrink_by(0.0).max_w(260.0)),
    )
}

/// How a server's connection is coming along, on one line of its row. What comes first gives way
/// where it doesn't all fit, so the seconds to the next try always show.
fn attempt_line(session: &crate::ServerSession, t: &Theme) -> El {
    let status = connect_status(session);
    // The reason, then what happens next.
    let (why, next) = match status.split_once(" · ") {
        Some((why, next)) => (why.to_owned(), Some(format!("· {next}"))),
        None => (status.clone(), None),
    };
    let words = |words: String| text(words).font(ty::SMALL).color(t.muted);
    let why = words(why).key("server-status-why").truncate_fade();
    row()
        .w_full()
        .gap(3.0)
        .center_y()
        .child(attempt_dot(session, t).mr(3.0))
        .child(why.shrink().min_w(0.0).help_when_truncated(status))
        .children(next.map(|next| words(next).shrink_by(0.0)))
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
/// a press connects to; the way to add one; and under the name what there is to do about the
/// server on screen.
fn servers_menu(s: &App, t: &Theme, key: &str, joined: bool) -> Menu {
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
        let active = s.active == Some(session.id);
        let mut item = MenuItem::new(session.title().to_owned())
            .key(format!("servers-on-{}", session.id.0))
            .lead(rail::menu_tile(s, t, session))
            .checked(active);
        // As on the rail: what waits for you there, but for the one you are looking at, and
        // whether it is up.
        let waiting = rail::waiting(session);
        if waiting.count() > 0 && !active {
            item = item.badge(waiting.count().min(99).to_string());
        }
        let waiting = (!active).then(|| waiting.words()).flatten();
        let more: Vec<_> = rail::down(session).into_iter().chain(waiting).collect();
        if !more.is_empty() {
            item = item.help(more.join("\n")).a11y_description(more.join(". "));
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
            .lead(menus::glyph(t, &icons::PLUS)),
        Message::AddServer,
    ));
    // The server on screen: what of it the tree shows. The rail's + is about the others.
    if joined && s.live() {
        let all = s.server().sees_everyone();
        menu = menu.separator().item(pick(
            MenuItem::new("Show Every Channel's People")
                .lead(menus::glyph(t, &icons::USER))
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
                    .lead(menus::glyph(t, &icons::VOLUME))
                    .key("servers-empty")
                    .checked(shown),
                Message::ShowEmptyChannels(!shown),
            ));
        }
    }
    if let Some(session) = s.active.and_then(|id| s.session(id)).filter(|_| joined) {
        // One group for what is about the server on screen.
        if !s.live() {
            menu = menu.separator();
        }
        for (item, message) in rail::leaving(s, t, session, "servers") {
            menu = menu.item(pick(item, message));
        }
    }
    menu
}

/// The open servers' menu: hanging under the server's name, or beside the rail's +.
fn servers_overlay(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let k = &menus::kit(t, k);
    match s.ui.servers_menu {
        Some(ServersMenu::Name) => {
            // Until the name has been laid out, where it stands.
            let [x, y, _, tall] = rune::memo::layout("server-switch").unwrap_or([
                WORDS - 6.0,
                (size::HEADER - size::CONTROL) / 2.0,
                0.0,
                size::CONTROL,
            ]);
            servers_menu(s, t, SERVERS, true)
                .open(true)
                .at(x, y + tall + 4.0)
                .min_width(248.0)
                .max_width(320.0)
                .build_overlay(k, layer);
        }
        Some(ServersMenu::Rail) => servers_menu(s, t, SERVERS_RAIL, false)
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
    let session = s.server();
    let tree = session.connected || session.reconnecting;
    (tree && !session.sees_everyone()).then(|| {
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

/// How many people are on this server. Nothing while you see only your own channel's, or none.
fn online(s: &App) -> Option<String> {
    if !s.server().sees_everyone() || !s.server().connected {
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

/// The dot before what a server that isn't connected yet is doing: in the colour of trouble once
/// an attempt has failed.
fn attempt_dot(session: &crate::ServerSession, t: &Theme) -> El {
    if session.outage.is_some() {
        rail::down_dot(t, session)
    } else {
        pulse(t.accent)
    }
}

/// Makes the next attempt of a server that keeps trying now.
fn try_now(session: &crate::ServerSession, t: &Theme, key: &str) -> Option<El> {
    session.keeps_trying().then(|| {
        button(
            t,
            key,
            "Try Now",
            None,
            Variant::Secondary,
            Some(Message::Reconnect(session.id)),
        )
        .help(format!("Try to connect to {} now", session.title()))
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
                .children(try_now(session, t, "reconnect-now"))
                .child(button(
                    t,
                    "cancel-connecting",
                    if session.stopping {
                        "Cancelling…"
                    } else {
                        "Cancel"
                    },
                    Some(&icons::DISCONNECT),
                    Variant::Secondary,
                    (!session.stopping).then_some(Message::Stop),
                )),
        )
}

/// How far the line beside the sidebar can be taken hold of, most of it on the stage's side: the
/// channels' scroll bar runs along the other.
const HANDLE: f32 = 7.0;

/// The line between the sidebar and the large chat, which drags to make the sidebar wider or
/// narrower; a double-click gives it its usual width again.
fn side_handle(s: &App, t: &Theme) -> El {
    let wide = s.side_width();
    let resizing = s.ui.side_before.is_some();
    el().key("sidebar-handle")
        .role("separator")
        .label("Resize the channel list")
        .help("Drag to resize · double-click for its usual width")
        .pin(Some(wide - 1.0), Some(0.0), None, Some(0.0))
        .w(HANDLE)
        .hover(t.wash(0.06))
        .cursor(rune::Cursor::ResizeColumn)
        .on_drag(
            move |s: &mut App, d: &mut Drag, tx: &mut Tx| match d.phase {
                Phase::Down => {
                    d.data = wide;
                    if d.clicks == 2 {
                        s.sidebar_width = None;
                        dispatch(s, tx, Message::SaveSideWidth);
                    } else {
                        s.ui.side_before = Some(s.sidebar_width);
                    }
                }
                // The hand's last tremble after a double-click moves nothing.
                Phase::Move if s.ui.side_before.is_none() => {}
                Phase::Move => {
                    tx.instant();
                    s.sidebar_width = Some(s.side_within(d.data + d.dx) as u16);
                }
                Phase::Up => {
                    let Some(before) = s.ui.side_before.take() else {
                        return;
                    };
                    if d.cancelled() {
                        s.sidebar_width = before;
                    } else if s.sidebar_width != before {
                        dispatch(s, tx, Message::SaveSideWidth);
                    }
                }
            },
        )
        .children(resizing.then(|| el().w(2.0).h_full().fill(t.accent).a11y_hidden()))
}

/// The sidebar, `size::SIDEBAR` wide but where the large chat lets it be dragged: the channels and
/// who is in them, then the log, then what is yours: your share and your voice.
fn sidebar(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    members::menu(s, t, k, layer);
    channel_menu(s, t, k, layer);
    streams::share_menu(s, t, k, layer);
    log::people_menu(s, t, k, layer);
    members::ghost(s, t, layer);
    let log = log::view(s, cx, t, k);
    pane(t)
        .key("sidebar")
        .w(s.side_width())
        // The channel list takes the free height, so the voice controls sit at the bottom. Its
        // scroll bar runs along the sidebar's edge, past whatever a row ends in.
        .child(needs_connection(
            s,
            col().grow(1.0).min_h(0.0).w_full().child(scroll_list(
                k,
                "channel-scroll",
                channel_tree(s, t).px(ROW_EDGE).pt(2.0).pb(8.0),
                |s, tx| s.ui.tree.scrolled(tx),
            )),
        ))
        .children(selection_bar(s, t))
        .child(needs_connection(s, log))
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
    let picked = s.server().selected_members.len();
    if picked < 2 {
        return None;
    }
    Some(
        row()
            .key("selection")
            .mx(size::EDGE)
            .mb(8.0)
            .gap(8.0)
            .pl(10.0)
            .pr(2.0)
            .py(2.0)
            .center_y()
            .radius(radius::ROW)
            .fill(t.accent.alpha(0.10))
            .transition(Transition::opacity())
            .help("Drag them onto a channel, or right-click for options")
            .child(
                text(format!("{picked} selected"))
                    .font(ty::BODY)
                    .color(t.text)
                    .truncate_fade()
                    .grow(1.0)
                    .min_w(0.0),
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
    // All three are about the server on screen alone, as its mark on the rail is.
    let enabled = s.voice_server().is_some();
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
        panel = panel.child(needs_connection(s, streams::live_bar(s, t, k)));
    }
    panel
        .children(share_row(s, t).map(|share| needs_connection(s, share)))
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
                .wrap_anywhere()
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
/// can mean one thing, a live share. Where the channel doesn't let you talk, it has a lock, and
/// with no device to talk through the cross that others see beside your name.
pub(super) fn microphone_glyph(s: &App, t: &Theme) -> El {
    match s.microphone_icon() {
        crate::Icon::MicOff if s.lacking_here() => struck(
            t,
            &icons::MIC_DEACTIVATED_GLYPH,
            &icons::MIC_DEACTIVATED_CROSS,
            16.0,
        ),
        crate::Icon::MicOff if s.blocked_here() => blocked_microphone(t, 16.0),
        crate::Icon::MicOff => struck(t, &icons::MIC_OFF_GLYPH, &icons::STRIKE, 16.0),
        open => icon(open.glyph(), 16.0).color(t.text).a11y_hidden(),
    }
}

/// Your sound on its button, drawn the same way: with nothing to play it through, it has the
/// cross.
pub(super) fn sound_glyph(s: &App, t: &Theme) -> El {
    let nowhere =
        (s.voice_server()).is_some_and(|server| server.connected && !server.devices.ends.output);
    match s.playback_icon() {
        crate::Icon::HeadphoneOff => struck(t, &icons::HEADPHONE_OFF_GLYPH, &icons::STRIKE, 16.0),
        _ if nowhere => struck(
            t,
            &icons::HEADPHONES_DEACTIVATED_GLYPH,
            &icons::MIC_DEACTIVATED_CROSS,
            16.0,
        ),
        on => icon(on.glyph(), 16.0).color(t.text).a11y_hidden(),
    }
}

/// The microphone button's tooltip: why it is on or off, what a click does with its global
/// key, and how you talk in push-to-talk or voice activation. With several servers it names
/// those that hear you, and the one a click is about.
pub(super) fn microphone_help(s: &App) -> String {
    let session = s.server();
    let servers = s.switchable();
    let (state, what, there) = if servers.len() > 1 {
        let heard = servers.iter().filter(|session| session.hears_you());
        let heard: Vec<_> = heard.map(|session| session.id).collect();
        let blocked = format!("Your channel on {} doesn't let you talk", session.title());
        (
            match (s.blocked_here(), heard.is_empty()) {
                (true, true) => blocked,
                (true, false) => format!("{blocked}\nHeard on {}", s.named(&heard)),
                (false, true) => "Nobody hears you".to_owned(),
                (false, false) => format!("Heard on {}", s.named(&heard)),
            },
            format!("on {}", session.title()),
            " there",
        )
    } else {
        (
            if s.blocked_here() {
                "Your channel doesn't let you talk".to_owned()
            } else if session.coming_back() {
                "Nobody hears you until the connection is back".to_owned()
            } else {
                format!("Microphone: {}", s.microphone_status())
            },
            "microphone".to_owned(),
            "",
        )
    };
    // Without a device nobody hears you anywhere, whatever else is on or off.
    let state = session.voiceless().map_or(state, str::to_owned);
    // Deafening keeps the microphone off, but the button still changes your own mute, which is
    // what you get back once you undeafen.
    let action = if session.muted {
        format!("Unmute {what}")
    } else if session.deafened && !session.state.silenced {
        format!("Mute {what} · it stays off{there} while you're deafened")
    } else {
        format!("Mute {what}")
    };
    let action = with_key(action, &s.keybinds.toggle_mute);
    let mut help = format!("{state}\n{action}");
    match s.transmission.mode {
        crate::transmission::Mode::PushToTalk => {
            let key = crate::keyboard::label(&s.keybinds.push_to_talk);
            help.push_str(if key.is_empty() {
                "\nPush-to-talk · no key set"
            } else {
                "\nPush-to-talk · hold "
            });
            help.push_str(&key);
        }
        crate::transmission::Mode::VoiceActivation => help.push_str("\nVoice activation"),
        crate::transmission::Mode::Continuous => {}
    }
    help
}

/// The sound button's tooltip: what a click does, with its global key, and over it that there is
/// nothing to hear people through.
pub(super) fn deafen_help(s: &App) -> String {
    let session = s.server();
    let mut action = if session.deafened {
        "Undeafen".to_owned()
    } else {
        "Deafen".to_owned()
    };
    if s.switchable().len() > 1 {
        action.push_str(&format!(" on {}", session.title()));
    }
    let action = with_key(action, &s.keybinds.toggle_deafen);
    match session.voiceless() {
        Some(missing) if !session.devices.ends.output => format!("{missing}\n{action}"),
        _ => action,
    }
}

/// A control's help with the global key bound to it, as "Settings · Ctrl+," reads.
fn with_key(mut help: String, key: &str) -> String {
    let key = crate::keyboard::label(key);
    if !key.is_empty() {
        help.push_str(" · ");
        help.push_str(&key);
    }
    help
}

/// Going live, always over the voice buttons: your main screen with one click, whether its sound
/// goes along, and the dialog that chooses everything about a share. The three are one control,
/// since the two small ones say how the large one goes live. A game you are playing gets a line
/// of its own. Once you share, the live bar takes this one's place. Plain until then; the live
/// colour belongs to streams that are running.
fn share_row(s: &App, t: &Theme) -> Option<El> {
    if !streams::offers_share(s) || s.server().streaming.sharing.active() {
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

/// Between two channels of the tree.
const TREE_GAP: f32 = 2.0;

/// Where the rows of a tree stand, and how tall they are.
struct Grid {
    /// A channel's row, that of one nobody is in, and a person's.
    room: f32,
    quiet: f32,
    person: f32,
    /// Between the rows of a channel and its people.
    gap: f32,
    /// Where what a channel's row holds starts.
    start: f32,
    /// How far a channel in another one steps in, and how far its people do.
    step: f32,
    people: f32,
}

const LOOSE: Grid = Grid {
    room: size::TREE_ROW,
    quiet: QUIET_ROW,
    person: size::TREE_ROW,
    gap: 2.0,
    start: FOLD,
    step: CHANNEL_INDENT,
    people: CHANNEL_INDENT,
};

/// A steady tree (`sections::Tree`) has a row for each of its hundreds of channels, so they stand
/// closer, with no column for a speaker. A channel takes 24 points, the tree's own gap with it, as
/// everyone in it does: who comes or goes moves the rest by one row, whatever else is there.
const DENSE: Grid = Grid {
    room: 22.0,
    quiet: 22.0,
    person: 24.0,
    gap: 0.0,
    start: 14.0,
    step: 12.0,
    people: 0.0,
};

impl Grid {
    /// Where a channel starts that is so many levels in.
    fn at(&self, level: usize) -> f32 {
        self.start + level.min(8) as f32 * self.step
    }
}

/// What all rows of the channel tree are drawn from, beside the app itself.
struct Drawing {
    tree: sections::Tree,
    grid: &'static Grid,
    /// The channels and the people a whisper going on reaches.
    reach: (Vec<u64>, Vec<u16>),
    /// You are whispering to someone on this server.
    whispering: bool,
    /// A channel whose people the server doesn't show you says so. In a steady tree it doesn't
    /// while you chose to see only your own channel's: hundreds would, and the button beside the
    /// server's name does.
    says_unseen: bool,
    /// Stands for all the groups there are. The tooltips name people's, which can come after the
    /// people do.
    groups: u64,
}

/// How many rows a server's tree has, with everyone in it.
pub(super) fn tree_rows(server: &crate::ServerSession, tree: &sections::Tree) -> usize {
    let people = |place: usize| {
        let channel = &server.state.channels[place];
        let folded = server.collapsed_channels.contains(&channel.id);
        if folded { 0 } else { channel.members.len() }
    };
    let rows = tree.lines.iter().map(|line| match line {
        // Whoever is in a heading there follows in a line of their own.
        Line::Channel {
            look: Look::Heading(_),
            ..
        } if tree.steady => 1,
        Line::Channel { place, .. } => 1 + people(*place),
        Line::People { place, .. } => people(*place),
        Line::Run { .. } | Line::Rule { .. } => 1,
    });
    rows.sum()
}

fn channel_tree(s: &App, t: &Theme) -> El {
    let server = s.server();
    let channels = &server.state.channels;
    let tree = server.tree(server.sees_everyone());
    s.ui.tree.drawn(tree_rows(server, &tree));
    let drawing = Drawing {
        grid: if tree.steady { &DENSE } else { &LOOSE },
        reach: s.whisper_reach().unwrap_or_default(),
        whispering: s.whispering_here(),
        says_unseen: !tree.steady || server.sees_everyone(),
        groups: {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut hasher = DefaultHasher::new();
            (&server.state.server_groups, &server.state.channel_groups).hash(&mut hasher);
            hasher.finish()
        },
        tree,
    };
    let mut rows = col().key("channels").w_full().gap(TREE_GAP);
    // The rows of a steady tree's section are a column of their own: its heading stays at the top
    // for as long as there is something of that left.
    let mut section: Option<El> = None;
    for line in &drawing.tree.lines {
        let row = match line {
            Line::Channel {
                place,
                look: Look::Heading(_),
                gap,
                ..
            } if drawing.tree.steady => {
                rows = rows.children(section.take());
                let id = channels[*place].id;
                let above = if *gap == Gap::None {
                    0.0
                } else {
                    DENSE_SECTION
                };
                section = Some(steady_rows(format!("section-{id}")).gap(TREE_GAP).mt(above));
                channel_rows(s, t, &drawing, line)
            }
            Line::Channel { .. } | Line::People { .. } => channel_rows(s, t, &drawing, line),
            Line::Run { .. } if drawing.tree.steady => numbered_rooms(s, t, &drawing, line),
            Line::Run {
                name,
                numbers,
                step,
                gap,
            } => channel_run(s, t, name, numbers, *step, *gap, &drawing.reach.0),
            Line::Rule { words } => {
                rows = rows.children(section.take()).child(rule_row(t, words));
                continue;
            }
        };
        match section.take() {
            Some(rows) => section = Some(rows.child(row)),
            None => rows = rows.child(row),
        }
    }
    rows.children(section)
}

/// Rows of a steady tree. They glide to a new place without swinging past it, as Rune's own
/// spring for that does.
fn steady_rows(key: String) -> El {
    col().key(key).w_full().motion(motion::QUICK)
}

/// A channel with the people in it. Of one that is a number or a label further up, the people.
fn channel_rows(s: &App, t: &Theme, drawing: &Drawing, line: &Line) -> El {
    let (index, look, level, gap, number) = match line {
        Line::Channel {
            place,
            look,
            step,
            gap,
        } => (*place, Some(*look), *step, *gap, ""),
        Line::People {
            place,
            number,
            step,
        } => (*place, None, *step, Gap::None, number.as_str()),
        Line::Run { .. } | Line::Rule { .. } => return el(),
    };
    let channels = &s.server().state.channels;
    let (grid, reach, steady) = (drawing.grid, &drawing.reach, drawing.tree.steady);
    let channel = &channels[index];
    // A spacer has nothing to unfold it with, so it never hides what is under it.
    let spacer = channel.spacer();
    let collapsed = spacer.is_none() && s.server().collapsed_channels.contains(&channel.id);
    // Folded, it stands for the channels in it as well, and for the people in those.
    let inner: &[client::Channel] = if collapsed {
        sections::within(channels, index)
    } else {
        &[]
    };
    let held = || std::iter::once(channel).chain(inner);
    let among = |ids: &dyn Fn(u16) -> bool| -> Vec<u16> {
        let people = held().flat_map(|channel| &channel.members);
        people.map(|m| m.id).filter(|id| ids(*id)).collect()
    };
    let whisper = Whisper {
        channel: reach.0.contains(&channel.id),
        hearing: among(&|id| reach.1.contains(&id)),
        to_you: among(&|id| s.server().whisperers.contains(&id)),
        yours: drawing.whispering && channel.members.iter().any(|member| member.is_self),
    };
    // Only a channel with people or subchannels under it has anything to fold away.
    let foldable = !channel.members.is_empty()
        || channels
            .get(index + 1)
            .is_some_and(|next| next.depth > channel.depth);
    let foldable = foldable && spacer.is_none();
    let people = !collapsed && !channel.members.is_empty();
    let yours = s.server().state.current.as_ref().map(|value| value.id);
    let current = yours == Some(channel.id);
    // How many are in it, and whether you are: in the row's own channel, or folded into it.
    let count: usize = held().map(|channel| channel.members.len()).sum();
    let inside = held().any(|channel| yours == Some(channel.id));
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
                (
                    s.user_audio(&member.uid).muted,
                    s.contacts.standing(&member.uid),
                ),
                // The row's tooltip names the volume you set.
                s.user_audio(&member.uid).volume_percent,
                private_unread(s, member),
                // The tooltip names the roles, the row has the pictures that are here.
                (
                    s.server().role_icons.of(member).to_vec(),
                    s.server().role_icons.drawn(member).count(),
                ),
                beside(s, member),
            )
        })
        .collect();
    let can_join = s.server().can_request_join_channel(s.loopback, channel);
    let unseen_here = drawing.says_unseen && !channel.members_visible;
    let shown = drawing.tree.names.get(&channel.id);
    let title = shown.map_or(channel.title(), |shown| &shown.name);
    let note = shown.filter(|_| steady).map_or("", |shown| {
        note_beside(title, &shown.note, room_at(s, level))
    });
    // Its people have a place of their own where they stand apart from its name or number.
    let apart = look.is_none().then(|| format!("people-{}", channel.id));
    let key = format!("channel-{}", channel.id);
    rune::memo(
        // The memo keys what it returns, so its id is the row's own key.
        apart.clone().unwrap_or_else(|| key.clone()),
        (
            channel,
            (collapsed, foldable, look, level, gap, (shown, note), count),
            (current, inside, drawing.groups, steady, number, unseen_here),
            member_versions,
            t,
            can_join,
            s.server().stopping,
            s.server().connected,
            s.loopback,
            s.server().deafened,
            (
                s.loopback || s.server().microphone_on(),
                s.blocked_here(),
                s.lacking_here(),
            ),
            (
                s.ui.drag.as_ref().and_then(|drag| drag.target),
                whisper.clone(),
            ),
        ),
        || {
            // Every row runs the tree's full width, so its highlight does too; only what it
            // holds steps in.
            let start = grid.at(level);
            let busy = inside || count > 0;
            let mut node = if steady {
                steady_rows(key.clone())
            } else {
                col().key(key.clone()).w_full()
            };
            node = node.gap(grid.gap).mt(space_above(gap));
            if steady && busy {
                // Among a hundred empty rows, one with people is a block with them.
                node = node.radius(radius::ROW).fill(if inside {
                    t.accent.alpha(0.11)
                } else {
                    t.wash(0.045)
                });
            }
            let hint = {
                let below = (inside && !current).then_some("You're in one of its channels");
                channel_info::help(channel, current, below)
            };
            let joinable = (!s.server().stopping && current) || can_join;
            // Where people are reads first: an empty channel steps back, one you can't join
            // further still.
            let ink = if inside {
                t.accent
            } else if !joinable && (spacer.is_none() || count == 0) {
                t.faint
            } else if count == 0 {
                t.muted
            } else {
                t.text
            };
            // Without a row of its own over them, the gap before them comes out of the first.
            let first = if look.is_some() {
                grid.person
            } else {
                grid.person - TREE_GAP
            };
            // Its number has a column of its own before them.
            let column = if number.is_empty() {
                0.0
            } else {
                (number.len() as f32 * DIGIT + 4.0).max(20.0)
            };
            let members = people.then(|| {
                let mut members = col()
                    .key("members")
                    .w_full()
                    .gap(grid.gap)
                    .transition(Transition::opacity());
                for (at, member) in channel.members.iter().enumerate() {
                    let place = Place {
                        glyph: start + grid.people + column,
                        height: if at == 0 { first } else { grid.person },
                        apart: steady && !current,
                    };
                    let row = member_row(s, t, member, current, &place, &whisper);
                    let mut row = members::interactive(s, t, member, row);
                    if member.is_self {
                        let id = channel.id;
                        let seen = move |s: &mut App, on, tx: &mut Tx| {
                            s.ui.tree.sees_you(id, on);
                            tx.live_only();
                        };
                        // A row that is gone says nothing more of itself.
                        row = row
                            .on_visible(seen)
                            .on_unmount(move |s, tx| seen(s, false, tx));
                    }
                    members = members.child(row);
                }
                members
            });
            match (look, &spacer) {
                (None, _) => {
                    let number = (!number.is_empty()).then(|| {
                        let cell = row()
                            .key("name")
                            .role("button")
                            .label(channel.title().to_owned())
                            .help(hint)
                            .absolute(start - NUMBER_PAD, 0.0)
                            .size(column + NUMBER_PAD, first)
                            .pl(NUMBER_PAD)
                            .center_y()
                            .radius(radius::ROW)
                            .child(
                                text(number.to_owned())
                                    .font(ty::RUN_NUMBER_STRONG)
                                    .color(ink)
                                    .a11y_hidden(),
                            );
                        // The keyboard has the number itself, further up.
                        channel_presses(s, t, channel, cell, joinable, 0.05).focusable(false)
                    });
                    let people = steady_rows(apart.unwrap_or_default());
                    return people.child(node.children(members).children(number));
                }
                (Some(Look::Spacer), Some(spacer)) => {
                    return node
                        .child(spacer_row(t, channel, spacer, current, whisper.channel))
                        .children(members);
                }
                (Some(Look::Heading(head)), _) => {
                    let hall = match (current, channel.members.is_empty()) {
                        (true, _) => Hall::Yours,
                        (_, false) => Hall::Used,
                        _ => Hall::Empty,
                    };
                    let own = || Shown::from(plain(channel.title()));
                    let shown = shown.cloned().unwrap_or_else(own);
                    if steady {
                        let heading = section_heading(t, &shown, hall, whisper.channel);
                        // On the sidebar's own ground, or what scrolls under it would show. None of
                        // that gets its presses either.
                        return steady_rows(key)
                            .fill(t.canvas)
                            .sticky_top(0.0)
                            .on_press(|_: &mut App| {})
                            .child(heading);
                    }
                    let id = channel.id;
                    let heading = heading_row(t, id, &shown.name, hall, head, whisper.channel);
                    return node.child(heading).children(members);
                }
                _ => {}
            }
            let quiet = if steady {
                !busy
            } else {
                look == Some(Look::Quiet)
            };
            // Weight says the same in a second voice: yours strongest, then one with people
            // in it, then an empty one, so the server above stays the only heading.
            let weight = if quiet {
                ty::BODY
            } else if inside || steady {
                ty::TREE_STRONG
            } else if count == 0 {
                ty::TREE
            } else {
                ty::TREE_MEDIUM
            };
            let height = if quiet { grid.quiet } else { grid.room };
            let lock = |size| icon(&icons::LOCK, size).color(t.faint).a11y_hidden();
            let mut name = row()
                .key("name")
                .role("button")
                .label(channel.title().to_owned())
                .help(hint)
                .w_full()
                .h(height)
                .pl(start)
                .pr(ROW_END)
                .gap(TREE_GLYPH_GAP)
                .center_y()
                .radius(radius::ROW)
                .motion(motion::QUICK);
            if !steady {
                name = name.child(if quiet && !channel.has_password {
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
                    .color(if inside { t.accent } else { t.faint })
                    .a11y_hidden()
                });
            }
            name = name.child(
                text(title.to_owned())
                    .font(weight)
                    .color(ink)
                    .truncate_fade()
                    .grow(1.0)
                    .min_w(0.0)
                    .a11y_hidden(),
            );
            if steady {
                name = name
                    .children((!note.is_empty()).then(|| {
                        text(note.to_owned())
                            .font(ty::CAPTION)
                            .color(t.faint)
                            .shrink_by(0.0)
                            .a11y_hidden()
                    }))
                    .children(channel.has_password.then(|| lock(LOCK)));
            }
            if unseen_here {
                name = name.child(unseen(t));
            }
            // Folded, it still says how many people it holds.
            if collapsed && count > 0 {
                let people = if count == 1 { "person" } else { "people" };
                let place = if count == channel.members.len() {
                    "in this channel"
                } else {
                    "in here and its channels"
                };
                name = name.child(
                    text(count.to_string())
                        .font(ty::NUMERIC)
                        .color(if inside { t.accent } else { t.muted })
                        .help(format!("{count} {people} {place}"))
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
            if dropping(s, channel.id) {
                name = name
                    .fill(t.accent.alpha(0.24))
                    .border(1.0, t.accent.alpha(0.6));
            } else if whisper.channel {
                name = name.fill(t.private.alpha(0.14));
            } else if current && !steady {
                name = name.fill(t.accent.alpha(0.11));
            }
            if spacer.is_none() {
                name = channel_presses(s, t, channel, name, joinable, 0.05);
            }
            // Over the row's leading edge, so the row is one piece; nothing on a channel with
            // nothing to fold. It takes presses from the margin before it as well: a press
            // that misses it joins the channel. A steady tree says only what you folded there:
            // the channel's menu does that.
            let disclosure = (foldable && (collapsed || !steady)).then(|| {
                el().key("disclosure")
                    .role("button")
                    .label(if collapsed {
                        "Expand channel"
                    } else {
                        "Collapse channel"
                    })
                    .expanded(!collapsed)
                    .absolute(start - grid.start - ROW_EDGE, 0.0)
                    .size(ROW_EDGE + grid.start, height)
                    .pl(ROW_EDGE)
                    .center()
                    .radius(6.0)
                    .focusable(true)
                    .cursor(rune::Cursor::Pointer)
                    .on_press(send(Message::ToggleChannel(channel.id)))
                    .child(
                        el().size(grid.start, 20.0)
                            .center()
                            .radius(4.0)
                            .hover(t.wash(0.08))
                            .child(chevron(t, collapsed)),
                    )
            });
            node.child(el().w_full().child(name).children(disclosure))
                .children(members)
        },
    )
}

/// What of the channel tree is in sight, for what stays in place there ([`Watched`]).
#[derive(Default)]
pub struct Sight {
    /// The channel among whose people you see yourself, if you do.
    you: Option<u64>,
    /// Until when it is being scrolled, on the window's clock.
    scrolls: f64,
    /// When to look whether you see yourself in the channel you have just gone to.
    look: Option<f64>,
    /// What is to stay in place the next time it is drawn, which behind a game can be hours away:
    /// it is asked for once, not anew for everyone who comes or goes until then.
    held: std::cell::Cell<Option<Watched>>,
    /// How many rows it had when it was last drawn.
    rows: std::cell::Cell<usize>,
}

impl Sight {
    /// How long a scroll the app began takes, and rows to be where they belong.
    const GLIDE: f64 = 0.5;
    const ROWS: f64 = 0.3;

    /// Your row in this channel came into sight, or is out of it.
    fn sees_you(&mut self, channel: u64, on: bool) {
        // Moved, you are in the new one before the old one is gone.
        if on || self.you == Some(channel) {
            self.you = on.then_some(channel);
        }
    }

    #[cfg(test)]
    pub(super) fn you(&self) -> Option<u64> {
        self.you
    }

    /// The tree is drawn anew, with so many rows.
    fn drawn(&self, rows: usize) {
        self.held.set(None);
        self.rows.set(rows);
    }

    /// Rows glide to their new places, but the tree can't be scrolled past its end, and with fewer
    /// of them that is further up at once: all in view would drop by as much and glide back. Where
    /// it comes to that, the rows are in their places at once too.
    pub(super) fn closes_up(tx: &mut Tx) {
        tx.read_scroll_offset("channel-scroll", |s: &mut App, at, tx| {
            let cut = at.is_some_and(|at| {
                let server = s.server();
                let tree = server.tree(server.sees_everyone());
                let fewer = (s.ui.tree.rows.get()).saturating_sub(tree_rows(server, &tree));
                // Elsewhere the gaps around a room close as well once nobody is in it.
                let row = if tree.steady {
                    DENSE.person
                } else {
                    LOOSE.person + 3.0 * CHANNEL_GAP
                };
                at.offset[1] > (at.max[1] - fewer as f32 * row).max(0.0)
            });
            if cut {
                tx.instant();
            } else {
                tx.live_only();
            }
        });
    }

    /// The tree moved because of the wheel, a finger or its scroll bar.
    pub(super) fn scrolled(&mut self, tx: &Tx) {
        self.scrolls = tx.clock() + 0.05;
    }

    /// The app scrolls it.
    pub(super) fn glides(&mut self, tx: &Tx) {
        self.scrolls = tx.clock() + Self::GLIDE;
    }

    /// Brings your `row` in the channel you have gone to into view. With something `held` for you,
    /// such as the channel you have just clicked, only once that has its place, and only if you
    /// aren't in view with it.
    pub(super) fn shows_you(&mut self, held: bool, row: String, tx: &mut Tx) {
        if held {
            let look = tx.clock() + Self::ROWS;
            self.look = Some(look);
            tx.wake_at(look);
            return;
        }
        self.look = None;
        tx.scroll_into_view_in("channel-scroll", row);
        self.glides(tx);
    }

    /// Looks whether you are in view, once that is due.
    pub(super) fn poll(s: &mut App, clock: f64, tx: &mut Tx) {
        if s.ui.tree.look.take_if(|look| clock >= *look).is_some()
            && let Some((_, me)) = s.server().own_place()
        {
            s.ui.tree.shows_you(false, format!("member-{me}"), tx);
        }
    }
}

/// What you are looking at in the channel tree: what is under the pointer, or else your own
/// channel for as long as you see yourself in it. It stays where it is while people come and go
/// around it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Watched {
    channel: u64,
    /// Its people rather than its number, where they stand apart (`numbered_rooms`).
    people: bool,
    person: Option<u16>,
}

impl Watched {
    /// Nothing while the tree is being scrolled, which holding something would put an end to.
    pub(super) fn now(s: &App, tx: &Tx) -> Option<Self> {
        if tx.clock() < s.ui.tree.scrolls {
            return None;
        }
        let over = |key: &str, id: u64| tx.is_hovered(&format!("{key}-{id}"));
        let mut channels = s.server().state.channels.iter();
        if tx.is_hovered("channel-scroll")
            && let Some(channel) = channels.find(|channel| over("channel", channel.id))
            // Stuck to the top, a heading stays there wherever the rows go.
            && !tx.is_hovered(&format!("section-{0}/channel-{0}", channel.id))
        {
            let mut people = channel.members.iter().map(|member| member.id);
            return Some(Self {
                channel: channel.id,
                people: over("people", channel.id),
                person: people.find(|id| over("member", (*id).into())),
            });
        }
        let (own, _) = s.server().own_place()?;
        (s.ui.tree.you == Some(own)).then_some(Self {
            channel: own,
            people: true,
            person: None,
        })
    }

    /// Holds as much of it as is still there where it is.
    pub(super) fn hold(self, s: &App, tx: &mut Tx) {
        if s.ui.tree.held.replace(Some(self)) == Some(self) {
            return;
        }
        let mut channels = s.server().state.channels.iter();
        let Some(channel) = channels.find(|channel| channel.id == self.channel) else {
            return;
        };
        // The last of these that the tree has is the one that holds.
        tx.keep_on_screen(format!("channel-{}", channel.id));
        if self.people && !channel.members.is_empty() {
            tx.keep_on_screen(format!("people-{}", channel.id));
        }
        let mut people = channel.members.iter().map(|member| member.id);
        if let Some(id) = people.find(|id| self.person == Some(*id)) {
            tx.keep_on_screen(format!("member-{id}"));
        }
    }
}

/// A click on a channel joins it, and so does Return where it has the focus; a right-click has
/// its menu. `wash` is how much it lights up under the pointer.
fn channel_presses(
    s: &App,
    t: &Theme,
    channel: &client::Channel,
    mut row: El,
    joinable: bool,
    wash: f32,
) -> El {
    let id = channel.id;
    if joinable {
        row = row
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(wash))
            .press(t.wash(wash + 0.04))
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
        row = row.on_secondary_press(move |s: &mut App, point: PointerPress, _: &mut Tx| {
            channel_info::open_menu(s, id, point);
        });
    }
    row
}

/// People are being dragged, and would go into this channel if let go now.
fn dropping(s: &App, channel: u64) -> bool {
    let drag = s.ui.drag.as_ref();
    drag.is_some_and(|drag| drag.target == Some(channel))
}

/// The lock after a name in a steady tree.
const LOCK: f32 = 12.0;

/// What of a room's note has a place on its row in a steady tree: all of it where the name needs
/// no less room for it, and otherwise a floor or a day. The tooltip has the rest.
fn note_beside<'a>(name: &str, note: &'a str, room: f32) -> &'a str {
    // As wide as the name gets while people are in there, or the note would come and go with them.
    let name = streams::text_width(name, ty::TREE_STRONG.size);
    let width = streams::text_width(note, ty::CAPTION.size);
    if note.chars().count() <= 5 || name + TREE_GLYPH_GAP + width <= room {
        return note;
    }
    let first = note.split(' ').next().unwrap_or_default();
    let dated = first.starts_with(|c: char| c.is_ascii_digit()) && first.ends_with('.');
    if dated { first } else { "" }
}

/// The width a row of a steady tree has for what it holds.
fn room_at(s: &App, level: usize) -> f32 {
    s.side_width() - 2.0 * ROW_EDGE - DENSE.at(level) - ROW_END
}

/// The space above a section of a steady tree, on top of the tree's own gap.
const DENSE_SECTION: f32 = 10.0;

/// A heading of a steady tree: what the section is, after whose it is in quieter words.
fn section_heading(t: &Theme, shown: &Shown, hall: Hall, whispered_to: bool) -> El {
    let ink = match hall {
        Hall::Yours => t.accent,
        Hall::Used => t.text,
        Hall::Empty => t.muted,
    };
    let lead = Span::new(0, shown.lead).color(t.faint);
    let label = rich(shown.name.clone(), vec![lead])
        .font(ty::SMALL_STRONG)
        .color(ink)
        .truncate_fade()
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden();
    let mut help = vec![shown.name.clone()];
    if whispered_to {
        help.push("Hears your whisper".into());
    }
    let (line, label) = told(row(), label, &shown.name, &help);
    let line = line
        .key("name")
        .w_full()
        .h(DENSE.quiet)
        .px(ROW_END)
        .gap(TREE_GLYPH_GAP)
        .center_y()
        .radius(radius::ROW)
        .label(shown.name.clone())
        .child(label)
        .children((!shown.note.is_empty()).then(|| {
            text(shown.note.clone())
                .font(ty::CAPTION)
                .color(t.faint)
                .a11y_hidden()
        }));
    if whispered_to {
        return line.fill(t.private.alpha(0.14));
    }
    line
}

/// A line the server draws across a steady tree, and what it says of the sections after it.
fn rule_row(t: &Theme, words: &str) -> El {
    let line = || el().grow(1.0).h(1.0).fill(t.hairline);
    let row = row()
        .motion(motion::QUICK)
        .w_full()
        .h(if words.is_empty() { 17.0 } else { 27.0 })
        .px(ROW_END)
        .gap(8.0)
        .center_y()
        .child(line());
    if words.is_empty() {
        return row;
    }
    let label = text(words.to_owned())
        .font(ty::CAPTION)
        .color(t.faint)
        .truncate_fade()
        .help_when_truncated(words);
    row.child(label).child(line())
}

/// The rooms of a steady tree that differ in a number: what they share, and all their numbers,
/// on one line where that fits. Those with people in them stand out, and the people come after.
fn numbered_rooms(s: &App, t: &Theme, drawing: &Drawing, line: &Line) -> El {
    let Line::Run {
        name,
        numbers,
        step: level,
        ..
    } = line
    else {
        return el();
    };
    let server = s.server();
    let yours = server.state.current.as_ref().map(|channel| channel.id);
    let of = |place: usize| &server.state.channels[place];
    let all = |is: &dyn Fn(&client::Channel) -> bool| numbers.iter().all(|(at, _)| is(of(*at)));
    let locked = all(&|channel| channel.has_password);
    let hidden = drawing.says_unseen && all(&|channel| !channel.members_visible);
    let mut open = false;
    let digits = numbers.iter().map(|(_, number)| number.len()).max();
    let width = (digits.unwrap_or(1) as f32 * DIGIT + 6.0).max(DENSE.quiet);
    let cells: Vec<El> = numbers
        .iter()
        .map(|(place, number)| {
            let channel = of(*place);
            let joinable = server.can_request_join_channel(s.loopback, channel);
            open |= joinable;
            let busy = !channel.members.is_empty();
            let (font, ink) = match (yours == Some(channel.id), busy) {
                (true, _) => (ty::RUN_NUMBER_STRONG, t.accent),
                (_, true) => (ty::RUN_NUMBER_STRONG, t.text),
                // The name has the lock where all of them have one.
                _ if joinable && (locked || !channel.has_password) => (ty::RUN_NUMBER, t.muted),
                _ => (ty::RUN_NUMBER, t.faint),
            };
            let number = text(number.clone()).font(font).color(ink);
            let size = (width, DENSE.quiet);
            number_cell(s, t, channel, number, size, &drawing.reach.0)
        })
        .collect();
    let marks = usize::from(locked) + usize::from(hidden);
    let used = numbers.iter().any(|(at, _)| !of(*at).members.is_empty());
    let title = (!name.is_empty()).then(|| {
        // It names the rooms with people in them as well, so it stands out as those do.
        let (font, ink) = match (used, open) {
            (true, _) => (ty::TREE_STRONG, t.text),
            (_, true) => (ty::BODY, t.muted),
            _ => (ty::BODY, t.faint),
        };
        row().grow(1.0).min_w(0.0).h(DENSE.quiet).center_y().child(
            text(name.clone())
                .font(font)
                .color(ink)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        )
    });
    let marked = |row: El| {
        let lock = || {
            icon(&icons::LOCK, LOCK)
                .color(t.faint)
                .help("These need a password")
        };
        row.children(locked.then(lock))
            .children(hidden.then(|| unseen(t)))
    };
    let (start, room) = (DENSE.at(*level), room_at(s, *level));
    // A digit is narrower than its cell: the first stands under the first letter of a name, the
    // last where a row ends.
    let hang = (width - DIGIT) / 2.0;
    let run = steady_rows(format!("run-{}", of(numbers[0].0).id)).gap(TREE_GAP);
    let long = numbers.len() as f32 * width - 2.0 * hang;
    let after = marks as f32 * (LOCK + TREE_GLYPH_GAP);
    // On one line or two, whoever is in there: as wide as the name gets with people.
    let needed = streams::text_width(name, ty::TREE_STRONG.size) + 12.0 + long + after;
    if let Some(title) = title.clone().filter(|_| needed <= room) {
        let end = if marks == 0 { ROW_END - hang } else { ROW_END };
        let line = row().w_full().pl(start).center_y();
        let line = line.child(title).children(cells);
        return run.child(marked(line.pr(end.max(0.0)).gap(0.0)));
    }
    // As even as they go: ten are two rows of five.
    let most = ((room + 2.0 * hang) / width).floor().max(1.0) as usize;
    let each = numbers.len().div_ceil(numbers.len().div_ceil(most));
    let mut cells = cells.into_iter();
    let rows = (0..numbers.len().div_ceil(each)).map(|_| {
        row()
            .w_full()
            .pl(start - hang)
            .children(cells.by_ref().take(each).collect::<Vec<_>>())
    });
    let title = title.map(|title| {
        let line = row().w_full().pl(start).pr(ROW_END).gap(TREE_GLYPH_GAP);
        marked(line.center_y().child(title))
    });
    run.children(title).children(rows.collect::<Vec<_>>())
}

/// One of the channels of a run by its number: that channel's row in small. A click joins it, a
/// right-click has its menu, and people can be dropped on it.
fn number_cell(
    s: &App,
    t: &Theme,
    channel: &client::Channel,
    number: El,
    (width, height): (f32, f32),
    whispered_to: &[u64],
) -> El {
    let id = channel.id;
    let current = s.server().state.current.as_ref();
    let current = current.is_some_and(|channel| channel.id == id);
    let hears = whispered_to.contains(&id);
    let heard = hears.then_some("Hears your whisper");
    let mut cell = el()
        .key("name")
        .role("button")
        .label(channel.name.clone())
        .help(channel_info::help(channel, current, heard))
        .size(width, height)
        .center()
        .radius(radius::ROW)
        .motion(motion::QUICK)
        .child(number.a11y_hidden());
    if dropping(s, id) {
        cell = cell
            .fill(t.accent.alpha(0.24))
            .border(1.0, t.accent.alpha(0.6));
    } else if hears {
        cell = cell.fill(t.private.alpha(0.14));
    }
    let joinable = s.server().can_request_join_channel(s.loopback, channel);
    // Keyed as the channel's row is, for what looks for it: a drop, a test.
    let cell = channel_presses(s, t, channel, cell, joinable, 0.09);
    el().key(format!("channel-{id}")).child(cell)
}

/// How far a row's contents step in.
pub(super) fn indent(level: usize) -> f32 {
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
/// under it a number for each.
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
    let step = indent(level);
    // They are alike in whether they are open to you, or they wouldn't share a row (`sections`),
    // but one of them can be full.
    let joinable = |channel| session.can_request_join_channel(s.loopback, channel);
    let ink = |joinable| if joinable { t.muted } else { t.faint };
    let any = (numbers.iter()).any(|(place, _)| joinable(&channels[*place]));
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
                .color(ink(any))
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
        let ink = ink(joinable(channel));
        let number = text(number.clone()).font(ty::RUN_NUMBER).color(ink);
        let size = (cell_width, QUIET_ROW);
        number_cell(s, t, channel, number, size, whispered_to)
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
    name: &str,
    hall: Hall,
    head: Option<Head>,
    whispered_to: bool,
) -> El {
    let ink = match hall {
        Hall::Yours => t.accent,
        Hall::Used => t.text,
        Hall::Empty => t.faint,
    };
    let mut help = vec![name.to_owned()];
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
            Head { open: true, .. } => format!("Hide {channels} with nobody to see in them"),
            Head { joinable: true, .. } => {
                format!("Show {channels} more, with nobody to see in them")
            }
            _ => format!("Show {channels} more, which you can't join"),
        });
    }
    let label = text(name.to_owned())
        .font(ty::SMALL_STRONG)
        .color(ink)
        .truncate_fade()
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden();
    let (line, label) = told(row(), label, name, &help);
    let mut line = line
        .key("name")
        .w_full()
        .h(QUIET_ROW)
        .px(ROW_END)
        .gap(4.0)
        .center_y()
        .radius(radius::ROW)
        .motion(motion::QUICK)
        .label(name.to_owned())
        .child(label);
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

/// `line` and the `label` that names it, with what is told on hovering. The name alone would only
/// repeat the row, so it is told where the row has cut it short.
fn told(line: El, label: El, name: &str, help: &[String]) -> (El, El) {
    if help.iter().any(|told| told != name) {
        (line.help(help.join("\n")), label)
    } else {
        (line, label.help_when_truncated(name))
    }
}

/// Whether anyone is in a label itself, which a server can put people in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hall {
    Empty,
    Used,
    Yours,
}

/// A label without what was drawn around it to make it stand out: `━━ Games ━━` is `Games`.
pub(super) fn plain(label: &str) -> &str {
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
    let label = match spacer.align {
        client::SpacerAlign::Repeat => label.truncate_fade_width(0.0).grow(1.0),
        _ => label.truncate_fade(),
    };
    let (line, label) = match spacer.align {
        // It crosses the row, cut or not.
        client::SpacerAlign::Repeat if help.len() < 2 => (row(), label),
        _ => told(row(), label, name, &help),
    };
    let mut line = line
        .key("name")
        .w_full()
        .h(size::TREE_ROW)
        // On the column of the channels' glyphs.
        .pl(FOLD)
        .pr(ROW_END)
        .center_y()
        .radius(radius::ROW)
        .motion(motion::QUICK)
        .label(name.to_owned());
    if whispered_to {
        line = line.fill(t.private.alpha(0.14));
    } else if current {
        line = line.fill(t.accent.alpha(0.11));
    }
    match spacer.align {
        client::SpacerAlign::Left | client::SpacerAlign::Repeat => line.child(label),
        client::SpacerAlign::Center => line.justify_center().child(label),
        client::SpacerAlign::Right => line.justify_end().child(label),
    }
}

/// Right-clicking a channel: join it, fold it, read about it, or make it the one you join on
/// connecting.
fn channel_menu(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some((id, point)) = s.ui.channel_menu else {
        return;
    };
    let channels = &s.server().state.channels;
    let Some(index) = channels.iter().position(|channel| channel.id == id) else {
        return;
    };
    let channel = &channels[index];
    if s.ui.channel_about {
        channel_info::about(s, t, &menus::kit(t, k), layer, channel, point);
        return;
    }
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
    let k = &menus::kit(t, k);
    let title = channel.title().to_owned();
    let mut join = MenuItem::new("Join")
        .key("channel-join")
        .lead(menus::glyph(t, &icons::CONNECT))
        .disabled(current || !s.server().can_request_join_channel(s.loopback, channel))
        .on_select_tx(move |s: &mut App, tx: &mut Tx| {
            s.ui.close_channel_menu();
            dispatch(s, tx, Message::Join(id));
        });
    if current {
        join = join.description("You're in this channel");
    } else if channel.join_access == client::JoinAccess::Full {
        join = join.description(channel_info::hint(channel, false));
    }
    let mut menu = menus::at_pointer(s, "channel-menu", point, layer)
        .label(title.clone())
        .min_width(200.0)
        .on_close(|s: &mut App| s.ui.close_channel_menu())
        .custom(menus::heading(t, "channel-menu-title", title))
        .separator()
        .item(join)
        .item(
            MenuItem::new(if collapsed { "Expand" } else { "Collapse" })
                .key("channel-fold")
                .lead(menus::glyph(
                    t,
                    if collapsed {
                        &icons::CHEVRON_DOWN
                    } else {
                        &icons::CHEVRON_RIGHT
                    },
                ))
                .disabled(!foldable)
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    s.ui.close_channel_menu();
                    dispatch(s, tx, Message::ToggleChannel(id));
                }),
        );
    if s.extra_on(Extra::Whisper) {
        let who = whisper_app::channel_entry(&whisper_app::channel_nodes(channels), id);
        let who = who.into_iter().collect();
        let heard = current.then_some("Your own channel hears you anyway");
        let key = "channel-whisper";
        menu = menu.item(members::whisper_item(
            s,
            t,
            key,
            who,
            Msg::ToChannel(id),
            heard,
        ));
    }
    // Streams are announced by themselves; this is for the rare one that went unnoticed.
    if current {
        menu = menu.item(
            MenuItem::new("Look for Streams Again")
                .key("channel-streams")
                .lead(menus::glyph(t, &icons::REFRESH))
                .on_select_tx(|s: &mut App, tx: &mut Tx| {
                    s.ui.close_channel_menu();
                    dispatch(s, tx, Message::RefreshStreams);
                }),
        );
    }
    let menu = menu
        .separator()
        .item(
            MenuItem::new("About Channel")
                .key("channel-about")
                .lead(menus::glyph(t, &icons::INFO))
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    dispatch(s, tx, Message::AboutChannel(id));
                }),
        )
        .item(
            MenuItem::new("Join on Connect")
                .key("channel-default")
                .lead(menus::glyph(t, &icons::HISTORY))
                .checked(default)
                .disabled(!s.server_saved())
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    s.ui.close_channel_menu();
                    dispatch(s, tx, Message::DefaultChannel((!default).then_some(id)));
                }),
        );
    let _ = menu.build(k, layer);
}

/// What stands beside or under a person's name and changes while nothing about them does: their
/// caffeine as the row shows it, whether they watch you, and the card they just opened, with how
/// strongly it glows in percent.
fn beside(s: &App, member: &client::Member) -> impl std::hash::Hash {
    let level = s.caffeine_beside(member, chrono::Utc::now().timestamp());
    let card = s.server().unboxed.get(&member.id).and_then(|lit| {
        let glow = lit.glow(Instant::now() - lit.at)?;
        let card = &lit.card;
        Some((
            card.rarity,
            card.flavour.clone(),
            card.number,
            (glow * 100.0) as u8,
        ))
    });
    (
        level.map(crate::monster::caffeine_text),
        streams::watches_you(s, member.id),
        card,
    )
}

/// The height of the caffeine level's line under a name.
const LEVEL_LINE: f32 = 13.0;

/// Where a person's row stands in the tree.
struct Place {
    /// Where the mark of their voice starts.
    glyph: f32,
    height: f32,
    /// Among many more than you hear, so the marks of those you don't step back.
    apart: bool,
}

/// One person. `current` says that they are in your channel.
fn member_row(
    s: &App,
    t: &Theme,
    member: &client::Member,
    current: bool,
    place: &Place,
    whisper: &Whisper,
) -> El {
    let blocked = member.is_self && s.blocked_here();
    let quiet = member.is_self && !s.loopback && !s.server().microphone_on();
    let server = s.server();
    let missing = (server.voiceless()).filter(|_| member.is_self && s.lacking_here());
    let sound = if member.is_self && server.deafened {
        Sound::Muted
    } else if member.is_self && !server.devices.ends.output {
        Sound::Deactivated
    } else if member.sound_muted {
        Sound::Muted
    } else {
        Sound::On
    };
    let talking = server.talking.contains(&member.id);
    let mic = if missing.is_some() {
        Mic::Deactivated
    } else if blocked {
        Mic::Blocked
    } else if member.mic_muted || quiet {
        Mic::Muted
    } else if member.mic_deactivated {
        Mic::Deactivated
    } else {
        Mic::On
    };
    let mut voice = voice_icon(t, talking, mic, sound);
    if let Some(missing) = missing {
        voice = voice.help(missing).label(missing);
    }
    // Whether they are muted is news to those who would hear them.
    if place.apart && !talking {
        voice = voice.opacity(0.55);
    }
    let mut entry = row()
        .w_full()
        .h(place.height)
        .pl(place.glyph)
        .pr(ROW_END)
        .gap(TREE_GLYPH_GAP)
        .center_y()
        .child(voice);
    // Your own row is one of them, with nothing to tell it apart but its tooltip: you know your
    // name, and a note after it cost a long one its end.
    let away = members::away(member);
    // Who is away steps back behind the people who are there.
    let ink = if away.is_some() { t.muted } else { t.text };
    entry = entry.child(
        text(member.name.clone())
            // Someone talking reads in a heavier weight as well as by the ring.
            .font(if talking { ty::TREE_MEDIUM } else { ty::TREE })
            .color(t.name_ink(s.contacts.standing(&member.uid), ink))
            .truncate_fade()
            .grow(1.0)
            // Asks for the room it needs, which the long names of roles make for it.
            .flex_basis(streams::text_width(&member.name, ty::TREE.size))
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
                .pl(place.glyph + TREE_GLYPH + TREE_GLYPH_GAP)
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
    entry = entry.children(role_marks(s, t, member));
    if let Some(help) = away {
        entry = entry.child(
            el().key(format!("away-{}", member.id))
                .help(help.clone())
                .label(help)
                .child(icon(&icons::MOON, 13.0).color(t.faint)),
        );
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

/// The roles that say who someone is, on a server Flexspeak knows (`lyl`): their pictures, and
/// the names of those the server has no picture of.
const ROLE_ICON: f32 = 16.0;
/// What a long name takes of the row at most, and what it keeps as it makes room for the
/// person's own, which comes first. A short one, like BKA, says nothing unless it is whole.
const ROLE_NAME: std::ops::RangeInclusive<f32> = 30.0..=76.0;
const SHORT_ROLE: usize = 5;
const ROLE_GAP: f32 = 5.0;

fn role_marks(s: &App, t: &Theme, member: &client::Member) -> Option<El> {
    let mut drawn = s.server().role_icons.drawn(member).peekable();
    drawn.peek()?;
    // The row can only get narrower by its long names, down to `least`.
    let mut least = 0.0;
    let mut gives_way = false;
    let mut marks = Vec::new();
    for (role, picture) in drawn {
        let (mark, width) = if let Some(picture) = picture {
            let picture = el()
                .size(ROLE_ICON, ROLE_ICON)
                .pixels_fit(picture, rune::SurfaceFit::Fit);
            (picture, ROLE_ICON)
        } else {
            let name = text(role.name.clone()).font(ty::CAPTION).color(t.muted);
            let letters = role.name.chars().count();
            if letters <= SHORT_ROLE {
                // They are mostly capitals.
                (
                    name.shrink_by(0.0),
                    letters as f32 * ty::CAPTION.size * 0.72,
                )
            } else {
                gives_way = true;
                let (least, most) = ROLE_NAME.into_inner();
                (name.truncate_fade().min_w(least).max_w(most), least)
            }
        };
        least += width + ROLE_GAP;
        marks.push(mark.help(role.name.clone()).label(role.name.clone()));
    }
    let roles = row()
        .key("roles")
        .gap(ROLE_GAP)
        .center_y()
        .justify_end()
        .children(marks);
    Some(if gives_way {
        roles.shrink_by(1000.0).min_w(least - ROLE_GAP)
    } else {
        roles.shrink_by(0.0)
    })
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
    /// Switched off in their client, or not there at all, so there is nothing to unmute until
    /// that changes.
    Deactivated,
    /// Yours, on in a channel that doesn't let you talk.
    Blocked,
}

/// Someone's sound as the tree shows it, before their microphone: without it nothing they say
/// is heard either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sound {
    On,
    Muted,
    /// Yours, on with nothing to play it through.
    Deactivated,
}

/// What you'll hear from someone, in one place, where TeamSpeak puts it: headphones struck
/// through when their sound is off, a microphone struck through when muted, either with a cross
/// when it's deactivated, otherwise a dim dot that grows and glows green while they talk.
fn voice_icon(t: &Theme, talking: bool, mic: Mic, sound: Sound) -> El {
    // As wide as a channel's glyph, so it stands under one.
    let slot = el().key("voice").size(TREE_GLYPH, 20.0).center();
    let muted = match sound {
        Sound::Muted => Some((&icons::HEADPHONE_OFF_GLYPH, &icons::STRIKE, "Sound muted")),
        Sound::Deactivated => Some((
            &icons::HEADPHONES_DEACTIVATED_GLYPH,
            &icons::MIC_DEACTIVATED_CROSS,
            "Sound deactivated",
        )),
        Sound::On => match mic {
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
        },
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
