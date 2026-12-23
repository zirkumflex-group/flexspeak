//! The drink: a particle fluid by "double density relaxation" (Clavet, Beaudoin and Poulin,
//! 2005). Particles push apart where they crowd and pull together where they thin out, so it
//! splashes, strings and beads like a liquid. Lengths are millimetres, times seconds.

/// How far a particle feels its neighbours.
const REACH: f32 = 8.0;
const REST_DENSITY: f32 = 3.2;
const STIFFNESS: f32 = 2600.0;
const NEAR_STIFFNESS: f32 = 5200.0;
const VISCOSITY: f32 = 0.06;
const DRAG: f32 = 0.6;
/// The fastest a free particle gets along each axis, however hard the others push it.
const FASTEST: f32 = 1200.0;
/// The most neighbours a particle is weighed against, and pushed by.
const NEIGHBOURS: usize = 96;

pub type Vec3 = [f32; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// It has no part in the card, and is gone by the time that shows.
    None,
    Card,
    Letter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Part of the liquid: the only ones that feel each other.
    Free,
    /// Part of a pattern that isn't held together by itself, led along its own way.
    Led,
    /// In a hoop around the can.
    Hooped,
    /// Part of the drop that falls on the lid.
    Tear,
    /// Splashed off the lid by that.
    Water,
    /// On its way to its place in the card or a letter, or there.
    Called,
    /// Flung off the can, or run off the card.
    Loose,
    /// Fallen out of its letter.
    Dripping,
}

#[derive(Debug, Clone, Copy)]
pub struct Particle {
    pub at: Vec3,
    /// Where it was a whole step ago, and its size then.
    pub was: (Vec3, f32),
    pub velocity: Vec3,
    /// Its size, 1 for a drop of the jet.
    pub size: f32,
    pub age: f32,
    /// A share of its own, 0 to 1, so particles don't act in step.
    pub seed: f32,
    pub state: State,
    pub place: Place,
    pub target: Vec3,
    pub colour: Vec3,
    /// The flavour's colour, for when it gets it.
    pub own: Vec3,
    /// How long after the drink gathers it sets out, and the size it has in its place.
    pub delay: f32,
    pub settled: f32,
}

/// The same throws each time, so a card opens the same way whenever it is.
pub struct Dice(u32);

impl Default for Dice {
    fn default() -> Self {
        Self(1_234_567)
    }
}

impl Dice {
    /// 0 to 1.
    pub fn random(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / 16_777_216.0
    }

    /// Around 0, seldom past 1 either way.
    pub fn spread(&mut self) -> f32 {
        self.random() + self.random() + self.random() + self.random() - 2.0
    }
}

#[derive(Default)]
pub struct Fluid {
    pub particles: Vec<Particle>,
    before: Vec<Vec3>,
    grid: Grid,
}

/// The free particles sorted by the cell they are in, so neighbours are near in memory too, and
/// one coordinate at a time, so that many are weighed at once.
#[derive(Default)]
struct Grid {
    /// Where each cell's particles start in the arrays below; one more at the end.
    starts: Vec<u32>,
    order: Vec<u32>,
    cells: Vec<u32>,
    at: [Vec<f32>; 3],
    velocity: Vec<Vec3>,
    /// How far the particles of one run of cells are from the one being weighed, squared.
    apart: Vec<f32>,
}

/// Cells across, up and deep. Across and up the grid repeats, which is far enough apart that
/// only the distance has to tell; what is deeper than it is deep counts to its last cells.
const ACROSS: i32 = 64;
const UP: i32 = 64;
const DEEP: i32 = 32;

fn cell([x, y, z]: Vec3) -> [i32; 3] {
    let [x, y, z] = [x, y, z].map(|v| (v / REACH).floor() as i32);
    [x, y, (z + DEEP / 2).clamp(0, DEEP - 1)]
}

fn index([x, y, z]: [i32; 3]) -> usize {
    ((x.rem_euclid(ACROSS) * UP + y.rem_euclid(UP)) * DEEP + z) as usize
}

impl Fluid {
    pub fn add(
        &mut self,
        at: Vec3,
        velocity: Vec3,
        size: f32,
        seed: f32,
        state: State,
    ) -> &mut Particle {
        self.particles.push(Particle {
            at,
            was: (at, size),
            velocity,
            size,
            age: 0.0,
            seed,
            state,
            place: Place::None,
            target: [0.0; 3],
            colour: [0.0; 3],
            own: [0.0; 3],
            delay: 0.0,
            settled: size,
        });
        let last = self.particles.len() - 1;
        &mut self.particles[last]
    }

    /// Moves everything on by `dt`: `force` changes a particle's velocity, and `collide` moves
    /// it out of what it can't be in.
    pub fn step(
        &mut self,
        dt: f32,
        mut force: impl FnMut(&mut Particle),
        collide: impl Fn(&mut Particle),
    ) {
        let slowed = (-DRAG * dt).exp();
        self.before.clear();
        for particle in &mut self.particles {
            particle.age += dt;
            force(particle);
            self.before.push(particle.at);
            for axis in 0..3 {
                particle.velocity[axis] *= slowed;
                particle.at[axis] += particle.velocity[axis] * dt;
            }
        }
        self.grid.relax(&mut self.particles, dt);
        for (particle, before) in self.particles.iter_mut().zip(&self.before) {
            collide(particle);
            for (axis, was) in before.iter().enumerate() {
                if particle.state == State::Free {
                    let far = FASTEST * dt;
                    particle.at[axis] = particle.at[axis].clamp(was - far, was + far);
                }
                particle.velocity[axis] = (particle.at[axis] - was) / dt;
            }
        }
    }
}

impl Grid {
    fn sort(&mut self, particles: &[Particle]) {
        const OUT: u32 = u32::MAX;
        self.cells.clear();
        self.starts.clear();
        self.starts.resize((ACROSS * UP * DEEP) as usize + 1, 0);
        for particle in particles {
            if particle.state != State::Free {
                self.cells.push(OUT);
                continue;
            }
            let into = index(cell(particle.at));
            self.cells.push(into as u32);
            self.starts[into] += 1;
        }
        let mut sum = 0;
        for start in &mut self.starts {
            sum += *start;
            *start = sum;
        }
        self.order.resize(sum as usize, 0);
        for (n, into) in self.cells.iter().enumerate().rev() {
            if *into != OUT {
                let start = &mut self.starts[*into as usize];
                *start -= 1;
                self.order[*start as usize] = n as u32;
            }
        }
        let sorted = || self.order.iter().map(|n| &particles[*n as usize]);
        for (axis, at) in self.at.iter_mut().enumerate() {
            at.clear();
            at.extend(sorted().map(|particle| particle.at[axis]));
        }
        self.velocity.clear();
        self.velocity
            .extend(sorted().map(|particle| particle.velocity));
    }

    fn relax(&mut self, particles: &mut [Particle], dt: f32) {
        self.sort(particles);
        let mut near = [(0u32, 0.0f32); NEIGHBOURS];
        for i in 0..self.order.len() {
            let here = [0, 1, 2].map(|axis| self.at[axis][i]);
            // The others are found where they were sorted, so it looks from where it was too.
            let [cx, cy, cz] = cell(particles[self.order[i] as usize].at);
            let (from, to) = ((cz - 1).max(0), (cz + 1).min(DEEP - 1));
            let (mut count, mut density, mut crowding) = (0, 0.0, 0.0);
            for column in 0..9 {
                let (x, y) = (cx + column / 3 - 1, cy + column % 3 - 1);
                let first = self.starts[index([x, y, from])] as usize;
                let last = self.starts[index([x, y, to]) + 1] as usize;
                let [xs, ys, zs] = &self.at;
                let run = xs[first..last]
                    .iter()
                    .zip(&ys[first..last])
                    .zip(&zs[first..last]);
                self.apart.clear();
                self.apart.extend(run.map(|((x, y), z)| {
                    let (x, y, z) = (x - here[0], y - here[1], z - here[2]);
                    x * x + y * y + z * z
                }));
                for (n, apart) in self.apart.iter().enumerate() {
                    if *apart >= REACH * REACH || first + n == i {
                        continue;
                    }
                    let q = 1.0 - apart.sqrt() / REACH;
                    density += q * q;
                    crowding += q * q * q;
                    if count < NEIGHBOURS {
                        near[count] = ((first + n) as u32, q);
                        count += 1;
                    }
                }
            }
            let pressure = (STIFFNESS * (density - REST_DENSITY)).max(-1800.0);
            let near_pressure = NEAR_STIFFNESS * crowding;
            let own = self.velocity[i];
            let mut back = [0.0; 3];
            for &(j, q) in &near[..count] {
                let j = j as usize;
                let other = self.velocity[j];
                let apart = (1.0 - q) * REACH + 1e-4;
                let push = (dt * dt * (pressure * q + near_pressure * q * q) * 0.5)
                    .clamp(-1.2, 1.2)
                    / apart;
                let drag = VISCOSITY * q * dt * 0.5;
                for axis in 0..3 {
                    let to = self.at[axis][j] - here[axis];
                    let by = to * push + (own[axis] - other[axis]) * drag;
                    self.at[axis][j] += by;
                    back[axis] -= by;
                }
            }
            for (at, back) in self.at.iter_mut().zip(back) {
                at[i] += back;
            }
        }
        for (n, particle) in self.order.iter().enumerate() {
            let particle = &mut particles[*particle as usize];
            particle.at = [0, 1, 2].map(|axis| self.at[axis][n]);
        }
    }
}

/// A smooth swirl of the air, as a push at a point and a time.
pub fn swirl([x, y, z]: Vec3, t: f32) -> Vec3 {
    let [a, b, c] = [x * 0.021, y * 0.021, z * 0.021];
    [
        (b * 1.7 + t * 0.9).sin() + (c * 2.1 - t * 0.7).cos() * 0.8,
        (c * 1.9 + t * 1.1).sin() + (a * 1.6 + t * 0.6).cos() * 0.8,
        (a * 2.2 - t * 0.8).sin() + (b * 1.4 + t).cos() * 0.8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blob_holds_together_and_a_squeezed_one_spreads_no_faster_than_it_may() {
        const STEPS: usize = 180;
        let after_a_second = |wide: f32| {
            let (mut fluid, mut dice) = (Fluid::default(), Dice::default());
            for _ in 0..400 {
                let at = [0; 3].map(|_| dice.spread() * wide);
                fluid.add(at, [0.0; 3], 1.0, 0.5, State::Free);
            }
            for _ in 0..STEPS {
                fluid.step(1.0 / STEPS as f32, |_| {}, |_| {});
            }
            let away = |p: &Particle| p.at.iter().map(|v| v * v).sum::<f32>().sqrt();
            let mut away: Vec<f32> = fluid.particles.iter().map(away).collect();
            away.sort_by(f32::total_cmp);
            away
        };
        let loose = after_a_second(16.0);
        assert!(loose[200] < 60.0, "{}", loose[200]);
        let squeezed = after_a_second(3.0);
        assert!(squeezed[200] > 20.0, "{}", squeezed[200]);
        let farthest = FASTEST * 3.0_f32.sqrt();
        assert!(squeezed[399] < farthest, "{}", squeezed[399]);
    }

    #[test]
    fn only_the_liquid_itself_is_pushed_about() {
        let mut fluid = Fluid::default();
        for n in 0..40 {
            let state = if n % 2 == 0 {
                State::Called
            } else {
                State::Free
            };
            fluid.add([n as f32 * 0.1, 0.0, 0.0], [0.0; 3], 1.0, 0.5, state);
        }
        fluid.step(1.0 / 180.0, |_| {}, |_| {});
        for (n, particle) in fluid.particles.iter().enumerate() {
            let moved = (particle.at[0] - n as f32 * 0.1).abs() > 1e-6;
            assert_eq!(moved, particle.state == State::Free, "{n}");
        }
    }
}
