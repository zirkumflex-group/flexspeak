//! One server's voices in the mix: who talks, how loud each is, and what is still to be played.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use flexspeak_leveler::Leveler;
use tokio::sync::mpsc;
use tsclientlib::ClientId;
use tsclientlib::audio::AudioHandler;
use tsproto_packets::packets::{CodecType, InAudioBuf};

use super::core::Route;
use super::{HINDSIGHT, Playback, SessionId, VOICE_BACKLOG, Voice, lock};
use crate::audio::{Spoken, VoiceEncoder};
use crate::whisper::Target;

/// How loud people were when they were last heard while evened out, by [`Playback::who`], the
/// latest last. For the next time they talk: after they reconnect, or you do, or the app
/// restarts, they have another client id and start at the right volume all the same.
#[derive(Debug, Default)]
pub(super) struct KnownLevels(pub(super) Vec<(u64, f32)>);

impl KnownLevels {
    /// More people than anyone has heard lately.
    pub(super) const MOST: usize = 300;

    pub(super) fn of(&self, who: u64) -> Option<f32> {
        let known = self.0.iter().rev().find(|(other, _)| *other == who);
        known.map(|(_, level)| *level)
    }

    pub(super) fn keep(&mut self, who: u64, level: f32) {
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
pub(super) struct Talker {
    playback: Playback,
    pub(super) leveler: Leveler,
    speech: crate::streaming::duck::Speech,
}

impl Talker {
    /// Takes what came with their packet. Someone new on this client id starts over, from the
    /// level they had when they were last heard.
    pub(super) fn set(&mut self, playback: Playback, known: &Mutex<KnownLevels>) {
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
    pub(super) fn speaks(&mut self, stereo: &[f32]) -> bool {
        let volume = self.volume();
        !self.playback.bot && self.speech.hear(stereo, volume)
    }

    /// How they are played, for the log.
    pub(super) fn played(&self) -> crate::voice_levels::Played {
        crate::voice_levels::Played {
            volume: self.playback.gain,
            evened: self.playback.even_out.then(|| self.leveler.gain_db()),
            music: self.playback.music,
        }
    }

    /// What their decoded audio is multiplied by.
    pub(super) fn volume(&self) -> f32 {
        self.playback.gain * self.leveler.gain()
    }

    /// Their audio as decoded, on its way into the mix.
    pub(super) fn heard(&mut self, stereo: &mut [f32]) {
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
    pub(super) fn known(&self) -> Option<(u64, f32)> {
        self.playback.who.zip(self.leveler.settled())
    }
}

/// Your voice on its way to one server.
pub(super) struct Speech {
    pub(super) encoder: VoiceEncoder,
    /// The codec and quality the encoder was last given.
    applied: Option<(CodecType, u8)>,
    /// Since when you are heard there, with nothing said before then.
    open: Option<Instant>,
    /// Whom you are whispering to there; `None` while you talk to your channel.
    to: Option<Arc<Target>>,
    /// The empty packet that ends an utterance, while the server is still owed it, as its queue
    /// was full.
    pub(super) owed: Option<Voice>,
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
pub(super) struct Line {
    pub(super) id: u64,
    pub(super) incoming: Mutex<AudioHandler>,
    /// Everyone heard on this server so far. Locked after `incoming`.
    pub(super) talkers: Mutex<HashMap<ClientId, Talker>>,
    /// Shared by every line. Locked last.
    pub(super) known: Arc<Mutex<KnownLevels>>,
    /// Deafened or not connected: its voices are not played.
    pub(super) silent: AtomicBool,
    pub(super) can_send: AtomicBool,
    /// Whether a whisper gets out: a channel you may not talk in doesn't keep it in.
    pub(super) can_whisper: AtomicBool,
    /// Whether what you say goes to this server, as of the last tick.
    pub(super) heard: AtomicBool,
    pub(super) codec: Mutex<(CodecType, u8)>,
    /// How much of your voice this server says it is losing, in percent, while it says so.
    pub(super) loss: Mutex<Option<f32>>,
    /// Only the hub's thread uses it.
    pub(super) speech: Mutex<Speech>,
    pub(super) voice: mpsc::Sender<Voice>,
}

impl Line {
    /// Sets the encoder up for the channel you are in there and for what gets lost on the way.
    pub(super) fn adapt(&self, now: Instant) {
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
    pub(super) fn follow(&self, route: &Route, capturing: Option<Instant>, now: Instant) -> bool {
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
    pub(super) fn say(&self, spoken: &Spoken, now: Instant) {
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
    pub(super) fn finish(&self, speech: &mut Speech) {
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
    pub(super) fn settle(&self, speech: &mut Speech) -> bool {
        if let Some(end) = speech.owed.take()
            && let Err(refused) = self.voice.try_send(end)
            && !self.voice.is_closed()
        {
            speech.owed = Some(refused.into_inner());
        }
        speech.owed.is_none()
    }

    pub(super) fn hear(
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

impl Line {
    pub(super) fn new(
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

/// What you said, for the recap: how long your voice went out, how often you started, and the
/// longest you went on without a pause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Talked {
    pub ms: u64,
    pub phrases: u64,
    pub longest_ms: u64,
}

#[derive(Default)]
pub(super) struct TalkCount {
    pub(super) ms: AtomicU64,
    pub(super) phrases: AtomicU64,
    pub(super) longest_ms: AtomicU64,
}

/// What you are saying, from its first word to the first real pause. The voice gate closes
/// between sentences, so its openings alone would count one thought as five.
#[derive(Default)]
pub(super) struct Phrase {
    /// When it began, and when it was last heard.
    under_way: Option<(Instant, Instant)>,
}

impl Phrase {
    const PAUSE: Duration = Duration::from_millis(1500);
    const FRAME_MS: u64 = 20;

    /// Counts this many 20 ms frames of your voice, once however many servers hear them.
    pub(super) fn hear(&mut self, frames: u64, now: Instant, count: &TalkCount) {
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
