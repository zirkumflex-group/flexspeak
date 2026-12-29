//! The servers you saved, as the start page's list and in the menu under the server's name.

use rune::{El, PointerPress, Transition, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Menu, MenuItem, Placement};

use super::super::dispatch::dispatch;
use super::super::state::ServersMenu;
use super::super::theme::{Theme, motion, radius, size, ty};
use super::super::widgets::{Variant, button, card, divider, heading, icon_button, muted, pulse};
use super::super::{icons, menus, rail, settings};
use super::connecting::{attempt_dot, connect_status, try_now};
use super::sidebar::WORDS;
use crate::{App, Message};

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
pub(super) fn saved_servers(s: &App, t: &Theme, k: &Kit) -> El {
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
            .child(super::super::widgets::title(t, "Add Your First Server"))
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
    let hero = if super::super::launch::snapping() {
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
pub fn saved_tile(s: &App, title: &str, address: &str) -> El {
    rail::face(s, title, address, 32.0, ty::SMALL_STRONG)
        .radius(radius::CONTROL)
        .a11y_hidden()
}

/// The saved servers' fade-in. It starts just above nothing: a press lands where the last painted
/// frame had something to press, and a sequence that starts at zero paints nothing there until
/// the pointer moves, so a tap right after the start would be lost.
const ENTRANCE: &[rune::Beat] = &[rune::Beat::new(0.0).opacity(0.01), rune::Beat::new(0.25)];

/// Up to two letters that stand for a server: its first two words, or its first two letters.
pub fn initials(name: &str) -> String {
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

pub const SERVERS_RAIL: &str = "servers-rail";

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
pub(super) fn servers_overlay(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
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
pub(super) fn narrowed(s: &App, t: &Theme) -> Option<El> {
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
pub(super) fn server_name(s: &App, t: &Theme, k: &Kit, name: String) -> El {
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
