//! What was said before: kept on this computer, and shared by everybody's app through the backend.

use std::time::Instant;

use crate::alerts::Source;
#[cfg(not(test))]
use crate::backend_api;
use crate::{
    App, Message, ServerSession, Task, chat, chat_share, chat_store, client, hub, monster, ui,
};

impl App {
    /// Runs `work` on the history file while history is kept. A failure is reported once and the
    /// file is then left alone until the app restarts, or the history is cleared.
    fn with_history<T>(
        &mut self,
        work: impl FnOnce(&mut chat_store::Store) -> anyhow::Result<T>,
    ) -> Option<T> {
        if self.chat_store_failed || !self.chat_options.history {
            return None;
        }
        match self.on_history(work)? {
            Ok(value) => Some(value),
            Err(error) => {
                self.chat_store_failed = true;
                tracing::warn!(target: "flexspeak::chat", "The chat history failed: {error:#}");
                self.alerts.raise(
                    Source::ChatHistory,
                    "Its file can't be read or written, so new messages last only until you quit.",
                );
                None
            }
        }
    }

    /// Runs `work` on the history file, opening it on first use and again after a failure. None
    /// where there is no file: without a settings file for it to lie beside, and in a tooling run
    /// (`--snap`, `--scene`, …), whose lines are made up and would join the real history.
    fn on_history<T>(
        &mut self,
        work: impl FnOnce(&mut chat_store::Store) -> anyhow::Result<T>,
    ) -> Option<anyhow::Result<T>> {
        if ui::tooling() {
            return None;
        }
        let result = match &mut self.chat_store {
            Some(store) => work(store),
            None => {
                let path = self
                    .settings_path
                    .as_deref()?
                    .parent()?
                    .join(chat_store::FILE);
                chat_store::Store::open(&path).and_then(|mut store| {
                    let value = work(&mut store);
                    self.chat_store = Some(store);
                    value
                })
            }
        };
        if result.is_err() {
            self.chat_store = None;
        }
        Some(result)
    }

    /// Forgets every server's saved conversations, in the file first: lines cleared from the
    /// screen alone would be back after a restart. False when the file couldn't be cleared, and
    /// then everything stays. It is tried even where the file failed before, for whatever held
    /// it may have let go.
    pub(super) fn clear_history(&mut self) -> bool {
        if let Some(Err(error)) = self.on_history(chat_store::Store::clear) {
            tracing::warn!(
                target: "flexspeak::chat",
                "The chat history couldn't be cleared: {error:#}"
            );
            return false;
        }
        self.chat_store_failed = false;
        self.alerts.recover(Source::ChatHistory);
        for session in &mut self.sessions {
            session.chat.clear();
            session.staged.keep(session.chat.staged());
        }
        self.ui.chat_toast = None;
        true
    }

    /// Reads all that is kept of the server on screen, once, on a thread of its own: connecting
    /// brings back only the latest lines, and the search looks through the older ones too.
    pub(super) fn chat_read_older(&mut self) -> Task {
        if ui::tooling()
            || self.loopback
            || self.chat_store_failed
            || !self.chat_options.history
            || !self.server_mut().chat.wants_older()
        {
            return Task::none();
        }
        let file = (self.settings_path.as_deref())
            .and_then(std::path::Path::parent)
            .map(|folder| folder.join(chat_store::FILE));
        let server = Self::history_key(self.server());
        let id = self.server().id;
        Task::Perform(Box::new(move || {
            // Nothing was ever kept, then.
            let Some(file) = file.filter(|file| file.exists()) else {
                return Message::ChatOlder(id, Some(Vec::new()));
            };
            let lines = chat_store::all(&file, &server);
            if let Err(error) = &lines {
                tracing::warn!(
                    target: "flexspeak::chat",
                    "The older chat history couldn't be read: {error:#}"
                );
            }
            Message::ChatOlder(id, lines.ok())
        }))
    }

    /// The older lines are here, or couldn't be read.
    pub(super) fn chat_older(&mut self, id: hub::SessionId, lines: Option<Vec<chat::Stored>>) {
        if let Some(session) = self.session_mut(id) {
            session.chat.bring_older(lines);
        }
    }

    /// What a server's history is filed under: the server's own identity, so one reached by
    /// another address or a changed port keeps its conversations. Until the server has said
    /// who it is, the address it is connected by, as every history was filed before.
    fn history_key(session: &ServerSession) -> String {
        match session.state.server_uid.as_str() {
            "" => Self::address_key(session),
            uid => format!("ts:{uid}"),
        }
    }

    /// The address a server is connected by, as histories were filed before servers were
    /// told apart by their identity.
    fn address_key(session: &ServerSession) -> String {
        session.address.trim().to_ascii_lowercase()
    }

    // ---- shared channel history ----
    /// Your own uid on a server, as the server writes it, once it has listed you.
    pub(super) fn own_uid(session: &ServerSession) -> Option<String> {
        session
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| member.is_self)
            .and_then(|member| monster::server_uid(&member.uid))
    }

    /// The public key of Flexspeak's own identity, read on first use.
    pub(super) fn own_key(&mut self) -> Option<tsproto_types::crypto::EccKeyPubP256> {
        if self.own_key.is_none() {
            // Tests set it, rather than make an identity in this computer's own folder.
            let key = if cfg!(test) {
                None
            } else {
                client::load_identity()
                    .map_err(|error| {
                        tracing::warn!(
                            "Shared channel history can't read Flexspeak's identity: {error:#}"
                        );
                    })
                    .ok()
                    .map(|identity| identity.key().to_pub())
            };
            self.own_key = Some(key);
        }
        self.own_key.clone().flatten()
    }

    /// Writes the lines added since the last time to the history on disk, takes out the ones
    /// taken back since, and notes which channels have a tab.
    pub(super) fn chat_persist(&mut self) {
        for index in 0..self.sessions.len() {
            let chat = &mut self.sessions[index].chat;
            let lines = if chat.has_unsaved() {
                chat.unsaved()
            } else {
                Vec::new()
            };
            let forgotten = chat.forgotten();
            let tabs = chat.tabs();
            if self.loopback || (lines.is_empty() && forgotten.is_empty() && tabs.is_none()) {
                continue;
            }
            let server = Self::history_key(&self.sessions[index]);
            self.with_history(|store| {
                if !lines.is_empty() {
                    store.append(&server, &lines)?;
                }
                if !forgotten.is_empty() {
                    store.forget(&server, &forgotten)?;
                }
                match &tabs {
                    Some(tabs) => store.keep_tabs(&server, tabs),
                    None => Ok(()),
                }
            });
        }
    }

    /// Brings a server's saved conversations back when it first connects, once it has said
    /// who it is. What was kept under the address it is reached by joins its identity's.
    pub(super) fn chat_restore(&mut self, id: hub::SessionId) {
        let Some((server, address)) = self
            .session(id)
            .map(|session| (Self::history_key(session), Self::address_key(session)))
        else {
            return;
        };
        let history = self.with_history(|store| {
            store.refile(&address, &server)?;
            store.load(&server)
        });
        if let Some(history) = history
            && let Some(session) = self.session_mut(id)
        {
            session.chat.restore(history);
        }
    }

    /// Remembers that a conversation's tab was closed, or opened again.
    pub(super) fn chat_tab(&mut self, scope: &chat::Scope, closed: bool) {
        let server = Self::history_key(self.server());
        let scope = scope.clone();
        self.with_history(|store| match closed {
            true => store.close(&server, &scope),
            false => store.reopen(&server, &scope),
        });
    }

    /// Why a server's channel history isn't shared just now, or `None` when it is. An empty
    /// reason is a moment's wait: connecting, or the backend not asked yet.
    fn share_blocked(
        &self,
        session: &ServerSession,
        backend: Option<&'static str>,
    ) -> Option<&'static str> {
        if !self.chat_options.shared_history {
            return Some("switched off in Settings");
        }
        if backend.is_none() && session.history_due {
            return Some("");
        }
        backend
    }

    /// Why the backend can't serve a server's chat just now, or `None` when it can: share its
    /// channel history, or take the files sent there. An empty reason is a moment's wait:
    /// connecting, or the backend not asked yet.
    fn backend_blocked(
        &self,
        session: &ServerSession,
        key: Option<&tsproto_types::crypto::EccKeyPubP256>,
    ) -> Option<&'static str> {
        if !self.monster.online() || self.monster.session.is_none() {
            return Some("signed out");
        }
        if self.loopback
            || !session.connected
            || session.stopping
            || session.state.current.is_none()
        {
            return Some("");
        }
        // Its WebQuery may write the server's uid either way; both come from the same key.
        match self.chat_server.uid() {
            None => return Some(""),
            Some(uid) if !session.has_uid(uid) => {
                return Some("not the server the backend keeps it for");
            }
            Some(_) => {}
        }
        let Some(own) = session
            .state
            .channels
            .iter()
            .flat_map(|channel| &channel.members)
            .find(|member| member.is_self)
        else {
            return Some("");
        };
        // TeamSpeak 6 shows your row by a uid the account doesn't keep, so the key decides.
        let linked = self.monster.linked(&own.uid)
            || key.is_some_and(|key| self.monster.linked_key(key, &own.uid));
        if !linked {
            return Some("the identity in use isn't linked to your account");
        }
        None
    }

    /// Asks the backend which server's channel history it keeps. Tests send nothing and answer
    /// themselves.
    fn ask_chat_server(&mut self) -> Task {
        #[cfg(test)]
        {
            Task::none()
        }
        #[cfg(not(test))]
        {
            let generation = self.chat_server.generation();
            let base = self.monster.server.clone().unwrap_or_default();
            let server = backend_api::Server::new(&base, self.monster.session.clone());
            Task::perform(async move { server.chat_server().await }, move |result| {
                Message::ChatServerAnswer(generation, result)
            })
        }
    }

    /// What the backend's part in chat needs done at this tick: asking the backend which server
    /// it keeps, sharing starting or stopping on each server, the reads and saves due, and the
    /// next file to send.
    pub(super) fn chat_share_tick(&mut self, now: Instant) -> Task {
        let wanted = self.monster.online()
            && self.monster.session.is_some()
            && !self.loopback
            && self.sessions.iter().any(|session| session.connected);
        let mut tasks = Vec::new();
        if self.chat_server.due(wanted, now) {
            tasks.push(self.ask_chat_server());
        }
        let own = if wanted && self.chat_server.uid().is_some() {
            self.own_key()
        } else {
            None
        };
        let files = self.chat_server.files();
        for index in 0..self.sessions.len() {
            let session = &self.sessions[index];
            let key = session.identity.as_ref().or(own.as_ref());
            let backend = self.backend_blocked(session, key);
            let blocked = self.share_blocked(&self.sessions[index], backend);
            let session = &mut self.sessions[index];
            session.files_ready = files && backend.is_none();
            let here = session.chat.here;
            session.share.set(blocked.is_none(), here, now);
            // Whether it's on, or why not, when that changes; a moment's wait isn't news.
            let state = blocked.unwrap_or("on");
            if !state.is_empty() && state != session.share_logged {
                session.share_logged = state;
                match blocked {
                    None => tracing::info!(
                        session = session.id.0,
                        "Shared channel history is on for this server"
                    ),
                    // Settings and signing in explain themselves; the rest is worth knowing.
                    Some(why @ ("switched off in Settings" | "signed out")) => tracing::debug!(
                        session = session.id.0,
                        "Shared channel history is off for this server: {why}"
                    ),
                    Some(why) => tracing::info!(
                        session = session.id.0,
                        "Shared channel history is off for this server: {why}"
                    ),
                }
            }
            let (id, generation) = (session.id, session.share.generation());
            for effect in session.share.tick(now) {
                tasks.push(self.chat_share_send(id, generation, effect));
            }
            tasks.push(self.chat_files_next(id));
        }
        Task::batch(tasks)
    }

    /// Sends a server's shared channel history request, under the identity you're connected
    /// with there. Tests send nothing and keep the list instead.
    fn chat_share_send(
        &mut self,
        id: hub::SessionId,
        generation: u64,
        effect: chat_share::Effect,
    ) -> Task {
        #[cfg(test)]
        {
            let _ = generation;
            self.chat_share_sent.push((id, effect));
            Task::none()
        }
        #[cfg(not(test))]
        {
            use chat_share::{Answer, Effect};
            // Missing either, the request fails and is answered like any other.
            let identity = self.session(id).and_then(Self::own_uid).unwrap_or_default();
            let base = self.monster.server.clone().unwrap_or_default();
            let server = backend_api::Server::new(&base, self.monster.session.clone());
            match effect {
                Effect::Read(channel) => Task::perform(
                    async move { server.chat_lines(channel, &identity).await },
                    move |result| {
                        Message::ChatShareAnswer(id, generation, Answer::Read(channel, result))
                    },
                ),
                Effect::Save { channel, lines } => {
                    let lines = backend_api::api::SaveChatLines {
                        channel,
                        identity,
                        lines,
                    };
                    Task::perform(
                        async move { server.save_chat_lines(&lines).await },
                        move |result| {
                            Message::ChatShareAnswer(id, generation, Answer::Saved(result))
                        },
                    )
                }
            }
        }
    }

    /// The backend answered a server's shared channel history: lines sent take the numbers
    /// they're kept under, and what the channel kept joins the conversation.
    pub(super) fn chat_share_answer(
        &mut self,
        id: hub::SessionId,
        generation: u64,
        answer: chat_share::Answer,
    ) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let here = session.chat.here;
        let outcome = session
            .share
            .answer(generation, answer, here, Instant::now());
        for (key, number) in outcome.kept {
            session.chat.kept(key, number);
        }
        if let Some((channel, lines)) = outcome.read {
            let own = Self::own_uid(session);
            let name = session
                .state
                .current
                .as_ref()
                .map_or_else(String::new, |channel| channel.title().to_owned());
            let lines: Vec<chat::KeptLine> = lines
                .into_iter()
                .map(|line| chat::KeptLine {
                    number: line.id,
                    at_ms: line.at,
                    own: !line.uid.is_empty() && own.as_deref() == Some(line.uid.as_str()),
                    from: line.name,
                    who: monster::member_uid(&line.uid).unwrap_or_default(),
                    text: line.text,
                })
                .collect();
            let read = lines.len();
            let added = session.chat.merge_kept(channel, &name, lines);
            tracing::debug!(
                session = id.0,
                channel,
                read,
                added,
                "Read a channel's shared history"
            );
        }
        if outcome.signed_out {
            let effects = self.monster.session_ended();
            return self.monster_effects(effects);
        }
        Task::none()
    }
}
