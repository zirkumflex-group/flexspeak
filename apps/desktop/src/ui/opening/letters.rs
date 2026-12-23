//! The names of the rarities as strokes for the drink to fill. A letter is one or more lines
//! through points in its own box, 0 to 1 across and up.

use std::f32::consts::{PI, TAU};

use crate::monster::Rarity;

/// Half of how thick a stroke is, in shares of the letters' height.
const HALF_STROKE: f32 = 0.105;
/// The room between two letters, in the same.
const GAP: f32 = 0.17;

type Stroke = Vec<[f32; 2]>;

/// Part of the ellipse that fills the box `[left, bottom, right, top]`, between two angles in
/// turns, counterclockwise from the right.
fn arc([left, bottom, right, top]: [f32; 4], from: f32, to: f32) -> Stroke {
    (0..=14)
        .map(|n| {
            let angle = (from + (to - from) * n as f32 / 14.0) * TAU;
            [
                (left + right) / 2.0 + (right - left) / 2.0 * angle.cos(),
                (bottom + top) / 2.0 + (top - bottom) / 2.0 * angle.sin(),
            ]
        })
        .collect()
}

/// How wide a letter is in shares of its height, and its strokes.
fn letter(letter: char) -> (f32, Vec<Stroke>) {
    let whole = [0.0, 0.0, 1.0, 1.0];
    let bowl = |bottom: f32, top: f32, end: f32| {
        let mut line = vec![[0.0, top]];
        line.extend(arc([2.0 * 0.55 - end, bottom, end, top], 0.25, -0.25));
        line.push([0.0, bottom]);
        line
    };
    match letter {
        'A' => (
            0.80,
            vec![
                vec![[0.0, 0.0], [0.5, 1.0], [1.0, 0.0]],
                vec![[0.18, 0.28], [0.82, 0.28]],
            ],
        ),
        'C' => (0.76, vec![arc(whole, 0.12, 0.88)]),
        'D' => (
            0.76,
            vec![vec![[0.0, 0.0], [0.0, 1.0]], bowl(0.0, 1.0, 1.0)],
        ),
        'E' => (
            0.60,
            vec![
                vec![[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0]],
                vec![[0.0, 0.5], [0.85, 0.5]],
            ],
        ),
        'G' => {
            let mut line = arc(whole, 0.12, 0.98);
            line.extend([[1.0, 0.45], [0.6, 0.45]]);
            (0.80, vec![line])
        }
        'H' => (
            0.76,
            vec![
                vec![[0.0, 0.0], [0.0, 1.0]],
                vec![[1.0, 0.0], [1.0, 1.0]],
                vec![[0.0, 0.5], [1.0, 0.5]],
            ],
        ),
        'I' => (HALF_STROKE * 2.0, vec![vec![[0.5, 0.0], [0.5, 1.0]]]),
        'L' => (0.58, vec![vec![[0.0, 1.0], [0.0, 0.0], [1.0, 0.0]]]),
        'M' => (
            0.96,
            vec![vec![
                [0.0, 0.0],
                [0.0, 1.0],
                [0.5, 0.3],
                [1.0, 1.0],
                [1.0, 0.0],
            ]],
        ),
        'N' => (
            0.78,
            vec![vec![[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]]],
        ),
        'O' => (0.84, vec![arc(whole, 0.0, 1.0)]),
        'R' => (
            0.72,
            vec![
                vec![[0.0, 0.0], [0.0, 1.0]],
                bowl(0.42, 1.0, 0.98),
                vec![[0.5, 0.42], [1.0, 0.0]],
            ],
        ),
        'T' => (
            0.70,
            vec![vec![[0.0, 1.0], [1.0, 1.0]], vec![[0.5, 1.0], [0.5, 0.0]]],
        ),
        'U' => {
            let mut line = vec![[0.0, 1.0]];
            line.extend(arc([0.0, 0.0, 1.0, 0.8], 0.5, 1.0));
            line.push([1.0, 1.0]);
            (0.76, vec![line])
        }
        'Y' => (
            0.78,
            vec![
                vec![[0.0, 1.0], [0.5, 0.46], [1.0, 1.0]],
                vec![[0.5, 0.46], [0.5, 0.0]],
            ],
        ),
        _ => (0.0, Vec::new()),
    }
}

/// How wide a word is, in shares of its height.
fn breadth(word: &str) -> f32 {
    let wide: f32 = word.chars().map(|c| letter(c).0 + GAP).sum();
    wide - GAP
}

/// How far a point is from a line through some points.
fn away([x, y]: [f32; 2], line: &[[f32; 2]]) -> f32 {
    let one = |pair: &[[f32; 2]]| {
        let ([ax, ay], [bx, by]) = (pair[0], pair[1]);
        let (ex, ey, wx, wy) = (bx - ax, by - ay, x - ax, y - ay);
        let along = ((wx * ex + wy * ey) / (ex * ex + ey * ey).max(1e-9)).clamp(0.0, 1.0);
        (wx - ex * along).hypot(wy - ey * along)
    };
    line.windows(2).map(one).fold(f32::MAX, f32::min)
}

/// The letters are never smaller than this: a stroke would be thinner than a drop.
const SMALLEST: f32 = 18.0;

/// The rarity's name in points for particles, half of it on each side of the card.
#[derive(Default)]
pub struct Letters {
    /// Around the card's middle, in millimetres.
    pub points: Vec<[f32; 2]>,
    /// How far apart they are.
    pub apart: f32,
}

/// Lays the name out with at most `most` points. `half` is how far the cabinet reaches to each
/// side, `inner` where the name may start, and `tallest` how tall it may get. There is none
/// where the room is too narrow to read it, nor for a Common, which comes without a fuss.
pub fn lay_out(rarity: Rarity, half: f32, inner: f32, tallest: f32, most: usize) -> Letters {
    let name = rarity.name().to_uppercase();
    let (left, right) = name.split_at(name.len().div_ceil(2));
    let widest = breadth(left).max(breadth(right));
    let height = ((half - inner) / widest).min(tallest);
    if height < SMALLEST || rarity == Rarity::Common {
        return Letters::default();
    }
    // Further apart until there are few enough of them.
    let mut apart = 1.4;
    loop {
        let mut points = Vec::new();
        for (word, mut x) in [(left, -inner - breadth(left) * height), (right, inner)] {
            for c in word.chars() {
                let (width, strokes) = letter(c);
                let size = [width * height, height];
                fill(&strokes, [x, -height / 2.0], size, apart, &mut points);
                x += (width + GAP) * height;
            }
        }
        if points.len() <= most {
            return Letters { points, apart };
        }
        apart *= 1.08;
    }
}

/// Puts points on a honeycomb over the letter in the box at `corner`, `size` large.
fn fill(
    strokes: &[Stroke],
    corner: [f32; 2],
    [w, h]: [f32; 2],
    apart: f32,
    points: &mut Vec<[f32; 2]>,
) {
    let thick = HALF_STROKE * h;
    // The drops' own size makes up the rest of the stroke.
    let inside = (thick - apart * 0.5).max(thick * 0.4);
    // The strokes' middles, in from the box by half their thickness.
    let lines: Vec<Stroke> = strokes
        .iter()
        .map(|line| {
            let place = |[x, y]: &[f32; 2]| {
                [
                    thick + x * (w - thick * 2.0).max(0.0),
                    thick + y * (h - thick * 2.0),
                ]
            };
            line.iter().map(place).collect()
        })
        .collect();
    let row_height = apart * (PI / 3.0).sin();
    let (rows, columns) = ((h / row_height) as i32, (w / apart) as i32 + 1);
    for row in 0..=rows {
        for column in 0..=columns {
            let shift = if row % 2 == 0 { 0.0 } else { apart / 2.0 };
            let at = [column as f32 * apart + shift, row as f32 * row_height];
            if lines.iter().any(|line| away(at, line) < inside) {
                points.push([corner[0] + at[0], corner[1] + at[1]]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rarity_can_be_spelled() {
        for rarity in Rarity::ALL {
            for c in rarity.name().to_uppercase().chars() {
                assert!(!letter(c).1.is_empty(), "{c}");
            }
        }
    }

    #[test]
    fn the_name_stands_on_both_sides_of_the_card_and_in_the_cabinet() {
        for rarity in Rarity::ALL.into_iter().skip(1) {
            for half in [200.0, 355.0] {
                let points = lay_out(rarity, half, 88.0, 62.0, 3000).points;
                assert!((200..=3000).contains(&points.len()), "{rarity:?} in {half}");
                for [x, y] in &points {
                    assert!(x.abs() >= 87.0 && x.abs() <= half + 1.0, "{rarity:?} {x}");
                    assert!(y.abs() <= 32.0);
                }
                assert!(points.iter().any(|p| p[0] < 0.0) && points.iter().any(|p| p[0] > 0.0));
            }
        }
    }

    #[test]
    fn a_common_and_a_narrow_cabinet_have_no_letters() {
        let none = |rarity, half| lay_out(rarity, half, 88.0, 62.0, 3000).points.is_empty();
        assert!(none(Rarity::Common, 355.0));
        assert!(none(Rarity::Legendary, 130.0));
    }
}
