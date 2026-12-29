//! What happens on a server, in words: who came, went, was moved or banned, and by whom.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use tsclientlib::events::{Event as BookEvent, PropertyId, PropertyValue};
use tsclientlib::{ClientId, Reason, ServerGroupId};

use super::tree::{channel_title, is_system};
use super::{Typed, clean, uid_key};

/// Why a dropped connection isn't back yet, in the reconnecting strip's words: what ended it,
/// then what each attempt since ran into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The server said it was shutting down.
    ServerStopped,
    /// The server stopped answering, or hasn't answered an attempt.
    NoAnswer,
    /// The server answered that it is starting or stopping.
    Restarting,
    /// The network refused to send, or no socket could be opened.
    Network,
    /// The computer moved to another network, and the server stopped answering.
    NetworkChanged,
    /// The server's name didn't resolve, as happens while the internet is down.
    Lookup,
    Full,
    /// Any other answer that turned the attempt away; the library's words are in the log.
    Refused,
    /// You asked for a new connection.
    Requested,
}

impl Cause {
    pub fn sentence(self) -> &'static str {
        match self {
            Self::ServerStopped => "The server shut down",
            Self::NoAnswer => "The server isn't answering",
            Self::Restarting => "The server is restarting",
            Self::Network => "The network isn't available",
            Self::NetworkChanged => "The network changed",
            Self::Lookup => "The server can't be found",
            Self::Full => "The server is full",
            Self::Refused => "The server turned you away",
            Self::Requested => "Starting a new connection",
        }
    }

    pub(super) fn of_loss(reason: tsclientlib::TemporaryDisconnectReason) -> Self {
        use tsclientlib::TemporaryDisconnectReason as Reason;
        match reason {
            Reason::Serverstop => Self::ServerStopped,
            Reason::Timeout(_) => Self::NoAnswer,
            Reason::Network(_) => Self::Network,
            Reason::Requested => Self::Requested,
        }
    }

    pub(super) fn of_attempt(error: &tsclientlib::Error) -> Self {
        use tsclientlib::{Error, TsError};
        match error {
            Error::ConnectTs(
                TsError::ServerIsBooting
                | TsError::ServerIsNotRunning
                | TsError::ServerIsShuttingDown
                | TsError::ServerDeploymentActive
                | TsError::AccountingNotStarted,
            ) => Self::Restarting,
            Error::ConnectTs(TsError::ServerMaxclientsReached) => Self::Full,
            Error::ConnectTs(_) => Self::Refused,
            Error::ResolveAddress(_) => Self::Lookup,
            Error::ConnectFailed { errors, .. } => match errors.as_slice() {
                [] => Self::Lookup,
                // Each address failed its own way; the last one says it.
                [.., last] => Self::of_attempt(last),
            },
            other => {
                // A socket that couldn't be opened, or a send the network refused, wherever it
                // sits in the chain.
                let mut source: Option<&(dyn std::error::Error + 'static)> = Some(other);
                while let Some(error) = source {
                    if error.is::<std::io::Error>() {
                        return Self::Network;
                    }
                    source = error.source();
                }
                Self::NoAnswer
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    Connected,
    Disconnected,
    LostConnection,
    /// Moved by someone else.
    Moved,
    /// Changed channel themselves.
    Switched,
    /// Moved by someone else to a channel you can't see into. `channel` is the one they left.
    MovedAway,
    /// Went themselves to a channel you can't see into. `channel` is the one they left.
    SwitchedAway,
    KickedFromChannel,
    KickedFromServer,
    Banned,
    RecordingStarted,
    RecordingStopped,
    TalkPowerGranted,
    TalkPowerRevoked,
    Whispered,
    ServerGroupAssigned,
    ServerGroupRevoked,
    ChannelGroupChanged,
}

/// Who did something to someone, and what they gave with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct By {
    /// Their name, or "you". Empty where it was the server itself, or it doesn't say.
    pub name: String,
    pub reason: Typed,
    /// How long a ban lasts; zero for one without an end.
    pub ban: Option<Duration>,
}

impl By {
    /// As it follows what was done: " by Mara for 2 hours: Take a break". Empty when none of it
    /// is known.
    pub fn words(&self) -> String {
        let mut words = String::new();
        if !self.name.is_empty() {
            words = format!(" by {}", self.name);
        }
        if let Some(ban) = self.ban {
            words.push_str(&ban_length(ban));
        }
        if !self.reason.is_empty() {
            words.push_str(": ");
            words.push_str(&self.reason);
        }
        words
    }
}

/// How long a ban lasts, as it follows "banned", in the largest unit that fits.
pub(super) fn ban_length(ban: Duration) -> String {
    let seconds = ban.as_secs();
    if seconds == 0 {
        return " forever".to_owned();
    }
    let (unit, name) = [(86_400, "day"), (3_600, "hour"), (60, "minute")]
        .into_iter()
        .find(|(unit, _)| seconds.is_multiple_of(*unit) || seconds >= 2 * unit)
        .unwrap_or((1, "second"));
    let count = (seconds + unit / 2) / unit;
    format!(" for {count} {name}{}", if count == 1 { "" } else { "s" })
}

/// Something a person did on the server, for the log and its sounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub kind: ActivityKind,
    pub name: String,
    /// Whose it is, as [`uid_key`] has it. Empty for your own and where it isn't known.
    pub uid: String,
    /// Who moved, kicked or banned them.
    pub by: By,
    /// The channel it happened in, or the group for a group change.
    pub channel: String,
    pub is_self: bool,
    pub entered_yours: bool,
    pub left_yours: bool,
}

/// How someone left, or `None` when they only went out of view. Going to a channel you can't
/// see into is told like leaving, but isn't a disconnect: those have a reason of their own.
pub(super) fn leaving(reason: Option<Reason>) -> Option<ActivityKind> {
    match reason {
        Some(Reason::LostConnection) => Some(ActivityKind::LostConnection),
        Some(Reason::KickChannel) => Some(ActivityKind::KickedFromChannel),
        Some(Reason::KickServer) => Some(ActivityKind::KickedFromServer),
        Some(Reason::KickServerBan) => Some(ActivityKind::Banned),
        Some(Reason::None) => Some(ActivityKind::SwitchedAway),
        Some(Reason::Moved) => Some(ActivityKind::MovedAway),
        Some(Reason::Subscription | Reason::Channelupdate | Reason::Channeledit) => None,
        _ => Some(ActivityKind::Disconnected),
    }
}

/// How someone arrived, or `None` when they only came into view. `was_here` is whether they
/// came from a channel you can't see into, rather than from outside the server.
pub(super) fn arriving(reason: Option<Reason>, was_here: bool) -> Option<ActivityKind> {
    match reason {
        None | Some(Reason::None) if was_here => Some(ActivityKind::Switched),
        None | Some(Reason::None) => Some(ActivityKind::Connected),
        Some(Reason::KickChannel) => Some(ActivityKind::KickedFromChannel),
        Some(Reason::Moved) => Some(ActivityKind::Moved),
        _ => None,
    }
}

/// The message someone was kicked or banned with, and how long a ban lasts.
type Given = (Typed, Option<Duration>);

/// What a change was, for the log and its sound. `were_here` are the people coming into view in
/// this batch who were on the server already, and `given` is what those it kicks or bans were
/// given with it.
pub(super) fn activity(
    state: &tsclientlib::data::Connection,
    change: &BookEvent,
    were_here: &BTreeSet<u16>,
    given: &BTreeMap<u16, Given>,
) -> Option<Activity> {
    let clean = |text: &str| clean(text, 64);
    let by = |kind: ActivityKind, whom: ClientId, invoker: &Option<tsclientlib::Invoker>| {
        use ActivityKind::{Banned, KickedFromChannel, KickedFromServer, Moved, MovedAway};
        let sent_away = matches!(kind, KickedFromChannel | KickedFromServer | Banned);
        if !sent_away && !matches!(kind, Moved | MovedAway) {
            return By::default();
        }
        let given = given.get(&whom.0).filter(|_| sent_away).cloned();
        let (reason, ban) = given.unwrap_or_default();
        By {
            name: match invoker {
                // The server has no number of its own.
                Some(invoker) if invoker.id == ClientId(0) || invoker.id == whom => String::new(),
                Some(invoker) if invoker.id == state.own_client => "you".to_owned(),
                Some(invoker) => clean(&invoker.name),
                None => String::new(),
            },
            reason,
            ban: ban.filter(|_| kind == Banned),
        }
    };
    let channel_name = |id| {
        state
            .channels
            .get(&id)
            .map_or_else(String::new, |c: &tsclientlib::data::Channel| {
                clean(channel_title(&c.name, c.parent.0))
            })
    };
    let yours = state
        .clients
        .get(&state.own_client)
        .map(|client| client.channel);
    let server_group_name = |group: &ServerGroupId| {
        state
            .server_groups
            .get(group)
            .map_or_else(String::new, |group| clean(&group.name))
    };
    let identity = |client: &tsclientlib::data::Client| {
        (client.uid.as_ref()).map_or_else(String::new, |uid| uid_key(&uid.0))
    };
    let own_change = |kind, channel| Activity {
        kind,
        name: String::new(),
        uid: String::new(),
        by: By::default(),
        channel,
        is_self: true,
        entered_yours: false,
        left_yours: false,
    };
    match change {
        BookEvent::PropertyAdded {
            id: PropertyId::Client(id),
            invoker,
            extra,
        } if *id != state.own_client => {
            let client = state.clients.get(id)?;
            let kind = arriving(extra.reason, were_here.contains(&id.0))?;
            Some(Activity {
                kind,
                name: clean(&client.name),
                uid: identity(client),
                by: by(kind, *id, invoker),
                channel: channel_name(client.channel),
                is_self: false,
                entered_yours: Some(client.channel) == yours,
                left_yours: false,
            })
        }
        BookEvent::PropertyChanged {
            id: PropertyId::ClientChannel(id),
            old: PropertyValue::ChannelId(old),
            invoker,
            extra,
        } => {
            let client = state.clients.get(id)?;
            let kind = match extra.reason {
                Some(Reason::KickChannel) => ActivityKind::KickedFromChannel,
                Some(Reason::Moved) => ActivityKind::Moved,
                _ => ActivityKind::Switched,
            };
            Some(Activity {
                kind,
                name: clean(&client.name),
                uid: identity(client),
                by: by(kind, *id, invoker),
                channel: channel_name(client.channel),
                is_self: *id == state.own_client,
                entered_yours: Some(client.channel) == yours,
                left_yours: Some(*old) == yours,
            })
        }
        BookEvent::PropertyRemoved {
            id: PropertyId::Client(id),
            old: PropertyValue::Client(client),
            invoker,
            extra,
        } => {
            let kind = leaving(extra.reason)?;
            Some(Activity {
                kind,
                name: clean(&client.name),
                uid: identity(client),
                by: by(kind, *id, invoker),
                channel: channel_name(client.channel),
                is_self: *id == state.own_client,
                entered_yours: false,
                left_yours: Some(client.channel) == yours,
            })
        }
        BookEvent::PropertyChanged {
            id: PropertyId::ClientIsRecording(id),
            old: PropertyValue::Bool(was),
            ..
        } if *id != state.own_client => {
            let client = state.clients.get(id)?;
            (Some(client.channel) == yours).then(|| Activity {
                kind: if *was {
                    ActivityKind::RecordingStopped
                } else {
                    ActivityKind::RecordingStarted
                },
                name: clean(&client.name),
                uid: identity(client),
                by: By::default(),
                channel: channel_name(client.channel),
                is_self: false,
                entered_yours: true,
                left_yours: false,
            })
        }
        BookEvent::PropertyChanged {
            id: PropertyId::ClientTalkPowerGranted(id),
            old: PropertyValue::Bool(was),
            ..
        } if *id == state.own_client => Some(own_change(
            if *was {
                ActivityKind::TalkPowerRevoked
            } else {
                ActivityKind::TalkPowerGranted
            },
            String::new(),
        )),
        BookEvent::PropertyAdded {
            id: PropertyId::ClientServerGroup(id, group),
            ..
        } if *id == state.own_client && *group != state.server.default_server_group => Some(
            own_change(ActivityKind::ServerGroupAssigned, server_group_name(group)),
        ),
        BookEvent::PropertyRemoved {
            id: PropertyId::ClientServerGroup(id, group),
            ..
        } if *id == state.own_client && *group != state.server.default_server_group => Some(
            own_change(ActivityKind::ServerGroupRevoked, server_group_name(group)),
        ),
        // Joining a channel also reports your group there, from the server rather than a person.
        BookEvent::PropertyChanged {
            id: PropertyId::ClientChannelGroup(id),
            invoker: Some(invoker),
            ..
        } if *id == state.own_client && invoker.id != ClientId(0) => {
            let group = state.clients.get(id)?.channel_group;
            Some(own_change(
                ActivityKind::ChannelGroupChanged,
                state
                    .channel_groups
                    .get(&group)
                    .map_or_else(String::new, |group| clean(&group.name)),
            ))
        }
        _ => None,
    }
}

/// Whether a change is about a system client, so it says nothing while they are hidden.
pub(super) fn about_system_client(
    state: &tsclientlib::data::Connection,
    change: &BookEvent,
) -> bool {
    match change {
        BookEvent::PropertyAdded {
            id: PropertyId::Client(id),
            ..
        }
        | BookEvent::PropertyChanged {
            id: PropertyId::ClientChannel(id) | PropertyId::ClientIsRecording(id),
            ..
        } => state.clients.get(id).is_some_and(is_system),
        BookEvent::PropertyRemoved {
            old: PropertyValue::Client(client),
            ..
        } => is_system(client),
        _ => false,
    }
}
