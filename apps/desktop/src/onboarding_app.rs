//! Setup on the app's side: which steps it has, what it has gathered so far, and how that is
//! saved, or put back when a repeated setup is cancelled.

use std::collections::HashMap;

use crate::onboarding::{self, Step, address_key, nickname_problem};
use crate::settings::Synced;
use crate::settings_sync::{Answer, Effect, SettingsSync};
use crate::{App, Tab, Task, audio_processing, secret, settings, transmission};

/// What signing in before the rest of setup brought.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum FromAccount {
    #[default]
    NotAsked,
    Reading,
    /// The account's settings are this computer's now, with this many servers.
    Came(usize),
    /// Nothing was ever saved in it.
    Empty,
    /// The server didn't say. The two compare notes once it does.
    Failed,
}

/// What setup holds until it is over.
#[derive(Debug, Default)]
pub struct Setup {
    /// The servers there were as it began, none on a first run. Every save builds on these, so a
    /// later one replaces what an earlier one of the same setup added.
    pub servers: Vec<settings::Server>,
    /// Everything that was saved then, to put back on Cancel. `None` on a first run.
    pub before: Option<settings::Settings>,
    /// The servers' passwords known then, by address.
    pub passwords: HashMap<String, String>,
    /// Permissions is one of its steps.
    pub permissions: bool,
    /// That step has been on screen, so going back shows it again.
    permissions_seen: bool,
    /// The account comes before the rest: somebody who has one starts from what is in it.
    account_first: bool,
    pub from_account: FromAccount,
    /// The identity TeamSpeak uses where no other is chosen, after an import: for the servers
    /// setup adds.
    pub usual: Option<String>,
    /// The identities brought over since it began, by id.
    pub brought: Vec<String>,
    /// It began signed in to an account.
    signed_in: bool,
    /// Whether to remember the password, once that was ticked or unticked. Until then it stays
    /// as the server has it.
    pub remember: Option<bool>,
    /// What the last invitation pasted as the address filled in.
    pub link: onboarding::Link,
}

impl App {
    /// Starts the first run: nothing is saved here yet.
    pub(crate) fn begin_setup(&mut self) {
        // There is no file yet, so nobody has chosen these. What comes over from TeamSpeak and
        // setup's own steps come after.
        self.audio_processing = audio_processing::Settings::first_run();
        self.transmission = transmission::Settings::first_run();
        self.even_out_voices = true;
        self.sync_listening();
        self.saved = None;
        self.nickname.clear();
        self.address.clear();
        self.password.clear();
        self.servers.clear();
        self.server_editor = None;
        self.close_settings();
        self.open_setup(Setup::default());
    }

    /// Runs setup again over what is saved.
    pub(crate) fn redo_setup(&mut self) {
        if !self.idle() || self.onboarding.is_some() {
            return;
        }
        // Saves what a slider held back, so that Cancel puts it back too.
        self.close_settings();
        self.redoing_setup = true;
        self.open_setup(Setup {
            servers: self.servers.clone(),
            before: self.saved.clone(),
            passwords: self.server_passwords.clone(),
            signed_in: self.monster.session.is_some(),
            ..Setup::default()
        });
        // The servers there are stay as they are, and the field is for one more.
        self.address.clear();
        self.password.clear();
    }

    fn open_setup(&mut self, setup: Setup) {
        self.setup = setup;
        self.setup.permissions = self.permissions_needed();
        self.onboarding = Some(Step::Start);
        self.ui.nickname.focused = true;
        self.onboarding_error = None;
        self.find_teamspeak();
        self.forget_teamspeak();
        self.tab = Tab::Home;
        self.sync_page_visibility();
    }

    /// The steps of the setup that is open, in order. The one on screen is always among them.
    pub(crate) fn setup_steps(&self) -> Vec<Step> {
        let has = |step: &Step| match step {
            _ if self.onboarding == Some(*step) => true,
            Step::Permissions => self.setup.permissions,
            // A build without a backend has nowhere to sign in to.
            Step::Account => self.monster.online(),
            _ => true,
        };
        let mut steps: Vec<Step> = Step::ALL.into_iter().filter(has).collect();
        if self.setup.account_first && steps.last() == Some(&Step::Account) {
            steps.rotate_right(1);
        }
        steps
    }

    /// Whether the account came before the rest of this setup.
    pub(crate) fn setup_account_first(&self) -> bool {
        self.setup.account_first
    }

    /// Whether signing in is on screen in front of the rest of setup, and hasn't happened yet.
    /// Going back is going on without it.
    pub(crate) fn setup_signing_in_first(&self) -> bool {
        self.setup.account_first
            && self.onboarding == Some(Step::Account)
            && self.monster.session.is_none()
    }

    /// Whether setup can start from an account: on a first run that hasn't gone past its first
    /// step.
    pub(crate) fn setup_offers_sign_in(&self) -> bool {
        self.onboarding == Some(Step::Start)
            && !self.redoing_setup
            && self.saved.is_none()
            && self.monster.online()
            && self.monster.session.is_none()
    }

    /// Signs in before anything else, for somebody who has an account already.
    pub(crate) fn setup_sign_in(&mut self) -> Task {
        if !self.setup_offers_sign_in() || self.taking_over() {
            return Task::none();
        }
        self.onboarding_error = None;
        self.setup.account_first = true;
        self.show_setup_step(Step::Account);
        self.connect_backend()
    }

    /// Whether this computer has no settings yet, so that those of the account signed in to are
    /// taken as they are.
    pub(crate) fn setup_starts_from_account(&self) -> bool {
        self.setup.account_first && self.saved.is_none()
    }

    /// Asks the account signed in to for its settings, which are to be this computer's: it has
    /// none of its own yet.
    pub(crate) fn read_account_settings(&mut self) -> Task {
        self.setup.from_account = FromAccount::Reading;
        self.settings_sync_request(Effect::Fetch)
    }

    /// The same again, after they couldn't be read.
    pub(crate) fn setup_read_account(&mut self) -> Task {
        if self.setup.from_account != FromAccount::Failed || !self.setup_starts_from_account() {
            return Task::none();
        }
        self.read_account_settings()
    }

    /// The account's settings came, before setup has saved any here: they are this computer's
    /// from now on. The rest of setup goes on from them.
    pub(crate) fn account_settings_read(&mut self, answer: Answer) {
        let Answer::Fetched(generation, copy) = answer else {
            return;
        };
        let asked = self.setup.from_account == FromAccount::Reading;
        if !asked || generation != self.settings_sync.generation() {
            return;
        }
        self.setup.from_account = match copy {
            Ok(Some(copy)) => self.take_account_settings(&copy),
            Ok(None) => FromAccount::Empty,
            Err(problem) => {
                tracing::warn!("The account's settings can't be read: {}", problem.message);
                FromAccount::Failed
            }
        };
    }

    fn take_account_settings(&mut self, copy: &crate::backend_api::SyncedSettings) -> FromAccount {
        let mut settings = self.edited_settings();
        Synced::read(&copy.data).apply(&mut settings);
        settings.settings_sync_version = copy.version;
        // Saved by a version that knew less, or for somebody without a name: setup asks for it.
        if settings.validate().is_err() {
            return FromAccount::Empty;
        }
        if let Err(error) = self.write_settings_now(&settings) {
            tracing::warn!("The account's settings can't be saved: {error:#}");
            return FromAccount::Failed;
        }
        let servers = settings.servers.len();
        tracing::info!(servers, "setup goes on from the account's settings");
        self.apply_settings(settings);
        self.settings_sync = SettingsSync::new(copy.version);
        self.keep_backend_session(self.monster.session.clone());
        self.setup.servers.clone_from(&self.servers);
        self.setup.passwords.clone_from(&self.server_passwords);
        self.address.clear();
        FromAccount::Came(servers)
    }

    /// The step after or before this one. Permissions is looked at again where it would come up,
    /// as what the system allows may have changed since setup began.
    fn step_beside(&mut self, step: Step, forward: bool) -> Option<Step> {
        if matches!((step, forward), (Step::Start, true) | (Step::Audio, false)) {
            self.setup.permissions = self.permissions_needed() || self.setup.permissions_seen;
        }
        let steps = self.setup_steps();
        if forward {
            step.next(&steps)
        } else {
            step.previous(&steps)
        }
    }

    /// Shows a setup step with its first field taking the keyboard.
    fn show_setup_step(&mut self, step: Step) {
        self.onboarding = Some(step);
        self.setup.permissions_seen |= step == Step::Permissions;
        self.refresh_visible_permissions();
        self.ui.nickname.focused = step == Step::Start && self.nickname.trim().is_empty();
        self.ui.address.focused = false;
    }

    /// Return in the nickname's field: on to the server's, unless there is one already.
    pub(crate) fn setup_name_entered(&mut self) -> Task {
        let named = nickname_problem(&self.nickname).is_none();
        if named && self.address.trim().is_empty() && self.setup_servers().is_empty() {
            self.ui.nickname.focused = false;
            self.ui.address.focused = true;
            return Task::none();
        }
        self.setup_next()
    }

    /// Whether the problem on setup's first step is with the nickname, and not with the server.
    pub(crate) fn setup_name_refused(&self) -> bool {
        self.onboarding_error.is_some() && nickname_problem(&self.nickname).is_some()
    }

    pub(crate) fn setup_next(&mut self) -> Task {
        self.end_recording();
        if !self.idle() || self.permissions.pending.is_some() || self.taking_over() {
            return Task::none();
        }
        let Some(step) = self.onboarding else {
            return Task::none();
        };
        if step == Step::Start {
            self.take_setup_link();
        }
        if let Err(error) = step.validate(&self.nickname, &self.address) {
            self.onboarding_error = Some(error.into());
            let name = self.setup_name_refused();
            self.ui.nickname.focused = name;
            self.ui.address.focused = !name;
            return Task::none();
        }
        self.onboarding_error = None;
        if step == Step::Start
            && let Ok(address) = onboarding::normalize_address(&self.address)
        {
            self.address = address;
        }
        match self.step_beside(step, true) {
            // Setup is saved on the way in, so leaving the account step, signed in or not, only
            // closes setup.
            Some(Step::Account) => {
                if self.save_setup() {
                    self.show_setup_step(Step::Account);
                    return self.connect_backend();
                }
            }
            Some(next) => self.show_setup_step(next),
            None => {
                if step == Step::Account || self.save_setup() {
                    self.close_setup();
                }
            }
        }
        Task::none()
    }

    pub(crate) fn setup_back(&mut self) {
        self.end_recording();
        if !self.idle() || self.permissions.pending.is_some() {
            return;
        }
        let Some(step) = self.onboarding else {
            return;
        };
        let previous = if self.setup_signing_in_first() {
            self.setup.account_first = false;
            Some(Step::Start)
        } else {
            self.step_beside(step, false)
        };
        if let Some(previous) = previous {
            self.onboarding_error = None;
            self.show_setup_step(previous);
        }
    }

    /// Saves what setup collected; false if it couldn't, with the problem already shown.
    pub(crate) fn save_setup(&mut self) -> bool {
        // Saving goes back to the first server of the list, which needn't be the one this is
        // about, and setup may save again.
        let (address, password) = (self.address.clone(), self.password.clone());
        if !self.save_settings() {
            return false;
        }
        self.server_passwords.clone_from(&self.setup.passwords);
        if let Some(server) = self.saved_at(&address) {
            let server = server.address.trim().to_owned();
            if password.is_empty() {
                self.server_passwords.remove(&server);
            } else {
                self.server_passwords.insert(server, password.clone());
            }
        }
        (self.address, self.password) = (address, password);
        // Nothing could be kept when somebody signed in before this was the first to be saved.
        #[cfg(windows)]
        if self.monster.session.is_some()
            && (self.saved.as_ref()).is_some_and(|saved| saved.backend_session.is_none())
        {
            self.keep_backend_session(self.monster.session.clone());
        }
        true
    }

    /// Leaves setup for the home screen, which starts from the first server.
    pub(crate) fn close_setup(&mut self) {
        if let Some(first) = self.servers.first()
            && self.address != first.address
        {
            self.address = first.address.clone();
            self.password.clear();
        }
        self.leave_setup();
    }

    fn leave_setup(&mut self) {
        self.onboarding = None;
        self.onboarding_error = None;
        self.redoing_setup = false;
        self.setup = Setup::default();
        self.forget_teamspeak();
        self.tab = Tab::Home;
        self.sync_page_visibility();
    }

    /// Leaves a repeated setup with everything as it was when it began, also what setup has
    /// saved since.
    pub(crate) fn cancel_setup(&mut self) {
        if !self.redoing_setup
            || !self.idle()
            || self.permissions.pending.is_some()
            || self.taking_over()
        {
            return;
        }
        self.end_recording();
        // What was changed in the file by hand meanwhile isn't setup's either.
        self.read_edits();
        if let Some(mut before) = self.setup.before.take() {
            if let Some(now) = self.saved.clone() {
                // None of these is setup's: the sign-in and what the account has, the window and
                // its text size, and questions answered beside it.
                before.backend_session = now.backend_session;
                before.settings_sync_version = now.settings_sync_version;
                before.window = now.window;
                before.interface_size = now.interface_size;
                before.close_button = now.close_button;
                before.problem_reports = now.problem_reports;
                before.skip_install_prompt = now.skip_install_prompt;
            }
            self.server_passwords = std::mem::take(&mut self.setup.passwords);
            if self.saved.as_ref() != Some(&before) {
                self.save_preference(
                    |saved| saved.clone_from(&before),
                    "Your settings are back as they were, but that was not saved",
                );
            }
            self.apply_settings(before);
        } else {
            // The settings file can't be read, so there is nothing to go back to but the keys.
            self.keybind_draft = self.keybinds.clone();
        }
        // Signing in meanwhile offered to link them, so then they stay.
        if self.setup.signed_in || self.monster.session.is_none() {
            self.take_back_identities();
        }
        self.password.clear();
        // The microphone test listened for the keys chosen in setup.
        self.give_back_shortcuts();
        self.leave_setup();
    }

    /// Removes the identities this setup brought over. TeamSpeak has them still.
    fn take_back_identities(&mut self) {
        for id in std::mem::take(&mut self.setup.brought) {
            if self.servers_with_identity(&id).is_empty()
                && let Err(error) = self.drop_identity(&id)
            {
                tracing::warn!("An identity can't be taken back: {error:#}");
            }
        }
    }

    /// Settings from the account arrived while setup was open. It goes on from those, and Cancel
    /// takes back only what setup itself did.
    pub(crate) fn rebase_setup(&mut self, change: impl FnOnce(&mut settings::Settings)) {
        if self.onboarding.is_none() {
            return;
        }
        self.setup.servers.clone_from(&self.servers);
        match &mut self.setup.before {
            Some(before) => change(before),
            None => self.setup.passwords.clone_from(&self.server_passwords),
        }
    }

    /// Takes the address typed or pasted on the first step. A password belongs to one server, so
    /// another address starts with its own, if it has one that is known.
    pub(crate) fn enter_setup_address(&mut self, address: String) {
        let pasted = onboarding::pasted(&self.address, &address);
        if self.address != address {
            self.address = address;
            self.password = self.known_password();
            self.setup.remember = None;
        }
        if pasted {
            self.take_setup_link();
        }
    }

    /// Takes apart an invitation in the address field, and fills in what is still empty.
    fn take_setup_link(&mut self) {
        let Some(link) = onboarding::link(&self.address) else {
            return;
        };
        self.address.clone_from(&link.address);
        if self.password.is_empty() {
            self.password.clone_from(&link.password);
        }
        if self.nickname.trim().is_empty() {
            self.nickname.clone_from(&link.nickname);
        }
        self.setup.link = link;
    }

    /// Whether the first step has a password to show: one that came with an invitation, or is
    /// known for the server typed there. Any other server asks for its own.
    pub(crate) fn setup_knows_password(&self) -> bool {
        let link = &self.setup.link;
        !self.password.is_empty()
            || !link.password.is_empty() && link.address == address_key(&self.address)
    }

    /// The password known for the address on the first step, from before setup.
    fn known_password(&self) -> String {
        self.server_before(&self.address)
            .and_then(|server| self.setup.passwords.get(server.address.trim()))
            .cloned()
            .unwrap_or_default()
    }

    /// The server with this address that was saved before setup began, however it is spelled.
    pub(crate) fn server_before(&self, address: &str) -> Option<&settings::Server> {
        let address = address_key(address);
        let mut servers = self.setup.servers.iter();
        servers.find(|server| address_key(&server.address) == address)
    }

    /// Whether the password on the first step is going to be remembered.
    pub(crate) fn setup_remembers(&self) -> bool {
        self.setup.remember.unwrap_or_else(|| {
            self.server_before(&self.address)
                .is_some_and(|server| !server.password.is_empty())
        })
    }

    /// The first step's password as it is saved with that server: sealed, if it is remembered.
    fn sealed_in_setup(&self, server: &settings::Server) -> String {
        if !self.setup_remembers() {
            return String::new();
        }
        // Left alone it stays as it was, also one that can't be opened on this computer.
        if self.password == self.known_password() && !server.password.is_empty() {
            return server.password.clone();
        }
        Some(self.password.as_str())
            .filter(|password| !password.is_empty())
            .and_then(secret::protect)
            .unwrap_or_default()
    }

    /// The identity one of TeamSpeak's bookmarks uses, if that came over too.
    fn identity_of_bookmark(&self, address: &str) -> Option<&String> {
        let address = address_key(address);
        let (_, bookmark) = self
            .teamspeak
            .bookmarks()
            .iter()
            .find(|(_, bookmark)| bookmark.address == address)?;
        self.identities.of_bookmark(&bookmark.identity)
    }

    /// Who you are on the server typed on the first step: as it is saved, as when setup runs
    /// again, else as TeamSpeak has you there, else as on any other that is added.
    pub(crate) fn identity_in_setup(&self) -> String {
        if let Some(server) = self.server_before(&self.address) {
            return server.identity.clone();
        }
        let own = self.identity_of_bookmark(&self.address).cloned();
        own.unwrap_or_else(|| self.identity_of_added())
    }

    /// The identity a server setup adds starts with.
    fn identity_of_added(&self) -> String {
        let usual = self.setup.usual.clone();
        usual.unwrap_or_else(|| settings::usual_identity(&self.setup.servers))
    }

    /// The server list to save. Setup puts a new address at the front of the list it began with
    /// and TeamSpeak's bookmarks at its end. The servers saved before stay as they were, except
    /// for the one it is about, and a bookmark's name for one that had none.
    pub(crate) fn setup_servers(&self) -> Vec<settings::Server> {
        let address = self.address.trim();
        if self.onboarding.is_none() {
            return self.servers.clone();
        }
        let mut servers = self.setup.servers.clone();
        if !address.is_empty() && self.server_before(address).is_none() {
            servers.insert(0, settings::Server::new(address));
        }
        let (typed, added) = (self.identity_in_setup(), self.identity_of_added());
        let at = |servers: &[settings::Server], address: &str| {
            (servers.iter()).position(|server| address_key(&server.address) == address)
        };
        for (_, bookmark) in self.teamspeak.bookmarks() {
            match at(&servers, &bookmark.address) {
                Some(index) => {
                    let name = &mut servers[index].name;
                    if name.trim().is_empty() {
                        name.clone_from(&bookmark.name);
                    }
                }
                None => {
                    let own = self.identities.of_bookmark(&bookmark.identity);
                    servers.push(settings::Server {
                        name: bookmark.name.clone(),
                        identity: own.unwrap_or(&added).clone(),
                        ..settings::Server::new(&bookmark.address)
                    });
                }
            }
        }
        let about = address_key(address);
        if let Some(index) = at(&servers, &about) {
            let server = &mut servers[index];
            server.password = self.sealed_in_setup(server);
            server.identity = typed;
            if server.default_channel.is_none() && self.setup.link.address == about {
                server.default_channel.clone_from(&self.setup.link.channel);
            }
        }
        // The account's servers came without who you are there, and none of them can know the
        // identity Flexspeak has just made on this computer.
        if matches!(self.setup.from_account, FromAccount::Came(_)) {
            for server in servers
                .iter_mut()
                .filter(|server| server.identity.is_empty())
            {
                let own = self.identity_of_bookmark(&server.address);
                server.identity = own.unwrap_or(&added).clone();
            }
        }
        servers
    }
}
