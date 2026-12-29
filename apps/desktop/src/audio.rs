//! The sound engine: the streams of one microphone and one output, and what runs between them
//! and the voice packets.

#[path = "audio/capture.rs"]
mod capture;
#[path = "audio/cues.rs"]
mod cues;
#[path = "audio/devices.rs"]
mod devices;
#[path = "audio/encoder.rs"]
mod encoder;
#[path = "audio/playback.rs"]
mod playback;
#[path = "audio/watchdog.rs"]
mod watchdog;

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::audio_processing::{self, Processed, Processor, Timed};
use crate::profiler::{self, Category};
use anyhow::{Context, Result, bail};
use cpal::traits::StreamTrait;
use cpal::{SampleFormat, Stream, SupportedStreamConfig};
use crossbeam_queue::ArrayQueue;

use capture::{Capture, Discontinuity, Gaps, Reference, ResampleClock, make_input};
pub use capture::{RateConverter, SPEAKING_METER};
use cues::Chimes;
pub use cues::{Chime, Cue, SoftCue, cue_samples, play_alone, soft_samples};
use devices::config;
pub use devices::{
    Advice, DeviceChoice, Devices, advice, denied, devices, find_choice, restore_choice,
};
pub(crate) use devices::{find_device, stand_in};
pub use encoder::{Spoken, VoiceEncoder};
pub use flexspeak_synth::Voice;
#[cfg(target_os = "ios")]
pub use playback::PLAYBACK_CALLBACK_FRAMES;
use playback::{DEVICE_DELAY, KNEE, make_output, playback_target, soft_limit};
pub use playback::{VoicePlayback, count_voice, playback_gaps, voice_playback};
pub(crate) use watchdog::report_stream_error;
#[cfg(target_os = "ios")]
use watchdog::{Watchdog, callbacks};

pub const RATE: usize = 48_000;

pub const FRAME: usize = 960;

const BLOCK: usize = 480;

pub struct PlaybackVolume(AtomicU8);

impl Default for PlaybackVolume {
    fn default() -> Self {
        Self(AtomicU8::new(100))
    }
}

impl PlaybackVolume {
    pub fn percent(&self) -> u8 {
        self.0.load(Ordering::Relaxed)
    }

    pub fn set_percent(&self, percent: u8) {
        self.0.store(percent.min(100), Ordering::Relaxed);
    }

    fn gain(&self) -> f32 {
        f32::from(self.percent()) / 100.0
    }
}

/// The audio devices and everything that works on their samples. One opens at a time: the
/// hub's, shared by every server, or the local microphone test's.
pub struct AudioEngine {
    /// The microphone's, if there is one, and the playback's.
    _streams: Option<(Option<Stream>, Stream)>,
    capture: Arc<Capture>,
    playback: Arc<ArrayQueue<[f32; 2]>>,
    /// What stopped the playback, and what stopped the microphone.
    errors: Arc<ArrayQueue<String>>,
    microphone_errors: Arc<ArrayQueue<String>>,
    processor: Processor,
    voice_gate: crate::transmission::VoiceGate,
    packet_boundary: crate::transmission::PacketBoundary,
    last_frame: Option<Instant>,
    /// Whether processed microphone audio goes on to the voice gate and encoder.
    sending: bool,
    /// Gaps in the microphone audio since `gaps_logged`, which keeps the log line to one a
    /// second while they keep coming.
    gaps: Gaps,
    gaps_logged: Option<Instant>,
    /// The id of the microphone this runs on, and when its gain was last remembered.
    microphone: String,
    gain_noted: Option<Instant>,
    /// Catches a phone stopping the streams without saying so.
    #[cfg(target_os = "ios")]
    watchdog: Watchdog,
    /// When the worker last ran `tick`, for how long it had been away when it finds a gap.
    ticked: Option<Instant>,
    reference: Option<Reference>,
    input_clock: ResampleClock,
    input_device_rate: u32,
    input_len: usize,
    input_at: Option<Instant>,
    input_rate: RateConverter,
    output_rate: RateConverter,
    pcm: Processed,
    monitor: VecDeque<f32>,
    /// Notification sounds still to play, mixed over voice even while deafened.
    chimes: Chimes,
    output_target: usize,
    pub description: String,
    /// Voice levels since the hub last read them.
    pub levels: crate::voice_levels::EngineLevels,
    /// Listens for you talking while nothing is sent, while the window wants to know.
    muted_talk: Option<crate::transmission::MutedTalk>,
    talked: bool,
    /// Whether the voice's level is measured, sent or not, and the loudest since it was read.
    measuring: bool,
    voice_level: Option<f64>,
}

impl AudioEngine {
    /// Opens the devices and starts them, the microphone first. Without one it only plays.
    pub fn open(
        input: Option<&DeviceChoice>,
        output: &DeviceChoice,
        volume: Arc<PlaybackVolume>,
        processing: audio_processing::Settings,
        transmission: crate::transmission::Settings,
    ) -> Result<Self> {
        let voice_gate = crate::transmission::VoiceGate::new(transmission)?;
        let microphone = input
            .map(|input| {
                let device = find_device(input, true)?;
                let config = config(&device, true).context("No usable microphone configuration")?;
                anyhow::Ok((device, config))
            })
            .transpose()?;
        let output_device = find_device(output, false)?;
        let output_config =
            config(&output_device, false).context("No usable playback configuration")?;
        // With no voice there is nothing to work on.
        let processing = input.map_or_else(Default::default, |_| processing);
        let id = input.map_or("", |input| input.id.as_str());
        let gain_db = audio_processing::GAINS.start(id);
        let processor = Processor::starting_at(processing, gain_db)?;
        let input_config = microphone.as_ref().map(|(_, config)| config);
        let input_rate = input_config.map_or(RATE as u32, SupportedStreamConfig::sample_rate);
        tracing::info!(
            input = input.map(|input| input.name.as_str()),
            input_rate,
            input_channels = input_config.map(SupportedStreamConfig::channels),
            input_format = ?input_config.map(SupportedStreamConfig::sample_format),
            output = output.name.as_str(),
            output_rate = output_config.sample_rate(),
            output_channels = output_config.channels(),
            output_format = ?output_config.sample_format(),
            ?processing,
            gain_db = processing.automatic_gain.then_some(gain_db),
            ?transmission,
            "audio devices opening"
        );
        let discontinuity = Arc::new(Discontinuity::default());
        let capture = Arc::new(Capture {
            samples: ArrayQueue::new(input_rate as usize / 4),
            generation: AtomicU64::new(0),
            level: AtomicU32::new(0.0_f32.to_bits()),
            sending: AtomicBool::new(false),
            discontinuity: discontinuity.clone(),
        });
        let reference = processing
            .echo_cancellation
            .then(|| Reference::new(output_config.sample_rate()))
            .transpose()?;
        let playback = Arc::new(ArrayQueue::new(output_config.sample_rate() as usize / 4));
        let errors = Arc::new(ArrayQueue::new(4));
        let microphone_errors = Arc::new(ArrayQueue::new(4));

        let input_stream = microphone
            .as_ref()
            .map(|(device, config)| {
                macro_rules! input_stream {
                    ($t:ty) => {
                        make_input::<$t>(
                            device,
                            config,
                            capture.clone(),
                            microphone_errors.clone(),
                            processing.echo_cancellation,
                        )
                    };
                }
                match config.sample_format() {
                    SampleFormat::F32 => input_stream!(f32),
                    SampleFormat::I16 => input_stream!(i16),
                    SampleFormat::U16 => input_stream!(u16),
                    SampleFormat::I32 => input_stream!(i32),
                    SampleFormat::F64 => input_stream!(f64),
                    format => bail!("Unsupported microphone sample format: {format}"),
                }
                .context("Cannot open microphone")
            })
            .transpose()?;
        macro_rules! output_stream {
            ($t:ty) => {
                make_output::<$t>(
                    &output_device,
                    &output_config,
                    playback.clone(),
                    errors.clone(),
                    volume.clone(),
                    reference
                        .as_ref()
                        .map(|reference| reference.samples.clone()),
                    discontinuity.clone(),
                    true,
                )
            };
        }
        let output_stream = match output_config.sample_format() {
            SampleFormat::F32 => output_stream!(f32),
            SampleFormat::I16 => output_stream!(i16),
            SampleFormat::U16 => output_stream!(u16),
            SampleFormat::I32 => output_stream!(i32),
            SampleFormat::F64 => output_stream!(f64),
            format => bail!("Unsupported playback sample format: {format}"),
        }
        .context("Cannot open playback device")?;
        let input_converter =
            RateConverter::new(input_rate, RATE as u32, 1, input_rate as usize / 100)?;
        let output_rate = RateConverter::new(RATE as u32, output_config.sample_rate(), 2, BLOCK)?;
        let description = format!(
            "Input {} · Output {} Hz / {} ch · Opus 48 kHz",
            input_config.map_or_else(
                || "none".to_owned(),
                |config| format!("{} Hz / {} ch", config.sample_rate(), config.channels())
            ),
            output_config.sample_rate(),
            output_config.channels()
        );
        output_stream.play()?;
        if let Some(input_stream) = &input_stream {
            input_stream.play().context("Cannot start microphone")?;
        }
        Self::assemble(
            id.to_owned(),
            Some((input_stream, output_stream)),
            capture,
            playback,
            errors,
            microphone_errors,
            processor,
            voice_gate,
            reference,
            input_rate,
            input_converter,
            output_rate,
            playback_target(output_config.sample_rate(), cfg!(target_os = "ios")),
            description,
        )
    }

    /// The same engine with no devices behind it: tests feed the capture queue and read the
    /// playback queue directly.
    #[cfg(test)]
    pub fn without_devices(transmission: crate::transmission::Settings) -> Result<Self> {
        let discontinuity = Arc::new(Discontinuity::default());
        Self::assemble(
            String::new(),
            None,
            Arc::new(Capture {
                samples: ArrayQueue::new(RATE / 4),
                generation: AtomicU64::new(0),
                level: AtomicU32::new(0.0_f32.to_bits()),
                sending: AtomicBool::new(false),
                discontinuity,
            }),
            Arc::new(ArrayQueue::new(RATE / 4)),
            Arc::new(ArrayQueue::new(4)),
            Arc::new(ArrayQueue::new(4)),
            Processor::new(audio_processing::Settings::default())?,
            crate::transmission::VoiceGate::new(transmission)?,
            None,
            RATE as u32,
            RateConverter::new(RATE as u32, RATE as u32, 1, RATE / 100)?,
            RateConverter::new(RATE as u32, RATE as u32, 2, BLOCK)?,
            RATE / 50,
            String::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn assemble(
        microphone: String,
        streams: Option<(Option<Stream>, Stream)>,
        capture: Arc<Capture>,
        playback: Arc<ArrayQueue<[f32; 2]>>,
        errors: Arc<ArrayQueue<String>>,
        microphone_errors: Arc<ArrayQueue<String>>,
        processor: Processor,
        voice_gate: crate::transmission::VoiceGate,
        reference: Option<Reference>,
        input_device_rate: u32,
        input_rate: RateConverter,
        output_rate: RateConverter,
        output_target: usize,
        description: String,
    ) -> Result<Self> {
        // The microphone is processed from the start; only sending waits for `set_capture`.
        capture.clear(true);
        let mut processor = processor;
        processor.set_output_muted(true)?;
        Ok(Self {
            _streams: streams,
            capture,
            playback,
            errors,
            microphone_errors,
            processor,
            voice_gate,
            packet_boundary: crate::transmission::PacketBoundary::default(),
            last_frame: None,
            sending: false,
            gaps: Gaps::default(),
            gaps_logged: None,
            microphone,
            gain_noted: None,
            #[cfg(target_os = "ios")]
            watchdog: Watchdog::new(callbacks(), Instant::now()),
            ticked: None,
            reference,
            input_clock: ResampleClock::default(),
            input_device_rate,
            input_len: 0,
            input_at: None,
            input_rate,
            output_rate,
            pcm: Processed::default(),
            monitor: VecDeque::new(),
            chimes: Chimes::default(),
            output_target,
            description,
            levels: Default::default(),
            muted_talk: None,
            talked: false,
            measuring: false,
            voice_level: None,
        })
    }

    /// Takes a new threshold or release delay without reopening the devices. Returns false
    /// for a change of mode, which needs the engine opened again.
    pub fn tune_transmission(&mut self, settings: crate::transmission::Settings) -> bool {
        self.voice_gate.tune(settings)
    }

    /// Starts or stops sending the microphone (mute, push-to-talk). Capture and processing run
    /// on either way, as in WebRTC's own send path: echo cancellation only stays in step with
    /// playback when it sees both all the time.
    pub fn set_capture(&mut self, enabled: bool) -> Result<()> {
        if self.sending != enabled {
            self.sending = enabled;
            self.capture.sending.store(enabled, Ordering::Relaxed);
            if !enabled {
                self.capture
                    .level
                    .store(0.0_f32.to_bits(), Ordering::Relaxed);
            }
            self.processor
                .set_output_muted(!enabled && !self.measuring)?;
            self.reset_sending()?;
        }
        Ok(())
    }

    /// Whether to measure the voice as the gate gets it, also while nothing is sent.
    pub fn measure_voice(&mut self, on: bool) -> Result<()> {
        if self.measuring != on {
            self.measuring = on;
            self.voice_level = None;
            // What isn't used isn't cleaned of noise, which would then be measured with it.
            self.processor.set_output_muted(!self.sending && !on)?;
        }
        Ok(())
    }

    /// The loudest the voice was since this was last asked, in dBFS, while it is measured.
    pub fn voice_level(&mut self) -> Option<f64> {
        self.voice_level.take()
    }

    /// Ends the utterance and drops what was on its way to the encoder.
    fn reset_sending(&mut self) -> Result<()> {
        self.packet_boundary.end();
        self.pcm.clear();
        self.monitor.clear();
        self.voice_gate.reset()?;
        self.last_frame = None;
        Ok(())
    }

    /// Empties the microphone pipeline, as the worker fell too far behind it. The processor stays,
    /// with what it has learned about the room and the voice.
    fn reset_capture(&mut self) -> Result<()> {
        self.capture.clear(true);
        self.input_rate.reset();
        self.input_clock = ResampleClock::default();
        self.input_len = 0;
        self.input_at = None;
        self.processor.clear();
        if let Some(reference) = &mut self.reference {
            reference.reset();
        }
        self.reset_sending()
    }

    /// Remembers every few seconds what automatic gain has settled at, for the next time this
    /// microphone opens.
    fn note_gain(&mut self, now: Instant) {
        const EVERY: Duration = Duration::from_secs(5);
        let noted = self.gain_noted.get_or_insert(now);
        if now.saturating_duration_since(*noted) >= EVERY {
            *noted = now;
            if let Some(db) = self.processor.settled_gain() {
                audio_processing::GAINS.note(&self.microphone, db);
            }
        }
    }

    /// Plays a short sound over the voices and any sound already going.
    pub fn play(&mut self, chime: Chime) {
        self.chimes.add(chime);
    }

    /// Whether a notification sound is playing.
    pub fn sounding(&self) -> bool {
        self.chimes.sounding()
    }

    /// Drops every notification sound.
    pub fn hush(&mut self) {
        self.chimes = Chimes::default();
    }

    /// Takes over the sounds `before` has under way, in whose place this goes on.
    pub fn follow_on(&mut self, before: &mut Self) {
        self.chimes = std::mem::take(&mut before.chimes);
    }

    /// Why the microphone stopped, once, if it has. What is heard plays on without it.
    pub fn microphone_lost(&mut self) -> Option<String> {
        let error = self.microphone_errors.pop()?;
        // Nothing reads it any more, and the meters would show its last loudness for good.
        self.capture
            .level
            .store(0.0_f32.to_bits(), Ordering::Relaxed);
        Some(error)
    }

    /// The gaps to log now: the first at once, later ones at most a line a second, so a run of
    /// them reads as one line that says how many there were.
    fn gaps_due(&mut self, now: Instant) -> Option<Gaps> {
        let recent = self
            .gaps_logged
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1));
        if self.gaps.times == 0 || recent {
            return None;
        }
        self.gaps_logged = Some(now);
        Some(std::mem::take(&mut self.gaps))
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.capture.level.load(Ordering::Relaxed))
    }

    pub fn transmitting(&self) -> bool {
        // A microphone that delivers nothing for this long has stopped, and so have you. Tests
        // feed it by hand, and a busy computer may pause them for longer than that.
        const STOPPED: Duration = Duration::from_millis(if cfg!(test) { 30_000 } else { 100 });
        self.sending
            && self.voice_gate.active()
            && self.last_frame.is_some_and(|at| at.elapsed() < STOPPED)
    }

    /// Whether to listen for you talking while nothing is sent.
    pub fn listen_while_muted(&mut self, on: bool) {
        if on != self.muted_talk.is_some() {
            self.muted_talk = on.then(Default::default);
            self.talked = false;
        }
    }

    /// Whether you talked with nothing being sent, since this was last asked.
    pub fn talked_while_muted(&mut self) -> bool {
        std::mem::take(&mut self.talked)
    }

    /// How long the next block to be mixed takes to the ear: what is queued before it, half of
    /// what the device takes at once, and the device itself.
    pub fn output_delay(&self) -> Duration {
        const HALF: Duration = Duration::from_millis(5);
        // It has room for a quarter of a second.
        let full = self.playback.len() as f64 / self.playback.capacity() as f64;
        let queued = Duration::from_secs_f64(full / 4.0);
        queued + HALF + Duration::from_micros(DEVICE_DELAY.load(Ordering::Relaxed).into())
    }

    pub fn buffer_bytes(&self) -> usize {
        self.capture.samples.capacity() * std::mem::size_of::<(u64, Timed<f32>)>()
            + self.playback.capacity() * std::mem::size_of::<[f32; 2]>()
            + (self.pcm.samples.capacity() + self.monitor.capacity()) * std::mem::size_of::<f32>()
            + self.input_rate.buffer_bytes()
            + self.output_rate.buffer_bytes()
            + self.voice_gate.buffer_bytes()
            + self.reference.as_ref().map_or(0, |reference| {
                reference.samples.capacity() * std::mem::size_of::<Timed<[f32; 2]>>()
                    + reference.converter.buffer_bytes()
            })
    }

    /// Resampling and processing happen on the worker, never in an OS audio callback. `mix` adds
    /// whatever should be heard into each stereo block. What you said comes back for the servers
    /// that hear you, each with a [`VoiceEncoder`] of its own.
    pub fn tick(&mut self, loopback: bool, mut mix: impl FnMut(&mut [f32])) -> Result<Vec<Spoken>> {
        let _trace = profiler::scope(Category::AudioProcessing, "audio.process");
        if let Some(error) = self.errors.pop() {
            bail!("Audio device failed: {error}");
        }
        let now = Instant::now();
        #[cfg(target_os = "ios")]
        if self.watchdog.stalled(callbacks(), now) {
            bail!("The phone stopped Flexspeak's audio");
        }
        let away = self
            .ticked
            .replace(now)
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        let causes = self.capture.discontinuity.take();
        if causes != 0 {
            self.gaps.count(causes, away);
        }
        if let Some(gaps) = self.gaps_due(now) {
            tracing::info!(
                times = gaps.times,
                piled_up = gaps.piled_up,
                mic_glitches = gaps.mic_glitches,
                playback_glitches = gaps.playback_glitches,
                echo_piled_up = gaps.echo_piled_up,
                away_ms = gaps.away.as_millis() as u64,
                "Microphone audio had a gap"
            );
        }
        if causes & Discontinuity::PILED_UP != 0 {
            self.reset_capture()?;
        } else if causes != 0
            && let Some(reference) = &mut self.reference
        {
            // Echo cancellation finds the delay again by itself. The voice goes on.
            reference.reset();
            self.processor.realign();
        }
        self.note_gain(now);
        if let Some(reference) = &mut self.reference {
            reference.process(&mut self.processor)?;
        }
        let mut spoken = Vec::new();
        self.packet_boundary.flush(&mut spoken);
        for _ in 0..self.capture.samples.len() {
            let Some(sample) = self.capture.pop() else {
                break;
            };
            // A sample without usable timing (the first callback after the device starts often
            // has none) only loses echo cancellation its delay hint; it finds the delay itself.
            if self.input_len == 0 {
                self.input_at = sample.at;
            }
            self.input_rate.input[0][self.input_len] = sample.value;
            self.input_len += 1;
            if self.input_len < self.input_rate.input[0].len() {
                continue;
            }
            let delay = self.input_rate.output_delay();
            let (samples, count) = self.input_rate.process()?;
            let at = self.input_clock.advance(
                self.input_at,
                self.input_len,
                count,
                self.input_device_rate,
                delay,
            );
            self.input_len = 0;
            if let Some(talk) = self.muted_talk.as_mut().filter(|_| !self.sending) {
                self.talked |= talk.hear(&samples[0][..count]);
            }
            let taps = (self.levels.on && self.sending).then_some(&mut self.levels.mic);
            self.processor
                .capture(&samples[0][..count], at, &mut self.pcm, taps)?;
        }
        if self.levels.on && self.sending {
            self.levels.echo = self.processor.echo_stats();
            if let Some(echo) = self.levels.echo {
                self.levels.echo_energy.add(echo.energy);
            }
        }
        if !self.sending && !self.measuring {
            // Processed and dropped: nothing is sent while muted.
            self.pcm.clear();
        }
        while let Some((frame, speech)) = self.pcm.frame::<FRAME>() {
            if self.measuring {
                let level = crate::transmission::level(&frame);
                self.voice_level = Some(self.voice_level.map_or(level, |before| before.max(level)));
            }
            if !self.sending {
                continue;
            }
            self.voice_gate.process(frame, speech)?;
            self.last_frame = Some(Instant::now());
            while let Some(frame) = self.voice_gate.pop() {
                if self.levels.on {
                    self.levels.sent_frames += 1;
                }
                if loopback {
                    self.monitor.extend(frame);
                    while self.monitor.len() > RATE / 4 {
                        self.monitor.pop_front();
                    }
                } else {
                    self.packet_boundary.begin(&mut spoken);
                    spoken.push(Spoken::Frame(Box::new(frame)));
                }
            }
            if !self.voice_gate.active() {
                self.packet_boundary.end();
                self.packet_boundary.flush(&mut spoken);
            }
        }
        if !self.transmitting() {
            self.packet_boundary.end();
        }
        self.packet_boundary.flush(&mut spoken);
        // Keep only ~20 ms of device audio queued, so stop/mute stays responsive.
        for _ in 0..4 {
            if self.playback.len() >= self.output_target {
                break;
            }
            let mut stereo = [0.0; BLOCK * 2];
            if loopback {
                for frame in stereo.as_chunks_mut::<2>().0 {
                    let sample = self.monitor.pop_front().unwrap_or_default();
                    frame.fill(sample);
                }
            } else {
                mix(&mut stereo);
                for frame in stereo.as_chunks_mut::<2>().0 {
                    let Some(sample) = self.chimes.next() else {
                        break;
                    };
                    frame[0] += sample;
                    frame[1] += sample;
                }
                if self.levels.on {
                    self.levels.limited +=
                        stereo.iter().filter(|sample| sample.abs() > KNEE).count();
                }
                stereo
                    .iter_mut()
                    .for_each(|sample| *sample = soft_limit(*sample));
                if self.levels.on {
                    self.levels.output.add(&stereo);
                }
                // Quieter than -40 dB, as an open microphone in a quiet room is, it wouldn't come
                // back in through yours loud enough to matter.
                if let Some(talk) = &mut self.muted_talk
                    && stereo.iter().any(|sample| sample.abs() > 0.01)
                {
                    talk.others_heard();
                }
            }
            for (i, frame) in stereo.as_chunks::<2>().0.iter().enumerate() {
                self.output_rate.input[0][i] = frame[0];
                self.output_rate.input[1][i] = frame[1];
            }
            let (samples, count) = self.output_rate.process()?;
            for (&left, &right) in samples[0].iter().zip(&samples[1]).take(count) {
                let _ = self
                    .playback
                    .push([left.clamp(-1.0, 1.0), right.clamp(-1.0, 1.0)]);
            }
        }
        Ok(spoken)
    }
}

#[cfg(test)]
impl AudioEngine {
    pub fn push_mic(&self, value: f32) {
        let generation = self.capture.generation.load(Ordering::Acquire);
        let sample = Timed { value, at: None };
        let _ = self.capture.samples.push((generation, sample));
    }

    pub fn drain_playback(&self) -> Vec<[f32; 2]> {
        std::iter::from_fn(|| self.playback.pop()).collect()
    }

    /// What a device's callback does when the device goes.
    pub fn fail(&self, input: bool) {
        let errors = if input {
            &self.microphone_errors
        } else {
            &self.errors
        };
        let _ = errors.push("Device gone (os error -2004287484)".into());
    }
}

#[cfg(test)]
#[path = "audio/tests.rs"]
mod tests;
