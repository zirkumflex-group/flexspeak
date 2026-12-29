//! Your account with the backend: signing in, staying signed in, and the settings it keeps for
//! your other computers.

use std::time::Instant;

use super::monster_page::collection_home;
#[cfg(not(test))]
use crate::Message;
use crate::alerts::Source;
#[cfg(not(all(windows, test)))]
use crate::backend_api;
#[cfg(windows)]
use crate::secret;
use crate::{App, SettingsPage, Task, file_words, monster, onboarding, settings, settings_sync};

/// What a step of signing in asks to be typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SignInField {
    Email,
    Code,
    Username,
}

impl App {
    /// Picks up the backend session kept from before, or starts signing in: for the Monster
    /// page and for setup's account step.
    pub(crate) fn connect_backend(&mut self) -> Task {
        self.monster
            .read(collection_home(self.settings_path.as_deref()));
        let saved = (self.monster.online() && !self.monster.session_read)
            .then(|| self.read_backend_session())
            .flatten();
        let effects = self.monster.connect(saved);
        self.monster_effects(effects)
    }

    /// The account is gone: what this computer kept of it goes too.
    pub(super) fn account_deleted(&mut self) {
        if let Some(settings) = collection_home(self.settings_path.as_deref()) {
            self.monster.put_local_away(settings, "deleted");
        }
        if !self.recap.account_deleted() {
            self.usage_data_not_deleted();
        }
    }

    /// The server ended the session, which nothing on screen says but the sign-in itself.
    pub(crate) fn tell_signed_out(&mut self) {
        self.alerts.raise(
            Source::Account,
            "Sign in again to sync your settings and send files.",
        );
    }

    pub(super) fn account_delete_ask(&mut self, open: bool) {
        // Too late to put it away once it is under way.
        if !self.monster.deleting {
            self.ui.account_delete = open;
            self.monster.account_problem = None;
        }
    }

    /// The session kept from the last launch.
    pub(super) fn read_backend_session(&self) -> Option<String> {
        #[cfg(windows)]
        {
            self.saved
                .as_ref()?
                .backend_session
                .as_deref()
                .and_then(secret::unprotect)
        }
        #[cfg(not(windows))]
        {
            backend_api::load_session(self.settings_path.as_deref()?)
        }
    }

    /// Keeps the session for the next launch, or forgets it: sealed in settings.json on
    /// Windows, in a file only this user can read elsewhere.
    pub(crate) fn keep_backend_session(&mut self, session: Option<String>) {
        #[cfg(windows)]
        {
            let sealed = session.as_deref().and_then(secret::protect);
            self.save_preference(
                |saved| saved.backend_session = sealed,
                "You stay signed in for now, but not after a restart",
            );
        }
        #[cfg(not(windows))]
        {
            let Some(settings) = self.settings_path.clone() else {
                return;
            };
            if session.is_none() {
                self.forget_backend_session_file();
            }
            let path = backend_api::session_path(&settings);
            if let Err(error) = backend_api::write_session(&path, session.as_deref()) {
                self.alerts.raise(
                    Source::SettingsSave,
                    format!(
                        "You stay signed in only until you quit: {}.",
                        file_words::why(&error)
                    ),
                );
            }
        }
    }

    pub(super) fn forget_backend_session_file(&mut self) {
        #[cfg(not(windows))]
        if let Some(settings) = self.settings_path.as_deref() {
            for path in [
                backend_api::session_path(settings),
                backend_api::legacy_session_path(settings),
            ] {
                if let Err(error) = backend_api::write_session(&path, None) {
                    tracing::warn!("The old collection session couldn't be removed: {error}");
                }
            }
        }
    }

    /// The field of the sign-in step on screen, in Settings or on setup's last step.
    pub(super) fn sign_in_field(&self) -> Option<SignInField> {
        let shown = match self.onboarding {
            Some(step) => step == onboarding::Step::Account,
            None => self.settings_page == Some(SettingsPage::Profile),
        };
        match &self.monster.gate {
            _ if !shown => None,
            None if self.monster.session.is_none() => Some(SignInField::Email),
            Some(monster::Gate::Email) => Some(SignInField::Email),
            Some(monster::Gate::Code { .. }) => Some(SignInField::Code),
            Some(monster::Gate::Name { .. }) => Some(SignInField::Username),
            _ => None,
        }
    }

    pub(super) fn monster_sign_in_typed(&mut self) -> Task {
        self.monster.gate_problem = None;
        if let Some(monster::Gate::Code {
            wrong,
            resent,
            spent,
            ..
        }) = &mut self.monster.gate
        {
            (*wrong, *resent, *spent) = (false, false, false);
            // A whole code needs no button.
            if let Some(code) = monster::whole_code(&self.ui.monster_login_code.text) {
                let effects = self.monster.act(monster::Action::CheckCode(code));
                return self.monster_effects(effects);
            }
        }
        Task::none()
    }

    /// Fills in the Name step as it opens: the username there is, or the nickname to start from.
    /// Nothing is sent until it is saved.
    pub(super) fn offer_username(&mut self) {
        if let (Some(monster::Gate::Name { .. }), Some(me)) = (&self.monster.gate, &self.monster.me)
        {
            let name = if me.needs_name {
                self.nickname.trim()
            } else {
                &me.name
            };
            self.ui.monster_name.replace_text(name);
        }
    }

    /// Runs one settings sync step with the app as it is now, then what it asked for.
    pub(super) fn with_settings_sync(
        &mut self,
        step: impl FnOnce(
            &mut settings_sync::SettingsSync,
            settings_sync::Context,
        ) -> Vec<settings_sync::Effect>,
    ) -> Task {
        let mut sync = std::mem::take(&mut self.settings_sync);
        let ctx = settings_sync::Context {
            // Nothing is sent or asked while the account is being deleted.
            signed_in: self.monster.online()
                && self.monster.session.is_some()
                && !self.monster.deleting,
            // Setup is saved on the way into its last step, where the account comes in.
            onboarding: self
                .onboarding
                .is_some_and(|step| step != onboarding::Step::Account),
            local: self.saved.as_ref(),
        };
        let effects = step(&mut sync, ctx);
        self.settings_sync = sync;
        let tasks: Vec<Task> = effects
            .into_iter()
            .map(|effect| self.settings_sync_effect(effect))
            .collect();
        Task::batch(tasks)
    }

    pub(super) fn settings_sync_choice(&mut self, choice: settings_sync::Choice) -> Task {
        if choice == settings_sync::Choice::Account {
            // Setup would add these servers again on its way back through the steps.
            self.teamspeak.taken = None;
        }
        let now = Instant::now();
        self.with_settings_sync(|sync, ctx| sync.choose(choice, now, ctx))
    }

    pub(super) fn settings_sync_answer(&mut self, answer: settings_sync::Answer) -> Task {
        // What was changed here a moment ago, in the file as well, is joined with it.
        if self.settings_sync.brings_news(&answer) {
            self.take_edits();
            self.flush_sliders();
        }
        let now = Instant::now();
        self.with_settings_sync(|sync, ctx| sync.answer(now, answer, ctx))
    }

    fn settings_sync_effect(&mut self, effect: settings_sync::Effect) -> Task {
        use settings_sync::Effect;
        match effect {
            Effect::Apply(synced) => {
                self.apply_synced(*synced);
                Task::none()
            }
            Effect::Remember(version) => {
                self.save_preference(
                    |saved| saved.settings_sync_version = version,
                    "Settings sync will compare again after a restart",
                );
                Task::none()
            }
            Effect::SessionEnded => {
                let effects = self.monster.session_ended();
                self.monster_effects(effects)
            }
            request => self.settings_sync_request(request),
        }
    }

    /// Sends a settings sync request. Tests send nothing and keep the list instead.
    pub(crate) fn settings_sync_request(&mut self, effect: settings_sync::Effect) -> Task {
        #[cfg(test)]
        {
            self.settings_sync_sent.push(effect);
            Task::none()
        }
        #[cfg(not(test))]
        {
            use settings_sync::{Answer, Effect};
            let Some(base) = self.monster.server.clone() else {
                return Task::none();
            };
            let server = backend_api::Server::new(&base, self.monster.session.clone());
            let generation = self.settings_sync.generation();
            match effect {
                Effect::Fetch => {
                    Task::perform(async move { server.settings().await }, move |result| {
                        Message::SettingsSyncAnswer(Answer::Fetched(generation, result))
                    })
                }
                Effect::Save { base, data } => Task::perform(
                    async move { server.put_settings(base, data).await },
                    move |result| Message::SettingsSyncAnswer(Answer::Saved(generation, result)),
                ),
                _ => Task::none(),
            }
        }
    }

    /// Takes settings fetched from the account as if they had been changed here by hand:
    /// saved, and picked up by everything running.
    pub(super) fn apply_synced(&mut self, synced: settings::Synced) {
        // What was changed by hand in the file, or with a slider let go of a moment ago, comes
        // first, so taking these doesn't undo it.
        self.take_edits();
        self.flush_sliders();
        let Some(was) = self.saved.clone() else {
            return;
        };
        let mut next = was.clone();
        synced.clone().apply(&mut next);
        if was == next {
            return;
        }
        // Joined with the account's are what setup has changed here, which Cancel takes back.
        let theirs = self.settings_sync.in_step_with(&next);
        const FAILED: &str = "Settings from your account were not saved";
        let whisper = self.whisper_in_use();
        match self.write_settings(&next, FAILED) {
            Ok(()) => {
                self.go_by(next.clone(), |before| {
                    if theirs {
                        synced.apply(before);
                    } else if let Some(both) = settings_sync::with_changes(before, &was, &next) {
                        *before = both;
                    }
                });
                // Whispering was switched on or off elsewhere, and its shortcuts with it. One
                // being recorded gives them back as it ends.
                if self.whisper_in_use() != whisper && self.key_capture.is_none() {
                    self.give_back_shortcuts();
                }
                self.settings_handed_over();
            }
            Err(error) => {
                let why = file_words::why_any(&error);
                self.alerts
                    .raise(Source::SettingsSave, format!("{FAILED}: {why}"));
            }
        }
    }
}
