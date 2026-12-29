#[path = "tests/devices.rs"]
mod devices;
#[path = "tests/hearing.rs"]
mod hearing;
#[path = "tests/speaking.rs"]
mod speaking;
#[path = "tests/whispers.rs"]
mod whispers;

use super::*;
use crate::audio::{FRAME, RATE};
use anyhow::Context;
use audiopus::{Application, Channels, SampleRate, coder::Encoder};
use std::time::Instant;
use tsproto_packets::packets::{Direction, OutAudio};

use super::core::Core;
use super::devices::{Opener, System};
use super::lines::{Phrase, Talker};
use crate::audio::{AudioEngine, PlaybackVolume};
use crate::streaming::Surfaces;
use crate::whisper::Going;

struct Rig {
    core: Core,
    shared: Arc<Shared>,
    hub: Arc<AudioHub>,
}

/// What is plugged into the computer. The first of each list is the system's default.
#[derive(Default)]
struct Plugged {
    inputs: Vec<&'static str>,
    outputs: Vec<&'static str>,
    /// Listed, but they won't open, for this reason.
    refused: Vec<(&'static str, cpal::Error)>,
    /// Nothing opens for this many tries.
    busy: usize,
    /// What was opened so far, in order.
    opened: Vec<(Option<String>, String)>,
    /// How often the devices were looked at.
    looks: usize,
}

#[derive(Clone, Default)]
struct Sockets(Arc<Mutex<Plugged>>);

impl System for Sockets {
    fn find(&mut self, chosen: Option<&DeviceChoice>, input: bool) -> Option<DeviceChoice> {
        let mut plugged = lock(&self.0);
        plugged.looks += 1;
        let listed = if input {
            &plugged.inputs
        } else {
            &plugged.outputs
        };
        let chosen = chosen.filter(|chosen| listed.contains(&chosen.id.as_str()));
        chosen
            .cloned()
            .or_else(|| listed.first().map(|id| device(id)))
    }

    fn open(
        &mut self,
        input: Option<&DeviceChoice>,
        output: &DeviceChoice,
        open: &Open,
    ) -> Result<AudioEngine> {
        let mut plugged = lock(&self.0);
        if plugged.busy > 0 {
            plugged.busy -= 1;
            return Err(cpal::Error::new(cpal::ErrorKind::DeviceBusy).into());
        }
        let ids = [input.map(|input| input.id.as_str()), Some(&output.id)];
        let mut refused = plugged.refused.iter();
        if let Some((_, error)) = refused.find(|(id, _)| ids.contains(&Some(id))) {
            return Err(error.clone()).context("Cannot open it");
        }
        let opened = (input.map(|input| input.id.clone()), output.id.clone());
        plugged.opened.push(opened);
        AudioEngine::without_devices(open.transmission)
    }
}

fn device(name: &str) -> DeviceChoice {
    DeviceChoice {
        id: name.into(),
        name: name.into(),
    }
}

fn defaults(transmission: crate::transmission::Settings) -> Open {
    Open {
        input: None,
        output: None,
        volume: Arc::new(PlaybackVolume::default()),
        processing: crate::audio_processing::Settings::default(),
        transmission,
        ptt: Arc::new(AtomicBool::new(false)),
        whisper: Default::default(),
        surfaces: Arc::new(Surfaces::default()),
        loopback: false,
    }
}

fn rig(transmission: crate::transmission::Settings) -> Rig {
    rig_on(&["Microphone"], &["Speakers"], &defaults(transmission)).0
}

/// The hub as the first connection has it, with these devices plugged in.
fn rig_on(inputs: &[&'static str], outputs: &[&'static str], open: &Open) -> (Rig, Sockets) {
    let sockets = Sockets::default();
    *lock(&sockets.0) = Plugged {
        inputs: inputs.to_vec(),
        outputs: outputs.to_vec(),
        ..Plugged::default()
    };
    let hub = Arc::new(AudioHub::default());
    let shared = Arc::new(Shared::default());
    let opener = Opener::new(sockets.clone()).unwrap();
    let mut core = Core::closed(shared.clone(), hub.clone(), open, opener);
    core.open_first();
    (Rig { core, shared, hub }, sockets)
}

impl Rig {
    fn line(&self, id: u64) -> (Arc<Line>, mpsc::Receiver<Voice>) {
        let (line, voice) = Line::new(SessionId(id), self.hub.known.clone()).unwrap();
        line.silent.store(false, Ordering::Release);
        line.can_send.store(true, Ordering::Release);
        line.can_whisper.store(true, Ordering::Release);
        self.shared.lines.lock().unwrap().push(line.clone());
        (line, voice)
    }

    fn tick(&mut self) {
        self.core.tick(Instant::now()).unwrap();
    }

    /// One frame of microphone audio arriving, then the hub working through it.
    fn speak(&mut self) {
        self.speak_at(Instant::now());
    }

    fn speak_at(&mut self, now: Instant) {
        for sample in 0..FRAME {
            let at = sample as f32 / RATE as f32;
            let value = (at * 440.0 * std::f32::consts::TAU).sin() * 0.3;
            self.core.engine().push_mic(value);
        }
        self.core.tick(now).unwrap();
    }

    /// The hub's steps from now until `now + time`, each with the opener's answer in time.
    fn run(&mut self, now: Instant, time: Duration) -> Instant {
        let end = now + time;
        let mut now = now;
        while now < end {
            self.step(now);
            now += TICK;
        }
        now
    }

    fn step(&mut self, now: Instant) {
        self.core.step(now);
        while self.core.looking.is_some() {
            let answer = self.core.opener.done.recv().unwrap();
            self.core.found(answer, now);
        }
    }

    fn devices(&self) -> Devices {
        lock(&self.shared.devices).clone()
    }

    fn trouble(&self) -> Option<(Problem, String)> {
        let trouble = self.devices().trouble;
        trouble.map(|trouble| (trouble.problem, trouble.text()))
    }

    /// How much was played over this many ticks, with the device draining between them.
    fn heard(&mut self, ticks: usize) -> f32 {
        let mut total = 0.0;
        for _ in 0..ticks {
            self.tick();
            let played = self.core.engine().drain_playback();
            total += played.iter().flatten().map(|v| v.abs()).sum::<f32>();
        }
        total
    }
}

fn opened(sockets: &Sockets) -> Vec<(Option<String>, String)> {
    lock(&sockets.0).opened.clone()
}

fn on(input: impl Into<Option<&'static str>>, output: &str) -> (Option<String>, String) {
    (input.into().map(str::to_owned), output.to_owned())
}

fn drain(voice: &mut mpsc::Receiver<Voice>) -> Vec<Vec<u8>> {
    std::iter::from_fn(|| voice.try_recv().ok().map(|voice| voice.data)).collect()
}

fn talking_packets(count: u16) -> Vec<InAudioBuf> {
    talking_packets_at(count, 0.25)
}

/// A 440 Hz tone from client 42 in 20 ms packets, at `amplitude`.
fn talking_packets_at(count: u16, amplitude: f32) -> Vec<InAudioBuf> {
    let encoder = Encoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip).unwrap();
    (0..count)
        .map(|id| {
            let input: Vec<f32> = (0..FRAME)
                .map(|i| {
                    ((id as usize * FRAME + i) as f32 * 440.0 * std::f32::consts::TAU / RATE as f32)
                        .sin()
                        * amplitude
                })
                .collect();
            let mut encoded = [0; 1275];
            let len = encoder.encode_float(&input, &mut encoded).unwrap();
            let packet = OutAudio::new(&AudioData::S2C {
                id,
                from: 42,
                codec: CodecType::OpusVoice,
                data: &encoded[..len],
            });
            InAudioBuf::try_new(Direction::S2C, packet.into_vec()).unwrap()
        })
        .collect()
}

fn voice_in(packets: &[Vec<u8>]) -> bool {
    packets.iter().any(|packet| !packet.is_empty())
}
