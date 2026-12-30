//! Watching streams: opening and closing them, where each stands, their sound, and trying again
//! when one breaks off.

use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use super::notices::Toast;
use super::server_events::Due;
use super::session::{Again, REWATCH_WAIT, WatchRetry};
use super::window::in_front;
use crate::alerts::Source;
use crate::{
    App, ServerSession, Tab, client, hub, notify, server_log, settings, sounds, streaming, ui,
    usage,
};

impl App {
    /// What the streams on the server do: those you watch, and your own shares.
    pub(super) fn streaming_event(&mut self, index: usize, event: streaming::Event, due: &mut Due) {
        let id = self.sessions[index].id;
        let on = self.on_server(id);
        let session = &mut self.sessions[index];
        let active = self.active == Some(id);
        let share_sounds = viewer_sounds(&session.streaming.sharing.shares, &event);
        // In front, the window shows it itself, whichever server is on screen.
        if let Some(name) = asked_to_watch(&session.streaming.sharing.shares, &event).first()
            && !in_front(self.window_focused)
        {
            due.toast = Some(Toast {
                title: format!("{name} asked to watch your stream{on}"),
                body: "Open Flexspeak to let them in.".into(),
                about: notify::About::Watch(id),
            });
        }
        for sound in &share_sounds {
            let words = match sound {
                sounds::Sound::StreamStarted => "started sharing",
                sounds::Sound::StreamStopped => "stopped sharing",
                _ => continue,
            };
            session.log.add(server_log::Tone::Stream, "You", words);
        }
        due.sounds
            .extend(share_sounds.into_iter().map(sounds::Heard::from));
        if let streaming::Event::Catalog(catalog) = &event {
            let auto = auto_watch_streams(session, catalog, &self.auto_watch);
            due.sounds.extend(
                stream_changes(session, catalog)
                    .into_iter()
                    .map(sounds::Heard::from),
            );
            // Streams play only on the server on screen: the others are watched once
            // you are there.
            if active && session.connected {
                due.rewatch = session.watch_again(catalog, Instant::now());
                if !(due.rewatch.is_empty() && auto.is_empty()) {
                    tracing::info!(
                        target: "flexspeak::stream",
                        session = id.0,
                        watched_before = due.rewatch.len(),
                        always_watched = auto.len(),
                        "streams open by themselves"
                    );
                }
                for stream in auto {
                    if !due.rewatch.contains(&stream) {
                        session.show_what_opens(&stream);
                        due.rewatch.push(stream);
                    }
                }
                // The client refuses one more than that, and says so: nobody asked for
                // these just now.
                let watched = session.streaming.watched();
                due.rewatch
                    .truncate(streaming::MAX_WATCHES.saturating_sub(watched));
            } else {
                let auto = auto.into_iter().map(Again::Stream).collect();
                session.expect(auto, REWATCH_WAIT);
            }
        }
        // A streamer's stream starts at the volume saved for them, and muted if that
        // is how you left it. From there each of their streams has its own.
        if let streaming::Event::State { stream, .. } = &event
            && !session.streaming.volumes.contains_key(&stream.id)
            && let Some(uid) = session
                .state
                .channels
                .iter()
                .flat_map(|channel| &channel.members)
                .find(|member| member.id == stream.publisher && !member.uid.is_empty())
                .map(|member| &member.uid)
        {
            let volume = self.stream_volumes.get(uid).copied();
            if self.stream_muted.contains(uid) {
                session
                    .streaming
                    .start_muted(&stream.id, volume.unwrap_or(100));
            } else if let Some(volume) = volume {
                session.streaming.volumes.insert(stream.id.clone(), volume);
            }
        }
        // As the connection drops, its streams end one by one before it says so itself, and
        // the list of streams empties. Here all are still there to be noted, one that
        // broke off and waits to be tried again too, and go together. One by one, the last
        // would count as all there is, and come out of hiding for it.
        if matches!(event, streaming::Event::Lost) {
            let before = self.ui.fullscreen.take_if(|_| active);
            session.lose_streams(before);
            session.streaming.clear_picture();
            // Nobody stopped sharing: the list that empties next is not compared.
            session.catalog_seen = false;
        }
        // Your own Stop forgets the stream first, so only an end you didn't ask for
        // finds it still on screen.
        let on_screen = matches!(&event, streaming::Event::State { generation, .. }
            if session.streaming.watching.iter().any(|w| w.generation == *generation));
        // A picture that broke off keeps its place while it is tried again.
        let broke_off = session.streaming.broke_off(&event);
        let mut by_hand = false;
        if let streaming::Event::State { stream, .. } = &event {
            let watch = session.streaming.watching(&stream.id);
            by_hand = watch.is_some_and(|watch| watch.comeback.by_hand);
            if broke_off {
                session.streaming.hold(&stream.id);
            }
        }
        let shared = session.streaming.sharing.active();
        if !broke_off {
            session.streaming.update(event.clone());
        }
        // A viewer who is new may be somebody you blocked.
        if matches!(event, streaming::Event::Publishing(_)) {
            session.bar_blocked(&self.contacts);
        }
        // What a card says of your PC's sound is about a share that goes on.
        if shared && !session.streaming.sharing.active() {
            self.alerts.begin_in(id.0, Source::StreamAudio);
        }
        match &event {
            streaming::Event::State {
                phase,
                detail,
                stream,
                ..
            } => match phase {
                // A picture that broke off, and someone you auto-watch, is tried again a
                // few times before you hear of it, unless they said no.
                streaming::Phase::Failed => {
                    if streaming::publisher_said_no(detail)
                        || !self.retry_failed_watch(id, stream, broke_off, by_hand)
                    {
                        if let Some(session) = self.session_mut(id)
                            && broke_off
                        {
                            session.streaming.forget(&stream.id);
                        }
                        self.raise_for(id, Source::StreamWatch, detail)
                    }
                }
                streaming::Phase::Stopped if on_screen && !streaming::ended_as_expected(detail) => {
                    self.raise_for(id, Source::StreamEnded, detail)
                }
                streaming::Phase::Receiving => self.alerts.recover_in(id.0, Source::StreamWatch),
                _ => {}
            },
            streaming::Event::Notice(detail) if !detail.is_empty() => {
                self.raise_for(id, Source::StreamDiscovery, detail)
            }
            _ => {}
        }
    }

    pub(super) fn watch_stream(&mut self, id: String) {
        if self.live() && self.tab == Tab::Home {
            // Your own Watch takes over from a try that is still to come.
            self.server_mut().watch_retries.remove(&id);
            self.begin_alert(Source::StreamWatch);
            self.begin_alert(Source::StreamFrame);
            let session = self.server_mut();
            session.streaming.unhide(&id);
            session.streaming.unfold();
            if session.rewatch_over(Instant::now()) {
                session.streaming.settle();
            }
            // Also once full screen gives the stage back.
            if let Some(before) = &mut self.ui.fullscreen {
                before.others_hidden = false;
            }
            self.command(client::Command::WatchStream(id));
        }
    }

    pub(super) fn stop_watching(&mut self, id: Option<String>) {
        // A try that is still to come must not undo your own Stop.
        let retries = &mut self.server_mut().watch_retries;
        match &id {
            Some(id) => {
                retries.remove(id);
            }
            None => {
                retries.clear();
                // Nor must somebody who has only just left, once they are back.
                let session = self.server_mut();
                session.rewatch.clear();
                session.departures.clear();
            }
        }
        if self.command(client::Command::StopWatching(id.clone())) {
            match id {
                Some(id) => self.server_mut().streaming.forget(&id),
                None => self.server_mut().streaming.clear_picture(),
            }
        }
    }

    pub(super) fn toggle_auto_watch(&mut self, id: u16) {
        if let Some(uid) = self
            .find_member(id)
            .filter(|m| !m.uid.is_empty() && !m.is_self)
            .map(|m| m.uid.clone())
        {
            let on = !self.auto_watch.remove(&uid);
            if on {
                self.auto_watch.insert(uid);
            }
            let people = self.auto_watch.clone();
            self.save_preference(
                |saved| saved.auto_watch = people,
                "That applies for now but was not saved",
            );
            // Already live in your channel: turning it on joins them now.
            if on {
                let streaming = &self.server().streaming;
                let live: Vec<_> = streaming
                    .catalog
                    .iter()
                    .filter(|stream| stream.publisher == id)
                    .cloned()
                    .collect();
                let mut watched = streaming.watched();
                for stream in auto_watchable(streaming, &live, &mut watched) {
                    self.server_mut().streaming.unhide(&stream);
                    self.command(client::Command::WatchStream(stream));
                }
            }
        }
    }

    /// Lines up another try at a watch that broke off by itself, or a failed one of someone you
    /// auto-watch, unless its tries are used up. True if one is coming.
    fn retry_failed_watch(
        &mut self,
        id: hub::SessionId,
        stream: &streaming::StreamInfo,
        broke_off: bool,
        by_hand: bool,
    ) -> bool {
        let picked = self.session(id).is_some_and(|session| {
            session.connected
                && (broke_off
                    || picked_for_auto_watch(
                        &session.state.channels,
                        stream.publisher,
                        &self.auto_watch,
                    ))
        });
        let Some(session) = self.session_mut(id).filter(|_| picked) else {
            return false;
        };
        let delay = retry_watch(
            &mut session.watch_retries,
            &stream.id,
            by_hand,
            Instant::now(),
        );
        let tries = session
            .watch_retries
            .get(&stream.id)
            .map_or(0, |retry| retry.tries);
        tracing::info!(
            target: "flexspeak::stream",
            session = id.0,
            stream = stream.id.as_str(),
            tries,
            broke_off,
            by_hand,
            again_in_s = delay.map_or(0, |delay| delay.as_secs()),
            "watch failed; {}",
            if delay.is_some() { "trying again" } else { "no tries left" }
        );
        delay.is_some()
    }

    /// The failed watches due another try, by session: still live, and either still holding
    /// their place on the stage or not watched and shared by someone still picked for auto-watch.
    pub(super) fn due_watch_retries(&mut self, now: Instant) -> Vec<(hub::SessionId, String)> {
        let people = &self.auto_watch;
        let mut due = Vec::new();
        let shown = self.active;
        // Off screen nothing plays, so those wait until you are back.
        for session in self.sessions.iter_mut().filter(|s| Some(s.id) == shown) {
            session.watch_retries.retain(|_, retry| {
                retry.due.is_some()
                    || now.saturating_duration_since(retry.failed) < WATCH_RETRY_RESET
            });
            // A try that went out has the client take its place over at once. One still held by
            // now was refused, as while the server asks to slow down, and the client said so.
            let refused: Vec<String> = session
                .streaming
                .held()
                .map(|watch| watch.stream.id.clone())
                .filter(|stream| {
                    let retry = session.watch_retries.get(stream);
                    retry.is_none_or(|retry| retry.due.is_none())
                })
                .collect();
            for stream in refused {
                session.streaming.forget(&stream);
            }
            let held: Vec<String> = session
                .streaming
                .held()
                .map(|watch| watch.stream.id.clone())
                .collect();
            let mut watched = session.streaming.watched();
            let mut opening = Vec::new();
            for (stream, retry) in &mut session.watch_retries {
                if retry.due.is_none_or(|at| at > now) {
                    continue;
                }
                retry.due = None;
                if !session.connected {
                    continue;
                }
                if held.contains(stream) {
                    due.push((session.id, stream.clone()));
                    continue;
                }
                let live: Vec<_> = session
                    .streaming
                    .catalog
                    .iter()
                    .filter(|live| {
                        &live.id == stream
                            && picked_for_auto_watch(
                                &session.state.channels,
                                live.publisher,
                                people,
                            )
                    })
                    .cloned()
                    .collect();
                opening.extend(auto_watchable(&session.streaming, &live, &mut watched));
            }
            for stream in opening {
                session.show_what_opens(&stream);
                due.push((session.id, stream));
            }
        }
        due
    }

    /// Says who left while you watched them, once it is clear that they aren't just restarting
    /// their app.
    pub(crate) fn tell_of_departures(&mut self, now: Instant) {
        let sessions = self.sessions.iter_mut();
        let gone: Vec<_> = sessions
            .flat_map(|session| {
                let gone = session.gone_for_good(now).into_iter();
                gone.map(|name| (session.id, name))
            })
            .collect();
        for (id, name) in gone {
            let detail = format!("{name} left your channel.");
            self.raise_for(id, Source::StreamEnded, detail);
        }
    }

    pub(super) fn lay_out_streams(&mut self, strip: streaming::Strip) {
        // Choosing where the others go means showing them.
        self.server_mut().streaming.others_hidden = false;
        self.server_mut().streaming.strip = strip;
        self.save_stream_view();
        // Chosen by hand, so the stream stays large when you join another.
        if self.server().streaming.focused.is_none() {
            self.server_mut().streaming.focus_any();
        }
        self.keep_arrangement();
    }

    /// A layout you pick is the one to keep: when leaving full screen, and while streams are
    /// still coming back.
    pub(super) fn keep_arrangement(&mut self) {
        self.server_mut().streaming.settle();
        if self.ui.fullscreen.is_some() {
            self.ui.fullscreen = Some(self.server().streaming.arrangement());
        }
    }

    pub(super) fn show_others(&mut self) {
        // Hidden together, or else one by one until none was left.
        let together = ui::others(self) > 0;
        let streaming = &mut self.server_mut().streaming;
        streaming.others_hidden = false;
        if !together {
            streaming.unhide_all();
        }
        self.keep_arrangement();
    }

    pub(super) fn show_stream(&mut self, id: Option<String>) {
        let streaming = &mut self.server_mut().streaming;
        match id {
            Some(id) => streaming.unhide(&id),
            None => streaming.unhide_all(),
        }
        // From a stream alone on the stage: there it is to be seen.
        streaming.others_hidden = false;
        self.keep_arrangement();
    }

    /// One stream takes the whole screen with the others tucked away; leaving puts
    /// everything back as it was.
    pub(super) fn stream_alone(&mut self, id: String) {
        if ui::fullscreen_allowed(self) && self.server().streaming.watching(&id).is_some() {
            let before = self.server().streaming.arrangement();
            self.ui.fullscreen.get_or_insert(before);
            let streaming = &mut self.server_mut().streaming;
            streaming.settle();
            streaming.focus(&id);
            streaming.others_hidden = true;
        }
    }

    /// Saves the streams' layout and details toggle as they are on screen now.
    pub(super) fn save_stream_view(&mut self) {
        let view = settings::StreamView {
            beside: self.server().streaming.strip == streaming::Strip::Beside,
            details: self.server().streaming.show_stats,
            hide_unjoined: self.stream_view.hide_unjoined,
        };
        if view == self.stream_view {
            return;
        }
        self.stream_view = view;
        self.save_preference(
            |saved| saved.stream_view = view,
            "That stream layout applies for now but was not saved",
        );
    }

    pub(super) fn set_stream_volume(&mut self, stream: String, percent: u16) {
        let percent = percent.min(streaming::MAX_VOLUME);
        let streaming = &mut self.server_mut().streaming;
        streaming.turn(&stream, percent, Instant::now());
        // Silent is kept as muted, with the volume it comes back at.
        let percent = match percent {
            0 => streaming.back_at(&stream),
            percent => percent,
        };
        // Kept for this streamer by identity, so their streams start there next time.
        if let Some(uid) = self.stream_streamer(&stream) {
            if percent == 100 {
                self.stream_volumes.remove(&uid);
            } else {
                self.stream_volumes.insert(uid, percent);
            }
            self.stream_volumes_changed = Some(Instant::now());
        }
        // Moving the volume unmutes.
        self.remember_stream_mute(&stream);
    }

    /// Keeps whether a streamer's stream is muted, by identity, so it starts that way the
    /// next time they share. Saved at once: a mute is one click, not a drag.
    pub(super) fn remember_stream_mute(&mut self, stream: &str) {
        let muted = self.server().streaming.volume(stream) == 0;
        let Some(uid) = self.stream_streamer(stream) else {
            return;
        };
        let changed = if muted {
            self.stream_muted.insert(uid)
        } else {
            self.stream_muted.remove(&uid)
        };
        if changed {
            let muted = self.stream_muted.clone();
            self.save_preference(
                |saved| saved.stream_muted = muted,
                "That stream mute applies for now but was not saved",
            );
        }
    }

    pub(super) fn save_stream_volumes(&mut self) {
        self.stream_volumes_changed = None;
        let volumes = self.stream_volumes.clone();
        self.save_preference(
            |saved| saved.stream_volumes = volumes,
            "That stream volume applies for now but was not saved",
        );
    }

    /// Who to remember a watched stream's volume or mute for: its streamer's identity, once
    /// every stream of theirs you hear is at that stream's volume. With two of their streams,
    /// muting one leaves their next stream as it was; muting both is kept.
    fn stream_streamer(&self, stream: &str) -> Option<String> {
        let streaming = &self.server().streaming;
        let publisher = streaming
            .watches()
            .find(|w| w.stream.id == stream)?
            .stream
            .publisher;
        let volume = streaming.volume(stream);
        if streaming
            .heard_from(publisher)
            .any(|(_, other)| other != volume)
        {
            return None;
        }
        self.find_member(publisher)
            .filter(|member| !member.uid.is_empty())
            .map(|member| member.uid.clone())
    }

    /// Settings > Streaming > Even out streams. A change puts every watched stream on it, on
    /// every server, the ones switched by their own button too; settings loaded again without
    /// a change leave those as they are.
    pub(super) fn set_even_out_streams(&mut self, on: bool) {
        let changed = self.even_out_streams != on || self.home.streaming.surfaces.even_out() != on;
        self.even_out_streams = on;
        self.home.streaming.surfaces.set_even_out(on);
        if changed {
            self.home.streaming.follow_even_out();
            for session in &mut self.sessions {
                session.streaming.follow_even_out();
            }
        }
    }

    /// Whether the member is sharing a stream, in any channel. The server flags streamers
    /// everywhere you can see; the catalog adds your own channel's streams as they are found.
    pub(crate) fn is_streaming(&self, member: &client::Member) -> bool {
        let streaming = &self.server().streaming;
        if member.is_self {
            return streaming.sharing.live();
        }
        streaming.streamers.contains(&member.id)
            || streaming
                .catalog
                .iter()
                .any(|stream| stream.publisher == member.id)
    }

    /// A playing stream's trouble, with the side it is most likely on.
    pub(crate) fn stream_problem(
        &self,
        watch: &streaming::Watching,
    ) -> Option<streaming::health::Problem> {
        // Your own picture comes straight from your capture: nothing travels.
        if watch.phase != streaming::Phase::Receiving || watch.own.is_some() {
            return None;
        }
        let (ours, _, _) = self.connection_status();
        let theirs = self
            .find_member(watch.stream.publisher)
            .map_or(usage::Health::Unknown, |member| {
                self.member_health(member, true).0
            });
        streaming::health::attribute(watch.stats.media, ours, theirs)
    }
}

/// How long the list of streams takes to fill up once you have arrived somewhere.
pub(super) const ALREADY_LIVE: std::time::Duration = std::time::Duration::from_secs(3);

/// Who else in your channel went live or stopped, from its list of streams: logged, and
/// returned as the sounds for it.
fn stream_changes(
    session: &mut ServerSession,
    catalog: &[streaming::StreamInfo],
) -> Vec<sounds::Sound> {
    const STARTED: &str = "started sharing";
    let first = !std::mem::replace(&mut session.catalog_seen, true);
    if first
        || session
            .catalog_quiet
            .is_some_and(|until| Instant::now() < until)
    {
        return Vec::new();
    }
    // Whoever leaves your channel takes their stream along, and is in another one by now.
    let member = |publisher: u16| {
        let mut channels = session.state.channels.iter();
        let mut here = session.state.current_members().iter();
        here.find(|member| member.id == publisher)
            .or_else(|| {
                channels.find_map(|channel| {
                    let mut members = channel.members.iter();
                    members.find(|member| member.id == publisher)
                })
            })
            .cloned()
    };
    let before = &session.streaming.catalog;
    let changes: Vec<_> = catalog
        .iter()
        .filter(|stream| !before.iter().any(|old| old.id == stream.id))
        .map(|stream| (stream.publisher, STARTED))
        .chain(
            before
                .iter()
                .filter(|old| !catalog.iter().any(|stream| stream.id == old.id))
                .map(|old| (old.publisher, "stopped sharing")),
        )
        .map(|(publisher, action)| (member(publisher), action))
        .filter(|(person, _)| !person.as_ref().is_some_and(|person| person.is_self))
        .collect();
    changes
        .into_iter()
        .map(|(person, action)| {
            let name = match person {
                Some(person) => Some(person.name),
                None if action == STARTED => Some("Someone".to_owned()),
                // They left the server, which has a line of its own.
                None => None,
            };
            if let Some(name) = name {
                session.log.add(server_log::Tone::Stream, name, action);
            }
            if action == STARTED {
                sounds::Sound::PersonStreamStarted
            } else {
                sounds::Sound::PersonStreamStopped
            }
        })
        .collect()
}

/// The streams among `streams` that can be joined without being asked: not watched yet, not
/// relayed by the server, and within the most watched at once, counted in `watched`.
fn auto_watchable(
    view: &streaming::View,
    streams: &[streaming::StreamInfo],
    watched: &mut usize,
) -> Vec<String> {
    if !streaming::AVAILABLE {
        return Vec::new();
    }
    streams
        .iter()
        .filter(|stream| !stream.server_relayed && view.watching(&stream.id).is_none())
        .filter(|_| {
            let room = *watched < streaming::MAX_WATCHES;
            *watched += usize::from(room);
            room
        })
        .map(|stream| stream.id.clone())
        .collect()
}

/// The streams in a channel's new list to join by yourself: those that just appeared, or all
/// of them in the first list of a channel, from the people picked for it.
fn auto_watch_streams(
    session: &ServerSession,
    catalog: &[streaming::StreamInfo],
    people: &BTreeSet<String>,
) -> Vec<String> {
    if people.is_empty() || !session.connected {
        return Vec::new();
    }
    let before = &session.streaming.catalog;
    let members = session.state.current_members();
    let new: Vec<_> = catalog
        .iter()
        .filter(|stream| !session.catalog_seen || !before.iter().any(|old| old.id == stream.id))
        .filter(|stream| {
            members.iter().any(|member| {
                member.id == stream.publisher && !member.is_self && people.contains(&member.uid)
            })
        })
        .cloned()
        .collect();
    let mut watched = session.streaming.watched();
    auto_watchable(&session.streaming, &new, &mut watched)
}

/// Whether whoever shares as `publisher` is someone in `people`, the ones picked for auto-watch.
fn picked_for_auto_watch(
    channels: &[client::Channel],
    publisher: u16,
    people: &BTreeSet<String>,
) -> bool {
    channels
        .iter()
        .flat_map(|channel| &channel.members)
        .any(|member| member.id == publisher && !member.is_self && people.contains(&member.uid))
}

/// When a watch that broke off by itself is tried again, or a failed one of someone you
/// auto-watch: soon at first, then less often. After the last try it waits for you, as any
/// failed watch does.
pub(super) const WATCH_RETRIES: [std::time::Duration; 3] = [
    std::time::Duration::from_secs(3),
    std::time::Duration::from_secs(10),
    std::time::Duration::from_secs(30),
];

/// How long a stream must go without failing for its tries to start over.
pub(super) const WATCH_RETRY_RESET: std::time::Duration = std::time::Duration::from_secs(300);

/// Notes that the watch of `stream` failed, and returns how long until it is tried again if
/// it still may be. A streamer who has to let you in `by_hand` is asked only once more.
pub(super) fn retry_watch(
    retries: &mut HashMap<String, WatchRetry>,
    stream: &str,
    by_hand: bool,
    now: Instant,
) -> Option<std::time::Duration> {
    let retry = retries.entry(stream.to_owned()).or_insert(WatchRetry {
        tries: 0,
        failed: now,
        due: None,
    });
    if now.saturating_duration_since(retry.failed) >= WATCH_RETRY_RESET {
        retry.tries = 0;
    }
    retry.failed = now;
    let most = if by_hand { 1 } else { WATCH_RETRIES.len() };
    let delay = WATCH_RETRIES[..most].get(retry.tries).copied();
    retry.tries += usize::from(delay.is_some());
    retry.due = delay.map(|delay| now + delay);
    delay
}

/// Lays a server's streams out as saved: where the others go and whether details show.
pub(super) fn apply_stream_view(streaming: &mut streaming::View, view: settings::StreamView) {
    streaming.strip = if view.beside {
        streaming::Strip::Beside
    } else {
        streaming::Strip::Below
    };
    streaming.show_stats = view.details;
}

/// A share going live or ending, then one sound for each viewer who arrived or left. One that
/// ends with the connection has no sound of its own.
fn viewer_sounds(
    shares: &[streaming::publishing::Status],
    event: &streaming::Event,
) -> Vec<sounds::Sound> {
    let streaming::Event::Publishing(after) = event else {
        return Vec::new();
    };
    let idle = streaming::publishing::Status::default();
    let before = shares
        .iter()
        .find(|share| share.key == after.key)
        .unwrap_or(&idle);
    if !before.live || !after.live {
        return match (before.live, after.live) {
            (false, true) => vec![sounds::Sound::StreamStarted],
            (true, false) if !after.lost => vec![sounds::Sound::StreamStopped],
            _ => Vec::new(),
        };
    }
    let has = |status: &streaming::publishing::Status, id: u16| {
        status.viewers.iter().any(|viewer| viewer.0 == id)
    };
    let joined = after.viewers.iter().filter(|v| !has(before, v.0));
    let left = before.viewers.iter().filter(|v| !has(after, v.0));
    joined
        .map(|_| sounds::Sound::ViewerJoined)
        .chain(left.map(|_| sounds::Sound::ViewerLeft))
        .chain(
            asked_to_watch(shares, event)
                .into_iter()
                .map(|_| sounds::Sound::WatchRequested),
        )
        .collect()
}

/// The names of people newly asking to watch one of your private shares.
fn asked_to_watch(
    shares: &[streaming::publishing::Status],
    event: &streaming::Event,
) -> Vec<String> {
    let streaming::Event::Publishing(after) = event else {
        return Vec::new();
    };
    let idle = streaming::publishing::Status::default();
    let before = shares
        .iter()
        .find(|share| share.key == after.key)
        .unwrap_or(&idle);
    after
        .requests
        .iter()
        .filter(|(id, _)| !before.requests.iter().any(|(old, _)| old == id))
        .map(|(_, name)| name.clone())
        .collect()
}
