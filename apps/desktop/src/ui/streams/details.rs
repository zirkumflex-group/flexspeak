//! What goes wrong with a stream, and its figures.

use rune::{Color, El, Transition, col, icon, row, text};

use super::super::icons;
use super::super::theme::{Theme, radius, ty};
use crate::monster::facts::thousands;
use crate::streaming::{Watching, health};
use crate::{App, usage};

/// How far a stream's trouble sign steps down while the toolbar floats over the top right.
pub(super) const TOOLS_CLEARANCE: f32 = 72.0;

/// A stream's trouble over the top right of its picture: what is wrong and whose side it is
/// most likely on, in a few words, with the reasoning in the tooltip. A small tile shows the
/// sign alone.
pub(super) fn trouble(t: &Theme, problem: health::Problem, compact: bool) -> El {
    use health::Trouble;
    let glyph = match (problem.trouble, problem.reconnecting) {
        (Trouble::YourComputer, _) => &icons::CPU,
        (Trouble::StreamerPaused, _) => &icons::MONITOR_PAUSE,
        (Trouble::FewerPictures, _) => &icons::GAUGE,
        (Trouble::Yours, false) => &icons::WIFI,
        (Trouble::Yours, true) => &icons::WIFI_OFF,
        (Trouble::Streamers, _) => &icons::SCREEN_SHARE,
        (Trouble::Between, false) => &icons::TRIANGLE_ALERT,
        (Trouble::Between, true) => &icons::ROTATE_CW,
    };
    let colour = if problem.serious() { t.poor } else { t.fair };
    let help = format!(
        "{}
{}",
        problem.label(),
        problem.explanation()
    );
    let mut badge = row()
        .key("trouble")
        .gap(6.0)
        .center_y()
        .px(if compact { 4.0 } else { 9.0 })
        .py(if compact { 4.0 } else { 5.0 })
        .min_w(0.0)
        .radius(radius::ROW)
        .fill(t.surface.alpha(0.94))
        .border(1.0, colour.alpha(0.55))
        .help(help.clone())
        .label(help)
        .transition(Transition::opacity())
        .child(icon(glyph, 14.0).color(colour));
    if !compact {
        badge = badge.child(
            text(problem.label())
                .font(ty::SMALL)
                .color(t.text)
                .min_w(0.0)
                .truncate_fade(),
        );
    }
    badge
}

/// Codec, size, frame rate and transport, over the corner of the picture.
pub(super) fn stats(s: &App, watch: &Watching) -> El {
    let stats = &watch.stats;
    let line = |value: String| {
        text(value)
            .font(ty::CAPTION)
            .color(Color::WHITE.alpha(0.85))
    };
    let mut panel = col()
        .key("stats")
        .gap(2.0)
        .px(10.0)
        .py(8.0)
        .radius(radius::ROW)
        .fill(Color::BLACK.alpha(0.62))
        .a11y_hidden()
        .child(
            text(format!(
                "{} · {}×{} · {:.1} fps",
                if stats.codec.is_empty() {
                    "Negotiating codec"
                } else {
                    &stats.codec
                },
                stats.width,
                stats.height,
                stats.fps
            ))
            .font(ty::NUMERIC)
            .color(Color::WHITE),
        )
        .child(line(format!(
            "{} packets · {} frames · {} shown · {}",
            thousands(stats.packets),
            thousands(stats.decoded_frames),
            thousands(s.server().streaming.surfaces.get(watch.slot).presented()),
            usage::format_bytes(stats.bytes as f64)
        )))
        .child(line(format!(
            "Decoder: {} · ICE: {}",
            if stats.decoder.is_empty() {
                "—"
            } else {
                &stats.decoder
            },
            if stats.ice_path.is_empty() {
                "—"
            } else {
                &stats.ice_path
            }
        )));
    if !stats.codec_parameters.is_empty() {
        panel = panel.child(line(stats.codec_parameters.clone()));
    }
    if !stats.publisher_version.is_empty() {
        panel = panel.child(line(format!("Streamer's app: {}", stats.publisher_version)));
    }
    if !watch.detail.is_empty() {
        panel = panel.child(line(watch.detail.clone()));
    }
    let _ = s;
    panel
}
