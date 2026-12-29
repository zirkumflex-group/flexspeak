//! Getting onto a server: from the list, at launch, back after a drop, and past its password.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use tokio::sync::mpsc;

use super::microphone::MicBack;
use super::watching::apply_stream_view;
use crate::alerts::Source;
use crate::{
    App, Message, Reshare, ServerSession, Task, audio_processing, client, extras, hub, resume,
    secret, shortcuts, transmission,
};

/// Starts a connection, or the microphone test: [`client::start`].
pub(super) type StartClient =
    fn(
        client::Config,
        bool,
    ) -> anyhow::Result<(mpsc::Sender<client::Command>, mpsc::Receiver<client::Event>)>;

impl App {
    pub(super) fn connect(&mut self, index: usize) -> Task {
        self.connect_with(index, None)
    }

    /// Connects to the saved server at `index`, with this password in place of the one known.
    pub(super) fn connect_with(&mut self, index: usize, password: Option<String>) -> Task {
        if self.onboarding.is_some() {
            return Task::none();
        }
        let Some(server) = self.servers.get(index) else {
            return Task::none();
        };
        let address = server.address.trim().to_owned();
        if self.loopback {
            // The microphone test has the devices to itself, so it ends first.
            self.ui.servers_menu = None;
            let next = AfterTest {
                address,
                arrive_in: self.arrive_in.take(),
                password,
            };
            // Asked for again, a server goes where you asked last.
            match (self.after_test.iter_mut()).find(|known| known.address == next.address) {
                Some(known) => *known = next,
                None => self.after_test.push(next),
            }
            let running = self.sessions.iter().find(|session| !session.stopping);
            if let Some(id) = running.map(|session| session.id)
                && !self.stop_session(id)
            {
                self.after_test.clear();
                self.alerts.raise(
                    Source::Worker,
                    "The microphone test couldn't be stopped, so you weren't connected. Try again.",
                );
            }
            return Task::none();
        }
        if self.session_at(&address).is_some() {
            return Task::none();
        }
        let default_channel = server.default_channel.as_ref().map(|channel| channel.id);
        // An update's restart asks for where you were; otherwise the default channel.
        let arrive_in = self
            .arrive_in
            .take()
            .or_else(|| default_channel.map(|channel| (channel, String::new())));
        self.ui.servers_menu = None;
        // How many came over isn't news any more.
        self.teamspeak.note = None;
        self.password = password
            .or_else(|| self.server_passwords.get(&address).cloned())
            .unwrap_or_default();
        self.address = address.clone();
        // An edited nickname is kept; one that can't be falls back to the saved one.
        self.commit_nickname();
        if self.nickname_error.take().is_some()
            && let Some(saved) = &self.saved
        {
            self.nickname = saved.nickname.clone();
        }
        self.alerts.begin(Source::Connection);
        self.alerts.recover_at(&self.address.clone());
        self.arrive_in = arrive_in.clone();
        let task = self.start(false);
        self.arrive_in = None;
        // The server places you there on arrival. Should it put you in its own default
        // channel instead, the channel is joined once you're in. A return from an
        // update's restart sets this again after, with its password and microphone.
        if let Some((channel, _)) = arrive_in
            && let Some(id) = self.session_at(&address).map(|session| session.id)
            && let Some(session) = self.session_mut(id)
        {
            session.join_on_connect(channel);
        }
        task
    }

    /// The microphone test is over: connects to every server you asked for during it.
    pub(super) fn connect_after_test(&mut self) -> Task {
        let mut tasks = Vec::new();
        for next in std::mem::take(&mut self.after_test) {
            let Some(index) = self.saved_index(&next.address) else {
                continue;
            };
            self.arrive_in = next.arrive_in;
            tasks.push(self.connect_with(index, next.password));
            self.arrive_in = None;
        }
        Task::batch(tasks)
    }

    /// An invitation to a server that is saved already: shows it if you are on it, else connects,
    /// into the channel it names and with its password. One that is still on its way there goes to
    /// that channel, and has the password for its next attempt. What is saved for the server stays.
    pub(super) fn follow_invitation(
        &mut self,
        index: usize,
        channel: Option<u64>,
        password: String,
        remember: bool,
    ) -> Task {
        let address = self.servers[index].address.trim().to_owned();
        let password = Some(password).filter(|password| !password.is_empty());
        if let Some(password) = &password {
            if remember {
                self.remember_password(&address, Some(password));
            }
            // One that is known may be right where the invitation's is out of date.
            if remember || !self.server_passwords.contains_key(&address) {
                self.server_passwords
                    .insert(address.clone(), password.clone());
            }
        }
        if let Some(id) = self.session_at(&address).map(|session| session.id) {
            let shown = self.update(Message::SwitchServer(id));
            let Some(session) = self.session_mut(id) else {
                return shown;
            };
            if !session.connected && password.is_some() {
                session.invited_password = password;
            }
            let Some(channel) = channel else {
                return shown;
            };
            let there = session.state.current.as_ref().map(|current| current.id);
            let listed = (session.state.channels.iter()).any(|listed| listed.id == channel);
            // Just connected, the server hasn't told of its channels yet.
            if !session.connected || (there.is_none() && !listed) {
                session.go_to_on_connect(channel);
            } else if there != Some(channel) {
                return Task::batch([shown, self.join_channel(channel)]);
            }
            return shown;
        }
        self.arrive_in = channel.map(|channel| (channel, String::new()));
        let task = self.connect_with(index, password);
        self.arrive_in = None;
        task
    }

    /// Connects to the servers set to connect at launch; the first one is shown.
    pub(super) fn auto_connect(&mut self) -> Task {
        let mut tasks = Vec::new();
        let mut shown = None;
        for index in self.auto_connect_servers() {
            let address = self.servers[index].address.trim().to_owned();
            self.unattended = true;
            tasks.push(self.update(Message::Connect(index)));
            self.unattended = false;
            if let Some(id) = self.session_at(&address).map(|session| session.id)
                && let Some(session) = self.session_mut(id)
            {
                session.activate_on_connect = false;
                shown.get_or_insert(id);
            }
        }
        if shown.is_some() {
            self.activate(shown);
            self.settling = true;
        }
        Task::batch(tasks)
    }

    pub(super) fn auto_connect_servers(&self) -> Vec<usize> {
        (0..self.servers.len())
            .filter(|index| self.servers[*index].auto_connect)
            .collect()
    }

    pub(super) fn start(&mut self, loopback: bool) -> Task {
        // A microphone test is exclusive with server connections, in both directions.
        if (loopback && !self.idle())
            || (!loopback && self.loopback && !self.idle())
            || self.permissions.pending.is_some()
            || (!loopback && self.onboarding.is_some())
        {
            return Task::none();
        }
        let push_to_talk = self.transmission.mode == transmission::Mode::PushToTalk;
        // Setup registers no shortcuts before it ends, and the test needs the key to talk.
        if self.onboarding.is_some() && push_to_talk && !self.give_back_shortcuts() {
            return Task::none();
        }
        // On a server you still hear everyone, and a card says that nobody hears you. The
        // microphone test would only be silent.
        if loopback
            && push_to_talk
            && (!shortcuts::supported()
                || !self
                    .shortcuts
                    .as_ref()
                    .is_some_and(shortcuts::Shortcuts::has_ptt))
        {
            self.alerts.begin(Source::Shortcuts);
            self.alerts.raise(
                Source::Shortcuts,
                if shortcuts::supported() {
                    "The microphone test needs a push-to-talk key that works. Set one, or choose another way to talk."
                } else {
                    "Push-to-talk needs a global shortcut, which native Wayland doesn't allow. Choose another way to talk."
                },
            );
            return Task::none();
        }
        if self.transmission.mode == transmission::Mode::VoiceActivation
            && !audio_processing::AVAILABLE
        {
            self.alerts.raise(
                Source::Connection,
                "Voice Activation needs Mac or Windows. Choose Push to Talk or Always On.",
            );
            return Task::none();
        }
        let address = self.address.trim().to_owned();
        let saved = self
            .servers
            .iter()
            .find(|server| server.address.trim() == address);
        let nickname = saved
            .map_or(self.usual_nickname(), |server| self.nickname_on(server))
            .to_owned();
        if !loopback && (address.is_empty() || nickname.is_empty()) {
            self.raise_active(Source::Connection, "Enter a server address and nickname.");
            return Task::none();
        }
        let name = saved.map(|server| server.name.clone()).unwrap_or_default();
        let known_as = saved.map(|server| server.own_name.clone());
        // Never another in its place: to the server you would be someone else.
        let chosen = saved.filter(|server| !loopback && !server.identity.is_empty());
        let identity = match chosen
            .map(|server| self.identities.load(&server.identity))
            .transpose()
        {
            Ok(identity) => identity,
            Err(error) => {
                self.alerts.raise_refused_at(
                    &address,
                    chosen.map(|server| server.title().to_owned()),
                    Source::Connection,
                    "The identity chosen for this server isn't on this computer.",
                    &format!("{error:#}"),
                    false,
                );
                return Task::none();
            }
        };
        let key = identity.as_ref().map(|identity| identity.key().to_pub());
        let id = hub::SessionId(self.next_session);
        self.next_session += 1;
        let surfaces = self.home.streaming.surfaces.clone();
        let visible = self.home.streaming.visible.clone();
        let subscribe_all = Arc::new(AtomicBool::new(self.everyone_shows_at(&address)));
        let config = client::Config {
            id,
            listening: self.listening.clone(),
            hub: self.hub.clone(),
            playback_volume: self.playback_volume.clone(),
            audio_processing: self.audio_processing,
            transmission: self.transmission,
            ptt: self.ptt.clone(),
            whisper: self.whisper_shared.clone(),
            channel_health_visible: self.channel_health_visible.clone(),
            subscribe_all: subscribe_all.clone(),
            hide_system_clients: self.hide_system_clients.clone(),
            streaming_visible: visible.clone(),
            video_surfaces: surfaces.clone(),
            address: address.clone(),
            nickname: nickname.clone(),
            password: self.password.clone(),
            identity,
            channel: if loopback {
                None
            } else {
                self.arrive_in.take()
            },
            unattended: self.unattended && !loopback,
            input: self.input.clone(),
            output: self.output.clone(),
        };
        if self.idle() {
            self.ptt.store(false, Ordering::Release);
            self.devices_opening();
        }
        self.alerts.begin(Source::Worker);
        match (self.start_client)(config, loopback) {
            Ok((sender, events)) => {
                // The log's other lines have the number alone.
                tracing::info!(
                    target: "flexspeak::connection",
                    session = id.0,
                    address = address.as_str(),
                    own_identity = key.is_none(),
                    "connecting"
                );
                let mut session =
                    ServerSession::new(id, name, address, self.password.clone(), surfaces, visible);
                session.session = Some(sender);
                session.known_as = known_as.unwrap_or_default();
                session.subscribe_all = subscribe_all;
                session.lyl_off = !self.extra_on(extras::Extra::Lyl);
                session.nickname = nickname;
                session.identity = key;
                session.controls_pending = !loopback;
                session.status = if loopback {
                    "Starting the microphone test…"
                } else {
                    "Connecting…"
                }
                .into();
                // With a server on screen, it stays there until this one has connected.
                session.activate_on_connect = self.active.is_some();
                self.loopback = loopback;
                session.streaming.sharing.apply(self.share_defaults);
                apply_stream_view(&mut session.streaming, self.stream_view);
                self.sessions.push(session);
                if self.active.is_none() {
                    self.activate(Some(id));
                }
                Task::Events(id, events)
            }
            Err(error) => {
                self.alerts.raise_caused(
                    Source::Connection,
                    "Flexspeak has no room for another connection. Close other programs, or \
                     restart Flexspeak.",
                    Some(&format!("{error:#}")),
                );
                Task::none()
            }
        }
    }

    /// Where you are on a server and how, for the connection that takes this one's place.
    pub(super) fn way_back(&self, session: &ServerSession) -> resume::Server {
        let watching = session.watched_people(Instant::now());
        // Not once through yet, as at sign-in without a network: it goes where it was going, with
        // the microphone it was to have.
        if !session.controls_reachable() {
            let mic = session.mic.unwrap_or_default();
            let going = session.resume.clone().unwrap_or_default();
            return resume::Server {
                address: session.address.clone(),
                password: session.password.clone(),
                muted: mic.muted,
                deafened: mic.deafened,
                untouched: session.mic.is_none(),
                away: session.away.clone(),
                shares: Vec::new(),
                watching,
                ..going
            };
        }
        // One that dropped may be on its way to another channel than the one it was in.
        let going = (session.resume.as_ref())
            .filter(|_| !session.connected)
            .and_then(|going| Some((going.channel?, going.channel_password.clone())));
        let (channel, channel_password) = match going {
            Some((channel, password)) => (Some(channel), password),
            None => {
                let channel = session.state.current.as_ref().map(|channel| channel.id);
                let secret = (session.channel_secret.as_ref())
                    .filter(|(id, _)| Some(*id) == channel)
                    .map(|(_, password)| password.clone());
                (channel, secret.unwrap_or_default())
            }
        };
        let shares = if self.share_after_update {
            self.shares_to_resume(session)
        } else {
            Vec::new()
        };
        resume::Server {
            address: session.address.clone(),
            password: session.password.clone(),
            channel,
            channel_password,
            muted: session.muted,
            deafened: session.deafened,
            untouched: false,
            away: session.away.clone(),
            shares,
            watching,
        }
    }

    /// Connects to the saved server at `index` and has you there as you were: in the channel,
    /// with the microphone and the sound, away or not, sharing and watching what you did.
    pub(super) fn return_to(
        &mut self,
        index: usize,
        back: resume::Server,
        reshare: Option<Reshare>,
    ) -> Task {
        let Some(server) = self.servers.get(index) else {
            return Task::none();
        };
        let address = server.address.trim().to_owned();
        self.arrive_in = back
            .channel
            .map(|channel| (channel, back.channel_password.clone()));
        let task = self.update(Message::Connect(index));
        self.arrive_in = None;
        if let Some(id) = self.session_at(&address).map(|session| session.id)
            && let Some(session) = self.session_mut(id)
        {
            session.reshare = reshare;
            session.watch_people_again(&back.watching);
            session.mic = MicBack::new(&back);
            session.away.clone_from(&back.away);
            let away = back.away.clone();
            session.resume = Some(back);
            // Told now, the server hears of it as soon as there is a connection.
            if away.is_some() {
                self.send_to(id, client::Command::Away(away));
            }
        }
        task
    }
}

/// Where to connect once the microphone test has ended.
#[derive(Debug)]
pub struct AfterTest {
    /// The saved server's address.
    address: String,
    arrive_in: Option<(u64, String)>,
    /// One to use in place of the password known for it.
    password: Option<String>,
}

/// The prompt for a server's password, after the server refused the one it was given.
#[derive(Debug, Default)]
pub struct ServerPasswordPrompt {
    /// The saved server's index.
    pub index: usize,
    /// The server's name or address, for the title.
    pub title: String,
    pub password: String,
    pub remember: bool,
    pub error: Option<String>,
    /// Where the connection it refused had been or was to go, and what was shared there: the one
    /// made with the right password takes both up.
    pub back: resume::Server,
    pub reshare: Option<Reshare>,
    /// Whether its window was on screen, or was to be once connected.
    pub on_screen: bool,
}

impl App {
    /// Has the dialog ask for the password of a server that refused the one it was given: at
    /// once, or after those before it. A second refusal by the same server takes its first one's
    /// place, and leaves what is typed there by now.
    pub(crate) fn ask_password(&mut self, prompt: ServerPasswordPrompt) {
        let mut asked = self.server_password_prompts.iter_mut();
        if let Some(known) = asked.find(|known| known.index == prompt.index) {
            *known = ServerPasswordPrompt {
                password: std::mem::take(&mut known.password),
                remember: known.remember,
                ..prompt
            };
            return;
        }
        self.server_password_prompts.push_back(prompt);
        if self.server_password_prompts.len() == 1 {
            self.focus_password_prompt();
        }
    }

    /// Puts the cursor in the password dialog, if a server asks for one now.
    pub(super) fn focus_password_prompt(&mut self) {
        if !self.server_password_prompts.is_empty() {
            self.ui.prompt_password.focused = true;
        }
    }

    pub(super) fn submit_prompt_password(&mut self) -> Task {
        // The server asks for one, so none would only be refused again.
        let typed = |prompt: &ServerPasswordPrompt| !prompt.password.is_empty();
        if !self.server_password_prompts.front().is_some_and(typed) {
            return Task::none();
        }
        let Some(prompt) = self.server_password_prompts.pop_front() else {
            return Task::none();
        };
        self.focus_password_prompt();
        if secret::AVAILABLE
            && let Some(server) = self.servers.get(prompt.index)
        {
            let address = server.address.clone();
            self.remember_password(
                &address,
                prompt.remember.then_some(prompt.password.as_str()),
            );
        }
        self.connect_again(prompt)
    }

    /// Goes back to a server that refused its password, with the one in `prompt`.
    pub(super) fn connect_again(&mut self, prompt: ServerPasswordPrompt) -> Task {
        let Some(address) = self
            .servers
            .get(prompt.index)
            .map(|server| server.address.trim().to_owned())
        else {
            return Task::none();
        };
        self.server_passwords
            .insert(address.clone(), prompt.password.clone());
        if self.session_at(&address).is_some() {
            return Task::none();
        }
        let task = self.return_to(prompt.index, prompt.back, prompt.reshare);
        // A server that dropped out of sight comes back there.
        if !prompt.on_screen
            && let Some(id) = self.session_at(&address).map(|session| session.id)
            && let Some(session) = self.session_mut(id)
        {
            session.activate_on_connect = false;
        }
        task
    }
}
