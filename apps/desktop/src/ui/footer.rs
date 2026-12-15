//! The fixed footer: own connection health, the live connection charts and process resources.

use rune::{Color, El, el, icon, row, text};

use super::theme::{Theme, size, ty};
use super::widgets::{Variant, icon_button, lead, vertical_divider};
use super::{charts, icons};
use crate::{App, Message, usage};

fn status_pill(s: &App, t: &Theme) -> El {
    let (mut health, mut label, mut detail) = s.footer_connection_status();
    // A server that refuses requests for a while needs no dialog: Flexspeak resends what it
    // must, so the pill says so until the server takes commands again.
    if s.live() && s.server().limited {
        health = usage::Health::Fair;
        label = "Limited";
        detail = "The server is limiting how often Flexspeak can send it requests. Your mute and deafen work here right away; others see them once it eases off, usually within a minute. Connection details pause until then.".into();
    }
    let color = t.health(health);
    // A dot and a word, like the readings beside it, rather than a badge.
    row()
        .key("health-pill")
        .h(24.0)
        .gap(size::LEAD_GAP)
        .center_y()
        .help(detail)
        .label(format!("Connection {label}"))
        .motion(super::theme::motion::READING)
        .child(lead(
            el().size(6.0, 6.0).radius(3.0).fill(color).a11y_hidden(),
        ))
        .child(text(label).font(ty::SMALL).color(color).a11y_hidden())
}

/// Resource readings stay quiet until they run high, then take the warning colours.
fn load_color(t: &Theme, health: usage::Health) -> Option<Color> {
    matches!(health, usage::Health::Fair | usage::Health::Poor).then(|| t.health(health))
}

fn reading(
    t: &Theme,
    glyph: &'static rune::Icon,
    label: &str,
    value: String,
    health: usage::Health,
    help: String,
) -> El {
    // Plain tabular figures: readings change every second, and an animated roll would turn
    // each tick into half a second of full-window frames.
    let warning = load_color(t, health);
    row()
        .gap(8.0)
        .center_y()
        .help(help)
        .label(format!("{label} {value}"))
        .child(
            icon(glyph, 14.0)
                .color(warning.unwrap_or(t.faint))
                .a11y_hidden(),
        )
        .child(
            text(label.to_owned())
                .font(ty::SMALL)
                .color(t.muted)
                .a11y_hidden(),
        )
        .child(
            text(value)
                .font(ty::NUMERIC)
                .color(warning.unwrap_or(t.text))
                .a11y_hidden(),
        )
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
            usage::format_mib(usage.memory_bytes),
            usage::memory_health(usage.memory_bytes),
        ),
    }
}

fn readings(s: &App, t: &Theme) -> El {
    let r = resources(s);
    row()
        .gap(16.0)
        .center_y()
        .child(reading(t, &icons::CPU, "CPU", r.cpu.0, r.cpu.1, r.cpu_help))
        .child(vertical_divider(t, 14.0))
        .child(reading(
            t,
            &icons::MEMORY,
            "RAM",
            r.ram.0.clone(),
            r.ram.1,
            format!("RAM {}", r.ram.0),
        ))
}

/// The compact footer's one reading: ping, coloured only while it is off.
fn ping(s: &App, t: &Theme) -> El {
    let quality = s.server().connection_usage;
    let health = quality.ping_health();
    let value = quality.ping_text();
    row()
        .key("footer-ping")
        .gap(8.0)
        .center_y()
        .help(format!(
            "Ping {value} · round trip to the server, ± its variation
{} connection",
            health.label()
        ))
        .label(format!("Ping {value}"))
        .child(text("Ping").font(ty::SMALL).color(t.muted).a11y_hidden())
        .child(
            text(value)
                .font(ty::NUMERIC)
                .color(t.reading(health))
                .a11y_hidden(),
        )
}

/// Whether a window this wide has room for every reading with its sparkline. A narrower one
/// shows the figures alone, so none of them is pushed out of sight.
pub(super) fn sparklines_fit(width: f32) -> bool {
    width >= 940.0
}

fn toggle(t: &Theme, hidden: bool) -> El {
    icon_button(
        t,
        "footer-toggle",
        if hidden {
            &icons::CHEVRON_UP
        } else {
            &icons::CHEVRON_DOWN
        },
        if hidden {
            "Show packet loss, charts, CPU and RAM"
        } else {
            "Show only connection health and ping"
        },
        Variant::Ghost,
        Some(Message::ToggleFooter),
    )
    .h(24.0)
}

pub fn view(s: &App, t: &Theme) -> El {
    let show_connection = s.server().connected
        && !s.loopback
        && !s.server().stopping
        && s.server().state.current.is_some();
    let content = if s.footer_hidden {
        // The usual footer: how your connection is, and its ping. The rest waits behind the
        // chevron.
        row()
            .w_full()
            .gap(16.0)
            .center_y()
            .child(status_pill(s, t))
            .children(show_connection.then(|| ping(s, t)))
            .child(el().grow(1.0))
            .child(toggle(t, true))
    } else if show_connection {
        // One slim line, as a native status bar: each reading with its own sparkline while they
        // fit. The strip scrolls sideways should even the figures outgrow the window.
        let mut strip = row().gap(16.0).center_y();
        for (index, item) in charts::inline(
            t,
            "footer",
            s.server().connection_usage,
            &s.server().connection_history,
            sparklines_fit(s.window_size.0),
        )
        .into_iter()
        .enumerate()
        {
            if index > 0 {
                strip = strip.child(vertical_divider(t, 14.0));
            }
            strip = strip.child(item);
        }
        row()
            .w_full()
            .gap(16.0)
            .center_y()
            .child(status_pill(s, t))
            .child(vertical_divider(t, 14.0))
            .child(
                el().key("footer-charts")
                    .grow(1.0)
                    .min_w(0.0)
                    .scroll_x()
                    .scroll_edge_fade(12.0)
                    .child(strip),
            )
            .child(readings(s, t))
            .child(toggle(t, false))
    } else {
        row()
            .w_full()
            .gap(16.0)
            .center_y()
            .child(status_pill(s, t))
            .child(el().grow(1.0))
            .child(readings(s, t))
            .child(toggle(t, false))
    };
    // On the window's background. Its words start where the sidebar's and the title bar's do,
    // and its chevron stands under the close button's glyph.
    el().key("footer")
        .w_full()
        .h(size::FOOTER)
        .pl(size::EDGE)
        .pr(9.0)
        .center_y()
        .child(content)
}
