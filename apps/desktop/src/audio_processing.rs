//! What your voice goes through before it is sent: noise suppression, echo cancellation and
//! automatic gain, all of them WebRTC's (`native_audio`).

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use nnnoiseless::DenoiseState;

use crate::voice_levels::MicTaps;
use serde::{Deserialize, Serialize};

/// WebRTC processing (standard noise suppression, gain, echo cancellation) needs the bundled
/// native library. Strong noise suppression is pure Rust and works everywhere.
pub const AVAILABLE: bool = cfg!(any(target_os = "macos", target_os = "windows"));
pub const SAMPLES: usize = 480;
const _: () = assert!(SAMPLES == DenoiseState::FRAME_SIZE);
const RATE: u32 = 48_000;
/// What plays the sound doesn't say when, which finding an echo takes.
pub const NO_ECHO_CANCELLATION: &str = "Echo cancellation doesn't work with these headphones or \
                                        speakers. Turn it off or choose others.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(i32)]
pub enum SuppressionLevel {
    Low = 0,
    #[default]
    Moderate = 1,
    High = 2,
    VeryHigh = 3,
}
impl SuppressionLevel {
    pub const ALL: [Self; 4] = [Self::Low, Self::Moderate, Self::High, Self::VeryHigh];
}
impl fmt::Display for SuppressionLevel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Low => "Low",
            Self::Moderate => "Moderate",
            Self::High => "High",
            Self::VeryHigh => "Very high",
        })
    }
}

/// What takes the noise out of your microphone. One at a time: both in a row take more of the
/// voice with them than the strong one alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suppression {
    Off,
    /// WebRTC's suppressor, at a chosen level: steady noise, for little work.
    Standard,
    /// RNNoise: also keyboard clicks and other clatter. The counterpart of TeamSpeak's typing
    /// suppression.
    Strong,
}
impl Suppression {
    pub const ALL: [Self; 3] = [Self::Off, Self::Standard, Self::Strong];

    /// Whether this computer can run it.
    pub fn available(self) -> bool {
        AVAILABLE || self != Self::Standard
    }
}
impl fmt::Display for Suppression {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Off => "Off",
            Self::Standard => "Standard",
            Self::Strong => "Strong",
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// With `typing_suppression`, the one choice in [`Settings::suppression`]. They are saved
    /// as the two switches they once were, for the versions that still have those.
    pub noise_suppression: bool,
    /// How much `Suppression::Standard` takes.
    pub suppression_level: SuppressionLevel,
    pub automatic_gain: bool,
    pub echo_cancellation: bool,
    pub typing_suppression: bool,
}

impl Settings {
    /// What someone new starts with. Not the default: that is what a file leaves out, and
    /// older files leave out what was off.
    pub fn first_run() -> Self {
        Self {
            automatic_gain: AVAILABLE,
            ..Self::default()
        }
        .with_suppression(Suppression::Strong)
    }

    pub fn suppression(self) -> Suppression {
        match (self.typing_suppression, self.noise_suppression) {
            (true, _) => Suppression::Strong,
            (false, true) => Suppression::Standard,
            (false, false) => Suppression::Off,
        }
    }

    /// These settings with another suppressor. Strong turns both old switches on: where they
    /// are still two, automatic gain needs WebRTC's to raise a quiet voice over noise.
    pub fn with_suppression(self, suppression: Suppression) -> Self {
        Self {
            typing_suppression: suppression == Suppression::Strong,
            noise_suppression: AVAILABLE && suppression != Suppression::Off,
            ..self
        }
    }

    pub fn enabled(self) -> bool {
        self.webrtc() || self.suppression() == Suppression::Strong
    }

    /// Whether any stage needs the native WebRTC library.
    fn webrtc(self) -> bool {
        self.suppression() == Suppression::Standard || self.automatic_gain || self.echo_cancellation
    }

    pub fn for_session(self, local_test: bool) -> Self {
        if !AVAILABLE {
            return Self {
                typing_suppression: self.typing_suppression,
                ..Self::default()
            };
        }
        Self {
            echo_cancellation: self.echo_cancellation && !local_test,
            ..self
        }
    }
}

/// What echo cancellation reports about itself, each value only when it has one.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct EchoStats {
    /// Echo return loss, dB: how much quieter the echo is than playback.
    pub erl: Option<f64>,
    /// Echo return loss enhancement, dB: how much echo cancellation removed.
    pub erle: Option<f64>,
    /// The playback-to-microphone delay it estimates.
    pub delay_ms: Option<i32>,
    /// What went into and came out of it since the last read.
    pub energy: EchoEnergy,
}

/// Energy of your microphone into and out of echo cancellation, below 1 kHz, 1-4 kHz and above
/// 4 kHz, while its output is sent. Their ratio is what it took away, in each band.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct EchoEnergy {
    pub before: [f64; 3],
    pub after: [f64; 3],
}

impl EchoEnergy {
    pub fn add(&mut self, other: Self) {
        for band in 0..3 {
            self.before[band] += other.before[band];
            self.after[band] += other.after[band];
        }
    }

    /// Decibels per band out against in, low/mid/high as in "-0.1/-3.2/-24.5", with "-" for a
    /// band that had next to nothing going in. `None` when nothing was measured.
    pub fn gain(&self) -> Option<String> {
        if self.before.iter().all(|energy| *energy <= 0.0) {
            return None;
        }
        let band = |band: usize| {
            // About -90 dBFS over a second of the 16 kHz bands: silence, not a voice.
            if self.before[band] < 1e-5 {
                return "-".to_owned();
            }
            let gain = 10.0 * (self.after[band].max(1e-12) / self.before[band]).log10();
            format!("{gain:.1}")
        };
        Some(format!("{}/{}/{}", band(0), band(1), band(2)))
    }
}

/// Runs RNNoise on one block in place and returns how likely it is speech, from 0 to 1. It
/// expects 16-bit-range samples. The audio comes out a block later than its likelihood.
fn denoise(state: &mut DenoiseState, block: &mut [f32; SAMPLES]) -> f32 {
    let input = block.map(|sample| sample * 32768.0);
    let speech = state.process_frame(block, &input);
    for sample in block.iter_mut() {
        *sample = (*sample / 32768.0).clamp(-1.0, 1.0);
    }
    speech
}

/// Your microphone after processing, on its way to the voice gate.
#[derive(Debug, Default)]
pub struct Processed {
    pub samples: VecDeque<f32>,
    /// How likely each block of `samples` is speech. Empty unless RNNoise ran, which works it
    /// out on the way.
    speech: VecDeque<f32>,
}

impl Processed {
    pub fn clear(&mut self) {
        self.samples.clear();
        self.speech.clear();
    }

    /// The next frame, once it is complete, and how likely it is speech when that is known.
    pub fn frame<const N: usize>(&mut self) -> Option<([f32; N], Option<f32>)> {
        if self.samples.len() < N {
            return None;
        }
        let mut frame = [0.0; N];
        for (sample, processed) in frame.iter_mut().zip(self.samples.drain(..N)) {
            *sample = processed;
        }
        let blocks = (N / SAMPLES).min(self.speech.len());
        Some((frame, self.speech.drain(..blocks).reduce(f32::max)))
    }
}

/// What automatic gain has settled at. WebRTC doesn't say, so it is read off the level going in
/// and coming out. It moves with every loud or quiet word, by 5 dB and more after a shout, so
/// this is its average over the last minute of speech and not where it happens to stand.
#[derive(Default)]
struct GainMeter {
    db: f32,
    blocks: usize,
}

impl GainMeter {
    /// Blocks of speech the gain takes to settle: three seconds, which the average leaves out.
    const SETTLED: usize = 300;
    /// Blocks the average then needs before it is worth keeping: five seconds, so one shout in a
    /// short session is not all there is to it.
    const ENOUGH: usize = 500;
    /// Blocks the average goes back over: a minute.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    const MINUTE: usize = 6_000;

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn add(&mut self, before: &[f32; SAMPLES], after: &[f32; SAMPLES]) {
        let power =
            |block: &[f32; SAMPLES]| block.iter().map(|x| x * x).sum::<f32>() / SAMPLES as f32;
        let (before, power) = (power(before), power(after));
        let peak = after.iter().fold(0.0_f32, |peak, x| peak.max(x.abs()));
        // Between -32 and about -12 dBFS out: a voice, which the gain brings to some -20, and
        // not the noise it keeps below -50 nor peaks its limiter held down.
        if before > 0.0 && power > 6e-4 && peak < 0.7 {
            let now = 10.0 * (power / before).log10();
            self.blocks += 1;
            let counted = self.blocks.saturating_sub(Self::SETTLED);
            self.db += (now - self.db) / counted.clamp(1, Self::MINUTE) as f32;
        }
    }

    fn settled(&self) -> Option<f32> {
        (self.blocks >= Self::SETTLED + Self::ENOUGH).then_some(self.db)
    }
}

/// What automatic gain settled at for each microphone, by device id, so the next time it opens
/// your first words are at the right level. It is this computer's: the app keeps it in a file
/// beside the settings, and it never travels with the account.
#[derive(Default)]
pub struct Gains {
    learned: Mutex<BTreeMap<String, f32>>,
    changed: AtomicBool,
}

/// The app's one set, noted by the thread the microphone runs on.
pub static GAINS: Gains = Gains {
    learned: Mutex::new(BTreeMap::new()),
    changed: AtomicBool::new(false),
};

impl Gains {
    /// WebRTC's own start, for a microphone not heard before.
    const UNKNOWN: f32 = 15.0;
    /// A little under what was learned: too quiet for a moment is kinder than too loud, and the
    /// gain makes this up in half a second at a normal voice.
    const CAUTION: f32 = 2.0;
    /// Changes smaller than this aren't worth writing down: a voice moves this much by itself.
    const WORTH: f32 = 2.0;

    /// The gain to start `device` with.
    pub fn start(&self, device: &str) -> f32 {
        let learned = self.learned.lock().unwrap().get(device).copied();
        learned.map_or(Self::UNKNOWN, |db| (db - Self::CAUTION).clamp(0.0, 40.0))
    }

    pub fn note(&self, device: &str, db: f32) {
        let mut learned = self.learned.lock().unwrap();
        let known = learned.get(device);
        if device.is_empty() || known.is_some_and(|known| (known - db).abs() < Self::WORTH) {
            return;
        }
        learned.insert(device.to_owned(), (db * 10.0).round() / 10.0);
        self.changed.store(true, Ordering::Release);
    }

    /// The file they are kept in, beside the settings file at `settings`.
    pub fn path(settings: &Path) -> PathBuf {
        settings.with_file_name("microphone-gain.json")
    }

    /// Reads the file. Without a good one every microphone starts as if it were new.
    pub fn load(&self, path: &Path) {
        let read = std::fs::read(path).ok();
        if let Some(saved) = read.and_then(|json| serde_json::from_slice(&json).ok()) {
            self.restore(saved);
        }
    }

    pub fn save(path: &Path, learned: &BTreeMap<String, f32>) -> std::io::Result<()> {
        std::fs::write(path, serde_json::to_vec(learned)?)
    }

    /// Takes what was saved before, under anything already learned.
    fn restore(&self, saved: BTreeMap<String, f32>) {
        let mut learned = self.learned.lock().unwrap();
        for (device, db) in saved {
            if db.is_finite() {
                learned.entry(device).or_insert(db);
            }
        }
    }

    /// Everything learned, when that has changed since it was last asked for.
    pub fn unsaved(&self) -> Option<BTreeMap<String, f32>> {
        self.changed
            .swap(false, Ordering::AcqRel)
            .then(|| self.learned.lock().unwrap().clone())
    }
}

#[derive(Clone, Copy)]
pub struct Timed<T> {
    pub value: T,
    pub at: Option<Instant>,
}

pub fn sample_time(at: Option<Instant>, offset: usize, rate: u32) -> Option<Instant> {
    at.and_then(|at| at.checked_add(Duration::from_secs_f64(offset as f64 / rate as f64)))
}

/// Map each stream independently: CPAL does not guarantee a shared clock origin.
pub fn callback_time(
    event: cpal::StreamInstant,
    callback: cpal::StreamInstant,
    now: Instant,
) -> Option<Instant> {
    if let Some(offset) = event.checked_duration_since(callback) {
        (offset <= Duration::from_millis(500))
            .then(|| now.checked_add(offset))
            .flatten()
    } else {
        let offset = callback.checked_duration_since(event)?;
        (offset <= Duration::from_millis(500))
            .then(|| now.checked_sub(offset))
            .flatten()
    }
}

pub(crate) fn pcm16(sample: f32) -> i16 {
    if sample.is_finite() {
        (sample.clamp(-1.0, 1.0) * 32768.0).round() as i16
    } else {
        0
    }
}

/// A sample inside full scale, and silence for one that is no number.
fn bounded(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

fn signed_ms(later: Instant, earlier: Instant) -> f64 {
    if later >= earlier {
        later.duration_since(earlier).as_secs_f64() * 1000.0
    } else {
        -earlier.duration_since(later).as_secs_f64() * 1000.0
    }
}

pub struct Processor {
    settings: Settings,
    capture: [f32; SAMPLES],
    capture_len: usize,
    captured_at: Option<Instant>,
    render: [i16; SAMPLES * 2],
    render_len: usize,
    rendered_at: Option<Instant>,
    reference: Option<(Instant, Instant)>,
    /// Since when it has been waiting for the first playback to compare the microphone with.
    waiting: Option<Instant>,
    /// Whether what comes out is thrown away (muted, or push-to-talk released). Capture is
    /// still processed then, as WebRTC's own send path does, so echo cancellation keeps seeing
    /// both directions and has nothing to catch up on when the microphone opens.
    output_muted: bool,
    /// The stages in order: the high pass, echo cancellation and standard suppression, then
    /// strong suppression, then gain. Echo cancellation sees the unaltered microphone, and the
    /// gain what is left of the noise, which it won't raise a voice against.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    front: Option<crate::native_audio::Apm>,
    rnnoise: Option<Box<DenoiseState<'static>>>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    gain: Option<crate::native_audio::Apm>,
    gained: GainMeter,
}

impl Processor {
    #[cfg(test)]
    pub fn new(settings: Settings) -> Result<Self> {
        Self::starting_at(settings, Gains::UNKNOWN)
    }

    /// A processor whose automatic gain starts at `gain_db`.
    pub fn starting_at(settings: Settings, gain_db: f32) -> Result<Self> {
        ensure!(
            AVAILABLE || !settings.webrtc(),
            "Noise suppression, automatic gain and echo cancellation are available on Mac and Windows"
        );
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let front = settings.echo_cancellation || settings.suppression() == Suppression::Standard;
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = gain_db;
        Ok(Self {
            settings,
            capture: [0.0; SAMPLES],
            capture_len: 0,
            captured_at: None,
            render: [0; SAMPLES * 2],
            render_len: 0,
            rendered_at: None,
            reference: None,
            waiting: Some(Instant::now()),
            output_muted: false,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            front: front
                .then(|| {
                    let level = settings.suppression_level;
                    let standard = settings.suppression() == Suppression::Standard;
                    let echo = settings.echo_cancellation;
                    crate::native_audio::Apm::front(echo, standard.then_some(level))
                })
                .transpose()?,
            rnnoise: (settings.suppression() == Suppression::Strong).then(DenoiseState::new),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            gain: settings
                .automatic_gain
                .then(|| crate::native_audio::Apm::gain(!front, gain_db))
                .transpose()?,
            gained: GainMeter::default(),
        })
    }

    /// What automatic gain has settled at for this microphone, once enough was said.
    pub fn settled_gain(&self) -> Option<f32> {
        self.gained.settled()
    }

    /// Tells the processor whether its output is sent. It keeps processing either way.
    pub fn set_output_muted(&mut self, muted: bool) -> Result<()> {
        self.output_muted = muted;
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        for apm in self.front.iter_mut().chain(&mut self.gain) {
            apm.set_output_muted(muted)?;
        }
        Ok(())
    }

    /// Echo cancellation's own figures, when it is on.
    pub fn echo_stats(&mut self) -> Option<EchoStats> {
        if !self.echo_enabled() {
            return None;
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        return self.front.as_mut().and_then(|apm| apm.stats());
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        None
    }

    /// Drops the audio and timing held between frames and keeps the processors themselves, so
    /// it costs nothing and what they have learned about the room and the voice stays.
    pub fn clear(&mut self) {
        self.capture_len = 0;
        self.captured_at = None;
        self.waiting = Some(Instant::now());
        self.realign();
    }

    /// Lets echo cancellation find its timing again, after audio went missing on either side,
    /// without holding up the microphone.
    pub fn realign(&mut self) {
        self.render_len = 0;
        self.rendered_at = None;
        self.reference = None;
    }

    pub fn echo_enabled(&self) -> bool {
        self.settings.echo_cancellation
    }

    pub fn render(
        &mut self,
        channels: &[Vec<f32>],
        count: usize,
        at: Option<Instant>,
    ) -> Result<()> {
        if !self.echo_enabled() {
            return Ok(());
        }
        ensure!(at.is_some(), crate::audio::Advice(NO_ECHO_CANCELLATION));
        for (i, (&left, &right)) in channels[0].iter().zip(&channels[1]).take(count).enumerate() {
            if self.render_len == 0 {
                self.rendered_at = sample_time(at, i, RATE);
            }
            self.render[self.render_len * 2] = pcm16(left);
            self.render[self.render_len * 2 + 1] = pcm16(right);
            self.render_len += 1;
            if self.render_len == SAMPLES {
                let analyzed = Instant::now();
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                self.front
                    .as_mut()
                    .unwrap()
                    .render(&mut self.render)
                    .map_err(|error| {
                        anyhow::anyhow!("Echo reference processing failed: {error}")
                    })?;
                self.reference = self.rendered_at.map(|played| (played, analyzed));
                self.waiting = None;
                self.render_len = 0;
            }
        }
        Ok(())
    }

    /// The playback-to-microphone delay to hint to echo cancellation, or `None` to let it find
    /// the delay itself. The hint only speeds it up: some devices, wireless headsets in
    /// particular, report timestamps that put it out of range, and that must not stop the
    /// microphone or the connection.
    fn delay(&self, captured: Option<Instant>, now: Instant) -> Option<i32> {
        let captured = captured.filter(|captured| {
            *captured <= now && now.duration_since(*captured) <= Duration::from_millis(500)
        })?;
        let (played, analyzed) = self.reference?;
        if now.saturating_duration_since(analyzed) > Duration::from_millis(250) {
            return None;
        }
        let delay = signed_ms(played, analyzed) + signed_ms(now, captured);
        (0.0..=500.0).contains(&delay).then(|| delay.round() as i32)
    }

    /// Processes microphone audio into `output`. `taps`, when measuring, gets the audio as it
    /// comes in, with the echo and noise out of it, and as it leaves.
    pub fn capture(
        &mut self,
        samples: &[f32],
        at: Option<Instant>,
        output: &mut Processed,
        mut taps: Option<&mut MicTaps>,
    ) -> Result<()> {
        if !self.settings.enabled() {
            if let Some(taps) = taps {
                taps.captured.add(samples);
                taps.processed.add(samples);
                taps.sent.add(samples);
            }
            output.samples.extend(samples.iter().copied());
            return Ok(());
        }
        for (index, &sample) in samples.iter().enumerate() {
            if self.capture_len == 0 {
                self.captured_at = sample_time(at, index, RATE);
            }
            self.capture[self.capture_len] = sample;
            self.capture_len += 1;
            if self.capture_len == SAMPLES {
                self.capture_len = 0;
                let delay = if self.echo_enabled() {
                    let now = Instant::now();
                    // Discard startup capture until the first playback reference arrives.
                    if self.waiting.is_some_and(|since| {
                        now.saturating_duration_since(since) <= Duration::from_millis(500)
                    }) {
                        continue;
                    }
                    let delay = self.delay(self.captured_at, now);
                    if delay.is_none() {
                        tracing::trace!("Echo delay unknown; echo cancellation estimates it");
                    }
                    delay
                } else {
                    None
                };
                if let Some(taps) = taps.as_deref_mut() {
                    taps.captured.add(&self.capture);
                }
                let mut block = self.capture.map(bounded);
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                if let Some(apm) = self.front.as_mut() {
                    apm.capture(&mut block, delay).map_err(|error| {
                        anyhow::anyhow!("Microphone processing failed: {error}")
                    })?;
                }
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                let _ = delay;
                let speech = self
                    .rnnoise
                    .as_mut()
                    .map(|state| denoise(state, &mut block));
                if let Some(taps) = taps.as_deref_mut() {
                    taps.processed.add(&block);
                }
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                if let Some(apm) = self.gain.as_mut() {
                    let before = block;
                    apm.capture(&mut block, None).map_err(|error| {
                        anyhow::anyhow!("Microphone processing failed: {error}")
                    })?;
                    block = block.map(bounded);
                    if !self.output_muted {
                        self.gained.add(&before, &block);
                    }
                }
                if let Some(taps) = taps.as_deref_mut() {
                    taps.sent.add(&block);
                }
                output.samples.extend(block);
                output.speech.extend(speech);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "audio_processing/tests.rs"]
mod tests;
