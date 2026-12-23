//! The first clue of an opening: eight ways for the liquid to move around the can in the dark,
//! one for each line of flavours (`monster::clues::Pour`). They differ in shape and rhythm, not
//! only in colour, and are the same at every rarity.

use std::f32::consts::{PI, TAU};

use super::walkout::{Can, EYE, FLOOR, INK, STEP, mix, smooth};
use crate::monster::clues::{GUSH_MS, Pour};
use flexspeak_fluid::{Dice, Fluid, Particle, State, Vec3};

/// Where drops come into view from above, and where they are out of it again.
const ABOVE: f32 = 150.0;
/// How far behind the can the curtain hangs.
const CURTAIN: f32 = 70.0;

/// Adds a drop that is ink until the flavour's colour reaches it.
fn let_go<'f>(
    fluid: &'f mut Fluid,
    dice: &mut Dice,
    at: Vec3,
    velocity: Vec3,
    size: f32,
    state: State,
    own: Vec3,
) -> &'f mut Particle {
    let drop = fluid.add(at, velocity, size, dice.random(), state);
    (drop.colour, drop.own) = (INK, own);
    drop
}

pub struct Pouring {
    pub pour: Pour,
    /// The flavour's two colours.
    drink: [Vec3; 2],
    /// Half of the cabinet's width at the card's depth.
    half: f32,
    /// Part of a drop it still owes, and whether it has begun.
    owed: f32,
    begun: bool,
}

impl Pouring {
    pub fn new(pour: Pour, drink: [Vec3; 2], half: f32) -> Self {
        Self {
            pour,
            drink,
            half,
            owed: 0.0,
            begun: false,
        }
    }

    /// How many drops `rate` a second makes in this step.
    fn due(&mut self, rate: f32) -> usize {
        self.owed += rate * STEP;
        let count = self.owed.floor();
        self.owed -= count;
        count as usize
    }

    /// Lets go of one step's drops at `t`. With `less` of them there is room to count the hoops.
    pub fn step(&mut self, t: f32, less: f32, can: &Can, fluid: &mut Fluid, dice: &mut Dice) {
        let [cx, cy, cz] = can.at;
        let [main, second] = self.drink;
        // What is seen of the cabinet's width where the can stands.
        let wide = self.half * (EYE - cz) / EYE;
        let begins = !std::mem::replace(&mut self.begun, true);
        match self.pour {
            Pour::Fountains => {
                let apart = (wide - 16.0).min(76.0);
                for _ in 0..self.due(980.0 * less) {
                    let left = dice.random() < 0.5;
                    let (side, own) = if left { (-1.0, main) } else { (1.0, second) };
                    let at = [
                        cx + side * apart + dice.spread() * 5.0,
                        FLOOR + 4.0 + dice.random() * 8.0,
                        cz + dice.spread() * 5.0,
                    ];
                    let velocity = [
                        side * 34.0 + dice.spread() * 26.0,
                        600.0 + 45.0 * dice.spread(),
                        dice.spread() * 26.0,
                    ];
                    let size = 0.75 + 0.4 * dice.random();
                    let_go(fluid, dice, at, velocity, size, State::Free, own);
                }
            }
            Pour::Bubbles => {
                let reach = (wide - 10.0).min(190.0);
                // They are there from the start, all the way up.
                let count = if begins { 120 } else { self.due(110.0 * less) };
                for _ in 0..count {
                    let high = if begins { 230.0 * dice.random() } else { -4.0 };
                    let at = [
                        cx + (dice.random() * 2.0 - 1.0) * reach,
                        FLOOR + high,
                        cz + dice.spread() * 60.0,
                    ];
                    let size = 1.3 + 3.4 * dice.random() * dice.random();
                    let own = if dice.random() < 0.7 { main } else { second };
                    let_go(fluid, dice, at, [0.0; 3], 0.13, State::Led, own).settled = size;
                }
            }
            Pour::Gushes => {
                let turn = (t * 1000.0 / GUSH_MS as f32).max(0.0);
                if turn.fract() > 0.55 {
                    return;
                }
                let left = (turn as usize).is_multiple_of(2);
                let (side, own) = if left { (-1.0, main) } else { (1.0, second) };
                let high = [18.0, -14.0, 34.0, 2.0][turn as usize % 4];
                for _ in 0..self.due(2300.0 * less) {
                    let from = (wide - 4.0).min(200.0) - dice.random() * 14.0;
                    let at = [
                        cx + side * from,
                        cy + high + dice.spread() * 8.0,
                        cz + 6.0 + dice.spread() * 8.0,
                    ];
                    let velocity = [
                        -side * (980.0 + 60.0 * dice.spread()),
                        70.0 + 25.0 * dice.spread(),
                        20.0 * dice.spread(),
                    ];
                    let size = 1.05 + 0.4 * dice.random();
                    let_go(fluid, dice, at, velocity, size, State::Free, own);
                }
            }
            Pour::Swirl if begins => {
                const ARM: usize = 420;
                for n in 0..ARM * 2 {
                    let arm = n % 2;
                    let along = (n / 2) as f32 / ARM as f32;
                    let far = 42.0 + (wide - 48.0).clamp(40.0, 165.0) * along;
                    let angle = arm as f32 * PI - (far / 42.0).ln() * 2.3;
                    let at = [
                        cx + angle.cos() * 30.0,
                        FLOOR + 6.0 + dice.spread() * 3.0,
                        cz + angle.sin() * 30.0,
                    ];
                    let size = 1.0 + 0.35 * dice.random();
                    let astray = dice.spread() * 7.0 * (0.4 + along);
                    let own = self.drink[arm];
                    let drop = let_go(fluid, dice, at, [0.0; 3], size, State::Led, own);
                    drop.delay = far + astray;
                }
            }
            Pour::Rain => {
                let reach = (wide - 6.0).min(230.0);
                // It rains already.
                let count = if begins { 60 } else { self.due(300.0 * less) };
                for _ in 0..count {
                    let [x, z] = [
                        cx + (dice.random() * 2.0 - 1.0) * reach,
                        cz + dice.spread() * 70.0,
                    ];
                    let y = if begins {
                        FLOOR + 240.0 * dice.random()
                    } else {
                        ABOVE + 14.0 * dice.random()
                    };
                    let size = 0.95 + 0.6 * dice.random();
                    let own = if dice.random() < 0.7 { main } else { second };
                    for tail in 0..4 {
                        let up = tail as f32;
                        let at = [x, y + up * 5.5 * size, z];
                        let size = size * (1.0 - 0.18 * up);
                        let_go(fluid, dice, at, [0.0, -760.0, 0.0], size, State::Led, own);
                    }
                }
            }
            Pour::Curtain if begins => {
                let reach = (wide - 4.0).min(250.0);
                let columns = (reach / 4.0) as usize;
                for n in 0..columns * 30 {
                    let (column, row) = (n % columns, n / columns);
                    let x = cx - reach + (column as f32 + 0.5) * 2.0 * reach / columns as f32;
                    // In folds of the two colours.
                    let fold = (x * 0.045).sin() > 0.25;
                    let own = self.drink[usize::from(fold)];
                    let hangs = row as f32 * 8.0 + dice.spread() * 1.5;
                    let at = [x, ABOVE + 20.0, cz - CURTAIN];
                    let_go(fluid, dice, at, [0.0; 3], 1.65, State::Led, own).delay = hangs;
                }
            }
            Pour::Threads => {
                let apart = (wide - 12.0).min(62.0);
                for _ in 0..2 {
                    for (side, own) in [(-1.0, main), (1.0, second)] {
                        let sway = 2.2 * (t * 9.0 + side).sin();
                        let at = [
                            cx + side * apart + sway,
                            ABOVE + dice.random() * 5.0,
                            cz + 12.0,
                        ];
                        let_go(fluid, dice, at, [0.0, -600.0, 0.0], 1.25, State::Led, own);
                    }
                }
            }
            Pour::Blob if begins => {
                let middle = self.blob(t, can);
                for _ in 0..420 {
                    let at = middle.map(|v| v + dice.spread() * 17.0);
                    let own = if dice.random() < 0.7 { main } else { second };
                    let_go(fluid, dice, at, [0.0; 3], 1.1, State::Free, own);
                }
            }
            Pour::Swirl | Pour::Curtain | Pour::Blob => {}
        }
    }

    /// Where the blob is on its way around the can.
    fn blob(&self, t: f32, can: &Can) -> Vec3 {
        let angle = 0.6 + t * 3.0;
        let wide = (self.half - 14.0).min(82.0);
        [
            can.at[0] + wide * angle.cos(),
            can.at[1] + 24.0 * (t * 2.1).sin(),
            can.at[2] + 74.0 * angle.sin(),
        ]
    }

    /// Moves a drop of the pattern on by `dt`.
    pub fn lead(&self, drop: &mut Particle, t: f32, can: &Can, dt: f32) {
        let [x, y, z] = drop.at;
        let wanted = match self.pour {
            Pour::Fountains | Pour::Gushes => {
                let heavy = if self.pour == Pour::Gushes {
                    520.0
                } else {
                    1050.0
                };
                drop.velocity[1] -= heavy * dt;
                if y <= FLOOR + 2.5 {
                    // It runs out over the floor.
                    drop.velocity[0] *= 1.0 - 5.0 * dt;
                    drop.velocity[2] *= 1.0 - 5.0 * dt;
                }
                return;
            }
            Pour::Blob => {
                let middle = self.blob(t, can);
                for axis in 0..3 {
                    drop.velocity[axis] += (middle[axis] - drop.at[axis]) * 260.0 * dt;
                    drop.velocity[axis] *= 1.0 - 7.0 * dt;
                }
                return;
            }
            // They fall as they were let go.
            Pour::Rain | Pour::Threads => return,
            Pour::Bubbles => {
                let wave = (y * 0.05 + drop.seed * TAU).sin();
                [26.0 * wave, 62.0 + 70.0 * drop.seed, 0.0]
            }
            Pour::Swirl => {
                // Turning as one keeps the arms' shape.
                const TURNS: f32 = 3.6;
                let (x, z) = (x - can.at[0], z - can.at[2]);
                let far = x.hypot(z).max(1.0);
                let wide = mix(34.0, drop.delay, smooth(0.0, 0.5, drop.age));
                let out = (wide - far) * 14.0 / far;
                // The far side is higher, so it is seen from above.
                let wave = 3.0 * (drop.seed * TAU + drop.age * 6.0).sin();
                let high = FLOOR + 16.0 - z * 0.13 + wave;
                [x * out - z * TURNS, (high - y) * 16.0, z * out + x * TURNS]
            }
            Pour::Curtain => {
                let hem = mix(ABOVE, FLOOR + 3.0, smooth(0.02, 0.62, t));
                let fold = 13.0 * (x * 0.085 + drop.age * 1.3).sin();
                let high = hem + drop.delay + 5.0 * (x * 0.05 - drop.age * 2.0).sin();
                let deep = can.at[2] - CURTAIN + fold;
                [0.0, (high - y) * 22.0, (deep - z) * 12.0]
            }
        };
        let eager = 1.0 - (-28.0 * dt).exp();
        for (velocity, wanted) in drop.velocity.iter_mut().zip(wanted) {
            *velocity += (wanted - *velocity) * eager;
        }
    }

    /// Sizes a drop of the pattern. Returns whether it is still in it.
    pub fn grow(&self, drop: &mut Particle) -> bool {
        let y = drop.at[1];
        let lasts = match self.pour {
            Pour::Bubbles => {
                drop.size += (drop.settled - drop.size) * 0.1;
                return y < ABOVE + 20.0;
            }
            Pour::Rain | Pour::Threads => return y > FLOOR - 2.0,
            Pour::Swirl | Pour::Curtain | Pour::Blob => return true,
            Pour::Gushes => 0.55,
            Pour::Fountains => 1.15,
        };
        if drop.age > lasts + 0.2 * drop.seed {
            drop.size *= 0.90;
        }
        true
    }
}
