//! Installing, updating, and coming back to where you were.

use std::time::{Instant, SystemTime};

use crate::alerts::Source;
use crate::{
    App, Message, Reshare, ServerSession, SettingsPage, Tab, Task, diagnostics, install, resume,
    ui, updater,
};

impl App {
    pub(super) fn install(&mut self) -> Task {
        if let Some(offer) = self.install_offer.clone()
            && !self.installing
        {
            // Tried again from its card, the dialog says that it is under way.
            self.install_prompt = true;
            self.installing = true;
            self.alerts.begin(Source::Install);
            return Task::perform(async move { install::install(&offer) }, Message::Installed);
        }
        Task::none()
    }

    pub(super) fn installed(&mut self, result: Result<(), updater::Stopped>) -> Task {
        match result {
            Ok(()) => {
                // Return to the same session in the installed copy, as an update does.
                if let Some(path) = self.settings_path.as_deref().map(resume::path)
                    && let Err(error) =
                        resume::save(&path, &self.resume_snapshot(), SystemTime::now())
                {
                    tracing::warn!("The installed copy opens without this session: {error}");
                }
                diagnostics::ending_because("restarting as the installed copy");
                return self.update(Message::Quit);
            }
            Err(stopped) => {
                self.installing = false;
                // The card with the reason would lie under the dialog.
                self.install_prompt = false;
                let (source, detail) = match stopped {
                    updater::Stopped::Failed(why) => (Source::Install, why),
                    updater::Stopped::Gone => (
                        Source::Install,
                        "The file you opened Flexspeak from isn't there any more. Download it \
                         again."
                            .into(),
                    ),
                    updater::Stopped::NotReopened => {
                        self.install_offer = None;
                        (
                            Source::Installed,
                            "It can't open by itself. Quit this copy, then open Flexspeak like \
                             your other apps."
                                .into(),
                        )
                    }
                };
                self.alerts.raise(source, detail);
            }
        }
        Task::none()
    }

    pub(super) fn decline_install(&mut self, forever: bool) {
        self.install_prompt = false;
        if forever {
            self.never_install = true;
            self.save_preference(
                |saved| saved.skip_install_prompt = true,
                "The choice applies for now but was not saved",
            );
        }
    }

    pub(super) fn update_software(&mut self, event: updater::Event) -> Task {
        match &event {
            updater::Event::Progress { .. } => {}
            updater::Event::Checked(Ok(found)) => tracing::info!(
                target: "flexspeak::update",
                release = ?found.as_ref().map(|found| found.release.tag.as_str()),
                staged = found.as_ref().is_some_and(|found| found.staged.is_some()),
                "checked"
            ),
            // Nobody waits for one that was stopped.
            updater::Event::Downloaded {
                generation,
                result: Err(error),
            } if !self.updater.waits_for(*generation) => {
                tracing::info!(target: "flexspeak::update", error = error.as_str(), "download stopped");
            }
            updater::Event::Checked(Err(error))
            | updater::Event::Downloaded {
                result: Err(error), ..
            }
            | updater::Event::Installed(Err(updater::Stopped::Failed(error))) => {
                tracing::warn!(target: "flexspeak::update", ?event, error = error.as_str(), "failed")
            }
            other => tracing::info!(target: "flexspeak::update", event = ?other, "update"),
        }
        if let updater::Event::AutoDownload(on) = event {
            self.save_preference(
                |saved| saved.auto_download_updates = on,
                "The update choice applies for now but was not saved",
            );
        }
        let wrap = |event| Message::Updater(event);
        let effect = self.updater.handle(event, Instant::now());
        // A newer release came while it was asked about restarting into this one.
        if self.close_restarts && !self.updater.can_restart() {
            self.close_prompt = false;
        }
        match effect {
            updater::Effect::None => Task::none(),
            updater::Effect::Check { running, package } => {
                Task::perform(updater::check(running, package), move |result| {
                    wrap(updater::Event::Checked(result))
                })
            }
            updater::Effect::Listen { after } => match updater::live_url() {
                Some(url) => Task::perform(updater::announced(url, after), move |build| {
                    wrap(updater::Event::Announced(build))
                }),
                None => Task::none(),
            },
            updater::Effect::Download {
                generation,
                release,
                package,
                cancel,
            } => Task::stream(move |emit| {
                let result =
                    updater::block_on(updater::download(&release, package, &cancel, |progress| {
                        emit(wrap(updater::Event::Progress {
                            generation,
                            progress,
                        }))
                    }));
                wrap(updater::Event::Downloaded { generation, result })
            }),
            updater::Effect::Install { staged, package } => Task::perform(
                async move { updater::install(&staged, package) },
                move |result| wrap(updater::Event::Installed(result)),
            ),
            // Leave as the window's close button does, so a session ends cleanly first.
            updater::Effect::Exit => {
                if let Some(path) = self.settings_path.as_deref().map(resume::path)
                    && let Err(error) =
                        resume::save(&path, &self.resume_snapshot(), SystemTime::now())
                {
                    tracing::warn!(
                        "The update restarts without returning to this session: {error}"
                    );
                }
                diagnostics::ending_because("restarting to update");
                self.update(Message::Quit)
            }
        }
    }

    /// The page, servers and channels to return to after an update's restart.
    pub(super) fn resume_snapshot(&self) -> resume::Resume {
        // One whose connection is coming back belongs there as well as one that is up.
        let back_after_update =
            |session: &ServerSession| session.controls_reachable() || session.outage.is_some();
        let servers = self
            .sessions
            .iter()
            .filter(|session| !self.loopback && back_after_update(session))
            .map(|session| self.way_back(session))
            .collect();
        resume::Resume::new(
            match self.tab {
                _ if self.settings_page.is_some() => resume::Page::Settings,
                Tab::Home => resume::Page::Home,
                Tab::Statistics => resume::Page::Statistics,
                Tab::Monster => resume::Page::Monster,
            },
            servers,
            self.active
                .and_then(|id| self.session(id))
                .filter(|session| back_after_update(session))
                .map(|session| session.address.clone()),
        )
    }

    pub(super) fn resume(&mut self) -> Task {
        let Some(resume) = self.resume.take() else {
            return Task::none();
        };
        let mut tasks = vec![self.update(Message::ShowTab(match resume.page {
            resume::Page::Statistics => Tab::Statistics,
            resume::Page::Monster => Tab::Monster,
            resume::Page::Home | resume::Page::Settings => Tab::Home,
        }))];
        // After an update what it brought is what there is to see.
        if resume.page == resume::Page::Settings {
            self.open_settings(SettingsPage::General);
            self.ui.unfolded.insert(ui::settings::Fold::WhatsNew);
        }
        let restarted = resume.restarted();
        let active = resume.active.as_deref().map(str::trim).map(str::to_owned);
        for saved in resume.servers {
            // Only a saved server is reconnected, with the password it was joined with.
            let Some(index) = self
                .servers
                .iter()
                .position(|server| server.address.trim() == saved.address.trim())
            else {
                continue;
            };
            let address = self.servers[index].address.trim().to_owned();
            if saved.password.is_empty() {
                self.server_passwords.remove(&address);
            } else {
                self.server_passwords
                    .insert(address.clone(), saved.password.clone());
            }
            let reshare = Reshare::new(&saved, restarted);
            self.unattended = true;
            tasks.push(self.return_to(index, saved, reshare));
            self.unattended = false;
            if let Some(id) = self.session_at(&address).map(|session| session.id)
                && let Some(session) = self.session_mut(id)
            {
                session.activate_on_connect = false;
            }
        }
        if let Some(id) = active
            .as_deref()
            .and_then(|address| self.session_at(address))
            .map(|session| session.id)
        {
            self.activate(Some(id));
        }
        Task::batch(tasks)
    }
}
