//! What the app's sounds are made of. `soft_note` is one note of a Soft sound (`audio.rs`), and
//! `Mix` lays down what a card being opened sounds like: notes, drops, rushes and hisses, on one
//! buffer. `apps/desktop/src/reveal_sound.rs` has the score.
//!
//! It is a crate of its own so that debug builds can optimize it: worked out unoptimized it took
//! a tenth of the time of all tests.

use std::f32::consts::{PI, TAU};

const RATE: usize = 48_000;
/// How long the pour takes to fall silent once the can holds still.
const POUR_FADE_MS: usize = 90;

/// The character of a Soft sound. Each kind of action has its own, so it can be told by ear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    Felt,
    Wood,
    Hum,
    Bell,
    Glass,
    Drop,
}

/// Attack and length in seconds, then each partial's frequency ratio, level and decay.
struct Shape {
    attack: f32,
    seconds: f32,
    partials: [(f32, f32, f32); 3],
}

impl Voice {
    fn shape(self) -> Shape {
        let (attack, seconds, partials) = match self {
            Self::Felt => (
                0.014,
                0.62,
                [(1.0, 1.0, 7.0), (2.0, 0.16, 16.0), (3.0, 0.04, 30.0)],
            ),
            Self::Wood => (
                0.003,
                0.24,
                [(1.0, 1.0, 24.0), (4.0, 0.22, 70.0), (2.0, 0.0, 1.0)],
            ),
            Self::Hum => (
                0.06,
                0.7,
                [(1.0, 1.0, 4.5), (2.0, 0.22, 7.0), (3.0, 0.0, 1.0)],
            ),
            Self::Bell => (
                0.004,
                0.85,
                [(1.0, 1.0, 5.0), (2.76, 0.22, 9.0), (5.4, 0.06, 18.0)],
            ),
            Self::Glass => (
                0.004,
                0.5,
                [(1.0, 1.0, 9.0), (3.0, 0.18, 22.0), (4.2, 0.06, 40.0)],
            ),
            Self::Drop => (
                0.006,
                0.22,
                [(1.0, 1.0, 14.0), (2.0, 0.1, 30.0), (3.0, 0.0, 1.0)],
            ),
        };
        Shape {
            attack,
            seconds,
            partials,
        }
    }
}

/// One note, bending by `glide` semitones on its way.
pub fn soft_note(voice: Voice, frequency: f32, glide: f32, gain: f32) -> Vec<f32> {
    let shape = voice.shape();
    let length = (RATE as f32 * shape.seconds) as usize;
    let tau = std::f32::consts::TAU;
    let mut phases = [0.0_f32; 3];
    (0..length)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let bend = 2_f32.powf(glide / 12.0 * (t / (shape.seconds * 0.5)).min(1.0));
            let attack = 0.5 - 0.5 * (std::f32::consts::PI * (t / shape.attack).min(1.0)).cos();
            let fade = ((length - i) as f32 / (RATE as f32 * 0.05)).min(1.0);
            let mut sample = 0.0;
            for (phase, (ratio, level, decay)) in phases.iter_mut().zip(shape.partials) {
                *phase = (*phase + tau * frequency * bend * ratio / RATE as f32) % tau;
                sample += phase.sin() * level * (-t * decay).exp();
            }
            sample * attack * fade * gain
        })
        .collect()
}

/// How long a pour goes on, and from when it is quieter.
#[derive(Debug, Clone, Copy)]
pub struct Pouring {
    /// When the can holds still.
    pub until_ms: usize,
    /// When the first hoop comes. The pour is quieter from then on, so that the hoops are heard
    /// over it.
    pub quieter_ms: usize,
}

impl Pouring {
    fn quieter(self, t: f32) -> f32 {
        let first = self.quieter_ms as f32 / 1000.0;
        1.0 - 0.55 * ((t - first) / 0.1).clamp(0.0, 1.0)
    }
}

/// From 0 to 1 over the first `over` seconds.
fn up(t: f32, over: f32) -> f32 {
    (t / over).min(1.0)
}

fn frequency(midi: u8) -> f32 {
    440.0 * 2_f32.powf((f32::from(midi) - 69.0) / 12.0)
}

/// White noise that is the same every time.
struct Noise(u32);

impl Noise {
    /// -1 to 1.
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / 8_388_608.0 - 1.0
    }

    /// 0 to 1.
    fn share(&mut self) -> f32 {
        self.next().abs()
    }
}

/// One buffer the score is laid down on.
#[derive(Default)]
pub struct Mix(Vec<f32>);

impl Mix {
    fn lay(&mut self, at_ms: usize, samples: &[f32]) {
        let start = at_ms * RATE / 1000;
        if self.0.len() < start + samples.len() {
            self.0.resize(start + samples.len(), 0.0);
        }
        for (out, sample) in self.0[start..].iter_mut().zip(samples) {
            *out += sample;
        }
    }

    pub fn note(&mut self, at_ms: usize, voice: Voice, midi: u8, glide: f32, gain: f32) {
        self.lay(at_ms, &soft_note(voice, frequency(midi), glide, gain));
    }

    pub fn run(&mut self, at_ms: usize, voice: Voice, notes: &[u8], step_ms: usize, gain: f32) {
        for (index, midi) in notes.iter().enumerate() {
            self.note(at_ms + index * step_ms, voice, *midi, 0.0, gain);
        }
    }

    /// Air or water rushing: noise around a pitch. `sound` gives its pitch in Hz and its
    /// loudness for a moment, as seconds and as a share of the whole.
    fn rush(&mut self, at_ms: usize, length_ms: usize, sound: impl Fn(f32, f32) -> (f32, f32)) {
        let length = length_ms * RATE / 1000;
        let mut noise = Noise(22_222 + at_ms as u32);
        let (mut low, mut band) = (0.0_f32, 0.0_f32);
        let samples: Vec<f32> = (0..length)
            .map(|i| {
                let (pitch, gain) = sound(i as f32 / RATE as f32, i as f32 / length as f32);
                // A state variable filter, wide open enough to stay calm.
                let f = 2.0 * (PI * pitch.min(6000.0) / RATE as f32).sin();
                low += f * band;
                band += f * (noise.next() - low - 0.6 * band);
                band * gain
            })
            .collect();
        self.lay(at_ms, &samples);
    }

    /// A drop falling into water: a blip that slides up.
    pub fn drop(&mut self, at_ms: usize, pitch: f32, gain: f32) {
        let length = 70 * RATE / 1000;
        let mut phase = 0.0_f32;
        let samples: Vec<f32> = (0..length)
            .map(|i| {
                let progress = i as f32 / length as f32;
                let slid = pitch * (1.0 + 1.6 * progress * progress);
                phase += TAU * slid / RATE as f32;
                let attack = (i as f32 / RATE as f32 / 0.002).min(1.0);
                phase.sin() * gain * attack * (-progress * 4.0).exp()
            })
            .collect();
        self.lay(at_ms, &samples);
    }

    /// `count` drops over a stretch of time, most of them early on.
    pub fn patter(&mut self, from_ms: usize, over_ms: usize, count: usize, gain: f32) {
        let mut noise = Noise(9_001 + from_ms as u32);
        for _ in 0..count {
            let when = noise.share() * noise.share() * over_ms as f32;
            let pitch = 500.0 + 1500.0 * noise.share();
            let loud = gain * (0.3 + 0.7 * noise.share());
            self.drop(from_ms + when as usize, pitch, loud);
        }
    }

    /// The pour's own sound, from the start until the can holds still at `until_ms`. `sound` gives
    /// its pitch and loudness for a moment in seconds. Nothing in it may depend on
    /// `Pouring::until_ms` before then, or you would hear how rare the card is.
    fn pour_noise(&mut self, pouring: Pouring, sound: impl Fn(f32) -> (f32, f32)) {
        let until = pouring.until_ms as f32 / 1000.0;
        self.rush(0, pouring.until_ms + POUR_FADE_MS, |t, _| {
            let (pitch, gain) = sound(t);
            let fading = (t - until).max(0.0) * 1000.0 / POUR_FADE_MS as f32;
            (pitch, gain * pouring.quieter(t) * (1.0 - fading))
        });
    }

    /// The pour's drops, one every `every_ms` or so until the can holds still. `pitch` is their
    /// lowest one and how much higher they get.
    fn pour_drops(&mut self, pouring: Pouring, every_ms: f32, pitch: (f32, f32), gain: f32) {
        let mut noise = Noise(5_151);
        let mut at = 20.0;
        while (at as usize) < pouring.until_ms {
            let loud = gain * (0.4 + 0.6 * noise.share()) * pouring.quieter(at / 1000.0);
            self.drop(at as usize, pitch.0 + pitch.1 * noise.share(), loud);
            at += every_ms * (0.4 + 1.2 * noise.share());
        }
    }

    /// Two jets shoot up and stay up.
    pub fn fountains(&mut self, pouring: Pouring) {
        self.pour_noise(pouring, |t| {
            let up = up(t, 0.4);
            (500.0 + 1900.0 * up, 0.07 + 0.08 * up)
        });
    }

    pub fn bubbles(&mut self, pouring: Pouring) {
        self.pour_drops(pouring, 62.0, (240.0, 520.0), 0.14);
    }

    /// One side, then the other, each for `gush_ms`.
    pub fn gushes(&mut self, pouring: Pouring, gush_ms: usize) {
        self.pour_noise(pouring, |t| {
            let turn = t * 1000.0 / gush_ms as f32;
            let swell = (PI * (turn.fract() / 0.8).min(1.0)).sin().max(0.0);
            let side = if (turn as usize).is_multiple_of(2) {
                1.0
            } else {
                0.72
            };
            ((450.0 + 1500.0 * swell) * side, 0.22 * swell.powf(1.5))
        });
    }

    /// Each of the two arms passes you in turn.
    pub fn swirl(&mut self, pouring: Pouring) {
        self.pour_noise(pouring, |t| {
            let near = 0.5 + 0.5 * (t * 7.2).sin();
            (
                380.0 + 900.0 * near,
                up(t, 0.3) * (0.06 + 0.17 * near * near),
            )
        });
    }

    pub fn rain(&mut self, pouring: Pouring) {
        self.pour_drops(pouring, 15.0, (1500.0, 2200.0), 0.085);
    }

    /// One long soft fall, and then nearly nothing.
    pub fn curtain(&mut self, pouring: Pouring) {
        self.pour_noise(pouring, |t| {
            let down = up(t, 0.62);
            let falls = (PI * down.powf(0.7)).sin().max(0.0);
            (1500.0 - 1150.0 * down, 0.02 * down + 0.22 * falls)
        });
    }

    pub fn threads(&mut self, pouring: Pouring) {
        self.pour_noise(pouring, |t| {
            let flutter = 0.5 + 0.5 * (t * TAU * 17.0).sin();
            (
                3400.0 + 500.0 * flutter,
                up(t, 0.08) * (0.045 + 0.055 * flutter),
            )
        });
    }

    /// A wobbling hum, as of something that weighs nothing.
    pub fn blob(&mut self, pouring: Pouring) {
        let until = pouring.until_ms;
        let mut phase = 0.0_f32;
        let samples: Vec<f32> = (0..(until + POUR_FADE_MS) * RATE / 1000)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let pitch = 150.0 * (1.0 + 0.22 * (t * 6.0).sin());
                phase = (phase + TAU * pitch / RATE as f32) % TAU;
                let fading = (t - until as f32 / 1000.0).max(0.0) * 1000.0;
                let left = 1.0 - (fading / POUR_FADE_MS as f32).min(1.0);
                let tone = phase.sin() + 0.3 * (phase * 2.0).sin();
                tone * 0.045 * up(t, 0.12) * pouring.quieter(t) * left
            })
            .collect();
        self.lay(0, &samples);
    }

    /// The drink thrown out of the can as it bursts open.
    pub fn burst(&mut self, at_ms: usize, length_ms: usize, size: f32) {
        self.rush(at_ms, length_ms, |t, progress| {
            let left = 1.0 - progress;
            (
                3200.0 - 2500.0 * progress,
                0.16 * size * (t / 0.01).min(1.0) * left * left,
            )
        });
    }

    /// The drink rising.
    pub fn rise(&mut self, at_ms: usize, length_ms: usize, size: f32) {
        self.rush(at_ms, length_ms, |_, progress| {
            let swell = (PI * progress).sin();
            (260.0 + 900.0 * progress, 0.12 * size * swell)
        });
    }

    /// The drink gathering into the card.
    pub fn gather(&mut self, at_ms: usize, length_ms: usize) {
        self.rush(at_ms, length_ms, |_, progress| {
            let end = 1.0 - progress.powi(12);
            (
                300.0 + 3200.0 * progress * progress,
                0.10 * progress * progress * end,
            )
        });
    }

    /// A falling sine, the weight under a burst.
    pub fn thud(&mut self, at_ms: usize, gain: f32) {
        let length = 180 * RATE / 1000;
        let mut phase = 0.0_f32;
        let samples: Vec<f32> = (0..length)
            .map(|i| {
                let progress = i as f32 / length as f32;
                phase += TAU * (55.0 - 15.0 * progress) / RATE as f32;
                phase.sin() * gain * (1.0 - progress)
            })
            .collect();
        self.lay(at_ms, &samples);
    }

    /// A can cracking open: the tab's snap, then gas hissing out for as long as it lasts.
    pub fn crack(&mut self, at_ms: usize, hiss_ms: usize, gain: f32) {
        let length = hiss_ms * RATE / 1000;
        let fading = hiss_ms as f32 / 4000.0;
        let mut noise = Noise(77_777);
        let mut low = 0.0_f32;
        let samples: Vec<f32> = (0..length)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let white = noise.next();
                // What's left above a low-pass is the hiss.
                low += (white - low) * 0.35;
                let hiss = (white - low) * (-t / fading).exp() * (t / 0.004).min(1.0);
                let snap = white * (-t / 0.004).exp() * 1.6;
                (hiss + snap) * gain
            })
            .collect();
        self.lay(at_ms, &samples);
    }

    /// The tab's click on its way up.
    pub fn click(&mut self, at_ms: usize, gain: f32) {
        let mut noise = Noise(4_242);
        let samples: Vec<f32> = (0..30 * RATE / 1000)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let knock = (TAU * 1900.0 * t).sin() * (-t / 0.008).exp();
                (knock + noise.next() * (-t / 0.0015).exp() * 0.5) * gain
            })
            .collect();
        self.lay(at_ms, &samples);
    }

    /// Rounds off what is louder than the mix may get. Turning all of it down instead would make
    /// a rarer card quieter from its first moment on, and give it away.
    pub fn finish(mut self, peak: f32) -> Vec<f32> {
        let round_from = peak * 0.6;
        let rest = peak - round_from;
        for sample in &mut self.0 {
            let over = sample.abs() - round_from;
            if over > 0.0 {
                *sample = (round_from + rest * (over / rest).tanh()).copysign(*sample);
            }
        }
        self.0
    }
}
