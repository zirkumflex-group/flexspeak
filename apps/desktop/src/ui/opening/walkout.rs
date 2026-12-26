//! What happens in an opening, moment by moment: how the can walks out of the dark and opens, and
//! what every drop does. The can is black and without its print until then, and the liquid tells
//! what it is by the clues of `monster::clues`, always in the same order. Lengths are millimetres
//! around the middle of the card, x to the right, y up and z toward you; times are seconds from
//! the opening's start.

use std::f32::consts::{PI, TAU};

use rune_fx::rgb;

use super::super::monster::cards::LARGE_CARD;
use super::forming::{card_points, give_places, lies, pull, run};
use super::letters::{Letters, lay_out};
use super::pours::Pouring;
use crate::monster::clues::{COLOUR_MS, Pour, drop_lands, hoops};
use crate::monster::{self, Beat, Rarity, Reveal, flavours};
use flexspeak_fluid::{Dice, Fluid, Particle, Place, State, Vec3, swirl};

/// Points a millimetre takes at the depth of the card: the can is a little smaller than life.
pub const POINTS_PER_MM: f32 = 1.733;
/// How far the eye is from the card.
pub const EYE: f32 = 620.0;
/// The liquid moves on in steps of this, whatever the screen's rate.
pub const STEP: f32 = 1.0 / 60.0;
const SUBSTEPS: usize = 3;

/// The floor the can walks on, under the eye.
pub const FLOOR: f32 = -90.0;
/// How far back it stands at first, how much closer each hoop brings it, and its size there.
const FAR: f32 = -175.0;
const STRIDE: f32 = 40.0;
const IN_THE_DARK: f32 = 0.93;
/// How much smaller the can is on the card, and where.
const ON_CARD: f32 = 0.645;
const ON_CARD_Y: f32 = 14.3;

/// How wide a hoop is around the can, how far it is from the next, and the drops in it.
const HOOP: f32 = 53.0;
const HOOPS_APART: f32 = 26.0;
const HOOP_DROPS: usize = 180;
/// How long the drop on the lid of a first card takes, hanging and falling.
const TEAR: f32 = 0.30;

/// The liquid before it has a colour, and clear water.
pub const INK: Vec3 = [0.012, 0.013, 0.016];
const CLEAR: Vec3 = [0.82, 0.92, 1.0];
/// How fast the colour runs out from the can, in millimetres a second.
const COLOUR_RUNS: f32 = 900.0;

/// How long before it gathers the drink rises out of the floor, and from how deep and how far
/// back it comes.
const RISES: f32 = 0.27;
const UNDER: f32 = -146.0;
const BEHIND: f32 = -30.0;
/// How long the jet of a Legendary lasts, and its drops in each step.
const JET: f32 = 0.42;
const JET_DROPS: usize = 95;

/// How many drops the drink of each rarity has, and how much of an event its opening is.
const DROPS: [usize; 5] = [0, 4700, 5000, 6200, 6800];
const BIG: [f32; 5] = [0.13, 0.32, 0.46, 0.75, 1.0];

/// The room between the card and the letters beside it, and how tall those get, in points.
const APART: f32 = 34.0;
const TALLEST: f32 = 106.0;

/// Rotation, by columns.
pub type Turn = [Vec3; 3];

pub fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn blend(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    [0, 1, 2].map(|n| mix(a[n], b[n], t))
}

pub fn turned(by: &Turn, v: Vec3) -> Vec3 {
    [0, 1, 2].map(|n| by[0][n] * v[0] + by[1][n] * v[1] + by[2][n] * v[2])
}

fn unturned(by: &Turn, v: Vec3) -> Vec3 {
    [0, 1, 2].map(|n| by[n][0] * v[0] + by[n][1] * v[1] + by[n][2] * v[2])
}

/// Leaning left by `roll` after tipping toward you by `pitch`.
pub fn lean(roll: f32, pitch: f32) -> Turn {
    let ((sr, cr), (sp, cp)) = (roll.sin_cos(), pitch.sin_cos());
    [
        [cr, sr, 0.0],
        [-sr * cp, cr * cp, sp],
        [sr * sp, -cr * sp, cp],
    ]
}

pub fn linear(colour: u32) -> Vec3 {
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
    /// How far it is only an outline against the light, 0 to 1.
    pub dark: f32,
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
    /// How high the wet floor meets the can, and how much it mirrors.
    pub floor: f32,
    pub mirror: f32,
    /// How far everything is knocked aside, in points.
    pub kick: [f32; 2],
}

pub struct Walkout {
    pub rarity: Rarity,
    /// Whether no card like it came before.
    first: bool,
    pouring: Pouring,
    pub fluid: Fluid,
    dice: Dice,
    /// How far the liquid has been worked out.
    pub time: f32,
    coloured: f32,
    /// When each hoop comes.
    hoops: Vec<f32>,
    stop: f32,
    crack: f32,
    gather: f32,
    pub formed: f32,
    drip: f32,
    end: f32,
    big: f32,
    print: [Vec3; 4],
    /// The drink's two colours, and each rarity's up to the card's own.
    drink: [Vec3; 2],
    colours: Vec<Vec3>,
    letters: Letters,
    /// Hoops thrown, whether the drop has fallen, drops still to come (`None` until it opens),
    /// and whether they have been given their places.
    thrown: usize,
    fell: bool,
    left: Option<usize>,
    called: bool,
}

/// A colour bright enough to be seen in liquid that is dark at heart.
fn seen_in_the_dark(colour: Vec3) -> Vec3 {
    let brightest = colour.into_iter().fold(0.0, f32::max);
    let lift = (0.22 / brightest.max(0.02)).max(1.0);
    colour.map(|v| (v * lift).min(1.0))
}

fn rarity_colour(rarity: Rarity) -> Vec3 {
    match rarity {
        Rarity::Common => [0.50, 0.55, 0.62],
        // As a liquid its own amber looks like caramel.
        Rarity::Legendary => [1.0, 0.60, 0.05],
        _ => linear(rarity.color()).map(|v| v * 1.08),
    }
}

impl Walkout {
    /// The opening of `reveal` seen from `now` on, in a cabinet `room` points wide.
    pub fn new(reveal: &Reveal, room: f32, now: f32) -> Self {
        let rarity = reveal.rarity;
        let flavour = &flavours()[reveal.flavour.min(flavours().len() - 1)];
        let n = rarity.index();
        let seconds = |ms: u32| ms as f32 / 1000.0;
        let begins = |beat: Beat| seconds(beat.begins(rarity));
        let (crack, formed) = (begins(Beat::Burst), begins(Beat::Card));
        let end = formed + seconds(Beat::Card.millis(rarity));
        let half = room / 2.0 / POINTS_PER_MM;
        let inner = (LARGE_CARD / 2.0 + APART) / POINTS_PER_MM;
        // The card takes its drops first; what is left over is for the letters.
        let spare = DROPS[n].saturating_sub(card_points().len());
        // What came before `now` can be left out as long as its traces are gone by it.
        let time = if now < crack {
            (now - 1.4).max(0.0)
        } else if now < formed {
            crack - STEP
        } else {
            formed
        };
        let print = flavour.palette.map(linear);
        let drink = [seen_in_the_dark(print[1]), seen_in_the_dark(print[3])];
        Self {
            rarity,
            first: reveal.first,
            pouring: Pouring::new(Pour::of(flavour.line), drink, half),
            fluid: Fluid::default(),
            dice: Dice::default(),
            time,
            coloured: seconds(COLOUR_MS),
            hoops: hoops(rarity).iter().map(|ms| seconds(*ms)).collect(),
            stop: begins(Beat::Hush),
            crack,
            gather: crack + seconds(monster::gather_ms(rarity)),
            formed,
            drip: end - seconds(monster::DRIP_MS),
            end,
            big: BIG[n],
            print,
            drink,
            colours: Rarity::ALL[..=n]
                .iter()
                .map(|r| rarity_colour(*r))
                .collect(),
            letters: lay_out(rarity, half - 6.0, inner, TALLEST / POINTS_PER_MM, spare),
            thrown: 0,
            fell: false,
            left: None,
            called: false,
        }
    }

    fn own(&self) -> Vec3 {
        self.colours[self.colours.len() - 1]
    }

    /// How many hoops there were by `t`, each coming on over a moment.
    fn steps(&self, t: f32) -> f32 {
        let step = |at: &f32| smooth(at - 0.04, at + 0.26, t);
        self.hoops.iter().map(step).sum()
    }

    /// The kick of the last hoop, dying away.
    fn kick(&self, t: f32) -> f32 {
        let last = self.hoops.iter().rev().find(|at| t >= **at);
        last.map_or(0.0, |at| (-(t - at) * 6.5).exp())
    }

    fn light_colour(&self, t: f32) -> Vec3 {
        let cold = [0.34, 0.42, 0.50];
        let mut colour = cold;
        for (at, hoop) in self.hoops.iter().zip(&self.colours) {
            colour = blend(colour, *hoop, smooth(at - 0.02, at + 0.1, t));
        }
        colour
    }

    /// How far the can stands from the card's place, 0 once it is out in the light.
    fn walk(&self, t: f32) -> f32 {
        let arrives = mix(-90.0, 0.0, smooth(0.0, 0.8, t));
        FAR + arrives + STRIDE * self.steps(t)
    }

    pub fn can(&self, t: f32) -> Can {
        let crack = self.crack;
        let burst = t >= crack;
        // It walks: a small hop and a sway to the other side at each hoop.
        let (mut hop, mut sway) = (0.0, 0.0);
        for (n, at) in self.hoops.iter().enumerate() {
            let q = (t - at + 0.04) / 0.26;
            if (0.0..1.0).contains(&q) {
                hop += 5.0 * (q * PI).sin();
            }
            let side = if n % 2 == 0 { 1.0 } else { -1.0 };
            sway += side * 0.055 * smooth(0.0, 0.12, t - at) * (-(t - at).max(0.0) * 4.5).exp();
        }
        let still = if burst {
            0.0
        } else {
            smooth(self.stop, crack - 0.04, t)
        };
        let tremble = still * still * (0.4 + 0.35 * self.rarity.index() as f32);
        let mut at = [
            tremble * 0.8 * (t * 173.0).sin(),
            FLOOR + 84.0 * IN_THE_DARK + hop + tremble * 0.5 * (t * 211.0).sin(),
            self.walk(t),
        ];
        let mut roll = sway + tremble * 0.006 * (t * 190.0).sin();
        let mut pitch = mix(0.05, 0.12, still);
        let mut spin = 0.4;
        let mut scale = IN_THE_DARK;
        if burst {
            // Out of the dark at last, with a turn that shows all of its print.
            let q = t - crack;
            let out = smooth(0.0, 0.16, q);
            at[1] = mix(at[1], -4.0, out) + 9.0 * self.big * (q * 16.0).sin() * (-q * 7.0).exp();
            at[2] = mix(at[2], 48.0, out);
            pitch = mix(pitch, 0.30, out);
            scale = mix(scale, 1.0, out);
            roll += 0.07 * (q * 11.0).sin() * (-q * 3.0).exp();
            spin -= 1.5 * (1.0 - smooth(0.0, self.gather - crack + 0.1, q));
        }
        let home = smooth(self.gather - 0.05, self.formed + 0.05, t);
        at = [
            mix(at[0], 0.0, home),
            mix(at[1], ON_CARD_Y, home),
            mix(at[2], 2.0, home),
        ];
        pitch = mix(pitch, 0.2, home);
        roll = mix(roll, 0.0, home);
        scale = mix(scale, ON_CARD, home);

        // Its print is black until it opens.
        let printed = smooth(crack, crack + 0.09, t);
        let mut print = self.print;
        if self.rarity == Rarity::Legendary {
            let gold = smooth(crack + 0.1, self.formed - 0.1, t);
            let golds = [0xa86c12, 0xffd36a, 0xfff0b8, 0xe09a22].map(linear);
            print = [0, 1, 2, 3].map(|n| blend(self.print[n], golds[n], gold));
        }
        let shut = 1.0 - smooth(self.gather, self.gather + 0.25, t);
        Can {
            at,
            turn: lean(roll, pitch),
            scale,
            spin,
            lift: 1.05
                * smooth(crack - 0.06, crack + 0.02, t)
                * (1.0 - 0.85 * smooth(crack + 0.2, crack + 0.42, t))
                * shut,
            depth: 13.0 * smooth(crack - 0.015, crack + 0.05, t) * shut,
            bulge: 1.6 * still,
            shown: 1.0 - smooth(self.formed + 0.10, self.formed + 0.26, t),
            wet: 1.0 - smooth(self.gather, self.formed, t),
            print: print.map(|colour| blend([0.006; 3], colour, printed)),
            dark: 1.0 - smooth(crack, crack + 0.12, t),
        }
    }

    /// Whether the mouth has given by `t`.
    pub fn opened(&self, t: f32) -> bool {
        t >= self.crack
    }

    pub fn light(&self, t: f32) -> Light {
        let (crack, big) = (self.crack, self.big);
        let can = self.can(t);
        let burst = t >= crack;
        let since = (t - crack).max(0.0);
        let steps = self.steps(t);
        let kick = self.kick(t);
        let colour = self.light_colour(t);
        let near = EYE / (EYE - can.at[2]);
        let calm = if burst {
            0.0
        } else {
            smooth(self.stop - 0.05, crack - 0.03, t)
        };
        let comes = smooth(0.0, 0.45, t);
        let gone = 1.0 - smooth(self.drip, self.end - 0.05, t);
        let fog = if burst {
            mix(1.0 * big + 0.1, 0.30 * big, smooth(crack, crack + 1.2, t)) * gone
        } else {
            (0.05 + 0.055 * steps + 0.16 * kick) * comes * (1.0 - 0.7 * calm)
        };
        let glow = if burst {
            2.4 * big * (-since * 4.5).exp()
        } else {
            (0.20 + 0.05 * steps + 0.55 * kick) * comes * (1.0 - 0.8 * calm)
        };
        let rim = if burst {
            0.35 + 0.4 * big
        } else {
            (0.30 + 0.10 * steps + 0.75 * kick) * comes * (1.0 - 0.45 * calm)
        };
        let mut light = Light {
            colour,
            // Before the liquid has its colour nothing may, not even its edge.
            drink: blend(
                INK,
                self.drink[0],
                smooth(self.coloured, self.coloured + 0.2, t),
            ),
            rim: colour.map(|v| v * rim),
            from: [can.at[0] * near, (can.at[1] + 6.0) * near],
            fog,
            glow,
            bloom: 0.5
                + if burst {
                    0.3 * big * (-since * 1.6).exp()
                } else {
                    0.0
                },
            spread: 0.12 * steps,
            fizz: (-since * 2.0).exp(),
            floor: FLOOR * near,
            mirror: smooth(0.0, 0.4, t) * (1.0 - smooth(crack, crack + 0.25, t)),
            ..Light::default()
        };
        let mut ring = |at: f32, lasts: f32, reach: f32, strength: f32| {
            let q = (t - at) / lasts;
            if (0.0..1.0).contains(&q) {
                light.ring = 20.0 + reach * (1.0 - (1.0 - q).powf(2.2));
                light.ring_strength = strength * (1.0 - q).powf(1.7);
            }
        };
        for at in &self.hoops {
            ring(*at, 0.75, 330.0, 0.42);
        }
        ring(crack, 0.8, 470.0, 1.4 * big);
        if burst {
            let kick = big * (-since * 8.0).exp();
            light.kick = [kick * 4.7 * (t * 97.0).sin(), kick * 6.0 * (t * 83.0).cos()];
        }
        light
    }

    /// Works the liquid out up to `t`, in no more than `steps`, and shows each to `made`.
    pub fn advance(&mut self, t: f32, steps: usize, mut made: impl FnMut(&Self)) {
        let behind = (t - self.time) / STEP > steps as f32;
        if t >= self.formed && !self.called && (behind || self.time >= self.formed) {
            self.skip();
            made(self);
        }
        for _ in 0..steps {
            if self.time + STEP > t {
                return;
            }
            self.time += STEP;
            self.step();
            made(self);
        }
    }

    /// Straight to the formed card: every drop is where it belongs.
    pub fn skip(&mut self) {
        self.time = self.formed;
        self.called = true;
        self.left = Some(0);
        self.thrown = self.hoops.len();
        self.fell = true;
        self.fluid.particles.clear();
        if self.rarity == Rarity::Common {
            return;
        }
        let own = self.own();
        let card = card_points().into_iter().map(|at| (at, Place::Card));
        let named = self.letters.points.iter().map(|at| (*at, Place::Letter));
        for ([x, y], place) in card.chain(named) {
            let (z, size) = lies(place, self.letters.apart);
            let seed = self.dice.random();
            let drop = self
                .fluid
                .add([x, y, z], [0.0; 3], size, seed, State::Called);
            (drop.target, drop.place, drop.age) = ([x, y, z], place, 1.0);
            drop.colour = match place {
                Place::Letter => own,
                Place::Card | Place::None => self.drink[0],
            };
        }
    }

    fn step(&mut self) {
        let t = self.time;
        for drop in &mut self.fluid.particles {
            drop.was = (drop.at, drop.size);
        }
        let can = self.can(t);
        if t < self.stop {
            // Half as much from the first hoop on, so that the hoops can be counted.
            let less = 1.0 - 0.5 * smooth(-0.05, 0.1, t - self.hoops[0]);
            let (fluid, dice) = (&mut self.fluid, &mut self.dice);
            self.pouring.step(t, less, &can, fluid, dice);
        }
        while self.thrown < self.hoops.len() && t >= self.hoops[self.thrown] {
            self.throw_hoop(&can);
        }
        self.fall(t, &can);
        if t >= self.crack {
            self.open(t - self.crack, &can);
        }
        if !self.called && t >= self.gather {
            self.called = true;
            for drop in &mut self.fluid.particles {
                drop.delay = self.dice.random() * 0.12;
                drop.settled = 0.8;
            }
            if self.rarity > Rarity::Common {
                give_places(&mut self.fluid.particles, &self.letters, &mut self.dice);
            }
        }
        self.move_on(t, &can);
        self.tint(t, &can);
        self.grow(t);
    }

    /// The third clue: the can throws off one more hoop, which stays around it.
    fn throw_hoop(&mut self, can: &Can) {
        let hoop = self.thrown;
        self.thrown += 1;
        for n in 0..HOOP_DROPS {
            let angle = n as f32 / HOOP_DROPS as f32 * TAU;
            let from = [angle.sin() * 34.0, height(hoop), angle.cos() * 34.0];
            let velocity = turned(&can.turn, [angle.sin() * 780.0, 0.0, angle.cos() * 780.0]);
            let size = 0.92 + 0.16 * self.dice.random();
            let seed = self.dice.random();
            let at = beside(can, from);
            let drop = self.fluid.add(at, velocity, size, seed, State::Hooped);
            // Its angle, and which of the hoop's two strands it is in.
            drop.target = [angle, (n % 2) as f32 - 0.5, 0.0];
            (drop.delay, drop.colour) = (hoop as f32, self.colours[hoop]);
        }
    }

    /// The last clue: a clear drop hangs over the first of its card, falls on its lid and
    /// splashes.
    fn fall(&mut self, t: f32, can: &Can) {
        let lands = drop_lands(self.rarity) as f32 / 1000.0;
        // A Common has less time for it: it must not come before the can stands still.
        let from = (lands - TEAR).max(self.stop);
        if !self.first || self.fell || t < from {
            return;
        }
        let lid = can.at[1] + 80.0 * can.scale;
        let is_tear = |drop: &Particle| drop.state == State::Tear;
        if t >= lands {
            self.fell = true;
            self.fluid.particles.retain(|drop| !is_tear(drop));
            for n in 0..36 {
                // Every third is thrown higher, as the points of a crown.
                let angle = n as f32 / 36.0 * TAU;
                let point = if n % 3 == 0 { 1.0 } else { 0.0 };
                let fast = 75.0 + 35.0 * point + 15.0 * self.dice.random();
                let up = 120.0 + 130.0 * point + 30.0 * self.dice.random();
                let at = [
                    can.at[0] + angle.sin() * 9.0,
                    lid + 3.0,
                    can.at[2] + angle.cos() * 9.0,
                ];
                let velocity = [angle.sin() * fast, up, angle.cos() * fast];
                let size = 0.55 + 0.25 * point + 0.12 * self.dice.random();
                let seed = self.dice.random();
                let drop = self.fluid.add(at, velocity, size, seed, State::Water);
                drop.colour = CLEAR;
            }
            return;
        }
        if !self.fluid.particles.iter().any(is_tear) {
            // Round below and drawn out to a point above.
            for (n, size) in [1.35, 1.3, 1.15, 0.95, 0.75, 0.55, 0.4]
                .into_iter()
                .enumerate()
            {
                let drop = self.fluid.add([0.0; 3], [0.0; 3], size, 0.0, State::Tear);
                (drop.delay, drop.colour) = (n as f32 * 3.2, CLEAR);
            }
        }
        // It hangs just in view, and lets go.
        let top = 88.0 * (EYE - can.at[2]) / EYE;
        let q = smooth(0.25, 1.0, (t - from) / (lands - from));
        let y = mix(top, lid + 5.0, q * q);
        for drop in self.fluid.particles.iter_mut().filter(|drop| is_tear(drop)) {
            drop.at = [can.at[0], y + drop.delay, can.at[2] + 4.0];
            drop.velocity = [0.0; 3];
        }
    }

    /// It opens: its black skin and the hoops fly off, so it is seen in its own print. Then the
    /// drink rises out of the floor. A Legendary's shoots out of the mouth too.
    fn open(&mut self, since: f32, can: &Can) {
        let (total, big) = (DROPS[self.rarity.index()], self.big);
        if self.left.is_none() {
            self.left = Some(total);
            let dice = &mut self.dice;
            for drop in &mut self.fluid.particles {
                if drop.state != State::Hooped {
                    continue;
                }
                let (x, z) = (drop.at[0] - can.at[0], drop.at[2] - can.at[2]);
                let fast = (260.0 + 620.0 * big) * (0.7 + 0.5 * dice.random());
                let scale = fast / x.hypot(z).max(1.0);
                drop.velocity = [x * scale, 60.0 + 90.0 * dice.spread(), z * scale * 0.4];
                drop.state = State::Loose;
            }
            for _ in 0..if total == 0 { 260 } else { 420 } {
                let angle = dice.random() * TAU;
                let high = (dice.random() - 0.5) * 160.0;
                let at = beside(can, [angle.sin() * 35.0, high, angle.cos() * 35.0]);
                let fast = 240.0 + 420.0 * dice.random();
                let velocity = [angle.sin() * fast, 90.0 + high, angle.cos() * fast * 0.5];
                let size = 0.7 + 0.5 * dice.random();
                let seed = dice.random();
                let drop = self.fluid.add(at, velocity, size, seed, State::Loose);
                drop.colour = INK;
            }
        }
        if self.called {
            return;
        }
        if self.rarity == Rarity::Legendary && since < JET {
            self.jet(since / JET, can);
        }
        if self.time >= self.gather - RISES {
            self.rise();
        }
    }

    /// The jet out of the mouth, straight up and out over the page.
    fn jet(&mut self, through: f32, can: &Can) {
        let own = self.own();
        let mouth = beside(can, [0.0, 82.0, 8.0]);
        let up = can.turn[1];
        let count = JET_DROPS.min(self.left.unwrap_or(0));
        self.left = self.left.map(|left| left - count);
        for _ in 0..count {
            let dice = &mut self.dice;
            let fast = mix(1500.0, 700.0, through) * (0.6 + 0.5 * dice.random());
            let ahead = dice.random() * fast * STEP;
            let at = [0, 1, 2].map(|n| mouth[n] + up[n] * ahead + dice.spread() * 5.0);
            let wide = 120.0 + 420.0 * through;
            let velocity = [dice.spread() * wide, fast, dice.spread() * 90.0];
            let size = 0.8 + 0.5 * dice.random();
            let seed = dice.random();
            let drop = self.fluid.add(at, velocity, size, seed, State::Free);
            drop.colour = own;
        }
    }

    /// The drink comes up out of the floor in a wave, as wide as what it is about to form: the
    /// card, and the letters if there is room for them.
    fn rise(&mut self) {
        let left = self.left.unwrap_or(0);
        // All of it is out just before it gathers.
        let steps = ((self.gather - 0.03 - self.time) / STEP).max(1.0);
        let count = ((left as f32 / steps).ceil() as usize).min(left);
        self.left = Some(left - count);
        let card = LARGE_CARD / 2.0 / POINTS_PER_MM;
        let ends = self.letters.points.iter().map(|at| at[0].abs());
        let wide = ends.fold(card, f32::max);
        let named = self.letters.points.len() as f32;
        let share = named / (named + card_points().len() as f32);
        for _ in 0..count {
            let dice = &mut self.dice;
            let side = if dice.random() < 0.5 { -1.0 } else { 1.0 };
            let x = if dice.random() < share {
                side * mix(card, wide, dice.random())
            } else {
                side * card * dice.random()
            };
            let at = [x, UNDER - 8.0 * dice.random(), BEHIND + 7.0 * dice.spread()];
            let wave = 0.82 + 0.18 * (x * 0.055).cos() + 0.10 * (x * 0.13 + 1.0).sin();
            let up = (760.0 + 60.0 * dice.spread()) * wave;
            let size = 0.9 + 0.4 * dice.random();
            let seed = dice.random();
            let drop = self.fluid.add(at, [0.0, up, 0.0], size, seed, State::Free);
            drop.colour = self.drink[usize::from(x > 0.0)];
        }
    }

    /// Moves every drop on by one step.
    fn move_on(&mut self, t: f32, can: &Can) {
        let (crack, gather, drip, called) = (self.crack, self.gather, self.drip, self.called);
        let run_off = (t - self.formed) / 0.52;
        let opened = t >= crack;
        // The hoops widen with each new one, and press on the can before it opens.
        let pressed = smooth(self.stop + 0.02, crack - 0.02, t);
        let wide = HOOP + 9.0 * self.kick(t) - 13.0 * pressed;
        let turning = 2.4 + 7.0 * pressed;
        let gravity = 620.0 * (1.0 - smooth(gather - 0.1, gather + 0.15, t));
        let stirred = 260.0 * smooth(crack + 0.2, crack + 0.5, t);
        let dt = STEP / SUBSTEPS as f32;
        let (pouring, dice) = (&self.pouring, &mut self.dice);
        for _ in 0..SUBSTEPS {
            self.fluid.step(
                dt,
                |drop| match drop.state {
                    State::Tear => {}
                    State::Water => drop.velocity[1] -= 900.0 * dt,
                    State::Loose => drop.velocity[1] -= 760.0 * dt,
                    State::Dripping => drop.velocity[1] -= 620.0 * dt,
                    State::Hooped => {
                        drop.target[0] += turning * dt;
                        follow(drop, can, wide, t, dt);
                    }
                    State::Led => pouring.lead(drop, t, can, dt),
                    State::Free if !opened => pouring.lead(drop, t, can, dt),
                    State::Free | State::Called => {
                        let into = t - gather - drop.delay;
                        if called && drop.place != Place::None && into > 0.0 {
                            if drop.place == Place::Letter && t >= drip + drop.seed * 0.3 {
                                drop.state = State::Dripping;
                                return;
                            }
                            pull(drop, into, t, dt);
                            if drop.place == Place::Card {
                                run(drop, run_off, dice);
                            }
                            return;
                        }
                        let push = swirl(drop.at, t);
                        for axis in 0..3 {
                            drop.velocity[axis] += push[axis] * stirred * dt;
                            // The air holds it up, so it hangs before it gathers.
                            drop.velocity[axis] *= 1.0 - 2.6 * dt;
                        }
                        drop.velocity[1] -= gravity * dt;
                        drop.velocity[2] -= drop.at[2] * 2.4 * dt;
                    }
                },
                |drop| {
                    keep_out(drop, can);
                    if drop.state == State::Free {
                        drop.at[2] = drop.at[2].min(210.0);
                        if !opened {
                            drop.at[1] = drop.at[1].max(FLOOR);
                        }
                    }
                },
            );
        }
    }

    /// The second clue: the flavour's colours run out from the can through the liquid, which was
    /// black until then. Once the drink has its places, the card is its colour and the letters are
    /// the rarity's.
    fn tint(&mut self, t: f32, can: &Can) {
        let (coloured, called, own) = (self.coloured, self.called, self.own());
        for drop in &mut self.fluid.particles {
            let (goal, fast) = match (drop.state, drop.place) {
                (State::Free | State::Called, Place::Letter) => (own, 0.09),
                (State::Free | State::Called, _) if called => (self.drink[0], 0.14),
                (State::Free | State::Led, _) if t < self.crack => {
                    let far = (drop.at[0] - can.at[0]).hypot(drop.at[1] - can.at[1]) - 34.0;
                    if t < coloured + far.max(0.0) / COLOUR_RUNS {
                        continue;
                    }
                    (drop.own, 0.22)
                }
                _ => continue,
            };
            drop.colour = blend(drop.colour, goal, fast);
        }
    }

    /// Sizes the drops for where they are, and lets go of the ones that have shrunk away.
    fn grow(&mut self, t: f32) {
        let called = self.called;
        let (stopped, opened) = (t >= self.stop, t >= self.crack);
        let pouring = &self.pouring;
        self.fluid.particles.retain_mut(|drop| {
            let mut stays = true;
            match drop.state {
                State::Called => {
                    let [x, y, _] = drop.velocity;
                    let flying = (x.hypot(y) / 260.0).min(1.0);
                    drop.size += (mix(drop.settled, 1.45, flying) - drop.size) * 0.16;
                }
                State::Loose => drop.size *= 0.955,
                State::Dripping => drop.size *= 0.965,
                State::Water => drop.size *= 0.98,
                State::Hooped | State::Tear => {}
                // The pour is over once the can holds still.
                State::Led | State::Free if stopped && !opened => drop.size *= 0.80,
                State::Led | State::Free if !opened => stays = pouring.grow(drop),
                State::Led => drop.size *= 0.70,
                // There was no place for it.
                State::Free if called && drop.place == Place::None => drop.size *= 0.92,
                State::Free => {}
            }
            stays && drop.size >= 0.12 && drop.at[1] > -900.0
        });
    }
}

/// How high a hoop is on the can: they fill it from the bottom up.
fn height(hoop: usize) -> f32 {
    (hoop as f32 - 2.0) * HOOPS_APART
}

/// A place given from the can's middle, as it is turned.
fn beside(can: &Can, from: Vec3) -> Vec3 {
    let from = turned(&can.turn, from.map(|v| v * can.scale));
    [0, 1, 2].map(|axis| can.at[axis] + from[axis])
}

/// Draws a drop to its place in a hoop `wide` from the can's middle, on a spring that stiffens.
fn follow(drop: &mut Particle, can: &Can, wide: f32, t: f32, dt: f32) {
    let [angle, strand, _] = drop.target;
    let wave = 1.8 * (angle * 3.0 + t * 7.0 + drop.delay * 2.0).sin();
    let far = wide + strand * 4.0;
    let high = height(drop.delay as usize) + wave + strand * 3.0;
    let place = beside(can, [angle.sin() * far, high, angle.cos() * far]);
    let w = mix(16.0, 34.0, smooth(0.0, 0.35, drop.age));
    for (axis, to) in place.into_iter().enumerate() {
        let back = w * w * (to - drop.at[axis]);
        drop.velocity[axis] += (back - 1.1 * w * drop.velocity[axis]) * dt;
    }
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

    /// The opening of one can, worked out from its start to `t`.
    fn seen(reveal: &Reveal, room: f32, t: f32) -> Walkout {
        let mut walkout = Walkout::new(reveal, room, 0.0);
        walkout.advance(t, usize::MAX, |_| {});
        walkout
    }

    const ROOM: f32 = 1232.0;
    /// One flavour of each line.
    const LINES: [&str; 8] = [
        "original",
        "ultra-white",
        "mango-loco",
        "java-mean-bean",
        "rehab-peach",
        "reserve-watermelon",
        "espresso-milk",
        "other",
    ];

    /// All that is drawn of an opening at `t`, to compare.
    fn shown(walkout: &Walkout, t: f32) -> (Vec<[Vec3; 3]>, String) {
        let drops = walkout.fluid.particles.iter();
        (
            drops
                .map(|drop| [drop.at, [drop.size; 3], drop.colour])
                .collect(),
            format!("{:?} {:?}", walkout.can(t), walkout.light(t)),
        )
    }

    /// Goes through two openings together and asserts that they are the same until `until`, and
    /// that they are not soon after.
    fn same_until(one: &Reveal, other: &Reveal, until: f32) {
        let mut both = [one, other].map(|reveal| Walkout::new(reveal, ROOM, 0.0));
        let mut t = 0.0;
        let what = format!("{one:?} and {other:?}");
        while t + STEP < until {
            t += STEP;
            let [a, b] = both.each_mut().map(|walkout| {
                walkout.advance(t, usize::MAX, |_| {});
                shown(walkout, t)
            });
            assert!(a == b, "{what} differ at {t}, before {until}");
        }
        let t = until + 0.3;
        let [a, b] = both.each_mut().map(|walkout| {
            walkout.advance(t, usize::MAX, |_| {});
            shown(walkout, t)
        });
        assert!(a != b, "{what} are still the same at {t}");
    }

    #[test]
    fn nothing_tells_how_rare_a_card_is_before_its_hoops_have_come() {
        // Every line, and every rarity with two of them: all of both takes a minute on CI.
        for (flavour, rarity) in LINES.into_iter().zip(Rarity::ALL[..4].iter().cycle()) {
            let legendary = Reveal::of(flavour, Rarity::Legendary, true);
            let other = Reveal::of(flavour, *rarity, true);
            let holds_still = Walkout::new(&other, ROOM, 0.0).stop;
            // The can calms down over the moment before.
            same_until(&other, &legendary, holds_still - 0.05);
        }
    }

    #[test]
    fn a_flavour_shows_only_its_line_until_its_colours_come() {
        for [one, other] in [
            ["original", "lh44"],
            ["ultra-white", "ultra-black"],
            ["mango-loco", "voodoo-grape"],
            ["java-irish-blend", "java-mean-bean"],
            ["rehab-peach", "rehab-lemonade"],
            ["reserve-pineapple", "reserve-watermelon"],
            ["espresso-milk", "espresso-vanilla"],
        ] {
            let [one, other] = [one, other].map(|id| Reveal::of(id, Rarity::Rare, false));
            same_until(&one, &other, COLOUR_MS as f32 / 1000.0);
        }
    }

    #[test]
    fn a_first_card_shows_it_only_after_the_last_hoop() {
        for rarity in [Rarity::Common, Rarity::Legendary] {
            let [new, known] = [true, false].map(|first| Reveal::of("other", rarity, first));
            let holds_still = Walkout::new(&new, ROOM, 0.0).stop;
            same_until(&new, &known, holds_still);
        }
    }

    #[test]
    fn each_line_moves_the_liquid_in_its_own_way_and_all_of_it_is_in_view() {
        for room in [480.0, 592.0, ROOM] {
            let half = room / 2.0 / POINTS_PER_MM;
            for flavour in LINES {
                let walkout = seen(&Reveal::of(flavour, Rarity::Rare, false), room, 0.55);
                let drops = &walkout.fluid.particles;
                let in_view = drops.iter().filter(|drop| {
                    let near = EYE / (EYE - drop.at[2]);
                    drop.size > 0.3
                        && (drop.at[0] * near).abs() < half
                        && (FLOOR..160.0).contains(&drop.at[1])
                });
                let share = in_view.count() as f32 / drops.len() as f32;
                assert!(drops.len() > 60, "{flavour} in {room}: {}", drops.len());
                assert!(share > 0.6, "{flavour} in {room}: {share}");
                assert!(drops.iter().all(|drop| drop.colour == INK), "no colour yet");
            }
        }
    }

    #[test]
    fn a_can_throws_a_hoop_for_each_rarity_and_they_stay_apart_to_be_counted() {
        for rarity in Rarity::ALL {
            let reveal = Reveal::of("original", rarity, false);
            let still = Walkout::new(&reveal, ROOM, 0.0).stop;
            let walkout = seen(&reveal, ROOM, still);
            let can = walkout.can(still);
            let mut heights = vec![Vec::new(); 5];
            for drop in &walkout.fluid.particles {
                if drop.state == State::Hooped {
                    let from = [0, 1, 2].map(|n| drop.at[n] - can.at[n]);
                    let [_, y, _] = unturned(&can.turn, from).map(|v| v / can.scale);
                    heights[drop.delay as usize].push(y);
                }
            }
            heights.retain(|hoop| !hoop.is_empty());
            assert_eq!(heights.len(), rarity.index() + 1);
            for pair in heights.windows(2) {
                let top = pair[0].iter().copied().fold(f32::MIN, f32::max);
                let bottom = pair[1].iter().copied().fold(f32::MAX, f32::min);
                assert!(bottom - top > 6.0, "{rarity:?}: {top} to {bottom}");
            }
        }
    }

    #[test]
    fn the_can_is_black_and_shut_until_it_opens() {
        for rarity in Rarity::ALL {
            let walkout = Walkout::new(&Reveal::of("lh44", rarity, false), ROOM, 0.0);
            let before = walkout.can(walkout.crack - 0.03);
            assert_eq!((before.depth, before.dark), (0.0, 1.0));
            assert_eq!(before.print, [[0.006; 3]; 4]);
            assert!(!walkout.opened(walkout.crack - 0.01));
            let after = walkout.can(walkout.crack + 0.13);
            assert!(after.depth > 12.0 && after.dark == 0.0, "open and lit");
        }
    }

    #[test]
    fn it_opens_with_no_drop_of_the_clues_left_but_the_hoops() {
        for flavour in LINES {
            let reveal = Reveal::of(flavour, Rarity::Rare, false);
            let crack = Walkout::new(&reveal, ROOM, 0.0).crack;
            let walkout = seen(&reveal, ROOM, crack - 0.02);
            let mut drops = walkout.fluid.particles.iter();
            assert!(drops.all(|drop| drop.state == State::Hooped), "{flavour}");
        }
    }

    #[test]
    fn the_drink_forms_the_card_and_its_name_and_then_runs_off() {
        let count = |walkout: &Walkout, place, state| {
            let drops = walkout.fluid.particles.iter();
            drops
                .filter(|drop| drop.place == place && drop.state == state)
                .count()
        };
        // The fewest and the most letters and drops.
        for rarity in [Rarity::Uncommon, Rarity::Legendary] {
            let reveal = Reveal::of("mango-loco", rarity, true);
            let formed = Walkout::new(&reveal, ROOM, 0.0).formed;
            let mut walkout = seen(&reveal, ROOM, formed);
            let covered = count(&walkout, Place::Card, State::Called);
            assert!(
                covered as f32 > card_points().len() as f32 * 0.95,
                "{rarity:?}: {covered}"
            );
            // Not every drop is in its place yet, but no gap shows the card.
            let bare = card_points().into_iter().filter(|[x, y]| {
                let mut drops = walkout.fluid.particles.iter();
                !drops.any(|drop| (drop.at[0] - x).hypot(drop.at[1] - y) < 5.0)
            });
            assert_eq!(bare.count(), 0, "{rarity:?}");
            let named = walkout.letters.points.len() * 9 / 10;
            assert!(count(&walkout, Place::Letter, State::Called) > named);
            walkout.advance(formed + 1.2, usize::MAX, |_| {});
            assert_eq!(count(&walkout, Place::Card, State::Called), 0, "it shows");
            assert!(count(&walkout, Place::Letter, State::Called) > named);
            let end = walkout.end;
            walkout.advance(end, usize::MAX, |_| {});
            assert_eq!(count(&walkout, Place::Letter, State::Called), 0);
        }
    }

    #[test]
    fn one_first_seen_with_its_card_there_is_covered_and_named_too() {
        let reveal = Reveal::of("original", Rarity::Rare, true);
        let formed = Walkout::new(&reveal, ROOM, 0.0).formed;
        let mut walkout = Walkout::new(&reveal, ROOM, formed);
        walkout.advance(formed + 0.1, usize::MAX, |_| {});
        assert!(walkout.fluid.particles.len() > card_points().len());
    }

    #[test]
    fn a_skip_has_the_card_covered_and_named_at_once() {
        // From the pour, from the hoops, while it holds still and once it is open.
        for at in [0.3, 1.5, 2.3, 2.8] {
            let mut walkout = seen(&Reveal::of("other", Rarity::Rare, true), ROOM, at);
            let t = walkout.formed + 0.02;
            walkout.advance(t, 4, |_| {});
            let placed = |place| {
                let drops = walkout.fluid.particles.iter();
                drops.filter(|drop| drop.place == place).count()
            };
            assert_eq!(placed(Place::Card), card_points().len());
            assert_eq!(placed(Place::Letter), walkout.letters.points.len());
            assert_eq!(
                walkout.fluid.particles.len(),
                placed(Place::Card) + placed(Place::Letter)
            );
        }
    }

    #[test]
    fn a_common_makes_no_letters_and_leaves_nothing_behind() {
        let reveal = Reveal::of("original", Rarity::Common, true);
        let mut walkout = seen(&reveal, ROOM, 1.55);
        assert!(walkout.letters.points.is_empty());
        assert!(!walkout.fluid.particles.is_empty());
        let end = walkout.end;
        walkout.advance(end, usize::MAX, |_| {});
        assert!(walkout.fluid.particles.is_empty());
    }
}
