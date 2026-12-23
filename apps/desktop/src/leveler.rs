//! Evens out how loud the people you hear are, and the streams you watch: each talker, and
//! each stream, gets a slow gain of its own that brings it to one level, before the volume you
//! set for it.
//!
//! The level is measured as broadcast loudness is (ITU-R BS.1770): K-weighted, in 100 ms
//! blocks, and gated twice, so silence, breaths and a noisy room between words don't count.
//! A block below [`FLOOR`] is ignored, and so is one more than [`GATE`] under the talker's own
//! running level; a quiet talker is therefore measured by their speech, not thrown out for
//! being quiet. Once their speech level is known, nothing more than [`REACH`] under it counts
//! either, so an open microphone's room, heard alone for minutes, is never taken for a voice
//! and turned up. Someone who really drops further than that, as after a loud clip through
//! their microphone, stays as quiet as they made themselves until they reconnect: a cut learned
//! from the loud part is let go after some seconds, but no boost is learned from what may be
//! the room. Only a level that was itself hardly heard is learned again.
//!
//! The gain follows that level slowly, as a fader would, not as a compressor: shouting stays
//! louder than talking. It holds while they are silent and is capped both ways. One cough or
//! laugh hardly moves it: a block counts for at most [`LEAP`] over their level, until they have
//! been that loud for a while. A boost is made for their usual level, so in such a moment it is
//! too much; [`Leveler::limit`] takes as much of it back as keeps the peaks under [`CEILING`],
//! within a millisecond and only for that moment. It never takes more than the boost.
//!
//! A stream's sound is measured the same way, with its own [`Tuning`] ([`STREAMS`]): a quiet
//! scene stays quiet, as a pause in speech does, and the stream's level as a whole is what
//! is evened out.

/// How a leveler follows what it hears: where it brings the level, how far it may go, and how
/// fast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// Where the level is brought to, in LKFS per channel.
    pub target: f32,
    /// The most it is turned up, in dB. Noise rises with it, so not without end.
    pub max_boost: f32,
    /// The most it is turned down, in dB.
    pub max_cut: f32,
    /// Blocks the running levels look back over.
    memory_blocks: f64,
    /// How fast the gain rises once the level is settled, in dB per second of audio.
    rise: f32,
    /// How fast it rises while the level is new.
    early_rise: f32,
    /// How fast it falls. Too loud is corrected sooner than too quiet.
    fall: f32,
    /// How many blocks far over the level it takes to be their new level and not a loud moment.
    loud_blocks: u32,
    /// How many audible blocks too quiet to count it takes, in a row, to let go of a cut.
    unheard_blocks: u32,
    /// How many blocks a level must rest on to hold through that, rather than be learned again.
    firm_blocks: f64,
}

/// For voices. Well-set microphones arrive around −20 LKFS, so they are left nearly as they
/// are; about 8 s of speech is remembered, and the gain rises quickly while a level is new,
/// since people speak in short bursts.
pub const VOICES: Tuning = Tuning {
    target: -20.0,
    max_boost: 20.0,
    max_cut: 20.0,
    memory_blocks: 80.0,
    rise: 6.0,
    early_rise: 12.0,
    fall: 12.0,
    loud_blocks: 30,
    unheard_blocks: 50,
    firm_blocks: SETTLED_BLOCKS,
};

/// For the sound of a stream: a game, a video, music. It is brought 3 dB under voices, so the
/// people talking stay clear over it. It is turned up more slowly than a voice, down twice as
/// fast, and takes something loud for its new level sooner: a stream that opens on a quiet
/// menu and then turns loud would otherwise play too loud until the gain caught up. A quiet
/// scene may well last some seconds and is meant to be quiet, so a cut holds through it.
pub const STREAMS: Tuning = Tuning {
    target: -23.0,
    max_boost: 20.0,
    max_cut: 20.0,
    memory_blocks: 100.0,
    rise: 3.0,
    early_rise: 6.0,
    fall: 24.0,
    loud_blocks: 15,
    unheard_blocks: 600,
    firm_blocks: 100.0,
};

/// Blocks quieter than this are silence, as in BS.1770.
const FLOOR: f32 = -70.0;
/// Blocks this far under the talker's running level are pauses, as in BS.1770.
const GATE: f32 = 10.0;
/// How far under their settled speech level a block may be and still count as speech.
const REACH: f32 = 15.0;
/// 100 ms at 48 kHz: short enough that one word settles a level.
const BLOCK_FRAMES: usize = 4800;
/// Blocks of speech before the level is trusted: until then the gain may rise faster.
const SETTLED_BLOCKS: f64 = 20.0;
/// Blocks of speech over which a level remembered from before gives way to what is heard now.
const HEARD_BLOCKS: f64 = 10.0;
/// Blocks of speech after which another one can be told to be far louder.
const KNOWN_BLOCKS: f64 = 3.0;
/// How far over the level a block counts at most, in dB. A cough can be 30 dB over it, and in
/// full it would weigh as much as a minute of speech.
const LEAP: f32 = 6.0;
/// Blocks louder than this, in LKFS, can be a quiet voice.
const AUDIBLE: f32 = -50.0;
/// How much the level of a voice changes from one block to the next, at least, on average in dB.
/// A fan or a room stays well within 1.
const VOICE_MOVES: f32 = 2.0;
/// How fast a cut that was let go comes back when they are loud again, in dB per second.
const RESTORE: f32 = 60.0;
/// How high a boost may lift their peaks, in dBFS: under the knee where the output's limiter
/// starts (−1.9 dBFS), which is there for several people at once.
const CEILING: f32 = -3.0;
/// The limiter works in steps of a millisecond, and looks this many ahead to ease into a peak.
const STEP_FRAMES: usize = 48;
const LOOK_AHEAD: usize = 3;
/// How much of what the limiter took it gives back in each step: most of it within 0.3 s. Any
/// faster and it would follow the single swings of a low voice, which is distortion.
const RELEASE: f32 = 1.0 / 150.0;

/// A second-order filter section in transposed direct form II.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Section {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Section {
    const fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self { b, a, z: [0.0; 2] }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// BS.1770's K-weighting for 48 kHz, with the standard's coefficients: a shelf that lifts
/// what the ear hears best, then a high-pass that takes rumble out of the measurement.
pub(crate) const K_WEIGHTING: [Section; 2] = [
    Section::new(
        [1.53512485958697, -2.69169618940638, 1.19839281085285],
        [-1.69065929318241, 0.73248077421585],
    ),
    Section::new([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
];

/// One sample through both stages of a [`K_WEIGHTING`] filter.
pub(crate) fn k_weighted(filter: &mut [Section; 2], sample: f32) -> f64 {
    let shelved = filter[0].run(f64::from(sample));
    filter[1].run(shelved)
}

/// A mean of block energies that forgets: plain at first, so the first blocks count in full,
/// then weighted towards the last `memory` blocks.
#[derive(Debug, Clone, Copy, Default)]
struct Running {
    energy: f64,
    blocks: f64,
}

impl Running {
    fn add(&mut self, energy: f64, memory: f64) {
        self.blocks = (self.blocks + 1.0).min(memory);
        self.energy += (energy - self.energy) / self.blocks;
    }

    fn level(&self) -> Option<f32> {
        (self.blocks > 0.0).then(|| loudness(self.energy))
    }
}

/// Mean square to LKFS for one channel, with BS.1770's offset.
fn loudness(energy: f64) -> f32 {
    (-0.691 + 10.0 * energy.max(1e-12).log10()) as f32
}

/// One talker's, or one stream's, level and the gain that evens it out.
#[derive(Debug, Clone)]
pub struct Leveler {
    tuning: Tuning,
    filters: [[Section; 2]; 2],
    /// K-weighted energy and frames of the block being filled.
    energy: f64,
    frames: usize,
    /// Every block above the floor; the gate hangs from it.
    ungated: Running,
    /// The blocks above the gate: their speech.
    speech: Running,
    /// Their level when they were last heard, before this leveler. It gives way to `speech`
    /// while that settles.
    remembered: Option<f32>,
    /// How many more blocks were [`LEAP`] over their level lately than under it.
    loud: u32,
    /// That level, from before the first of them.
    usual: f32,
    unheard: Unheard,
    /// The gain in use, in dB. It moves towards what the level asks for.
    gain: f32,
    /// What the limiter multiplied the last frame by.
    held: f32,
}

/// Blocks too far under the level to count, since the last one that did.
#[derive(Debug, Clone, Copy, Default)]
struct Unheard {
    /// How many were audible.
    audible: u32,
    /// The level of the last one, and how far it moved in all.
    level: Option<f32>,
    moved: f32,
    /// They were a voice, so a cut no longer fits.
    voice: bool,
    /// They are over, and the cut is on its way back.
    over: bool,
}

/// A leveler for a voice.
impl Default for Leveler {
    fn default() -> Self {
        Self::new(VOICES)
    }
}

impl Leveler {
    pub fn new(tuning: Tuning) -> Self {
        Self {
            tuning,
            filters: [K_WEIGHTING; 2],
            energy: 0.0,
            frames: 0,
            ungated: Running::default(),
            speech: Running::default(),
            remembered: None,
            loud: 0,
            usual: 0.0,
            unheard: Unheard::default(),
            gain: 0.0,
            held: 1.0,
        }
    }

    /// A leveler for a voice whose level is known from before: it starts at the gain for it.
    pub fn remembering(level: f32) -> Self {
        let mut leveler = Self {
            remembered: level.is_finite().then_some(level),
            ..Self::default()
        };
        leveler.gain = leveler.wanted();
        leveler
    }

    /// The gain to play this talker at, in dB.
    pub fn gain_db(&self) -> f32 {
        self.gain
    }

    /// The same as a factor for samples.
    pub fn gain(&self) -> f32 {
        10f32.powf(self.gain / 20.0)
    }

    /// Their speech level in LKFS, once enough was heard to go by it another time.
    pub fn settled(&self) -> Option<f32> {
        self.speech
            .level()
            .filter(|_| self.speech.blocks >= SETTLED_BLOCKS)
    }

    /// Their speech level in LKFS as far as it is known.
    fn level(&self) -> Option<f32> {
        let heard = (self.speech.blocks / HEARD_BLOCKS) as f32;
        match (self.speech.level(), self.remembered) {
            (Some(speech), Some(before)) => Some(before + (speech - before) * heard),
            (speech, before) => speech.or(before),
        }
    }

    /// Measures the talker's decoded audio (48 kHz, interleaved stereo, before any volume) and
    /// moves the gain towards what it asks for.
    pub fn hear(&mut self, stereo: &[f32]) {
        for frame in stereo.as_chunks::<2>().0 {
            for (filter, &sample) in self.filters.iter_mut().zip(frame) {
                let sample = if sample.is_finite() { sample } else { 0.0 };
                let weighted = k_weighted(filter, sample);
                self.energy += weighted * weighted;
            }
            self.frames += 1;
            if self.frames == BLOCK_FRAMES {
                // The mean over both channels, so one voice reads the same in mono and stereo.
                let energy = std::mem::take(&mut self.energy) / (2 * BLOCK_FRAMES) as f64;
                self.frames = 0;
                self.block(energy);
            }
        }
        self.approach(self.wanted(), stereo.len() / 2);
    }

    /// Lets the gain go back to none, for a talker who is no longer evened out.
    pub fn rest(&mut self, frames: usize) {
        self.approach(0.0, frames);
    }

    /// Takes back as much of a boost by `gain`, which these samples are about to be played at,
    /// as keeps their peaks under [`CEILING`]. For moments far louder than the level the gain is
    /// for; the gain itself doesn't move for them.
    pub fn limit(&mut self, stereo: &mut [f32], gain: f32) {
        if gain <= 1.0 {
            self.held = 1.0;
            return;
        }
        let peak = |frames: &[[f32; 2]]| {
            let samples = frames.as_flattened().iter();
            samples.fold(0.0f32, |peak, sample| peak.max(sample.abs()))
        };
        let ceiling = 10f32.powf(CEILING / 20.0) / gain;
        let frames = stereo.as_chunks_mut::<2>().0;
        if self.held == 1.0 && peak(frames) <= ceiling {
            return;
        }
        for start in (0..frames.len()).step_by(STEP_FRAMES) {
            let given_back = self.held + (1.0 - self.held) * RELEASE;
            let mut next = if given_back > 0.999 { 1.0 } else { given_back };
            // A peak in this step or the next must be met by the end of this one, a later one in
            // equal parts from here to there.
            for (ahead, step) in frames[start..]
                .chunks(STEP_FRAMES)
                .take(1 + LOOK_AHEAD)
                .enumerate()
            {
                let needed = (ceiling / peak(step)).max(1.0 / gain);
                if needed < self.held {
                    let part = (needed - self.held) / ahead.max(1) as f32;
                    next = next.min(self.held + part);
                } else {
                    next = next.min(needed);
                }
            }
            let end = frames.len().min(start + STEP_FRAMES);
            let slope = (next - self.held) / (end - start) as f32;
            for (frame, at) in frames[start..end].iter_mut().zip(1u8..) {
                let factor = self.held + slope * f32::from(at);
                *frame = frame.map(|sample| sample * factor);
            }
            self.held = next;
        }
    }

    fn block(&mut self, energy: f64) {
        let level = loudness(energy);
        if level < FLOOR {
            self.unheard(level);
            return;
        }
        let known = self.level().unwrap_or(level);
        let energy = self.capped(energy, level, known);
        let memory = self.tuning.memory_blocks;
        self.ungated.add(energy, memory);
        let mut gate = self.ungated.level().map_or(FLOOR, |ungated| ungated - GATE);
        if let Some(speech) = self.settled() {
            gate = gate.max(speech - REACH);
        }
        let counts = level >= gate;
        if counts {
            self.speech.add(energy, memory);
            if self.speech.blocks >= HEARD_BLOCKS {
                self.remembered = None;
            }
        }
        if counts && level >= known - GATE {
            self.unheard = Unheard {
                over: self.unheard.voice || self.unheard.over,
                ..Unheard::default()
            };
        } else {
            self.unheard(level);
        }
    }

    /// The energy a block counts with, for the level `known` so far.
    fn capped(&mut self, energy: f64, level: f32, known: f32) -> f64 {
        // With a level from before, that goes for the first blocks as well.
        if self.speech.blocks < KNOWN_BLOCKS && self.remembered.is_none() {
            return energy;
        }
        if self.loud == 0 {
            self.usual = known;
        }
        if level > self.usual + LEAP {
            self.loud += 1;
        } else if (self.usual - GATE..self.usual).contains(&level) {
            self.loud = self.loud.saturating_sub(1);
        }
        if self.loud >= self.tuning.loud_blocks {
            // It is how loud they are now, to be learned as at the start.
            self.loud = 0;
            self.speech.blocks = KNOWN_BLOCKS;
            return energy;
        }
        energy * 10f64.powf(f64::from((known + LEAP - level).min(0.0)) / 10.0)
    }

    /// A block too quiet to count. While they are cut and it goes on like this, and it moves as
    /// a voice does, the cut was for something else.
    fn unheard(&mut self, level: f32) {
        let unheard = &mut self.unheard;
        let level = level.max(AUDIBLE);
        let last = unheard.level.replace(level).unwrap_or(level);
        unheard.moved += (level - last).abs();
        if level > AUDIBLE {
            unheard.audible += 1;
        }
        if unheard.audible >= self.tuning.unheard_blocks {
            unheard.voice |= unheard.moved >= VOICE_MOVES * unheard.audible as f32;
            (unheard.audible, unheard.moved) = (0, 0.0);
        }
        if unheard.voice && self.speech.blocks < self.tuning.firm_blocks {
            // What they are judged by was hardly heard, such as a bump on the microphone before
            // their first word. A level this new may as well be learned from the start. After a
            // sentence or two it is theirs, and what comes now is their television.
            self.speech = Running::default();
            self.ungated = Running::default();
            self.remembered = None;
            self.unheard = Unheard::default();
        }
    }

    /// The gain their speech asks for; none until they have spoken.
    fn wanted(&self) -> f32 {
        let Tuning {
            target,
            max_boost,
            max_cut,
            ..
        } = self.tuning;
        let most_cut = if self.unheard.voice { 0.0 } else { max_cut };
        self.level()
            .map_or(0.0, |level| (target - level).clamp(-most_cut, max_boost))
    }

    fn approach(&mut self, wanted: f32, frames: usize) {
        let seconds = frames as f32 / 48_000.0;
        let rise = if self.speech.blocks < SETTLED_BLOCKS {
            self.tuning.early_rise
        } else {
            self.tuning.rise
        };
        self.unheard.over &= self.gain > wanted;
        let fall = if self.unheard.over {
            RESTORE
        } else {
            self.tuning.fall
        };
        self.gain = if wanted > self.gain {
            (self.gain + rise * seconds).min(wanted)
        } else {
            (self.gain - fall * seconds).max(wanted)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sine in both channels at `amplitude`, `seconds` long.
    fn tone(frequency: f32, amplitude: f32, seconds: f32) -> Vec<f32> {
        (0..(48_000.0 * seconds) as usize)
            .flat_map(|frame| {
                let sample =
                    amplitude * (std::f32::consts::TAU * frequency * frame as f32 / 48_000.0).sin();
                [sample, sample]
            })
            .collect()
    }

    /// Speech-like: syllables of a few voice harmonics at `level` dBFS RMS, with gaps of
    /// `noise` dBFS between them, fed in 10 ms pieces as the mixer does.
    fn talk(leveler: &mut Leveler, level: f32, noise: f32, seconds: f32) {
        let amplitude = 10f32.powf(level / 20.0) * std::f32::consts::SQRT_2 / 3f32.sqrt();
        let noise = 10f32.powf(noise / 20.0);
        let mut seed = 0x2545_f491u32;
        let samples: Vec<f32> = (0..(48_000.0 * seconds) as usize)
            .flat_map(|frame| {
                let time = frame as f32 / 48_000.0;
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let hiss = noise * 1.7 * (seed as f32 / u32::MAX as f32 * 2.0 - 1.0);
                // 250 ms of voice, 150 ms of pause.
                let voiced = time % 0.4 < 0.25;
                let voice: f32 = [180.0, 540.0, 1260.0]
                    .iter()
                    .map(|harmonic| (std::f32::consts::TAU * harmonic * time).sin())
                    .sum();
                let sample = if voiced { amplitude * voice } else { 0.0 } + hiss;
                [sample, sample]
            })
            .collect();
        for piece in samples.chunks(960) {
            leveler.hear(piece);
        }
    }

    #[test]
    fn k_weighting_reads_a_full_scale_997_hz_sine_as_the_standard_says() {
        let mut leveler = Leveler::default();
        leveler.hear(&tone(997.0, 1.0, 2.0));
        let level = leveler.level().unwrap();
        assert!((level - -3.01).abs() < 0.05, "{level}");
    }

    #[test]
    fn a_quiet_and_a_loud_talker_end_up_at_the_same_level() {
        for arrives in [-38.0, -30.0, -18.0, -8.0] {
            let mut leveler = Leveler::default();
            talk(&mut leveler, arrives, -90.0, 20.0);
            let played = leveler.level().unwrap() + leveler.gain_db();
            assert!(
                (played - VOICES.target).abs() < 0.5,
                "{arrives} dB plays at {played} LKFS"
            );
        }
    }

    #[test]
    fn noise_between_words_is_not_taken_for_their_voice() {
        let mut clean = Leveler::default();
        talk(&mut clean, -35.0, -90.0, 20.0);
        let mut noisy = Leveler::default();
        talk(&mut noisy, -35.0, -60.0, 20.0);
        assert!(
            (clean.gain_db() - noisy.gain_db()).abs() < 1.0,
            "{} against {}",
            clean.gain_db(),
            noisy.gain_db()
        );
    }

    #[test]
    fn the_gain_is_capped_both_ways() {
        let mut faint = Leveler::default();
        talk(&mut faint, -62.0, -90.0, 20.0);
        assert_eq!(faint.gain_db(), VOICES.max_boost);
        // Louder than anything a sample can hold: only the cap stops the cut.
        let mut screaming = Leveler {
            speech: Running {
                energy: 1e3,
                blocks: VOICES.memory_blocks,
            },
            ..Leveler::default()
        };
        screaming.approach(screaming.wanted(), 48_000 * 10);
        assert_eq!(screaming.gain_db(), -VOICES.max_cut);
    }

    #[test]
    fn silence_and_room_noise_leave_the_gain_where_it_was() {
        let mut leveler = Leveler::default();
        talk(&mut leveler, -30.0, -90.0, 20.0);
        let settled = leveler.gain_db();
        assert!(settled > 5.0 && settled < 15.0, "room to rise: {settled}");
        for _ in 0..3000 {
            leveler.hear(&[0.0; 960]);
        }
        assert_eq!(leveler.gain_db(), settled, "digital silence");
        // Three minutes of the room alone on an open microphone, 30 dB under their voice.
        talk(&mut leveler, -200.0, -60.0, 180.0);
        assert!(
            (leveler.gain_db() - settled).abs() < 0.5,
            "{} after {settled}",
            leveler.gain_db()
        );
    }

    #[test]
    fn someone_who_turns_their_microphone_down_is_followed() {
        let mut leveler = Leveler::default();
        talk(&mut leveler, -20.0, -90.0, 20.0);
        let before = leveler.gain_db();
        // Turning up is the slow direction: energies are averaged, and the louder past weighs
        // more than the quieter present.
        talk(&mut leveler, -32.0, -90.0, 80.0);
        assert!(
            (leveler.gain_db() - before - 12.0).abs() < 1.0,
            "{} after {before}",
            leveler.gain_db()
        );
    }

    #[test]
    fn the_gain_moves_slowly_and_starts_at_none() {
        let mut leveler = Leveler::default();
        assert_eq!(leveler.gain_db(), 0.0);
        assert_eq!(leveler.gain(), 1.0);
        // Half a second into a quiet talker's first words, less than 6 dB has been added.
        talk(&mut leveler, -40.0, -90.0, 0.5);
        assert!(leveler.gain_db() > 2.0 && leveler.gain_db() <= 6.0);
        // Two seconds of speech later they are nearly there.
        talk(&mut leveler, -40.0, -90.0, 2.5);
        assert!(leveler.gain_db() > 17.0, "{}", leveler.gain_db());

        // Settled, someone raising their voice by 10 dB is followed over seconds, not at once.
        talk(&mut leveler, -40.0, -90.0, 20.0);
        let settled = leveler.gain_db();
        talk(&mut leveler, -30.0, -90.0, 1.0);
        assert!(
            settled - leveler.gain_db() < 4.0,
            "fell {} dB in a second",
            settled - leveler.gain_db()
        );
    }

    #[test]
    fn a_talker_no_longer_evened_out_goes_back_to_their_own_level() {
        let mut leveler = Leveler::default();
        talk(&mut leveler, -40.0, -90.0, 20.0);
        leveler.rest(4800);
        assert!(leveler.gain_db() > 15.0, "no jump");
        leveler.rest(48_000 * 2);
        assert_eq!(leveler.gain_db(), 0.0);
    }

    /// Settles on a voice at `level`, then lets something 1.5 s long and `over` dB louder into it.
    /// Returns the gain before, the lowest after and the one ten seconds later.
    fn interrupted(level: f32, over: f32, seconds: f32) -> (f32, f32, f32) {
        let mut leveler = Leveler::default();
        talk(&mut leveler, level, -90.0, 20.0);
        let before = leveler.gain_db();
        talk(&mut leveler, level + over, -90.0, seconds);
        let mut lowest = leveler.gain_db();
        for _ in 0..20 {
            talk(&mut leveler, level, -90.0, 0.5);
            lowest = lowest.min(leveler.gain_db());
        }
        (before, lowest, leveler.gain_db())
    }

    #[test]
    fn a_cough_or_a_laugh_leaves_the_gain_nearly_where_it_was() {
        for (over, seconds, most) in [(26.0, 0.4, 1.5), (12.0, 1.6, 3.0), (18.0, 1.6, 3.0)] {
            let (before, lowest, after) = interrupted(-36.0, over, seconds);
            assert!(before > 15.0, "{before}");
            assert!(
                before - lowest < most,
                "{over} dB over for {seconds} s: {before} fell to {lowest}"
            );
            assert!(before - after < most, "{before} was {after} ten seconds on");
        }
    }

    #[test]
    fn someone_who_is_louder_for_good_is_followed_within_seconds() {
        for louder in [9.0, 12.0, 18.0, 26.0] {
            let mut leveler = Leveler::default();
            talk(&mut leveler, -36.0, -90.0, 20.0);
            let before = leveler.gain_db();
            talk(&mut leveler, -36.0 + louder, -90.0, 8.0);
            let fell = before - leveler.gain_db();
            assert!(fell > louder - 3.0, "{louder} dB louder, {fell} dB down");
        }
    }

    /// `amplitude` times a voice's harmonics, limited in 10 ms pieces at `gain`, and that gain
    /// on what the limiter left.
    fn limited(leveler: &mut Leveler, amplitude: f32, gain: f32, seconds: f32) -> Vec<f32> {
        let mut samples: Vec<f32> = tone(180.0, amplitude, seconds)
            .into_iter()
            .zip(tone(1260.0, amplitude / 3.0, seconds))
            .map(|(low, high)| low + high)
            .collect();
        for piece in samples.chunks_mut(960) {
            leveler.limit(piece, gain);
        }
        samples.iter().map(|sample| sample * gain).collect()
    }

    fn peak(samples: &[f32]) -> f32 {
        20.0 * samples
            .iter()
            .fold(0f32, |peak, sample| peak.max(sample.abs()))
            .log10()
    }

    #[test]
    fn a_boosted_shout_stays_under_the_ceiling() {
        let (mut leveler, gain) = (Leveler::default(), 10f32.powf(16.0 / 20.0));
        // Their usual voice isn't touched.
        let quiet = limited(&mut leveler, 0.02, gain, 1.0);
        assert!((peak(&quiet) - peak(&[0.02 * gain * 1.22])).abs() < 0.5);
        assert_eq!(leveler.held, 1.0);
        // Then 28 dB more, which 16 dB of boost would bring 10 dB over full scale. Only what
        // comes with no warning, in the first millisecond of a piece, may be over.
        let loud = limited(&mut leveler, 0.5, gain, 1.0);
        assert!(peak(&loud) < 4.0, "{}", peak(&loud));
        let rest = peak(&loud[2 * STEP_FRAMES..]);
        assert!((CEILING - 1.0..=CEILING + 0.3).contains(&rest), "{rest}");
        // Back at their usual voice the boost returns within half a second.
        limited(&mut leveler, 0.02, gain, 0.5);
        assert!(leveler.held > 0.95, "{}", leveler.held);
        limited(&mut leveler, 0.02, gain, 1.0);
        assert_eq!(leveler.held, 1.0);
    }

    #[test]
    fn the_limiter_only_takes_back_what_was_added() {
        // Full scale as it came, at a boost of 6 dB: played as it came.
        let mut leveler = Leveler::default();
        let loud = limited(&mut leveler, 0.8, 2.0, 1.0);
        let came = limited(&mut Leveler::default(), 0.8, 1.0, 1.0);
        for (loud, came) in loud.iter().zip(&came).skip(2 * STEP_FRAMES) {
            assert!((loud - came).abs() < 0.01, "{loud} against {came}");
        }
        // With no boost there is nothing to take back, however loud.
        for gain in [1.0, 0.3] {
            let mut leveler = Leveler::default();
            let mut samples = [2.0; 960];
            leveler.limit(&mut samples, gain);
            assert_eq!(samples, [2.0; 960]);
        }
    }

    #[test]
    fn the_limiter_moves_without_steps() {
        // A constant input shows the factor itself: down over the milliseconds before the loud
        // part when they are in the same piece, up again far more slowly.
        let mut leveler = Leveler::default();
        let mut samples = vec![0.1f32; 960];
        samples[600..].fill(0.8);
        let quiet = samples.clone();
        leveler.limit(&mut samples, 4.0);
        let factors: Vec<f32> = samples.iter().zip(&quiet).map(|(a, b)| a / b).collect();
        assert_eq!(factors[0], 1.0);
        assert!(factors[599] < 0.4, "eased into it: {}", factors[599]);
        for pair in factors.as_chunks::<2>().0.windows(2) {
            assert!((pair[1][0] - pair[0][0]).abs() < 0.02, "{pair:?}");
        }
        // Odd input doesn't get stuck in it.
        leveler.limit(&mut [f32::INFINITY, f32::NAN, 0.1, 0.1], 4.0);
        assert!(leveler.held.is_finite() && leveler.held >= 0.25);
        leveler.limit(&mut [], 4.0);
        leveler.limit(&mut [0.1; 7], 4.0);
    }

    #[test]
    fn a_cut_learned_from_something_loud_is_let_go_for_a_voice_but_not_for_a_room() {
        // Twenty seconds of a loud clip, then their own voice 22 dB under it: too quiet to count.
        let mut leveler = Leveler::default();
        talk(&mut leveler, -8.0, -90.0, 20.0);
        let cut = leveler.gain_db();
        assert!(cut < -10.0, "{cut}");
        talk(&mut leveler, -30.0, -90.0, 4.0);
        assert!((leveler.gain_db() - cut).abs() < 1.0, "not at the first");
        talk(&mut leveler, -30.0, -90.0, 12.0);
        assert_eq!(leveler.gain_db(), 0.0, "played as it comes, not boosted");
        // The clip again: the cut is back within a few tenths.
        talk(&mut leveler, -8.0, -90.0, 0.4);
        assert!(leveler.gain_db() < cut + 1.0, "{}", leveler.gain_db());

        // A minute of a noisy room between their words, as loud as a quiet voice, is no voice.
        let mut leveler = Leveler::default();
        talk(&mut leveler, -8.0, -90.0, 10.0);
        let cut = leveler.gain_db();
        talk(&mut leveler, -200.0, -40.0, 60.0);
        assert!(
            (leveler.gain_db() - cut).abs() < 0.5,
            "{}",
            leveler.gain_db()
        );
    }

    #[test]
    fn a_bump_before_their_first_word_does_not_keep_them_quiet() {
        let mut leveler = Leveler::default();
        talk(&mut leveler, -10.0, -90.0, 0.3);
        talk(&mut leveler, -36.0, -90.0, 25.0);
        let mut alone = Leveler::default();
        talk(&mut alone, -36.0, -90.0, 20.0);
        let short = alone.gain_db() - leveler.gain_db();
        assert!(short.abs() < 1.0, "{short} dB short");
    }

    #[test]
    fn a_bump_before_their_first_word_does_not_outweigh_what_is_remembered() {
        let mut leveler = Leveler::remembering(-36.0);
        let before = leveler.gain_db();
        talk(&mut leveler, -10.0, -90.0, 0.3);
        for second in 0..15 {
            talk(&mut leveler, -36.0, -90.0, 1.0);
            let off = leveler.gain_db() - before;
            assert!(off.abs() < 3.0, "{off} dB off after {second} s");
        }
    }

    #[test]
    fn a_television_heard_after_a_few_words_is_not_turned_up() {
        let mut leveler = Leveler::default();
        talk(&mut leveler, -20.0, -90.0, 4.0);
        let settled = leveler.gain_db();
        // Louder than any room, and it moves as a voice does. Their next word would blare.
        talk(&mut leveler, -40.0, -90.0, 30.0);
        assert!(
            (leveler.gain_db() - settled).abs() < 1.0,
            "{} after {settled}",
            leveler.gain_db()
        );
    }

    #[test]
    fn a_remembered_level_starts_them_at_their_gain_and_soon_gives_way() {
        let leveler = Leveler::remembering(-34.0);
        assert_eq!(leveler.gain_db(), VOICES.target + 34.0);
        assert_eq!(leveler.settled(), None, "not heard yet this time");
        // They sound as they did: nothing moves.
        let mut same = Leveler::default();
        talk(&mut same, -36.0, -90.0, 20.0);
        let level = same.settled().unwrap();
        let mut leveler = Leveler::remembering(level);
        let before = leveler.gain_db();
        talk(&mut leveler, -36.0, -90.0, 1.0);
        assert!((leveler.gain_db() - before).abs() < 0.5);
        // They have another microphone, 14 dB louder: right after two seconds of speech.
        let mut leveler = Leveler::remembering(level);
        talk(&mut leveler, -22.0, -90.0, 3.0);
        let off = leveler.gain_db() - (before - 14.0);
        assert!(off.abs() < 1.5, "{off} dB off");

        assert_eq!(Leveler::remembering(f32::NAN).gain_db(), 0.0);
        assert_eq!(Leveler::remembering(-200.0).gain_db(), VOICES.max_boost);
    }

    #[test]
    fn odd_input_does_no_harm() {
        let mut leveler = Leveler::default();
        leveler.hear(&[f32::NAN, f32::INFINITY, 0.5]);
        leveler.hear(&[]);
        assert_eq!(leveler.gain_db(), 0.0);
        assert!(leveler.gain().is_finite());
    }

    /// A stream's sound rather than speech: four tones swelling and fading by about 2 dB a
    /// second, with no pauses, at `level` dBFS RMS, fed in 10 ms pieces as the mixer does.
    fn play(leveler: &mut Leveler, level: f32, seconds: f32) {
        let amplitude = 10f32.powf(level / 20.0) / std::f32::consts::SQRT_2;
        let samples: Vec<f32> = (0..(48_000.0 * seconds) as usize)
            .flat_map(|frame| {
                let time = frame as f32 / 48_000.0;
                let swell = 1.0 + 0.25 * (std::f32::consts::TAU * time).sin();
                let chord: f32 = [110.0, 440.0, 1320.0, 3300.0]
                    .iter()
                    .map(|tone| (std::f32::consts::TAU * tone * time).sin())
                    .sum();
                let sample = amplitude * swell * chord;
                [sample, sample]
            })
            .collect();
        for piece in samples.chunks(960) {
            leveler.hear(piece);
        }
    }

    #[test]
    fn streams_settle_a_little_under_voices() {
        assert_eq!(STREAMS.target, VOICES.target - 3.0);
        for arrives in [-34.0, -23.0, -12.0] {
            let mut leveler = Leveler::new(STREAMS);
            play(&mut leveler, arrives, 30.0);
            let played = leveler.level().unwrap() + leveler.gain_db();
            assert!(
                (played - STREAMS.target).abs() < 0.5,
                "{arrives} dB plays at {played} LKFS"
            );
        }
    }

    #[test]
    fn a_very_quiet_stream_reaches_the_target_and_the_boost_ends_there() {
        let mut leveler = Leveler::new(STREAMS);
        play(&mut leveler, -42.0, 30.0);
        let played = leveler.level().unwrap() + leveler.gain_db();
        assert!((played - STREAMS.target).abs() < 0.5, "{played}");
        let mut faint = Leveler::new(STREAMS);
        play(&mut faint, -58.0, 30.0);
        assert_eq!(faint.gain_db(), STREAMS.max_boost);
    }

    #[test]
    fn a_quiet_opening_does_not_leave_a_loud_stream_boosted() {
        // How loud the loud part reads on its own.
        let mut alone = Leveler::new(STREAMS);
        play(&mut alone, -12.0, 20.0);
        let loud = alone.level().unwrap();
        // How far over the target it plays at the gain in use, of which the limiter takes back
        // whatever is a boost: it is too loud for that.
        let over = |leveler: &Leveler| loud + leveler.gain_db().min(0.0) - STREAMS.target;

        // Two seconds of a quiet menu are turned up...
        let mut leveler = Leveler::new(STREAMS);
        play(&mut leveler, -45.0, 2.0);
        let boost = leveler.gain();
        assert!(leveler.gain_db() > 6.0, "{}", leveler.gain_db());
        // ...then the game starts, 33 dB louder. The boost is gone at once...
        let mut start = tone(440.0, 0.9, 0.1);
        for piece in start.chunks_mut(960) {
            leveler.limit(piece, boost);
        }
        let played = peak(&start[2 * STEP_FRAMES..]) + leveler.gain_db();
        assert!(played < 0.0, "{played} dBFS");
        // ...and the cut follows once it is clear that this is no single bang.
        play(&mut leveler, -12.0, 2.5);
        assert!(
            over(&leveler) < 3.0,
            "{} dB too loud after 2.5 seconds",
            over(&leveler)
        );
        play(&mut leveler, -12.0, 7.5);
        assert!(
            over(&leveler) < 2.0,
            "{} dB too loud after ten seconds",
            over(&leveler)
        );
    }

    #[test]
    fn a_bang_does_not_leave_a_stream_quiet() {
        let mut leveler = Leveler::new(STREAMS);
        play(&mut leveler, -34.0, 20.0);
        let settled = leveler.gain_db();
        play(&mut leveler, -12.0, 1.0);
        play(&mut leveler, -34.0, 1.0);
        assert!(
            settled - leveler.gain_db() < 3.0,
            "{} after {settled}",
            leveler.gain_db()
        );
    }

    #[test]
    fn a_quiet_scene_in_a_stream_stays_quiet() {
        let mut leveler = Leveler::new(STREAMS);
        play(&mut leveler, -14.0, 20.0);
        let settled = leveler.gain_db();
        // Twenty seconds of a scene 20 dB quieter, as a film's or a game's quiet part, is not
        // turned up to the level of the rest.
        play(&mut leveler, -34.0, 20.0);
        assert!(
            (leveler.gain_db() - settled).abs() < 1.0,
            "{} after {settled}",
            leveler.gain_db()
        );
    }
}
