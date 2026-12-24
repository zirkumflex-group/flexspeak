//! The rail: the servers you are on, down the left of the window while there are several.
//!
//! A tile is them: who it is, whether someone there talks, what waits for you. The mark under
//! it is you: heard there, muted, deafened or not let talk, one press to change it. Your microphone goes to
//! every server whose mark is open, whichever is on screen, so the mark is always there and in
//! the same place. What the sidebar already says of the server on screen, its tile leaves out.

use std::time::Instant;

use rune::{El, PointerPress, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Menu, MenuItem, context_menu};

use super::home::{INSET, SERVERS_RAIL, initials, reconnect_detail};
use super::theme::{Theme, motion, radius, ty};
use super::widgets::{blocked_microphone, lit_dot, pulse, scroll_page, struck};
use super::{ServersMenu, chat, dispatch, icons, send};
use crate::{App, Message, ServerSession, hub::SessionId};

const TILE: f32 = 40.0;
/// The plate a tile and its mark stand on, always as large whatever they show.
const PLATE: [f32; 2] = [52.0, 70.0];
const MARK: f32 = 22.0;
/// The rail's width: the plate with a little of the window's own tone either side.
pub const RAIL: f32 = PLATE[0] + INSET;

/// The hues a server or a person may get: eight, evenly apart at one lightness and strength,
/// so tiles sit together as a set and none passes for a status colour.
const HUES: [f32; 8] = [20.0, 65.0, 110.0, 165.0, 210.0, 255.0, 300.0, 340.0];

fn hue(name: &str) -> usize {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    hash as usize % HUES.len()
}

/// The eight hues, then the same eight darker, for a list of servers longer than that.
const COLOURS: usize = 2 * HUES.len();

fn colour(place: usize) -> rune::Color {
    let (lightness, strength) = if place < HUES.len() {
        (0.55, 0.12)
    } else {
        (0.4, 0.08)
    };
    rune::oklch(lightness, strength, HUES[place % HUES.len()])
}

/// A colour for each person, the same every time they are seen.
pub(super) fn person_colour(name: &str) -> rune::Color {
    colour(hue(name))
}

/// A server's colour: its own address picks it, and where another server has that one already
/// it takes the next free one. So up to sixteen never look alike, and adding one changes none.
pub(super) fn server_colour(s: &App, address: &str) -> rune::Color {
    let address = address.trim();
    let saved = s.servers.iter().map(|server| server.address.trim());
    let joined = s.sessions.iter().map(|session| session.address.trim());
    let mut taken: Vec<(&str, usize)> = Vec::new();
    for other in saved.chain(joined).chain([address]) {
        if taken.iter().any(|(known, _)| *known == other) {
            continue;
        }
        let first = hue(other);
        // Steps of three visit all eight, and neighbours in the list end up far apart.
        let free = (0..COLOURS)
            .map(|step| (first + 3 * step) % HUES.len() + step / HUES.len() * HUES.len())
            .find(|colour| taken.iter().all(|(_, used)| used != colour));
        taken.push((other, free.unwrap_or(first)));
        if other == address {
            break;
        }
    }
    colour(taken.last().map_or(0, |(_, colour)| *colour))
}

/// A server's face, square until its place rounds it: its picture, or else its initials on its
/// colour.
pub(super) fn face(s: &App, name: &str, address: &str, size: f32, font: rune::TextStyle) -> El {
    let saved = s.saved_at(address).map_or("", |server| &server.icon);
    let picture = s.server_icons.of(saved, address);
    face_of(s, picture, name, address, size, font)
}

/// The same with the picture already chosen, for one that isn't saved yet.
pub(super) fn face_of(
    s: &App,
    picture: Option<rune::Pixels>,
    name: &str,
    address: &str,
    size: f32,
    font: rune::TextStyle,
) -> El {
    let face = el().size(size, size).center();
    match picture {
        Some(picture) => face.pixels_fit(&picture, rune::SurfaceFit::Fill),
        None => face
            .fill(server_colour(s, address))
            .child(text(initials(name)).font(font).color(rune::Color::WHITE)),
    }
}

/// How you are heard on a server.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Heard {
    Yes,
    Muted,
    Deafened,
    /// Your microphone is on, but the channel you are in doesn't let you talk.
    Silenced,
}

fn heard(session: &ServerSession) -> Option<Heard> {
    if !session.connected && !session.reconnecting {
        return None;
    }
    Some(if session.deafened {
        Heard::Deafened
    } else if session.muted {
        Heard::Muted
    } else if session.blocks_you() {
        Heard::Silenced
    } else {
        Heard::Yes
    })
}

/// Your microphone on one server, under its tile: a press mutes or unmutes you there and
/// leaves the window where it is. Deafened, it undeafens. The place stays empty until the
/// server is there.
fn mark(t: &Theme, session: &ServerSession) -> El {
    let place = el().size(PLATE[0], MARK).radius(radius::ROW);
    let Some(heard) = heard(session) else {
        return place;
    };
    let name = session.title();
    let (glyph, help, press) = match heard {
        Heard::Yes => {
            // Green while your voice goes out there: speak, and those that hear you light up.
            let ink = if session.hearing_you() {
                t.good
            } else {
                t.text
            };
            (
                icon(&icons::MIC, 16.0).color(ink).motion(motion::QUICK),
                format!("Heard on {name} · mute"),
                Message::MuteOn(session.id),
            )
        }
        Heard::Muted => (
            struck(t, &icons::MIC_OFF_GLYPH, &icons::STRIKE, 16.0),
            format!("Muted on {name} · unmute"),
            Message::MuteOn(session.id),
        ),
        Heard::Deafened => (
            struck(t, &icons::HEADPHONE_OFF_GLYPH, &icons::STRIKE, 16.0),
            format!("Deafened on {name} · undeafen"),
            Message::DeafenOn(session.id),
        ),
        Heard::Silenced => (
            blocked_microphone(t, 16.0),
            format!("Your channel on {name} doesn't let you talk · mute"),
            Message::MuteOn(session.id),
        ),
    };
    place
        .key(format!("rail-mic-{}", session.id.0))
        .role("button")
        .center()
        .label(help.clone())
        .help(help)
        .child(
            glyph
                .opacity(if session.connected { 1.0 } else { 0.45 })
                .a11y_hidden(),
        )
        .focusable(true)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.07))
        .press(t.wash(0.11))
        .on_press(send(press))
}

/// Who else is talking there, in words.
fn talking(session: &ServerSession) -> Option<String> {
    let own = session.own_id();
    let members = session.state.channels.iter().flat_map(|c| &c.members);
    let names: Vec<_> = members
        .filter(|member| Some(member.id) != own && session.talking.contains(&member.id))
        .map(|member| member.name.as_str())
        .collect();
    match names[..] {
        [] => None,
        [one] => Some(format!("{one} is talking")),
        [one, other] => Some(format!("{one} and {other} are talking")),
        _ => Some(format!("{} people are talking", names.len())),
    }
}

/// What the tile says in words, for its tooltip and a screen reader: the server and its key,
/// how things stand there, and what waits for you.
fn about(session: &ServerSession, place: usize, shown: bool) -> String {
    let mut lines = vec![session.title().to_owned()];
    if let Some(own) = session.also_called() {
        lines[0].push_str(&format!(" · {own}"));
    }
    if place < KEYS {
        let key = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };
        lines[0].push_str(&format!(" · {key}{}", place + 1));
    }
    let mut state = Vec::new();
    if session.connected {
        state.push(match heard(session) {
            Some(Heard::Yes) | None => "You're heard here".to_owned(),
            Some(Heard::Muted) => "You're muted here".to_owned(),
            Some(Heard::Deafened) => "You're deafened here".to_owned(),
            Some(Heard::Silenced) => "Your channel doesn't let you talk".to_owned(),
        });
        state.extend(talking(session));
    } else {
        let wait = session.retry_in(Instant::now());
        state.push(if session.reconnecting {
            let cause = session.outage.map(|outage| outage.cause);
            format!(
                "Connection lost\n{}",
                reconnect_detail(cause, wait, "reconnecting…")
            )
        } else {
            super::home::connect_status(session)
        });
    }
    lines.push(state.join(" · "));
    let some = |count: usize, one: &str, many: &str| match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        count => Some(format!("{count} {many}")),
    };
    let mut waiting = Vec::new();
    if session.streaming.sharing.active() {
        let shares = session.streaming.sharing.shares.iter();
        waiting.push(
            match shares.map(|share| share.viewers.len()).sum::<usize>() {
                0 => "You're live here".to_owned(),
                count => format!("You're live here, {count} watching"),
            },
        );
    }
    if !shown {
        waiting.extend(some(
            requests(session),
            "request to watch",
            "requests to watch",
        ));
        waiting.extend(some(session.unseen_pokes as usize, "poke", "pokes"));
        waiting.extend(some(
            session.chat.unread_private() as usize,
            "private message",
            "private messages",
        ));
        waiting.extend(some(
            session.unseen_mentions as usize,
            "mention",
            "mentions",
        ));
    }
    if !waiting.is_empty() {
        lines.push(waiting.join(" · "));
    }
    lines.join("\n")
}

/// How many people wait to be let in to a stream of yours there.
fn requests(session: &ServerSession) -> usize {
    let shares = session.streaming.sharing.shares.iter();
    shares.map(|share| share.requests.len()).sum()
}

/// What waits for you on a server off screen, over its tile's corner. Pokes and requests to
/// watch come before messages: somebody is waiting for an answer.
fn badge(t: &Theme, session: &ServerSession) -> Option<El> {
    let asked = session.unseen_pokes + requests(session) as u32;
    let unread = session.chat.unread_private() + session.unseen_mentions;
    // Held by its right edge, so two digits grow over the tile and not over the sidebar.
    let held = |mark: El| mark.pin(None, Some(-5.0), Some(-6.0), None);
    if asked > 0 {
        let mut mark = row()
            .h(20.0)
            .px(5.0)
            .gap(2.0)
            .center()
            .radius(radius::PILL)
            .fill(t.accent)
            .border(2.0, t.canvas)
            .child(icon(&icons::POKE, 11.0).color(t.on_accent));
        if asked > 1 {
            let count = text(asked.min(99).to_string());
            mark = mark.child(count.font(ty::CAPTION).color(t.on_accent));
        }
        return Some(held(mark).a11y_hidden());
    }
    (unread > 0).then(|| {
        held(
            chat::badge(t, unread, t.private)
                .border(2.0, t.canvas)
                .h(20.0)
                .min_w(20.0)
                .radius(10.0),
        )
        .a11y_hidden()
    })
}

/// One server: its tile, which shows it when pressed, and your microphone there.
fn entry(s: &App, t: &Theme, session: &ServerSession, place: usize) -> El {
    let shown = s.active == Some(session.id);
    let there = session.connected || session.stopping;
    let ring = !shown && !session.deafened && session.others_talking();
    let face = face(s, session.title(), &session.address, TILE, ty::BODY_STRONG)
        .radius(TILE / 2.0)
        .opacity(if there { 1.0 } else { 0.45 })
        .motion(motion::QUICK)
        .outline(2.0, 2.0, t.good.alpha(if ring { 1.0 } else { 0.0 }));
    // The connection, or that you are live there; they hardly ever come together, and the
    // connection says more.
    let corner = if !there {
        // It pulses only during an attempt, so a server away for hours doesn't keep the window
        // drawing.
        Some(if session.retry_in(Instant::now()).is_some() {
            lit_dot(t.fair)
        } else {
            pulse(t.fair)
        })
    } else if session.streaming.sharing.active() && !shown {
        Some(icon(&icons::SCREEN_SHARE, 12.0).color(t.live))
    } else {
        None
    };
    let corner = corner.map(|mark| {
        el().absolute(26.0, 25.0)
            .size(18.0, 18.0)
            .radius(9.0)
            .center()
            .fill(t.canvas)
            .child(mark)
            .a11y_hidden()
    });
    let words = about(session, place, shown);
    let id = session.id;
    let menu = move |s: &mut App, point: PointerPress, _: &mut Tx| {
        s.ui.rail_menu = Some((id, point));
    };
    let tile = row()
        .key(format!("rail-{}", id.0))
        .role("button")
        .size(PLATE[0], PLATE[1] - MARK - 2.0)
        .pt(5.0)
        .justify_center()
        .items_start()
        .radius(radius::CARD)
        .label(words.clone())
        .help(words)
        .a11y_selected(shown)
        .focusable(true)
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .on_press(send(Message::SwitchServer(id)))
        .on_secondary_press(menu)
        .child(
            el().size(TILE, TILE)
                .child(face)
                .children(badge(t, session).filter(|_| !shown))
                .children(corner),
        );
    // The server on screen stands on the tint your own channel has in the tree.
    let plate = col()
        .key(format!("rail-plate-{}", id.0))
        .size(PLATE[0], PLATE[1])
        .radius(radius::CARD)
        .motion(motion::QUICK)
        .child(tile)
        .child(mark(t, session).on_secondary_press(menu));
    row().w_full().center().child(if shown {
        plate.fill(t.accent.alpha(0.11))
    } else {
        plate.hover(t.wash(0.05))
    })
}

/// How many servers have a key of their own to show them.
pub const KEYS: usize = 8;

/// The server on this place of the rail, for Ctrl and its number.
pub fn at(s: &App, place: usize) -> Option<SessionId> {
    let mut servers = s.rail_sessions();
    (stands(s) && place < KEYS)
        .then(|| servers.nth(place).map(|session| session.id))
        .flatten()
}

/// Whether there is something to switch between. A rail a server left by itself stays: nothing
/// that happens elsewhere may move what is on the stage.
pub fn stands(s: &App) -> bool {
    s.rail_sessions().count() > 1 || s.ui.rail_kept
}

/// Right-clicking a server in the rail, or its name in the title bar: where you are on it, how
/// you are heard there, and leaving it.
pub fn menu(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some((id, point)) = s.ui.rail_menu else {
        return;
    };
    let Some(session) = s.rail_sessions().find(|session| session.id == id) else {
        return;
    };
    let pick = |item: MenuItem, message: Message| {
        item.on_select_tx(move |s: &mut App, tx: &mut Tx| {
            s.ui.rail_menu = None;
            dispatch(s, tx, message.clone());
        })
    };
    let mut menu = context_menu("rail-menu", el(), Some(point))
        .min_width(200.0)
        .on_close(|s: &mut App| s.ui.rail_menu = None)
        .group_label(session.title().to_owned());
    // Shows the server and your row in its channels, however many it has and however they are
    // folded. The channel's name may already be the answer.
    let mut find = MenuItem::new("Find Me")
        .key("rail-menu-find")
        .icon(&icons::LOCATE)
        .disabled(session.own_place().is_none());
    if let Some(channel) = &session.state.current {
        find = find.description(channel.title().to_owned());
    }
    menu = menu.item(pick(find, Message::FindMe(id))).separator();
    // With one server the sidebar has all of this.
    if s.rail_sessions().count() > 1 && session.controls_reachable() {
        menu = menu
            .item(pick(
                MenuItem::new("Mute Microphone")
                    .key("rail-menu-mute")
                    .icon(&icons::MIC_OFF)
                    .checked(session.muted),
                Message::MuteOn(id),
            ))
            .item(pick(
                MenuItem::new("Deafen")
                    .key("rail-menu-deafen")
                    .icon(&icons::HEADPHONE_OFF)
                    .checked(session.deafened),
                Message::DeafenOn(id),
            ))
            .item(pick(
                MenuItem::new("Talk Only Here")
                    .key("rail-menu-only")
                    .icon(&icons::MIC),
                Message::TalkOnlyOn(id),
            ));
        if session.streaming.sharing.active() {
            menu = menu.item(pick(
                MenuItem::new("Stop Sharing")
                    .key("rail-menu-stop-sharing")
                    .icon(&icons::SCREEN_SHARE),
                Message::StopSharingOn(id),
            ));
        }
        menu = menu.separator();
    }
    let address = session.address.trim();
    let saved = s.servers.iter();
    let saved = saved.map(|server| server.address.trim());
    if let Some(index) = saved.into_iter().position(|saved| saved == address) {
        menu = menu.item(pick(
            MenuItem::new("Edit Server…")
                .key("rail-menu-edit")
                .icon(&icons::PENCIL),
            Message::EditServer(index),
        ));
    }
    let menu = menu.item(pick(
        MenuItem::new("Disconnect")
            .key("rail-menu-disconnect")
            .icon(&icons::DISCONNECT)
            .danger(true)
            .disabled(session.stopping),
        Message::StopServer(id),
    ));
    let _ = menu.build(k, layer);
}

/// The servers you're connected to, down the left of the window, and the way to one more.
pub fn view(s: &App, t: &Theme, k: &Kit) -> El {
    let mut tiles = col().w_full().pt(4.0).pb(12.0).gap(2.0);
    for (place, session) in s.rail_sessions().enumerate() {
        tiles = tiles.child(entry(s, t, session, place));
    }
    let add = el()
        .key("rail-add")
        .role("button")
        .label("Connect to another server")
        .help("Connect to another server")
        .size(TILE, 32.0)
        .radius(radius::ROW)
        .center()
        .focusable(true)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.07))
        .press(t.wash(0.11))
        .on_press(|s: &mut App| {
            s.ui.servers_menu = match s.ui.servers_menu {
                Some(ServersMenu::Rail) => None,
                _ => Some(ServersMenu::Rail),
            };
        })
        .child(icon(&icons::PLUS, 18.0).color(t.muted).a11y_hidden());
    tiles = tiles.child(
        row().w_full().pt(4.0).center().child(
            Menu::new(SERVERS_RAIL)
                .open(s.ui.servers_menu == Some(ServersMenu::Rail))
                .trigger(add)
                .build_trigger(k),
        ),
    );
    col()
        .key("server-rail")
        .w(RAIL)
        .h_full()
        .child(scroll_page(k, "rail-scroll", tiles))
}

/// A server's round tile at a menu row's size.
pub(super) fn small_tile(s: &App, name: &str, address: &str, size: f32) -> El {
    let font = rune::TextStyle::new((size * 0.44).round(), 650.0);
    face(s, name, address, size, font)
        .radius(size / 2.0)
        .a11y_hidden()
}
