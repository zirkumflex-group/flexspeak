//! The app's own short sounds: mute, talk, a message.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use cpal::SampleFormat;
use cpal::traits::StreamTrait;
use crossbeam_queue::ArrayQueue;
use flexspeak_synth::{Voice, soft_note};

use super::capture::Discontinuity;
use super::devices::{DeviceChoice, config, find_device, stand_in};
use super::playback::make_output;
use super::{PlaybackVolume, RATE};

/// One notification sound on its way to the output.
#[derive(Debug, Clone, PartialEq)]
pub struct Chime {
    /// Which sound this is. One that has only just begun isn't added again.
    pub id: u16,
    /// Answers something you just did yourself. It always plays, and in place of the one before
    /// it, so that doing something over and over doesn't pile up.
    pub urgent: bool,
    pub samples: Vec<f32>,
}

/// The sounds playing on the output, over each other.
///
/// None waits for another: what happens together is heard together, and a burst of events is
/// over when they are, instead of playing on as a backlog.
#[derive(Debug, Default)]
pub(super) struct Chimes {
    pub(super) playing: Vec<Playing>,
}

#[derive(Debug)]
pub(super) struct Playing {
    chime: Chime,
    /// How much of it has been heard.
    played: usize,
}

impl Chimes {
    /// How many sounds may play at once. More than these only make noise.
    pub(super) const AT_ONCE: usize = 4;
    /// The same sound again this soon is the same news, as when several people arrive at once.
    const REPEAT: usize = RATE;
    /// How long a sound that is cut off takes to fade, so it doesn't click.
    pub(super) const FADE: usize = RATE / 200;

    pub(super) fn add(&mut self, chime: Chime) {
        if chime.samples.is_empty() {
            return;
        }
        if chime.urgent {
            for playing in &mut self.playing {
                if playing.chime.urgent || playing.chime.id == chime.id {
                    playing.cut();
                }
            }
        } else {
            let same_news =
                |playing: &Playing| playing.chime.id == chime.id && playing.played < Self::REPEAT;
            if self.playing.len() >= Self::AT_ONCE || self.playing.iter().any(same_news) {
                return;
            }
        }
        self.playing.push(Playing { chime, played: 0 });
    }

    pub(super) fn next(&mut self) -> Option<f32> {
        if self.playing.is_empty() {
            return None;
        }
        let mut mixed = 0.0;
        self.playing.retain_mut(|playing| {
            mixed += playing.chime.samples[playing.played];
            playing.played += 1;
            playing.played < playing.chime.samples.len()
        });
        Some(mixed)
    }

    pub(super) fn sounding(&self) -> bool {
        !self.playing.is_empty()
    }
}

impl Playing {
    /// Ends it within [`Chimes::FADE`].
    fn cut(&mut self) {
        let left = self.chime.samples.len() - self.played;
        // One that is fading already goes on as it was.
        if left <= Chimes::FADE {
            return;
        }
        self.chime.samples.truncate(self.played + Chimes::FADE);
        for (index, sample) in self.chime.samples[self.played..].iter_mut().enumerate() {
            *sample *= (Chimes::FADE - index) as f32 / Chimes::FADE as f32;
        }
    }
}

/// A short sound the app plays itself. Rising means on and falling means off; the microphone's
/// notes sit higher than the headphones'.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    Poke,
    MicOff,
    MicOn,
    SoundOff,
    SoundOn,
    Joined,
    Moved,
    ViewerJoined,
    ViewerLeft,
    StreamOn,
    StreamOff,
    FriendJoined,
    FriendLeft,
    BlockedJoined,
    BlockedLeft,
    StillMuted,
}

/// Sine notes, each with a quick attack and a soft decay.
fn tones(notes: &[(f32, usize)], gain: f32) -> Vec<f32> {
    notes
        .iter()
        .flat_map(|&(frequency, length)| {
            (0..length).map(move |i| {
                let t = i as f32 / RATE as f32;
                let attack = (i as f32 / (RATE as f32 * 0.005)).min(1.0);
                let decay = (-t * 9.0).exp();
                (std::f32::consts::TAU * frequency * t).sin() * attack * decay * gain
            })
        })
        .collect()
}

/// One Soft sound: MIDI notes this far apart, each bending by `glide` semitones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoftCue {
    pub voice: Voice,
    pub notes: &'static [u8],
    pub step_ms: usize,
    pub glide: f32,
    pub gain: f32,
}

/// The notes overlap and settle, each a little quieter than the last.
pub fn soft_samples(cue: SoftCue) -> Vec<f32> {
    let step = RATE * cue.step_ms / 1000;
    let mut mix = Vec::new();
    for (index, &note) in cue.notes.iter().enumerate() {
        let frequency = 440.0 * 2_f32.powf((f32::from(note) - 69.0) / 12.0);
        let gain = cue.gain * 0.9_f32.powi(index as i32);
        let samples = soft_note(cue.voice, frequency, cue.glide, gain);
        let start = step * index;
        mix.resize(mix.len().max(start + samples.len()), 0.0);
        for (out, sample) in mix[start..].iter_mut().zip(samples) {
            *out += sample;
        }
    }
    mix
}

pub fn cue_samples(cue: Cue) -> Vec<f32> {
    let step = RATE * 9 / 100;
    match cue {
        // A5 then E6.
        Cue::Poke => tones(&[(880.0, RATE * 3 / 20), (1318.5, RATE / 5)], 0.28),
        Cue::MicOff => tones(&[(659.3, step), (440.0, step)], 0.2),
        Cue::MicOn => tones(&[(440.0, step), (659.3, step)], 0.2),
        Cue::SoundOff => tones(&[(392.0, step), (261.6, step)], 0.2),
        Cue::SoundOn => tones(&[(261.6, step), (392.0, step)], 0.2),
        Cue::Joined => tones(&[(523.3, step), (784.0, step)], 0.2),
        Cue::Moved => tones(&[(659.3, step), (523.3, step), (659.3, step)], 0.2),
        Cue::ViewerJoined => tones(&[(784.0, step), (1046.5, step)], 0.16),
        Cue::ViewerLeft => tones(&[(1046.5, step), (784.0, step)], 0.16),
        Cue::StreamOn => tones(&[(659.3, step), (784.0, step), (1046.5, step)], 0.16),
        Cue::StreamOff => tones(&[(1046.5, step), (784.0, step), (659.3, step)], 0.16),
        // A friend is a bright chord opening up, and somebody blocked two low, close notes.
        Cue::FriendJoined => tones(&[(784.0, step), (987.8, step), (1568.0, step)], 0.15),
        Cue::FriendLeft => tones(&[(1568.0, step), (987.8, step), (784.0, step)], 0.15),
        Cue::BlockedJoined => tones(&[(233.1, step), (207.7, step)], 0.24),
        Cue::BlockedLeft => tones(&[(207.7, step), (233.1, step)], 0.24),
        // F5 and E5, close together and quick: a nudge, where muting is a fifth down.
        Cue::StillMuted => tones(&[(698.5, step * 3 / 4), (659.3, step * 3 / 4)], 0.13),
    }
}

/// Plays one sound on the output with no server connected, for hearing it in Settings. The
/// device opens on a thread of its own, so the window never waits, and closes once it's over.
pub fn play_alone(output: Option<DeviceChoice>, samples: Vec<f32>, volume: Arc<PlaybackVolume>) {
    let _ = std::thread::Builder::new()
        .name("sound-preview".into())
        .spawn(move || {
            if let Err(error) = play_alone_now(output.as_ref(), &samples, volume) {
                tracing::warn!(%error, "Sound preview failed");
            }
        });
}

fn play_alone_now(
    output: Option<&DeviceChoice>,
    samples: &[f32],
    volume: Arc<PlaybackVolume>,
) -> Result<()> {
    let output = stand_in(output, false).context("No playback device is connected")?;
    let device = find_device(&output, false)?;
    let config = config(&device, false).context("No usable playback configuration")?;
    let rate = config.sample_rate();
    // A sound is a fraction of a second, so straight-line resampling from 48 kHz is plenty.
    let step = RATE as f64 / f64::from(rate);
    let frames = (samples.len() as f64 / step) as usize;
    let queue = Arc::new(ArrayQueue::new(frames.max(1)));
    for frame in 0..frames {
        let at = frame as f64 * step;
        let index = at as usize;
        let Some(&a) = samples.get(index) else { break };
        let b = samples.get(index + 1).copied().unwrap_or(a);
        let value = a + (b - a) * (at - index as f64) as f32;
        let _ = queue.push([value; 2]);
    }
    let errors = Arc::new(ArrayQueue::new(4));
    let discontinuity = Arc::new(Discontinuity::default());
    macro_rules! output_stream {
        ($t:ty) => {
            make_output::<$t>(
                &device,
                &config,
                queue.clone(),
                errors.clone(),
                volume.clone(),
                None,
                discontinuity.clone(),
                false,
            )
        };
    }
    let stream = match config.sample_format() {
        SampleFormat::F32 => output_stream!(f32),
        SampleFormat::I16 => output_stream!(i16),
        SampleFormat::U16 => output_stream!(u16),
        SampleFormat::I32 => output_stream!(i32),
        SampleFormat::F64 => output_stream!(f64),
        format => bail!("Unsupported playback sample format: {format}"),
    }
    .context("Cannot open playback device")?;
    stream.play()?;
    // What the device still holds once the last sample has been handed to it.
    std::thread::sleep(
        Duration::from_secs_f64(frames as f64 / f64::from(rate)) + Duration::from_millis(150),
    );
    Ok(())
}
