//! How a month went: everyone's points as they grew from day to day. Pointing at a day reads off
//! who had how many then.

use rune::{
    Color, Cursor, Cx, El, KeyEvent, LineCap, PointerEvent, Shape, TextStyle, Tx, canvas, col, el,
    row, text,
};

use super::super::charts::color_key;
use super::super::theme::{Theme, radius, shadow, size, ty};
use super::cards::dot;
use super::leaderboard::{Shown, month_name, part};
use super::podium::medal;
use crate::App;
use crate::monster::facts::thousands;
use crate::monster::places::Place;
use crate::monster::points::{Day, Month};

const CHART: &str = "monster-race";
const HEIGHT: f32 = 190.0;
/// The room for the scale on the left, and for the names where the lines end.
const SCALE: f32 = 42.0;
const NAMES: f32 = 104.0;
/// The most lines there are, so that they can be told apart; yours is always one.
const LINES: usize = 8;
/// The fewest days there is room for.
const FEWEST: u32 = 7;
/// What a day's reading is wide, and a line of it high.
const TIP: f32 = 156.0;
const TIP_LINE: f32 = 17.0;

/// Someone's line: their points at the end of each day, from the day before the 1st.
struct Line<'a> {
    place: &'a Place<'a>,
    points: Vec<u32>,
    ink: Color,
}

impl Line<'_> {
    fn at(&self, day: u32) -> u32 {
        let last = self.points.len() - 1;
        self.points[(day as usize).min(last)]
    }
}

/// The month's race, once there is one: two people with points, and two days to go between.
pub fn race(s: &App, cx: &mut Cx<App>, t: &Theme, shown: Shown, places: &[Place]) -> Option<El> {
    let month = shown.month;
    let days = month.days();
    let until = if shown.running {
        Day::of(crate::clock::timestamp()).day.min(days)
    } else {
        days
    };
    let lines = lines(t, month, until, places);
    if lines.len() < 2 || until < 2 {
        return None;
    }
    let most = lines.iter().map(|line| line.at(until)).max().unwrap_or(0);
    let (top, step) = scale(most);
    let w = cx
        .layout_size(CHART)
        .map_or(size::CHART_MIN_WIDTH, |[w, _]| w);
    let h = HEIGHT;
    let across = (w - NAMES).max(1.0);
    // Early in a month the days to come would take most of the room.
    let days = days.min((until + until / 4).max(FEWEST));
    let x = move |day: u32| across * day as f32 / days as f32;
    let y = move |points: u32| 6.0 + (h - 8.0) * (1.0 - points as f32 / top as f32);

    let grid = t.wash(0.06);
    let drawn: Vec<(&[u32], [u32; 4])> = lines
        .iter()
        .map(|line| (&line.points[..], color_key(line.ink)))
        .collect();
    let curves = rune::memo(
        "chart-monster-race",
        (w.to_bits(), days, top, drawn, color_key(grid)),
        || {
            let mut shape = Shape::new();
            let mut mark = 0;
            while mark <= top {
                shape = shape.line([0.0, y(mark)], [across, y(mark)], 1.0, LineCap::Butt, grid);
                mark += step;
            }
            // The leader's is drawn last, over the others.
            for line in lines.iter().rev() {
                let points = line.points.iter().enumerate();
                let points: Vec<[f32; 2]> = points
                    .map(|(day, points)| [x(day as u32), y(*points)])
                    .collect();
                let end = points[points.len() - 1];
                shape = shape.stroke(points, 2.0, line.ink).line(
                    end,
                    end,
                    7.0,
                    LineCap::Round,
                    line.ink,
                );
            }
            canvas(shape)
        },
    )
    .absolute(0.0, 0.0)
    .w(w)
    .h(h)
    .a11y_hidden();

    let read = s.ui.monster.race_day.filter(|day| *day <= until);
    let to_day = move |at: f32| ((at / across * days as f32).round() as u32).clamp(1, until);
    let mut plot = el()
        .key(CHART)
        .w_full()
        .h(h)
        .role("slider")
        .label("Everyone's points on a day of the month")
        .a11y_value(reading_aloud(&lines, month, read.unwrap_or(until)))
        .focusable(true)
        .focus_ring(2.0, 2.0, t.accent.alpha(0.7))
        .cursor(Cursor::Crosshair)
        .on_pointer_move_local(move |s: &mut App, p: PointerEvent, tx: &mut Tx| {
            let day = (p.x <= across + 6.0).then(|| to_day(p.x));
            if s.ui.monster.race_day == day {
                tx.live_only();
            }
            s.ui.monster.race_day = day;
        })
        .on_hover_change(|s: &mut App, inside, _| {
            if !inside {
                s.ui.monster.race_day = None;
            }
        })
        .on_key(move |s: &mut App, key: &KeyEvent, _: &mut Tx| {
            let from = s.ui.monster.race_day.unwrap_or(until);
            s.ui.monster.race_day = match key.key {
                rune::Key::Left => Some(from.saturating_sub(1).max(1)),
                rune::Key::Right => Some((from + 1).min(until)),
                rune::Key::Home => Some(1),
                rune::Key::End => Some(until),
                rune::Key::Escape if s.ui.monster.race_day.is_some() => None,
                _ => return false,
            };
            true
        })
        .child(curves);
    let ends: Vec<f32> = lines.iter().map(|line| y(line.at(until))).collect();
    for (line, at) in lines.iter().zip(spread(&ends, 15.0, h)) {
        let you = line.place.person.you;
        plot = plot.child(
            text(line.place.person.name.clone())
                .font(if you { ty::SMALL_STRONG } else { ty::SMALL })
                .color(if you { t.text } else { t.muted })
                .absolute(x(until) + 9.0, at - 8.0)
                .w(NAMES - 10.0)
                .truncate()
                .opacity(if read.is_some() { 0.35 } else { 1.0 })
                .a11y_hidden()
                .inert(),
        );
    }
    if let Some(day) = read {
        plot = plot.child(
            el().absolute(x(day) - 0.5, 0.0)
                .w(1.0)
                .h(h)
                .fill(t.wash(0.3))
                .inert(),
        );
        for line in lines.iter().rev() {
            plot = plot.child(
                el().absolute(x(day) - 4.0, y(line.at(day)) - 4.0)
                    .size(8.0, 8.0)
                    .radius(4.0)
                    .fill(line.ink)
                    .border(1.5, t.surface)
                    .inert(),
            );
        }
        plot = plot.child(reading(t, &lines, month, day, x(day), w));
    }

    let small = TextStyle::new(10.0, 400.0).features("'tnum' 1");
    let mut marks = el().size(SCALE, h).a11y_hidden();
    let mut mark = 0;
    while mark <= top {
        marks = marks.child(
            text(thousands(mark))
                .font(small)
                .color(t.faint)
                .absolute(0.0, (y(mark) - 7.0).clamp(-2.0, h - 11.0)),
        );
        mark += step;
    }
    let mut dates = el().grow(1.0).min_w(0.0).h(14.0).a11y_hidden();
    for day in (1..=days).step_by(if days > 14 { 7 } else { 1 }) {
        dates =
            dates.child(el().absolute(x(day) - 12.0, 0.0).w(24.0).center().child(
                text(day.to_string()).font(small).color(if day <= until {
                    t.muted
                } else {
                    t.faint
                }),
            ));
    }
    let chart = col()
        .w_full()
        .gap(4.0)
        .child(
            row()
                .w_full()
                .child(marks)
                .child(el().grow(1.0).min_w(0.0).child(plot)),
        )
        .child(row().w_full().child(el().w(SCALE).h(14.0)).child(dates));
    Some(part(t, "The Race", chart).key("monster-race-part"))
}

/// The lines of those with a place, best first.
fn lines<'a>(t: &Theme, month: Month, until: u32, places: &'a [Place<'a>]) -> Vec<Line<'a>> {
    places
        .iter()
        .enumerate()
        .filter(|(at, place)| place.place.is_some() && (*at < LINES || place.person.you))
        .filter_map(|(_, place)| {
            let days = &place.person.month(month)?.days;
            let mut sum = 0;
            let mut points = vec![0];
            for day in 0..until as usize {
                sum += days.get(day).copied().unwrap_or(0);
                points.push(sum);
            }
            let ink = match place.place {
                Some(n @ 1..=3) => medal(t, n),
                _ if place.person.you => t.accent,
                _ => t.wash(0.32),
            };
            Some(Line { place, points, ink })
        })
        .collect()
}

/// Where the scale ends for this many points, and how far its marks are apart.
fn scale(most: u32) -> (u32, u32) {
    let step = [100, 250, 500, 1_000, 2_500, 5_000, 10_000]
        .into_iter()
        .find(|step| most <= step * 4)
        .unwrap_or(25_000);
    (most.div_ceil(step).max(1) * step, step)
}

/// The heights `at`, moved so far apart that none is closer than `gap` to the next and all are
/// within `h`, each as near to its own as that lets it be.
fn spread(at: &[f32], gap: f32, h: f32) -> Vec<f32> {
    let mut order: Vec<usize> = (0..at.len()).collect();
    order.sort_by(|a, b| at[*a].total_cmp(&at[*b]));
    let mut placed = vec![0.0; at.len()];
    let mut least = 6.0_f32;
    for one in &order {
        placed[*one] = at[*one].max(least);
        least = placed[*one] + gap;
    }
    let mut most = h - 4.0;
    for one in order.iter().rev() {
        placed[*one] = placed[*one].min(most);
        most = placed[*one] - gap;
    }
    placed
}

/// Everyone's points on a day, best first.
fn standings<'a>(lines: &'a [Line], day: u32) -> Vec<(&'a Line<'a>, u32)> {
    let mut then: Vec<(&Line, u32)> = lines.iter().map(|line| (line, line.at(day))).collect();
    then.sort_by_key(|(_, points)| std::cmp::Reverse(*points));
    then
}

fn date_of(month: Month, day: u32) -> String {
    format!("{day} {}", month_name(month))
}

fn reading_aloud(lines: &[Line], month: Month, day: u32) -> String {
    let then: Vec<String> = standings(lines, day)
        .iter()
        .map(|(line, points)| format!("{} {points}", line.place.person.name))
        .collect();
    format!("{}: {}", date_of(month, day), then.join(", "))
}

/// What the lines say on a day, beside it on whichever side has room.
fn reading(t: &Theme, lines: &[Line], month: Month, day: u32, at: f32, w: f32) -> El {
    let left = if at + 12.0 + TIP <= w {
        at + 12.0
    } else {
        (at - 12.0 - TIP).max(0.0)
    };
    let rows = standings(lines, day).into_iter().map(|(line, points)| {
        row()
            .w_full()
            .h(TIP_LINE)
            .gap(6.0)
            .center_y()
            .child(dot(line.ink, 6.0))
            .child(
                text(line.place.person.name.clone())
                    .font(ty::SMALL)
                    .color(t.text)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(text(thousands(points)).font(ty::NUMERIC).color(t.text))
    });
    col()
        .key("monster-race-reading")
        .absolute(left, 2.0)
        .w(TIP)
        .px(10.0)
        .py(7.0)
        .radius(radius::CONTROL)
        .fill(t.raised)
        .border_gradient(1.0, t.bevel_top, t.bevel_bottom)
        .box_shadow(shadow(0.0, 4.0, 12.0, Color::BLACK.alpha(0.3)))
        .child(
            text(date_of(month, day))
                .font(ty::CAPTION)
                .color(t.muted)
                .mb(3.0),
        )
        .children(rows)
        .a11y_hidden()
        .inert()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_ends_just_over_the_leader() {
        assert_eq!(scale(0), (100, 100));
        assert_eq!(scale(600), (750, 250));
        assert_eq!(scale(3_600), (4_000, 1_000));
        assert_eq!(scale(14_250), (15_000, 5_000));
        assert_eq!(scale(155_000), (175_000, 25_000));
    }

    #[test]
    fn names_at_the_lines_ends_keep_apart_and_in_order() {
        let apart = spread(&[20.0, 22.0, 100.0, 21.0], 15.0, 190.0);
        assert_eq!(apart, [20.0, 50.0, 100.0, 35.0]);
        // At the bottom they move up instead.
        let low = spread(&[186.0, 186.0, 180.0], 15.0, 190.0);
        assert_eq!(low, [171.0, 186.0, 156.0]);
    }
}
