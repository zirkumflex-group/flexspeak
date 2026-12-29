//! Shares that ended without you: going live again after an update or a lost connection, and the
//! card that offers it.

use std::time::{Instant, SystemTime};

use super::microphone::Interruption;
use super::sharing::screen_allowed;
use crate::alerts::Source;
use crate::{App, Message, ServerSession, Task, audio, client, hub, resume, streaming, ui};

/// What ended a share that you didn't stop and that can go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareEnd {
    /// You went to another channel. Streams stay with the one they started in.
    ChangedChannels,
    Moved,
    Kicked,
    ByServer,
    /// Its capture stopped working, which the notice about that says.
    Failed,
}

/// Shares that ended without you stopping them. You are told on a card, which offers to share
/// the same again and stays until you answer it or share something.
#[derive(Debug, Clone)]
pub struct EndedShares {
    pub by: ShareEnd,
    pub at: Instant,
    /// What each of them was called.
    pub names: Vec<String>,
    /// How to share them again. One that a Mac's own picker chose is missing here, as that asks
    /// anew each time.
    pub shares: Vec<resume::Share>,
}

impl EndedShares {
    /// Whether the share dialog has to ask what to share, as not all of them can be found again.
    pub(crate) fn asks(&self) -> bool {
        self.names.len() > self.shares.len()
    }
}

/// How close together a share's end and a change of channel are one and the same: the server
/// tells of both, in either order.
pub(super) const SHARE_ENDED_WITH: std::time::Duration = std::time::Duration::from_secs(5);

/// How long after an update's restart or a lost connection your shares may still go live again.
/// Later you may be doing something else, and don't expect your screen to be seen.
pub(super) const RESHARE_WAIT: std::time::Duration = std::time::Duration::from_secs(2 * 60);

/// How long after one look for the sources to share again the next one waits.
pub(super) const RESHARE_LOOK: std::time::Duration = std::time::Duration::from_secs(5);

/// Shares to take up again: after an update's restart or a lost connection, once back in the
/// channel they ran in, or where you are when you press Share Again. Starting or stopping a share
/// by hand, leaving the channel and switching the setting off all end it: from then on only you
/// put something on air.
#[derive(Debug)]
pub struct Reshare {
    after: Interruption,
    pub(super) channel: u64,
    /// Whether you have been back in it: from then on, going to another one ends it.
    pub(super) reached: bool,
    shares: Vec<resume::Share>,
    /// When to look for them next, and whether a look is under way.
    look: Instant,
    looking: bool,
    /// When they are given up on. By the clock on the wall, which goes on while the computer
    /// sleeps: a lid opened again hours later must not put anything on air.
    pub(super) until: SystemTime,
    /// What is to be said of the ones that can't come back.
    gone: Vec<String>,
    /// What you were told, of those and of the ones waited for.
    said: String,
}

impl Reshare {
    pub(crate) fn new(saved: &resume::Server, restarted: SystemTime) -> Option<Self> {
        let mut reshare = Self::none(Interruption::Update, saved.channel?, restarted);
        reshare.shares = Some(saved.shares.clone()).filter(|shares| !shares.is_empty())?;
        Some(reshare)
    }

    /// Nothing yet to share again in this channel, after an interruption `at` this time.
    pub(super) fn none(after: Interruption, channel: u64, at: SystemTime) -> Self {
        Self {
            after,
            channel,
            reached: false,
            shares: Vec::new(),
            look: Instant::now(),
            looking: false,
            until: at + RESHARE_WAIT,
            gone: Vec::new(),
            said: String::new(),
        }
    }
}

/// What a share that a lost connection ended waits for before it goes live again by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveAgain {
    /// The connection, or the moment it takes to find what was shared.
    Connected,
    /// Its window, which is minimized or hidden.
    Window,
    /// You, back in the channel it ran in: that one's name, while there is such a channel.
    Channel(Option<String>),
}

impl ServerSession {
    /// What the shares the lost connection ended wait for, as long as any of them may still go
    /// live again.
    pub(crate) fn live_again(&self) -> Option<LiveAgain> {
        let reshare = self.reshare.as_ref().filter(|reshare| {
            reshare.after == Interruption::LostConnection && !reshare.shares.is_empty()
        })?;
        if self.stopping {
            return None;
        }
        let here = self.state.current.as_ref().filter(|_| self.connected);
        Some(match here {
            Some(here) if here.id != reshare.channel => {
                let mut channels = self.state.channels.iter();
                let before = channels.find(|channel| channel.id == reshare.channel);
                LiveAgain::Channel(before.map(|channel| channel.name.clone()))
            }
            Some(_) if !reshare.said.is_empty() => LiveAgain::Window,
            _ => LiveAgain::Connected,
        })
    }
}

/// What one look for the sources to share again found.
#[derive(Debug, Clone)]
pub struct Shareable {
    pub sources: Vec<streaming::publishing::ShareSource>,
    /// The outputs there now, if one of the shares had sound.
    pub outputs: Vec<audio::DeviceChoice>,
}

/// What can be shared again: the share dialog's list and, on a Mac, the quick share's, which
/// has the game's window. The dialog's has the system's picker there instead of windows.
fn what_can_be_shared(sound: bool) -> Result<Shareable, String> {
    let mut sources = streaming::share_sources().map_err(|error| error.to_string())?;
    // Asked for without leave, macOS puts its own question up.
    if cfg!(target_os = "macos") && screen_allowed() {
        sources.extend(streaming::quick_share_sources().map_err(|error| error.to_string())?);
    }
    let mut outputs = Vec::new();
    if sound {
        match audio::devices() {
            Ok(devices) => outputs = devices.outputs,
            Err(error) => tracing::warn!("Could not read the audio devices: {error:#}"),
        }
    }
    Ok(Shareable { sources, outputs })
}

impl App {
    /// One of your shares ended on its own accord: you left its channel, the server ended it, or
    /// its capture stopped working.
    /// Kept as it ran, for the card that offers to share it again.
    pub(crate) fn share_ended(
        &mut self,
        id: hub::SessionId,
        key: u64,
        ending: streaming::publishing::Ending,
    ) {
        use streaming::publishing::Ending;
        let Some(share) = self
            .session(id)
            .and_then(|session| session.streaming.sharing.share(key))
            // One you stopped a moment ago says so before it has ended.
            .filter(|share| !share.stop.as_ref().is_some_and(|stop| stop.stopped()))
        else {
            return;
        };
        let name = ui::share_in_words(share);
        let again = self.share_to_resume(share);
        let now = Instant::now();
        let recent = |at: Instant| now.saturating_duration_since(at) < SHARE_ENDED_WITH;
        let Some(session) = self.session_mut(id) else {
            return;
        };
        let changed = session.changed_channel.filter(|(_, at)| recent(*at));
        let by = match (ending, changed) {
            (Ending::Failed, _) => ShareEnd::Failed,
            (_, Some((how, _))) => how,
            (Ending::LeftChannel, None) => ShareEnd::ChangedChannels,
            (Ending::ByServer, None) => ShareEnd::ByServer,
        };
        // Several that end at once are told of together.
        let mut ended = (session.ended_shares.take())
            .filter(|ended| ended.by == by && recent(ended.at))
            .unwrap_or_else(|| EndedShares {
                by,
                at: now,
                names: Vec::new(),
                shares: Vec::new(),
            });
        ended.names.push(name);
        ended.shares.extend(again);
        session.ended_shares = Some(ended);
    }

    /// Shares again what the card about ended shares offers, in the channel you are in now.
    pub(super) fn share_ended_again(&mut self, id: hub::SessionId) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let channel = session.state.current.as_ref().map(|channel| channel.id);
        let (Some(ended), Some(channel)) = (session.ended_shares.take(), channel) else {
            return Task::none();
        };
        let asks = ended.asks();
        let mut tasks = Vec::new();
        if !ended.shares.is_empty() {
            let mut reshare = Reshare::none(Interruption::Ended, channel, SystemTime::now());
            reshare.reached = true;
            reshare.shares = ended.shares;
            session.reshare = Some(reshare);
            session.changed_channel = None;
            self.alerts.begin_in(id.0, Source::StreamResume);
            self.alerts.begin_in(id.0, Source::StreamPublish);
            tasks.extend(self.look_for_shares(id, Instant::now()));
        }
        if asks {
            tasks.push(self.update(Message::SwitchServer(id)));
            self.chat_come_back();
            tasks.push(self.update(Message::OpenShare(None)));
        }
        Task::batch(tasks)
    }

    /// One of your shares ended with the connection. It goes live again once the connection is
    /// back, unless you don't want that; then you are told, as nothing else says it is over.
    pub(super) fn share_lost(&mut self, id: hub::SessionId, key: u64) {
        let Some(session) = self.session(id) else {
            return;
        };
        let mut shares = session.streaming.sharing.shares.iter();
        let share = shares
            .find(|share| share.key == key)
            .and_then(|share| self.share_to_resume(share));
        let channel = session.state.current.as_ref().map(|channel| channel.id);
        let (Some(share), Some(channel)) = (share, channel) else {
            return;
        };
        if !self.share_after_update {
            self.raise_for(
                id,
                Source::StreamResume,
                "Your share ended as the connection dropped. Share again to go live.",
            );
            return;
        }
        let now = SystemTime::now();
        let Some(session) = self.session_mut(id) else {
            return;
        };
        // Another share may still wait for its window, from before the drop.
        let mut reshare = session
            .reshare
            .take()
            .filter(|reshare| reshare.channel == channel)
            .unwrap_or_else(|| Reshare::none(Interruption::LostConnection, channel, now));
        reshare.after = Interruption::LostConnection;
        reshare.reached = false;
        reshare.look = Instant::now();
        reshare.until = now + RESHARE_WAIT;
        reshare.shares.push(share);
        session.reshare = Some(reshare);
    }

    /// What this server shares now, for the restart of an update.
    pub(super) fn shares_to_resume(&self, session: &ServerSession) -> Vec<resume::Share> {
        let shares = session.streaming.sharing.shares.iter();
        shares
            .filter_map(|share| self.share_to_resume(share))
            .collect()
    }

    /// What it takes to put this share on air again as it is, if it is on.
    fn share_to_resume(&self, share: &streaming::publishing::Status) -> Option<resume::Share> {
        use streaming::publishing::{ShareSource, SourceKind, Subject};
        // One you stopped a moment ago says so before it has ended.
        if !share.active || share.stop.as_ref().is_some_and(|stop| stop.stopped()) {
            return None;
        }
        // On a Mac the system's picker asks what to share each time, and the main screen is
        // whichever is the main one by then.
        let kind = share.kind.clone().filter(|kind| {
            !matches!(kind, SourceKind::Screen(id) if id.is_none() || cfg!(target_os = "macos"))
        })?;
        let monitor = match kind {
            SourceKind::Screen(Some(screen)) => (self.monitor)(screen),
            _ => None,
        };
        Some(resume::Share {
            monitor,
            game: self.share_subject(Some(&kind)) == Subject::Game,
            source: ShareSource {
                kind,
                name: share.source.clone(),
            },
            access: share.access,
            quality: share.quality,
            sound: share.output.clone().filter(|_| share.asks_sound()),
        })
    }

    /// Whether something you share now goes live again after an update's restart.
    pub(crate) fn shares_go_on(&self) -> bool {
        self.share_after_update
            && self
                .sessions
                .iter()
                .any(|session| !self.shares_to_resume(session).is_empty())
    }

    /// Once a second: looks for what ran before an interruption, on each server that is back in
    /// the channel it ran in. What is there comes back as `Message::ShareAgain`.
    pub(super) fn share_again(&mut self, now: Instant) -> Vec<Task> {
        let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
        ids.into_iter()
            .filter_map(|id| self.look_for_shares(id, now))
            .collect()
    }

    fn look_for_shares(&mut self, id: hub::SessionId, now: Instant) -> Option<Task> {
        let window_state = self.window_state;
        let session = self.session_mut(id)?;
        let can_share = |reshare: &Reshare| session.can_share_in(reshare.channel);
        let there = session.reshare.as_ref().is_some_and(can_share);
        let reshare = session.reshare.as_mut()?;
        if SystemTime::now() >= reshare.until {
            tracing::info!(
                target: "flexspeak::stream",
                session = id.0,
                shares = reshare.shares.len(),
                after = ?reshare.after,
                "gave up on sharing again"
            );
            let told = !reshare.said.is_empty();
            let after = reshare.after;
            let mut gone = std::mem::take(&mut reshare.gone);
            self.end_reshare(id);
            if told {
                gone.push(format!(
                    "The window you shared {} didn't come back in time. Share it again to go \
                     live.",
                    after.before()
                ));
            } else if after == Interruption::LostConnection {
                gone.push(
                    "Your share ended as the connection dropped, and that was too long ago to \
                     start it again by itself. Share again to go live."
                        .into(),
                );
            }
            if !gone.is_empty() {
                self.raise_for(id, Source::StreamResume, gone.join(" "));
            }
            return None;
        }
        if !there || reshare.looking || now < reshare.look {
            return None;
        }
        // Listing what can be shared starts the graphics card up each time, so while windows are
        // waited for it is only done once one of them shows, or has closed.
        let away = |share: &resume::Share| match share.source.kind {
            streaming::publishing::SourceKind::Window(window) => {
                window_state(window) == streaming::WindowState::Hidden
            }
            _ => false,
        };
        if !reshare.said.is_empty() && reshare.shares.iter().all(away) {
            return None;
        }
        reshare.looking = true;
        let sound = reshare.shares.iter().any(|share| share.sound.is_some());
        Some(Task::perform(
            async move {
                tokio::task::spawn_blocking(move || what_can_be_shared(sound))
                    .await
                    .map_err(|error| error.to_string())?
            },
            move |found| Message::ShareAgain(id, found),
        ))
    }

    /// Takes the shares from before the interruption up again, each as it ran, with what can be
    /// shared now, and says which isn't there. A window that is minimized is waited for: a
    /// full-screen game minimizes itself as you leave it to press Restart.
    pub(crate) fn shares_found(&mut self, id: hub::SessionId, found: Result<Shareable, String>) {
        use streaming::{WindowState, publishing::SourceKind};
        let (window_state, monitor) = (self.window_state, self.monitor);
        // Without one, it ended while the sources were being listed.
        let Some(session) = self.session_mut(id) else {
            return;
        };
        let Some(mut reshare) = session.reshare.take() else {
            return;
        };
        if !session.can_share_in(reshare.channel) || SystemTime::now() >= reshare.until {
            // The connection dropped, and once it is back, so may the shares be. Or the list took
            // too long, and the next look gives up on them.
            reshare.looking = false;
            session.reshare = Some(reshare);
            return;
        }
        let now = match found {
            Ok(now) => now,
            Err(error) => {
                tracing::warn!(target: "flexspeak::stream", session = id.0, source = ?Source::StreamResume, error, "what can be shared couldn't be listed");
                self.raise_for(
                    id,
                    Source::StreamResume,
                    "What is open on your computer couldn't be listed. Share it again yourself.",
                );
                return;
            }
        };
        let (found, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut reshare.shares)
            .into_iter()
            .partition(|share| share.find(&now.sources, monitor).is_some());
        tracing::info!(
            target: "flexspeak::stream",
            session = id.0,
            found = found.len(),
            gone = gone.len(),
            after = ?reshare.after,
            "sharing again"
        );
        let before = reshare.after.before();
        for share in found {
            self.share_as_before(id, reshare.channel, share, &now);
        }
        let mut waiting = None;
        for share in gone {
            let (detail, waits) = match share.source.kind {
                SourceKind::Screen(_) => (
                    format!("The screen you shared {before} isn't connected any more."),
                    false,
                ),
                SourceKind::Camera(_) => (
                    format!("The camera you shared {before} isn't connected any more."),
                    false,
                ),
                SourceKind::Window(_) if !(self.screen_allowed)() => (
                    "macOS doesn't let the updated Flexspeak record your screen yet. Allow it \
                     under Settings → Permissions, then share again."
                        .into(),
                    false,
                ),
                SourceKind::Window(window) if window_state(window) == WindowState::Closed => {
                    (format!("The window you shared {before} was closed."), false)
                }
                SourceKind::Window(_) => (
                    format!(
                        "The window you shared {before} is minimized or hidden. Bring it back \
                         within two minutes and it goes live again."
                    ),
                    true,
                ),
            };
            if waits {
                waiting = Some(detail);
                reshare.shares.push(share);
            } else if !reshare.gone.contains(&detail) {
                reshare.gone.push(detail);
            }
        }
        // A line for each, led by the one that you can still do something about.
        let said: Vec<_> = (waiting.into_iter())
            .chain(reshare.gone.iter().cloned())
            .collect();
        let said = said.join("\n");
        if said != reshare.said {
            self.alerts.begin_in(id.0, Source::StreamResume);
            if !said.is_empty() {
                self.raise_for(id, Source::StreamResume, &said);
            }
        }
        reshare.said = said;
        reshare.look = Instant::now() + RESHARE_LOOK;
        reshare.looking = false;
        if let Some(session) = self.session_mut(id).filter(|_| !reshare.shares.is_empty()) {
            session.reshare = Some(reshare);
        }
    }

    fn share_as_before(
        &mut self,
        id: hub::SessionId,
        channel: u64,
        share: resume::Share,
        now: &Shareable,
    ) {
        let Some(source) = share.find(&now.sources, self.monitor).cloned() else {
            return;
        };
        let mut audio = None;
        if let Some(asked) = share.sound {
            audio = audio::find_choice(&now.outputs, &asked.id, None).cloned();
            // Never another one's: what that plays wasn't on air.
            if audio.is_none() {
                self.raise_for(
                    id,
                    Source::StreamAudio,
                    "The output your share took its sound from isn't there any more. Your share \
                     goes on without sound.",
                );
            }
        }
        if share.game {
            self.shared_game(source.kind.clone());
        }
        let options = self.share_options(source, audio, share.quality, share.access);
        self.recap.share_comes_back(Instant::now());
        self.send_to(id, client::Command::ResumeSharing(channel, options));
    }

    /// Stops waiting to share again on this server, and takes the notice about it away.
    pub(super) fn end_reshare(&mut self, id: hub::SessionId) {
        if let Some(session) = self.session_mut(id)
            && session.reshare.take().is_some()
        {
            self.alerts.begin_in(id.0, Source::StreamResume);
        }
    }

    /// Closes a notice. The one about a share that is waited for says that it goes live again, so
    /// closing it is a no to that.
    pub(super) fn dismiss_alert(&mut self, incident: u64) {
        let visible = self.alerts.visible();
        let about = visible.iter().find(|alert| alert.id == incident);
        if about.is_some_and(|alert| alert.source == Source::StreamResume)
            && let Some(id) = self.alerts.session_of(incident)
        {
            self.end_reshare(hub::SessionId(id));
        }
        self.alerts.dismiss(incident);
    }

    /// [`Self::end_reshare`] on every server.
    pub(super) fn end_reshares(&mut self) {
        let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
        for id in ids {
            self.end_reshare(id);
        }
    }
}
