//! The lines of a conversation: who said what and when, pokes, days, and a line's menu.

use std::collections::HashMap;
use std::ops::Range;

use rune::{Color, El, Icon, Link, Span, TextStyle, Tx, col, el, icon, rich, row, text};
use rune_kit::{Kit, MenuItem};

use super::super::dispatch::{dispatch, send};
use super::super::rail::person_colour;
use super::super::theme::{Theme, radius, ty};
use super::super::{file_card, icons, menus};
use super::composer::inline_button;
use super::places::Reach;
use super::{BADGE, TIME, on};
use crate::chat::{self, Action, Entry, Kind, Scope};
use crate::chat_preview::{Previews, Shared};
use crate::{App, Message};

pub(super) fn tint(t: &Theme, scope: &Scope) -> Color {
    match scope {
        Scope::Channel | Scope::Past(_) => t.accent,
        // Neutral: amber is the connection's.
        Scope::Server => t.muted,
        Scope::Private(_) => t.private,
    }
}

pub(super) fn avatar(name: &str, size: f32) -> El {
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
pub(super) fn tag(label: String, glyph: Option<&'static Icon>, color: Color) -> El {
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
pub(super) fn channel_label(name: &str) -> String {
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
    said(t, id, content.to_owned(), found, named, pointed)
        .font(ty::CHAT)
        .color(color)
        .wrap()
        .wrap_anywhere()
        .w_full()
        .selectable(true)
}

/// `content` of line `id` with its links, each underlined only while it is the one `pointed` at.
fn said(
    t: &Theme,
    id: u64,
    content: String,
    found: Vec<Range<usize>>,
    spans: Vec<Span>,
    pointed: Option<&str>,
) -> El {
    let ink = |address: &str| {
        let under = if pointed == Some(address) { 0.8 } else { 0.0 };
        t.accent.alpha(under)
    };
    linked_with(t, content, found, spans, ink).on_link_hover(move |s: &mut App, address, _, _| {
        s.ui.chat_link = address.map(|address| (id, address.to_owned()));
    })
}

/// `content` with the web addresses at `found` drawn as links that open in the browser: in
/// `accent`, underlined. `spans` style the rest.
pub fn linked(t: &Theme, content: String, found: Vec<Range<usize>>, spans: Vec<Span>) -> El {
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
    words.on_link(super::super::tasks::open_link)
}

fn time(t: &Theme, entry: &Entry) -> El {
    text(entry.time.clone()).font(TIME).color(t.faint)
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
fn poke_line(
    t: &Theme,
    entry: &Entry,
    reach: Option<Reach>,
    large: bool,
    pointed: Option<&str>,
) -> El {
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
            said(t, entry.id, note, found, vec![whole], pointed)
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

/// What the line between two days of a conversation says: Today, Yesterday, or the date.
pub(super) fn day_words(day: chrono::NaiveDate, today: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    match (today - day).num_days() {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ if day.year() == today.year() => day.format("%a, %-d %b").to_string(),
        _ => day.format("%-d %b %Y").to_string(),
    }
}

/// A line across a conversation with a few words on it: where a day starts, or what is new.
pub(super) fn day_line(t: &Theme, key: String, label: String) -> El {
    let rule = || el().grow(1.0).h(1.0).fill(t.hairline).a11y_hidden();
    row()
        .key(key)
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
pub(super) fn carries_on(before: Option<&Entry>, entry: &Entry) -> bool {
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
pub(super) const PLACE_GAP: f32 = 14.0;

pub(super) const FIRST_GAP: f32 = 2.0;

/// Under a heading, where the line down the side stands (below the middle of the heading's
/// glyph) and how far in the ground of what was said starts.
pub(super) const RAIL: f32 = 5.0;

pub(super) const INDENT: f32 = 10.0;

/// What a line of the large chat has over and under it, tinted or not.
const LARGE_PY: f32 = 1.5;

/// How far the ground of a line that has one reaches past its words.
pub(super) const LINE_PAD: f32 = 8.0;

/// The widest a paragraph gets in the large chat, and a file's or an opened can's card.
const WORDS: f32 = 880.0;

const CARD: f32 = 420.0;

/// What the lines of one history share.
pub(super) struct Lines<'a> {
    /// They are the large chat's: a line's time follows the name, as its end is far away.
    pub(super) large: bool,
    /// Conversations are mixed: the lines stand under the places they were said in (`Places`).
    pub(super) tagged: bool,
    /// The layout is Tabs, where a heading opens the conversation's own tab.
    pub(super) tabs: bool,
    /// The channel you are in.
    pub(super) here: u64,
    /// Your name, to mark where a line names you.
    pub(super) me: &'a str,
    /// A file's line draws as its card with these; samples, without them, draw it as text.
    pub(super) previews: Option<&'a Previews>,
    /// Somebody's opened card draws as one, with the Monster page on, and else as its words.
    pub(super) cards: bool,
    /// The web address under the pointer, and the line it is in.
    pub(super) pointed: Option<&'a (u64, String)>,
    /// A search found them, and each offers to show it where it was said.
    pub(super) found: bool,
    /// You are on the server, so why a line can't be sent again is known.
    pub(super) live: bool,
}

/// One line of the history: who and when, and under it what they said. There are no portraits:
/// the names are what tells people apart here, and the width goes to the words. One that goes
/// `on` from the line above leaves out who said it.
pub(super) fn line(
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
    let pointed = lines
        .pointed
        .filter(|(id, _)| *id == entry.id)
        .map(|(_, address)| address.as_str());
    if entry.kind == Kind::Poke {
        return poke_line(t, entry, reach, lines.large, pointed)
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
        (Some(unboxed), _) => as_card(super::super::monster::unboxed_card(t, &unboxed)),
        (None, Some((previews, shared))) => as_card(file_card::card(t, k, previews, &shared)),
        (None, None) => {
            let ink = if unsent { t.muted } else { t.said() };
            let me = if entry.mention { lines.me } else { "" };
            let words = body(t, entry.id, &entry.text, ink, me, pointed);
            if lines.large {
                words.max_w(WORDS)
            } else {
                words
            }
        }
    };
    let not_sent = unsent.then(|| not_sent(t, lines, entry, reach == Some(Reach::Write)));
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
        .children(not_sent);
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
    if unsent {
        // For the keyboard: the Menu key opens what can be done about it.
        line = line
            .radius(radius::ROW)
            .focusable(true)
            .focus_ring(2.0, 0.0, t.accent.alpha(0.7));
    }
    line
}

/// `line`, which a search led to, on the ground of one that names you for a moment. It reaches
/// past the words like that ground does, where the line has no room of its own (`padded`), so
/// nothing moves for it.
pub(super) fn marked(t: &Theme, line: El, padded: bool) -> El {
    let (x, y) = if padded {
        (0.0, 0.0)
    } else {
        (-LINE_PAD, -3.0)
    };
    line.child(
        el().key("found")
            .pin(Some(y), Some(x), Some(y), Some(x))
            .radius(radius::ROW)
            .fill(t.accent.alpha(if t.dark { 0.16 } else { 0.12 }))
            .a11y_hidden(),
    )
}

/// Under a line the server turned away: that nobody got it, and while it can go now, the way to
/// send it again. Otherwise why it can't.
fn not_sent(t: &Theme, lines: &Lines, entry: &Entry, again: bool) -> El {
    let id = entry.id;
    let why = match &entry.scope {
        _ if again || !lines.live => None,
        Scope::Private(_) => Some(format!("· {} isn't on the server", entry.place)),
        Scope::Channel | Scope::Past(_) => Some("· you left this channel".to_owned()),
        Scope::Server => None,
    };
    row()
        .w_full()
        .pt(2.0)
        .gap(if why.is_some() { 4.0 } else { 8.0 })
        .center_y()
        .child(text("Not sent").font(ty::SMALL_STRONG).color(t.fair))
        .children(why.map(|why| {
            text(why.clone())
                .font(ty::SMALL)
                .color(t.muted)
                .truncate_fade()
                .shrink()
                .min_w(0.0)
                .help_when_truncated(why)
        }))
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
pub(super) fn line_menu(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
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
                poke.description(super::super::members::DENIED)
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
