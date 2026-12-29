//! The pictures of the chat's layouts, as the settings offer them.

use rune::{El, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::send;
use super::super::icons;
use super::super::theme::{Theme, motion, radius, ty};
use super::super::widgets::divider;
use super::composer::{channel_mark, send_box};
use super::filters::filters;
use super::head::Head;
use super::history;
use super::lines::{Lines, line};
use super::places::Places;
use super::tabs::tabs;
use crate::chat::{self, Action, Entry, Filter, Layout, Scope, TabBar};
use crate::{App, Message};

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
        moved: false,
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
        live: false,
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
