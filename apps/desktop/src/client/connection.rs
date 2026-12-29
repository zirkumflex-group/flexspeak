//! One connection to a server, from the first packet to the last, and a probe of one.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use futures::StreamExt;
use tokio::sync::mpsc;
use tsclientlib::events::{Event as BookEvent, PropertyId};
use tsclientlib::messages::c2s;
use tsclientlib::prelude::*;
use tsclientlib::{ChannelId, ClientId, Connection, DisconnectOptions, StreamItem};
use tsproto_packets::packets::AudioData;

use super::activity::{Activity, ActivityKind, By, Cause, about_system_client, activity};
use super::identity::{NewIdentity, load_identity, new_identity};
use super::member_stats::{
    MemberStats, StatsPart, StatsRequest, member_stats, own_metadata, stats_without,
};
use super::refusal::{Refusal, connection_error};
use super::requests::{
    NO_ANSWER, NO_CHANNEL, NO_CODEC, TOO_MANY, channel_join_access, denied, group_packets,
    groups_missing, join_refusal, log_refusal, moderation_packet, move_each, move_together_packet,
    poke_sent, refusal, report_outcome, sentence, slowed, to_move,
};
use super::tree::{Description, FullChannels, ask_description, description, snapshot};
use super::voices::{
    Outgoing, Speakers, WHISPER_GAP, Whisperers, can_whisper, from_music_bot, held_by_yourself,
    resolve_whisper, sender_playback, still_music_bot, update_codec,
};
use super::{
    CONNECTION_LOST, ChatTarget, Command, Config, Event, Typed, attach, chat_key, clean,
    report_transmission, uid_key, uid_text, welcome,
};
use crate::alerts::Source;
use crate::batches::{Asked, Batch, Batches};
use crate::command_flow::{Controls, Flow, Operation, Ticket};
use crate::hub::{self, Voice};
use crate::presence::{Away, Hardware, Nickname};
use crate::profiler::{self, Category};
use crate::streaming;
use crate::usage::{self, ConnectionUsage, ServerUsage, TrafficMeter};

/// How long a server's layout may still be arriving before it goes to the log.
const LAYOUT_SETTLES: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct PeerPoll {
    last_request: Option<Instant>,
    disabled: bool,
}

#[derive(Default)]
pub(super) struct ChannelPolls {
    channel: Option<ChannelId>,
    pub(super) peers: HashMap<ClientId, PeerPoll>,
}

impl ChannelPolls {
    pub(super) fn sync(&mut self, channel: Option<ChannelId>, ids: impl Iterator<Item = ClientId>) {
        if self.channel != channel {
            self.peers.clear();
            self.channel = channel;
        }
        let ids: HashSet<_> = ids.collect();
        self.peers.retain(|id, _| ids.contains(id));
        for id in ids {
            self.peers.entry(id).or_default();
        }
    }

    pub(super) fn next_due(&self, now: Instant) -> Option<ClientId> {
        self.peers
            .iter()
            .filter(|(_, peer)| {
                !peer.disabled
                    && peer.last_request.is_none_or(|at| {
                        now.saturating_duration_since(at) >= usage::SERVER_REFRESH_INTERVAL
                    })
            })
            .min_by_key(|(id, peer)| (peer.last_request, id.0))
            .map(|(id, _)| *id)
    }

    pub(super) fn requested(&mut self, id: ClientId, now: Instant) {
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.last_request = Some(now);
        }
    }

    pub(super) fn disable(&mut self, id: ClientId, channel: Option<ChannelId>) -> bool {
        if self.channel == channel
            && let Some(peer) = self.peers.get_mut(&id)
        {
            peer.disabled = true;
            true
        } else {
            false
        }
    }
}

pub(super) async fn close(connection: &mut Connection) {
    // A failed connection future must not be polled again during cleanup.
    if connection.get_state().is_err() {
        return;
    }
    let _ = connection.disconnect(DisconnectOptions::new());
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while connection.events().next().await.is_some() {}
    })
    .await;
}

pub(super) async fn run_connection(
    config: Config,
    mut commands: mpsc::Receiver<Command>,
    events: &mpsc::Sender<Event>,
) -> Result<()> {
    let hide_system = config.hide_system_clients.clone();
    let _ = events.try_send(Event::Status(
        "Opening your microphone and speakers · allow access if you're asked".into(),
    ));
    // Native permission dialogs may block device initialization. Finish them
    // before connecting so they cannot stall TeamSpeak's network event loop.
    let mut audio = attach(&config, false)?;
    // Asked for while the devices opened, which can take a while.
    let mut early = VecDeque::new();
    while let Ok(command) = commands.try_recv() {
        early.push_back(command);
    }
    if commands.is_closed()
        || events.is_closed()
        || early.iter().any(|command| matches!(command, Command::Stop))
    {
        return Ok(());
    }
    let _ = events.try_send(Event::Status("Connecting…".into()));
    let identity = match config.identity {
        Some(identity) => identity,
        None => load_identity()
            .map_err(|error| anyhow::Error::msg(crate::file_words::sentence(&error)))?,
    };
    let mut hardware = Hardware::new(audio.devices().ends);
    let mut options = Connection::build(config.address)
        .name(config.nickname.clone())
        .identity(identity)
        .password(config.password)
        .metadata(own_metadata())
        .keep_trying(config.unattended)
        .input_muted(true)
        .input_hardware_enabled(hardware.ends().microphone)
        .output_hardware_enabled(hardware.ends().output);
    #[cfg(windows)]
    {
        options = options.on_socket(crate::network::mark_voice);
    }
    if let Some((channel, password)) = config.channel {
        options = options.channel_id(ChannelId(channel));
        if !password.is_empty() {
            options = options.channel_password(password);
        }
    }
    let mut connection = options.connect().map_err(connection_error)?;
    let mut traffic = TrafficMeter::new(Instant::now());
    let mut reported_transmission = false;
    let flow = Rc::new(RefCell::new(Flow::default()));
    let mut streams = streaming::Session::new(
        events.clone(),
        config.video_surfaces.clone(),
        config.streaming_visible.clone(),
        hub::Foreground::new(config.hub.clone(), config.id),
        flow.clone(),
    );
    // Names this connection in the log, as the app's own lines do.
    let session = config.id.0;
    let result = async {
        let mut controls = Controls::new(Instant::now());
        // The request in flight, and the subscription the server last settled on.
        let mut subscription: Option<(Ticket, bool)> = None;
        let mut subscribed: Option<bool> = None;
        let mut connected = false;
        // Whether a connection was ever made: only a first connect gives up after a while. One
        // that dropped keeps coming back for as long as the library keeps trying.
        let mut been_connected = false;
        // Why a dropped connection isn't back yet, for the reconnecting strip.
        let mut cause = Cause::NoAnswer;
        // The server kicked or banned you, which it says just before it closes the connection.
        let mut sent_away: Option<Refusal> = None;
        let deadline = Instant::now();
        let mut sent = 0;
        let mut received = 0;
        let mut last_meter = Instant::now();
        let mut meter = MeterDelivery::default();
        let mut last_usage = Instant::now();
        // Whether the server has gone quiet; logged when that starts and ends.
        let mut unstable = false;
        let mut last_server_request = Instant::now() - usage::SERVER_REFRESH_INTERVAL;
        let mut server_usage: Option<ServerUsage> = None;
        let mut pending_info: Option<(Ticket, ClientId, Option<ChannelId>, Instant)> = None;
        let mut channel_polls = ChannelPolls::default();
        let mut layout = crate::server_layout::Recorder::default();
        // When the layout goes to the log: a moment after a change, as joining a large server
        // brings its channels and roles in dozens of batches.
        let mut layout_due: Option<Instant> = None;
        let mut icons = crate::icon_downloads::Downloads::default();
        // Those the app waits for; the rest are for the log.
        let mut icons_wanted: HashSet<u32> = HashSet::new();
        let mut last_info_check = Instant::now() - usage::REFRESH_INTERVAL;
        let mut pending_join: Option<(Ticket, u64, Instant)> = None;
        // The password that join came with, kept apart from it so nothing prints it.
        let mut join_password = String::new();
        let mut watch = crate::network::Watch::default();
        watch.begin(crate::network::local_address(None));
        // Whether this computer had a way to the server at the last look; logged when it changes.
        let reachable = Cell::new(true);
        let mut nickname = Nickname::new(config.nickname);
        let mut away = Away::default();
        let mut full = FullChannels::default();
        let mut server_info_enabled = true;
        let mut last_voice = None;
        let mut last_whisper: Option<Instant> = None;
        // Who the next batch brings into view from a channel that can't be seen into.
        let mut were_here = BTreeSet::new();
        // What those the next batch kicks or bans were given with it.
        let mut given = BTreeMap::new();
        let mut whisperers = Whisperers::default();
        let mut outgoing = Outgoing::default();
        let mut speakers = Speakers::default();
        // Whether the channel you are in has a codec Flexspeak can talk in.
        let mut speaks_codec = true;
        let mut music_bots = BTreeSet::new();
        // What this server last told the app about the shared devices; `None` until it has.
        let mut reported_devices: Option<hub::Devices> = None;
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        enum Step { Network(Option<Result<StreamItem, tsclientlib::Error>>), Command(Option<Command>), Media(u64, Option<streaming::MediaEvent>), Voice(Option<Voice>), Tick }
        // What was asked for people and is still being answered.
        let mut batches = Batches::new(session);
        // The pokes among it, and what to tell of each once the server has taken it.
        let mut pokes: HashMap<Ticket, Event> = HashMap::new();
        // The moves among it that are for several people at once: whom, and where to.
        let mut moves: HashMap<Ticket, (Vec<u16>, ChannelId)> = HashMap::new();
        // The group lists asked for, until each is answered.
        let mut group_lists: HashSet<Ticket> = HashSet::new();
        // Text messages in flight, with the chat's number for each, so a refusal names the
        // message it refuses.
        let mut chats: HashMap<Ticket, Option<u64>> = HashMap::new();
        // Stats pages waiting on the server: each question asked, and what has come back.
        let mut stats_tickets: HashMap<Ticket, (ClientId, StatsPart)> = HashMap::new();
        let mut stats_requests: HashMap<ClientId, StatsRequest> = HashMap::new();
        // Descriptions waited for, and the channel whose is asked for again when it's changed.
        let mut descriptions: HashMap<Ticket, ChannelId> = HashMap::new();
        let mut described: Option<ChannelId> = None;
        // The connection dropped and the library is making a new one, so whatever belonged to the
        // old one goes: when the library says it dropped, or at once when we asked it to, before
        // anything else here can read a state that is no longer there.
        macro_rules! lose {
            ($cause:expr) => {{
                cause = $cause;
                unstable = false;
                layout_due = None;
                streams.reset();
                *flow.borrow_mut() = Flow::default();
                // The new connection numbers its commands afresh, so nothing still waiting on an
                // old one may take a new one's reply. A message may have gone all the same, so
                // its line stays as shown, as after an answer that never came.
                if !chats.is_empty() {
                    let _ = events.try_send(Event::Warning { source: Source::Chat, detail: sentence(NO_ANSWER) });
                }
                chats.clear();
                report_outcome(events, batches.lost());
                pokes.clear();
                moves.clear();
                group_lists.clear();
                stats_tickets.clear();
                stats_requests.clear();
                for (_, id) in descriptions.drain() {
                    let _ = events.try_send(Event::ChannelDescription { channel: id.0, description: Description::Failed });
                }
                described = None;
                controls.reconnect(Instant::now());
                subscription = None;
                subscribed = None;
                connected = false;
                audio.set_can_send(false, false);
                audio.set_silent(true);
                audio.clear_playback();
                server_usage = None;
                pending_info = None;
                channel_polls = ChannelPolls::default();
                icons.again();
                pending_join = None;
                join_password.clear();
                watch.begin(crate::network::local_address(connection.get_server_address()));
                nickname.lost();
                away.lost(Instant::now());
                hardware.lost(Instant::now());
                full = FullChannels::default();
                last_voice = None;
                speakers.clear();
                music_bots.clear();
                whisperers.heard.clear();
                outgoing = Outgoing::default();
                let network = traffic.reset_transport(Instant::now());
                let _ = events.try_send(Event::Usage { network, connection: ConnectionUsage::default() });
                let _ = events.try_send(Event::Status(CONNECTION_LOST.into()));
            }};
        }
        loop {
            let step = {
                let mut stream = connection.events();
                let next_event = futures::future::poll_fn(|context| {
                    // Time individual polls, not the wait between network events.
                    let _trace = profiler::scope(Category::Network, "network.poll");
                    stream.poll_next_unpin(context)
                });
                tokio::select! {
                    command = async {
                        match early.pop_front() {
                            Some(command) => Some(command),
                            None => commands.recv().await,
                        }
                    } => Step::Command(command),
                    event = next_event => Step::Network(event),
                    (generation, event) = streams.next_media() => Step::Media(generation, event),
                    voice = audio.next_voice() => Step::Voice(voice),
                    _ = tick.tick() => Step::Tick,
                }
            };
            match step {
                Step::Command(None | Some(Command::Stop)) => break,
                // A mute or deafen holds here at once, and reaches the server as soon as there is
                // one: now, or when a dropped connection is back. The tree changes only when the
                // server says so.
                Step::Command(Some(Command::Mute(value))) => {
                    controls.desired.muted = value;
                    if value { audio.set_can_send(false, false); }
                    controls.changed(&mut flow.borrow_mut(), Instant::now());
                    let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending: controls.pending.is_some() || controls.confirmed != Some(controls.desired) });
                },
                Step::Command(Some(Command::Deafen(value))) => {
                    controls.desired.deafened = value;
                    audio.set_silent(value || !connected);
                    audio.clear_playback();
                    audio.set_can_send(false, false);
                    controls.changed(&mut flow.borrow_mut(), Instant::now());
                    let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending: controls.pending.is_some() || controls.confirmed != Some(controls.desired) });
                },
                // Neither waits for a connection to be asked for: the next one is told.
                Step::Command(Some(Command::Rename(name))) => nickname.choose(name),
                Step::Command(Some(Command::Away(message))) => away.set(message, Instant::now()),
                // Connected, a new connection; waiting for the next attempt, that attempt now.
                Step::Command(Some(command @ (Command::Reconnect | Command::Identity(_)))) => {
                    if let Command::Identity(NewIdentity(identity)) = command {
                        connection.set_identity(identity);
                    }
                    connection.reconnect();
                    if connected && connection.get_state().is_err() {
                        lose!(Cause::Requested);
                    }
                },
                Step::Command(Some(command)) => {
                    if !connected {
                        // Written before the window heard of the drop: this one never went.
                        if let Command::Chat(_, _, number) = command {
                            let _ = events.try_send(Event::ChatRefused(number, "The connection was lost.".into()));
                        }
                        continue;
                    }
                    let state = connection.get_state()?;
                    // These only queue a packet: nothing the tree shows can have changed yet.
                    let tree_unchanged = matches!(command, Command::Chat(..) | Command::Poke(..) | Command::RequestGroups | Command::MemberStats(_) | Command::ChannelDescription(_) | Command::Icons(_));
                    let resumed_in = match &command {
                        Command::ResumeSharing(channel, _) => Some(*channel),
                        _ => None,
                    };
                    match command {
                        // Handled above, whether connected or not.
                        Command::Mute(_) | Command::Deafen(_) | Command::Rename(_) | Command::Away(_) | Command::Reconnect | Command::Identity(_) => {},
                        Command::Join(id, password) => {
                            let now = Instant::now();
                            if flow.borrow().cooling_down(now) {
                                let _ = events.try_send(Event::Warning { source: Source::Join, detail: slowed(flow.borrow().wait_seconds(now)) });
                                continue;
                            }
                            if pending_join.is_some() {
                                let _ = events.try_send(Event::Warning { source: Source::Join, detail: "You're already on your way to another channel.".into() });
                                continue;
                            }
                            let refusal = match state.channels.get(&ChannelId(id)) {
                                Some(channel) => channel_join_access(channel).refusal(),
                                None => Some(NO_CHANNEL),
                            };
                            if let Some(refusal) = refusal {
                                let _ = events.try_send(Event::Warning { source: Source::Join, detail: sentence(refusal) });
                                continue;
                            }
                            if let Some(client) = state.clients.get(&state.own_client) {
                                let handle = flow.borrow_mut().enqueue(client.client_move(ChannelId(id)).set_password(&password).to_packet(), Operation::Join)?;
                                pending_join = Some((handle, id, Instant::now()));
                                join_password = password;
                            }
                        },
                        Command::RefreshStreams => streams.refresh(&mut connection),
                        Command::Refresh => {}
                        Command::Icons(asked) => for icon in asked.into_iter().rev() {
                            icons.want(icon, true);
                            icons_wanted.insert(icon);
                        },
                        Command::WatchStream(id) => {
                            if flow.borrow().cooling_down(Instant::now()) {
                                let _ = events.try_send(Event::Warning { source: Source::Flood, detail: slowed(flow.borrow().wait_seconds(Instant::now())) });
                                continue;
                            }
                            if let Err(error) = streams.watch(&mut connection, &id) {
                                let _ = events.try_send(Event::Warning { source: Source::StreamWatch, detail: error.to_string() });
                            }
                        },
                        Command::StopWatching(id) => streams.stop(&mut connection, id.as_deref(), streaming::Phase::Stopped, "Stopped watching"),
                        Command::Poke(ids, message) => {
                            let message: String = message.chars().filter(|c| !c.is_control()).take(100).collect();
                            let mut batch = Batch::new(Asked::Poke);
                            for client in ids.into_iter().filter_map(|id| state.clients.get(&ClientId(id))) {
                                let person = batch.person(&client.name);
                                let queued = flow.borrow_mut().enqueue(client.poke(&message), Operation::Poke);
                                if let Ok(ticket) = &queued {
                                    pokes.insert(*ticket, poke_sent(client, &message));
                                }
                                batch.queued(person, queued);
                            }
                            report_outcome(events, batches.add(batch));
                        },
                        Command::Chat(target, text, number) => {
                            // A client the tree doesn't show, such as a server query client, is
                            // written to all the same: the server says if they have gone.
                            let target = match target {
                                ChatTarget::Channel => tsclientlib::MessageTarget::Channel,
                                ChatTarget::Server => tsclientlib::MessageTarget::Server,
                                ChatTarget::Client(id) => tsclientlib::MessageTarget::Client(ClientId(id)),
                            };
                            match flow.borrow_mut().enqueue(state.send_message(target, &text), Operation::Chat) {
                                Ok(ticket) => { chats.insert(ticket, number); },
                                Err(_) => { let _ = events.try_send(Event::ChatRefused(number, sentence(TOO_MANY))); },
                            }
                        },
                        Command::Move(ids, channel) => {
                            if !state.channels.contains_key(&ChannelId(channel)) {
                                let _ = events.try_send(Event::Warning { source: Source::Move, detail: sentence(NO_CHANNEL) });
                                continue;
                            }
                            let going = to_move(state, &ids, ChannelId(channel));
                            if going.len() < 2 {
                                report_outcome(events, batches.add(move_each(state, &mut flow.borrow_mut(), &ids, ChannelId(channel))));
                                continue;
                            }
                            let mut batch = Batch::new(Asked::Move);
                            for client in &going {
                                batch.person(&client.name);
                            }
                            let going: Vec<ClientId> = going.iter().map(|client| client.id).collect();
                            let queued = flow.borrow_mut().enqueue(move_together_packet(&going, ChannelId(channel)), Operation::Move);
                            if let Ok(ticket) = &queued {
                                moves.insert(*ticket, (ids, ChannelId(channel)));
                            }
                            batch.queued_together(queued);
                            report_outcome(events, batches.add(batch));
                        },
                        Command::Moderate(ids, action, reason) => {
                            let reason: String = reason.chars().filter(|c| !c.is_control()).take(80).collect();
                            let mut batch = Batch::new(Asked::Moderate(action));
                            for client in ids.into_iter().filter_map(|id| state.clients.get(&ClientId(id))).filter(|client| client.id != state.own_client) {
                                let person = batch.person(&client.name);
                                batch.queued(person, flow.borrow_mut().enqueue(moderation_packet(client.id, action, &reason), Operation::Moderate));
                            }
                            report_outcome(events, batches.add(batch));
                        },
                        Command::SetGroups(ids, edit) => {
                            let mut batch = Batch::new(Asked::Groups);
                            for client in ids.into_iter().filter_map(|id| state.clients.get(&ClientId(id))) {
                                let person = batch.person(&client.name);
                                for packet in group_packets(client, &edit) {
                                    batch.queued(person, flow.borrow_mut().enqueue(packet, Operation::Groups));
                                }
                            }
                            report_outcome(events, batches.add(batch));
                        },
                        Command::RequestGroups => {
                            for packet in [c2s::OutServerGroupListRequestMessage::new(), c2s::OutChannelGroupListRequestMessage::new()] {
                                match flow.borrow_mut().enqueue(packet, Operation::GroupLists) {
                                    Ok(ticket) => { group_lists.insert(ticket); },
                                    Err(_) => { let _ = events.try_send(Event::Warning { source: Source::Groups, detail: sentence(TOO_MANY) }); },
                                }
                            }
                        },
                        Command::MemberStats(id) => {
                            let Some(client) = state.clients.get(&ClientId(id)) else { continue; };
                            let mut asked = StatsRequest::default();
                            // Asked again: what became of the last time's questions is no matter.
                            stats_tickets.retain(|_, (asked, _)| *asked != ClientId(id));
                            for (packet, part) in [(client.variables().to_packet(), StatsPart::Variables), (client.connection_info().to_packet(), StatsPart::Connection)] {
                                match flow.borrow_mut().enqueue(packet, Operation::MemberStats) {
                                    Ok(ticket) => { stats_tickets.insert(ticket, (ClientId(id), part)); },
                                    Err(_) => asked.lose(part),
                                }
                            }
                            if asked.complete() {
                                let _ = events.try_send(Event::MemberStats { id, stats: MemberStats { complete: true, unanswered: true, ..MemberStats::default() } });
                            } else {
                                stats_requests.insert(ClientId(id), asked);
                            }
                        },
                        Command::ChannelDescription(id) => {
                            let id = ChannelId(id);
                            described = Some(id);
                            // What it was when last asked for shows until the answer is in.
                            let known = description(state, id);
                            if let Some(description) = known.clone() {
                                let _ = events.try_send(Event::ChannelDescription { channel: id.0, description });
                            }
                            match ask_description(state, id, &flow) {
                                Some(ticket) => { descriptions.insert(ticket, id); },
                                None if known.is_none() => { let _ = events.try_send(Event::ChannelDescription { channel: id.0, description: Description::Failed }); },
                                None => {},
                            }
                        },
                        Command::StartSharing(options) | Command::ResumeSharing(_, options) => {
                            streams.sync(&mut connection);
                            let state = connection.get_state()?;
                            let channel = state.clients.get(&state.own_client).map(|own| own.channel.0);
                            // Moved since the window last heard: nothing goes live elsewhere.
                            if resumed_in.is_some() && resumed_in != channel {
                                tracing::info!(target: "flexspeak::stream", "not sharing again: the channel changed");
                                continue;
                            }
                            let result = if !connected || !(resumed_in.is_some() || streams.foreground()) {
                                Err(anyhow::anyhow!("Open this server to share on it."))
                            } else if !connection.get_state()?.server.version.starts_with("6.") {
                                Err(anyhow::anyhow!("Sharing screens needs a TeamSpeak 6 server."))
                            } else {
                                streams.publisher.start(options)
                            };
                            if let Err(error) = result { streams.publisher.not_started(&error); }
                        },
                        // It ended in the meantime, which is told by itself.
                        Command::ConfigureSharing(key, live) => if let Err(error) = streams.publisher.configure(key, live) {
                            tracing::debug!(target: "flexspeak::stream", session, "a share wasn't changed: {error:#}");
                        },
                        Command::StopSharing(key) => streams.publisher.stop(key, "Stopped sharing"),
                        Command::PreviewSharing(key, on) => streams.publisher.set_preview(key, on),
                        Command::DecideViewer(key, id, allow) => streams.publisher.decide(key, id, allow),
                        Command::Stop => break,
                    }
                    if !tree_unchanged {
                        let _ = events.try_send(Event::State(snapshot(&connection, hide_system.load(Ordering::Relaxed), &full)?));
                    }
                },
                // Between connections only news of getting one back is read. Anything else came
                // from the lost one, and would look for a state that is gone.
                Step::Network(Some(Ok(event))) if connection.get_state().is_err() && !matches!(event,
                    StreamItem::DisconnectedTemporarily(_) | StreamItem::NextReconnect { .. }
                    | StreamItem::IdentityLevelIncreasing(_) | StreamItem::IdentityLevelIncreased) => {
                    tracing::debug!(target: "flexspeak::connection", session, "dropped an event from a lost connection");
                },
                Step::Network(Some(Ok(event))) => match event {
                    StreamItem::CameFromChannel(client) => { were_here.insert(client.0); },
                    StreamItem::SentAway { client, message, ban_time } => {
                        let ban = ban_time.and_then(|time| Duration::try_from(time).ok());
                        given.insert(client.0, (Typed::line(&message, 200), ban));
                    },
                    StreamItem::BookEvents(changes) => {
                        let were_here = std::mem::take(&mut were_here);
                        let given = std::mem::take(&mut given);
                        outgoing.tree_changed();
                        // The first batch is everyone already here, not people arriving.
                        let first_batch = !connected;
                        if !connected {
                            connected = true;
                            if !been_connected {
                                // Every voice packet passes this thread, so it runs ahead of
                                // ordinary work like the audio thread does. Not before: the
                                // server's puzzle can take a while.
                                hub::prioritize_audio_thread();
                            }
                            nickname.connected(been_connected, Instant::now());
                            away.connected(Instant::now());
                            been_connected = true;
                            watch.begin(crate::network::local_address(connection.get_server_address()));
                            traffic.reset_transport(Instant::now());
                            last_usage = Instant::now();
                            server_info_enabled = true;
                            last_server_request = Instant::now() - usage::SERVER_REFRESH_INTERVAL;
                            let _ = events.try_send(Event::Connected(audio.description().to_owned()));
                            if let Ok(state) = connection.get_state() {
                                let _ = events.try_send(Event::Welcome { server: state.server.name.clone(), lines: welcome(state) });
                            }
                            controls.reconnect(Instant::now());
                            subscribed = None;
                            subscription = None;
                        }
                        let state = connection.get_state()?;
                        let own = state.clients.get(&state.own_client);
                        if let Some(own) = own {
                            // The others here come in little by little.
                            nickname.shown_as(&own.name, |name| held_by_yourself(state, name), Instant::now());
                        }
                        let own_channel = own.map(|client| client.channel);
                        channel_polls.sync(own_channel, state.clients.values()
                            .filter(|client| client.id != state.own_client && Some(client.channel) == own_channel)
                            .map(|client| client.id));
                        // What happened goes before the membership it led to, so a kick is known
                        // by the time your change of channel arrives and isn't heard as a move too.
                        if !first_batch {
                            let hide = hide_system.load(Ordering::Relaxed);
                            let happened: Vec<_> = changes.iter()
                                .filter(|change| !(hide && about_system_client(state, change)))
                                .filter_map(|change| activity(state, change, &were_here, &given)).collect();
                            sent_away = sent_away.or_else(|| happened.iter().find(|done| done.is_self).and_then(|done| match done.kind {
                                ActivityKind::KickedFromServer => Some(Refusal::Kicked(done.by.clone())),
                                ActivityKind::Banned => Some(Refusal::Banned(done.by.clone())),
                                _ => None,
                            }));
                            if !happened.is_empty() {
                                let _ = events.try_send(Event::Activity(happened));
                            }
                        }
                        // Deliver membership first so new-channel samples cannot populate the old view.
                        // A batch of nothing but chat lines leaves the tree as it was.
                        if first_batch || !changes.iter().all(|change| matches!(change, BookEvent::Message { .. })) {
                            let snapshot = snapshot(&connection, hide_system.load(Ordering::Relaxed), &full)?;
                            if crate::server_layout::wanted() {
                                layout_due.get_or_insert(Instant::now() + LAYOUT_SETTLES);
                            }
                            let _ = events.try_send(Event::State(snapshot));
                        }
                        for change in &changes {
                            if let BookEvent::Message { target, invoker, message } = change {
                                let clean = |text: &str, limit: usize| text.chars().filter(|c| !c.is_control()).take(limit).collect::<String>();
                                // Filed under the identity the channel tree shows for them, so a
                                // click on their row finds the same conversation.
                                let key_of = |id: ClientId, fallback: Option<&tsclientlib::UidBuf>| {
                                    let uid = state.clients.get(&id).and_then(|client| client.uid.as_ref()).or(fallback);
                                    chat_key(&uid.map_or_else(String::new, |uid| uid_key(&uid.0)), id.0)
                                };
                                let from = clean(&invoker.name, 64);
                                let sender = key_of(invoker.id, invoker.uid.as_ref());
                                let own = invoker.id == state.own_client;
                                let (scope, peer) = match target {
                                    tsclientlib::MessageTarget::Poke(_) => {
                                        let _ = events.try_send(Event::Poked { from, key: sender, sender: invoker.id.0, message: clean(&crate::chat::untabbed(message), 200) });
                                        continue;
                                    },
                                    tsclientlib::MessageTarget::Server => (crate::chat::Scope::Server, String::new()),
                                    tsclientlib::MessageTarget::Channel => (crate::chat::Scope::Channel, String::new()),
                                    // Your own private message comes back addressed to them.
                                    tsclientlib::MessageTarget::Client(to) if own => (
                                        crate::chat::Scope::Private(key_of(*to, None)),
                                        state.clients.get(to).map_or_else(String::new, |client| clean(&client.name, 64)),
                                    ),
                                    tsclientlib::MessageTarget::Client(_) => (crate::chat::Scope::Private(sender.clone()), from.clone()),
                                };
                                // The writer's uid as the server wrote it, for shared channel history.
                                let uid = invoker.uid.as_ref()
                                    .or_else(|| state.clients.get(&invoker.id).and_then(|client| client.uid.as_ref()))
                                    .map_or_else(String::new, |uid| uid_text(&uid.0));
                                // Where you are as of this batch, which the tree on screen may not
                                // show yet if its update was dropped on the way.
                                let channel = state.clients.get(&state.own_client).map_or(0, |client| client.channel.0);
                                let _ = events.try_send(Event::Chat(crate::chat::Incoming { scope, own, sender: invoker.id.0, who: sender, uid, channel, from, peer, text: message.clone() }));
                                continue;
                            }
                            if let BookEvent::PropertyAdded { id: PropertyId::ConnectionClientData(id), .. }
                                | BookEvent::PropertyChanged { id: PropertyId::ConnectionClientData(id), .. } = change
                                && let Some(data) = state.clients.get(id).and_then(|client| client.connection_data.as_ref()) {
                                let sample = ServerUsage::new(data, Instant::now());
                                if *id == state.own_client {
                                    server_usage = Some(sample);
                                } else if channel_polls.peers.contains_key(id) {
                                    let _ = events.try_send(Event::ClientUsage { id: id.0, result: Ok(sample) });
                                }
                            }
                            let answered = match change {
                                BookEvent::PropertyAdded { id: PropertyId::OptionalClientData(id), .. }
                                    | BookEvent::PropertyChanged { id: PropertyId::OptionalClientData(id), .. } => Some((*id, StatsPart::Variables)),
                                BookEvent::PropertyAdded { id: PropertyId::ConnectionClientData(id), .. }
                                    | BookEvent::PropertyChanged { id: PropertyId::ConnectionClientData(id), .. } => Some((*id, StatsPart::Connection)),
                                _ => None,
                            };
                            if let Some((id, part)) = answered && let Some(asked) = stats_requests.get_mut(&id) {
                                asked.answer(part);
                                let stats = state.clients.get(&id).map(|client| member_stats(client, asked)).unwrap_or_default();
                                if asked.complete() { stats_requests.remove(&id); }
                                let _ = events.try_send(Event::MemberStats { id: id.0, stats });
                            }
                            // The server says that a description was changed, not to what.
                            if let BookEvent::PropertyRemoved { id: PropertyId::OptionalChannelData(id), .. } = change
                                && described == Some(*id)
                                && let Some(ticket) = ask_description(state, *id, &flow) {
                                descriptions.insert(ticket, *id);
                            }
                        }
                        let speaks = update_codec(&connection, &audio)?;
                        if speaks != speaks_codec {
                            speaks_codec = speaks;
                            let _ = events.try_send(if speaks {
                                Event::Recovered(Source::Codec)
                            } else {
                                Event::Warning { source: Source::Codec, detail: NO_CODEC.into() }
                            });
                        }
                        streams.sync(&mut connection);
                    },
                    StreamItem::Audio(packet) => {
                        received += 1;
                        let whisper = matches!(packet.data().data(), AudioData::S2CWhisper { .. });
                        // Whispers turned off in Settings are dropped unheard, with no cue.
                        if whisper && !config.whisper.accept.load(Ordering::Acquire) {
                            continue;
                        }
                        if let AudioData::S2CWhisper { from, data, .. } = packet.data().data()
                            && !data.is_empty()
                            && !controls.desired.deafened
                        {
                            let now = Instant::now();
                            // One cue for a whisper, however many packets it takes.
                            if last_whisper.is_none_or(|at| now.saturating_duration_since(at) >= WHISPER_GAP) {
                                let name = connection.get_state()?.clients.get(&ClientId(*from)).map_or_else(String::new, |client| client.name.chars().filter(|c| !c.is_control()).take(64).collect());
                                let _ = events.try_send(Event::Activity(vec![Activity { kind: ActivityKind::Whispered, name, uid: String::new(), by: By::default(), channel: String::new(), is_self: false, entered_yours: true, left_yours: false }]));
                            }
                            last_whisper = Some(now);
                            whisperers.packet(*from, now);
                            config.whisper.hear(now);
                        }
                        if let AudioData::S2C { from, data, codec, .. } | AudioData::S2CWhisper { from, data, codec, .. } = packet.data().data() {
                            speakers.packet(*from, data.is_empty(), Instant::now());
                            let known = music_bots.contains(from);
                            let bot = still_music_bot(known, data.is_empty(), *codec, || from_music_bot(&connection, *from, *codec));
                            if bot != known {
                                let mut bots = music_bots.clone();
                                if bot {
                                    bots.insert(*from);
                                } else {
                                    bots.remove(from);
                                }
                                if events.try_send(Event::MusicBots(bots.clone())).is_ok() {
                                    music_bots = bots;
                                }
                            }
                        }
                        if !controls.desired.deafened && connection.can_receive_audio() {
                            let mut playback = sender_playback(&connection, &config.listening, &packet);
                            if !whisper {
                                playback.gain *= config.whisper.others(Instant::now());
                            }
                            audio.receive(packet, playback);
                        }
                    },
                    StreamItem::IdentityLevelIncreasing(level) => { let _ = events.try_send(Event::Status(format!("Preparing server identity (security level {level})…"))); },
                    // One we asked for was handled when we asked.
                    StreamItem::DisconnectedTemporarily(reason) => if connected { lose!(Cause::of_loss(reason)); },
                    StreamItem::NextReconnect { delay, failed } => {
                        if let Some(error) = &failed {
                            cause = Cause::of_attempt(error);
                        }
                        let _ = events.try_send(Event::Reconnecting { wait: delay, cause });
                    },
                    StreamItem::MessageResult(handle, result) => {
                        let reply = flow.borrow_mut().result(handle, result, Instant::now());
                        if let Some(reply) = reply {
                            let ticket = reply.ticket;
                            if reply.flooded {
                                let _ = events.try_send(Event::Limited);
                                // What Flexspeak resends by itself only shows in the footer;
                                // something you asked for that didn't happen gets a message. For
                                // a text message, a join and what was asked for people that is
                                // the one any other refusal gets below, which says what it is
                                // about and, for a text message, puts its text back in its box.
                                let told_below = chats.contains_key(&ticket) || batches.holds(ticket)
                                    || pending_join.is_some_and(|(pending, _, _)| pending == ticket);
                                if !reply.operation.retried() && !told_below {
                                    tracing::info!(target: "flexspeak::connection", session, operation = reply.operation.label(), "not sent again");
                                    let _ = events.try_send(Event::Warning { source: Source::Flood, detail: slowed(flow.borrow().wait_seconds(Instant::now())) });
                                }
                            }
                            if reply.recovered { let _ = events.try_send(Event::Recovered(Source::Flood)); }
                            if controls.reply(ticket, reply.result.is_ok(), reply.flooded) {
                                let pending = controls.confirmed != Some(controls.desired) && (reply.flooded || reply.result.is_ok());
                                let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending });
                                if reply.result.is_ok() && !pending {
                                    let _ = events.try_send(Event::Recovered(Source::Controls));
                                } else if !reply.flooded && let Err(error) = &reply.result {
                                    log_refusal(session, Source::Controls, error);
                                    let _ = events.try_send(Event::Warning { source: Source::Controls, detail: format!("Others can't see the change: {}.", refusal(error)) });
                                }
                            } else if let Some((_, wanted)) = subscription.filter(|(pending, _)| *pending == ticket) {
                                subscription = None;
                                if !reply.flooded { subscribed = Some(wanted); }
                                if reply.result.is_ok() { let _ = events.try_send(Event::Recovered(Source::Subscription)); }
                                else if !reply.flooded && let Err(error) = &reply.result {
                                    log_refusal(session, Source::Subscription, error);
                                    let _ = events.try_send(Event::Warning { source: Source::Subscription, detail: format!("People in other channels may be missing: {}.", refusal(error)) });
                                }
                            } else if let Some(number) = chats.remove(&ticket) {
                                match &reply.result {
                                    Ok(()) => { let _ = events.try_send(Event::Done(Source::Chat)); },
                                    Err(error) => {
                                        log_refusal(session, Source::Chat, error);
                                        if denied(error) {
                                            let _ = events.try_send(Event::PermissionDenied);
                                        }
                                        let detail = if reply.flooded {
                                            slowed(flow.borrow().wait_seconds(Instant::now()))
                                        } else {
                                            sentence(refusal(error))
                                        };
                                        let _ = events.try_send(Event::ChatRefused(number, detail));
                                    },
                                }
                            } else if batches.holds(ticket) {
                                if let Some(sent) = pokes.remove(&ticket).filter(|_| reply.result.is_ok()) {
                                    let _ = events.try_send(sent);
                                }
                                let together = moves.remove(&ticket);
                                if let Some((ids, channel)) = together.filter(|_| reply.result.is_err() && !reply.flooded) {
                                    // One of them can't be moved. Whoever isn't there is asked
                                    // for alone, which moves the others and says who it was.
                                    batches.forget(ticket);
                                    let batch = move_each(connection.get_state()?, &mut flow.borrow_mut(), &ids, channel);
                                    report_outcome(events, batches.add(batch));
                                } else {
                                    let wait = flow.borrow().wait_seconds(Instant::now());
                                    report_outcome(events, batches.answered(ticket, &reply.result, wait));
                                }
                            } else if group_lists.remove(&ticket) {
                                if !reply.flooded && group_lists.is_empty() && groups_missing(connection.get_state()?) {
                                    let _ = events.try_send(Event::GroupsHidden);
                                }
                            } else if icons.asked(ticket) {
                                // Taken, the file itself is on its way.
                                if reply.flooded {
                                    icons.again();
                                } else if let Err(error) = &reply.result && let Some(icon) = icons.refused() {
                                    layout.missing(icon, &error.to_string());
                                    if icons_wanted.remove(&icon) { let _ = events.try_send(Event::Icon(icon, None)); }
                                }
                            } else if streams.message_result(&mut connection, ticket, &reply.result) {
                            } else if nickname.waits_for(ticket) {
                                let answer = nickname.answered(reply.result.is_ok(), reply.flooded);
                                if let (Some(wanted), Err(error)) = (answer, &reply.result) {
                                    log_refusal(session, Source::Nickname, error);
                                    let state = connection.get_state()?;
                                    let _ = events.try_send(Event::NameRefused {
                                        wanted,
                                        still: state.clients.get(&state.own_client).map_or_else(String::new, |own| clean(&own.name, 64)),
                                        taken: error.error == tsclientlib::TsError::ClientNicknameInuse,
                                    });
                                }
                            } else if away.waits_for(ticket) {
                                let unwanted = away.answered(reply.result.is_ok(), reply.flooded, Instant::now());
                                if unwanted && let Err(error) = &reply.result {
                                    log_refusal(session, Source::Away, error);
                                    let _ = events.try_send(Event::Warning { source: Source::Away, detail: "The server refused it, so nobody sees that you're away.".into() });
                                }
                            } else if hardware.waits_for(ticket) {
                                hardware.answered(reply.flooded, Instant::now());
                            } else if let Some(id) = descriptions.remove(&ticket) {
                                // An answer arrives as a book change before its acknowledgement.
                                let description = match &reply.result {
                                    Ok(()) => description(connection.get_state()?, id).unwrap_or(Description::Text(Typed::default())),
                                    Err(error) => {
                                        tracing::info!(target: "flexspeak::connection", session, error = ?error.error, missing_permission = ?error.missing_permission, "description refused");
                                        if denied(error) { Description::Denied } else { Description::Failed }
                                    }
                                };
                                let _ = events.try_send(Event::ChannelDescription { channel: id.0, description });
                            } else if pending_join.is_some_and(|(pending, _, _)| pending == ticket) {
                                let (_, id, _) = pending_join.take().unwrap();
                                let password = std::mem::take(&mut join_password);
                                if reply.result.is_ok() && !password.is_empty() {
                                    let state = connection.get_state()?;
                                    if state.clients.get(&state.own_client).is_some_and(|client| client.channel.0 == id) {
                                        // A connection that drops comes back to this channel.
                                        connection.remember_channel_password(ChannelId(id), password);
                                    }
                                }
                                if let Err(error) = reply.result {
                                    if error.error == tsclientlib::TsError::ChannelAlreadyIn {
                                        // Being there is what the join was for.
                                        let _ = events.try_send(Event::Recovered(Source::Join));
                                    } else if error.error == tsclientlib::TsError::ChannelInvalidPassword {
                                        let _ = events.try_send(Event::ChannelPasswordRequired(id));
                                    } else {
                                        log_refusal(session, Source::Join, &error);
                                        if denied(&error) {
                                            let _ = events.try_send(Event::PermissionDenied);
                                        }
                                        let detail = if reply.flooded {
                                            slowed(flow.borrow().wait_seconds(Instant::now()))
                                        } else {
                                            join_refusal(&error)
                                        };
                                        let _ = events.try_send(Event::Warning { source: Source::Join, detail });
                                        if error.error == tsclientlib::TsError::ChannelMaxclientsReached {
                                            full.turned_away(connection.get_state()?, ChannelId(id));
                                            let _ = events.try_send(Event::State(snapshot(&connection, hide_system.load(Ordering::Relaxed), &full)?));
                                        }
                                    }
                                } else { let _ = events.try_send(Event::Recovered(Source::Join)); }
                            } else if let Some((id, part)) = stats_tickets.remove(&ticket) {
                                // An answer arrives as a book change before its acknowledgement.
                                // Without one (refused, or a reply the book couldn't take whole)
                                // that part stays unknown, so the page stops waiting for it.
                                if let Some(stats) = stats_without(&mut stats_requests, id, part, !reply.flooded, connection.get_state()?) {
                                    let _ = events.try_send(Event::MemberStats { id: id.0, stats });
                                }
                            } else if pending_info.is_some_and(|(pending, _, _, _)| pending == ticket) {
                                let (_, id, channel, _) = pending_info.take().unwrap();
                                if reply.result.is_err() && !reply.flooded {
                                    if id == connection.get_state()?.own_client {
                                        server_info_enabled = false;
                                        server_usage = None;
                                    } else if channel_polls.disable(id, channel) {
                                        let _ = events.try_send(Event::ClientUsage { id: id.0, result: Err("Server denied connection details.") });
                                    }
                                }
                            }
                        }
                    },
                    StreamItem::AudioChange(_) => { let _ = events.try_send(Event::State(snapshot(&connection, hide_system.load(Ordering::Relaxed), &full)?)); },
                    StreamItem::StreamCommand { name, content } => streams.notification(&mut connection, &name, &content),
                    StreamItem::FileDownload(handle, file) => if let Some((icon, request)) = icons.answered(handle) {
                        if flow.borrow_mut().answered(request, Instant::now()) { let _ = events.try_send(Event::Recovered(Source::Flood)); }
                        let keep = layout.keep(connection.get_state()?, icon);
                        let events = icons_wanted.remove(&icon).then(|| events.clone());
                        // Beside the connection, which carries your voice.
                        tokio::spawn(async move {
                            let read = crate::icon_downloads::read(file).await;
                            if let Err(error) = &read {
                                tracing::debug!(target: "flexspeak::connection", session, icon, %error, "icon not read");
                            }
                            let bytes = read.ok();
                            if let (Some(folder), Some(bytes)) = (keep, bytes.clone()) {
                                tokio::task::spawn_blocking(move || crate::server_layout::save(&folder, icon, &bytes));
                            }
                            if let Some(events) = events {
                                let _ = events.send(Event::Icon(icon, bytes)).await;
                            }
                        });
                    },
                    StreamItem::FiletransferFailed(handle, error) => if let Some((icon, request)) = icons.answered(handle) {
                        if flow.borrow_mut().answered(request, Instant::now()) { let _ = events.try_send(Event::Recovered(Source::Flood)); }
                        layout.missing(icon, &error.to_string());
                        if icons_wanted.remove(&icon) { let _ = events.try_send(Event::Icon(icon, None)); }
                    },
                    _ => {},
                },
                Step::Network(Some(Err(error))) => {
                    let error = connection_error(error);
                    let error = match sent_away.take() { Some(refusal) => error.context(refusal), None => error };
                    return Err(error).context("TeamSpeak connection failed");
                },
                Step::Network(None) => {
                    let error = anyhow::anyhow!("The server closed the connection.");
                    return Err(match sent_away.take() { Some(refusal) => error.context(refusal), None => error });
                },
                Step::Media(generation, event) => streams.media_event(&mut connection, generation, event),
                Step::Voice(None) => {}
                Step::Voice(Some(voice)) => {
                    if !connected { continue; }
                    let state = connection.get_state()?;
                    let can_send = controls.capture_allowed() && if voice.to.is_some() { can_whisper(state) } else { speaks_codec && connection.can_send_audio() };
                    // Empty packets end an utterance when push-to-talk or voice activation closes.
                    let packets = if can_send || voice.data.is_empty() { outgoing.packets(&voice, |target| resolve_whisper(state, target)) } else { Vec::new() };
                    if packets.is_empty() { continue; }
                    let own = state.own_client.0;
                    if !voice.data.is_empty() {
                        if audio.level().sqrt() > crate::audio::SPEAKING_METER {
                            speakers.packet(own, false, Instant::now());
                        }
                        sent += 1;
                        last_voice = Some(Instant::now());
                    }
                    let _trace = profiler::scope(Category::Network, "network.send_voice");
                    for packet in packets {
                        connection.send_audio(packet)?;
                    }
                },
                Step::Tick => {
                    if events.is_closed() { break; }
                    // A first connect that gets nowhere gives up; a dropped one doesn't.
                    if !connected && !been_connected && !config.unattended && deadline.elapsed() > Duration::from_secs(40) { return Err(anyhow::anyhow!("Connection timed out after 40 seconds.").context(Refusal::TimedOut)); }
                    {
                        // A device going away is reported, never a reason to disconnect.
                        let devices = audio.devices();
                        hardware.set(devices.ends, Instant::now());
                        if reported_devices.as_ref() != Some(&devices) && events.try_send(Event::Devices(devices.clone())).is_ok() {
                            reported_devices = Some(devices);
                        }
                        streams.publisher.set_voice_output(audio.output());
                        let can_send = connected && controls.capture_allowed() && speaks_codec && connection.can_send_audio();
                        let can_whisper = connected && controls.capture_allowed() && connection.get_state().is_ok_and(can_whisper);
                        audio.set_can_send(can_send, can_whisper);
                        audio.set_silent(controls.desired.deafened || !connected);
                        report_transmission(events, &mut reported_transmission, (can_send || can_whisper) && audio.transmitting());
                        let now = Instant::now();
                        speakers.report(now, |talking| events.try_send(Event::Talking(talking)).is_ok());
                        whisperers.report(now, |from, last| events.try_send(Event::Whispers { from, last }).is_ok());
                        let expired = flow.borrow_mut().expired(now);
                        for (ticket, operation) in expired {
                            if controls.unanswered(ticket) {
                                let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending: true });
                                let _ = events.try_send(Event::Warning { source: Source::Controls, detail: format!("Others can't see the change yet: {NO_ANSWER}. Trying again.") });
                            } else if let Some((_, wanted)) = subscription.filter(|(pending, _)| *pending == ticket) {
                                subscription = None;
                                subscribed = Some(wanted);
                                let _ = events.try_send(Event::Warning { source: Source::Subscription, detail: format!("People in other channels may be missing: {NO_ANSWER}.") });
                            } else if chats.remove(&ticket).is_some() {
                                // Unanswered, it may still have gone: its line stays as shown.
                                let _ = events.try_send(Event::Warning { source: Source::Chat, detail: sentence(NO_ANSWER) });
                            } else if batches.holds(ticket) {
                                pokes.remove(&ticket);
                                if let Some((ids, channel)) = moves.remove(&ticket) {
                                    // It may have worked all the same: only who isn't there is
                                    // asked for again.
                                    batches.forget(ticket);
                                    let batch = move_each(connection.get_state()?, &mut flow.borrow_mut(), &ids, channel);
                                    report_outcome(events, batches.add(batch));
                                } else {
                                    report_outcome(events, batches.unanswered(ticket));
                                }
                            } else if group_lists.remove(&ticket) {
                                if group_lists.is_empty() && groups_missing(connection.get_state()?) {
                                    let _ = events.try_send(Event::GroupsHidden);
                                }
                            } else if let Some((id, part)) = stats_tickets.remove(&ticket) {
                                if let Some(stats) = stats_without(&mut stats_requests, id, part, false, connection.get_state()?) {
                                    let _ = events.try_send(Event::MemberStats { id: id.0, stats });
                                }
                            } else if streams.timeout(&mut connection, ticket) {
                            } else if nickname.waits_for(ticket) {
                                nickname.unanswered();
                            } else if away.waits_for(ticket) {
                                away.unanswered(now);
                            } else if hardware.waits_for(ticket) {
                                hardware.answered(true, now);
                            } else if let Some(id) = descriptions.remove(&ticket) {
                                let _ = events.try_send(Event::ChannelDescription { channel: id.0, description: Description::Failed });
                            } else if pending_join.is_some_and(|(pending, _, _)| pending == ticket) {
                                pending_join = None;
                                let _ = events.try_send(Event::Warning { source: Source::Join, detail: sentence(NO_ANSWER) });
                            } else if pending_info.is_some_and(|(pending, _, _, _)| pending == ticket) {
                                let (_, id, channel, _) = pending_info.take().unwrap();
                                if id == connection.get_state()?.own_client { server_info_enabled = false; server_usage = None; }
                                else if channel_polls.disable(id, channel) { let _ = events.try_send(Event::ClientUsage { id: id.0, result: Err("Connection details timed out.") }); }
                            } else {
                                tracing::debug!(operation = operation.label(), "Expired obsolete command");
                            }
                        }
                        let address = connection.get_server_address();
                        let local = || {
                            let local = crate::network::local_address(address);
                            if reachable.replace(local.is_some()) != local.is_some() {
                                if local.is_some() {
                                    tracing::info!(target: "flexspeak::connection", session, "this computer has a way to the server again");
                                } else {
                                    tracing::warn!(target: "flexspeak::connection", session, "this computer has no way to the server: its network is gone");
                                }
                            }
                            local
                        };
                        if connected {
                            // Packets that no longer reach the server: connect anew now, not when
                            // half a minute without answers has made it certain.
                            if let Ok(silence) = connection.get_server_silence()
                                && let Some(change) = watch.connected(now, SystemTime::now(), silence, local) {
                                tracing::warn!(target: "flexspeak::connection", session, ?change, silent_ms = silence.as_millis() as u64, "connecting anew");
                                connection.reconnect();
                                if connection.get_state().is_err() {
                                    lose!(match change {
                                        crate::network::Change::Address => Cause::NetworkChanged,
                                        crate::network::Change::Woke => Cause::NoAnswer,
                                    });
                                    continue;
                                }
                            }
                        } else if (been_connected || config.unattended) && watch.waiting(now, SystemTime::now(), local) {
                            tracing::info!(target: "flexspeak::connection", session, "the network is back or another one; trying now");
                            connection.reconnect();
                        }
                        // None goes out before the server has sent you: what you are told here
                        // of yourself starts with that. No room among the commands is no reason to
                        // disconnect.
                        if connected && (nickname.due(now) || away.due(now) || hardware.due(now)) {
                            let state = connection.get_state()?;
                            let own = state.clients.get(&state.own_client);
                            if nickname.due(now)
                                && let Some(own) = own
                                && let Some(name) = nickname.next(&own.name, |name| state.clients.values().any(|client| client.name == name), now)
                            {
                                let command = state.client_update().set_name(&name).to_packet();
                                let ticket = flow.borrow_mut().enqueue(command, Operation::Rename).ok();
                                nickname.asked(name, ticket, now);
                            }
                            if away.due(now) && own.is_some() {
                                let command = state.client_update().set_away(away.message()).to_packet();
                                let ticket = flow.borrow_mut().enqueue(command, Operation::Away).ok();
                                away.told(ticket, now);
                            }
                            if hardware.due(now) && own.is_some() {
                                let ends = hardware.ends();
                                let command = state.client_update()
                                    .set_input_hardware_enabled(ends.microphone)
                                    .set_output_hardware_enabled(ends.output)
                                    .to_packet();
                                let ticket = flow.borrow_mut().enqueue(command, Operation::Hardware).ok();
                                hardware.told(ticket, now);
                            }
                        }
                        // Debug logging was switched off: what is left to fetch for it isn't needed.
                        if !crate::server_layout::wanted() && layout.stop() { icons.only(&icons_wanted); }
                        if connected && layout_due.is_some_and(|due| now >= due) {
                            layout_due = None;
                            if crate::server_layout::wanted() {
                                let snapshot = snapshot(&connection, hide_system.load(Ordering::Relaxed), &full)?;
                                for icon in layout.record(connection.get_state()?, &snapshot.channels) {
                                    icons.want(icon, false);
                                }
                            }
                        }
                        if connected && let Some(icon) = icons.tick(&mut flow.borrow_mut(), now) {
                            layout.missing(icon, "the server did not offer it");
                            if icons_wanted.remove(&icon) { let _ = events.try_send(Event::Icon(icon, None)); }
                        }
                        if connected && controls.needs_send(now) {
                            let desired = controls.desired;
                            let command = connection.get_state()?.client_update().set_input_muted(desired.muted).set_output_muted(desired.deafened);
                            let ticket = flow.borrow_mut().enqueue(command.to_packet(), Operation::Controls)?;
                            controls.pending = Some((ticket, desired));
                            let _ = events.try_send(Event::Controls { confirmed: controls.confirmed, pending: true });
                        }
                        let wanted = config.subscribe_all.load(Ordering::Relaxed);
                        if connected && subscribed != Some(wanted) && subscription.is_none() && !flow.borrow().cooling_down(now) {
                            let command = connection.get_state()?.server.set_subscribed(wanted);
                            subscription = Some((flow.borrow_mut().enqueue(command, Operation::Subscribe)?, wanted));
                        }
                        if pending_join.is_some_and(|(_, _, at)| now.duration_since(at) > Duration::from_secs(10)) {
                            if let Some((ticket, _, _)) = pending_join.take() { flow.borrow_mut().cancel(ticket); }
                            let _ = events.try_send(Event::Warning { source: Source::Join, detail: sentence(NO_ANSWER) });
                        }
                        if now.duration_since(last_usage) >= usage::REFRESH_INTERVAL {
                            if let Ok(stats) = connection.get_network_stats() {
                                let network = traffic.sample(&stats.total_bytes, now);
                                let mut quality = usage::connection_usage(stats, server_usage.as_ref(), last_voice, now);
                                quality.server_silent_seconds = connection.get_server_silence().ok().map(|silence| silence.as_secs());
                                audio.set_loss(quality.packet_loss_out);
                                if quality.unstable() != unstable {
                                    unstable = quality.unstable();
                                    if unstable {
                                        tracing::warn!(target: "flexspeak::connection", session, silent_seconds = quality.server_silent_seconds, "unstable");
                                    } else {
                                        tracing::info!(target: "flexspeak::connection", session, "stable again");
                                    }
                                }
                                let _ = events.try_send(Event::Usage { network, connection: quality });
                            }
                            last_usage = now;
                        }
                        // One request per second at most, shared by ourselves and current-channel peers.
                        if let Some((ticket, _, _, at)) = &mut pending_info && flow.borrow().queued(*ticket) {
                            // Not sent yet, it can't be late: an icon goes first, or the server wants a pause.
                            *at = now;
                        }
                        if pending_info.is_some_and(|(_, _, _, at)| now.duration_since(at) > Duration::from_secs(10)) {
                            let (ticket, id, channel, _) = pending_info.take().unwrap();
                            flow.borrow_mut().cancel(ticket);
                            if id == connection.get_state()?.own_client {
                                server_info_enabled = false;
                                server_usage = None;
                            } else if channel_polls.disable(id, channel) {
                                let _ = events.try_send(Event::ClientUsage { id: id.0, result: Err("Connection details timed out.") });
                            }
                        }
                        if connected && pending_info.is_none()
                            && flow.borrow().optional_ready(Operation::Statistics, now)
                            && now.duration_since(last_info_check) >= usage::REFRESH_INTERVAL {
                            last_info_check = now;
                            let state = connection.get_state()?;
                            let own = state.own_client;
                            let target = if server_info_enabled && now.duration_since(last_server_request) >= usage::SERVER_REFRESH_INTERVAL {
                                Some(own)
                            } else if config.channel_health_visible.load(Ordering::Relaxed) {
                                channel_polls.next_due(now)
                            } else { None };
                            if let Some(id) = target && let Some(client) = state.clients.get(&id) {
                                match flow.borrow_mut().enqueue(client.connection_info().to_packet(), Operation::Statistics) {
                                    Ok(handle) => pending_info = Some((handle, id, channel_polls.channel, now)),
                                    Err(_) if id == own => { server_info_enabled = false; server_usage = None; },
                                    Err(_) => {
                                        channel_polls.disable(id, channel_polls.channel);
                                        let _ = events.try_send(Event::ClientUsage { id: id.0, result: Err("Cannot request connection details.") });
                                    },
                                }
                                if id == own { last_server_request = now; } else { channel_polls.requested(id, now); }
                            }
                        }
                        if last_meter.elapsed() >= Duration::from_millis(100) {
                            meter.send(events, audio.level(), sent, received, audio.buffer_bytes());
                            last_meter = Instant::now();
                        }
                        if connected {
                            streams.tick(&mut connection);
                            flow.borrow_mut().flush(&mut connection, now)?;
                        }
                    }
                },
            }
        }
        Ok(())
    }.await;
    streams.publisher.stop(None, "Disconnected");
    streams.stop(
        &mut connection,
        None,
        streaming::Phase::Stopped,
        streaming::SESSION_ENDED,
    );
    close(&mut connection).await;
    if let Ok(stats) = connection.get_network_stats() {
        traffic.sample(&stats.total_bytes, Instant::now());
    }
    let _ = events.try_send(Event::Usage {
        network: traffic.reset_transport(Instant::now()),
        connection: ConnectionUsage::default(),
    });
    result
}

/// The microphone test: you hear yourself through the shared devices, by the settings a server
/// would hear you with.
pub(super) async fn run_loopback(
    config: Config,
    mut commands: mpsc::Receiver<Command>,
    events: &mpsc::Sender<Event>,
) -> Result<()> {
    let mut audio = attach(&config, true)?;
    audio.set_can_send(true, false);
    let mut reported_devices = None;
    let mut reported_transmission = false;
    let mut connected = false;
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_meter = Instant::now();
    let mut meter = MeterDelivery::default();
    loop {
        tokio::select! {
            command = commands.recv() => if let None | Some(Command::Stop) = command { break },
            // It goes to no server.
            _ = audio.next_voice() => {}
            _ = tick.tick() => {
                let devices = audio.devices();
                let ends = devices.ends;
                if reported_devices.as_ref() != Some(&devices) {
                    if events.send(Event::Devices(devices.clone())).await.is_err() { break; }
                    reported_devices = Some(devices);
                }
                // It takes both, and the app has just been told which one is missing.
                if ends != hub::Ends::default() { break; }
                if !connected {
                    connected = true;
                    let _ = events.try_send(Event::Connected(audio.description().to_owned()));
                }
                report_transmission(events, &mut reported_transmission, audio.transmitting());
                if last_meter.elapsed() >= Duration::from_millis(100) {
                    meter.send(events, audio.level(), 0, 0, audio.buffer_bytes());
                    last_meter = Instant::now();
                }
            }
        }
    }
    Ok(())
}

/// Network-only check: never opens audio devices or transmits microphone audio. It has an
/// identity of its own, made up for the run, so the server never sees you twice while your
/// client is connected. `RUST_LOG=tsproto=debug` prints every packet header.
pub fn probe(address: &str) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let identity = new_identity();
            let started = Instant::now();
            let mut connection = Connection::build(address.to_owned())
                .name("Flexspeak Check")
                .identity(identity)
                .input_muted(true)
                .output_muted(true)
                .log_udp_packets(true)
                .connect()?;
            let result = tokio::time::timeout(Duration::from_secs(40), async {
                loop {
                    let event = connection.events().next().await;
                    match event {
                        Some(Ok(StreamItem::BookEvents(_))) => {
                            let state = snapshot(&connection, false, &FullChannels::default())?;
                            let Some(current) = state.current else {
                                continue;
                            };
                            println!("Connected to: {}", state.server);
                            println!("Connected after: {} ms", started.elapsed().as_millis());
                            println!("Visible channels: {}", state.channels.len());
                            println!("Channel: {}", current.name);
                            println!("Probe is muted and deafened. No microphone was opened.");
                            return Ok::<_, anyhow::Error>(());
                        }
                        Some(Ok(_)) => {}
                        Some(Err(error)) => return Err(connection_error(error)),
                        None => bail!("Connection closed before initialization"),
                    }
                }
            })
            .await
            .context("Connection probe timed out")?;
            close(&mut connection).await;
            result
        })
}

// Cache only delivered samples: a full channel must not swallow a final zero.
#[derive(Default)]
pub(super) struct MeterDelivery(Option<(f32, u64, u64, usize)>);

impl MeterDelivery {
    fn send(
        &mut self,
        events: &tokio::sync::mpsc::Sender<Event>,
        level: f32,
        sent: u64,
        received: u64,
        audio_buffer_bytes: usize,
    ) {
        let sample = (level, sent, received, audio_buffer_bytes);
        if self.0 != Some(sample)
            && events
                .try_send(Event::Meter {
                    level,
                    sent,
                    received,
                    audio_buffer_bytes,
                })
                .is_ok()
        {
            self.0 = Some(sample);
        }
    }
}

#[cfg(test)]
mod meter_delivery_tests {
    use super::*;
    #[test]
    fn unchanged_samples_are_skipped_and_final_zero_is_retried() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let mut meter = MeterDelivery::default();
        meter.send(&tx, 1.0, 0, 0, 0);
        meter.send(&tx, 0.0, 0, 0, 0);
        assert!(matches!(rx.try_recv(), Ok(Event::Meter { level: 1.0, .. })));
        meter.send(&tx, 0.0, 0, 0, 0);
        assert!(matches!(rx.try_recv(), Ok(Event::Meter { level: 0.0, .. })));
        meter.send(&tx, 0.0, 0, 0, 0);
        assert!(rx.try_recv().is_err());
    }
}
