//! Voices on one connection: where yours goes, who is heard, and how each of them plays.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::Result;
use tsclientlib::{ClientId, Codec, Connection};
use tsproto_packets::packets::{AudioData, CodecType, InAudioBuf, OutPacket};

use super::{Listening, uid_key, uid_number};
use crate::hub::{self, Link};

/// A quiet gap longer than this makes the next whisper a new one.
pub(super) const WHISPER_GAP: Duration = Duration::from_secs(3);

/// The server's channels and people as a whisper needs them.
pub(super) fn whisper_nodes(
    state: &tsclientlib::data::Connection,
) -> (
    Vec<crate::whisper::ChannelNode>,
    Vec<crate::whisper::ClientNode>,
) {
    let channels = state.channels.values();
    let channels = channels.map(|channel| crate::whisper::ChannelNode {
        id: channel.id.0,
        parent: channel.parent.0,
        name: channel.name.clone(),
    });
    let clients = state.clients.values();
    let clients = clients.map(|client| crate::whisper::ClientNode {
        id: client.id.0,
        uid: client
            .uid
            .as_ref()
            .map_or_else(String::new, |uid| uid_key(&uid.0)),
        channel: client.channel.0,
        // The server works out who is in a group.
        ..Default::default()
    });
    (channels.collect(), clients.collect())
}

/// The IDs a whisper goes to on this server as it is now.
pub(super) fn resolve_whisper(
    state: &tsclientlib::data::Connection,
    target: &crate::whisper::Target,
) -> crate::whisper::Resolved {
    let (channels, clients) = whisper_nodes(state);
    crate::whisper::resolve(target, &channels, &clients, state.own_client.0)
}

/// Whether the server takes a whisper from you. Unlike your voice, it gets out of a channel you
/// may not talk in; the server checks the permission for it alone. Being away silences neither.
pub(super) fn can_whisper(state: &tsclientlib::data::Connection) -> bool {
    state.clients.get(&state.own_client).is_some_and(|own| {
        !own.input_muted
            && own.input_hardware_enabled
            && !own.output_muted
            && own.output_hardware_enabled
    })
}

/// Whether an earlier connection of yours goes by this name, as after a crash or a lost goodbye.
/// It does until the server gives up on it.
pub(super) fn held_by_yourself(state: &tsclientlib::data::Connection, name: &str) -> bool {
    let own = state.clients.get(&state.own_client);
    own.is_some_and(|own| {
        let mut others = state.clients.values().filter(|other| other.id != own.id);
        own.uid.is_some() && others.any(|other| other.uid == own.uid && other.name == name)
    })
}

/// Where your voice goes on this connection.
#[derive(Default)]
pub(super) struct Outgoing {
    /// The whisper last sent, with its IDs until the tree may have changed.
    whisper: Option<(Arc<crate::whisper::Target>, crate::whisper::Resolved)>,
    /// Whom the utterance under way goes to: your channel (`None`), or a whisper. `None` too
    /// while there is none.
    under_way: Option<Option<crate::whisper::Resolved>>,
}

impl Outgoing {
    pub(super) fn tree_changed(&mut self) {
        self.whisper = None;
    }

    /// The packets for one frame. One ends the utterance for those who no longer hear it, and
    /// there is none for a whisper nobody here gets: it never goes to the channel instead.
    pub(super) fn packets(
        &mut self,
        voice: &hub::Voice,
        resolve: impl Fn(&crate::whisper::Target) -> crate::whisper::Resolved,
    ) -> Vec<OutPacket> {
        let packet = |to: Option<&crate::whisper::Resolved>, data: &[u8]| {
            crate::whisper::voice_packet(to, voice.codec, data)
        };
        if voice.data.is_empty() {
            let to = self.under_way.take();
            return to.map(|to| packet(to.as_ref(), &[])).into_iter().collect();
        }
        let to = voice.to.as_ref().map(|target| {
            if self
                .whisper
                .as_ref()
                .is_none_or(|(known, _)| known != target)
            {
                self.whisper = Some((target.clone(), resolve(target)));
            }
            self.whisper.as_ref().expect("just resolved").1.clone()
        });
        let mut packets = Vec::new();
        if self.under_way.as_ref().is_some_and(|before| *before != to) {
            let before = self.under_way.take().expect("just seen");
            packets.push(packet(before.as_ref(), &[]));
        }
        if to.as_ref().is_none_or(|to| !to.is_empty()) {
            packets.push(packet(to.as_ref(), &voice.data));
            self.under_way = Some(to);
        }
        packets
    }
}

/// Who whispers to you, and who did last.
#[derive(Default)]
pub(super) struct Whisperers {
    pub(super) heard: BTreeMap<u16, Instant>,
    last: Option<u16>,
    reported: (BTreeSet<u16>, Option<u16>),
}

impl Whisperers {
    /// Someone counts as whispering through a pause this long.
    pub(super) const HOLD: Duration = Duration::from_secs(1);
    /// A shorter gap than this is one of the network's, inside what they say.
    const TURN: Duration = Duration::from_millis(300);

    pub(super) fn packet(&mut self, id: u16, now: Instant) {
        let before = self.heard.insert(id, now);
        if before.is_none_or(|at| now.saturating_duration_since(at) >= Self::TURN) {
            self.last = Some(id);
        }
    }

    /// Hands both to `send` when they differ from what was last delivered.
    pub(super) fn report(
        &mut self,
        now: Instant,
        send: impl FnOnce(BTreeSet<u16>, Option<u16>) -> bool,
    ) {
        self.heard
            .retain(|_, at| now.saturating_duration_since(*at) < Self::HOLD);
        let current: BTreeSet<u16> = self.heard.keys().copied().collect();
        if (&current, &self.last) != (&self.reported.0, &self.reported.1)
            && send(current.clone(), self.last)
        {
            self.reported = (current, self.last);
        }
    }
}

/// Who is heard right now. A client talks from its first voice packet until it sends the
/// empty end-of-speech packet, or until no packet arrived for [`Speakers::HOLD`].
#[derive(Debug, Default)]
pub(super) struct Speakers {
    heard: BTreeMap<u16, Instant>,
    reported: BTreeSet<u16>,
}

impl Speakers {
    /// Voice packets arrive every 20 ms; this rides out jitter without lingering after speech.
    pub(super) const HOLD: Duration = Duration::from_millis(300);

    pub(super) fn packet(&mut self, id: u16, end_of_speech: bool, now: Instant) {
        if end_of_speech {
            self.heard.remove(&id);
        } else {
            self.heard.insert(id, now);
        }
    }

    pub(super) fn clear(&mut self) {
        self.heard.clear();
    }

    /// Hands the talking set to `send` when it differs from the last one delivered; a failed
    /// send is retried on the next call.
    pub(super) fn report(&mut self, now: Instant, send: impl FnOnce(BTreeSet<u16>) -> bool) {
        self.heard
            .retain(|_, at| now.saturating_duration_since(*at) < Self::HOLD);
        if self.heard.len() == self.reported.len() && self.heard.keys().eq(self.reported.iter()) {
            return;
        }
        let talking: BTreeSet<u16> = self.heard.keys().copied().collect();
        if send(talking.clone()) {
            self.reported = talking;
        }
    }
}

/// Whether a voice is evened out: the setting is on, you left it on for them, and they are
/// not a music bot. Bots that encode their own audio send the music codec whatever the channel
/// is set to, while people's clients send the channel's codec; in a music channel everyone
/// does, so there the codec says nothing and the switch for each person decides.
pub(super) fn evened_out(
    setting: bool,
    person: bool,
    sent: CodecType,
    channel: Option<Codec>,
) -> bool {
    setting && person && !music_bot(sent, channel)
}

/// Whether the codec gives a music bot away, as [`evened_out`] has it.
pub(super) fn music_bot(sent: CodecType, channel: Option<Codec>) -> bool {
    sent == CodecType::OpusMusic && channel != Some(Codec::OpusMusic)
}

/// Whether the voice this client sends with that codec is a music bot's.
pub(super) fn from_music_bot(connection: &Connection, from: u16, sent: CodecType) -> bool {
    // Most voices aren't music, and need no look at the channel.
    sent == CodecType::OpusMusic
        && connection.get_state().is_ok_and(|state| {
            let client = state.clients.get(&ClientId(from));
            let channel = client.and_then(|client| state.channels.get(&client.channel));
            channel.is_some_and(|channel| music_bot(sent, Some(channel.codec)))
        })
}

/// Whether someone who was taken for a music bot, or wasn't, is one after this packet. A person
/// who leaves a music channel while talking sends one or two that look like a bot's; the next
/// one says otherwise. A packet without sound says nothing.
pub(super) fn still_music_bot(
    known: bool,
    silent: bool,
    sent: CodecType,
    looks_like_one: impl FnOnce() -> bool,
) -> bool {
    if silent {
        return known;
    }
    sent == CodecType::OpusMusic && (known || looks_like_one())
}

/// How the sender of this packet should play.
pub(super) fn sender_playback(
    connection: &Connection,
    listening: &Listening,
    packet: &InAudioBuf,
) -> hub::Playback {
    let (AudioData::S2C { from, codec, .. } | AudioData::S2CWhisper { from, codec, .. }) =
        packet.data().data()
    else {
        return hub::Playback::default();
    };
    let state = connection.get_state().ok();
    let client = state.and_then(|state| state.clients.get(&ClientId(*from)));
    let uid = client.and_then(|client| client.uid.as_ref());
    let person = {
        let people = listening.people.lock().unwrap();
        uid.filter(|_| !people.is_empty())
            .and_then(|uid| people.get(&uid_key(&uid.0)).copied())
            .unwrap_or_default()
    };
    let channel = client
        .and_then(|client| state?.channels.get(&client.channel))
        .map(|channel| channel.codec);
    hub::Playback {
        gain: person.gain(),
        music: *codec == CodecType::OpusMusic,
        bot: !person.even_out || music_bot(*codec, channel),
        even_out: evened_out(
            listening.even_out.load(Ordering::Relaxed),
            person.even_out,
            *codec,
            channel,
        ),
        who: uid.map(|uid| uid_number(&uid.0)),
    }
}

/// The codec to talk in where a channel has this one: nothing for TeamSpeak's older ones, which
/// Flexspeak can't speak.
fn voice_codec(codec: Codec) -> Option<CodecType> {
    match codec {
        Codec::OpusVoice => Some(CodecType::OpusVoice),
        Codec::OpusMusic => Some(CodecType::OpusMusic),
        _ => None,
    }
}

/// Whether the channel you are in doesn't let you talk, whatever your microphone is set to.
pub(super) fn silenced(state: &tsclientlib::data::Connection) -> bool {
    let Some(me) = state.clients.get(&state.own_client) else {
        return false;
    };
    let Some(channel) = state.channels.get(&me.channel) else {
        return false;
    };
    let needed = channel.needed_talk_power;
    voice_codec(channel.codec).is_none()
        || needed.is_some_and(|needed| !me.talk_power_granted && me.talk_power < needed)
}

/// Talks in the codec of the channel you are in. False where that is one Flexspeak can't speak,
/// so that nothing can be said or heard there.
pub(super) fn update_codec(connection: &Connection, link: &Link) -> Result<bool> {
    let state = connection.get_state()?;
    if let Some(client) = state.clients.get(&state.own_client)
        && let Some(channel) = state.channels.get(&client.channel)
    {
        let Some(codec) = voice_codec(channel.codec) else {
            return Ok(false);
        };
        link.set_codec(codec, channel.codec_quality.unwrap_or(7));
    }
    Ok(true)
}
