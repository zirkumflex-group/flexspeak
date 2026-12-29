//! Files in chat: those you send, from the message box to the server, and the previews and
//! downloads of those others sent.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use flexspeak_api::usage::Metric;

use crate::alerts::Source;
use crate::{
    App, Message, ServerSession, Task, backend_api, chat, chat_files, chat_preview, client,
    file_words, folder_zip, hub, updater,
};

/// A file that stopped while its row wasn't on screen.
pub struct Trouble {
    /// The server it was sent on. None for a download.
    server: Option<hub::SessionId>,
    /// Its name and what became of it.
    shown: String,
    /// It is on a card already.
    told: bool,
}

impl App {
    /// Whether files can go from a server's message box just now, to where it points; why
    /// not, in words fit to show.
    fn files_can_go(&self, session: &ServerSession) -> Result<(), String> {
        if !session.files_ready {
            // Only the account's own server takes any, which the backend names once you are
            // signed in.
            let other = (self.chat_server.uid())
                .is_some_and(|uid| !session.state.server_uid.is_empty() && !session.has_uid(uid));
            let none = self.chat_server.uid().is_some() && !self.chat_server.files();
            return Err(if other || none {
                "This server takes no files.".into()
            } else if self.monster.session.is_none() {
                "Files go only on your account's own server. Sign in to your account in \
                 Settings to send them."
                    .into()
            } else {
                "Files can't be sent just now; try again in a moment.".into()
            });
        }
        match &session.chat.target {
            chat::Scope::Past(_) => {
                Err("Send it in the channel you're in; this one is history.".into())
            }
            chat::Scope::Private(key) if Self::private_client(session, key).is_none() => {
                Err("They aren't on the server just now.".into())
            }
            _ => Ok(()),
        }
    }

    /// Files and folders dropped on the chat, pasted or picked: each waits in the message box, to
    /// go with the next message to wherever the box points then. One that can't go says why now,
    /// and several are counted.
    pub(super) fn chat_stage_files(&mut self, paths: Vec<PathBuf>) -> Task {
        let Some(id) = self.active else {
            return Task::none();
        };
        self.begin_alert(Source::Chat);
        if let Err(why) = self.files_can_go(self.server()) {
            self.raise_for(id, Source::Chat, why);
            return Task::none();
        }
        let mut tasks = Vec::new();
        let mut failed = Vec::new();
        for path in paths {
            let name = path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let staged = match std::fs::metadata(&path) {
                Ok(meta) if meta.is_file() => {
                    self.chat_stage(id, chat_files::Source::Path(path), name, meta.len())
                }
                Ok(_) => {
                    // A drive has no name of its own: it goes under its letter.
                    let name = if name.is_empty() {
                        let path = path.to_string_lossy();
                        path.chars().filter(|c| c.is_alphanumeric()).collect()
                    } else {
                        name
                    };
                    self.chat_stage(id, chat_files::Source::Folder(path), name, 0)
                }
                Err(error) => Err(format!(
                    "{name} can't be read: {}.",
                    file_words::why(&error)
                )),
            };
            match staged {
                Ok(task) => tasks.push(task),
                Err(why) => failed.push(why),
            }
        }
        match failed.as_slice() {
            [] => {}
            [why] => self.raise_for(id, Source::Chat, why),
            [first, ..] => {
                let count = failed.len();
                let why = format!("{count} files weren't added. {first}");
                self.raise_for(id, Source::Chat, why);
            }
        }
        Task::batch(tasks)
    }

    /// A picture pasted into the message box: it waits there as a PNG named for when it was
    /// pasted.
    pub(super) fn chat_stage_image(&mut self, png: Arc<[u8]>) -> Task {
        let Some(id) = self.active else {
            return Task::none();
        };
        self.begin_alert(Source::Chat);
        let name = format!(
            "Image {}.png",
            chrono::Local::now().format("%Y-%m-%d %H.%M.%S")
        );
        let size = png.len() as u64;
        match self.chat_stage(id, chat_files::Source::Bytes(png), name, size) {
            Ok(task) => task,
            Err(why) => {
                self.raise_for(id, Source::Chat, why);
                Task::none()
            }
        }
    }

    /// Puts a file in a server's message box, beside what is written there, and has a
    /// picture's thumbnail decoded or a folder counted. The box takes the keyboard, so Enter
    /// sends it.
    fn chat_stage(
        &mut self,
        id: hub::SessionId,
        source: chat_files::Source,
        name: String,
        size: u64,
    ) -> Result<Task, String> {
        let Some(session) = self.session(id) else {
            return Ok(Task::none());
        };
        self.files_can_go(session)?;
        let Some(session) = self.session_mut(id) else {
            return Ok(Task::none());
        };
        if session.chat.attached.len() >= chat_files::LISTED {
            return Err(format!(
                "A message can carry {} files. Send these first, then add {name}.",
                chat_files::LISTED
            ));
        }
        let file = session.staged.add(source.clone(), name.clone(), size)?;
        session.chat.begin();
        session.chat.attached.push(file);
        let wanted = session.staged.wanted(file);
        if self.active == Some(id) {
            self.ui.chat_input.focused = self.chat_showing();
        }
        if let chat_files::Source::Folder(folder) = source {
            return Ok(Task::stream(move |emit| {
                let progress = |count| emit(Message::ChatFolderCount(id, file, count));
                let most = backend_api::api::CHAT_FILE_BYTES;
                let count = folder_zip::count(&folder, most, &wanted, &progress);
                Message::ChatFolderCounted(id, file, count)
            }));
        }
        if chat_preview::Kind::of(&name) != chat_preview::Kind::Image {
            return Ok(Task::none());
        }
        Ok(Task::perform(
            async move { chat_files::thumbnail(&source, &name, size) },
            move |picture| Message::ChatStagedPicture(id, file, picture),
        ))
    }

    /// A folder in a message box is counted: it can be sent now, or it leaves the box and the
    /// app says why. One sent or taken out meanwhile isn't there any more.
    pub(super) fn chat_folder_counted(
        &mut self,
        id: hub::SessionId,
        file: u64,
        count: Result<folder_zip::Count, folder_zip::Failure>,
    ) {
        let Some(session) = self.session_mut(id) else {
            return;
        };
        let Some(staged) = session.staged.get(file) else {
            return;
        };
        let why = match count {
            Ok(count) => match chat_files::folder_fits(&staged.name, count) {
                Ok(()) => return session.staged.counted(file, count, true),
                Err(why) => why,
            },
            Err(folder_zip::Failure::Broke(why, _)) => why,
            Err(folder_zip::Failure::Stopped) => return,
        };
        session.chat.unstage(file);
        session.staged.take(file);
        self.begin_alert(Source::Chat);
        self.raise_for(id, Source::Chat, why);
    }

    /// The files waiting in a server's message box, each with its size now, if all of them can
    /// go: a message never goes without a file it carried. Why not, in words fit to show.
    pub(super) fn chat_attached(&self, id: hub::SessionId) -> Result<Vec<(u64, u64)>, String> {
        let Some(session) = self.session(id) else {
            return Ok(Vec::new());
        };
        self.files_can_go(session)?;
        let attached = &session.chat.attached;
        let room = session.files.room();
        if attached.len() > room {
            return Err(if room == 0 {
                "Files are still on their way. Send these once some are through.".into()
            } else {
                format!(
                    "Only {room} more {} can go now: take some out, or wait until others are \
                     through.",
                    if room == 1 { "file" } else { "files" }
                )
            });
        }
        // Looked at again: a file on disk may have changed or gone since it was added.
        let mut ready = Vec::with_capacity(attached.len());
        for &file in attached {
            let Some(staged) = session.staged.get(file) else {
                continue;
            };
            let size = match &staged.source {
                chat_files::Source::Path(path) => match std::fs::metadata(path) {
                    Ok(meta) if meta.is_file() => meta.len(),
                    _ => {
                        return Err(format!(
                            "{} can't be read any more. Remove it, or add it again.",
                            staged.name
                        ));
                    }
                },
                chat_files::Source::Bytes(bytes) => bytes.len() as u64,
                // Looked through again as it is zipped, so only that it is still there matters.
                chat_files::Source::Folder(path) => {
                    if !path.is_dir() {
                        return Err(format!(
                            "{} can't be read any more. Remove it, or add it again.",
                            staged.name
                        ));
                    }
                    if !staged.folder.as_ref().is_some_and(|held| held.counted) {
                        return Err(format!(
                            "{} is still being counted. Send it in a moment.",
                            staged.name
                        ));
                    }
                    ready.push((file, staged.size));
                    continue;
                }
                // Made once a folder is sent, so none waits here.
                chat_files::Source::Zip(_) => staged.size,
            };
            chat_files::fits(&staged.name, size)?;
            ready.push((file, size));
        }
        Ok(ready)
    }

    /// Lists the files from a server's message box to go to Zirkumflex Files, for the
    /// conversation the box points at, as [`App::chat_attached`] found them.
    pub(super) fn chat_send_attached(
        &mut self,
        id: hub::SessionId,
        ready: Vec<(u64, u64)>,
    ) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let to = session.chat.target.clone();
        let channel = session.chat.here;
        for (file, size) in ready {
            let Some(staged) = session.staged.take(file) else {
                continue;
            };
            // The room and every size were checked a moment ago.
            if session
                .files
                .add(to.clone(), channel, staged.source, staged.name, size)
                .is_err()
            {
                tracing::warn!(
                    target: "flexspeak::chat",
                    session = id.0,
                    "A file in the message box was turned away as it was sent"
                );
            }
        }
        session.chat.attached.clear();
        self.chat_files_next(id)
    }

    /// Starts whatever a server's file list has next, while files can be sent there.
    pub(super) fn chat_files_next(&mut self, id: hub::SessionId) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        if !session.files_ready {
            return Task::none();
        }
        // An upload, and a folder's zipping beside it.
        let effects: Vec<_> = std::iter::from_fn(|| session.files.next()).collect();
        Task::batch(
            effects
                .into_iter()
                .map(|effect| self.chat_file_effect(id, effect)),
        )
    }

    /// A sent folder's zip is done and goes next, or it couldn't be made. The log gets sizes and
    /// counts; the reason can name a file, so there it is only its kind.
    pub(super) fn chat_folder_zipped(
        &mut self,
        id: hub::SessionId,
        file: u64,
        zipped: Result<folder_zip::Zipped, folder_zip::Failure>,
    ) -> Task {
        match &zipped {
            Ok(zip) => tracing::info!(
                target: "flexspeak::chat",
                session = id.0,
                files = zip.held.files,
                bytes = zip.held.bytes,
                zipped = zip.size,
                ms = zip.took.as_millis() as u64,
                "A folder sent in chat is zipped"
            ),
            Err(folder_zip::Failure::Stopped) => {}
            Err(folder_zip::Failure::Broke(_, kind)) => tracing::warn!(
                target: "flexspeak::chat",
                session = id.0,
                ?kind,
                "A folder sent in chat couldn't be zipped"
            ),
        }
        let zipped = match zipped {
            Ok(zip) => Ok(zip),
            Err(folder_zip::Failure::Broke(why, _)) => Err(why),
            // Taken off the list, which is what stopped it.
            Err(folder_zip::Failure::Stopped) => return self.chat_files_next(id),
        };
        if let Some(session) = self.session_mut(id) {
            session.files.zipped(file, zipped);
        }
        self.chat_file_stopped(id, file);
        self.chat_files_next(id)
    }

    /// Does what a server's file list asks: asks the backend for room, sends the bytes to Files,
    /// or posts a file's line. Tests keep the list as well, and run none of the tasks.
    fn chat_file_effect(&mut self, id: hub::SessionId, effect: chat_files::Effect) -> Task {
        use chat_files::Effect;
        let pace = self.pace.clone();
        #[cfg(test)]
        if !matches!(effect, Effect::Post { .. }) {
            self.chat_files_sent.push((id, effect.clone()));
        }
        match effect {
            Effect::Zip {
                id: file,
                folder,
                cancel,
            } => Task::stream(move |emit| {
                let progress = |done| emit(Message::ChatFolderZipping(id, file, done));
                let most = backend_api::api::CHAT_FILE_BYTES;
                let zipped = folder_zip::zip(&folder, most, &cancel, &progress);
                Message::ChatFolderZipped(id, file, zipped)
            }),
            Effect::Post {
                id: file,
                to,
                channel,
                text,
            } => {
                let posted = self.post_chat_file(id, file, &to, channel, &text);
                if let Some(session) = self.session_mut(id) {
                    match posted {
                        Ok(()) => session.files.posted(file, Instant::now()),
                        Err(why) => {
                            tracing::info!(
                                target: "flexspeak::chat",
                                session = id.0,
                                "A file sent in chat is on Zirkumflex Files, but its line wasn't posted: {why}"
                            );
                            session.files.held(file, why.to_owned());
                        }
                    }
                }
                self.chat_file_stopped(id, file);
                self.chat_files_next(id)
            }
            Effect::Ask {
                id: file,
                name,
                size,
            } => {
                let identity = self.session(id).and_then(Self::own_uid).unwrap_or_default();
                let channel = self.session(id).map_or(0, |session| session.chat.here);
                let base = self.monster.server.clone().unwrap_or_default();
                let server = backend_api::Server::new(&base, self.monster.session.clone());
                let ask = backend_api::api::NewChatFile {
                    channel,
                    identity,
                    name,
                    size,
                };
                Task::perform(async move { server.chat_file(&ask).await }, move |answer| {
                    Message::ChatFileRoom(id, file, answer)
                })
            }
            Effect::Upload {
                id: file,
                room,
                source,
                size,
                resume,
                cancel,
            } => Task::stream(move |emit| {
                // The bar moves a few times a second.
                let last = std::cell::Cell::new(None::<Instant>);
                let progress = |sent: u64, speed: Option<f64>| {
                    let now = Instant::now();
                    let due = last
                        .get()
                        .is_none_or(|at| now - at >= std::time::Duration::from_millis(250));
                    if due || sent == size {
                        last.set(Some(now));
                        emit(Message::ChatFileProgress(id, file, sent, speed));
                    }
                };
                let sent = updater::block_on(async {
                    let sent =
                        chat_files::upload(&room, &source, size, resume, &cancel, &pace, &progress);
                    Ok(sent.await)
                });
                Message::ChatFileSent(
                    id,
                    file,
                    sent.unwrap_or_else(|why| Err(chat_files::Failure::Broke(why))),
                )
            }),
            Effect::GiveUp { room } => {
                Task::perform(async move { chat_files::give_up_room(&room).await }, |()| {
                    Message::ChatFileRoomReturned
                })
            }
        }
    }

    /// The backend answered a server's ask for room for one of its files.
    pub(super) fn chat_file_room(
        &mut self,
        id: hub::SessionId,
        file: u64,
        answer: Result<backend_api::api::ChatFile, backend_api::Problem>,
    ) -> Task {
        if let Err(problem) = &answer {
            tracing::info!(
                target: "flexspeak::chat",
                session = id.0,
                "The backend gave no room for a file sent in chat: {}",
                problem.error
            );
            // It takes no files after all: none are offered until it is asked again.
            if problem.error == backend_api::problem::NOT_FOUND {
                self.chat_server.no_files();
            }
        }
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let (effect, ended) = session.files.asked(file, answer);
        self.chat_file_stopped(id, file);
        let mut tasks = vec![match effect {
            Some(effect) => self.chat_file_effect(id, effect),
            None => self.chat_files_next(id),
        }];
        if ended {
            let effects = self.monster.session_ended();
            tasks.push(self.monster_effects(effects));
        }
        Task::batch(tasks)
    }

    /// A file's upload ended: its line is posted, or it waits to be tried again.
    pub(super) fn chat_file_sent(
        &mut self,
        id: hub::SessionId,
        file: u64,
        result: Result<(), chat_files::Failure>,
    ) -> Task {
        let Some(session) = self.session_mut(id) else {
            return Task::none();
        };
        let size = session
            .files
            .files()
            .iter()
            .find(|out| out.id == file)
            .map_or(0, |out| out.size);
        match &result {
            Ok(()) => tracing::info!(
                target: "flexspeak::chat",
                session = id.0,
                bytes = size,
                "A file sent in chat is on Zirkumflex Files"
            ),
            Err(chat_files::Failure::Stopped) => {}
            Err(chat_files::Failure::Gone(why) | chat_files::Failure::Broke(why)) => {
                tracing::warn!(
                    target: "flexspeak::chat",
                    session = id.0,
                    bytes = size,
                    "A file sent in chat didn't reach Zirkumflex Files: {why}"
                );
            }
        }
        match session.files.sent(file, result) {
            Some(effect) => self.chat_file_effect(id, effect),
            None => {
                self.chat_file_stopped(id, file);
                self.chat_files_next(id)
            }
        }
    }

    /// Tries a file again: from where it stopped, or posts the line one lacks.
    pub(super) fn chat_file_retry(&mut self, file: u64) -> Task {
        let Some(id) = self.active else {
            return Task::none();
        };
        self.begin_alert(Source::ChatUpload);
        match self.server_mut().files.retry(file) {
            Some(effect) => self.chat_file_effect(id, effect),
            None => self.chat_files_next(id),
        }
    }

    /// If a file has just failed, or lacks only its line now, says so where its row isn't on
    /// screen.
    fn chat_file_stopped(&mut self, id: hub::SessionId, file: u64) {
        let Some(out) = self
            .session(id)
            .and_then(|session| session.files.files().iter().find(|out| out.id == file))
        else {
            return;
        };
        let (what, why) = match &out.state {
            chat_files::State::Failed(why) => ("wasn't sent", why),
            chat_files::State::Held(why) => ("is uploaded, but nobody has its link yet", why),
            _ => return,
        };
        let shown = format!("{} {what}. {why}", out.name);
        self.chat_file_trouble(Some(id), shown);
    }

    /// As [`App::chat_file_stopped`], for a download.
    pub(super) fn chat_download_stopped(&mut self, token: &str) {
        if let Some(download) = self.previews.download_of(token)
            && let chat_preview::Saving::Failed(why) = &download.state
        {
            let shown = format!("{} wasn't downloaded. {why}", download.name);
            self.chat_file_trouble(None, shown);
        }
    }

    /// Keeps what became of a file whose row isn't on screen, on a server or for a download, and
    /// tells you now if you have the window in front of you.
    fn chat_file_trouble(&mut self, server: Option<hub::SessionId>, shown: String) {
        if self.chat_showing() && server.is_none_or(|id| self.active == Some(id)) {
            return;
        }
        self.file_troubles.push(Trouble {
            server,
            shown,
            told: false,
        });
        if self.in_front() {
            self.tell_file_troubles();
        }
    }

    /// Shows what happened to files while you were away: the notice fades after some seconds, so
    /// it waits until you can read it. Those told already count on while their card is up.
    pub(super) fn tell_file_troubles(&mut self) {
        let mut waiting = std::mem::take(&mut self.file_troubles);
        waiting.retain(|trouble| {
            let server = trouble.server;
            let there = server.is_none_or(|id| self.session(id).is_some());
            there && (!trouble.told || self.file_card_up(server))
        });
        let mut servers: Vec<_> = waiting
            .iter()
            .filter(|trouble| !trouble.told)
            .map(|trouble| trouble.server)
            .collect();
        servers.sort();
        servers.dedup();
        for server in servers {
            let mut here = waiting.iter().filter(|trouble| trouble.server == server);
            let count = here.clone().count();
            let Some(first) = here.next().map(|trouble| &trouble.shown) else {
                continue;
            };
            let shown = match count {
                1 => first.clone(),
                _ if server.is_some() => format!("{count} files weren't sent. {first}"),
                _ => format!("{count} files weren't downloaded. {first}"),
            };
            // The names are for the card alone.
            let logged = format!("{count} files stopped");
            // One you closed doesn't keep the next from showing.
            let closed = !self.file_card_up(server);
            match server {
                Some(id) => {
                    if closed {
                        self.alerts.begin_in(id.0, Source::ChatUpload);
                    }
                    let name = self.server_to_name(id).map(str::to_owned);
                    self.alerts
                        .raise_typed_in(id.0, name, Source::ChatUpload, &shown, &logged);
                }
                None => {
                    if closed {
                        self.alerts.begin(Source::ChatDownload);
                    }
                    self.alerts
                        .raise_typed(Source::ChatDownload, &shown, &logged);
                }
            }
        }
        for trouble in &mut waiting {
            trouble.told = true;
        }
        self.file_troubles = waiting;
    }

    /// Whether the card about files that stopped, on a server or as downloads, is up.
    fn file_card_up(&self, server: Option<hub::SessionId>) -> bool {
        match server {
            Some(id) => self.alerts.shows_on(Some(id.0), Source::ChatUpload),
            None => self.alerts.shows_on(None, Source::ChatDownload),
        }
    }

    /// Whether the line of a file that is on Files could be posted now.
    pub(crate) fn chat_file_reaches(&self, file: &chat_files::Outgoing) -> bool {
        Self::file_target(self.server(), &file.to, file.channel).is_ok()
    }

    /// Where a sent file's line goes, or why it can't be posted.
    fn file_target(
        session: &ServerSession,
        to: &chat::Scope,
        channel: u64,
    ) -> Result<client::ChatTarget, &'static str> {
        if !session.connected || session.stopping {
            return Err("You weren't connected to the server.");
        }
        match to {
            chat::Scope::Channel if session.chat.here != channel => {
                Err("You left the channel it was for.")
            }
            chat::Scope::Channel => Ok(client::ChatTarget::Channel),
            chat::Scope::Server => Ok(client::ChatTarget::Server),
            chat::Scope::Private(key) => match Self::private_client(session, key) {
                Some(peer) => Ok(client::ChatTarget::Client(peer)),
                None => Err("They left the server."),
            },
            chat::Scope::Past(_) => Err("You left the channel it was for."),
        }
    }

    /// Posts a sent file's line in the conversation it was sent to, or says why it can't be.
    fn post_chat_file(
        &mut self,
        id: hub::SessionId,
        file: u64,
        to: &chat::Scope,
        channel: u64,
        text: &str,
    ) -> Result<(), &'static str> {
        let Some(session) = self.session(id) else {
            return Err("The server is gone.");
        };
        let target = Self::file_target(session, to, channel)?;
        let Some(tagged) = chat::outgoing(text) else {
            return Err("Its line came out empty.");
        };
        let Some(number) = self.session_mut(id).map(|session| session.chat.number()) else {
            return Err("The server is gone.");
        };
        if !self.send_to(
            id,
            client::Command::Chat(target, tagged.clone(), Some(number)),
        ) {
            return Err("The connection was busy.");
        }
        // Refused, the line lists the file again.
        let mut size = None;
        if let Some(session) = self.session_mut(id) {
            let now = Instant::now();
            let sent = session.files.files().iter().find(|out| out.id == file);
            size = sent.map(|out| out.size);
            session
                .chat
                .sent_file(number, to.clone(), &tagged, file, now);
        }
        if let Some(size) = size
            && !matches!(to, chat::Scope::Private(_))
        {
            self.recap_note(Metric::Files, 1);
            self.recap_note(Metric::FileBytes, size);
        }
        Ok(())
    }

    pub(super) fn chat_file_cancel(&mut self, file: u64) -> Task {
        if let Some(id) = self.active {
            let give_up = self.server_mut().files.cancel(file);
            let next = self.chat_files_next(id);
            return match give_up {
                Some(effect) => Task::batch([self.chat_file_effect(id, effect), next]),
                None => next,
            };
        }
        Task::none()
    }

    pub(super) fn chat_file_copy(&mut self, file: u64) -> Task {
        let files = self.server().files.files();
        if let Some(link) = files
            .iter()
            .find(|out| out.id == file)
            .and_then(|out| out.link())
        {
            return Task::Copy(link.to_owned());
        }
        Task::none()
    }

    /// Loads these previews of files sent in chat, each on a worker of its own.
    pub(crate) fn chat_preview_jobs(&self, jobs: Vec<chat_preview::Job>) -> Task {
        Task::batch(jobs.into_iter().map(|job| {
            let token = job.token.clone();
            Task::perform(chat_preview::fetch(job), move |result| {
                Message::ChatPreviewFetched(token, result)
            })
        }))
    }

    pub(super) fn chat_preview_fetched(
        &mut self,
        token: String,
        result: Result<chat_preview::Fetched, chat_preview::Failure>,
    ) -> Task {
        if let Err(failure) = &result {
            tracing::debug!(target: "flexspeak::chat", ?failure, "A chat file's preview didn't load");
        }
        let jobs = self.previews.fetched(&token, result, Instant::now());
        self.chat_preview_jobs(jobs)
    }

    /// Loads a preview that was given up on once more.
    pub(super) fn chat_preview_again(&mut self, shared: &chat_preview::Shared) -> Task {
        let jobs = self.previews.again(shared, Instant::now());
        self.chat_preview_jobs(jobs)
    }

    pub(super) fn chat_preview_open(&mut self, shared: &chat_preview::Shared) -> Task {
        if self.previews.open(shared) && !self.previews.offline {
            let token = shared.token.clone();
            return Task::perform(chat_preview::fetch_full(token.clone()), move |picture| {
                Message::ChatPreviewFull(token, picture)
            });
        }
        Task::none()
    }

    pub(super) fn chat_preview_copy(&mut self, token: String) -> Task {
        if let Some(chat_preview::Preview::Ready(ready)) = self.previews.preview(&token)
            && let chat_preview::Shown::Text { text, .. } = &ready.body
        {
            return Task::Copy(text.clone());
        }
        Task::none()
    }

    pub(super) fn chat_download(&mut self, shared: chat_preview::Shared) -> Task {
        self.alerts.begin(Source::ChatDownload);
        if self.previews.download(&shared) && !self.previews.offline {
            let token = shared.token;
            return Task::perform(chat_preview::open(token.clone()), move |grant| {
                Message::ChatDownloadOpened(token, grant)
            });
        }
        Task::none()
    }

    pub(super) fn chat_download_to(&mut self, token: String, path: Option<PathBuf>) -> Task {
        if let Some(path) = path.clone()
            && let Some((grant, stop)) = self.previews.save_to(&token, Some(path.clone()))
        {
            return Task::stream(move |emit| {
                let progress = |got: u64, total: u64| {
                    emit(Message::ChatDownloadProgress(token.clone(), got, total));
                };
                let saved = updater::block_on(async {
                    Ok(chat_preview::save(&token, grant, &path, &stop, &progress).await)
                });
                Message::ChatDownloaded(
                    token,
                    saved.unwrap_or_else(|why| Err(chat_preview::Failure::Broken(why))),
                )
            });
        }
        if path.is_none() {
            let _ = self.previews.save_to(&token, None);
        }
        Task::none()
    }

    pub(super) fn chat_downloaded(
        &mut self,
        token: String,
        result: Result<(), chat_preview::Failure>,
    ) -> Task {
        if let Err(failure) = &result {
            tracing::info!(target: "flexspeak::chat", ?failure, "A chat file's download failed");
        }
        let jobs = self.previews.saved(&token, result, Instant::now());
        self.chat_download_stopped(&token);
        self.chat_preview_jobs(jobs)
    }

    pub(super) fn chat_download_reveal(&mut self, token: String) -> Task {
        if let Some(path) = self
            .previews
            .download_of(&token)
            .and_then(|download| download.path.clone())
        {
            return Task::Reveal(path);
        }
        Task::none()
    }
}
