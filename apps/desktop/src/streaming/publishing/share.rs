//! One share, from its request to its end: its viewers, their connections and their refusals.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use tokio::sync::mpsc;
use tsclientlib::CommandError;

use super::super::draw::Canvas;
use super::super::publish_media::{self, PeerKey, Plain};
use super::super::signals::Backlog;
use super::super::surface::Surface;
use super::super::{Event, protocol};
use super::options::{Access, Options, announced_name};
use super::{Ending, MAX_VIEWERS, Status};
use crate::alerts::Source;
use crate::audio::DeviceChoice;
use crate::client;
use crate::command_flow::{Flow, Operation, Ticket};

/// How long somebody you turned away can't ask you again. After a second no they can't at all.
pub(super) const ASK_AGAIN: Duration = Duration::from_secs(60);

/// What a share says while its capture runs and the server hasn't answered yet.
const WAITING: &str = "Waiting for the server…";

/// How long a share may take to go live. Its capture gives up after a minute without a picture
/// and says why, so this is for one that hangs.
const START_LIMIT: Duration = Duration::from_secs(75);

pub(super) const NO_ANSWER: Plain =
    Plain("The server hasn't answered. Reconnect to it before you share again.");

pub(super) const SLOW_DOWN: &str = "The server asked to slow down. Try again in a moment.";

/// The server's own name for why it refused something, for the log.
pub(super) fn refusal(error: &CommandError) -> anyhow::Error {
    match error.missing_permission {
        Some(permission) => anyhow!("{:?}, missing {permission:?}", error.error),
        None => anyhow!("{:?}", error.error),
    }
}

/// What that means for whoever wanted to share.
pub(super) fn refused_share(error: &CommandError) -> Plain {
    let denied = error.missing_permission.is_some()
        || error.error == tsclientlib::TsError::PermissionsClientInsufficient;
    Plain(if denied {
        "You don't have permission to share here."
    } else {
        "The server refused it."
    })
}

/// What a command sent for sharing was for, with the share it belongs to.
#[derive(Clone, Copy)]
pub(super) enum Pending {
    Setup(u64),
    Stop,
    Peer(u64, PeerKey),
    /// One of a viewer's connection candidates.
    Candidate(u64, PeerKey),
}

pub(super) struct Viewer {
    pub(super) name: String,
    pub(super) ready: bool,
    pub(super) key: PeerKey,
    /// Connection candidates still to reach this viewer.
    pub(super) candidates: Backlog,
}

/// What every share goes through: the window, the server's command queue, and who is in the
/// channel to watch.
pub(super) struct Link {
    pub(super) events: mpsc::Sender<client::Event>,
    pub(super) flow: Rc<RefCell<Flow>>,
    pub(super) pending: HashMap<Ticket, Pending>,
    pub(super) members: HashMap<u16, String>,
    pub(super) own: Option<u16>,
    pub(super) next_peer: u64,
    /// Starts the server may still confirm although their share was stopped. The stream each
    /// brings is taken down when it shows up; until then no other share starts, so a late
    /// confirmation can't be taken for a new share's.
    pub(super) uncertain: Vec<Ticket>,
}

impl Link {
    pub(super) fn send(
        &mut self,
        packet: tsproto_packets::packets::OutCommand,
        kind: Pending,
        operation: Operation,
    ) -> Result<Ticket> {
        ensure!(
            self.pending.len() < 64,
            "Too many pending publishing commands"
        );
        let ticket = self.flow.borrow_mut().enqueue(packet, operation)?;
        self.pending.insert(ticket, kind);
        Ok(ticket)
    }
    /// Tells whoever shares about a problem in words that help them, and the log what was
    /// behind it.
    pub(super) fn warn(&self, source: Source, words: impl Into<String>, cause: &anyhow::Error) {
        tracing::warn!(target: "flexspeak::stream", ?source, error = format!("{cause:#}"), "sharing trouble");
        let _ = self.events.try_send(client::Event::Warning {
            source,
            detail: words.into(),
        });
    }
    /// The same for someone who couldn't be let in: the share goes on for everyone else.
    pub(super) fn warn_unwatched(&self, name: &str, cause: &anyhow::Error) {
        let words = match cause.downcast_ref::<Plain>() {
            Some(plain) => plain.to_string(),
            None => format!("The connection to {name} couldn't be made. They can try again."),
        };
        self.warn(Source::StreamViewer, words, cause);
    }
    /// Drops the queued commands `matches` picks, sent or not.
    fn cancel(&mut self, matches: impl Fn(&Pending) -> bool) {
        let tickets: Vec<_> = self
            .pending
            .iter()
            .filter_map(|(ticket, kind)| matches(kind).then_some(*ticket))
            .collect();
        for ticket in tickets {
            self.pending.remove(&ticket);
            self.flow.borrow_mut().cancel(ticket);
        }
    }
}

/// A share's own picture, on a stage slot of its own (see [`SLOTS`](crate::streaming::SLOTS)).
pub(super) struct Shown {
    pub(super) surface: Arc<Surface>,
    pub(super) slot: usize,
    pub(super) generation: u64,
}

/// One running share: its capture, its stream on the server and who watches it.
pub(super) struct Share {
    /// Unique among this server's shares, so the window can tell them apart before the server
    /// names the stream.
    pub(super) key: u64,
    pub(super) worker: Option<publish_media::Publisher>,
    pub(super) options: Options,
    pub(super) id: Option<String>,
    pub(super) setup: Option<Ticket>,
    /// Capture is running; the server is asked to start the stream once no other share's start
    /// is waiting for it.
    pub(super) ready: bool,
    pub(super) requests: BTreeMap<u16, String>,
    pub(super) viewers: BTreeMap<u16, Viewer>,
    pub(super) denied: HashMap<u16, Denied>,
    started: Instant,
    pub(super) status: Status,
    /// Whether fast capture is the one running, once capture started.
    fast_capture: bool,
    /// Whether hardware AV1 is offered to viewers, once capture started.
    pub(super) hardware_av1: bool,
    /// Whether the worker records the system audio it was asked for, once it has said so.
    sounding: Option<bool>,
    /// The output that was last asked for: switched off and on again, the sound comes from the
    /// same one.
    output: Option<DeviceChoice>,
    /// A change to the running share the worker was too busy to take yet.
    unsent: Option<publish_media::Live>,
    /// Whether you asked to see this share's own picture.
    pub(super) preview: bool,
    /// Where it shows, while it does: only on the server the window shows.
    pub(super) shown: Option<Shown>,
}

impl Share {
    pub(super) fn new(key: u64, worker: publish_media::Publisher, options: Options) -> Self {
        Self {
            key,
            worker: Some(worker),
            // You can't see your camera any other way; a screen you see already.
            preview: options.source.kind.is_camera(),
            output: options.audio.clone(),
            options,
            id: None,
            setup: None,
            ready: false,
            requests: BTreeMap::new(),
            viewers: BTreeMap::new(),
            denied: HashMap::new(),
            started: Instant::now(),
            status: Status {
                detail: "Waiting for the picture. Allow access if you're asked.".into(),
                ..Status::default()
            },
            fast_capture: false,
            hardware_av1: false,
            sounding: None,
            unsent: None,
            shown: None,
        }
    }
    pub(super) fn active(&self) -> bool {
        self.worker.is_some()
    }
    /// What its viewers draw on it, where they can at all.
    pub(super) fn canvas(&self) -> Option<&Arc<Canvas>> {
        self.worker.as_ref()?.canvas.as_ref()
    }
    /// The server was asked to start this stream and hasn't said yet.
    pub(super) fn confirming(&self) -> bool {
        self.setup.is_some() && self.id.is_none()
    }
    /// The running share in a few words: who may watch, then the capture and encoding
    /// options that were asked for and whether they run ("Public · Hardware AV1 · Fast capture").
    pub(super) fn running_note(&self) -> String {
        let mut parts = vec![self.options.access.label()];
        match (self.options.hardware_av1, self.hardware_av1) {
            (false, _) => {}
            (true, true) => parts.push("Hardware AV1"),
            // On by default, so it also stands for a computer that has no such encoder.
            (true, false) => parts.push("VP8"),
        }
        match (self.options.fast_capture, self.fast_capture) {
            (false, _) => {}
            (true, true) => parts.push("Fast capture"),
            (true, false) => parts.push("Standard capture"),
        }
        parts.join(" · ")
    }
    pub(super) fn emit(&mut self, link: &Link) {
        let canvas = self.canvas().cloned();
        let status = &mut self.status;
        status.canvas = canvas;
        status.key = self.key;
        status.stop = self.worker.as_ref().map(|worker| worker.stop.clone());
        status.active = self.worker.is_some();
        status.live = self.id.is_some() && self.worker.is_some();
        status.access = self.options.access;
        status.source = self.options.source.name.clone();
        status.kind = Some(self.options.source.kind.clone());
        status.output = self.output.clone();
        let sound = self.options.audio.as_ref().map(|_| self.sounding);
        status.system_audio = sound == Some(Some(true));
        status.sound_starting = sound == Some(None);
        status.sound_lost = sound == Some(Some(false));
        status.quality = self.options.quality;
        status.preview = self.preview;
        status.shown = self
            .shown
            .as_ref()
            .map(|shown| (shown.slot, shown.generation));
        status.requests = self
            .requests
            .iter()
            .map(|(id, name)| (*id, name.clone()))
            .collect();
        status.denied = (self.denied.iter())
            .filter(|(_, denied)| denied.times > 0)
            .map(|(id, _)| *id)
            .collect();
        status.viewers = self
            .viewers
            .iter()
            .map(|(id, viewer)| (*id, viewer.name.clone(), viewer.ready))
            .collect();
        let _ = link
            .events
            .try_send(client::Event::Streaming(Event::Publishing(status.clone())));
    }
    pub(super) fn stop(&mut self, link: &mut Link, detail: &str) {
        self.worker = None;
        self.unsent = None;
        self.ready = false;
        self.requests.clear();
        self.viewers.clear();
        self.denied.clear();
        let key = self.key;
        link.cancel(|kind| {
            matches!(kind, Pending::Peer(owner, _) | Pending::Candidate(owner, _) if *owner == key)
        });
        if let Some(ticket) = self.setup.take() {
            if link.flow.borrow_mut().cancel(ticket) {
                link.pending.remove(&ticket);
            } else if self.id.is_none() {
                link.uncertain.push(ticket);
            }
        }
        if let Some(id) = self.id.take()
            && let Err(error) = link.send(protocol::stop(&id), Pending::Stop, Operation::StreamStop)
        {
            // It is over here either way.
            tracing::warn!(target: "flexspeak::stream", "the server couldn't be told that a share ended: {error:#}");
        }
        self.hide();
        self.status.detail = detail.into();
        self.status.audio_level = 0.0;
        self.emit(link);
    }
    /// Ends the share because it can't go on, or can't start. Whoever shares reads the words
    /// the error has for them, or a general sentence.
    pub(super) fn fail(&mut self, link: &mut Link, error: &anyhow::Error) {
        let (source, general) = if self.id.is_some() {
            (
                Source::StreamPublish,
                "The capture stopped working. You can share it again.",
            )
        } else {
            (
                Source::StreamStart,
                "The capture didn't work. Try again, or share something else.",
            )
        };
        let words = error
            .downcast_ref::<Plain>()
            .map_or(general, |plain| plain.0);
        // With words of its own the source is gone, or the server is: the same can't go on.
        if self.id.is_some() && !error.is::<Plain>() {
            self.status.ending = Some(Ending::Failed);
        }
        self.stop(link, words);
        link.warn(source, words, error);
    }
    /// Takes the share's own picture off the stage.
    pub(super) fn hide(&mut self) {
        if let Some(shown) = self.shown.take() {
            shown.surface.end(shown.generation);
            let _ = self.command(publish_media::Input::Preview(None));
        }
    }
    /// Changes system audio and quality while sharing, without starting again. Source and
    /// access stay as they started.
    pub(super) fn configure(&mut self, live: publish_media::Live) -> Result<()> {
        live.quality.validate()?;
        ensure!(self.worker.is_some(), "Sharing has stopped");
        let sound = self.options.audio != live.audio;
        let quality = self.options.quality != live.quality;
        // Asked for as it is while it doesn't sound, the worker tries again.
        let again = !quality && live.audio.is_some() && self.sounding == Some(false);
        if !sound && !quality && !again {
            return Ok(());
        }
        // Only the worker knows whether it sounds, and it answers each time.
        if sound || again {
            self.sounding = None;
        }
        self.options.audio = live.audio.clone();
        self.output = live.audio.clone().or_else(|| self.output.take());
        self.options.quality = live.quality;
        // A slider sends many changes; only the newest matters, and a busy worker gets it later.
        self.unsent = Some(live);
        self.send_configuration();
        Ok(())
    }
    fn send_configuration(&mut self) {
        let (Some(worker), Some(live)) = (&self.worker, self.unsent.take()) else {
            return;
        };
        match worker.input.try_send(publish_media::Input::Configure(live)) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(publish_media::Input::Configure(live))) => {
                self.unsent = Some(live);
            }
            Err(_) => {}
        }
    }
    pub(super) fn command(&self, command: publish_media::Input) -> Result<()> {
        self.worker
            .as_ref()
            .ok_or_else(|| anyhow!("Sharing has stopped"))?
            .input
            .try_send(command)
            .map_err(|_| anyhow!("The publisher is busy or stopped"))
    }
    /// Lets someone who asked watch, or turns them away. Nothing happens if they no longer ask,
    /// or the share is over: whoever answered sees that already. After an error they still ask.
    pub(super) fn decide(&mut self, link: &mut Link, peer: u16, allow: bool) -> Result<()> {
        let (Some(name), Some(id)) = (self.requests.get(&peer).cloned(), self.id.clone()) else {
            return Ok(());
        };
        if !link.members.contains_key(&peer) {
            return Ok(());
        }
        if allow {
            ensure!(
                self.viewers.len() < MAX_VIEWERS,
                Plain("Four people are watching already.")
            );
            link.next_peer += 1;
            let key = PeerKey {
                client: peer,
                serial: link.next_peer,
            };
            self.command(publish_media::Input::Add(key))?;
            if let Some(canvas) = self.canvas() {
                canvas.expect(key, &name);
            }
            self.viewers.insert(
                peer,
                Viewer {
                    name,
                    ready: false,
                    key,
                    candidates: Backlog::default(),
                },
            );
        } else {
            ensure!(
                self.denied.len() < 128 || self.denied.contains_key(&peer),
                "Too many denied requests; restart sharing to clear them"
            );
            self.turn_away(link, &id, peer)?;
            let denied = self.denied.entry(peer).or_insert(Denied {
                times: 0,
                last: Instant::now(),
            });
            denied.last = Instant::now();
            // For want of room it was the only answer there was.
            if self.viewers.len() < MAX_VIEWERS {
                denied.times += 1;
            }
        }
        self.requests.remove(&peer);
        self.emit(link);
        Ok(())
    }
    /// Whether you said no to somebody and aren't asked about them again for now.
    fn stays_out(&self, peer: u16) -> bool {
        self.denied
            .get(&peer)
            .is_some_and(|denied| denied.times > 1 || denied.last.elapsed() < ASK_AGAIN)
    }
    /// Tells somebody that they can't watch.
    fn turn_away(&self, link: &mut Link, id: &str, peer: u16) -> Result<()> {
        let nobody = PeerKey {
            client: peer,
            serial: 0,
        };
        let packet = protocol::admit(id, peer, None)?;
        link.send(
            packet,
            Pending::Peer(self.key, nobody),
            Operation::StreamAdmit,
        )?;
        Ok(())
    }
    pub(super) fn remove_viewer(&mut self, link: &mut Link, peer: u16) {
        self.requests.remove(&peer);
        if let Some(viewer) = self.viewers.remove(&peer) {
            if let Some(canvas) = self.canvas() {
                canvas.leave(viewer.key);
            }
            if !viewer.ready {
                let (gathered, sent) = viewer.candidates.counts();
                tracing::info!(
                    target: "flexspeak::stream",
                    viewer = peer,
                    gathered,
                    sent,
                    "viewer gone before connecting"
                );
            }
            if self
                .command(publish_media::Input::Remove(viewer.key))
                .is_err()
                && self.active()
            {
                self.fail(link, &anyhow!("A viewer who left couldn't be let go"));
                return;
            }
        }
        let key = self.key;
        link.cancel(|kind| {
            matches!(kind, Pending::Peer(owner, p) | Pending::Candidate(owner, p)
                if *owner == key && p.client == peer)
        });
        self.admit_waiting(link);
        self.emit(link);
    }
    /// Public shares also fill newly freed slots, so a full share never needs manual approval.
    fn admit_waiting(&mut self, link: &mut Link) {
        if self.options.access != Access::Public || !self.active() {
            return;
        }
        let available = MAX_VIEWERS.saturating_sub(self.viewers.len());
        let waiting: Vec<_> = self.requests.keys().copied().take(available).collect();
        for peer in waiting {
            if let Err(error) = self.decide(link, peer, true) {
                link.warn_unwatched(&self.requests[&peer], &error);
                break;
            }
        }
    }
    /// One viewer couldn't be let in, or lost their turn. The share goes on for the others.
    pub(super) fn drop_viewer(&mut self, link: &mut Link, peer: PeerKey, cause: &anyhow::Error) {
        let Some(viewer) = self.viewers.get(&peer.client).filter(|v| v.key == peer) else {
            // Somebody was turned away and didn't hear it. They give up by themselves.
            tracing::info!(target: "flexspeak::stream", viewer = peer.client, "a refusal didn't get through: {cause:#}");
            return;
        };
        let name = viewer.name.clone();
        self.remove_viewer(link, peer.client);
        if self.active() {
            link.warn_unwatched(&name, cause);
        }
    }
    /// A notification about this share's stream, by its ID.
    pub(super) fn notification(&mut self, link: &mut Link, name: &str, args: &protocol::Args) {
        let peer = args.get("clid").and_then(|v| v.parse::<u16>().ok());
        match name {
            "notifystreamstopped" => {
                self.id = None;
                self.status.ending = Some(Ending::ByServer);
                self.stop(link, "The server ended it");
            }
            "notifystreamclientleft" => {
                if let Some(peer) = peer {
                    self.remove_viewer(link, peer);
                }
            }
            "notifyjoinstreamrequest" => {
                if let Some(peer) =
                    peer.filter(|id| link.members.contains_key(id) && Some(*id) != link.own)
                {
                    if args.get("is_remove").is_some_and(|v| v == "1") {
                        self.remove_viewer(link, peer);
                    } else if self.stays_out(peer) {
                        // Their app waits for a word, so they hear it again, one at a time.
                        let told = link.pending.values().any(|kind| {
                            matches!(kind, Pending::Peer(owner, p)
                                if *owner == self.key && p.client == peer && p.serial == 0)
                        });
                        if let Some(id) = self.id.clone().filter(|_| !told)
                            && let Err(error) = self.turn_away(link, &id, peer)
                        {
                            tracing::info!(target: "flexspeak::stream", viewer = peer, "a refusal couldn't be repeated: {error:#}");
                        }
                    } else if !self.viewers.contains_key(&peer) && self.requests.len() < 16 {
                        self.requests.insert(peer, link.members[&peer].clone());
                        self.admit_waiting(link);
                        self.emit(link);
                    }
                }
            }
            "notifystreamsignaling" => {
                if let Some(peer) =
                    peer.filter(|id| self.viewers.contains_key(id) && link.members.contains_key(id))
                {
                    let signal =
                        protocol::incoming_signal(args.get("json").map_or("", String::as_str));
                    if let (Ok(Some(protocol::Input::Answer(sdp))), Some(viewer)) =
                        (&signal, self.viewers.get_mut(&peer))
                    {
                        viewer.candidates.answered(sdp);
                    }
                    let result = signal.and_then(|signal| match signal {
                        Some(
                            input
                            @ (protocol::Input::Answer(_) | protocol::Input::Candidate { .. }),
                        ) => self
                            .command(publish_media::Input::Signal(self.viewers[&peer].key, input)),
                        _ => Ok(()),
                    });
                    if let Err(error) = result {
                        let key = self.viewers[&peer].key;
                        self.drop_viewer(link, key, &error);
                    }
                }
            }
            _ => {}
        }
    }
    /// Whether a viewer's command still belongs to the viewer this share has now.
    pub(super) fn current(&self, peer: PeerKey) -> bool {
        peer.serial == 0
            || self
                .viewers
                .get(&peer.client)
                .is_some_and(|v| v.key == peer)
    }
    /// Asks the server to start the stream.
    pub(super) fn send_setup(&mut self, link: &mut Link) -> Result<()> {
        let packet = protocol::setup(
            &announced_name(&self.options.source),
            &self.options.source.kind,
            self.options.audio.is_some(),
            self.options.quality,
            self.options.access,
        );
        let ticket = link.send(packet, Pending::Setup(self.key), Operation::StreamStart);
        self.setup = Some(ticket.context(Plain(
            "The connection to the server is busy. Try again in a moment.",
        ))?);
        self.status.detail = WAITING.into();
        self.emit(link);
        Ok(())
    }
    /// The server started the stream under `id`.
    pub(super) fn started(&mut self, link: &Link, id: String) {
        self.id = Some(id);
        self.setup = None;
        self.status.detail = self.running_note();
        for source in [Source::StreamStart, Source::StreamPublish] {
            let _ = link.events.try_send(client::Event::Recovered(source));
        }
        self.emit(link);
    }
    pub(super) fn tick(&mut self, link: &mut Link) {
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.stop.stopped())
        {
            self.stop(link, "Stopped sharing");
            return;
        }
        self.send_configuration();
        if self.active() && self.id.is_none() && self.started.elapsed() > START_LIMIT {
            self.fail(
                link,
                &anyhow!("It took too long").context(Plain("It took too long. Try again.")),
            );
            return;
        }
        for _ in 0..32 {
            let event = match self.worker.as_mut().map(|w| w.output.try_recv()) {
                Some(Ok(event)) => event,
                Some(Err(mpsc::error::TryRecvError::Disconnected)) => {
                    self.fail(link, &anyhow!("The capture ended without saying why"));
                    break;
                }
                _ => break,
            };
            if let Err(error) = self.media_event(link, event) {
                self.fail(link, &error);
                return;
            }
        }
        self.send_candidates(link);
    }
    /// Hands each viewer's next connection candidate to the command queue, once the one
    /// before it has gone out. A full queue only makes them wait.
    fn send_candidates(&mut self, link: &mut Link) {
        let Some(id) = self.id.as_deref() else {
            return;
        };
        let now = Instant::now();
        for (client, viewer) in &mut self.viewers {
            let Some(next) = viewer.candidates.next(&link.flow.borrow(), now) else {
                continue;
            };
            let Ok(packet) = protocol::signal_to(id, *client, next.value()) else {
                continue;
            };
            match link.send(
                packet,
                Pending::Candidate(self.key, viewer.key),
                Operation::StreamCandidate,
            ) {
                Ok(ticket) => viewer.candidates.sent(ticket, next),
                Err(_) => {
                    viewer.candidates.put_back(next);
                    break;
                }
            }
        }
    }
    pub(super) fn media_event(
        &mut self,
        link: &mut Link,
        event: publish_media::Output,
    ) -> Result<()> {
        match event {
            publish_media::Output::Ready {
                fast_capture,
                hardware_av1,
            } => {
                self.fast_capture = fast_capture;
                self.hardware_av1 = hardware_av1;
                self.ready = true;
                self.status.detail = WAITING.into();
                self.emit(link);
            }
            publish_media::Output::Offer(peer, sdp) => {
                if self.current(peer) {
                    let id = self
                        .id
                        .as_deref()
                        .ok_or_else(|| anyhow!("Sharing has stopped"))?;
                    let sent = protocol::admit(id, peer.client, Some(&sdp)).and_then(|packet| {
                        link.send(
                            packet,
                            Pending::Peer(self.key, peer),
                            Operation::StreamAdmit,
                        )
                    });
                    // An offer that can't go out costs that viewer their turn, never the
                    // share and the people already watching it.
                    if let Err(error) = sent {
                        self.drop_viewer(link, peer, &error);
                    }
                }
            }
            publish_media::Output::Signal(peer, value) => {
                if let Some(viewer) = self.viewers.get_mut(&peer.client).filter(|v| v.key == peer) {
                    viewer.candidates.push(value);
                }
            }
            publish_media::Output::Connected(peer) => {
                if let Some(viewer) = self.viewers.get_mut(&peer.client).filter(|v| v.key == peer) {
                    viewer.ready = true;
                    viewer.candidates.connected();
                    let (gathered, sent) = viewer.candidates.counts();
                    tracing::info!(
                        target: "flexspeak::stream",
                        viewer = peer.client,
                        gathered,
                        sent,
                        "viewer connected"
                    );
                }
                self.emit(link);
            }
            publish_media::Output::Left(peer) => {
                if self.current(peer) {
                    self.remove_viewer(link, peer.client);
                }
            }
            publish_media::Output::Stats {
                video,
                audio,
                level,
            } => {
                self.status.video_frames = video;
                self.status.audio_frames = audio;
                self.status.audio_level = level;
                self.emit(link);
            }
            publish_media::Output::Sound(on) => {
                // It answers every change, a slider's many among them.
                if self.sounding.replace(on) != Some(on) {
                    if on {
                        let _ = link
                            .events
                            .try_send(client::Event::Recovered(Source::StreamAudio));
                    }
                    self.emit(link);
                }
            }
            // The share carries on, so this is no "Your share stopped".
            publish_media::Output::Warning(error) => {
                let why = error
                    .downcast_ref::<Plain>()
                    .map_or("It can't be recorded right now.", |plain| plain.0);
                link.warn(
                    Source::StreamAudio,
                    format!("{why} Your share goes on, and the sound follows as soon as it can."),
                    &error,
                );
            }
            publish_media::Output::StandardCapture(error) => {
                self.fast_capture = false;
                // Nothing changes for anybody, so only the live bar's tooltip says which it is.
                tracing::warn!(target: "flexspeak::stream", "fast capture stopped working, the standard capture goes on: {error:#}");
                self.emit(link);
            }
            publish_media::Output::Failed(error) => return Err(error),
        }
        Ok(())
    }
}

/// Somebody you turned away from a share.
pub(super) struct Denied {
    /// How often, not counting while the share was full. The second time holds until the share
    /// ends.
    times: u8,
    pub(super) last: Instant,
}
