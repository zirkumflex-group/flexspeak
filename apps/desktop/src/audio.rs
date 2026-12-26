use std::{
    collections::VecDeque,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use crate::audio_processing::{self, Processed, Processor, Timed, callback_time, sample_time};
use crate::profiler::{self, Category};
use anyhow::{Context, Result, bail};
use audiopus::{
    Application, Bitrate, Channels, SampleRate,
    coder::{Encoder, GenericCtl},
};
use cpal::{
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use crossbeam_queue::ArrayQueue;
use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction, audioadapter_buffers::direct::SequentialSliceOfVecs,
};
use tsproto_packets::packets::CodecType;

pub const RATE: usize = 48_000;
pub const FRAME: usize = 960;
const BLOCK: usize = 480;
/// Meter reading (the square root of the microphone level) above which you count as speaking.
pub const SPEAKING_METER: f32 = 0.08;

struct Capture {
    samples: ArrayQueue<(u64, Timed<f32>)>,
    generation: AtomicU64,
    level: AtomicU32,
    /// Whether the microphone is sent. Muted, it is still captured and processed, but its
    /// level reads as silence.
    sending: AtomicBool,
    discontinuity: Arc<Discontinuity>,
}

/// What cut the microphone audio, or the played audio echo cancellation compares it with. The
/// device callbacks set it and the worker takes it.
#[derive(Default)]
struct Discontinuity(AtomicU8);

impl Discontinuity {
    /// The microphone queue was full: the worker hadn't taken its audio for a quarter second,
    /// which is too old to send by now. What is queued is dropped and the utterance ends.
    const PILED_UP: u8 = 1;
    /// The system lost microphone audio before it reached the app (a capture xrun), usually
    /// 10 ms. The utterance goes on across it, joined smoothly ([`Join`]).
    const MIC_GLITCH: u8 = 2;
    /// Playback ran dry or late in the system (a playback xrun), which puts echo cancellation
    /// out of step with the microphone.
    const PLAYBACK_GLITCH: u8 = 4;
    /// The queue of played audio for echo cancellation was full: the worker hadn't taken it.
    const ECHO_PILED_UP: u8 = 8;

    fn set(&self, cause: u8) {
        self.0.fetch_or(cause, Ordering::Release);
    }

    fn take(&self) -> u8 {
        self.0.swap(0, Ordering::AcqRel)
    }
}

/// The gaps in the microphone audio since the last log line about them, by cause, so the line
/// tells the app falling behind from the system dropping audio.
#[derive(Debug, Default, PartialEq)]
struct Gaps {
    times: u32,
    piled_up: u32,
    mic_glitches: u32,
    playback_glitches: u32,
    echo_piled_up: u32,
    /// The longest the worker had been away when it found one. A quarter second or more means
    /// it was held up; the usual 10 ms means the system dropped audio, or handed over a burst.
    away: Duration,
}

impl Gaps {
    fn count(&mut self, causes: u8, away: Duration) {
        let had = |cause| u32::from(causes & cause != 0);
        self.times += 1;
        self.piled_up += had(Discontinuity::PILED_UP);
        self.mic_glitches += had(Discontinuity::MIC_GLITCH);
        self.playback_glitches += had(Discontinuity::PLAYBACK_GLITCH);
        self.echo_piled_up += had(Discontinuity::ECHO_PILED_UP);
        self.away = self.away.max(away);
    }
}

impl Capture {
    fn clear(&self, enabled: bool) {
        let previous = self.generation.load(Ordering::Acquire);
        self.generation.store(
            (previous.wrapping_add(2) & !1) | u64::from(enabled),
            Ordering::Release,
        );
        while self.samples.pop().is_some() {}
        self.level.store(0.0_f32.to_bits(), Ordering::Relaxed);
    }

    fn pop(&self) -> Option<Timed<f32>> {
        let current = self.generation.load(Ordering::Acquire);
        for _ in 0..self.samples.len() {
            let (generation, sample) = self.samples.pop()?;
            if generation == current && current & 1 != 0 {
                return Some(sample);
            }
        }
        None
    }
}

#[derive(Default)]
struct ResampleClock {
    input: usize,
    output: usize,
}

impl ResampleClock {
    fn advance(
        &mut self,
        at: Option<Instant>,
        input: usize,
        output: usize,
        from: u32,
        delay: usize,
    ) -> Option<Instant> {
        let at = sample_time(at, self.output, RATE as u32)
            .and_then(|at| at.checked_sub(Duration::from_secs_f64(self.input as f64 / from as f64)))
            .and_then(|at| at.checked_sub(Duration::from_secs_f64(delay as f64 / RATE as f64)));
        self.input += input;
        self.output += output;
        at
    }
}

struct Reference {
    samples: Arc<ArrayQueue<Timed<[f32; 2]>>>,
    converter: RateConverter,
    clock: ResampleClock,
    device_rate: u32,
}

impl Reference {
    fn new(rate: u32) -> Result<Self> {
        Ok(Self {
            samples: Arc::new(ArrayQueue::new(rate as usize / 4)),
            converter: RateConverter::new(rate, RATE as u32, 2, rate as usize / 100)?,
            clock: ResampleClock::default(),
            device_rate: rate,
        })
    }

    fn reset(&mut self) {
        while self.samples.pop().is_some() {}
        self.converter.reset();
        self.clock = ResampleClock::default();
    }

    fn process(&mut self, processor: &mut Processor) -> Result<()> {
        let frames = self.converter.input[0].len();
        for _ in 0..self.samples.len() / frames {
            let mut at = None;
            for i in 0..frames {
                let sample = self
                    .samples
                    .pop()
                    .expect("Only the worker consumes reference audio");
                anyhow::ensure!(
                    sample.at.is_some(),
                    Advice(
                        "Echo cancellation doesn't work with this output. Turn it off or choose \
                         another one."
                    )
                );
                if i == 0 {
                    at = sample.at;
                }
                self.converter.input[0][i] = sample.value[0];
                self.converter.input[1][i] = sample.value[1];
            }
            let delay = self.converter.output_delay();
            let (samples, count) = self.converter.process()?;
            let at = self
                .clock
                .advance(at, frames, count, self.device_rate, delay);
            processor.render(samples, count, at)?;
        }
        Ok(())
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeviceChoice {
    pub id: String,
    pub name: String,
}

impl fmt::Display for DeviceChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Devices {
    pub inputs: Vec<DeviceChoice>,
    pub outputs: Vec<DeviceChoice>,
    pub input: Option<DeviceChoice>,
    pub output: Option<DeviceChoice>,
}

fn choice(device: &Device) -> Result<DeviceChoice> {
    Ok(DeviceChoice {
        id: device.id()?.to_string(),
        name: device.description()?.name().to_owned(),
    })
}

pub fn devices() -> Result<Devices> {
    let host = cpal::default_host();
    Ok(Devices {
        inputs: host
            .input_devices()?
            .filter_map(|d| choice(&d).ok())
            .collect(),
        outputs: host
            .output_devices()?
            .filter_map(|d| choice(&d).ok())
            .collect(),
        input: host.default_input_device().and_then(|d| choice(&d).ok()),
        output: host.default_output_device().and_then(|d| choice(&d).ok()),
    })
}

/// The chosen device in a list: the one with its id, else the first with its name. Windows can
/// give a device a new id and keep its name (a driver update, another USB port).
pub fn find_choice<'a>(
    devices: &'a [DeviceChoice],
    id: &str,
    name: Option<&str>,
) -> Option<&'a DeviceChoice> {
    devices.iter().find(|device| device.id == id).or_else(|| {
        let name = name.filter(|name| !name.is_empty())?;
        devices.iter().find(|device| device.name == name)
    })
}

/// A saved choice among the devices there now: by id, else by name. One that isn't plugged in
/// stays chosen, so a session can start while the audio hub stands in for it until it's back;
/// `unnamed` names it when it was saved without a name. With nothing saved, `default`.
pub fn restore_choice(
    devices: &[DeviceChoice],
    id: Option<&str>,
    name: Option<&str>,
    default: Option<&DeviceChoice>,
    unnamed: &str,
) -> Option<DeviceChoice> {
    let Some(id) = id else {
        return default.cloned();
    };
    Some(find_choice(devices, id, name).cloned().unwrap_or_else(|| {
        DeviceChoice {
            id: id.to_owned(),
            name: name
                .filter(|name| !name.is_empty())
                .unwrap_or(unnamed)
                .to_owned(),
        }
    }))
}

/// The system's device for a choice, found by id, else by name (`find_choice`).
fn locate(selected: &DeviceChoice, input: bool) -> Result<Option<Device>> {
    let host = cpal::default_host();
    let devices: Vec<Device> = if input {
        host.input_devices()?.collect()
    } else {
        host.output_devices()?.collect()
    };
    let by_id = devices
        .iter()
        .position(|d| d.id().is_ok_and(|id| id.to_string() == selected.id));
    // Names are read only when the id is gone: each one asks the driver.
    let found = by_id.or_else(|| {
        if selected.name.is_empty() {
            return None;
        }
        devices.iter().position(|d| {
            d.description()
                .is_ok_and(|description| description.name() == selected.name)
        })
    });
    Ok(found.map(|index| devices.into_iter().nth(index).expect("found in the list")))
}

/// The device a choice means now: the chosen one while it's plugged in, else the system's
/// default, which is also what choosing none means. `None` with nothing connected.
pub(crate) fn stand_in(selected: Option<&DeviceChoice>, input: bool) -> Option<DeviceChoice> {
    if let Some(selected) = selected
        && locate(selected, input).ok()?.is_some()
    {
        return Some(selected.clone());
    }
    let host = cpal::default_host();
    let default = if input {
        host.default_input_device()
    } else {
        host.default_output_device()
    };
    default.and_then(|d| choice(&d).ok())
}

/// An error in plain words that say what to do about it, for the window. The system's own words
/// are for the log.
#[derive(Debug)]
pub struct Advice(pub &'static str);

impl fmt::Display for Advice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Advice {}

/// What to do about an error, where it says so.
pub fn advice(error: &anyhow::Error) -> Option<&'static str> {
    error.downcast_ref::<Advice>().map(|advice| advice.0)
}

/// Whether the system keeps the device from Flexspeak, as Windows' privacy settings can.
pub fn denied(error: &anyhow::Error) -> bool {
    /// `E_ACCESSDENIED`, which CPAL has no kind for.
    const ACCESS_DENIED: &str = "(os error -2147024891)";
    error.downcast_ref::<cpal::Error>().is_some_and(|error| {
        error.kind() == cpal::ErrorKind::PermissionDenied
            || cfg!(windows) && error.to_string().contains(ACCESS_DENIED)
    })
}

pub(crate) fn find_device(selected: &DeviceChoice, input: bool) -> Result<Device> {
    locate(selected, input)?
        .with_context(|| format!("Device '{}' is no longer available", selected.name))
}

fn config(device: &Device, input: bool) -> Result<SupportedStreamConfig> {
    // Preserve the hardware's current rate; changing a shared CoreAudio clock
    // can invalidate another stream. Conversion to/from Opus stays in software.
    if input {
        device.default_input_config()
    } else {
        device.default_output_config()
    }
    .map_err(Into::into)
}

pub struct RateConverter {
    resampler: Option<Async<f32>>,
    pub input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
}

impl RateConverter {
    pub fn new(from: u32, to: u32, channels: usize, frames: usize) -> Result<Self> {
        let resampler = if from == to {
            None
        } else {
            // A fixed input chunk: callers fill `input` with `frames` frames and take
            // however many the ratio gives back. The explicit cutoff keeps the filter
            // we have always used; rubato would otherwise pick one per filter length.
            Some(Async::new_sinc(
                to as f64 / from as f64,
                1.0,
                &SincInterpolationParameters {
                    sinc_len: 128,
                    f_cutoff: Some(0.95),
                    interpolation: SincInterpolationType::Linear,
                    oversampling_factor: 128,
                    window: WindowFunction::BlackmanHarris2,
                },
                frames,
                channels,
                FixedAsync::Input,
            )?)
        };
        let output_len = resampler.as_ref().map_or(frames, |r| r.output_frames_max());
        Ok(Self {
            resampler,
            input: vec![vec![0.0; frames]; channels],
            output: vec![vec![0.0; output_len]; channels],
        })
    }

    pub fn process(&mut self) -> Result<(&[Vec<f32>], usize)> {
        if let Some(resampler) = &mut self.resampler {
            let channels = self.input.len();
            let input = SequentialSliceOfVecs::new(&self.input, channels, self.input[0].len())?;
            let frames = self.output[0].len();
            let mut output = SequentialSliceOfVecs::new_mut(&mut self.output, channels, frames)?;
            let (_, written) = resampler.process_into_buffer(&input, &mut output, None)?;
            Ok((&self.output, written))
        } else {
            Ok((&self.input, self.input[0].len()))
        }
    }

    pub fn reset(&mut self) {
        if let Some(resampler) = &mut self.resampler {
            resampler.reset();
        }
        for channel in &mut self.input {
            channel.fill(0.0);
        }
    }

    fn output_delay(&self) -> usize {
        self.resampler
            .as_ref()
            .map_or(0, |resampler| resampler.output_delay())
    }

    fn buffer_bytes(&self) -> usize {
        self.input
            .iter()
            .chain(&self.output)
            .map(|buffer| buffer.capacity() * std::mem::size_of::<f32>())
            .sum()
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

    /// Plays a short sound over the voices, after any sound already going unless it is urgent.
    pub fn play(&mut self, chime: Chime) {
        self.chimes.add(chime);
    }

    /// Whether a notification sound is playing or waiting.
    pub fn sounding(&self) -> bool {
        self.chimes.sounding()
    }

    /// Drops every notification sound, playing or waiting.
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

/// What the microphone has for everyone who hears you.
#[derive(Debug, Clone, PartialEq)]
pub enum Spoken {
    /// 20 ms of your voice.
    Frame(Box<[f32; FRAME]>),
    /// You stopped: muted, let go of the key, or paused.
    End,
}

/// Your voice on its way to one server. Each has its own, since their channels differ in codec
/// and quality, their connections in what gets lost, and you may be muted on one of them in the
/// middle of a sentence.
pub struct VoiceEncoder {
    encoder: Encoder,
    pub codec: CodecType,
    /// The channel's voice quality, 0 to 10.
    quality: usize,
    recovery: Recovery,
    /// Whether the encoder is set to send recovery data.
    pub recovering: bool,
    /// In the middle of an utterance.
    talking: bool,
}

impl VoiceEncoder {
    pub fn new() -> Result<Self> {
        let mut encoder = Encoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)?;
        encoder.set_bitrate(Bitrate::BitsPerSecond(32_768))?;
        Ok(Self {
            encoder,
            codec: CodecType::OpusVoice,
            quality: 7,
            recovery: Recovery::default(),
            recovering: false,
            talking: false,
        })
    }

    /// Takes the codec and quality of the channel you are in there. True when that ended what
    /// was being said, which goes on as a new utterance.
    pub fn set_codec(&mut self, codec: CodecType, quality: u8) -> Result<bool> {
        let quality = quality.min(10) as usize;
        let bitrate = match codec {
            CodecType::OpusVoice => [
                4096, 8192, 12288, 16384, 20480, 24576, 28672, 32768, 36864, 40960, 45056,
            ][quality],
            CodecType::OpusMusic => [
                7200, 14400, 21600, 28800, 36000, 43200, 50400, 57600, 64800, 72000, 79200,
            ][quality],
            _ => bail!(
                "This prototype supports Opus channels only. Select an Opus Voice or Opus Music channel."
            ),
        };
        let application = if codec == CodecType::OpusMusic {
            Application::Audio
        } else {
            Application::Voip
        };
        let mut ended = false;
        if self.encoder.application()? != application {
            // Opus takes another application only before its first frame.
            ended = self.end();
            self.encoder.reset_state()?;
            self.encoder.set_application(application)?;
        }
        self.encoder.set_bitrate(Bitrate::BitsPerSecond(bitrate))?;
        self.codec = codec;
        self.quality = quality;
        self.set_recovery()?;
        Ok(ended)
    }

    /// Takes how much of your voice the server says it is losing, in percent, when it says so.
    pub fn set_loss(&mut self, percent: Option<f32>, now: Instant) -> Result<()> {
        self.recovery.update(percent, now);
        self.set_recovery()
    }

    /// Turns the encoder's recovery data on or off, where the codec carries it at all.
    fn set_recovery(&mut self) -> Result<()> {
        let wanted = self.recovery.on
            && self.codec == CodecType::OpusVoice
            && self.quality >= Recovery::QUALITY;
        if wanted != std::mem::replace(&mut self.recovering, wanted) {
            self.encoder.set_inband_fec(wanted)?;
            self.encoder
                .set_packet_loss_perc(if wanted { Recovery::EXPECTED } else { 0 })?;
        }
        Ok(())
    }

    /// 20 ms of your voice as a packet. The first of an utterance starts the encoder afresh, as
    /// the listeners' decoders do.
    pub fn encode(&mut self, frame: &[f32; FRAME]) -> Result<Vec<u8>> {
        if !std::mem::replace(&mut self.talking, true) {
            self.encoder.reset_state()?;
        }
        let mut encoded = [0; 1275];
        let count = self.encoder.encode_float(frame, &mut encoded)?;
        Ok(encoded[..count].to_vec())
    }

    /// Ends the utterance. True when one was under way, whose listeners are to be told.
    pub fn end(&mut self) -> bool {
        std::mem::take(&mut self.talking)
    }
}

/// Whether your voice carries recovery data: with each packet a rougher copy of the one before,
/// which a listener plays when that one was lost. It takes its share of the same bitrate, so it
/// is on only while the server reports packets of yours missing.
#[derive(Debug, Default)]
struct Recovery {
    on: bool,
    /// Since when the loss has been back under `LOSS`.
    clean_since: Option<Instant>,
}

impl Recovery {
    /// The outgoing loss that turns it on, in percent.
    const LOSS: f32 = 1.0;
    const CLEAN: Duration = Duration::from_secs(60);
    /// The loss Opus is told to expect, in percent. With less it leaves the copies out at most
    /// of the bitrates TeamSpeak's qualities stand for.
    const EXPECTED: u8 = 10;
    /// Below this quality Opus has no room for the copies, or dulls the voice to make some.
    const QUALITY: usize = 6;

    fn update(&mut self, loss: Option<f32>, now: Instant) {
        // Nothing reported changes nothing.
        let Some(loss) = loss else { return };
        if loss > Self::LOSS {
            self.on = true;
            self.clean_since = None;
        } else if self.on {
            let since = *self.clean_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= Self::CLEAN {
                *self = Self::default();
            }
        }
    }
}

/// Where [`soft_limit`] starts easing peaks down.
const KNEE: f32 = 0.8;

/// Eases peaks into the -1..1 range instead of chopping them off, so several servers talking
/// at once stay clean. Anything below the knee is left untouched.
fn soft_limit(sample: f32) -> f32 {
    let level = sample.abs();
    if level <= KNEE || !level.is_finite() {
        return sample;
    }
    let room = 1.0 - KNEE;
    sample.signum() * (KNEE + room * ((level - KNEE) / room).tanh())
}

/// One notification sound on its way to the output.
#[derive(Debug, Clone, PartialEq)]
pub struct Chime {
    /// Which sound this is. One that is already playing or waiting isn't added again.
    pub id: u16,
    /// Starts now, in place of whatever was playing: what you just did yourself must answer at
    /// once, and doing it again must not line up behind itself.
    pub urgent: bool,
    pub samples: Vec<f32>,
}

/// The sounds due on the output: one playing, and a short line behind it.
///
/// Sounds wait their turn rather than cut each other off, but only a little: a burst of events
/// is heard as its first few sounds, not as a backlog that plays on after it is over.
#[derive(Debug, Default)]
struct Chimes {
    playing: VecDeque<f32>,
    playing_id: Option<u16>,
    /// How much of the playing sound has been heard.
    played: usize,
    waiting: VecDeque<Chime>,
}

impl Chimes {
    /// How many sounds may wait behind the one playing.
    const WAITING: usize = 2;
    /// A sound that would start later than this says nothing useful any more.
    const LATE: usize = RATE * 3;
    /// The same sound again this soon is the same news, as when several people arrive at once.
    const REPEAT: usize = RATE;
    /// How long a replaced sound takes to fade, so cutting it doesn't click.
    const FADE: usize = RATE / 200;

    fn add(&mut self, chime: Chime) {
        if chime.samples.is_empty() {
            return;
        }
        if chime.urgent {
            self.waiting.retain(|waiting| waiting.id != chime.id);
            let fading: Vec<f32> = self.playing.iter().take(Self::FADE).copied().collect();
            self.start(chime);
            let length = fading.len();
            for (index, (sample, old)) in self.playing.iter_mut().zip(fading).enumerate() {
                *sample += old * (length - index) as f32 / length as f32;
            }
            return;
        }
        if !self.sounding() {
            return self.start(chime);
        }
        let repeated = (self.playing_id == Some(chime.id) && self.played < Self::REPEAT)
            || self.waiting.iter().any(|waiting| waiting.id == chime.id);
        let delay = self.playing.len()
            + self
                .waiting
                .iter()
                .map(|waiting| waiting.samples.len())
                .sum::<usize>();
        if !repeated && self.waiting.len() < Self::WAITING && delay <= Self::LATE {
            self.waiting.push_back(chime);
        }
    }

    fn start(&mut self, chime: Chime) {
        self.playing = chime.samples.into();
        self.playing_id = Some(chime.id);
        self.played = 0;
    }

    fn next(&mut self) -> Option<f32> {
        if self.playing.is_empty() {
            let chime = self.waiting.pop_front()?;
            self.start(chime);
        }
        let sample = self.playing.pop_front();
        self.played += 1;
        if self.playing.is_empty() {
            self.playing_id = None;
        }
        sample
    }

    fn sounding(&self) -> bool {
        !self.playing.is_empty() || !self.waiting.is_empty()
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

pub use flexspeak_synth::Voice;
use flexspeak_synth::soft_note;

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

/// How many frames the worker keeps queued for the device. About 20 ms is enough on desktop;
/// iOS asks for larger chunks and can delay the worker, so it gets three times that.
fn playback_target(rate: u32, ios: bool) -> usize {
    rate as usize * if ios { 3 } else { 1 } / 50
}

/// iOS keeps a stream running across route changes, such as AirPods connecting, and CPAL still
/// reports them as errors.
#[cfg(any(target_os = "ios", test))]
fn is_route_change(kind: cpal::ErrorKind, text: &str) -> bool {
    matches!(
        kind,
        cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::StreamInvalidated
    ) && text.contains("Audio route changed")
}

/// How long a stream may go without a callback before it counts as stopped. Callbacks come at
/// least every 100 ms, also while muted or silent.
#[cfg(any(target_os = "ios", test))]
const STALLED_AFTER: Duration = Duration::from_secs(2);

/// Notices streams that stopped without an error: a phone call that never says it is over, or
/// AirPods that drop out halfway through connecting, leave them open and silent for good.
#[cfg(any(target_os = "ios", test))]
struct Watchdog {
    /// The callback counts last seen, the microphone's and the playback's, and when each grew.
    seen: [(u64, Instant); 2],
    /// The microphone has run since the devices opened. One that never starts is left alone,
    /// since opening the devices over and over for it would break up what is heard.
    captured: bool,
}

#[cfg(any(target_os = "ios", test))]
impl Watchdog {
    fn new(counts: [u64; 2], now: Instant) -> Self {
        Self {
            seen: counts.map(|count| (count, now)),
            captured: false,
        }
    }

    fn stalled(&mut self, counts: [u64; 2], now: Instant) -> bool {
        self.captured |= self.seen[0].0 != counts[0];
        for (seen, count) in self.seen.iter_mut().zip(counts) {
            if seen.0 != count {
                *seen = (count, now);
            }
        }
        let still =
            |index: usize| now.saturating_duration_since(self.seen[index].1) >= STALLED_AFTER;
        still(1) || (self.captured && still(0))
    }
}

/// How often the microphone's and the playback's callbacks have run.
#[cfg(target_os = "ios")]
static CALLBACKS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

#[cfg(target_os = "ios")]
fn callbacks() -> [u64; 2] {
    [
        CALLBACKS[0].load(Ordering::Relaxed),
        CALLBACKS[1].load(Ordering::Relaxed),
    ]
}

pub(crate) fn report_stream_error(error: cpal::Error, errors: &ArrayQueue<String>) {
    #[cfg(target_os = "ios")]
    if is_route_change(error.kind(), &error.to_string()) {
        return;
    }
    // CPAL continues the stream after an xrun; a dropped buffer is not a device failure.
    if error.kind() != cpal::ErrorKind::Xrun {
        let _ = errors.push(error.to_string());
    }
}

/// Folds the microphone's channels into one. An audio interface offers its two inputs as left
/// and right, and with a microphone on one of them the average would halve the voice and add
/// the other input's noise. So a channel that stays far below the loudest is left out.
///
/// It runs in the device's callback: nothing here allocates once it is made.
struct Downmix {
    channels: Vec<Channel>,
    /// How far a channel's share moves per sample: all the way in 50 ms.
    step: f32,
    rate: f32,
    /// Seconds of sound measured so far, up to `SETTLED`.
    heard: f32,
}

struct Channel {
    /// How much of it goes into the mix, and how much should.
    share: f32,
    target: f32,
    /// Its energy in the callback under way.
    energy: f32,
    /// Its loudest recent moment, as average power.
    loudest: f32,
    live: bool,
}

impl Downmix {
    /// Sound to hear before leaving a channel out, in seconds.
    const SETTLED: f32 = 1.0;
    /// Quieter than this (-50 dBFS) is a pause, which tells nothing about where the voice is.
    const PAUSE: f32 = 1e-5;
    /// A channel is left out 20 dB under the loudest and taken back at 15 dB.
    const LEAVE: f32 = 0.01;
    const RETURN: f32 = 0.03;
    /// How long a loud moment counts, in seconds of sound: far longer than a pause in speech,
    /// so hum on an unused input can't pass for the voice meanwhile.
    const MEMORY: f32 = 10.0;

    fn new(channels: usize, rate: u32) -> Self {
        let share = 1.0 / channels as f32;
        Self {
            channels: (0..channels)
                .map(|_| Channel {
                    share,
                    target: share,
                    energy: 0.0,
                    loudest: 0.0,
                    live: true,
                })
                .collect(),
            step: 1.0 / (rate as f32 * 0.05),
            rate: rate as f32,
            heard: 0.0,
        }
    }

    fn mix(&mut self, frame: impl Iterator<Item = f32>) -> f32 {
        let mut mono = 0.0;
        for (channel, sample) in self.channels.iter_mut().zip(frame) {
            mono += sample * channel.share;
            channel.energy += sample * sample;
            channel.share += (channel.target - channel.share).clamp(-self.step, self.step);
        }
        mono
    }

    /// Looks at the channels again after a callback of `frames`.
    fn weigh(&mut self, frames: usize) {
        if self.channels.len() < 2 || frames == 0 {
            return;
        }
        let power = |channel: &Channel| channel.energy / frames as f32;
        let sound = self.channels.iter().map(power).fold(0.0, f32::max) >= Self::PAUSE;
        if sound {
            let seconds = frames as f32 / self.rate;
            let kept = (-seconds / Self::MEMORY).exp();
            self.heard = (self.heard + seconds).min(Self::SETTLED);
            for channel in &mut self.channels {
                channel.loudest = power(channel).max(channel.loudest * kept);
            }
        }
        for channel in &mut self.channels {
            channel.energy = 0.0;
        }
        if !sound || self.heard < Self::SETTLED {
            return;
        }
        let loudest = self.channels.iter().map(|c| c.loudest).fold(0.0, f32::max);
        for channel in &mut self.channels {
            let least = if channel.live {
                Self::LEAVE
            } else {
                Self::RETURN
            };
            channel.live = channel.loudest >= loudest * least;
        }
        let live = self.channels.iter().filter(|channel| channel.live).count();
        for channel in &mut self.channels {
            channel.target = if channel.live { 1.0 / live as f32 } else { 0.0 };
        }
    }
}

/// Carries the microphone's sound across a hole in it. Cut straight to what comes after, the
/// wave jumps, which clicks; so it goes on from where it was and slides over within 5 ms.
struct Join {
    last: f32,
    offset: f32,
    decay: f32,
}

impl Join {
    fn new(rate: u32) -> Self {
        Self {
            last: 0.0,
            offset: 0.0,
            // Down 60 dB over those samples.
            decay: 0.001_f32.powf(1.0 / (rate as f32 * 0.005)),
        }
    }

    /// The next sample; `cut` when the system lost some before it.
    fn next(&mut self, sample: f32, cut: bool) -> f32 {
        let jump = self.last - sample;
        // A device may hand over something that is no number, which must not stay.
        if cut && jump.is_finite() {
            self.offset = jump;
        }
        self.last = sample + self.offset;
        self.offset *= self.decay;
        if self.offset.abs() < 1e-6 {
            self.offset = 0.0;
        }
        self.last
    }
}

/// Raises a device callback's thread as the hub's own is, once, from inside the callback: CPAL
/// leaves it at normal priority, where a busy computer holds it up. Not being allowed to
/// changes nothing else.
#[cfg(windows)]
#[derive(Default)]
struct Raised(bool);

#[cfg(windows)]
impl Raised {
    fn once(&mut self) {
        if !std::mem::replace(&mut self.0, true) {
            crate::hub::prioritize_audio_thread();
        }
    }
}

fn make_input<T>(
    device: &Device,
    config: &SupportedStreamConfig,
    capture: Arc<Capture>,
    errors: Arc<ArrayQueue<String>>,
    echo: bool,
) -> Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    let failure = capture.discontinuity.clone();
    let mut downmix = Downmix::new(channels, rate);
    let mut join = Join::new(rate);
    // CPAL reports lost audio right before the buffer that follows it.
    let lost = Arc::new(AtomicBool::new(false));
    let cut = lost.clone();
    #[cfg(windows)]
    let mut raised = Raised::default();
    Ok(device.build_input_stream(
        config.config(),
        move |data: &[T], info| {
            #[cfg(windows)]
            raised.once();
            let _trace = profiler::scope(Category::AudioCallbacks, "audio.capture_callback");
            #[cfg(target_os = "ios")]
            CALLBACKS[0].fetch_add(1, Ordering::Relaxed);
            let generation = capture.generation.load(Ordering::Acquire);
            if generation & 1 == 0 {
                return;
            }
            let timestamp = info.timestamp();
            let at = if echo {
                callback_time(timestamp.capture, timestamp.callback, Instant::now())
            } else {
                None
            };
            let mut peak = 0.0_f32;
            let mut cut = cut.swap(false, Ordering::Relaxed);
            for (index, frame) in data.chunks_exact(channels).enumerate() {
                let mono = downmix.mix(frame.iter().map(|&v| f32::from_sample(v)));
                let mono = join.next(mono, std::mem::take(&mut cut));
                peak = peak.max(mono.abs());
                if capture
                    .samples
                    .push((
                        generation,
                        Timed {
                            value: mono,
                            at: sample_time(at, index, rate),
                        },
                    ))
                    .is_err()
                {
                    capture.discontinuity.set(Discontinuity::PILED_UP);
                    break;
                }
            }
            downmix.weigh(data.len() / channels);
            if capture.generation.load(Ordering::Acquire) == generation {
                let level = if capture.sending.load(Ordering::Relaxed) {
                    peak
                } else {
                    0.0
                };
                capture.level.store(level.to_bits(), Ordering::Relaxed);
            }
        },
        move |error| {
            if error.kind() == cpal::ErrorKind::Xrun {
                lost.store(true, Ordering::Relaxed);
                failure.set(Discontinuity::MIC_GLITCH);
            }
            report_stream_error(error, &errors);
        },
        Some(Duration::from_secs(5)),
    )?)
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

/// How often playback ran out of audio since the app started. Each time is a short dropout:
/// the worker filling the queue fell behind the device.
static PLAYBACK_GAPS: AtomicU64 = AtomicU64::new(0);

/// How long the output device lately took from asking for sound to playing it, as far as the
/// system knows, in microseconds. A headset's own radio isn't in it.
static DEVICE_DELAY: AtomicU32 = AtomicU32::new(0);

pub fn playback_gaps() -> u64 {
    PLAYBACK_GAPS.load(Ordering::Relaxed)
}

/// What became of incoming voice since the app started, across servers and counted in packets.
/// Loss on the network shows up here as packets filled in or dropped, not as playback gaps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VoicePlayback {
    /// Decoded and played as received.
    pub played: u64,
    /// Missing when due and filled in by the decoder.
    pub concealed: u64,
    /// Missing when due and rebuilt from the packet after it.
    pub recovered: u64,
    /// Received but not played: too late, a duplicate, or the queue was full.
    pub dropped: u64,
    /// Talkers taken away because nothing arrived for too long.
    pub timed_out: u64,
    /// The most packets any talker had waiting after the last refill.
    pub queued: usize,
}

static VOICE: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static VOICE_QUEUED: AtomicUsize = AtomicUsize::new(0);

pub fn voice_playback() -> VoicePlayback {
    let [played, concealed, recovered, dropped, timed_out] =
        VOICE.each_ref().map(|count| count.load(Ordering::Relaxed));
    VoicePlayback {
        played,
        concealed,
        recovered,
        dropped,
        timed_out,
        queued: VOICE_QUEUED.load(Ordering::Relaxed),
    }
}

/// Adds what the jitter buffers of every server did since the last refill.
pub fn count_voice(stats: tsclientlib::audio::VoiceStats, queued: usize) {
    let counts = [
        stats.played,
        stats.concealed,
        stats.recovered,
        stats.dropped,
        stats.timed_out,
    ];
    for (total, count) in VOICE.iter().zip(counts) {
        if count > 0 {
            total.fetch_add(count, Ordering::Relaxed);
        }
    }
    VOICE_QUEUED.store(queued, Ordering::Relaxed);
}

/// Keeps the output continuous when the queue runs dry. Silence cut into the middle of a wave
/// is a click, so the last sample dies away instead and the audio that follows fades in over it.
struct Flow {
    last: [f32; 2],
    tail: [f32; 2],
    fade: f32,
    fade_step: f32,
    decay: f32,
    dry: bool,
    /// Set by the first sample, so the wait for the worker to start is not counted.
    primed: bool,
    gaps: u32,
}

impl Flow {
    /// Both the fade in and the dying away take about this long.
    const SECONDS: f32 = 0.004;

    fn new(rate: u32) -> Self {
        let samples = rate as f32 * Self::SECONDS;
        Self {
            last: [0.0; 2],
            tail: [0.0; 2],
            fade: 1.0,
            fade_step: 1.0 / samples,
            // Down 60 dB over those samples.
            decay: 0.001_f32.powf(1.0 / samples),
            dry: false,
            primed: false,
            gaps: 0,
        }
    }

    fn next(&mut self, queue: &ArrayQueue<[f32; 2]>) -> [f32; 2] {
        let Some(sample) = queue.pop() else {
            if !self.dry {
                self.dry = true;
                self.tail = self.last;
                self.fade = 0.0;
                self.gaps += u32::from(self.primed);
            }
            self.fall();
            self.last = self.tail;
            return self.tail;
        };
        self.primed = true;
        self.dry = false;
        if self.fade < 1.0 || self.tail != [0.0; 2] {
            self.fade = (self.fade + self.fade_step).min(1.0);
            self.fall();
            self.last = [
                sample[0] * self.fade + self.tail[0],
                sample[1] * self.fade + self.tail[1],
            ];
        } else {
            self.last = sample;
        }
        self.last
    }

    fn fall(&mut self) {
        for value in &mut self.tail {
            *value *= self.decay;
            if value.abs() < 1e-5 {
                *value = 0.0;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn make_output<T>(
    device: &Device,
    config: &SupportedStreamConfig,
    queue: Arc<ArrayQueue<[f32; 2]>>,
    errors: Arc<ArrayQueue<String>>,
    volume: Arc<PlaybackVolume>,
    reference: Option<Arc<ArrayQueue<Timed<[f32; 2]>>>>,
    discontinuity: Arc<Discontinuity>,
    count_gaps: bool,
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
    f32: FromSample<T>,
{
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    let failure = discontinuity.clone();
    let mut gain = volume.gain();
    let mut flow = Flow::new(rate);
    // Smooth live volume changes over about 5 ms to avoid abrupt sample jumps.
    let gain_step = 1.0 / (config.sample_rate() as f32 * 0.005);
    #[cfg(windows)]
    let mut raised = Raised::default();
    Ok(device.build_output_stream(
        config.config(),
        move |data: &mut [T], info| {
            #[cfg(windows)]
            raised.once();
            let _trace = profiler::scope(Category::AudioCallbacks, "audio.playback_callback");
            let observed = reference.as_ref().map(|_| Instant::now());
            let gaps = flow.gaps;
            #[cfg(target_os = "ios")]
            {
                PLAYBACK_CALLBACK_FRAMES.store((data.len() / channels) as u64, Ordering::Relaxed);
                CALLBACKS[1].fetch_add(1, Ordering::Relaxed);
            }
            write_playback(
                data,
                channels,
                &queue,
                &mut flow,
                &mut gain,
                volume.gain(),
                gain_step,
            );
            if count_gaps {
                if flow.gaps != gaps {
                    PLAYBACK_GAPS.fetch_add(u64::from(flow.gaps - gaps), Ordering::Relaxed);
                }
                let timestamp = info.timestamp();
                let delay = timestamp.playback.duration_since(timestamp.callback);
                let delay = u32::try_from(delay.as_micros()).unwrap_or(u32::MAX);
                DEVICE_DELAY.store(delay, Ordering::Relaxed);
            }
            if let Some(reference) = &reference {
                let timestamp = info.timestamp();
                let at = callback_time(timestamp.playback, timestamp.callback, observed.unwrap());
                record_playback(data, channels, rate, at, reference, &discontinuity);
            }
        },
        move |error| {
            if error.kind() == cpal::ErrorKind::Xrun {
                failure.set(Discontinuity::PLAYBACK_GLITCH);
            }
            report_stream_error(error, &errors);
        },
        Some(Duration::from_secs(5)),
    )?)
}

fn record_playback<T: SizedSample>(
    data: &[T],
    channels: usize,
    rate: u32,
    at: Option<Instant>,
    reference: &ArrayQueue<Timed<[f32; 2]>>,
    discontinuity: &Discontinuity,
) where
    f32: FromSample<T>,
{
    // Copy actual submitted samples, including gain, quantization, mono and underflow.
    for (index, frame) in data.chunks_exact(channels).enumerate() {
        let left = f32::from_sample(frame[0]);
        let right = if channels == 1 {
            left
        } else {
            f32::from_sample(frame[1])
        };
        if reference
            .push(Timed {
                value: [left, right],
                at: sample_time(at, index, rate),
            })
            .is_err()
        {
            discontinuity.set(Discontinuity::ECHO_PILED_UP);
            break;
        }
    }
}

/// The size of the latest playback callback in frames. A phone asks for far larger chunks than
/// a desktop device, and the queue has to cover one.
#[cfg(target_os = "ios")]
pub static PLAYBACK_CALLBACK_FRAMES: AtomicU64 = AtomicU64::new(0);

fn write_playback<T: SizedSample + FromSample<f32>>(
    data: &mut [T],
    channels: usize,
    queue: &ArrayQueue<[f32; 2]>,
    flow: &mut Flow,
    gain: &mut f32,
    target_gain: f32,
    gain_step: f32,
) {
    fn write<T: SizedSample + FromSample<f32>>(
        data: &mut [T],
        channels: usize,
        mut next: impl FnMut() -> [f32; 2],
        gain: &mut f32,
        target: f32,
        step: f32,
        mut frame_out: impl FnMut(&mut [T], [f32; 2], f32),
    ) {
        let mut frames = data.chunks_exact_mut(channels);
        while *gain != target {
            let Some(frame) = frames.next() else { return };
            *gain += (target - *gain).clamp(-step, step);
            frame_out(frame, next(), *gain);
        }
        for frame in frames {
            frame_out(frame, next(), *gain);
        }
    }
    match channels {
        1 => write(
            data,
            channels,
            || flow.next(queue),
            gain,
            target_gain,
            gain_step,
            |frame, [left, right], gain| {
                frame[0] = T::from_sample((left + right) * 0.5 * gain);
            },
        ),
        2 => write(
            data,
            channels,
            || flow.next(queue),
            gain,
            target_gain,
            gain_step,
            |frame, [left, right], gain| {
                frame[0] = T::from_sample(left * gain);
                frame[1] = T::from_sample(right * gain);
            },
        ),
        _ => write(
            data,
            channels,
            || flow.next(queue),
            gain,
            target_gain,
            gain_step,
            |frame, [left, right], gain| {
                frame[0] = T::from_sample(left * gain);
                frame[1] = T::from_sample(right * gain);
                frame[2..].fill(T::EQUILIBRIUM);
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use audiopus::coder::Decoder;
    use tsclientlib::{ClientId, audio::AudioHandler};
    use tsproto_packets::packets::{AudioData, InAudioBuf};

    /// Two seconds of 10 ms worker ticks against device callbacks of `frames`; the callbacks
    /// that found too little audio queued.
    fn starved_callbacks(target: usize, frames: usize) -> usize {
        let mut engine =
            AudioEngine::without_devices(crate::transmission::Settings::default()).unwrap();
        engine.output_target = target;
        let mut starved = 0;
        let mut next_callback = 0;
        for tick in 0..200 {
            engine.tick(false, |_| {}).unwrap();
            let elapsed = (tick + 1) * RATE / 100;
            while next_callback + frames <= elapsed {
                if (0..frames)
                    .filter(|_| engine.playback.pop().is_some())
                    .count()
                    < frames
                {
                    starved += 1;
                }
                next_callback += frames;
            }
        }
        starved
    }

    #[test]
    fn the_ios_playback_queue_covers_a_phone_sized_callback() {
        assert!(starved_callbacks(playback_target(48_000, false), 1024) > 0);
        assert_eq!(starved_callbacks(playback_target(48_000, true), 1024), 0);
        assert_eq!(starved_callbacks(playback_target(48_000, true), 2048), 0);
    }

    #[test]
    fn streams_that_stop_without_an_error_are_noticed() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        // Counts carry on from the streams before these.
        let mut dog = Watchdog::new([40, 90], start);
        assert!(!dog.stalled([41, 91], at(1900)));
        assert!(!dog.stalled([41, 92], at(3800)));
        assert!(dog.stalled([41, 93], at(3900)), "the microphone stopped");
        assert!(!dog.stalled([42, 94], at(4000)));
        assert!(dog.stalled([60, 94], at(6000)), "playback stopped");

        // A microphone that never ran isn't a reason to keep opening the devices.
        let mut dog = Watchdog::new([0, 0], start);
        assert!(!dog.stalled([0, 1], at(1000)));
        assert!(!dog.stalled([0, 2], at(2900)));
        assert!(dog.stalled([0, 2], at(4900)));
    }

    #[test]
    fn only_route_changes_survive_on_ios() {
        assert!(is_route_change(
            cpal::ErrorKind::DeviceChanged,
            "Audio route changed"
        ));
        assert!(is_route_change(
            cpal::ErrorKind::StreamInvalidated,
            "Audio route changed"
        ));
        assert!(!is_route_change(
            cpal::ErrorKind::StreamInvalidated,
            "Audio media services were reset"
        ));
        assert!(!is_route_change(
            cpal::ErrorKind::DeviceNotAvailable,
            "No suitable audio route"
        ));
    }

    #[test]
    fn playback_matches_the_original_ramp_and_channel_conversion() {
        for channels in [1, 2, 6] {
            for (initial, target) in [(0.0_f32, 1.0_f32), (1.0, 0.0), (0.37, 0.37)] {
                let queue = ArrayQueue::new(700);
                let mut expected = vec![0_i16; 800 * channels];
                let mut old_gain = initial;
                // Past the end of the queue the last sample dies away.
                let decay = Flow::new(48_000).decay;
                let mut last = [0.0_f32; 2];
                for (index, frame) in expected.chunks_exact_mut(channels).enumerate() {
                    old_gain += (target - old_gain).clamp(-1.0_f32 / 240.0, 1.0 / 240.0);
                    if index < 700 {
                        last = [index as f32 / 1000.0, -(index as f32) / 2000.0];
                        queue.push(last).unwrap();
                    } else {
                        last = last.map(|value| {
                            let value = value * decay;
                            if value.abs() < 1e-5 { 0.0 } else { value }
                        });
                    }
                    let [left, right] = last;
                    frame[0] = i16::from_sample(if channels == 1 {
                        (left + right) * 0.5 * old_gain
                    } else {
                        left * old_gain
                    });
                    if channels > 1 {
                        frame[1] = i16::from_sample(right * old_gain);
                    }
                }
                let mut actual = vec![123_i16; expected.len()];
                let mut gain = initial;
                let mut flow = Flow::new(48_000);
                for chunk in actual.chunks_mut(channels * 137) {
                    write_playback(
                        chunk,
                        channels,
                        &queue,
                        &mut flow,
                        &mut gain,
                        target,
                        1.0 / 240.0,
                    );
                }
                assert_eq!(actual, expected);
                assert_eq!(gain, old_gain);
                assert!(queue.is_empty());
            }
        }
    }

    #[test]
    fn the_soft_limit_leaves_normal_levels_alone_and_keeps_peaks_inside_full_scale() {
        for sample in [0.0, 0.3, -0.8, 0.8] {
            assert_eq!(soft_limit(sample), sample);
        }
        let mut last = 0.8;
        for tenths in 9..40 {
            let limited = soft_limit(tenths as f32 / 10.0);
            assert!(limited >= last && limited <= 1.0, "{tenths}: {limited}");
            assert_eq!(soft_limit(-(tenths as f32) / 10.0), -limited);
            last = limited;
        }
    }

    #[test]
    fn mute_and_deafen_cues_are_short_quiet_and_all_different() {
        let cues = [
            Cue::MicOff,
            Cue::MicOn,
            Cue::SoundOff,
            Cue::SoundOn,
            Cue::Joined,
            Cue::Moved,
            Cue::ViewerJoined,
            Cue::ViewerLeft,
            Cue::StreamOn,
            Cue::StreamOff,
            Cue::StillMuted,
        ]
        .map(cue_samples);
        for cue in &cues {
            assert!(cue.len() < RATE * 3 / 10, "brief enough to repeat quickly");
            assert!(cue.iter().all(|sample| sample.abs() <= 0.2));
            assert!(cue.iter().any(|sample| sample.abs() > 0.08));
        }
        for (index, cue) in cues.iter().enumerate() {
            assert!(cues[index + 1..].iter().all(|other| other != cue));
        }
    }

    #[test]
    fn the_poke_chime_is_short_quiet_and_fades_out() {
        let chime = cue_samples(Cue::Poke);
        assert_eq!(chime.len(), RATE * 7 / 20);
        assert!(chime.iter().all(|sample| sample.abs() <= 0.28));
        assert!(chime.iter().any(|sample| sample.abs() > 0.1));
        assert!(
            chime[chime.len() - 10..]
                .iter()
                .all(|sample| sample.abs() < 0.06)
        );
    }

    fn chime(id: u16, level: f32, length: usize) -> Chime {
        Chime {
            id,
            urgent: false,
            samples: vec![level; length],
        }
    }

    fn heard(chimes: &mut Chimes) -> Vec<f32> {
        std::iter::from_fn(|| chimes.next()).collect()
    }

    #[test]
    fn sounds_wait_their_turn_instead_of_cutting_each_other_off() {
        let mut chimes = Chimes::default();
        chimes.add(chime(1, 0.1, 3));
        chimes.add(chime(2, 0.2, 2));
        assert_eq!(chimes.next(), Some(0.1), "the first is already playing");
        chimes.add(chime(3, 0.3, 1));
        assert_eq!(heard(&mut chimes), [0.1, 0.1, 0.2, 0.2, 0.3]);
        assert!(!chimes.sounding());
        chimes.add(chime(1, 0.1, 0));
        assert!(!chimes.sounding(), "nothing to play");
    }

    #[test]
    fn a_burst_of_sounds_is_cut_down_to_its_first_few() {
        let mut chimes = Chimes::default();
        for id in 1..=10 {
            chimes.add(chime(id, f32::from(id), 2));
        }
        assert_eq!(heard(&mut chimes), [1.0, 1.0, 2.0, 2.0, 3.0, 3.0]);

        // Five people arriving at once are one sound, and so are two a moment apart.
        for _ in 0..5 {
            chimes.add(chime(7, 0.7, RATE * 2));
        }
        assert!(chimes.waiting.is_empty());
        for _ in 0..RATE / 2 {
            chimes.next();
        }
        chimes.add(chime(7, 0.7, RATE * 2));
        assert!(chimes.waiting.is_empty(), "still the same news");
        // Later than that it is someone else, heard once more however many follow.
        for _ in 0..RATE {
            chimes.next();
        }
        chimes.add(chime(7, 0.7, RATE * 2));
        chimes.add(chime(7, 0.7, RATE * 2));
        assert_eq!(chimes.waiting.len(), 1);

        // Nothing lines up to start seconds after the event it is about.
        let mut chimes = Chimes::default();
        chimes.add(chime(1, 0.1, Chimes::LATE + 1));
        chimes.add(chime(2, 0.2, 2));
        assert!(chimes.waiting.is_empty(), "would start too late");
        for _ in 0..2 {
            chimes.next();
        }
        chimes.add(chime(2, 0.2, 2));
        assert_eq!(chimes.waiting.len(), 1);
    }

    #[test]
    fn what_you_just_did_is_heard_at_once_and_never_lines_up() {
        // Like a real sound, it starts from silence.
        let urgent = |id, level: f32| Chime {
            id,
            urgent: true,
            samples: [vec![0.0; Chimes::FADE], vec![level; Chimes::FADE]].concat(),
        };
        let mut chimes = Chimes::default();
        chimes.add(chime(1, 0.5, RATE));
        chimes.add(chime(2, 0.2, 2));
        chimes.next();
        // Muting and unmuting over and over: only the last one is left to play.
        for _ in 0..6 {
            chimes.add(urgent(8, 0.1));
            chimes.add(urgent(9, 0.3));
        }
        let played = heard(&mut chimes);
        assert_eq!(played.len(), Chimes::FADE * 2 + 2, "then what was waiting");
        assert_eq!(played[0], 0.5, "carries on from where the old sound was");
        assert!(
            played[..Chimes::FADE]
                .windows(2)
                .all(|pair| pair[1] < pair[0])
        );
        assert!(
            played[Chimes::FADE - 1] < 0.01,
            "and fades out under the new one"
        );
        assert_eq!(played[Chimes::FADE..Chimes::FADE * 2], [0.3; Chimes::FADE]);
        assert_eq!(played[Chimes::FADE * 2..], [0.2, 0.2]);
    }

    #[test]
    fn a_muted_microphone_is_still_processed_but_nothing_is_sent_or_metered() -> Result<()> {
        let mut engine = AudioEngine::without_devices(crate::transmission::Settings::default())?;
        engine.levels.on = true;
        let speak = |engine: &mut AudioEngine| {
            for i in 0..FRAME * 2 {
                let at = i as f32 / RATE as f32;
                engine.push_mic((at * 440.0 * std::f32::consts::TAU).sin() * 0.3);
            }
        };
        // Muted from the start: the samples are taken off the device queue and processed.
        speak(&mut engine);
        assert!(engine.tick(false, |_| {})?.is_empty());
        assert!(engine.capture.samples.is_empty());
        assert!(engine.pcm.samples.is_empty());
        assert_eq!(engine.level(), 0.0);
        assert!(!engine.transmitting());
        assert_eq!(engine.levels.mic.captured.samples(), 0);
        // Unmuted, the same audio is sent and measured.
        engine.set_capture(true)?;
        speak(&mut engine);
        let spoken = engine.tick(false, |_| {})?;
        assert!(spoken.iter().any(is_voice));
        assert!(engine.levels.mic.captured.samples() > 0);
        assert!(engine.levels.sent_frames > 0);
        // Muting again ends the utterance and stops sending at once.
        engine.set_capture(false)?;
        speak(&mut engine);
        let spoken = engine.tick(false, |_| {})?;
        assert!(!spoken.iter().any(is_voice));
        assert!(engine.capture.samples.is_empty());
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn microphone_audio_without_timing_keeps_echo_cancellation_running() -> Result<()> {
        let mut engine = AudioEngine::without_devices(crate::transmission::Settings::default())?;
        engine.processor = Processor::new(audio_processing::Settings {
            echo_cancellation: true,
            ..audio_processing::Settings::default()
        })?;
        // Muted from the start and then sending: neither stops on samples with no timestamp.
        for sending in [false, true] {
            engine.set_capture(sending)?;
            for _ in 0..FRAME * 3 {
                engine.push_mic(0.1);
            }
            engine.tick(false, |_| {})?;
            assert!(engine.capture.samples.is_empty());
        }
        Ok(())
    }

    fn is_voice(spoken: &Spoken) -> bool {
        matches!(spoken, Spoken::Frame(_))
    }

    /// 100 ms of a tone into the microphone, and what comes out for the servers.
    fn hum(engine: &mut AudioEngine) -> Result<Vec<Spoken>> {
        for i in 0..FRAME * 5 {
            let at = i as f32 / RATE as f32;
            engine.push_mic((at * 440.0 * std::f32::consts::TAU).sin() * 0.3);
        }
        engine.tick(false, |_| {})
    }

    #[test]
    fn the_codec_changes_between_voice_and_music_while_you_speak() -> Result<()> {
        let frame = [0.1; FRAME];
        let mut voice = VoiceEncoder::new()?;
        assert!(!voice.set_codec(CodecType::OpusVoice, 7)?);
        assert!(!voice.end(), "nothing was said yet");
        for codec in [CodecType::OpusMusic, CodecType::OpusVoice] {
            assert!(!voice.encode(&frame)?.is_empty());
            // What was being said ends, and goes on as a new utterance.
            assert!(voice.set_codec(codec, 7)?);
            assert_eq!(voice.codec, codec);
            assert!(!voice.end());
            assert!(!voice.encode(&frame)?.is_empty());
        }
        // Another quality of the same codec interrupts nothing.
        assert!(!voice.set_codec(CodecType::OpusVoice, 10)?);
        assert!(voice.end());
        Ok(())
    }

    #[test]
    fn recovery_data_goes_out_only_while_your_packets_get_lost() -> Result<()> {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut voice = VoiceEncoder::new()?;
        voice.set_codec(CodecType::OpusVoice, 7)?;
        let sent = |voice: &VoiceEncoder| {
            let expected = voice.encoder.packet_loss_perc().unwrap();
            assert_eq!(voice.encoder.inband_fec().unwrap(), expected > 0);
            expected
        };
        for loss in [None, Some(0.0), Some(1.0)] {
            voice.set_loss(loss, at(0))?;
            assert_eq!(sent(&voice), 0);
        }
        voice.set_loss(Some(3.0), at(1))?;
        assert_eq!(sent(&voice), 10);
        // The figure going missing changes nothing, a clean minute does, and loss in between
        // starts that minute over.
        voice.set_loss(None, at(100))?;
        voice.set_loss(Some(0.0), at(101))?;
        voice.set_loss(Some(0.0), at(160))?;
        assert_eq!(sent(&voice), 10);
        voice.set_loss(Some(2.0), at(160))?;
        voice.set_loss(Some(0.0), at(161))?;
        voice.set_loss(Some(0.0), at(220))?;
        assert_eq!(sent(&voice), 10);
        // It would switch music to speech coding, and dull a low quality.
        voice.set_codec(CodecType::OpusMusic, 7)?;
        assert_eq!(sent(&voice), 0);
        voice.set_codec(CodecType::OpusVoice, 5)?;
        assert_eq!(sent(&voice), 0);
        voice.set_codec(CodecType::OpusVoice, 6)?;
        assert_eq!(sent(&voice), 10);
        voice.set_loss(Some(0.0), at(221))?;
        assert_eq!(sent(&voice), 0);
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn a_lost_buffer_does_not_end_what_you_are_saying() -> Result<()> {
        for echo_cancellation in [false, true] {
            let mut engine =
                AudioEngine::without_devices(crate::transmission::Settings::default())?;
            engine.processor = Processor::new(audio_processing::Settings {
                echo_cancellation,
                automatic_gain: true,
                ..audio_processing::Settings::default()
            })?;
            engine.reference = echo_cancellation
                .then(|| Reference::new(RATE as u32))
                .transpose()?;
            engine.set_capture(true)?;
            for at in [None, Some(Instant::now())] {
                // With a time, echo cancellation is running; without, it still waits for that.
                if let Some(reference) = engine.reference.as_ref().filter(|_| at.is_some()) {
                    for _ in 0..RATE / 10 {
                        let _ = reference.samples.push(Timed {
                            value: [0.1; 2],
                            at,
                        });
                    }
                }
                hum(&mut engine)?;
            }
            for (cause, ends) in [
                (Discontinuity::MIC_GLITCH, false),
                (Discontinuity::PLAYBACK_GLITCH, false),
                (Discontinuity::ECHO_PILED_UP, false),
                (Discontinuity::PILED_UP, true),
            ] {
                assert!(hum(&mut engine)?.iter().any(is_voice));
                engine.capture.discontinuity.set(cause);
                let spoken = hum(&mut engine)?;
                assert_eq!(
                    spoken.contains(&Spoken::End),
                    ends,
                    "echo {echo_cancellation}, cause {cause}"
                );
                // What was queued is only dropped when it had piled up.
                assert_eq!(spoken.len() >= 5, !ends, "{}", spoken.len());
            }
        }
        Ok(())
    }

    #[test]
    fn a_hole_in_the_microphone_audio_does_not_click() {
        const CUT: usize = 1021;
        let tone = |i: usize| (i as f32 / 48.0 * std::f32::consts::TAU).sin() * 0.5;
        let mut join = Join::new(48_000);
        // Half a turn is missing where the tone is at its peak.
        let joined: Vec<f32> = (0..CUT)
            .chain(CUT + 24..3000)
            .scan(0, |before, i| {
                let cut = i > *before + 1;
                *before = i;
                Some(join.next(tone(i), cut))
            })
            .collect();
        let steepest = |samples: &[f32]| {
            samples
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).abs())
                .fold(0.0, f32::max)
        };
        assert!(
            (tone(CUT + 24) - tone(CUT - 1)).abs() > 0.9,
            "a jump without it"
        );
        assert!(steepest(&joined) < 0.1, "{}", steepest(&joined));
        // Untouched before, and again 5 ms after.
        assert_eq!(joined[..CUT], (0..CUT).map(tone).collect::<Vec<_>>());
        assert!((joined[CUT + 240] - tone(CUT + 24 + 240)).abs() < 2e-3);
        join.next(f32::NAN, false);
        join.next(0.5, true);
        assert_eq!(join.next(0.25, false), 0.25);
    }

    /// Plays two channels, each a steady level in dBFS, to a downmix in buffers of 10 ms and
    /// returns how loud the last one of `seconds` came out.
    fn mixed(downmix: &mut Downmix, seconds: f32, levels: [f32; 2]) -> f32 {
        let [left, right] = levels.map(|db| 10.0_f32.powf(db / 20.0));
        let mut last = 0.0;
        for _ in 0..(seconds * 100.0) as usize {
            for _ in 0..480 {
                last = downmix.mix([left, right].into_iter());
            }
            downmix.weigh(480);
        }
        20.0 * last.log10()
    }

    #[test]
    fn a_microphone_on_one_input_of_two_is_sent_at_its_own_level() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.2, "{a} dB, not {b}");
        let mut downmix = Downmix::new(2, 48_000);
        // Before anyone speaks both count, as far as anyone can tell.
        near(mixed(&mut downmix, 5.0, [-70.0, -200.0]), -76.0);
        near(mixed(&mut downmix, 0.5, [-20.0, -60.0]), -25.9);
        // After a second of speech the other input is out, and it stays out in a pause, where
        // its hum is the louder of the two.
        near(mixed(&mut downmix, 1.0, [-20.0, -60.0]), -20.0);
        near(mixed(&mut downmix, 5.0, [-80.0, -60.0]), -80.0);
        near(mixed(&mut downmix, 0.1, [-20.0, -60.0]), -20.0);
        // Someone on the second input counts again.
        near(mixed(&mut downmix, 1.0, [-20.0, -20.0]), -20.0);
        near(mixed(&mut downmix, 1.0, [-20.0, -30.0]), -23.6);

        // A stereo microphone stays as it was, one voice nearer to one side.
        let mut downmix = Downmix::new(2, 48_000);
        near(mixed(&mut downmix, 3.0, [-20.0, -32.0]), -24.1);
        // And the share moves without a step.
        let mut downmix = Downmix::new(2, 48_000);
        let mut before = 0.05;
        for _ in 0..200 {
            for _ in 0..480 {
                let now = downmix.mix([0.1, 0.0].into_iter());
                assert!((now - before).abs() < 1e-4);
                before = now;
            }
            downmix.weigh(480);
        }
        assert!((before - 0.1).abs() < 1e-4);
        // One channel is just that.
        let mut single = Downmix::new(1, 48_000);
        assert_eq!(single.mix([0.3].into_iter()), 0.3);
        single.weigh(1);
        assert_eq!(single.mix([0.3].into_iter()), 0.3);
    }

    #[test]
    fn capture_generations_reject_inflight_audio_after_a_reset() {
        let capture = Capture {
            samples: ArrayQueue::new(8),
            generation: AtomicU64::new(0),
            level: AtomicU32::new(0),
            sending: AtomicBool::new(false),
            discontinuity: Arc::default(),
        };
        capture.clear(true);
        let before_mute = capture.generation.load(Ordering::Acquire);
        capture.clear(false);
        capture
            .samples
            .push((
                before_mute,
                Timed {
                    value: 0.9,
                    at: None,
                },
            ))
            .ok()
            .unwrap();
        assert!(capture.pop().is_none());
        capture.clear(true);
        capture
            .samples
            .push((
                before_mute,
                Timed {
                    value: 0.8,
                    at: None,
                },
            ))
            .ok()
            .unwrap();
        let current = capture.generation.load(Ordering::Acquire);
        capture
            .samples
            .push((
                current,
                Timed {
                    value: 0.2,
                    at: None,
                },
            ))
            .ok()
            .unwrap();
        assert_eq!(capture.pop().unwrap().value, 0.2);
        assert!(capture.pop().is_none());
    }

    #[test]
    fn echo_reference_matches_quantized_output_after_volume_layout_and_underflow() {
        let now = Instant::now();
        for channels in [1, 2, 6] {
            let playback = ArrayQueue::new(3);
            playback.push([0.8, -0.2]).unwrap();
            playback.push([0.4, 0.6]).unwrap();
            let mut submitted = vec![0_i16; channels * 3];
            write_playback(
                &mut submitted,
                channels,
                &playback,
                &mut Flow::new(48_000),
                &mut 0.0,
                0.5,
                0.25,
            );
            let reference = ArrayQueue::new(3);
            let dropped = Discontinuity::default();
            record_playback(&submitted, channels, 48000, Some(now), &reference, &dropped);
            for (index, actual) in submitted.chunks_exact(channels).enumerate() {
                let sample = reference.pop().unwrap();
                let left = f32::from_sample(actual[0]);
                let right = if channels == 1 {
                    left
                } else {
                    f32::from_sample(actual[1])
                };
                assert_eq!(sample.value, [left, right]);
                assert_eq!(sample.at, sample_time(Some(now), index, 48000));
            }
            assert_eq!(dropped.take(), 0);
            let small = ArrayQueue::new(1);
            record_playback(&submitted, channels, 48000, Some(now), &small, &dropped);
            assert_eq!(
                dropped.take(),
                Discontinuity::ECHO_PILED_UP,
                "Overflow must request a DSP reset"
            );
        }
    }

    #[test]
    fn resampled_timestamps_include_filter_delay_and_variable_frame_counts() -> Result<()> {
        let start = Instant::now();
        for rate in [44100, 48000, 96000] {
            let mut converter = RateConverter::new(rate, 48000, 1, rate as usize / 100)?;
            let mut clock = ResampleClock::default();
            let mut produced = 0;
            for block in 0..100 {
                let delay = converter.output_delay();
                let (_, count) = converter.process()?;
                let first = start + Duration::from_millis(block * 10);
                let at = clock
                    .advance(Some(first), rate as usize / 100, count, rate, delay)
                    .unwrap();
                let expected = sample_time(Some(start), produced, 48000).unwrap()
                    - Duration::from_secs_f64(delay as f64 / 48000.0);
                assert!(
                    at.max(expected).duration_since(at.min(expected)) <= Duration::from_nanos(1)
                );
                produced += count;
            }
        }
        Ok(())
    }

    #[test]
    fn microphone_gaps_are_logged_by_cause_at_most_once_a_second() -> Result<()> {
        let mut engine = AudioEngine::without_devices(crate::transmission::Settings::default())?;
        // A gap a device callback reports is taken by the next tick.
        engine.capture.discontinuity.set(Discontinuity::MIC_GLITCH);
        engine.tick(false, |_| {})?;
        assert_eq!(engine.capture.discontinuity.take(), 0);
        assert_eq!(
            engine.gaps,
            Gaps::default(),
            "the first one is logged at once"
        );

        let start = Instant::now() + Duration::from_secs(2);
        let both = Discontinuity::PILED_UP | Discontinuity::ECHO_PILED_UP;
        engine.gaps.count(both, Duration::from_millis(300));
        assert_eq!(
            engine.gaps_due(start),
            Some(Gaps {
                times: 1,
                piled_up: 1,
                echo_piled_up: 1,
                away: Duration::from_millis(300),
                ..Gaps::default()
            })
        );
        engine
            .gaps
            .count(Discontinuity::PLAYBACK_GLITCH, Duration::from_millis(10));
        let glitches = Discontinuity::MIC_GLITCH | Discontinuity::PLAYBACK_GLITCH;
        engine.gaps.count(glitches, Duration::from_millis(12));
        assert_eq!(engine.gaps_due(start + Duration::from_millis(500)), None);
        assert_eq!(
            engine.gaps_due(start + Duration::from_secs(1)),
            Some(Gaps {
                times: 2,
                mic_glitches: 1,
                playback_glitches: 2,
                away: Duration::from_millis(12),
                ..Gaps::default()
            }),
            "held ones follow a second after the last line, without waiting for another gap"
        );
        assert_eq!(engine.gaps_due(start + Duration::from_secs(5)), None);
        Ok(())
    }

    #[test]
    fn buffer_glitches_do_not_end_audio_or_crowd_out_device_failures() {
        let errors = ArrayQueue::new(4);
        for _ in 0..100 {
            report_stream_error(cpal::ErrorKind::Xrun.into(), &errors);
        }
        assert!(
            errors.is_empty(),
            "Buffer glitches must not fail the next audio tick"
        );

        for kind in [
            cpal::ErrorKind::DeviceNotAvailable,
            cpal::ErrorKind::StreamInvalidated,
            cpal::ErrorKind::PermissionDenied,
            cpal::ErrorKind::BackendError,
        ] {
            let error = cpal::Error::new(kind);
            report_stream_error(error.clone(), &errors);
            report_stream_error(cpal::ErrorKind::Xrun.into(), &errors);
            assert_eq!(errors.pop(), Some(error.to_string()));
            assert!(errors.is_empty());
        }
    }

    #[test]
    fn playback_volume_scales_channels_and_zero_volume_drains_to_silence() {
        let volume = PlaybackVolume::default();
        assert_eq!(volume.percent(), 100);
        volume.set_percent(200);
        assert_eq!(volume.percent(), 100);
        for (percent, expected) in [(100, [0.8, -0.4]), (50, [0.4, -0.2]), (0, [0.0, 0.0])] {
            volume.set_percent(percent);
            let queue = ArrayQueue::new(2);
            queue.push([0.8, -0.4]).unwrap();
            let mut output = [1.0_f32; 2];
            let mut gain = volume.gain();
            write_playback(
                &mut output,
                2,
                &queue,
                &mut Flow::new(48_000),
                &mut gain,
                volume.gain(),
                0.01,
            );
            assert_eq!(output, expected);
            assert!(queue.is_empty());
        }
        let queue = ArrayQueue::new(1);
        queue.push([0.8, -0.4]).unwrap();
        let mut mono = [0.0_f32];
        write_playback(
            &mut mono,
            1,
            &queue,
            &mut Flow::new(48_000),
            &mut 0.5,
            0.5,
            0.01,
        );
        assert!((mono[0] - 0.1).abs() < 1e-6);
    }

    #[test]
    fn a_dry_queue_dies_away_and_the_next_audio_fades_in() {
        let queue = ArrayQueue::new(2048);
        let mut flow = Flow::new(48_000);
        let mut output = [1.0_f32; 2 * 900];
        // Nothing has played yet: waiting for the first sample is not a gap.
        write_playback(&mut output, 2, &queue, &mut flow, &mut 1.0, 1.0, 0.01);
        assert_eq!(flow.gaps, 0);
        assert!(output.iter().all(|sample| *sample == 0.0));
        // A steady 0.8 for 300 frames, nothing for the next 300, then 0.8 again.
        for (part, gaps) in output.chunks_mut(2 * 300).zip([0, 1, 1]) {
            if gaps != 1 || flow.gaps == 1 {
                for _ in 0..300 {
                    queue.push([0.8, -0.8]).unwrap();
                }
            }
            write_playback(part, 2, &queue, &mut flow, &mut 1.0, 1.0, 0.01);
            assert_eq!(flow.gaps, gaps);
        }
        let left: Vec<f32> = output.iter().step_by(2).copied().collect();
        assert_eq!(left[299], 0.8);
        // No step anywhere: an abrupt cut would jump by 0.8.
        let step = left
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f32::max);
        assert!(step < 0.03, "largest step {step}");
        assert!(left[599].abs() < 1e-3);
        assert_eq!(left[899], 0.8);
        assert!(
            output
                .as_chunks::<2>()
                .0
                .iter()
                .all(|frame| frame[0] == -frame[1])
        );
    }

    #[test]
    fn live_volume_changes_ramp_without_overshoot() {
        let queue = ArrayQueue::new(241);
        for _ in 0..241 {
            queue.push([1.0, 1.0]).unwrap();
        }
        let mut output = [0.0_f32; 482];
        let mut gain = 1.0;
        write_playback(
            &mut output,
            2,
            &queue,
            &mut Flow::new(48_000),
            &mut gain,
            0.0,
            1.0 / 240.0,
        );
        assert!(output[0] > 0.99 && output[0] < 1.0);
        assert_eq!(gain, 0.0);
        assert!(
            output
                .as_chunks::<2>()
                .0
                .iter()
                .all(|frame| frame[0] == frame[1] && (0.0..=1.0).contains(&frame[0]))
        );
        assert!(output.windows(2).all(|pair| pair[1] <= pair[0]));
        assert!(queue.is_empty());
    }

    #[test]
    fn teamspeak_voice_packets_decode_through_the_playback_queue() -> Result<()> {
        use tsproto_packets::packets::{Direction, OutAudio};
        let encoder = Encoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)?;
        let mut handler = AudioHandler::new();
        for id in 0..12_u16 {
            let input: Vec<f32> = (0..FRAME)
                .map(|i| {
                    ((id as usize * FRAME + i) as f32 * 440.0 * std::f32::consts::TAU / RATE as f32)
                        .sin()
                        * 0.25
                })
                .collect();
            let mut encoded = [0; 1275];
            let len = encoder.encode_float(&input, &mut encoded)?;
            let packet = OutAudio::new(&AudioData::S2C {
                id,
                from: 42,
                codec: CodecType::OpusVoice,
                data: &encoded[..len],
            });
            handler.handle_packet(
                ClientId(42),
                InAudioBuf::try_new(Direction::S2C, packet.into_vec())?,
            )?;
        }
        let mut energy = 0.0;
        for _ in 0..16 {
            let mut output = [0.0; FRAME * 2];
            handler.fill_buffer(&mut output);
            assert!(output.iter().all(|sample| sample.is_finite()));
            energy += output.iter().map(|sample| sample * sample).sum::<f32>();
        }
        assert!(
            energy > 1.0,
            "Incoming voice packets must produce audible stereo PCM"
        );
        Ok(())
    }

    #[test]
    fn opus_roundtrip_preserves_audible_signal() -> Result<()> {
        let encoder = Encoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)?;
        let mut decoder = Decoder::new(SampleRate::Hz48000, Channels::Mono)?;
        let mut energy = 0.0;
        for block in 0..10 {
            let input: Vec<f32> = (0..FRAME)
                .map(|i| {
                    ((block * FRAME + i) as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin()
                        * 0.25
                })
                .collect();
            let mut encoded = [0; 1275];
            let len = encoder.encode_float(&input, &mut encoded)?;
            let mut output = [0.0; FRAME];
            let frames = decoder.decode_float(
                Some((&encoded[..len]).try_into()?),
                (&mut output[..]).try_into()?,
                false,
            )?;
            assert_eq!(frames, FRAME);
            energy += output.iter().map(|v| v * v).sum::<f32>();
        }
        assert!(energy / (FRAME * 10) as f32 > 0.005);
        Ok(())
    }

    #[test]
    fn converts_common_device_rates_without_drift() -> Result<()> {
        for (from, to) in [
            (44100, 48000),
            (48000, 44100),
            (16000, 48000),
            (96000, 48000),
        ] {
            let mut converter = RateConverter::new(from, to, 1, from as usize / 100)?;
            let mut written = 0;
            for _ in 0..100 {
                converter.input[0].fill(0.1);
                let (samples, count) = converter.process()?;
                assert!(samples[0][..count].iter().all(|s| s.is_finite()));
                written += count;
            }
            assert!(
                written.abs_diff(to as usize) < 500,
                "{from} -> {to}: {written}"
            );
        }
        Ok(())
    }

    /// What a look at the devices costs, which a page that lists them has every two seconds, and
    /// the hub's smaller one. Neither opens a device.
    #[test]
    #[ignore = "reads which audio devices this computer has"]
    fn looking_at_the_devices_costs_little() {
        let time = |name: &str, look: &dyn Fn()| {
            let mut took: Vec<_> = (0..40)
                .map(|_| {
                    let started = Instant::now();
                    look();
                    started.elapsed()
                })
                .collect();
            let first = took[0];
            took.sort();
            println!(
                "{name}: first {first:?}, then {:?}, at most {:?}",
                took[20], took[39]
            );
            took[20]
        };
        let listed = devices().unwrap();
        println!(
            "{} microphones, {} outputs",
            listed.inputs.len(),
            listed.outputs.len()
        );
        let page = time("the lists", &|| drop(devices()));
        let hub = time("the defaults", &|| {
            for input in [true, false] {
                stand_in(None, input);
            }
        });
        let chosen = listed.inputs.first().zip(listed.outputs.first());
        if let Some((input, output)) = chosen {
            time("a chosen pair", &|| {
                stand_in(Some(input), true);
                stand_in(Some(output), false);
            });
        }
        assert!(page < Duration::from_millis(500) && hub < Duration::from_millis(500));
    }
}
