//! The sound of a card being opened: one buffer per rarity, synthesised here, so no audio file
//! ships. It has its own output stream because the voice engine's only exists on a server, and a
//! can gets opened whether or not you're connected.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::audio::{DeviceChoice, RATE, Voice, soft_note};
use crate::monster::{self, Beat, Rarity};

/// The loudest the mix may get, well under a voice call's level.
const PEAK: f32 = 0.28;
/// A skipped reveal's sound fades this fast instead of clicking off.
const FADE_SECONDS: f32 = 0.03;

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
struct Mix(Vec<f32>);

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

    fn note(&mut self, at_ms: usize, voice: Voice, midi: u8, glide: f32, gain: f32) {
        self.lay(at_ms, &soft_note(voice, frequency(midi), glide, gain));
    }

    fn run(&mut self, at_ms: usize, voice: Voice, notes: &[u8], step_ms: usize, gain: f32) {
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
                let f = 2.0 * (std::f32::consts::PI * pitch.min(6000.0) / RATE as f32).sin();
                low += f * band;
                band += f * (noise.next() - low - 0.6 * band);
                band * gain
            })
            .collect();
        self.lay(at_ms, &samples);
    }

    /// A drop falling into water: a blip that slides up.
    fn drop(&mut self, at_ms: usize, pitch: f32, gain: f32) {
        let length = 70 * RATE / 1000;
        let mut phase = 0.0_f32;
        let samples: Vec<f32> = (0..length)
            .map(|i| {
                let progress = i as f32 / length as f32;
                let slid = pitch * (1.0 + 1.6 * progress * progress);
                phase += std::f32::consts::TAU * slid / RATE as f32;
                let attack = (i as f32 / RATE as f32 / 0.002).min(1.0);
                phase.sin() * gain * attack * (-progress * 4.0).exp()
            })
            .collect();
        self.lay(at_ms, &samples);
    }

    /// `count` drops over a stretch of time, most of them early on.
    fn patter(&mut self, from_ms: usize, over_ms: usize, count: usize, gain: f32) {
        let mut noise = Noise(9_001 + from_ms as u32);
        for _ in 0..count {
            let when = noise.share() * noise.share() * over_ms as f32;
            let pitch = 500.0 + 1500.0 * noise.share();
            let loud = gain * (0.3 + 0.7 * noise.share());
            self.drop(from_ms + when as usize, pitch, loud);
        }
    }

    /// The drink thrown against one side of the can.
    fn slosh(&mut self, at_ms: usize, gain: f32) {
        self.rush(at_ms, 165, |_, progress| {
            let swell = (std::f32::consts::PI * progress).sin();
            (500.0 + 1500.0 * swell, gain * swell.powf(1.5))
        });
        self.patter(at_ms + 30, 90, 3, gain * 0.4);
    }

    /// A falling sine, the weight under a burst.
    fn thud(&mut self, at_ms: usize, gain: f32) {
        let length = 180 * RATE / 1000;
        let mut phase = 0.0_f32;
        let samples: Vec<f32> = (0..length)
            .map(|i| {
                let progress = i as f32 / length as f32;
                phase += std::f32::consts::TAU * (55.0 - 15.0 * progress) / RATE as f32;
                phase.sin() * gain * (1.0 - progress)
            })
            .collect();
        self.lay(at_ms, &samples);
    }

    /// A can cracking open: the tab's snap, then gas hissing out for as long as it lasts.
    fn crack(&mut self, at_ms: usize, hiss_ms: usize, gain: f32) {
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
    fn click(&mut self, at_ms: usize, gain: f32) {
        let mut noise = Noise(4_242);
        let samples: Vec<f32> = (0..30 * RATE / 1000)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let knock = (std::f32::consts::TAU * 1900.0 * t).sin() * (-t / 0.008).exp();
                (knock + noise.next() * (-t / 0.0015).exp() * 0.5) * gain
            })
            .collect();
        self.lay(at_ms, &samples);
    }

    fn finish(mut self) -> Vec<f32> {
        let loudest = self.0.iter().fold(0.0_f32, |max, s| max.max(s.abs()));
        if loudest > PEAK {
            let scale = PEAK / loudest;
            for sample in &mut self.0 {
                *sample *= scale;
            }
        }
        self.0
    }
}

/// How long before the mouth gives the tab clicks on its way up.
const TAB_CLICK_MS: usize = 110;
/// The can is thrown to the other side this often while it shakes, from this moment on.
const SLOSH_EVERY_MS: usize = 164;
const SLOSH_FROM_MS: usize = 440;

/// What a card of each rarity pays out with, from the moment it shows. A rarer
/// card plays the figure of the one below it on brighter voices, and longer.
fn payoff(mix: &mut Mix, at: usize, rarity: Rarity, gain: f32) {
    match rarity {
        Rarity::Common => mix.run(at, Voice::Felt, &[72, 76], 90, 0.09 * gain),
        Rarity::Uncommon => mix.run(at, Voice::Felt, &[72, 76, 79], 80, 0.10 * gain),
        Rarity::Rare => {
            mix.run(at, Voice::Bell, &[72, 79, 84], 75, 0.12 * gain);
            mix.note(at + 225, Voice::Glass, 88, 0.0, 0.10 * gain);
        }
        Rarity::Mythic => {
            mix.run(at, Voice::Bell, &[72, 76, 79, 84, 88], 70, 0.13 * gain);
            mix.note(at, Voice::Hum, 48, 0.0, 0.12 * gain);
        }
        Rarity::Legendary => {
            mix.thud(at, 0.22 * gain);
            mix.run(at, Voice::Bell, &[72, 79, 84, 88, 91, 96], 65, 0.14 * gain);
            mix.run(at + 800, Voice::Hum, &[60, 67], 200, 0.08 * gain);
        }
    }
}

/// The sound of an opening from its start. It follows the beats: the drink sloshing as the can
/// shakes, a bell at each rarity its light climbs to, the crack and the splash, a rush as the
/// drink gathers, and the card's own figure as it shows.
pub fn render(rarity: Rarity) -> Vec<f32> {
    let begins = |beat: Beat| beat.begins(rarity) as usize;
    let (hush, burst, card) = (begins(Beat::Hush), begins(Beat::Burst), begins(Beat::Card));
    let n = rarity.index();
    let size = [0.35, 0.5, 0.65, 0.85, 1.0][n];
    let mut mix = Mix::default();
    for (shake, at) in (SLOSH_FROM_MS..hush).step_by(SLOSH_EVERY_MS).enumerate() {
        mix.slosh(at, 0.09 + 0.007 * shake as f32);
    }
    for (rung, at) in monster::rungs(rarity).iter().enumerate() {
        mix.note(
            *at as usize,
            Voice::Glass,
            [79, 84, 88, 91][rung],
            0.0,
            0.09,
        );
        mix.thud(*at as usize, 0.09 + 0.02 * rung as f32);
    }
    if rarity > Rarity::Common {
        mix.rush(hush, burst - hush, |_, progress| {
            (900.0 + 4500.0 * progress, 0.05 * progress)
        });
    }
    mix.click(burst - TAB_CLICK_MS, 0.05);
    mix.crack(burst, (400.0 + 900.0 * size) as usize, 0.09);
    mix.thud(burst, 0.10 + 0.14 * size);
    mix.rush(burst, (450.0 + 700.0 * size) as usize, |t, progress| {
        let left = 1.0 - progress;
        (
            3200.0 - 2500.0 * progress,
            0.20 * size * (t / 0.01).min(1.0) * left * left,
        )
    });
    let splashed = (300.0 + 900.0 * size) as usize;
    mix.patter(burst + 100, splashed, (90.0 * size) as usize, 0.035);
    if rarity > Rarity::Common {
        // It gathers into the card, and runs off it.
        let gather = burst + monster::gather_ms(rarity) as usize;
        mix.rush(gather, card - gather, |_, progress| {
            let end = 1.0 - progress.powi(12);
            (
                300.0 + 3200.0 * progress * progress,
                0.10 * progress * progress * end,
            )
        });
        mix.patter(card, 500, 24, 0.03);
        let drip = card + (Beat::Card.millis(rarity) - monster::DRIP_MS) as usize;
        mix.patter(drip, 450, 18, 0.03);
    }
    payoff(&mut mix, card, rarity, 1.0);
    mix.finish()
}

/// The short sound of a card nobody watches being opened: someone else's, or your own with
/// animations off. The can cracks, then the card pays out as in the reveal, but quieter.
pub fn chime(rarity: Rarity) -> Vec<f32> {
    let mut mix = Mix::default();
    mix.crack(0, 340, 0.07);
    payoff(&mut mix, 60, rarity, 0.85);
    let mut samples = mix.finish();
    for sample in &mut samples {
        *sample *= 0.7;
    }
    samples
}

/// Sound that's playing. Dropping this fades it out.
pub struct Playing {
    stop: Arc<AtomicBool>,
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Starts a card's sound at one of its beats, on the chosen output. It plays on its own thread,
/// so the window never waits for the audio device.
pub fn play(
    rarity: Rarity,
    from: Beat,
    output: Option<DeviceChoice>,
    volume_percent: u8,
) -> Playing {
    play_score(
        from_beat(render(rarity), rarity, from),
        output,
        volume_percent,
    )
}

/// The rest of a card's sound from this beat on, for an opening that skipped to it. What was
/// already ringing there comes in over a few milliseconds instead of with a click.
fn from_beat(mut score: Vec<f32>, rarity: Rarity, from: Beat) -> Vec<f32> {
    let gone = from.begins(rarity) as usize * RATE / 1000;
    score.drain(..gone.min(score.len()));
    let fade = RATE / 200;
    if gone > 0 {
        for (n, sample) in score.iter_mut().take(fade).enumerate() {
            *sample *= n as f32 / fade as f32;
        }
    }
    score
}

/// Starts a card's [`chime`].
pub fn play_chime(rarity: Rarity, output: Option<DeviceChoice>, volume_percent: u8) -> Playing {
    play_score(chime(rarity), output, volume_percent)
}

fn play_score(score: Vec<f32>, output: Option<DeviceChoice>, volume_percent: u8) -> Playing {
    let stop = Arc::new(AtomicBool::new(false));
    // A test run shouldn't make noise, nor one that only draws an opening into files.
    if !cfg!(test) && !crate::ui::headless() {
        let flag = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("card reveal sound".into())
            .spawn(move || {
                if let Err(error) = run(&score, output, volume_percent, flag) {
                    tracing::warn!("can't play the card reveal: {error:#}");
                }
            });
        if let Err(error) = spawned {
            tracing::warn!("can't start the card reveal sound: {error}");
        }
    }
    Playing { stop }
}

fn run(
    score: &[f32],
    output: Option<DeviceChoice>,
    volume_percent: u8,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    let device = match &output {
        Some(choice) => crate::audio::find_device(choice, false)?,
        None => cpal::default_host()
            .default_output_device()
            .context("No output device")?,
    };
    let config = device.default_output_config()?;
    let rate = config.sample_rate() as usize;
    let gain = f32::from(volume_percent.min(100)) / 100.0;
    let samples = Arc::new(resample(score, rate, gain));
    let position = Arc::new(AtomicUsize::new(0));
    let channels = usize::from(config.channels());
    let stream_config = config.config();
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(
            &device,
            &stream_config,
            &samples,
            &position,
            &stop,
            channels,
            rate,
        )?,
        SampleFormat::I16 => build::<i16>(
            &device,
            &stream_config,
            &samples,
            &position,
            &stop,
            channels,
            rate,
        )?,
        SampleFormat::U16 => build::<u16>(
            &device,
            &stream_config,
            &samples,
            &position,
            &stop,
            channels,
            rate,
        )?,
        other => bail!("Unsupported output format {other}"),
    };
    stream.play()?;
    while position.load(Ordering::Relaxed) < samples.len() && !stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(15));
    }
    if stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_secs_f32(FADE_SECONDS * 1.5));
    } else {
        // What's left in the device's buffer.
        std::thread::sleep(Duration::from_millis(60));
    }
    Ok(())
}

/// The mono score at the device's rate, at the app's playback volume.
fn resample(score: &[f32], rate: usize, gain: f32) -> Vec<f32> {
    if score.is_empty() {
        return Vec::new();
    }
    let length = score.len() * rate / RATE;
    (0..length)
        .map(|i| {
            let at = i as f32 * RATE as f32 / rate as f32;
            let index = at as usize;
            let next = score.get(index + 1).copied().unwrap_or(0.0);
            let here = score.get(index).copied().unwrap_or(0.0);
            (here + (next - here) * at.fract()) * gain
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: &Arc<Vec<f32>>,
    position: &Arc<AtomicUsize>,
    stop: &Arc<AtomicBool>,
    channels: usize,
    rate: usize,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let (samples, position, stop) = (samples.clone(), position.clone(), stop.clone());
    let fade_step = 1.0 / (rate as f32 * FADE_SECONDS);
    let mut level = 1.0_f32;
    Ok(device.build_output_stream(
        *config,
        move |data: &mut [T], _| {
            let mut at = position.load(Ordering::Relaxed);
            let stopping = stop.load(Ordering::Acquire);
            for frame in data.chunks_mut(channels.max(1)) {
                if stopping {
                    level = (level - fade_step).max(0.0);
                }
                let sample = samples.get(at).copied().unwrap_or(0.0) * level;
                for out in frame {
                    *out = T::from_sample(sample);
                }
                at += 1;
            }
            position.store(at, Ordering::Relaxed);
        },
        |error| tracing::warn!("card reveal sound stopped: {error}"),
        Some(Duration::from_secs(5)),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reveal_sound_stays_quiet_enough_and_has_something_in_it() {
        for rarity in Rarity::ALL {
            let samples = render(rarity);
            let loudest = samples.iter().fold(0.0_f32, |max, s| max.max(s.abs()));
            assert!(loudest > 0.01, "{rarity:?}");
            assert!(
                loudest <= PEAK + f32::EPSILON,
                "{rarity:?} peaks at {loudest}"
            );
        }
    }

    #[test]
    fn a_rarer_card_sounds_longer_and_no_sound_overstays_much() {
        for pair in Rarity::ALL.windows(2) {
            assert!(render(pair[0]).len() < render(pair[1]).len(), "{pair:?}");
        }
        for rarity in Rarity::ALL {
            let seconds = render(rarity).len() as f32 / RATE as f32;
            let shows = Beat::Card.begins(rarity) as f32 / 1000.0;
            assert!(
                seconds > shows + 0.3 && seconds < shows + 4.0,
                "{rarity:?} rings for {seconds} s"
            );
        }
    }

    #[test]
    fn a_skip_plays_the_rest_of_the_sound_from_the_card() {
        for rarity in Rarity::ALL {
            let whole = render(rarity);
            let rest = from_beat(whole.clone(), rarity, Beat::Card);
            let skipped = Beat::Card.begins(rarity) as usize * RATE / 1000;
            assert_eq!(rest.len(), whole.len() - skipped);
            assert_eq!(rest[0], 0.0, "it starts without a click");
            assert_eq!(rest.last(), whole.last());
            assert_eq!(from_beat(whole.clone(), rarity, Beat::Shake), whole);
        }
    }

    #[test]
    fn the_can_sloshes_while_it_shakes_and_the_burst_is_louder() {
        for rarity in Rarity::ALL {
            let samples = render(rarity);
            let level = |from: u32, to: u32| {
                let part = &samples[from as usize * RATE / 1000..to as usize * RATE / 1000];
                (part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32).sqrt()
            };
            let burst = Beat::Burst.begins(rarity);
            let shaking = level(450, Beat::Hush.begins(rarity));
            assert!(shaking > 0.001, "{rarity:?} shakes silently");
            assert!(level(burst, burst + 200) > shaking, "{rarity:?}");
        }
    }

    #[test]
    fn someone_elses_card_is_a_short_quieter_chime() {
        for rarity in Rarity::ALL {
            let chime = chime(rarity);
            let seconds = chime.len() as f32 / RATE as f32;
            assert!(
                seconds > 0.2 && seconds < 2.5,
                "{rarity:?} chimes for {seconds} s"
            );
            let loudest = chime.iter().fold(0.0_f32, |max, s| max.max(s.abs()));
            assert!(
                loudest <= PEAK * 0.7 + f32::EPSILON,
                "{rarity:?} peaks at {loudest}"
            );
        }
    }

    #[test]
    fn the_score_keeps_its_length_at_a_devices_rate() {
        let score = vec![0.5; RATE];
        assert_eq!(resample(&score, 44_100, 1.0).len(), 44_100);
        let quiet = resample(&score, RATE, 0.5);
        assert!((quiet[100] - 0.25).abs() < 0.001, "playback volume applies");
    }
}
