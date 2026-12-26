use crate::audio::{FRAME, Spoken};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fmt,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Continuous,
    PushToTalk,
    VoiceActivation,
}
impl Mode {
    pub const ALL: [Self; 3] = [Self::Continuous, Self::PushToTalk, Self::VoiceActivation];
}
impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Continuous => "Continuous",
            Self::PushToTalk => "Push to talk",
            Self::VoiceActivation => "Voice activation",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub mode: Mode,
    pub ptt_release_ms: u16,
    pub voice_threshold_db: i16,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Continuous,
            ptt_release_ms: 150,
            voice_threshold_db: -40,
        }
    }
}
impl Settings {
    /// What someone new starts with: nothing goes out until they speak. Not the default, which
    /// is what a file leaves out.
    pub fn first_run() -> Self {
        Self {
            mode: if crate::audio_processing::AVAILABLE {
                Mode::VoiceActivation
            } else {
                Mode::Continuous
            },
            ..Self::default()
        }
    }

    pub fn validate(self) -> Result<()> {
        ensure!(
            self.ptt_release_ms <= 500,
            "Push-to-talk release delay must be 0–500 ms"
        );
        ensure!(
            (-60..=0).contains(&self.voice_threshold_db),
            "Voice threshold must be -60–0 dBFS"
        );
        Ok(())
    }
}

#[derive(Default)]
pub struct PttGate {
    held: bool,
    release_until: Option<Instant>,
}

#[derive(Default)]
pub struct PacketBoundary {
    active: bool,
    pending_end: bool,
}
impl PacketBoundary {
    pub fn begin(&mut self, spoken: &mut Vec<Spoken>) {
        self.flush(spoken);
        self.active = true;
    }
    pub fn end(&mut self) {
        self.pending_end |= std::mem::replace(&mut self.active, false);
    }
    pub fn flush(&mut self, spoken: &mut Vec<Spoken>) {
        if std::mem::take(&mut self.pending_end) {
            spoken.push(Spoken::End);
        }
    }
}
impl PttGate {
    pub fn allows(
        &mut self,
        permitted: bool,
        held: bool,
        now: Instant,
        settings: Settings,
    ) -> bool {
        if !permitted {
            *self = Self::default();
            return false;
        }
        if settings.mode != Mode::PushToTalk {
            return true;
        }
        if held {
            self.release_until = None;
        } else if self.held {
            self.release_until =
                Some(now + Duration::from_millis(u64::from(settings.ptt_release_ms)));
        }
        self.held = held;
        held || self.release_until.is_some_and(|until| now < until)
    }
}

/// The average level of a frame, in dBFS; silence and anything unreadable is far below any.
pub fn level(frame: &[f32; FRAME]) -> f64 {
    let power = frame.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / FRAME as f64;
    if power.is_finite() {
        10.0 * power.max(1e-20).log10()
    } else {
        -200.0
    }
}

pub struct VoiceGate {
    settings: Settings,
    pre_roll: VecDeque<[f32; FRAME]>,
    ready: VecDeque<[f32; FRAME]>,
    /// Frames still to send after the last one with speech in it.
    hangover: usize,
    /// How many frames in a row WebRTC's detector has taken for speech.
    steady: usize,
    active: bool,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    vad: Option<crate::native_audio::Vad>,
}
impl VoiceGate {
    /// How likely speech must be, by RNNoise's account, to open the gate, and to hold it open.
    /// A word's soft middle and end fall well below what starts one.
    const OPENS: f32 = 0.8;
    const HOLDS: f32 = 0.4;
    /// RNNoise doubts a whisper, and WebRTC's detector takes a key press for speech, but only
    /// for a moment. This many frames in a row are a voice, whatever RNNoise says.
    const STEADY: usize = 5;
    /// How far under the threshold an open gate still counts as speaking, in dB.
    const HOLD_BELOW: f64 = 6.0;
    /// 400 ms: with 200, every fifth pause turned out to be one inside a sentence, and the talk
    /// light flickered through it.
    const HANGOVER: usize = 20;
    /// Frames kept from before the opening one. RNNoise recognises a word up to 40 ms later
    /// than WebRTC's detector, when it starts on a soft consonant.
    const PRE_ROLL: usize = 3;
    const PRE_ROLL_LIKELY: usize = 5;
    /// A frame before the opening one is silence, and not a soft consonant, this far under it.
    const SILENCE_BELOW: f64 = 40.0;

    pub fn new(settings: Settings) -> Result<Self> {
        settings.validate()?;
        ensure!(
            settings.mode != Mode::VoiceActivation || crate::audio_processing::AVAILABLE,
            crate::audio::Advice(
                "Speech detection is available on Mac and Windows. Choose continuous transmission \
                 or push-to-talk."
            )
        );
        Ok(Self {
            settings,
            pre_roll: VecDeque::with_capacity(Self::PRE_ROLL_LIKELY),
            ready: VecDeque::with_capacity(Self::PRE_ROLL_LIKELY + 1),
            hangover: 0,
            steady: 0,
            active: false,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            vad: (settings.mode == Mode::VoiceActivation)
                .then(crate::native_audio::Vad::new)
                .transpose()?,
        })
    }
    pub fn reset(&mut self) -> Result<()> {
        *self = Self::new(self.settings)?;
        Ok(())
    }
    /// Takes a new threshold or release delay as it runs. A different mode needs a new gate,
    /// so that is refused.
    pub fn tune(&mut self, settings: Settings) -> bool {
        if settings.mode != self.settings.mode || settings.validate().is_err() {
            return false;
        }
        self.settings = settings;
        true
    }

    pub fn active(&self) -> bool {
        self.active
    }
    pub fn pop(&mut self) -> Option<[f32; FRAME]> {
        self.ready.pop_front()
    }
    pub fn buffer_bytes(&self) -> usize {
        (self.pre_roll.capacity() + self.ready.capacity()) * std::mem::size_of::<[f32; FRAME]>()
    }

    /// Takes the next frame, with how likely it is speech when RNNoise ran and could tell.
    /// WebRTC's detector decides alone otherwise, which takes typing for speech more often.
    pub fn process(&mut self, frame: [f32; FRAME], likely: Option<f32>) -> Result<()> {
        let mut detected = true;
        if self.settings.mode == Mode::VoiceActivation {
            let threshold = f64::from(self.settings.voice_threshold_db)
                - if self.active { Self::HOLD_BELOW } else { 0.0 };
            let loud = level(&frame) >= threshold;
            let voiced = self.detect(&frame)? && loud;
            self.steady = if voiced { self.steady + 1 } else { 0 };
            detected = match likely {
                Some(likely) => {
                    let least = if self.active {
                        Self::HOLDS
                    } else {
                        Self::OPENS
                    };
                    loud && likely >= least || self.steady >= Self::STEADY
                }
                None => voiced,
            };
        }
        let before = match likely {
            Some(_) => Self::PRE_ROLL_LIKELY,
            None => Self::PRE_ROLL,
        };
        self.queue(frame, detected, before);
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn detect(&mut self, frame: &[f32; FRAME]) -> Result<bool> {
        let vad = self.vad.as_mut().unwrap();
        vad.speech(&frame.map(crate::audio_processing::pcm16))
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn detect(&mut self, _frame: &[f32; FRAME]) -> Result<bool> {
        Ok(false)
    }

    /// `before` is how many frames to keep for the start of the next word.
    fn queue(&mut self, frame: [f32; FRAME], detected: bool, before: usize) {
        debug_assert!(
            self.ready.is_empty(),
            "Drain ready frames before processing more input"
        );
        // The pre-roll preserves starts; the hangover bridges the gaps inside a sentence.
        if detected {
            self.hangover = Self::HANGOVER;
        }
        self.active = detected || self.hangover > 0;
        if !detected {
            self.hangover = self.hangover.saturating_sub(1);
        }
        if self.active {
            // The listener plays a burst from its first frame and stays that far behind, so
            // silence at its start is only delay. The frame right before always goes out.
            let floor = level(&frame) - Self::SILENCE_BELOW;
            while self.pre_roll.len() > 1 && level(&self.pre_roll[0]) < floor {
                self.pre_roll.pop_front();
            }
            self.ready.extend(self.pre_roll.drain(..));
            self.ready.push_back(frame);
        } else {
            while self.pre_roll.len() >= before {
                self.pre_roll.pop_front();
            }
            self.pre_roll.push_back(frame);
        }
    }
}

/// Notices that you talk while muted, for a notice saying so. It hears the microphone as it
/// comes in, since the echo canceller doesn't clean up what nobody will hear, so it leaves out
/// whatever comes in while others are heard: through loudspeakers that could be them. Without
/// speech detection (Linux) it never notices anything, as any noise would do.
pub struct MutedTalk {
    frame: [f32; FRAME],
    filled: usize,
    /// The last frames, newest first, a bit for each: whether it was speech.
    recent: u128,
    /// Frames to leave out from here.
    others: usize,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    vad: Option<crate::native_audio::Vad>,
}
impl Default for MutedTalk {
    fn default() -> Self {
        Self {
            frame: [0.0; FRAME],
            filled: 0,
            recent: 0,
            others: 0,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            vad: crate::native_audio::Vad::new().ok(),
        }
    }
}
impl MutedTalk {
    /// Speech for this many 20 ms frames out of the last `WITHIN` is talking: a sentence, with
    /// its pauses, and not a cough, a knock or a word to yourself.
    const TALKING: u32 = 30;
    const WITHIN: u32 = 75;
    /// Someone talking to a microphone is louder than this; a voice across the room isn't.
    const LEVEL_DB: f64 = -42.0;
    /// How long after others were last heard their echo may still come in: 300 ms.
    const ECHO: usize = 15;

    /// Others, or a sound, went to the playback device just now.
    pub fn others_heard(&mut self) {
        self.others = Self::ECHO;
        self.recent = 0;
    }

    /// Takes microphone audio at 48 kHz. True once you've talked for a while, and then not
    /// again before you've talked on for as long.
    pub fn hear(&mut self, samples: &[f32]) -> bool {
        let mut talked = false;
        for &sample in samples {
            self.frame[self.filled] = sample;
            self.filled += 1;
            if self.filled == FRAME {
                self.filled = 0;
                let speech = self.speech();
                talked |= self.note(speech);
            }
        }
        talked
    }

    fn speech(&mut self) -> bool {
        let sum: f64 = self.frame.iter().map(|s| f64::from(*s).powi(2)).sum();
        let power = sum / FRAME as f64;
        // The detector follows the noise around you, so it hears every frame.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let speech = self.vad.as_mut().is_some_and(|vad| {
            vad.speech(&self.frame.map(crate::audio_processing::pcm16))
                .unwrap_or(false)
        });
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let speech = false;
        speech && power > 0.0 && 10.0 * power.log10() >= Self::LEVEL_DB
    }

    fn note(&mut self, speech: bool) -> bool {
        if self.others > 0 {
            self.others -= 1;
            return false;
        }
        self.recent = (self.recent << 1 | u128::from(speech)) & ((1 << Self::WITHIN) - 1);
        let talked = self.recent.count_ones() >= Self::TALKING;
        if talked {
            self.recent = 0;
        }
        talked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talking_is_noticed_through_its_pauses_and_a_noise_or_someone_else_is_not() {
        let mut talk = MutedTalk::default();
        // A cough, now and then.
        for frame in 0..500 {
            assert!(!talk.note(frame % 100 < 15), "{frame}");
        }
        // A sentence: a word of 200 ms, a pause of 100 ms.
        let mut talk = MutedTalk::default();
        let noticed: Vec<usize> = (0..90).filter(|i| talk.note(i % 15 < 10)).collect();
        assert_eq!(
            noticed.len(),
            2,
            "again only after as much again: {noticed:?}"
        );
        assert!((35..45).contains(&noticed[0]), "{noticed:?}");
        // The same while others are heard, and just after them, could be their echo.
        let mut talk = MutedTalk::default();
        for _ in 0..200 {
            talk.others_heard();
            assert!(!talk.note(true));
        }
        let after = (1..).find(|_| talk.note(true)).unwrap();
        assert_eq!(after, MutedTalk::ECHO - 1 + MutedTalk::TALKING as usize);
    }

    #[test]
    fn utterance_markers_survive_resets_and_multiple_transitions_in_one_tick() {
        let mut boundary = PacketBoundary::default();
        let mut spoken = Vec::new();
        let frame = |value| Spoken::Frame(Box::new([value; FRAME]));
        boundary.begin(&mut spoken);
        spoken.push(frame(0.1));
        boundary.begin(&mut spoken);
        boundary.end();
        boundary.end();
        boundary.begin(&mut spoken);
        spoken.push(frame(0.2));
        boundary.end();
        boundary.flush(&mut spoken);
        boundary.flush(&mut spoken);
        assert_eq!(spoken, [frame(0.1), Spoken::End, frame(0.2), Spoken::End]);
    }

    #[test]
    fn ptt_holds_releases_represses_and_permissions_cancel_the_tail() {
        let settings = Settings {
            mode: Mode::PushToTalk,
            ..Settings::default()
        };
        let mut gate = PttGate::default();
        let at = Instant::now();
        assert!(!gate.allows(true, false, at, settings));
        assert!(gate.allows(true, true, at, settings));
        assert!(gate.allows(true, false, at + Duration::from_millis(10), settings));
        assert!(gate.allows(true, false, at + Duration::from_millis(159), settings));
        assert!(!gate.allows(true, false, at + Duration::from_millis(160), settings));
        assert!(gate.allows(true, true, at + Duration::from_millis(170), settings));
        assert!(!gate.allows(false, true, at + Duration::from_millis(180), settings));
        assert!(!gate.allows(true, false, at + Duration::from_millis(190), settings));
        let instant = Settings {
            ptt_release_ms: 0,
            ..settings
        };
        assert!(gate.allows(true, true, at, instant));
        assert!(!gate.allows(true, false, at, instant));
    }

    #[test]
    fn voice_gate_preserves_starts_bounds_silence_and_clears_history() -> Result<()> {
        const BEFORE: usize = VoiceGate::PRE_ROLL;
        let mut gate = VoiceGate::new(Settings::default())?;
        for value in 1..=10 {
            gate.queue([value as f32; FRAME], false, BEFORE);
            assert!(gate.pop().is_none());
        }
        assert_eq!(gate.pre_roll.len(), 3);
        gate.queue([11.0; FRAME], true, BEFORE);
        for value in 8..=11 {
            assert_eq!(gate.pop().unwrap()[0], value as f32);
        }
        assert!(gate.pop().is_none());
        for _ in 0..VoiceGate::HANGOVER {
            gate.queue([0.0; FRAME], false, BEFORE);
            assert!(gate.pop().is_some());
        }
        gate.queue([0.0; FRAME], false, BEFORE);
        assert!(!gate.active() && gate.pop().is_none());
        gate.reset()?;
        gate.queue([0.5; FRAME], true, BEFORE);
        assert_eq!(gate.pop().unwrap()[0], 0.5);
        assert!(gate.pop().is_none(), "Reset must not leak pre-mute audio");
        assert!(
            Settings {
                ptt_release_ms: 501,
                ..Settings::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            Settings {
                voice_threshold_db: -61,
                ..Settings::default()
            }
            .validate()
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn silence_before_a_word_is_not_sent_but_its_soft_start_is() -> Result<()> {
        const BEFORE: usize = VoiceGate::PRE_ROLL_LIKELY;
        // Levels in dB under the word's first loud frame.
        let sent = |under: [f32; BEFORE]| -> Result<Vec<f32>> {
            let mut gate = VoiceGate::new(Settings::default())?;
            for db in under {
                gate.queue([0.1 * 10.0_f32.powf(-db / 20.0); FRAME], false, BEFORE);
            }
            gate.queue([0.1; FRAME], true, BEFORE);
            Ok(std::iter::from_fn(|| gate.pop())
                .map(|frame| (-20.0 * (frame[0] / 0.1).log10()).round())
                .collect())
        };
        assert_eq!(sent([90.0, 90.0, 60.0, 50.0, 90.0])?, [90.0, 0.0]);
        // An "f" 35 dB under the vowel, and what lies between it and the word.
        assert_eq!(
            sent([90.0, 90.0, 35.0, 50.0, 10.0])?,
            [35.0, 50.0, 10.0, 0.0]
        );
        // A room's own noise says nothing about where the word starts.
        assert_eq!(sent([20.0; 5])?.len(), 6);
        Ok(())
    }

    /// Runs a gate at the default threshold over frames of a steady level, each with how likely
    /// it is speech, and returns for each whether the gate was open.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn open(frames: impl IntoIterator<Item = (f32, f32)>) -> Result<Vec<bool>> {
        let mut gate = VoiceGate::new(Settings {
            mode: Mode::VoiceActivation,
            ..Settings::default()
        })?;
        frames
            .into_iter()
            .map(|(db, likely)| {
                // A constant is no speech to WebRTC's detector, so only `likely` counts.
                gate.process([10.0_f32.powf(db / 20.0); FRAME], Some(likely))?;
                while gate.pop().is_some() {}
                Ok(gate.active())
            })
            .collect()
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn voice_activation_opens_on_likely_speech_and_holds_through_doubt() -> Result<()> {
        let count = |open: Vec<bool>| open.into_iter().filter(|open| *open).count();
        // A key press: loud enough, but hardly speech.
        assert_eq!(count(open([(-20.0, 0.7); 50])?), 0);
        // Speech under the threshold stays out, whatever RNNoise makes of it.
        assert_eq!(count(open([(-41.0, 1.0); 50])?), 0);
        assert_eq!(count(open([(-39.0, 0.9); 50])?), 50);
        // Once open, a word's soft rest holds it, at a lower level too, and no further.
        let word = |rest: (f32, f32)| {
            let mut frames = vec![(-20.0, 0.9)];
            frames.resize(100, rest);
            open(frames)
        };
        assert_eq!(count(word((-45.0, 0.5))?), 100);
        assert_eq!(count(word((-47.0, 0.5))?), 1 + VoiceGate::HANGOVER);
        assert_eq!(count(word((-20.0, 0.3))?), 1 + VoiceGate::HANGOVER);
        // A pause inside a sentence doesn't close it.
        let mut frames = vec![(-20.0, 0.9)];
        frames.resize(1 + VoiceGate::HANGOVER, (-80.0, 0.0));
        frames.push((-20.0, 0.9));
        assert!(open(frames)?.into_iter().all(|open| open));
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn a_steady_voice_opens_the_gate_even_when_rnnoise_doubts_it() -> Result<()> {
        let mut gate = VoiceGate::new(Settings {
            mode: Mode::VoiceActivation,
            ..Settings::default()
        })?;
        let voice = |block: usize| {
            std::array::from_fn(|index| {
                let t = (block * FRAME + index) as f32 / 48_000.0;
                (std::f32::consts::TAU * 180.0 * t).sin() * 0.12
                    + (std::f32::consts::TAU * 540.0 * t).sin() * 0.04
            })
        };
        // Moments of it, as key presses are to the detector, stay out.
        for block in 0..60 {
            let pressed = block % 10 < 2;
            let frame = if pressed { voice(block) } else { [0.0; FRAME] };
            gate.process(frame, Some(0.1))?;
            assert!(!gate.active(), "opened at {block}");
        }
        for block in 0..20 {
            gate.process(voice(block), Some(0.1))?;
            while gate.pop().is_some() {}
        }
        assert!(gate.active());
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn native_speech_detection_and_threshold_gate_silence_and_voiced_audio() -> Result<()> {
        let mut gate = VoiceGate::new(Settings {
            mode: Mode::VoiceActivation,
            voice_threshold_db: -40,
            ..Settings::default()
        })?;
        for _ in 0..30 {
            gate.process([0.0; FRAME], None)?;
            assert!(gate.pop().is_none());
        }
        let mut detected = 0;
        for block in 0..50 {
            let frame = std::array::from_fn(|index| {
                let t = (block * FRAME + index) as f32 / 48_000.0;
                (std::f32::consts::TAU * 180.0 * t).sin() * 0.12
                    + (std::f32::consts::TAU * 540.0 * t).sin() * 0.04
            });
            gate.process(frame, None)?;
            while gate.pop().is_some() {
                detected += 1;
            }
        }
        assert!(
            detected > 0,
            "The native detector should recognize a voiced harmonic fixture"
        );
        // The notice about talking while muted goes by the same detector, and by how loud it is.
        let voice = |volume: f32| -> Vec<f32> {
            (0..FRAME * 75)
                .map(|index| {
                    let t = index as f32 / 48_000.0;
                    ((std::f32::consts::TAU * 180.0 * t).sin() * 0.12
                        + (std::f32::consts::TAU * 540.0 * t).sin() * 0.04)
                        * volume
                })
                .collect()
        };
        assert!(MutedTalk::default().hear(&voice(1.0)));
        assert!(!MutedTalk::default().hear(&voice(0.05)), "too far away");
        assert!(!MutedTalk::default().hear(&voice(0.0)));
        let mut high_threshold = VoiceGate::new(Settings {
            voice_threshold_db: 0,
            ..gate.settings
        })?;
        for _ in 0..50 {
            high_threshold.process([0.02; FRAME], None)?;
            assert!(high_threshold.pop().is_none());
        }
        Ok(())
    }
}
