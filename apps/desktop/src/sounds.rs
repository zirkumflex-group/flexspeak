//! The short sounds the app plays for events, and where each one comes from.
//!
//! Flexspeak's own sounds are generated in `audio/cues.rs`. TeamSpeak's sounds are never shipped: they
//! are read from a TeamSpeak install on this computer, and the pack only appears if one exists.
//! TeamSpeak 6 has the newer ones and TeamSpeak 3 the ones for friends and blocked people; they
//! are spoken by the same voice, so with both installed the pack is made of both. TeamSpeak 3's
//! other sound packs are packs of their own (`packs.rs`).
//!
//! One pack plays every event. Which events have a sound is a switch per group and per sound.

mod packs;
mod recordings;
mod settings;

use serde::{Deserialize, Serialize};

use crate::audio::{Cue, SoftCue, Voice, cue_samples, soft_samples};
use crate::contacts::Standing;

pub use recordings::Bank;
use recordings::Source;
pub use settings::Settings;

/// Longer than any cue; anything beyond it isn't a notification sound.
const MAX_SECONDS: usize = 4;

/// How loud every pack plays, as [`loudness`](recordings::loudness) measures it: where most of
/// TeamSpeak's files already are, so the volume slider means the same whichever pack is chosen.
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

    /// Whether this answers something you just did, so it always plays, in place of the last one
    /// that did.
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

#[cfg(test)]
mod tests;
