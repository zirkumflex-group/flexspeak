//! The foot of the sidebar: the server's log, under one line that opens it. Folded it is that
//! line alone, and the channels have the room.

use std::borrow::Cow;

use rune::{
    Cx, Drag, El, GrowthSpec, Phase, ScrollSpec, Span, Transition, Tx, col, el, icon, rich, row,
    text,
};
use rune_kit::{Kit, TextInput};

use super::home::WORDS;
use super::theme::{Theme, motion, radius, size, ty};
use super::widgets::{Variant, button, faint, icon_button, icon_button_with, muted};
use super::{dispatch, icons, send};
use crate::{App, Message};

/// Dragged shorter than this, the log folds to its line.
const FOLD: f32 = 48.0;
/// The least an open one shows: a few events.
const LEAST: f32 = 72.0;
/// What the channels keep however tall the log is dragged.
const CHANNELS: f32 = 104.0;
/// Your voice's controls, until they have been laid out.
const VOICE: f32 = 122.0;
/// The splitter's grab band over the log's line.
const SPLITTER: f32 = 7.0;

pub fn view(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit) -> El {
    let window = cx
        .layout_size("window")
        .map_or(s.window_size.1, |size| size[1]);
    let sidebar = cx
        .layout_size("sidebar")
        .map_or(window - size::HEADER, |size| size[1]);
    // Your voice's controls grow with a second share and with requests to watch.
    let voice = cx.layout_size("voice-panel").map_or(VOICE, |size| size[1]);
    let room = sidebar - voice - size::DOCK_HEADER - SPLITTER;
    // The channels keep a few rows, and in a window too small for all of it the voice controls
    // come first.
    let most = (room - CHANNELS).max(LEAST.min(room)).max(0.0);
    let tall = f32::from(s.log_pane.height).max(LEAST).min(most).round();
    let open = !s.log_pane.collapsed;
    let foot = col()
        .key("log")
        .w_full()
        .child(splitter(s, t, tall, most))
        .child(line(s, t));
    if !open {
        return foot;
    }
    foot.child(log(s, t, k, tall))
        .children(s.ui.log_people.then(|| log_people(s, t, k)))
}

/// The hairline over the log, with a taller band to grab: drag it to resize the log, past the
/// foot to fold it, or double-click it to fold or open it.
fn splitter(s: &App, t: &Theme, tall: f32, most: f32) -> El {
    let resizing = s.ui.log_before.is_some();
    let open = !s.log_pane.collapsed;
    el().key("log-splitter")
        .role("separator")
        .label("Resize the log")
        .help("Drag to resize · double-click to fold or open")
        .w_full()
        .h(SPLITTER)
        .center()
        .cursor(rune::Cursor::ResizeRow)
        .on_drag(
            move |s: &mut App, d: &mut Drag, tx: &mut Tx| match d.phase {
                Phase::Down => {
                    d.data = if open { tall } else { 0.0 };
                    if d.clicks == 2 {
                        dispatch(s, tx, Message::LogOpen(!open));
                    } else {
                        s.ui.log_before = Some(s.log_pane);
                    }
                }
                // The hand's last tremble after a double-click moves nothing.
                Phase::Move if s.ui.log_before.is_none() => {}
                Phase::Move => {
                    tx.instant();
                    let height = d.data - d.dy;
                    s.log_pane.collapsed = height < FOLD;
                    if height >= FOLD {
                        s.log_pane.height = height.max(LEAST).min(most).round() as u16;
                    }
                }
                Phase::Up => {
                    let Some(before) = s.ui.log_before.take() else {
                        return;
                    };
                    if d.cancelled() {
                        s.log_pane = before;
                        return;
                    }
                    if s.log_pane.collapsed {
                        // Folded, it opens again as tall as it stood.
                        s.log_pane.height = before.height;
                        dispatch(s, tx, Message::LogOpen(false));
                    } else {
                        dispatch(s, tx, Message::SaveLog);
                    }
                }
            },
        )
        .child(
            el().w_full()
                .h(if resizing { 2.0 } else { 1.0 })
                .fill(if resizing { t.accent } else { t.hairline })
                .a11y_hidden(),
        )
}

/// The log's line: its name and a chevron, both of which open and fold it, and its search.
fn line(s: &App, t: &Theme) -> El {
    let open = !s.log_pane.collapsed;
    let searching = s.server().log.searching;
    let toggle = Message::LogOpen(!open);
    row()
        .key("log-line")
        .w_full()
        .h(size::DOCK_HEADER)
        // The name's own padding puts it on the window's edge column.
        .pl(size::EDGE - NAME_PAD)
        .pr(size::EDGE - 6.0)
        .center_y()
        .child(
            row()
                .key("log-name")
                .role("button")
                .label("Log")
                .help("Who came and went, and who shared")
                .expanded(open)
                .h(size::CONTROL)
                .px(NAME_PAD)
                .center_y()
                .radius(radius::CONTROL)
                .focusable(true)
                .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
                .cursor(rune::Cursor::Pointer)
                .hover(t.wash(0.05))
                .press(t.wash(0.09))
                .on_press(send(toggle.clone()))
                .child(
                    text("Log")
                        .font(if open { ty::HEADING } else { ty::BODY })
                        .color(if open { t.text } else { t.muted })
                        .a11y_hidden(),
                ),
        )
        .child(el().grow(1.0))
        .children(open.then(|| {
            icon_button(
                t,
                "log-search-open",
                &icons::SEARCH,
                "Search the log",
                if searching {
                    Variant::Active
                } else {
                    Variant::Ghost
                },
                Some(Message::LogSearch(!searching)),
            )
        }))
        .child(icon_button_with(
            t,
            "log-fold",
            icon(&icons::CHEVRON_DOWN, 14.0)
                .color(t.muted)
                .rotate(if open { 0.0 } else { std::f32::consts::PI })
                .motion(motion::QUICK)
                .a11y_hidden(),
            if open { "Fold the log" } else { "Open the log" },
            Variant::Ghost,
            Some(toggle),
        ))
}

const NAME_PAD: f32 = 8.0;

/// The least an event's row stands: one line of words.
const LOG_ROW: f32 = 24.0;

/// What has happened on this server, by hour. It follows the newest entry unless scrolled back
/// or searching.
fn log(s: &App, t: &Theme, k: &Kit, tall: f32) -> El {
    let log = &s.server().log;
    let body = if log.is_empty() {
        col()
            .key("log-none")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .center()
            .child(faint(t, "Nothing yet"))
    } else if log.sections().is_empty() {
        col()
            .key("log-none")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(6.0)
            .center()
            .child(muted(t, "No events match"))
            .child(button(
                t,
                "log-clear",
                "Clear Search",
                None,
                Variant::Ghost,
                Some(Message::LogClear),
            ))
    } else {
        let theme = *t;
        let list = col()
            .key("log-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                log.sections().len(),
                LOG_ROW * 8.0,
                log_key,
                move |s: &App, index| log_section(s, &theme, index),
            );
        let following = !log.filtering();
        k.scroll_bar(
            col()
                .key(if following { "log-scroll" } else { "log-found" })
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: following,
                })
                .scroll_edge_fade(12.0)
                .child(list),
        )
    };
    col()
        .key("server-log")
        .role("group")
        .label("Server log")
        .w_full()
        .h(tall)
        .pb(4.0)
        .children(log.searching.then(|| log_search(s, t, k)))
        .child(body)
}

/// While searching the log: the search field and the person filter.
fn log_search(s: &App, t: &Theme, k: &Kit) -> El {
    let log = &s.server().log;
    // The person's name stands beside the field, which their button leaves little room.
    let placeholder = if log.person().is_some() {
        "Search"
    } else {
        "Search the log"
    };
    let input = TextInput::new(&s.ui.log_search)
        .placeholder(placeholder)
        .label("Search the server log")
        .leading_icon(&icons::SEARCH)
        .width(None)
        .height(size::CONTROL)
        .on_edit(|s: &mut App| &mut s.ui.log_search)
        .on_change(|s: &mut App, tx: &mut Tx| {
            let value = s.ui.log_search.text.clone();
            dispatch(s, tx, Message::LogQuery(value));
        })
        // The X clears what's typed first; with nothing typed it closes the search. Beside a
        // person's name there is no room for it until something is typed.
        .trailing(if log.query().is_empty() && log.person().is_some() {
            el()
        } else if log.query().is_empty() {
            icon_button(
                t,
                "log-search-close",
                &icons::X,
                "Close search · Esc",
                Variant::Ghost,
                Some(Message::LogSearch(false)),
            )
        } else {
            icon_button(
                t,
                "log-search-close",
                &icons::X,
                "Clear the search",
                Variant::Ghost,
                Some(Message::LogQuery(String::new())),
            )
        })
        .build(k);
    let person = match log.person() {
        Some(person) => {
            let short: String = person.chars().take(10).collect();
            let name = if short.len() < person.len() {
                format!("{short}…")
            } else {
                short
            };
            button(
                t,
                "log-person-chip",
                &name,
                Some(&icons::X),
                Variant::Active,
                Some(Message::LogPerson(None)),
            )
        }
        None => icon_button(
            t,
            "log-people",
            &icons::USER,
            "Filter by person",
            if s.ui.log_people {
                Variant::Active
            } else {
                Variant::Secondary
            },
            Some(Message::LogPeople),
        ),
    };
    row()
        .key("log-search-bar")
        .w_full()
        .h(size::CONTROL)
        .mb(4.0)
        .px(size::EDGE)
        .gap(6.0)
        .center_y()
        .child(el().grow(1.0).min_w(0.0).child(input))
        .child(person)
}

/// Everyone in the log, to narrow it to one of them.
fn log_people(s: &App, t: &Theme, k: &Kit) -> El {
    const ROW: f32 = 26.0;
    const WIDTH: f32 = 170.0;
    let people = s.server().log.people();
    let everyone: usize = people.iter().map(|(_, count)| count).sum();
    let line = |key: String, name: String, count: usize, message: Message| {
        row()
            .key(key)
            .w_full()
            .h(ROW)
            .px(8.0)
            .gap(8.0)
            .center_y()
            .radius(radius::ROW)
            .hover(t.wash(0.08))
            .on_press(send(message))
            .child(
                text(name)
                    .font(ty::SMALL)
                    .color(t.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate_fade(),
            )
            .child(text(count.to_string()).font(ty::NUMERIC).color(t.faint))
    };
    let mut items = col().w_full().child(line(
        "log-person-all".to_owned(),
        "Everyone".to_owned(),
        everyone,
        Message::LogPerson(None),
    ));
    let rows = people.len() + 1;
    for (index, (name, count)) in people.into_iter().enumerate() {
        let message = Message::LogPerson(Some(name.clone()));
        items = items.child(line(format!("log-person-{index}"), name, count, message));
    }
    col()
        .key("log-people-menu")
        // Under the search bar, level with the button that opens it.
        .absolute(
            size::SIDEBAR - size::EDGE - WIDTH,
            SPLITTER + size::DOCK_HEADER + size::CONTROL + 4.0,
        )
        .w(WIDTH)
        .padding(4.0)
        // Concentric with its rows: their radius plus this padding.
        .radius(radius::ROW + 4.0)
        .fill(t.raised)
        .border(1.0, t.hairline)
        .transition(Transition::opacity())
        .child(
            k.scroll_bar(
                col()
                    .key("log-people-scroll")
                    .w_full()
                    .h(rows.min(5) as f32 * ROW)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(items),
            ),
        )
}

fn log_key(s: &App, index: usize) -> Cow<'_, str> {
    let section = s.server().log.sections().get(index);
    Cow::Borrowed(section.map_or("", |section| section.key.as_str()))
}

/// One hour: its heading, pinned while the hour scrolls by, and its events.
fn log_section(s: &App, t: &Theme, index: usize) -> El {
    let log = &s.server().log;
    let Some(section) = log.sections().get(index) else {
        return el();
    };
    let entries: Vec<_> = section
        .entries
        .iter()
        .filter_map(|index| log.get(*index))
        .collect();
    rune::memo(
        format!("log-section-{}", section.key),
        (
            section,
            entries,
            log.query(),
            log.person(),
            [
                t.canvas, t.faint, t.text, t.good, t.fair, t.poor, t.accent, t.hairline,
            ],
        ),
        || log_section_content(s, t, index),
    )
}

fn log_section_content(s: &App, t: &Theme, index: usize) -> El {
    let log = &s.server().log;
    let Some(section) = log.sections().get(index) else {
        return el();
    };
    let count = section.entries.len();
    // Counted only while searching, where it says how much was found.
    let found = log.filtering().then(|| {
        faint(
            t,
            format!("{count} {}", if count == 1 { "match" } else { "matches" }),
        )
    });
    let mut hour = col().w_full();
    if let Some(day) = &section.day {
        hour = hour.child(
            text(day.clone())
                .font(ty::SMALL_STRONG)
                .color(t.muted)
                .pl(WORDS)
                .py(4.0),
        );
    }
    hour = hour.child(
        row()
            .w_full()
            .h(20.0)
            .pl(WORDS)
            .pr(size::EDGE)
            .center_y()
            .fill(t.canvas)
            .sticky_top(0.0)
            .child(
                text(section.label.clone())
                    .font(ty::SMALL_STRONG)
                    .color(t.faint)
                    .grow(1.0),
            )
            .children(found),
    );
    for entry in &section.entries {
        hour = hour.child(log_row(s, t, *entry));
    }
    hour
}

fn log_row(s: &App, t: &Theme, index: usize) -> El {
    use crate::server_log::{Tone, find};
    let log = &s.server().log;
    let Some(entry) = log.get(index) else {
        return el();
    };
    let color = match entry.tone {
        Tone::Arrived => t.good,
        Tone::Moved => t.fair,
        Tone::Left => t.poor,
        Tone::Stream => t.accent,
    };
    // On the marks' column, level with the first line; the hour's line runs past every row.
    let middle = size::EDGE + size::LEAD / 2.0;
    let marker = el()
        .absolute(middle - 3.5, (LOG_ROW - 7.0) / 2.0)
        .size(7.0, 7.0)
        .radius(3.5)
        .fill(color)
        .a11y_hidden();
    let thread = el()
        .pin(Some(middle - 0.5), Some(0.0), None, Some(0.0))
        .w(1.0)
        .fill(t.hairline)
        .a11y_hidden();
    let named = if entry.name.is_empty() {
        0
    } else {
        entry.name.len() + 1
    };
    let words = if entry.name.is_empty() {
        entry.action.clone()
    } else {
        format!("{} {}", entry.name, entry.action)
    };
    let mark = |range: std::ops::Range<usize>, start: usize| {
        Span::new(range.start + start, range.end + start).bg(t.fair.alpha(0.35), 1.0)
    };
    let mut spans = vec![Span::new(0, entry.name.len()).bold()];
    spans.extend(find(&entry.name, log.query()).map(|range| mark(range, 0)));
    spans.extend(find(&entry.action, log.query()).map(|range| mark(range, named)));
    let help = format!("{words}\n{}", entry.at.format("%A, %-d %B %Y, %H:%M:%S"));
    row()
        .w_full()
        .min_h(LOG_ROW)
        .gap(8.0)
        .items_start()
        .pl(WORDS)
        .pr(size::EDGE)
        .py(4.0)
        .help(help.clone())
        .label(help)
        .child(thread)
        .child(marker)
        .child(
            // What happened goes on under the name rather than being cut short.
            rich(words, spans)
                .font(ty::SMALL)
                .color(t.text)
                .wrap()
                .wrap_anywhere()
                .max_lines(3)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(text(entry.time.clone()).font(ty::NUMERIC).color(t.faint))
}
