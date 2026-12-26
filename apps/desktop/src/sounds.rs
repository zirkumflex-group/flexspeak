//! The short sounds the app plays for events, and where each one comes from.
//!
//! Flexspeak's own sounds are generated in `audio.rs`. TeamSpeak's sounds are never shipped: they
//! are read from a TeamSpeak install on this computer, and the pack only appears if one exists.
//! TeamSpeak 6 has the newer ones and TeamSpeak 3 the ones for friends and blocked people; they
//! are spoken by the same voice, so with both installed the pack is made of both. TeamSpeak 3's
//! other sound packs are packs of their own (`packs.rs`).
//!
//! One pack plays every event. Which events have a sound is a switch per group and per sound.

mod packs;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::audio::{Cue, RATE, SoftCue, Voice, cue_samples, soft_samples};
use crate::contacts::Standing;
use packs::ListedPack;

/// Longer than any cue; anything beyond it isn't a notification sound.
const MAX_SECONDS: usize = 4;
/// How loud every pack plays, as [`loudness`] measures it: where most of TeamSpeak's files
/// already are, so the volume slider means the same whichever pack is chosen.
const LEVEL_DB: f32 = -14.0;
/// How far the volume slider reaches down from full, in even steps: every tenth is 4 dB.
const VOLUME_RANGE_DB: f32 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    MicOff,
    MicOn,
    Deafened,
    Undeafened,
    Poke,
    JoinedChannel,
    MovedChannel,
    ViewerJoined,
    ViewerLeft,
    WatchRequested,
    PersonJoinedChannel,
    PersonLeftChannel,
    PersonConnected,
    PersonDisconnected,
    PersonLostConnection,
    PersonMovedIn,
    PersonMovedOut,
    PersonKickedIntoChannel,
    PersonKickedFromChannel,
    PersonKickedFromServer,
    PersonBanned,
    Connected,
    Disconnected,
    ConnectionLost,
    Reconnected,
    StreamStarted,
    StreamStopped,
    Kicked,
    KickedFromChannel,
    Banned,
    PersonRecordingStarted,
    PersonRecordingStopped,
    TalkPowerGranted,
    TalkPowerRevoked,
    WhisperReceived,
    PrivateMessage,
    InsufficientPermissions,
    ServerGroupAssigned,
    ServerGroupRevoked,
    ChannelGroupChanged,
    PersonStreamStarted,
    PersonStreamStopped,
    FriendJoinedChannel,
    FriendLeftChannel,
    BlockedJoinedChannel,
    BlockedLeftChannel,
    TalkingWhileMuted,
}

impl Sound {
    pub const ALL: [Self; 47] = [
        Self::MicOff,
        Self::MicOn,
        Self::Deafened,
        Self::Undeafened,
        Self::TalkingWhileMuted,
        Self::Poke,
        Self::JoinedChannel,
        Self::MovedChannel,
        Self::PersonJoinedChannel,
        Self::PersonLeftChannel,
        Self::PersonConnected,
        Self::PersonDisconnected,
        Self::PersonLostConnection,
        Self::PersonMovedIn,
        Self::PersonMovedOut,
        Self::PersonKickedIntoChannel,
        Self::PersonKickedFromChannel,
        Self::PersonKickedFromServer,
        Self::PersonBanned,
        Self::FriendJoinedChannel,
        Self::FriendLeftChannel,
        Self::BlockedJoinedChannel,
        Self::BlockedLeftChannel,
        Self::StreamStarted,
        Self::StreamStopped,
        Self::PersonStreamStarted,
        Self::PersonStreamStopped,
        Self::ViewerJoined,
        Self::ViewerLeft,
        Self::WatchRequested,
        Self::Connected,
        Self::Disconnected,
        Self::ConnectionLost,
        Self::Reconnected,
        Self::Kicked,
        Self::KickedFromChannel,
        Self::Banned,
        Self::PersonRecordingStarted,
        Self::PersonRecordingStopped,
        Self::TalkPowerGranted,
        Self::TalkPowerRevoked,
        Self::WhisperReceived,
        Self::PrivateMessage,
        Self::InsufficientPermissions,
        Self::ServerGroupAssigned,
        Self::ServerGroupRevoked,
        Self::ChannelGroupChanged,
    ];

    /// The group it is switched on and off with in Settings.
    pub fn group(self) -> Group {
        match self {
            Self::MicOff
            | Self::MicOn
            | Self::Deafened
            | Self::Undeafened
            | Self::TalkingWhileMuted => Group::Controls,
            Self::JoinedChannel | Self::MovedChannel => Group::Channel,
            Self::PersonJoinedChannel
            | Self::PersonLeftChannel
            | Self::PersonConnected
            | Self::PersonDisconnected
            | Self::PersonLostConnection
            | Self::PersonMovedIn
            | Self::PersonMovedOut
            | Self::PersonKickedIntoChannel
            | Self::PersonKickedFromChannel
            | Self::PersonKickedFromServer
            | Self::PersonBanned
            | Self::PersonRecordingStarted
            | Self::PersonRecordingStopped => Group::People,
            Self::FriendJoinedChannel
            | Self::FriendLeftChannel
            | Self::BlockedJoinedChannel
            | Self::BlockedLeftChannel => Group::Contacts,
            Self::StreamStarted
            | Self::StreamStopped
            | Self::PersonStreamStarted
            | Self::PersonStreamStopped
            | Self::ViewerJoined
            | Self::ViewerLeft
            | Self::WatchRequested => Group::Streams,
            Self::Connected | Self::Disconnected | Self::ConnectionLost | Self::Reconnected => {
                Group::Connection
            }
            Self::Poke | Self::WhisperReceived | Self::PrivateMessage => Group::Messages,
            Self::Kicked
            | Self::KickedFromChannel
            | Self::Banned
            | Self::TalkPowerGranted
            | Self::TalkPowerRevoked
            | Self::InsufficientPermissions
            | Self::ServerGroupAssigned
            | Self::ServerGroupRevoked
            | Self::ChannelGroupChanged => Group::Moderation,
        }
    }

    /// Whom it is for, where that is somebody you marked and nobody else.
    fn about(self) -> Option<Standing> {
        match self {
            Self::FriendJoinedChannel | Self::FriendLeftChannel => Some(Standing::Friend),
            Self::BlockedJoinedChannel | Self::BlockedLeftChannel => Some(Standing::Blocked),
            _ => None,
        }
    }

    /// This having been done by somebody you marked, or by anyone else.
    pub fn by(self, standing: Option<Standing>) -> Heard {
        Heard {
            sound: self,
            by: standing,
        }
    }

    /// Whether it stays silent until you switch it on yourself. Any other plays until you switch
    /// it off.
    fn on_request(self) -> bool {
        matches!(self, Self::TalkingWhileMuted)
    }

    /// The older sound this one took its choice from in settings files written when every
    /// sound chose its own pack. Only reading those files uses it.
    fn follows(self) -> Option<Self> {
        match self {
            Self::PersonRecordingStarted => Some(Self::PersonJoinedChannel),
            Self::PersonRecordingStopped => Some(Self::PersonLeftChannel),
            Self::TalkPowerGranted => Some(Self::MicOn),
            Self::TalkPowerRevoked => Some(Self::MicOff),
            Self::WhisperReceived => Some(Self::Poke),
            Self::PrivateMessage => Some(Self::Poke),
            Self::InsufficientPermissions => Some(Self::Poke),
            Self::ServerGroupAssigned => Some(Self::Poke),
            Self::ServerGroupRevoked => Some(Self::Poke),
            Self::ChannelGroupChanged => Some(Self::Poke),
            Self::PersonConnected | Self::PersonMovedIn | Self::PersonKickedIntoChannel => {
                Some(Self::PersonJoinedChannel)
            }
            Self::PersonDisconnected
            | Self::PersonLostConnection
            | Self::PersonMovedOut
            | Self::PersonKickedFromChannel
            | Self::PersonKickedFromServer
            | Self::PersonBanned => Some(Self::PersonLeftChannel),
            Self::KickedFromChannel => Some(Self::Kicked),
            Self::PersonStreamStarted => Some(Self::StreamStarted),
            Self::PersonStreamStopped => Some(Self::StreamStopped),
            Self::FriendJoinedChannel | Self::BlockedJoinedChannel => {
                Some(Self::PersonJoinedChannel)
            }
            Self::FriendLeftChannel | Self::BlockedLeftChannel => Some(Self::PersonLeftChannel),
            Self::TalkingWhileMuted => Some(Self::MicOff),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::MicOff => "Microphone muted",
            Self::MicOn => "Microphone unmuted",
            Self::Deafened => "Deafened",
            Self::Undeafened => "Undeafened",
            Self::Poke => "Poked",
            Self::JoinedChannel => "Joined a channel",
            Self::MovedChannel => "Moved to a channel",
            Self::ViewerJoined => "Someone joined your stream",
            Self::ViewerLeft => "Someone left your stream",
            Self::WatchRequested => "Someone asked to watch your stream",
            Self::PersonJoinedChannel => "Someone joined your channel",
            Self::PersonLeftChannel => "Someone left your channel",
            Self::Connected => "Connected",
            Self::Disconnected => "Disconnected",
            Self::ConnectionLost => "Connection lost",
            Self::Reconnected => "Reconnected",
            Self::StreamStarted => "You started sharing",
            Self::StreamStopped => "You stopped sharing",
            Self::Kicked => "Kicked from the server",
            Self::PersonConnected => "Someone connected to your channel",
            Self::PersonDisconnected => "Someone in your channel disconnected",
            Self::PersonLostConnection => "Someone in your channel lost connection",
            Self::PersonMovedIn => "Someone was moved into your channel",
            Self::PersonMovedOut => "Someone was moved out of your channel",
            Self::PersonKickedIntoChannel => "Someone was kicked into your channel",
            Self::PersonKickedFromChannel => "Someone was kicked from your channel",
            Self::PersonKickedFromServer => "Someone in your channel was kicked",
            Self::PersonBanned => "Someone in your channel was banned",
            Self::KickedFromChannel => "Kicked from the channel",
            Self::Banned => "Banned",
            Self::PersonRecordingStarted => "Someone in your channel started recording",
            Self::PersonRecordingStopped => "Someone in your channel stopped recording",
            Self::TalkPowerGranted => "You were given talk power",
            Self::TalkPowerRevoked => "Your talk power was taken away",
            Self::WhisperReceived => "Someone is whispering to you",
            Self::PrivateMessage => "Private message or mention while in the background",
            Self::InsufficientPermissions => "The server refused an action",
            Self::ServerGroupAssigned => "You were added to a server group",
            Self::ServerGroupRevoked => "You were removed from a server group",
            Self::ChannelGroupChanged => "Your channel group changed",
            Self::PersonStreamStarted => "Someone in your channel started sharing",
            Self::PersonStreamStopped => "Someone in your channel stopped sharing",
            Self::FriendJoinedChannel => "A friend joined your channel",
            Self::FriendLeftChannel => "A friend left your channel",
            Self::BlockedJoinedChannel => "Someone blocked joined your channel",
            Self::BlockedLeftChannel => "Someone blocked left your channel",
            Self::TalkingWhileMuted => "Talking while muted",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::MicOff => "sound-mic-off",
            Self::MicOn => "sound-mic-on",
            Self::Deafened => "sound-deafened",
            Self::Undeafened => "sound-undeafened",
            Self::Poke => "sound-poked",
            Self::JoinedChannel => "sound-joined",
            Self::MovedChannel => "sound-moved",
            Self::ViewerJoined => "sound-viewer-joined",
            Self::ViewerLeft => "sound-viewer-left",
            Self::WatchRequested => "sound-watch-request",
            Self::PersonJoinedChannel => "sound-person-joined",
            Self::PersonLeftChannel => "sound-person-left",
            Self::Connected => "sound-connected",
            Self::Disconnected => "sound-disconnected",
            Self::ConnectionLost => "sound-connection-lost",
            Self::Reconnected => "sound-reconnected",
            Self::StreamStarted => "sound-stream-started",
            Self::StreamStopped => "sound-stream-stopped",
            Self::Kicked => "sound-kicked",
            Self::PersonConnected => "sound-person-connected",
            Self::PersonDisconnected => "sound-person-disconnected",
            Self::PersonLostConnection => "sound-person-connection-lost",
            Self::PersonMovedIn => "sound-person-moved-in",
            Self::PersonMovedOut => "sound-person-moved-out",
            Self::PersonKickedIntoChannel => "sound-person-kicked-in",
            Self::PersonKickedFromChannel => "sound-person-kicked-channel",
            Self::PersonKickedFromServer => "sound-person-kicked-server",
            Self::PersonBanned => "sound-person-banned",
            Self::KickedFromChannel => "sound-kicked-channel",
            Self::Banned => "sound-banned",
            Self::PersonRecordingStarted => "sound-person-recording-started",
            Self::PersonRecordingStopped => "sound-person-recording-stopped",
            Self::TalkPowerGranted => "sound-talk-power-granted",
            Self::TalkPowerRevoked => "sound-talk-power-revoked",
            Self::WhisperReceived => "sound-whisper",
            Self::PrivateMessage => "sound-private-message",
            Self::InsufficientPermissions => "sound-denied",
            Self::ServerGroupAssigned => "sound-server-group-assigned",
            Self::ServerGroupRevoked => "sound-server-group-revoked",
            Self::ChannelGroupChanged => "sound-channel-group-changed",
            Self::PersonStreamStarted => "sound-person-stream-started",
            Self::PersonStreamStopped => "sound-person-stream-stopped",
            Self::FriendJoinedChannel => "sound-friend-joined",
            Self::FriendLeftChannel => "sound-friend-left",
            Self::BlockedJoinedChannel => "sound-blocked-joined",
            Self::BlockedLeftChannel => "sound-blocked-left",
            Self::TalkingWhileMuted => "sound-talking-muted",
        }
    }

    pub fn cue(self) -> Cue {
        match self {
            Self::MicOff => Cue::MicOff,
            Self::MicOn => Cue::MicOn,
            Self::Deafened => Cue::SoundOff,
            Self::Undeafened => Cue::SoundOn,
            Self::Poke => Cue::Poke,
            Self::JoinedChannel => Cue::Joined,
            Self::MovedChannel => Cue::Moved,
            Self::ViewerJoined | Self::PersonJoinedChannel => Cue::ViewerJoined,
            Self::ViewerLeft | Self::PersonLeftChannel | Self::StreamStopped => Cue::ViewerLeft,
            Self::Connected | Self::StreamStarted => Cue::Joined,
            Self::Disconnected | Self::ConnectionLost => Cue::SoundOff,
            Self::Reconnected => Cue::SoundOn,
            Self::Kicked | Self::Banned => Cue::Moved,
            Self::PersonRecordingStarted => Cue::Poke,
            Self::PersonRecordingStopped => Cue::ViewerLeft,
            Self::TalkPowerGranted => Cue::MicOn,
            Self::TalkPowerRevoked => Cue::MicOff,
            Self::WhisperReceived => Cue::ViewerJoined,
            Self::PrivateMessage => Cue::ViewerJoined,
            Self::WatchRequested => Cue::Poke,
            Self::InsufficientPermissions => Cue::SoundOff,
            Self::ServerGroupAssigned => Cue::ViewerJoined,
            Self::ServerGroupRevoked => Cue::ViewerLeft,
            Self::ChannelGroupChanged => Cue::Moved,
            Self::PersonConnected => Cue::ViewerJoined,
            Self::PersonDisconnected => Cue::ViewerLeft,
            Self::PersonLostConnection => Cue::ViewerLeft,
            Self::PersonMovedIn => Cue::ViewerJoined,
            Self::PersonMovedOut => Cue::ViewerLeft,
            Self::PersonKickedIntoChannel => Cue::ViewerJoined,
            Self::PersonKickedFromChannel => Cue::Moved,
            Self::PersonKickedFromServer => Cue::Moved,
            Self::PersonBanned => Cue::Moved,
            Self::KickedFromChannel => Cue::Moved,
            Self::PersonStreamStarted => Cue::StreamOn,
            Self::PersonStreamStopped => Cue::StreamOff,
            Self::FriendJoinedChannel => Cue::FriendJoined,
            Self::FriendLeftChannel => Cue::FriendLeft,
            Self::BlockedJoinedChannel => Cue::BlockedJoined,
            Self::BlockedLeftChannel => Cue::BlockedLeft,
            Self::TalkingWhileMuted => Cue::StillMuted,
        }
    }

    /// The Soft pack. The voice says what kind of action it is, the notes and rhythm which one.
    pub fn soft(self) -> SoftCue {
        let (voice, notes, step_ms, glide, gain): (Voice, &'static [u8], usize, f32, f32) =
            match self {
                Self::MicOff => (Voice::Wood, &[69, 64], 75, 0.0, 0.13),
                Self::MicOn => (Voice::Wood, &[64, 69], 75, 0.0, 0.13),
                Self::Deafened => (Voice::Hum, &[60], 0, -7.0, 0.12),
                Self::Undeafened => (Voice::Hum, &[53], 0, 7.0, 0.12),
                Self::Poke => (Voice::Bell, &[84, 84], 150, 0.0, 0.1),
                Self::JoinedChannel => (Voice::Felt, &[60, 72], 130, 0.0, 0.11),
                Self::MovedChannel => (Voice::Felt, &[72, 67, 72], 110, 0.0, 0.11),
                Self::PersonJoinedChannel => (Voice::Drop, &[74], 0, 5.0, 0.09),
                Self::PersonLeftChannel => (Voice::Drop, &[79], 0, -5.0, 0.09),
                Self::ViewerJoined => (Voice::Glass, &[83, 88], 100, 0.0, 0.07),
                Self::ViewerLeft => (Voice::Glass, &[88, 83], 100, 0.0, 0.07),
                Self::WatchRequested => (Voice::Glass, &[83, 88, 88], 100, 0.0, 0.07),
                Self::StreamStarted => (Voice::Glass, &[71, 76, 79, 83], 90, 0.0, 0.08),
                Self::StreamStopped => (Voice::Glass, &[83, 79, 76, 71], 90, 0.0, 0.08),
                Self::Connected => (Voice::Felt, &[60, 64, 67, 72], 120, 0.0, 0.11),
                Self::Disconnected => (Voice::Felt, &[72, 67, 64, 60], 140, 0.0, 0.11),
                Self::ConnectionLost => (Voice::Hum, &[63, 58], 220, 0.0, 0.12),
                Self::Reconnected => (Voice::Hum, &[58, 65], 180, 0.0, 0.12),
                Self::Kicked => (Voice::Wood, &[50, 50], 130, 0.0, 0.16),
                Self::PersonConnected => (Voice::Drop, &[74, 79], 90, 0.0, 0.09),
                Self::PersonDisconnected => (Voice::Drop, &[79, 74], 90, 0.0, 0.09),
                Self::PersonLostConnection => (Voice::Hum, &[67, 62], 180, 0.0, 0.09),
                Self::PersonMovedIn => (Voice::Felt, &[67, 72], 90, 0.0, 0.09),
                Self::PersonMovedOut => (Voice::Felt, &[72, 67], 90, 0.0, 0.09),
                Self::PersonKickedIntoChannel => (Voice::Wood, &[57, 62], 110, 0.0, 0.12),
                Self::PersonKickedFromChannel => (Voice::Wood, &[57, 57], 110, 0.0, 0.12),
                Self::PersonKickedFromServer => (Voice::Wood, &[55, 55], 130, 0.0, 0.12),
                Self::PersonBanned => (Voice::Wood, &[55, 52, 48], 140, 0.0, 0.12),
                Self::KickedFromChannel => (Voice::Wood, &[53, 53], 130, 0.0, 0.16),
                Self::Banned => (Voice::Wood, &[50, 47, 43], 170, 0.0, 0.16),
                Self::PersonRecordingStarted => (Voice::Bell, &[88, 88], 100, 0.0, 0.09),
                Self::PersonRecordingStopped => (Voice::Bell, &[88, 81], 100, 0.0, 0.07),
                Self::TalkPowerGranted => (Voice::Hum, &[60, 67], 130, 0.0, 0.11),
                Self::TalkPowerRevoked => (Voice::Hum, &[67, 60], 130, 0.0, 0.11),
                Self::WhisperReceived => (Voice::Glass, &[91], 0, -3.0, 0.07),
                Self::PrivateMessage => (Voice::Bell, &[79, 84], 110, 0.0, 0.09),
                Self::InsufficientPermissions => (Voice::Wood, &[45], 0, 0.0, 0.16),
                Self::ServerGroupAssigned => (Voice::Felt, &[72, 76, 79], 100, 0.0, 0.1),
                Self::ServerGroupRevoked => (Voice::Felt, &[79, 76, 72], 100, 0.0, 0.1),
                Self::ChannelGroupChanged => (Voice::Felt, &[76, 79, 76], 100, 0.0, 0.1),
                Self::PersonStreamStarted => (Voice::Glass, &[76, 83], 110, 0.0, 0.07),
                Self::PersonStreamStopped => (Voice::Glass, &[83, 76], 110, 0.0, 0.07),
                Self::FriendJoinedChannel => (Voice::Drop, &[74, 78, 86], 90, 0.0, 0.09),
                Self::FriendLeftChannel => (Voice::Drop, &[86, 78, 74], 90, 0.0, 0.09),
                Self::BlockedJoinedChannel => (Voice::Hum, &[55, 54], 140, 0.0, 0.12),
                Self::BlockedLeftChannel => (Voice::Hum, &[54, 55], 140, 0.0, 0.12),
                Self::TalkingWhileMuted => (Voice::Wood, &[62, 61], 95, 0.0, 0.1),
            };
        SoftCue {
            voice,
            notes,
            step_ms,
            glide,
            gain,
        }
    }

    /// Whether this answers something you just did, so it plays at once, in place of whatever
    /// was playing. Everything else waits its turn.
    pub fn urgent(self) -> bool {
        matches!(
            self,
            Self::MicOff
                | Self::MicOn
                | Self::Deafened
                | Self::Undeafened
                | Self::JoinedChannel
                | Self::Disconnected
        )
    }

    /// How far under the other sounds this one plays, in dB, whatever the pack. People come
    /// and go from a stream often, so their sounds are smaller than the news of it starting.
    fn under_db(self) -> f32 {
        match self {
            Self::ViewerJoined | Self::ViewerLeft => 6.0,
            _ => 0.0,
        }
    }

    /// TeamSpeak has no sound for people watching your stream. Its pack plays its own stream
    /// sounds for them, a little higher: "stream started" a whole tone up as someone arrives,
    /// "stream stopped" a semitone up as they leave, so both begin on the same note.
    fn stream_source(self) -> Option<(Self, f32)> {
        match self {
            Self::ViewerJoined => Some((Self::StreamStarted, 2_f32.powf(2.0 / 12.0))),
            Self::ViewerLeft => Some((Self::StreamStopped, 2_f32.powf(1.0 / 12.0))),
            _ => None,
        }
    }

    /// This event's file in TeamSpeak's sound folder, if TeamSpeak has a sound for it.
    fn file_name(self) -> Option<&'static str> {
        Some(match self {
            // TeamSpeak has no file for these; its pack plays Flexspeak's sound.
            Self::ViewerJoined | Self::ViewerLeft => return None,
            Self::WatchRequested => return None,
            Self::PrivateMessage => "chat_message_inbound.wav",
            Self::MicOff => "mic_muted.wav",
            Self::MicOn => "mic_activated.wav",
            Self::Deafened => "sound_muted.wav",
            Self::Undeafened => "sound_resumed.wav",
            Self::TalkingWhileMuted => "stop_talking.wav",
            Self::Poke => "you_were_poked.wav",
            Self::JoinedChannel => "channel_switched.wav",
            Self::MovedChannel => "you_were_moved.wav",
            Self::PersonJoinedChannel => "neutral_switched_tocurrentchannel.wav",
            Self::PersonLeftChannel => "neutral_switched_awayfromcurrentchannel.wav",
            Self::Connected | Self::Reconnected => "connected.wav",
            Self::Disconnected => "disconnected.wav",
            Self::ConnectionLost => "connection_lost.wav",
            // TeamSpeak plays these for anyone's stream, yours included.
            Self::StreamStarted | Self::PersonStreamStarted => "stream_started.wav",
            Self::StreamStopped | Self::PersonStreamStopped => "stream_stopped.wav",
            Self::Kicked => "you_kicked_server.wav",
            Self::PersonConnected => "neutral_connection_connected_currentchannel.wav",
            Self::PersonDisconnected => "neutral_connection_disconnected_currentchannel.wav",
            Self::PersonLostConnection => "neutral_connection_connectionlost_currentchannel.wav",
            Self::PersonMovedIn => "neutral_moved_tocurrentchannel.wav",
            Self::PersonMovedOut => "neutral_moved_awayfromcurrentchannel.wav",
            Self::PersonKickedIntoChannel => "neutral_kicked_channel_tocurrentchannel.wav",
            Self::PersonKickedFromChannel => "neutral_kicked_channel_awayfromcurrentchannel.wav",
            Self::PersonKickedFromServer => "neutral_kicked_server_currentchannel.wav",
            Self::PersonBanned => "neutral_banned_server_currentchannel.wav",
            Self::KickedFromChannel => "you_kicked_channel.wav",
            Self::Banned => "you_were_banned.wav",
            Self::PersonRecordingStarted => "neutral_recording_started_currentchannel.wav",
            Self::PersonRecordingStopped => "neutral_recording_stopped_currentchannel.wav",
            Self::TalkPowerGranted => "talkpower_granted.wav",
            Self::TalkPowerRevoked => "talkpower_revoked.wav",
            Self::WhisperReceived => "whisper_received.wav",
            Self::InsufficientPermissions => "insufficient_permissions.wav",
            Self::ServerGroupAssigned => "servergroup_assigned.wav",
            Self::ServerGroupRevoked => "servergroup_revoked.wav",
            Self::ChannelGroupChanged => "channelgroup_changed.wav",
            // Only TeamSpeak 3 has these.
            Self::FriendJoinedChannel => "friend_switched_tocurrentchannel.wav",
            Self::FriendLeftChannel => "friend_switched_awayfromcurrentchannel.wav",
            Self::BlockedJoinedChannel => "blocked_user_switched_tocurrentchannel.wav",
            Self::BlockedLeftChannel => "blocked_user_switched_awayfromcurrentchannel.wav",
        })
    }
}

/// Something that happened, and whether somebody you marked did it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heard {
    pub sound: Sound,
    pub by: Option<Standing>,
}

impl From<Sound> for Heard {
    fn from(sound: Sound) -> Self {
        sound.by(None)
    }
}

impl Heard {
    /// The sound in Settings this counts as, which is also what the packs without speech play.
    /// Coming and going is told apart by who it was; a kick, a ban or a lost connection stays
    /// what it is, since that says more.
    pub fn listed(self) -> Sound {
        let Some(standing) = self.by else {
            return self.sound;
        };
        match (self.sound, standing) {
            (
                Sound::PersonJoinedChannel
                | Sound::PersonConnected
                | Sound::PersonMovedIn
                | Sound::PersonKickedIntoChannel,
                Standing::Friend,
            ) => Sound::FriendJoinedChannel,
            (
                Sound::PersonJoinedChannel
                | Sound::PersonConnected
                | Sound::PersonMovedIn
                | Sound::PersonKickedIntoChannel,
                Standing::Blocked,
            ) => Sound::BlockedJoinedChannel,
            (
                Sound::PersonLeftChannel | Sound::PersonDisconnected | Sound::PersonMovedOut,
                Standing::Friend,
            ) => Sound::FriendLeftChannel,
            (
                Sound::PersonLeftChannel | Sound::PersonDisconnected | Sound::PersonMovedOut,
                Standing::Blocked,
            ) => Sound::BlockedLeftChannel,
            (sound, _) => sound,
        }
    }

    /// Tells one sound from another, so that only the same one again counts as a repeat.
    pub fn id(self) -> u16 {
        let by = match self.by {
            None => 0,
            Some(Standing::Friend) => 1,
            Some(Standing::Blocked) => 2,
        };
        self.sound as u16 | by << 8
    }

    /// TeamSpeak's files for this, the best one first. Its recordings say what happened, so
    /// somebody you marked being moved is never the one for joining.
    fn sources(self) -> Vec<Source> {
        if let Some((stream, _)) = self.sound.stream_source() {
            return stream
                .file_name()
                .map(|name| (name.into(), true))
                .into_iter()
                .collect();
        }
        let Some(name) = self.sound.file_name() else {
            return Vec::new();
        };
        let mut names = Vec::new();
        if let (Some(standing), Some(event)) = (self.by, name.strip_prefix("neutral_")) {
            names.push(format!("{}_{event}", recorded_as(standing)));
        }
        // Without its own recording, coming and going plays Flexspeak's sound for who it was.
        if self.listed() == self.sound {
            names.push(name.into());
        }
        if self.sound == Sound::WhisperReceived {
            // What TeamSpeak 3 calls it.
            names.push("whisper_notify.wav".into());
        }
        names.into_iter().map(|name| (name, false)).collect()
    }
}

/// What TeamSpeak's recordings call somebody you marked, in the names of their files.
fn recorded_as(standing: Standing) -> &'static str {
    match standing {
        Standing::Friend => "friend",
        Standing::Blocked => "blocked_user",
    }
}

/// One set of sounds, used for every event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Pack {
    #[default]
    Flexspeak,
    Soft,
    /// The one TeamSpeak itself plays unless told otherwise.
    TeamSpeak,
    /// Another of TeamSpeak 3's, by the name of its folder.
    Listed(String),
}

impl Pack {
    /// What brings this pack's sounds, as its recipes make them, to the level every pack plays
    /// at. One figure for the pack, so the differences made between its sounds stay.
    /// Files are levelled one by one as they are read.
    fn gain(&self) -> f32 {
        let db = match self {
            Self::Flexspeak => 6.5,
            Self::Soft => 13.2,
            Self::TeamSpeak | Self::Listed(_) => 0.0,
        };
        10_f32.powf(db / 20.0)
    }
}

/// The sound for an event from the chosen pack, before the volume. A pack of files plays
/// Flexspeak's sound for an event it has no file for, and TeamSpeak's for all of them while it
/// isn't installed.
pub fn samples(pack: &Pack, heard: impl Into<Heard>, bank: &Bank) -> Vec<f32> {
    let heard = heard.into();
    let sound = heard.listed();
    let (mut samples, made_by) = match bank.recording(pack, heard) {
        Some(samples) => (samples.to_vec(), Pack::TeamSpeak),
        None if *pack == Pack::Soft => (soft_samples(sound.soft()), Pack::Soft),
        None => (cue_samples(sound.cue()), Pack::Flexspeak),
    };
    let gain = made_by.gain() * 10_f32.powf(-sound.under_db() / 20.0);
    samples.iter_mut().for_each(|sample| *sample *= gain);
    samples
}

/// Events that are switched on and off together in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Controls,
    Channel,
    People,
    /// Your friends and blocked people, whom Settings lists only while they are marked.
    Contacts,
    Streams,
    Connection,
    Messages,
    Moderation,
}

impl Group {
    pub const ALL: [Self; 8] = [
        Self::Controls,
        Self::Channel,
        Self::People,
        Self::Contacts,
        Self::Streams,
        Self::Connection,
        Self::Messages,
        Self::Moderation,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Controls => "Your microphone and headphones",
            Self::Channel => "Changing channel",
            Self::People => "People in your channel",
            Self::Contacts => "Friends and blocked people",
            Self::Streams => "Streams",
            Self::Connection => "Connection",
            Self::Messages => "Pokes, whispers and private messages",
            Self::Moderation => "Kicks, bans and permissions",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Controls => "sounds-controls",
            Self::Channel => "sounds-channel",
            Self::People => "sounds-people",
            Self::Contacts => "sounds-contacts",
            Self::Streams => "sounds-streams",
            Self::Connection => "sounds-connection",
            Self::Messages => "sounds-messages",
            Self::Moderation => "sounds-moderation",
        }
    }

    pub fn sounds(self) -> impl Iterator<Item = Sound> {
        Sound::ALL
            .into_iter()
            .filter(move |sound| sound.group() == self)
    }
}

/// Which sounds play: one pack for all of them, and a switch for each group and each sound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Saved", into = "Saved")]
pub struct Settings {
    /// 0 to 100 in even steps of loudness, with 0 silent and 100 the sounds as they are.
    pub volume: u8,
    pub pack: Pack,
    /// Whole groups switched off. The switches inside one are kept for when it comes back, and
    /// a sound added to it later is off with the rest.
    off_groups: BTreeSet<Group>,
    /// Single sounds switched off.
    off: BTreeSet<Sound>,
    /// Sounds switched on of those that only play then ([`Sound::on_request`]).
    on: BTreeSet<Sound>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // Full volume is far louder than a sound over a call should be.
            volume: 50,
            pack: Pack::default(),
            off_groups: BTreeSet::new(),
            off: BTreeSet::new(),
            on: BTreeSet::new(),
        }
    }
}

impl Settings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// What the volume multiplies every sound by.
    pub fn gain(&self) -> f32 {
        if self.volume == 0 {
            return 0.0;
        }
        let below_full = 1.0 - f32::from(self.volume.min(100)) / 100.0;
        10_f32.powf(-VOLUME_RANGE_DB * below_full / 20.0)
    }

    /// The volume that sounds the same as an old one, from when the slider was a plain
    /// percentage and the packs weren't yet equally loud.
    fn volume_from(percent: u8, pack: &Pack) -> u8 {
        if percent == 0 {
            return 0;
        }
        let gain = f32::from(percent.min(100)) / 100.0 / pack.gain();
        let volume = 100.0 * (1.0 + 20.0 * gain.log10() / VOLUME_RANGE_DB);
        volume.round().clamp(1.0, 100.0) as u8
    }

    /// Whether this event makes a sound: its group is on, and so is it.
    pub fn plays(&self, sound: Sound) -> bool {
        self.group_on(sound.group()) && self.sound_on(sound)
    }

    pub fn group_on(&self, group: Group) -> bool {
        !self.off_groups.contains(&group)
    }

    /// The sound's own switch, which only counts while its group is on.
    pub fn sound_on(&self, sound: Sound) -> bool {
        if sound.on_request() {
            self.on.contains(&sound)
        } else {
            !self.off.contains(&sound)
        }
    }

    pub fn set_group(&mut self, group: Group, on: bool) {
        if on {
            self.off_groups.remove(&group);
        } else {
            self.off_groups.insert(group);
        }
    }

    pub fn set_sound(&mut self, sound: Sound, on: bool) {
        // Each list has only what isn't as at first.
        let (changed, list) = if sound.on_request() {
            (on, &mut self.on)
        } else {
            (!on, &mut self.off)
        };
        if changed {
            list.insert(sound);
        } else {
            list.remove(&sound);
        }
    }
}

/// What a sound was set to when each one chose its own pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Legacy {
    Flexspeak,
    Soft,
    TeamSpeak,
    Off,
}

/// A pack as the file names it: one of TeamSpeak 3's others is TeamSpeak's with a folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedPack {
    #[default]
    Flexspeak,
    Soft,
    TeamSpeak,
    /// One from a later version, which plays as Flexspeak's own.
    #[serde(other, skip_serializing)]
    Unknown,
}

impl SavedPack {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The settings as written to the file, by this version or an older one.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Saved {
    #[serde(skip_serializing_if = "Option::is_none")]
    volume: Option<u8>,
    /// From when the volume was a plain percentage of full scale.
    #[serde(skip_serializing)]
    volume_percent: Option<u8>,
    #[serde(skip_serializing_if = "SavedPack::is_default")]
    pack: SavedPack,
    /// The folder of the pack chosen from TeamSpeak 3's others. It was the path of TeamSpeak's
    /// sounds once, and versions since then have passed over it: they play TeamSpeak's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    #[serde(deserialize_with = "known", skip_serializing_if = "BTreeSet::is_empty")]
    off_groups: BTreeSet<Group>,
    #[serde(deserialize_with = "known", skip_serializing_if = "BTreeSet::is_empty")]
    off: BTreeSet<Sound>,
    /// Those that stay silent until they are asked for. Build 182 played them unless they were in
    /// `off`, so what it wrote says nothing about whether anybody wants them.
    #[serde(deserialize_with = "known", skip_serializing_if = "BTreeSet::is_empty")]
    on: BTreeSet<Sound>,
    /// From when each sound chose its own pack, or none.
    #[serde(skip_serializing)]
    sources: BTreeMap<Sound, Legacy>,
}

/// The values in a list that this version knows. One that a later version added must not cost
/// you all the other settings.
fn known<'de, D, T>(deserializer: D) -> Result<BTreeSet<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Ord,
{
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let known = |value| serde_json::from_value(value).ok();
    Ok(values.into_iter().filter_map(known).collect())
}

impl From<Settings> for Saved {
    fn from(settings: Settings) -> Self {
        let (pack, folder) = match settings.pack {
            Pack::Flexspeak => (SavedPack::Flexspeak, None),
            Pack::Soft => (SavedPack::Soft, None),
            Pack::TeamSpeak => (SavedPack::TeamSpeak, None),
            Pack::Listed(folder) => (SavedPack::TeamSpeak, Some(folder)),
        };
        Self {
            volume: Some(settings.volume),
            pack,
            folder,
            off_groups: settings.off_groups,
            off: settings.off,
            on: settings.on,
            ..Self::default()
        }
    }
}

impl From<Saved> for Settings {
    /// Per-sound packs become the one pack most sounds used, and the sounds that were off stay
    /// off: a group that was off entirely as the group, the rest one by one. An old volume
    /// becomes the one that sounds the same with that pack.
    fn from(saved: Saved) -> Self {
        let mut settings = Self::packed(&saved);
        settings.volume = match (saved.volume, saved.volume_percent) {
            (Some(volume), _) => volume.min(100),
            (None, Some(percent)) => Self::volume_from(percent, &settings.pack),
            (None, None) => Self::default().volume,
        };
        settings
    }
}

impl Settings {
    /// The pack and switches of a saved file, with the volume still to come.
    fn packed(saved: &Saved) -> Self {
        fn was(sources: &BTreeMap<Sound, Legacy>, sound: Sound) -> Legacy {
            sources.get(&sound).copied().unwrap_or_else(|| {
                sound
                    .follows()
                    .map_or(Legacy::Flexspeak, |older| was(sources, older))
            })
        }
        let folder = saved.folder.as_deref();
        let mut settings = Self {
            volume: Self::default().volume,
            pack: match saved.pack {
                SavedPack::Flexspeak | SavedPack::Unknown => Pack::Flexspeak,
                SavedPack::Soft => Pack::Soft,
                SavedPack::TeamSpeak => folder
                    .filter(|folder| !folder.is_empty() && !folder.contains(['/', '\\']))
                    .map_or(Pack::TeamSpeak, |folder| Pack::Listed(folder.to_owned())),
            },
            off_groups: saved.off_groups.clone(),
            off: saved.off.clone(),
            on: saved.on.clone(),
        };
        settings.off.retain(|sound| !sound.on_request());
        settings.on.retain(|sound| sound.on_request());
        if saved.sources.is_empty() {
            return settings;
        }
        let was = Sound::ALL.map(|sound| (sound, was(&saved.sources, sound)));
        // The last of equals wins, so a tie goes to the first pack there was.
        settings.pack = [
            (Legacy::TeamSpeak, Pack::TeamSpeak),
            (Legacy::Soft, Pack::Soft),
            (Legacy::Flexspeak, Pack::Flexspeak),
        ]
        .into_iter()
        .max_by_key(|(legacy, _)| was.iter().filter(|(_, choice)| choice == legacy).count())
        .map_or_else(Pack::default, |(_, pack)| pack);
        settings.off.extend(
            was.iter()
                .filter(|(sound, choice)| *choice == Legacy::Off && !sound.on_request())
                .map(|(sound, _)| *sound),
        );
        for group in Group::ALL {
            if group.sounds().all(|sound| !settings.sound_on(sound)) {
                settings.off_groups.insert(group);
                settings.off.retain(|sound| sound.group() != group);
            }
        }
        settings
    }
}

/// Where TeamSpeak keeps its sounds: TeamSpeak 6 first, then TeamSpeak 3. The macOS and Windows
/// locations of TeamSpeak 6 have been confirmed, and TeamSpeak 3's in Program Files.
fn install_folders() -> Vec<PathBuf> {
    const SOUNDS: &str = "html/client_ui/sound/default";
    let mut folders = Vec::new();
    if cfg!(target_os = "macos") {
        const APP: &str = "TeamSpeak.app/Contents/Resources";
        folders.push(Path::new("/Applications").join(APP).join(SOUNDS));
        folders.extend(env("HOME").map(|home| home.join("Applications").join(APP).join(SOUNDS)));
    } else if cfg!(windows) {
        folders.extend(env("LOCALAPPDATA").map(|dir| dir.join("Programs/TeamSpeak").join(SOUNDS)));
        folders.extend(env("ProgramFiles").map(|dir| dir.join("TeamSpeak").join(SOUNDS)));
    } else {
        folders.push(Path::new("/opt/teamspeak").join(SOUNDS));
        folders.extend(env("HOME").map(|home| home.join(".local/share/TeamSpeak").join(SOUNDS)));
    }
    folders.extend(installs_of_3().map(|install| install.join("sound/default")));
    folders
}

/// Where TeamSpeak 3 may be installed.
fn installs_of_3() -> impl Iterator<Item = PathBuf> {
    let installs = if cfg!(target_os = "macos") {
        vec!["/Applications/TeamSpeak 3 Client.app/Contents/SharedSupport".into()]
    } else if cfg!(windows) {
        ["ProgramFiles", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(env)
            .map(|dir| dir.join("TeamSpeak 3 Client"))
            .collect()
    } else {
        vec!["/opt/teamspeak3".into()]
    };
    installs.into_iter()
}

/// Where TeamSpeak 3 keeps its sound packs, each in a folder: the installs' own, then the
/// profile's, where the ones people download go.
fn pack_folders() -> Vec<PathBuf> {
    let profile = if cfg!(target_os = "macos") {
        env("HOME").map(|home| home.join("Library/Application Support/TeamSpeak 3"))
    } else if cfg!(windows) {
        env("APPDATA").map(|dir| dir.join("TS3Client"))
    } else {
        env("HOME").map(|home| home.join(".ts3client"))
    };
    installs_of_3()
        .chain(profile)
        .map(|folder| folder.join("sound"))
        .collect()
}

fn env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// The sounds TeamSpeak has on this computer, decoded at the app's sample rate.
#[derive(Debug, Default)]
pub struct Bank {
    /// Where the installs keep TeamSpeak's own, the one to look in first leading. Empty when
    /// TeamSpeak isn't installed.
    folders: Vec<PathBuf>,
    /// TeamSpeak 3's other packs.
    listed: Vec<ListedPack>,
    /// The sounds played so far. Each is read when it first plays: all of them take 10 MB, and
    /// the other packs use none.
    read: Mutex<HashMap<Source, Arc<[f32]>>>,
}

/// A file, and whether it is raised for viewers. Some events share one, which is kept once.
type Source = (String, bool);

impl Bank {
    /// Looks through the folders for them, which is for a thread that may wait. Empty when
    /// TeamSpeak isn't installed.
    pub fn installed() -> Self {
        Self {
            listed: packs::find(&pack_folders()),
            ..Self::from_folders(install_folders())
        }
    }

    /// The sounds in those of `folders` that have one that can be read.
    fn from_folders(mut folders: Vec<PathBuf>) -> Self {
        folders.retain(|folder| {
            Sound::ALL
                .iter()
                .filter_map(|sound| sound.file_name())
                .any(|name| read_wav(&folder.join(name)).is_some())
        });
        Self {
            folders,
            ..Self::default()
        }
    }

    /// One that offers TeamSpeak's own pack and these, by folder and name, with nothing in them:
    /// for a picture of what can be chosen.
    pub fn offering(packs: &[(&str, &str)]) -> Self {
        Self {
            folders: vec![PathBuf::new()],
            listed: packs
                .iter()
                .map(|(folder, title)| ListedPack::named(folder, title))
                .collect(),
            ..Self::default()
        }
    }

    #[cfg(test)]
    fn from_folder(folder: PathBuf) -> Self {
        Self::from_folders(vec![folder])
    }

    /// What a pack of files plays for something that happened. `None` for Flexspeak's own packs,
    /// and where the file is missing or can't be read, which only loses that sound.
    fn recording(&self, pack: &Pack, heard: Heard) -> Option<Arc<[f32]>> {
        match self.shown(pack) {
            Pack::Flexspeak | Pack::Soft => None,
            Pack::TeamSpeak => self.get(heard),
            Pack::Listed(folder) => {
                let pack = self.listed.iter().find(|pack| pack.folder == folder)?;
                pack.recordings(heard).into_iter().find_map(|file| {
                    let source = (file.to_string_lossy().into_owned(), false);
                    self.kept(source, || read_wav(&file).map(leveled))
                })
            }
        }
    }

    /// TeamSpeak's own sound, if its file can be read. Every sound comes out equally loud, and
    /// the viewer sounds are made from the stream sounds.
    pub fn get(&self, heard: impl Into<Heard>) -> Option<Arc<[f32]>> {
        let heard = heard.into();
        (heard.sources().into_iter()).find_map(|source| self.read(heard.sound, source))
    }

    fn read(&self, sound: Sound, source: Source) -> Option<Arc<[f32]>> {
        self.kept(source.clone(), || {
            let mut files = self.folders.iter().map(|folder| folder.join(&source.0));
            let raw = files.find_map(|file| read_wav(&file))?;
            Some(match sound.stream_source() {
                Some((_, higher)) => settled(leveled(resampled(&raw, higher))),
                None => leveled(raw),
            })
        })
    }

    /// A sound that has played before, or what `read` finds.
    fn kept(&self, source: Source, read: impl FnOnce() -> Option<Vec<f32>>) -> Option<Arc<[f32]>> {
        let mut kept = self.read.lock().unwrap();
        if let Some(samples) = kept.get(&source) {
            return Some(samples.clone());
        }
        let samples: Arc<[f32]> = read()?.into();
        kept.insert(source, samples.clone());
        Some(samples)
    }

    /// The packs there are to choose from, by name.
    pub fn packs(&self) -> Vec<(Pack, &str)> {
        let mut packs = vec![(Pack::Flexspeak, "Flexspeak"), (Pack::Soft, "Soft")];
        if !self.folders.is_empty() {
            packs.push((Pack::TeamSpeak, "TeamSpeak"));
        }
        let listed = self.listed.iter();
        packs.extend(listed.map(|pack| (Pack::Listed(pack.folder.clone()), pack.title.as_str())));
        packs
    }

    /// The pack that plays for a choice. One whose folder is gone stays chosen for when it is
    /// back, and TeamSpeak's own plays until then; without TeamSpeak, that is Flexspeak's.
    pub fn shown(&self, pack: &Pack) -> Pack {
        match pack {
            Pack::Listed(folder) if self.listed.iter().any(|pack| pack.folder == *folder) => {
                pack.clone()
            }
            Pack::TeamSpeak | Pack::Listed(_) if self.folders.is_empty() => Pack::Flexspeak,
            Pack::TeamSpeak | Pack::Listed(_) => Pack::TeamSpeak,
            Pack::Flexspeak | Pack::Soft => pack.clone(),
        }
    }

    /// No sounds of TeamSpeak's are on this computer.
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.listed.is_empty()
    }

    #[cfg(test)]
    pub fn with(sound: Sound, samples: Vec<f32>) -> Self {
        let source = Heard::from(sound).sources().remove(0);
        Self {
            folders: vec![PathBuf::new()],
            read: Mutex::new(HashMap::from([(source, samples.into())])),
            ..Self::default()
        }
    }
}

fn read_wav(file: &Path) -> Option<Vec<f32>> {
    /// More than [`MAX_SECONDS`] of any recording.
    const MOST: u64 = 4 << 20;
    decode(&read_start(file, MOST)?)
}

/// A file, or its first `most` bytes: the packs people download may hold anything.
fn read_start(file: &Path, most: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(file).ok()?;
    file.take(most).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// How loud a sound is to the ear, in dB: the level of its loudest fifth of a second, weighted
/// the way hearing is (the filter of ITU-R BS.1770, whose numbers are for 48 kHz).
fn loudness(samples: &[f32]) -> Option<f32> {
    const _: () = assert!(RATE == 48_000);
    let mut filter = flexspeak_leveler::K_WEIGHTING;
    let power: Vec<f64> = samples
        .iter()
        .map(|&sample| {
            let weighted = flexspeak_leveler::k_weighted(&mut filter, sample);
            weighted * weighted
        })
        .collect();
    let window = power.len().min(RATE / 5);
    let mut sum: f64 = power[..window].iter().sum();
    let mut loudest = sum;
    for at in window..power.len() {
        sum += power[at] - power[at - window];
        loudest = loudest.max(sum);
    }
    (loudest > 0.0).then(|| (10.0 * (loudest / window as f64).log10()) as f32)
}

/// A sound without the silence around it, at the loudness every sound is played at.
///
/// TeamSpeak's files differ by about 8 dB: the newer ones (streams, whispers) are much quieter
/// than the rest, and one volume slider can't suit both. The level is where most of its files
/// already are, so they stay as they were and the quiet ones come up to them.
fn leveled(mut samples: Vec<f32>) -> Vec<f32> {
    /// A file that is nearly silent stays quiet rather than becoming noise.
    const MOST_DB: f32 = 9.0;
    const PEAK: f32 = 0.9;
    /// What is kept before the sound and after it, faded so the cut isn't heard.
    const LEAD: usize = RATE / 200;
    const TAIL: usize = RATE * 3 / 100;
    let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    // The files end in a faint hiss rather than nothing, so silence is 40 dB under the peak.
    let audible = |sample: &f32| sample.abs() > peak * 0.01;
    let Some(first) = samples.iter().position(audible) else {
        return samples;
    };
    let last = samples.iter().rposition(audible).unwrap_or(first);
    samples.truncate((last + 1 + TAIL).min(samples.len()));
    for (index, sample) in samples[last + 1..].iter_mut().enumerate() {
        *sample *= 1.0 - (index + 1) as f32 / TAIL as f32;
    }
    let lead = first.min(LEAD);
    samples.drain(..first - lead);
    for (index, sample) in samples[..lead].iter_mut().enumerate() {
        *sample *= index as f32 / lead as f32;
    }
    let Some(loudness) = loudness(&samples) else {
        return samples;
    };
    let gain = 10_f32
        .powf((LEVEL_DB - loudness).min(MOST_DB) / 20.0)
        .min(PEAK / peak);
    samples.iter_mut().for_each(|sample| *sample *= gain);
    samples
}

/// The sound played `ratio` times as fast: higher by that much and shorter by the same, as a
/// recording sped up. A windowed-sinc filter takes out what would otherwise fold back down as
/// distortion.
fn resampled(samples: &[f32], ratio: f32) -> Vec<f32> {
    const WIDTH: isize = 24;
    let cutoff = 0.5 / ratio.max(1.0);
    // Both waves turn by the same angle from each sample to the next, so they are worked out
    // once per sound sample and turned from there: a tenth of the time.
    let turned = |(sin, cos): (f32, f32), (by_sin, by_cos): (f32, f32)| {
        (sin * by_cos - cos * by_sin, cos * by_cos + sin * by_sin)
    };
    let sinc_step = (std::f32::consts::TAU * cutoff).sin_cos();
    let window_step = (std::f32::consts::PI / WIDTH as f32).sin_cos();
    let length = (samples.len().saturating_sub(1) as f32 / ratio).ceil() as usize;
    (0..length)
        .map(|index| {
            let position = index as f32 * ratio;
            let centre = position as isize;
            let (mut sum, mut weights) = (0.0_f32, 0.0_f32);
            let first = centre - WIDTH + 1;
            let farthest = position - first as f32;
            let mut sinc_wave = (std::f32::consts::TAU * cutoff * farthest).sin_cos();
            let mut window_wave = (std::f32::consts::PI * farthest / WIDTH as f32).sin_cos();
            for at in first..=(centre + WIDTH) {
                let distance = position - at as f32;
                let x = std::f32::consts::TAU * cutoff * distance;
                let sinc = if x.abs() < 1e-3 { 1.0 } else { sinc_wave.0 / x };
                let window = 0.5 + 0.5 * window_wave.1;
                sinc_wave = turned(sinc_wave, sinc_step);
                window_wave = turned(window_wave, window_step);
                let Some(&sample) = usize::try_from(at).ok().and_then(|at| samples.get(at)) else {
                    continue;
                };
                sum += sample * sinc * window;
                weights += sinc * window;
            }
            if weights == 0.0 { 0.0 } else { sum / weights }
        })
        .collect()
}

/// A sound whose notes are left whole and whose room is cut short after them: once it has
/// fallen 20 dB from its loudest it dies away 50 dB a second faster, and it ends where that is
/// too quiet to hear, so it doesn't hold up the sound after it.
fn settled(samples: Vec<f32>) -> Vec<f32> {
    const WINDOW: usize = RATE / 100;
    const AFTER_DB: f32 = -20.0;
    const RATE_DB: f32 = 50.0;
    const FLOOR_DB: f32 = -45.0;
    let levels: Vec<f32> = samples
        .as_chunks::<WINDOW>()
        .0
        .iter()
        .map(|chunk| (chunk.iter().map(|s| s * s).sum::<f32>() / WINDOW as f32).sqrt())
        .collect();
    let Some(top) = levels.iter().copied().reduce(f32::max) else {
        return samples;
    };
    let loudest = levels.iter().position(|level| *level == top).unwrap_or(0);
    let threshold = top * 10_f32.powf(AFTER_DB / 20.0);
    let fallen = levels[loudest..]
        .iter()
        .position(|level| *level <= threshold)
        .map_or(levels.len(), |after| loudest + after);
    let start = (fallen * WINDOW).min(samples.len());
    let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    let mut out = samples;
    for (index, sample) in out[start..].iter_mut().enumerate() {
        *sample *= 10_f32.powf(-RATE_DB * index as f32 / RATE as f32 / 20.0);
    }
    let floor = peak * 10_f32.powf(FLOOR_DB / 20.0);
    let end = out[start..]
        .iter()
        .rposition(|sample| sample.abs() >= floor)
        .map_or(start, |last| start + last + 1);
    out.truncate(end);
    let fade = (RATE / 50).min(out.len() - start);
    let length = out.len();
    for (index, sample) in out[length - fade..].iter_mut().enumerate() {
        *sample *= 1.0 - (index + 1) as f32 / fade as f32;
    }
    out
}

/// PCM WAV to mono samples at the app's rate. `None` for anything else.
fn decode(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut format = None;
    let mut data = None;
    let mut at = 12;
    while let Some(header) = bytes.get(at..at + 8) {
        let size = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
        let start = at + 8;
        let end = start.saturating_add(size).min(bytes.len());
        let body = &bytes[start..end];
        match &header[..4] {
            b"fmt " => format = Some(body),
            b"data" => data = Some(body),
            _ => {}
        }
        at = start.saturating_add(size).saturating_add(size & 1);
    }
    let format = format?;
    let number = |at: usize| Some(u16::from_le_bytes(format.get(at..at + 2)?.try_into().ok()?));
    let channels = usize::from(number(2)?);
    let rate = u32::from_le_bytes(format.get(4..8)?.try_into().ok()?) as usize;
    if number(0)? != 1 || number(14)? != 16 || channels == 0 || rate == 0 {
        return None;
    }
    let frames: Vec<f32> = data?
        .chunks_exact(2 * channels)
        .take(rate.checked_mul(MAX_SECONDS)?)
        .map(|frame| {
            let sum: f32 = frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|sample| f32::from(i16::from_le_bytes(*sample)) / 32768.0)
                .sum();
            sum / channels as f32
        })
        .collect();
    if frames.is_empty() {
        return None;
    }
    let step = rate as f64 / RATE as f64;
    let length = (frames.len() as f64 / step) as usize;
    Some(
        (0..length)
            .map(|i| {
                let position = i as f64 * step;
                let first = position as usize;
                let next = frames.get(first + 1).copied().unwrap_or(frames[first]);
                frames[first] + (next - frames[first]) * (position - first as f64) as f32
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn wav(channels: u16, rate: u32, samples: &[i16]) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        out.extend(16_u32.to_le_bytes());
        out.extend(1_u16.to_le_bytes());
        out.extend(channels.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * u32::from(channels) * 2).to_le_bytes());
        out.extend((channels * 2).to_le_bytes());
        out.extend(16_u16.to_le_bytes());
        // A chunk to skip, of odd length, as the real files have.
        out.extend(b"LIST");
        out.extend(3_u32.to_le_bytes());
        out.extend(b"abc\0");
        out.extend(b"data");
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    #[test]
    fn wav_files_decode_to_mono_at_the_app_rate() {
        let same = decode(&wav(1, RATE as u32, &[16384, -16384])).unwrap();
        assert_eq!(same, [0.5, -0.5]);
        let stereo = decode(&wav(2, RATE as u32, &[16384, 0])).unwrap();
        assert_eq!(stereo, [0.25]);
        let slower = decode(&wav(1, 24_000, &[0, 16384])).unwrap();
        assert_eq!(slower.len(), 4, "doubled to reach the app's rate");
        assert!((slower[1] - 0.25).abs() < 1e-3, "interpolated");
    }

    #[test]
    fn anything_but_16_bit_pcm_wav_is_refused() {
        assert!(decode(b"not a wav").is_none());
        assert!(decode(b"RIFF\0\0\0\0WAVE").is_none());
        let mut float = wav(1, RATE as u32, &[1]);
        float[20] = 3;
        assert!(decode(&float).is_none());
        let truncated = wav(1, RATE as u32, &[1, 2, 3]);
        assert!(decode(&truncated[..truncated.len() - 7]).is_none_or(|s| s.len() < 3));
    }

    #[test]
    fn an_install_gives_only_the_sounds_it_can_read() {
        let folder = std::env::temp_dir().join(format!("flexspeak-sounds-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join(Sound::Poke.file_name().unwrap()),
            wav(1, RATE as u32, &[16384]),
        )
        .unwrap();
        std::fs::write(folder.join(Sound::MicOn.file_name().unwrap()), b"not a wav").unwrap();
        let bank = Bank::from_folder(folder.clone());

        assert_eq!(bank.get(Sound::Poke).map(|samples| samples.len()), Some(1));
        assert!(bank.get(Sound::MicOn).is_none(), "unreadable");
        assert!(bank.get(Sound::MicOff).is_none(), "missing");
        assert_eq!(bank.shown(&Pack::TeamSpeak), Pack::TeamSpeak);
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(bank.get(Sound::Poke).is_some(), "kept once it has played");
        let none = Bank::from_folder("/no/such/folder".into());
        assert!(none.is_empty());
        assert_eq!(none.shown(&Pack::TeamSpeak), Pack::Flexspeak);
        assert_eq!(none.shown(&Pack::Soft), Pack::Soft);
    }

    #[test]
    fn what_one_teamspeak_lacks_comes_from_the_other() {
        let root = std::env::temp_dir().join(format!("flexspeak-both-{}", std::process::id()));
        let (six, three) = (root.join("six"), root.join("three"));
        for folder in [&six, &three] {
            std::fs::create_dir_all(folder).unwrap();
        }
        wav_file(&six, Sound::PersonJoinedChannel, 600.0);
        wav_file(&three, Sound::PersonJoinedChannel, 900.0);
        wav_file(&three, Sound::FriendJoinedChannel, 1200.0);
        let both = Bank::from_folders(vec![root.join("gone"), six.clone(), three]);
        let heard = |bank: &Bank, sound| bank.get(sound).map(|samples| pitch(&samples).round());
        assert_eq!(both.folders.len(), 2);
        let anyone = heard(&both, Sound::PersonJoinedChannel).unwrap();
        assert!(
            (anyone - 600.0).abs() < 8.0,
            "the newer one's, not {anyone}"
        );
        let friend = heard(&both, Sound::FriendJoinedChannel).unwrap();
        assert!((friend - 1200.0).abs() < 8.0, "{friend}");
        // Without TeamSpeak 3 a friend is still told apart, by Flexspeak's own sound.
        let alone = Bank::from_folder(six);
        assert!(alone.get(Sound::FriendJoinedChannel).is_none());
        assert_eq!(
            samples(&Pack::TeamSpeak, Sound::FriendJoinedChannel, &alone),
            samples(&Pack::Flexspeak, Sound::FriendJoinedChannel, &alone)
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_coming_and_going_sounds_different_for_people_you_marked() {
        use Standing::{Blocked, Friend};
        for sound in Sound::ALL {
            assert_eq!(sound.by(None).listed(), sound);
        }
        for arrived in [
            Sound::PersonJoinedChannel,
            Sound::PersonConnected,
            Sound::PersonMovedIn,
            Sound::PersonKickedIntoChannel,
        ] {
            assert_eq!(
                arrived.by(Some(Friend)).listed(),
                Sound::FriendJoinedChannel
            );
            assert_eq!(
                arrived.by(Some(Blocked)).listed(),
                Sound::BlockedJoinedChannel
            );
        }
        for left in [
            Sound::PersonLeftChannel,
            Sound::PersonDisconnected,
            Sound::PersonMovedOut,
        ] {
            assert_eq!(left.by(Some(Friend)).listed(), Sound::FriendLeftChannel);
            assert_eq!(left.by(Some(Blocked)).listed(), Sound::BlockedLeftChannel);
        }
        for other in [
            Sound::PersonBanned,
            Sound::PersonLostConnection,
            Sound::PersonRecordingStarted,
        ] {
            assert_eq!(other.by(Some(Friend)).listed(), other);
        }
    }

    #[test]
    fn teamspeaks_recordings_say_what_happened_whoever_it_was() {
        let names = |sound: Sound, by| -> Vec<String> {
            (sound.by(by).sources().into_iter())
                .map(|(name, _)| name)
                .collect()
        };
        let friend = Some(Standing::Friend);
        let blocked = Some(Standing::Blocked);
        for (sound, event) in [
            (Sound::PersonJoinedChannel, "switched_tocurrentchannel"),
            (Sound::PersonLeftChannel, "switched_awayfromcurrentchannel"),
            (Sound::PersonMovedIn, "moved_tocurrentchannel"),
            (Sound::PersonMovedOut, "moved_awayfromcurrentchannel"),
            (
                Sound::PersonConnected,
                "connection_connected_currentchannel",
            ),
            (
                Sound::PersonDisconnected,
                "connection_disconnected_currentchannel",
            ),
            (
                Sound::PersonKickedIntoChannel,
                "kicked_channel_tocurrentchannel",
            ),
        ] {
            assert_eq!(names(sound, None), [format!("neutral_{event}.wav")]);
            assert_eq!(names(sound, friend), [format!("friend_{event}.wav")]);
            assert_eq!(names(sound, blocked), [format!("blocked_user_{event}.wav")]);
        }
        // These keep their own place in Settings, so without TeamSpeak 3 anyone's will do.
        for (sound, event) in [
            (
                Sound::PersonLostConnection,
                "connection_connectionlost_currentchannel",
            ),
            (
                Sound::PersonKickedFromChannel,
                "kicked_channel_awayfromcurrentchannel",
            ),
            (
                Sound::PersonKickedFromServer,
                "kicked_server_currentchannel",
            ),
            (Sound::PersonBanned, "banned_server_currentchannel"),
        ] {
            assert_eq!(names(sound, None), [format!("neutral_{event}.wav")]);
            assert_eq!(
                names(sound, friend),
                [
                    format!("friend_{event}.wav"),
                    format!("neutral_{event}.wav")
                ]
            );
        }
        assert_eq!(names(Sound::Poke, friend), ["you_were_poked.wav"]);
        assert_eq!(
            names(Sound::WhisperReceived, None),
            ["whisper_received.wav", "whisper_notify.wav"]
        );
        // One arriving as another is moved in is two sounds, not one repeated.
        assert_ne!(
            Sound::PersonMovedIn.by(friend).id(),
            Sound::PersonJoinedChannel.by(friend).id()
        );
        assert_ne!(
            Sound::PersonMovedIn.by(friend).id(),
            Sound::PersonMovedIn.by(blocked).id()
        );
    }

    /// Every recording the pack names is there, in the TeamSpeak installs of this computer.
    #[test]
    #[ignore = "needs TeamSpeak 3 and TeamSpeak 6 installed"]
    fn the_installed_teamspeaks_have_every_recording() {
        let bank = Bank::installed();
        for sound in Sound::ALL {
            for by in [None, Some(Standing::Friend), Some(Standing::Blocked)] {
                let sources = sound.by(by).sources();
                let Some(source) = sources.first() else {
                    assert_eq!(sound, Sound::WatchRequested);
                    continue;
                };
                // Nobody's recording is told apart by who it was.
                if by.is_some() && source.0.contains("recording") {
                    continue;
                }
                assert!(
                    bank.read(sound, source.clone()).is_some(),
                    "{sound:?} {by:?}: {}",
                    source.0
                );
            }
        }
    }

    fn tone(amplitude: f32, hertz: f32, length: usize) -> Vec<f32> {
        (0..length)
            .map(|i| amplitude * (std::f32::consts::TAU * hertz * i as f32 / RATE as f32).sin())
            .collect()
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |peak, s| peak.max(s.abs()))
    }

    #[test]
    fn teamspeak_sounds_all_come_out_equally_loud_and_without_silence() {
        let quiet = leveled(tone(0.1, 1000.0, RATE / 2));
        let loud = leveled(tone(0.7, 1000.0, RATE / 2));
        assert!((peak(&quiet) - peak(&loud)).abs() < 0.005);
        assert!(
            (loudness(&quiet).unwrap() + 14.0).abs() < 0.1,
            "{:?}",
            loudness(&quiet)
        );
        // To the ear a high note is louder than a lower one of the same size, so it gets less.
        assert!(peak(&leveled(tone(0.7, 4000.0, RATE / 2))) < peak(&loud) * 0.85);

        // TeamSpeak's stream sounds end in half a second of nothing, which would hold up the
        // next sound.
        let padded = [
            vec![0.0; RATE / 10],
            tone(0.3, 1000.0, RATE / 4),
            vec![0.0; RATE / 2],
        ]
        .concat();
        let trimmed = leveled(padded);
        assert!(
            trimmed.len() >= RATE / 4 && trimmed.len() < RATE / 4 + RATE / 20,
            "{}",
            trimmed.len()
        );

        // Nothing is raised without limit, pushed into clipping, or made out of silence.
        let faint = leveled(tone(0.001, 1000.0, RATE / 2));
        assert!(peak(&faint) < 0.003, "{}", peak(&faint));
        let mut click = vec![0.0; RATE / 2];
        click[100] = 0.5;
        assert!(peak(&leveled(click)) <= 0.9 + 1e-6);
        assert!(leveled(vec![0.0; 64]).iter().all(|sample| *sample == 0.0));
        assert!(leveled(Vec::new()).is_empty());
    }

    /// Cycles a second, from the crossings of zero going up.
    fn pitch(samples: &[f32]) -> f32 {
        let crossings = samples
            .windows(2)
            .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
            .count();
        crossings as f32 * RATE as f32 / samples.len() as f32
    }

    fn wav_file(folder: &Path, sound: Sound, hertz: f32) {
        let samples: Vec<i16> = tone(0.2, hertz, RATE / 2)
            .iter()
            .map(|sample| (sample * 32767.0) as i16)
            .collect();
        std::fs::write(
            folder.join(sound.file_name().unwrap()),
            wav(1, RATE as u32, &samples),
        )
        .unwrap();
    }

    #[test]
    fn viewers_hear_teamspeaks_stream_sounds_a_little_higher() {
        let folder = std::env::temp_dir().join(format!("flexspeak-viewers-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        wav_file(&folder, Sound::StreamStarted, 622.0);
        wav_file(&folder, Sound::StreamStopped, 659.0);
        let bank = Bank::from_folder(folder.clone());

        // TeamSpeak plays the same file whoever starts the stream.
        assert_eq!(
            bank.get(Sound::PersonStreamStarted),
            bank.get(Sound::StreamStarted)
        );
        // It has no sound for viewers, so they get its stream sounds raised.
        assert!(Sound::ViewerJoined.file_name().is_none());
        let joined = &bank.get(Sound::ViewerJoined).expect("from stream started");
        let left = &bank.get(Sound::ViewerLeft).expect("from stream stopped");
        let tone_up = 622.0 * 2_f32.powf(2.0 / 12.0);
        let semitone_up = 659.0 * 2_f32.powf(1.0 / 12.0);
        assert!((pitch(joined) - tone_up).abs() < 8.0, "{}", pitch(joined));
        assert!((pitch(left) - semitone_up).abs() < 8.0, "{}", pitch(left));
        // Shorter by as much as it is higher, and as loud as the rest before the volume.
        let stream = &bank.get(Sound::StreamStarted).unwrap();
        assert!(joined.len() < stream.len() * 9 / 10);
        assert!((loudness(joined).unwrap() - LEVEL_DB).abs() < 0.3);
        for viewer in [joined, left] {
            assert!(viewer[0].abs() < 0.01 && viewer[viewer.len() - 1].abs() < 0.01);
        }
        std::fs::remove_dir_all(&folder).unwrap();

        // Without the stream sound there is nothing to make it from.
        let folder = std::env::temp_dir().join(format!("flexspeak-viewer-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        wav_file(&folder, Sound::StreamStarted, 622.0);
        let bank = Bank::from_folder(folder.clone());
        assert!(bank.get(Sound::ViewerJoined).is_some());
        assert!(bank.get(Sound::ViewerLeft).is_none());
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(Bank::from_folder("/no/such/folder".into()).is_empty());
    }

    #[test]
    fn a_sped_up_sound_keeps_its_level_and_nothing_folds_back() {
        let sped = resampled(&tone(0.5, 1000.0, RATE / 2), 1.5);
        assert!((pitch(&sped) - 1500.0).abs() < 8.0, "{}", pitch(&sped));
        assert!((peak(&sped[100..sped.len() - 100]) - 0.5).abs() < 0.02);
        assert!(sped.len().abs_diff(RATE / 3) <= 1);
        // A tone above what the higher speed can hold is filtered out, not folded back down.
        let high = resampled(&tone(0.5, 20_000.0, RATE / 2), 1.5);
        assert!(peak(&high[100..high.len() - 100]) < 0.05, "{}", peak(&high));
    }

    #[test]
    fn the_room_is_cut_short_after_the_notes_and_the_notes_are_left_whole() {
        // A note, then a room ringing on 30 dB down for a second.
        let note = tone(0.5, 600.0, RATE / 4);
        let room: Vec<f32> = tone(0.016, 600.0, RATE)
            .iter()
            .enumerate()
            .map(|(index, sample)| sample * (-(index as f32) / RATE as f32 * 2.0).exp())
            .collect();
        let sound = [note.clone(), room].concat();
        let settled = settled(sound.clone());
        assert_eq!(settled[..note.len()], note[..], "the note is untouched");
        let after = settled.len() - note.len();
        assert!(after > RATE / 50 && after < RATE / 3, "{after}");
        assert!(settled[settled.len() - 1].abs() < 1e-4, "it ends faded out");
        // A sound that never falls away is left as it is.
        let steady = tone(0.5, 600.0, RATE / 4);
        assert_eq!(super::settled(steady.clone()).len(), steady.len());
        assert!(super::settled(Vec::new()).is_empty());
    }

    #[test]
    fn every_pack_is_as_loud_as_the_others_and_none_clips() {
        let bank = Bank::default();
        for pack in [Pack::Flexspeak, Pack::Soft] {
            let mut levels: Vec<f32> = Sound::ALL
                .into_iter()
                .map(|sound| {
                    let made = samples(&pack, sound, &bank);
                    assert!(peak(&made) > 0.05, "{pack:?} {sound:?} is too quiet");
                    assert!(peak(&made) <= 0.9, "{pack:?} {sound:?} is too loud");
                    // As loud as the rest, but for the sounds meant to be quieter.
                    loudness(&made).unwrap() + sound.under_db()
                })
                .collect();
            levels.sort_by(f32::total_cmp);
            let middle = (levels[levels.len() / 2 - 1] + levels[levels.len() / 2]) / 2.0;
            // A changed recipe moves this: put the difference into `Pack::gain`.
            assert!(
                (middle - LEVEL_DB).abs() < 0.3,
                "{pack:?} plays at {middle}"
            );
            assert!(
                levels[levels.len() - 1] - levels[0] < 12.0,
                "{pack:?} keeps its sounds within reach of each other"
            );
        }
        // Without TeamSpeak its pack is Flexspeak's, and with it a missing file is too.
        assert_eq!(
            samples(&Pack::TeamSpeak, Sound::Poke, &bank),
            samples(&Pack::Flexspeak, Sound::Poke, &bank)
        );
        let installed = Bank::with(Sound::Poke, vec![0.25]);
        assert_eq!(samples(&Pack::TeamSpeak, Sound::Poke, &installed), [0.25]);
        // Viewers are 6 dB under the rest in every pack.
        let viewer = Bank::with(Sound::ViewerJoined, vec![0.25]);
        let under = samples(&Pack::TeamSpeak, Sound::ViewerJoined, &viewer)[0];
        assert!((20.0 * (under / 0.25).log10() + 6.0).abs() < 1e-3);
        for pack in [Pack::Flexspeak, Pack::Soft] {
            let quieter = loudness(&samples(&pack, Sound::ViewerJoined, &bank)).unwrap();
            let made = match pack {
                Pack::Soft => soft_samples(Sound::ViewerJoined.soft()),
                _ => cue_samples(Sound::ViewerJoined.cue()),
            };
            let full = loudness(&made).unwrap() + 20.0 * pack.gain().log10();
            assert!((full - quieter - 6.0).abs() < 0.01, "{pack:?}");
        }
        assert_eq!(
            samples(&Pack::TeamSpeak, Sound::MicOn, &installed),
            samples(&Pack::Flexspeak, Sound::MicOn, &bank)
        );
    }

    #[test]
    fn the_volume_moves_in_even_steps_and_starts_in_the_middle() {
        let at = |volume| Settings {
            volume,
            ..Settings::default()
        };
        assert_eq!(Settings::default().volume, 50);
        assert_eq!(at(0).gain(), 0.0, "off");
        assert!(
            (at(100).gain() - 1.0).abs() < 1e-6,
            "the sounds as they are"
        );
        assert!((at(50).gain() - 0.1).abs() < 1e-6, "20 dB under full");
        for volume in (10..=90).step_by(10) {
            let step = at(volume + 10).gain() / at(volume).gain();
            assert!((20.0 * step.log10() - 4.0).abs() < 1e-3, "{volume}");
        }
        assert!(at(1).gain() > 0.01, "the quietest setting is still heard");
        assert_eq!(at(200).gain(), at(100).gain());
    }

    #[test]
    fn an_older_volume_becomes_the_one_that_sounds_the_same() {
        let read = |json: &str| serde_json::from_str::<Settings>(json).unwrap();
        // A tenth of full scale with TeamSpeak's sounds is the middle of the new slider.
        let quiet = read(r#"{"volume_percent":10,"pack":"team_speak"}"#);
        assert_eq!(quiet.volume, 50);
        assert!((quiet.gain() - 0.1).abs() < 1e-6);
        assert_eq!(
            read(r#"{"volume_percent":100,"pack":"team_speak"}"#).volume,
            100
        );
        // The other packs got louder, so the same loudness is a lower setting.
        for (pack, name) in [(Pack::Flexspeak, "flexspeak"), (Pack::Soft, "soft")] {
            for percent in [100_u8, 40, 10] {
                let old = read(&format!(
                    r#"{{"volume_percent":{percent},"pack":"{name}"}}"#
                ));
                let now = old.gain() * pack.gain();
                let then = f32::from(percent) / 100.0;
                assert!(
                    (20.0 * (now / then).log10()).abs() < 0.25,
                    "{pack:?} at {percent}: {now} for {then}"
                );
            }
        }
        assert_eq!(read(r#"{"volume_percent":0}"#).volume, 0, "off stays off");
        assert_eq!(
            read(r#"{"volume_percent":1}"#).volume,
            1,
            "and quiet stays on"
        );
        // The new setting is read as it is, and a file without one starts in the middle.
        assert_eq!(read(r#"{"volume":30,"volume_percent":90}"#).volume, 30);
        assert_eq!(read(r#"{"pack":"soft"}"#).volume, 50);
        assert_eq!(read(r#"{"volume":250}"#).volume, 100);
    }

    #[test]
    fn every_soft_sound_has_its_own_recipe() {
        for (index, sound) in Sound::ALL.iter().enumerate() {
            for other in &Sound::ALL[index + 1..] {
                assert_ne!(sound.soft(), other.soft(), "{sound:?} and {other:?}");
            }
        }
    }

    #[test]
    fn every_sound_is_in_one_group_and_every_group_has_sounds() {
        let grouped: usize = Group::ALL.iter().map(|group| group.sounds().count()).sum();
        assert_eq!(grouped, Sound::ALL.len());
        for group in Group::ALL {
            assert!(group.sounds().count() >= 2, "{group:?}");
            assert!(group.sounds().all(|sound| sound.group() == group));
        }
    }

    #[test]
    fn a_group_switch_silences_its_sounds_and_keeps_their_own_switches() {
        let mut settings = Settings::default();
        let silent: Vec<_> = (Sound::ALL.into_iter())
            .filter(|sound| !settings.plays(*sound))
            .collect();
        assert_eq!(
            silent,
            [Sound::TalkingWhileMuted],
            "only once it is asked for"
        );

        settings.set_sound(Sound::ViewerLeft, false);
        assert!(!settings.plays(Sound::ViewerLeft));
        assert!(settings.plays(Sound::ViewerJoined));

        settings.set_group(Group::Streams, false);
        assert!(Group::Streams.sounds().all(|sound| !settings.plays(sound)));
        assert!(settings.plays(Sound::Poke), "other groups carry on");
        assert!(
            settings.sound_on(Sound::ViewerJoined),
            "its own switch is as it was"
        );

        settings.set_group(Group::Streams, true);
        assert!(settings.plays(Sound::ViewerJoined));
        assert!(!settings.plays(Sound::ViewerLeft), "still off by itself");
        settings.set_sound(Sound::ViewerLeft, true);
        assert!(settings.is_default());
    }

    #[test]
    fn only_what_was_changed_is_written() {
        let mut settings = Settings::default();
        assert_eq!(
            serde_json::to_string(&settings).unwrap(),
            r#"{"volume":50}"#
        );
        settings.pack = Pack::TeamSpeak;
        settings.set_group(Group::People, false);
        settings.set_sound(Sound::Poke, false);
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            json,
            r#"{"volume":50,"pack":"team_speak","off_groups":["people"],"off":["poke"]}"#
        );
        let read: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(read, settings);
        assert!(serde_json::from_str::<Settings>(r#"{"packs":1}"#).is_err());
    }

    /// Build 182 played it to everybody, and wrote it down only for those who switched it off.
    #[test]
    fn the_sound_for_talking_while_muted_waits_until_it_is_switched_on() {
        for before in [
            r#"{"volume":50}"#,
            r#"{"volume":50,"off":["talking_while_muted"]}"#,
        ] {
            let mut settings: Settings = serde_json::from_str(before).unwrap();
            assert!(!settings.plays(Sound::TalkingWhileMuted), "{before}");
            assert!(settings.is_default(), "{before}");

            settings.set_sound(Sound::TalkingWhileMuted, true);
            assert!(settings.plays(Sound::TalkingWhileMuted));
            let json = serde_json::to_string(&settings).unwrap();
            assert_eq!(json, r#"{"volume":50,"on":["talking_while_muted"]}"#);
            assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
            // Off with its group, it is back with it.
            settings.set_group(Group::Controls, false);
            assert!(!settings.plays(Sound::TalkingWhileMuted));
            settings.set_group(Group::Controls, true);
            assert!(settings.plays(Sound::TalkingWhileMuted));

            settings.set_sound(Sound::TalkingWhileMuted, false);
            assert!(settings.is_default());
        }
        // The list is only for sounds that wait to be asked for.
        let odd: Settings = serde_json::from_str(r#"{"on":["poke","robot_joined"]}"#).unwrap();
        assert!(odd.is_default());
    }

    /// What the versions read that know TeamSpeak's own pack alone.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Before {
        volume: u8,
        pack: Legacy,
        #[serde(rename = "folder")]
        _folder: Option<String>,
    }

    #[test]
    fn another_pack_of_teamspeaks_is_kept_and_older_versions_play_teamspeaks_own() {
        let settings = Settings {
            pack: Pack::Listed("default_male".into()),
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
        let before: Before = serde_json::from_str(&json).unwrap();
        assert_eq!((before.volume, before.pack), (50, Legacy::TeamSpeak));

        // From when the folder was typed in, it is a path, and with another pack it says nothing.
        for old in [
            r#"{"pack":"team_speak","folder":"C:/TeamSpeak/sound/default_male"}"#,
            r#"{"pack":"team_speak","folder":"D:\\sound\\default"}"#,
            r#"{"pack":"team_speak","folder":""}"#,
        ] {
            let read: Settings = serde_json::from_str(old).unwrap();
            assert_eq!(read.pack, Pack::TeamSpeak, "{old}");
        }
        let soft: Settings = serde_json::from_str(r#"{"pack":"soft","folder":"x"}"#).unwrap();
        assert_eq!(soft.pack, Pack::Soft);
    }

    #[test]
    fn what_a_later_version_added_costs_nothing_else() {
        let read: Settings = serde_json::from_str(
            r#"{"volume":30,"pack":"orchestra","off_groups":["people","robots"],
                "off":["poke","robot_joined",7]}"#,
        )
        .unwrap();
        assert_eq!((read.volume, &read.pack), (30, &Pack::Flexspeak));
        assert!(!read.group_on(Group::People) && !read.sound_on(Sound::Poke));
        assert!(read.group_on(Group::Messages) && read.sound_on(Sound::MicOff));
    }

    #[test]
    fn per_sound_choices_from_older_files_become_one_pack_and_switches() {
        // The TeamSpeak pack as the old menu saved it: only the sounds others followed.
        let old: Settings = serde_json::from_str(
            r#"{"volume_percent":10,"folder":"/no-longer-installed/sound/default","sources":{
                "mic_off":"team_speak","mic_on":"team_speak","deafened":"team_speak",
                "undeafened":"team_speak","poke":"team_speak","joined_channel":"team_speak",
                "moved_channel":"team_speak","person_joined_channel":"team_speak",
                "person_left_channel":"off","person_banned":"team_speak",
                "viewer_joined":"soft","viewer_left":"off",
                "stream_started":"team_speak","stream_stopped":"team_speak",
                "connected":"off","disconnected":"off","connection_lost":"off",
                "reconnected":"off","kicked":"team_speak","banned":"team_speak"}}"#,
        )
        .unwrap();
        assert_eq!(old.volume, 50, "as loud as a tenth of full scale was");
        assert_eq!(old.pack, Pack::TeamSpeak, "what most sounds used");
        assert!(!old.group_on(Group::Connection), "all of it was off");
        assert!(old.group_on(Group::People) && old.group_on(Group::Streams));
        // Sounds without a choice of their own had followed an older one.
        for sound in [
            Sound::PersonLeftChannel,
            Sound::PersonDisconnected,
            Sound::ViewerLeft,
        ] {
            assert!(!old.plays(sound), "{sound:?}");
        }
        for sound in [
            Sound::PersonBanned,
            Sound::PersonConnected,
            Sound::ViewerJoined,
        ] {
            assert!(old.plays(sound), "{sound:?}");
        }
        let json = serde_json::to_string(&old).unwrap();
        assert!(
            !json.contains("sources") && !json.contains("folder"),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), old);

        // A tie goes to Flexspeak's own, and so does a file with everything off.
        let none: Settings = serde_json::from_str(r#"{"sources":{"mic_off":"off"}}"#).unwrap();
        assert_eq!(none.pack, Pack::Flexspeak);
        assert!(!none.plays(Sound::MicOff) && !none.plays(Sound::TalkPowerRevoked));
        assert!(none.plays(Sound::MicOn));
        let defaults: Settings = serde_json::from_str(r#"{"folder":"/missing"}"#).unwrap();
        assert!(defaults.is_default());
    }
}
