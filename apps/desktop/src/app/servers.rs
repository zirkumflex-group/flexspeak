//! The servers you are on: which one is on screen, what is sent to it, and leaving it.

use std::time::Instant;

use tokio::sync::mpsc;

use super::watching::{ALREADY_LIVE, apply_stream_view};
use crate::alerts::Source;
use crate::{App, Message, ServerSession, Task, client, hub, sounds, ui};

impl App {
    /// The server the window is showing, or a blank one on the saved-server page and in setup.
    pub(crate) fn server(&self) -> &ServerSession {
        self.active
            .and_then(|id| self.session(id))
            .unwrap_or(&self.home)
    }

    pub(crate) fn server_mut(&mut self) -> &mut ServerSession {
        let active = self.active;
        match self.sessions.iter_mut().find(|s| Some(s.id) == active) {
            Some(session) => session,
            None => &mut self.home,
        }
    }

    pub(crate) fn session(&self, id: hub::SessionId) -> Option<&ServerSession> {
        self.sessions.iter().find(|session| session.id == id)
    }

    pub(crate) fn session_mut(&mut self, id: hub::SessionId) -> Option<&mut ServerSession> {
        self.sessions.iter_mut().find(|session| session.id == id)
    }

    /// The session running or starting for this saved address, if any.
    pub(crate) fn session_at(&self, address: &str) -> Option<&ServerSession> {
        let address = address.trim();
        self.sessions
            .iter()
            .find(|session| !self.loopback && session.address.trim() == address)
    }

    /// No server connected or connecting, and no microphone test running.
    pub(crate) fn idle(&self) -> bool {
        self.sessions.is_empty()
    }

    /// Whether the window is on a server you're connected to.
    pub(crate) fn live(&self) -> bool {
        self.server().connected && !self.loopback && !self.server().stopping
    }

    /// The servers on the rail, in the order of the saved list so each keeps its place, then
    /// the rest, oldest first. One being disconnected leaves the rail at once, unless it's the
    /// last one and the page is still showing it.
    pub(crate) fn rail_sessions(&self) -> impl Iterator<Item = &ServerSession> {
        let showing = self.active;
        let mut sessions: Vec<_> = self
            .sessions
            .iter()
            .filter(|session| !session.stopping || Some(session.id) == showing)
            .collect();
        sessions.sort_by_key(|session| {
            let address = session.address.trim();
            self.servers
                .iter()
                .position(|server| server.address.trim() == address)
                .unwrap_or(usize::MAX)
        });
        sessions.into_iter()
    }

    /// Makes a server the one shown, whose streams you see and hear. Your voice goes on to
    /// every server you are unmuted on.
    pub(crate) fn activate(&mut self, id: Option<hub::SessionId>) {
        if self.active == id {
            return;
        }
        let before = self.ui.fullscreen.take();
        let others_hidden = {
            let old = self.server_mut();
            old.passing_name = None;
            // Full screen hides the others only for as long as it lasts.
            if let Some(before) = before {
                old.streaming.arrange(before);
            }
            // The session stops these streams itself; this clears them from the screen now. They
            // are back, laid out as they are, once you are.
            old.leave_streams();
            old.streaming.close_share();
            // What the dialog is waiting for comes to the server on screen, so this one would
            // wait for ever. It looks again when it is opened there.
            old.streaming.sharing.loading = false;
            old.streaming.others_hidden
        };
        let view = self.stream_view;
        self.settling = false;
        self.active = id;
        // Lent for writing on the server before: open here, it would mark what waits as read.
        self.return_small_chat();
        self.switches += 1;
        let switches = self.switches;
        self.hub.set_active(id);
        self.level = 0.0;
        self.ui.open = None;
        self.ui.close_people();
        self.ui.tile_drag = None;
        self.ui.servers_menu = None;
        self.ui.share_menu = None;
        // The dialog went with the server, and so does the kind of source it was on.
        self.ui.share_group = None;
        self.ui.found_me = false;
        // It was for whoever poked you there, not for somebody here.
        self.ui.poke_reply.focused = false;
        // Neither is what you go on typing for them. A switch of your own gives it back.
        self.ui.chat_input.focused = false;
        let new = self.server_mut();
        apply_stream_view(&mut new.streaming, view);
        new.streaming.others_hidden = others_hidden;
        new.unseen_pokes = 0;
        new.unseen_mentions = 0;
        new.shown = switches;
        // Off screen the list of its streams isn't kept up, so what is new in it isn't news.
        new.catalog_quiet = Some(Instant::now() + ALREADY_LIVE);
        new.activate_on_connect = false;
        self.ui.chat_toast = None;
        self.ui.close_chat_lists();
        self.chat_seen();
        self.sync_page_visibility();
    }

    pub(super) fn switch_server(&mut self, id: hub::SessionId) {
        if self.session(id).is_some_and(|session| !session.stopping) {
            for session in &mut self.sessions {
                session.activate_on_connect = false;
            }
            self.settling = false;
            let writing = self.ui.chat_input.focused;
            self.activate(Some(id));
            self.ui.chat_input.focused = writing && self.chat_showing();
        }
    }

    pub(super) fn find_me(&mut self, id: hub::SessionId) -> Task {
        let task = self.update(Message::SwitchServer(id));
        if self.active != Some(id) || self.server().own_place().is_none() {
            return task;
        }
        self.unfold_own_channel();
        self.ui.finds += 1;
        self.ui.found_me = true;
        let find = self.ui.finds;
        let seen = Task::Perform(Box::new(move || {
            std::thread::sleep(ui::MARKED);
            Message::FoundMeSeen(find)
        }));
        Task::batch([task, seen])
    }

    /// Picks another server to show after this one goes, or none: the one you looked at last,
    /// and one that is up before one that isn't.
    pub(super) fn next_active(&self, leaving: hub::SessionId) -> Option<hub::SessionId> {
        self.rail_sessions()
            .filter(|session| session.id != leaving && !session.stopping)
            .min_by_key(|session| (!session.connected, std::cmp::Reverse(session.shown)))
            .map(|session| session.id)
    }

    /// At launch, while you haven't chosen a server to look at: when the one shown can't be
    /// reached and another is up, that one is shown. Once the one shown has been up, it stays.
    pub(super) fn show_one_that_is_up(&mut self) {
        self.settling &= !self.server().connected;
        let waiting = |session: &ServerSession| !session.connected && session.outage.is_some();
        if self.settling && self.active.is_some() && waiting(self.server()) {
            let up = self.rail_sessions().find(|session| session.connected);
            if let Some(id) = up.map(|session| session.id) {
                self.activate(Some(id));
            }
        }
    }

    /// Disconnects from a server, but asks first while files are still being sent there. You can
    /// come back to the server and share again, so a stream is no reason to ask.
    pub(super) fn leave_server(&mut self, id: hub::SessionId) {
        if self.cut_off(Some(id)).files() {
            self.disconnect_prompt = Some(id);
        } else {
            self.stop_session(id);
        }
    }

    /// Ends a server's connection and moves the window to another if there is one. False if it
    /// couldn't be told to end: then it goes on as it was, and an alert says so.
    pub(super) fn stop_session(&mut self, id: hub::SessionId) -> bool {
        let Some(session) = self.session(id) else {
            return false;
        };
        // Looked at first, as what comes before the command can't be taken back.
        let full =
            |sender: &mpsc::Sender<client::Command>| sender.is_closed() || sender.capacity() == 0;
        if session.session.as_ref().is_some_and(full) {
            return self.send_to(id, client::Command::Stop);
        }
        let leaving = session.connected && !session.stopping;
        let there = session.connected || session.reconnecting;
        session.streaming.sharing.stop_capture(None);
        self.whisper_server_gone(id);
        // While the output is still open: it closes with the last server.
        if leaving && !self.loopback && !self.closing {
            self.play_sound(sounds::Sound::Disconnected);
        }
        self.send_to(id, client::Command::Stop);
        self.ui.rail_kept = false;
        let status = match there {
            _ if self.loopback => "Stopping the microphone test…",
            true => "Disconnecting…",
            // As the button says that was pressed.
            false => "Cancelling…",
        };
        if let Some(session) = self.session_mut(id) {
            session.stopping = true;
            session.status = status.into();
        }
        // Asked before the tray's Disconnect left the last one.
        self.settle_close_prompt();
        self.disconnect_prompt.take_if(|asked| *asked == id);
        if self.active == Some(id)
            && let Some(next) = self.next_active(id)
        {
            self.activate(Some(next));
        }
        true
    }

    pub(super) fn command(&mut self, command: client::Command) -> bool {
        match self.active {
            Some(id) => self.send_to(id, command),
            None => false,
        }
    }

    pub(crate) fn send_to(&mut self, id: hub::SessionId, command: client::Command) -> bool {
        let Some(sender) = self.session(id).and_then(|session| session.session.clone()) else {
            return false;
        };
        if sender.try_send(command).is_err() {
            self.alerts.raise(
                Source::Worker,
                "The audio worker is busy or stopped. Wait for it to finish, then reconnect.",
            );
            false
        } else {
            self.alerts.recover(Source::Worker);
            true
        }
    }

    pub(super) fn join_channel(&mut self, id: u64) -> Task {
        if self.can_request_join(id) {
            self.begin_alert(Source::Join);
            self.server_mut().password_error = None;
            self.server_mut().channel_password.clear();
            if self
                .server()
                .state
                .channels
                .iter()
                .any(|channel| channel.id == id && channel.has_password)
            {
                self.server_mut().password_channel = Some(id);
                return Task::Focus(ui::Field::ChannelPassword);
            }
            self.server_mut().expected_channel = Some(id);
            self.command(client::Command::Join(id, String::new()));
        } else if !self.loopback
            && let Some(why) = self.server().join_refusal(id)
        {
            self.begin_alert(Source::Join);
            self.raise_active(Source::Join, client::sentence(why));
        }
        Task::none()
    }

    pub(super) fn submit_channel_password(&mut self) {
        if let Some(id) = self.server().password_channel
            && self.can_request_join(id)
            && self.command(client::Command::Join(
                id,
                self.server().channel_password.clone(),
            ))
        {
            self.server_mut().expected_channel = Some(id);
            self.server_mut().channel_secret = Some((id, self.server().channel_password.clone()));
            self.server_mut().password_error = None;
            self.server_mut().password_channel = None;
            self.server_mut().channel_password.clear();
        }
    }

    /// Opens About Channel in the channel menu. What was read of it before shows until the
    /// server has answered.
    pub(super) fn ask_about_channel(&mut self, id: u64) {
        self.ui.channel_about = true;
        let asked = self.live() && self.command(client::Command::ChannelDescription(id));
        let session = self.server_mut();
        session.description.take_if(|(channel, known)| {
            *channel != id || !matches!(known, client::Description::Text(_))
        });
        if !asked && session.description.is_none() {
            session.description = Some((id, client::Description::Failed));
        }
    }

    /// Has the server on screen show you as away with this message, or as there again. It lasts
    /// until you say otherwise or disconnect: through a dropped connection and an update.
    pub(super) fn set_away(&mut self, message: Option<String>) {
        self.begin_alert(Source::Away);
        if self.command(client::Command::Away(message.clone())) {
            self.server_mut().away = message;
        }
    }

    /// Asks a server you are on to call you `name`, unless that was the last it was asked.
    pub(super) fn rename_on(&mut self, id: hub::SessionId, name: &str) {
        let asked = |session: &ServerSession| session.stopping || session.nickname == name;
        if self.loopback || self.session(id).is_none_or(asked) {
            return;
        }
        self.alerts.begin_in(id.0, Source::Nickname);
        if self.send_to(id, client::Command::Rename(name.to_owned()))
            && let Some(session) = self.session_mut(id)
        {
            session.nickname = name.to_owned();
        }
    }

    /// Has every server you are on call you by your nickname, but for those with one of their own.
    pub(super) fn rename_on_servers(&mut self) {
        let named = |session: &ServerSession| (session.id, self.name_for(session).to_owned());
        // Nothing changed there, and it may call you something else for now.
        let usual = |session: &&ServerSession| {
            let saved = self.saved_at(&session.address);
            saved.is_none_or(|server| server.own_nickname().is_none())
        };
        let names: Vec<_> = self.sessions.iter().filter(usual).map(named).collect();
        for (id, name) in names {
            self.rename_on(id, &name);
        }
    }

    /// What is saved as your name on the server this connection is to.
    pub(crate) fn name_for(&self, session: &ServerSession) -> &str {
        match self.saved_at(&session.address) {
            Some(server) => self.nickname_on(server),
            None => self.usual_nickname(),
        }
    }

    pub(super) fn begin_alert(&mut self, source: Source) {
        match self.active.filter(|_| source.server_scoped()) {
            Some(id) => self.alerts.begin_in(id.0, source),
            None => self.alerts.begin(source),
        }
    }

    /// Files an alert under the active server, or the app when it isn't about a server.
    pub(super) fn raise_active(&mut self, source: Source, detail: impl AsRef<str>) {
        match self.active.filter(|_| source.server_scoped()) {
            Some(id) => self.raise_for(id, source, detail),
            None => self.alerts.raise(source, detail),
        }
    }

    pub(super) fn raise_for(
        &mut self,
        id: hub::SessionId,
        source: Source,
        detail: impl AsRef<str>,
    ) {
        if !source.server_scoped() {
            return self.alerts.raise(source, detail);
        }
        let server = self.server_to_name(id).map(str::to_owned);
        self.alerts.raise_in(id.0, server, source, detail);
    }

    /// What to call the server a notice is about, unless there is only the one you're looking
    /// at.
    pub(crate) fn server_to_name(&self, id: hub::SessionId) -> Option<&str> {
        (self.sessions.len() > 1 || self.active != Some(id))
            .then(|| self.session(id).map(|session| session.title()))
            .flatten()
    }
}
