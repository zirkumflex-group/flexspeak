//! What the speakers play: everybody's voices mixed, limited and spread over the channels.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use cpal::traits::DeviceTrait;
use cpal::{Device, FromSample, Sample, SizedSample, Stream, SupportedStreamConfig};
use crossbeam_queue::ArrayQueue;

use super::PlaybackVolume;
use super::capture::Discontinuity;
#[cfg(target_os = "ios")]
use super::watchdog::CALLBACKS;
use super::watchdog::report_stream_error;
use crate::audio_processing::{Timed, callback_time, sample_time};
use crate::profiler::{self, Category};

/// Where [`soft_limit`] starts easing peaks down.
pub(super) const KNEE: f32 = 0.8;

/// Eases peaks into the -1..1 range instead of chopping them off, so several servers talking
/// at once stay clean. Anything below the knee is left untouched.
pub(super) fn soft_limit(sample: f32) -> f32 {
    let level = sample.abs();
    if level <= KNEE || !level.is_finite() {
        return sample;
    }
    let room = 1.0 - KNEE;
    sample.signum() * (KNEE + room * ((level - KNEE) / room).tanh())
}

/// How many frames the worker keeps queued for the device. About 20 ms is enough on desktop;
/// iOS asks for larger chunks and can delay the worker, so it gets three times that.
pub(super) fn playback_target(rate: u32, ios: bool) -> usize {
    rate as usize * if ios { 3 } else { 1 } / 50
}

/// Folds the microphone's channels into one. An audio interface offers its two inputs as left
/// and right, and with a microphone on one of them the average would halve the voice and add
/// the other input's noise. So a channel that stays far below the loudest is left out.
///
/// It runs in the device's callback: nothing here allocates once it is made.
pub(super) struct Downmix {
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

    pub(super) fn new(channels: usize, rate: u32) -> Self {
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

    pub(super) fn mix(&mut self, frame: impl Iterator<Item = f32>) -> f32 {
        let mut mono = 0.0;
        for (channel, sample) in self.channels.iter_mut().zip(frame) {
            mono += sample * channel.share;
            channel.energy += sample * sample;
            channel.share += (channel.target - channel.share).clamp(-self.step, self.step);
        }
        mono
    }

    /// Looks at the channels again after a callback of `frames`.
    pub(super) fn weigh(&mut self, frames: usize) {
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
pub(super) struct Join {
    last: f32,
    offset: f32,
    decay: f32,
}

impl Join {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            last: 0.0,
            offset: 0.0,
            // Down 60 dB over those samples.
            decay: 0.001_f32.powf(1.0 / (rate as f32 * 0.005)),
        }
    }

    /// The next sample; `cut` when the system lost some before it.
    pub(super) fn next(&mut self, sample: f32, cut: bool) -> f32 {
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
pub(super) struct Raised(bool);

#[cfg(windows)]
impl Raised {
    pub(super) fn once(&mut self) {
        if !std::mem::replace(&mut self.0, true) {
            crate::hub::prioritize_audio_thread();
        }
    }
}

/// How often playback ran out of audio since the app started. Each time is a short dropout:
/// the worker filling the queue fell behind the device.
static PLAYBACK_GAPS: AtomicU64 = AtomicU64::new(0);

/// How long the output device lately took from asking for sound to playing it, as far as the
/// system knows, in microseconds. A headset's own radio isn't in it.
pub(super) static DEVICE_DELAY: AtomicU32 = AtomicU32::new(0);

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
pub(super) struct Flow {
    last: [f32; 2],
    tail: [f32; 2],
    fade: f32,
    fade_step: f32,
    pub(super) decay: f32,
    dry: bool,
    /// Set by the first sample, so the wait for the worker to start is not counted.
    primed: bool,
    pub(super) gaps: u32,
}

impl Flow {
    /// Both the fade in and the dying away take about this long.
    const SECONDS: f32 = 0.004;

    pub(super) fn new(rate: u32) -> Self {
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
pub(super) fn make_output<T>(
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

pub(super) fn record_playback<T: SizedSample>(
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

pub(super) fn write_playback<T: SizedSample + FromSample<f32>>(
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
