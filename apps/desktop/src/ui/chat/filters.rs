//! The chips over the feed of all conversations.

use rune::{Color, El, Icon, Tx, icon, row, text};

use super::super::dispatch::dispatch;
use super::super::icons;
use super::super::theme::{Theme, motion, radius, size, ty};
use super::head::{Head, List, bar_with};
use super::lines::{avatar, badge};
use super::tabs::{LARGE_TAB, hover_list, share};
use crate::chat::{Action, Filter, Scope, TabBar};
use crate::{App, Message};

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
pub(super) fn narrows(head: &Head) -> bool {
    !head.peers.is_empty()
        || !head.past.is_empty()
        || head.server_talk
        || *head.filter != Filter::All
}

/// One Feed: chips that narrow the stream, one per kind. Grouped, the channel and people chips
/// also list each channel and person, to narrow to just one.
pub(super) fn filters(t: &Theme, head: &Head) -> El {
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
