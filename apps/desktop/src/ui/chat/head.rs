//! The chat's own line: what there is to choose between, the search, and the way to fold it.

use rune::{El, Tx, el, row, text};
use rune_kit::{Kit, TextInput};

use super::super::dispatch::dispatch;
use super::super::icons;
use super::super::theme::{Theme, size, ty};
use super::super::widgets::{Variant, icon_button};
use super::composer::inline_button;
use super::filters::{filters, narrows};
use super::place::{LARGE_TOP, TOP};
use super::tabs::{tab_key, tabs};
use super::{ROOMY, stage_width, width};
use crate::chat::{Action, Filter, Layout, Scope, TabBar};
use crate::{App, Message};

/// The lists that open under a pointer: the channel group, the people group, and the message
/// box's choice of where to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum List {
    Channels = 0,
    People = 1,
    SendTo = 2,
}

impl List {
    pub(super) const ALL: [Self; 3] = [Self::Channels, Self::People, Self::SendTo];

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Channels => "chat-group-channels",
            Self::People => "chat-group-people",
            Self::SendTo => "chat-to",
        }
    }
}

/// What the chat's top bar and message box show, for the real chat and the samples alike.
pub(super) struct Head<'a> {
    pub(super) channel: &'a str,
    pub(super) target: &'a Scope,
    pub(super) filter: &'a Filter,
    /// Tabs is on its All tab.
    pub(super) everything: bool,
    /// Lines are tagged and the message box chooses where it sends: One Feed, or Tabs' All tab.
    pub(super) feed: bool,
    /// Each private conversation: its key, the person's name, and what's unread.
    pub(super) peers: Vec<(&'a str, &'a str, u32)>,
    /// Channels you have left that still have lines: number, name, and what's unread there
    /// (said before you left, while you were looking elsewhere).
    pub(super) past: Vec<(u64, &'a str, u32)>,
    pub(super) unread_channel: u32,
    pub(super) unread_server: u32,
    /// Someone wrote to the whole server, beyond its own words when you connected.
    pub(super) server_talk: bool,
    /// Conversations with unsent text put aside, whose tabs and rows say so.
    pub(super) drafts: Vec<&'a Scope>,
    pub(super) tab_bar: TabBar,
    /// The panel is wide enough for a kind's name beside its glyph.
    pub(super) roomy: bool,
    /// It is the large chat's: every tab has its words, and is as wide as those are.
    pub(super) large: bool,
    /// Who of `peers` isn't on the server now, by key.
    pub(super) offline: Vec<&'a str>,
    /// Where the side-by-side tabs lie; none in an inert sample.
    pub(super) strip: Option<&'a crate::ui::state::ChatStrip>,
}

impl<'a> Head<'a> {
    pub(super) fn of(s: &'a App) -> Self {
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

    pub(super) fn unread_private(&self) -> u32 {
        self.peers.iter().map(|(_, _, unread)| unread).sum()
    }

    pub(super) fn peer_name(&self, key: &str) -> &'a str {
        self.peers
            .iter()
            .find(|(other, _, _)| *other == key)
            .map_or("", |(_, name, _)| *name)
    }

    pub(super) fn past_name(&self, id: u64) -> &'a str {
        self.past
            .iter()
            .find(|(other, ..)| *other == id)
            .map_or("", |(_, name, _)| *name)
    }

    /// What's unread in every channel: the one you are in and those you have left.
    pub(super) fn unread_channels(&self) -> u32 {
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
    pub(super) fn out_of_view(&self, kind: &Filter, all: u32) -> u32 {
        match self.filter {
            filter if filter == kind => 0,
            Filter::Only(one) if kind.shows(one) => all.saturating_sub(self.unread(one)),
            _ => all,
        }
    }

    /// Whether a conversation's tab is the open one.
    pub(super) fn on(&self, scope: &Scope) -> bool {
        !self.everything && self.target == scope
    }

    /// What pointing the message box somewhere asks for: on Tabs' All tab that leaves the view
    /// alone, elsewhere it opens the conversation.
    pub(super) fn aim(&self, scope: Scope) -> Action {
        if self.everything {
            Action::SendTo(scope)
        } else {
            Action::Target(scope)
        }
    }

    pub(super) fn channel_name(&self) -> &'a str {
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
pub(super) fn earlier_button(t: &Theme, oldest: u64) -> El {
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
pub(super) fn bar(strip: El) -> El {
    bar_with(scrolling(strip), None)
}

/// The bar's height, and a tab's in it.
pub(super) const BAR: f32 = 34.0;

pub(super) const TAB_HEIGHT: f32 = 26.0;

/// The key of the bar's sideways viewport.
pub(super) const STRIP: &str = "chat-bar-strip";

/// Brings the open tab into view in the bar.
pub fn show_open_tab(s: &App, tx: &mut Tx) {
    let chat = &s.server().chat;
    let tab = if chat.everything {
        "chat-tab-all".to_owned()
    } else {
        tab_key(&chat.target)
    };
    tx.scroll_into_view_in(STRIP, tab);
}

/// `strip` in a viewport that scrolls sideways.
pub(super) fn scrolling(strip: El) -> El {
    el().key(STRIP)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .scroll_x()
        .scroll_edge_fade(12.0)
        .child(strip)
}

/// The bar around a prepared strip, with an optional mark at its end.
pub(super) fn bar_with(strip: El, mark: Option<El>) -> El {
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

/// The panel's own line: the conversations or chips where there are any to choose between, its
/// search, and the way to fold it.
pub(super) fn top(s: &App, t: &Theme, k: &Kit, head: &Head, live: Option<El>) -> El {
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
pub(super) const KEYS: &str = if cfg!(target_os = "macos") {
    "⇧⌘C"
} else {
    "Ctrl+Shift+C"
};
