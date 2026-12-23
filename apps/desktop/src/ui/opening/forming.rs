//! What the drink forms: the card, and the rarity in letters beside it. Every drop is given a
//! place, is drawn there, and runs down again. Lengths are millimetres around the middle of the
//! card.

use super::super::monster::cards::{CARD_RATIO, LARGE_CARD};
use super::letters::Letters;
use super::walkout::{POINTS_PER_MM, mix, smooth};
use flexspeak_fluid::{Dice, Particle, Place, State, swirl};

/// Drops on the card lie this far apart, behind the can.
const CARD_APART: f32 = 2.75;
const CARD_Z: f32 = -24.0;
const LETTERS_Z: f32 = 2.0;

/// Where the drops that form the card lie, around its middle: a honeycomb in its shape.
pub fn card_points() -> Vec<[f32; 2]> {
    let half_w = LARGE_CARD / 2.0 / POINTS_PER_MM - 2.2;
    let half_h = LARGE_CARD * CARD_RATIO / 2.0 / POINTS_PER_MM - 2.2;
    let corner = 8.0;
    let mut points = Vec::new();
    let (row_height, mut row) = (CARD_APART * 0.87, 0);
    loop {
        let y = -half_h + row as f32 * row_height;
        if y > half_h {
            return points;
        }
        let mut x = -half_w + if row % 2 == 0 { 0.0 } else { CARD_APART / 2.0 };
        while x <= half_w {
            let past = |v: f32, half: f32| (v.abs() - half + corner).max(0.0);
            if past(x, half_w).hypot(past(y, half_h)) <= corner {
                points.push([x, y]);
            }
            x += CARD_APART;
        }
        row += 1;
    }
}

/// How deep a drop lies in its place, and how large it is there.
pub fn lies(place: Place, apart: f32) -> (f32, f32) {
    match place {
        Place::Letter => (LETTERS_Z, (apart * 0.31).max(0.45)),
        Place::Card | Place::None => (CARD_Z, 1.0),
    }
}

/// Gives the free drops their places in the letters and the card, each one near it.
pub fn give_places(drops: &mut [Particle], letters: &Letters, dice: &mut Dice) {
    let free = |n: &usize| drops[*n].state == State::Free;
    let mut left: Vec<usize> = (0..drops.len()).filter(free).collect();
    left.sort_by(|a, b| drops[*a].at[0].total_cmp(&drops[*b].at[0]));

    // The letters take the drops on their own side, so few cross over, but not in a neat order,
    // which would show as a wave.
    let (mut before, mut after): (Vec<[f32; 2]>, Vec<[f32; 2]>) =
        letters.points.iter().partition(|at| at[0] < 0.0);
    before.sort_by(|a, b| a[0].total_cmp(&b[0]));
    after.sort_by(|a, b| b[0].total_cmp(&a[0]));
    for side in [&mut before, &mut after] {
        for n in 0..side.len() {
            let with = (n + (dice.random() * 60.0) as usize).min(side.len() - 1);
            side.swap(n, with);
        }
    }
    let after_from = left
        .len()
        .saturating_sub(after.len())
        .max(before.len().min(left.len()));
    let on_right = left.split_off(after_from);
    let mut middle = left.split_off(before.len().min(left.len()));
    let mut card = card_points();
    card.sort_by(|a, b| b[1].total_cmp(&a[1]));
    middle.sort_by(|a, b| drops[*b].at[1].total_cmp(&drops[*a].at[1]));

    let named = left
        .into_iter()
        .zip(before)
        .chain(on_right.into_iter().rev().zip(after))
        .map(|(n, at)| (n, at, Place::Letter));
    let card = middle
        .into_iter()
        .zip(card)
        .map(|(n, at)| (n, at, Place::Card));
    for (n, [x, y], place) in named.chain(card) {
        let (z, size) = lies(place, letters.apart);
        let drop = &mut drops[n];
        (drop.target, drop.place, drop.settled) = ([x, y, z], place, size);
    }
}

/// Draws a drop to its place on a spring that stiffens, through the air's swirl at first.
pub fn pull(drop: &mut Particle, into: f32, t: f32, dt: f32) {
    drop.state = State::Called;
    let letter = drop.place == Place::Letter;
    let tight = if letter { 17.0 } else { 19.0 };
    let w = mix(5.0, tight, smooth(0.0, 0.55, into));
    let push = swirl(drop.at, t);
    let astray = (1.0 - smooth(0.15, 0.6, into)) * dt;
    let strength = [900.0, 900.0, 700.0];
    for axis in 0..3 {
        let back = w * w * (drop.target[axis] - drop.at[axis]);
        drop.velocity[axis] += (back - 1.64 * w * drop.velocity[axis]) * dt;
        drop.velocity[axis] += push[axis] * strength[axis] * astray;
    }
    if letter && into > 0.6 {
        // The letters stand like jelly.
        drop.velocity[1] += 120.0 * (t * 5.0 + drop.at[0] * 0.09).sin() * dt;
        drop.velocity[2] += 160.0 * (t * 4.0 + drop.at[0] * 0.07).cos() * dt;
    }
}

/// The drink runs off the card from the top down: `run_off` is how far, 0 to 1.
pub fn run(drop: &mut Particle, run_off: f32, dice: &mut Dice) {
    let from_top = (95.0 - drop.at[1]) / 190.0;
    if run_off * 1.25 - 0.1 <= from_top + drop.seed * 0.10 {
        return;
    }
    drop.state = State::Loose;
    let [x, y, _] = drop.at;
    let out = (y * 0.4 + 20.0 * dice.spread()).atan2(x);
    let fast = 60.0 + 260.0 * dice.random();
    drop.velocity = [
        out.cos() * fast * 0.9 + dice.spread() * 60.0,
        -70.0 - 120.0 * dice.random(),
        30.0 + 120.0 * dice.random(),
    ];
}
