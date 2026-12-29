//! The sound devices as the hub sees them: opened off its own thread, watched, and replaced.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};

use super::core::Core;
use super::{AudioHub, Devices, Ends, SessionId, Shared, prioritize_audio_thread};
use crate::audio::{AudioEngine, DeviceChoice, PlaybackVolume};
use crate::streaming::Surfaces;

/// Something wrong with the devices. Nobody disconnects over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    pub problem: Problem,
    /// What is wrong, as one sentence without its period.
    pub what: String,
    /// What to do about it, if anything, and what it means for you until then.
    pub so: String,
    /// What the system said about it, for the log.
    pub cause: Option<String>,
}

impl Trouble {
    /// What a notice says about it.
    pub fn text(&self) -> String {
        format!("{}. {}", self.what, self.so)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// There is nothing to play through, so no voice goes either way.
    NoOutput,
    /// There is no microphone. You hear everyone all the same.
    NoMicrophone,
    /// The chosen output is gone, perhaps with its microphone, and another one stands in.
    OutputAway,
    /// The chosen microphone is gone and another one stands in.
    MicrophoneAway,
}

/// What the first connection opens the devices with. Later connections share them; a change in
/// Settings reaches the open devices through [`AudioHub::retune`].
#[derive(Clone)]
pub struct Open {
    /// The device chosen for each end, or `None` for the system's default.
    pub input: Option<DeviceChoice>,
    pub output: Option<DeviceChoice>,
    pub volume: Arc<PlaybackVolume>,
    pub processing: crate::audio_processing::Settings,
    pub transmission: crate::transmission::Settings,
    pub ptt: Arc<AtomicBool>,
    /// The whisper going on. It opens the microphone like push-to-talk.
    pub whisper: Arc<crate::whisper::Shared>,
    pub surfaces: Arc<Surfaces>,
    /// The microphone test: you hear yourself, and nobody else does.
    pub loopback: bool,
}

/// The devices and voice settings chosen in Settings, for devices that are already open.
#[derive(Debug, Clone, PartialEq)]
pub struct Retune {
    pub input: Option<DeviceChoice>,
    pub output: Option<DeviceChoice>,
    pub processing: crate::audio_processing::Settings,
    pub transmission: crate::transmission::Settings,
}

pub(super) struct Device {
    pub(super) shared: Arc<Shared>,
    pub(super) stop: std::sync::mpsc::Sender<()>,
    pub(super) thread: JoinHandle<()>,
    pub(super) description: String,
    pub(super) users: usize,
}

impl Device {
    pub(super) fn open(hub: Arc<AudioHub>, open: Open) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let opener = Opener::new(Computer)?;
        let (stop, stopped) = std::sync::mpsc::channel();
        let (ready, opened) = std::sync::mpsc::channel();
        let thread_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("audio-hub".into())
            .spawn(move || {
                prioritize_audio_thread();
                // Without a working device the connection goes ahead, and the hub keeps trying.
                let mut core = Core::closed(thread_shared, hub, &open, opener);
                core.guarded(Instant::now(), |core, _| core.open_first());
                let description = core.engine.as_ref().map_or_else(
                    || "No audio device".to_owned(),
                    |engine| engine.description.clone(),
                );
                let _ = ready.send(description);
                core.run(&stopped);
            })?;
        let description = opened
            .recv()
            .context("The audio worker stopped while opening devices")?;
        Ok(Self {
            shared,
            stop,
            thread,
            description,
            users: 0,
        })
    }
}

/// The devices an engine runs on.
#[derive(Debug, Clone)]
pub(super) struct Running {
    /// `None` without a microphone, or after it stopped.
    pub(super) input: Option<DeviceChoice>,
    pub(super) output: DeviceChoice,
}

impl Running {
    pub(super) fn is(&self, input: Option<&DeviceChoice>, output: &DeviceChoice) -> bool {
        let own = self.input.as_ref().map(|device| &device.id);
        own == input.map(|device| &device.id) && self.output.id == output.id
    }
}

/// Where devices come from: the computer, or what a test has plugged in.
pub(super) trait System: Send {
    /// The device a choice means now, as [`crate::audio::stand_in`] has it.
    fn find(&mut self, chosen: Option<&DeviceChoice>, input: bool) -> Option<DeviceChoice>;
    fn open(
        &mut self,
        input: Option<&DeviceChoice>,
        output: &DeviceChoice,
        open: &Open,
    ) -> Result<AudioEngine>;
}

struct Computer;

impl System for Computer {
    fn find(&mut self, chosen: Option<&DeviceChoice>, input: bool) -> Option<DeviceChoice> {
        crate::audio::stand_in(chosen, input)
    }

    fn open(
        &mut self,
        input: Option<&DeviceChoice>,
        output: &DeviceChoice,
        open: &Open,
    ) -> Result<AudioEngine> {
        let volume = open.volume.clone();
        AudioEngine::open(input, output, volume, open.processing, open.transmission)
    }
}

/// A look at the devices: what is chosen, and what runs, which is left alone if it is still the
/// right thing. Without the latter they are opened whatever they are.
pub(super) struct Ask {
    pub(super) open: Open,
    pub(super) running: Option<Running>,
}

impl Ask {
    fn answer(&self, system: &mut dyn System) -> Answer {
        let mut answer = Answer {
            input: system.find(self.open.input.as_ref(), true),
            output: system.find(self.open.output.as_ref(), false),
            ..Answer::default()
        };
        let Some(output) = answer.output.clone() else {
            return answer;
        };
        let input = answer.input.clone();
        let runs = self.running.as_ref();
        if runs.is_some_and(|runs| runs.is(input.as_ref(), &output)) {
            return answer;
        }
        let mut open = |input: Option<DeviceChoice>| {
            let engine = system.open(input.as_ref(), &output, &self.open)?;
            let output = output.clone();
            anyhow::Ok((Box::new(engine), Running { input, output }))
        };
        let mut opened = open(input.clone());
        if let Err(error) = opened {
            answer.refused = Some(error);
            // It may be the microphone that won't open. What is played needs none, and goes on
            // as it is where it is already played there.
            if input.is_none() || runs.is_some_and(|runs| runs.output.id == output.id) {
                return answer;
            }
            opened = open(None);
        }
        match opened {
            Ok(opened) => answer.opened = Some(opened),
            Err(error) => answer.refused = Some(error),
        }
        answer
    }
}

/// What came of it.
#[derive(Default)]
pub(super) struct Answer {
    /// The device there is for each end.
    pub(super) input: Option<DeviceChoice>,
    pub(super) output: Option<DeviceChoice>,
    /// Opened, as what runs isn't the right thing, or nothing does.
    pub(super) opened: Option<(Box<AudioEngine>, Running)>,
    /// Why one of them wouldn't open.
    pub(super) refused: Option<anyhow::Error>,
}

enum Work {
    Look(Box<Ask>),
    /// Devices that aren't needed any more.
    Close(Box<AudioEngine>),
}

/// Finds, opens and closes devices on a thread of its own. That can take a while, seconds for the
/// microphone of a Bluetooth headset, and the hub's own thread has the next sound to play within
/// milliseconds.
pub(super) struct Opener {
    /// `None` once it is to stop.
    work: Option<std::sync::mpsc::Sender<Work>>,
    pub(super) done: std::sync::mpsc::Receiver<Answer>,
}

impl Opener {
    pub(super) fn new(mut system: impl System + 'static) -> Result<Self> {
        let (work, todo) = std::sync::mpsc::channel();
        let (answers, done) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("audio-devices".into())
            .spawn(move || {
                while let Ok(work) = todo.recv() {
                    // A driver that panics costs this attempt, not the thread.
                    let ask = match work {
                        Work::Look(ask) => ask,
                        Work::Close(engine) => {
                            let _ = std::panic::catch_unwind(AssertUnwindSafe(|| drop(engine)));
                            continue;
                        }
                    };
                    let answer = AssertUnwindSafe(|| ask.answer(&mut system));
                    let answer = std::panic::catch_unwind(answer).unwrap_or_else(|_| Answer {
                        refused: Some(anyhow!("Opening the audio devices panicked")),
                        ..Answer::default()
                    });
                    if answers.send(answer).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self {
            work: Some(work),
            done,
        })
    }

    pub(super) fn look(&self, ask: Ask) {
        self.order(Work::Look(Box::new(ask)));
    }

    pub(super) fn close(&self, engine: Box<AudioEngine>) {
        self.order(Work::Close(engine));
    }

    fn order(&self, work: Work) {
        if let Some(todo) = &self.work {
            let _ = todo.send(work);
        }
    }
}

impl Drop for Opener {
    /// Waits for what is under way and closes it, so the devices the next connection opens
    /// don't race these.
    fn drop(&mut self) {
        self.work = None;
        while self.done.recv().is_ok() {}
    }
}

/// The devices in words: which ends there are, and what is wrong with them. `input` and `output`
/// are the devices there are, `running` what is in use of them, and `refused` says why one isn't.
pub(super) fn describe(
    open: &Open,
    input: Option<&DeviceChoice>,
    output: Option<&DeviceChoice>,
    running: Option<&Running>,
    refused: Option<&anyhow::Error>,
) -> Devices {
    let advice = refused.and_then(crate::audio::advice);
    let (advised, remedy) = advice.map_or(("", ""), |advice| {
        advice.split_once(". ").unwrap_or((advice, ""))
    });
    let unusable = |device: &DeviceChoice| {
        if advised.is_empty() {
            format!("“{}” can't be used right now", device.name)
        } else {
            advised.to_owned()
        }
    };
    let trouble = |problem, what, so: &str| {
        Some(Trouble {
            problem,
            what,
            so: format!("{remedy} {so}").trim_start().to_owned(),
            cause: refused.map(|error| format!("{error:#}")),
        })
    };
    let Some(running) = running else {
        let missing = output.map_or_else(
            || "No headphones or speakers are connected".to_owned(),
            unusable,
        );
        let so = if open.loopback {
            "The microphone test needs something to play your voice through."
        } else {
            "You can read and watch, but you hear nobody and nobody hears you."
        };
        return Devices {
            ends: Ends {
                microphone: input.is_some(),
                output: false,
            },
            trouble: trouble(Problem::NoOutput, missing, so),
        };
    };
    // The chosen device and the one in its place, by name.
    let away = |chosen: &Option<DeviceChoice>, used: &DeviceChoice| {
        let away = chosen.as_ref().filter(|chosen| chosen.id != used.id);
        away.map(|chosen| (chosen.name.clone(), used.name.clone()))
    };
    let output_away = away(&open.output, &running.output);
    let whom = if open.loopback {
        "yourself"
    } else {
        "everyone"
    };
    let Some(used) = &running.input else {
        let missing = match input {
            None => "No microphone is connected".to_owned(),
            Some(_) if refused.is_some_and(crate::audio::denied) => {
                let system = if cfg!(windows) {
                    "Windows"
                } else {
                    "The system"
                };
                format!("{system} doesn't let Flexspeak use a microphone")
            }
            Some(device) => unusable(device),
        };
        let so = match &output_away {
            _ if open.loopback => "The microphone test needs one.".to_owned(),
            None => "You hear everyone, but nobody hears you.".to_owned(),
            Some((chosen, used)) => format!(
                "You hear everyone through “{used}” until “{chosen}” is back, but nobody hears \
                 you."
            ),
        };
        return Devices {
            ends: Ends {
                microphone: false,
                output: true,
            },
            trouble: trouble(Problem::NoMicrophone, missing, &so),
        };
    };
    let (problem, what, so) = match (output_away, away(&open.input, used)) {
        (None, None) => return Devices::default(),
        (Some((chosen, used)), None) => (
            Problem::OutputAway,
            format!("“{chosen}” isn't connected"),
            format!("You hear {whom} through “{used}” until it's back."),
        ),
        (None, Some((chosen, used))) => (
            Problem::MicrophoneAway,
            format!("“{chosen}” isn't connected"),
            format!("You talk through “{used}” until it's back."),
        ),
        (Some((output, output_used)), Some((input, input_used))) => (
            Problem::OutputAway,
            format!("“{output}” and “{input}” aren't connected"),
            format!("Flexspeak uses “{output_used}” and “{input_used}” until they're back."),
        ),
    };
    Devices {
        ends: Ends::default(),
        trouble: trouble(problem, what, &so),
    }
}

/// Whether a session is the one the window is showing, for code that isn't audio.
#[derive(Clone)]
pub struct Foreground {
    hub: Arc<AudioHub>,
    id: SessionId,
}

impl Foreground {
    pub fn new(hub: Arc<AudioHub>, id: SessionId) -> Self {
        Self { hub, id }
    }

    pub fn is_active(&self) -> bool {
        self.hub.is_active(self.id)
    }
}
