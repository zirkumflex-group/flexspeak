//! What the microphone hears: taken in blocks at one rate, its gaps noticed.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use cpal::traits::DeviceTrait;
use cpal::{Device, FromSample, Sample, SizedSample, Stream, SupportedStreamConfig};
use crossbeam_queue::ArrayQueue;
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

use super::RATE;
use super::devices::Advice;
#[cfg(windows)]
use super::playback::Raised;
use super::playback::{Downmix, Join};
#[cfg(target_os = "ios")]
use super::watchdog::CALLBACKS;
use super::watchdog::report_stream_error;
use crate::audio_processing::{Processor, Timed, callback_time, sample_time};
use crate::profiler::{self, Category};

/// Meter reading (the square root of the microphone level) above which you count as speaking.
pub const SPEAKING_METER: f32 = 0.08;

pub(super) struct Capture {
    pub(super) samples: ArrayQueue<(u64, Timed<f32>)>,
    pub(super) generation: AtomicU64,
    pub(super) level: AtomicU32,
    /// Whether the microphone is sent. Muted, it is still captured and processed, but its
    /// level reads as silence.
    pub(super) sending: AtomicBool,
    pub(super) discontinuity: Arc<Discontinuity>,
}

/// What cut the microphone audio, or the played audio echo cancellation compares it with. The
/// device callbacks set it and the worker takes it.
#[derive(Default)]
pub(super) struct Discontinuity(AtomicU8);

impl Discontinuity {
    /// The microphone queue was full: the worker hadn't taken its audio for a quarter second,
    /// which is too old to send by now. What is queued is dropped and the utterance ends.
    pub(super) const PILED_UP: u8 = 1;
    /// The system lost microphone audio before it reached the app (a capture xrun), usually
    /// 10 ms. The utterance goes on across it, joined smoothly ([`Join`]).
    pub(super) const MIC_GLITCH: u8 = 2;
    /// Playback ran dry or late in the system (a playback xrun), which puts echo cancellation
    /// out of step with the microphone.
    pub(super) const PLAYBACK_GLITCH: u8 = 4;
    /// The queue of played audio for echo cancellation was full: the worker hadn't taken it.
    pub(super) const ECHO_PILED_UP: u8 = 8;

    pub(super) fn set(&self, cause: u8) {
        self.0.fetch_or(cause, Ordering::Release);
    }

    pub(super) fn take(&self) -> u8 {
        self.0.swap(0, Ordering::AcqRel)
    }
}

/// The gaps in the microphone audio since the last log line about them, by cause, so the line
/// tells the app falling behind from the system dropping audio.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Gaps {
    pub(super) times: u32,
    pub(super) piled_up: u32,
    pub(super) mic_glitches: u32,
    pub(super) playback_glitches: u32,
    pub(super) echo_piled_up: u32,
    /// The longest the worker had been away when it found one. A quarter second or more means
    /// it was held up; the usual 10 ms means the system dropped audio, or handed over a burst.
    pub(super) away: Duration,
}

impl Gaps {
    pub(super) fn count(&mut self, causes: u8, away: Duration) {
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
    pub(super) fn clear(&self, enabled: bool) {
        let previous = self.generation.load(Ordering::Acquire);
        self.generation.store(
            (previous.wrapping_add(2) & !1) | u64::from(enabled),
            Ordering::Release,
        );
        while self.samples.pop().is_some() {}
        self.level.store(0.0_f32.to_bits(), Ordering::Relaxed);
    }

    pub(super) fn pop(&self) -> Option<Timed<f32>> {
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
pub(super) struct ResampleClock {
    input: usize,
    output: usize,
}

impl ResampleClock {
    pub(super) fn advance(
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

pub(super) struct Reference {
    pub(super) samples: Arc<ArrayQueue<Timed<[f32; 2]>>>,
    pub(super) converter: RateConverter,
    clock: ResampleClock,
    device_rate: u32,
}

impl Reference {
    pub(super) fn new(rate: u32) -> Result<Self> {
        Ok(Self {
            samples: Arc::new(ArrayQueue::new(rate as usize / 4)),
            converter: RateConverter::new(rate, RATE as u32, 2, rate as usize / 100)?,
            clock: ResampleClock::default(),
            device_rate: rate,
        })
    }

    pub(super) fn reset(&mut self) {
        while self.samples.pop().is_some() {}
        self.converter.reset();
        self.clock = ResampleClock::default();
    }

    pub(super) fn process(&mut self, processor: &mut Processor) -> Result<()> {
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

    pub(super) fn output_delay(&self) -> usize {
        self.resampler
            .as_ref()
            .map_or(0, |resampler| resampler.output_delay())
    }

    pub(super) fn buffer_bytes(&self) -> usize {
        self.input
            .iter()
            .chain(&self.output)
            .map(|buffer| buffer.capacity() * std::mem::size_of::<f32>())
            .sum()
    }
}

pub(super) fn make_input<T>(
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
