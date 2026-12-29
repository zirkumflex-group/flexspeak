//! The hub's own thread: what the microphone hears goes out, what the servers say comes in.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use tsclientlib::audio::AudioHandler;

use super::devices::{Answer, Ask, Open, Opener, Problem, Retune, Running, Trouble, describe};
use super::lines::Phrase;
use super::{
    AudioHub, BACKOFF_MAX, CALM, Devices, Ends, HINDSIGHT, LAST_SOUND, LOOK_BACK, RETRY, SETTLE,
    SETTLING, SOON, SOUND_TAIL, Shared, TICK, lock,
};
use crate::audio::{AudioEngine, Spoken};
use crate::streaming::Surfaces;
use crate::whisper::{Going, Target};

/// Where your voice goes: to the channels that hear you, or to one whisper and nowhere else.
#[derive(Default)]
pub(super) struct Route {
    /// The whisper what you say goes to.
    pub(super) now: Option<Going>,
    /// When it is over, once it has been let go.
    until: Option<Instant>,
}

impl Route {
    /// Follows the whisper asked for. Returns whether one ended just now.
    ///
    /// Starting one turns your voice away from the channels at once. Letting go leaves what is
    /// still in the pipeline, or said while push-to-talk stays open a moment longer, to those it
    /// was said to: handed to the channel, the end of every whisper would be heard by everyone.
    fn follow(
        &mut self,
        wanted: Option<Going>,
        capturing: bool,
        tail: Duration,
        now: Instant,
    ) -> bool {
        if wanted.is_some() {
            self.until = None;
            if self.now != wanted {
                self.now = wanted;
            }
            return false;
        }
        if self.now.is_none() {
            return false;
        }
        let until = *self.until.get_or_insert(now + tail.max(HINDSIGHT));
        if capturing && now < until {
            return false;
        }
        *self = Self::default();
        true
    }
}

/// Runs on the hub's thread: everything here is the device's, one set per app.
pub(super) struct Core {
    /// `None` while no device works.
    pub(super) engine: Option<Box<AudioEngine>>,
    /// The devices it runs on.
    running: Option<Running>,
    /// What the first connection asked for, to open again after a device goes.
    pub(super) open: Open,
    pub(super) opener: Opener,
    /// What the opener is at, if anything.
    pub(super) looking: Option<Looking>,
    /// When to next look at the devices.
    pub(super) next_attempt: Instant,
    pub(super) opened_at: Instant,
    pub(super) backoff: Duration,
    /// When the devices last changed by themselves, after running for a while.
    changed: Option<Instant>,
    /// The devices as they are, and whether the servers have been told so.
    devices: Devices,
    told: bool,
    /// It panicked with no devices open: nothing runs until the next attempt.
    pub(super) paused: bool,
    pub(super) shared: Arc<Shared>,
    hub: Arc<AudioHub>,
    pub(super) ptt: Arc<AtomicBool>,
    pub(super) whisper: Arc<crate::whisper::Shared>,
    route: Route,
    ptt_gate: crate::transmission::PttGate,
    pub(super) transmission: crate::transmission::Settings,
    pub(super) surfaces: Arc<Surfaces>,
    /// The servers you were heard on at the last tick, for the log.
    routed: Vec<u64>,
    /// Since when the microphone has been open, if it was at the last tick.
    capturing: Option<Instant>,
    phrase: Phrase,
    levels: crate::voice_levels::VoiceLevels,
}

impl Core {
    /// A hub with no devices open yet.
    pub(super) fn closed(
        shared: Arc<Shared>,
        hub: Arc<AudioHub>,
        open: &Open,
        opener: Opener,
    ) -> Self {
        let now = Instant::now();
        Self {
            engine: None,
            running: None,
            open: open.clone(),
            opener,
            looking: None,
            next_attempt: now,
            opened_at: now,
            backoff: RETRY,
            changed: None,
            devices: Devices::default(),
            told: true,
            paused: false,
            shared,
            hub,
            ptt: open.ptt.clone(),
            whisper: open.whisper.clone(),
            route: Route::default(),
            ptt_gate: crate::transmission::PttGate::default(),
            transmission: open.transmission,
            surfaces: open.surfaces.clone(),
            routed: Vec::new(),
            capturing: None,
            phrase: Phrase::default(),
            levels: Default::default(),
        }
    }

    pub(super) fn run(mut self, stopped: &std::sync::mpsc::Receiver<()>) {
        let mut next = Instant::now();
        loop {
            next += TICK;
            // Sleep, not a timed wait on the channel: on Windows a timed wait wakes on the
            // system clock tick, about every 15 ms, and playback holds little more than that.
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            let now = Instant::now();
            match stopped.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                _ => return self.guarded(now, |core, _| core.finish_sounds()),
            }
            // After a stall, carry on rather than rush through the missed ticks.
            if next + 10 * TICK < now {
                next = now;
            }
            self.guarded(now, Self::step);
        }
    }

    /// Everything the hub does every 10 ms.
    pub(super) fn step(&mut self, now: Instant) {
        let retune = lock(&self.hub.retune).take();
        if let Some(retune) = retune {
            self.retune(retune);
        }
        #[cfg(target_os = "ios")]
        if self.hub.restart.swap(false, Ordering::AcqRel) {
            self.restart();
        }
        if let Ok(answer) = self.opener.done.try_recv() {
            self.found(answer, now);
        }
        if now >= self.next_attempt {
            self.look(now);
        }
        if self.engine.is_none() {
            self.silence();
        } else if let Err(error) = self.tick(now) {
            self.lose(&error, now);
        } else if let Some(error) = self.engine().microphone_lost() {
            let error = anyhow!(error);
            // A phone's microphone and playback are one, so there they go together.
            if cfg!(target_os = "ios") {
                self.lose(&error, now);
            } else {
                self.lose_microphone(&error, now);
            }
        }
        self.tell(now);
    }

    /// Runs `work`. Should it panic, the audio starts over: a fault in one block of it ends
    /// neither the calls nor the app.
    pub(super) fn guarded(&mut self, now: Instant, work: impl FnOnce(&mut Self, Instant)) {
        if self.paused && now < self.next_attempt {
            return;
        }
        self.paused = false;
        // Whatever it left half done is thrown away in `recover`.
        if std::panic::catch_unwind(AssertUnwindSafe(|| work(self, now))).is_err() {
            self.recover(now);
        }
    }

    /// Drops the devices and everything the voices and streams had going, any of which may be
    /// what panicked. The devices open again on a later step, at once if they ran for a while:
    /// a panic that comes back every time doesn't spin or fill the log, which has its place and
    /// backtrace from the panic hook.
    fn recover(&mut self, now: Instant) {
        let ran = (self.engine.is_some()).then(|| now.saturating_duration_since(self.opened_at));
        self.paused = ran.is_none();
        self.changed = None;
        self.close();
        for line in lock(&self.shared.lines).iter() {
            *lock(&line.incoming) = AudioHandler::new();
            lock(&line.talkers).clear();
        }
        self.surfaces.restart_audio();
        lock(&self.shared.sounds).clear();
        self.levels = Default::default();
        self.next_attempt = if ran.is_some_and(|ran| ran >= CALM) {
            self.backoff = RETRY;
            // Back in a moment, it isn't worth a word.
            self.changed = Some(now);
            now
        } else {
            let wait = self.backoff;
            self.backoff = (wait * 2).min(BACKOFF_MAX);
            now + wait
        };
        let wait = self.next_attempt.saturating_duration_since(now);
        tracing::error!(?ran, ?wait, "Audio panicked; starting it over");
        self.now_are(Devices {
            ends: Ends {
                output: false,
                ..Ends::default()
            },
            trouble: Some(Trouble {
                problem: Problem::NoOutput,
                what: "Flexspeak's audio stopped unexpectedly".into(),
                so: "You stay connected, and Flexspeak tries again in a moment.".into(),
                cause: None,
            }),
        });
        // Nothing runs until then, so nothing else would.
        self.tell(now);
    }

    /// Whether a sound is on its way to the device or still coming out of it.
    pub(super) fn sounding(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|engine| engine.sounding() || !lock(&self.shared.sounds).is_empty())
    }

    /// Plays out the sounds already due before the devices go, so the last server leaving
    /// doesn't cut off "Disconnected" or "Kicked". Gives way to a new connection and to quitting.
    fn finish_sounds(&mut self) {
        if !self.sounding() {
            return;
        }
        let started = Instant::now();
        let mut quiet_since = None;
        while started.elapsed() < LAST_SOUND
            && self.hub.opening.load(Ordering::Acquire) == 0
            && !self.hub.hushed.load(Ordering::Acquire)
        {
            let now = Instant::now();
            if self.sounding() {
                quiet_since = None;
            } else if now.duration_since(*quiet_since.get_or_insert(now)) >= SOUND_TAIL {
                break;
            }
            if self.tick(now).is_err() {
                break;
            }
            std::thread::sleep(TICK);
        }
    }

    /// The first look at the devices, which the first connection waits for.
    pub(super) fn open_first(&mut self) {
        self.open_devices(true);
        while self.looking.is_some()
            && let Ok(answer) = self.opener.done.recv()
        {
            self.found(answer, Instant::now());
        }
        self.tell(Instant::now());
    }

    /// Once in a while: looks for devices that work while there are none, for a chosen one that
    /// is back, and whether the system's default is still the one in use.
    fn look(&mut self, now: Instant) {
        if self.looking.is_some() {
            return;
        }
        self.next_attempt = now + LOOK_BACK;
        if !self.runs_as_chosen() {
            self.open_devices(false);
        }
    }

    /// Whether both devices are chosen ones and in use, so there is nothing to look for.
    fn runs_as_chosen(&self) -> bool {
        let (Some(input), Some(output)) = (&self.open.input, &self.open.output) else {
            return false;
        };
        (self.running.as_ref()).is_some_and(|running| running.is(Some(input), output))
    }

    /// Has the opener look at the devices and open what should run, which plays on meanwhile.
    /// Unless `anew`, what runs is kept if it is still the right thing.
    fn open_devices(&mut self, anew: bool) {
        self.looking = Some(Looking {
            anew,
            outdated: false,
        });
        self.opener.look(Ask {
            open: self.open.clone(),
            running: self.running.clone().filter(|_| !anew),
        });
    }

    /// [`Self::open_devices`] for a change of what is chosen, or of what the devices run at.
    fn open_anew(&mut self) {
        self.backoff = RETRY;
        match &mut self.looking {
            Some(looking) => looking.outdated = true,
            None => self.open_devices(true),
        }
    }

    /// Takes in what the opener found.
    pub(super) fn found(&mut self, answer: Answer, now: Instant) {
        let Some(looking) = self.looking.take() else {
            return;
        };
        let Answer {
            input,
            output,
            mut opened,
            refused,
        } = answer;
        // Not every system lets the new ones in beside those that run.
        let in_the_way =
            looking.anew && self.engine.is_some() && (opened.is_none() || refused.is_some());
        // The threshold may have been moved while these opened, which they take. Another way to
        // transmit they don't, as when one was chosen and taken back meanwhile.
        let other_way = (opened.as_mut())
            .is_some_and(|(engine, _)| !engine.tune_transmission(self.open.transmission));
        if looking.outdated || in_the_way || other_way {
            if let Some((engine, _)) = opened {
                self.opener.close(engine);
            }
            if in_the_way {
                self.close();
            }
            return self.open_devices(true);
        }
        let nothing = opened.is_none();
        if let Some((engine, running)) = opened {
            if !looking.anew {
                self.changed = Some(now);
            }
            self.take(engine, running, now);
        } else if self.engine.is_none() && output.is_some() && refused.is_none() {
            // It was asked about devices that are gone since.
            return self.open_devices(true);
        }
        self.next_attempt = now
            + match &self.running {
                Some(running) if running.input.is_some() => LOOK_BACK,
                _ if self.settling(now) => SOON,
                _ => RETRY,
            };
        let running = self.running.as_ref();
        let refused = refused.as_ref();
        let devices = describe(
            &self.open,
            input.as_ref(),
            output.as_ref(),
            running,
            refused,
        );
        if nothing
            && let Some(error) = refused
            && devices != self.devices
        {
            tracing::warn!(error = format!("{error:#}"), "Audio devices wouldn't open");
        }
        self.now_are(devices);
    }

    /// Goes on with newly opened devices, in place of those running so far.
    fn take(&mut self, mut engine: Box<AudioEngine>, running: Running, now: Instant) {
        if let Some(mut before) = self.engine.take() {
            engine.follow_on(&mut before);
            self.opener.close(before);
        }
        self.end_speech();
        self.transmission = self.open.transmission;
        lock(&self.shared.output).replace(running.output.clone());
        self.engine = Some(engine);
        self.running = Some(running);
        self.opened_at = now;
    }

    fn now_are(&mut self, devices: Devices) {
        self.devices = devices;
        self.told = false;
    }

    /// Whether devices came or went just now.
    fn settling(&self, now: Instant) -> bool {
        self.changed
            .is_some_and(|at| now.saturating_duration_since(at) < SETTLING)
    }

    /// Tells the servers how the devices are, once that is settled if something is wrong.
    fn tell(&mut self, now: Instant) {
        if !self.told && (self.devices.trouble.is_none() || !self.settling(now)) {
            self.told = true;
            lock(&self.shared.devices).clone_from(&self.devices);
        }
    }

    /// The playback stopped, and with it everything. Ends what you were saying and looks at what
    /// there is now.
    fn lose(&mut self, error: &anyhow::Error, now: Instant) {
        tracing::warn!(%error, "Audio device failed; reopening");
        let before = self.close();
        let input = before.as_ref().and_then(|before| before.input.as_ref());
        let output = before.as_ref().map(|before| &before.output);
        let devices = describe(&self.open, input, output, None, Some(error));
        self.look_after_loss(now);
        self.now_are(devices);
    }

    /// The microphone stopped. Everyone is heard on, and what you were saying ends.
    fn lose_microphone(&mut self, error: &anyhow::Error, now: Instant) {
        tracing::warn!(%error, "Microphone failed; looking for one");
        self.end_speech();
        let input = self
            .running
            .as_mut()
            .and_then(|running| running.input.take());
        let running = self.running.as_ref();
        let output = running.map(|running| &running.output);
        let devices = describe(&self.open, input.as_ref(), output, running, Some(error));
        self.look_after_loss(now);
        self.now_are(devices);
    }

    /// Looks for devices at once, unless the lost ones had only just opened. Then it waits a
    /// little first, longer each time, so a fault that opening can't fix doesn't spin.
    fn look_after_loss(&mut self, now: Instant) {
        if now.saturating_duration_since(self.opened_at) < SETTLE {
            self.next_attempt = now + self.backoff;
            self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
        } else {
            self.backoff = RETRY;
            self.changed = Some(now);
            self.next_attempt = now;
        }
    }

    /// Opens the devices again with new choices from Settings; nothing happens if they match.
    pub(super) fn retune(&mut self, retune: Retune) {
        let processing = retune.processing.for_session(self.open.loopback);
        let same_devices = retune.input == self.open.input
            && retune.output == self.open.output
            && processing == self.open.processing;
        if same_devices && retune.transmission == self.open.transmission {
            return;
        }
        self.open.input = retune.input;
        self.open.output = retune.output;
        self.open.processing = processing;
        self.open.transmission = retune.transmission;
        // A new threshold or delay goes to the running engine; anything else opens another one.
        if same_devices
            && self
                .engine
                .as_mut()
                .is_some_and(|engine| engine.tune_transmission(retune.transmission))
        {
            self.transmission = retune.transmission;
            tracing::info!(transmission = ?retune.transmission, "voice gate retuned");
            return;
        }
        self.open_anew();
    }

    /// Opens the devices again at once, however long the last failures had it wait.
    #[cfg(target_os = "ios")]
    fn restart(&mut self) {
        tracing::info!("audio route changed; reopening the devices");
        self.close();
        self.open_anew();
    }

    /// Closes the devices, and says which they were.
    fn close(&mut self) -> Option<Running> {
        if let Some(engine) = self.engine.take() {
            self.opener.close(engine);
        }
        self.end_speech();
        self.running.take()
    }

    /// Ends what you were saying on every server that heard it.
    fn end_speech(&mut self) {
        self.capturing = None;
        for line in lock(&self.shared.lines).iter() {
            line.finish(&mut lock(&line.speech));
        }
    }

    /// While no device works: voices are dropped rather than queued, and nothing is sent.
    fn silence(&mut self) {
        let shared = self.shared.clone();
        let lines = lock(&shared.lines);
        for line in lines.iter() {
            *lock(&line.incoming) = AudioHandler::new();
            line.settle(&mut lock(&line.speech));
        }
        lock(&shared.sounds).clear();
        shared.level.store(0.0_f32.to_bits(), Ordering::Relaxed);
        shared.transmitting.store(false, Ordering::Relaxed);
        shared.buffer_bytes.store(0, Ordering::Relaxed);
        self.hub.note_voice_level(f64::NEG_INFINITY);
    }

    pub(super) fn engine(&mut self) -> &mut AudioEngine {
        self.engine.as_mut().expect("ticked with devices open")
    }

    pub(super) fn tick(&mut self, now: Instant) -> Result<()> {
        let shared = self.shared.clone();
        let lines = lock(&shared.lines);
        let active = self.hub.active();
        let active = lines.iter().find(|line| line.id == active);
        let mut routed = Vec::new();
        let ptt = self.ptt.load(Ordering::Acquire);
        let wanted = self.whisper.going();
        let whispering = wanted.is_some();
        // With the push-to-talk key held as well, there is no tail: the channel is next.
        let push_to_talk = self.transmission.mode == crate::transmission::Mode::PushToTalk;
        let tail = if push_to_talk && !ptt {
            Duration::from_millis(self.transmission.ptt_release_ms.into())
        } else {
            Duration::ZERO
        };
        let ended = self
            .route
            .follow(wanted, self.capturing.is_some(), tail, now);
        // By then nothing is left in the pipeline that was said to those you whispered to.
        let capturing = self.capturing.filter(|_| !ended);
        for line in lines.iter() {
            line.adapt(now);
            if line.follow(&self.route, capturing, now) {
                routed.push(line.id);
            }
        }
        // Another way to transmit applies at once, though the engine for it still has to open:
        // until then nothing goes out by the old one, nor counts as said to nobody.
        let tuned = self.transmission.mode == self.open.transmission.mode;
        let capture = self.ptt_gate.allows(
            !routed.is_empty(),
            ptt || whispering,
            now,
            self.transmission,
        ) && tuned;
        if self.routed != routed {
            tracing::info!(servers = ?routed, whisper = self.route.now.is_some(), "voice routed");
            self.routed = routed;
        }
        self.capturing = capture.then(|| self.capturing.unwrap_or(now));
        self.engine().set_capture(capture)?;
        // With push-to-talk, what is said without the key was never meant for anybody here.
        let listen = self.hub.listen_muted.load(Ordering::Acquire)
            && tuned
            && (!push_to_talk || ptt || whispering)
            // The window says so itself while a whisper reaches nobody.
            && self.route.now.as_ref().is_none_or(|going| *going.target != Target::Nobody);
        self.engine().listen_while_muted(listen);
        let measure = self.hub.measure_voice.load(Ordering::Acquire);
        self.engine().measure_voice(measure)?;
        self.surfaces
            .set_audio_enabled(active.is_some_and(|line| !line.silent.load(Ordering::Acquire)));
        // In the microphone test you hear yourself alone.
        let loopback = self.open.loopback;
        if loopback || self.hub.hushed.load(Ordering::Acquire) {
            lock(&shared.sounds).clear();
            self.engine().hush();
        }
        for chime in std::mem::take(&mut *lock(&shared.sounds)) {
            self.engine().play(chime);
        }
        let surfaces = self.surfaces.clone();
        let levels = &mut self.levels;
        let engine = self.engine.as_mut().expect("ticked with devices open");
        surfaces.set_output_delay(engine.output_delay());
        engine.levels.on = crate::voice_levels::on();
        let metered = engine.levels.on;
        let lowers = surfaces.lower();
        let spoken = engine.tick(loopback, |stereo| {
            let mut talking = false;
            for line in lines
                .iter()
                .filter(|line| !line.silent.load(Ordering::Acquire))
            {
                let mut incoming = lock(&line.incoming);
                let mut talkers = lock(&line.talkers);
                incoming.fill_buffer_with_proc(stereo, |id, samples| {
                    if metered {
                        levels.heard(line.id, id.0, samples);
                    }
                    if let Some(talker) = talkers.get_mut(id) {
                        talking |= lowers && talker.speaks(samples);
                        talker.heard(samples);
                    }
                });
                // The gain each block is played at was settled by the block before it: 10 ms
                // late, at a few dB a second.
                for (id, queue) in incoming.get_mut_queues() {
                    let Some(talker) = talkers.get(id) else {
                        continue;
                    };
                    queue.volume = talker.volume();
                    if let Some((who, level)) = talker.known() {
                        lock(&line.known).keep(who, level);
                    }
                    if metered {
                        levels.played(line.id, id.0, talker.played(), queue.late_frames());
                    }
                }
                // Taken either way, so turning debug logging on doesn't report a backlog.
                for (id, stats) in incoming.drain_talker_stats() {
                    if metered {
                        levels.packets(line.id, id.0, stats);
                    }
                }
            }
            surfaces.voices(stereo, talking);
            surfaces.mix_audio(stereo, |slot, samples, played| {
                if metered {
                    levels.stream(slot, samples, played);
                }
            });
        })?;
        levels.report(now, &mut engine.levels, self.open.volume.percent());
        if engine.talked_while_muted() {
            self.hub.talked_muted.store(true, Ordering::Release);
        }
        let microphone = self.running.as_ref().is_none_or(|on| on.input.is_some());
        if let Some(level) = engine.voice_level().filter(|_| microphone) {
            self.hub.note_voice_level(level);
        } else if !microphone {
            self.hub.note_voice_level(f64::NEG_INFINITY);
        }
        let mut heard = tsclientlib::audio::VoiceStats::default();
        let mut queued = 0;
        for line in lines.iter() {
            let mut incoming = lock(&line.incoming);
            let stats = incoming.take_stats();
            heard.played += stats.played;
            heard.concealed += stats.concealed;
            heard.recovered += stats.recovered;
            heard.dropped += stats.dropped;
            heard.timed_out += stats.timed_out;
            queued = queued.max(incoming.queued_packets());
        }
        crate::audio::count_voice(heard, queued);
        for line in lines.iter() {
            for spoken in &spoken {
                line.say(spoken, now);
            }
            line.settle(&mut lock(&line.speech));
        }
        if lines.iter().any(|line| line.heard.load(Ordering::Acquire)) {
            // A microphone that is always on sends silence too, which nobody said.
            let always = self.transmission.mode == crate::transmission::Mode::Continuous;
            let voice = |spoken: &&Spoken| match spoken {
                Spoken::Frame(frame) => {
                    let peak = frame
                        .iter()
                        .fold(0.0_f32, |peak, value| peak.max(value.abs()));
                    !always || peak.sqrt() > crate::audio::SPEAKING_METER
                }
                _ => false,
            };
            let frames = spoken.iter().filter(voice).count();
            self.phrase.hear(frames as u64, now, &self.hub.talk);
        }
        shared
            .level
            .store(self.engine().level().to_bits(), Ordering::Relaxed);
        shared
            .transmitting
            .store(self.engine().transmitting(), Ordering::Relaxed);
        shared
            .buffer_bytes
            .store(self.engine().buffer_bytes(), Ordering::Relaxed);
        Ok(())
    }
}

/// A look at the devices that is under way.
#[derive(Clone, Copy)]
pub(super) struct Looking {
    /// Opens them whatever they are, for a change of what is chosen.
    anew: bool,
    /// What is chosen has changed since, so what comes of it is no good.
    outdated: bool,
}
