//! What happens in an opening, moment by moment: how the can shakes, holds still and bursts, and
//! what every drop of the drink does. Lengths are millimetres around the middle of the card,
//! x to the right, y up and z toward you; times are seconds from the opening's start.

use std::f32::consts::TAU;

use rune_fx::rgb;

use super::super::monster::cards::{CARD_RATIO, LARGE_CARD};
use super::fluid::{Dice, Fluid, Particle, Place, State, Vec3, swirl};
use super::letters::{Letters, lay_out};
use crate::monster::{self, Beat, Rarity};

/// Points a millimetre takes at the depth of the card: the can is a little smaller than life.
pub const POINTS_PER_MM: f32 = 1.733;
/// How far the eye is from the card.
pub const EYE: f32 = 620.0;
/// The liquid moves on in steps of this, whatever the screen's rate.
pub const STEP: f32 = 1.0 / 60.0;
const SUBSTEPS: usize = 3;

/// How the can stands still: how far it reaches to each side, and how much smaller it is on the
/// card than in your hand.
const CAN_HALF: f32 = 40.0;
const ON_CARD: f32 = 0.645;
const ON_CARD_Y: f32 = 14.3;

/// The room between the card and the letters beside it, and how tall those get, in points.
const APART: f32 = 34.0;
const TALLEST: f32 = 106.0;

/// How many shakes a second.
const SHAKES: f32 = 3.05;

/// Rotation, by columns.
pub type Turn = [Vec3; 3];

pub fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn blend(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    [0, 1, 2].map(|n| mix(a[n], b[n], t))
}

/// Eases in past the end and back to it.
fn overshoot(length: f32, x: f32) -> f32 {
    let t = (x / length).clamp(0.0, 1.0) - 1.0;
    1.0 + 2.3 * t * t * t + 1.3 * t * t
}

fn turned(by: &Turn, v: Vec3) -> Vec3 {
    [0, 1, 2].map(|n| by[0][n] * v[0] + by[1][n] * v[1] + by[2][n] * v[2])
}

fn unturned(by: &Turn, v: Vec3) -> Vec3 {
    [0, 1, 2].map(|n| by[n][0] * v[0] + by[n][1] * v[1] + by[n][2] * v[2])
}

/// Leaning left by `roll` after tipping toward you by `pitch`.
fn lean(roll: f32, pitch: f32) -> Turn {
    let ((sr, cr), (sp, cp)) = (roll.sin_cos(), pitch.sin_cos());
    [
        [cr, sr, 0.0],
        [-sr * cp, cr * cp, sp],
        [sr * sp, -cr * sp, cp],
    ]
}

fn linear(colour: u32) -> Vec3 {
    rgb(colour).0
}

/// The can at one moment.
#[derive(Debug, Clone, Copy)]
pub struct Can {
    pub at: Vec3,
    pub turn: Turn,
    pub scale: f32,
    pub spin: f32,
    /// The tab's angle, how far the mouth is pushed in, and how far the lid bulges.
    pub lift: f32,
    pub depth: f32,
    pub bulge: f32,
    /// How visible it is, and how wet its sleeve.
    pub shown: f32,
    pub wet: f32,
    /// Its print: base, main, high and second colour.
    pub print: [Vec3; 4],
}

/// The light in the cabinet at one moment.
#[derive(Debug, Clone, Copy, Default)]
pub struct Light {
    pub colour: Vec3,
    /// The drink's colour where it comes out, and the light along the can's edges.
    pub drink: Vec3,
    pub rim: Vec3,
    /// Where it comes from.
    pub from: [f32; 2],
    pub fog: f32,
    pub glow: f32,
    pub ring: f32,
    pub ring_strength: f32,
    pub bloom: f32,
    /// How far the light reaches past its usual, and how much the drink in the mouth fizzes.
    pub spread: f32,
    pub fizz: f32,
    /// How far everything is knocked aside, in points.
    pub kick: [f32; 2],
}

pub struct Shake {
    pub rarity: Rarity,
    pub fluid: Fluid,
    dice: Dice,
    /// How far the liquid has been worked out.
    pub time: f32,
    rungs: Vec<f32>,
    stop: f32,
    crack: f32,
    gather: f32,
    formed: f32,
    drip: f32,
    end: f32,
    /// How large the burst is, 0 to 1.
    big: f32,
    /// How far the can may swing in this cabinet, 0 to 1.
    swing: f32,
    print: [Vec3; 4],
    /// The drink's own colour, then each rarity's up to the card's.
    colours: Vec<Vec3>,
    letters: Letters,
    /// Drops still in the can; `None` until the mouth gives.
    left: Option<usize>,
    called: bool,
}

/// How many drops a can of each rarity has in it.
const DROPS: [usize; 5] = [1100, 4700, 5000, 6200, 6800];
const BIG: [f32; 5] = [0.13, 0.32, 0.46, 0.75, 1.0];
/// Drops on the card lie this far apart, behind the can.
const CARD_APART: f32 = 2.75;
const CARD_Z: f32 = -24.0;
const LETTERS_Z: f32 = 2.0;

impl Shake {
    /// An opening seen from `now` on, in a cabinet `room` points wide.
    pub fn new(rarity: Rarity, palette: [u32; 4], room: f32, now: f32) -> Self {
        let n = rarity.index();
        let seconds = |ms: u32| ms as f32 / 1000.0;
        let begins = |beat: Beat| seconds(beat.begins(rarity));
        let (crack, formed) = (begins(Beat::Burst), begins(Beat::Card));
        let end = formed + seconds(Beat::Card.millis(rarity));
        let print = palette.map(linear);
        let half = room / 2.0 / POINTS_PER_MM;
        let inner = (LARGE_CARD / 2.0 + APART) / POINTS_PER_MM;
        // The card takes its drops first; what is left over is for the letters.
        let spare = DROPS[n].saturating_sub(card_points().len());
        // What can be seen of a stretch before `now` is over by it, except for the burst, which
        // has to be worked out from its beginning.
        let time = if now < crack {
            (now - 0.5).max(0.0)
        } else if now < formed {
            crack
        } else {
            formed
        };
        Self {
            rarity,
            fluid: Fluid::default(),
            dice: Dice::new(),
            time,
            rungs: monster::rungs(rarity)
                .iter()
                .map(|ms| seconds(*ms))
                .collect(),
            stop: begins(Beat::Hush),
            crack,
            gather: crack + seconds(monster::gather_ms(rarity)),
            formed,
            drip: end - seconds(monster::DRIP_MS),
            end,
            big: BIG[n],
            swing: ((half - CAN_HALF) / 62.0).clamp(0.2, 1.0),
            print,
            colours: colours(rarity, print[1]),
            letters: lay_out(rarity, half - 6.0, inner, TALLEST / POINTS_PER_MM, spare),
            left: None,
            called: false,
        }
    }

    fn n(&self) -> usize {
        self.rarity.index()
    }

    /// How many rarities the light has climbed.
    fn level(&self, t: f32) -> f32 {
        let climbed = |at: &f32| smooth(at - 0.05, at + 0.18, t);
        self.rungs.iter().map(climbed).sum()
    }

    fn colour(&self, heat: f32) -> Vec3 {
        let last = self.colours.len() - 1;
        let below = (heat.max(0.0) as usize).min(last);
        let above = (below + 1).min(last);
        blend(
            self.colours[below],
            self.colours[above],
            (heat - below as f32).clamp(0.0, 1.0),
        )
    }

    /// The colour a drop is drawn in.
    pub fn drop_colour(&self, drop: &Particle) -> Vec3 {
        if drop.state == State::Water {
            [0.75, 0.85, 0.95]
        } else {
            self.colour(drop.heat)
        }
    }

    /// How hard it shakes, and where in a shake it is, in radians.
    fn shaking(&self, t: f32) -> (f32, f32) {
        let on = smooth(0.40, 0.58, t) * (1.0 - smooth(self.stop - 0.06, self.stop + 0.14, t));
        (on, (t - 0.40) * TAU * SHAKES)
    }

    pub fn can(&self, t: f32) -> Can {
        let (level, crack, stop) = (self.level(t), self.crack, self.stop);
        let (on, phase) = self.shaking(t);
        let hand = phase.sin();
        let swing = (26.0 + 9.0 * level) * on * self.swing;
        let mut x = swing * hand * 1.15;
        let mut y = mix(-210.0, -6.0, overshoot(0.42, t)) + swing * 0.22 * (phase * 2.0).cos();
        let mut z = 0.0;
        let mut roll = -0.27 * on * (phase - 0.55).sin() * (1.0 + 0.12 * level);
        let mut pitch = 0.16;
        let mut spin = 0.35 + 0.5 * (t * 1.9).sin() * on;
        let mut scale = 1.0;

        // Once it holds still it trembles with what is in it.
        let still = if t < crack {
            smooth(stop, crack - 0.05, t)
        } else {
            0.0
        };
        let tremble = (on * 0.35 + still) * (0.5 + 0.45 * self.n() as f32);
        x += tremble * 0.85 * (t * 173.0).sin();
        y += tremble * 0.6 * (t * 211.0).sin();
        roll += tremble * 0.006 * (t * 190.0).sin();
        let toward = smooth(stop + 0.02, crack - 0.06, t);
        pitch = mix(pitch, 0.62, toward);
        y = mix(y, -26.0, toward);
        z = mix(z, 24.0, toward);
        spin = mix(spin, 0.0, toward);
        scale *= 1.0 + 0.02 * level * toward;

        if t >= crack {
            // Knocked back by its own jet.
            let q = t - crack;
            let knock = (-q * 5.5).exp() * (q * 15.0).cos() * (q * 30.0).min(1.57).sin();
            y -= 24.0 * self.big * knock;
            z -= 75.0 * self.big * (-q * 3.0).exp() * (q * 18.0).min(1.57).sin();
            pitch += 0.16 * self.big * knock;
            roll += 0.05 * (q * 9.0).sin() * (-q * 2.0).exp();
        }
        // Home, to its place on the card, with one turn.
        let home = smooth(self.gather - 0.05, self.formed + 0.05, t);
        x = mix(x, 0.0, home);
        y = mix(y, ON_CARD_Y, home);
        z = mix(z, 2.0, home);
        pitch = mix(pitch, 0.2, home);
        roll = mix(roll, 0.0, home);
        scale = mix(scale, ON_CARD, home);
        spin = mix(spin, 0.4 + TAU, home);

        let strain = 0.55 * level * f32::from(t < crack) + 1.4 * still;
        let shut = 1.0 - smooth(self.gather, self.gather + 0.25, t);
        let mut print = self.print;
        if self.rarity == Rarity::Legendary {
            // Its can is gold on the card.
            let gold = smooth(crack + 0.1, self.formed - 0.1, t);
            let golds = [0xa86c12, 0xffd36a, 0xfff0b8, 0xe09a22].map(linear);
            print = [0, 1, 2, 3].map(|n| blend(self.print[n], golds[n], gold));
        }
        Can {
            at: [x, y, z],
            turn: lean(roll, pitch),
            scale,
            spin,
            lift: 1.05
                * smooth(crack - 0.1, crack + 0.02, t)
                * (1.0 - 0.85 * smooth(crack + 0.2, crack + 0.42, t))
                * shut,
            depth: 13.0 * smooth(crack - 0.015, crack + 0.05, t) * shut,
            bulge: strain,
            shown: 1.0 - smooth(self.formed + 0.10, self.formed + 0.26, t),
            wet: 1.0 - smooth(self.gather, self.formed, t),
            print,
        }
    }

    pub fn burst(&self, t: f32) -> bool {
        t >= self.crack
    }

    pub fn light(&self, t: f32) -> Light {
        let (level, crack, big) = (self.level(t), self.crack, self.big);
        let can = self.can(t);
        let burst = self.burst(t);
        let since = (t - crack).max(0.0);
        let own = self.colours[self.colours.len() - 1];
        let dim = [0.20, 0.26, 0.30];
        let colour = if self.n() == 0 {
            blend(dim, own, smooth(0.6, 1.0, t) * 0.6)
        } else if burst {
            own
        } else {
            blend(dim, self.colour(level), level.min(1.0))
        };
        let calm = if burst {
            0.0
        } else {
            smooth(self.stop, crack - 0.03, t)
        };
        let gone = 1.0 - smooth(self.drip, self.end - 0.05, t);
        let fog = if burst {
            mix(1.15 * big + 0.1, 0.30 * big, smooth(crack, crack + 1.3, t)) * gone
        } else {
            (0.10 + 0.17 * level) * smooth(0.0, 0.5, t) * (1.0 - 0.82 * calm)
        };
        let mut light = Light {
            colour,
            drink: own,
            rim: colour.map(|v| v * (0.35 + 0.42 * level) * (1.0 - 0.45 * calm)),
            from: [can.at[0], can.at[1] + if burst { 50.0 } else { 0.0 }],
            fog,
            glow: if burst {
                2.6 * big * (-since * 4.0).exp()
            } else {
                0.4 * level * (1.0 - calm)
            },
            bloom: 0.5
                + if burst {
                    0.3 * big * (-since * 1.6).exp()
                } else {
                    0.0
                },
            spread: level * 0.5,
            fizz: (-since * 2.0).exp(),
            ..Light::default()
        };
        // A ring runs out at every rung, and a larger one as the mouth gives.
        let mut ring = |at: f32, lasts: f32, reach: f32, strength: f32| {
            let q = (t - at) / lasts;
            if (0.0..1.0).contains(&q) {
                light.ring = 15.0 + reach * (1.0 - (1.0 - q).powf(2.1));
                light.ring_strength = strength * (1.0 - q).powf(1.6);
            }
        };
        for at in &self.rungs {
            ring(*at, 0.6, 300.0, 0.85);
        }
        ring(crack, 0.8, 460.0, 1.5 * big);
        if burst {
            let kick = big * (-since * 8.0).exp();
            light.kick = [kick * 4.7 * (t * 97.0).sin(), kick * 6.0 * (t * 83.0).cos()];
        }
        light
    }

    /// Works the liquid out up to `t`, at most `steps` steps of it. The rest follows with the
    /// next frames: a computer too slow for it sees it run a little late, not stop.
    pub fn advance(&mut self, t: f32, steps: usize) {
        // Seen first with its card there, skipped, or too slow to have its drink in place by then.
        let behind = (t - self.time) / STEP > steps as f32;
        if t >= self.formed && !self.called && (behind || self.time >= self.formed) {
            self.skip();
        }
        for _ in 0..steps {
            if self.time + STEP > t {
                return;
            }
            self.time += STEP;
            self.step();
        }
    }

    /// Straight to the formed card: every drop is where it belongs.
    fn skip(&mut self) {
        self.time = self.formed;
        self.called = true;
        self.left = Some(0);
        self.fluid.particles.clear();
        if self.n() == 0 {
            return;
        }
        let heat = self.n() as f32;
        let letters = std::mem::take(&mut self.letters);
        let card = card_points().into_iter().map(|at| (at, Place::Card));
        let named = letters.points.iter().map(|at| (*at, Place::Letter));
        for ([x, y], place) in card.chain(named) {
            let (z, size) = self.place(place, letters.apart);
            let seed = self.dice.random();
            self.fluid
                .add([x, y, z], [0.0; 3], size, seed, State::Called);
            if let Some(drop) = self.fluid.particles.last_mut() {
                (drop.target, drop.place, drop.settled) = ([x, y, z], place, size);
                (drop.heat, drop.age) = (heat, 1.0);
            }
        }
        self.letters = letters;
    }

    /// How deep a drop lies in its place, and how large it is there.
    fn place(&self, place: Place, apart: f32) -> (f32, f32) {
        match place {
            Place::Letter => (LETTERS_Z, (apart * 0.31).max(0.45)),
            Place::Card | Place::None => (CARD_Z, 1.0),
        }
    }

    /// Gives every drop its place: the card, a letter, or none.
    fn call(&mut self) {
        self.called = true;
        for n in 0..self.fluid.particles.len() {
            self.fluid.particles[n].delay = self.dice.random() * 0.22;
            self.fluid.particles[n].settled = 0.8;
        }
        if self.n() == 0 {
            return;
        }
        let drops = &self.fluid.particles;
        let free = |n: &usize| drops[*n].state == State::Free;
        let mut left: Vec<usize> = (0..drops.len()).filter(free).collect();
        left.sort_by(|a, b| drops[*a].at[0].total_cmp(&drops[*b].at[0]));

        // The letters take the drops on their own side, so few cross over, but not in a neat
        // order, which would show as a wave.
        let (mut before, mut after): (Vec<[f32; 2]>, Vec<[f32; 2]>) =
            self.letters.points.iter().partition(|at| at[0] < 0.0);
        before.sort_by(|a, b| a[0].total_cmp(&b[0]));
        after.sort_by(|a, b| b[0].total_cmp(&a[0]));
        for side in [&mut before, &mut after] {
            for n in 0..side.len() {
                let with = (n + (self.dice.random() * 60.0) as usize).min(side.len() - 1);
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
        let drops = &self.fluid.particles;
        middle.sort_by(|a, b| drops[*b].at[1].total_cmp(&drops[*a].at[1]));

        let apart = self.letters.apart;
        let letters = left
            .into_iter()
            .zip(before)
            .chain(on_right.into_iter().rev().zip(after))
            .map(|(n, at)| (n, at, Place::Letter));
        let card = middle
            .into_iter()
            .zip(card)
            .map(|(n, at)| (n, at, Place::Card));
        for (n, [x, y], place) in letters.chain(card) {
            let (z, size) = self.place(place, apart);
            let drop = &mut self.fluid.particles[n];
            (drop.target, drop.place, drop.settled) = ([x, y, z], place, size);
        }
    }

    fn step(&mut self) {
        let (t, n) = (self.time, self.n());
        let can = self.can(t);
        let since = t - self.crack;
        self.shake_off(t, &can);
        if since >= 0.0 {
            self.pour(since, &can);
        }
        if !self.called && t >= self.gather {
            self.left = Some(0);
            self.call();
        }

        let (gather, drip, called) = (self.gather, self.drip, self.called);
        let run_off = (t - self.formed) / 0.52;
        let dt = STEP / SUBSTEPS as f32;
        let dice = &mut self.dice;
        let gravity = if n > 0 {
            1750.0 * (1.0 - smooth(gather - 0.1, gather + 0.2, t))
        } else {
            900.0 * smooth(0.12, 0.3, since)
        };
        let stirred = 190.0 * smooth(0.1, 0.5, since);
        for _ in 0..SUBSTEPS {
            self.fluid.step(
                dt,
                |drop| {
                    if drop.state == State::Water {
                        drop.velocity[1] -= 700.0 * dt;
                        return;
                    }
                    let held = drop.place == Place::Card || t < drip + drop.seed * 0.3;
                    if called && drop.place != Place::None && held {
                        let into = t - gather - drop.delay;
                        if drop.state != State::Loose && into > 0.0 {
                            pull(drop, into, t, dt);
                            if drop.place == Place::Card {
                                run(drop, run_off, dice);
                            }
                            return;
                        }
                    } else if called && drop.place == Place::Letter {
                        drop.state = State::Dripping;
                    }
                    match drop.state {
                        State::Loose => drop.velocity[1] -= 760.0 * dt,
                        State::Dripping => drop.velocity[1] -= 620.0 * dt,
                        _ => {
                            let push = swirl(drop.at, t);
                            drop.velocity[0] += push[0] * stirred * 2.0 * dt;
                            drop.velocity[1] += (push[1] * stirred * 2.0 - gravity) * dt;
                            drop.velocity[2] += (push[2] * stirred * 1.6 - drop.at[2] * 2.4) * dt;
                        }
                    }
                },
                |drop| {
                    keep_out(drop, &can);
                    if drop.state == State::Free && drop.at[2] > 210.0 {
                        drop.at[2] = 210.0;
                    }
                },
            );
        }
        self.grow(t);
    }

    /// Water flies off the can each time it turns round, more of it the harder it shakes.
    fn shake_off(&mut self, t: f32, can: &Can) {
        let (on, phase) = self.shaking(t);
        if on < 0.4 || phase.cos().abs() > 0.35 {
            return;
        }
        let side = phase.sin().signum();
        for _ in 0..2 + self.level(t) as usize {
            let dice = &mut self.dice;
            let at = [
                can.at[0] + side * 34.0,
                can.at[1] + (dice.random() - 0.4) * 130.0,
                dice.spread() * 25.0,
            ];
            let velocity = [
                side * (140.0 + 190.0 * dice.random()),
                90.0 * dice.spread() + 30.0,
                120.0 * dice.spread(),
            ];
            let size = 0.42 + 0.36 * dice.random();
            let seed = dice.random();
            self.fluid.add(at, velocity, size, seed, State::Water);
        }
    }

    /// The jet out of the mouth: hardest at first, and wider as it weakens.
    fn pour(&mut self, since: f32, can: &Can) {
        let (total, big) = (DROPS[self.n()], self.big);
        let left = *self.left.get_or_insert(total);
        if left == 0 {
            return;
        }
        let through = since / (0.62 * big.sqrt());
        let a_step = total as f32 * STEP / (0.62 * big.sqrt()) * (1.35 - 0.7 * through);
        let count = left.min(a_step.max(1.0).ceil() as usize);
        self.left = Some(left - count);
        let eased = through.clamp(0.0, 1.0);
        let speed = mix(930.0, 520.0, eased) * (big * 0.92 + 0.08).sqrt();
        let wide = mix(0.10, 0.22, eased);

        let (sin, cos) = can.spin.sin_cos();
        let mouth = turned(
            &can.turn,
            [-sin * 11.0, 81.0, cos * 11.0].map(|v| v * can.scale),
        );
        let [across, up, out] = can.turn;
        let dice = &mut self.dice;
        for _ in 0..count {
            let (g, h) = (dice.spread() * wide, dice.spread() * wide);
            let fast = speed * (0.62 + 0.55 * dice.random());
            let (u, v) = (dice.spread() * 7.0, dice.spread() * 8.0);
            let ahead = dice.random() * fast * STEP;
            let fan = dice.spread() * 430.0 * big * 1.25;
            let toward = 60.0 * big * dice.random();
            let mut at = [0.0; 3];
            let mut velocity = [0.0; 3];
            for axis in 0..3 {
                at[axis] = can.at[axis]
                    + mouth[axis]
                    + (across[axis] * u + out[axis] * v) * can.scale
                    + up[axis] * ahead;
                velocity[axis] = (up[axis] + across[axis] * g + out[axis] * h) * fast;
            }
            velocity[0] += fan;
            velocity[2] += toward;
            let size = 0.8 + 0.4 * dice.random();
            let seed = dice.random();
            self.fluid.add(at, velocity, size, seed, State::Free);
        }
    }

    /// Heats the drops from the mouth outwards, sizes them for where they are, and lets go of
    /// the ones that have shrunk away.
    fn grow(&mut self, t: f32) {
        let (n, called) = (self.n(), self.called);
        let (small, over) = (n == 0 && t > self.crack + 0.4, t > self.formed);
        self.fluid.particles.retain_mut(|drop| {
            if drop.state != State::Water {
                let heat = ((drop.age - 0.03) / 0.2).clamp(0.0, 1.0) * n as f32;
                drop.heat = drop.heat.max(heat);
            }
            match drop.state {
                State::Called => {
                    let [x, y, _] = drop.velocity;
                    let flying = (x.hypot(y) / 260.0).min(1.0);
                    drop.size += (mix(drop.settled, 1.45, flying) - drop.size) * 0.16;
                }
                State::Loose => drop.size *= 0.955,
                State::Dripping => drop.size *= 0.965,
                State::Water => drop.size *= 0.975,
                State::Free if small || called && over && drop.place == Place::None => {
                    drop.size *= 0.95;
                }
                State::Free => {}
            }
            drop.size >= 0.12 && drop.at[1] > -900.0
        });
    }
}

/// The drink's colour, then each rarity's up to the card's own, as light.
fn colours(rarity: Rarity, drink: Vec3) -> Vec<Vec3> {
    // The darkest flavours would pour out as ink.
    let brightest = drink.into_iter().fold(0.0, f32::max);
    let lift = (0.35 / brightest.max(0.02)).max(1.0);
    let mut colours = vec![drink.map(|v| (v * lift).min(1.0))];
    let climbed = Rarity::ALL
        .into_iter()
        .filter(|r| *r > Rarity::Common && *r <= rarity);
    colours.extend(climbed.map(|rarity| match rarity {
        // As a liquid its own amber looks like caramel.
        Rarity::Legendary => [1.0, 0.63, 0.06],
        _ => linear(rarity.color()).map(|v| v * 1.08),
    }));
    colours
}

/// Where the drops that form the card lie, around its middle: a honeycomb in its shape.
fn card_points() -> Vec<[f32; 2]> {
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

/// Draws a drop to its place on a spring that stiffens, through the air's swirl at first.
fn pull(drop: &mut Particle, into: f32, t: f32, dt: f32) {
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
fn run(drop: &mut Particle, run_off: f32, dice: &mut Dice) {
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

/// Nothing flows through the can.
fn keep_out(drop: &mut Particle, can: &Can) {
    if drop.age < 0.12 || !matches!(drop.state, State::Free | State::Water) {
        return;
    }
    let from = [0, 1, 2].map(|n| drop.at[n] - can.at[n]);
    let [x, y, z] = unturned(&can.turn, from).map(|v| v / can.scale);
    let out = x.hypot(z);
    if out < 35.0 && (-85.0..83.0).contains(&y) {
        let far = 35.0 / (out + 1e-3) * can.scale;
        let there = turned(&can.turn, [x * far, y * can.scale, z * far]);
        drop.at = [0, 1, 2].map(|n| can.at[n] + there[n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALETTE: [u32; 4] = [0x0b120a, 0x7ddc1f, 0xd4ff5c, 0x2b7a0b];

    /// An opening worked out from its start to `t`.
    fn seen(rarity: Rarity, t: f32) -> Shake {
        let mut shake = Shake::new(rarity, PALETTE, 1232.0, 0.0);
        shake.advance(t, usize::MAX);
        shake
    }

    #[test]
    fn the_can_shakes_by_itself_and_holds_still_before_it_bursts() {
        for rarity in Rarity::ALL {
            let shake = Shake::new(rarity, PALETTE, 1232.0, 0.0);
            let sides = |from: f32, to: f32| {
                let xs = (0..100).map(|n| shake.can(from + (to - from) * n as f32 / 99.0).at[0]);
                xs.fold((0.0_f32, 0.0_f32), |(l, r), x| (l.min(x), r.max(x)))
            };
            let (left, right) = sides(0.6, shake.stop);
            assert!(
                left < -20.0 && right > 20.0,
                "{rarity:?}: {left} to {right}"
            );
            let (left, right) = sides(shake.crack - 0.05, shake.crack);
            assert!(left > -6.0 && right < 6.0, "{rarity:?}: {left} to {right}");
            assert_eq!(shake.can(shake.crack - 0.2).depth, 0.0);
            assert!(shake.can(shake.crack + 0.1).depth > 12.0, "open");
        }
    }

    #[test]
    fn it_never_swings_out_of_a_narrow_cabinet() {
        for room in [300.0, 500.0, 1232.0] {
            let shake = Shake::new(Rarity::Legendary, PALETTE, room, 0.0);
            let half = room / 2.0 / POINTS_PER_MM;
            for n in 0..300 {
                let x = shake.can(n as f32 / 100.0).at[0];
                assert!(x.abs() + 33.0 < half + 4.0, "{x} in {room}");
            }
        }
    }

    #[test]
    fn a_rarer_can_has_more_in_it_and_shows_its_colour_only_at_its_rung() {
        for pair in Rarity::ALL.windows(2) {
            let drops = |rarity| {
                let shake = Shake::new(rarity, PALETTE, 1232.0, 0.0);
                seen(rarity, shake.gather - 0.05).fluid.particles.len()
            };
            assert!(drops(pair[0]) < drops(pair[1]), "{pair:?}");
        }
        let (rare, legendary) = (seen(Rarity::Rare, 0.0), seen(Rarity::Legendary, 0.0));
        for n in 0..180 {
            let t = n as f32 / 100.0;
            if t < rare.stop {
                let same = rare.light(t).colour == legendary.light(t).colour;
                assert!(same, "nothing tells them apart at {t}");
            }
        }
    }

    #[test]
    fn the_drink_forms_the_card_and_its_name_and_then_runs_off() {
        let formed = Shake::new(Rarity::Legendary, PALETTE, 1232.0, 0.0).formed;
        let mut shake = seen(Rarity::Legendary, formed);
        let count = |shake: &Shake, place, state| {
            let drops = shake.fluid.particles.iter();
            drops
                .filter(|drop| drop.place == place && drop.state == state)
                .count()
        };
        let covered = count(&shake, Place::Card, State::Called);
        assert!(
            covered as f32 > card_points().len() as f32 * 0.95,
            "{covered}"
        );
        // Not every drop is in its place yet, but no gap shows the card.
        let bare = card_points().into_iter().filter(|[x, y]| {
            let mut drops = shake.fluid.particles.iter();
            !drops.any(|drop| (drop.at[0] - x).hypot(drop.at[1] - y) < 5.0)
        });
        assert_eq!(bare.count(), 0);
        assert!(count(&shake, Place::Letter, State::Called) > 1000);
        shake.advance(formed + 1.2, usize::MAX);
        assert_eq!(count(&shake, Place::Card, State::Called), 0, "it shows");
        assert!(count(&shake, Place::Letter, State::Called) > 1000);
        let end = shake.end;
        shake.advance(end, usize::MAX);
        assert_eq!(count(&shake, Place::Letter, State::Called), 0);
    }

    #[test]
    fn one_first_seen_with_its_card_there_is_covered_and_named_too() {
        let formed = Shake::new(Rarity::Rare, PALETTE, 1232.0, 0.0).formed;
        let mut shake = Shake::new(Rarity::Rare, PALETTE, 1232.0, formed);
        shake.advance(formed + 0.1, usize::MAX);
        assert!(shake.fluid.particles.len() > card_points().len());
    }

    #[test]
    fn a_skip_has_the_card_covered_and_named_at_once() {
        let mut shake = seen(Rarity::Rare, 1.0);
        let t = shake.formed + 0.02;
        shake.advance(t, 4);
        let placed = |place| {
            let drops = shake.fluid.particles.iter();
            drops.filter(|drop| drop.place == place).count()
        };
        assert_eq!(placed(Place::Card), card_points().len());
        assert_eq!(placed(Place::Letter), shake.letters.points.len());
    }

    #[test]
    fn a_common_makes_a_small_splash_and_no_letters() {
        let mut shake = seen(Rarity::Common, 1.4);
        assert!(shake.letters.points.is_empty());
        assert!(!shake.fluid.particles.is_empty());
        let end = shake.end;
        shake.advance(end, usize::MAX);
        assert!(shake.fluid.particles.is_empty());
    }
}
