//! What a server's connection reports, one event at a time.

use std::sync::atomic::Ordering;
use std::time::Instant;

use flexspeak_api::usage::Metric;

use super::notices::{Toast, activity_sound, channel_sound, log_activity};
use super::trace::trace_event;
use super::unsent::{Unsent, with_files};
use super::watching::ALREADY_LIVE;
use crate::alerts::Source;
use crate::connection_charts::ConnectionHistory;
use crate::pokes::Poke;
use crate::{
    App, Message, Outage, ServerPasswordPrompt, Task, chat, chat_share, client, hub, monster,
    notify, recap, role_icons, server_log, settings, sounds, streaming, transmission, ui, usage,
    window_place,
};

/// How long a connection waits for the channel it should go to to show up in the list.
const RESUME_CHANNEL_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// What an event of a server leads to once it is taken in.
#[derive(Default)]
pub(super) struct Due {
    pub(super) sounds: Vec<sounds::Heard>,
    /// Streams to watch again, or for the first time.
    pub(super) rewatch: Vec<String>,
    /// The chat line that came in.
    arrived: Option<chat::Entry>,
    /// Whose can was opened: their client number, whether it was you, and the card.
    unboxed: Option<(u16, bool, monster::Unboxed)>,
    /// Shown only while the window is in the background.
    pub(super) toast: Option<Toast>,
    /// Shown however lately another one was.
    urgent_toast: Option<Toast>,
    /// A server refused its password, and an invitation has brought another one since.
    password: Option<ServerPasswordPrompt>,
}

impl App {
    /// One server's event. Everything here belongs to that server, active or not; only the
    /// marked places also touch what the window is showing.
    pub(super) fn backend(&mut self, id: hub::SessionId, event: client::Event) -> Task {
        trace_event(id, &event);
        // Read before the event below takes the share away.
        if let client::Event::Streaming(streaming::Event::Publishing(status)) = &event
            && !status.active
        {
            self.share_going(id, status);
        }
        let Some(index) = self.sessions.iter().position(|session| session.id == id) else {
            return Task::none();
        };
        let loopback = self.loopback;
        let active = self.active == Some(id);
        let tabs = self.chat_options.layout == chat::Layout::Tabs;
        let on = self.on_server(id);
        let session = &mut self.sessions[index];
        let mut due = Due::default();
        // A first connection brings the server's saved conversations back once its first tree
        // has said who the server is: they are filed under its identity.
        let told = matches!(event, client::Event::State(_));
        let restore = told && session.history_due;
        match event {
            client::Event::Activity(activities) => {
                self.activities_heard(index, activities, &mut due)
            }
            client::Event::Status(status) => self.status_changed(index, status, &mut due),
            // Nothing to hear or show beyond the strip: the attempts come quietly until one
            // gets through, which "Reconnected" says.
            client::Event::Reconnecting { wait, cause } => {
                session.outage = (!session.connected).then(|| Outage {
                    cause,
                    next_try: Instant::now() + wait,
                });
                self.show_one_that_is_up();
            }
            client::Event::Connected(detail) => self.connection_made(index, detail, &mut due),
            client::Event::State(state) => self.state_changed(index, state, &mut due),
            client::Event::Talking(talking) => session.talking = talking,
            client::Event::MusicBots(bots) => session.music_bots = bots,
            client::Event::Whispers { from, last } => self.whispered(id, from, last),
            client::Event::PermissionDenied => {
                due.sounds
                    .push(sounds::Sound::InsufficientPermissions.into());
                self.denied(id);
            }
            client::Event::Chat(message) => self.chat_received(index, message, &mut due),
            client::Event::Poked {
                from,
                key,
                sender,
                message,
            } => {
                session.chat.wrote(&key, sender);
                session.chat.poke(key.clone(), &from, false, &message);
                (self.recap).note(Metric::PokesGot, 1, recap::Wall::now());
                // Its words as a chat line shows them, without the BBCode around them.
                let message = chat::plain(&message);
                due.sounds.push(sounds::Sound::Poke.into());
                // A poke always notifies, in front or not, and never waits for an earlier one.
                due.urgent_toast = Some(Toast {
                    title: format!("{from} poked you{on}"),
                    body: if message.is_empty() {
                        "Open Flexspeak to reply.".to_owned()
                    } else {
                        message.clone()
                    },
                    about: notify::About::Poke(id, key.clone()),
                });
                session.pokes.push(Poke { from, key, message });
                if !active {
                    session.unseen_pokes = session.unseen_pokes.saturating_add(1);
                }
            }
            client::Event::PokeSent { key, name, message } => {
                session.chat.poke(key, &name, true, &message);
                (self.recap).note(Metric::PokesSent, 1, recap::Wall::now());
            }
            client::Event::GroupsHidden => session.groups_hidden = true,
            // Asking for it set the last failure aside. A problem that shows by now is about
            // something else you asked for in the meantime.
            client::Event::Done(source) => session.answered(source, false),
            client::Event::Streaming(event) => self.streaming_event(index, event, &mut due),
            client::Event::Transmitting(value) => session.transmitting = value,
            client::Event::Meter {
                level,
                sent,
                received,
                audio_buffer_bytes,
            } => {
                session.sent = sent;
                session.received = received;
                if active {
                    self.level = level;
                    self.audio_buffer_bytes = audio_buffer_bytes;
                }
            }
            client::Event::ChatRefused(number, detail) => {
                // A file's refused line lists the file again, so its link isn't lost.
                if let Some(file) = session.chat.refused(number, tabs) {
                    session
                        .files
                        .refused(file, "The server didn't take its line.".into());
                }
                self.raise_for(id, Source::Chat, detail)
            }
            client::Event::Welcome { server, lines } => {
                session.chat.welcome(&server, &lines);
            }
            client::Event::Warning { source, detail } => {
                let mut told = false;
                session.answered(source, true);
                match source {
                    // A refused change must not keep showing as ticked.
                    Source::Groups => {
                        if let Some(draft) = &mut session.group_edit {
                            draft.wanted.clear();
                            draft.channel_group = None;
                            draft.problem = Some(detail.clone());
                            told = active;
                        }
                    }
                    // Not let in, you may still be brought there by somebody else.
                    Source::Join => session.expected_channel = None,
                    _ => {}
                }
                // Refused, you are to others what you were before.
                if source == Source::Away {
                    session.away = session.own_away();
                }
                self.raise_for(id, source, detail);
                // The dialog says it already.
                if told {
                    self.alerts.hide_in(id.0, source);
                }
            }
            client::Event::Icon(icon, bytes) => {
                let uid = &session.state.server_uid;
                let folder = self.settings_path.as_deref();
                let folder = folder.map(|settings| role_icons::folder(settings, uid));
                if let Some(bytes) = bytes {
                    return Task::Perform(Box::new(move || {
                        let picture = role_icons::keep(folder.as_deref(), icon, &bytes);
                        let here = picture.map(|picture| (icon, picture));
                        Message::RoleIcons(id, here.into_iter().collect(), Vec::new())
                    }));
                }
            }
            client::Event::Devices(devices) => {
                session.devices = devices.clone();
                // While the connection is coming back nobody hears you yet: it is said then.
                if session.connected && session.mic_notice_due && !session.lacks_devices() {
                    self.microphone_came_on(id);
                }
                return self.follow_trouble(devices.trouble);
            }
            client::Event::Limited => session.limited = true,
            client::Event::Recovered(source) => {
                if source == Source::Flood {
                    session.limited = false;
                }
                match source.server_scoped() {
                    true => self.alerts.recover_in(id.0, source),
                    false => self.alerts.recover(source),
                }
            }
            client::Event::Controls { confirmed, pending } => {
                session.server_controls = confirmed;
                session.controls_pending = pending;
            }
            client::Event::Refused(refusal) => session.refusal = Some(refusal),
            client::Event::ChannelPasswordRequired(channel) => {
                session.expected_channel = None;
                if session.can_request_join(loopback, channel) {
                    session.password_channel = Some(channel);
                    session.channel_password.clear();
                    let tried = (session.channel_secret.as_ref())
                        .is_some_and(|(id, password)| *id == channel && !password.is_empty());
                    let error = if tried {
                        "That password is wrong."
                    } else {
                        "This channel needs a password."
                    };
                    session.password_error = Some(error.into());
                    if active {
                        return Task::Focus(ui::Field::ChannelPassword);
                    }
                }
            }
            client::Event::Usage {
                network,
                connection,
            } => {
                session.network_usage = network;
                session.connection_usage = connection;
                session
                    .connection_health
                    .update(connection.health(), Instant::now());
                if session.connected && !loopback {
                    session.connection_history.push(Instant::now(), connection);
                    let silent = connection
                        .server_silent_seconds
                        .is_some_and(|seconds| seconds >= 3);
                    self.pace
                        .report(id.0, connection.ping_ms, silent, Instant::now());
                }
            }
            client::Event::MemberStats { id: client, stats } => {
                if session.connected {
                    session.member_stats.insert(client, (Instant::now(), stats));
                }
            }
            client::Event::ChannelDescription {
                channel,
                description,
            } => {
                use client::Description::{Failed, Text};
                let read = |known: &(u64, client::Description)| {
                    known.0 == channel && matches!(known.1, Text(_))
                };
                match description {
                    Text(text) => {
                        let text = client::Typed(ui::channel_info::readable(&text));
                        session.description = Some((channel, Text(text)));
                    }
                    // What is there to read stays when asking for it again came to nothing.
                    Failed if session.description.as_ref().is_some_and(read) => {}
                    other => session.description = Some((channel, other)),
                }
            }
            client::Event::NameRefused {
                wanted,
                still,
                taken,
            } => {
                let (shown, logged) = if taken {
                    (
                        format!("Someone there is already called {wanted}. You're still {still}."),
                        "somebody there has that name",
                    )
                } else {
                    (
                        format!("The server didn't take the name {wanted}. You're still {still}."),
                        "the server didn't take the name",
                    )
                };
                // Choosing it again asks for it again.
                if session.nickname == wanted {
                    session.nickname = still;
                }
                let server = Some(session.title().to_owned());
                self.alerts
                    .raise_typed_in(id.0, server, Source::Nickname, &shown, logged);
            }
            client::Event::ClientUsage { id: client, result } => {
                self.client_usage_read(index, client, result)
            }
            client::Event::Stopped(error) => {
                if self.connection_ended(index, error, &mut due) {
                    return Task::Exit;
                }
                if self.idle() && !self.after_test.is_empty() {
                    return self.connect_after_test();
                }
                if let Some(prompt) = due.password {
                    return self.connect_again(prompt);
                }
            }
        }
        for stream in due.rewatch {
            self.send_to(id, client::Command::WatchStream(stream));
        }
        for sound in due.sounds {
            self.play_sound_from(id, sound);
        }
        if due.toast.is_some() {
            self.background_attention(Some(id), due.toast);
        }
        if let Some(toast) = due.urgent_toast {
            if !self.in_front() {
                window_place::flash(true);
            }
            self.show_toast(toast);
        }
        if told {
            self.note_own_name(id);
            self.place_lists(id);
        }
        let role_icons = told.then(|| self.role_icons_due(id)).flatten();
        if restore
            && !self.loopback
            && let Some(session) = self.session_mut(id)
            && session.connected
            && !session.state.server_uid.is_empty()
        {
            session.history_due = false;
            self.chat_restore(id);
        }
        if let Some(entry) = due.arrived {
            self.chat_arrived(id, entry);
        }
        if let Some((client, own, card)) = due.unboxed.filter(|_| self.monster_on()) {
            // A card opened is a can drunk: their level beside their name is out of date.
            if !own {
                self.levels.stale(Instant::now());
            }
            return self.card_heard(id, client, own, card);
        }
        role_icons.unwrap_or_else(Task::none)
    }

    /// You are on the server, for the first time or again: it goes on as you left it there.
    fn connection_made(&mut self, index: usize, detail: String, due: &mut Due) {
        let loopback = self.loopback;
        let session = &mut self.sessions[index];
        let id = session.id;
        session.outage = None;
        let back = std::mem::take(&mut session.reconnecting);
        session.invited_password = None;
        let notice_due = session.mic_notice_due;
        session.role_icons.reconnected();
        session.recognition.arrived(back, Instant::now());
        if !loopback {
            let (sound, words) = if back {
                (sounds::Sound::Reconnected, "Reconnected")
            } else {
                (sounds::Sound::Connected, "Connected")
            };
            session.log.add(server_log::Tone::Arrived, "", words);
            due.sounds.push(sound.into());
        }
        session.connected = true;
        session.detail = detail;
        session.history_due = session.chat.needs_restoring();
        session.resume_until = Some(Instant::now() + RESUME_CHANNEL_WAIT);
        // The tree folds as you left it on this server.
        if let Some(folded) = self
            .saved
            .as_ref()
            .and_then(|saved| saved.collapsed_channels.get(session.address.trim()))
        {
            session.collapsed_channels = folded.iter().copied().collect();
        }
        if let Some(open) = self
            .saved
            .as_ref()
            .and_then(|saved| saved.open_sections.get(session.address.trim()))
        {
            session.open_sections = open.iter().copied().collect();
        }
        if let Some(closed) = self
            .saved
            .as_ref()
            .and_then(|saved| saved.closed_sections.get(session.address.trim()))
        {
            session.closed_sections = closed.iter().copied().collect();
        }
        let take_over = std::mem::take(&mut session.activate_on_connect);
        // A new session starts muted; restore the microphone as it was, before a
        // restart or when you last left this server. A connection that came back by
        // itself still has it as you set it.
        let left = self
            .saved
            .as_ref()
            .filter(|_| !back && self.mic_start == settings::MicStart::AsLeft)
            .and_then(|saved| saved.mic_left.get(session.address.trim()))
            .map(|left| (left.muted, left.deafened));
        let mic = session.mic.take();
        let restored = mic.map(|mic| (mic.muted, mic.deafened)).or(left);
        self.alerts.recover_in(id.0, Source::Connection);
        let address = session.address.trim().to_owned();
        self.alerts.recover_at(&address);
        self.losses_told.remove(&address);
        if let Some((muted, deafened)) = restored
            && !loopback
        {
            if !muted {
                self.set_muted(id, false);
            }
            if deafened {
                self.set_deafened(id, true);
            }
        }
        if mic.is_some() && !loopback {
            self.note_microphone(id);
        }
        let mode = self.transmission.mode;
        if let Some(session) = self.session_mut(id) {
            session.status = if loopback {
                "Microphone test · only you hear this"
            } else if session.muted || session.deafened {
                "Connected · microphone starts muted"
            } else if mode == transmission::Mode::PushToTalk {
                "Connected · hold push-to-talk to talk"
            } else {
                "Connected · microphone starts on"
            }
            .into();
        }
        // What you were writing when it ended, unless something is there already.
        self.bring_back_unsent(id, &address);
        // Full screen isn't taken away for it, nor the message you are writing: the server waits
        // on the rail.
        let writing = self.ui.chat_input.focused && !self.server().chat.box_empty();
        if take_over && self.ui.fullscreen.is_none() && !writing {
            self.activate(Some(id));
        }
        self.show_one_that_is_up();
        // One that came back says nothing new, unless your microphone was missing then.
        if !back || notice_due {
            self.microphone_came_on(id);
        }
    }

    /// The connection is on its way, or was lost: what is known of the server goes with it.
    fn status_changed(&mut self, index: usize, status: String, due: &mut Due) {
        let session = &mut self.sessions[index];
        let id = session.id;
        let active = self.active == Some(id);
        if status == client::CONNECTION_LOST
            && !session.reconnecting
            && session.recognition.changing()
        {
            // Nothing was lost: you go back in as somebody else.
            session.reconnecting = true;
            session
                .log
                .add(server_log::Tone::Left, "", "Changing identity");
        } else if status == client::CONNECTION_LOST && !session.reconnecting {
            session.reconnecting = true;
            session
                .log
                .add(server_log::Tone::Left, "", "Connection lost");
            due.sounds.push(sounds::Sound::ConnectionLost.into());
            // Several servers going at once are one lost connection.
            let now = Instant::now();
            let first = self
                .dropped_at
                .replace(now)
                .is_none_or(|at| now.duration_since(at) > std::time::Duration::from_secs(60));
            if first {
                self.recap.note(Metric::Drops, 1, recap::Wall::now());
            }
        }
        let before = self.ui.fullscreen.take_if(|_| active);
        session.lose_streams(before);
        session.ended_shares = None;
        session.catalog_seen = false;
        // Back, the channel is read again for what was said meanwhile, which goes after
        // what you saw before the drop.
        session.share.set(false, 0, Instant::now());
        session.chat.rejoin();
        session.streaming.reset();
        session.clear_client_details();
        session.client_usage.clear();
        session.member_stats.clear();
        session.client_health.clear();
        session.connection_health = usage::SteadyHealth::default();
        session.limited = false;
        session.talking.clear();
        session.music_bots.clear();
        session.connection_history = ConnectionHistory::new();
        session.password_channel = None;
        session.channel_password.clear();
        session.drop_people();
        session.groups_hidden = false;
        if active {
            self.ui.close_people();
        }
        session.status = status;
        session.connected = false;
        session.network_usage.stop();
        session.connection_usage = usage::ConnectionUsage::default();
    }

    /// The connection is over, by your wish or not. Says whether a quit waited for just that.
    fn connection_ended(
        &mut self,
        index: usize,
        error: Option<(Source, String)>,
        due: &mut Due,
    ) -> bool {
        let loopback = self.loopback;
        let session = &mut self.sessions[index];
        let id = session.id;
        let active = self.active == Some(id);
        // Name the server before it goes, so its alert isn't taken for the active one's.
        // Filed under its address, so connecting there again clears it.
        // A session that was reconnecting had been connected: that is a drop too.
        let (address, name, was_connected, refusal, tried) = (
            session.address.trim().to_owned(),
            session.title().to_owned(),
            session.connected || session.reconnecting,
            session.refusal.take(),
            !session.password.is_empty(),
        );
        let brought = session.identity.is_some();
        // By your wish, you were asked about what is on its way, and the rest was yours to drop.
        let cut = if session.stopping || loopback {
            0
        } else {
            if let Some(unsent) = Unsent::of(session) {
                self.unsent.insert(address.clone(), unsent);
            }
            session.files.under_way()
        };
        self.alerts.close_server(id.0);
        self.pace.hung_up(id.0);
        let audio_failed = matches!(error, Some((Source::Audio, _)));
        let test_cut_short = loopback && !session.stopping;
        let saved = self
            .servers
            .iter()
            .position(|server| server.address.trim() == address);
        let source = if was_connected {
            Source::Dropped
        } else {
            Source::Connection
        };
        // What the window says of it now, for when nobody is looking at the window.
        let mut said = None;
        match error {
            // A refused password asks for the right one instead of reporting a failure.
            Some((Source::Connection, _))
                if !loopback && refusal == Some(client::Refusal::Password) && saved.is_some() =>
            {
                let saved = saved.unwrap_or_default();
                let session = &mut self.sessions[index];
                let on_screen = active || session.activate_on_connect;
                let reshare = session.reshare.take();
                let invited = (session.invited_password.take())
                    .filter(|password| *password != session.password)
                    .filter(|_| !session.stopping && !self.closing);
                let mut prompt = ServerPasswordPrompt {
                    index: saved,
                    title: name.clone(),
                    password: String::new(),
                    remember: !self.servers[saved].password.is_empty(),
                    error: tried.then(|| "That password is wrong.".into()),
                    back: self.way_back(&self.sessions[index]),
                    reshare,
                    on_screen,
                };
                if let Some(password) = invited {
                    prompt.password = password;
                    due.password = Some(prompt);
                } else {
                    self.ask_password(prompt);
                    said = Some("It asks for a password.".to_owned());
                }
            }
            Some((Source::Connection, detail)) if !loopback => {
                let server = Some(name.clone());
                said = Some(match refusal {
                    Some(refusal) => {
                        let shown = match refusal {
                            client::Refusal::IdentityInUse if brought => {
                                client::IDENTITY_ELSEWHERE.to_owned()
                            }
                            _ => refusal.sentence(),
                        };
                        let shown = with_files(shown, cut);
                        self.alerts.raise_refused_at(
                            &address,
                            server,
                            source,
                            &shown,
                            &detail,
                            !refusal.deliberate(),
                        );
                        shown
                    }
                    None => {
                        let detail = with_files(detail, cut);
                        self.alerts.raise_at(&address, server, source, &detail);
                        detail
                    }
                });
            }
            Some((Source::Audio, detail)) => self.alerts.raise_caused(
                Source::Audio,
                "Flexspeak's audio couldn't be started. Try again, or restart Flexspeak.",
                Some(&detail),
            ),
            Some((source, detail)) => self.alerts.raise(source, detail),
            None => {}
        }
        if active {
            let next = self.next_active(id);
            let settling = self.settling;
            self.activate(next);
            // You didn't choose that one either, so it goes on if it isn't up.
            self.settling = settling && !self.server().connected;
        }
        let left = self.sessions[index].stopping;
        if let Some(body) = said.filter(|_| !left && !self.in_front()) {
            due.urgent_toast = Some(Toast {
                title: source.about(&name),
                body,
                about: notify::About::Server(address.clone()),
            });
            self.losses_told.insert(address);
        }
        self.ui.rail_kept |= !left && !active && self.sessions.len() == 2;
        self.whisper_server_gone(id);
        self.sessions.remove(index);
        self.disconnect_prompt.take_if(|asked| *asked == id);
        self.settle_close_prompt();
        // Nothing is left to read there. Its notifications still go when you're back.
        for missed in &mut self.missed {
            if missed.session == id {
                missed.count = 0;
            }
        }
        if self.sessions.is_empty() {
            self.devices_closed(audio_failed || test_cut_short);
            self.ptt.store(false, Ordering::Release);
            self.level = 0.0;
            self.audio_buffer_bytes = 0;
            self.loopback = false;
            self.resume = None;
            self.settling = false;
            self.ui.rail_kept = false;
            self.home.status = "Disconnected".into();
            return self.closing;
        }
        false
    }

    /// The server as it is now: its channels, who is in them, and where you are.
    fn state_changed(&mut self, index: usize, state: client::Snapshot, due: &mut Due) {
        let loopback = self.loopback;
        let session = &mut self.sessions[index];
        let id = session.id;
        let active = self.active == Some(id);
        let channel_changed = session.state.current.as_ref().map(|channel| channel.id)
            != state.current.as_ref().map(|channel| channel.id);
        due.sounds
            .extend(channel_sound(session, &state).map(sounds::Heard::from));
        if session.state.silenced != state.silenced {
            tracing::info!(target: "flexspeak::connection", session = id.0, silenced = state.silenced, "channel's talk power");
        }
        // Sharing ends as you leave a channel, and so does waiting to share there. A
        // connection that has just come back doesn't say yet which one you are in.
        if let Some(channel) = &state.current
            && session
                .reshare
                .take_if(|reshare| {
                    let there = channel.id == reshare.channel;
                    let left = reshare.reached && !there;
                    reshare.reached |= there;
                    left
                })
                .is_some()
        {
            self.alerts.begin_in(id.0, Source::StreamResume);
        }
        if channel_changed {
            session.departures.clear();
            session.catalog_seen = false;
            session.catalog_quiet = Some(Instant::now() + ALREADY_LIVE);
            session.client_usage.clear();
            session.client_health.clear();
            if let Some(channel) = &state.current {
                session.share.entered(channel.id, Instant::now());
            }
        } else {
            session.note_departures(&state, Instant::now());
            let sampled = |id: &u16| {
                state
                    .current_members()
                    .iter()
                    .any(|member| member.id == *id && !member.is_self)
            };
            session.client_usage.retain(|id, _| sampled(id));
            session.client_health.retain(|id, _| sampled(id));
        }
        if session.expanded_client.is_some_and(|id| {
            channel_changed || !state.current_members().iter().any(|member| member.id == id)
        }) {
            session.clear_client_details();
        }
        session.state = state;
        session.drop_absent();
        session.settle_groups();
        if active {
            self.ui.close_absent(&session.state);
        }
        if let Some(channel) = &session.state.current {
            session.chat.enter(channel.id, channel.title());
        }
        // Someone the tree shows as a person is written to there, and not at all once
        // they leave it, whoever has their client number by then.
        let people = session
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .filter(|member| !member.is_self && !member.system)
            .map(|member| {
                (
                    client::chat_key(&member.uid, member.id),
                    member.name.as_str(),
                )
            });
        session.chat.present(people);
        // Lines that name you stand out, under the name you have now.
        if let Some(me) = session
            .state
            .current_members()
            .iter()
            .find(|member| member.is_self)
        {
            let name = me.name.clone();
            session.chat.set_me(&name);
        }
        let mut join = None;
        // The server says where you are before the whole channel list has arrived, so
        // the channel to go to is waited for, and given up on once it's clearly gone.
        let wanted = session.resume.as_ref().map(|resume| resume.channel);
        let due = session.connected
            // Asking for the channel you were put in is refused with an error.
            && session.state.current.is_some()
            && wanted.is_some_and(|channel| {
                channel.is_none_or(|channel| {
                    session.state.channels.iter().any(|listed| listed.id == channel)
                }) || session
                    .resume_until
                    .is_some_and(|until| Instant::now() >= until)
            });
        if due
            && let Some(resume) = session.resume.take()
            && let Some(channel) = resume.channel
        {
            // Kept whether the server placed you there or the join below takes you, so
            // the next update's restart can return to a protected channel too.
            if !resume.channel_password.is_empty() {
                session.channel_secret = Some((channel, resume.channel_password.clone()));
            }
            if session.state.current.as_ref().map(|channel| channel.id) != Some(channel)
                && session.can_request_join(loopback, channel)
            {
                join = Some((channel, resume.channel_password));
            }
        }
        if session
            .password_channel
            .is_some_and(|channel| !session.can_request_join(loopback, channel))
        {
            session.password_channel = None;
            session.channel_password.clear();
        }
        if let Some((channel, password)) = join {
            // Going to your default channel, or back after an update, isn't something
            // to announce.
            if let Some(session) = self.session_mut(id) {
                session.quiet_channel_change = true;
            }
            self.alerts.begin_in(id.0, Source::Join);
            self.send_to(id, client::Command::Join(channel, password));
        }
    }

    /// What people did on the server, and what was done to you.
    fn activities_heard(&mut self, index: usize, activities: Vec<client::Activity>, due: &mut Due) {
        let session = &mut self.sessions[index];
        for activity in &activities {
            let standing = self.contacts.standing(&activity.uid);
            due.sounds
                .extend(activity_sound(activity).map(|sound| sound.by(standing)));
            log_activity(&mut session.log, activity);
            session.kicked |= activity.is_self
                && matches!(activity.kind, client::ActivityKind::KickedFromChannel);
            if !activity.is_self {
                continue;
            }
            // A channel you asked for and never got to isn't why you go there now.
            if activity.kind == client::ActivityKind::Moved {
                session.expected_channel = None;
            }
            session.noted_channel_change(activity.kind, Instant::now());
            match activity.kind {
                // Arriving on a server can take you through its lobby.
                client::ActivityKind::Switched
                    if (session.resume_until).is_none_or(|until| Instant::now() > until) =>
                {
                    self.recap.note(Metric::Hops, 1, recap::Wall::now());
                }
                client::ActivityKind::KickedFromChannel => {
                    (self.recap).note(Metric::Kicked, 1, recap::Wall::now());
                }
                _ => {}
            }
        }
    }

    /// A chat line, somebody else's or your own as the server sends it back.
    fn chat_received(&mut self, index: usize, message: chat::Incoming, due: &mut Due) {
        let session = &mut self.sessions[index];
        if Self::counts_as_message(&message) {
            self.recap.note(Metric::Messages, 1, recap::Wall::now());
        }
        let channel = session
            .state
            .current
            .as_ref()
            .map_or_else(String::new, |channel| channel.title().to_owned());
        if let Some(card) = monster::Unboxed::parse(&message.text) {
            due.unboxed = Some((message.sender, message.own, card));
        }
        // A channel line goes to the shared history as the server sent it, so every
        // app there sends the same words. Your own goes once the server sends it back.
        // Not while the tree is behind where the connection says you are: the line would
        // be kept for the channel you left.
        let shared = (message.scope == chat::Scope::Channel
            && message.channel == session.chat.here
            && session.share.is_on())
        .then(|| {
            (
                message.uid.clone(),
                message.from.clone(),
                message.text.clone(),
            )
        });
        due.arrived = session.chat.receive(message, &channel).cloned();
        if let Some((uid, from, text)) = shared {
            let key = chat_share::key();
            let here = session.chat.here;
            // A late copy of a line already shown has no line of its own to mark.
            if session
                .share
                .heard(key, here, &uid, &from, &text, Instant::now())
                && let Some(entry) = &due.arrived
            {
                session.chat.sending(entry.id, key);
            }
        }
    }

    /// How somebody's connection does, or why the server doesn't say.
    fn client_usage_read(
        &mut self,
        index: usize,
        client: u16,
        result: Result<usage::ServerUsage, &'static str>,
    ) {
        let session = &mut self.sessions[index];
        if session.connected
            && session
                .state
                .current_members()
                .iter()
                .any(|member| member.id == client && !member.is_self)
        {
            if session.expanded_client == Some(client)
                && let Ok(sample) = result
            {
                let now = Instant::now();
                session.client_history.push(now, sample.sample(now));
            }
            match &result {
                Ok(sample) => {
                    let now = Instant::now();
                    session
                        .client_health
                        .entry(client)
                        .or_default()
                        .update(sample.sample(now).health(), now);
                }
                Err(_) => {
                    session.client_health.remove(&client);
                }
            }
            session.client_usage.insert(client, result);
        }
    }

    /// Reads who is who on a server Flexspeak knows, lists them by rank, and gets the pictures of
    /// the roles that aren't here yet: from the disk, else from the server.
    pub(crate) fn role_icons_due(&mut self, id: hub::SessionId) -> Option<Task> {
        let folder = self.settings_path.clone();
        let session = self.session_mut(id)?;
        let as_lyl = session.as_lyl();
        let due = session.role_icons.read(&mut session.state, as_lyl);
        if due.is_empty() {
            return None;
        }
        let folder = role_icons::folder(&folder?, &session.state.server_uid);
        Some(Task::Perform(Box::new(move || {
            let (here, missing) = role_icons::load(&folder, due);
            Message::RoleIcons(id, here, missing)
        })))
    }

    pub(super) fn role_icons_read(
        &mut self,
        id: hub::SessionId,
        here: Vec<(u32, rune::Pixels)>,
        missing: Vec<u32>,
    ) {
        if let Some(session) = self.session_mut(id) {
            for (icon, picture) in here {
                session.role_icons.arrived(icon, picture);
            }
            if !missing.is_empty() {
                self.send_to(id, client::Command::Icons(missing));
            }
        }
    }
}
