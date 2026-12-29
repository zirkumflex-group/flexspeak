//! Your list of servers: adding and changing them, the picture, nickname and identity each has, and
//! the identities themselves.

use std::path::PathBuf;
use std::time::Instant;

use super::chat_panel::linkable;
use crate::armed::{self, Armed};
use crate::{
    App, Message, ServerPasswordPrompt, Task, file_words, hub, identities, identity_app,
    onboarding, secret, server_icons, settings, ui,
};

/// The Add or Edit Server dialog's drafts. `index` is the server being edited; `None` adds one.
#[derive(Debug, Clone, Default)]
pub struct ServerEditor {
    pub index: Option<usize>,
    pub name: String,
    pub address: String,
    pub password: String,
    /// Keep the password in the settings file, sealed for this user (Windows only).
    pub remember: bool,
    /// The id of the identity to connect with; empty for Flexspeak's own.
    pub identity: String,
    /// What you are called there; empty for your usual nickname.
    pub nickname: String,
    /// Connects when Flexspeak opens.
    pub auto_connect: bool,
    /// Add Server shows more than the address.
    pub more: bool,
    /// What the last invitation pasted as the address filled in.
    pub link: onboarding::Link,
    /// The picture it has, as saved; empty for the usual one.
    pub icon: String,
    /// One chosen in this dialog, to be saved with it.
    pub picture: Option<server_icons::Tile>,
    /// The choice this dialog waits for. The answer to any other is too late: it was asked for
    /// in a dialog closed since, or before Remove.
    pub pick: u64,
    /// The system's file picker is open for it. A second one wouldn't open.
    pub picking: bool,
    /// The file chosen is still being read, and saving waits for it.
    pub reading: bool,
    pub error: Option<String>,
    /// Remove was pressed once; the second press removes the server.
    pub remove_armed: Armed,
    /// Saving also connects: the dialog is Add and Connect.
    pub connect: bool,
}

impl ServerEditor {
    /// Takes apart an invitation in the address field, and fills in what is still empty, or
    /// still as the invitation before it left it.
    fn take_link(&mut self) {
        let Some(link) = onboarding::link(&self.address) else {
            return;
        };
        let last = std::mem::replace(&mut self.link, link);
        self.address.clone_from(&self.link.address);
        if self.password.is_empty() || self.password == last.password {
            self.password.clone_from(&self.link.password);
        }
        if self.nickname.trim().is_empty() || self.nickname == last.nickname {
            self.nickname.clone_from(&self.link.nickname);
        }
    }

    /// Once the address leads to another computer, what the invitation filled in goes: nobody
    /// else is to be sent its password.
    fn leave_link(&mut self) {
        let from = &self.link.address;
        if from.is_empty() || onboarding::same_host(&self.address, from) {
            return;
        }
        let left = std::mem::take(&mut self.link);
        if self.password == left.password {
            self.password.clear();
        }
        if self.nickname == left.nickname {
            self.nickname.clear();
        }
    }

    /// Whether anything was set by hand, for a new server, that isn't as `saved` has it: following
    /// an invitation there would lose it. The `usual` identity is the one it opened with.
    fn differs_from(&self, saved: &settings::Server, usual: &str) -> bool {
        let typed = |value: &str, saved: &str| !value.trim().is_empty() && value.trim() != saved;
        typed(&self.name, &saved.name)
            || (typed(&self.nickname, &saved.nickname) && self.nickname != self.link.nickname)
            || (self.identity != usual && self.identity != saved.identity)
            || (self.auto_connect && !saved.auto_connect)
            || self.picture.is_some()
    }
}

impl App {
    /// Opens the Add or Edit Server dialog, over Settings or over whatever else is open. A new
    /// server's address can be typed at once.
    fn open_server_editor(&mut self, editor: ServerEditor) {
        (self.identities.note, self.teamspeak.note) = (None, None);
        self.ui.open = None;
        // One saved with Return would ask for the cursor again, as it had it to the last.
        for field in [
            &mut self.ui.server_name,
            &mut self.ui.server_nickname,
            &mut self.ui.server_password,
        ] {
            field.focused = false;
        }
        self.ui.server_address.focused = editor.index.is_none();
        self.server_editor = Some(editor);
    }

    pub(super) fn add_server(&mut self) {
        self.ui.servers_menu = None;
        if self.onboarding.is_none() {
            self.open_server_editor(ServerEditor {
                // From the list in Settings it only joins that list.
                connect: self.settings_page.is_none(),
                identity: self.usual_identity(),
                ..ServerEditor::default()
            });
        }
    }

    pub(super) fn edit_server(&mut self, index: usize) {
        self.ui.servers_menu = None;
        if let Some(server) = self.servers.get(index) {
            self.open_server_editor(ServerEditor {
                index: Some(index),
                name: server.name.clone(),
                address: server.address.clone(),
                password: self
                    .server_passwords
                    .get(server.address.trim())
                    .cloned()
                    .unwrap_or_default(),
                remember: !server.password.is_empty(),
                identity: server.identity.clone(),
                nickname: server.nickname.clone(),
                auto_connect: server.auto_connect,
                icon: server.icon.clone(),
                ..ServerEditor::default()
            });
        }
    }

    pub(super) fn edit_identity(&mut self, index: usize) -> Task {
        let task = self.update(Message::EditServer(index));
        if self.server_editor.is_some() && self.identity_changeable(index) {
            self.ui.open = Some(ui::settings::IDENTITY_LIST);
        }
        task
    }

    pub(super) fn server_address_typed(&mut self, value: String) {
        if let Some(editor) = &mut self.server_editor {
            let pasted = onboarding::pasted(&editor.address, &value);
            editor.address = value;
            editor.error = None;
            if pasted {
                editor.take_link();
            }
            editor.leave_link();
        }
    }

    /// Adds or updates the dialog's server and saves the list. Connects there when the dialog was
    /// Add and Connect, also to a server that is in the list already.
    pub(super) fn submit_server(&mut self) -> Task {
        // An invitation that was typed is taken apart only now, as it is whole.
        if let Some(open) = &mut self.server_editor {
            open.take_link();
        }
        let Some(editor) = self.server_editor.clone().filter(|open| !open.reading) else {
            return Task::none();
        };
        let normalized = onboarding::normalize_address(&editor.address);
        let address = normalized.clone().unwrap_or_default();
        let same = |server: &settings::Server| onboarding::address_key(&server.address) == address;
        let old = editor.index.and_then(|index| self.servers.get(index));
        // While you are on it, its address and password stay.
        let used = old.filter(|server| self.session_at(&server.address).is_some());
        let known = self.saved_index(&address).filter(|_| normalized.is_ok());
        if editor.connect
            && let Some(index) = known
        {
            if editor.differs_from(&self.servers[index], &self.usual_identity()) {
                if let Some(open) = &mut self.server_editor {
                    open.error = Some(
                        "This server is saved already. Change it with its pencil in the list."
                            .into(),
                    );
                }
                return Task::none();
            }
            let session = self.session_at(&self.servers[index].address);
            if session.is_some_and(|session| session.stopping) {
                if let Some(open) = &mut self.server_editor {
                    open.error = Some("Still disconnecting there. Try again in a moment.".into());
                }
                return Task::none();
            }
            self.server_editor = None;
            let invited = editor.link.address == address;
            let channel = editor.link.channel.filter(|_| invited);
            let channel = channel.map(|channel| channel.id);
            return self.follow_invitation(index, channel, editor.password, editor.remember);
        }
        let error = if let Err(error) = normalized {
            Some(error)
        } else if used.is_some_and(|server| !same(server)) {
            Some("Disconnect before changing this server's address.")
        } else if self
            .servers
            .iter()
            .enumerate()
            .any(|(i, server)| Some(i) != editor.index && same(server))
        {
            Some("This server is already in the list.")
        } else if !editor.nickname.trim().is_empty() {
            onboarding::nickname_problem(&editor.nickname)
        } else {
            None
        };
        if let Some(error) = error {
            if let Some(open) = &mut self.server_editor {
                open.error = Some(error.into());
            }
            return Task::none();
        }
        let icon = match &editor.picture {
            None => editor.icon,
            Some(tile) => match self.server_icons.keep(tile) {
                Ok(icon) => icon,
                Err(error) => {
                    if let Some(open) = &mut self.server_editor {
                        let why = file_words::why_any(&error);
                        open.error = Some(format!("The picture wasn't saved: {why}."));
                    }
                    return Task::none();
                }
            },
        };
        let name = editor.name.trim().to_owned();
        let nickname = editor.nickname.trim().to_owned();
        let in_use = used.is_some();
        // What you are called and who you are there now, to tell the server what of it changes.
        let you = used.map(|server| (self.nickname_on(server).to_owned(), server.identity.clone()));
        let server = if let Some(used) = used {
            let known = editor
                .index
                .is_some_and(|index| self.identity_changeable(index));
            let identity = if known {
                editor.identity.clone()
            } else {
                used.identity.clone()
            };
            settings::Server {
                name,
                icon,
                nickname,
                auto_connect: editor.auto_connect,
                new_there: identity_app::new_there_as(used, &identity),
                identity,
                ..used.clone()
            }
        } else {
            let password = if editor.remember && !editor.password.is_empty() {
                secret::protect(&editor.password).unwrap_or_default()
            } else {
                String::new()
            };
            // A channel belongs to its server, and so does what it calls itself: another address
            // starts without them.
            let there = old.filter(|server| same(server));
            settings::Server {
                name,
                address: address.clone(),
                auto_connect: editor.auto_connect,
                password,
                default_channel: there
                    .and_then(|server| server.default_channel.clone())
                    .or_else(|| {
                        let invited = editor.link.address == address;
                        editor.link.channel.clone().filter(|_| invited)
                    }),
                new_there: there
                    .is_some_and(|server| identity_app::new_there_as(server, &editor.identity)),
                identity: editor.identity,
                nickname,
                own_name: there.map_or_else(String::new, |server| server.own_name.clone()),
                icon,
                large_chat: old.is_some_and(|server| server.large_chat),
            }
        };
        let mut servers = self.servers.clone();
        let mut moved = None;
        let index = match editor.index {
            Some(index) if index < servers.len() => {
                let old = std::mem::replace(&mut servers[index], server);
                if !in_use && old.address.trim() != address {
                    self.server_passwords.remove(old.address.trim());
                    moved = Some((old.address, address.clone()));
                }
                index
            }
            _ => {
                servers.push(server);
                servers.len() - 1
            }
        };
        if in_use {
            // The password it was entered with stays as it is.
        } else if editor.password.is_empty() {
            self.server_passwords.remove(&address);
        } else {
            self.server_passwords.insert(address, editor.password);
        }
        self.set_servers(servers);
        if let Some((from, to)) = moved {
            self.whisper_server_moved(&from, &to);
        }
        if let Some((called, identity)) = you {
            self.nickname_changed_on(index, &called);
            self.identity_changed_on(index, &identity);
        }
        self.server_editor = None;
        if editor.connect {
            return self.update(Message::Connect(index));
        }
        Task::none()
    }

    /// Removes the dialog's server, unless it is in use.
    pub(super) fn remove_server(&mut self) {
        let Some(index) = self.server_editor.as_ref().and_then(|editor| editor.index) else {
            return;
        };
        if self.server_in_use(index) {
            return;
        }
        // The first press only asks.
        if let Some(editor) = &mut self.server_editor
            && !editor.remove_armed.press(Instant::now())
        {
            return;
        }
        let mut servers = self.servers.clone();
        let removed = servers.remove(index);
        self.server_passwords.remove(removed.address.trim());
        self.set_servers(servers);
        self.server_editor = None;
    }

    pub(super) fn pick_server_icon(&mut self) -> Task {
        let editor = self.server_editor.as_mut();
        if let Some(editor) = editor.filter(|editor| !editor.picking) {
            self.icon_picks += 1;
            (editor.pick, editor.picking) = (self.icon_picks, true);
            return Task::PickServerIcon(editor.pick);
        }
        Task::none()
    }

    pub(super) fn server_icon_file(&mut self, pick: u64, path: Option<PathBuf>) -> Task {
        let editor = self.server_editor.as_mut();
        if let Some(editor) = editor.filter(|editor| editor.pick == pick) {
            editor.picking = false;
            if let Some(path) = path {
                editor.reading = true;
                return Task::Perform(Box::new(move || {
                    Message::ServerIconRead(pick, server_icons::read(&path))
                }));
            }
        }
        Task::none()
    }

    pub(super) fn server_icon_read(&mut self, pick: u64, read: Result<server_icons::Tile, String>) {
        let editor = self.server_editor.as_mut();
        if let Some(editor) = editor.filter(|editor| editor.pick == pick) {
            (editor.picking, editor.reading) = (false, false);
            editor.error = match read {
                Ok(tile) => {
                    editor.picture = Some(tile);
                    None
                }
                Err(error) => Some(error),
            };
        }
    }

    /// Whether the server on screen is a saved one, which can keep a default channel.
    pub(crate) fn server_saved(&self) -> bool {
        let address = self.server().address.trim();
        self.servers
            .iter()
            .any(|server| server.address.trim() == address)
    }

    /// Remembers or forgets the password of the saved server at `address`, as the user chose.
    pub(super) fn remember_password(&mut self, address: &str, password: Option<&str>) {
        let sealed = password
            .filter(|password| !password.is_empty())
            .and_then(secret::protect)
            .unwrap_or_default();
        let mut servers = self.servers.clone();
        let Some(server) = servers
            .iter_mut()
            .find(|server| server.address.trim() == address.trim())
        else {
            return;
        };
        if server.password != sealed {
            server.password = sealed;
            self.set_servers(servers);
        }
    }

    /// Uses `servers` and saves only the list, leaving other unsaved edits alone.
    pub(crate) fn set_servers(&mut self, servers: Vec<settings::Server>) {
        self.servers = servers.clone();
        self.name_sessions();
        if self.idle() {
            let first = servers.first().map(|server| server.address.clone());
            self.address = first.unwrap_or_default();
        }
        self.save_preference(
            |saved| saved.servers = servers,
            "The server list applies for now but was not saved",
        );
    }

    /// The dialogs know their server by its place in the list, and a list that arrives from
    /// another computer may have it elsewhere, or not at all: Edit Server then adds it.
    pub(super) fn follow_servers(&mut self, new: &[settings::Server]) {
        let servers = &self.servers;
        let place = |index: usize| {
            let address = onboarding::address_key(&servers.get(index)?.address);
            new.iter()
                .position(|server| onboarding::address_key(&server.address) == address)
        };
        if let Some(editor) = &mut self.server_editor {
            editor.index = editor.index.and_then(place);
        }
        self.server_password_prompts = std::mem::take(&mut self.server_password_prompts)
            .into_iter()
            .filter_map(|prompt| {
                let index = place(prompt.index)?;
                Some(ServerPasswordPrompt { index, ..prompt })
            })
            .collect();
    }

    /// Where the saved server with this address is in the list, however it is spelled.
    pub(crate) fn saved_index(&self, address: &str) -> Option<usize> {
        let address = onboarding::address_key(address);
        let mut servers = self.servers.iter();
        servers.position(|server| onboarding::address_key(&server.address) == address)
    }

    pub(crate) fn saved_at(&self, address: &str) -> Option<&settings::Server> {
        self.servers.get(self.saved_index(address)?)
    }

    /// Whether the server at `index` is in use: then its address and password stay as they are,
    /// and it can't be removed.
    pub(crate) fn server_in_use(&self, index: usize) -> bool {
        self.servers
            .get(index)
            .is_some_and(|server| self.session_at(&server.address).is_some())
    }

    /// The channel the server on screen joins on connecting, when it is a saved server with one.
    pub(crate) fn default_channel(&self) -> Option<u64> {
        let address = self.server().address.trim();
        self.servers
            .iter()
            .find(|server| server.address.trim() == address)
            .and_then(|server| server.default_channel.as_ref())
            .map(|channel| channel.id)
    }

    pub(super) fn choose_default_channel(&mut self, channel: Option<u64>) {
        let address = self.server().address.trim().to_owned();
        let chosen = channel.and_then(|id| {
            self.server()
                .state
                .channels
                .iter()
                .find(|channel| channel.id == id && channel.spacer().is_none())
                .map(|channel| settings::DefaultChannel {
                    id,
                    name: channel.name.clone(),
                })
        });
        let mut servers = self.servers.clone();
        if let Some(server) = servers
            .iter_mut()
            .find(|server| server.address.trim() == address)
            && server.default_channel != chosen
        {
            server.default_channel = chosen;
            self.set_servers(servers);
        }
    }

    /// Your nickname, without a change to it that is still being typed or can't be kept.
    pub(super) fn usual_nickname(&self) -> &str {
        let unfinished =
            self.nickname_edited() && (self.ui.nickname.focused || self.nickname_error.is_some());
        match &self.saved {
            Some(saved) if unfinished => saved.nickname.trim(),
            _ => self.nickname.trim(),
        }
    }

    /// What you are called on this server: its own nickname for you, or the usual one.
    pub(super) fn nickname_on<'a>(&'a self, server: &'a settings::Server) -> &'a str {
        server.own_nickname().unwrap_or(self.usual_nickname())
    }

    /// Goes by the nickname the server at `index` has for you now, if you were `called`
    /// something else there before.
    fn nickname_changed_on(&mut self, index: usize, called: &str) {
        let Some(server) = self.servers.get(index) else {
            return;
        };
        let name = self.nickname_on(server);
        if name == called {
            return;
        }
        let name = name.to_owned();
        if let Some(id) = self.session_at(&server.address).map(|session| session.id) {
            self.rename_on(id, &name);
        }
    }

    /// Gives the servers you are on the names they are saved under now, whether changed here or
    /// on another computer.
    pub(super) fn name_sessions(&mut self) {
        if self.loopback {
            return;
        }
        for session in &mut self.sessions {
            let address = onboarding::address_key(&session.address);
            let same =
                |server: &&settings::Server| onboarding::address_key(&server.address) == address;
            if let Some(server) = self.servers.iter().find(same) {
                session.name.clone_from(&server.name);
            }
        }
    }

    /// Notes what a server calls itself, to know it by while you aren't on it.
    pub(super) fn note_own_name(&mut self, id: hub::SessionId) {
        let Some(session) = self.session(id).filter(|_| !self.loopback) else {
            return;
        };
        let own = session.state.server.chars().filter(|c| !c.is_control());
        let own = own.take(64).collect::<String>().trim().to_owned();
        let address = session.address.trim();
        let known =
            |server: &settings::Server| server.address.trim() != address || server.own_name == own;
        if own.is_empty() || self.servers.iter().all(known) {
            return;
        }
        let mut servers = self.servers.clone();
        for server in &mut servers {
            if server.address.trim() == address {
                server.own_name.clone_from(&own);
            }
        }
        self.set_servers(servers);
    }

    /// The nickname typed in Settings differs from the saved one.
    pub(super) fn nickname_edited(&self) -> bool {
        self.onboarding.is_none()
            && self
                .saved
                .as_ref()
                .is_some_and(|saved| saved.nickname != self.nickname.trim())
    }

    /// Saves the nickname typed in Settings and goes by it on the servers you are on, or says
    /// under its field why it can't be kept.
    pub(super) fn commit_nickname(&mut self) {
        if !self.nickname_edited() {
            self.nickname_error = None;
            return;
        }
        let nickname = self.nickname.trim().to_owned();
        if let Some(problem) = onboarding::nickname_problem(&nickname) {
            self.nickname_error = Some(problem.into());
            return;
        }
        self.nickname_error = None;
        self.save_preference(
            |saved| saved.nickname = nickname,
            "Your nickname applies for now but was not saved",
        );
        self.rename_on_servers();
    }

    /// The identity a server being added starts with: the one most saved servers use, or
    /// Flexspeak's own.
    pub(crate) fn usual_identity(&self) -> String {
        settings::usual_identity(&self.servers)
    }

    /// Whether who you are on the server at `index` can be changed now: not while you are on
    /// your way there for the first time, which isn't started over.
    pub(crate) fn identity_changeable(&self, index: usize) -> bool {
        let session = (self.servers.get(index)).and_then(|server| self.session_at(&server.address));
        session
            .is_none_or(|session| !session.stopping && (session.connected || session.reconnecting))
    }

    /// Goes back to the server at `index` as whom it has saved now, if you `were` somebody else
    /// there before.
    fn identity_changed_on(&mut self, index: usize, were: &str) {
        let Some(server) = self
            .servers
            .get(index)
            .filter(|server| server.identity != were)
        else {
            return;
        };
        let identity = server.identity.clone();
        if let Some(id) = self.session_at(&server.address).map(|session| session.id) {
            self.change_identity(id, &identity);
        }
    }

    /// The names of the saved servers that connect with this identity.
    pub(crate) fn servers_with_identity(&self, id: &str) -> Vec<&str> {
        self.servers
            .iter()
            .filter(|server| server.identity == id)
            .map(settings::Server::title)
            .collect()
    }

    /// Reads identities from TeamSpeak's settings here, or from files it exported, and keeps
    /// them. It waits for the disk, and up to a second for TeamSpeak, on a worker thread.
    pub(crate) fn import_identities(&mut self, files: Option<Vec<PathBuf>>) -> Task {
        let Some(folder) = self.identities.folder.clone() else {
            return Task::none();
        };
        if std::mem::replace(&mut self.identities.importing, true) {
            return Task::none();
        }
        self.identities.note = None;
        self.identities.removing = None;
        let databases = self.identities.teamspeak.clone();
        // Chosen for one server, it is to be the one TeamSpeak uses on that.
        let server = self.server_editor.as_ref().filter(|_| files.is_none());
        let address = server.map(|editor| onboarding::address_key(&editor.address));
        Task::Perform(Box::new(move || {
            let found = match &files {
                Some(files) => identities::from_files(files),
                None => identities::from_databases(&databases),
            };
            let result = found.and_then(|found| identities::keep(&folder, found));
            let result = result.map(|mut imported| {
                if let Some(address) = &address {
                    imported.usual = identity_app::yours_at(&databases, &imported, address);
                }
                imported
            });
            Message::IdentitiesImported(
                result.map_err(|error| file_words::sentence(&error)),
                identities::list(&folder),
            )
        }))
    }

    pub(super) fn identities_imported(
        &mut self,
        result: Result<identities::Imported, String>,
        kept: Vec<identities::Kept>,
    ) {
        self.identities.importing = false;
        self.identities.kept = kept;
        let count = |n: usize| {
            if n == 1 {
                "1 identity".to_owned()
            } else {
                format!("{n} identities")
            }
        };
        let note = Some(match &result {
            Ok(imported) => {
                tracing::info!(
                    added = imported.added.len(),
                    known = imported.known.len(),
                    "TeamSpeak identities imported"
                );
                match (imported.added.len(), imported.known.len()) {
                    (0, 0) => Err(identities::NONE_THERE.into()),
                    (0, known) => Ok(format!("Nothing new. {} already here.", count(known))),
                    (added, _) => Ok(format!("{} added.", count(added))),
                }
            }
            Err(error) => Err(error.clone()),
        });
        // In setup they come with everything else, whose card says how it went.
        if self.onboarding.is_some() {
            self.teamspeak.identities = note;
        } else {
            self.identities.note = note;
        }
        let imported = result.unwrap_or_default();
        self.identities.items.extend(imported.items);
        if self.onboarding.is_some() {
            self.setup.brought.extend(imported.added);
        }
        // Asked for while choosing one: the one TeamSpeak would use is chosen, to be changed.
        // In setup only for servers that are new: one saved before knows you as you are there.
        if let Some(usual) = imported.usual {
            if let Some(editor) = &mut self.server_editor {
                if editor.identity.is_empty() {
                    editor.identity = usual;
                }
            } else if self.onboarding.is_some() {
                self.setup.usual = Some(usual);
            }
        }
        self.relink();
    }

    /// Forgets an identity no saved server uses, on the second press.
    pub(super) fn remove_identity(&mut self, id: String) {
        if !self.servers_with_identity(&id).is_empty() {
            return;
        }
        if !armed::press_for(&mut self.identities.removing, &id, Instant::now()) {
            return;
        }
        self.identities.removing = None;
        self.identities.note = self
            .drop_identity(&id)
            .err()
            .map(|error| Err(file_words::sentence(&error)));
    }

    /// Removes an identity from this computer, with what points to it.
    pub(crate) fn drop_identity(&mut self, id: &str) -> anyhow::Result<()> {
        let Some(folder) = self.identities.folder.clone() else {
            return Ok(());
        };
        let removed = identities::remove(&folder, id);
        self.identities.kept = identities::list(&folder);
        self.identities.items.retain(|_, kept| kept != id);
        self.setup.usual.take_if(|usual| usual == id);
        self.relink();
        removed
    }

    /// Offers the account the identities as they are now, if it was offered them before.
    pub(crate) fn relink(&mut self) {
        if !self.monster.found.is_empty() {
            let found = linkable(&self.nickname, &self.identities.kept);
            self.monster.found(found);
        }
    }
}
