//! The computer's own sound, without this app's voices.

use std::borrow::Cow;
use std::f32::consts::FRAC_1_SQRT_2;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use crossbeam_queue::ArrayQueue;
use libwebrtc::audio_frame::AudioFrame;

use super::super::super::pace::Looks;
use super::super::super::publish_media::*;
use crate::audio::{self, RateConverter};

/// Where shared system audio comes from; held for as long as it records.
#[expect(dead_code, reason = "only held, so that it keeps recording")]
pub(super) enum Recording {
    /// Everything played on one output.
    Output(cpal::Stream),
    /// Everything every other app plays, or one app alone (see `process_audio`).
    #[cfg(target_os = "windows")]
    Apps(super::super::super::process_audio::Capture),
}

/// The samples of one block for viewers: 10 ms in stereo, the only size WebRTC takes without
/// a queue of its own, which fell behind the sound card or ran dry.
pub(super) const BLOCK: usize = 480 * 2;

pub(super) fn block(samples: Vec<i16>) -> AudioFrame<'static> {
    AudioFrame {
        data: Cow::Owned(samples),
        sample_rate: 48000,
        num_channels: 2,
        samples_per_channel: (BLOCK / 2) as u32,
    }
}

pub(super) struct SystemAudio {
    /// `None` only in tests, which fill the queue themselves.
    _recording: Option<Recording>,
    /// The id of the one output it records, or `None` while it records apps wherever they play.
    output: Option<String>,
    queue: Arc<ArrayQueue<[f32; 2]>>,
    errors: Arc<ArrayQueue<String>>,
    converter: RateConverter,
    /// Converted sound that isn't a whole block yet, and the peak so far.
    ready: Vec<i16>,
    peak: f32,
    /// Sound was passed over while nobody watched, so the converter's history is stale.
    skipped: bool,
}

impl SystemAudio {
    pub(super) fn new(
        recording: Option<Recording>,
        output: Option<String>,
        queue: Arc<ArrayQueue<[f32; 2]>>,
        errors: Arc<ArrayQueue<String>>,
        rate: u32,
    ) -> Result<Self> {
        Ok(Self {
            _recording: recording,
            output,
            queue,
            errors,
            converter: RateConverter::new(rate, 48000, 2, rate as usize / 100)?,
            ready: Vec::with_capacity(BLOCK * 2),
            peak: 0.0,
            skipped: false,
        })
    }
    /// Records `selected`. When that is the output this app plays to (`voice_output`), the
    /// app's own voices and sounds are left out where the system allows: on Windows by
    /// recording every other app instead, on macOS by the patched tap in our cpal fork.
    fn open(
        selected: &audio::DeviceChoice,
        voice_output: Option<&audio::DeviceChoice>,
        active: Arc<AtomicBool>,
    ) -> Result<Self> {
        #[cfg(target_os = "windows")]
        if voice_output.is_none_or(|voice| voice.id == selected.id) {
            use super::super::super::process_audio;
            let queue = Arc::new(ArrayQueue::new(process_audio::RATE as usize / 4));
            let errors = Arc::new(ArrayQueue::new(4));
            let heard = process_audio::Heard::Others;
            match process_audio::Capture::open(heard, queue.clone(), errors.clone(), active.clone())
            {
                Ok(capture) => {
                    let recording = Some(Recording::Apps(capture));
                    return Self::new(recording, None, queue, errors, process_audio::RATE);
                }
                Err(error) => tracing::warn!(
                    "System audio without this app's sound is unavailable, sharing the whole output: {error:#}"
                ),
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = voice_output;
        let device = audio::find_device(selected, false)?;
        // CPAL treats a duplex Mac endpoint as microphone input, never as loopback.
        #[cfg(target_os = "macos")]
        ensure!(
            !device.supports_input(),
            Plain(
                "macOS can't record an output that has a microphone, too. Take the sound from another one, such as the Mac's speakers."
            )
        );
        let config = device.default_output_config()?;
        ensure!(
            config.channels() > 0 && config.sample_rate() >= 8000,
            "Unsupported system-audio format"
        );
        let queue = Arc::new(ArrayQueue::new(config.sample_rate() as usize / 4));
        let errors = Arc::new(ArrayQueue::new(4));
        macro_rules! stream {
            ($t:ty) => {
                loopback::<$t>(&device, &config, queue.clone(), errors.clone(), active)
            };
        }
        let stream = match config.sample_format() {
            SampleFormat::F32 => stream!(f32),
            SampleFormat::I16 => stream!(i16),
            SampleFormat::I32 => stream!(i32),
            SampleFormat::U16 => stream!(u16),
            SampleFormat::F64 => stream!(f64),
            other => bail!("Unsupported system-audio format: {other}"),
        };
        #[cfg(target_os = "macos")]
        let stream = stream.context(Plain(
            "Check that macOS lets Flexspeak record your Mac's sound, or take it from another output.",
        ));
        let stream = stream.context("Cannot record system audio")?;
        stream.play()?;
        Self::new(
            Some(Recording::Output(stream)),
            Some(selected.id.clone()),
            queue,
            errors,
            config.sample_rate(),
        )
    }
    /// Records the app a window belongs to, on whichever output it plays. Where that can't be
    /// had the share stays silent: everything else playing is not what the sharer chose.
    #[cfg(target_os = "windows")]
    fn open_app(window: u64, active: Arc<AtomicBool>) -> Result<Self> {
        use super::super::super::process_audio::{Capture, Heard, RATE, app_of};
        let queue = Arc::new(ArrayQueue::new(RATE as usize / 4));
        let errors = Arc::new(ArrayQueue::new(4));
        let capture = app_of(window)
            .and_then(|app| Capture::open(Heard::App(app), queue.clone(), errors.clone(), active))
            .context(Plain("Windows can't record this app's sound by itself."))?;
        Self::new(Some(Recording::Apps(capture)), None, queue, errors, RATE)
    }
    /// The next 10 ms and its peak. With nobody to hear it (`wanted` false) the sound is
    /// only measured for the meter, not converted: there is no frame.
    pub(super) fn next(
        &mut self,
        wanted: bool,
    ) -> Result<Option<(Option<AudioFrame<'static>>, f32)>> {
        if let Some(error) = self.errors.pop() {
            bail!(error);
        }
        loop {
            if wanted && self.ready.len() >= BLOCK {
                let samples = self.ready.drain(..BLOCK).collect();
                let peak = std::mem::take(&mut self.peak);
                return Ok(Some((Some(block(samples)), peak)));
            }
            if self.queue.len() < self.converter.input[0].len() {
                return Ok(None);
            }
            // The first viewer's sound starts clean, not blended with what was passed over.
            if wanted && std::mem::take(&mut self.skipped) {
                self.converter.reset();
            }
            for i in 0..self.converter.input[0].len() {
                let frame = self.queue.pop().unwrap_or([0.0; 2]);
                for (c, sample) in frame.into_iter().enumerate() {
                    self.converter.input[c][i] = sample;
                    self.peak = self.peak.max(sample.abs());
                }
            }
            if !wanted {
                self.skipped = true;
                self.ready.clear();
                return Ok(Some((None, std::mem::take(&mut self.peak))));
            }
            let (samples, count) = self.converter.process()?;
            for i in 0..count {
                for channel in samples.iter().take(2) {
                    self.ready
                        .push((channel[i].clamp(-1.0, 1.0) * 32767.0) as i16);
                }
            }
        }
    }
}

/// Where a share's system audio can come from. Tests stand in for it.
pub(super) trait Outputs {
    /// The chosen output while it is plugged in, else the one Windows or macOS plays to
    /// instead, where the other apps' sound has gone as well.
    fn stand_in(&self, chosen: &audio::DeviceChoice) -> audio::DeviceChoice;
    fn open(
        &self,
        device: &audio::DeviceChoice,
        voice_output: Option<&audio::DeviceChoice>,
    ) -> Result<SystemAudio>;
}

/// This computer's outputs, or the sound of one window's app.
pub(super) struct Speakers {
    /// False discards every sample.
    pub(super) active: Arc<AtomicBool>,
    /// The shared window, where its app can be recorded alone.
    #[cfg(target_os = "windows")]
    pub(super) window: Option<u64>,
}

impl Outputs for Speakers {
    fn stand_in(&self, chosen: &audio::DeviceChoice) -> audio::DeviceChoice {
        audio::stand_in(Some(chosen), false).unwrap_or_else(|| chosen.clone())
    }
    fn open(
        &self,
        device: &audio::DeviceChoice,
        voice_output: Option<&audio::DeviceChoice>,
    ) -> Result<SystemAudio> {
        #[cfg(target_os = "windows")]
        if let Some(window) = self.window {
            return SystemAudio::open_app(window, self.active.clone());
        }
        SystemAudio::open(device, voice_output, self.active.clone())
    }
}

/// How often a share that records a stand-in looks whether the chosen output is back.
const LOOK_BACK: Duration = Duration::from_secs(30);

/// How long a recording runs before losing it counts as a new loss. One that opens and fails
/// at once is a device that doesn't work, and is tried less and less often.
const STEADY: Duration = Duration::from_secs(10);

/// So many recordings in a row that opened and failed at once, and the sharer hears that
/// there is no sound. A single one may be the computer moving everything to another output.
const FAILURES: u32 = 2;

/// The system audio a share was asked for, recorded for as long as an output allows. Losing
/// it never ends the share: the picture carries on, the sharer is told once, and the sound
/// comes back with the next output that works.
pub(super) struct Sound<O> {
    outputs: O,
    wanted: Option<audio::DeviceChoice>,
    /// Where this app plays its voices now, which must not end up in the share.
    voice_output: Option<audio::DeviceChoice>,
    pub(super) capture: Option<SystemAudio>,
    looks: Looks,
    /// What the sharer was told last: that the sound goes out, or that it doesn't.
    told: bool,
    /// How many recordings in a row failed right after they opened.
    failures: u32,
    /// When it last made sure that it still records the right output.
    checked: Instant,
    /// When the running recording started.
    opened: Instant,
}

impl<O: Outputs> Sound<O> {
    pub(super) fn new(outputs: O, voice_output: Option<audio::DeviceChoice>) -> Self {
        Self {
            outputs,
            wanted: None,
            voice_output,
            capture: None,
            looks: Looks::default(),
            told: false,
            failures: 0,
            checked: Instant::now(),
            opened: Instant::now(),
        }
    }
    fn open(&mut self, now: Instant) -> Result<()> {
        // The old recording goes first, so the same device can open again.
        self.capture = None;
        self.checked = now;
        let Some(wanted) = &self.wanted else {
            return Ok(());
        };
        let device = self.outputs.stand_in(wanted);
        let opened = self.outputs.open(&device, self.voice_output.as_ref())?;
        if device.id != wanted.id {
            tracing::info!(target: "flexspeak::stream", "system audio comes from a stand-in output");
        }
        self.capture = Some(opened);
        self.opened = now;
        self.looks.found();
        Ok(())
    }
    /// Turns system audio on, off or to another output, as the sharer asked.
    pub(super) fn set(
        &mut self,
        wanted: Option<audio::DeviceChoice>,
        now: Instant,
        said: &mut Vec<Output>,
    ) {
        self.wanted = wanted;
        self.looks = Looks::default();
        self.failures = 0;
        let opened = self.open(now);
        self.told = self.capture.is_some();
        if self.wanted.is_none() {
            return;
        }
        said.push(Output::Sound(self.told));
        if let Err(error) = opened {
            self.looks.again(now);
            said.push(Output::Warning(
                error.context("System audio could not be turned on"),
            ));
        }
    }
    /// Takes over what the share is asked for now, and answers if that is sound. `pressed`:
    /// nothing else changed, so with no sound the sharer pressed the button to try again. A
    /// slider's many changes don't open the output each time. Whether it started over.
    pub(super) fn configure(
        &mut self,
        wanted: Option<audio::DeviceChoice>,
        pressed: bool,
        now: Instant,
        said: &mut Vec<Output>,
    ) -> bool {
        let again = wanted.is_some() && pressed && !self.told;
        if wanted != self.wanted || again {
            self.set(wanted, now, said);
            return true;
        }
        if self.wanted.is_some() {
            said.push(Output::Sound(self.told));
        }
        false
    }
    /// The recording stopped. Windows needs a moment to move what plays to another output,
    /// and only if that doesn't bring the sound back is there something to tell.
    pub(super) fn lose(&mut self, error: anyhow::Error, now: Instant, said: &mut Vec<Output>) {
        tracing::warn!(target: "flexspeak::stream", %error, "system audio stopped; the share carries on");
        self.capture = None;
        if now.saturating_duration_since(self.opened) >= STEADY {
            self.failures = 0;
            self.looks = Looks::default();
            self.looks.soon(now);
            return;
        }
        self.failures += 1;
        self.looks.again(now);
        if self.failures >= FAILURES {
            self.tell_lost(error, said);
        }
    }
    /// This app plays its voices somewhere else now. A recording of that very output would
    /// carry them to every viewer, and one of a stand-in may have had its day.
    pub(super) fn voice_moved(&mut self, voice_output: Option<audio::DeviceChoice>, now: Instant) {
        self.voice_output = voice_output;
        let voice = self.voice_output.as_ref().map(|device| device.id.as_str());
        let Some(wanted) = &self.wanted else {
            return;
        };
        match &self.capture {
            Some(capture) => {
                if let Some(output) = capture.output.as_deref()
                    && (output != wanted.id || Some(output) == voice)
                {
                    self.capture = None;
                    self.looks.now(now);
                }
            }
            None => {
                self.looks = Looks::default();
                self.looks.soon(now);
            }
        }
    }
    /// Looks for an output again when it is time to.
    pub(super) fn look(&mut self, now: Instant, said: &mut Vec<Output>) {
        if self.capture.is_some() && now.saturating_duration_since(self.opened) >= STEADY {
            self.failures = 0;
            self.tell_back(said);
        }
        let Some(wanted) = &self.wanted else {
            return;
        };
        if let Some(capture) = &self.capture {
            if capture
                .output
                .as_deref()
                .is_some_and(|output| output != wanted.id)
                && now.saturating_duration_since(self.checked) >= LOOK_BACK
            {
                self.checked = now;
                if Some(self.outputs.stand_in(wanted).id) != capture.output {
                    self.capture = None;
                    self.looks.now(now);
                }
            }
            return;
        }
        if !self.looks.due(now) {
            return;
        }
        match self.open(now) {
            // One that opens doesn't work yet: that shows once it delivers sound, or lasts.
            Ok(()) => {
                tracing::info!(target: "flexspeak::stream", "system audio is recorded again");
            }
            Err(error) => {
                self.looks.again(now);
                self.tell_lost(error, said);
            }
        }
    }
    /// The recording delivered sound.
    pub(super) fn heard(&mut self, said: &mut Vec<Output>) {
        // After several that failed at once, a little sound proves nothing.
        if self.failures < FAILURES {
            self.tell_back(said);
        }
    }
    /// Tells the sharer that the sound goes out again, unless they never missed it.
    fn tell_back(&mut self, said: &mut Vec<Output>) {
        if !std::mem::replace(&mut self.told, true) {
            said.push(Output::Sound(true));
        }
    }
    /// Tells the sharer that the sound stopped, unless they know.
    fn tell_lost(&mut self, error: anyhow::Error, said: &mut Vec<Output>) {
        if std::mem::take(&mut self.told) {
            said.push(Output::Sound(false));
            said.push(Output::Warning(error.context("System audio stopped")));
        } else {
            tracing::debug!(target: "flexspeak::stream", "system audio is still unavailable: {error:#}");
        }
    }
}

#[cfg(target_os = "macos")]
pub fn request_system_audio_access(device: audio::DeviceChoice) -> Result<()> {
    // Starting tap I/O triggers macOS consent. A false flag discards every callback sample.
    let access = SystemAudio::open(&device, None, Arc::new(AtomicBool::new(false)))?;
    drop(access);
    Ok(())
}

pub(super) fn stereo_sample<T: SizedSample>(frame: &[T]) -> [f32; 2]
where
    f32: FromSample<T>,
{
    let sample = |value| {
        let value = f32::from_sample(value);
        if value.is_finite() {
            value.clamp(-1.0, 1.0)
        } else {
            0.0
        }
    };
    match frame {
        [left, right] => [sample(*left), sample(*right)],
        [one] => [sample(*one); 2],
        // CPAL gives the number of channels, not which is which, but every layout starts
        // with the front pair, and these are the common ones: left and right take turns,
        // after a centre and a subwoofer where there are six or more. The centre and the
        // back go to the front pair at the usual -3 dB; the subwoofer is left out, as
        // everywhere. Ordinary stereo sound stays as loud as it was.
        [left, right, rest @ ..] => {
            let (centre, sides) = match rest {
                [_, _] => (None, rest),
                [centre, _, sides @ ..] if matches!(sides.len(), 2 | 4) => (Some(*centre), sides),
                _ => (None, &rest[..0]),
            };
            let mut front = [sample(*left), sample(*right)];
            for (channel, value) in sides.iter().enumerate() {
                front[channel % 2] += FRAC_1_SQRT_2 * sample(*value);
            }
            front.map(|front| {
                (front + centre.map_or(0.0, |c| FRAC_1_SQRT_2 * sample(c))).clamp(-1.0, 1.0)
            })
        }
        [] => [0.0; 2],
    }
}

fn loopback<T: SizedSample>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    queue: Arc<ArrayQueue<[f32; 2]>>,
    errors: Arc<ArrayQueue<String>>,
    active: Arc<AtomicBool>,
) -> Result<cpal::Stream>
where
    f32: FromSample<T>,
{
    let channels = config.channels() as usize;
    Ok(device.build_input_stream(
        config.config(),
        move |data: &[T], _| {
            if !active.load(Ordering::Acquire) {
                return;
            }
            for frame in data.chunks_exact(channels) {
                // Prefer recent sound to a growing backlog when encoding stalls.
                let _ = queue.force_push(stereo_sample(frame));
            }
        },
        move |error| audio::report_stream_error(error, &errors),
        Some(Duration::from_secs(5)),
    )?)
}
