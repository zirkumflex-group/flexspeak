//! Your connection, in the title bar: a dot and one figure, the ping while all is well and
//! otherwise what isn't. Under it hangs a card with the last minute of each reading, what the app
//! itself uses, and the way to Statistics.

use std::time::Instant;

use rune::{El, Transition, Tx, col, el, icon, row, text};

use super::dispatch::dispatch;
use super::hover_list::HoverList;
use super::theme::{Theme, motion, radius, shadow, size, ty};
use super::widgets::divider;
use super::{charts, icons};
use crate::{App, Message, Tab, usage};

/// The card's key's anchor: the readings in the title bar.
const KEY: &str = "connection";
const CARD_WIDTH: f32 = 272.0;

/// How your connection is: its health, and what to say of it in a word or a figure.
struct Status {
    health: usage::Health,
    /// The word for it, on the card.
    label: &'static str,
    /// What the title bar says: the ping while all is well, otherwise what isn't.
    glance: String,
    detail: String,
}

fn status(s: &App) -> Status {
    let (health, label, detail) = s.connection_status();
    // A server that refuses requests for a while needs no dialog: Flexspeak resends what it
    // must, so the readings say so until the server takes commands again.
    if s.live() && s.server().limited {
        return Status {
            health: usage::Health::Fair,
            label: "Limited",
            glance: "Limited".into(),
            detail: "The server is limiting how often Flexspeak can send it requests. Your mute and deafen work here right away; others see them once it eases off, usually within a minute.".into(),
        };
    }
    let quality = s.server().connection_usage;
    let glance = if !measured(s) {
        label.to_owned()
    } else {
        match health {
            usage::Health::Fair | usage::Health::Poor => quality.trouble_text(),
            _ => quality
                .ping_ms
                .map_or_else(|| "—".into(), |ping| format!("{ping:.0} ms")),
        }
    };
    Status {
        health,
        label,
        glance,
        detail,
    }
}

/// Whether there is a connection to measure.
fn measured(s: &App) -> bool {
    s.server().connected
        && !s.loopback
        && !s.server().stopping
        && s.server().state.current.is_some()
}

/// Whether the card is open, under the pointer or held from the keyboard.
pub(super) fn open(s: &App) -> bool {
    s.ui.connection_card.open(Instant::now())
}

#[derive(PartialEq)]
pub(super) struct Resources {
    cpu: (String, usage::Health),
    /// The CPU figure is a share of one core; the tooltip adds the whole machine's share.
    cpu_help: String,
    ram: (String, usage::Health),
}

pub(super) fn resources(s: &App) -> Resources {
    let usage = &s.process_usage;
    Resources {
        cpu: (
            usage.cpu_percent.map_or_else(
                || "…".into(),
                |value| usage::format_cpu_percent(f64::from(value)),
            ),
            usage::cpu_health(usage.cpu_percent),
        ),
        cpu_help: usage::cpu_detail(usage.cpu_percent),
        ram: (
            usage::format_memory(usage.memory_bytes),
            usage::memory_health(usage.memory_bytes),
        ),
    }
}

/// The reading as a screen reader says it: the word for the connection and its figure, once
/// where they are the same.
fn spoken(status: &Status) -> String {
    match status.glance.as_str() {
        "—" => "Connection: no reading yet".to_owned(),
        glance if glance != status.label => format!("Connection {}, {glance}", status.label),
        glance if glance.starts_with("Connection") => glance.to_owned(),
        glance => format!("Connection: {glance}"),
    }
}

/// The reading in the title bar: quiet behind a small dot while all is well; what goes wrong is
/// named there in its health colour. Pointed at or pressed, the card opens.
pub fn reading(s: &App, t: &Theme) -> El {
    let status = status(s);
    let wrong = matches!(status.health, usage::Health::Fair | usage::Health::Poor);
    let opened = open(s);
    row()
        .key(KEY)
        .role("button")
        .label(spoken(&status))
        .expanded(opened)
        .h(size::CONTROL)
        .px(9.0)
        .gap(7.0)
        .center_y()
        .radius(radius::CONTROL)
        .fill(t.wash(if opened { 0.06 } else { 0.0 }))
        .motion(motion::QUICK)
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .on_hover_change(|s: &mut App, inside, tx: &mut Tx| {
            s.ui.connection_card.pointed(tx, |card| card.strip = inside);
        })
        .on_press(|s: &mut App| s.ui.connection_card.press())
        .child(
            el().size(7.0, 7.0)
                .radius(3.5)
                .fill(t.health(status.health))
                .a11y_hidden(),
        )
        .child(
            // Plain tabular figures: the ping changes every second, and an animated roll would
            // turn each tick into half a second of full-window frames.
            text(status.glance)
                .font(ty::NUMERIC)
                .color(if wrong {
                    t.health(status.health)
                } else {
                    t.muted
                })
                .a11y_hidden(),
        )
}

/// The card under the reading.
pub fn card(s: &App, t: &Theme, layer: &mut Vec<El>) {
    if !open(s) || s.sessions.is_empty() {
        return;
    }
    let status = status(s);
    let window = s.window_size.0;
    let [x, y, wide, tall] = rune::memo::layout(KEY).unwrap_or([
        window - 330.0,
        (size::HEADER - size::CONTROL) / 2.0,
        90.0,
        size::CONTROL,
    ]);
    let left = (x + wide - CARD_WIDTH).clamp(8.0, (window - CARD_WIDTH - 8.0).max(8.0));
    let head = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .help(status.detail)
        .child(text("Connection").font(ty::HEADING).color(t.text).grow(1.0))
        .child(
            text(status.label)
                .font(ty::SMALL_STRONG)
                .color(t.health(status.health)),
        );
    let mut card = col()
        .key("connection-card")
        .role("group")
        .label("Connection")
        .absolute(left, y + tall + 6.0)
        .w(CARD_WIDTH)
        .py(12.0)
        .gap(10.0)
        .radius(radius::CARD)
        .fill(t.raised)
        .border(1.0, t.hairline)
        .box_shadow(shadow(0.0, 10.0, 28.0, rune::Color::BLACK.alpha(0.42)))
        .transition(Transition::opacity().springs(motion::PROMPT))
        .on_hover_change(|s: &mut App, inside, tx: &mut Tx| {
            s.ui.connection_card.pointed(tx, |card| card.card = inside);
        })
        .child(
            col()
                .w_full()
                .px(14.0)
                .gap(8.0)
                .child(head)
                .children(measured(s).then(|| {
                    col().w_full().gap(6.0).children(charts::rows(
                        t,
                        s.server().connection_usage,
                        &s.server().connection_history,
                    ))
                })),
        );
    let own = resources(s);
    let mut app = col().w_full().px(14.0).gap(6.0);
    for (name, glyph, (value, health), help) in [
        ("CPU", &icons::CPU, own.cpu, own.cpu_help),
        (
            "Memory",
            &icons::MEMORY,
            own.ram,
            "What Flexspeak holds".into(),
        ),
    ] {
        app = app.child(
            row()
                .w_full()
                .h(18.0)
                .gap(8.0)
                .center_y()
                .help(help)
                .label(format!("{name} {value}"))
                .child(icon(glyph, 13.0).color(t.faint).a11y_hidden())
                .child(
                    text(name)
                        .font(ty::SMALL)
                        .color(t.muted)
                        .grow(1.0)
                        .a11y_hidden(),
                )
                .child(
                    text(value)
                        .font(ty::NUMERIC)
                        .color(t.reading(health))
                        .a11y_hidden(),
                ),
        );
    }
    let statistics = s.tab == Tab::Statistics;
    let more = row()
        .key("Statistics")
        .role("button")
        .label("Statistics")
        .mx(6.0)
        .h(30.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(radius::ROW)
        .focusable(true)
        .focus_ring(2.0, -2.0, t.accent.alpha(0.7))
        .cursor(rune::Cursor::Pointer)
        .hover(t.wash(0.07))
        .press(t.wash(0.11))
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.ui.connection_card = HoverList::at_once();
            dispatch(
                s,
                tx,
                Message::ShowTab(if statistics {
                    Tab::Home
                } else {
                    Tab::Statistics
                }),
            );
        })
        .child(icon(&icons::CHART_LINE, 14.0).color(t.muted).a11y_hidden())
        .child(
            text(if statistics {
                "Back to the Server"
            } else {
                "All Statistics"
            })
            .font(ty::BODY)
            .color(t.text)
            .grow(1.0)
            .a11y_hidden(),
        )
        .child(
            icon(&icons::CHEVRON_RIGHT, 12.0)
                .color(t.faint)
                .a11y_hidden(),
        );
    card = card
        .child(divider(t))
        .child(app)
        .child(divider(t))
        .child(more.mb(-6.0).mt(-4.0));
    layer.push(card);
}
