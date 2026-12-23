//! Lowers the streams you watch while someone talks (Settings > Streaming > Lower streams while
//! someone talks).
//!
//! It goes by what is heard and not by who sends: an open microphone sends packets all day. Each
//! talker's sound is measured in 10 ms blocks as it is played, after their volume and the gain
//! that evens them out ([`Speech`]). Speech stands out from whatever that microphone picks up all
//! the time, so a fan or a noisy room, however far turned up, lowers nothing. All streams then
//! move together ([`Duck`]): down fast, back up slowly, and not between two words.

/// How far streams go down, in dB.
const DEPTH: f32 = -10.0;
/// How long going down and coming back take, and how long after the last word they stay down.
const DOWN_MS: f32 = 80.0;
const UP_MS: f32 = 600.0;
const HOLD_MS: f32 = 500.0;

/// Played quieter than this, in dBFS, nobody is speaking.
const QUIET: f32 = -45.0;
/// How far speech stands out from what is always there, in dB.
const STANDS_OUT: f32 = 10.0;
/// What is always there is never taken to be quieter than this, in dBFS: the first word after
/// silence would otherwise be no different from a breath.
const FLOOR: f32 = -65.0;
/// How fast a sound that stays is taken to be there always, in dB a second. Speech falls back
/// between syllables long before.
const FLOOR_RISE: f32 = 3.0;
/// How long it must last, so a click or a key doesn't count.
const LASTS_MS: f32 = 30.0;

fn milliseconds(stereo: &[f32]) -> f32 {
    (stereo.len() / 2) as f32 / 48.0
}

/// Tells one person's words from the rest of what their microphone sends.
#[derive(Debug, Clone, Copy)]
pub struct Speech {
    /// What is always there, in dBFS as it arrives: the lowest it lately fell to.
    floor: f32,
    /// How long it has been loud enough by now.
    lasted_ms: f32,
}

impl Default for Speech {
    fn default() -> Self {
        Self {
            floor: FLOOR,
            lasted_ms: 0.0,
        }
    }
}

impl Speech {
    /// Whether this block of a person's sound, as decoded, is them speaking when played at
    /// `gain`.
    pub fn hear(&mut self, stereo: &[f32], gain: f32) -> bool {
        if stereo.is_empty() {
            return false;
        }
        let energy: f32 = stereo.iter().map(|sample| sample * sample).sum();
        let level = 10.0 * (energy / stereo.len() as f32).max(1e-12).log10();
        let length = milliseconds(stereo);
        self.floor = (self.floor + FLOOR_RISE * length / 1000.0)
            .min(level)
            .max(FLOOR);
        let played = level + 20.0 * gain.max(1e-6).log10();
        if level > self.floor + STANDS_OUT && played > QUIET {
            self.lasted_ms += length;
        } else {
            self.lasted_ms = 0.0;
        }
        self.lasted_ms >= LASTS_MS
    }
}

/// How far down the streams are.
#[derive(Debug, Clone, Copy, Default)]
pub struct Duck {
    /// In dB, 0 or less.
    gain: f32,
    /// What is left of the wait after the last word.
    hold_ms: f32,
}

impl Duck {
    /// Moves on by one block of the mix and returns the gain to end it at. `talking`: someone
    /// speaks in it.
    pub fn step(&mut self, talking: bool, stereo: &[f32]) -> f32 {
        let length = milliseconds(stereo);
        if talking {
            self.hold_ms = HOLD_MS;
        } else {
            self.hold_ms = (self.hold_ms - length).max(0.0);
        }
        self.gain = if talking || self.hold_ms > 0.0 {
            (self.gain + DEPTH * length / DOWN_MS).max(DEPTH)
        } else {
            (self.gain - DEPTH * length / UP_MS).min(0.0)
        };
        if self.gain == 0.0 {
            1.0
        } else {
            10f32.powf(self.gain / 20.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: [f32; 960] = [0.0; 960];

    /// 10 ms at `level` dBFS.
    fn sound(level: f32) -> [f32; 960] {
        let amplitude = 10f32.powf(level / 20.0) * std::f32::consts::SQRT_2;
        std::array::from_fn(|i| {
            amplitude * (std::f32::consts::TAU * 400.0 * (i / 2) as f32 / 48_000.0).sin()
        })
    }

    /// How many of the blocks at these levels count as speech at `gain`.
    fn speaking(speech: &mut Speech, levels: impl IntoIterator<Item = f32>, gain: f32) -> usize {
        levels
            .into_iter()
            .filter(|level| speech.hear(&sound(*level), gain))
            .count()
    }

    /// A second of talking: syllables of 180 ms with 70 ms of the room between them.
    fn talk(voice: f32, room: f32) -> impl Iterator<Item = f32> {
        (0..100).map(move |n| if n % 25 < 18 { voice } else { room })
    }

    #[test]
    fn words_count_and_clicks_and_whispers_from_afar_do_not() {
        let mut speech = Speech::default();
        assert_eq!(speaking(&mut speech, [-25.0; 3], 1.0), 1, "after 30 ms");
        assert_eq!(speaking(&mut speech, [-90.0, -25.0, -25.0, -90.0], 1.0), 0);
        assert_eq!(speaking(&mut speech, [-50.0; 50], 1.0), 0, "too quiet");
        assert!(
            speaking(&mut speech, [-50.0; 50], 4.0) > 40,
            "turned up it is loud enough"
        );
        assert_eq!(speaking(&mut speech, [-25.0; 50], 0.0), 0, "muted");
        assert_eq!(speaking(&mut speech, [], 1.0), 0);
        assert!(!speech.hear(&[], 1.0));
    }

    /// An open microphone in a noisy room, 20 dB up as evening out would have it.
    #[test]
    fn a_room_that_is_always_there_is_no_speech_but_talking_over_it_is() {
        let mut speech = Speech::default();
        speaking(&mut speech, [-45.0; 1_000], 10.0);
        // It hums on, a little louder and quieter, for a minute.
        let hum = (0..6_000).map(|n| -45.0 + (n % 7) as f32 * 0.5);
        assert_eq!(speaking(&mut speech, hum, 10.0), 0);
        for _ in 0..20 {
            assert!(speaking(&mut speech, talk(-25.0, -45.0), 10.0) > 50);
        }
    }

    #[test]
    fn someone_who_talks_without_a_break_is_heard_all_along() {
        let mut speech = Speech::default();
        for second in 0..60 {
            let heard = speaking(&mut speech, talk(-22.0, -48.0), 1.0);
            assert!(heard > 50, "{heard} in second {second}");
        }
    }

    #[test]
    fn streams_go_down_fast_wait_and_come_back_slowly() {
        let mut duck = Duck::default();
        let low = 10f32.powf(DEPTH / 20.0);
        assert_eq!(duck.step(false, &BLOCK), 1.0);
        let down: Vec<f32> = (0..8).map(|_| duck.step(true, &BLOCK)).collect();
        assert!(down.windows(2).all(|pair| pair[1] < pair[0]), "{down:?}");
        assert!(down[6] > low + 0.01 && (down[7] - low).abs() < 1e-3);
        // Between two words nothing moves.
        for _ in 0..49 {
            assert!((duck.step(false, &BLOCK) - low).abs() < 1e-3);
        }
        assert!((duck.step(true, &BLOCK) - low).abs() < 1e-3);
        for _ in 0..49 {
            assert!((duck.step(false, &BLOCK) - low).abs() < 1e-3);
        }
        let mut blocks = 0;
        let mut last = low;
        while last < 1.0 {
            let gain = duck.step(false, &BLOCK);
            assert!(gain > last || gain == 1.0);
            // No step the ear could follow: each block is a sixth of a dB.
            assert!(20.0 * (gain / last).log10() < 0.2);
            last = gain;
            blocks += 1;
        }
        assert!((60..=61).contains(&blocks), "{blocks}");
    }
}
