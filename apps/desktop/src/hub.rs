//! One set of audio devices shared by every server connection.
//!
//! Each server keeps its own decoders behind a [`Link`]. The hub sums everything you haven't
//! deafened into the one playback device. Your microphone goes to every server you are unmuted
//! on, whichever is on screen, each through an encoder of its own; the sound of the streams you
//! watch belongs to the server on screen. It opens with the first connection and closes with
//! the last.
//!
//! Losing a device never ends a connection. With none chosen, the hub follows the system's
//! default device; it also plays through that while a chosen one is unplugged, and goes back to
//! it once it returns. Without a microphone you still hear everyone; with nothing to play
//! through it keeps everyone connected and tries again until a device works. Each server reads
//! the outcome from [`Link::devices`].
//!
//! Devices are found and opened on a thread of their own ([`Opener`](devices::Opener)) while
//! those that run play on, so moving from one to the other leaves no gap.

#[path = "hub/core.rs"]
mod core;
#[path = "hub/devices.rs"]
mod devices;
#[path = "hub/lines.rs"]
mod lines;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use tokio::sync::mpsc;
use tsclientlib::{ClientId, audio::AudioHandler};
use tsproto_packets::packets::{AudioData, CodecType, InAudioBuf};

use crate::audio::{Chime, DeviceChoice};
use crate::profiler::{self, Category};
use crate::whisper::Target;

use devices::Device;
pub use devices::{Foreground, Open, Problem, Retune, Trouble};
pub use lines::Talked;
use lines::{KnownLevels, Line, TalkCount};

/// Half a second of 20 ms frames, so a stalled connection drops audio rather than grows memory.
const VOICE_BACKLOG: usize = 25;

const TICK: Duration = Duration::from_millis(10);

/// How often to try again with no working device.
const RETRY: Duration = Duration::from_millis(1500);

/// Devices that fail again this soon after opening wait before the next try, so a fault that
/// opening can't fix doesn't spin.
const SETTLE: Duration = Duration::from_secs(3);

/// How often to look for a chosen device to come back while another stands in, and at which
/// device is the system's default while that is followed.
const LOOK_BACK: Duration = Duration::from_secs(2);

/// How long things take to settle once a device goes or comes: the system still lists one that
/// is gone, a headset goes and comes in two parts, and only then another device is the default.
/// Until then what is wrong isn't worth telling, as it may be something else, or nothing, a
/// moment later.
const SETTLING: Duration = Duration::from_secs(2);

/// How often to try again meanwhile.
const SOON: Duration = Duration::from_millis(250);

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

/// The devices as they are now, which every server shares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    pub ends: Ends,
    pub trouble: Option<Trouble>,
}

/// Whether there is a microphone, and something to play through. The servers show others what
/// is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ends {
    pub microphone: bool,
    pub output: bool,
}

impl Default for Ends {
    /// Nothing is known to be missing.
    fn default() -> Self {
        Self {
            microphone: true,
            output: true,
        }
    }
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

#[derive(Default)]
struct Shared {
    lines: Mutex<Vec<Arc<Line>>>,
    devices: Mutex<Devices>,
    /// Where voices play now: the chosen output, or its stand-in while that is gone.
    output: Mutex<Option<DeviceChoice>>,
    level: AtomicU32,
    transmitting: AtomicBool,
    buffer_bytes: AtomicUsize,
    /// Sounds on their way to the device, already at their final volume.
    sounds: Mutex<Vec<Chime>>,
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
    /// The window shows how loud your voice is.
    measure_voice: AtomicBool,
    /// The loudest it was since the window last asked, in hundredths of a dB above -200 dBFS;
    /// zero when nothing came since.
    voice_level: AtomicU32,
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
        /// More than the device plays at once anyway, should it stop taking them.
        const PENDING: usize = 8;
        if let Ok(device) = self.device.try_lock()
            && let Some(device) = device.as_ref()
        {
            let mut sounds = lock(&device.shared.sounds);
            // Ten people moved together are ten times the same news, and leave room for the rest.
            let known = !chime.urgent && sounds.iter().any(|due| due.id == chime.id);
            if sounds.len() < PENDING && !known {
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

    /// Whether to measure your voice, heard by a server or not.
    pub fn measure_voice(&self, on: bool) {
        self.measure_voice.store(on, Ordering::Release);
    }

    /// The loudest your voice was since this was last asked, in dBFS and as the voice gate gets
    /// it; `None` when nothing came since.
    pub fn voice_level(&self) -> Option<f32> {
        let level = self.voice_level.swap(0, Ordering::AcqRel);
        (level > 0).then(|| level as f32 / 100.0 - 200.0)
    }

    fn note_voice_level(&self, db: f64) {
        let level = ((db + 200.0) * 100.0).clamp(1.0, 30_000.0) as u32;
        self.voice_level.fetch_max(level, Ordering::AcqRel);
    }

    #[cfg(test)]
    pub fn speak_at(&self, db: f64) -> bool {
        self.note_voice_level(db);
        self.measure_voice.load(Ordering::Acquire)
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

    /// The devices as they are right now, with what's wrong with them. Every server shares this.
    pub fn devices(&self) -> Devices {
        lock(&self.shared.devices).clone()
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

#[cfg(test)]
#[path = "hub/tests.rs"]
mod tests;
