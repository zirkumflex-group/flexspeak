//! The sound of a card being opened: one buffer for each opening, synthesised here, so no audio file
//! ships. It has its own output stream because the voice engine's only exists on a server, and a
//! can gets opened whether or not you're connected.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use flexspeak_synth::{Mix, Pouring, Voice};

use crate::audio::{DeviceChoice, RATE};
use crate::monster::clues::{COLOUR_MS, GUSH_MS, Pour, drop_lands, hoops};
use crate::monster::{self, Beat, Rarity, Reveal, flavours};

/// The loudest the mix may get, well under a voice call's level.
const PEAK: f32 = 0.28;
/// A skipped reveal's sound fades this fast instead of clicking off.
const FADE_SECONDS: f32 = 0.03;

/// The note a colour is called out with: its place around the colour wheel on a scale where any
/// two notes go together. A grey has the lowest.
fn note_of(colour: u32) -> u8 {
    const SCALE: [u8; 9] = [64, 67, 69, 72, 74, 76, 79, 81, 84];
    let [_, r, g, b] = colour.to_be_bytes().map(f32::from);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let range = most - least;
    if range < most * 0.25 {
        return SCALE[0];
    }
    let sixth = if most == r {
        ((g - b) / range).rem_euclid(6.0)
    } else if most == g {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    SCALE[1 + (sixth / 6.0 * 8.0) as usize % 8]
}

/// How the liquid sounds as it tells which line the flavour is of: each has a rhythm of its
/// own, which goes with how it moves in `ui::opening::pours`.
fn pour(mix: &mut Mix, pour: Pour, until_ms: usize) {
    let pouring = Pouring {
        until_ms,
        quieter_ms: hoops(Rarity::Common)[0] as usize,
    };
    match pour {
        Pour::Fountains => mix.fountains(pouring),
        Pour::Bubbles => mix.bubbles(pouring),
        Pour::Gushes => mix.gushes(pouring, GUSH_MS as usize),
        Pour::Swirl => mix.swirl(pouring),
        Pour::Rain => mix.rain(pouring),
        Pour::Curtain => mix.curtain(pouring),
        Pour::Threads => mix.threads(pouring),
        Pour::Blob => mix.blob(pouring),
    }
}

/// How long before the mouth gives the tab clicks on its way up.
const TAB_CLICK_MS: usize = 110;
/// The note of each hoop.
const HOOP_NOTES: [u8; 5] = [72, 76, 79, 84, 88];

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

/// The sound of an opening from its start. It follows the clues and the beats: the pour of the
/// flavour's line, two notes for its colours, a heartbeat and a bell with each hoop, a drop on
/// the lid of a first card, the crack, the drink rising and gathering, and the card's own figure
/// as it shows. Like the picture it tells nothing before its clue.
pub fn render(reveal: &Reveal) -> Vec<f32> {
    let rarity = reveal.rarity;
    let flavour = &flavours()[reveal.flavour.min(flavours().len() - 1)];
    let begins = |beat: Beat| beat.begins(rarity) as usize;
    let (hush, burst, card) = (begins(Beat::Hush), begins(Beat::Burst), begins(Beat::Card));
    let size = [0.35, 0.5, 0.65, 0.85, 1.0][rarity.index()];
    let mut mix = Mix::default();
    pour(&mut mix, Pour::of(flavour.line), hush);
    let [_, main, _, second] = flavour.palette;
    mix.run(
        COLOUR_MS as usize,
        Voice::Bell,
        &[note_of(main), note_of(second)],
        110,
        0.055,
    );
    for (hoop, at) in hoops(rarity).iter().enumerate() {
        let at = *at as usize;
        mix.thud(at, 0.13 + 0.02 * hoop as f32);
        mix.note(at, Voice::Glass, HOOP_NOTES[hoop], 0.0, 0.10);
    }
    if reveal.first {
        let lands = drop_lands(rarity) as usize;
        mix.drop(lands, 1150.0, 0.20);
        mix.note(lands, Voice::Glass, 96, 0.0, 0.07);
    }
    mix.click(burst - TAB_CLICK_MS, 0.05);
    mix.crack(burst, (400.0 + 900.0 * size) as usize, 0.09);
    mix.thud(burst, 0.10 + 0.14 * size);
    mix.burst(burst, (350.0 + 500.0 * size) as usize, size);
    let splashed = (300.0 + 500.0 * size) as usize;
    mix.patter(burst + 60, splashed, (60.0 * size) as usize, 0.035);
    if rarity > Rarity::Common {
        // The drink rises, gathers into the card, and runs off it.
        let gather = burst + monster::gather_ms(rarity) as usize;
        mix.rise(gather - 280, 420, size);
        mix.gather(gather, card - gather);
        mix.patter(card, 500, 24, 0.03);
        let drip = card + (Beat::Card.millis(rarity) - monster::DRIP_MS) as usize;
        mix.patter(drip, 450, 18, 0.03);
    }
    payoff(&mut mix, card, rarity, 1.0);
    mix.finish(PEAK)
}

/// The short sound of a card nobody watches being opened: someone else's, or your own with
/// animations off. The can cracks, then the card pays out as in the reveal, but quieter.
pub fn chime(rarity: Rarity) -> Vec<f32> {
    let mut mix = Mix::default();
    mix.crack(0, 340, 0.07);
    payoff(&mut mix, 60, rarity, 0.85);
    let mut samples = mix.finish(PEAK);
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

/// Starts a card's sound at the beat its opening is at, on the chosen output. It plays on its own thread,
/// so the window never waits for the audio device.
pub fn play(reveal: &Reveal, output: Option<DeviceChoice>, volume_percent: u8) -> Playing {
    let score = from_beat(render(reveal), reveal.rarity, reveal.beat);
    play_score(score, output, volume_percent)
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

    fn sound(flavour: &str, rarity: Rarity, first: bool) -> Vec<f32> {
        render(&Reveal::of(flavour, rarity, first))
    }

    /// One flavour of each line.
    const LINES: [&str; 8] = [
        "original",
        "ultra-white",
        "mango-loco",
        "java-mean-bean",
        "rehab-peach",
        "reserve-watermelon",
        "espresso-milk",
        "other",
    ];

    fn ms(ms: u32) -> usize {
        ms as usize * RATE / 1000
    }

    #[test]
    fn every_reveal_sound_stays_quiet_enough_and_has_something_in_it() {
        for (flavour, rarity) in LINES.iter().flat_map(|f| Rarity::ALL.map(|r| (f, r))) {
            let samples = sound(flavour, rarity, true);
            let loudest = samples.iter().fold(0.0_f32, |max, s| max.max(s.abs()));
            assert!(loudest > 0.01, "{flavour} {rarity:?}");
            assert!(
                loudest <= PEAK + f32::EPSILON,
                "{flavour} {rarity:?} peaks at {loudest}"
            );
        }
    }

    #[test]
    fn a_rarer_card_sounds_longer_and_no_sound_overstays_much() {
        let length = |rarity| sound("original", rarity, false).len();
        for pair in Rarity::ALL.windows(2) {
            assert!(length(pair[0]) < length(pair[1]), "{pair:?}");
        }
        for rarity in Rarity::ALL {
            let seconds = length(rarity) as f32 / RATE as f32;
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
            let whole = sound("original", rarity, true);
            let rest = from_beat(whole.clone(), rarity, Beat::Card);
            let skipped = ms(Beat::Card.begins(rarity));
            assert_eq!(rest.len(), whole.len() - skipped);
            assert_eq!(rest[0], 0.0, "it starts without a click");
            assert_eq!(rest.last(), whole.last());
            assert_eq!(from_beat(whole.clone(), rarity, Beat::Clues), whole);
        }
    }

    #[test]
    fn nothing_is_heard_before_its_clue() {
        for flavour in LINES {
            let known = Rarity::ALL.map(|rarity| sound(flavour, rarity, false));
            // The rarity, until the can holds still or the next hoop comes.
            for (rarity, sound) in Rarity::ALL.into_iter().zip(&known).take(4) {
                let same = ms(Beat::Hush.begins(rarity));
                assert!(sound[..same] == known[4][..same], "{flavour} {rarity:?}");
            }
            // Whether it is the first of its card, until the drop lands.
            for rarity in [Rarity::Common, Rarity::Legendary] {
                let lands = ms(drop_lands(rarity));
                let (new, known) = (sound(flavour, rarity, true), &known[rarity.index()]);
                assert!(new[..lands] == known[..lands], "{flavour} {rarity:?}");
                assert!(new[lands..] != known[lands..], "{flavour} {rarity:?}");
            }
        }
        // The flavour within its line, until its colours come.
        let (one, other) = ("ultra-white", "ultra-gold");
        let [one, other] = [one, other].map(|f| sound(f, Rarity::Rare, false));
        assert!(one[..ms(COLOUR_MS)] == other[..ms(COLOUR_MS)]);
        assert!(one != other);
    }

    #[test]
    fn every_line_is_heard_and_sounds_unlike_the_others() {
        let level =
            |part: &[f32]| (part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32).sqrt();
        let sounds = LINES.map(|flavour| (flavour, sound(flavour, Rarity::Rare, false)));
        for (flavour, own) in &sounds {
            let poured = level(&own[..ms(COLOUR_MS)]);
            assert!(poured > 0.004, "{flavour} pours silently: {poured}");
            let burst = ms(Beat::Burst.begins(Rarity::Rare));
            assert!(level(&own[burst..burst + ms(200)]) > poured, "{flavour}");
            for (_, other) in sounds.iter().filter(|(other, _)| other != flavour) {
                assert!(own[..ms(COLOUR_MS)] != other[..ms(COLOUR_MS)]);
            }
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
