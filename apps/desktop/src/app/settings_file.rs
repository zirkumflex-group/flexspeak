//! The settings on disk: reading them, writing them, and taking over what somebody edited there.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use super::watching::apply_stream_view;
use crate::alerts::Source;
use crate::{
    App, SettingsPage, audio, audio_processing, diagnostics, file_words, hub, monster, onboarding,
    recap_app, secret, settings, settings_sync, settings_writer, themes, ui,
};

impl App {
    fn settings_file(&self) -> anyhow::Result<&Path> {
        self.settings_path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Settings path is unavailable"))
    }

    pub(super) fn load_settings(&mut self, path: PathBuf) {
        let mut forget_session = false;
        let mut loaded = false;
        let then = settings::stamp(&path);
        match settings::load(&path) {
            Ok(Some(mut saved)) => {
                tracing::info!(
                    path = %path.display(),
                    servers = saved.servers.len(),
                    input = ?saved.input_device_id,
                    output = ?saved.output_device_id,
                    audio_processing = ?saved.audio_processing,
                    transmission = ?saved.transmission,
                    streaming = ?saved.streaming,
                    share = ?saved.share,
                    debug_logging = saved.debug_logging,
                    playback_volume = saved.playback_volume_percent,
                    // How many people have their own volume or mute; who stays out.
                    people_adjusted = saved.user_audio.len(),
                    streams_adjusted = saved.stream_volumes.len(),
                    streams_muted = saved.stream_muted.len(),
                    auto_watch = saved.auto_watch.len(),
                    extras = ?saved.extras,
                    contacts_on = saved.contacts.on,
                    contacts = saved.contacts.people.len(),
                    sound_cues = saved.sound_cues,
                    hide_system_clients = saved.hide_system_clients,
                    even_out_voices = saved.even_out_voices,
                    even_out_streams = saved.even_out_streams,
                    lower_streams = saved.lower_streams,
                    interface_size = saved.interface_size,
                    close_button = ?saved.close_button,
                    auto_download_updates = saved.auto_download_updates,
                    share_after_update = saved.share_after_update,
                    "settings loaded"
                );
                forget_session = self.retire_typed_server(&mut saved);
                self.settings_sync = settings_sync::SettingsSync::new(saved.settings_sync_version);
                self.apply_settings(saved);
                self.onboarding = None;
                loaded = true;
                if let Some(writer) = &self.settings_writer {
                    writer.read(then);
                }
            }
            Ok(None) => self.begin_setup(),
            Err(error) => {
                self.open_settings(SettingsPage::General);
                self.settings_unread(settings::unreadable(&error));
                // Repaired, it is read again by itself.
                if let Some(writer) = &self.settings_writer {
                    writer.read(then);
                }
            }
        }
        self.voice_memory.open(&path, &self.hub);
        // Tests give it one of their own: Windows can't delete a folder with an open database.
        if !ui::tooling() && !cfg!(test) {
            self.recap.open(&path, recap_app::build());
        }
        // Tests go by the list the app was built with.
        if !ui::tooling() && !cfg!(test) {
            monster::list::read_kept(&path);
        }
        self.settings_path = Some(path);
        if forget_session {
            self.forget_backend_session_file();
        }
        // Once the file is known to be good and where it is.
        if loaded {
            self.remember_devices();
        }
    }

    pub(crate) fn apply_settings(&mut self, saved: settings::Settings) {
        let keys = saved.keybinds_in_use();
        let first = saved
            .servers
            .first()
            .map(|server| server.address.clone())
            .unwrap_or_default();
        if self.idle() && self.address.trim() != first.trim() {
            self.password.clear();
        }
        self.input = audio::restore_choice(
            &self.devices.inputs,
            saved.input_device_id.as_deref(),
            saved.input_device_name.as_deref(),
            None,
            "Your saved microphone",
        );
        self.output = audio::restore_choice(
            &self.devices.outputs,
            saved.output_device_id.as_deref(),
            saved.output_device_name.as_deref(),
            None,
            "Your saved headphones or speakers",
        );
        self.saved = Some(saved.clone());
        // A running session keeps the address it connected to.
        if self.idle() {
            self.address = first;
        }
        self.follow_servers(&saved.servers);
        self.servers = saved.servers;
        self.name_sessions();
        // Remembered passwords open for this session; the in-memory ones win.
        for server in &self.servers {
            if !server.password.is_empty()
                && let Some(password) = secret::unprotect(&server.password)
            {
                self.server_passwords
                    .entry(server.address.trim().to_owned())
                    .or_insert(password);
            }
        }
        self.nickname = saved.nickname;
        self.playback_volume
            .set_percent(saved.playback_volume_percent);
        self.audio_processing = saved.audio_processing;
        self.transmission = saved.transmission;
        self.keybinds = keys;
        self.keybind_draft = self.keybinds.clone();
        self.drawing = saved.drawing;
        self.whisper_shared.configure(&saved.whisper);
        let before = std::mem::replace(&mut self.whisper, saved.whisper);
        self.whisper_follows(&before);
        self.extras = saved.extras;
        self.monster_used = saved.monster_used;
        self.log_pane = saved.log_pane;
        self.chat_height = saved.chat_height;
        self.sidebar_width = saved.sidebar_width;
        self.updater.auto_download = saved.auto_download_updates;
        self.appearance = saved.appearance;
        self.user_audio = saved.user_audio;
        self.even_out_voices = saved.even_out_voices;
        self.sync_listening();
        self.set_even_out_streams(saved.even_out_streams);
        self.home.streaming.surfaces.set_lower(saved.lower_streams);
        self.stream_volumes = saved.stream_volumes;
        self.stream_muted = saved.stream_muted;
        self.auto_watch = saved.auto_watch;
        self.contacts = saved.contacts;
        self.sound_cues = saved.sound_cues;
        self.hide_system_clients
            .store(saved.hide_system_clients, Ordering::Relaxed);
        self.sounds = saved.sounds;
        self.stream_options = saved.streaming;
        self.debug_logging = saved.debug_logging;
        diagnostics::set_debug(saved.debug_logging);
        self.interface_size = saved.interface_size;
        self.stream_view = saved.stream_view;
        for session in &mut self.sessions {
            apply_stream_view(&mut session.streaming, saved.stream_view);
        }
        self.chat_options = saved.chat;
        self.message_notices = saved.message_notices;
        self.problem_reports = saved.problem_reports;
        self.mic_start = saved.mic_start;
        self.muted_notice = saved.muted_notice;
        self.mic_on_notice = saved.mic_on_notice;
        self.share_after_update = saved.share_after_update;
        if !self.share_after_update {
            self.end_reshares();
        }
        self.caffeine = saved.caffeine;
        self.announce_cards = saved.announce_cards;
        // A weight from a hand-edited file is kept inside what the page offers.
        self.caffeine_weight = saved.caffeine_weight_kg.map(|kg| {
            kg.clamp(
                *monster::CAFFEINE_WEIGHT_RANGE.start(),
                *monster::CAFFEINE_WEIGHT_RANGE.end(),
            )
        });
        self.watch_caffeine();
        self.extras_changed();
        self.share_defaults = if saved.share.quality.validate().is_ok() {
            saved.share.upgraded()
        } else {
            Default::default()
        };
        self.share_private = saved.share_private;
        self.share_output = saved.share_output;
        let defaults = self.share_defaults;
        for session in &mut self.sessions {
            session.streaming.sharing.apply(defaults);
        }
        self.theme_library = themes::Library::new(&saved.custom_themes);
        self.custom_themes = saved.custom_themes;
    }

    /// The settings file couldn't be read at launch, which leaves nothing to save changes into.
    fn settings_unread(&mut self, why: String) {
        let told = format!("{why} {}", settings::NOT_KEPT);
        self.alerts.raise_once(Source::SettingsLoad, &told);
        self.settings_damaged = Some(why);
    }

    /// Gives the settings file that can't be read another name, so that a new one doesn't
    /// replace it. False if it couldn't, with the problem already shown.
    fn put_damaged_aside(&mut self) -> bool {
        let Some(path) = self.settings_path.clone() else {
            return false;
        };
        let kept = settings::spare_name(&path);
        match std::fs::rename(&path, &kept) {
            Ok(()) => {
                tracing::warn!(kept = %kept.display(), "starting over with settings");
                self.settings_damaged = None;
                true
            }
            // Somebody deleted it meanwhile.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.settings_damaged = None;
                true
            }
            Err(error) => {
                self.alerts.raise(
                    Source::SettingsSave,
                    format!(
                        "The damaged file couldn't be put aside: {}.",
                        file_words::why(&error)
                    ),
                );
                false
            }
        }
    }

    pub(super) fn start_over(&mut self) {
        if self.idle() && self.settings_damaged.is_some() && self.put_damaged_aside() {
            self.alerts.begin(Source::SettingsLoad);
            self.alerts.begin(Source::SettingsSave);
            self.begin_setup();
        }
    }

    /// The settings file can be edited by hand while the app runs. What somebody else wrote to it
    /// is taken over as if it had been changed here, and the next save keeps it. One that couldn't
    /// be read at launch is taken over the same way once it is repaired.
    pub(super) fn take_edits(&mut self) {
        // What setup collects goes into the file as a whole, on the way into its last step.
        if self
            .onboarding
            .is_none_or(|step| step == onboarding::Step::Account)
        {
            self.read_edits();
        }
    }

    /// `take_edits`, during setup as well.
    pub(crate) fn read_edits(&mut self) {
        let writer = self.settings_writer.clone();
        let (Some(writer), Some(path)) = (writer, self.settings_path.clone()) else {
            return;
        };
        let damaged = self.settings_damaged.is_some();
        if (self.saved.is_none() && !damaged) || ui::tooling() {
            return;
        }
        if !writer.edited(&path) {
            if self.settings_edit_problem.take().is_some() {
                self.alerts.recover(Source::SettingsLoad);
            }
            return;
        }
        // Looked at first: what is written while this is read is another edit.
        let then = settings::stamp(&path);
        match settings::load(&path) {
            Ok(Some(edited)) => {
                // A save the disk refused is older than this.
                writer.settle(settings_writer::FINISH_LIMIT);
                writer.read(then);
                self.settings_edit_problem = None;
                self.settings_damaged = None;
                self.alerts.recover(Source::SettingsLoad);
                self.take_file(edited);
            }
            Ok(None) => {}
            Err(error) => {
                let why = settings::unreadable(&error);
                if damaged {
                    if self.settings_damaged.as_ref() != Some(&why) {
                        self.settings_unread(why);
                    }
                } else if self.settings_edit_problem.as_ref() == Some(&why) {
                    let told = format!("{why} {}", settings::GOES_ON);
                    self.alerts.raise_once(Source::SettingsLoad, &told);
                } else {
                    // Perhaps half written: it is looked at again in a second.
                    self.settings_edit_problem = Some(why);
                }
            }
        }
    }

    /// Goes by the settings file somebody else wrote to, on the servers you are on as well. What
    /// the app keeps there for itself stays as it is here, and so does what was changed here a
    /// moment ago and isn't in the file yet.
    fn take_file(&mut self, mut edited: settings::Settings) {
        let was = self.saved.clone();
        if let Some(saved) = &was {
            edited.backend_session.clone_from(&saved.backend_session);
            edited.settings_sync_version = saved.settings_sync_version;
            edited.window = saved.window;
            if *saved == edited {
                return;
            }
            if let Some(both) =
                settings_sync::with_changes(&self.with_unsaved(saved), saved, &edited)
            {
                edited = both;
            }
        }
        tracing::info!("settings taken from the edited file");
        let reports = self.problem_reports;
        self.end_recording();
        let next = edited.clone();
        self.go_by(next, |before| {
            let both =
                (was.as_ref()).and_then(|was| settings_sync::with_changes(before, was, &edited));
            if let Some(both) = both {
                *before = both;
            }
        });
        // It couldn't be read at launch, and says who is signed in as well.
        if was.is_none() && self.monster.session.is_none() {
            self.settings_sync = settings_sync::SettingsSync::new(edited.settings_sync_version);
            self.monster.session = self.read_backend_session();
            self.monster.session_read = true;
            if self.monster.session.is_some() {
                // A page opened meanwhile has begun to sign in. The account is asked for as it
                // is at launch.
                self.monster.gate = None;
                self.monster.gate_problem = None;
                self.monster_warmed = false;
            }
        }
        self.alerts.begin(Source::Shortcuts);
        self.give_back_shortcuts();
        if self.problem_reports != reports {
            self.reports_chosen(self.problem_reports == Some(true));
        }
        self.settings_message = Some("Settings reloaded".into());
    }

    /// These settings with what was changed here and waits to be saved, as a slider does until
    /// Settings or its card closes.
    fn with_unsaved(&self, saved: &settings::Settings) -> settings::Settings {
        let mut here = saved.clone();
        if self.stream_volumes_changed.is_some() {
            here.stream_volumes.clone_from(&self.stream_volumes);
        }
        if self.sounds_unsaved {
            here.sounds.clone_from(&self.sounds);
        }
        if self.audio_unsaved {
            here.playback_volume_percent = self.playback_volume.percent();
            here.audio_processing = self.audio_processing;
            here.transmission = self.transmission;
        }
        if self.ui.user_volume.is_some() {
            here.user_audio.clone_from(&self.user_audio);
        }
        if self.caffeine_unsaved {
            here.caffeine = self.caffeine;
            here.caffeine_weight_kg = self.caffeine_weight;
        }
        here
    }

    /// Has everything running go by settings that came from the file or the account. `rebase`
    /// makes the same change to what setup goes back to when it is given up.
    pub(super) fn go_by(
        &mut self,
        next: settings::Settings,
        rebase: impl FnOnce(&mut settings::Settings),
    ) {
        let open = |app: &Self| -> Vec<hub::SessionId> {
            let ids = app.sessions.iter().map(|session| session.id);
            ids.filter(|id| app.microphone_open(*id)).collect()
        };
        let was_open = open(self);
        let names = |app: &Self| -> Vec<(hub::SessionId, String)> {
            let sessions = app.sessions.iter();
            let named = sessions.map(|session| (session.id, app.name_for(session).to_owned()));
            named.collect()
        };
        let called = names(self);
        let typed = self.nickname_edited().then(|| self.nickname.clone());
        let nickname = self.saved.as_ref().map(|saved| saved.nickname.clone());
        let mic_start = self.mic_start;
        self.apply_settings(next);
        // A nickname still being typed isn't taken from under the cursor.
        let same = self.saved.as_ref().map(|saved| &saved.nickname) == nickname.as_ref();
        match typed.filter(|_| same || self.ui.nickname.focused) {
            Some(typed) => self.nickname = typed,
            None => self.nickname_error = None,
        }
        self.rebase_setup(rebase);
        self.retune_audio();
        // Only where that changed: a server that refused a name isn't asked for it again.
        for (id, name) in names(self) {
            if !called.contains(&(id, name.clone())) {
                self.rename_on(id, &name);
            }
        }
        // Push-to-talk was changed for another way of talking somewhere else.
        for id in open(self) {
            if !was_open.contains(&id) {
                self.microphone_came_on(id);
            }
        }
        if self.mic_start != mic_start {
            self.note_microphones();
        }
    }

    pub(crate) fn edited_settings(&self) -> settings::Settings {
        settings::Settings {
            servers: self.setup_servers(),
            server_address: String::new(),
            nickname: self.nickname.trim().into(),
            playback_volume_percent: self.playback_volume.percent(),
            audio_processing: self.audio_processing,
            transmission: self.transmission,
            keybinds: (self.keybind_draft)
                .trimmed()
                .with(crate::shortcuts::Binding::Drawing, String::new()),
            drawing: self.drawing.clone(),
            whisper: self.whisper.clone(),
            input_device_id: self.input.as_ref().map(|device| device.id.clone()),
            output_device_id: self.output.as_ref().map(|device| device.id.clone()),
            input_device_name: self.input.as_ref().map(|device| device.name.clone()),
            output_device_name: self.output.as_ref().map(|device| device.name.clone()),
            footer_hidden: self.saved.as_ref().is_some_and(|saved| saved.footer_hidden),
            log_pane: self.log_pane,
            share_viewers_open: self
                .saved
                .as_ref()
                .is_some_and(|saved| saved.share_viewers_open),
            sidebar_width: self.sidebar_width,
            chat_height: self.chat_height,
            collapsed_channels: self
                .saved
                .as_ref()
                .map(|saved| saved.collapsed_channels.clone())
                .unwrap_or_default(),
            open_sections: self
                .saved
                .as_ref()
                .map(|saved| saved.open_sections.clone())
                .unwrap_or_default(),
            closed_sections: self
                .saved
                .as_ref()
                .map(|saved| saved.closed_sections.clone())
                .unwrap_or_default(),
            own_channel_only: self
                .saved
                .as_ref()
                .map(|saved| saved.own_channel_only.clone())
                .unwrap_or_default(),
            auto_download_updates: self.updater.auto_download,
            appearance: self.appearance.clone(),
            custom_themes: self.custom_themes.clone(),
            user_audio: self.user_audio.clone(),
            stream_volumes: self.stream_volumes.clone(),
            stream_muted: self.stream_muted.clone(),
            auto_watch: self.auto_watch.clone(),
            contacts: self.contacts.clone(),
            extras: self.extras,
            monster_used: self.monster_used,
            sound_cues: self.sound_cues,
            hide_system_clients: self.hide_system_clients.load(Ordering::Relaxed),
            even_out_voices: self.even_out_voices,
            even_out_streams: self.even_out_streams,
            lower_streams: self.home.streaming.surfaces.lower(),
            sounds: self.sounds.clone(),
            share: self.share_defaults,
            share_private: self.share_private,
            share_output: self.share_output.clone(),
            streaming: self.stream_options,
            stream_view: self.stream_view,
            debug_logging: self.debug_logging,
            interface_size: self.interface_size,
            chat: self.chat_options,
            message_notices: self.message_notices,
            problem_reports: self.problem_reports,
            mic_start: self.mic_start,
            mic_left: self
                .saved
                .as_ref()
                .map(|saved| saved.mic_left.clone())
                .unwrap_or_default(),
            muted_notice: self.muted_notice,
            mic_on_notice: self.mic_on_notice,
            share_after_update: self.share_after_update,
            caffeine: self.caffeine,
            announce_cards: self.announce_cards,
            caffeine_weight_kg: self.caffeine_weight,
            skip_install_prompt: self.never_install
                || self
                    .saved
                    .as_ref()
                    .is_some_and(|saved| saved.skip_install_prompt),
            close_button: self.close_button(),
            window: self.saved.as_ref().and_then(|saved| saved.window),
            retired_server: None,
            backend_session: self
                .saved
                .as_ref()
                .and_then(|saved| saved.backend_session.clone()),
            retired_settings_sync: None,
            settings_sync_version: self.settings_sync.seen,
        }
    }

    /// Files from before the collection server was built in may name the one typed in Settings
    /// then. A session with another server is no good with this one, and neither is the
    /// settings version that account saw, so both are dropped; true when they were. The old
    /// fields go either way, and the next save leaves them out.
    fn retire_typed_server(&self, saved: &mut settings::Settings) -> bool {
        saved.retired_settings_sync = None;
        let Some(typed) = saved.retired_server.take() else {
            return false;
        };
        if Some(typed.trim_end_matches('/')) == self.monster.server.as_deref() {
            return false;
        }
        saved.backend_session = None;
        saved.settings_sync_version = 0;
        true
    }

    pub(crate) fn save_settings(&mut self) -> bool {
        self.settings_message = None;
        self.alerts.begin(Source::SettingsSave);
        self.alerts.begin(Source::Shortcuts);
        let saved = self.edited_settings();
        if let Err(error) = saved.validate() {
            self.alerts
                .raise(Source::SettingsSave, format!("{error:#}"));
            return false;
        }
        let keys = saved.keybinds_in_use();
        if let Err(error) = self.configure_shortcuts(&keys, &saved.whisper_in_use()) {
            self.alerts.raise(Source::Shortcuts, format!("{error:#}"));
            return false;
        }
        self.keybinds = keys;
        // Setup was run again from the settings of an app that couldn't read its file.
        if self.settings_damaged.is_some() && !self.put_damaged_aside() {
            return false;
        }
        match self.write_settings_now(&saved) {
            Ok(()) => {
                self.apply_settings(saved);
                self.settings_unwritten = false;
                self.alerts.recover(Source::SettingsSave);
                self.alerts.recover(Source::SettingsLoad);
                true
            }
            Err(error) => {
                self.alerts.raise(
                    Source::SettingsSave,
                    format!("Setup can't be finished: {}.", file_words::why_any(&error)),
                );
                false
            }
        }
    }

    /// Has the settings file written, without waiting for the disk: a failure comes back as
    /// `Message::SettingsWritten`, with `failed` in front of it. A tooling run (`--snap`,
    /// `--scene`, …) writes nothing: its scene is made up, and would land in the real file, or
    /// in one its made-up path names.
    pub(super) fn write_settings(
        &self,
        settings: &settings::Settings,
        failed: &str,
    ) -> anyhow::Result<()> {
        if ui::tooling() {
            return Ok(());
        }
        let path = self.settings_file()?;
        match &self.settings_writer {
            Some(writer) => writer.save(path, settings, failed),
            None => settings::save(path, settings),
        }
    }

    /// Writes the settings file before going on, for setup: it ends only once they are kept.
    pub(crate) fn write_settings_now(&self, settings: &settings::Settings) -> anyhow::Result<()> {
        if ui::tooling() {
            return Ok(());
        }
        let path = self.settings_file()?;
        match &self.settings_writer {
            Some(writer) => writer.save_now(path, settings),
            None => settings::save(path, settings),
        }
    }

    pub(super) fn settings_written(&mut self, result: settings_writer::Report) {
        self.settings_unwritten = result.is_err();
        match result {
            Ok(()) => self.alerts.recover(Source::SettingsSave),
            Err(problem) => self.alerts.raise(Source::SettingsSave, problem),
        }
    }

    /// The settings are written or on their way there. An alert about a disk that refused the
    /// last ones stays until the writer says one worked.
    pub(super) fn settings_handed_over(&mut self) {
        if !self.settings_unwritten {
            self.alerts.recover(Source::SettingsSave);
        }
    }

    /// Saves what sliders and the nickname field held back while they were being changed.
    pub(super) fn flush_unsaved(&mut self) {
        self.flush_sliders();
        self.commit_nickname();
        self.save_gains(false);
    }

    /// Saves what sliders held back.
    pub(super) fn flush_sliders(&mut self) {
        if self.stream_volumes_changed.is_some() {
            self.save_stream_volumes();
        }
        if std::mem::take(&mut self.sounds_unsaved) {
            self.save_sounds();
        }
        if self.audio_unsaved {
            self.save_audio();
        }
        if self.ui.user_volume.is_some() {
            self.save_user_audio();
        }
        self.save_caffeine();
    }

    /// Writes down what is otherwise saved every so often: the app may be about to end.
    pub(crate) fn save_rest(&mut self) {
        self.save_window_place();
        self.flush_unsaved();
        self.voice_memory.save(&self.hub);
        self.recap.save();
    }

    /// Keeps what automatic gain has learned about each microphone, when that has changed.
    /// Off the interface's thread while the app runs on, and at once when it is about to end.
    pub(super) fn save_gains(&self, running: bool) {
        let Some(path) = &self.settings_path else {
            return;
        };
        let Some(learned) = audio_processing::GAINS.unsaved() else {
            return;
        };
        let path = audio_processing::Gains::path(path);
        let save = move || {
            if let Err(error) = audio_processing::Gains::save(&path, &learned) {
                tracing::warn!(%error, "Microphone gain not saved");
            }
        };
        if running {
            std::thread::spawn(save);
        } else {
            save();
        }
    }
}
