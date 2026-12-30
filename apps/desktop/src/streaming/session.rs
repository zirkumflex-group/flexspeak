//! The streams of one server on its connection: who shares what, which you watch, and the
//! requests between you and the server about them.

use super::protocol::{self, Input};
use super::signals::Backlog;
use super::surface::Surfaces;
use super::{
    AVAILABLE, Event, MAX_CANDIDATES, MAX_WATCHES, Phase, StreamInfo, THROUGH_THE_SERVER, rtc,
    watching_the_most,
};
use crate::{
    alerts::Source,
    client,
    command_flow::{Flow, Operation, Ticket},
    hub::Foreground,
};
use anyhow::{Result, anyhow, ensure};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tsclientlib::{ChannelId, ClientId, CommandError, Connection};
use tsproto_packets::packets::OutCommand;

/// Why watches end that need no notice: you, or the streamer, ended them, or the connection
/// went, which has its own.
const LEFT_STREAM: &str = "You or the streamer left the stream";
const CHANGED_CHANNELS: &str = "Stopped after changing channels";
const LEFT_VIEW: &str = "Stopped when switching servers or leaving the server view";
const CONNECTION_ENDED: &str = "The server connection ended";
/// You left the server or quit, or the session failed, which has its own notice.
pub const SESSION_ENDED: &str = "The voice session ended";
/// What a streamer did to end a watch, after their name.
const STOPPED_SHARING: &str = "stopped sharing.";
/// The window tells you of this one by itself, if they aren't back within a few seconds: most
/// often their app only restarts for an update.
const LEFT_CHANNEL: &str = "left your channel.";
const DECLINED: &str = "didn't let you in.";
const UNANSWERED: &str = "didn't answer your request.";

/// What went wrong with a watch, in words for whoever watches. The log has the rest.
const NO_ANSWER: &str = "The server didn't answer. Try again.";
const REFUSED: &str = "The server refused it. The stream may have ended.";
const NOT_PERMITTED: &str = "You don't have permission to watch streams here.";
const CONNECTION_FAILED: &str = "The connection to this stream failed. Try again.";

/// Whether a watch that stopped this way ended as expected, so it may end without a word.
pub fn ended_as_expected(detail: &str) -> bool {
    [
        LEFT_STREAM,
        CHANGED_CHANNELS,
        LEFT_VIEW,
        CONNECTION_ENDED,
        SESSION_ENDED,
    ]
    .contains(&detail)
        || detail.ends_with(STOPPED_SHARING)
        || detail.ends_with(LEFT_CHANNEL)
}

/// Whether a failed watch ended on the streamer's say: they didn't let you in, or let the
/// request go unanswered. Asking again by itself would only pester them.
pub fn publisher_said_no(detail: &str) -> bool {
    detail.ends_with(DECLINED) || detail.ends_with(UNANSWERED)
}

/// A nickname as it may be shown.
fn nickname(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(160).collect()
}

struct Watch {
    info: StreamInfo,
    /// The streamer's nickname, kept here for when they have left and nobody has it any more.
    name: String,
    generation: u64,
    slot: usize,
    started: Instant,
    phase: Phase,
    candidates: Vec<Input>,
    /// Our own connection candidates still to reach the publisher.
    outgoing: Backlog,
    receiver: Option<rtc::Receiver>,
}

impl Watch {
    /// That the streamer did `what`, by name where it is known.
    fn streamer(&self, what: &str) -> String {
        match self.name.as_str() {
            "" => format!("The streamer {what}"),
            name => format!("{name} {what}"),
        }
    }
}

#[derive(Clone, Copy)]
enum Pending {
    Metadata,
    Discovery {
        client: u16,
        channel: Option<ChannelId>,
    },
    Control(u64),
    /// One of a watch's connection candidates.
    Candidate(u64),
}

pub struct Session {
    pub publisher: super::publishing::Publisher,
    events: mpsc::Sender<client::Event>,
    surfaces: Arc<Surfaces>,
    /// The server page is showing, rather than Statistics.
    visible: Arc<AtomicBool>,
    /// Whether this is the server the window shows; only that one watches streams.
    active: Foreground,
    supported: bool,
    channel: Option<ChannelId>,
    members: HashSet<u16>,
    /// Remember flags from subscribed channels before we join them.
    streaming_flags: HashMap<u16, bool>,
    /// The streamers last sent to the window, so it only hears about changes.
    shown_streamers: Vec<u16>,
    catalog: BTreeMap<String, StreamInfo>,
    discovery: VecDeque<u16>,
    flow: Rc<RefCell<Flow>>,
    pending: HashMap<Ticket, (Pending, Instant)>,
    last_request: Instant,
    was_visible: bool,
    discovery_failed: bool,
    watches: Vec<Watch>,
    /// Which receiver `next_media` polls first, so a busy stream can't starve the others.
    turn: usize,
}

impl Session {
    pub fn new(
        events: mpsc::Sender<client::Event>,
        surfaces: Arc<Surfaces>,
        visible: Arc<AtomicBool>,
        active: Foreground,
        flow: Rc<RefCell<Flow>>,
    ) -> Self {
        Self {
            publisher: super::publishing::Publisher::new(
                events.clone(),
                flow.clone(),
                surfaces.clone(),
            ),
            events,
            surfaces,
            visible,
            active,
            supported: false,
            channel: None,
            members: HashSet::new(),
            streaming_flags: HashMap::new(),
            shown_streamers: Vec::new(),
            catalog: BTreeMap::new(),
            discovery: VecDeque::new(),
            flow,
            pending: HashMap::new(),
            last_request: Instant::now() - Duration::from_secs(1),
            was_visible: false,
            discovery_failed: false,
            watches: Vec::new(),
            turn: 0,
        }
    }

    /// Whether streams from this server are on screen.
    pub fn foreground(&self) -> bool {
        self.visible.load(Ordering::Relaxed) && self.active.is_active()
    }

    fn emit(&self, event: Event) {
        let _ = self.events.try_send(client::Event::Streaming(event));
    }
    fn publish_catalog(&self) {
        self.emit(Event::Catalog(self.catalog.values().cloned().collect()));
    }
    /// Tells the window who is streaming anywhere it can see, when that changes.
    fn publish_streamers(&mut self) {
        let mut streamers: Vec<u16> = self
            .streaming_flags
            .iter()
            .filter(|(_, streaming)| **streaming)
            .map(|(id, _)| *id)
            .collect();
        streamers.sort_unstable();
        if streamers != self.shown_streamers {
            self.shown_streamers = streamers.clone();
            self.emit(Event::Streamers(streamers));
        }
    }
    fn state(&self, generation: u64, phase: Phase, detail: impl Into<String>) {
        if let Some(watch) = self.find(generation) {
            self.emit(Event::State {
                generation,
                slot: watch.slot,
                stream: watch.info.clone(),
                phase,
                detail: detail.into(),
            });
        }
    }
    fn find(&self, generation: u64) -> Option<&Watch> {
        self.watches
            .iter()
            .find(|watch| watch.generation == generation)
    }
    /// The generations of the watches `select` picks.
    fn matching(&self, select: impl Fn(&Watch) -> bool) -> Vec<u64> {
        self.watches
            .iter()
            .filter(|watch| select(watch))
            .map(|watch| watch.generation)
            .collect()
    }
    /// Stops every watch `select` picks.
    fn stop_where(
        &mut self,
        connection: &mut Connection,
        select: impl Fn(&Watch) -> bool,
        phase: Phase,
        detail: &str,
    ) {
        for generation in self.matching(select) {
            self.stop_one(connection, generation, phase, detail);
        }
    }
    /// Ends a watch because its streamer did `what`.
    fn end_by_streamer(
        &mut self,
        connection: &mut Connection,
        generation: u64,
        phase: Phase,
        what: &str,
    ) {
        if let Some(detail) = self.find(generation).map(|watch| watch.streamer(what)) {
            self.stop_one(connection, generation, phase, &detail);
        }
    }
    /// Ends a watch for an `error` that says nothing to whoever watches, so only the log has it.
    fn fail(&mut self, connection: &mut Connection, generation: u64, error: &str) {
        if let Some(watch) = self.find(generation) {
            tracing::info!(
                target: "flexspeak::stream",
                publisher = watch.info.publisher,
                error,
                "watch ended by an error"
            );
        }
        self.stop_one(connection, generation, Phase::Failed, CONNECTION_FAILED);
    }

    pub fn sync(&mut self, connection: &mut Connection) {
        let Ok(state) = connection.get_state() else {
            return;
        };
        let channel = state
            .clients
            .get(&state.own_client)
            .map(|client| client.channel);
        let own = state.own_client;
        let names: HashMap<u16, String> = state
            .clients
            .values()
            .filter(|client| Some(client.channel) == channel && client.id != own)
            .map(|client| (client.id.0, nickname(&client.name)))
            .collect();
        for watch in &mut self.watches {
            if let Some(name) = names.get(&watch.info.publisher) {
                watch.name.clone_from(name);
            }
        }
        self.supported = state.server.version.starts_with("6.");
        self.streaming_flags
            .retain(|id, _| state.clients.contains_key(&ClientId(*id)));
        self.publish_streamers();
        let members: HashSet<_> = state
            .clients
            .values()
            .filter(|client| Some(client.channel) == channel && client.id != state.own_client)
            .map(|client| client.id.0)
            .collect();
        if channel != self.channel {
            self.publisher.left_channel();
            self.stop(connection, None, Phase::Stopped, CHANGED_CHANNELS);
            self.channel = channel;
            self.catalog.clear();
            self.discovery.clear();
            self.members.clear();
            self.publish_catalog();
        }
        for generation in self.matching(|watch| !members.contains(&watch.info.publisher)) {
            self.end_by_streamer(connection, generation, Phase::Stopped, LEFT_CHANNEL);
        }
        let previous = self.catalog.len();
        self.catalog
            .retain(|_, info| members.contains(&info.publisher));
        if self.catalog.len() != previous {
            self.publish_catalog();
        }
        self.sync_members(members);
        self.publisher.sync(own, names);
    }

    fn sync_members(&mut self, members: HashSet<u16>) {
        self.discovery.retain(|id| members.contains(id));
        self.pending.retain(|ticket, (kind, _)| {
            if matches!(kind, Pending::Discovery { client, channel }
                if *channel != self.channel || !members.contains(client))
            {
                self.flow.borrow_mut().cancel(*ticket);
                false
            } else {
                true
            }
        });
        if self.foreground() && self.supported {
            let added: Vec<_> = members.difference(&self.members).copied().collect();
            for id in added {
                self.queue_discovery(id);
            }
        }
        self.members = members;
    }

    fn queue_discovery(&mut self, id: u16) {
        if self.streaming_flags.get(&id) == Some(&false)
            || self.pending.values().any(|(kind, _)| {
                matches!(kind, Pending::Discovery { client, channel }
                    if *client == id && *channel == self.channel)
            })
        {
            return;
        }
        self.discovery.retain(|queued| *queued != id);
        if self.streaming_flags.get(&id) == Some(&true) {
            self.discovery.push_front(id);
            self.discovery.truncate(128);
        } else if self.discovery.len() < 128 {
            self.discovery.push_back(id);
        }
    }

    fn cancel_discovery(&mut self, id: u16) {
        self.discovery.retain(|queued| *queued != id);
        // Keep sent requests until their acknowledgement, including recovery reporting.
        self.pending.retain(|ticket, (kind, _)| {
            !matches!(kind, Pending::Discovery { client, .. } if *client == id)
                || !self.flow.borrow_mut().cancel(*ticket)
        });
    }

    pub fn refresh(&mut self, connection: &mut Connection) {
        self.sync(connection);
        self.emit(Event::Notice(String::new()));
        self.discovery_failed = false;
        self.discovery.clear();
        if self.supported {
            for id in self.members.clone() {
                self.queue_discovery(id);
            }
        }
    }

    fn send(
        &mut self,
        command: OutCommand,
        pending: Pending,
        operation: Operation,
    ) -> Result<Ticket> {
        ensure!(
            self.pending.len() < 128,
            "Too many outstanding streaming commands"
        );
        let handle = self.flow.borrow_mut().enqueue(command, operation)?;
        self.pending.insert(handle, (pending, Instant::now()));
        Ok(handle)
    }
    /// The server answered, or never did, the command that carried one of a watch's
    /// connection candidates. `again`: it did not take it, so it goes once more. Whether the
    /// watch is still waiting for its connection, which a lost candidate may cost it.
    fn candidate_reply(&mut self, generation: u64, ticket: Ticket, again: bool) -> bool {
        self.watches
            .iter_mut()
            .find(|watch| watch.generation == generation)
            .is_some_and(|watch| {
                watch.outgoing.reply(ticket, again);
                !again && !watch.outgoing.up()
            })
    }
    /// Hands each watch's next connection candidate to the command queue, once the one
    /// before it has gone out. A full queue only makes them wait.
    fn send_candidates(&mut self) {
        let now = Instant::now();
        for index in 0..self.watches.len() {
            let Some(next) = self.watches[index].outgoing.next(&self.flow.borrow(), now) else {
                continue;
            };
            let generation = self.watches[index].generation;
            let Ok(packet) = protocol::signal(&self.watches[index].info, next.value()) else {
                continue;
            };
            match self.send(
                packet,
                Pending::Candidate(generation),
                Operation::StreamCandidate,
            ) {
                Ok(ticket) => self.watches[index].outgoing.sent(ticket, next),
                Err(_) => {
                    self.watches[index].outgoing.put_back(next);
                    break;
                }
            }
        }
    }

    pub fn watch(&mut self, connection: &mut Connection, id: &str) -> Result<()> {
        self.sync(connection);
        ensure!(AVAILABLE, "Streams can be watched on Windows and Mac only.");
        ensure!(self.supported, "Streams need a TeamSpeak 6 server.");
        ensure!(self.foreground(), "Open this server to watch its streams.");
        if self.watches.iter().any(|watch| watch.info.id == id) {
            return Ok(());
        }
        let Some(slot) = (0..MAX_WATCHES).find(|slot| self.watches.iter().all(|w| w.slot != *slot))
        else {
            anyhow::bail!(watching_the_most());
        };
        let info = self
            .catalog
            .get(id)
            .filter(|info| self.members.contains(&info.publisher))
            .cloned()
            .ok_or_else(|| anyhow!("This stream is no longer in your channel."))?;
        ensure!(!info.server_relayed, THROUGH_THE_SERVER);
        let name = connection
            .get_state()
            .ok()
            .and_then(|state| state.clients.get(&ClientId(info.publisher)))
            .map_or_else(String::new, |client| nickname(&client.name));
        let generation = self.surfaces.get(slot).begin();
        self.watches.push(Watch {
            info: info.clone(),
            name,
            generation,
            slot,
            started: Instant::now(),
            phase: Phase::Requesting,
            candidates: Vec::new(),
            outgoing: Backlog::default(),
            receiver: None,
        });
        let asked = self.find(generation).map_or_else(String::new, |watch| {
            watch.streamer("may have to let you in")
        });
        self.state(generation, Phase::Requesting, asked);
        if let Err(error) = self.send(
            protocol::join(&info, false),
            Pending::Control(generation),
            Operation::StreamJoin,
        ) {
            self.fail(connection, generation, &error.to_string());
            return Ok(());
        }
        let _ = self.send(
            protocol::client_version(info.publisher),
            Pending::Metadata,
            Operation::PublisherInfo,
        );
        Ok(())
    }

    /// Stops the stream with this ID, or every watched stream for `None`.
    pub fn stop(
        &mut self,
        connection: &mut Connection,
        id: Option<&str>,
        phase: Phase,
        detail: &str,
    ) {
        self.stop_where(
            connection,
            |watch| id.is_none_or(|id| watch.info.id == id),
            phase,
            detail,
        );
    }

    fn stop_one(
        &mut self,
        _connection: &mut Connection,
        generation: u64,
        phase: Phase,
        detail: &str,
    ) {
        self.state(generation, phase, detail);
        if let Some(index) = self
            .watches
            .iter()
            .position(|watch| watch.generation == generation)
        {
            let watch = self.watches.remove(index);
            if watch.receiver.is_some() && !watch.outgoing.up() {
                let (gathered, sent) = watch.outgoing.counts();
                tracing::info!(
                    target: "flexspeak::stream",
                    publisher = watch.info.publisher,
                    gathered,
                    sent,
                    "watch ended before connecting"
                );
            }
            self.surfaces.get(watch.slot).end(watch.generation);
            self.pending.retain(|ticket, (kind, _)| {
                if matches!(kind, Pending::Control(generation) | Pending::Candidate(generation)
                    if *generation == watch.generation)
                {
                    self.flow.borrow_mut().cancel(*ticket);
                    false
                } else {
                    true
                }
            });
            // A stream the server has already ended has nothing left to leave: TeamSpeak 6
            // answers a leave for it with an error (id 0x1603).
            if !detail.ends_with(STOPPED_SHARING) {
                let _ = self.send(
                    protocol::join(&watch.info, true),
                    Pending::Control(watch.generation),
                    Operation::StreamLeave,
                );
            }
            drop(watch);
        }
    }

    /// The connection to the server was lost, and everything here goes with it.
    pub fn reset(&mut self) {
        self.emit(Event::Lost);
        self.publisher.reset();
        for watch in std::mem::take(&mut self.watches) {
            self.emit(Event::State {
                generation: watch.generation,
                slot: watch.slot,
                stream: watch.info.clone(),
                phase: Phase::Stopped,
                detail: CONNECTION_ENDED.into(),
            });
            self.surfaces.get(watch.slot).end(watch.generation);
        }
        self.catalog.clear();
        self.members.clear();
        self.streaming_flags.clear();
        self.publish_streamers();
        self.discovery.clear();
        for ticket in self.pending.keys() {
            self.flow.borrow_mut().cancel(*ticket);
        }
        self.pending.clear();
        self.channel = None;
        self.publish_catalog();
    }

    pub fn tick(&mut self, connection: &mut Connection) {
        let visible = self.foreground();
        if !self.visible.load(Ordering::Relaxed) && self.publisher.active() {
            self.publisher
                .stop(None, "Sharing stopped when leaving the server view");
        }
        // Your own share carries on in the background; only watching is tied to the screen.
        if !visible {
            self.stop(connection, None, Phase::Stopped, LEFT_VIEW);
        }
        if visible && !self.was_visible {
            self.publish_catalog();
            self.refresh(connection);
        }
        self.was_visible = visible;
        self.publisher.tick(visible);
        let unanswered = self.matching(|watch| {
            watch.receiver.is_none() && watch.started.elapsed() > Duration::from_secs(45)
        });
        for generation in unanswered {
            self.end_by_streamer(connection, generation, Phase::Failed, UNANSWERED);
        }
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, (_, at))| at.elapsed() > Duration::from_secs(15))
            .map(|(handle, (kind, _))| (*handle, *kind))
            .collect();
        for (handle, kind) in expired {
            self.pending.remove(&handle);
            let unsent = self.flow.borrow_mut().cancel(handle);
            if let Pending::Candidate(generation) = kind {
                // One that never left, as while the server asks to slow down, waits on.
                if self.candidate_reply(generation, handle, unsent) {
                    self.stop_one(connection, generation, Phase::Failed, NO_ANSWER);
                }
            } else if let Pending::Control(generation) = kind
                && self.find(generation).is_some()
            {
                self.stop_one(connection, generation, Phase::Failed, NO_ANSWER);
            }
        }
        self.send_candidates();
        if visible
            && self.supported
            && let Some(&id) = self.discovery.front()
        {
            // The server has said this member is streaming, so the user is waiting on the
            // answer: send it at the normal command pace. Members without a flag are only a
            // fallback probe and stay paced behind other background requests.
            let flagged = self.streaming_flags.get(&id) == Some(&true);
            let due = flagged
                || (self
                    .flow
                    .borrow()
                    .optional_ready(Operation::Discovery, Instant::now())
                    && self.last_request.elapsed() >= Duration::from_secs(1));
            if due {
                self.discovery.pop_front();
                if !flagged {
                    self.last_request = Instant::now();
                }
                if self.members.contains(&id) {
                    let _ = self.send(
                        protocol::request_info(id),
                        Pending::Discovery {
                            client: id,
                            channel: self.channel,
                        },
                        if flagged {
                            Operation::StreamInfo
                        } else {
                            Operation::Discovery
                        },
                    );
                }
            }
        }
    }

    pub fn message_result(
        &mut self,
        connection: &mut Connection,
        handle: Ticket,
        result: &std::result::Result<(), CommandError>,
    ) -> bool {
        if self.publisher.result(handle, result) {
            return true;
        }
        let Some((kind, _)) = self.pending.remove(&handle) else {
            return false;
        };
        if let Pending::Candidate(generation) = kind {
            // One the server was too busy for goes again after the wait.
            let again = result
                .as_ref()
                .is_err_and(|error| error.error == tsclientlib::TsError::ClientIsFlooding);
            if self.candidate_reply(generation, handle, again)
                && let Err(error) = result
            {
                self.stop_one(connection, generation, Phase::Failed, refusal(error));
            }
            return true;
        }
        if let Err(error) = result {
            if error.error == tsclientlib::TsError::ClientIsFlooding {
                if let Pending::Control(generation) = kind
                    && self.find(generation).is_some()
                {
                    self.stop_one(
                        connection,
                        generation,
                        Phase::Stopped,
                        "The server asked Flexspeak to slow down. Try again in a moment.",
                    );
                }
                return true;
            }
            match kind {
                Pending::Discovery {
                    client: id,
                    channel,
                } if channel == self.channel => {
                    if error.missing_permission.is_some() {
                        self.discovery_failed = true;
                        self.emit(Event::Notice(refusal(error).into()));
                    }
                    let old_len = self.catalog.len();
                    self.catalog.retain(|_, info| info.publisher != id);
                    if self.catalog.len() != old_len {
                        self.publish_catalog();
                    }
                }
                Pending::Discovery { .. } => {}
                Pending::Control(generation) if self.find(generation).is_some() => {
                    self.stop_one(connection, generation, Phase::Failed, refusal(error));
                }
                Pending::Control(_) | Pending::Candidate(_) | Pending::Metadata => {}
            }
        } else if matches!(kind, Pending::Discovery { .. })
            && !self.discovery_failed
            && self.discovery.is_empty()
            && !self
                .pending
                .values()
                .any(|(kind, _)| matches!(kind, Pending::Discovery { .. }))
        {
            let _ = self
                .events
                .try_send(client::Event::Recovered(Source::StreamDiscovery));
        }
        true
    }

    pub fn timeout(&mut self, connection: &mut Connection, ticket: Ticket) -> bool {
        if self.publisher.timeout(ticket) {
            return true;
        }
        let Some((kind, _)) = self.pending.remove(&ticket) else {
            return false;
        };
        if let Pending::Candidate(generation) = kind {
            if self.candidate_reply(generation, ticket, false) {
                self.stop_one(connection, generation, Phase::Failed, NO_ANSWER);
            }
        } else if let Pending::Control(generation) = kind
            && self.find(generation).is_some()
        {
            self.stop_one(connection, generation, Phase::Failed, NO_ANSWER);
        } else if matches!(kind, Pending::Discovery { .. }) {
            self.discovery_failed = true;
            self.emit(Event::Notice(
                "The server didn't answer, so some streams may be missing.".into(),
            ));
        }
        true
    }

    pub fn notification(&mut self, connection: &mut Connection, name: &str, content: &str) {
        self.sync(connection);
        let Ok(parts) = protocol::parse(name, content) else {
            // Without a valid stream ID, an unrelated malformed command cannot stop our viewer.
            return;
        };
        for args in parts {
            self.publisher.notification(name, &args);
            match name {
                "notifycliententerview" | "notifyclientupdated" => {
                    if let Some(id) = args
                        .get("clid")
                        .and_then(|id| id.parse().ok())
                        .filter(|id| *id != 0)
                    {
                        let streaming = match args.get("client_is_streaming").map(String::as_str) {
                            Some("1") => true,
                            Some("0") => false,
                            _ => continue,
                        };
                        self.streaming_flags.insert(id, streaming);
                        if !self.members.contains(&id) {
                            continue;
                        }
                        if streaming {
                            self.queue_discovery(id);
                        } else {
                            self.cancel_discovery(id);
                            self.catalog.retain(|_, info| info.publisher != id);
                            self.publish_catalog();
                            for generation in self.matching(|watch| watch.info.publisher == id) {
                                self.end_by_streamer(
                                    connection,
                                    generation,
                                    Phase::Stopped,
                                    STOPPED_SHARING,
                                );
                            }
                        }
                    }
                }
                "notifystreaminfo" | "notifystreamstarted" => {
                    if let Some(info) = protocol::stream_info(&args)
                        .filter(|info| self.members.contains(&info.publisher))
                    {
                        if self.catalog.len() >= 128 && !self.catalog.contains_key(&info.id) {
                            continue;
                        }
                        // One publisher may share several streams at once: each is its own entry.
                        self.streaming_flags.insert(info.publisher, true);
                        self.cancel_discovery(info.publisher);
                        self.catalog.insert(info.id.clone(), info);
                        self.publish_catalog();
                    }
                }
                "notifystreamstopped" => {
                    if let Some(id) = args.get("id") {
                        if let Some(info) = self.catalog.remove(id) {
                            // Still streaming while any of their other streams runs.
                            let streaming = self
                                .catalog
                                .values()
                                .any(|other| other.publisher == info.publisher);
                            self.streaming_flags.insert(info.publisher, streaming);
                            self.cancel_discovery(info.publisher);
                        }
                        self.publish_catalog();
                        for generation in self.matching(|watch| watch.info.id == *id) {
                            self.end_by_streamer(
                                connection,
                                generation,
                                Phase::Stopped,
                                STOPPED_SHARING,
                            );
                        }
                    }
                }
                "notifystreamclientleft" => {
                    let own = connection.get_state().ok().map(|state| state.own_client.0);
                    let left = args.get("clid").and_then(|id| id.parse::<u16>().ok());
                    self.stop_where(
                        connection,
                        |watch| {
                            args.get("id") == Some(&watch.info.id)
                                && left
                                    .is_some_and(|id| Some(id) == own || id == watch.info.publisher)
                        },
                        Phase::Stopped,
                        LEFT_STREAM,
                    );
                }
                "notifyrespondjoinstreamrequest" | "notifystreamsignaling" => {
                    let Some(watch) = self
                        .watches
                        .iter()
                        .find(|watch| args.get("id") == Some(&watch.info.id))
                    else {
                        continue;
                    };
                    let generation = watch.generation;
                    if args
                        .get("invokerid")
                        .is_some_and(|id| id.parse::<u16>().ok() != Some(watch.info.publisher))
                    {
                        continue;
                    }
                    let signal = if name == "notifyrespondjoinstreamrequest" {
                        if args.get("decision").map(String::as_str) != Some("1") {
                            self.end_by_streamer(connection, generation, Phase::Failed, DECLINED);
                            continue;
                        }
                        protocol::offer(args.get("offer").map_or("", String::as_str)).map(Some)
                    } else {
                        protocol::incoming_signal(args.get("json").map_or("", String::as_str))
                    };
                    match signal {
                        Ok(Some(signal)) => {
                            if let Err(error) = self.media_input(generation, signal) {
                                self.fail(connection, generation, &error.to_string());
                            }
                        }
                        Ok(None) => {}
                        Err(error) => self.fail(connection, generation, &error.to_string()),
                    }
                }
                _ => {}
            }
        }
        self.publish_streamers();
    }

    fn media_input(&mut self, generation: u64, input: Input) -> Result<()> {
        let Some(watch) = self
            .watches
            .iter_mut()
            .find(|watch| watch.generation == generation)
        else {
            return Ok(());
        };
        if let Some(receiver) = &watch.receiver {
            receiver
                .input
                .try_send(input)
                .map_err(|_| anyhow!("The video receiver is busy or stopped"))?;
        } else if let Input::Offer(sdp) = input {
            // A publisher without RTX pads its video stream, and lost padding freezes AV1.
            tracing::info!(
                target: "flexspeak::stream",
                publisher = watch.info.publisher,
                rtx = protocol::video_rtx(&sdp),
                "watch offer"
            );
            watch.receiver = Some(rtc::start(
                sdp,
                std::mem::take(&mut watch.candidates),
                watch.generation,
                self.surfaces.get(watch.slot).clone(),
            )?);
            watch.phase = Phase::Negotiating;
            self.state(generation, Phase::Negotiating, "Setting up the connection");
        } else if matches!(input, Input::Candidate { .. }) {
            ensure!(
                watch.candidates.len() < MAX_CANDIDATES,
                "Too many pending connection candidates"
            );
            watch.candidates.push(input);
        }
        Ok(())
    }

    /// The next output of any watched stream's receiver, with that stream's generation.
    pub async fn next_media(&mut self) -> (u64, Option<rtc::Output>) {
        let count = self.watches.len();
        if !self.watches.iter().any(|watch| watch.receiver.is_some()) {
            return std::future::pending().await;
        }
        self.turn = self.turn.wrapping_add(1);
        let first = self.turn;
        let watches = &mut self.watches;
        std::future::poll_fn(|context| {
            for offset in 0..count {
                let watch = &mut watches[(first + offset) % count];
                if let Some(receiver) = &mut watch.receiver
                    && let std::task::Poll::Ready(output) = receiver.output.poll_recv(context)
                {
                    return std::task::Poll::Ready((watch.generation, output));
                }
            }
            std::task::Poll::Pending
        })
        .await
    }

    pub fn media_event(
        &mut self,
        connection: &mut Connection,
        generation: u64,
        event: Option<rtc::Output>,
    ) {
        let Some(watch) = self.find(generation) else {
            return;
        };
        match event {
            Some(rtc::Output::Signal(value)) => {
                // Candidates wait their turn; only the answer must go out at once.
                if value["cmd"] == "iceCandidate" {
                    if let Some(watch) = self
                        .watches
                        .iter_mut()
                        .find(|watch| watch.generation == generation)
                    {
                        watch.outgoing.push(value);
                    }
                    return;
                }
                let packet = protocol::signal(&watch.info, &value);
                if let Err(error) = packet.and_then(|packet| {
                    self.send(
                        packet,
                        Pending::Control(generation),
                        Operation::StreamSignal,
                    )
                }) {
                    self.fail(connection, generation, &error.to_string());
                }
            }
            Some(rtc::Output::TransportConnected) => {
                if let Some(watch) = self
                    .watches
                    .iter_mut()
                    .find(|watch| watch.generation == generation)
                    && !watch.outgoing.up()
                {
                    watch.outgoing.connected();
                    let (gathered, sent) = watch.outgoing.counts();
                    tracing::info!(
                        target: "flexspeak::stream",
                        publisher = watch.info.publisher,
                        gathered,
                        sent,
                        "watch connected"
                    );
                }
                self.state(
                    generation,
                    Phase::Negotiating,
                    "Connected, waiting for the first picture",
                );
            }
            Some(rtc::Output::Playing) => {
                if let Some(watch) = self
                    .watches
                    .iter_mut()
                    .find(|watch| watch.generation == generation)
                {
                    watch.phase = Phase::Receiving;
                }
                self.state(generation, Phase::Receiving, "");
            }
            Some(rtc::Output::Drawing) => self.emit(Event::Drawing),
            Some(rtc::Output::Stats(mut stats)) => {
                if let Some(data) = connection
                    .get_state()
                    .ok()
                    .and_then(|state| state.clients.get(&ClientId(watch.info.publisher)))
                    .and_then(|client| client.optional_data.as_ref())
                {
                    stats.publisher_version = format!("{} · {}", data.version, data.platform)
                        .chars()
                        .take(256)
                        .collect();
                }
                self.emit(Event::Stats {
                    generation,
                    stats: *stats,
                });
            }
            Some(rtc::Output::Failed(error)) => {
                if [rtc::INTERRUPTED, rtc::NO_PICTURE].contains(&error.as_str()) {
                    self.stop_one(connection, generation, Phase::Failed, &error);
                } else {
                    self.fail(connection, generation, &error);
                }
            }
            None => self.stop_one(
                connection,
                generation,
                Phase::Stopped,
                "The picture stopped. Watch again to reconnect.",
            ),
        }
    }
}

/// Why the server refused what a watch needs, for whoever watches. Its own words go to the log.
fn refusal(error: &CommandError) -> &'static str {
    tracing::info!(
        target: "flexspeak::stream",
        error = ?error.error,
        missing_permission = ?error.missing_permission,
        "the server refused a request about streams"
    );
    if error.missing_permission.is_some() {
        NOT_PERMITTED
    } else {
        REFUSED
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for watch in self.watches.drain(..) {
            self.surfaces.get(watch.slot).end(watch.generation);
        }
    }
}

#[cfg(test)]
mod tests;
