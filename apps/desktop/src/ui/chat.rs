//! Text chat: the column beside the stage, the chat over the stage while hidden, the pop-up for a
//! message that arrives then, and the samples setup and Settings choose a layout from.
//!
//! One colour per place, everywhere: the channel is the accent, the server `fair`'s amber and
//! a private message `private`'s violet. Pokes are history, not chat: a faded line with a bell.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use rune::{
    Color, El, Icon, Link, ScrollSpec, Span, TextStyle, Transition, Tx, col, el, icon, rich, row,
    text,
};
use rune_kit::{Kit, Menu, MenuItem, Placement, TextInput, context_menu};

use super::home::tile_colour;
use super::theme::{Theme, motion, radius, shadow, size, ty};
use super::widgets::{Variant, button, divider, icon_button, meter};
use super::{ChatToast, HoverList, dispatch, file_card, icons, notices, send};
use crate::chat::{self, Action, Entry, Filter, Kind, Layout, Scope, TabBar};
use crate::chat_files::{self, Outgoing, Staged};
use crate::chat_preview::{self, Previews, Shared};
use crate::{App, Message};

/// The window has to be this wide to dock the column; narrower, the chat opens over the stage.
pub const MIN_DOCK_WINDOW: f32 = 1000.0;

/// The window width the column docks at: `MIN_DOCK_WINDOW`, plus the server rail's width while
/// the rail shows, so the stage keeps the same room either way.
pub fn dock_window(s: &App) -> f32 {
    if s.rail_sessions().count() >= 2 {
        MIN_DOCK_WINDOW + super::home::RAIL
    } else {
        MIN_DOCK_WINDOW
    }
}
/// Lines drawn at once. Show Earlier Messages, above the oldest, draws as many again.
pub const SHOWN: usize = 300;

const BADGE: TextStyle = TextStyle::new(10.5, 650.0).features("'tnum' 1");
const TIME: TextStyle = TextStyle::new(11.0, 400.0).features("'tnum' 1");

/// The column's width beside the stage.
pub fn width(s: &App) -> f32 {
    (s.window_size.0 * 0.3).clamp(280.0, 340.0)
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
        .fill(tile_colour(name))
        .child(
            text(chat::initial(name))
                .font(TextStyle::new((size * 0.42).round(), 650.0))
                .color(Color::WHITE),
        )
        .a11y_hidden()
}

/// The server's own face where a person's initial would be: a globe on the server's tint.
fn server_avatar(t: &Theme, size: f32) -> El {
    el().size(size, size)
        .radius(size / 2.0)
        .center()
        .fill(t.muted.alpha(0.16))
        .child(icon(&icons::GLOBE, (size * 0.54).round()).color(t.muted))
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

/// A small tinted tag: where a line went.
fn tag(label: String, glyph: Option<&'static Icon>, color: Color) -> El {
    row()
        .h(18.0)
        .px(7.0)
        .gap(4.0)
        .center()
        .radius(radius::PILL)
        .fill(color.alpha(0.14))
        .children(glyph.map(|glyph| icon(glyph, 11.0).color(color).a11y_hidden()))
        .child(text(label).font(ty::SMALL_STRONG).color(color))
}

/// What the channel is called in a tab, a tag or the message box.
fn channel_label(name: &str) -> String {
    if name.is_empty() {
        "#Channel".to_owned()
    } else {
        format!("#{name}")
    }
}

/// A line's text, with its web addresses as links that open in the browser, and `me`, the
/// places that name you, in strong `accent`.
fn body(t: &Theme, content: &str, color: Color, me: &str) -> El {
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
    linked(t, content.to_owned(), found, named)
        .font(ty::BODY)
        .color(color)
        .wrap()
        .wrap_anywhere()
        .w_full()
        .selectable(true)
}

/// `content` with the web addresses at `found` drawn as links that open in the browser: in
/// `accent`, underlined. `spans` style the rest.
pub(super) fn linked(
    t: &Theme,
    content: String,
    found: Vec<Range<usize>>,
    mut spans: Vec<Span>,
) -> El {
    spans.extend(found.iter().map(|range| {
        Span::new(range.start, range.end)
            .color(t.accent)
            .underline(t.accent.alpha(0.45))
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
    words.on_link(|_: &mut App, url: &str, tx: &mut Tx| {
        // Anything but a web address is refused there, and nothing opens.
        let _ = tx.open_url(url);
    })
}

fn time(t: &Theme, entry: &Entry) -> El {
    text(entry.time.clone()).font(TIME).color(t.faint)
}

/// The tag One Feed puts on a line. Pressing it points the message box there; a line from a
/// channel you have left opens that channel's history.
fn place_tag(t: &Theme, entry: &Entry, here: u64) -> El {
    let color = tint(t, &entry.scope);
    let (label, glyph) = match &entry.scope {
        Scope::Channel | Scope::Past(_) => (channel_label(&entry.place), None),
        Scope::Server => ("Server".to_owned(), Some(&icons::GLOBE)),
        Scope::Private(_) if entry.own => (format!("to {}", entry.place), Some(&icons::USER)),
        Scope::Private(_) => ("to you".to_owned(), Some(&icons::USER)),
    };
    let target = if entry.scope == Scope::Channel && entry.room != here {
        Scope::Past(entry.room)
    } else {
        entry.scope.clone()
    };
    tag(label, glyph, color)
        .key(format!("chat-tag-{}", entry.id))
        .role("button")
        .help("Write here")
        .cursor(rune::Cursor::Pointer)
        .hover(color.alpha(0.10))
        .on_press(send(Message::Chat(Action::Target(target))))
}

/// A poke, kept as history: a bell where the avatar would be, faint text, the note in italics
/// with its web addresses as links, as a line's are.
fn poke_line(t: &Theme, entry: &Entry) -> El {
    let (words, name) = if entry.own {
        (format!("You poked {}", entry.place), 0..3)
    } else {
        (format!("{} poked you", entry.from), 0..entry.from.len())
    };
    let mut lines = col().grow(1.0).min_w(0.0).gap(1.0).child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                rich(
                    words,
                    vec![Span::new(name.start, name.end).weight(600.0).color(t.muted)],
                )
                .font(ty::SMALL)
                .color(t.faint)
                .truncate_fade()
                .min_w(0.0),
            )
            .child(time(t, entry)),
    );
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
    row()
        .key(format!("chat-{}", entry.id))
        .role("listitem")
        .w_full()
        .gap(9.0)
        .items_start()
        .opacity(0.85)
        .child(
            el().w(26.0)
                .h(16.0)
                .center()
                .child(icon(&icons::BELL_RING, 14.0).color(t.faint))
                .a11y_hidden(),
        )
        .child(lines)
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
        .gap(8.0)
        .center_y()
        .child(rule())
        .child(text(label).font(ty::CAPTION).color(t.faint).a11y_hidden())
        .child(rule())
}

/// One line of the history. `me` is your name, to mark where a line that names you does. A
/// file's line draws as its card where `previews` are given; samples draw it as text. A line a
/// search `found` offers to show it where it was said.
#[allow(clippy::too_many_arguments)]
fn line(
    t: &Theme,
    k: &Kit,
    entry: &Entry,
    layout: Layout,
    here: u64,
    me: &str,
    previews: Option<&Previews>,
    found: bool,
) -> El {
    let show = found.then(|| {
        inline_button(
            t,
            &format!("chat-{}-show", entry.id),
            "Show",
            "Show it in the conversation",
            Message::Chat(Action::Show(entry.id)),
        )
    });
    if entry.kind == Kind::Poke {
        return poke_line(t, entry).children(show);
    }
    // Your own lines are told apart quietly: the name in `muted`, then "you".
    let mut name = text(entry.from.clone())
        .font(ty::BODY_STRONG)
        .color(if entry.own { t.muted } else { t.text })
        .truncate_fade()
        .min_w(0.0);
    // Someone else's name opens the private chat with them: with whoever wrote the line, not
    // whoever has the name now. A line kept from before writers were has nobody to open.
    if !entry.own && (entry.scope.is_private() || !entry.who.is_empty()) {
        let help = format!("Message {}", entry.from);
        name = name
            .key(format!("chat-{}-from", entry.id))
            .role("button")
            .label(help.clone())
            .help(help)
            .cursor(rune::Cursor::Pointer)
            .on_press(send(Message::Chat(Action::MessageFrom(entry.id))));
    }
    let mut meta = row().w_full().gap(6.0).center_y().child(name);
    if entry.own {
        meta = meta.child(text("you").font(ty::CAPTION).color(t.faint));
    }
    if layout == Layout::Feed {
        meta = meta.child(place_tag(t, entry, here));
    }
    meta = meta.child(time(t, entry));
    if let Some(show) = show {
        meta = meta.child(el().grow(1.0)).child(show);
    }
    let id = entry.id;
    let mut line = row()
        .key(format!("chat-{}", entry.id))
        .on_secondary_press(move |s: &mut App, point: rune::PointerPress, _: &mut Tx| {
            s.ui.chat_line_menu = Some((id, point));
        })
        .role("listitem")
        .w_full()
        .gap(9.0)
        .items_start()
        .child(match entry.kind {
            Kind::Notice => server_avatar(t, 26.0),
            _ => avatar(&entry.from, 26.0),
        })
        .child(col().grow(1.0).min_w(0.0).gap(1.0).child(meta).child(
            match (
                crate::monster::Unboxed::parse(&entry.text),
                previews.zip(Shared::parse(&entry.text)),
            ) {
                (Some(unboxed), _) => super::monster::unboxed_card(t, &unboxed),
                (None, Some((previews, shared))) => file_card::card(t, k, previews, &shared),
                (None, None) => body(t, &entry.text, t.text, if entry.mention { me } else { "" }),
            },
        ));
    // In the feed a private line sits on a tint, so it can't pass for channel talk. A line
    // that names you sits on the accent's, in either layout.
    let card = if layout == Layout::Feed && entry.scope.is_private() {
        Some(t.private.alpha(if t.dark { 0.10 } else { 0.07 }))
    } else if entry.mention {
        Some(t.accent.alpha(if t.dark { 0.12 } else { 0.09 }))
    } else {
        None
    };
    if let Some(fill) = card {
        line = line.px(8.0).py(7.0).radius(8.0).fill(fill);
    }
    line
}

/// Right-clicking a message line: write to its sender, copy its text or its link.
fn line_menu(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let Some((id, point)) = s.ui.chat_line_menu else {
        return;
    };
    let Some(entry) = s.server().chat.entries().find(|entry| entry.id == id) else {
        return;
    };
    let mut menu = context_menu("chat-line-menu", el(), Some(point))
        .min_width(180.0)
        .on_close(|s: &mut App| s.ui.chat_line_menu = None);
    if s.chat_sender(entry).is_some() {
        menu = menu.item(
            MenuItem::new(format!("Message {}", entry.from))
                .icon(&icons::MESSAGE)
                .on_select_tx(move |s: &mut App, tx: &mut Tx| {
                    s.ui.chat_line_menu = None;
                    dispatch(s, tx, Message::Chat(Action::MessageFrom(id)));
                }),
        );
    }
    let copy = |label: &str, value: String| {
        MenuItem::new(label.to_owned()).on_select_tx(move |s: &mut App, tx: &mut Tx| {
            s.ui.chat_line_menu = None;
            tx.copy(value.clone());
        })
    };
    menu = menu.item(copy("Copy text", entry.text.clone()));
    if let Some(link) = chat::links(&entry.text).into_iter().next() {
        menu = menu.item(copy("Copy link", chat::address(&entry.text[link])));
    }
    let _ = menu.build(k, layer);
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

/// What the column's top bar and message box show, for the real chat and the samples alike.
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
    /// Conversations with unsent text put aside, whose tabs say so.
    drafts: Vec<&'a Scope>,
    tab_bar: TabBar,
    /// Whether the bar ends in the button that hides the column.
    hide: bool,
    /// Where the side-by-side tabs lie; none in an inert sample.
    strip: Option<&'a crate::ui::ChatStrip>,
}

impl<'a> Head<'a> {
    fn of(s: &'a App, hide: bool) -> Self {
        let session = s.server();
        let chat = &session.chat;
        Self {
            channel: session
                .state
                .current
                .as_ref()
                .map_or("", |channel| channel.name.as_str()),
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
            // One Feed has one box, so nothing waits per conversation there.
            drafts: match s.chat_options.layout {
                Layout::Tabs => chat.parked().collect(),
                Layout::Feed => Vec::new(),
            },
            tab_bar: s.chat_options.tab_bar,
            hide,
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

/// Over the history's top corner while the pointer is on the chat: the bar has no room to spare
/// beside its tabs, and Ctrl+F opens the search without it.
fn search_button(s: &App, t: &Theme) -> Option<El> {
    if !s.ui.chat_hover || s.server().chat.searching {
        return None;
    }
    let button = icon_button(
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
    );
    // Opaque: lines scroll beneath it.
    Some(
        el().key("chat-search-corner")
            .pin(None, Some(8.0), Some(12.0), None)
            .radius(radius::CONTROL)
            .fill(t.raised)
            .border(1.0, t.hairline)
            .transition(Transition::opacity())
            .child(button),
    )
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
        .h(size::PANEL_HEADER)
        .pl(8.0)
        .pr(6.0)
        .gap(4.0)
        .center_y()
        .child(el().grow(1.0).min_w(0.0).child(input))
        .child(hide_button(t))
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

fn hide_button(t: &Theme) -> El {
    icon_button(
        t,
        "chat-hide",
        &icons::PANEL_RIGHT_CLOSE,
        if cfg!(target_os = "macos") {
            "Hide chat · ⇧⌘C"
        } else {
            "Hide chat · Ctrl+Shift+C"
        },
        Variant::Ghost,
        Some(Message::Chat(Action::Toggle)),
    )
}

/// The hide button's twin on the chat over the stage: docks the column beside it.
fn dock_button(t: &Theme) -> El {
    icon_button(
        t,
        "chat-dock",
        &icons::PANEL_RIGHT,
        if cfg!(target_os = "macos") {
            "Dock chat · ⇧⌘C"
        } else {
            "Dock chat · Ctrl+Shift+C"
        },
        Variant::Ghost,
        Some(Message::Chat(Action::Toggle)),
    )
}

/// The bar both layouts share: what leads scrolls sideways, the hide button stays put.
fn bar(t: &Theme, strip: El, head: &Head) -> El {
    bar_with(t, scrolling(strip), head, None)
}

/// A tab's height in the bar.
const TAB_HEIGHT: f32 = 30.0;

/// The key of the bar's sideways viewport.
const STRIP: &str = "chat-bar-strip";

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

/// The bar around a prepared strip, with an optional mark before the hide or dock button.
fn bar_with(t: &Theme, strip: El, head: &Head, mark: Option<El>) -> El {
    row()
        .key("chat-bar")
        .w_full()
        .h(size::PANEL_HEADER)
        .pl(8.0)
        .pr(6.0)
        .gap(4.0)
        .center_y()
        .child(strip)
        .children(mark)
        .children(head.hide.then(|| hide_button(t)))
}

/// Side by side: the plain wheel scrolls the tabs too, and a mark at the end counts what's
/// unread in tabs out of sight; pressing it brings the first of them into view.
fn side_by_side(t: &Theme, head: &Head, strip: El, tabs: &[(String, u32, bool)]) -> El {
    let Some(place) = head.strip else {
        return bar(t, strip, head);
    };
    let strip = strip.on_layout(|s: &mut App, rect| s.ui.chat_strip.content = rect);
    let viewport = scrolling(strip)
        .on_layout(|s: &mut App, rect| s.ui.chat_strip.bar = rect)
        .on_wheel(|s: &mut App, wheel: rune::WheelEvent, tx: &mut Tx| {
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
            .on_press(move |_: &mut App, tx: &mut Tx| tx.scroll_into_view(first.clone()))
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
    bar_with(t, viewport, head, mark)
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

/// One tab. The open one is underlined in its place's colour; a private one or a left channel's
/// can be closed. A left channel's is fainter: it is there to read.
fn tab(t: &Theme, head: &Head, lead: El, label: &str, scope: Scope, unread: u32) -> El {
    let selected = head.on(&scope);
    // Unsent text put aside there: a pencil, so it isn't forgotten.
    let draft = !selected && head.drafts.contains(&&scope);
    let color = tint(t, &scope);
    let key = tab_key(&scope);
    let close = match &scope {
        Scope::Private(key) => Some(Action::ClosePeer(key.clone())),
        Scope::Past(id) => Some(Action::ClosePast(*id)),
        Scope::Channel | Scope::Server => None,
    };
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
        .child(
            text(label.to_owned())
                .font(if selected { ty::BODY_STRONG } else { ty::BODY })
                .color(if selected {
                    color
                } else if unread > 0 {
                    t.text
                } else {
                    rest
                })
                .max_w(96.0)
                .truncate_fade(),
        );
    if draft {
        tab = tab.child(icon(&icons::PENCIL, 11.0).color(t.faint).a11y_hidden());
    }
    if unread > 0 {
        tab = tab.child(badge(t, unread, color));
    }
    if selected {
        if let Some(close) = close {
            tab = tab.child(
                el().key(format!("{key}-close"))
                    .role("button")
                    .label("Close this conversation")
                    .help("Close this conversation")
                    .size(16.0, 16.0)
                    .center()
                    .radius(4.0)
                    .cursor(rune::Cursor::Pointer)
                    .hover(t.wash(0.10))
                    .child(icon(&icons::X, 11.0).color(t.muted).a11y_hidden())
                    .on_press(send(Message::Chat(close))),
            );
        }
        tab.child(underline(color))
    } else {
        tab.focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.06))
            .press(t.wash(0.10))
            .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
            .on_press(send(Message::Chat(Action::Target(scope))))
    }
}

/// The mark under the open tab, on the bar's own hairline.
fn underline(color: Color) -> El {
    let drop = (size::PANEL_HEADER - TAB_HEIGHT) / 2.0;
    el().pin(Some(8.0), None, Some(8.0), Some(-drop))
        .h(2.0)
        .radius(1.0)
        .fill(color)
        .a11y_hidden()
}

/// A tab's leading glyph, in its place's colour while open.
fn glyph(t: &Theme, glyph: &'static Icon, scope: &Scope, open: bool) -> El {
    let rest = if matches!(scope, Scope::Past(_)) {
        t.faint
    } else {
        t.muted
    };
    icon(glyph, 14.0)
        .color(if open { tint(t, scope) } else { rest })
        .a11y_hidden()
}

/// The tab at the far left that shows every conversation together again.
fn all_tab(t: &Theme, selected: bool) -> El {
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
        .child(
            icon(&icons::LAYOUT_GRID, 14.0)
                .color(if selected { t.text } else { t.muted })
                .a11y_hidden(),
        )
        .child(
            text("All")
                .font(if selected { ty::BODY_STRONG } else { ty::BODY })
                .color(if selected { t.text } else { t.muted }),
        );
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
        .child(all_tab(t, head.everything));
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

/// One tab that stands for a kind of conversation. It shows the open one of its kind, and a
/// chevron when pointing at it lists the others.
#[allow(clippy::too_many_arguments)]
fn group_tab(
    t: &Theme,
    list: List,
    lead: El,
    label: &str,
    color: Color,
    selected: bool,
    unread: u32,
    more: bool,
    press: Action,
) -> El {
    let ink = if selected {
        color
    } else if unread > 0 {
        t.text
    } else {
        t.muted
    };
    let mut tab = row()
        .key(list.key())
        .role("tab")
        .label(label.to_owned())
        .checked(selected)
        .h(TAB_HEIGHT)
        .px(7.0)
        .gap(5.0)
        .center_y()
        .shrink()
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
        .child(
            // The bar never scrolls: names shorten, the channel's first, so the count and
            // chevron always show.
            text(label.to_owned())
                .font(if selected { ty::BODY_STRONG } else { ty::BODY })
                .color(ink)
                .max_w(96.0)
                .truncate_fade()
                .shrink()
                .min_w(if matches!(list, List::Channels) {
                    0.0
                } else {
                    36.0
                }),
        );
    if unread > 0 {
        tab = tab.child(badge(t, unread, color));
    }
    if more {
        tab = tab
            .child(icon(&icons::CHEVRON_DOWN, 11.0).color(ink).a11y_hidden())
            .help("Point here to see them all")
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
        .child(all_tab(t, head.everything))
        .child(group_tab(
            t,
            List::Channels,
            glyph(t, &icons::HASH, &Scope::Channel, channel_open),
            channel,
            t.accent,
            channel_open,
            head.unread_channels(),
            !head.past.is_empty(),
            Action::Target(Scope::Channel),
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
            List::People,
            lead,
            open.unwrap_or("People"),
            t.private,
            open.is_some(),
            head.unread_private(),
            head.peers.len() > 1 || open.is_none(),
            Action::People,
        ));
    }
    let strip = row()
        .key(STRIP)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .clip_rounded(0.0)
        .child(strip.shrink());
    bar_with(t, strip, head, None)
}

/// The pointer came onto or left a list's tab or the list itself.
fn hover_list(s: &mut App, tx: &mut Tx, list: List, inside: bool) {
    s.ui.chat_lists[list as usize].hover(Instant::now(), |peek| peek.strip = inside);
    HoverList::WAKE
        .into_iter()
        .for_each(|wake| tx.wake_after(wake));
}

/// One row of a list: what it leads with, a name, a note, unsent text, and what's unread.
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
) -> El {
    let color = tint(t, &scope);
    let draft = !chosen && head.drafts.contains(&&scope);
    let mut row = row()
        .key(format!("{}-row{index}", list.key()))
        .role("menuitemradio")
        .label(if draft {
            format!("{name}, unsent text")
        } else {
            name.to_owned()
        })
        .checked(chosen)
        .w_full()
        .h(30.0)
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
            s.ui.chat_lists[list as usize] = HoverList::default();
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
        );
    if draft {
        row = row.child(icon(&icons::PENCIL, 11.0).color(t.faint).a11y_hidden());
    }
    if unread > 0 {
        row = row.child(badge(t, unread, color));
    }
    if chosen {
        row = row.child(icon(&icons::CHECK, 13.0).color(color).a11y_hidden());
    }
    row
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
        )
    };
    let people = |start: usize| {
        head.peers
            .iter()
            .enumerate()
            .map(move |(index, (key, name, unread))| {
                let scope = Scope::Private((*key).to_owned());
                let (chosen, press) = (on(&scope), press(&scope));
                list_row(
                    t,
                    head,
                    list,
                    start + index,
                    avatar(name, 16.0),
                    name,
                    "",
                    scope,
                    chosen,
                    *unread,
                    press,
                )
            })
    };
    match list {
        List::Channels => std::iter::once(channel(0))
            .chain(
                head.past
                    .iter()
                    .enumerate()
                    .map(|(index, (id, name, unread))| {
                        let scope = Scope::Past(*id);
                        let (chosen, press) = (on(&scope), press(&scope));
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
                        )
                    }),
            )
            .collect(),
        List::People => people(0).collect(),
        // Where a message can go: never a channel you have left.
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
            )))
            .chain(people(2))
            .collect(),
    }
}

/// The lists that are open, each hung from its tab (or, for the message box's, above it). They
/// go on the layer above the column, so call this after the column is placed.
fn lists(s: &App, t: &Theme, layer: &mut Vec<El>) {
    let now = Instant::now();
    let head = Head::of(s, false);
    let tabs = s.chat_options.layout == Layout::Tabs;
    let grouped = head.tab_bar == TabBar::Grouped;
    let (window_w, window_h) = s.window_size;
    // Until its tab has been laid out, a list hangs from where the chat starts.
    let column = if s.chat_docked() {
        window_w - width(s)
    } else {
        window_w - OVER_EDGE - width(s)
    };
    for list in List::ALL {
        let shown = match list {
            List::Channels => grouped && !head.past.is_empty(),
            List::People => grouped && !head.peers.is_empty(),
            List::SendTo => head.feed,
        };
        if !shown || !s.ui.chat_lists[list as usize].open(now) {
            continue;
        }
        // In One Feed a group's rows narrow the stream; in Tabs they open the conversation.
        let rows = list_rows(t, &head, list, !tabs && list != List::SendTo);
        let wide = 232.0_f32.min(width(s) - 16.0);
        let anchor = rune::memo::layout(list.key());
        let left = anchor
            .map_or(column + 8.0, |rect| rect[0])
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
            .gap(1.0)
            .radius(radius::CARD)
            .fill(t.raised)
            .border(1.0, t.hairline)
            .box_shadow(shadow(0.0, 8.0, 24.0, Color::BLACK.alpha(0.4)))
            .transition(Transition::opacity().combined(Transition::offset(0.0, -4.0)))
            .on_hover_change(move |s: &mut App, inside, tx: &mut Tx| {
                s.ui.chat_lists[list as usize].hover(Instant::now(), |peek| peek.card = inside);
                HoverList::WAKE
                    .into_iter()
                    .for_each(|wake| tx.wake_after(wake));
            })
            .children(rows);
        layer.push(match list {
            // Above the message box, growing upwards.
            List::SendTo => {
                let top = anchor.map_or(window_h - size::FOOTER - 84.0, |rect| rect[1]);
                card.pin(Some(left), None, None, Some(window_h - top + 4.0))
            }
            _ => {
                let bottom = anchor.map_or(size::HEADER + size::PANEL_HEADER - 4.0, |rect| {
                    rect[1] + rect[3]
                });
                card.absolute(left, bottom + 6.0)
            }
        });
    }
}

/// One of One Feed's chips. `list` gives it a chevron and the list that opens under the pointer.
#[allow(clippy::too_many_arguments)]
fn chip(
    t: &Theme,
    key: &str,
    label: &str,
    glyph: Option<&'static Icon>,
    selected: bool,
    unread: (u32, Color),
    list: Option<List>,
    press: Action,
) -> El {
    let ink = if selected { t.canvas } else { t.muted };
    let mut chip = row()
        .key(key.to_owned())
        .role("radio")
        .label(label.to_owned())
        .checked(selected)
        .h(22.0)
        .px(9.0)
        .gap(4.0)
        .center()
        .radius(radius::PILL)
        .fill(if selected { t.text } else { t.raised })
        .motion(motion::QUICK)
        .children(glyph.map(|glyph| icon(glyph, 11.0).color(ink).a11y_hidden()))
        .child(
            text(label.to_owned())
                .font(ty::SMALL_STRONG)
                .color(ink)
                .max_w(110.0)
                .truncate_fade(),
        );
    if unread.0 > 0 && !selected {
        chip = chip.child(badge(t, unread.0, unread.1));
    }
    if let Some(list) = list {
        chip = chip
            .child(icon(&icons::CHEVRON_DOWN, 10.0).color(ink).a11y_hidden())
            .help("Point here to pick one")
            .on_hover_change(move |s: &mut App, inside, tx: &mut Tx| {
                hover_list(s, tx, list, inside)
            });
    }
    // A chip with a list stays pressable while chosen: pressing it widens back to its kind.
    if !selected || list.is_some() {
        chip = chip
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.06))
            .press(t.wash(0.10))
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

/// One Feed: chips that narrow the stream. Side by side there is one per kind. Grouped, the
/// channel and people chips also list each channel and person, to narrow to just one.
fn filters(t: &Theme, head: &Head) -> El {
    let channel = channel_label(head.channel);
    let grouped = head.tab_bar == TabBar::Grouped;
    let mut strip = row()
        .role("radiogroup")
        .label("Show")
        .h_full()
        .gap(6.0)
        .center_y();
    for filter in Filter::ALL {
        let selected = *head.filter == filter;
        let key = format!("chat-filter-{filter:?}");
        let chip = match filter {
            Filter::All => chip(
                t,
                &key,
                "All",
                None,
                selected,
                (0, t.accent),
                None,
                Action::Filter(filter),
            ),
            Filter::Channel if grouped => {
                // Narrowed to one channel, the chip carries its name.
                let (label, one) = match head.filter {
                    Filter::Only(Scope::Channel) => (channel.clone(), true),
                    Filter::Only(Scope::Past(id)) => (channel_label(head.past_name(*id)), true),
                    _ => ("Channels".to_owned(), false),
                };
                chip(
                    t,
                    List::Channels.key(),
                    &label,
                    None,
                    selected || one,
                    (head.unread_channels(), t.accent),
                    (!head.past.is_empty()).then_some(List::Channels),
                    Action::Filter(filter),
                )
            }
            Filter::Channel => chip(
                t,
                &key,
                &channel,
                None,
                selected,
                // The chip shows every channel's lines, the ones you left included.
                (head.unread_channels(), t.accent),
                None,
                Action::Filter(filter),
            ),
            Filter::Server => chip(
                t,
                &key,
                "Server",
                Some(&icons::GLOBE),
                selected,
                (head.unread_server, t.muted),
                None,
                Action::Filter(filter),
            ),
            Filter::Private if grouped => {
                let (label, one) = match head.filter {
                    Filter::Only(Scope::Private(key)) => (head.peer_name(key), true),
                    _ => ("People", false),
                };
                chip(
                    t,
                    List::People.key(),
                    label,
                    Some(&icons::USER),
                    selected || one,
                    (head.unread_private(), t.private),
                    (head.peers.len() > 1 || (one && !head.peers.is_empty()))
                        .then_some(List::People),
                    Action::Filter(filter),
                )
            }
            Filter::Private => chip(
                t,
                &key,
                "Private",
                Some(&icons::USER),
                selected,
                (head.unread_private(), t.private),
                None,
                Action::Filter(filter),
            ),
            Filter::Only(_) => continue,
        };
        strip = strip.child(chip);
    }
    bar(t, strip, head)
}

/// The lines, newest at the foot, following new ones while scrolled there.
fn history(t: &Theme, k: &Kit, lines: Vec<El>, key: &str, empty: &str) -> El {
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
    // Lines that arrive while you read back stay unread until you are at the foot again.
    if key == HISTORY {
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
    k.scroll_bar(
        list.scroll(ScrollSpec { stick_bottom: true })
            .scroll_edge_fade(14.0)
            .child(
                // A short conversation rests on the message box, as the newest line always does.
                col()
                    .key("chat-lines")
                    .w_full()
                    .grow(1.0)
                    .justify_end()
                    .px(14.0)
                    .py(10.0)
                    .gap(10.0)
                    .children(lines),
            ),
    )
}

/// What the message box says while empty, and whether it can send.
fn prompt(s: &App, head: &Head) -> (String, bool) {
    match head.target {
        Scope::Channel | Scope::Server => ("Write a message".to_owned(), true),
        Scope::Private(key) if s.private_target(key).is_some() => {
            ("Write a message".to_owned(), true)
        }
        Scope::Private(key) => (
            format!("{} isn’t on the server", head.peer_name(key)),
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
            "everyone in the channel",
        ),
        Scope::Server => (
            icon(&icons::GLOBE, 13.0).color(color).a11y_hidden(),
            "Server",
            "everyone on the server",
        ),
        Scope::Private(key) => (
            avatar(head.peer_name(key), 16.0),
            head.peer_name(key),
            "only the two of you",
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
        .h(26.0)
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

/// The message box's frame: who it goes to above, the files waiting to go with the message,
/// and the field below.
fn send_box(t: &Theme, to: El, tray: Option<El>, field: El, edge: Color) -> El {
    el().key("chat-composer")
        .w_full()
        .px(12.0)
        .pt(4.0)
        .pb(12.0)
        .child(
            col()
                .w_full()
                .radius(8.0)
                .fill(t.recess)
                .border(1.0, edge)
                .motion(motion::QUICK)
                // One field: the recipient heads it, with no rule splitting it in two.
                .child(to)
                .children(tray)
                .child(field),
        )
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

/// The message box. Who gets the message is named above the field; in One Feed that line also
/// chooses it, listing the places when pointed at or pressed.
fn composer(s: &App, t: &Theme, k: &Kit, head: &Head) -> El {
    let feed = head.feed;
    let everything = head.everything;
    let (mut placeholder, enabled) = prompt(s, head);
    let chat = &s.server().chat;
    let files = chat.attached.len();
    // With files waiting, the text is optional: they can go on their own.
    if files > 0 && enabled {
        placeholder = "Add a message".to_owned();
    }
    let ready = enabled && (!chat.draft.trim().is_empty() || files > 0);
    // Up to five lines: Enter sends, Shift+Enter starts a new line.
    let mut editor = rune::text_input(&s.ui.chat_input, ty::BODY)
        .key("input")
        .w_full()
        .color(t.text)
        .placeholder(placeholder.clone(), t.faint)
        .caret(t.text, k.selection())
        .label(placeholder.clone())
        .disabled(!enabled);
    if enabled {
        editor = editor
            .on_edit(|s: &mut App| &mut s.ui.chat_input)
            .on_input_change(|s: &mut App, tx: &mut Tx| {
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
                // Over the stage, Escape then puts the chat's box away.
                if key.key == rune::Key::Escape && !s.chat_docked() && s.ui.chat_box_open() {
                    dispatch(s, tx, Message::ChatBox(false));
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
    let field = row()
        .role("textbox")
        .w_full()
        .pl(10.0)
        .pr(3.0)
        .gap(6.0)
        .layer_opacity(if enabled { 1.0 } else { 0.5 })
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .pt(4.0)
                .pb(9.0)
                .child(rune::auto_grow(editor, 1, 5)),
        )
        .child(side.children(attach(s, t, enabled)).child(icon_button(
            t,
            "chat-send",
            &icons::SEND,
            send_help(files),
            Variant::Ghost,
            ready.then_some(Message::Chat(Action::Send)),
        )));
    let mut to = recipient(t, head);
    if feed {
        let list = List::SendTo;
        to = to
            .role("button")
            .label("Choose who gets this")
            .help("Choose who gets this")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .hover(t.wash(0.04))
            .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
            .on_hover_change(move |s: &mut App, inside, tx: &mut Tx| {
                hover_list(s, tx, list, inside)
            })
            .on_press(move |s: &mut App| s.ui.chat_lists[list as usize].press())
            .child(icon(&icons::CHEVRON_UP, 12.0).color(t.faint).a11y_hidden());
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
    send_box(t, to, tray(s, t, k), field, edge)
}

/// The send arrow's tooltip and name, which counts the files it sends.
fn send_help(files: usize) -> String {
    let key = if cfg!(target_os = "macos") {
        "Return"
    } else {
        "Enter"
    };
    match files {
        0 => format!("Send · {key}"),
        1 => format!("Send With 1 File · {key}"),
        n => format!("Send With {n} Files · {key}"),
    }
}

/// The chat: bar, history and message box, on `fill`.
fn panel(s: &App, t: &Theme, k: &Kit) -> El {
    let layout = s.chat_options.layout;
    let chat = &s.server().chat;
    let head = Head::of(s, true);
    let finding = s.chat_finding();
    let today = chrono::Local::now().date_naive();
    // Rebuilt only when a line arrives or the view changes, not with every meter reading.
    let lines = rune::memo(
        "chat-history",
        (
            chat.version,
            &chat.target,
            &chat.filter,
            chat.everything,
            layout,
            today,
            t,
            s.previews.version,
            finding.then_some(&chat.query),
            chat.earlier,
        ),
        || {
            // Tabs' All tab draws lines as the feed does, each tagged with where it went.
            // What a search found comes from everywhere, so it is tagged as well.
            let style = if head.feed || finding {
                Layout::Feed
            } else {
                Layout::Tabs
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
            for entry in &shown[skip..] {
                if entry.day != day {
                    day = entry.day;
                    lines.push(day_line(t, day, today));
                }
                lines.push(line(
                    t,
                    k,
                    entry,
                    style,
                    chat.here,
                    &chat.me,
                    Some(&s.previews),
                    finding,
                ));
            }
            history(
                t,
                k,
                lines,
                if finding { FOUND } else { HISTORY },
                match (style, &chat.target) {
                    _ if finding => "No messages match",
                    (Layout::Tabs, Scope::Past(_)) => "Nothing was said here",
                    (Layout::Tabs, _) => "No messages here yet",
                    (Layout::Feed, _) => "No messages yet",
                },
            )
        },
    );
    let panel = col()
        .key("chat")
        .role("group")
        .label("Chat")
        .on_hover_change(|s: &mut App, hovering, _| s.ui.chat_hover = hovering)
        .h_full()
        .child(match layout {
            _ if chat.searching => search_bar(s, t, k),
            Layout::Tabs => tabs(t, &head),
            Layout::Feed => filters(t, &head),
        })
        .child(divider(t))
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(lines)
                .children(fresh(s, t, layout))
                .children(search_button(s, t)),
        )
        .children(uploads(s, t, k))
        .children(file_card::downloads(s, t))
        .child(composer(s, t, k, &head));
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
        .fill(t.surface.alpha(0.88))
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

/// How tall the files waiting in the message box grow before they scroll: three and a bit, so
/// the field and some of the conversation stay in a small window. Two and a bit while files
/// on their way are listed too, which then grow only to `UPLOADS_SHARED`.
const TRAY_HEIGHT: f32 = 136.0;
const TRAY_SHARED: f32 = 92.0;
const UPLOADS_SHARED: f32 = 128.0;

/// The files waiting in the message box, between who gets them and the field. Nothing of them
/// has left this computer: Send sends them with the text, and each can be taken out first.
fn tray(s: &App, t: &Theme, k: &Kit) -> Option<El> {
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
    let mut tray = col().key("chat-attached").w_full().px(4.0).pb(2.0);
    if files.len() > 1 {
        let total = files.iter().map(|file| file.size).sum();
        tray = tray.child(
            row()
                .key("summary")
                .w_full()
                .h(24.0)
                .pl(6.0)
                .pr(2.0)
                .gap(6.0)
                .center_y()
                .child(
                    text(format!(
                        "{} files · {}",
                        files.len(),
                        chat_files::size_text(total)
                    ))
                    .font(ty::CAPTION.features("'tnum' 1"))
                    .color(t.faint)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate_fade(),
                )
                .child(inline_button(
                    t,
                    "chat-unstage-all",
                    "Remove All",
                    "Take every file out of this message",
                    Message::ChatUnstageAll,
                )),
        );
    }
    Some(
        tray.child(
            k.scroll_bar(
                col()
                    .key("chat-attached-scroll")
                    .role("list")
                    .label("Files to send")
                    .w_full()
                    .max_h(if server.files.files().is_empty() {
                        TRAY_HEIGHT
                    } else {
                        TRAY_SHARED
                    })
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .scroll_edge_fade(8.0)
                    .children(files.iter().map(|file| staged(t, file))),
            ),
        ),
    )
}

/// One file waiting in the message box: a picture's thumbnail or the kind's glyph, the name
/// with its extension in view, its size, and the button that takes it out.
fn staged(t: &Theme, file: &Staged) -> El {
    let size = chat_files::size_text(file.size);
    let preview = el().key("thumb").size(32.0, 32.0).radius(4.0).a11y_hidden();
    let preview = match &file.thumbnail {
        Some(pixels) => preview.pixels_fit(pixels, rune::SurfaceFit::Fill),
        None => preview
            .fill(t.wash(0.06))
            .center()
            .child(icon(file_card::glyph(chat_preview::Kind::of(&file.name)), 16.0).color(t.muted)),
    };
    row()
        .key(format!("chat-staged-{}", file.id))
        .role("listitem")
        .label(format!("{}, {size}", file.name))
        .w_full()
        .h(40.0)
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
                    text(size)
                        .font(ty::CAPTION.features("'tnum' 1"))
                        .color(t.faint)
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

/// How tall the list of files on their way grows before it scrolls: about four files, so the
/// message box and some of the conversation stay in a small window.
const UPLOADS_HEIGHT: f32 = 200.0;

/// The files on their way from this server's chat, over the message box, oldest first, under a
/// hairline that keeps them apart from what was said.
fn uploads(s: &App, t: &Theme, k: &Kit) -> Option<El> {
    let files = s.server().files.files();
    let height = if s.server().chat.attached.is_empty() {
        UPLOADS_HEIGHT
    } else {
        UPLOADS_SHARED
    };
    (!files.is_empty()).then(|| {
        col()
            .key("chat-files")
            .w_full()
            .px(12.0)
            .pt(8.0)
            .child(divider(t).mb(4.0))
            .child(
                k.scroll_bar(
                    col()
                        .key("chat-files-scroll")
                        .role("list")
                        .label("Files being sent")
                        .w_full()
                        .max_h(height)
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .scroll_edge_fade(8.0)
                        .children(files.iter().map(|file| upload(t, file))),
                ),
            )
    })
}

/// One file being sent: its name, how far it got or why it stopped, and what can be done.
fn upload(t: &Theme, file: &Outgoing) -> El {
    use chat_files::{State, size_text};
    let size = size_text(file.size);
    let (detail, ink, level) = match &file.state {
        State::Waiting => (format!("{size} · waiting"), t.faint, None),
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
        State::Held(why) => (format!("{why} Copy its link to share it."), t.muted, None),
    };
    let id = file.id;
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
    let done = matches!(file.state, State::Failed(_) | State::Held(_));
    actions = actions.child(icon_button(
        t,
        "stop",
        &icons::X,
        if done { "Remove" } else { "Stop sending" },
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
        .child(icon(&icons::FILE_TEXT, 16.0).color(t.muted).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(file.name.clone())
                        .font(ty::SMALL_STRONG)
                        .color(t.text)
                        .truncate(),
                )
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

/// The history's scroll viewport.
const HISTORY: &str = "chat-scroll";
/// What a search found, which scrolls on its own: the history opens at its newest line again.
const FOUND: &str = "chat-found";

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
                    .on_press(|_: &mut App, tx: &mut Tx| tx.scroll_to_bottom(HISTORY))
                    .child(
                        icon(&icons::CHEVRON_DOWN, 12.0)
                            .color(t.muted)
                            .a11y_hidden(),
                    )
                    .child(text(label).font(ty::SMALL_STRONG).color(t.text)),
            ),
    )
}

/// The column docked beside the stage, when there is room and it isn't hidden.
pub fn column(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    s.chat_docked().then(|| {
        lists(s, t, layer);
        line_menu(s, k, layer);
        panel(s, t, k).w(width(s)).fill(t.surface)
    })
}

// ---- over the stage ----

/// How far the hidden chat stands above the foot of the stage, clear of a stream's own bar.
const OVER_BAR: f32 = 76.0;
/// How far it stands in from the stage's right edge.
const OVER_EDGE: f32 = 12.0;
/// The lines the box over the stage shows; fewer in a short window.
const OVER_LINES: usize = 5;

/// The title bar's chat button, there while the column is hidden: it opens the chat over the
/// stage's corner and wears what is unread, a count for private messages and a dot for the rest.
pub fn title_button(s: &App, t: &Theme) -> El {
    let chat = &s.server().chat;
    let private = chat.unread_private();
    let public = chat.unread_public() > 0;
    let open = s.ui.chat_box_open();
    let help = match private {
        1 => "Chat · 1 private message".to_owned(),
        2.. => format!("Chat · {private} private messages"),
        _ if public => "Chat · new messages".to_owned(),
        _ => "Chat".to_owned(),
    };
    let button = icon_button(
        t,
        "chat-button",
        &icons::MESSAGE,
        help,
        if open {
            Variant::Active
        } else {
            Variant::Ghost
        },
        // Coming back from a dropped connection there is nobody to write to.
        s.live().then_some(Message::ChatBox(!open)),
    );
    if private > 0 {
        button.child(
            badge(t, private, t.private)
                .key("chat-button-count")
                .absolute(15.0, -3.0)
                .border(2.0, t.canvas)
                .h(20.0)
                .min_w(20.0)
                .radius(10.0)
                .a11y_hidden(),
        )
    } else if public {
        button.child(
            el().key("chat-button-dot")
                .absolute(18.0, 3.0)
                .size(9.0, 9.0)
                .radius(4.5)
                .fill(t.accent)
                .border(1.5, t.canvas)
                .a11y_hidden(),
        )
    } else {
        button
    }
}

/// A line over a picture: who in strong, then what they said, in one paragraph. A file reads
/// as its name and size, the name its link, and an opened card as what it was: their cards are
/// the docked column's.
fn spoken(t: &Theme, entry: &Entry) -> El {
    let name = Span::new(0, entry.from.len())
        .color(if entry.scope.is_private() {
            t.private
        } else if entry.own {
            t.muted
        } else {
            t.text
        })
        .weight(640.0);
    let words = if let Some(unboxed) = crate::monster::Unboxed::parse(&entry.text) {
        rich(
            format!(
                "{}  opened a {} card: {} · #{}",
                entry.from,
                unboxed.rarity.name(),
                unboxed.flavour,
                unboxed.number
            ),
            vec![name],
        )
    } else if let Some(shared) = Shared::parse(&entry.text) {
        let start = entry.from.len() + 2;
        let file = start..start + shared.name.len();
        let link = Span::new(file.start, file.end)
            .color(t.accent)
            .underline(t.accent.alpha(0.45));
        rich(
            format!("{}  {} · {}", entry.from, shared.name, shared.size),
            vec![name, link],
        )
        .link(Link::new(file, shared.link))
        .on_link(|_: &mut App, url: &str, tx: &mut Tx| {
            let _ = tx.open_url(url);
        })
    } else {
        let content = format!("{}  {}", entry.from, entry.text);
        let found = chat::links(&content);
        linked(t, content, found, vec![name])
    };
    words
        .font(ty::BODY)
        .color(t.text)
        .wrap()
        .wrap_anywhere()
        .w_full()
}

/// What floats over the stage's corner: frosted as a stream's bar is, so it reads over any
/// picture.
fn frosted(t: &Theme, e: El) -> El {
    super::streams::frosted(t, e)
        .radius(radius::CARD)
        .transition(Transition::opacity().combined(Transition::offset(0.0, 6.0)))
}

/// Whether the hidden chat lives over the stage's corner just now: the stage is in view and the
/// column isn't docked beside it.
pub fn over_stage(s: &App) -> bool {
    super::home::stage_showing(s) && !s.chat_docked()
}

/// The hidden chat, over the corner of the stage. A message that arrives shows there as one
/// line and goes again by itself; answered, or opened with the title bar's button, the last
/// lines stand there over a message box until it is closed. `foot` is what lies under the
/// stage: the status bar, or nothing in full screen.
pub fn over(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>, foot: f32) {
    if !over_stage(s) {
        return;
    }
    let place = |e: El| {
        e.pin(None, None, Some(OVER_EDGE), Some(foot + OVER_BAR))
            .w(width(s))
    };
    if s.ui.chat_box_open() {
        let head = Head::of(s, false);
        layer.push(place(over_box(s, t, k, &head, foot)));
        if s.chat_options.layout == Layout::Tabs {
            conversations(s, &head).build_overlay(k, layer);
        }
        lists(s, t, layer);
    } else if let Some(toast) = &s.ui.chat_toast {
        layer.push(place(over_line(t, &toast.entry)));
    }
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
/// it is answered there. A private one wears the violet edge.
fn over_line(t: &Theme, entry: &Entry) -> El {
    let place = match &entry.scope {
        Scope::Channel | Scope::Past(_) => channel_label(&entry.place),
        Scope::Server => "Server".to_owned(),
        Scope::Private(_) => "to you".to_owned(),
    };
    let answer = col()
        .key("chat-over-answer")
        .role("button")
        .label(format!("Answer {}", entry.from))
        .help("Answer here")
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2.0, 4.0, t.accent.alpha(0.7))
        .on_press(send(Message::Chat(Action::Reply(entry.scope.clone()))))
        .child(text(place).font(ty::CAPTION).color(tint(t, &entry.scope)))
        .child(spoken(t, entry).max_lines(3));
    let mut line = frosted(t, row())
        .key("chat-over-line")
        .role("status")
        .label(format!("{}: {}", entry.from, entry.text))
        .live_region(rune::LiveRegion::Polite)
        .pl(12.0)
        .pr(4.0)
        .py(9.0)
        .gap(4.0)
        .items_start()
        .on_hover_change(hold_toast)
        .child(answer)
        .child(
            icon_button(
                t,
                "chat-over-dismiss",
                &icons::CLOSE,
                "Close",
                Variant::Ghost,
                Some(Message::Chat(Action::DismissToast)),
            )
            .mt(-5.0),
        );
    if entry.scope.is_private() {
        line = line.outline(1.0, 0.0, t.private.alpha(0.5));
    }
    line
}

/// The chat's box: the last lines over the message box, with the way to dock the column where
/// the window has room for it. Tabs' conversations are in its title.
fn over_box(s: &App, t: &Theme, k: &Kit, head: &Head, foot: f32) -> El {
    let chat = &s.server().chat;
    let (window_w, window_h) = s.window_size;
    let shown = chat.shown(s.chat_options.layout);
    let said: Vec<_> = shown
        .iter()
        .filter(|entry| entry.kind != Kind::Poke)
        .collect();
    let count = if window_h < 640.0 { 3 } else { OVER_LINES };
    let first = said.len().saturating_sub(count);
    let lines: Vec<El> = said[first..]
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            // The newest may run on; the ones before it give way.
            let newest = first + index + 1 == said.len();
            spoken(t, entry)
                .key(format!("chat-over-{}", entry.id))
                .max_lines(if newest { 6 } else { 2 })
        })
        .collect();
    let title = if s.chat_options.layout == Layout::Tabs {
        conversations(s, head)
            .trigger(switcher(t, head))
            .build_trigger(k)
    } else {
        text("Chat").font(ty::SMALL_STRONG).color(t.muted).px(6.0)
    };
    let bar = row()
        .w_full()
        .h(34.0)
        .pl(6.0)
        .pr(4.0)
        .gap(2.0)
        .center_y()
        .child(title)
        .child(el().grow(1.0))
        .children((window_w >= dock_window(s)).then(|| dock_button(t)))
        .child(icon_button(
            t,
            "chat-over-close",
            &icons::CLOSE,
            "Close · Esc",
            Variant::Ghost,
            Some(Message::ChatBox(false)),
        ));
    let body = if lines.is_empty() {
        col().child(
            text("No messages yet")
                .key("chat-empty")
                .font(ty::SMALL)
                .color(t.faint),
        )
    } else {
        col().gap(5.0).justify_end().children(lines)
    };
    // What the stage leaves it: the lines give way to the message box and files on their way.
    let room = (window_h - size::HEADER - foot - foot.min(1.0) - OVER_BAR - 8.0).max(160.0);
    let boxed = frosted(t, col())
        .key("chat-over")
        .role("group")
        .label("Chat")
        .max_h(room)
        .clip_rounded(radius::CARD)
        .child(bar)
        .child(
            body.w_full()
                .px(12.0)
                .pb(6.0)
                .shrink()
                .min_h(0.0)
                .clip_rounded(0.0),
        )
        .children(uploads(s, t, k))
        .children(file_card::downloads(s, t))
        .child(composer(s, t, k, head));
    drops(s, t, boxed)
}

/// The box's title in Tabs: the open conversation, which lists the others, and what waits in
/// them.
fn switcher(t: &Theme, head: &Head) -> El {
    let name = if head.everything {
        "All".to_owned()
    } else {
        match head.target {
            Scope::Channel => channel_label(head.channel),
            Scope::Server => "Server".to_owned(),
            Scope::Private(key) => head.peer_name(key).to_owned(),
            Scope::Past(id) => channel_label(head.past_name(*id)),
        }
    };
    let private = head.unread_private();
    let waiting = if private > 0 {
        Some(badge(t, private, t.private))
    } else if head.unread_channels() + head.unread_server > 0 {
        Some(
            el().size(7.0, 7.0)
                .radius(3.5)
                .fill(t.accent)
                .label("New messages"),
        )
    } else {
        None
    };
    row()
        .key("chat-over-switch")
        .role("button")
        .label(format!("Conversation: {name}"))
        .help("Choose a conversation")
        .h(24.0)
        .px(6.0)
        .gap(5.0)
        .center_y()
        .min_w(0.0)
        .radius(radius::CONTROL)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.08))
        .press(t.wash(0.12))
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .on_press(|s: &mut App| s.ui.chat_box_menu = !s.ui.chat_box_menu)
        .child(
            text(name)
                .font(ty::SMALL_STRONG)
                .color(t.text)
                .truncate_fade()
                .min_w(0.0),
        )
        .child(
            icon(&icons::CHEVRON_DOWN, 12.0)
                .color(t.muted)
                .a11y_hidden(),
        )
        .children(waiting)
}

/// Tabs' conversations as a menu, each with what is unread in it: the box has no room for tabs.
fn conversations(s: &App, head: &Head) -> Menu {
    let pick = |key: String, label: String, scope: Option<Scope>, unread: u32, on: bool| {
        let item = MenuItem::new(label).key(key).checked(on).on_select_tx(
            move |s: &mut App, tx: &mut Tx| {
                s.ui.chat_box_menu = false;
                let action = match &scope {
                    Some(scope) => Action::Target(scope.clone()),
                    None => Action::Everything,
                };
                dispatch(s, tx, Message::Chat(action));
            },
        );
        if unread > 0 {
            item.badge(unread.min(99).to_string())
        } else {
            item
        }
    };
    let to = |scope: &Scope| format!("chat-over-pick-{}", tab_key(scope));
    let mut menu = Menu::new("chat-over-menu")
        .label("Conversations")
        .open(s.ui.chat_box_menu)
        .placement(Placement::BottomStart)
        .gutter(4.0)
        .min_width(200.0)
        .max_width(width(s) - 12.0)
        .on_close(|s: &mut App| s.ui.chat_box_menu = false)
        .item(pick(
            "chat-over-pick-all".to_owned(),
            "All".to_owned(),
            None,
            0,
            head.everything,
        ))
        .item(pick(
            to(&Scope::Channel),
            channel_label(head.channel),
            Some(Scope::Channel),
            head.unread_channel,
            head.on(&Scope::Channel),
        ))
        .item(pick(
            to(&Scope::Server),
            "Server".to_owned(),
            Some(Scope::Server),
            head.unread_server,
            head.on(&Scope::Server),
        ));
    for (key, name, unread) in &head.peers {
        let scope = Scope::Private((*key).to_owned());
        let on = head.on(&scope);
        menu = menu.item(
            pick(to(&scope), (*name).to_owned(), Some(scope), *unread, on).lead(avatar(name, 16.0)),
        );
    }
    for (id, name, unread) in &head.past {
        let scope = Scope::Past(*id);
        let on = head.on(&scope);
        menu = menu.item(pick(
            to(&scope),
            channel_label(name),
            Some(scope),
            *unread,
            on,
        ));
    }
    menu
}

/// A message that arrived while the stage was out of view (behind Settings, or on a page of
/// its own), on a notice card: who, where it was sent, what it says, and Reply or Open Chat. A
/// private one wears the violet edge. Over the stage it is a line in the corner instead.
pub fn toast(s: &App, t: &Theme) -> Option<El> {
    if super::home::stage_showing(s) {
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
                .child(
                    text(entry.text.clone())
                        .font(ty::BODY)
                        .color(t.text)
                        .wrap()
                        .wrap_anywhere()
                        .max_lines(4)
                        .w_full(),
                ),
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
    let actions = row()
        .w_full()
        .gap(size::GAP)
        .justify_end()
        .child(button(
            t,
            "chat-toast-open",
            "Open Chat",
            None,
            Variant::Ghost,
            Some(Message::Chat(Action::Open(entry.scope.clone()))),
        ))
        .child(button(
            t,
            "chat-toast-reply",
            "Reply",
            Some(&icons::REPLY),
            Variant::Primary,
            Some(Message::Chat(Action::Reply(entry.scope.clone()))),
        ));
    let mut card = notices::card(t, "chat-toast", format!("{}: {}", entry.from, entry.text))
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
        drafts: Vec::new(),
        tab_bar,
        hide: false,
        strip: None,
    };
    let lines = entries
        .iter()
        .filter(|entry| match layout {
            Layout::Tabs => entry.scope == target,
            // Enough to show one of each kind of tag.
            Layout::Feed => matches!(entry.id, 1 | 3 | 4),
        })
        .map(|entry| line(t, k, entry, layout, 0, "", None, false))
        .collect();
    let mut to = recipient(t, &head);
    if layout == Layout::Feed {
        to = to.child(icon(&icons::CHEVRON_UP, 12.0).color(t.faint));
    }
    let field = row()
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .child(
            text("Write a message")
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
        .fill(t.surface)
        .child(match layout {
            Layout::Tabs => tabs(t, &head),
            Layout::Feed => filters(t, &head),
        })
        .child(divider(t))
        .child(history(t, k, lines, &format!("chat-sample-{layout:?}"), ""))
        .child(send_box(t, to, None, field, t.hairline))
        .inert()
        .a11y_hidden()
}

/// The two layouts side by side, each a card with a sample; the chosen one is ringed. Used by
/// setup's chat step and Settings › Chat.
pub fn layout_choice(s: &App, t: &Theme, k: &Kit) -> El {
    let current = s.chat_options.layout;
    row()
        .key("chat-layouts")
        .w_full()
        .gap(12.0)
        .flex_wrap()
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
                .min_w(250.0)
                .padding(8.0)
                .gap(10.0)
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
                    el().w_full()
                        .h(302.0)
                        .radius(radius::CONTROL)
                        .clip_rounded(radius::CONTROL)
                        .border(1.0, t.hairline)
                        .child(sample(t, k, layout, s.chat_options.tab_bar)),
                )
                .child(
                    row()
                        .w_full()
                        .px(4.0)
                        .pb(4.0)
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
                );
            if selected {
                card = card.outline(1.0, 0.0, t.accent);
            }
            card
        }))
}
