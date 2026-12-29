//! What is asked of a server, and its answers in words: moving, kicking, groups, refusals.

use tokio::sync::mpsc;
use tsclientlib::messages::c2s;
use tsclientlib::prelude::*;
use tsclientlib::{
    ChannelGroupId, ChannelId, ChannelPermissionHint, ClientDbId, ClientId, Codec, Reason,
    ServerGroupId,
};
use tsproto_packets::packets::OutCommand;

use super::{Event, GroupEdit, JoinAccess, Moderation, chat_key, uid_key};
use crate::alerts::Source;
use crate::batches::{Asked, Batch, Outcome};
use crate::command_flow::{Flow, Operation};

pub(super) fn moderation_packet(id: ClientId, action: Moderation, reason: &str) -> OutCommand {
    let message = (!reason.is_empty()).then(|| reason.into());
    let kick = |reason| {
        c2s::OutClientKickMessage::new(&mut std::iter::once(c2s::OutClientKickPart {
            client_id: id,
            reason,
            reason_message: message.clone(),
        }))
    };
    match action {
        Moderation::KickChannel => kick(Reason::KickChannel),
        Moderation::KickServer => kick(Reason::KickServer),
        Moderation::Ban(seconds) => {
            c2s::OutBanClientMessage::new(&mut std::iter::once(c2s::OutBanClientPart {
                client_id: id,
                time: seconds.map(|seconds| time::Duration::seconds(seconds as i64)),
                ban_reason: message.clone(),
            }))
        }
    }
}

/// Who of these people is on the server and not in that channel yet.
pub(super) fn to_move<'a>(
    state: &'a tsclientlib::data::Connection,
    ids: &[u16],
    channel: ChannelId,
) -> Vec<&'a tsclientlib::data::Client> {
    ids.iter()
        .filter_map(|id| state.clients.get(&ClientId(*id)))
        .filter(|client| client.channel != channel)
        .collect()
}

/// Moves several people at once: the server takes them all in one command, `clid=1|clid=2`.
pub(super) fn move_together_packet(ids: &[ClientId], channel: ChannelId) -> OutCommand {
    use tsproto_packets::packets::{Direction, Flags, PacketType};
    let mut command = OutCommand::new(
        Direction::C2S,
        Flags::empty(),
        PacketType::Command,
        "clientmove",
    );
    command.write_arg("cid", &channel.0);
    for (index, id) in ids.iter().enumerate() {
        if index > 0 {
            command.start_new_part();
        }
        command.write_arg("clid", &id.0);
    }
    command
}

/// Moves these people with a command each. Whoever is there already has been moved.
pub(super) fn move_each(
    state: &tsclientlib::data::Connection,
    flow: &mut Flow,
    ids: &[u16],
    channel: ChannelId,
) -> Batch {
    let mut batch = Batch::new(Asked::Move);
    for client in (ids.iter()).filter_map(|id| state.clients.get(&ClientId(*id))) {
        let person = batch.person(&client.name);
        if client.channel != channel {
            let command = client.client_move(channel).to_packet();
            batch.queued(person, flow.enqueue(command, Operation::Move));
        }
    }
    batch
}

/// What it takes to bring this client in line with the edit; already-applied changes are skipped.
pub(super) fn group_packets(
    client: &tsclientlib::data::Client,
    edit: &GroupEdit,
) -> Vec<OutCommand> {
    let db = ClientDbId(client.database_id.0);
    let held = |id: &u64| client.server_groups.contains(&ServerGroupId(*id));
    let added = edit.add.iter().filter(|id| !held(id)).map(|id| {
        c2s::OutServerGroupAddClientMessage::new(&mut std::iter::once(
            c2s::OutServerGroupAddClientPart {
                server_group_id: ServerGroupId(*id),
                client_db_id: db,
            },
        ))
    });
    let removed = edit.remove.iter().filter(|id| held(id)).map(|id| {
        c2s::OutServerGroupDelClientMessage::new(&mut std::iter::once(
            c2s::OutServerGroupDelClientPart {
                server_group_id: ServerGroupId(*id),
                client_db_id: db,
            },
        ))
    });
    let channel = edit
        .channel_group
        .filter(|id| *id != client.channel_group.0)
        .map(|id| {
            c2s::OutSetClientChannelGroupMessage::new(&mut std::iter::once(
                c2s::OutSetClientChannelGroupPart {
                    channel_group: ChannelGroupId(id),
                    channel_id: client.channel,
                    client_db_id: db,
                },
            ))
        });
    added.chain(removed).chain(channel).collect()
}

/// The words for not being let into a channel, wherever that is said.
pub const MAY_NOT_JOIN: &str = "You don't have permission to join this channel";

/// Reasons Flexspeak can know of by itself, worded as [`refusal`] words the server's.
pub const GONE: &str = "they're no longer on the server";

pub const NO_CHANNEL: &str = "the channel no longer exists";

/// What it means to be in a channel with one of TeamSpeak's older codecs.
pub const NO_CODEC: &str = "This channel uses an audio codec Flexspeak doesn't support, so you \
                            can't talk or hear anyone here.";

pub const NO_ANSWER: &str = "the server didn't answer";

pub const TOO_MANY: &str = "too many requests at once. Try again in a moment";

/// Whether the server refused something for want of a permission.
pub fn denied(error: &tsclientlib::CommandError) -> bool {
    use tsclientlib::TsError::{
        Permissions, PermissionsClientInsufficient, PermissionsInsufficientGroupPower,
        PermissionsInsufficientPermissionPower,
    };
    error.missing_permission.is_some()
        || matches!(
            error.error,
            Permissions
                | PermissionsClientInsufficient
                | PermissionsInsufficientGroupPower
                | PermissionsInsufficientPermissionPower
        )
}

/// Why the server refused something, as the end of a sentence that says what: "Theo couldn't be
/// moved: the channel is full." [`sentence`] makes one of its own of it. The server's name for
/// the error says nothing to whoever reads this, so it only goes to the log ([`log_refusal`]).
pub fn refusal(error: &tsclientlib::CommandError) -> &'static str {
    use tsclientlib::TsError;
    if denied(error) {
        return "you don't have permission";
    }
    match error.error {
        TsError::ChannelMaxclientsReached | TsError::ChannelMaxfamilyReached => {
            "the channel is full"
        }
        TsError::ChannelInvalidPassword => "the channel has a password",
        TsError::ChannelIsPrivateChannel => "the channel is private",
        TsError::ChannelInvalidId => NO_CHANNEL,
        // Kicked out of the channel everybody is sent to. A move there is done instead.
        TsError::ChannelAlreadyIn => "they're in the default channel already",
        TsError::ClientInvalidId => GONE,
        TsError::ClientInvalidType => "that doesn't work with system clients",
        TsError::PermissionInvalidGroupId => "the group no longer exists",
        TsError::PermissionDefaultGroupForbidden => {
            "nobody can be given the default group, or lose it, by hand"
        }
        TsError::ParameterInvalidSize => "the text is too long",
        TsError::ClientIsFlooding | TsError::BanFlooding => {
            "the server asked Flexspeak to slow down"
        }
        TsError::ServerMaxclientsReached
        | TsError::ClientProtocolLimitReached
        | TsError::AccountingSlotLimitReached => "the server is full",
        TsError::ServerIsShuttingDown => "the server is shutting down",
        TsError::CommandNotFound | TsError::NotImplemented => "this server can't do that",
        TsError::CurrentlyNotPossible => "it isn't possible right now",
        _ => "the server refused",
    }
}

/// A reason as a sentence of its own: "The channel is full."
pub fn sentence(reason: &str) -> String {
    let mut letters = reason.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).chain(['.']).collect()
}

/// Writes down a refusal in the server's own terms. Problem reports take the error from here,
/// for the problem of this source that follows.
pub fn log_refusal(session: u64, source: Source, error: &tsclientlib::CommandError) {
    tracing::info!(target: "flexspeak::connection", session, ?source, error = ?error.error, missing_permission = ?error.missing_permission, "request refused");
}

/// Why you couldn't join a channel, under a heading that says you couldn't.
pub(super) fn join_refusal(error: &tsclientlib::CommandError) -> String {
    sentence(if denied(error) {
        MAY_NOT_JOIN
    } else {
        refusal(error)
    })
}

/// Why a text message or a join has to wait: the server had too much to do for this connection.
pub(super) fn slowed(seconds: u64) -> String {
    format!("The server asked Flexspeak to slow down. Try again in about {seconds} seconds.")
}

/// What to tell once the server has taken a poke.
pub(super) fn poke_sent(client: &tsclientlib::data::Client, message: &str) -> Event {
    let uid = (client.uid.as_ref()).map_or_else(String::new, |uid| uid_key(&uid.0));
    let name = client.name.chars().filter(|c| !c.is_control()).take(64);
    Event::PokeSent {
        key: chat_key(&uid, client.id.0),
        name: name.collect(),
        message: message.to_owned(),
    }
}

/// Whether the server hasn't told its server groups or its channel groups.
pub(super) fn groups_missing(state: &tsclientlib::data::Connection) -> bool {
    state.server_groups.is_empty() || state.channel_groups.is_empty()
}

/// Tells how something asked for one or several people went, if that is settled.
pub(super) fn report_outcome(events: &mpsc::Sender<Event>, outcome: Option<Outcome>) {
    let Some(outcome) = outcome else {
        return;
    };
    if outcome.denied {
        let _ = events.try_send(Event::PermissionDenied);
    }
    let _ = events.try_send(match outcome.problem {
        Some(detail) => Event::Warning {
            source: outcome.source,
            detail,
        },
        None => Event::Done(outcome.source),
    });
}

pub(super) fn channel_join_access(channel: &tsclientlib::data::Channel) -> JoinAccess {
    if !matches!(channel.codec, Codec::OpusVoice | Codec::OpusMusic) {
        return JoinAccess::UnsupportedCodec;
    }
    match channel.permission_hints {
        Some(hints) if hints.contains(ChannelPermissionHint::JOIN) => JoinAccess::Allowed,
        Some(_) => JoinAccess::Denied,
        None => JoinAccess::Unknown,
    }
}
