//! The settings page: opening, searching and closing it, and its switches.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;

use super::monster_page::collection_home;
use crate::alerts::Source;
use crate::{App, Task, autostart, client, file_words, settings, settings_sync, ui};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Home,
    Statistics,
    Monster,
}

/// A page of the Settings window, in the order of its sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SettingsPage {
    Profile,
    Servers,
    Audio,
    Shortcuts,
    Notifications,
    Chat,
    Streaming,
    Appearance,
    Extras,
    Whisper,
    Friends,
    Permissions,
    General,
}

impl SettingsPage {
    pub(crate) const ALL: [Self; 13] = [
        Self::Profile,
        Self::Servers,
        Self::Audio,
        Self::Shortcuts,
        Self::Notifications,
        Self::Chat,
        Self::Streaming,
        Self::Appearance,
        Self::Extras,
        Self::Whisper,
        Self::Friends,
        Self::Permissions,
        Self::General,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Profile => "Profile",
            Self::Servers => "Servers",
            Self::Audio => "Audio",
            Self::Shortcuts => "Shortcuts",
            Self::Notifications => "Notifications",
            Self::Chat => "Chat",
            Self::Streaming => "Streaming",
            Self::Appearance => "Appearance",
            Self::Extras => "Extras",
            Self::Whisper => "Whisper",
            Self::Friends => "Friends",
            Self::Permissions => "Permissions",
            Self::General => "General",
        }
    }
}

impl App {
    pub(super) fn show_tab(&mut self, tab: Tab) -> Task {
        if self.onboarding.is_some() {
            return Task::none();
        }
        // An update can come back to the page after it was switched off elsewhere.
        let tab = if tab == Tab::Monster && !self.monster_on() {
            Tab::Home
        } else {
            tab
        };
        if tab != Tab::Statistics && self.server().expanded_client.is_some() {
            self.select_client(None);
        }
        let mut task = Task::none();
        self.save_caffeine();
        if tab == Tab::Monster {
            self.monster
                .open(collection_home(self.settings_path.as_deref()));
            task = self.connect_backend();
        }
        self.tab = tab;
        self.chat_seen();
        self.sync_page_visibility();
        self.refresh_visible_permissions();
        task
    }

    pub(crate) fn open_settings(&mut self, page: SettingsPage) {
        self.end_recording();
        if self.settings_page.is_none() {
            // What was done the last time isn't news any more.
            self.settings_message = None;
        }
        self.settings_page = Some(page);
        self.settings_recent = page;
        self.settings_query.clear();
        self.ui.settings_pick = 0;
        self.ui.settings_target = None;
        self.ui.open = None;
        self.disarm_settings();
        // It may have been switched in Task Manager since.
        if page == SettingsPage::General && !cfg!(test) && !ui::tooling() {
            self.autostart = autostart::current();
        }
    }

    pub(super) fn search_settings(&mut self, query: String) {
        if self.settings_page.is_some() {
            self.settings_query = query;
            self.ui.settings_pick = 0;
            self.ui.settings_target = None;
        }
    }

    /// Takes back a first press on something that asks for a second, and what came of the last.
    fn disarm_settings(&mut self) {
        self.identities.removing = None;
        self.contacts_removing = None;
        self.monster.hiding_problem = None;
        self.ui.chat_clear_asked = false;
        self.ui.chat_clear_failed = false;
    }

    pub(crate) fn close_settings(&mut self) {
        self.end_recording();
        self.flush_unsaved();
        // An empty nickname isn't kept: the saved one comes back.
        if self.nickname_error.take().is_some()
            && let Some(saved) = &self.saved
        {
            self.nickname = saved.nickname.clone();
        }
        self.settings_page = None;
        self.settings_query.clear();
        self.ui.settings_target = None;
        self.server_editor = None;
        self.whisper_editor = None;
        self.whisper_import = None;
        self.whisper_note = None;
        self.contacts_import = None;
        (self.teamspeak.import, self.teamspeak.note) = (None, None);
        self.ui.open = None;
        self.disarm_settings();
        self.chat_seen();
    }

    /// Shows the folder holding the settings file, where custom themes are added.
    pub(super) fn open_settings_folder(&mut self) {
        let Some(folder) = self
            .settings_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
        else {
            return;
        };
        self.open_folder(&folder, None);
    }

    /// Shows `folder` in the file manager, with `file` selected where the system can do that.
    pub(super) fn open_folder(&mut self, folder: &Path, file: Option<&Path>) {
        let mut command = if cfg!(target_os = "macos") {
            let mut command = Command::new("open");
            match file {
                Some(file) => command.arg("-R").arg(file),
                None => command.arg(folder),
            };
            command
        } else if cfg!(windows) {
            let mut command = Command::new("explorer");
            match file {
                // Explorer reads `/select,` and the path as one argument.
                Some(file) => command.arg(format!("/select,{}", file.display())),
                None => command.arg(folder),
            };
            command
        } else {
            let mut command = Command::new("xdg-open");
            command.arg(folder);
            command
        };
        match command.spawn() {
            // Waited on elsewhere so it can't linger as a zombie.
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(error) => self.alerts.raise(
                Source::Folder,
                format!("{}: {}.", folder.display(), file_words::why(&error)),
            ),
        }
    }

    /// Stores one choice that applies at once in the saved settings, leaving other unsaved edits
    /// alone. Before setup has saved anything, the choice is kept for the first save.
    pub(crate) fn save_preference(
        &mut self,
        change: impl FnOnce(&mut settings::Settings),
        failed: &str,
    ) {
        let was = self.saved.clone();
        self.take_edits();
        let Some(now) = self.saved.clone() else {
            // With its file damaged the app only seems to keep this. The card about it says so.
            if self.settings_damaged.is_some() && !self.alerts.shows(Source::SettingsLoad) {
                self.alerts.raise(
                    Source::SettingsSave,
                    "The settings file can't be read, so this lasts only until you quit.",
                );
            }
            return;
        };
        // The change was made to the settings from before an edit that is found only now.
        let edited = was.filter(|was| *was != now);
        let mut saved = edited.clone().unwrap_or_else(|| now.clone());
        change(&mut saved);
        if let Some(was) = &edited {
            saved = settings_sync::with_changes(&now, was, &saved).unwrap_or(saved);
        }
        match self.write_settings(&saved, failed) {
            Ok(()) => {
                if edited.is_some() {
                    self.apply_settings(saved);
                } else {
                    self.saved = Some(saved);
                }
                self.settings_handed_over();
            }
            Err(error) => {
                let why = file_words::why_any(&error);
                self.alerts
                    .raise(Source::SettingsSave, format!("{failed}: {why}"));
            }
        }
    }

    /// Changes the colour scheme or themes and stores only that choice.
    pub(super) fn set_appearance(&mut self, appearance: settings::Appearance) {
        self.appearance = appearance.clone();
        self.save_preference(
            |saved| saved.appearance = appearance,
            "The appearance choice applies for now but was not saved",
        );
    }

    pub(super) fn set_interface_size(&mut self, percent: u16) {
        let percent = percent.clamp(
            settings::INTERFACE_SIZES[0],
            settings::INTERFACE_SIZES[settings::INTERFACE_SIZES.len() - 1],
        );
        if percent != self.interface_size {
            tracing::debug!(target: "flexspeak::ui", percent, "interface size");
            self.interface_size = percent;
            self.save_preference(
                |saved| saved.interface_size = percent,
                "The interface size applies for now but was not saved",
            );
        }
    }

    pub(super) fn set_autostart(&mut self, wanted: autostart::Autostart) {
        match autostart::set(wanted) {
            Ok(()) => {
                self.alerts.begin(Source::Autostart);
                self.autostart = wanted;
            }
            Err(error) => self.alerts.raise(Source::Autostart, error),
        }
    }

    pub(super) fn set_even_out_voices(&mut self, on: bool) {
        self.even_out_voices = on;
        self.sync_listening();
        self.save_preference(
            |saved| saved.even_out_voices = on,
            "Evening out voices applies for now but was not saved",
        );
    }

    /// The voice tick reads it from the stream surfaces, which every server shares.
    pub(super) fn set_lower_streams(&mut self, on: bool) {
        self.home.streaming.surfaces.set_lower(on);
        self.save_preference(
            |saved| saved.lower_streams = on,
            "Lowering streams applies for now but was not saved",
        );
    }

    pub(super) fn set_hide_unjoined_streams(&mut self, on: bool) {
        self.stream_view.hide_unjoined = on;
        self.save_preference(
            |saved| saved.stream_view.hide_unjoined = on,
            "Hiding streams you don't watch applies for now but was not saved",
        );
    }

    pub(super) fn set_hide_system_clients(&mut self, on: bool) {
        self.hide_system_clients.store(on, Ordering::Relaxed);
        // Every open connection sends its tree again, with them in or out.
        let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
        for id in ids {
            self.send_to(id, client::Command::Refresh);
        }
        self.save_preference(
            |saved| saved.hide_system_clients = on,
            "Hiding system clients applies for now but was not saved",
        );
    }

    pub(super) fn set_hardware_av1(&mut self, on: bool) {
        self.stream_options.hardware_av1 = on;
        self.save_preference(
            |saved| saved.streaming.hardware_av1 = on,
            "The AV1 choice applies for now but was not saved",
        );
    }

    pub(super) fn set_fast_capture(&mut self, on: bool) {
        self.stream_options.fast_capture = on;
        self.save_preference(
            |saved| saved.streaming.fast_capture = on,
            "The fast capture choice applies for now but was not saved",
        );
    }

    pub(super) fn set_sound_cues(&mut self, on: bool) {
        self.sound_cues = on;
        self.save_preference(
            |saved| saved.sound_cues = on,
            "The sound cue choice applies for now but was not saved",
        );
    }

    pub(super) fn set_message_notices(&mut self, on: bool) {
        self.message_notices = on;
        self.save_preference(
            |saved| saved.message_notices = on,
            "The notification choice applies for now but was not saved",
        );
    }

    pub(super) fn set_mic_start(&mut self, start: settings::MicStart) {
        self.mic_start = start;
        self.save_preference(
            |saved| saved.mic_start = start,
            "The microphone choice applies for now but was not saved",
        );
        self.note_microphones();
    }

    pub(super) fn set_muted_notice(&mut self, on: bool) {
        self.muted_notice = on;
        self.ui.muted_talk = None;
        self.save_preference(
            |saved| saved.muted_notice = on,
            "The notice choice applies for now but was not saved",
        );
    }

    pub(super) fn set_mic_on_notice(&mut self, on: bool) {
        self.mic_on_notice = on;
        self.ui.mic_open = None;
        self.save_preference(
            |saved| saved.mic_on_notice = on,
            "The notice choice applies for now but was not saved",
        );
    }

    pub(super) fn set_share_after_update(&mut self, on: bool) {
        self.share_after_update = on;
        if !on {
            self.end_reshares();
        }
        self.save_preference(
            |saved| saved.share_after_update = on,
            "The choice applies for now but was not saved",
        );
    }
}
