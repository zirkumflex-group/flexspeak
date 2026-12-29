//! The places lines were said in: the headings over them, and where each one leads.

use std::collections::HashMap;

use rune::{Color, El, col, el, icon, row, text};

use super::super::dispatch::send;
use super::super::icons;
use super::super::theme::{Theme, ty};
use super::lines::{FIRST_GAP, INDENT, LINE_PAD, Lines, PLACE_GAP, RAIL, channel_label, tint};
use crate::chat::{Action, Entry, Kind, Scope};
use crate::{App, Message};

/// What can be done with the person at the other end of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reach {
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
    pub(super) fn on_line<'a>(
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

    pub(super) fn help(self, name: &str) -> String {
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
/// conversation: in Tabs its own tab, in One Feed by pointing the message box there, or for a
/// channel you have left by showing it alone.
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
        Scope::Channel if !lines.tabs && entry.room == lines.here => {
            format!("Message {}", channel_label(&entry.place))
        }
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
        .radius(4.0)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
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
pub(super) struct Places<'a> {
    on: bool,
    /// The line whose heading the next one may stand under.
    pub(super) under: Option<&'a Entry>,
}

impl<'a> Places<'a> {
    pub(super) fn of(lines: &Lines, shown: &[&Entry]) -> Self {
        let elsewhere = |entry: &&Entry| {
            entry.kind != Kind::Poke && !(entry.scope == Scope::Channel && entry.room == lines.here)
        };
        Self {
            on: lines.tagged && shown.iter().any(elsewhere),
            under: None,
        }
    }

    /// Whether the lines stand under places, each with room of its own beside its words.
    pub(super) fn on(&self) -> bool {
        self.on
    }

    pub(super) fn add(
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
