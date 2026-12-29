//! Text chat: the panel over the stage's corner, the button that opens it, what a message shows
//! while it is folded away, and the samples setup and Settings choose a layout from.
//!
//! The panel lies over the stage rather than beside it, so opening it never resizes a stream. It
//! stands at the bottom right, on the window's edge and in the frame's tone, in the window and in
//! full screen alike. On a server with the large chat (`crate::large_chat`) it has the stage's
//! whole place instead ([`page`]) while you watch nothing.
//!
//! One colour per place, everywhere: the channel is the accent, the server `fair`'s amber and
//! a private message `private`'s violet. Pokes are history, not chat: a faded line with a bell.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use rune::{
    Color, Cx, Drag, El, Icon, Link, Phase, ScrollSpec, Span, TextStyle, Transition, Tx, col, el,
    icon, rich, row, text,
};
use rune_kit::{Kit, MenuItem, TextInput};

use super::file_lists::{self, Files, Look};
use super::menus;
use super::rail::person_colour;
use super::theme::{Theme, motion, radius, shadow, size, ty};
use super::widgets::{Variant, button, divider, icon_button, meter};
use super::{ChatToast, dispatch, file_card, icons, notices, send};
use crate::chat::{self, Action, Entry, Filter, Kind, Layout, Scope, TabBar};
use crate::chat_files::{self, Outgoing, Staged};
use crate::chat_preview::{self, Previews, Shared};
use crate::monster::facts::thousands;
use crate::{App, Message};

/// Lines drawn at once. Show Earlier Messages, above the oldest, draws as many again.
pub const SHOWN: usize = 300;

const BADGE: TextStyle = TextStyle::new(10.5, 650.0).features("'tnum' 1");
const TIME: TextStyle = TextStyle::new(11.0, 400.0).features("'tnum' 1");

/// How wide the chat stands over a stage `stage` wide.
fn width(stage: f32) -> f32 {
    (stage * 0.4).clamp(280.0, 360.0).round()
}

/// The least width at which a chip names its kind beside the glyph.
const ROOMY: f32 = 340.0;

/// How wide the stage is, as last laid out.
fn stage_width(s: &App) -> f32 {
    rune::memo::layout_size("main-pane").map_or_else(
        || {
            if super::streams::fullscreen(s) {
                s.window_size.0
            } else {
                s.window_size.0 - s.side_width()
            }
        },
        |[width, _]| width,
    )
}

fn tint(t: &Theme, scope: &Scope) -> Color {
    match scope {
        Scope::Channel | Scope::Past(_) => t.accent,
        // Neutral: amber is the connection's.
        Scope::Server => t.muted,
        Scope::Private(_) => t.private,
    }
}

/// The ink on a filled badge of `color`.
fn on(t: &Theme, color: Color) -> Color {
    if color == t.accent {
        t.on_accent
    } else if t.dark {
        Color::BLACK.alpha(0.85)
    } else {
        Color::WHITE
    }
}

fn avatar(name: &str, size: f32) -> El {
    el().size(size, size)
        .radius(size / 2.0)
        .center()
        .fill(person_colour(name))
        .child(
            text(chat::initial(name))
                .font(TextStyle::new((size * 0.42).round(), 650.0))
                .color(Color::WHITE),
        )
        .a11y_hidden()
}

/// An unread count on a filled pill.
pub fn badge(t: &Theme, count: u32, color: Color) -> El {
    el().min_w(16.0)
        .h(16.0)
        .px(4.5)
        .center()
        .radius(8.0)
        .fill(color)
        .label(format!("{count} unread"))
        .child(
            text(count.min(99).to_string())
                .font(BADGE)
                .color(on(t, color))
                .a11y_hidden(),
        )
}

/// A small tinted tag: where an arriving line went.
fn tag(label: String, glyph: Option<&'static Icon>, color: Color) -> El {
    row()
        .h(18.0)
        .px(7.0)
        .gap(4.0)
        .center()
        .radius(radius::PILL)
        .fill(color.alpha(0.14))
        .children(glyph.map(|glyph| icon(glyph, 11.0).color(color).a11y_hidden()))
        .child(
            text(label)
                .font(ty::SMALL_STRONG)
                .color(color)
                .truncate_fade(),
        )
}

/// What the channel is called in a tab or the message box.
fn channel_label(name: &str) -> String {
    if name.is_empty() {
        "#Channel".to_owned()
    } else {
        format!("#{name}")
    }
}

/// A line's text, with its web addresses as links that open in the browser, and `me`, the
/// places that name you, in strong `accent`. An address is underlined while the pointer is on it,
/// which is the one `pointed` at.
fn body(t: &Theme, id: u64, content: &str, color: Color, me: &str, pointed: Option<&str>) -> El {
    let found = chat::links(content);
    let named: Vec<Span> = if me.is_empty() {
        Vec::new()
    } else {
        // A name inside an address is part of the address.
        chat::mentions(content, me)
            .into_iter()
            .filter(|name| {
                !found
                    .iter()
                    .any(|link| name.start < link.end && link.start < name.end)
            })
            .map(|range| {
                Span::new(range.start, range.end)
                    .color(t.accent)
                    .weight(650.0)
            })
            .collect()
    };
    let ink = |address: &str| {
        let under = if pointed == Some(address) { 0.8 } else { 0.0 };
        t.accent.alpha(under)
    };
    linked_with(t, content.to_owned(), found, named, ink)
        .on_link_hover(move |s: &mut App, address, _, _| {
            s.ui.chat_link = address.map(|address| (id, address.to_owned()));
        })
        .font(ty::CHAT)
        .color(color)
        .wrap()
        .wrap_anywhere()
        .w_full()
        .selectable(true)
}

/// `content` with the web addresses at `found` drawn as links that open in the browser: in
/// `accent`, underlined. `spans` style the rest.
pub(super) fn linked(t: &Theme, content: String, found: Vec<Range<usize>>, spans: Vec<Span>) -> El {
    linked_with(t, content, found, spans, |_| t.accent.alpha(0.45))
}

/// The same, with the line under each address in the ink `under` gives it.
fn linked_with(
    t: &Theme,
    content: String,
    found: Vec<Range<usize>>,
    mut spans: Vec<Span>,
    under: impl Fn(&str) -> Color,
) -> El {
    spans.extend(found.iter().map(|range| {
        Span::new(range.start, range.end)
            .color(t.accent)
            .underline(under(&chat::address(&content[range.clone()])))
    }));
    spans.sort_by_key(|span| span.start);
    let links: Vec<Link> = found
        .into_iter()
        .map(|range| {
            let address = chat::address(&content[range.clone()]);
            Link::new(range, address)
        })
        .collect();
    let mut words = rich(content, spans);
    if links.is_empty() {
        return words;
    }
    for link in links {
        words = words.link(link);
    }
    words.on_link(super::open_link)
}

fn time(t: &Theme, entry: &Entry) -> El {
    text(entry.time.clone()).font(TIME).color(t.faint)
}

/// What can be done with the person at the other end of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// They can be written to.
    Write,
    /// They have left, but what you said to each other can be read.
    Read,
}

impl Reach {
    /// With whoever's private conversation is filed under `key`; None with someone who has left
    /// and has no conversation to open.
    fn of(s: &App, key: &str) -> Option<Self> {
        if !s.live() {
            None
        } else if s.private_target(key).is_some() {
            Some(Self::Write)
        } else {
            s.server().chat.peer(key).map(|_| Self::Read)
        }
    }

    /// The same for a line, and for one that wasn't sent whether it can be sent now. The lines
    /// of a history are said by the same few people, so each is looked up once, in `known`.
    fn on_line<'a>(
        s: &App,
        known: &mut HashMap<&'a str, Option<Self>>,
        entry: &'a Entry,
    ) -> Option<Self> {
        let key = match (&entry.scope, entry.kind) {
            (Scope::Private(key), _) => key,
            (_, Kind::Unsent) => {
                let place = s.server().chat.conversation(entry);
                return s.chat_target(&place).map(|_| Self::Write);
            }
            _ => entry.other()?,
        };
        *known.entry(key).or_insert_with(|| Self::of(s, key))
    }

    fn help(self, name: &str) -> String {
        match self {
            Self::Write => format!("Message {name}"),
            Self::Read => format!("Open the chat with {name}"),
        }
    }
}

/// The ink of the heading over what was said where `entry` was, and of the line beside it. Only
/// the channel you are in has the channel's `accent`, so it is found at a glance.
fn place_ink(t: &Theme, lines: &Lines, entry: &Entry) -> Color {
    match entry.scope {
        Scope::Channel if entry.room != lines.here => t.muted,
        Scope::Past(_) => t.muted,
        _ => tint(t, &entry.scope),
    }
}

/// Heads the lines said in one place, where conversations are mixed. Pressing it opens that
/// conversation: in Tabs its own tab, in One Feed by pointing the message box there.
fn place_heading(t: &Theme, lines: &Lines, entry: &Entry, reach: Option<Reach>) -> El {
    let ink = place_ink(t, lines, entry);
    let (label, glyph) = match &entry.scope {
        Scope::Channel | Scope::Past(_) if entry.place.is_empty() => {
            ("Channel".to_owned(), &icons::HASH)
        }
        Scope::Channel | Scope::Past(_) => (entry.place.clone(), &icons::HASH),
        Scope::Server => ("Server".to_owned(), &icons::GLOBE),
        Scope::Private(_) => (format!("Private with {}", entry.place), &icons::USER),
    };
    let target = if entry.scope == Scope::Channel && entry.room != lines.here {
        Scope::Past(entry.room)
    } else {
        entry.scope.clone()
    };
    let help = match &entry.scope {
        Scope::Channel | Scope::Past(_) => format!("Open {}", channel_label(&entry.place)),
        Scope::Server if lines.tabs => "Open the server's messages".to_owned(),
        Scope::Server => "Message the whole server".to_owned(),
        Scope::Private(_) if lines.tabs => Reach::Read.help(&entry.place),
        Scope::Private(_) => reach.unwrap_or(Reach::Read).help(&entry.place),
    };
    let heading = row()
        .key(format!("chat-place-{}", entry.id))
        .role("button")
        .label(help.clone())
        .help(help)
        .shrink()
        .min_w(0.0)
        .h(20.0)
        .gap(5.0)
        .center_y()
        .cursor(rune::Cursor::Pointer)
        .on_press(send(Message::Chat(Action::Target(target))))
        .child(icon(glyph, 12.0).color(ink).a11y_hidden())
        .child(
            text(label)
                .font(ty::CHAT_PLACE)
                .color(ink)
                .truncate_fade()
                .min_w(0.0),
        );
    let line = row().w_full().mt(PLACE_GAP);
    let line = if lines.large { line.px(LINE_PAD) } else { line };
    line.child(heading)
}

/// Whether both were said in the same place.
fn same_place(one: &Entry, other: &Entry) -> bool {
    one.scope == other.scope && one.room == other.room
}

/// Puts a history's lines under the places they were said in: a heading where the place changes
/// and a thin line down the side of all that was said there. With nothing said outside your
/// channel there is nothing to tell apart, and the lines stand as they are.
struct Places<'a> {
    on: bool,
    /// The line whose heading the next one may stand under.
    under: Option<&'a Entry>,
}

impl<'a> Places<'a> {
    fn of(lines: &Lines, shown: &[&Entry]) -> Self {
        let elsewhere = |entry: &&Entry| {
            entry.kind != Kind::Poke && !(entry.scope == Scope::Channel && entry.room == lines.here)
        };
        Self {
            on: lines.tagged && shown.iter().any(elsewhere),
            under: None,
        }
    }

    fn add(
        &mut self,
        t: &Theme,
        lines: &Lines,
        entry: &'a Entry,
        reach: Option<Reach>,
        line: El,
        out: &mut Vec<El>,
    ) {
        if !self.on {
            out.push(line);
            return;
        }
        // A poke is history rather than talk: it stands wherever the talk was, but never in a
        // private conversation with somebody else.
        let private = |under: &Entry| under.scope.is_private() && under.scope != entry.scope;
        if entry.kind == Kind::Poke && self.under.is_some_and(private) {
            self.under = None;
        }
        let starts =
            entry.kind != Kind::Poke && !self.under.is_some_and(|under| same_place(under, entry));
        if starts {
            out.push(place_heading(t, lines, entry, reach));
            self.under = Some(entry);
        }
        let line = if starts { line.mt(FIRST_GAP) } else { line };
        // In the panel only tinted lines have that room of their own; here all do, so their
        // words stand on one edge.
        let line = line.px(LINE_PAD);
        let rail = self.under.map(|under| {
            let ink = place_ink(t, lines, under);
            let ink = if ink == t.muted {
                t.wash(0.14)
            } else {
                ink.alpha(0.45)
            };
            el().absolute(if lines.large { LINE_PAD + RAIL } else { RAIL }, 0.0)
                .w(2.0)
                .h_full()
                .fill(ink)
                .a11y_hidden()
        });
        out.push(
            col()
                .key(format!("chat-under-{}", entry.id))
                .w_full()
                .pl(if lines.large {
                    LINE_PAD + INDENT
                } else {
                    INDENT
                })
                .children(rail)
                .child(line),
        );
    }
}

/// `name` as a control that opens the private chat with whoever is at the other end of the line,
/// whoever goes by that name now. Plain words where there is nobody to open it with.
fn person(name: El, entry: &Entry, reach: Option<Reach>) -> El {
    let Some(reach) = reach.filter(|_| entry.other().is_some()) else {
        return name;
    };
    let help = reach.help(entry.other_name());
    name.key(format!("chat-{}-from", entry.id))
        .role("button")
        .label(help.clone())
        .help(help)
        .cursor(rune::Cursor::Pointer)
        .on_press(send(Message::Chat(Action::MessageFrom(entry.id))))
}

/// Opens a line's menu (`line_menu`) where it is right-clicked.
fn with_menu(line: El, id: u64) -> El {
    line.on_secondary_press(move |s: &mut App, point: rune::PointerPress, _: &mut Tx| {
        s.ui.chat_line_menu = Some((id, point));
    })
}

/// A poke, kept as history: a bell where the avatar would be, faint text, the note in italics
/// with its web addresses as links, as a line's are.
fn poke_line(t: &Theme, entry: &Entry, reach: Option<Reach>, large: bool) -> El {
    let words = |words: &str| text(words.to_owned()).font(ty::SMALL).color(t.faint);
    let other = text(entry.other_name().to_owned())
        .font(ty::SMALL_STRONG)
        .color(t.muted)
        .truncate_fade()
        .min_w(0.0);
    let other = person(other, entry, reach);
    let mut head = row().w_full().gap(3.0).center_y();
    head = if entry.own {
        head.child(words("You poked")).child(other)
    } else {
        head.child(other).child(words("poked you"))
    };
    head = if large {
        head.gap(6.0).child(time(t, entry))
    } else {
        head.child(el().grow(1.0)).child(time(t, entry))
    };
    let mut lines = col().grow(1.0).min_w(0.0).gap(1.0).child(head);
    if !entry.text.is_empty() {
        let note = format!("“{}”", entry.text);
        let open = "“".len();
        let found = chat::links(&entry.text)
            .into_iter()
            .map(|range| range.start + open..range.end + open)
            .collect();
        let whole = Span::new(0, note.len()).italic();
        lines = lines.child(
            linked(t, note, found, vec![whole])
                .font(ty::SMALL)
                .color(t.muted)
                .wrap()
                .wrap_anywhere()
                .w_full()
                .selectable(true),
        );
    }
    let bell = el()
        .w(14.0)
        .h(16.0)
        .center()
        .child(icon(&icons::BELL_RING, 12.0).color(t.faint))
        .a11y_hidden();
    let line = with_menu(row(), entry.id)
        .key(format!("chat-{}", entry.id))
        .role("listitem")
        .w_full()
        .items_start()
        .opacity(0.85);
    let line = if large { line.px(LINE_PAD) } else { line };
    line.gap(6.0).child(bell).child(lines)
}

/// The line between two days of a conversation: Today, Yesterday, or the date.
fn day_line(t: &Theme, day: chrono::NaiveDate, today: chrono::NaiveDate) -> El {
    use chrono::Datelike;
    let label = match (today - day).num_days() {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ if day.year() == today.year() => day.format("%a, %-d %b").to_string(),
        _ => day.format("%-d %b %Y").to_string(),
    };
    let rule = || el().grow(1.0).h(1.0).fill(t.hairline).a11y_hidden();
    row()
        .key(format!("chat-day-{day}"))
        .role("separator")
        .label(label.clone())
        .w_full()
        .mt(LINE_GAP)
        .gap(8.0)
        .center_y()
        .child(rule())
        .child(text(label).font(ty::CAPTION).color(t.faint).a11y_hidden())
        .child(rule())
}

/// Whether `entry` carries on what the line before it said: the same person, to the same place,
/// within a few minutes. It then needs no name of its own.
fn carries_on(before: Option<&Entry>, entry: &Entry) -> bool {
    before.is_some_and(|before| {
        entry.kind == Kind::Message
            && before.kind == Kind::Message
            && before.own == entry.own
            && before.from == entry.from
            && before.who == entry.who
            && before.scope == entry.scope
            && before.room == entry.room
            && before.day == entry.day
            && minutes(&entry.time)
                .zip(minutes(&before.time))
                .is_some_and(|(now, then)| now - then < 5)
    })
}

/// A line's time, as the minutes since midnight.
fn minutes(time: &str) -> Option<i32> {
    let (hours, minutes) = time.split_once(':')?;
    Some(hours.parse::<i32>().ok()? * 60 + minutes.parse::<i32>().ok()?)
}

/// The space over a line: between two people's, and between lines of one.
const LINE_GAP: f32 = 10.0;
const MORE_GAP: f32 = 2.0;
/// The space over a place's heading, and between it and the first line under it.
const PLACE_GAP: f32 = 14.0;
const FIRST_GAP: f32 = 2.0;
/// Under a heading, where the line down the side stands (below the middle of the heading's
/// glyph) and how far in the ground of what was said starts.
const RAIL: f32 = 5.0;
const INDENT: f32 = 10.0;
/// What a line of the large chat has over and under it, tinted or not.
const LARGE_PY: f32 = 1.5;

/// How far the ground of a line that has one reaches past its words.
const LINE_PAD: f32 = 8.0;
/// The widest a paragraph gets in the large chat, and a file's or an opened can's card.
const WORDS: f32 = 880.0;
const CARD: f32 = 420.0;

/// What the lines of one history share.
struct Lines<'a> {
    /// They are the large chat's: a line's time follows the name, as its end is far away.
    large: bool,
    /// Conversations are mixed: the lines stand under the places they were said in (`Places`).
    tagged: bool,
    /// The layout is Tabs, where a heading opens the conversation's own tab.
    tabs: bool,
    /// The channel you are in.
    here: u64,
    /// Your name, to mark where a line names you.
    me: &'a str,
    /// A file's line draws as its card with these; samples, without them, draw it as text.
    previews: Option<&'a Previews>,
    /// Somebody's opened card draws as one, with the Monster page on, and else as its words.
    cards: bool,
    /// The web address under the pointer, and the line it is in.
    pointed: Option<&'a (u64, String)>,
    /// A search found them, and each offers to show it where it was said.
    found: bool,
}

/// One line of the history: who and when, and under it what they said. There are no portraits:
/// the names are what tells people apart here, and the width goes to the words. One that goes
/// `on` from the line above leaves out who said it.
fn line(
    t: &Theme,
    k: &Kit,
    lines: &Lines,
    entry: &Entry,
    on: bool,
    standing: Option<crate::contacts::Standing>,
    reach: Option<Reach>,
) -> El {
    let show = lines.found.then(|| {
        inline_button(
            t,
            &format!("chat-{}-show", entry.id),
            "Show",
            "Show it in the conversation",
            Message::Chat(Action::Show(entry.id)),
        )
    });
    if entry.kind == Kind::Poke {
        return poke_line(t, entry, reach, lines.large)
            .children(show)
            .mt(LINE_GAP);
    }
    let unsent = entry.kind == Kind::Unsent;
    // Your own lines are told apart quietly: the name in `muted`, then "you".
    let name = text(entry.from.clone())
        .font(ty::CHAT_STRONG)
        .color(if entry.own {
            t.muted
        } else {
            t.name_ink(standing, t.text)
        })
        .truncate_fade()
        .min_w(0.0);
    let who = row()
        .gap(6.0)
        .center_y()
        .child(person(name, entry, reach))
        .children(
            (entry.own && !lines.large).then(|| text("you").font(ty::CAPTION).color(t.faint)),
        );
    let label = if unsent {
        format!("{}, {}, not sent: {}", entry.from, entry.time, entry.text)
    } else {
        format!("{}, {}: {}", entry.from, entry.time, entry.text)
    };
    // A card has as much width as it needs, however wide the line is.
    let as_card = |card: El| {
        if lines.large {
            el().w_full().max_w(CARD).child(card)
        } else {
            card
        }
    };
    let said = match (
        crate::monster::Unboxed::parse(&entry.text).filter(|_| lines.cards),
        lines.previews.zip(Shared::parse(&entry.text)),
    ) {
        (Some(unboxed), _) => as_card(super::monster::unboxed_card(t, &unboxed)),
        (None, Some((previews, shared))) => as_card(file_card::card(t, k, previews, &shared)),
        (None, None) => {
            let ink = if unsent { t.muted } else { t.said() };
            let me = if entry.mention { lines.me } else { "" };
            let pointed = lines
                .pointed
                .filter(|(id, _)| *id == entry.id)
                .map(|(_, address)| address.as_str());
            let words = body(t, entry.id, &entry.text, ink, me, pointed);
            if lines.large {
                words.max_w(WORDS)
            } else {
                words
            }
        }
    };
    let unsent = unsent.then(|| not_sent(t, entry.id, reach == Some(Reach::Write)));
    let meta = who.w_full();
    let meta = if lines.large {
        meta.child(time(t, entry))
    } else {
        meta.child(el().grow(1.0)).child(time(t, entry))
    };
    let line = with_menu(col(), entry.id)
        .mt(match (lines.large, on) {
            (true, true) => 0.0,
            (true, false) => LINE_GAP - 2.0 * LARGE_PY,
            (false, true) => MORE_GAP,
            (false, false) => LINE_GAP,
        })
        .gap(1.0)
        .children((!on).then(|| meta.children(show)))
        .child(said)
        .children(unsent);
    let mut line = line
        .key(format!("chat-{}", entry.id))
        .role("listitem")
        .label(label)
        .w_full();
    // In the feed a private line sits on a tint, so it can't pass for channel talk. A line
    // that names you sits on the accent's, in either layout.
    let card = if lines.tagged && entry.scope.is_private() {
        Some(t.private.alpha(if t.dark { 0.10 } else { 0.07 }))
    } else if entry.mention {
        Some(t.accent.alpha(if t.dark { 0.12 } else { 0.09 }))
    } else {
        None
    };
    if lines.large {
        // Tinted or not they have that room, so the words of all stand on one edge.
        line = line.px(LINE_PAD).py(LARGE_PY);
    } else if card.is_some() {
        line = line.px(LINE_PAD).py(5.0);
    }
    if let Some(fill) = card {
        line = line.radius(radius::ROW).fill(fill);
    }
    line
}

/// Under a line the server turned away: that nobody got it, and while it can go now, the way to
/// send it again.
fn not_sent(t: &Theme, id: u64, again: bool) -> El {
    row()
        .w_full()
        .pt(2.0)
        .gap(8.0)
        .center_y()
        .child(text("Not sent").font(ty::SMALL_STRONG).color(t.fair))
        .children(again.then(|| {
            inline_button(
                t,
                &format!("chat-{id}-retry"),
                "Try Again",
                "Send this message again",
                Message::Chat(Action::Retry(id)),
            )
        }))
}

/// Right-clicking a line: write to whoever it is from, poke them back where it is a poke, copy
/// its text or its link, and for one that wasn't sent, send it again or take it out.
fn line_menu(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let Some((id, point)) = s.ui.chat_line_menu else {
        return;
    };
    let Some(entry) = s.server().chat.entries().find(|entry| entry.id == id) else {
        return;
    };
    let unsent = entry.kind == Kind::Unsent;
    let reach = Reach::on_line(s, &mut HashMap::new(), entry);
    let item = |key: &str, label: String, of: &'static Icon, message: Message| {
        MenuItem::new(label)
            .key(format!("chat-line-{key}"))
            .lead(menus::glyph(t, of))
            .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                s.ui.chat_line_menu = None;
                dispatch(s, tx, message.clone());
            })
    };
    let copy = |label: &str, of: &'static Icon, value: String| {
        MenuItem::new(label.to_owned())
            .lead(menus::glyph(t, of))
            .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                s.ui.chat_line_menu = None;
                tx.copy(value.clone());
            })
    };
    let mut items = Vec::new();
    if unsent && reach == Some(Reach::Write) {
        let again = Message::Chat(Action::Retry(id));
        items.push(item(
            "retry",
            "Try Again".to_owned(),
            &icons::ROTATE_CW,
            again,
        ));
    }
    if let Some((reach, key)) = reach.zip(entry.other()) {
        let name = entry.other_name();
        let label = match reach {
            Reach::Write => format!("Message {name}"),
            Reach::Read => format!("Open Chat With {name}"),
        };
        let open = Message::Chat(Action::MessageFrom(id));
        items.push(item("message", label, &icons::MESSAGE, open));
        if entry.kind == Kind::Poke
            && let Some(member) = s.chat_member(key)
        {
            let label = if entry.own {
                "Poke Again…"
            } else {
                "Poke Back…"
            };
            let denied = member.can_poke == Some(false);
            let poke = Message::OpenPoke(member.id);
            let poke = item("poke", label.to_owned(), &icons::POKE, poke).disabled(denied);
            items.push(if denied {
                poke.description(super::members::DENIED)
            } else {
                poke
            });
        }
    }
    if !entry.text.is_empty() {
        items.push(copy("Copy Text", &icons::COPY, entry.text.clone()));
    }
    if let Some(link) = chat::links(&entry.text).into_iter().next() {
        let link = chat::address(&entry.text[link]);
        items.push(copy("Copy Link", &icons::LINK, link));
    }
    if unsent {
        let out = Message::Chat(Action::Discard(id));
        items.push(item("discard", "Remove".to_owned(), &icons::X, out));
    }
    if items.is_empty() {
        return;
    }
    let menu = menus::at_pointer(s, "chat-line-menu", point, layer)
        .min_width(180.0)
        .on_close(|s: &mut App| s.ui.chat_line_menu = None);
    let menu = items.into_iter().fold(menu, |menu, item| menu.item(item));
    let _ = menu.build(&menus::kit(t, k), layer);
}

/// The lists that open under a pointer: the channel group, the people group, and the message
/// box's choice of where to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    Channels = 0,
    People = 1,
    SendTo = 2,
}

impl List {
    const ALL: [Self; 3] = [Self::Channels, Self::People, Self::SendTo];

    fn key(self) -> &'static str {
        match self {
            Self::Channels => "chat-group-channels",
            Self::People => "chat-group-people",
            Self::SendTo => "chat-to",
        }
    }
}

/// What the chat's top bar and message box show, for the real chat and the samples alike.
struct Head<'a> {
    channel: &'a str,
    target: &'a Scope,
    filter: &'a Filter,
    /// Tabs is on its All tab.
    everything: bool,
    /// Lines are tagged and the message box chooses where it sends: One Feed, or Tabs' All tab.
    feed: bool,
    /// Each private conversation: its key, the person's name, and what's unread.
    peers: Vec<(&'a str, &'a str, u32)>,
    /// Channels you have left that still have lines: number, name, and what's unread there
    /// (said before you left, while you were looking elsewhere).
    past: Vec<(u64, &'a str, u32)>,
    unread_channel: u32,
    unread_server: u32,
    /// Someone wrote to the whole server, beyond its own words when you connected.
    server_talk: bool,
    /// Conversations with unsent text put aside, whose tabs and rows say so.
    drafts: Vec<&'a Scope>,
    tab_bar: TabBar,
    /// The panel is wide enough for a kind's name beside its glyph.
    roomy: bool,
    /// It is the large chat's: every tab has its words, and is as wide as those are.
    large: bool,
    /// Who of `peers` isn't on the server now, by key.
    offline: Vec<&'a str>,
    /// Where the side-by-side tabs lie; none in an inert sample.
    strip: Option<&'a crate::ui::ChatStrip>,
}

impl<'a> Head<'a> {
    fn of(s: &'a App) -> Self {
        let session = s.server();
        let chat = &session.chat;
        Self {
            channel: session
                .state
                .current
                .as_ref()
                .map_or("", crate::client::Channel::title),
            target: &chat.target,
            filter: &chat.filter,
            everything: chat.everything && s.chat_options.layout == Layout::Tabs,
            feed: chat.tagged(s.chat_options.layout),
            peers: chat
                .peers
                .iter()
                .map(|peer| {
                    (
                        peer.key.as_str(),
                        peer.name.as_str(),
                        chat.unread(&Scope::Private(peer.key.clone())),
                    )
                })
                .collect(),
            past: chat
                .past()
                .map(|room| {
                    (
                        room.id,
                        room.name.as_str(),
                        chat.unread(&Scope::Past(room.id)),
                    )
                })
                .collect(),
            unread_channel: chat.unread(&Scope::Channel),
            unread_server: chat.unread(&Scope::Server),
            server_talk: chat.server_talk(),
            drafts: chat.parked().collect(),
            tab_bar: s.chat_options.tab_bar,
            roomy: s.chat_fills() || width(stage_width(s)) >= ROOMY,
            large: s.chat_fills(),
            offline: chat
                .peers
                .iter()
                .map(|peer| peer.key.as_str())
                .filter(|key| s.private_target(key).is_none())
                .collect(),
            strip: Some(&s.ui.chat_strip),
        }
    }

    fn unread_private(&self) -> u32 {
        self.peers.iter().map(|(_, _, unread)| unread).sum()
    }

    fn peer_name(&self, key: &str) -> &'a str {
        self.peers
            .iter()
            .find(|(other, _, _)| *other == key)
            .map_or("", |(_, name, _)| *name)
    }

    fn past_name(&self, id: u64) -> &'a str {
        self.past
            .iter()
            .find(|(other, ..)| *other == id)
            .map_or("", |(_, name, _)| *name)
    }

    /// What's unread in every channel: the one you are in and those you have left.
    fn unread_channels(&self) -> u32 {
        self.unread_channel + self.past.iter().map(|(.., unread)| unread).sum::<u32>()
    }

    /// What's unread in one conversation.
    fn unread(&self, scope: &Scope) -> u32 {
        match scope {
            Scope::Channel => self.unread_channel,
            Scope::Server => self.unread_server,
            Scope::Private(key) => (self.peers.iter())
                .find(|(other, ..)| other == key)
                .map_or(0, |(.., unread)| *unread),
            Scope::Past(id) => (self.past.iter())
                .find(|(other, ..)| other == id)
                .map_or(0, |(.., unread)| *unread),
        }
    }

    /// Of the `all` unread lines of one kind, those One Feed doesn't have in view: narrowed to
    /// one conversation, what waits in the others still shows on the kind's chip.
    fn out_of_view(&self, kind: &Filter, all: u32) -> u32 {
        match self.filter {
            filter if filter == kind => 0,
            Filter::Only(one) if kind.shows(one) => all.saturating_sub(self.unread(one)),
            _ => all,
        }
    }

    /// Whether a conversation's tab is the open one.
    fn on(&self, scope: &Scope) -> bool {
        !self.everything && self.target == scope
    }

    /// What pointing the message box somewhere asks for: on Tabs' All tab that leaves the view
    /// alone, elsewhere it opens the conversation.
    fn aim(&self, scope: Scope) -> Action {
        if self.everything {
            Action::SendTo(scope)
        } else {
            Action::Target(scope)
        }
    }

    fn channel_name(&self) -> &'a str {
        if self.channel.is_empty() {
            "Channel"
        } else {
            self.channel
        }
    }
}

/// The bar while searching: the field takes the tabs' place, since it looks through all of them.
fn search_bar(s: &App, t: &Theme, k: &Kit) -> El {
    let input = TextInput::new(&s.ui.chat_search)
        .placeholder("Search messages")
        .label("Search messages")
        .leading_icon(&icons::SEARCH)
        .width(None)
        .height(size::CONTROL)
        .on_edit(|s: &mut App| &mut s.ui.chat_search)
        .on_change(|s: &mut App, tx: &mut Tx| {
            let query = s.ui.chat_search.text.clone();
            dispatch(s, tx, Message::Chat(Action::Query(query)));
        })
        // Otherwise the first Escape would only take the keyboard from the field.
        .on_key(|s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
            let leave = key.key == rune::Key::Escape;
            if leave {
                dispatch(s, tx, Message::Chat(Action::Search(false)));
            }
            leave
        })
        // The X clears what's typed first; with nothing typed it closes the search.
        .trailing(if s.server().chat.query.is_empty() {
            icon_button(
                t,
                "chat-search-close",
                &icons::X,
                "Close search · Esc",
                Variant::Ghost,
                Some(Message::Chat(Action::Search(false))),
            )
        } else {
            icon_button(
                t,
                "chat-search-close",
                &icons::X,
                "Clear the search",
                Variant::Ghost,
                Some(Message::Chat(Action::Query(String::new()))),
            )
        })
        .build(k);
    row()
        .key("chat-search-bar")
        .w_full()
        .h(BAR)
        .px(size::EDGE)
        .center_y()
        .child(el().grow(1.0).min_w(0.0).child(input))
}

/// Above the oldest line drawn, while there are older ones: draws those too, and holds the
/// lines in view where they are.
fn earlier_button(t: &Theme, oldest: u64) -> El {
    row().w_full().justify_center().child(
        inline_button(
            t,
            "chat-earlier",
            "Show Earlier Messages",
            "Show older lines above these",
            Message::Chat(Action::Earlier),
        )
        .on_press(move |s: &mut App, tx: &mut Tx| {
            tx.keep_on_screen(format!("chat-{oldest}"));
            dispatch(s, tx, Message::Chat(Action::Earlier));
        }),
    )
}

/// The bar both layouts share, which scrolls sideways.
fn bar(strip: El) -> El {
    bar_with(scrolling(strip), None)
}

/// The bar's height, and a tab's in it.
const BAR: f32 = 34.0;
const TAB_HEIGHT: f32 = 26.0;

/// The key of the bar's sideways viewport.
const STRIP: &str = "chat-bar-strip";

/// Brings the open tab into view in the bar.
pub(super) fn show_open_tab(s: &App, tx: &mut Tx) {
    let chat = &s.server().chat;
    let tab = if chat.everything {
        "chat-tab-all".to_owned()
    } else {
        tab_key(&chat.target)
    };
    tx.scroll_into_view_in(STRIP, tab);
}

/// `strip` in a viewport that scrolls sideways.
fn scrolling(strip: El) -> El {
    el().key(STRIP)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .scroll_x()
        .scroll_edge_fade(12.0)
        .child(strip)
}

/// The bar around a prepared strip, with an optional mark at its end.
fn bar_with(strip: El, mark: Option<El>) -> El {
    row()
        .key("chat-bar")
        .w_full()
        .h(BAR)
        .px(5.0)
        .gap(4.0)
        .center_y()
        .child(strip)
        .children(mark)
}

/// Side by side: the plain wheel scrolls the tabs too, and a mark at the end counts what's
/// unread in tabs out of sight; pressing it brings the first of them into view.
fn side_by_side(t: &Theme, head: &Head, strip: El, tabs: &[(String, u32, bool)]) -> El {
    let Some(place) = head.strip else {
        return bar(strip);
    };
    // A badge on a tab, or on the mark at the end, takes room the open tab may have been in.
    let resized = |s: &mut App, tx: &mut Tx, before: f32, now: f32| {
        if s.ui.chat_strip.follows && before != now {
            show_open_tab(s, tx);
        }
    };
    let strip = strip.on_layout_tx(move |s: &mut App, rect, tx: &mut Tx| {
        let before = std::mem::replace(&mut s.ui.chat_strip.content, rect);
        resized(s, tx, before[2], rect[2]);
    });
    let viewport = scrolling(strip)
        .on_layout_tx(move |s: &mut App, rect, tx: &mut Tx| {
            let before = std::mem::replace(&mut s.ui.chat_strip.bar, rect);
            resized(s, tx, before[2], rect[2]);
        })
        .on_wheel(|s: &mut App, wheel: rune::WheelEvent, tx: &mut Tx| {
            s.ui.chat_strip.follows = false;
            if wheel.dx != 0.0 || wheel.dy == 0.0 || wheel.mods.shift {
                return false;
            }
            let (offset, max) = s.ui.chat_strip.offset();
            if max <= 0.0 {
                return false;
            }
            tx.scroll_to_x(STRIP, (offset - wheel.dy).clamp(0.0, max));
            true
        });
    let hidden: Vec<&(String, u32, bool)> =
        tabs.iter().filter(|(key, ..)| place.hides(key)).collect();
    let mark = (!hidden.is_empty()).then(|| {
        let unread: u32 = hidden.iter().map(|(_, count, _)| count).sum();
        let first = hidden
            .iter()
            .find(|(_, count, _)| *count > 0)
            .or(hidden.last())
            .map(|(key, ..)| key.clone())
            .unwrap_or_default();
        let help = match unread {
            0 => "More conversations".to_owned(),
            1 => "More conversations · 1 unread".to_owned(),
            n => format!("More conversations · {n} unread"),
        };
        let mut mark = row()
            .key("chat-bar-more")
            .role("button")
            .label(help.clone())
            .help(help)
            .h(24.0)
            .px(4.0)
            .gap(3.0)
            .center_y()
            .radius(radius::CONTROL)
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.06))
            .press(t.wash(0.10))
            .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                s.ui.chat_strip.follows = false;
                tx.scroll_into_view(first.clone());
            })
            .child(
                icon(&icons::CHEVRON_RIGHT, 12.0)
                    .color(t.muted)
                    .a11y_hidden(),
            );
        if unread > 0 {
            let color = if hidden
                .iter()
                .any(|(_, count, private)| *count > 0 && *private)
            {
                t.private
            } else {
                t.accent
            };
            mark = mark.child(badge(t, unread, color));
        }
        mark
    });
    bar_with(viewport, mark)
}

/// A tab that reports where it lies, so the bar knows when it is out of sight.
fn watched(head: &Head, tab: El, key: String) -> El {
    if head.strip.is_none() {
        return tab;
    }
    tab.on_layout(move |s: &mut App, rect| {
        s.ui.chat_strip.tabs.insert(key.clone(), rect);
    })
}

/// The key of a conversation's tab in the side-by-side bar.
pub fn tab_key(scope: &Scope) -> String {
    match scope {
        Scope::Channel => "chat-tab-channel".to_owned(),
        Scope::Server => "chat-tab-server".to_owned(),
        Scope::Private(key) => format!("chat-tab-{key}"),
        Scope::Past(id) => format!("chat-tab-past-{id}"),
    }
}

/// What closes a conversation: one with a person, or a channel you have left. The channel you
/// are in and the server are always there.
fn closing(scope: &Scope) -> Option<Action> {
    match scope {
        Scope::Private(key) => Some(Action::ClosePeer(key.clone())),
        Scope::Past(id) => Some(Action::ClosePast(*id)),
        Scope::Channel | Scope::Server => None,
    }
}

/// `tab`, whose conversation a middle click closes, as it closes a browser's.
fn middle_closes(tab: El, close: Option<Action>) -> El {
    match close {
        Some(close) => tab.on_middle_press(send(Message::Chat(close))),
        None => tab,
    }
}

/// The X that closes a conversation, on its open tab or its row of a list.
fn close_mark(t: &Theme, key: &str, side: f32, close: Action) -> El {
    el().key(format!("{key}-close"))
        .role("button")
        .label("Close this conversation")
        .help("Close this conversation")
        .size(side, side)
        .center()
        .radius(4.0)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.10))
        .child(icon(&icons::X, 11.0).color(t.muted).a11y_hidden())
        .on_press(send(Message::Chat(close)))
}

/// One tab. The open one is underlined in its place's colour; a private one or a left channel's
/// can be closed. A left channel's is fainter: it is there to read.
fn tab(t: &Theme, head: &Head, lead: El, label: &str, scope: Scope, unread: u32) -> El {
    let selected = head.on(&scope);
    // Unsent text put aside there: a pencil, so it isn't forgotten.
    let draft = !selected && head.drafts.contains(&&scope);
    let color = tint(t, &scope);
    let key = tab_key(&scope);
    // The panel is narrow, and the server's globe says enough. Open or not it stays the glyph
    // alone, so opening a tab moves none of the others.
    let bare = scope == Scope::Server && !head.large;
    let close = closing(&scope);
    let rest = if matches!(scope, Scope::Past(_)) {
        t.faint
    } else {
        t.muted
    };
    let mut tab = row()
        .key(key.clone())
        .role("tab")
        .label(if draft {
            format!("{label}, unsent text")
        } else {
            label.to_owned()
        })
        .checked(selected)
        .h(TAB_HEIGHT)
        .px(7.0)
        .gap(5.0)
        .center_y()
        .radius(radius::CONTROL)
        .motion(motion::QUICK)
        .child(lead)
        .children((!bare).then(|| {
            text(label.to_owned())
                .font(if selected { ty::BODY_STRONG } else { ty::BODY })
                .color(if selected {
                    color
                } else if unread > 0 {
                    t.text
                } else {
                    rest
                })
                .max_w(if head.large { LARGE_TAB } else { 96.0 })
                .truncate_fade()
        }));
    if scope == Scope::Server {
        tab = tab.help("Server · everyone on it");
    }
    if draft {
        tab = tab.child(icon(&icons::PENCIL, 11.0).color(t.faint).a11y_hidden());
    }
    if unread > 0 {
        tab = tab.child(badge(t, unread, color));
    }
    tab = middle_closes(tab, close.clone());
    if selected {
        tab.children(close.map(|close| close_mark(t, &key, 16.0, close)))
            .child(underline(open_ink(t, &scope)))
    } else {
        tab.focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.06))
            .press(t.wash(0.10))
            .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
            .on_press(send(Message::Chat(Action::Target(scope))))
    }
}

/// The widest a name gets on a tab of the large chat.
const LARGE_TAB: f32 = 220.0;

/// The mark under the open tab, on the bar's own hairline.
fn underline(color: Color) -> El {
    let drop = (BAR - TAB_HEIGHT) / 2.0;
    el().pin(Some(8.0), None, Some(8.0), Some(-drop))
        .h(2.0)
        .radius(1.0)
        .fill(color)
        .a11y_hidden()
}

/// The colour of an open conversation's mark. The server's own is neutral, so its open tab takes
/// the ink of what is read rather than look like the tabs at rest.
fn open_ink(t: &Theme, scope: &Scope) -> Color {
    match scope {
        Scope::Server => t.text,
        _ => tint(t, scope),
    }
}

/// A tab's leading glyph, in its place's colour while open.
fn glyph(t: &Theme, glyph: &'static Icon, scope: &Scope, open: bool) -> El {
    let rest = if matches!(scope, Scope::Past(_)) {
        t.faint
    } else {
        t.muted
    };
    icon(glyph, 14.0)
        .color(if open { open_ink(t, scope) } else { rest })
        .a11y_hidden()
}

/// The tab at the far left that shows every conversation together again.
fn all_tab(t: &Theme, head: &Head) -> El {
    let selected = head.everything;
    let ink = if selected { t.text } else { t.muted };
    let mut tab = row()
        .key("chat-tab-all")
        .role("tab")
        .label("All")
        .help("Every conversation together")
        .checked(selected)
        .h(TAB_HEIGHT)
        .px(7.0)
        .gap(5.0)
        .center_y()
        .radius(radius::CONTROL)
        .motion(motion::QUICK)
        .child(icon(&icons::LAYOUT_GRID, 14.0).color(ink).a11y_hidden())
        .children(head.large.then(|| {
            let font = if selected { ty::BODY_STRONG } else { ty::BODY };
            text("All").font(font).color(ink)
        }));
    if selected {
        tab = tab.child(underline(t.text));
    } else {
        tab = tab
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.06))
            .press(t.wash(0.10))
            .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
            .on_press(send(Message::Chat(Action::Everything)));
    }
    tab
}

/// Tabs, every conversation side by side: the channel, the server, one per person, then the
/// channels you have left. The bar scrolls sideways when they don't fit.
fn tabs(t: &Theme, head: &Head) -> El {
    if head.tab_bar == TabBar::Grouped {
        return groups(t, head);
    }
    let on = |scope: &Scope| head.on(scope);
    // Each tab's key, what's unread in it, and whether it is private.
    let mut keys = Vec::with_capacity(head.peers.len() + head.past.len() + 2);
    let mut add = |strip: El, tab: El, scope: &Scope, unread: u32| {
        let key = tab_key(scope);
        keys.push((key.clone(), unread, scope.is_private()));
        strip.child(watched(head, tab, key))
    };
    let mut strip = row()
        .role("tablist")
        .label("Conversations")
        .h_full()
        .gap(0.0)
        .center_y()
        .child(all_tab(t, head));
    strip = add(
        strip,
        tab(
            t,
            head,
            glyph(t, &icons::HASH, &Scope::Channel, on(&Scope::Channel)),
            head.channel_name(),
            Scope::Channel,
            head.unread_channel,
        ),
        &Scope::Channel,
        head.unread_channel,
    );
    strip = add(
        strip,
        tab(
            t,
            head,
            glyph(t, &icons::GLOBE, &Scope::Server, on(&Scope::Server)),
            "Server",
            Scope::Server,
            head.unread_server,
        ),
        &Scope::Server,
        head.unread_server,
    );
    for (key, name, unread) in &head.peers {
        let scope = Scope::Private((*key).to_owned());
        let tab = tab(t, head, avatar(name, 16.0), name, scope.clone(), *unread);
        strip = add(strip, tab, &scope, *unread);
    }
    for (id, name, unread) in &head.past {
        let scope = Scope::Past(*id);
        let tab = tab(
            t,
            head,
            glyph(t, &icons::HASH, &scope, on(&scope)),
            name,
            scope.clone(),
            *unread,
        );
        strip = add(strip, tab, &scope, *unread);
    }
    side_by_side(t, head, strip, &keys)
}

/// How much of the bar a tab or a chip gets with these words: about as much as they take, so that
/// none is cut while another has room to spare.
fn share(label: &str) -> f32 {
    42.0 + 6.5 * label.chars().count() as f32
}

/// One tab that stands for a kind of conversation. It shows the open one of its kind, which a
/// middle click closes with `close`, and a chevron when pointing at it lists the others.
#[allow(clippy::too_many_arguments)]
fn group_tab(
    t: &Theme,
    head: &Head,
    list: List,
    lead: El,
    label: &str,
    color: Color,
    selected: bool,
    unread: u32,
    more: bool,
    press: Action,
    close: Option<Action>,
) -> El {
    let roomy = head.roomy;
    let ink = if selected {
        color
    } else if unread > 0 {
        t.text
    } else {
        t.muted
    };
    // Where names don't fit, the kind that isn't open is its glyph, as wide as that is, and the
    // open one's name gets the rest. A name shortens where the bar is full; the word for a kind
    // always fits.
    let bare = !roomy && !selected;
    let mut tab = row();
    if head.large {
        tab = tab.max_w(LARGE_TAB + 60.0);
    } else if !bare {
        tab = tab.grow(share(label));
        if selected || list == List::Channels {
            tab = tab.min_w(0.0);
        }
    }
    let mut tab = middle_closes(tab, close)
        .key(list.key())
        .role("tab")
        .label(label.to_owned())
        .checked(selected)
        .h(TAB_HEIGHT)
        .px(7.0)
        .gap(5.0)
        .center_y()
        .radius(radius::CONTROL)
        .motion(motion::QUICK)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.06))
        .press(t.wash(0.10))
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            dispatch(s, tx, Message::Chat(press.clone()));
            // A press lists the others at once, as pointing does after a moment.
            if more {
                s.ui.chat_lists[list as usize].press();
            }
        })
        .child(lead)
        .children((!bare).then(|| {
            // The bar never scrolls: names shorten, so the count and chevron always show.
            text(label.to_owned())
                .font(if selected { ty::BODY_STRONG } else { ty::BODY })
                .color(ink)
                .truncate_fade()
                .shrink()
                .min_w(0.0)
        }));
    if unread > 0 {
        tab = tab.child(badge(t, unread, color));
    }
    if more {
        // In a narrow bar what waits stands in the chevron's place, as on One Feed's chips.
        let chevron = roomy || unread == 0;
        tab = tab
            .children(chevron.then(|| icon(&icons::CHEVRON_DOWN, 11.0).color(ink).a11y_hidden()))
            .on_hover_change(move |s: &mut App, inside, tx: &mut Tx| {
                hover_list(s, tx, list, inside)
            });
    }
    if selected {
        tab = tab.child(underline(color));
    }
    tab
}

/// Tabs grouped by kind: channels, the server, people. Each group shows the conversation of
/// its kind that is open; pointing at it lists the rest (`lists`).
fn groups(t: &Theme, head: &Head) -> El {
    let channel_open = !head.everything && head.target.is_channel();
    let channel = match head.target {
        Scope::Past(id) => head.past_name(*id),
        _ => head.channel_name(),
    };
    let mut strip = row()
        .role("tablist")
        .label("Conversations")
        .h_full()
        .gap(0.0)
        .center_y()
        .child(all_tab(t, head))
        .child(group_tab(
            t,
            head,
            List::Channels,
            glyph(t, &icons::HASH, &Scope::Channel, channel_open),
            channel,
            t.accent,
            channel_open,
            head.unread_channels(),
            !head.past.is_empty(),
            Action::Target(Scope::Channel),
            channel_open.then(|| closing(head.target)).flatten(),
        ))
        .child(tab(
            t,
            head,
            glyph(t, &icons::GLOBE, &Scope::Server, head.on(&Scope::Server)),
            "Server",
            Scope::Server,
            head.unread_server,
        ));
    if !head.peers.is_empty() {
        let open = match head.target {
            Scope::Private(key) if !head.everything => Some(head.peer_name(key)),
            _ => None,
        };
        let lead = match open {
            Some(name) => avatar(name, 16.0),
            None => glyph(t, &icons::USER, &Scope::Server, false),
        };
        // What's unread in the others; the open one's own count is read as it arrives.
        strip = strip.child(group_tab(
            t,
            head,
            List::People,
            lead,
            open.unwrap_or("People"),
            t.private,
            open.is_some(),
            head.unread_private(),
            true,
            Action::People,
            open.and_then(|_| closing(head.target)),
        ));
    }
    let strip = row()
        .key(STRIP)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .clip_rounded(0.0)
        .child(strip.grow(1.0).min_w(0.0));
    bar_with(strip, None)
}

/// The pointer came onto or left what opens a list.
fn hover_list(s: &mut App, tx: &mut Tx, list: List, inside: bool) {
    if inside {
        // One held open from the keyboard gives way to the one pointed at.
        for other in List::ALL.into_iter().filter(|other| *other != list) {
            s.ui.chat_lists[other as usize].unpin();
        }
    }
    s.ui.chat_lists[list as usize].pointed(tx, |peek| peek.strip = inside);
}

/// One row of a list: what it leads with, a name, a note, unsent text, and what's unread. While
/// it is pointed at, an X in the place of those marks closes a conversation that can be closed;
/// the list stays open for the next one.
#[allow(clippy::too_many_arguments)]
fn list_row(
    t: &Theme,
    head: &Head,
    list: List,
    index: usize,
    lead: El,
    name: &str,
    note: &str,
    scope: Scope,
    chosen: bool,
    unread: u32,
    press: Action,
    close: Option<Action>,
) -> El {
    let color = tint(t, &scope);
    let draft = head.drafts.contains(&&scope);
    let key = format!("{}-row{index}", list.key());
    let marks = (draft || unread > 0 || chosen).then(|| {
        row()
            .gap(8.0)
            .center_y()
            .children(draft.then(|| icon(&icons::PENCIL, 11.0).color(t.faint).a11y_hidden()))
            .children((unread > 0).then(|| badge(t, unread, color)))
            .children(chosen.then(|| icon(&icons::CHECK, 13.0).color(color).a11y_hidden()))
    });
    let end = match close.clone() {
        None => marks,
        Some(close) => Some(
            row()
                .h_full()
                .min_w(16.0)
                .center_y()
                .justify_end()
                .children(marks.map(|marks| marks.group_opacity(1.0, 0.0)))
                .child(
                    close_mark(t, &key, 20.0, close)
                        .pin(None, Some(5.0), Some(-3.5), None)
                        .group_opacity(0.0, 1.0),
                ),
        ),
    };
    middle_closes(row(), close)
        .key(key)
        .hover_group()
        .role("menuitemradio")
        .label(if draft {
            format!("{name}, unsent text")
        } else {
            name.to_owned()
        })
        .checked(chosen)
        .w_full()
        .h(LIST_ROW)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(radius::ROW)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.07))
        .press(t.wash(0.11))
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.ui.chat_lists[list as usize].close();
            dispatch(s, tx, Message::Chat(press.clone()));
        })
        .child(el().w(16.0).center().child(lead))
        .child(
            text(name.to_owned())
                .font(if chosen { ty::BODY_STRONG } else { ty::BODY })
                .color(if chosen { color } else { t.text })
                .truncate_fade()
                .min_w(0.0),
        )
        .child(
            text(note.to_owned())
                .font(ty::CAPTION)
                .color(t.faint)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        )
        .children(end)
}

/// The rows of each list. A group's rows open a conversation in Tabs and narrow the stream to
/// it in One Feed; the message box's rows choose where it sends.
fn list_rows(t: &Theme, head: &Head, list: List, narrow: bool) -> Vec<El> {
    let on = |scope: &Scope| {
        if narrow {
            *head.filter == Filter::Only(scope.clone())
        } else if list == List::SendTo {
            head.target == scope
        } else {
            head.on(scope)
        }
    };
    let press = |scope: &Scope| {
        if narrow {
            Action::Narrow(scope.clone())
        } else if list == List::SendTo {
            head.aim(scope.clone())
        } else {
            Action::Target(scope.clone())
        }
    };
    let channel = |index: usize| {
        list_row(
            t,
            head,
            list,
            index,
            glyph(t, &icons::HASH, &Scope::Channel, on(&Scope::Channel)),
            head.channel_name(),
            "you are here",
            Scope::Channel,
            on(&Scope::Channel),
            head.unread_channel,
            press(&Scope::Channel),
            None,
        )
    };
    // Back to the whole kind, which the chip's own press shows too.
    let whole = |glyph: &'static Icon, name: &str, note: &str, scope: Scope, filter: Filter| {
        let chosen = *head.filter == filter;
        list_row(
            t,
            head,
            list,
            0,
            icon(glyph, 14.0)
                .color(if chosen { tint(t, &scope) } else { t.muted })
                .a11y_hidden(),
            name,
            note,
            scope,
            chosen,
            0,
            Action::Filter(filter),
            None,
        )
        .key(format!("{}-whole", list.key()))
    };
    let people = |start: usize| {
        head.peers
            .iter()
            .enumerate()
            .filter(move |(_, (key, ..))| {
                // Somebody who isn't here can be read, but not written to.
                list != List::SendTo
                    || !head.offline.contains(key)
                    || matches!(head.target, Scope::Private(chosen) if chosen == key)
            })
            .map(move |(index, (key, name, unread))| {
                let scope = Scope::Private((*key).to_owned());
                let (chosen, press, close) = (on(&scope), press(&scope), closing(&scope));
                list_row(
                    t,
                    head,
                    list,
                    start + index,
                    avatar(name, 16.0),
                    name,
                    if head.offline.contains(key) {
                        "offline"
                    } else {
                        ""
                    },
                    scope,
                    chosen,
                    *unread,
                    press,
                    close,
                )
            })
    };
    match list {
        List::Channels => narrow
            .then(|| {
                whole(
                    &icons::LAYOUT_GRID,
                    "Every channel",
                    "",
                    Scope::Channel,
                    Filter::Channel,
                )
            })
            .into_iter()
            .chain(std::iter::once(channel(0)))
            .chain(
                head.past
                    .iter()
                    .enumerate()
                    .map(|(index, (id, name, unread))| {
                        let scope = Scope::Past(*id);
                        let (chosen, press, close) = (on(&scope), press(&scope), closing(&scope));
                        list_row(
                            t,
                            head,
                            list,
                            index + 1,
                            glyph(t, &icons::HASH, &scope, chosen),
                            name,
                            "history",
                            scope,
                            chosen,
                            *unread,
                            press,
                            close,
                        )
                    }),
            )
            .collect(),
        List::People => (narrow && head.peers.len() > 1)
            .then(|| {
                whole(
                    &icons::USER,
                    "Everyone",
                    "all private messages",
                    Scope::Private(String::new()),
                    Filter::Private,
                )
            })
            .into_iter()
            .chain(people(0))
            .collect(),
        // Where a message can go: never a channel you have left, nor somebody who isn't here.
        List::SendTo => std::iter::once(channel(0))
            .chain(std::iter::once(list_row(
                t,
                head,
                list,
                1,
                glyph(t, &icons::GLOBE, &Scope::Server, on(&Scope::Server)),
                "Server",
                "everyone",
                Scope::Server,
                on(&Scope::Server),
                head.unread_server,
                press(&Scope::Server),
                None,
            )))
            .chain(people(2))
            .collect(),
    }
}

/// The tallest a list stands, in a window with room for more.
const LIST_HEIGHT: f32 = 420.0;
/// A row of a list, and the gap to the next.
const LIST_ROW: f32 = 30.0;
const LIST_GAP: f32 = 1.0;

/// The lists that are open, each hung from its tab (or, for the message box's, above it), and
/// scrolling where the window has no room for all of it. They go on the layer above the chat, so
/// call this after it is placed.
fn lists(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
    let now = Instant::now();
    let head = Head::of(s);
    let tabs = s.chat_options.layout == Layout::Tabs;
    let grouped = head.tab_bar == TabBar::Grouped;
    let (window_w, window_h) =
        rune::memo::layout_size("window").map_or(s.window_size, |[wide, tall]| (wide, tall));
    // One at a time: pointing at the next takes the last one's place rather than cover it.
    let front = List::ALL
        .into_iter()
        .filter(|list| match list {
            List::Channels => grouped && !head.past.is_empty(),
            List::People => grouped && !head.peers.is_empty(),
            List::SendTo => head.feed,
        })
        .map(|list| (list, s.ui.chat_lists[list as usize]))
        .filter(|(_, hung)| hung.open(now))
        .max_by_key(|(_, hung)| (hung.inside(), hung.changed));
    if let Some((list, _)) = front {
        // In One Feed a group's rows narrow the stream; in Tabs they open the conversation.
        let rows = list_rows(t, &head, list, !tabs && list != List::SendTo);
        let wide = 232.0;
        let anchor = rune::memo::layout(list.key());
        // Where it hangs from: the message box's grows upwards from there, the others down.
        let edge = match list {
            List::SendTo => anchor.map_or(window_h - 184.0, |rect| rect[1]) - 4.0,
            _ => anchor.map_or(window_h / 2.0, |rect| rect[1] + rect[3]) + 4.0,
        };
        let room = match list {
            List::SendTo => edge,
            _ => window_h - edge,
        } - 8.0;
        // The card's own padding and hairline take the rest.
        let most = room.min(LIST_HEIGHT) - 10.0;
        let most = if rows.len() as f32 * (LIST_ROW + LIST_GAP) - LIST_GAP <= most {
            most
        } else {
            file_lists::cut(most, rows.iter().map(|_| LIST_ROW + LIST_GAP))
        };
        let left = anchor
            // Until its tab has been laid out, a list hangs near where the chat starts.
            .map_or(window_w - width(window_w), |rect| rect[0])
            .min(window_w - wide - 8.0)
            .max(8.0);
        let card = col()
            .key(format!("{}-list", list.key()))
            .role("menu")
            .label(match list {
                List::Channels => "Channels",
                List::People => "People",
                List::SendTo => "Send to",
            })
            .w(wide)
            .padding(4.0)
            .radius(radius::CARD)
            .fill(t.raised)
            .border(1.0, t.hairline)
            .box_shadow(shadow(0.0, 8.0, 24.0, Color::BLACK.alpha(0.4)))
            .transition(Transition::opacity().springs(motion::PROMPT))
            .on_hover_change(move |s: &mut App, inside, tx: &mut Tx| {
                s.ui.chat_lists[list as usize].pointed(tx, |peek| peek.card = inside);
            })
            .child(
                k.scroll_bar(
                    col()
                        .key(format!("{}-rows", list.key()))
                        .w_full()
                        .gap(LIST_GAP)
                        .max_h(most)
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .scroll_edge_fade(8.0)
                        .children(rows),
                ),
            );
        layer.push(match list {
            List::SendTo => card.pin(Some(left), None, None, Some(window_h - edge)),
            _ => card.absolute(left, edge),
        });
    }
}

/// One of One Feed's chips: what it leads with, its words, and the colour of its place.
struct Chip<'a> {
    key: &'a str,
    label: &'a str,
    lead: Option<El>,
    /// Shares the room the small chips leave, by the length of its kind's words, which these are,
    /// and says its own where they fit.
    wide: Option<&'a str>,
    /// Its words are a name, which shortens where the bar is full.
    named: bool,
    color: Color,
    selected: bool,
    unread: u32,
    /// What opens under the pointer.
    list: Option<List>,
    press: Action,
}

/// The height of a chip.
const CHIP: f32 = 26.0;

/// What is chosen shows in a chip's colour and its words, never in its width, so that choosing
/// moves nothing.
fn chip(t: &Theme, head: &Head, chip: Chip) -> El {
    let Chip {
        key,
        label,
        lead,
        wide,
        named,
        color,
        selected,
        unread,
        list,
        press,
    } = chip;
    let ink = if selected {
        color
    } else if unread > 0 {
        t.text
    } else {
        t.muted
    };
    let words = lead.is_none() || head.large || (wide.is_some() && head.roomy);
    let mut chip = row()
        .key(key.to_owned())
        .role("radio")
        .label(label.to_owned())
        .checked(selected)
        .h(CHIP)
        .gap(5.0)
        .center()
        .radius(radius::CONTROL)
        .fill(if selected {
            color.alpha(0.16)
        } else {
            t.wash(0.06)
        })
        .motion(motion::QUICK);
    chip = if head.large {
        chip.px(10.0).max_w(LARGE_TAB + 60.0)
    } else if let Some(kind) = wide {
        let chip = chip.grow(share(kind)).px(7.0);
        if named { chip.min_w(0.0) } else { chip }
    } else if words {
        chip.px(9.0)
    } else {
        chip.w(30.0)
    };
    chip = chip.children(lead).children(words.then(|| {
        text(label.to_owned())
            .font(ty::SMALL_STRONG)
            .color(ink)
            .truncate_fade()
            .shrink()
            .min_w(0.0)
            .a11y_hidden()
    }));
    if !words {
        chip = chip.help(match list {
            Some(_) => label.to_owned(),
            None => format!("{label} only"),
        });
    }
    // What waits stands where the chevron does, so the count takes nothing from the words.
    if unread > 0 {
        let count = badge(t, unread, color);
        chip = if wide.is_some() {
            chip.child(count)
        } else {
            chip.child(count.absolute(17.0, -4.0))
        };
    } else if list.is_some() {
        chip = chip.child(icon(&icons::CHEVRON_DOWN, 10.0).color(ink).a11y_hidden());
    }
    if let Some(list) = list {
        chip = chip.on_hover_change(move |s: &mut App, inside, tx: &mut Tx| {
            hover_list(s, tx, list, inside)
        });
    }
    // A chip with a list stays pressable while chosen: pressing it widens back to its kind.
    if !selected || list.is_some() {
        chip = chip
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.07))
            .press(t.wash(0.12))
            .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
            .on_press(move |s: &mut App, tx: &mut Tx| {
                dispatch(s, tx, Message::Chat(press.clone()));
                if let Some(list) = list {
                    s.ui.chat_lists[list as usize].press();
                }
            });
    }
    chip
}

/// Whether One Feed has anything to narrow: talk outside the channel you are in. Until then
/// its chips would each show the same lines.
fn narrows(head: &Head) -> bool {
    !head.peers.is_empty()
        || !head.past.is_empty()
        || head.server_talk
        || *head.filter != Filter::All
}

/// One Feed: chips that narrow the stream, one per kind. Grouped, the channel and people chips
/// also list each channel and person, to narrow to just one.
fn filters(t: &Theme, head: &Head) -> El {
    let grouped = head.tab_bar == TabBar::Grouped;
    let mark = |mark: &'static Icon, ink: Color| icon(mark, 13.0).color(ink).a11y_hidden();
    let mut strip = row()
        .role("radiogroup")
        .label("Show")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .pl(size::EDGE - 5.0)
        .gap(5.0)
        .center_y();
    for filter in Filter::ALL {
        let key = format!("chat-filter-{filter:?}");
        let whole = *head.filter == filter;
        let ink = |color: Color, selected: bool| if selected { color } else { t.muted };
        let press = Action::Filter(filter.clone());
        let chip = match filter {
            Filter::All => chip(
                t,
                head,
                Chip {
                    key: &key,
                    label: "All",
                    lead: None,
                    wide: None,
                    named: false,
                    color: t.text,
                    selected: whole,
                    unread: 0,
                    list: None,
                    press,
                },
            ),
            Filter::Channel => {
                // Narrowed to one channel, the chip carries its name.
                let one = match head.filter {
                    Filter::Only(Scope::Channel) => Some(head.channel_name()),
                    Filter::Only(Scope::Past(id)) => Some(head.past_name(*id)),
                    _ => None,
                };
                let selected = whole || one.is_some();
                let kind = if grouped {
                    "Channels"
                } else {
                    head.channel_name()
                };
                chip(
                    t,
                    head,
                    Chip {
                        key: if grouped { List::Channels.key() } else { &key },
                        label: one.unwrap_or(kind),
                        lead: Some(mark(&icons::HASH, ink(t.accent, selected))),
                        wide: Some(kind),
                        named: one.is_some() || !grouped,
                        color: t.accent,
                        selected,
                        // The chip shows every channel's lines, the ones you left included.
                        unread: head.out_of_view(&Filter::Channel, head.unread_channels()),
                        list: (grouped && !head.past.is_empty()).then_some(List::Channels),
                        press,
                    },
                )
            }
            Filter::Server => chip(
                t,
                head,
                Chip {
                    key: &key,
                    label: "Server",
                    lead: Some(mark(&icons::GLOBE, ink(t.text, whole))),
                    wide: None,
                    named: false,
                    color: t.text,
                    selected: whole,
                    unread: head.out_of_view(&Filter::Server, head.unread_server),
                    list: None,
                    press,
                },
            ),
            Filter::Private => {
                let one = match head.filter {
                    Filter::Only(Scope::Private(key)) => Some(head.peer_name(key)),
                    _ => None,
                };
                let selected = whole || one.is_some();
                let kind = if grouped { "People" } else { "Private" };
                chip(
                    t,
                    head,
                    Chip {
                        key: if grouped { List::People.key() } else { &key },
                        label: one.unwrap_or(kind),
                        lead: Some(match one {
                            Some(name) => avatar(name, 14.0),
                            None => mark(&icons::USER, ink(t.private, selected)),
                        }),
                        wide: Some(kind),
                        named: one.is_some(),
                        color: t.private,
                        selected,
                        unread: head.out_of_view(&Filter::Private, head.unread_private()),
                        list: (grouped && !head.peers.is_empty()).then_some(List::People),
                        press,
                    },
                )
            }
            Filter::Only(_) => continue,
        };
        strip = strip.child(chip);
    }
    bar_with(strip, None)
}

/// The lines, newest at the foot, following new ones while scrolled there.
fn history(t: &Theme, k: &Kit, lines: Vec<El>, key: &str, empty: &str, large: bool) -> El {
    if lines.is_empty() && large {
        // Where the first line will be.
        return col()
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .px(size::EDGE)
            .py(size::EDGE)
            .child(
                text(empty.to_owned())
                    .font(ty::CHAT)
                    .color(t.faint)
                    .key("chat-empty"),
            );
    }
    if lines.is_empty() {
        return col().grow(1.0).min_h(0.0).w_full().center().child(
            text(empty.to_owned())
                .font(ty::SMALL)
                .color(t.faint)
                .key("chat-empty"),
        );
    }
    let mut list = col()
        .key(key.to_owned())
        .role("list")
        .label("Messages")
        .grow(1.0)
        .min_h(0.0)
        .w_full();
    // Lines that arrive while you read back stay unread until you are at the foot again. A
    // still keeps what its scene says instead: nothing scrolled it back.
    if key.starts_with(HISTORY) && !super::snapping() {
        list = list.on_at_bottom(|s: &mut App, at| {
            let back = std::mem::replace(&mut s.ui.chat_back, !at);
            if at {
                // Read down to the newest again, the older lines asked for can go.
                if back {
                    s.server_mut().chat.earlier = 0;
                }
                s.chat_seen();
            }
        });
    }
    let talk = col()
        .key("chat-lines")
        .w_full()
        .grow(1.0)
        .pb(8.0)
        .children(lines);
    // A short conversation starts at the top of the large chat, as a page does. In the panel it
    // rests on the message box, as the newest line always does.
    let talk = if large {
        talk.px(size::EDGE - LINE_PAD).pt(2.0)
    } else {
        talk.px(size::EDGE).justify_end()
    };
    k.scroll_bar(
        list.scroll(ScrollSpec { stick_bottom: true })
            .scroll_edge_fade(14.0)
            .child(talk),
    )
}

/// What the message box says while empty, and whether it can send.
fn prompt(s: &App, head: &Head) -> (String, bool) {
    match head.target {
        Scope::Channel => (format!("Message #{}", head.channel_name()), true),
        Scope::Server => ("Message the whole server".to_owned(), true),
        Scope::Private(key) if s.private_target(key).is_some() => {
            (format!("Message {}", head.peer_name(key)), true)
        }
        Scope::Private(key) => (
            format!("{} isn't on the server", head.peer_name(key)),
            false,
        ),
        Scope::Past(_) => ("You left this channel".to_owned(), false),
    }
}

/// The line above the message box that says who gets what is written: a glyph or the person's
/// initial, the name in the place's colour, and who reads it.
fn recipient(t: &Theme, head: &Head) -> El {
    let color = tint(t, head.target);
    let (lead, name, note) = match head.target {
        Scope::Channel => (
            icon(&icons::HASH, 13.0).color(color).a11y_hidden(),
            head.channel_name(),
            "everyone here",
        ),
        Scope::Server => (
            icon(&icons::GLOBE, 13.0).color(color).a11y_hidden(),
            "Server",
            "everyone on it",
        ),
        Scope::Private(key) => (
            avatar(head.peer_name(key), 16.0),
            head.peer_name(key),
            "privately",
        ),
        Scope::Past(id) => (
            icon(&icons::HASH, 13.0).color(t.faint).a11y_hidden(),
            head.past_name(*id),
            "history",
        ),
    };
    let ink = if matches!(head.target, Scope::Past(_)) {
        t.muted
    } else {
        color
    };
    row()
        .key(List::SendTo.key())
        .w_full()
        .h(NAMED)
        .pl(10.0)
        .pr(6.0)
        .gap(6.0)
        .center_y()
        .child(text("To").font(ty::CAPTION).color(t.faint))
        .child(lead)
        .child(
            text(name.to_owned())
                .font(ty::SMALL_STRONG)
                .color(ink)
                .max_w(150.0)
                .truncate_fade(),
        )
        .child(
            text(format!("· {note}"))
                .font(ty::CAPTION)
                .color(t.faint)
                .truncate_fade()
                .grow(1.0)
                .min_w(0.0),
        )
}

/// The message box's frame: who it goes to above when that needs saying, the files waiting to go
/// with the message, and the field below.
fn send_box(t: &Theme, to: Option<El>, tray: Option<El>, field: El, edge: Color) -> El {
    el().key("chat-composer")
        .w_full()
        .px(size::EDGE - 2.0)
        .pt(4.0)
        .pb(10.0)
        .child(
            col()
                .w_full()
                .radius(8.0)
                .fill(t.recess)
                .border(1.0, edge)
                .motion(motion::QUICK)
                // One field: the recipient heads it, with no rule splitting it in two.
                .children(to)
                .children(tray)
                .child(field),
        )
}

/// At the start of One Feed's message box while it writes to the channel: the channel's mark,
/// which opens the list of who else can get it.
fn channel_mark(t: &Theme) -> El {
    row()
        .key(List::SendTo.key())
        .h(24.0)
        .px(5.0)
        .gap(2.0)
        .center_y()
        .radius(radius::ROW)
        .child(icon(&icons::HASH, 14.0).color(t.accent).a11y_hidden())
        .child(icon(&icons::CHEVRON_UP, 11.0).color(t.faint).a11y_hidden())
}

/// A small text button inside the recipient line.
fn inline_button(t: &Theme, key: &str, label: &str, help: &str, message: Message) -> El {
    el().key(key.to_owned())
        .role("button")
        .label(label.to_owned())
        .help(help.to_owned())
        .h(20.0)
        .px(8.0)
        .center()
        .radius(radius::CONTROL)
        .fill(t.wash(0.06))
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.06))
        .press(t.wash(0.10))
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .on_press(send(message))
        .child(text(label.to_owned()).font(ty::SMALL_STRONG).color(t.text))
}

/// Whether the message box names who gets what is written over its field. Almost everything goes
/// to the channel, which the empty field names, so in One Feed only the mark at the field's
/// start stands for it, unless the feed is narrowed to lines the message won't be among. Anyone
/// else is named for as long as the message goes to them.
fn names_target(s: &App, head: &Head) -> bool {
    let narrowed = s.chat_options.layout == Layout::Feed && !head.filter.shows(head.target);
    match head.target {
        Scope::Past(_) => true,
        Scope::Channel => narrowed,
        Scope::Server | Scope::Private(_) => head.feed,
    }
}

/// The message box. Who gets the message is `named` above the field; in One Feed that line also
/// chooses it, listing the places when pointed at or pressed. The field grows to `most_lines`,
/// and `waiting` is how the files in the box stand.
fn composer(
    s: &App,
    t: &Theme,
    k: &Kit,
    head: &Head,
    named: bool,
    most_lines: usize,
    waiting: Look,
) -> El {
    let feed = head.feed;
    let everything = head.everything;
    let (mut placeholder, enabled) = prompt(s, head);
    let chat = &s.server().chat;
    let files = chat.attached.len();
    let folders = has_folder(s);
    // With files waiting, the text is optional: they can go on their own.
    if files > 0 && enabled {
        placeholder = "Add a message".to_owned();
    }
    let ready = enabled && (!chat.draft.trim().is_empty() || files > 0);
    // Enter sends, Shift+Enter starts a new line.
    let mut editor = rune::text_input(&s.ui.chat_input, ty::CHAT)
        .key("input")
        .w_full()
        .color(t.text)
        // Why nothing can be written here has to be read, unlike what the empty box invites to.
        .placeholder(placeholder.clone(), if enabled { t.faint } else { t.muted })
        .caret(t.text, k.selection())
        .label(placeholder.clone())
        .disabled(!enabled);
    if enabled {
        editor = editor
            .on_edit(|s: &mut App| &mut s.ui.chat_input)
            .on_input_change(|s: &mut App, tx: &mut Tx| {
                // Pasted tabs show here as the spaces they are sent as.
                if s.ui.chat_input.text.contains('\t') {
                    let spaced = chat::untabbed(&s.ui.chat_input.text).into_owned();
                    s.ui.chat_input.amend_text(spaced);
                }
                let value = s.ui.chat_input.text.clone();
                dispatch(s, tx, Message::Chat(Action::Draft(value)));
            })
            .on_input_key(move |s: &mut App, key: &rune::KeyEvent, tx: &mut Tx| {
                if key.key == rune::Key::Enter && !key.mods.shift {
                    dispatch(s, tx, Message::Chat(Action::Send));
                    return true;
                }
                // Up in the empty box brings your last message here back.
                if key.key == rune::Key::Up
                    && !key.mods.shift
                    && s.server().chat.draft.is_empty()
                    && s.server().chat.last_own().is_some()
                {
                    dispatch(s, tx, Message::Chat(Action::Recall));
                    return true;
                }
                // In the feed, Escape lets go of a private or server target.
                let elsewhere = s.server().chat.target != Scope::Channel;
                if key.key == rune::Key::Escape && feed && elsewhere {
                    let back = if everything {
                        Action::SendTo(Scope::Channel)
                    } else {
                        Action::Target(Scope::Channel)
                    };
                    dispatch(s, tx, Message::Chat(back));
                    return true;
                }
                // Then Escape folds the chat away, or leaves the large one's message box.
                if key.key == rune::Key::Escape {
                    dispatch(s, tx, Message::ChatOpen(false));
                    return true;
                }
                false
            })
            .on_input_paste(paste);
    }
    let left = chat::MAX_BYTES.saturating_sub(chat.draft.len());
    let note = if chat.draft_cut {
        Some(format!("Cut to fit, {left} left"))
    } else {
        (left <= 100).then(|| left.to_string())
    };
    let mut side = row().key("trailing").self_end().center_y().gap(4.0).pb(3.0);
    if let Some(note) = note {
        side = side.child(
            text(note)
                .key("chat-left")
                .font(ty::CAPTION.features("'tnum' 1"))
                .color(if left == 0 || chat.draft_cut {
                    t.fair
                } else {
                    t.faint
                })
                .help(format!(
                    "Messages hold up to {} bytes; long letters and emoji take more than one",
                    chat::MAX_BYTES
                )),
        );
    }
    // Opens the list of who can get this, from the line above the field or from its start.
    let choose = |e: El| {
        let list = List::SendTo;
        e.role("button")
            .label("Choose who gets this")
            .help("Choose who gets this")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.06))
            .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
            .on_hover_change(move |s: &mut App, inside, tx: &mut Tx| {
                hover_list(s, tx, list, inside)
            })
            .on_press(move |s: &mut App| s.ui.chat_lists[list as usize].press())
    };
    let mark = feed && !named;
    let field = row()
        .key(FIELD)
        .role("textbox")
        .w_full()
        .pl(if mark { 4.0 } else { 10.0 })
        .pr(3.0)
        .gap(6.0)
        .children(mark.then(|| choose(channel_mark(t)).self_end().mb(5.0)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .pt(if named { 4.0 } else { 8.0 })
                .pb(9.0)
                .child(rune::auto_grow(editor, 1, most_lines)),
        )
        .child(
            side.children(attach(s, t, enabled))
                .child(send_button(t, files, folders, ready)),
        );
    let mut to = recipient(t, head);
    if feed {
        to = choose(to).child(icon(&icons::CHEVRON_UP, 12.0).color(t.faint).a11y_hidden());
        if *head.target != Scope::Channel {
            to = to.child(
                el().key("chat-to-clear")
                    .role("button")
                    .label("Back to the channel")
                    .help("Back to the channel · Esc")
                    .size(20.0, 20.0)
                    .center()
                    .radius(4.0)
                    .cursor(rune::Cursor::Pointer)
                    .hover(t.wash(0.10))
                    .child(icon(&icons::X, 12.0).color(t.muted).a11y_hidden())
                    .on_press(send(Message::Chat(head.aim(Scope::Channel)))),
            );
        }
    }
    // A channel you left can be joined again from here.
    if let Scope::Past(id) = head.target
        && s.server().can_request_join(s.loopback, *id)
    {
        to = to.child(inline_button(
            t,
            "chat-join",
            "Join",
            "Join this channel again",
            Message::Join(*id),
        ));
    }
    let edge = if s.ui.chat_input.focused && enabled {
        tint(t, head.target).alpha(0.55)
    } else if head.target.is_private() {
        t.private.alpha(0.3)
    } else {
        t.hairline
    };
    let tray = tray(s, t, k, waiting);
    send_box(t, named.then_some(to), tray, field, edge)
}

/// The send arrow. It stands about where the button that opens the chat was, so the second half
/// of a double-click there doesn't send what was left in the box.
fn send_button(t: &Theme, files: usize, folders: bool, ready: bool) -> El {
    let button = icon_button(
        t,
        "chat-send",
        &icons::SEND,
        send_help(files, folders),
        Variant::Ghost,
        ready.then_some(Message::Chat(Action::Send)),
    );
    if !ready {
        return button;
    }
    button.on_press(|s: &mut App, tx: &mut Tx| {
        if s.ui
            .chat_opened
            .is_none_or(|at| at.elapsed() >= super::streams::DOUBLE_CLICK)
        {
            dispatch(s, tx, Message::Chat(Action::Send));
        }
    })
}

/// The send arrow's tooltip and name, which counts the files it sends.
fn send_help(files: usize, folders: bool) -> String {
    let key = if cfg!(target_os = "macos") {
        "Return"
    } else {
        "Enter"
    };
    match files {
        0 => format!("Send · {key}"),
        1 if folders => format!("Send with 1 folder · {key}"),
        1 => format!("Send with 1 file · {key}"),
        n if folders => format!("Send with {n} items · {key}"),
        n => format!("Send with {n} files · {key}"),
    }
}

/// The least the open chat stands: a few lines over its message box.
const LEAST: f32 = 220.0;
/// The panel's own line: its conversations, search and the way to fold it.
const TOP: f32 = 40.0;
/// The large chat's: its words stand level with the first channel's beside them, and the mark
/// under the open tab on the hairline.
const LARGE_TOP: f32 = 32.0;
/// The band along the panel's top edge that resizes it.
const EDGE: f32 = 7.0;
/// What stands in the panel whatever is said and sent: its own line, the hairline under it, and
/// the space around the message box.
const FRAME: f32 = TOP + 1.0 + 4.0 + 10.0;
/// The line in the message box that names who gets what is written.
const NAMED: f32 = 26.0;
/// The message box's field: its key, its height with one line of text, and what each more adds.
const FIELD: &str = "chat-field";
const FIELD_LEAST: f32 = 37.0;
const TEXT_LINE: f32 = 20.0;

/// What the chat has on the stage's corner: the panel while it is open, otherwise the message
/// that just arrived. Its place is over the stage, whose contents never move for it.
pub fn corner(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    if s.chat_fills() {
        return None;
    }
    let (stage_w, stage_h) = stage_size(s, cx);
    let wide = width(stage_w);
    if s.chat_options.hidden {
        // The collection has no button of its own: one shows there while something waits.
        return peek(s, t, stage_w).or_else(|| {
            (s.tab == crate::Tab::Monster)
                .then(|| corner_button(s, t, false))
                .flatten()
        });
    }
    let (tall, most) = height(s, stage_h);
    Some(
        panel(s, t, k, layer, (wide, tall), None)
            .pin(None, None, Some(0.0), Some(0.0))
            .w(wide)
            .h(tall)
            .fill(t.canvas)
            .corners([radius::CARD, 0.0, 0.0, 0.0])
            .clip_rounded(0.0)
            .border_sides([1.0, 0.0, 0.0, 1.0], t.hairline)
            .box_shadow(shadow(0.0, 0.0, 28.0, Color::BLACK.alpha(0.34)))
            // What is under it gets none of its presses.
            .on_press(|_: &mut App| {})
            .transition(
                Transition::opacity()
                    .combined(Transition::offset(0.0, 12.0))
                    .springs(motion::OPEN),
            )
            .child(resizer(s, t, tall, most)),
    )
}

/// The large chat, in the stage's whole place, with the way to what is `live` in its bar.
pub fn page(
    s: &App,
    cx: &mut Cx<App>,
    t: &Theme,
    k: &Kit,
    layer: &mut Vec<El>,
    live: Option<El>,
) -> El {
    let (wide, tall) = stage_size(s, cx);
    let live = live.map(|live| live.max_w(wide / 2.0));
    panel(s, t, k, layer, (wide, tall), live)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
}

/// How tall the open chat stands on a stage `stage` tall, and the most it could.
fn height(s: &App, stage: f32) -> (f32, f32) {
    let most = (stage - super::streams::chat_top(s)).max(0.0);
    let tall = s
        .chat_height
        .map_or((stage * 0.46).clamp(300.0, 560.0), f32::from)
        .max(LEAST)
        .min(most)
        .round();
    (tall, most)
}

/// The stage's size, as last laid out.
fn stage_size(s: &App, cx: &mut Cx<App>) -> (f32, f32) {
    cx.layout_size("main-pane").map_or_else(
        || {
            let (width, height) = s.window_size;
            if super::streams::fullscreen(s) {
                (width, height)
            } else {
                (width - s.side_width(), height - size::HEADER)
            }
        },
        |[width, height]| (width, height),
    )
}

/// The top left corner of the open chat on the stage, whose bottom right corner it fills.
pub fn place(s: &App, cx: &mut Cx<App>) -> Option<(f32, f32)> {
    let (across, up) = stage_size(s, cx);
    (!s.chat_options.hidden).then(|| (across - width(across), up - height(s, up).0))
}

/// What the open chat takes off the right of a stage `stage` wide, for something about `content`
/// wide that is centred there and would run under it; nothing where there is room for both.
pub fn clearance(s: &App, stage: f32, content: f32) -> f32 {
    let chat = width(stage);
    if s.chat_options.hidden || (stage + content) / 2.0 <= stage - chat {
        0.0
    } else {
        chat
    }
}

/// The panel's top edge, which drags to make it taller or shorter; a double-click gives it its
/// usual height again.
fn resizer(s: &App, t: &Theme, tall: f32, most: f32) -> El {
    let resizing = s.ui.chat_before.is_some();
    el().key("chat-edge")
        .role("separator")
        .label("Resize the chat")
        .help("Drag to resize · double-click for its usual height")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(EDGE)
        .cursor(rune::Cursor::ResizeRow)
        .on_drag(
            move |s: &mut App, d: &mut Drag, tx: &mut Tx| match d.phase {
                Phase::Down => {
                    d.data = tall;
                    if d.clicks == 2 {
                        s.chat_height = None;
                        dispatch(s, tx, Message::SaveChatHeight);
                    } else {
                        s.ui.chat_before = Some(s.chat_height);
                    }
                }
                // The hand's last tremble after a double-click moves nothing.
                Phase::Move if s.ui.chat_before.is_none() => {}
                Phase::Move => {
                    tx.instant();
                    let height = (d.data - d.dy).max(LEAST).min(most);
                    s.chat_height = Some(height.round() as u16);
                }
                Phase::Up => {
                    let Some(before) = s.ui.chat_before.take() else {
                        return;
                    };
                    if d.cancelled() {
                        s.chat_height = before;
                    } else if s.chat_height != before {
                        dispatch(s, tx, Message::SaveChatHeight);
                    }
                }
            },
        )
        .children(resizing.then(|| el().w_full().h(2.0).fill(t.accent).a11y_hidden()))
}

/// The panel's own line: the conversations or chips where there are any to choose between, its
/// search, and the way to fold it.
fn top(s: &App, t: &Theme, k: &Kit, head: &Head, live: Option<El>) -> El {
    let searching = s.server().chat.searching;
    let names = match s.chat_options.layout {
        // In a wide bar the field is as wide as what is typed there needs.
        _ if searching && head.large => search_bar(s, t, k).max_w(480.0),
        _ if searching => search_bar(s, t, k),
        Layout::Tabs => tabs(t, head),
        Layout::Feed if narrows(head) => filters(t, head),
        Layout::Feed => row()
            .px(size::EDGE)
            .child(text("Chat").font(ty::HEADING).color(t.text)),
    };
    row()
        .key("chat-top")
        .w_full()
        .h(if head.large { LARGE_TOP } else { TOP })
        // The large one ends in the search, whose glyph ends where the message box does.
        .pr(if head.large { 5.0 } else { 6.0 })
        .gap(2.0)
        .center_y()
        .child(el().grow(1.0).min_w(0.0).child(names))
        .children(live)
        .children((!searching).then(|| {
            icon_button(
                t,
                "chat-search-open",
                &icons::SEARCH,
                if cfg!(target_os = "macos") {
                    "Search messages · ⌘F"
                } else {
                    "Search messages · Ctrl+F"
                },
                Variant::Ghost,
                Some(Message::Chat(Action::Search(true))),
            )
        }))
        // The large one has nothing under it to fold away from.
        .children((!head.large).then(|| {
            icon_button(
                t,
                "chat-fold",
                &icons::CHEVRON_DOWN,
                format!("Fold the chat away · {KEYS}"),
                Variant::Ghost,
                Some(Message::ChatOpen(false)),
            )
        }))
}

/// The keys that open and fold the chat.
const KEYS: &str = if cfg!(target_os = "macos") {
    "⇧⌘C"
} else {
    "Ctrl+Shift+C"
};

/// The chat itself: its own line, the history and the message box, in a panel of this width and
/// height, which the caller gives it with its place. `live` leads to what is live, from its line.
fn panel(
    s: &App,
    t: &Theme,
    k: &Kit,
    layer: &mut Vec<El>,
    (wide, tall): (f32, f32),
    live: Option<El>,
) -> El {
    lists(s, t, k, layer);
    line_menu(s, t, k, layer);
    let layout = s.chat_options.layout;
    let chat = &s.server().chat;
    let head = Head::of(s);
    let finding = s.chat_finding();
    let view = view(s);
    let today = chrono::Local::now().date_naive();
    // Rebuilt only when a line arrives or the view changes, not with every meter reading.
    let lines = rune::memo(
        "chat-history",
        (
            chat.version,
            &view,
            (layout, head.large),
            today,
            t,
            s.previews.version,
            finding.then_some(&chat.query),
            chat.earlier,
            s.live(),
            (&s.contacts, &s.ui.chat_link),
        ),
        || {
            let style = Lines {
                large: head.large,
                // Tabs' All tab draws lines as the feed does, under the places they were said in.
                // So is what a search found, since it comes from everywhere.
                tagged: head.feed || finding,
                tabs: layout == Layout::Tabs,
                here: chat.here,
                me: &chat.me,
                previews: Some(&s.previews),
                cards: s.monster_on(),
                pointed: s.ui.chat_link.as_ref(),
                found: finding,
            };
            // A line names the day wherever the day changes, and above the first line when the
            // history starts before today.
            let mut day = today;
            // Filtered in here: the key above already says when the answer would differ.
            let shown = if finding {
                chat.found()
            } else {
                chat.shown(layout)
            };
            let skip = shown.len().saturating_sub(SHOWN + chat.earlier);
            let mut lines = Vec::with_capacity(shown.len() - skip + 1);
            if skip > 0 {
                lines.push(earlier_button(t, shown[skip].id));
            }
            let mut before = None;
            let mut known = HashMap::new();
            let mut places = Places::of(&style, &shown[skip..]);
            for entry in &shown[skip..] {
                if entry.day != day {
                    day = entry.day;
                    lines.push(day_line(t, day, today));
                    places.under = None;
                }
                // What a search found stands on its own, each with its way back.
                let on = !finding && carries_on(before, entry);
                before = Some(entry);
                let reach = Reach::on_line(s, &mut known, entry);
                let standing = s.contacts.standing(&entry.who);
                let line = line(t, k, &style, entry, on, standing, reach);
                places.add(t, &style, entry, reach, line, &mut lines);
            }
            history(
                t,
                k,
                lines,
                if finding { FOUND } else { &view },
                match &chat.target {
                    _ if finding => "No messages match",
                    _ if head.feed => "No messages yet",
                    Scope::Past(_) => "Nothing was said here",
                    _ => "No messages here yet",
                },
                head.large,
            )
        },
    );
    // What the panel has left over its field, for the conversation and the lists of files. The
    // field's own height depends on neither.
    let named = names_target(s, &head);
    let fixed = FRAME + if named { NAMED } else { 0.0 };
    let field = rune::memo::layout_size(FIELD).map_or(FIELD_LEAST, |[_, height]| height);
    let looks = file_lists::looks(s, tall - fixed - field, wide);
    let [waiting, sending, saving] = looks;
    // Five lines of text, or as many as leave each list its line and the conversation one.
    let lines_left = tall - fixed - file_lists::least(s) - FIELD_LEAST;
    let most_lines = (lines_left / TEXT_LINE).clamp(1.0, 5.0) as usize;
    let panel = col()
        .key("chat")
        .role("group")
        .label("Chat")
        .child(top(s, t, k, &head, live))
        .child(divider(t))
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(lines)
                .children(fresh(s, t, layout)),
        )
        .children(uploads(s, t, k, sending))
        .children(file_card::downloads(s, t, k, saving))
        .child({
            let composer = composer(s, t, k, &head, named, most_lines, waiting);
            if head.large {
                // Its frame stands on the lines' edge, and ends level with the sidebar's foot.
                el().w_full().px(2.0).pb(2.0).child(composer)
            } else {
                composer
            }
        });
    drops(s, t, panel)
}

/// Lets `panel` take files dropped on it, where files can be sent.
fn drops(s: &App, t: &Theme, panel: El) -> El {
    if !s.server().files_ready {
        return panel;
    }
    panel
        .on_drop_files(|s: &mut App, files: &[PathBuf], tx: &mut Tx| {
            s.ui.chat_drop = false;
            dispatch(s, tx, Message::ChatFiles(files.to_vec()));
        })
        .accepts_drag(|s: &App, _: &[PathBuf]| takes_files(s))
        .on_drop_hover(|s: &mut App, over, _: &mut Tx| s.ui.chat_drop = over)
        .children((s.ui.chat_drop && takes_files(s)).then(|| drop_target(t)))
}

// ---- files ----

/// Whether the chat takes files just now: on the backend's server, pointed at a conversation
/// that can be written to.
fn takes_files(s: &App) -> bool {
    let server = s.server();
    server.files_ready && !matches!(server.chat.target, Scope::Past(_))
}

/// The paperclip, where files can be sent: it picks files to add to the message.
fn attach(s: &App, t: &Theme, enabled: bool) -> Option<El> {
    s.server().files_ready.then(|| {
        icon_button(
            t,
            "chat-attach",
            &icons::PAPERCLIP,
            "Add files · kept 7 days",
            Variant::Ghost,
            (enabled && takes_files(s)).then_some(Message::ChatPickFiles),
        )
    })
}

/// A paste into the message box. Files copied in the file manager, or a picture with no text
/// beside it (a screenshot), wait in the box where files can be sent; anything else pastes as
/// text.
fn paste(s: &mut App, content: &rune::ClipboardContent, tx: &mut Tx) -> bool {
    if !takes_files(s) {
        return false;
    }
    if !content.files().is_empty() {
        dispatch(s, tx, Message::ChatFiles(content.files().to_vec()));
        return true;
    }
    // Office copies text with a picture of it: that pastes as the text.
    if let Some(image) = content.image()
        && content.text().trim().is_empty()
    {
        dispatch(s, tx, Message::ChatImage(Arc::from(image.png())));
        return true;
    }
    false
}

/// Over the chat while files are dragged onto it: dropped, they wait in the message box, to go
/// with the message.
fn drop_target(t: &Theme) -> El {
    el().key("chat-drop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .padding(8.0)
        .fill(t.canvas.alpha(0.88))
        .child(
            col()
                .w_full()
                .h_full()
                .center()
                .gap(6.0)
                .radius(radius::CARD)
                .fill(t.accent.alpha(if t.dark { 0.12 } else { 0.09 }))
                .border(1.5, t.accent.alpha(0.6))
                .child(icon(&icons::PAPERCLIP, 24.0).color(t.accent).a11y_hidden())
                .child(text("Drop to add").font(ty::HEADING).color(t.text))
                .child(
                    text("Sent with your message · kept 7 days")
                        .font(ty::CAPTION)
                        .color(t.muted),
                ),
        )
}

/// Whether a folder waits in the message box, which its count then doesn't call a file.
fn has_folder(s: &App) -> bool {
    let server = s.server();
    let mut waiting = server.chat.attached.iter();
    waiting.any(|&id| {
        server
            .staged
            .get(id)
            .is_some_and(|file| file.folder.is_some())
    })
}

/// The files and folders waiting in the message box, between who gets them and the field.
/// Nothing of them has left this computer: Send sends them with the text, and each can be taken
/// out first.
fn tray(s: &App, t: &Theme, k: &Kit, look: Look) -> Option<El> {
    let server = s.server();
    let files: Vec<&Staged> = server
        .chat
        .attached
        .iter()
        .filter_map(|&id| server.staged.get(id))
        .collect();
    if files.is_empty() {
        return None;
    }
    let several = files.len() > 1;
    let line = (several || !matches!(look, Look::Whole(_))).then(|| {
        let total = files.iter().map(|file| file.size).sum();
        let words = format!(
            "{} {} · {}",
            files.len(),
            match (has_folder(s), several) {
                (true, true) => "items",
                (true, false) => "folder",
                (false, true) => "files",
                (false, false) => "file",
            },
            chat_files::size_text(total)
        );
        let clear = several.then(|| {
            inline_button(
                t,
                "chat-unstage-all",
                "Remove All",
                "Take every file out of this message",
                Message::ChatUnstageAll,
            )
        });
        let open = look != Look::Folded;
        file_lists::line(t, Files::Waiting, open, [words, String::new()], clear)
    });
    let rows = files.iter().map(|file| staged(t, file)).collect();
    let list = file_lists::list(k, Files::Waiting, look, line, rows);
    Some(
        col()
            .key(Files::Waiting.key())
            .w_full()
            .px(4.0)
            .pb(2.0)
            .child(list),
    )
}

/// One file waiting in the message box: a picture's thumbnail or the kind's glyph, the name
/// with its extension in view, its size, and the button that takes it out. A folder says how many
/// files it holds as well, and that they go as a zip once they are counted.
fn staged(t: &Theme, file: &Staged) -> El {
    let size = chat_files::size_text(file.size);
    let size = match &file.folder {
        None => size,
        Some(held) => {
            let files = thousands(held.files);
            let files = format!("{files} {}", if held.files == 1 { "file" } else { "files" });
            match (held.counted, held.files) {
                (true, _) => format!("{files} · {size} · as a zip"),
                (false, 0) => "Counting its files".to_owned(),
                (false, _) => format!("Counting · {files} · {size}"),
            }
        }
    };
    let glyph = if file.folder.is_some() {
        &icons::FOLDER
    } else {
        file_card::glyph(chat_preview::Kind::of(&file.name))
    };
    let preview = el().key("thumb").size(32.0, 32.0).radius(4.0).a11y_hidden();
    let preview = match &file.thumbnail {
        Some(pixels) => preview.pixels_fit(pixels, rune::SurfaceFit::Fill),
        None => preview
            .fill(t.wash(0.06))
            .center()
            .child(icon(glyph, 16.0).color(t.muted)),
    };
    row()
        .key(format!("chat-staged-{}", file.id))
        .role("listitem")
        .label(format!("{}, {size}", file.name))
        .w_full()
        .h(file_lists::WAITING_ROW)
        .pl(6.0)
        .pr(2.0)
        .gap(8.0)
        .center_y()
        .child(preview)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(file_card::file_name(t, &file.name))
                .child(
                    text(size.clone())
                        .font(ty::CAPTION.features("'tnum' 1"))
                        .color(t.faint)
                        .truncate()
                        .shrink()
                        .min_w(0.0)
                        .help_when_truncated(size)
                        .a11y_hidden(),
                ),
        )
        .child(icon_button(
            t,
            "remove",
            &icons::X,
            "Remove",
            Variant::Ghost,
            Some(Message::ChatUnstage(file.id)),
        ))
}

/// The files on their way from this server's chat, oldest first.
fn uploads(s: &App, t: &Theme, k: &Kit, look: Look) -> Option<El> {
    let files = s.server().files.files();
    let rows = files.iter().map(|file| upload(t, file)).collect();
    let words = file_lists::sending(files);
    file_lists::over_box(t, k, Files::Sending, look, words, rows)
}

/// One file being sent: its name, how far it got or why it stopped, and what can be done.
fn upload(t: &Theme, file: &Outgoing) -> El {
    use chat_files::{State, size_text};
    let size = size_text(file.size);
    let (detail, ink, level) = match &file.state {
        State::Waiting => (format!("{size} · waiting"), t.faint, None),
        State::Zipping(done) => (
            format!("Zipping · {} of {size}", size_text(*done)),
            t.muted,
            Some(*done as f32 / file.size.max(1) as f32),
        ),
        State::Asking => (format!("{size} · starting"), t.faint, Some(0.0)),
        State::Sending { sent, speed } => {
            let mut detail = format!("{} of {size}", size_text(*sent));
            if let Some(speed) = speed {
                detail.push_str(&format!(" · {}/s", size_text(*speed as u64)));
            }
            (
                detail,
                t.muted,
                Some(*sent as f32 / file.size.max(1) as f32),
            )
        }
        State::Failed(why) => (why.clone(), t.fair, None),
        State::Held(why) => (file_lists::held(why), t.muted, None),
    };
    let id = file.id;
    let glyph = file_card::glyph(chat_preview::Kind::of(&file.name));
    let mut actions = row().key("actions").gap(2.0);
    match file.state {
        State::Failed(_) => {
            actions = actions.child(icon_button(
                t,
                "retry",
                &icons::ROTATE_CW,
                "Try again",
                Variant::Ghost,
                Some(Message::ChatFileRetry(id)),
            ));
        }
        State::Held(_) => {
            actions = actions.child(icon_button(
                t,
                "copy",
                &icons::LINK,
                "Copy link",
                Variant::Ghost,
                Some(Message::ChatFileCopy(id)),
            ));
        }
        _ => {}
    }
    actions = actions.child(icon_button(
        t,
        "stop",
        &icons::X,
        match file.state {
            State::Failed(_) | State::Held(_) => "Remove",
            State::Zipping(_) => "Stop zipping",
            _ => "Stop sending",
        },
        Variant::Ghost,
        Some(Message::ChatFileCancel(id)),
    ));
    row()
        .key(format!("chat-file-{id}"))
        .role("listitem")
        .label(file.name.clone())
        .w_full()
        .py(4.0)
        .gap(8.0)
        .center_y()
        .child(icon(glyph, 16.0).color(t.muted).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(file_card::file_name(t, &file.name))
                .child(
                    text(detail)
                        .font(ty::CAPTION.features("'tnum' 1"))
                        .color(ink)
                        .w_full()
                        .wrap(),
                )
                .children(level.map(|level| meter(t, "progress", level, t.accent))),
        )
        .child(actions)
}

/// What the history's scroll viewports are called, each with more after it ([`view`]).
const HISTORY: &str = "chat-scroll";
/// What a search found, which scrolls on its own: the history opens at its newest line again.
const FOUND: &str = "chat-found";

/// The scroll viewport of what the chat shows now. Each conversation of each server has its own,
/// and One Feed each way it is narrowed, so what you turn to starts at its newest line whatever
/// was read back before.
pub fn view(s: &App) -> String {
    let session = s.server();
    let chat = &session.chat;
    let one = |scope: &Scope| match scope {
        Scope::Channel => format!("room-{}", chat.here),
        Scope::Past(room) => format!("room-{room}"),
        Scope::Server => "server".to_owned(),
        Scope::Private(key) => format!("private-{key}"),
    };
    let what = match (s.chat_options.layout, &chat.filter) {
        (Layout::Tabs, _) if !chat.everything => one(&chat.target),
        (Layout::Tabs, _) | (_, Filter::All) => "all".to_owned(),
        (_, Filter::Channel) => "channels".to_owned(),
        (_, Filter::Server) => one(&Scope::Server),
        (_, Filter::Private) => "private".to_owned(),
        (_, Filter::Only(scope)) => one(scope),
    };
    format!("{HISTORY}-{}-{what}", session.id.0)
}

/// While you read back: how many lines came in since, as a control that jumps to the newest.
fn fresh(s: &App, t: &Theme, layout: Layout) -> Option<El> {
    let count = s.server().chat.unread_shown(layout);
    if !s.ui.chat_back || count == 0 || s.chat_finding() {
        return None;
    }
    let label = if count == 1 {
        "1 new message".to_owned()
    } else {
        format!("{count} new messages")
    };
    let view = view(s);
    Some(
        row()
            .pin(Some(0.0), None, Some(0.0), Some(8.0))
            .justify_center()
            .child(
                row()
                    .key("chat-fresh")
                    .role("button")
                    .label(label.clone())
                    .help("Jump to the newest message")
                    .h(24.0)
                    .px(10.0)
                    .gap(6.0)
                    .center_y()
                    .radius(12.0)
                    .fill(t.raised)
                    .border(1.0, t.hairline)
                    .focusable(true)
                    .cursor(rune::Cursor::Pointer)
                    .hover(t.wash(0.06))
                    .press(t.wash(0.10))
                    .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
                    .on_press(move |_: &mut App, tx: &mut Tx| tx.scroll_to_bottom(view.clone()))
                    .child(
                        icon(&icons::CHEVRON_DOWN, 12.0)
                            .color(t.muted)
                            .a11y_hidden(),
                    )
                    .child(text(label).font(ty::SMALL_STRONG).color(t.text)),
            ),
    )
}

// ---- while it is folded away ----

/// How far the chat's button and an arriving message stand in from the stage's corner.
const INSET: f32 = 12.0;
/// The button's frame on the stage's corner, as tall as a stream's bar beside it.
pub const BUTTON: f32 = 38.0;

/// The chat's name with what waits unread in it, for its button.
fn waiting_label(s: &App) -> String {
    let chat = &s.server().chat;
    match chat.unread_private() {
        1 => format!("1 private message · {KEYS}"),
        private @ 2.. => format!("{private} private messages · {KEYS}"),
        0 if chat.unread_public() > 0 => format!("New messages · {KEYS}"),
        0 => format!("Chat · {KEYS}"),
    }
}

/// Whether there is a server to chat on. One whose connection is coming back is: its chat stays
/// where it is until then, out of reach.
fn on_a_server(s: &App) -> bool {
    s.live() || (s.server().coming_back() && !s.server().stopping)
}

/// The button that opens the chat, or folds it, wearing what waits unread while it is folded: a
/// count for private messages, a dot for the rest.
pub fn opener(s: &App, t: &Theme, plain: Variant) -> El {
    let chat = &s.server().chat;
    let private = chat.unread_private();
    let open = !s.chat_options.hidden;
    let there = on_a_server(s);
    let button = icon_button(
        t,
        "chat-button",
        &icons::MESSAGE,
        if open {
            format!("Fold the chat away · {KEYS}")
        } else {
            waiting_label(s)
        },
        if open { Variant::Active } else { plain },
        there.then_some(Message::ChatOpen(!open)),
    );
    let button = if there && !open {
        button.on_press(|s: &mut App, tx: &mut Tx| {
            s.ui.chat_opened = Some(Instant::now());
            dispatch(s, tx, Message::ChatOpen(true));
        })
    } else {
        button
    };
    if open || (private == 0 && chat.unread_public() == 0) {
        return button;
    }
    button.child(if private > 0 {
        badge(t, private, t.private)
            .key("chat-waiting")
            .absolute(15.0, -3.0)
            .border(1.5, t.canvas)
            .a11y_hidden()
    } else {
        el().key("chat-waiting")
            .absolute(18.0, 3.0)
            .size(9.0, 9.0)
            .radius(4.5)
            .fill(t.accent)
            .border(1.5, t.canvas)
            .a11y_hidden()
    })
}

/// The chat's button on the stage's corner, while the chat is folded. `up` is whether it shows
/// anyway: on an empty stage, and over a picture along with the stream's bar. Otherwise only
/// something unread keeps it there, and in full screen only what was written to you.
pub fn corner_button(s: &App, t: &Theme, up: bool) -> Option<El> {
    let chat = &s.server().chat;
    let waits =
        chat.unread_private() > 0 || (chat.unread_public() > 0 && !super::streams::fullscreen(s));
    // A message that just arrived stands in its place.
    let shown = s.chat_options.hidden && on_a_server(s) && !peeking(s) && (up || waits);
    shown.then(|| {
        super::streams::frosted(
            t,
            super::streams::holds_overlays(
                "chat",
                row().center().child(opener(s, t, Variant::Floating)),
            ),
        )
        .key("chat-corner")
        .pin(None, None, Some(INSET), Some(INSET))
        .size(BUTTON, BUTTON)
        .radius(radius::CARD)
        .transition(Transition::opacity())
    })
}

/// Whether a message that just arrived stands on the stage's corner.
fn peeking(s: &App) -> bool {
    s.chat_folded() && s.ui.chat_toast.is_some() && in_view(s)
}

/// A message that just arrived while the chat is folded away, on the corner where the chat will
/// open: pressed, it is answered there. It goes again by itself.
fn peek(s: &App, t: &Theme, stage: f32) -> Option<El> {
    if !peeking(s) {
        return None;
    }
    let toast = s.ui.chat_toast.as_ref()?;
    let wide = width(stage);
    // Beside a lone stream's bar where there is room, otherwise above it.
    let up = if stage / 2.0 > wide + INSET + 320.0 {
        INSET
    } else {
        2.0 * INSET + BUTTON
    };
    let mut line = super::streams::frosted(t, arrived(t, &toast.entry))
        .key("chat-peek")
        .pin(None, None, Some(INSET), Some(up))
        .w(wide)
        .radius(radius::CARD)
        .box_shadow(shadow(0.0, 6.0, 20.0, Color::BLACK.alpha(0.30)))
        .transition(Transition::opacity().combined(Transition::offset(0.0, 8.0)));
    // A private one wears a violet edge.
    if toast.entry.scope.is_private() {
        line = line.outline(1.0, 0.0, t.private.alpha(0.5));
    }
    Some(line)
}

/// What a line says where there is no room for a card: a file as its name and size, and an
/// opened card as what it was. Their cards are the open chat's.
fn in_words(entry: &Entry) -> String {
    if let Some(unboxed) = crate::monster::Unboxed::parse(&entry.text) {
        let rarity = unboxed.rarity.name();
        let article = if rarity.starts_with(['A', 'E', 'I', 'O', 'U']) {
            "an"
        } else {
            "a"
        };
        format!(
            "opened {article} {rarity} card: {} · #{}",
            unboxed.flavour, unboxed.number
        )
    } else if let Some(shared) = Shared::parse(&entry.text) {
        format!("{} · {}", shared.name, shared.size)
    } else {
        entry.text.clone()
    }
}

/// A line [`in_words`], after `lead`, the name of whoever wrote it where that isn't said
/// elsewhere. A file's name is its link.
fn spoken(t: &Theme, entry: &Entry, lead: &str) -> El {
    let ink = if entry.scope.is_private() {
        t.private
    } else if entry.own {
        t.muted
    } else {
        t.text
    };
    let mut spans = Vec::new();
    let mut words = String::new();
    if !lead.is_empty() {
        spans.push(Span::new(0, lead.len()).color(ink).weight(640.0));
        words = format!("{lead}  ");
    }
    let start = words.len();
    words.push_str(&in_words(entry));
    let words = if let Some(shared) = Shared::parse(&entry.text) {
        let file = start..start + shared.name.len();
        let link = Span::new(file.start, file.end)
            .color(t.accent)
            .underline(t.accent.alpha(0.45));
        spans.push(link);
        rich(words, spans)
            .link(Link::new(file, shared.link))
            .on_link(super::open_link)
    } else {
        let found = chat::links(&words);
        linked(t, words, found, spans)
    };
    words.color(t.text).wrap().wrap_anywhere().w_full()
}

/// An arrived message as a screen reader says it.
fn announced(entry: &Entry) -> String {
    format!("{}: {}", entry.from, in_words(entry))
}

/// Whether a message that arrives has the stage's corner to show on.
pub fn in_view(s: &App) -> bool {
    super::home::stage_showing(s)
}

/// Under the pointer a message that just arrived stays; let go of, it stays a moment longer
/// rather than vanish under the pointer.
fn hold_toast(s: &mut App, inside: bool, tx: &mut Tx) {
    s.ui.chat_toast_hover = inside;
    if !inside && let Some(toast) = &mut s.ui.chat_toast {
        toast.until = toast.until.max(Instant::now() + ChatToast::AFTER_HOVER);
        tx.wake_after(ChatToast::AFTER_HOVER);
    }
}

/// A message that just arrived, as one line: where it was sent, who, and what it says. Pressed,
/// it is answered there.
fn arrived(t: &Theme, entry: &Entry) -> El {
    let place = match &entry.scope {
        Scope::Channel | Scope::Past(_) => channel_label(&entry.place),
        Scope::Server => "Server".to_owned(),
        Scope::Private(_) => "to you".to_owned(),
    };
    let answer = col()
        .key("chat-peek-answer")
        .role("button")
        .label(format!("Answer {}", entry.from))
        .help("Answer here")
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 4.0, t.accent.alpha(0.7))
        .on_press(send(Message::Chat(Action::Open(entry.scope.clone()))))
        .child(text(place).font(ty::CAPTION).color(tint(t, &entry.scope)))
        .child(spoken(t, entry, &entry.from).font(ty::CHAT).max_lines(3));
    row()
        .role("status")
        .label(announced(entry))
        .live_region(rune::LiveRegion::Polite)
        .pl(12.0)
        .pr(4.0)
        .py(8.0)
        .gap(4.0)
        .items_start()
        .on_hover_change(hold_toast)
        .child(answer)
        .child(
            icon_button(
                t,
                "chat-peek-dismiss",
                &icons::CLOSE,
                "Close",
                Variant::Ghost,
                Some(Message::Chat(Action::DismissToast)),
            )
            .mt(-5.0),
        )
}

/// A message that arrived while the stage was out of view (behind Settings, or on a page of
/// its own), on a notice card: who, where it was sent, and what it says. Pressed anywhere, as
/// on Reply, it opens the chat there. A private one wears the violet edge. With the stage in
/// view it shows there instead.
pub fn toast(s: &App, t: &Theme) -> Option<El> {
    if in_view(s) {
        return None;
    }
    let entry = &s.ui.chat_toast.as_ref()?.entry;
    let color = tint(t, &entry.scope);
    let (label, glyph) = match &entry.scope {
        Scope::Channel | Scope::Past(_) => (channel_label(&entry.place), None),
        Scope::Server => ("Server".to_owned(), Some(&icons::GLOBE)),
        Scope::Private(_) => ("to you".to_owned(), Some(&icons::USER)),
    };
    let top = row()
        .w_full()
        .gap(10.0)
        .items_start()
        .child(avatar(&entry.from, 28.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(
                            text(entry.from.clone())
                                .font(ty::BODY_STRONG)
                                .color(t.text)
                                .truncate_fade()
                                .min_w(0.0),
                        )
                        .child(tag(label, glyph, color)),
                )
                .child(spoken(t, entry, "").font(ty::BODY).max_lines(4)),
        )
        .child(
            icon_button(
                t,
                "chat-toast-close",
                &icons::CLOSE,
                "Close",
                Variant::Ghost,
                Some(Message::Chat(Action::DismissToast)),
            )
            .mt(-4.0)
            .mr(-6.0),
        );
    let open = Message::Chat(Action::Open(entry.scope.clone()));
    let actions = row().w_full().justify_end().child(button(
        t,
        "chat-toast-reply",
        "Reply",
        None,
        Variant::Secondary,
        Some(open.clone()),
    ));
    let mut card = notices::card(t, "chat-toast", announced(entry))
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.04))
        .on_background_press(send(open))
        .on_hover_change(hold_toast)
        .child(top)
        .child(actions);
    if entry.scope.is_private() {
        card = card.outline(1.0, 0.0, t.private.alpha(0.5));
    }
    Some(card)
}

/// A layout with a short made-up conversation in it, to choose from. Nothing in it responds.
fn sample(t: &Theme, k: &Kit, layout: Layout, tab_bar: TabBar) -> El {
    let entries = chat::demo();
    let (target, peers) = match layout {
        Layout::Tabs => (
            Scope::Channel,
            vec![("mara", "Mara", 2), ("ines", "Ines", 0)],
        ),
        Layout::Feed => (Scope::Channel, vec![("mara", "Mara", 0)]),
    };
    let head = Head {
        channel: "Lobby",
        target: &target,
        filter: &Filter::All,
        everything: false,
        feed: layout == Layout::Feed,
        peers,
        past: Vec::new(),
        unread_channel: 0,
        unread_server: 0,
        server_talk: false,
        drafts: Vec::new(),
        tab_bar,
        roomy: false,
        large: false,
        offline: Vec::new(),
        strip: None,
    };
    let feed = layout == Layout::Feed;
    let style = Lines {
        tagged: feed,
        tabs: !feed,
        here: 0,
        me: "",
        previews: None,
        cards: true,
        pointed: None,
        found: false,
        large: false,
    };
    let shown: Vec<&Entry> = entries
        .iter()
        .filter(|entry| match layout {
            Layout::Tabs => entry.scope == target,
            // Enough to show your channel and a private conversation.
            Layout::Feed => matches!(entry.id, 1 | 3 | 4),
        })
        .collect();
    let mut places = Places::of(&style, &shown);
    let mut lines = Vec::new();
    for entry in shown {
        let line = line(t, k, &style, entry, false, None, None);
        places.add(t, &style, entry, None, line, &mut lines);
    }
    let field = row()
        .w_full()
        .h(34.0)
        .pl(if feed { 4.0 } else { 10.0 })
        .pr(10.0)
        .gap(6.0)
        .center_y()
        .children(feed.then(|| channel_mark(t)))
        .child(
            text(match &target {
                Scope::Private(key) => format!("Message {}", head.peer_name(key)),
                _ => format!("Message #{}", head.channel),
            })
            .font(ty::BODY)
            .color(t.faint)
            .truncate_fade()
            .grow(1.0)
            .min_w(0.0),
        )
        .child(icon(&icons::SEND, 15.0).color(t.faint));
    col()
        .w_full()
        .h_full()
        .fill(t.canvas)
        .child(match layout {
            Layout::Tabs => tabs(t, &head),
            Layout::Feed => filters(t, &head),
        })
        .child(divider(t))
        .child(history(
            t,
            k,
            lines,
            &format!("chat-sample-{layout:?}"),
            "",
            false,
        ))
        .child(send_box(t, None, None, field, t.hairline))
        .inert()
        .a11y_hidden()
}

/// The two layouts side by side, each a card with its name and what it is over a sample; the
/// chosen one is ringed. Used by Settings › Chat.
pub fn layout_choice(s: &App, t: &Theme, k: &Kit) -> El {
    const KEY: &str = "chat-layouts";
    let current = s.chat_options.layout;
    // Short enough that the names and what is under the samples are in view together.
    let roomy = rune::memo::layout_size(KEY).is_none_or(|[wide, _]| wide >= 560.0);
    let tall = if roomy { 210.0 } else { 150.0 };
    row()
        .key(KEY)
        .w_full()
        // The chosen card's outline lies around it, and a page cuts off what is above its top.
        .py(1.0)
        .gap(12.0)
        .role("radiogroup")
        .label("Chat layout")
        .children(Layout::ALL.into_iter().map(|layout| {
            let selected = layout == current;
            let mark = el()
                .size(16.0, 16.0)
                .radius(8.0)
                .center()
                .mt(1.0)
                .a11y_hidden();
            let mark = if selected {
                mark.fill(t.accent)
                    .child(icon(&icons::CHECK, 11.0).color(t.on_accent))
            } else {
                mark.border(1.5, t.faint)
            };
            let mut card = col()
                .key(format!("chat-layout-{layout:?}"))
                .role("radio")
                .label(layout.title())
                .checked(selected)
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .padding(8.0)
                .gap(8.0)
                .radius(radius::CARD)
                .fill(t.surface)
                .border(1.0, if selected { t.accent } else { t.hairline })
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .hover(t.wash(0.04))
                .press(t.wash(0.08))
                .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
                .motion(motion::QUICK)
                .on_press(send(Message::Chat(Action::Layout(layout))))
                .child(
                    row()
                        .w_full()
                        // Beside a line that wraps, the other card's sample still ends level.
                        .grow(1.0)
                        .px(4.0)
                        .pt(4.0)
                        .gap(10.0)
                        .items_start()
                        .child(mark)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(
                                    text(layout.title())
                                        .font(ty::BODY_STRONG)
                                        .color(if selected { t.text } else { t.muted }),
                                )
                                .child(
                                    text(layout.detail())
                                        .font(ty::SMALL)
                                        .color(t.muted)
                                        .wrap()
                                        .w_full(),
                                ),
                        ),
                )
                .child(
                    el().w_full()
                        .h(tall)
                        .radius(radius::CONTROL)
                        .clip_rounded(radius::CONTROL)
                        .border(1.0, t.hairline)
                        .child(sample(t, k, layout, s.chat_options.tab_bar)),
                );
            if selected {
                card = card.outline(1.0, 0.0, t.accent);
            }
            card
        }))
}
