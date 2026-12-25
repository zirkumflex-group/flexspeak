//! One set of audio devices shared by every server connection.
//!
//! Each server keeps its own decoders behind a [`Link`]. The hub sums everything you haven't
//! deafened into the one playback device. Your microphone goes to every server you are unmuted
//! on, whichever is on screen, each through an encoder of its own; the sound of the streams you
//! watch belongs to the server on screen. It opens with the first connection and closes with
//! the last.
//!
//! Losing a device never ends a connection. The hub plays through the system's default device
//! while a chosen one is unplugged and goes back to it once it returns; with nothing usable at
//! all it keeps everyone connected and tries again until a device works. Each server reads the
//! outcome from [`Link::trouble`].

use std::{
    collections::HashMap,
    panic::AssertUnwindSafe,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use tokio::sync::mpsc;
use tsclientlib::{ClientId, audio::AudioHandler};
use tsproto_packets::packets::{AudioData, CodecType, InAudioBuf};

use crate::audio::{AudioEngine, Chime, DeviceChoice, PlaybackVolume, Spoken, VoiceEncoder};
use crate::profiler::{self, Category};
use crate::streaming::Surfaces;
use crate::whisper::{Going, Target};
use flexspeak_leveler::Leveler;

/// Half a second of 20 ms frames, so a stalled connection drops audio rather than grows memory.
const VOICE_BACKLOG: usize = 25;
const TICK: Duration = Duration::from_millis(10);
/// How often to try again with no working device.
const RETRY: Duration = Duration::from_millis(1500);
/// Devices that fail again this soon after opening wait before the next try, so a fault that
/// opening can't fix doesn't spin.
const SETTLE: Duration = Duration::from_secs(3);
/// How often to look for a chosen device to come back while another stands in.
const LOOK_BACK: Duration = Duration::from_secs(3);
const BACKOFF_MAX: Duration = Duration::from_secs(15);
/// A panic this soon after the devices opened waits before the next try, longer each time.
const CALM: Duration = Duration::from_secs(60);
/// How long the devices stay open after the last server has gone, for a sound still playing.
const LAST_SOUND: Duration = Duration::from_secs(4);
/// How old what you said may be when it leaves the microphone's pipeline: 100 ms that the voice
/// gate keeps from before it opened, some 70 ms in the noise suppression, and what the device had
/// waiting. A server you unmute while others hear you gets nothing until this has passed. Within
/// this long of the microphone opening, nothing older is left in there.
const HINDSIGHT: Duration = Duration::from_millis(200);
/// What the device still holds once the last sample has been handed to it.
const SOUND_TAIL: Duration = Duration::from_millis(60);

/// Locks what the hub shares with the connections and the window, even after a panic in one of
/// them: the hub starts its audio over then, and nobody else should fall with it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Something wrong with the devices that every server shares and none disconnects over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// A chosen device is gone and the system's default stands in until it's back.
    Fallback(String),
    /// Nothing could be opened. Flexspeak keeps trying.
    Unavailable(String),
}

/// Identifies one server connection for as long as it runs; never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(pub u64);

/// One encoded microphone frame on its way to a server; empty ends an utterance.
#[derive(Debug)]
pub struct Voice {
    pub codec: CodecType,
    pub data: Vec<u8>,
    /// Whom it is whispered to; `None` for your channel. The connection sends it there or
    /// nowhere.
    pub to: Option<Arc<Target>>,
}

/// What the first connection opens the devices with. Later connections share them; a change in
/// Settings reaches the open devices through [`AudioHub::retune`].
#[derive(Clone)]
pub struct Open {
    pub input: DeviceChoice,
    pub output: DeviceChoice,
    pub volume: Arc<PlaybackVolume>,
    pub processing: crate::audio_processing::Settings,
    pub transmission: crate::transmission::Settings,
    pub ptt: Arc<AtomicBool>,
    /// The whisper going on. It opens the microphone like push-to-talk.
    pub whisper: Arc<crate::whisper::Shared>,
    pub surfaces: Arc<Surfaces>,
}

/// The devices and voice settings chosen in Settings, for devices that are already open.
#[derive(Debug, Clone, PartialEq)]
pub struct Retune {
    pub input: DeviceChoice,
    pub output: DeviceChoice,
    pub processing: crate::audio_processing::Settings,
    pub transmission: crate::transmission::Settings,
}

/// How one person's voice is played, as the connection knows it when their packet arrives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    /// The volume you set for them; 0 when you muted them.
    pub gain: f32,
    /// Whether their level is evened out with everyone else's.
    pub even_out: bool,
    /// Whether this packet used the music codec, for the log.
    pub music: bool,
    /// A music bot, by its codec or because you left it out of evening out voices: its sound is
    /// no one talking.
    pub bot: bool,
    /// Tells one person from the next on the same client id, when their identity is known, and
    /// knows them again on another one.
    pub who: Option<u64>,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            gain: 1.0,
            even_out: false,
            music: false,
            bot: false,
            who: None,
        }
    }
}

/// How loud people were when they were last heard while evened out, by [`Playback::who`], the
/// latest last. For the next time they talk: after they reconnect, or you do, or the app
/// restarts, they have another client id and start at the right volume all the same.
#[derive(Debug, Default)]
struct KnownLevels(Vec<(u64, f32)>);

impl KnownLevels {
    /// More people than anyone has heard lately.
    const MOST: usize = 300;

    fn of(&self, who: u64) -> Option<f32> {
        let known = self.0.iter().rev().find(|(other, _)| *other == who);
        known.map(|(_, level)| *level)
    }

    fn keep(&mut self, who: u64, level: f32) {
        // Whoever is talking was heard a moment ago, so they are found near the end.
        if let Some(at) = self.0.iter().rposition(|(other, _)| *other == who) {
            self.0.remove(at);
        } else if self.0.len() >= Self::MOST {
            self.0.remove(0);
        }
        self.0.push((who, level));
    }
}

/// One person on a server, for as long as the connection lasts: a pause in speech drops their
/// queue, and what was learned about their level must outlive it.
#[derive(Debug, Default)]
struct Talker {
    playback: Playback,
    leveler: Leveler,
    speech: crate::streaming::duck::Speech,
}

impl Talker {
    /// Takes what came with their packet. Someone new on this client id starts over, from the
    /// level they had when they were last heard.
    fn set(&mut self, playback: Playback, known: &Mutex<KnownLevels>) {
        if playback.who != self.playback.who {
            let who = playback.who.filter(|_| playback.even_out);
            let level = who.and_then(|who| lock(known).of(who));
            self.leveler = level.map_or_else(Leveler::default, Leveler::remembering);
            self.speech = Default::default();
        }
        self.playback = playback;
    }

    /// Whether they speak in this block of their audio as decoded, loud enough at the volume it
    /// is played at to lower the streams you watch.
    fn speaks(&mut self, stereo: &[f32]) -> bool {
        let volume = self.volume();
        !self.playback.bot && self.speech.hear(stereo, volume)
    }

    /// How they are played, for the log.
    fn played(&self) -> crate::voice_levels::Played {
        crate::voice_levels::Played {
            volume: self.playback.gain,
            evened: self.playback.even_out.then(|| self.leveler.gain_db()),
            music: self.playback.music,
        }
    }

    /// What their decoded audio is multiplied by.
    fn volume(&self) -> f32 {
        self.playback.gain * self.leveler.gain()
    }

    /// Their audio as decoded, on its way into the mix.
    fn heard(&mut self, stereo: &mut [f32]) {
        // The one this audio is played at.
        let gain = self.leveler.gain();
        if self.playback.even_out {
            self.leveler.hear(stereo);
        } else {
            self.leveler.rest(stereo.len() / 2);
        }
        self.leveler.limit(stereo, gain);
    }

    /// Who they are and how loud, once both are known.
    fn known(&self) -> Option<(u64, f32)> {
        self.playback.who.zip(self.leveler.settled())
    }
}

/// Your voice on its way to one server.
struct Speech {
    encoder: VoiceEncoder,
    /// The codec and quality the encoder was last given.
    applied: Option<(CodecType, u8)>,
    /// Since when you are heard there, with nothing said before then.
    open: Option<Instant>,
    /// Whom you are whispering to there; `None` while you talk to your channel.
    to: Option<Arc<Target>>,
    /// The empty packet that ends an utterance, while the server is still owed it, as its queue
    /// was full.
    owed: Option<Voice>,
}

impl Speech {
    fn new() -> Result<Self> {
        Ok(Self {
            encoder: VoiceEncoder::new()?,
            applied: None,
            open: None,
            to: None,
            owed: None,
        })
    }
}

/// One server's end of the hub.
struct Line {
    id: u64,
    incoming: Mutex<AudioHandler>,
    /// Everyone heard on this server so far. Locked after `incoming`.
    talkers: Mutex<HashMap<ClientId, Talker>>,
    /// Shared by every line. Locked last.
    known: Arc<Mutex<KnownLevels>>,
    /// Deafened or not connected: its voices are not played.
    silent: AtomicBool,
    can_send: AtomicBool,
    /// Whether a whisper gets out: a channel you may not talk in doesn't keep it in.
    can_whisper: AtomicBool,
    /// Whether what you say goes to this server, as of the last tick.
    heard: AtomicBool,
    codec: Mutex<(CodecType, u8)>,
    /// How much of your voice this server says it is losing, in percent, while it says so.
    loss: Mutex<Option<f32>>,
    /// Only the hub's thread uses it.
    speech: Mutex<Speech>,
    voice: mpsc::Sender<Voice>,
}

impl Line {
    /// Sets the encoder up for the channel you are in there and for what gets lost on the way.
    fn adapt(&self, now: Instant) {
        let codec = *lock(&self.codec);
        let loss = *lock(&self.loss);
        let mut speech = lock(&self.speech);
        if speech.applied != Some(codec) {
            speech.applied = Some(codec);
            match speech.encoder.set_codec(codec.0, codec.1) {
                Ok(ended) => {
                    tracing::info!(server = self.id, codec = ?codec.0, quality = codec.1, "voice codec");
                    if ended {
                        self.deliver(&mut speech, Vec::new());
                    }
                }
                // The devices are fine, whatever the encoder says: opening them again would
                // only silence everyone for a moment. The last codec that worked stays.
                Err(error) => {
                    tracing::warn!(server = self.id, %error, codec = ?codec.0, quality = codec.1, "Voice codec refused");
                }
            }
        }
        let before = speech.encoder.recovering;
        if let Err(error) = speech.encoder.set_loss(loss, now) {
            tracing::debug!(server = self.id, %error, "Voice recovery data refused");
        }
        let on = speech.encoder.recovering;
        if on != before {
            tracing::info!(server = self.id, on, "voice recovery data");
        }
    }

    /// Follows whether you are heard here, which it returns, and whether by your channel or by
    /// those you whisper to. `capturing` says since when the microphone has been sending
    /// elsewhere: unless it opened just now, as when you unmute on several servers at once, what
    /// comes out of it next was said before you unmuted here.
    fn follow(&self, route: &Route, capturing: Option<Instant>, now: Instant) -> bool {
        let (heard, to) = match &route.now {
            None => (self.can_send.load(Ordering::Acquire), None),
            // Whispering, you are heard by them alone.
            Some(going) if going.server == self.id => (
                self.can_whisper.load(Ordering::Acquire) && *going.target != Target::Nobody,
                Some(&going.target),
            ),
            Some(_) => (false, None),
        };
        let mut speech = lock(&self.speech);
        if speech.to.as_ref() != to {
            self.finish(&mut speech);
            // The last of what was meant for the others isn't for these.
            if speech.to.is_some() && to.is_some() {
                speech.open = None;
            }
            speech.to = to.cloned();
        }
        if !heard {
            speech.open = None;
            self.finish(&mut speech);
        } else if speech.open.is_none() {
            let since = capturing.map_or(Duration::ZERO, |since| now.duration_since(since));
            let mid_speech = since >= HINDSIGHT;
            speech.open = Some(if mid_speech { now + HINDSIGHT } else { now });
        }
        self.heard.store(heard, Ordering::Release);
        heard
    }

    /// Sends what you said, if you are heard here.
    fn say(&self, spoken: &Spoken, now: Instant) {
        let mut speech = lock(&self.speech);
        match spoken {
            Spoken::Frame(frame) if speech.open.is_some_and(|open| open <= now) => {
                match speech.encoder.encode(frame) {
                    Ok(data) => self.deliver(&mut speech, data),
                    Err(error) => {
                        tracing::debug!(server = self.id, %error, "Dropped outgoing voice");
                    }
                }
            }
            Spoken::Frame(_) => {}
            Spoken::End => self.finish(&mut speech),
        }
    }

    /// Ends the utterance under way, if there is one, so nobody hears you as still talking.
    fn finish(&self, speech: &mut Speech) {
        if speech.encoder.end() {
            self.deliver(speech, Vec::new());
        }
    }

    /// Queues a frame for the server. Voice may be dropped under load; the packet ending an
    /// utterance never is, or everyone there would hear you as still talking.
    fn deliver(&self, speech: &mut Speech, data: Vec<u8>) {
        if !self.settle(speech) {
            return;
        }
        let voice = Voice {
            codec: speech.encoder.codec,
            data,
            to: speech.to.clone(),
        };
        if let Err(refused) = self.voice.try_send(voice) {
            let voice = refused.into_inner();
            speech.owed = voice.data.is_empty().then_some(voice);
        }
    }

    /// Sends the end of an utterance the server is owed. False while its queue is still full.
    fn settle(&self, speech: &mut Speech) -> bool {
        if let Some(end) = speech.owed.take()
            && let Err(refused) = self.voice.try_send(end)
            && !self.voice.is_closed()
        {
            speech.owed = Some(refused.into_inner());
        }
        speech.owed.is_none()
    }

    fn hear(
        &self,
        id: ClientId,
        packet: InAudioBuf,
        playback: Playback,
    ) -> Result<Option<ClientId>, tsclientlib::audio::Error> {
        let mut incoming = lock(&self.incoming);
        let result = incoming.handle_packet(id, packet);
        let mut talkers = lock(&self.talkers);
        let talker = talkers.entry(id).or_default();
        talker.set(playback, &self.known);
        // Set on every packet, because a pause in speech drops the queue and its volume.
        if let Some(queue) = incoming.get_mut_queues().get_mut(&id) {
            queue.volume = talker.volume();
        }
        result
    }
}

#[derive(Default)]
struct Shared {
    lines: Mutex<Vec<Arc<Line>>>,
    trouble: Mutex<Option<Trouble>>,
    /// Where voices play now: the chosen output, or its stand-in while that is gone.
    output: Mutex<Option<DeviceChoice>>,
    level: AtomicU32,
    transmitting: AtomicBool,
    buffer_bytes: AtomicUsize,
    /// Sounds on their way to the device, already at their final volume.
    sounds: Mutex<Vec<Chime>>,
}

struct Device {
    shared: Arc<Shared>,
    stop: std::sync::mpsc::Sender<()>,
    thread: JoinHandle<()>,
    description: String,
    users: usize,
}

/// What you said, for the recap: how long your voice went out, how often you started, and the
/// longest you went on without a pause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Talked {
    pub ms: u64,
    pub phrases: u64,
    pub longest_ms: u64,
}

#[derive(Default)]
struct TalkCount {
    ms: AtomicU64,
    phrases: AtomicU64,
    longest_ms: AtomicU64,
}

/// What you are saying, from its first word to the first real pause. The voice gate closes
/// between sentences, so its openings alone would count one thought as five.
#[derive(Default)]
struct Phrase {
    /// When it began, and when it was last heard.
    under_way: Option<(Instant, Instant)>,
}

impl Phrase {
    const PAUSE: Duration = Duration::from_millis(1500);
    const FRAME_MS: u64 = 20;

    /// Counts this many 20 ms frames of your voice, once however many servers hear them.
    fn hear(&mut self, frames: u64, now: Instant, count: &TalkCount) {
        if frames == 0 {
            return;
        }
        let ms = frames * Self::FRAME_MS;
        count.ms.fetch_add(ms, Ordering::Relaxed);
        let began = self
            .under_way
            .filter(|(_, last)| now.saturating_duration_since(*last) < Self::PAUSE)
            .map(|(began, _)| began);
        if began.is_none() {
            count.phrases.fetch_add(1, Ordering::Relaxed);
        }
        let began = began.unwrap_or(now);
        self.under_way = Some((began, now));
        let so_far = now.saturating_duration_since(began).as_millis() as u64 + ms;
        count.longest_ms.fetch_max(so_far, Ordering::Relaxed);
    }
}

/// Which server is on screen, and the devices while any server is connected.
#[derive(Default)]
pub struct AudioHub {
    active: AtomicU64,
    device: Mutex<Option<Device>>,
    /// Connections waiting for the devices, which a sound playing out must not hold up.
    opening: AtomicUsize,
    /// Set as the app quits: nothing is left to play, and nothing is waited for.
    hushed: AtomicBool,
    /// The window wants to know when you talk while muted.
    listen_muted: AtomicBool,
    /// You did, since the window last asked.
    talked_muted: AtomicBool,
    /// How much you said, since the window last asked.
    talk: TalkCount,
    /// Settings chosen while the devices are open, for the hub's thread to reopen them with.
    retune: Mutex<Option<Retune>>,
    known: Arc<Mutex<KnownLevels>>,
    /// The phone's audio moved elsewhere: open the devices again.
    #[cfg(target_os = "ios")]
    restart: AtomicBool,
}

impl AudioHub {
    /// Which server the window shows, if any: the one whose streams are heard. Your microphone
    /// goes to every server you are unmuted on, whatever this says.
    pub fn set_active(&self, id: Option<SessionId>) {
        self.active
            .store(id.map_or(0, |id| id.0), Ordering::Release);
    }

    /// Plays a short sound on the shared device. Nothing plays until a server has opened it,
    /// nor while the devices are opening or closing: this is called from the window's thread,
    /// which must not wait for them.
    pub fn play(&self, chime: Chime) {
        /// More than the device will line up anyway, should it stop taking them.
        const PENDING: usize = 8;
        if let Ok(device) = self.device.try_lock()
            && let Some(device) = device.as_ref()
        {
            let mut sounds = lock(&device.shared.sounds);
            if sounds.len() < PENDING {
                sounds.push(chime);
            }
        }
    }

    /// Whether to listen for you talking while no server hears you.
    pub fn listen_while_muted(&self, on: bool) {
        self.listen_muted.store(on, Ordering::Release);
    }

    /// Whether you talked while muted since this was last asked.
    pub fn talked_while_muted(&self) -> bool {
        self.talked_muted.swap(false, Ordering::AcqRel)
    }

    /// How much you said on any server since this was last asked.
    pub fn talked(&self) -> Talked {
        Talked {
            ms: self.talk.ms.swap(0, Ordering::Relaxed),
            phrases: self.talk.phrases.swap(0, Ordering::Relaxed),
            longest_ms: self.talk.longest_ms.swap(0, Ordering::Relaxed),
        }
    }

    #[cfg(test)]
    pub fn talk(&self, talked: Talked) {
        self.talk.ms.store(talked.ms, Ordering::Relaxed);
        self.talk.phrases.store(talked.phrases, Ordering::Relaxed);
        (self.talk.longest_ms).store(talked.longest_ms, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn talk_while_muted(&self) -> bool {
        self.talked_muted.store(true, Ordering::Release);
        self.listen_muted.load(Ordering::Acquire)
    }

    /// Reopens the shared devices with these choices, if any are open, without waiting for
    /// them: the hub's thread picks the change up on its next tick.
    pub fn retune(&self, retune: Retune) {
        *lock(&self.retune) = Some(retune);
    }

    /// Opens the devices again, without waiting for them. For a phone, where AirPods coming or
    /// going, or a call ending, changes what they run at without another device to choose.
    #[cfg(target_os = "ios")]
    pub fn restart(&self) {
        self.restart.store(true, Ordering::Release);
    }

    /// How loud people were when they were last heard, the latest last, to keep for another run.
    pub fn known_levels(&self) -> Vec<(u64, f32)> {
        lock(&self.known).0.clone()
    }

    /// Takes what [`Self::known_levels`] gave in an earlier run.
    pub fn know_levels(&self, levels: impl IntoIterator<Item = (u64, f32)>) {
        let mut known = lock(&self.known);
        for (who, level) in levels {
            known.keep(who, level);
        }
    }

    #[cfg(test)]
    pub fn pending_retune(&self) -> Option<Retune> {
        lock(&self.retune).clone()
    }

    /// Stops every sound and stops waiting for one to finish. For quitting.
    pub fn hush(&self) {
        self.hushed.store(true, Ordering::Release);
    }

    fn active(&self) -> u64 {
        self.active.load(Ordering::Acquire)
    }

    fn is_active(&self, id: SessionId) -> bool {
        self.active() == id.0
    }

    /// Joins a server to the hub, opening the devices if it's the first. Blocks while they
    /// open, which can include a permission dialog, so never call this on the UI thread.
    pub fn attach(self: &Arc<Self>, id: SessionId, open: Open) -> Result<Link> {
        self.opening.fetch_add(1, Ordering::AcqRel);
        let mut device = lock(&self.device);
        self.opening.fetch_sub(1, Ordering::AcqRel);
        if device.is_none() {
            // Fresh devices open with the current choices, so an earlier change is spent.
            lock(&self.retune).take();
            *device = Some(Device::open(self.clone(), open)?);
        }
        let device = device.as_mut().expect("just opened");
        let (line, voice) = Line::new(id, self.known.clone())?;
        device.users += 1;
        lock(&device.shared.lines).push(line.clone());
        Ok(Link {
            hub: self.clone(),
            shared: device.shared.clone(),
            line,
            voice,
            description: device.description.clone(),
        })
    }

    fn detach(&self, line: &Arc<Line>) {
        let mut guard = lock(&self.device);
        let Some(device) = guard.as_mut() else {
            return;
        };
        lock(&device.shared.lines).retain(|other| !Arc::ptr_eq(other, line));
        device.users -= 1;
        if device.users == 0 {
            // Keep the lock until the devices have closed, so a connection arriving now opens
            // them afresh rather than racing the old ones.
            let device = guard.take().expect("checked above");
            let _ = device.stop.send(());
            let _ = device.thread.join();
        }
    }
}

impl Line {
    fn new(
        id: SessionId,
        known: Arc<Mutex<KnownLevels>>,
    ) -> Result<(Arc<Self>, mpsc::Receiver<Voice>)> {
        let (voice, receiver) = mpsc::channel(VOICE_BACKLOG);
        Ok((
            Arc::new(Self {
                id: id.0,
                incoming: Mutex::new(AudioHandler::new()),
                talkers: Mutex::default(),
                known,
                silent: AtomicBool::new(true),
                can_send: AtomicBool::new(false),
                can_whisper: AtomicBool::new(false),
                heard: AtomicBool::new(false),
                codec: Mutex::new((CodecType::OpusVoice, 7)),
                loss: Mutex::default(),
                speech: Mutex::new(Speech::new()?),
                voice,
            }),
            receiver,
        ))
    }
}

/// Asks Windows and iOS to schedule this thread as audio work, ahead of ordinary threads, so a
/// busy machine doesn't hold up the refill of the playback queue. It lasts until the thread ends.
pub(crate) fn prioritize_audio_thread() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
        let task: Vec<u16> = "Pro Audio".encode_utf16().chain([0]).collect();
        let mut index = 0;
        // Safety: the task name is a NUL-terminated string that outlives the call.
        if unsafe { AvSetMmThreadCharacteristicsW(task.as_ptr(), &mut index) }.is_null() {
            tracing::warn!("Audio thread priority unavailable");
        }
    }
    // iOS otherwise treats this thread as ordinary work and lets its 10 ms ticks slip.
    #[cfg(target_os = "ios")]
    // Safety: it changes only the calling thread's scheduling class.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}

impl Device {
    fn open(hub: Arc<AudioHub>, open: Open) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let (stop, stopped) = std::sync::mpsc::channel();
        let (ready, opened) = std::sync::mpsc::channel();
        let thread_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("audio-hub".into())
            .spawn(move || {
                prioritize_audio_thread();
                // CPAL streams belong to the thread that made them, so they are opened here.
                // Without a working device the connection goes ahead, and the hub keeps trying.
                let mut core = Core::closed(thread_shared, hub, &open);
                core.guarded(Instant::now(), Core::reopen);
                let description = core.engine.as_ref().map_or_else(
                    || "No audio device".to_owned(),
                    |engine| engine.description.clone(),
                );
                let _ = ready.send(Ok::<_, anyhow::Error>(description));
                core.run(&stopped);
            })?;
        let description = opened
            .recv()
            .map_err(|_| anyhow!("The audio worker stopped while opening devices"))??;
        Ok(Self {
            shared,
            stop,
            thread,
            description,
            users: 0,
        })
    }
}

/// An error as the start of a sentence that goes on.
fn sentence(error: &anyhow::Error) -> String {
    format!("{error:#}")
        .trim_end()
        .trim_end_matches('.')
        .to_owned()
}

/// What to say when a stand-in replaced a chosen device, if one did.
fn stand_in_notice(open: &Open, input: &DeviceChoice, output: &DeviceChoice) -> Option<Trouble> {
    let output_gone = *output != open.output;
    let input_gone = *input != open.input;
    let text = match (output_gone, input_gone) {
        (false, false) => return None,
        (true, false) => format!(
            "“{}” isn't connected, so you hear everyone through “{}” until it's back.",
            open.output.name, output.name
        ),
        (false, true) => format!(
            "“{}” isn't connected, so you talk through “{}” until it's back.",
            open.input.name, input.name
        ),
        (true, true) => format!(
            "“{}” and “{}” aren't connected, so Flexspeak uses “{}” and “{}” until they're back.",
            open.output.name, open.input.name, output.name, input.name
        ),
    };
    Some(Trouble::Fallback(text))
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

/// A server's connection to the hub. Dropping it leaves the hub.
pub struct Link {
    hub: Arc<AudioHub>,
    shared: Arc<Shared>,
    line: Arc<Line>,
    voice: mpsc::Receiver<Voice>,
    description: String,
}

impl Link {
    pub fn description(&self) -> &str {
        &self.description
    }

    /// What's wrong with the devices right now, if anything. Every server shares this.
    pub fn trouble(&self) -> Option<Trouble> {
        lock(&self.shared.trouble).clone()
    }

    /// Where voices play now, or last did while no device works.
    pub fn output(&self) -> Option<DeviceChoice> {
        lock(&self.shared.output).clone()
    }

    /// Whether your channel here may hear you, and whether those you whisper to may.
    pub fn set_can_send(&self, channel: bool, whisper: bool) {
        self.line.can_send.store(channel, Ordering::Release);
        self.line.can_whisper.store(whisper, Ordering::Release);
    }

    pub fn set_silent(&self, silent: bool) {
        self.line.silent.store(silent, Ordering::Release);
    }

    /// The codec to send your voice with on this server.
    pub fn set_codec(&self, codec: CodecType, quality: u8) {
        *lock(&self.line.codec) = (codec, quality);
    }

    /// The outgoing loss the server reports, in percent, or `None` when it hasn't lately.
    pub fn set_loss(&self, percent: Option<f32>) {
        *lock(&self.line.loss) = percent;
    }

    pub fn receive(&self, packet: InAudioBuf, playback: Playback) {
        let _trace = profiler::scope(Category::AudioProcessing, "audio.receive");
        let id = match packet.data().data() {
            AudioData::S2C { from, .. } | AudioData::S2CWhisper { from, .. } => ClientId(*from),
            _ => return,
        };
        let result = self.line.hear(id, packet, playback);
        if let Err(error) = result {
            tracing::debug!(%error, "Dropped incoming audio packet");
        }
    }

    /// Stops this server's voices only; the device keeps playing every other server.
    pub fn clear_playback(&self) {
        *lock(&self.line.incoming) = AudioHandler::new();
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.shared.level.load(Ordering::Relaxed))
    }

    /// Whether someone on this server hears you right now.
    pub fn transmitting(&self) -> bool {
        self.line.heard.load(Ordering::Acquire) && self.shared.transmitting.load(Ordering::Relaxed)
    }

    pub fn buffer_bytes(&self) -> usize {
        self.shared.buffer_bytes.load(Ordering::Relaxed)
    }

    pub async fn next_voice(&mut self) -> Option<Voice> {
        self.voice.recv().await
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.hub.detach(&self.line);
    }
}

/// Where your voice goes: to the channels that hear you, or to one whisper and nowhere else.
#[derive(Default)]
struct Route {
    /// The whisper what you say goes to.
    now: Option<Going>,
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
struct Core {
    /// `None` while no device works.
    engine: Option<AudioEngine>,
    /// What the first connection asked for, to open again after a device goes.
    open: Open,
    /// When to next try to open devices, or to look for a chosen one to come back.
    next_attempt: Instant,
    opened_at: Instant,
    backoff: Duration,
    /// It panicked with no devices open: nothing runs until the next attempt.
    paused: bool,
    shared: Arc<Shared>,
    hub: Arc<AudioHub>,
    ptt: Arc<AtomicBool>,
    whisper: Arc<crate::whisper::Shared>,
    route: Route,
    ptt_gate: crate::transmission::PttGate,
    transmission: crate::transmission::Settings,
    surfaces: Arc<Surfaces>,
    /// The servers you were heard on at the last tick, for the log.
    routed: Vec<u64>,
    /// Since when the microphone has been open, if it was at the last tick.
    capturing: Option<Instant>,
    phrase: Phrase,
    levels: crate::voice_levels::VoiceLevels,
}

impl Core {
    #[cfg(test)]
    fn new(engine: AudioEngine, shared: Arc<Shared>, hub: Arc<AudioHub>, open: &Open) -> Self {
        let mut core = Self::closed(shared, hub, open);
        core.engine = Some(engine);
        core
    }

    /// A hub with no devices open yet.
    fn closed(shared: Arc<Shared>, hub: Arc<AudioHub>, open: &Open) -> Self {
        let now = Instant::now();
        Self {
            engine: None,
            open: open.clone(),
            next_attempt: now,
            opened_at: now,
            backoff: RETRY,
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

    fn run(mut self, stopped: &std::sync::mpsc::Receiver<()>) {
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
    fn step(&mut self, now: Instant) {
        let retune = lock(&self.hub.retune).take();
        if let Some(retune) = retune {
            self.retune(retune, now);
        }
        #[cfg(target_os = "ios")]
        if self.hub.restart.swap(false, Ordering::AcqRel) {
            self.restart(now);
        }
        if now >= self.next_attempt {
            self.maintain(now);
        }
        if self.engine.is_none() {
            self.silence();
        } else if let Err(error) = self.tick(now) {
            self.lose(&error, now);
        }
    }

    /// Runs `work`. Should it panic, the audio starts over: a fault in one block of it ends
    /// neither the calls nor the app.
    fn guarded(&mut self, now: Instant, work: impl FnOnce(&mut Self, Instant)) {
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
            now
        } else {
            let wait = self.backoff;
            self.backoff = (wait * 2).min(BACKOFF_MAX);
            now + wait
        };
        let wait = self.next_attempt.saturating_duration_since(now);
        tracing::error!(?ran, ?wait, "Audio panicked; starting it over");
        self.set_trouble(Some(Trouble::Unavailable(
            "Flexspeak's audio stopped unexpectedly. You stay connected, and Flexspeak tries \
             again in a moment."
                .into(),
        )));
    }

    /// Whether a sound is on its way to the device or still coming out of it.
    fn sounding(&self) -> bool {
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

    fn set_trouble(&self, trouble: Option<Trouble>) {
        *lock(&self.shared.trouble) = trouble;
    }

    /// With no device, tries again. With a stand-in, goes back to the chosen devices once
    /// they're both plugged in again.
    fn maintain(&mut self, now: Instant) {
        if self.engine.is_none() {
            self.reopen(now);
            return;
        }
        let standing_in = matches!(*lock(&self.shared.trouble), Some(Trouble::Fallback(_)));
        self.next_attempt = now + if standing_in { LOOK_BACK } else { RETRY };
        if standing_in
            && crate::audio::stand_in(&self.open.input, true).as_ref() == Some(&self.open.input)
            && crate::audio::stand_in(&self.open.output, false).as_ref() == Some(&self.open.output)
        {
            self.close();
            self.reopen(now);
        }
    }

    /// Opens the chosen devices, or the system's defaults in place of any that are gone.
    fn reopen(&mut self, now: Instant) {
        let input = crate::audio::stand_in(&self.open.input, true);
        let output = crate::audio::stand_in(&self.open.output, false);
        let opened = match (&input, &output) {
            (None, None) => Err(anyhow!("No microphone or playback device is connected")),
            (None, _) => Err(anyhow!("No microphone is connected")),
            (_, None) => Err(anyhow!("No playback device is connected")),
            (Some(input), Some(output)) => AudioEngine::open(
                input,
                output,
                self.open.volume.clone(),
                self.open.processing,
                self.open.transmission,
            ),
        };
        match opened {
            Ok(engine) => {
                self.engine = Some(engine);
                self.opened_at = now;
                self.next_attempt = now + RETRY;
                lock(&self.shared.output).clone_from(&output);
                self.set_trouble(stand_in_notice(
                    &self.open,
                    input.as_ref().expect("opened"),
                    output.as_ref().expect("opened"),
                ));
            }
            // Nothing to open, or it wouldn't open: cheap to ask again soon, so a device
            // plugged back in is heard within a moment.
            Err(error) => {
                self.next_attempt = now + RETRY;
                self.set_trouble(Some(Trouble::Unavailable(format!(
                    "{}. You stay connected, and Flexspeak picks your audio up again as soon as \
                     a device works.",
                    sentence(&error)
                ))));
            }
        }
    }

    /// A device stopped. Ends what you were saying, then opens whatever is there now, unless
    /// the devices just opened and failed straight away, which waits a little first.
    fn lose(&mut self, error: &anyhow::Error, now: Instant) {
        tracing::warn!(%error, "Audio device failed; reopening");
        self.close();
        if now.saturating_duration_since(self.opened_at) < SETTLE {
            self.next_attempt = now + self.backoff;
            self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
            self.set_trouble(Some(Trouble::Unavailable(format!(
                "{}. You stay connected, and Flexspeak tries again in a moment.",
                sentence(error)
            ))));
        } else {
            self.backoff = RETRY;
            self.reopen(now);
        }
    }

    /// Opens the devices again with new choices from Settings; nothing happens if they match.
    fn retune(&mut self, retune: Retune, now: Instant) {
        let processing = retune.processing.for_session(false);
        if retune.input == self.open.input
            && retune.output == self.open.output
            && processing == self.open.processing
            && retune.transmission == self.open.transmission
        {
            return;
        }
        let same_devices = retune.input == self.open.input
            && retune.output == self.open.output
            && processing == self.open.processing;
        self.open.input = retune.input;
        self.open.output = retune.output;
        self.open.processing = processing;
        self.open.transmission = retune.transmission;
        self.transmission = retune.transmission;
        // A new threshold or delay goes to the running engine; anything else reopens it.
        if same_devices
            && self
                .engine
                .as_mut()
                .is_some_and(|engine| engine.tune_transmission(retune.transmission))
        {
            tracing::info!(transmission = ?retune.transmission, "voice gate retuned");
            return;
        }
        self.close();

        self.backoff = RETRY;
        self.reopen(now);
    }

    /// Opens the devices again at once, however long the last failures had it wait.
    #[cfg(target_os = "ios")]
    fn restart(&mut self, now: Instant) {
        tracing::info!("audio route changed; reopening the devices");
        self.close();
        self.backoff = RETRY;
        self.reopen(now);
    }

    /// Drops the devices, and ends what you were saying on every server that heard it.
    fn close(&mut self) {
        self.engine = None;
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
    }

    fn engine(&mut self) -> &mut AudioEngine {
        self.engine.as_mut().expect("ticked with devices open")
    }

    fn tick(&mut self, now: Instant) -> Result<()> {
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
        let capture = self.ptt_gate.allows(
            !routed.is_empty(),
            ptt || whispering,
            now,
            self.transmission,
        );
        if self.routed != routed {
            tracing::info!(servers = ?routed, whisper = self.route.now.is_some(), "voice routed");
            self.routed = routed;
        }
        self.capturing = capture.then(|| self.capturing.unwrap_or(now));
        self.engine().set_capture(capture)?;
        // With push-to-talk, what is said without the key was never meant for anybody here.
        let listen = self.hub.listen_muted.load(Ordering::Acquire)
            && (!push_to_talk || ptt || whispering)
            // The window says so itself while a whisper reaches nobody.
            && self.route.now.as_ref().is_none_or(|going| *going.target != Target::Nobody);
        self.engine().listen_while_muted(listen);
        self.surfaces
            .set_audio_enabled(active.is_some_and(|line| !line.silent.load(Ordering::Acquire)));
        if self.hub.hushed.load(Ordering::Acquire) {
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
        let spoken = engine.tick(false, |stereo| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stand_in_is_named_only_when_a_chosen_device_is_gone() {
        let device = |id: &str, name: &str| DeviceChoice {
            id: id.into(),
            name: name.into(),
        };
        let headset = device("headset", "Arctis");
        let mic = device("mic", "Arctis Mic");
        let open = Open {
            input: mic.clone(),
            output: headset.clone(),
            volume: Arc::new(PlaybackVolume::default()),
            processing: crate::audio_processing::Settings::default(),
            transmission: crate::transmission::Settings::default(),
            ptt: Arc::new(AtomicBool::new(false)),
            whisper: Default::default(),
            surfaces: Arc::new(Surfaces::default()),
        };
        assert_eq!(stand_in_notice(&open, &mic, &headset), None);
        let speakers = device("speakers", "Speakers");
        let Some(Trouble::Fallback(text)) = stand_in_notice(&open, &mic, &speakers) else {
            panic!("expected a stand-in");
        };
        assert!(
            text.contains("\u{201c}Arctis\u{201d}") && text.contains("\u{201c}Speakers\u{201d}")
        );
        assert!(matches!(
            stand_in_notice(&open, &device("laptop", "Laptop Mic"), &speakers),
            Some(Trouble::Fallback(text)) if text.contains("aren't connected")
        ));
    }
    use crate::audio::{FRAME, RATE};
    use audiopus::{Application, Channels, SampleRate, coder::Encoder};
    use tsproto_packets::packets::{Direction, OutAudio};

    struct Rig {
        core: Core,
        shared: Arc<Shared>,
        hub: Arc<AudioHub>,
    }

    fn rig(transmission: crate::transmission::Settings) -> Rig {
        let hub = Arc::new(AudioHub::default());
        let shared = Arc::new(Shared::default());
        let open = Open {
            input: DeviceChoice {
                id: String::new(),
                name: String::new(),
            },
            output: DeviceChoice {
                id: String::new(),
                name: String::new(),
            },
            volume: Arc::new(PlaybackVolume::default()),
            processing: crate::audio_processing::Settings::default(),
            transmission,
            ptt: Arc::new(AtomicBool::new(false)),
            whisper: Default::default(),
            surfaces: Arc::new(Surfaces::default()),
        };
        let engine = AudioEngine::without_devices(transmission).unwrap();
        let core = Core::new(engine, shared.clone(), hub.clone(), &open);
        Rig { core, shared, hub }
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

    #[test]
    fn what_you_say_is_counted_once_and_a_breath_doesnt_end_it() {
        let count = TalkCount::default();
        let mut phrase = Phrase::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        phrase.hear(0, at(0), &count);
        phrase.hear(1, at(0), &count);
        phrase.hear(2, at(1000), &count);
        // A pause this long starts something new.
        phrase.hear(1, at(2600), &count);
        let hub = AudioHub {
            talk: count,
            ..Default::default()
        };
        let talked = Talked {
            ms: 80,
            phrases: 2,
            longest_ms: 1040,
        };
        assert_eq!(hub.talked(), talked);
        assert_eq!(hub.talked(), Talked::default(), "asked once");
    }

    #[test]
    fn your_voice_counts_once_for_two_servers_and_not_while_nobody_hears_it() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (one, _one) = rig.line(1);
        let (two, _two) = rig.line(2);
        for _ in 0..50 {
            rig.speak();
        }
        let talked = rig.hub.talked();
        assert!((800..=1000).contains(&talked.ms), "{talked:?}");
        assert_eq!(talked.phrases, 1);
        for line in [&one, &two] {
            line.can_send.store(false, Ordering::Release);
            line.can_whisper.store(false, Ordering::Release);
        }
        rig.speak();
        rig.hub.talked();
        for _ in 0..20 {
            rig.speak();
        }
        assert_eq!(rig.hub.talked(), Talked::default());

        // Heard again, but with nothing said into a microphone that is always on.
        one.can_send.store(true, Ordering::Release);
        for _ in 0..25 {
            for _ in 0..FRAME {
                rig.core.engine().push_mic(0.001);
            }
            rig.tick();
        }
        rig.hub.talked();
        for _ in 0..25 {
            for _ in 0..FRAME {
                rig.core.engine().push_mic(0.001);
            }
            rig.tick();
        }
        assert_eq!(rig.hub.talked(), Talked::default());
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn talking_while_muted_is_noticed_when_asked_for_and_nobody_else_is_heard() {
        /// Two seconds of a voice at the microphone, with someone else heard meanwhile or not.
        fn talk(rig: &mut Rig, line: &Line, other: bool) -> bool {
            let mut packets = talking_packets(if other { 100 } else { 0 }).into_iter();
            for frame in 0..100 {
                if let Some(packet) = packets.next() {
                    line.hear(ClientId(42), packet, Playback::default())
                        .unwrap();
                }
                for sample in 0..FRAME {
                    let at = (frame * FRAME + sample) as f32 / RATE as f32 * std::f32::consts::TAU;
                    let value = (at * 180.0).sin() * 0.12 + (at * 540.0).sin() * 0.04;
                    rig.core.engine().push_mic(value);
                }
                rig.tick();
                rig.core.engine().drain_playback();
            }
            rig.hub.talked_while_muted()
        }
        let mut rig = rig(crate::transmission::Settings::default());
        let (line, _voice) = rig.line(1);
        rig.hub.set_active(Some(SessionId(1)));
        line.can_send.store(false, Ordering::Release);
        assert!(!talk(&mut rig, &line, false), "nobody asked");
        rig.hub.listen_while_muted(true);
        assert!(talk(&mut rig, &line, false));
        assert!(!rig.hub.talked_while_muted(), "said once");
        // Loudspeakers would bring back what others say.
        assert!(!talk(&mut rig, &line, true));
        // With push-to-talk, only what is said with the key held is meant for anybody.
        *line.incoming.lock().unwrap() = AudioHandler::new();
        rig.core.transmission.mode = crate::transmission::Mode::PushToTalk;
        assert!(!talk(&mut rig, &line, false));
        rig.core.ptt.store(true, Ordering::Release);
        assert!(talk(&mut rig, &line, false));
        // Unmuted, everyone hears it and there is nothing to notice.
        line.can_send.store(true, Ordering::Release);
        assert!(!talk(&mut rig, &line, false));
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
                        ((id as usize * FRAME + i) as f32 * 440.0 * std::f32::consts::TAU
                            / RATE as f32)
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

    #[test]
    fn the_handler_can_be_shared_with_the_device_thread() {
        fn sendable<T: Send + Sync>() {}
        sendable::<Mutex<AudioHandler>>();
    }

    fn voice_in(packets: &[Vec<u8>]) -> bool {
        packets.iter().any(|packet| !packet.is_empty())
    }

    #[test]
    fn everyone_you_are_unmuted_for_hears_you_whichever_server_is_on_screen() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (_a, mut a) = rig.line(1);
        let (_b, mut b) = rig.line(2);
        let (muted, mut c) = rig.line(3);
        muted.can_send.store(false, Ordering::Release);
        // The one on screen may be the one you are muted on, and there may be none.
        for shown in [Some(SessionId(1)), Some(SessionId(3)), None] {
            rig.hub.set_active(shown);
            rig.speak();
            rig.speak();
            let (to_a, to_b) = (drain(&mut a), drain(&mut b));
            assert!(voice_in(&to_a) && voice_in(&to_b), "{shown:?}");
            assert_eq!(to_a, to_b, "nothing was interrupted by looking elsewhere");
            assert!(to_a.iter().all(|packet| !packet.is_empty()));
            assert!(drain(&mut c).is_empty(), "you are muted there");
        }
    }

    #[test]
    fn muting_one_server_mid_speech_ends_it_there_and_nowhere_else() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (line_a, mut a) = rig.line(1);
        let (_b, mut b) = rig.line(2);
        rig.speak();
        rig.speak();
        drain(&mut a);
        drain(&mut b);
        line_a.can_send.store(false, Ordering::Release);
        rig.speak();
        rig.speak();
        assert_eq!(drain(&mut a), [Vec::<u8>::new()]);
        let to_b = drain(&mut b);
        assert!(voice_in(&to_b) && to_b.iter().all(|packet| !packet.is_empty()));
    }

    #[test]
    fn a_server_unmuted_mid_speech_hears_nothing_said_before() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (_a, mut a) = rig.line(1);
        let (line_b, mut b) = rig.line(2);
        line_b.can_send.store(false, Ordering::Release);
        let start = Instant::now() + HINDSIGHT;
        rig.speak_at(start - HINDSIGHT);
        rig.speak_at(start - TICK);
        line_b.can_send.store(true, Ordering::Release);
        drain(&mut a);
        for at in [Duration::ZERO, HINDSIGHT / 2, HINDSIGHT - TICK] {
            rig.speak_at(start + at);
            assert!(voice_in(&drain(&mut a)));
            assert!(drain(&mut b).is_empty(), "{at:?}");
        }
        rig.speak_at(start + HINDSIGHT);
        assert!(voice_in(&drain(&mut b)));
        // Changing over at once is no different: the microphone never closed in between.
        line_b.can_send.store(false, Ordering::Release);
        rig.speak_at(start + HINDSIGHT);
        drain(&mut b);
        _a.can_send.store(false, Ordering::Release);
        line_b.can_send.store(true, Ordering::Release);
        rig.speak_at(start + HINDSIGHT);
        assert!(drain(&mut b).is_empty());
        // With everyone muted in between it did, and nothing is left from before.
        line_b.can_send.store(false, Ordering::Release);
        rig.speak_at(start + HINDSIGHT);
        line_b.can_send.store(true, Ordering::Release);
        rig.speak_at(start + HINDSIGHT);
        rig.speak_at(start + HINDSIGHT);
        assert!(voice_in(&drain(&mut b)));
    }

    #[test]
    fn servers_unmuted_together_hear_you_from_the_first_word() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (line_a, mut a) = rig.line(1);
        let (line_b, mut b) = rig.line(2);
        line_a.can_send.store(false, Ordering::Release);
        line_b.can_send.store(false, Ordering::Release);
        let start = Instant::now();
        rig.speak_at(start);
        // The second server's own thread gets to the same key press a little later.
        line_a.can_send.store(true, Ordering::Release);
        rig.speak_at(start + TICK);
        line_b.can_send.store(true, Ordering::Release);
        for tick in 2..5 {
            rig.speak_at(start + tick * TICK);
        }
        assert!(voice_in(&drain(&mut a)));
        assert!(voice_in(&drain(&mut b)), "not held back");
    }

    #[test]
    fn a_server_that_hears_you_says_so_and_a_muted_one_does_not() {
        let mut rig = rig(crate::transmission::Settings::default());
        let link = |rig: &Rig, line: &Arc<Line>, voice| Link {
            hub: rig.hub.clone(),
            shared: rig.shared.clone(),
            line: line.clone(),
            voice,
            description: String::new(),
        };
        let (a, voice_a) = rig.line(1);
        let (b, voice_b) = rig.line(2);
        let (a, b) = (link(&rig, &a, voice_a), link(&rig, &b, voice_b));
        b.set_can_send(false, false);
        rig.hub.set_active(Some(SessionId(2)));
        rig.speak();
        rig.speak();
        assert!(a.transmitting() && !b.transmitting());
        b.set_can_send(true, true);
        a.set_can_send(false, false);
        rig.speak();
        assert!(!a.transmitting() && b.transmitting());
    }

    #[test]
    fn the_end_of_an_utterance_waits_for_a_full_queue() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (line, mut a) = rig.line(1);
        let (_b, mut b) = rig.line(2);
        rig.speak();
        rig.speak();
        // A connection that has stalled.
        while line
            .voice
            .try_send(Voice {
                codec: CodecType::OpusVoice,
                data: vec![1],
                to: None,
            })
            .is_ok()
        {}
        line.can_send.store(false, Ordering::Release);
        rig.tick();
        assert!(lock(&line.speech).owed.is_some());
        drain(&mut a);
        drain(&mut b);
        rig.speak();
        assert!(lock(&line.speech).owed.is_none());
        assert_eq!(drain(&mut a), [Vec::<u8>::new()]);
        assert!(voice_in(&drain(&mut b)), "the other server never noticed");
    }

    #[test]
    fn moving_between_voice_and_music_channels_keeps_the_devices_and_the_microphone() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (line, mut voice) = rig.line(1);
        rig.hub.set_active(Some(SessionId(1)));
        rig.tick();
        for codec in [CodecType::OpusMusic, CodecType::OpusVoice] {
            rig.speak();
            rig.speak();
            drain(&mut voice);
            *line.codec.lock().unwrap() = (codec, 7);
            // A failed tick is what closes and opens the devices again.
            rig.speak();
            rig.speak();
            let sent: Vec<_> = std::iter::from_fn(|| voice.try_recv().ok()).collect();
            assert!(sent.iter().any(|voice| !voice.data.is_empty()));
            assert!(
                sent.iter()
                    .all(|voice| voice.data.is_empty() || voice.codec == codec),
                "{sent:?}"
            );
        }
        // A codec the encoder refuses leaves the last one in use.
        *line.codec.lock().unwrap() = (CodecType::SpeexWideband, 7);
        rig.speak();
        assert_eq!(lock(&line.speech).encoder.codec, CodecType::OpusVoice);
        assert!(drain(&mut voice).iter().any(|packet| !packet.is_empty()));
    }

    #[test]
    fn packets_lost_on_the_way_to_a_server_turn_recovery_data_on_there() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (a, _va) = rig.line(1);
        let (b, _vb) = rig.line(2);
        *lock(&b.loss) = Some(8.0);
        rig.tick();
        let recovering = |line: &Line| lock(&line.speech).encoder.recovering;
        assert!(!recovering(&a) && recovering(&b));
    }

    #[test]
    fn a_persons_volume_sets_how_loud_they_are_mixed() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (a, _voice) = rig.line(1);
        rig.hub.set_active(Some(SessionId(1)));
        let mut heard_at = |gain: f32| {
            for packet in talking_packets(40) {
                let playback = Playback {
                    gain,
                    ..Playback::default()
                };
                a.hear(ClientId(42), packet, playback).unwrap();
            }
            let heard = rig.heard(30);
            *a.incoming.lock().unwrap() = AudioHandler::new();
            heard
        };
        let full = heard_at(1.0);
        assert!(full > 0.0);
        assert_eq!(heard_at(0.0), 0.0, "muted for you");
        let half = heard_at(0.5);
        assert!(half > 0.0 && half < full, "{half} against {full}");
    }

    #[test]
    fn a_quiet_person_is_turned_up_only_while_evened_out_and_under_your_volume() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (a, _voice) = rig.line(1);
        rig.hub.set_active(Some(SessionId(1)));
        // Three seconds of a voice 40 dB under full scale, then how loud the last second was.
        let mut heard_with = |client: u16, playback: Playback| {
            let mut last = 0.0;
            // A pause: their queue is gone, what was learned about them is not.
            *a.incoming.lock().unwrap() = AudioHandler::new();
            for (index, packet) in talking_packets_at(150, 0.01).into_iter().enumerate() {
                a.hear(ClientId(client), packet, playback).unwrap();
                let heard = rig.heard(2);
                if index >= 100 {
                    last += heard;
                }
            }
            last
        };
        let plain = heard_with(1, Playback::default());
        let even = Playback {
            even_out: true,
            who: Some(7),
            ..Playback::default()
        };
        let evened = heard_with(2, even);
        assert!(evened > plain * 5.0, "{evened} against {plain}");
        // Your own volume for them still counts, and muting them still silences them.
        let halved = heard_with(2, Playback { gain: 0.5, ..even });
        assert!(
            (halved / evened - 0.5).abs() < 0.05,
            "{halved} against {evened}"
        );
        assert_eq!(heard_with(2, Playback { gain: 0.0, ..even }), 0.0);
        let talkers = a.talkers.lock().unwrap();
        assert!(talkers[&ClientId(2)].leveler.gain_db() > 15.0);
        assert_eq!(talkers[&ClientId(1)].leveler.gain_db(), 0.0);
    }

    #[test]
    fn a_shout_of_someone_turned_up_stays_under_full_scale() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (a, _voice) = rig.line(1);
        let even = Playback {
            even_out: true,
            ..Playback::default()
        };
        // They talk at 40 dB under full scale, then shout at half of it.
        let quiet = talking_packets_at(150, 0.01);
        let shout = talking_packets_at(200, 0.5).split_off(150);
        let mut loudest = 0f32;
        for (index, packet) in quiet.into_iter().chain(shout).enumerate() {
            a.hear(ClientId(42), packet, even).unwrap();
            for _ in 0..2 {
                rig.tick();
                let played = rig.core.engine().drain_playback();
                // The shout reaches the ear a few packets later; its first moment is let through.
                if index >= 156 {
                    let peak = |peak: f32, sample: &f32| peak.max(sample.abs());
                    loudest = played.iter().flatten().fold(loudest, peak);
                }
            }
        }
        assert!(lock(&a.talkers)[&ClientId(42)].leveler.gain_db() > 10.0);
        // −3 dBFS, which the limiter over everyone's sum leaves alone.
        assert!((0.6..0.75).contains(&loudest), "{loudest}");
    }

    #[test]
    fn someone_new_on_a_client_id_is_measured_afresh() {
        let known = Mutex::default();
        let mut talker = Talker::default();
        let even = Playback {
            even_out: true,
            who: Some(1),
            ..Playback::default()
        };
        talker.set(even, &known);
        for _ in 0..300 {
            talker.heard(&mut [0.01; 960]);
        }
        assert!(talker.leveler.gain_db() > 10.0);
        let music = Playback {
            music: true,
            ..even
        };
        talker.set(music, &known);
        assert!(talker.leveler.gain_db() > 10.0, "the same person keeps it");
        let other = Playback {
            who: Some(2),
            ..even
        };
        talker.set(other, &known);
        assert_eq!(talker.leveler.gain_db(), 0.0);
        assert_eq!(talker.volume(), 1.0);
    }

    #[test]
    fn someone_heard_before_starts_at_their_volume_on_another_connection() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (first, _voice) = rig.line(1);
        let even = Playback {
            even_out: true,
            who: Some(7),
            ..Playback::default()
        };
        for packet in talking_packets_at(150, 0.01) {
            first.hear(ClientId(42), packet, even).unwrap();
            rig.heard(2);
        }
        let [(7, level)] = rig.hub.known_levels()[..] else {
            panic!("{:?}", rig.hub.known_levels());
        };
        assert!((-50.0..-35.0).contains(&level), "{level}");

        // They come back under another client id, on a server joined since.
        let (second, _voice) = rig.line(2);
        let first_packet = |who: Option<u64>, even_out: bool, id: u16| {
            let packet = talking_packets_at(1, 0.01).remove(0);
            let playback = Playback {
                who,
                even_out,
                ..even
            };
            second.hear(ClientId(id), packet, playback).unwrap();
            lock(&second.talkers)[&ClientId(id)].leveler.gain_db()
        };
        assert!(first_packet(Some(7), true, 1) > 15.0);
        // Not while their volume is left alone, and nobody else in their place.
        assert_eq!(first_packet(Some(7), false, 2), 0.0);
        assert_eq!(first_packet(Some(8), true, 3), 0.0);
        assert_eq!(first_packet(None, true, 4), 0.0);
    }

    #[test]
    fn the_people_heard_longest_ago_are_forgotten_first() {
        let mut known = KnownLevels::default();
        let most = KnownLevels::MOST as u64;
        for who in 0..most {
            known.keep(who, -20.0);
        }
        known.keep(0, -30.0);
        known.keep(most, -25.0);
        assert_eq!(known.0.len(), KnownLevels::MOST);
        assert_eq!(known.of(1), None);
        assert_eq!(known.of(0), Some(-30.0));
        assert_eq!(known.of(2), Some(-20.0));
        assert_eq!(
            known.0[KnownLevels::MOST - 2..],
            [(0, -30.0), (most, -25.0)]
        );
    }

    /// What `panic!` does, without the report.
    fn unwind() -> ! {
        std::panic::resume_unwind(Box::new("in a test"))
    }

    #[test]
    fn a_panic_on_the_audio_thread_starts_the_audio_over_and_ends_nothing() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (line, mut voice) = rig.line(1);
        rig.hub.set_active(Some(SessionId(1)));
        for packet in talking_packets(10) {
            line.hear(ClientId(42), packet, Playback::default())
                .unwrap();
        }
        let surfaces = rig.core.surfaces.clone();
        let generation = surfaces.get(0).begin();
        rig.speak();
        // As much as has to be queued before any of it plays.
        surfaces.get(0).publish_audio(generation, &[16384; 4 * 960]);
        assert!(drain(&mut voice).iter().all(|packet| !packet.is_empty()));

        // In the middle of the mix, with every lock held that it holds then.
        let now = Instant::now();
        rig.core.guarded(now, |core, _| {
            let shared = core.shared.clone();
            let lines = lock(&shared.lines);
            let _incoming = lock(&lines[0].incoming);
            let _talkers = lock(&lines[0].talkers);
            core.surfaces.mix_audio(&mut [0.0; 960], |_, _, _| unwind());
        });
        assert!(rig.core.engine.is_none());
        assert!(matches!(
            *lock(&rig.shared.trouble),
            Some(Trouble::Unavailable(_))
        ));
        assert!(lock(&line.incoming).get_queues().is_empty());
        assert!(lock(&line.talkers).is_empty());
        assert_eq!(rig.core.next_attempt, now + RETRY);

        // The connection, the window and the stream carry on as before.
        let packet = talking_packets(1).remove(0);
        line.hear(ClientId(42), packet, Playback::default())
            .unwrap();
        surfaces.get(0).publish_audio(generation, &[8192; 4 * 960]);
        let mut mixed = [0.0; 960];
        surfaces.mix_audio(&mut mixed, |_, _, _| {});
        let loudest = mixed.iter().copied().fold(0.0, f32::max);
        assert!(
            (loudest - 0.25).abs() < 0.001,
            "only what came since: {loudest}"
        );
        // And whoever heard you talk is told that you stopped.
        rig.core.guarded(now, Core::step);
        assert_eq!(drain(&mut voice), [Vec::<u8>::new()]);
    }

    #[test]
    fn a_panic_that_comes_back_waits_longer_each_time() {
        let mut rig = rig(crate::transmission::Settings::default());
        let start = Instant::now();
        // Ten minutes of ticks in which opening the devices works and the next moment panics.
        let mut panics = 0;
        for tick in 0..60_000 {
            rig.core.guarded(start + tick * TICK, |core, now| {
                if now >= core.next_attempt {
                    core.engine = Some(AudioEngine::without_devices(core.transmission).unwrap());
                    core.opened_at = now;
                }
                if core.engine.is_some() {
                    panics += 1;
                    unwind();
                }
            });
        }
        assert!((10..50).contains(&panics), "{panics}");
        // The same without devices, where nothing says when to try again.
        let start = start + 60_000 * TICK;
        let mut panics = 0;
        for tick in 0..60_000 {
            rig.core.guarded(start + tick * TICK, |_, _| {
                panics += 1;
                unwind();
            });
        }
        assert!((10..50).contains(&panics), "{panics}");

        // A single one after a long call: the devices are back at once.
        let engine = AudioEngine::without_devices(rig.core.transmission).unwrap();
        rig.core.engine = Some(engine);
        rig.core.paused = false;
        rig.core.opened_at = start;
        let now = start + CALM;
        rig.core.guarded(now, |_, _| unwind());
        assert_eq!(rig.core.next_attempt, now);
        assert_eq!(rig.core.backoff, RETRY);
    }

    #[test]
    fn a_deafened_server_stays_silent_while_others_play() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (a, _voice_a) = rig.line(1);
        let (b, _voice_b) = rig.line(2);
        rig.hub.set_active(Some(SessionId(1)));
        b.silent.store(true, Ordering::Release);
        for packet in talking_packets(40) {
            b.incoming
                .lock()
                .unwrap()
                .handle_packet(ClientId(42), packet)
                .unwrap();
        }
        assert_eq!(rig.heard(30), 0.0, "a deafened server is not heard");
        // The same audio on a server you can hear.
        for packet in talking_packets(40) {
            a.incoming
                .lock()
                .unwrap()
                .handle_packet(ClientId(42), packet)
                .unwrap();
        }
        let heard = rig.heard(30);
        assert!(heard > 1.0, "the other server still plays: {heard}");
    }

    #[test]
    fn clearing_one_server_leaves_the_other_servers_voices_alone() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (a, _voice_a) = rig.line(1);
        let (b, _voice_b) = rig.line(2);
        rig.hub.set_active(Some(SessionId(1)));
        for packet in talking_packets(40) {
            a.incoming
                .lock()
                .unwrap()
                .handle_packet(ClientId(42), packet)
                .unwrap();
        }
        for packet in talking_packets(40) {
            b.incoming
                .lock()
                .unwrap()
                .handle_packet(ClientId(43), packet)
                .unwrap();
        }
        // What a deafen does to one server.
        *a.incoming.lock().unwrap() = AudioHandler::new();
        assert!(rig.heard(30) > 1.0, "the other server keeps playing");
        assert!(a.incoming.lock().unwrap().get_queues().is_empty());
    }

    #[test]
    fn stream_audio_follows_the_active_server_only() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (a, _voice) = rig.line(1);
        rig.hub.set_active(Some(SessionId(1)));
        rig.tick();
        let generation = rig.core.surfaces.get(0).begin();
        let publish = |rig: &Rig| {
            let surface = rig.core.surfaces.get(0);
            surface.publish_audio(generation, &[8192; 10 * 960]);
        };
        publish(&rig);
        assert!(rig.heard(5) > 0.0);
        a.silent.store(true, Ordering::Release);
        // What was playing dies away, and what is on its way to the device comes out.
        rig.heard(5);
        publish(&rig);
        assert_eq!(
            rig.heard(5),
            0.0,
            "deafening the active server silences its streams"
        );
        rig.hub.set_active(None);
        a.silent.store(false, Ordering::Release);
        rig.tick();
        publish(&rig);
        assert_eq!(rig.heard(5), 0.0, "no active server, no stream audio");
    }

    #[test]
    fn a_voice_lowers_the_streams_unless_it_is_a_bot_muted_or_not_asked_for() {
        // What streams are turned down to after a third of a second of someone talking.
        let lowered = |on: bool, playback: Playback| {
            let mut rig = rig(crate::transmission::Settings::default());
            let (a, _voice) = rig.line(1);
            rig.hub.set_active(Some(SessionId(1)));
            rig.core.surfaces.set_lower(on);
            for packet in talking_packets(16) {
                a.hear(ClientId(42), packet, playback).unwrap();
                rig.heard(1);
            }
            rig.core.surfaces.lowered()
        };
        let person = Playback::default();
        assert!((lowered(true, person) - 0.316).abs() < 0.01, "10 dB down");
        assert_eq!(lowered(false, person), 1.0, "off");
        assert_eq!(
            lowered(
                true,
                Playback {
                    bot: true,
                    ..person
                }
            ),
            1.0
        );
        assert_eq!(
            lowered(
                true,
                Playback {
                    gain: 0.0,
                    ..person
                }
            ),
            1.0,
            "muted for you"
        );
    }

    #[test]
    fn push_to_talk_opens_every_unmuted_server_while_the_key_is_held() {
        let mut rig = rig(crate::transmission::Settings {
            mode: crate::transmission::Mode::PushToTalk,
            ptt_release_ms: 0,
            ..Default::default()
        });
        let (_a, mut a) = rig.line(1);
        let (_b, mut b) = rig.line(2);
        let (muted, mut c) = rig.line(3);
        muted.can_send.store(false, Ordering::Release);
        rig.hub.set_active(Some(SessionId(2)));
        rig.speak();
        assert!(
            drain(&mut a).is_empty() && drain(&mut b).is_empty(),
            "key up"
        );
        rig.core.ptt.store(true, Ordering::Release);
        rig.tick();
        rig.speak();
        rig.speak();
        assert!(voice_in(&drain(&mut a)) && voice_in(&drain(&mut b)));
        rig.core.ptt.store(false, Ordering::Release);
        rig.tick();
        rig.speak();
        // The end, and nothing more.
        assert_eq!(drain(&mut a), [Vec::<u8>::new()]);
        assert_eq!(drain(&mut b), [Vec::<u8>::new()]);
        assert!(drain(&mut c).is_empty());
    }

    fn whisper(server: u64, name: &str) -> Option<Going> {
        let target = Target::Person {
            id: 7,
            uid: name.into(),
        };
        Some(Going {
            server,
            target: Arc::new(target),
        })
    }

    /// What arrived: for whom, or `None` for the channel, and whether it is voice or an end.
    fn arrived(voice: &mut mpsc::Receiver<Voice>) -> Vec<(Option<String>, bool)> {
        let mut all: Vec<_> = std::iter::from_fn(|| voice.try_recv().ok())
            .map(|voice| {
                let to = voice.to.map(|to| match &*to {
                    Target::Person { uid, .. } => uid.clone(),
                    other => format!("{other:?}"),
                });
                (to, !voice.data.is_empty())
            })
            .collect();
        all.dedup();
        all
    }

    fn to(name: &str) -> Option<String> {
        Some(name.into())
    }

    #[test]
    fn a_whisper_reaches_them_alone_down_to_its_last_word() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (_a, mut a) = rig.line(1);
        let (_b, mut b) = rig.line(2);
        let start = Instant::now();
        rig.speak_at(start);
        rig.speak_at(start);
        arrived(&mut a);
        arrived(&mut b);
        rig.core.whisper.set(whisper(1, "mara"), None);
        rig.speak_at(start);
        rig.speak_at(start);
        assert_eq!(arrived(&mut a), [(None, false), (to("mara"), true)]);
        // The other server, where you are unmuted too, hears that you stopped and no more.
        assert_eq!(arrived(&mut b), [(None, false)]);
        // Let go: what is still on its way was said to them.
        rig.core.whisper.set(None, None);
        for at in [Duration::ZERO, HINDSIGHT / 2, HINDSIGHT - TICK] {
            rig.speak_at(start + at);
            assert_eq!(arrived(&mut a), [(to("mara"), true)], "{at:?}");
            assert_eq!(arrived(&mut b), []);
        }
        rig.speak_at(start + HINDSIGHT);
        rig.speak_at(start + HINDSIGHT);
        assert_eq!(arrived(&mut a), [(to("mara"), false), (None, true)]);
        assert_eq!(arrived(&mut b), [(None, true)]);
    }

    #[test]
    fn a_whisper_opens_push_to_talk_and_its_tail_stays_with_them() {
        let release = 2 * HINDSIGHT;
        let mut rig = rig(crate::transmission::Settings {
            mode: crate::transmission::Mode::PushToTalk,
            ptt_release_ms: release.as_millis() as u16,
            ..Default::default()
        });
        let (_a, mut a) = rig.line(1);
        let start = Instant::now();
        rig.speak_at(start);
        assert_eq!(arrived(&mut a), [], "no key is held");
        rig.core.whisper.set(whisper(1, "mara"), None);
        rig.core.tick(start).unwrap();
        rig.speak_at(start);
        rig.speak_at(start);
        assert_eq!(arrived(&mut a), [(to("mara"), true)]);
        rig.core.whisper.set(None, None);
        rig.speak_at(start + TICK);
        rig.speak_at(start + release);
        rig.speak_at(start + release + 2 * TICK);
        rig.speak_at(start + release + 3 * TICK);
        assert_eq!(
            arrived(&mut a),
            [(to("mara"), true), (to("mara"), false)],
            "the channel hears none of it"
        );
    }

    #[test]
    fn a_whisper_nobody_can_get_is_said_to_nobody() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (_a, mut a) = rig.line(1);
        let (_b, mut b) = rig.line(2);
        let start = Instant::now();
        rig.speak_at(start);
        rig.speak_at(start);
        arrived(&mut a);
        arrived(&mut b);
        for server in [0, 1] {
            let target = Arc::new(Target::Nobody);
            rig.core.whisper.set(Some(Going { server, target }), None);
            for tick in 0..5 {
                rig.speak_at(start + tick * TICK);
            }
            let (to_a, to_b) = (arrived(&mut a), arrived(&mut b));
            assert!(to_a.iter().chain(&to_b).all(|(_, voice)| !voice));
        }
    }

    #[test]
    fn from_one_whisper_to_the_next_the_last_words_go_to_neither() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (_a, mut a) = rig.line(1);
        let start = Instant::now();
        rig.speak_at(start);
        rig.core.whisper.set(whisper(1, "mara"), None);
        let later = start + HINDSIGHT;
        rig.speak_at(later);
        rig.speak_at(later);
        arrived(&mut a);
        rig.core.whisper.set(whisper(1, "theo"), None);
        rig.speak_at(later);
        rig.speak_at(later + HINDSIGHT - TICK);
        assert_eq!(arrived(&mut a), [(to("mara"), false)]);
        rig.speak_at(later + HINDSIGHT);
        assert_eq!(arrived(&mut a), [(to("theo"), true)]);
    }

    #[test]
    fn a_channel_that_keeps_you_quiet_doesnt_keep_a_whisper_in() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (line, mut a) = rig.line(1);
        line.can_send.store(false, Ordering::Release);
        rig.speak();
        rig.speak();
        assert_eq!(arrived(&mut a), []);
        rig.core.whisper.set(whisper(1, "mara"), None);
        rig.speak();
        rig.speak();
        rig.speak();
        assert_eq!(arrived(&mut a), [(to("mara"), true)]);
        // Muted, it does.
        line.can_whisper.store(false, Ordering::Release);
        rig.speak();
        rig.speak();
        assert_eq!(arrived(&mut a), [(to("mara"), false)]);
    }

    #[test]
    fn each_server_gets_the_codec_of_its_own_channel() {
        let mut rig = rig(crate::transmission::Settings::default());
        let (a, mut va) = rig.line(1);
        let (b, mut vb) = rig.line(2);
        *lock(&a.codec) = (CodecType::OpusMusic, 10);
        *lock(&b.codec) = (CodecType::OpusVoice, 3);
        rig.speak();
        rig.speak();
        let sent = |voice: &mut mpsc::Receiver<Voice>| -> Vec<Voice> {
            std::iter::from_fn(|| voice.try_recv().ok()).collect()
        };
        let (to_a, to_b) = (sent(&mut va), sent(&mut vb));
        assert!(!to_a.is_empty() && to_a.len() == to_b.len());
        assert!(to_a.iter().all(|v| v.codec == CodecType::OpusMusic));
        assert!(to_b.iter().all(|v| v.codec == CodecType::OpusVoice));
        let size = |sent: &[Voice]| sent.iter().map(|v| v.data.len()).sum::<usize>();
        assert!(size(&to_a) > size(&to_b), "the higher quality costs more");
        // You move to a voice channel on one: only what you say there is cut in two.
        *lock(&a.codec) = (CodecType::OpusVoice, 7);
        rig.speak();
        let (to_a, to_b) = (sent(&mut va), sent(&mut vb));
        assert!(to_a[0].data.is_empty() && to_a.len() > 1);
        assert!(to_b.iter().all(|v| !v.data.is_empty()));
    }
}
