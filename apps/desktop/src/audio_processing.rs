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
/// your first words are at the right level. It is this computer's: `main.rs` keeps it in a file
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
        ensure!(
            at.is_some(),
            "Echo cancellation cannot read playback timing. Disable it or choose another playback device."
        );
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
mod tests {
    #[test]
    fn echo_gain_reads_per_band_and_leaves_out_silent_bands() {
        let mut energy = EchoEnergy::default();
        assert_eq!(energy.gain(), None);
        energy.add(EchoEnergy {
            before: [1.0, 0.5, 0.0],
            after: [1.0, 0.25, 0.0],
        });
        energy.add(EchoEnergy {
            before: [1.0, 0.5, 1e-6],
            after: [1.0, 0.25, 0.0],
        });
        assert_eq!(energy.gain().as_deref(), Some("0.0/-3.0/-"));
        energy.before[2] = 1.0;
        energy.after[2] = 0.0;
        assert_eq!(energy.gain().as_deref(), Some("0.0/-3.0/-120.0"));
    }

    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn defaults_bypass_without_quantization_and_local_test_keeps_echo_off() -> Result<()> {
        let mut processor = Processor::new(Settings::default())?;
        let input = [0.000_001, -0.0, -0.321_987, 1.0];
        let mut output = Processed::default();
        processor.capture(&input[..1], None, &mut output, None)?;
        processor.capture(&input[1..], None, &mut output, None)?;
        assert_eq!(
            output
                .samples
                .into_iter()
                .map(f32::to_bits)
                .collect::<Vec<_>>(),
            input.map(f32::to_bits)
        );
        let selected = Settings {
            noise_suppression: true,
            automatic_gain: true,
            echo_cancellation: true,
            ..Settings::default()
        };
        let local = selected.for_session(true);
        assert!(!local.echo_cancellation);
        assert_eq!(local.noise_suppression, AVAILABLE);
        assert_eq!(local.automatic_gain, AVAILABLE);
        assert_eq!(selected.for_session(false).echo_cancellation, AVAILABLE);
        assert_eq!(pcm16(-1.0), i16::MIN);
        assert_eq!(pcm16(1.0), i16::MAX);
        assert_eq!(pcm16(0.5), 16384);
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(pcm16(invalid), 0);
        }
        Ok(())
    }

    #[test]
    fn callback_timing_maps_independent_origins_and_rejects_implausible_latency() {
        let now = Instant::now();
        let stamp = |milliseconds| cpal::StreamInstant::from_millis(milliseconds);
        assert_eq!(
            callback_time(stamp(990), stamp(1000), now),
            Some(now - Duration::from_millis(10))
        );
        assert_eq!(
            callback_time(stamp(90_020), stamp(90_000), now),
            Some(now + Duration::from_millis(20))
        );
        assert!(callback_time(stamp(0), stamp(501), now).is_none());
        assert!(callback_time(stamp(1501), stamp(1000), now).is_none());
        assert_eq!(
            sample_time(Some(now), 441, 44_100),
            Some(now + Duration::from_millis(10))
        );
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn native_processing_handles_irregular_chunks_and_clearing_discards_partial_speech()
    -> Result<()> {
        let settings = Settings {
            noise_suppression: true,
            automatic_gain: true,
            ..Settings::default()
        };
        let mut processor = Processor::new(settings)?;
        let mut whole = Processor::new(settings)?;
        let input: Vec<_> = (0..SAMPLES * 8)
            .map(|i| (i as f32 * 0.0576).sin() * 0.2)
            .collect();
        let mut expected = Processed::default();
        whole.capture(&input, None, &mut expected, None)?;
        let mut output = Processed::default();
        for chunk in input.chunks(137) {
            processor.capture(chunk, None, &mut output, None)?;
        }
        assert_eq!(output.samples, expected.samples);
        assert_eq!(output.samples.len(), input.len());
        assert!(
            output
                .samples
                .iter()
                .all(|sample| sample.is_finite() && sample.abs() <= 1.0)
        );
        assert!(output.samples.iter().any(|sample| sample.abs() > 0.001));
        processor.capture(&[0.8; 123], None, &mut output, None)?;
        processor.clear();
        output.clear();
        processor.capture(&[0.0; SAMPLES - 1], None, &mut output, None)?;
        assert!(output.samples.is_empty());
        processor.capture(&[0.0], None, &mut output, None)?;
        assert_eq!(output.samples.len(), SAMPLES);
        Ok(())
    }

    /// Deterministic low-passed noise, like a fan or rumble. RNNoise is trained on real noise
    /// and handles synthetic white noise unevenly.
    fn rumble(blocks: usize) -> Vec<f32> {
        let mut seed = 1_u32;
        let mut low = 0.0_f32;
        (0..SAMPLES * blocks)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let white = (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0;
                low = 0.97 * low + 0.03 * white;
                low * 0.08
            })
            .collect()
    }

    fn energy(samples: impl IntoIterator<Item = f32>) -> f64 {
        samples.into_iter().map(|s| f64::from(s).powi(2)).sum()
    }

    fn run(processor: &mut Processor, input: &[f32]) -> Result<Vec<f32>> {
        let mut output = Processed::default();
        for chunk in input.chunks(137) {
            processor.capture(chunk, None, &mut output, None)?;
        }
        Ok(output.samples.into())
    }

    #[test]
    fn strong_suppression_runs_everywhere_and_quiets_noise() -> Result<()> {
        let strong = Settings {
            typing_suppression: true,
            ..Settings::default()
        };
        assert!(strong.enabled());
        assert_eq!(
            strong.for_session(true),
            strong,
            "it needs no native library"
        );
        let mut processor = Processor::new(strong)?;
        let input = rumble(300);
        let output = run(&mut processor, &input)?;
        assert_eq!(output.len(), input.len());
        let tail = 200 * SAMPLES;
        let reduction = 10.0
            * (energy(output[tail..].iter().copied()) / energy(input[tail..].iter().copied()))
                .log10();
        assert!(reduction < -10.0, "noise is reduced, got {reduction:.1} dB");
        assert!(output.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        Ok(())
    }

    /// Something like a voice, at about -18 dBFS: a gliding pitch with its overtones shaped by
    /// two resonances, in syllables of 200 ms with 100 ms between.
    fn voice(blocks: usize) -> &'static [f32] {
        // Worked out once for all tests, as long as the longest of them needs: it took most of
        // their time.
        static VOICE: std::sync::LazyLock<Vec<f32>> = std::sync::LazyLock::new(|| {
            let mut phase = 0.0_f32;
            (0..SAMPLES * 2000)
                .map(|i| {
                    let t = i as f32 / RATE as f32;
                    let pitch = 130.0 + 25.0 * (t * 7.0).sin();
                    phase = (phase + pitch / RATE as f32) % 1.0;
                    let shape = |hz: f32, at: f32, width: f32| (-((hz - at) / width).powi(2)).exp();
                    let vowel = if ((t / 0.3) as usize).is_multiple_of(2) {
                        1100.0
                    } else {
                        1900.0
                    };
                    let sum: f32 = (1..30)
                        .map(|k| {
                            let hz = k as f32 * pitch;
                            let loud =
                                shape(hz, 500.0, 300.0) + 0.5 * shape(hz, vowel, 300.0) + 0.02;
                            loud * (TAU * phase * k as f32).sin()
                        })
                        .sum();
                    let within = (t % 0.3) / 0.2;
                    let envelope = if within < 1.0 {
                        (within * std::f32::consts::PI).sin()
                    } else {
                        0.0
                    };
                    0.14 * sum * envelope
                })
                .collect()
        });
        &VOICE[..SAMPLES * blocks]
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn decibels(samples: &[f32]) -> f64 {
        10.0 * (energy(samples.iter().copied()) / samples.len() as f64 + 1e-20).log10()
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn scaled(samples: &[f32], db: f32) -> Vec<f32> {
        let gain = 10.0_f32.powf(db / 20.0);
        samples.iter().map(|sample| sample * gain).collect()
    }

    #[test]
    fn the_two_saved_switches_make_one_choice() {
        let saved = |noise_suppression, typing_suppression| Settings {
            noise_suppression,
            typing_suppression,
            ..Settings::default()
        };
        // What the versions with two switches wrote.
        assert_eq!(saved(false, false).suppression(), Suppression::Off);
        assert_eq!(saved(true, false).suppression(), Suppression::Standard);
        assert_eq!(saved(false, true).suppression(), Suppression::Strong);
        assert_eq!(saved(true, true).suppression(), Suppression::Strong);
        let settings = Settings {
            suppression_level: SuppressionLevel::High,
            automatic_gain: true,
            ..Settings::default()
        };
        for suppression in Suppression::ALL {
            if !suppression.available() {
                continue;
            }
            let chosen = settings.with_suppression(suppression);
            assert_eq!(chosen.suppression(), suppression);
            assert_eq!(chosen.suppression_level, SuppressionLevel::High);
            assert!(chosen.automatic_gain);
            // The older versions' switches for it are off exactly when it is.
            let on = chosen.noise_suppression || chosen.typing_suppression;
            assert_eq!(on, suppression != Suppression::Off);
        }
        let first = Settings::first_run();
        assert_eq!(first.suppression(), Suppression::Strong);
        assert_eq!(first.automatic_gain, AVAILABLE);
        assert!(!first.echo_cancellation);
        assert_eq!(Settings::default().suppression(), Suppression::Off);
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn a_voice_keeps_its_highest_sounds() -> Result<()> {
        const TONES: [f32; 2] = [2_000.0, 17_000.0];
        // Short, as an "s" is short: suppression takes a steady tone for noise.
        let input: Vec<f32> = (0..SAMPLES * 300)
            .map(|i| {
                let on = f32::from(u8::from(i / SAMPLES % 30 < 10));
                let tone = |hz: f32| (i as f32 * hz / RATE as f32 % 1.0 * TAU).sin();
                on * 0.03 * TONES.map(tone).iter().sum::<f32>()
            })
            .collect();
        // How much of a tone is in it, in dB.
        let level = |samples: &[f32], hz: f32| {
            let (mut re, mut im) = (0.0_f64, 0.0_f64);
            for (i, sample) in samples.iter().enumerate() {
                let turn = i as f64 * f64::from(hz) / f64::from(RATE) % 1.0 * f64::from(TAU);
                re += f64::from(*sample) * turn.cos();
                im += f64::from(*sample) * turn.sin();
            }
            10.0 * ((re * re + im * im) / (samples.len() as f64).powi(2) + 1e-20).log10()
        };
        for settings in [
            (true, Suppression::Off, false),
            (true, Suppression::Standard, false),
            (false, Suppression::Off, true),
            (true, Suppression::Standard, true),
        ]
        .map(|(automatic_gain, suppression, echo_cancellation)| {
            Settings {
                automatic_gain,
                echo_cancellation,
                ..Settings::default()
            }
            .with_suppression(suppression)
        }) {
            let mut processor = Processor::new(settings)?;
            // No playback to wait for.
            processor.waiting = None;
            let output = run(&mut processor, &input)?;
            // One of the bursts, past what the stages delay it by.
            let burst = SAMPLES * 273..SAMPLES * 279;
            let [middle, high] = TONES
                .map(|hz| level(&output[burst.clone()], hz) - level(&input[burst.clone()], hz));
            assert!(
                high > middle - 6.0,
                "17 kHz comes out at {high:.1} dB and 2 kHz at {middle:.1} with {settings:?}"
            );
        }
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn gain_comes_after_the_noise_is_gone_and_so_still_raises_a_quiet_voice() -> Result<()> {
        // A voice at -34 dBFS beside a fan at -44: gain won't raise that noise with it.
        let speech = scaled(voice(1000), -16.0);
        let fan = scaled(&rumble(1000), -44.0 - decibels(&rumble(1000)) as f32);
        let input: Vec<f32> = speech.iter().zip(&fan).map(|(s, f)| s + f).collect();
        let raised = |settings: Settings| -> Result<f64> {
            let output = run(&mut Processor::new(settings)?, &input)?;
            Ok(decibels(&output[SAMPLES * 700..]) - decibels(&input[SAMPLES * 700..]))
        };
        let gain = Settings {
            automatic_gain: true,
            ..Settings::default()
        };
        let strong = raised(Settings {
            typing_suppression: true,
            ..gain
        })?;
        let alone = raised(gain)?;
        assert!(strong > 8.0, "raised by {strong:.1} dB");
        assert!(alone < 4.0, "without suppression by {alone:.1} dB");
        Ok(())
    }

    #[test]
    fn strong_suppression_says_how_likely_each_frame_is_speech() -> Result<()> {
        let strong = Settings {
            typing_suppression: true,
            ..Settings::default()
        };
        let likely = |input: &[f32]| -> Result<Vec<Option<f32>>> {
            let mut processor = Processor::new(strong)?;
            let mut output = Processed::default();
            let mut likely = Vec::new();
            for chunk in input.chunks(700) {
                processor.capture(chunk, None, &mut output, None)?;
                while let Some((_, speech)) = output.frame::<{ SAMPLES * 2 }>() {
                    likely.push(speech);
                }
            }
            Ok(likely)
        };
        let speech = likely(voice(300))?;
        assert_eq!(speech.len(), 150);
        let sure =
            |likely: &[Option<f32>]| likely.iter().filter(|likely| likely.unwrap() > 0.8).count();
        assert!(sure(&speech) > 75, "{speech:?}");
        assert_eq!(sure(&likely(&rumble(300))?[25..]), 0);

        // The higher of a frame's two blocks counts, and without RNNoise there is none.
        let mut processed = Processed::default();
        processed.samples.extend([0.0; SAMPLES * 3]);
        processed.speech.extend([0.1, 0.9, 0.2]);
        assert_eq!(processed.frame::<{ SAMPLES * 2 }>().unwrap().1, Some(0.9));
        assert!(processed.frame::<{ SAMPLES * 2 }>().is_none());
        processed.samples.extend([0.0; SAMPLES]);
        processed.speech.push_back(0.3);
        assert_eq!(processed.frame::<{ SAMPLES * 2 }>().unwrap().1, Some(0.3));
        processed.samples.extend([0.0; SAMPLES * 2]);
        assert_eq!(processed.frame::<{ SAMPLES * 2 }>().unwrap().1, None);
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn a_known_microphone_starts_at_the_gain_it_settled_at() -> Result<()> {
        let settings = Settings {
            automatic_gain: true,
            ..Settings::default()
        };
        for level in [-28.0, -10.0, 0.0] {
            // A second of a quiet room, then twenty of speech.
            let mut input = scaled(&rumble(100), -40.0);
            input.extend(scaled(voice(2000), level));
            // The mean output level of one second, from `at` seconds of speech on.
            let second =
                |output: &[f32], at: usize| decibels(&output[(at + 1) * 48_000..][..48_000]);
            let mut processor = Processor::new(settings)?;
            assert_eq!(processor.settled_gain(), None);
            let cold = run(&mut processor, &input)?;
            let learned = processor
                .settled_gain()
                .expect("twenty seconds were spoken");
            let settled = second(&cold, 19);

            let gains = Gains::default();
            assert_eq!(gains.start("mic"), Gains::UNKNOWN);
            gains.note("mic", learned);
            let mut known = Processor::starting_at(settings, gains.start("mic"))?;
            let warm = run(&mut known, &input[..96_000])?;
            let (cold, warm) = (second(&cold, 0) - settled, second(&warm, 0) - settled);
            assert!(
                warm.abs() < 4.0 && warm.abs() + 1.0 < cold.abs(),
                "at {level} dB the first second is {warm:.1} dB off, {cold:.1} when new"
            );
        }
        // What nobody hears says nothing: WebRTC's gain stands still then.
        let mut muted = Processor::new(settings)?;
        muted.set_output_muted(true)?;
        run(&mut muted, voice(1000))?;
        assert_eq!(muted.settled_gain(), None);
        Ok(())
    }

    /// Closed just after a shout, the app remembered the gain that shout had pulled down, and the
    /// next start sent the first sentences up to 10 dB too quiet.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn one_loud_moment_is_not_what_a_microphone_settled_at() {
        let mut meter = GainMeter::default();
        let talk = |meter: &mut GainMeter, seconds: usize, db: f32| {
            let gain = 10.0_f32.powf(db / 20.0);
            for _ in 0..seconds * 100 {
                meter.add(&[0.1 / gain; SAMPLES], &[0.1; SAMPLES]);
            }
        };
        talk(&mut meter, 3, 15.0);
        // A few words and a shout say nothing yet.
        talk(&mut meter, 4, 2.0);
        assert_eq!(meter.settled(), None);
        let mut meter = GainMeter::default();
        talk(&mut meter, 3, 15.0);
        // The way from the start gain is left out, and the first minute counts in full.
        talk(&mut meter, 40, 11.0);
        assert!((meter.settled().unwrap() - 11.0).abs() < 0.1);
        talk(&mut meter, 3, 2.0);
        assert!((meter.settled().unwrap() - 11.0).abs() < 1.0);
        // Turned down for good, it is followed.
        talk(&mut meter, 180, 2.0);
        assert!((meter.settled().unwrap() - 2.0).abs() < 1.0);
    }

    #[test]
    fn gains_are_kept_per_microphone_and_saved_only_when_they_change() {
        let gains = Gains::default();
        gains.note("", 5.0);
        assert_eq!(gains.unsaved(), None, "tests have no device");
        gains.note("mic", 5.04);
        gains.note("headset", -4.0);
        assert_eq!(gains.start("mic"), 3.0);
        assert_eq!(gains.start("headset"), 0.0, "WebRTC only ever amplifies");
        assert_eq!(gains.start("other"), 15.0);
        let saved = gains.unsaved().unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(gains.unsaved(), None);
        gains.note("mic", 6.5);
        assert_eq!(gains.unsaved(), None, "as good as what is known");
        gains.note("mic", 7.5);
        assert!(gains.unsaved().is_some());

        // A file adds what isn't known yet.
        let dir = std::env::temp_dir().join(format!("flexspeak-gain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = Gains::path(&dir.join("settings.json"));
        let later = Gains::default();
        later.note("mic", 20.0);
        later.unsaved();
        later.load(&path);
        std::fs::write(&path, "{ not json").unwrap();
        later.load(&path);
        assert_eq!(later.start("headset"), 15.0, "no file, or a broken one");
        Gains::save(&path, &saved).unwrap();
        later.load(&path);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(later.start("mic"), 18.0);
        assert_eq!(later.start("headset"), 0.0);
        assert_eq!(later.unsaved(), None);
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn muted_processing_keeps_running() -> Result<()> {
        let mut processor = Processor::new(Settings {
            noise_suppression: true,
            automatic_gain: true,
            echo_cancellation: true,
            ..Settings::default()
        })?;
        processor.set_output_muted(true)?;
        processor.waiting = None;
        let output = run(&mut processor, &[0.2; SAMPLES])?;
        assert_eq!(output.len(), SAMPLES, "muted audio is still processed");
        processor.set_output_muted(false)?;
        let stats = processor.echo_stats();
        assert!(stats.is_some(), "echo cancellation reports itself");
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn echo_delay_accounts_for_both_devices_and_drops_the_hint_when_timing_is_unusable()
    -> Result<()> {
        let mut processor = Processor::new(Settings {
            echo_cancellation: true,
            ..Settings::default()
        })?;
        let now = Instant::now();
        assert_eq!(processor.delay(Some(now), now), None);
        assert_eq!(processor.delay(None, now), None);
        processor.reference = Some((
            now + Duration::from_millis(20),
            now - Duration::from_millis(5),
        ));
        assert_eq!(
            processor.delay(Some(now - Duration::from_millis(15)), now),
            Some(40)
        );
        // Future, too old, or a stalled reference: no hint, never an error.
        assert_eq!(
            processor.delay(Some(now + Duration::from_millis(1)), now),
            None
        );
        assert_eq!(
            processor.delay(Some(now - Duration::from_millis(501)), now),
            None
        );
        assert_eq!(
            processor.delay(
                Some(now - Duration::from_millis(15)),
                now + Duration::from_millis(300)
            ),
            None
        );
        // At startup, microphone audio waits for the first playback reference.
        processor.clear();
        let mut output = Processed::default();
        processor.capture(&[0.4; SAMPLES], Some(Instant::now()), &mut output, None)?;
        assert!(output.samples.is_empty());
        // Once that wait is over, the microphone keeps working even without usable timing.
        processor.waiting = Some(now - Duration::from_secs(1));
        processor.capture(&[0.4; SAMPLES], Some(Instant::now()), &mut output, None)?;
        assert_eq!(output.samples.len(), SAMPLES);
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn native_echo_canceller_reduces_a_delayed_synthetic_echo() -> Result<()> {
        let mut processor = Processor::new(Settings {
            echo_cancellation: true,
            ..Settings::default()
        })?;
        let mut random = 12345_u32;
        let mut history = VecDeque::from(vec![vec![0.0; SAMPLES]; 6]);
        let mut input_energy = 0.0_f64;
        let mut output_energy = 0.0_f64;
        for frame in 0..400 {
            let render: Vec<f32> = (0..SAMPLES)
                .map(|_| {
                    random ^= random << 13;
                    random ^= random >> 17;
                    random ^= random << 5;
                    (random as f64 / u32::MAX as f64 * 0.4 - 0.2) as f32
                })
                .collect();
            let now = Instant::now();
            processor.render(
                &[render.clone(), render.clone()],
                SAMPLES,
                Some(now + Duration::from_millis(20)),
            )?;
            history.push_back(render);
            let echo: Vec<_> = history
                .pop_front()
                .unwrap()
                .iter()
                .map(|value| value * 0.6)
                .collect();
            let mut output = Processed::default();
            processor.capture(
                &echo,
                Some(now - Duration::from_millis(20)),
                &mut output,
                None,
            )?;
            let output = output.samples;
            assert_eq!(output.len(), SAMPLES);
            if frame >= 300 {
                input_energy += echo.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
                output_energy += output.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
            }
        }
        assert!(
            output_energy < input_energy * 0.5,
            "Echo should be attenuated: input {input_energy}, output {output_energy}"
        );
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn native_suppression_levels_change_actual_noise_attenuation() -> Result<()> {
        let mut energies = Vec::new();
        for suppression_level in SuppressionLevel::ALL {
            let mut processor = Processor::new(Settings {
                noise_suppression: true,
                suppression_level,
                ..Settings::default()
            })?;
            let mut random = 12345_u32;
            let mut energy = 0.0_f64;
            for block in 0..300 {
                let input: [f32; SAMPLES] = std::array::from_fn(|_| {
                    random ^= random << 13;
                    random ^= random >> 17;
                    random ^= random << 5;
                    (random as f64 / u32::MAX as f64 * 0.2 - 0.1) as f32
                });
                let output = run(&mut processor, &input)?;
                assert_eq!(output.len(), SAMPLES);
                if block >= 200 {
                    energy += output
                        .iter()
                        .map(|value| f64::from(*value).powi(2))
                        .sum::<f64>();
                }
            }
            energies.push(energy);
        }
        assert!(
            energies.windows(2).all(|pair| pair[1] < pair[0]),
            "Stronger levels must change native filtering: {energies:?}"
        );
        Ok(())
    }
}
