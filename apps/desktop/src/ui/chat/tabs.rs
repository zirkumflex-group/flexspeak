//! The conversations as tabs, side by side or gathered in groups with their lists.

use std::time::Instant;

use rune::{Color, El, Icon, ScrollSpec, Transition, Tx, col, el, icon, row, text};
use rune_kit::Kit;

use super::super::dispatch::{dispatch, send};
use super::super::theme::{Theme, motion, radius, shadow, ty};
use super::super::{file_lists, icons};
use super::head::{BAR, Head, List, STRIP, TAB_HEIGHT, bar, bar_with, scrolling, show_open_tab};
use super::lines::{avatar, badge, tint};
use super::width;
use crate::chat::{Action, Filter, Layout, Scope, TabBar};
use crate::{App, Message};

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

/// `tab`, whose conversation a middle click closes, as it closes a browser's, and Delete while
/// it, or the X on it, has the keyboard.
fn closes(tab: El, close: Option<Action>) -> El {
    let Some(close) = close else {
        return tab;
    };
    let key = Message::Chat(close.clone());
    tab.on_middle_press(send(Message::Chat(close))).on_key(
        move |s: &mut App, pressed: &rune::KeyEvent, tx: &mut Tx| {
            let deletes = pressed.key == rune::Key::Delete;
            if deletes {
                dispatch(s, tx, key.clone());
            }
            deletes
        },
    )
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
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.10))
        .focus_ring(2.0, 0.0, t.accent.alpha(0.7))
        .child(icon(&icons::X, 11.0).color(t.muted).a11y_hidden())
        .on_press(send(Message::Chat(close)))
}

/// One tab. The open one is underlined in its place's colour; a private one or a left channel's
/// can be closed. A left channel's is fainter: it is there to read.
pub(super) fn tab(t: &Theme, head: &Head, lead: El, label: &str, scope: Scope, unread: u32) -> El {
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
    tab = closes(tab, close.clone());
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
pub(super) const LARGE_TAB: f32 = 220.0;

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
pub(super) fn glyph(t: &Theme, glyph: &'static Icon, scope: &Scope, open: bool) -> El {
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
        .child(
            text("All")
                .font(if selected { ty::BODY_STRONG } else { ty::BODY })
                .color(ink),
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
pub(super) fn tabs(t: &Theme, head: &Head) -> El {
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

/// How much of the bar a chip gets with these words: about as much as they take, so that
/// none is cut while another has room to spare.
pub(super) fn share(label: &str) -> f32 {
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
    // Each is as wide as its words. Where names don't fit, the kind that isn't open is its glyph
    // alone, and a name shortens where the bar is full; the word for a kind always fits.
    let bare = !roomy && !selected;
    let mut tab = row();
    if head.large {
        tab = tab.max_w(LARGE_TAB + 60.0);
    } else if !bare && (selected || list == List::Channels) {
        tab = tab.shrink().min_w(0.0);
    }
    let mut tab = closes(tab, close)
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
pub(super) fn hover_list(s: &mut App, tx: &mut Tx, list: List, inside: bool) {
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
    closes(row(), close)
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
            Action::SendTo(scope.clone())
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
pub(super) fn lists(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) {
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
