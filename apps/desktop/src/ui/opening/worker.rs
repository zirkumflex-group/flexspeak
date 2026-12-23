//! Works the drink out on a thread of its own, ahead of the frames that show it: a full can takes
//! several milliseconds a step, which a frame has better uses for. The frames never wait for it.
//! They come at the screen's rate and the steps at their own, so each frame shows the drink on
//! its way from one step to the next.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};

use super::walkout::{STEP, Walkout};
use flexspeak_fluid::Vec3;

/// How far ahead of the frame the drink is worked out, so that a slow step isn't seen.
const AHEAD: f32 = 3.0 * STEP;
/// The most steps worked out for one frame.
const CATCH_UP: usize = 6;
/// A frame this far on from the last is a skip or a hitch.
const JUMP: f32 = 0.1;
const JUMP_STEPS: usize = 12;

struct Wanted {
    at: f32,
    steps: usize,
}

struct Drop {
    was: (Vec3, f32),
    at: Vec3,
    velocity: Vec3,
    size: f32,
    colour: Vec3,
}

/// The drink after one step.
struct Drink {
    time: f32,
    drops: Vec<Drop>,
}

impl Drink {
    fn of(walkout: &Walkout) -> Self {
        let drops = walkout.fluid.particles.iter().map(|drop| Drop {
            was: drop.was,
            at: drop.at,
            velocity: drop.velocity,
            size: drop.size,
            colour: drop.colour,
        });
        Self {
            time: walkout.time,
            drops: drops.collect(),
        }
    }
}

pub struct Worker {
    /// Its thread ends when this goes. `None` if the system had no thread to give: there is no
    /// drink then, and the card shows all the same.
    wants: Option<Sender<Wanted>>,
    made: Receiver<Drink>,
    last: Option<f32>,
    /// The one on show, and the ones that come after it.
    drinks: VecDeque<Drink>,
}

impl Worker {
    pub fn new(mut walkout: Walkout) -> Self {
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
                // Once nobody takes them any more, the next `recv` fails too.
                walkout.advance(want.at, want.steps, |walkout| {
                    let _ = make.send(Drink::of(walkout));
                });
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
            last: None,
            drinks: VecDeque::new(),
        }
    }

    /// Asks for the drink up to a little after `t` and takes what is done. `walkout` is the same
    /// opening without its drink.
    pub fn advance(&mut self, t: f32, walkout: &mut Walkout) {
        let jumped = self.last.is_none_or(|last| (t - last).abs() > JUMP);
        if self.last == Some(t) {
            return;
        }
        self.last = Some(t);
        let steps = if jumped { JUMP_STEPS } else { CATCH_UP };
        self.want(t + AHEAD, steps);
        for drink in self.made.try_iter() {
            // After a skip there may still be some from before it.
            if self.drinks.back().is_none_or(|had| had.time < drink.time) {
                self.drinks.push_back(drink);
            }
        }
        self.drop_past(t);
        let formed = walkout.formed;
        let late = |drink: &Drink| drink.time < (t - JUMP).min(formed);
        if t >= formed && self.drinks.back().is_none_or(late) {
            // The card shows at once and the drink has to cover it. That much is known without
            // working anything out.
            walkout.skip();
            self.drinks.clear();
            self.drinks.push_back(Drink::of(walkout));
        }
    }

    /// The same for a picture of just this moment, which had no frames before it: waits for its
    /// drink, however many steps that takes.
    pub fn wait_for(&mut self, t: f32) {
        self.want(t + STEP, usize::MAX);
        let there = |drink: &Drink| drink.time + STEP * 0.01 >= t;
        while self.wants.is_some() && !self.drinks.back().is_some_and(there) {
            let Ok(drink) = self.made.recv() else { break };
            self.drinks.push_back(drink);
            self.drop_past(t);
        }
        self.drop_past(t);
    }

    fn want(&self, at: f32, steps: usize) {
        if let Some(wants) = &self.wants {
            // A thread that is gone has said why.
            let _ = wants.send(Wanted { at, steps });
        }
    }

    /// Lets go of what comes before `t`, but for the last one if nothing comes after it yet.
    fn drop_past(&mut self, t: f32) {
        while self.drinks.len() > 1 && self.drinks[0].time < t {
            self.drinks.pop_front();
        }
    }

    /// Writes every drop as it is at `t` over `out`: where it is, its size and its colour, as
    /// the shader takes them. Returns how many there are.
    pub fn write(&self, t: f32, out: &mut Vec<u8>) -> usize {
        out.clear();
        let Some(drink) = self.drinks.front() else {
            return 0;
        };
        // From the step before to this one, or on from this one if the next isn't there yet.
        let back = ((drink.time - t) / STEP).clamp(0.0, 1.0);
        let ahead = (t - drink.time).clamp(0.0, STEP);
        for drop in &drink.drops {
            let (was, size) = drop.was;
            let [x, y, z] = [0, 1, 2]
                .map(|n| drop.at[n] + (was[n] - drop.at[n]) * back + drop.velocity[n] * ahead);
            let size = drop.size + (size - drop.size) * back;
            let [r, g, b] = drop.colour;
            for value in [x, y, z, size, r, g, b, 0.0] {
                out.extend_from_slice(&value.to_ne_bytes());
            }
        }
        drink.drops.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monster::{Beat, Rarity, Reveal};

    fn walkout() -> Walkout {
        let reveal = Reveal::of("mango-loco", Rarity::Rare, false);
        Walkout::new(&reveal, 1232.0, 0.0)
    }

    fn count(worker: &Worker, t: f32) -> usize {
        worker.write(t, &mut Vec::new())
    }

    #[test]
    fn a_picture_has_its_drink_and_a_skip_has_the_card_covered_at_once() {
        let formed = Beat::Card.begins(Rarity::Rare) as f32 / 1000.0;
        let mut picture = Worker::new(walkout());
        picture.wait_for(formed - 0.6);
        assert!(count(&picture, formed - 0.6) > 1000);

        // Without a moment's wait, whatever the thread is at.
        let mut skipped = Worker::new(walkout());
        let mut still = walkout();
        skipped.advance(0.5, &mut still);
        skipped.advance(formed + 0.01, &mut still);
        assert!(count(&skipped, formed + 0.01) > 3000);
        // And it stays covered while the thread catches up.
        for n in 1..20 {
            let t = formed + 0.01 + n as f32 / 144.0;
            std::thread::sleep(std::time::Duration::from_millis(2));
            skipped.advance(t, &mut still);
            assert!(count(&skipped, t) > 3000, "{t}");
        }
    }

    #[test]
    fn between_two_steps_the_drink_is_shown_on_its_way() {
        let mut worker = Worker::new(walkout());
        // A fountain of one drop's height at each of ten moments within a step.
        let mut heights = Vec::new();
        for n in 0..10 {
            let t = 0.5 + n as f32 / 10.0 * STEP;
            worker.wait_for(t);
            let mut out = Vec::new();
            worker.write(t, &mut out);
            let at: [u8; 4] = out[..4].try_into().unwrap();
            heights.push(f32::from_ne_bytes(at));
        }
        let moved: Vec<f32> = heights.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(moved.iter().all(|by| *by != 0.0), "{moved:?}");
        let (least, most) = moved.iter().fold((f32::MAX, 0.0_f32), |(l, m), by| {
            (l.min(by.abs()), m.max(by.abs()))
        });
        assert!(most < least * 3.0, "it moves evenly: {moved:?}");
    }
}
