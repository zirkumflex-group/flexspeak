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
//! and turned up. Someone who really drops further than that stays as quiet as they made
//! themselves until they reconnect, which is the safe way round. The gain follows that level
//! slowly, as a fader would, not as a compressor: shouting stays louder than talking. It holds
//! while they are silent and is capped both ways. It also never turns anyone up so far that
//! their recent peaks would pass [`CEILING`]: a talker whose loudest moments are far above
//! their level is turned up less, rather than leaving the output's limiter to flatten each
//! one. Only the level ever turns anyone down; the ceiling just holds a boost back.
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
};

/// For the sound of a stream: a game, a video, music. It is brought 3 dB under voices, so the
/// people talking stay clear over it. It is turned up less and more slowly than a voice and
/// down twice as fast: a stream that opens on a quiet menu and then turns loud would otherwise
/// play the loud part boosted until the gain caught up.
pub const STREAMS: Tuning = Tuning {
    target: -23.0,
    max_boost: 12.0,
    max_cut: 20.0,
    memory_blocks: 100.0,
    rise: 3.0,
    early_rise: 6.0,
    fall: 24.0,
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
/// How high a boost may lift their recent peaks, in dBFS: under the knee where the output's
/// limiter starts (−1.9 dBFS), with a little room for the next peak to be higher.
const CEILING: f32 = -3.0;
/// How fast a remembered peak is let go, in dB per block of speech: a decibel per second of
/// speech.
const PEAK_RELEASE: f32 = 0.1;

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
    /// K-weighted energy, frames and highest sample of the block being filled.
    energy: f64,
    frames: usize,
    block_peak: f32,
    /// Every block above the floor; the gate hangs from it.
    ungated: Running,
    /// The blocks above the gate: their speech.
    speech: Running,
    /// The highest peak of their recent speech in dBFS: taken at once, let go slowly.
    peak: Option<f32>,
    /// The gain in use, in dB. It moves towards what `speech` asks for.
    gain: f32,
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
            block_peak: 0.0,
            ungated: Running::default(),
            speech: Running::default(),
            peak: None,
            gain: 0.0,
        }
    }

    /// The gain to play this talker at, in dB.
    pub fn gain_db(&self) -> f32 {
        self.gain
    }

    /// The same as a factor for samples.
    pub fn gain(&self) -> f32 {
        10f32.powf(self.gain / 20.0)
    }

    /// Their speech level so far in LKFS, once any was heard.
    #[cfg(test)]
    fn level(&self) -> Option<f32> {
        self.speech.level()
    }

    /// Measures the talker's decoded audio (48 kHz, interleaved stereo, before any volume) and
    /// moves the gain towards what it asks for.
    pub fn hear(&mut self, stereo: &[f32]) {
        for frame in stereo.as_chunks::<2>().0 {
            for (filter, &sample) in self.filters.iter_mut().zip(frame) {
                let sample = if sample.is_finite() { sample } else { 0.0 };
                self.block_peak = self.block_peak.max(sample.abs());
                let weighted = k_weighted(filter, sample);
                self.energy += weighted * weighted;
            }
            self.frames += 1;
            if self.frames == BLOCK_FRAMES {
                // The mean over both channels, so one voice reads the same in mono and stereo.
                let energy = std::mem::take(&mut self.energy) / (2 * BLOCK_FRAMES) as f64;
                let peak = std::mem::take(&mut self.block_peak);
                self.frames = 0;
                self.block(energy, peak);
            }
        }
        self.approach(self.wanted(), stereo.len() / 2);
    }

    /// Lets the gain go back to none, for a talker who is no longer evened out.
    pub fn rest(&mut self, frames: usize) {
        self.approach(0.0, frames);
    }

    fn block(&mut self, energy: f64, peak: f32) {
        let level = loudness(energy);
        if level < FLOOR {
            return;
        }
        let memory = self.tuning.memory_blocks;
        self.ungated.add(energy, memory);
        let mut gate = self.ungated.level().map_or(FLOOR, |ungated| ungated - GATE);
        if self.speech.blocks >= SETTLED_BLOCKS
            && let Some(speech) = self.speech.level()
        {
            gate = gate.max(speech - REACH);
        }
        if level >= gate {
            self.speech.add(energy, memory);
            let peak = 20.0 * peak.max(1e-6).log10();
            let held = self.peak.map_or(peak, |held| held - PEAK_RELEASE);
            self.peak = Some(peak.max(held));
        }
    }

    /// The gain their speech asks for; none until they have spoken. A boost stops where it
    /// would lift their recent peaks past [`CEILING`].
    fn wanted(&self) -> f32 {
        let Tuning {
            target,
            max_boost,
            max_cut,
            ..
        } = self.tuning;
        let Some(level) = self.speech.level() else {
            return 0.0;
        };
        let headroom = self
            .peak
            .map_or(max_boost, |peak| (CEILING - peak).max(0.0));
        (target - level).clamp(-max_cut, max_boost).min(headroom)
    }

    fn approach(&mut self, wanted: f32, frames: usize) {
        let seconds = frames as f32 / 48_000.0;
        let rise = if self.speech.blocks < SETTLED_BLOCKS {
            self.tuning.early_rise
        } else {
            self.tuning.rise
        };
        self.gain = if wanted > self.gain {
            (self.gain + rise * seconds).min(wanted)
        } else {
            (self.gain - self.tuning.fall * seconds).max(wanted)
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

    /// [`talk`] at `level` dBFS RMS with a click at `click` dBFS peak in every syllable, as
    /// plosives and laughs stand out of a voice.
    fn talk_with_clicks(leveler: &mut Leveler, level: f32, click: f32, seconds: f32) {
        let amplitude = 10f32.powf(level / 20.0) * std::f32::consts::SQRT_2 / 3f32.sqrt();
        let click = 10f32.powf(click / 20.0);
        let samples: Vec<f32> = (0..(48_000.0 * seconds) as usize)
            .flat_map(|frame| {
                let time = frame as f32 / 48_000.0;
                let voiced = time % 0.4 < 0.25;
                let voice: f32 = [180.0, 540.0, 1260.0]
                    .iter()
                    .map(|harmonic| (std::f32::consts::TAU * harmonic * time).sin())
                    .sum();
                let sample = if !voiced {
                    0.0
                } else if frame % 19_200 == 2_400 {
                    click
                } else {
                    amplitude * voice
                };
                [sample, sample]
            })
            .collect();
        for piece in samples.chunks(960) {
            leveler.hear(piece);
        }
    }

    #[test]
    fn a_boost_never_lifts_recent_peaks_past_the_ceiling() {
        // A quiet talker whose words carry sharp peaks 25 dB over their level: the level asks
        // for about 16 dB, the peaks leave room for 7.
        let mut leveler = Leveler::default();
        talk_with_clicks(&mut leveler, -36.0, -10.0, 20.0);
        let gain = leveler.gain_db();
        assert!((6.9..7.4).contains(&gain), "{gain}");
        // The same voice without them is turned up all the way to the target.
        let mut smooth = Leveler::default();
        talk(&mut smooth, -36.0, -90.0, 20.0);
        assert!(smooth.gain_db() > 15.0, "{}", smooth.gain_db());
        // Once the peaks stop, the boost comes back at a decibel a second of speech.
        talk(&mut leveler, -36.0, -90.0, 5.0);
        let back = leveler.gain_db() - gain;
        assert!((3.0..=6.0).contains(&back), "{back}");
        talk(&mut leveler, -36.0, -90.0, 30.0);
        assert!((leveler.gain_db() - smooth.gain_db()).abs() < 0.2);
    }

    #[test]
    fn the_ceiling_holds_a_boost_back_but_never_cuts() {
        // A little under the target and already peaking past the ceiling: not turned up, and
        // not turned down either.
        let mut leveler = Leveler::default();
        talk_with_clicks(&mut leveler, -23.0, -1.0, 20.0);
        assert_eq!(leveler.gain_db(), 0.0);
        // Too loud is still brought down by the level, however high the peaks.
        let mut loud = Leveler::default();
        talk_with_clicks(&mut loud, -8.0, -0.5, 20.0);
        let played = loud.level().unwrap() + loud.gain_db();
        assert!((played - VOICES.target).abs() < 0.5, "{played}");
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
    fn a_stream_is_turned_up_less_than_a_voice() {
        let mut leveler = Leveler::new(STREAMS);
        play(&mut leveler, -50.0, 30.0);
        assert_eq!(leveler.gain_db(), STREAMS.max_boost);
        assert!(
            leveler.gain_db() < VOICES.max_boost,
            "a voice could go further"
        );
    }

    #[test]
    fn a_quiet_opening_does_not_leave_a_loud_stream_boosted() {
        // How loud the loud part reads on its own.
        let mut alone = Leveler::new(STREAMS);
        play(&mut alone, -12.0, 20.0);
        let loud = alone.level().unwrap();
        // How far over the target it plays at the gain in use.
        let over = |leveler: &Leveler| loud + leveler.gain_db() - STREAMS.target;

        // Two seconds of a quiet menu are turned up...
        let mut leveler = Leveler::new(STREAMS);
        play(&mut leveler, -45.0, 2.0);
        assert!(leveler.gain_db() > 6.0, "{}", leveler.gain_db());
        assert!(leveler.gain_db() <= STREAMS.max_boost);
        // ...then the game starts, 33 dB louder. Within a second the boost is gone and the
        // cut well on its way.
        play(&mut leveler, -12.0, 1.0);
        assert!(
            over(&leveler) < 6.0,
            "{} dB too loud after a second",
            over(&leveler)
        );
        play(&mut leveler, -12.0, 9.0);
        assert!(
            over(&leveler) < 2.0,
            "{} dB too loud after ten seconds",
            over(&leveler)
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
