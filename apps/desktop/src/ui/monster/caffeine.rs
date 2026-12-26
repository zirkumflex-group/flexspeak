//! Caffeine in your system: how much there is, when you can sleep, and a chart from six hours
//! ago to eighteen ahead that you can read at any moment and try a can on.
//!
//! The estimate is `monster::Caffeine`'s. The chart follows the clock a minute at a time and
//! never animates.

use chrono::Timelike;
use rune::{
    Color, Cursor, Cx, Drag, El, KeyEvent, LineCap, Phase, PointerEvent, Shape, TextStyle, Tx,
    canvas, col, el, icon, row, text,
};
use rune_kit::{Kit, Switch};

use super::super::charts::color_key;
use super::super::icons;
use super::super::theme::{Theme, radius, shadow, size, ty};
use super::super::widgets::{Range, Variant, divider, faint, form_row, icon_button, slider, well};
use super::figures::{drop_to, share_bar, small_can};
use super::words::{cans, clock, from_now, local, local_date, span};
use super::{act, set};
use crate::monster::{self, Caffeine, Can};
use crate::{App, Message, settings};

/// The chart's canvas, whose width layout decides.
const CHART: &str = "monster-caffeine-chart";
const HEIGHT: f32 = 148.0;
/// How far the chart looks back and ahead, in seconds, and how far apart its points are.
const BEFORE: i64 = 6 * 3600;
const AFTER: i64 = 18 * 3600;
const STEP: i64 = 300;
/// How far an arrow key moves the reading along the chart.
const KEY_STEP: i64 = 15 * 60;
/// The room for the scale's figures.
const SCALE: f32 = 30.0;
/// The reading that follows the pointer.
const TIP: (f32, f32) = (150.0, 40.0);
/// From this width on, the figures stand beside the chart instead of over it.
const BESIDE: f32 = 640.0;
/// The width the figures have there.
const FACTS: f32 = 188.0;
/// From this width on, the line under the chart also says what a click on it does.
const HINT: f32 = 600.0;

/// The levels over the chart's span.
fn samples(caffeine: &Caffeine, now: i64) -> Vec<(i64, f32)> {
    (now - BEFORE..=now + AFTER)
        .step_by(STEP as usize)
        .map(|at| (at, caffeine.mg(at)))
        .collect()
}

fn peak(samples: &[(i64, f32)]) -> (i64, f32) {
    samples.iter().copied().fold(
        (0, 0.0),
        |best, sample| if sample.1 > best.1 { sample } else { best },
    )
}

/// The chart's top, a round number of milligrams with room for the highest level and for one
/// more can now, so that pointing at a flavour never changes the scale.
fn scale_top(highest: f32) -> f32 {
    let step = if highest <= 400.0 { 100.0 } else { 200.0 };
    ((highest * 1.02 / step).ceil() * step).max(300.0)
}

/// The minute it is, which the chart and what is said beside it both count from. By the second
/// the same moment could be a minute apart in the two.
pub fn this_minute() -> i64 {
    chrono::Utc::now().timestamp() / 60 * 60
}

/// The panel, `w` points wide.
pub fn panel(s: &App, cx: &mut Cx<App>, t: &Theme, k: &Kit, w: f32) -> El {
    let now = this_minute();
    let own = s.own_caffeine(now);
    let about = format!(
        "An estimate: {} mg a can, drunk over {} minutes and taken up within the hour, then \
         halving every {}. Sleep-ready is under {} mg. People vary.",
        monster::CAFFEINE_MG_PER_CAN,
        monster::DRINKING_MINUTES,
        match s.caffeine_weight {
            Some(_) => format!("{:.1} hours at your weight", own.half_life_hours()),
            None => format!("{} hours", monster::CAFFEINE_HALF_LIFE_HOURS),
        },
        monster::CAFFEINE_SLEEP_MG
    );
    // The switches stay folded behind this until asked for: the chart is what the panel is for.
    let open = s.ui.caffeine_options;
    let head = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            text("Caffeine in Your System")
                .font(ty::TITLE)
                .color(t.text),
        )
        .child(
            el().key("monster-caffeine-about")
                .size(16.0, 18.0)
                .center()
                .help(about)
                .child(icon(&icons::INFO, 13.0).color(t.faint).a11y_hidden()),
        )
        .child(el().grow(1.0))
        .child(
            icon_button(
                t,
                "monster-caffeine-options-toggle",
                &icons::SETTINGS,
                if open {
                    "Hide caffeine options"
                } else {
                    "Caffeine options"
                },
                if open {
                    Variant::Active
                } else {
                    Variant::Ghost
                },
                Some(Message::CaffeineOptionsOpen(!open)),
            )
            .expanded(open),
        );
    let panel = col().key("monster-caffeine").w_full().gap(10.0).child(head);
    let options = open.then(|| options(s, t, k));
    if s.monster.cans.is_empty() {
        if s.monster.unread() {
            return panel.children(options);
        }
        return panel
            .label("Caffeine in your system: none from your cans right now")
            .child(faint(
                t,
                "Add a can and this shows how long it stays with you.",
            ))
            .children(options);
    }

    // A can tried on the chart, or one now while a flavour is pointed at or about to be added.
    let planned = s.ui.monster.plan.map(|at| at.max(now));
    let offered = s.ui.monster.offered.or(s.monster.confirming).is_some();
    let extra = planned.or(offered.then_some(now));
    let with = extra.map(|at| own.clone().and_opened(at));

    let beside = w >= BESIDE;
    let facts = facts(s, t, &own, with.as_ref(), now, beside);
    let chart = chart(s, cx, t, &own, with.as_ref().zip(extra), planned, now);
    let room = if beside { w - FACTS - 24.0 } else { w };
    let line = story(
        t,
        s,
        &own,
        with.as_ref().zip(extra),
        planned.is_some(),
        now,
        room,
    );
    let level = own.mg(now);
    let body = if beside {
        row()
            .w_full()
            .gap(24.0)
            .child(facts)
            .child(col().grow(1.0).min_w(0.0).gap(6.0).child(chart).child(line))
    } else {
        col()
            .w_full()
            .gap(12.0)
            .child(facts)
            .child(chart)
            .child(line)
    };
    panel
        .label(format!(
            "Caffeine in your system: about {level:.0} milligrams now"
        ))
        .child(body)
        .children(options)
}

/// Where the level is heading, as the line under it says.
fn going(own: &Caffeine, now: i64) -> &'static str {
    let level = own.mg(now);
    let rising = own.mg(now + 600) > level + 0.5;
    match (level < monster::CAFFEINE_TRACE_MG, rising) {
        // The first can in days, only just drunk.
        (true, true) => "Rising from here",
        (true, false) => "Nothing left in you",
        (false, true) => "In you now, and rising",
        (false, false) => "In you now, and fading",
    }
}

/// What the level is and where it is going, when you can sleep, and how today adds up.
fn facts(
    s: &App,
    t: &Theme,
    own: &Caffeine,
    with: Option<&Caffeine>,
    now: i64,
    beside: bool,
) -> El {
    let level = own.mg(now);
    let sleep = monster::CAFFEINE_SLEEP_MG as f32;
    let figure = col()
        .key("monster-caffeine-now")
        .gap(2.0)
        .child(
            row()
                .gap(5.0)
                .items_end()
                .child(
                    text(format!("{level:.0}"))
                        .font(ty::FIGURE)
                        .color(t.text)
                        .mb(-drop_to(ty::FIGURE, ty::TITLE)),
                )
                .child(text("mg").font(ty::TITLE).color(t.muted)),
        )
        .child(text(going(own, now)).font(ty::BODY).color(t.muted));

    let fact = |glyph: El, line: String, detail: String, strong: bool| {
        row()
            .gap(10.0)
            .items_start()
            .child(el().w(16.0).mt(1.0).center().child(glyph))
            .child(
                col()
                    .gap(1.0)
                    .child(text(line).font(ty::BODY_STRONG).color(if strong {
                        t.accent
                    } else {
                        t.text
                    }))
                    .child(text(detail).font(ty::SMALL).color(t.faint)),
            )
    };
    let before = own.falls_below(sleep, now);
    let after = with.and_then(|with| with.falls_below(sleep, now));
    let (line, detail) = match after.or(before) {
        Some(at) => {
            // The day goes with the wait under it: beside the hour it runs into the chart.
            let when = clock(at, now);
            let (hour, day) = when.split_once(' ').unwrap_or((when.as_str(), ""));
            let wait = from_now(at, now);
            (
                format!("Sleep-ready at {hour}"),
                if day.is_empty() {
                    wait
                } else {
                    let mut day = day.to_owned();
                    day[..1].make_ascii_uppercase();
                    format!("{day}, {wait}")
                },
            )
        }
        None => (
            "Sleep-ready now".to_owned(),
            format!("Under {} mg", monster::CAFFEINE_SLEEP_MG),
        ),
    };
    let sleep = fact(
        icon(&icons::MOON, 14.0).color(t.muted).a11y_hidden(),
        line,
        detail,
        after.is_some(),
    )
    .key("monster-caffeine-sleep");

    let today = local_date(now);
    let had = s
        .monster
        .cans
        .iter()
        .rev()
        .take_while(|can| local_date(can.at) == today)
        .count() as u32;
    let drunk = had * monster::CAFFEINE_MG_PER_CAN;
    let day = monster::CAFFEINE_DAY_MG;
    let share = drunk as f32 / day as f32;
    let today = fact(
        icon(&icons::CAN, 14.0).color(t.muted).a11y_hidden(),
        match had {
            0 => "No can today".to_owned(),
            had => format!("{} today", cans(had)),
        },
        format!("{drunk} of {day} mg"),
        false,
    );
    let today = col()
        .key("monster-caffeine-today")
        .gap(6.0)
        .help(format!(
            "Up to {day} mg a day raises no safety concerns for healthy adults, says the European \
             Food Safety Authority."
        ))
        .child(today)
        .child(
            share_bar(t, share, if share > 1.0 { t.fair } else { t.accent })
                .w(120.0)
                .ml(26.0),
        );

    if beside {
        col()
            .key("monster-caffeine-facts")
            .w(FACTS)
            .gap(16.0)
            .child(figure)
            .child(sleep)
            .child(today)
    } else {
        row()
            .key("monster-caffeine-facts")
            .w_full()
            .gap(28.0)
            .flex_wrap()
            .items_end()
            .child(figure)
            // Up by the bar beside it, so that their words stand on the same lines.
            .child(sleep.mb(10.0))
            .child(today)
    }
}

/// The line under the chart, `w` points wide: what a can tried on it would change, or else
/// where the level is heading and what a click does.
fn story(
    t: &Theme,
    s: &App,
    own: &Caffeine,
    with: Option<(&Caffeine, i64)>,
    planned: bool,
    now: i64,
    w: f32,
) -> El {
    let sleep = monster::CAFFEINE_SLEEP_MG as f32;
    let line = match with {
        Some((with, at)) => {
            let when = if at <= now {
                "A can now".to_owned()
            } else {
                format!("A can at {}", clock(at, now))
            };
            match (own.falls_below(sleep, now), with.falls_below(sleep, now)) {
                (Some(before), Some(after)) if after - before >= 60 => format!(
                    "{when}: sleep-ready at {}, {} later",
                    clock(after, now),
                    span(after - before)
                ),
                (None, Some(after)) => {
                    format!("{when}: sleep-ready at {}", clock(after, now))
                }
                _ => format!("{when} wouldn't keep you up longer"),
            }
        }
        None => {
            let ahead: Vec<_> = samples(own, now)
                .into_iter()
                .filter(|(at, _)| *at >= now)
                .collect();
            let (at, mg) = peak(&ahead);
            let low = s.caffeine.low();
            let peaks = (mg > own.mg(now) + 1.0).then(|| {
                format!(
                    "Peaks at {} at {}",
                    monster::caffeine_text(mg),
                    clock(at, now)
                )
            });
            // In the words of the notice that comes with it.
            let falls = own.falls_below(low as f32, now);
            match (peaks, falls.filter(|_| s.caffeine.low_notice)) {
                (Some(peaks), Some(at)) => {
                    format!("{peaks}, dangerously low from {}", clock(at, now))
                }
                (Some(peaks), None) => peaks,
                (None, Some(at)) => {
                    format!("Dangerously low from {}, under {low} mg", clock(at, now))
                }
                (None, None) if s.caffeine.low_notice => {
                    "Dangerously low. Time for a can?".to_owned()
                }
                (None, None) => String::new(),
            }
        }
    };
    let mut line = row()
        .key("monster-caffeine-story")
        .w_full()
        .h(22.0)
        .pl(SCALE)
        .gap(8.0)
        .center_y()
        .child(
            text(line)
                .font(ty::SMALL)
                .color(if with.is_some() { t.text } else { t.muted })
                .min_w(0.0)
                .truncate(),
        );
    if planned {
        line = line.child(act(
            t,
            "monster-caffeine-plan-clear",
            "Clear",
            set(|page| page.plan = None),
        ));
    } else if with.is_none() && w >= HINT {
        line = line.child(el().grow(1.0)).child(
            text("Click the chart to try a can at that time")
                .key("monster-caffeine-hint")
                .font(ty::SMALL)
                .color(t.faint),
        );
    }
    line
}

/// The cans that are on the chart, oldest first.
fn cans_shown(s: &App, start: i64) -> impl Iterator<Item = &Can> {
    let from = s.monster.cans.partition_point(|can| can.at < start);
    s.monster.cans[from..].iter()
}

/// The curve with its scale and hours. `extra` is the level with one more can, and when that
/// can is; `planned` is that moment if it was placed here.
fn chart(
    s: &App,
    cx: &mut Cx<App>,
    t: &Theme,
    own: &Caffeine,
    extra: Option<(&Caffeine, i64)>,
    planned: Option<i64>,
    now: i64,
) -> El {
    let (start, end) = (now - BEFORE, now + AFTER);
    let level = own.mg(now);
    let points = samples(own, now);
    let more = extra.map(|(with, _)| samples(with, now));
    let highest = [
        peak(&points).1,
        peak(&samples(&own.clone().and_opened(now), now)).1,
        more.as_deref().map_or(0.0, |more| peak(more).1),
    ]
    .into_iter()
    .fold(0.0, f32::max);
    let top = scale_top(highest);
    let step = if top <= 400.0 { 100.0 } else { 200.0 };
    let w = cx
        .layout_size(CHART)
        .map_or(size::CHART_MIN_WIDTH, |[w, _]| w);
    let h = HEIGHT;
    let across = (w - 2.0).max(1.0);
    let x = move |at: i64| 1.0 + across * (at - start) as f32 / (end - start) as f32;
    let y = move |mg: f32| 4.0 + (h - 6.0) * (1.0 - (mg / top).clamp(0.0, 1.0));
    let ink = t.accent;
    let (grid, marker, dashes) = (t.wash(0.06), t.wash(0.18), t.wash(0.26));
    let sleep_line = monster::CAFFEINE_SLEEP_MG as f32;
    let curve = rune::memo(
        "chart-monster-caffeine",
        (
            now,
            own,
            extra.map(|(_, at)| at),
            w.to_bits(),
            top.to_bits(),
            [ink, grid, marker, dashes].map(color_key),
        ),
        || {
            let mut shape = Shape::new();
            let mut mg = 0.0;
            while mg <= top {
                shape = shape.line([0.0, y(mg)], [w, y(mg)], 1.0, LineCap::Butt, grid);
                mg += step;
            }
            // What sleep comes easily under; the moon on the scale names it.
            let mut from = 0.0;
            while from < w {
                let (left, right) = ([from, y(sleep_line)], [(from + 4.0).min(w), y(sleep_line)]);
                shape = shape.line(left, right, 1.0, LineCap::Butt, dashes);
                from += 8.0;
            }
            shape = shape.line([x(now), 0.0], [x(now), h], 1.0, LineCap::Butt, marker);
            let point = |(at, mg): &(i64, f32)| [x(*at), y(*mg)];
            let past: Vec<[f32; 2]> = points
                .iter()
                .filter(|(at, _)| *at <= now)
                .map(point)
                .collect();
            let ahead: Vec<[f32; 2]> = points
                .iter()
                .filter(|(at, _)| *at >= now)
                .map(point)
                .collect();
            let area = |line: &[[f32; 2]]| {
                let mut area = line.to_vec();
                if let (Some(first), Some(last)) = (line.first(), line.last()) {
                    area.push([last[0], y(0.0)]);
                    area.push([first[0], y(0.0)]);
                }
                area
            };
            shape = shape
                .fill(area(&past), ink.alpha(0.16))
                .fill(area(&ahead), ink.alpha(0.07));
            if let Some(more) = &more {
                // What the can adds: the ground between the two curves, and its own dashed.
                let first = more
                    .iter()
                    .zip(&points)
                    .position(|(with, without)| with.1 - without.1 > 0.2);
                if let Some(first) = first {
                    let first = first.saturating_sub(1);
                    let over: Vec<[f32; 2]> = more[first..].iter().map(point).collect();
                    let mut between = over.clone();
                    between.extend(points[first..].iter().rev().map(point));
                    shape = shape.fill(between, ink.alpha(0.14));
                    for dash in over.windows(3).step_by(4) {
                        shape = shape.stroke(dash.to_vec(), 2.0, ink);
                    }
                }
            }
            shape = shape.stroke(past, 2.0, ink).stroke(
                ahead,
                2.0,
                ink.alpha(if more.is_some() { 0.35 } else { 0.55 }),
            );
            let here = [x(now), y(level)];
            canvas(shape.line(here, here, 8.0, LineCap::Round, ink))
        },
    )
    .absolute(0.0, 0.0)
    .w(w)
    .h(h)
    .a11y_hidden();

    // The moment read off the chart, while it is still on it: the clock moves the chart on.
    let read = s.ui.caffeine_hover.filter(|at| (start..=end).contains(at));
    let to_time = move |at_x: f32| {
        let share = ((at_x - 1.0) / across).clamp(0.0, 1.0);
        let at = start + (share * (end - start) as f32) as i64;
        // Close to the marker, it is now that is meant.
        if (at_x - x(now)).abs() <= 4.0 {
            now
        } else {
            (at + 30) / 60 * 60
        }
    };
    let shown = extra.map_or(own, |(with, _)| with);
    let mut plot = el()
        .key(CHART)
        .w_full()
        .h(h)
        .role("slider")
        .label("Caffeine at a moment. Enter tries a can there")
        .a11y_value(match read {
            Some(at) => format!(
                "About {:.0} milligrams at {}, {}",
                shown.mg(at),
                clock(at, now),
                from_now(at, now)
            ),
            None => format!("About {level:.0} milligrams now"),
        })
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .cursor(Cursor::Crosshair)
        .on_pointer_move_local(move |s: &mut App, p: PointerEvent, tx: &mut Tx| {
            let at = Some(to_time(p.x));
            if s.ui.caffeine_hover == at {
                tx.live_only();
            }
            s.ui.caffeine_hover = at;
        })
        .on_hover_change(|s: &mut App, inside, _| {
            if !inside {
                s.ui.caffeine_hover = None;
            }
        })
        .on_drag(move |s: &mut App, drag: &mut Drag, tx: &mut Tx| {
            tx.instant();
            let at = to_time(drag.x);
            match drag.phase {
                // A press on the can already there, let go without moving it, takes it away.
                Phase::Down => {
                    let near = |plan: i64| (x(plan.max(now)) - drag.x).abs() <= 7.0;
                    drag.data = f32::from(u8::from(s.ui.monster.plan.is_some_and(near)));
                    if drag.data == 0.0 {
                        s.ui.monster.plan = (at >= now).then_some(at);
                    }
                }
                Phase::Move if drag.dx.abs() > 3.0 || drag.data == 0.0 => {
                    drag.data = 0.0;
                    s.ui.caffeine_hover = Some(at.max(now));
                    s.ui.monster.plan = Some(at.max(now));
                }
                Phase::Up if drag.data == 1.0 => s.ui.monster.plan = None,
                _ => {}
            }
        })
        .on_key(move |s: &mut App, key: &KeyEvent, _: &mut Tx| {
            let from = s.ui.caffeine_hover.unwrap_or(now);
            let space = matches!(&key.key, rune::Key::Text(text) if &**text == " ");
            s.ui.caffeine_hover = match key.key {
                rune::Key::Left => Some((from - KEY_STEP).max(start)),
                rune::Key::Right => Some((from + KEY_STEP).min(end)),
                rune::Key::Home => Some(now),
                _ if space || key.key == rune::Key::Enter => {
                    let at = from.max(now);
                    let plan = &mut s.ui.monster.plan;
                    *plan = (*plan != Some(at)).then_some(at);
                    return true;
                }
                rune::Key::Escape if s.ui.caffeine_hover.is_some() => None,
                rune::Key::Escape if s.ui.monster.plan.is_some() => {
                    s.ui.monster.plan = None;
                    return true;
                }
                _ => return false,
            };
            true
        })
        .child(curve);
    // A can on the baseline at each one's time, in its flavour's colour.
    for can in cans_shown(s, start) {
        plot = plot.child(
            small_can(t, Some(can), false)
                .absolute(x(can.at.min(now)) - 4.5, h - 18.0)
                .inert(),
        );
    }
    if let Some(at) = planned {
        plot = plot
            .child(
                el().absolute(x(at) - 0.5, 0.0)
                    .w(1.0)
                    .h(h - 20.0)
                    .fill(ink.alpha(0.5))
                    .inert(),
            )
            .child(
                el().key("monster-caffeine-plan")
                    .absolute(x(at) - 6.0, h - 20.0)
                    .size(12.0, 20.0)
                    .radius(3.5)
                    .fill(t.surface)
                    .border(2.0, ink)
                    .inert(),
            );
    }
    if let Some(at) = read {
        plot = plot.children(reading(s, t, shown, at, now, (w, h), &x, &y, start));
    }

    let small = TextStyle::new(10.0, 400.0).features("'tnum' 1");
    let mut scale = el().size(SCALE, h).a11y_hidden();
    let mut mg = 0.0;
    while mg <= top {
        // On a tall scale the sleep line comes close to the 0, and its moon has the place.
        if (y(mg) - y(sleep_line)).abs() >= 12.0 {
            scale = scale.child(
                text(format!("{mg:.0}"))
                    .font(small)
                    .color(t.faint)
                    .absolute(0.0, (y(mg) - 7.0).clamp(-2.0, h - 11.0)),
            );
        }
        mg += step;
    }
    let scale = scale.child(
        el().absolute(1.0, y(sleep_line) - 6.0)
            .size(12.0, 12.0)
            .center()
            .child(icon(&icons::MOON, 11.0).color(t.muted)),
    );
    let hours = hours(t, small, now, planned, (start, end), w, &x, shown);
    col()
        .w_full()
        .gap(4.0)
        .child(
            row()
                .w_full()
                .child(scale)
                .child(el().grow(1.0).min_w(0.0).child(plot)),
        )
        .child(row().w_full().child(el().w(SCALE).h(14.0)).child(hours))
}

/// The reading at a moment: a line down the chart, a dot on the curve, and what it says there.
#[allow(clippy::too_many_arguments)]
fn reading(
    s: &App,
    t: &Theme,
    shown: &Caffeine,
    at: i64,
    now: i64,
    (w, h): (f32, f32),
    x: &impl Fn(i64) -> f32,
    y: &impl Fn(f32) -> f32,
    start: i64,
) -> [El; 3] {
    let mg = shown.mg(at);
    let (at_x, at_y) = (x(at), y(mg));
    let (tip_w, tip_h) = TIP;
    // Beside the line, on whichever side has room, and clear of the point it reads.
    let tip_x = if at_x + 8.0 + tip_w <= w {
        at_x + 8.0
    } else {
        (at_x - 8.0 - tip_w).max(0.0)
    };
    let tip_y = if at_y < h / 2.0 {
        h - tip_h - 24.0
    } else {
        2.0
    };
    // On a can, the reading names it.
    let on = cans_shown(s, start).find(|can| (x(can.at.min(now)) - at_x).abs() <= 5.0);
    let below = match on {
        Some(can) => can.flavour().name.to_owned(),
        None => from_now(at, now),
    };
    let hour = local(at).map_or_else(String::new, |time| time.format("%H:%M").to_string());
    [
        el().absolute(at_x - 0.5, 0.0)
            .w(1.0)
            .h(h)
            .fill(t.wash(0.38))
            .inert(),
        el().absolute(at_x - 4.5, at_y - 4.5)
            .size(9.0, 9.0)
            .radius(4.5)
            .fill(t.accent)
            .border(2.0, t.surface)
            .inert(),
        col()
            .key("monster-caffeine-reading")
            .absolute(tip_x, tip_y)
            .w(tip_w)
            .h(tip_h)
            .px(9.0)
            .center()
            .items_start()
            .gap(1.0)
            .radius(radius::CONTROL)
            .fill(t.raised)
            .border_gradient(1.0, t.bevel_top, t.bevel_bottom)
            .box_shadow(shadow(0.0, 4.0, 12.0, Color::BLACK.alpha(0.3)))
            .child(
                row()
                    .gap(5.0)
                    .center_y()
                    .child(
                        text(monster::caffeine_text(mg))
                            .font(ty::NUMERIC)
                            .color(t.text),
                    )
                    .child(text(format!("at {hour}")).font(ty::NUMERIC).color(t.muted)),
            )
            .child(text(below).font(ty::CAPTION).color(t.faint).truncate())
            .a11y_hidden()
            .inert(),
    ]
}

/// Clock hours under the chart, with Now, the planned can's time, and a moon where sleep comes
/// easily again.
#[allow(clippy::too_many_arguments)]
fn hours(
    t: &Theme,
    small: TextStyle,
    now: i64,
    planned: Option<i64>,
    (start, end): (i64, i64),
    w: f32,
    x: &impl Fn(i64) -> f32,
    shown: &Caffeine,
) -> El {
    let label = |at: i64, name: String, color: Color| {
        el().absolute(x(at) - 24.0, 0.0)
            .w(48.0)
            .center()
            .child(text(name).font(small).color(color))
    };
    let mut times = el().grow(1.0).min_w(0.0).h(14.0).a11y_hidden();
    // What stands here whatever the hour, which the hours keep clear of.
    let mut taken = vec![(x(now), 34.0)];
    times = times.child(label(now, "Now".to_owned(), t.muted));
    if let Some(at) = planned.filter(|at| x(*at) - x(now) >= 40.0) {
        let name = local(at).map_or_else(String::new, |time| time.format("%H:%M").to_string());
        times = times.child(label(at, name, t.accent));
        taken.push((x(at), 36.0));
    }
    let clear = |taken: &[(f32, f32)], at: f32, room: f32| {
        taken
            .iter()
            .all(|(other, half)| (at - other).abs() >= half.max(room))
    };
    let sleep = monster::CAFFEINE_SLEEP_MG;
    if let Some(at) = shown.falls_below(sleep as f32, now)
        && at < end
        && x(at) <= w - 8.0
        && clear(&taken, x(at), 20.0)
    {
        times = times.child(
            el().absolute(x(at) - 7.0, 0.0)
                .size(14.0, 14.0)
                .center()
                .help(format!(
                    "Sleep-ready {}, under {sleep} mg",
                    from_now(at, now)
                ))
                .child(icon(&icons::MOON, 11.0).color(t.muted)),
        );
        taken.push((x(at), 26.0));
    }
    let every = if w < 420.0 { 6 } else { 3 };
    // From the first whole hour on the local clock, which a half-hour time zone puts off UTC's.
    let into_hour = local(start).map_or(0, |time| i64::from(time.minute() * 60 + time.second()));
    let mut hour = start + (3600 - into_hour) % 3600;
    while hour < end {
        let at = x(hour);
        if let Some(time) = local(hour)
            && at >= 20.0
            && at <= w - 20.0
            && clear(&taken, at, 0.0)
            && time.hour() % every == 0
            && time.minute() == 0
        {
            times = times.child(label(hour, time.format("%H:%M").to_string(), t.faint));
        }
        hour += 3600;
    }
    times
}

/// The rows the gear opens under the chart: your weight, and what the estimate does outside this
/// page. They live here, not in Settings, which doesn't know the page.
fn options(s: &App, t: &Theme, k: &Kit) -> El {
    let options = s.caffeine;
    let signed_in = s.monster.online() && s.monster.session.is_some();
    let beside = if signed_in {
        "Yours, and anyone's who isn't hidden from the leaderboard."
    } else if s.monster.online() {
        "Yours. Other people's show once you're signed in."
    } else {
        "Yours, from the cans you add here."
    };
    let switch = |key: &'static str, label: &str, on: bool, next: settings::Caffeine| {
        Switch::new(on)
            .label(label)
            .hide_label()
            .on_toggle_tx(move |s: &mut App, tx| {
                super::super::dispatch(s, tx, Message::CaffeineOptions(next));
            })
            .build(k)
            .key(key)
    };
    let low = options.low();
    let mut warn = row().gap(12.0).center_y();
    if options.low_notice {
        warn = warn.child(
            slider(
                t,
                "monster-caffeine-low",
                "Low caffeine level",
                low as i32,
                format!("{low} milligrams"),
                Range {
                    min: *monster::CAFFEINE_LOW_RANGE.start() as i32,
                    max: *monster::CAFFEINE_LOW_RANGE.end() as i32,
                    step: monster::CAFFEINE_LOW_STEP as i32,
                    key_step: monster::CAFFEINE_LOW_STEP as i32,
                },
                |s| s.caffeine.low() as i32,
                move |value| {
                    Message::CaffeineOptions(settings::Caffeine {
                        low_mg: value.max(0) as u32,
                        ..options
                    })
                },
            )
            .w(160.0),
        );
    }
    warn = warn.child(switch(
        "monster-caffeine-warn",
        "Warn when caffeine runs low",
        options.low_notice,
        settings::Caffeine {
            low_notice: !options.low_notice,
            ..options
        },
    ));
    // Your weight, for a half-life nearer your own. Off, the estimate is for 70 kg.
    let weight = s.caffeine_weight;
    let mut weigh = row().gap(12.0).center_y();
    if let Some(kg) = weight {
        weigh = weigh.child(
            slider(
                t,
                "monster-caffeine-weight",
                "Your weight",
                kg as i32,
                format!("{kg} kilograms"),
                Range {
                    min: *monster::CAFFEINE_WEIGHT_RANGE.start() as i32,
                    max: *monster::CAFFEINE_WEIGHT_RANGE.end() as i32,
                    step: 1,
                    key_step: 1,
                },
                |s| s.caffeine_weight.unwrap_or(monster::CAFFEINE_WEIGHT_KG) as i32,
                |value| Message::CaffeineWeight(Some(value.max(0) as u32)),
            )
            .w(160.0),
        );
    }
    weigh = weigh.child(
        Switch::new(weight.is_some())
            .label("Use my weight")
            .hide_label()
            .on_toggle_tx(move |s: &mut App, tx| {
                let next = match weight {
                    Some(_) => None,
                    None => Some(monster::CAFFEINE_WEIGHT_KG),
                };
                super::super::dispatch(s, tx, Message::CaffeineWeight(next));
            })
            .build(k)
            .key("monster-caffeine-weigh"),
    );
    let weighing = match weight {
        Some(kg) => format!(
            "{kg} kg: half is gone every {:.1} hours. Kept on this computer.",
            monster::caffeine_half_life_hours(weight)
        ),
        None => "A heavier body holds caffeine a little longer. Kept on this computer.".to_owned(),
    };
    well(t)
        .key("monster-caffeine-options")
        .w_full()
        .child(form_row(
            t,
            "Show caffeine beside names",
            Some(beside),
            switch(
                "monster-caffeine-names",
                "Show caffeine beside names",
                options.beside_names,
                settings::Caffeine {
                    beside_names: !options.beside_names,
                    ..options
                },
            ),
        ))
        .children(s.monster.online().then(|| tell_channel(s, t, k)))
        .child(el().h(1.0).w_full().px(size::CARD_PAD).child(divider(t)))
        .child(form_row(
            t,
            "Warn when caffeine runs low",
            Some(&format!("A notice once you fall under {low} mg.")),
            warn,
        ))
        .child(el().h(1.0).w_full().px(size::CARD_PAD).child(divider(t)))
        .child(form_row(t, "Use my weight", Some(&weighing), weigh))
}

/// Whether the cards you open are told in your channel, which only happens with an identity
/// linked.
fn tell_channel(s: &App, t: &Theme, k: &Kit) -> El {
    const LABEL: &str = "Tell my channel about new cards";
    let linked = (s.monster.me.as_ref()).is_some_and(|me| !me.identities.is_empty());
    let on = s.announce_cards;
    col()
        .w_full()
        .child(el().h(1.0).w_full().px(size::CARD_PAD).child(divider(t)))
        .child(form_row(
            t,
            LABEL,
            (!linked).then_some("Works once you link an identity in Settings."),
            Switch::new(on)
                .label(LABEL)
                .hide_label()
                .on_toggle_tx(move |s: &mut App, tx| {
                    super::super::dispatch(s, tx, Message::AnnounceCards(!on));
                })
                .build(k)
                .key("monster-announce-cards"),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_has_room_for_one_more_can_and_grows_in_round_steps() {
        // One can tops out near 140 mg, and two at once near 290.
        assert_eq!(scale_top(0.0), 300.0);
        assert_eq!(scale_top(143.0), 300.0);
        assert_eq!(scale_top(286.0), 300.0);
        assert_eq!(scale_top(300.0), 400.0);
        assert_eq!(scale_top(429.0), 600.0);
        assert_eq!(scale_top(700.0), 800.0);
    }

    #[test]
    fn the_first_can_in_days_rises_from_the_moment_it_is_added() {
        let now = 1_000_000;
        let one = Caffeine::from_opened([now], now);
        assert_eq!(going(&one, now), "Rising from here");
        assert_eq!(going(&one, now + 1_200), "In you now, and rising");
        assert_eq!(going(&one, now + 4 * 3_600), "In you now, and fading");
        let none = Caffeine::from_opened([], now);
        assert_eq!(going(&none, now), "Nothing left in you");
    }
}
