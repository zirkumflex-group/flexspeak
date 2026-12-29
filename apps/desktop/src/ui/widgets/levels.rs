//! Levels shown and set: dots, meters and sliders.

use rune::{Color, Drag, El, Phase, Tx, el, icon, row};

use super::super::dispatch::dispatch;
use super::super::icons;
use super::super::theme::{Theme, motion};
use crate::usage::Health;
use crate::{App, Message};

/// A lit dot in the health colour, with its explanation as the tooltip.
/// Connection health as a globe in the health colour; the tooltip carries the details.
pub fn health_dot(t: &Theme, health: Health, help: impl Into<String>) -> El {
    el().w(16.0).h(20.0).center().help(help).child(
        icon(&icons::GLOBE, 13.0)
            .color(t.health(health))
            .motion(motion::READING)
            .a11y_hidden(),
    )
}

/// A bar from 0 to 1.
pub fn meter(t: &Theme, key: &str, level: f32, color: Color) -> El {
    let level = level.clamp(0.0, 1.0);
    meter_track(t, key)
        .range_value(f64::from(level), 0.0, 1.0)
        .child(meter_fill(color).w_frac(level))
}

/// A [`meter`] that follows `level` by itself. Readings arrive about ten times a second, all
/// through a call, so the bar moves without the window's view being built again, and it steps to
/// each one rather than springing: a spring would keep the window drawing in between.
pub fn live_meter(t: &Theme, key: &str, level: &rune::Live<f32>, color: Color) -> El {
    meter_track(t, key)
        .range_value(f64::from(level.get()), 0.0, 1.0)
        .live_range_value(level)
        .child(
            meter_fill(color)
                .w_full()
                .origin(0.0, 0.5)
                .live_w_frac(level),
        )
}

fn meter_track(t: &Theme, key: &str) -> El {
    el().key(key.to_owned())
        .role("progressbar")
        .w_full()
        .h(4.0)
        .radius(2.0)
        .fill(t.wash(0.08))
        .clip_rounded(2.0)
}

fn meter_fill(color: Color) -> El {
    el().key("fill")
        .h_full()
        .radius(3.0)
        .fill(color)
        .a11y_hidden()
}

/// The values a [`slider`] covers. `step` snaps dragging; `key_step` is one arrow-key press.
#[derive(Clone, Copy)]
pub struct Range {
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub key_step: i32,
}

impl Range {
    pub const PERCENT: Range = Range {
        min: 0,
        max: 100,
        step: 1,
        key_step: 5,
    };

    /// How far along the range a value is, from 0 to 1.
    pub fn fraction(self, value: i32) -> f32 {
        ((value - self.min) as f32 / (self.max - self.min).max(1) as f32).clamp(0.0, 1.0)
    }

    fn snap(self, value: f32) -> i32 {
        let steps = ((value - self.min as f32) / self.step as f32).round() as i32;
        (self.min + steps * self.step).clamp(self.min, self.max)
    }
}

/// A 0–100 slider whose value travels with the pointer and the arrow keys.
pub fn percent_slider(
    t: &Theme,
    key: &str,
    label: &str,
    value: u8,
    current: fn(&App) -> u8,
    on_change: fn(u8) -> Message,
) -> El {
    slider(
        t,
        key,
        label,
        i32::from(value),
        format!("{value}%"),
        Range::PERCENT,
        move |s| i32::from(current(s)),
        move |value| on_change(value.clamp(0, 100) as u8),
    )
}

/// A stepped slider whose value travels with the pointer and the arrow keys. `current` reads
/// the live value back from the app, so a drag or key repeat starts from what is applied.
#[allow(clippy::too_many_arguments)]
pub fn slider(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    current: impl Fn(&App) -> i32 + Copy + 'static,
    on_change: impl Fn(i32) -> Message + Copy + 'static,
) -> El {
    slider_with_home(
        t, key, label, value, spoken, range, None, current, on_change,
    )
}

/// [`slider`] with a resting value, such as 100% on a volume: a tick marks it, a drag that
/// passes close to it settles on it, and a double-click goes back to it. Its callbacks may
/// hold what they name, such as a stream's ID.
#[allow(clippy::too_many_arguments)]
pub fn slider_with_home(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    home: Option<i32>,
    current: impl Fn(&App) -> i32 + Clone + 'static,
    on_change: impl Fn(i32) -> Message + Clone + 'static,
) -> El {
    let reached = el()
        .key("fill")
        .absolute(0.0, (SLIDER - TRACK) / 2.0)
        .w_frac(range.fraction(value))
        .h(TRACK)
        .radius(TRACK / 2.0)
        .fill(t.accent)
        .motion(motion::QUICK)
        .a11y_hidden();
    slider_over(
        t, key, label, value, spoken, range, home, reached, current, on_change,
    )
}

/// [`slider`] for the least a level must reach, with that level in its track: grey up to the
/// handle and green past it. It follows `level` by itself, as a [`live_meter`] does: how much of
/// the way to the handle it fills, and how much of the way from there to the end.
#[allow(clippy::too_many_arguments)]
pub fn threshold_slider(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    level: &[rune::Live<f32>; 2],
    current: impl Fn(&App) -> i32 + Clone + 'static,
    on_change: impl Fn(i32) -> Message + Clone + 'static,
) -> El {
    let at = range.fraction(value);
    let sides = [("under", at, t.faint), ("over", 1.0 - at, t.good)];
    let level = row()
        .key("level")
        .absolute(0.0, (SLIDER - TRACK) / 2.0)
        .w_full()
        .h(TRACK)
        // The two meet at the middle of the handle, which stops half its width from either end.
        .children(
            sides
                .into_iter()
                .zip(level)
                .map(|((key, share, color), level)| {
                    el().w(KNOB / 2.0).grow(share).h_full().child(
                        meter_fill(color)
                            .key(key)
                            .w_full()
                            .origin(0.0, 0.5)
                            .live_w_frac(level),
                    )
                }),
        )
        .a11y_hidden();
    slider_over(
        t, key, label, value, spoken, range, None, level, current, on_change,
    )
}

/// A slider's height, and its track's and its handle's.
const SLIDER: f32 = 22.0;

pub(super) const TRACK: f32 = 4.0;

pub(super) const KNOB: f32 = 16.0;

/// The slider under all of these, with `filling` over its track and under the handle.
#[allow(clippy::too_many_arguments)]
fn slider_over(
    t: &Theme,
    key: &str,
    label: &str,
    value: i32,
    spoken: String,
    range: Range,
    home: Option<i32>,
    filling: El,
    current: impl Fn(&App) -> i32 + Clone + 'static,
    on_change: impl Fn(i32) -> Message + Clone + 'static,
) -> El {
    let fraction = range.fraction(value);
    let knob = KNOB;
    let height = SLIDER;
    // Within 3% of the whole range of the resting value, a drag lands on it.
    let pull = (range.max - range.min) as f32 * 0.03;
    let to_value = move |x: f32, w: f32| {
        let share = ((x - knob / 2.0) / (w - knob).max(1.0)).clamp(0.0, 1.0);
        let raw = range.min as f32 + share * (range.max - range.min) as f32;
        match home {
            Some(home) if (raw - home as f32).abs() <= pull => home,
            _ => range.snap(raw),
        }
    };
    let tick = home.map(|home| {
        let at = range.fraction(home);
        row()
            .key("home-lane")
            .absolute(0.0, 0.0)
            .w_full()
            .h(height)
            .child(el().w_frac(at).h(1.0))
            .child(
                el().w(knob).h(height).ml(-knob * at).center().child(
                    el().key("home")
                        .w(2.0)
                        .h(10.0)
                        .radius(1.0)
                        .fill(t.wash(0.28)),
                ),
            )
            .a11y_hidden()
    });
    el().key(key.to_owned())
        .role("slider")
        .label(label.to_owned())
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .range_value(f64::from(value), f64::from(range.min), f64::from(range.max))
        .range_step(f64::from(range.step))
        .a11y_value(spoken)
        .w_full()
        .h(height)
        .cursor(rune::Cursor::Pointer)
        .on_step({
            let (current, on_change) = (current.clone(), on_change.clone());
            move |s: &mut App, steps, tx| {
                let next = (current(s) + steps * range.key_step).clamp(range.min, range.max);
                dispatch(s, tx, on_change(next));
            }
        })
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            let next = to_value(d.x, d.w);
            match d.phase {
                // A double-click goes back to the resting value and ignores the jitter after.
                Phase::Down if d.clicks >= 2 && home.is_some() => {
                    d.data = f32::NAN;
                    dispatch(s, tx, on_change(home.unwrap_or(next)));
                }
                Phase::Down => {
                    d.data = current(s) as f32;
                    dispatch(s, tx, on_change(next));
                }
                Phase::Move if d.data.is_nan() => {}
                Phase::Move => {
                    tx.instant();
                    dispatch(s, tx, on_change(next));
                }
                Phase::Up => {
                    if d.cancelled() && !d.data.is_nan() {
                        dispatch(s, tx, on_change(d.data as i32));
                    }
                }
            }
        })
        .child(
            el().key("track")
                .absolute(0.0, (height - TRACK) / 2.0)
                .w_full()
                .h(TRACK)
                .radius(TRACK / 2.0)
                .fill(t.wash(0.08))
                .a11y_hidden(),
        )
        .child(filling)
        .children(tick)
        .child(
            row()
                .key("knob-lane")
                .absolute(0.0, 0.0)
                .w_full()
                .h(height)
                // The spacer takes `fraction` of the lane and the knob pulls back by the same
                // share of its own width, so it travels from flush left to flush right.
                .child(el().w_frac(fraction).h(1.0).motion(motion::QUICK))
                .child(
                    el().key("knob")
                        .size(knob, knob)
                        .mt((height - knob) / 2.0)
                        .ml(-knob * fraction)
                        .radius(knob / 2.0)
                        .fill(t.knob)
                        .border_gradient(1.0, Color::WHITE, Color::BLACK.alpha(0.15))
                        .box_shadow(super::super::theme::shadow(
                            0.0,
                            1.0,
                            4.0,
                            Color::BLACK.alpha(0.5),
                        ))
                        .motion(motion::QUICK),
                )
                .a11y_hidden(),
        )
}

/// A pulsing dot for short-lived work (connecting, pending, recording). The loop samples at
/// 12 fps, so the window wakes rarely while it shows and sleeps again once it's gone.
pub fn pulse(color: Color) -> El {
    lit_dot(color).cycle(rune::Cycle {
        period: 1.6,
        phase: 0.0,
        stops: &[(0.0, 1.0), (0.5, 0.35), (1.0, 1.0)],
        still: 1.0,
        fps: 12.0,
    })
}

/// A steady lit dot for long-lived states (a live stream, sharing).
pub fn lit_dot(color: Color) -> El {
    el().size(8.0, 8.0).radius(4.0).fill(color).a11y_hidden()
}
