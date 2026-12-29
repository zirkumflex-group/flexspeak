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

mod arrivals;
mod composer;
mod files;
mod filters;
mod head;
mod layouts;
mod lines;
mod place;
mod places;
mod tabs;

use std::collections::HashMap;

use rune::{Color, Cx, El, ScrollSpec, TextStyle, Transition, col, el, text};
use rune_kit::Kit;

use super::file_card;
use super::file_lists;
use super::theme::{Theme, motion, radius, shadow, size, ty};
use super::widgets::divider;
use crate::App;
use crate::chat::{Filter, Layout, Older, Scope};

pub use arrivals::{BUTTON, corner_button, opener, toast};
use arrivals::{fresh, peek};
use composer::{composer, names_target};
use files::{drops, uploads};
pub(super) use head::show_open_tab;
use head::{Head, earlier_button, top};
pub use layouts::layout_choice;
pub use lines::badge;
pub(super) use lines::linked;
use lines::{LINE_PAD, Lines, carries_on, day_line, day_words, line, line_menu, marked};
use place::{FIELD_LEAST, FRAME, LEAST, NAMED, TEXT_LINE, resizer, stage_size};
pub use place::{clearance, place};
use places::{Places, Reach};
use tabs::lists;
#[cfg(test)]
pub use tabs::tab_key;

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
    if key.starts_with(HISTORY) && !super::launch::snapping() {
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

/// The message box's field: its key, its height with one line of text, and what each more adds.
const FIELD: &str = "chat-field";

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
    let new = chat.new_line(layout).filter(|_| !finding);
    let found = s.ui.chat_found;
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
            finding.then_some((&chat.query, chat.older())),
            (chat.earlier, new, found),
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
                live: s.live(),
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
            for (at, entry) in shown[skip..].iter().enumerate() {
                // What came since you last read here starts under a line of its own, or under
                // the day's. With nothing over it there is nothing to tell it from.
                let news = at > 0 && new == Some(entry.id);
                if entry.day != day {
                    day = entry.day;
                    let words = day_words(day, today);
                    let words = if news {
                        format!("{words} · New")
                    } else {
                        words
                    };
                    lines.push(day_line(t, format!("chat-day-{day}"), words));
                    places.under = None;
                } else if news {
                    lines.push(day_line(t, "chat-new".to_owned(), "New".to_owned()));
                    places.under = None;
                    before = None;
                }
                // What a search found stands on its own, each with its way back.
                let on = !finding && carries_on(before, entry);
                before = Some(entry);
                let reach = Reach::on_line(s, &mut known, entry);
                let standing = s.contacts.standing(&entry.who);
                let mut line = line(t, k, &style, entry, on, standing, reach);
                if found == Some(entry.id) {
                    line = marked(t, line, style.large || places.on() || entry.mention);
                }
                places.add(t, &style, entry, reach, line, &mut lines);
            }
            history(
                t,
                k,
                lines,
                if finding { FOUND } else { &view },
                match &chat.target {
                    _ if finding => match chat.older() {
                        Older::Reading => "Searching…",
                        Older::Failed => "No match in the recent messages",
                        Older::Left | Older::Here => "No messages match",
                    },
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

/// Whether there is a server to chat on. One whose connection is coming back is: its chat stays
/// where it is until then, out of reach.
fn on_a_server(s: &App) -> bool {
    s.live() || (s.server().coming_back() && !s.server().stopping)
}
