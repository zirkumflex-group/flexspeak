//! Your shares on one server: asking for them, letting people in, and ending them.

mod dialog;
mod options;
mod share;

use super::draw::Canvas;
use super::surface::Surfaces;
use super::{MAX_SHARES, protocol, publish_media};
use crate::{
    alerts::Source,
    audio::DeviceChoice,
    client,
    command_flow::{Flow, Operation, Ticket},
};
use anyhow::{Result, anyhow, ensure};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc;
use tsclientlib::{ClientId, CommandError};

pub use dialog::{PreviewState, Still, Ui};
pub use options::{
    Access, CAMERA_QUALITY, Options, Preset, Quality, Resolution, ShareDefaults, ShareSource,
    SourceGroup, SourceKind, Struggle, Subject, default_source, generic_name,
};
use share::{Link, NO_ANSWER, Pending, SLOW_DOWN, Share, Shown, refusal, refused_share};

pub const MAX_VIEWERS: usize = 4;

/// One share as the window knows it.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// Which of your shares this is; unique on its server.
    pub key: u64,
    pub stop: Option<publish_media::Stop>,
    pub active: bool,
    pub live: bool,
    /// It ended with the connection to the server, not because anybody stopped it.
    pub lost: bool,
    pub detail: String,
    /// Who may watch the running share.
    pub access: Access,
    /// What the running share shows: a screen's, window's or camera's name.
    pub source: String,
    /// What kind of source that is, and which one.
    pub kind: Option<SourceKind>,
    /// The output its system audio comes from, or came from before you switched it off.
    pub output: Option<DeviceChoice>,
    /// Whether system audio goes out with it.
    pub system_audio: bool,
    /// It was asked for just now, and whether it can be recorded isn't known yet.
    pub sound_starting: bool,
    /// It should, but the output it came from is gone and no other works.
    pub sound_lost: bool,
    pub quality: Quality,
    /// Whether you asked to see its own picture.
    pub preview: bool,
    /// The slot and generation its own picture shows on, while it does.
    pub shown: Option<(usize, u64)>,
    /// What viewers draw on it, where they can at all: the window says who may, and clears it.
    pub canvas: Option<Arc<Canvas>>,
    pub requests: Vec<(u16, String)>,
    /// Whom you turned away once already: the next Deny holds until the share ends.
    pub denied: Vec<u16>,
    pub viewers: Vec<(u16, String, bool)>,
    pub video_frames: u64,
    pub audio_frames: u64,
    pub audio_level: f32,
    /// What ended it, when it can go on where you are now.
    pub ending: Option<Ending>,
}

impl Status {
    /// Whether system audio was asked for, whether or not it sounds now.
    pub fn asks_sound(&self) -> bool {
        self.system_audio || self.sound_starting || self.sound_lost
    }
}

/// How a share ended that can go on where you are now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// You are in another channel now, and streams belong to the one they started in.
    LeftChannel,
    /// The server ended it.
    ByServer,
    /// Its capture stopped working, though what it showed is still there as far as is known.
    Failed,
}

/// Your shares on one server: up to [`MAX_SHARES`] at once, such as a screen and a camera,
/// each its own stream with its own viewers.
pub struct Publisher {
    link: Link,
    shares: Vec<Share>,
    next_key: u64,
    surfaces: Arc<Surfaces>,
    /// Whether this server is the one on screen; only then do shares show their own picture.
    foreground: bool,
    /// Where this app plays its voices now, which shares leave out of their system audio. It is
    /// another output than the chosen one while that is gone.
    voice_output: Option<DeviceChoice>,
}

impl Publisher {
    pub fn new(
        events: mpsc::Sender<client::Event>,
        flow: Rc<RefCell<Flow>>,
        surfaces: Arc<Surfaces>,
    ) -> Self {
        Self {
            link: Link {
                events,
                flow,
                pending: HashMap::new(),
                members: HashMap::new(),
                own: None,
                next_peer: 0,
                uncertain: Vec::new(),
            },
            shares: Vec::new(),
            next_key: 0,
            surfaces,
            foreground: false,
            voice_output: None,
        }
    }
    pub fn active(&self) -> bool {
        self.shares.iter().any(Share::active)
    }
    fn index(&self, key: u64) -> Option<usize> {
        self.shares.iter().position(|share| share.key == key)
    }
    /// Forgets stopped shares, then asks the server for the next start and shows or hides
    /// each share's picture.
    fn settle(&mut self) {
        self.shares.retain(Share::active);
        self.send_setups();
        self.shares.retain(Share::active);
        self.update_previews();
    }
    /// One start at a time: the server says which client started a stream, not which request
    /// it answers, so the next share asks only once the one before it is confirmed.
    fn send_setups(&mut self) {
        if !self.link.uncertain.is_empty()
            || self
                .shares
                .iter()
                .any(|share| share.active() && share.confirming())
        {
            return;
        }
        while let Some(share) = self.shares.iter_mut().find(|share| {
            share.active() && share.ready && share.setup.is_none() && share.id.is_none()
        }) {
            match share.send_setup(&mut self.link) {
                Ok(()) => break,
                Err(error) => share.fail(&mut self.link, &error),
            }
        }
    }
    /// Puts each share's own picture on a free slot while you want it and the server is on
    /// screen, and takes it off otherwise.
    fn update_previews(&mut self) {
        for index in 0..self.shares.len() {
            let share = &self.shares[index];
            let wanted = self.foreground && share.preview && share.active();
            if !wanted {
                if share.shown.is_some() {
                    let share = &mut self.shares[index];
                    share.hide();
                    share.emit(&self.link);
                }
                continue;
            }
            if share.shown.is_some() {
                continue;
            }
            let used: Vec<usize> = self
                .shares
                .iter()
                .filter_map(|share| share.shown.as_ref().map(|shown| shown.slot))
                .collect();
            let Some(slot) = (super::MAX_WATCHES..super::SLOTS).find(|slot| !used.contains(slot))
            else {
                continue;
            };
            let surface = self.surfaces.get(slot).clone();
            let generation = surface.begin();
            let share = &mut self.shares[index];
            if share
                .command(publish_media::Input::Preview(Some((
                    surface.clone(),
                    generation,
                ))))
                .is_ok()
            {
                share.shown = Some(Shown {
                    surface,
                    slot,
                    generation,
                });
                share.emit(&self.link);
            } else {
                // The worker is busy; the next tick tries again.
                surface.end(generation);
            }
        }
    }
    #[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
    /// Starts a stand-in share; it runs for as long as the returned value is held.
    pub fn pretend_sharing(&mut self) -> impl Sized + use<> {
        let (worker, commands, output, active) = publish_media::test_worker();
        self.next_key += 1;
        let options = Options {
            source: ShareSource {
                kind: SourceKind::Screen(None),
                name: "Screen".into(),
            },
            audio: None,
            voice_output: None,
            quality: Quality::default(),
            access: Access::default(),
            fast_capture: false,
            hardware_av1: false,
            drawing: Default::default(),
        };
        self.shares.push(Share::new(self.next_key, worker, options));
        (commands, output, active)
    }
    pub fn sync(&mut self, own: ClientId, members: HashMap<u16, String>) {
        self.link.own = Some(own.0);
        self.link.members = members;
        for share in &mut self.shares {
            let gone: Vec<_> = share
                .viewers
                .keys()
                .chain(share.requests.keys())
                .copied()
                .filter(|id| !self.link.members.contains_key(id))
                .collect();
            for id in gone {
                share.remove_viewer(&mut self.link, id);
            }
            if let Some(canvas) = share.canvas() {
                for (id, viewer) in &share.viewers {
                    canvas.rename(viewer.key, &self.link.members[id]);
                }
            }
        }
        self.settle();
    }
    /// The output this app's voices play on now, if it has one.
    pub fn set_voice_output(&mut self, output: Option<DeviceChoice>) {
        if output.is_some() {
            self.voice_output = output;
        }
        for share in &mut self.shares {
            if share.active()
                && self.voice_output.is_some()
                && share.options.voice_output != self.voice_output
                && share
                    .command(publish_media::Input::VoiceOutput(self.voice_output.clone()))
                    .is_ok()
            {
                share.options.voice_output = self.voice_output.clone();
            }
        }
    }
    /// Starts another share, or says why it can't in words for whoever shares.
    pub fn start(&mut self, mut options: Options) -> Result<()> {
        ensure!(
            self.shares.len() < MAX_SHARES,
            "You can share up to {MAX_SHARES} streams at once. Stop one first."
        );
        // The system picker asks what to share each time, so it may be asked again.
        ensure!(
            options.source.kind == SourceKind::Screen(None)
                || !self
                    .shares
                    .iter()
                    .any(|share| share.options.source.kind == options.source.kind),
            "You're already sharing {}.",
            options.source.name
        );
        ensure!(self.link.uncertain.is_empty(), NO_ANSWER);
        ensure!(
            !self.link.flow.borrow().cooling_down(Instant::now()),
            SLOW_DOWN
        );
        options.quality.validate()?;
        if self.voice_output.is_some() {
            options.voice_output = self.voice_output.clone();
        }
        let worker = publish_media::start(options.clone())?;
        self.next_key += 1;
        let mut share = Share::new(self.next_key, worker, options);
        share.emit(&self.link);
        self.shares.push(share);
        self.settle();
        Ok(())
    }
    /// Tells whoever wanted to share why nothing started.
    pub fn not_started(&self, error: &anyhow::Error) {
        self.link
            .warn(Source::StreamStart, error.to_string(), error);
    }
    /// Stops one share, or with `None` every one.
    pub fn stop(&mut self, key: Option<u64>, detail: &str) {
        for share in &mut self.shares {
            if key.is_none_or(|key| key == share.key) && share.active() {
                share.stop(&mut self.link, detail);
            }
        }
        self.settle();
    }
    /// You are in another channel now. Your shares stay behind, and the window offers them
    /// again there.
    pub fn left_channel(&mut self) {
        for share in &mut self.shares {
            share.status.ending = Some(Ending::LeftChannel);
        }
        self.stop(None, "You changed channels");
    }
    pub fn reset(&mut self) {
        for mut share in std::mem::take(&mut self.shares) {
            let lost = share.active();
            share.worker = None;
            share.hide();
            share.status = Status {
                lost,
                ..Status::default()
            };
            share.emit(&self.link);
        }
        for ticket in self.link.pending.keys() {
            self.link.flow.borrow_mut().cancel(*ticket);
        }
        self.link.pending.clear();
        self.link.uncertain.clear();
    }
    /// Changes one share's system audio and quality while it runs.
    pub fn configure(&mut self, key: u64, live: publish_media::Live) -> Result<()> {
        let index = self
            .index(key)
            .ok_or_else(|| anyhow!("Sharing has stopped"))?;
        let share = &mut self.shares[index];
        share.configure(live)?;
        share.emit(&self.link);
        Ok(())
    }
    /// Your answer to someone who asked to watch.
    pub fn decide(&mut self, key: u64, peer: u16, allow: bool) {
        let Some(index) = self.index(key) else {
            return;
        };
        let share = &mut self.shares[index];
        if let Err(error) = share.decide(&mut self.link, peer, allow) {
            if allow {
                self.link.warn_unwatched(&share.requests[&peer], &error);
            } else {
                // They go on asking, so the button is still there to press.
                tracing::warn!(target: "flexspeak::stream", "a viewer couldn't be turned away: {error:#}");
            }
        }
        self.settle();
    }
    /// Shows or hides one share's own picture, or with `None` every one's.
    pub fn set_preview(&mut self, key: Option<u64>, on: bool) {
        for share in &mut self.shares {
            if key.is_none_or(|key| key == share.key) && share.preview != on {
                share.preview = on;
                share.emit(&self.link);
            }
        }
        self.update_previews();
    }
    pub fn notification(&mut self, name: &str, args: &protocol::Args) {
        if name == "notifystreamstarted"
            && self.link.own.is_some()
            && args.get("clid").and_then(|v| v.parse().ok()) == self.link.own
        {
            let Some(id) = args.get("id").filter(|id| {
                !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
            }) else {
                return;
            };
            if self
                .shares
                .iter()
                .any(|share| share.id.as_deref() == Some(id.as_str()))
            {
                return;
            }
            let waiting = self
                .shares
                .iter()
                .position(|share| share.active() && share.confirming());
            match waiting {
                Some(index) => self.shares[index].started(&self.link, id.clone()),
                // A stream none of the running shares asked for: a start whose share was
                // stopped before the server confirmed it.
                None => {
                    if !self.link.uncertain.is_empty() {
                        self.link.uncertain.remove(0);
                    }
                    if let Err(error) =
                        self.link
                            .send(protocol::stop(id), Pending::Stop, Operation::StreamStop)
                    {
                        tracing::warn!(target: "flexspeak::stream", "a late start couldn't be taken back: {error:#}");
                    }
                }
            }
            self.settle();
            return;
        }
        let Some(index) = self
            .shares
            .iter()
            .position(|share| share.id.is_some() && share.id.as_ref() == args.get("id"))
        else {
            return;
        };
        self.shares[index].notification(&mut self.link, name, args);
        self.settle();
    }
    pub fn result(
        &mut self,
        ticket: Ticket,
        result: &std::result::Result<(), CommandError>,
    ) -> bool {
        let Some(kind) = self.link.pending.remove(&ticket) else {
            return false;
        };
        let flooding = |error: &CommandError| error.error == tsclientlib::TsError::ClientIsFlooding;
        match kind {
            // It is over here either way, and mostly on the server already.
            Pending::Stop => {
                if let Err(error) = result {
                    tracing::info!(target: "flexspeak::stream", error = ?error.error, "the server refused to end a share");
                }
            }
            Pending::Setup(key) => match self.index(key) {
                // Its share was stopped while the server decided; a refusal means no stream.
                None => {
                    if result.is_err() {
                        self.link.uncertain.retain(|uncertain| *uncertain != ticket);
                    }
                }
                Some(index) => {
                    if let Err(error) = result {
                        let share = &mut self.shares[index];
                        share.setup = None;
                        // A server asking to slow down has its own notice.
                        if flooding(error) {
                            share.stop(&mut self.link, SLOW_DOWN);
                        } else {
                            let error = refusal(error).context(refused_share(error));
                            share.fail(&mut self.link, &error);
                        }
                    }
                }
            },
            Pending::Peer(key, peer) => {
                if let Some(index) = self.index(key)
                    && self.shares[index].current(peer)
                    && let Err(error) = result
                {
                    // A server asking to slow down has its own notice.
                    if flooding(error) {
                        self.shares[index].remove_viewer(&mut self.link, peer.client);
                    } else {
                        self.shares[index].drop_viewer(&mut self.link, peer, &refusal(error));
                    }
                }
            }
            Pending::Candidate(key, peer) => {
                if let Some(index) = self.index(key)
                    && let Some(viewer) = self.shares[index]
                        .viewers
                        .get_mut(&peer.client)
                        .filter(|viewer| viewer.key == peer)
                {
                    // One the server was too busy for goes again after the wait.
                    let again = result.as_ref().is_err_and(flooding);
                    viewer.candidates.reply(ticket, again);
                    if let Err(error) = result
                        && !again
                        && !viewer.ready
                    {
                        self.shares[index].drop_viewer(&mut self.link, peer, &refusal(error));
                    }
                }
            }
        }
        self.settle();
        true
    }
    pub fn timeout(&mut self, ticket: Ticket) -> bool {
        let Some(kind) = self.link.pending.remove(&ticket) else {
            return false;
        };
        match kind {
            Pending::Stop => {
                tracing::info!(target: "flexspeak::stream", "the server didn't confirm that a share ended");
            }
            // Stopping finds the start sent, so it stays uncertain until its stream shows up.
            Pending::Setup(key) => {
                if let Some(index) = self.index(key) {
                    let error = anyhow!("The start timed out").context(NO_ANSWER);
                    self.shares[index].fail(&mut self.link, &error);
                }
            }
            Pending::Peer(key, peer) => {
                if let Some(index) = self.index(key)
                    && self.shares[index].current(peer)
                {
                    let error = anyhow!("The server didn't answer");
                    self.shares[index].drop_viewer(&mut self.link, peer, &error);
                }
            }
            Pending::Candidate(key, peer) => {
                if let Some(index) = self.index(key)
                    && let Some(viewer) = self.shares[index]
                        .viewers
                        .get_mut(&peer.client)
                        .filter(|viewer| viewer.key == peer)
                {
                    viewer.candidates.reply(ticket, false);
                    if !viewer.ready {
                        let error = anyhow!("The server didn't answer");
                        self.shares[index].drop_viewer(&mut self.link, peer, &error);
                    }
                }
            }
        }
        self.settle();
        true
    }
    /// `foreground`: the server is the one on screen, so shares may show their own picture.
    pub fn tick(&mut self, foreground: bool) {
        self.foreground = foreground;
        for share in &mut self.shares {
            share.tick(&mut self.link);
        }
        self.settle();
    }
    #[cfg(test)]
    fn media_event(&mut self, key: u64, event: publish_media::Output) -> Result<()> {
        let index = self.index(key).ok_or_else(|| anyhow!("No such share"))?;
        self.shares[index].media_event(&mut self.link, event)?;
        self.settle();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
