//! Works the drink out on a thread of its own, a step ahead of the frame that shows it: a full
//! can takes several milliseconds a step, which the frame has better uses for.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use super::fluid::Vec3;
use super::shake::{STEP, Shake};

/// The most steps worked out for one frame.
const CATCH_UP: usize = 3;
/// A frame this far on from the last is a skip or a hitch. It waits for its drink, or the card
/// would show for a moment before the drink that covers it.
const JUMP: f32 = 0.1;
const JUMP_STEPS: usize = 12;
/// A test waits until it is there, however busy the computer is.
const LONGEST_WAIT: Duration = Duration::from_millis(if cfg!(test) { 10_000 } else { 100 });

struct Wanted {
    number: u64,
    at: f32,
    steps: usize,
}

struct Drop {
    at: Vec3,
    velocity: Vec3,
    size: f32,
    colour: Vec3,
}

/// The drink at one moment.
#[derive(Default)]
struct Drink {
    /// Which of the frames' wants this answers.
    number: u64,
    time: f32,
    drops: Vec<Drop>,
}

impl Drink {
    fn of(shake: &Shake, number: u64) -> Self {
        let drops = shake.fluid.particles.iter().map(|drop| Drop {
            at: drop.at,
            velocity: drop.velocity,
            size: drop.size,
            colour: shake.drop_colour(drop),
        });
        Self {
            number,
            time: shake.time,
            drops: drops.collect(),
        }
    }
}

pub struct Worker {
    /// Its thread ends when this goes. `None` if the system had no thread to give: there is no
    /// drink then, and the card shows all the same.
    wants: Option<Sender<Wanted>>,
    made: Receiver<Drink>,
    number: u64,
    last: Option<f32>,
    drink: Drink,
}

impl Worker {
    pub fn new(mut shake: Shake) -> Self {
        let (wants, wanted) = channel::<Wanted>();
        let (make, made) = channel();
        let work = move || {
            while let Ok(mut want) = wanted.recv() {
                // Only the latest frame counts, with the room of all it stands for.
                while let Ok(later) = wanted.try_recv() {
                    want = Wanted {
                        steps: later.steps.max(want.steps),
                        ..later
                    };
                }
                shake.advance(want.at, want.steps);
                if make.send(Drink::of(&shake, want.number)).is_err() {
                    return;
                }
            }
        };
        let spawned = std::thread::Builder::new()
            .name("opening-drink".into())
            .spawn(work);
        if let Err(error) = &spawned {
            tracing::warn!(%error, "no thread for the drink of an opening");
        }
        Self {
            wants: spawned.is_ok().then_some(wants),
            made,
            number: 0,
            last: None,
            drink: Drink::default(),
        }
    }

    /// Asks for the drink at `t` and takes what is done. `exact` waits for just that moment,
    /// however many steps it takes: a picture of one has had no frames before it.
    pub fn advance(&mut self, t: f32, exact: bool) {
        let Some(wants) = &self.wants else { return };
        let jumped = self.last.is_none_or(|last| (t - last).abs() > JUMP);
        self.last = Some(t);
        self.number += 1;
        let (at, steps) = match (exact, jumped) {
            (true, _) => (t, usize::MAX),
            (false, true) => (t, JUMP_STEPS),
            (false, false) => (t + STEP, CATCH_UP),
        };
        let number = self.number;
        if wants.send(Wanted { number, at, steps }).is_err() {
            return;
        }
        while let Ok(drink) = self.made.try_recv() {
            self.drink = drink;
        }
        while (exact || jumped) && self.drink.number < number {
            let drink = if exact {
                self.made.recv().ok()
            } else {
                self.made.recv_timeout(LONGEST_WAIT).ok()
            };
            let Some(drink) = drink else { return };
            self.drink = drink;
        }
    }

    /// Every drop at `t`, a little on or back from the last step: where it is, its size and its
    /// colour, as the shader takes them.
    pub fn drops(&self, t: f32) -> Vec<[f32; 8]> {
        let ahead = (t - self.drink.time).clamp(-STEP, STEP);
        let drops = self.drink.drops.iter().map(|drop| {
            let [x, y, z] = [0, 1, 2].map(|n| drop.at[n] + drop.velocity[n] * ahead);
            let [r, g, b] = drop.colour;
            [x, y, z, drop.size, r, g, b, 0.0]
        });
        drops.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monster::{Beat, Rarity};

    const PALETTE: [u32; 4] = [0x0b120a, 0x7ddc1f, 0xd4ff5c, 0x2b7a0b];

    #[test]
    fn a_picture_and_a_skip_have_their_drink_at_once() {
        let formed = Beat::Card.begins(Rarity::Rare) as f32 / 1000.0;
        let shake = || Shake::new(Rarity::Rare, PALETTE, 1232.0, 0.0);
        let mut picture = Worker::new(shake());
        picture.advance(formed - 0.6, true);
        assert!(picture.drops(formed - 0.6).len() > 1000);

        let mut skipped = Worker::new(shake());
        skipped.advance(0.5, false);
        assert!(skipped.drops(0.5).len() < 100, "only water yet");
        skipped.advance(formed + 0.01, false);
        assert!(skipped.drops(formed + 0.01).len() > 1000);
    }
}
