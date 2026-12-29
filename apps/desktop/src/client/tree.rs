//! The channel tree as it is shown: channels, spacers, groups, and who is where.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use tsclientlib::prelude::*;
use tsclientlib::{
    ChannelId, ClientPermissionHint, Connection, GroupNamingMode, GroupType, MaxClients,
    ServerGroupId,
};

use super::requests::channel_join_access;
use super::voices::silenced;
use super::{JoinAccess, Member, Typed, uid_key, uid6};
use crate::command_flow::{Flow, Operation, Ticket};

/// A server or channel group someone can be put in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Group {
    pub id: u64,
    pub name: String,
    /// The one everybody without another is in. As a server group nobody can be added to it or
    /// removed from it.
    pub default: bool,
    /// The number of its icon, or 0.
    pub icon: u32,
    /// The server wants its name to stand beside the names of those in it.
    pub named: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Channel {
    pub id: u64,
    pub name: String,
    pub parent: u64,
    pub order: u64,
    pub depth: usize,
    pub join_access: JoinAccess,
    pub has_password: bool,
    /// One line about the channel; empty without one.
    pub topic: Typed,
    /// How many people fit in, if it has a limit of its own.
    pub limit: Option<u16>,
    pub members_visible: bool,
    pub members: Vec<Member>,
}

/// What came of asking for a channel's description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Description {
    /// As the server has it, BBCode and all; empty without one.
    Text(Typed),
    /// You don't have the permission to see it.
    Denied,
    /// The server refused it for another reason, or didn't answer.
    Failed,
}

/// How a spacer channel lays out its text across the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpacerAlign {
    Left,
    Center,
    Right,
    /// The text repeats across the whole row, as a rule.
    Repeat,
}

/// A spacer channel's look: a top-level channel named `[cspacer]Games`, `[lspacer0]Text`,
/// `[rspacer]Text`, `[*spacer1]─` or `[spacer0]` is a section divider. It is still a channel to
/// the server, which can put people in one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spacer<'a> {
    pub align: SpacerAlign,
    pub text: &'a str,
}

impl Channel {
    /// The divider this channel draws instead of a joinable row.
    pub fn spacer(&self) -> Option<Spacer<'_>> {
        Spacer::read(&self.name, self.parent)
    }

    /// The name to call it by.
    pub fn title(&self) -> &str {
        channel_title(&self.name, self.parent)
    }
}

/// The name to call a channel by: a spacer's without the tag that makes it one.
pub(super) fn channel_title(name: &str, parent: u64) -> &str {
    Spacer::read(name, parent)
        .map(|spacer| spacer.text.trim())
        .filter(|text| !text.is_empty())
        .unwrap_or(name)
}

impl<'a> Spacer<'a> {
    /// Reads a channel's name as TeamSpeak does: only top-level channels are spacers.
    fn read(name: &'a str, parent: u64) -> Option<Self> {
        if parent != 0 {
            return None;
        }
        let (tag, text) = name.strip_prefix('[')?.split_once(']')?;
        let (align, rest) = match tag.chars().next()? {
            'c' | 'C' => (SpacerAlign::Center, &tag[1..]),
            'l' | 'L' => (SpacerAlign::Left, &tag[1..]),
            'r' | 'R' => (SpacerAlign::Right, &tag[1..]),
            '*' => (SpacerAlign::Repeat, &tag[1..]),
            _ => (SpacerAlign::Left, tag),
        };
        let counter = rest
            .get(..6)
            .filter(|word| word.eq_ignore_ascii_case("spacer"))
            .and_then(|_| rest.get(6..))?;
        // TeamSpeak keeps names unique with a trailing counter: `[spacer0]`, `[cspacer12]`.
        if !counter.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(Self { align, text })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub server: String,
    /// The server's own identity, as TeamSpeak 3 writes a uid (base64 of the SHA-1 of its
    /// public key): the same whichever address it was reached by.
    pub server_uid: String,
    /// The same identity as TeamSpeak 6 writes it ([`uid6`]).
    pub server_uid6: String,
    pub server_version: String,
    pub channels: Vec<Channel>,
    pub current: Option<Channel>,
    /// The channel you are in asks for more talk power than you have, muted or not.
    pub silenced: bool,
    pub server_groups: Vec<Group>,
    pub channel_groups: Vec<Group>,
}

impl Snapshot {
    pub fn current_members(&self) -> &[Member] {
        self.current
            .as_ref()
            .map_or(&[], |channel| &channel.members)
    }

    /// Puts the people in every channel back in the order they arrive in, after `lyl` sorted them.
    pub fn by_name(&mut self) {
        for channel in self.channels.iter_mut().chain(&mut self.current) {
            by_name(&mut channel.members);
        }
    }
}

/// Whether this client is a server query login rather than someone in a TeamSpeak client.
pub(super) fn is_system(client: &tsclientlib::data::Client) -> bool {
    matches!(client.client_type, tsclientlib::ClientType::Query { .. })
}

/// The order of the people in a channel: you first, then by name.
fn by_name(members: &mut [Member]) {
    members.sort_by_cached_key(|member| (!member.is_self, member.name.to_lowercase(), member.id));
}

/// The tree as the window shows it; with `hide_system`, server query logins are left out.
pub(super) fn snapshot(
    connection: &Connection,
    hide_system: bool,
    full: &FullChannels,
) -> Result<Snapshot> {
    Ok(tree(connection.get_state()?, hide_system, full))
}

pub(super) fn tree(
    state: &tsclientlib::data::Connection,
    hide_system: bool,
    full: &FullChannels,
) -> Snapshot {
    let current_id = state
        .clients
        .get(&state.own_client)
        .map(|client| client.channel);
    let mut members: BTreeMap<u64, Vec<Member>> = BTreeMap::new();
    for client in state.clients.values() {
        let system = is_system(client);
        if hide_system && system {
            continue;
        }
        let hint = |flag| client.permission_hints.map(|hints| hints.contains(flag));
        let mut server_groups: Vec<u64> = client.server_groups.iter().map(|id| id.0).collect();
        server_groups.sort_unstable();
        members.entry(client.channel.0).or_default().push(Member {
            id: client.id.0,
            uid: client
                .uid
                .as_ref()
                .map_or_else(String::new, |uid| uid_key(&uid.0)),
            name: client.name.clone(),
            is_self: client.id == state.own_client,
            mic_muted: client.input_muted || client.output_muted,
            mic_deactivated: !client.input_hardware_enabled,
            sound_muted: client.output_muted
                || client.output_only_muted
                || !client.output_hardware_enabled,
            away: client
                .away_message
                .as_ref()
                .map(|message| Typed::line(message, 200)),
            can_poke: hint(ClientPermissionHint::POKE),
            can_move: hint(ClientPermissionHint::MOVE_CLIENT),
            can_kick_channel: hint(ClientPermissionHint::KICK_CHANNEL),
            can_kick_server: hint(ClientPermissionHint::KICK_SERVER),
            can_ban: hint(ClientPermissionHint::BAN),
            server_groups,
            channel_group: client.channel_group.0,
            talk_power: client.talk_power,
            system,
        });
    }
    for clients in members.values_mut() {
        by_name(clients);
    }
    let channels = order_channels(
        state
            .channels
            .values()
            .map(|c| {
                let members = members.remove(&c.id.0).unwrap_or_default();
                Channel {
                    id: c.id.0,
                    name: c.name.clone(),
                    parent: c.parent.0,
                    order: c.order.0,
                    join_access: match channel_join_access(c) {
                        access if access.can_request() && full.still(state, c.id) => {
                            JoinAccess::Full
                        }
                        access => access,
                    },
                    has_password: c.has_password.unwrap_or(false),
                    topic: Typed::line(c.topic.as_deref().unwrap_or_default(), 255),
                    limit: match c.max_clients {
                        Some(MaxClients::Limited(limit)) => Some(limit),
                        _ => None,
                    },
                    // The channel you just left can still be sent to you while its subscribed
                    // flag reads false; anyone listed is someone you can see.
                    members_visible: c.subscribed
                        || Some(c.id) == current_id
                        || !members.is_empty(),
                    members,
                    depth: 0,
                }
            })
            .collect(),
    );
    let current = channels
        .iter()
        .find(|c| Some(ChannelId(c.id)) == current_id)
        .cloned();
    Snapshot {
        server: state.server.name.clone(),
        server_uid: state.server.public_key.get_uid(),
        server_uid6: uid6(&state.server.public_key),
        server_version: state.server.version.clone(),
        channels,
        current,
        silenced: silenced(state),
        server_groups: sorted_groups(
            (state.server_groups.values())
                .filter(|group| group.group_type == GroupType::Regular)
                .map(|group| {
                    let listed = Group {
                        id: group.id.0,
                        name: group.name.clone(),
                        default: group.id == state.server.default_server_group,
                        icon: group.icon.0,
                        named: group.naming_mode != GroupNamingMode::None,
                    };
                    (group.sort_id, listed)
                }),
        ),
        channel_groups: sorted_groups(
            (state.channel_groups.values())
                .filter(|group| group.group_type == GroupType::Regular)
                .map(|group| {
                    let listed = Group {
                        id: group.id.0,
                        name: group.name.clone(),
                        default: group.id == state.server.default_channel_group,
                        icon: group.icon.0,
                        named: group.naming_mode != GroupNamingMode::None,
                    };
                    (group.sort_id, listed)
                }),
        ),
    }
}

/// Channels that turned you away because they were full, as they were then. Some people get in
/// over the limit, by a permission the server doesn't tell anyone about, so a full channel is
/// closed to you only once it has said so.
#[derive(Default)]
pub(super) struct FullChannels(HashMap<ChannelId, Crowd>);

/// What decided it: one of these has to change before it could answer otherwise.
struct Crowd {
    people: usize,
    limit: Option<MaxClients>,
    /// Your roles.
    roles: HashSet<ServerGroupId>,
}

impl Crowd {
    /// `None` where you can't see who is in there.
    fn now(state: &tsclientlib::data::Connection, id: ChannelId) -> Option<Self> {
        let channel = state
            .channels
            .get(&id)
            .filter(|channel| channel.subscribed)?;
        let inside = |client: &&tsclientlib::data::Client| client.channel == id;
        Some(Self {
            people: state.clients.values().filter(inside).count(),
            limit: channel.max_clients,
            roles: state.clients.get(&state.own_client)?.server_groups.clone(),
        })
    }
}

impl FullChannels {
    pub(super) fn turned_away(&mut self, state: &tsclientlib::data::Connection, id: ChannelId) {
        if let Some(crowd) = Crowd::now(state, id) {
            self.0.insert(id, crowd);
        }
    }

    fn still(&self, state: &tsclientlib::data::Connection, id: ChannelId) -> bool {
        self.0.get(&id).is_some_and(|then| {
            Crowd::now(state, id).is_some_and(|now| {
                now.people >= then.people && now.limit == then.limit && now.roles == then.roles
            })
        })
    }
}

/// A channel's description as far as the server has sent it.
pub(super) fn description(
    state: &tsclientlib::data::Connection,
    id: ChannelId,
) -> Option<Description> {
    let data = state.channels.get(&id)?.optional_data.as_ref()?;
    let text = data.description.chars().take(8192).collect();
    Some(Description::Text(Typed(text)))
}

/// Asks for a channel's description. `None` when the channel is gone or there's no room for it.
pub(super) fn ask_description(
    state: &tsclientlib::data::Connection,
    id: ChannelId,
    flow: &RefCell<Flow>,
) -> Option<Ticket> {
    let request = state.channels.get(&id)?.description().to_packet();
    let mut flow = flow.borrow_mut();
    flow.enqueue(request, Operation::ChannelDescription).ok()
}

/// Groups in the order the server gives them, each with its place in it.
fn sorted_groups(groups: impl Iterator<Item = (i32, Group)>) -> Vec<Group> {
    let mut groups: Vec<_> = groups.collect();
    groups.sort_unstable_by_key(|(place, group)| (*place, group.id));
    groups.into_iter().map(|(_, group)| group).collect()
}

pub(super) fn order_channels(channels: Vec<Channel>) -> Vec<Channel> {
    let mut groups: BTreeMap<u64, Vec<Channel>> = BTreeMap::new();
    for channel in channels {
        groups.entry(channel.parent).or_default().push(channel);
    }
    for siblings in groups.values_mut() {
        let mut remaining: BTreeMap<_, _> = siblings
            .drain(..)
            .map(|channel| (channel.id, channel))
            .collect();
        let mut successors: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for channel in remaining.values() {
            successors
                .entry(channel.order)
                .or_default()
                .push(channel.id);
        }
        let mut previous = 0;
        while !remaining.is_empty() {
            let id = successors
                .get(&previous)
                .and_then(|ids| ids.iter().find(|id| remaining.contains_key(id)))
                .copied()
                .unwrap_or_else(|| *remaining.first_key_value().unwrap().0);
            siblings.push(remaining.remove(&id).unwrap());
            previous = id;
        }
    }
    let mut ordered = Vec::new();
    let mut stack: Vec<_> = groups
        .remove(&0)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|channel| (channel, 0))
        .collect();
    while !stack.is_empty() || !groups.is_empty() {
        // Missing parents and malformed cycles still appear once, without recursion.
        if stack.is_empty() {
            let (_, orphaned) = groups.pop_first().unwrap();
            stack.extend(orphaned.into_iter().rev().map(|channel| (channel, 0)));
        }
        let (mut channel, depth) = stack.pop().unwrap();
        if let Some(children) = groups.remove(&channel.id) {
            stack.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
        }
        channel.depth = depth;
        ordered.push(channel);
    }
    ordered
}
