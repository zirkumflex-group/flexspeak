//! Your own shares: the dialog, going live, and changing a share while it runs.

use crate::alerts::Source;
use crate::{
    App, Message, ServerSession, ShareEnd, Tab, Task, audio, client, hub, permissions, settings,
    streaming, ui,
};

/// Why a share goes without system audio.
pub const NO_SYSTEM_AUDIO_DEVICE: &str =
    "There are no headphones or speakers to take it from. Your share goes on without sound.";

/// Whether the system lets the screen be recorded; only macOS asks for leave.
pub fn screen_allowed() -> bool {
    !cfg!(target_os = "macos")
        || permissions::status(permissions::Kind::Screen) == permissions::Status::Granted
}

impl App {
    pub(super) fn open_share_menu(&mut self, menu: Option<ui::ShareMenu>) -> Task {
        self.ui.share_menu = menu;
        // Cameras, screens and games come and go, so each opening looks again. What was
        // found before shows meanwhile.
        if menu == Some(ui::ShareMenu::Another) {
            return Task::batch([
                self.update(Message::RefreshShareSources),
                self.update(Message::RefreshQuickSources),
            ]);
        }
        Task::none()
    }

    pub(super) fn open_share(&mut self, key: Option<u64>) -> Task {
        self.leave_collection();
        if self.live() && self.tab == Tab::Home {
            let sharing = &mut self.server_mut().streaming.sharing;
            let shown = key.and_then(|key| sharing.share(key)).cloned();
            if shown.is_none() && sharing.full() {
                return Task::none();
            }
            sharing.editing = shown.as_ref().map(|share| share.key);
            sharing.quality_chosen = false;
            match shown {
                // The dialog shows what the share runs with, to change while live.
                Some(share) => {
                    sharing.quality = share.quality;
                    sharing.access = share.access;
                    sharing.audio = share.asks_sound();
                    sharing.audio_device = share.output;
                    let subject = self.share_subject(share.kind.as_ref());
                    self.server_mut().streaming.sharing.subject = subject;
                    self.server_mut().streaming.share_open = true;
                    // Its sound can come from another output, of those there are now.
                    return self.read_devices();
                }
                None => {
                    let defaults = self.share_defaults;
                    let sharing = &mut self.server_mut().streaming.sharing;
                    sharing.audio_device = None;
                    sharing.pick_free(defaults.audio);
                    let chosen = sharing.selected.as_ref().map(|s| s.kind.clone());
                    let subject = self.share_subject(chosen.as_ref());
                    let sharing = &mut self.server_mut().streaming.sharing;
                    sharing.subject = subject;
                    sharing.apply(defaults);
                    self.server_mut().streaming.share_open = true;
                    // Windows, screens and cameras come and go, so each opening looks
                    // again. What was found before shows meanwhile.
                    let refresh = self.update(Message::RefreshShareSources);
                    return Task::batch([refresh, self.take_share_preview()]);
                }
            }
        }
        Task::none()
    }

    /// Takes the share dialog away.
    pub(super) fn close_share(&mut self) {
        self.server_mut().streaming.close_share();
        self.ui.open = None;
        self.ui.share_group = None;
    }

    /// A share of yours is over, and with it what the window shows for it.
    pub(super) fn share_going(
        &mut self,
        id: hub::SessionId,
        status: &streaming::publishing::Status,
    ) {
        if status.lost {
            self.share_lost(id, status.key);
        }
        if let Some(ending) = status.ending {
            self.share_ended(id, status.key, ending);
        } else if !status.lost && !self.stopped_by_you(id, status.key) {
            // The notice is about this one now, and must not offer an earlier one that broke off.
            if let Some(session) = self.session_mut(id) {
                (session.ended_shares).take_if(|ended| ended.by == ShareEnd::Failed);
            }
        }
        // Its dialog goes with it: without a share it would offer to start another one.
        let shown = |session: &&ServerSession| {
            let streaming = &session.streaming;
            streaming.share_open && streaming.sharing.editing == Some(status.key)
        };
        if self.active == Some(id) && self.session(id).filter(shown).is_some() {
            self.remember_share();
            self.close_share();
        }
    }

    /// Whether you ended this share of yours, which it says before it is over.
    fn stopped_by_you(&self, id: hub::SessionId, key: u64) -> bool {
        self.session(id)
            .and_then(|session| session.streaming.sharing.share(key))
            .and_then(|share| share.stop.as_ref())
            .is_some_and(|stop| stop.stopped())
    }

    pub(super) fn refresh_share_sources(&mut self) -> Task {
        if self.server().streaming.sharing.editing_share().is_none()
            && !self.server().streaming.sharing.loading
        {
            self.server_mut().streaming.sharing.loading = true;
            self.server_mut().streaming.sharing.previews.clear();
            self.begin_alert(Source::StreamStart);
            let sources = Task::perform(
                async {
                    tokio::task::spawn_blocking(streaming::share_sources)
                        .await
                        .map_err(|error| error.to_string())?
                        .map_err(|error| error.to_string())
                },
                Message::ShareSources,
            );
            // The dialog lists the outputs its sound can come from, too.
            return Task::batch([sources, self.read_devices()]);
        }
        Task::none()
    }

    /// The computer's own list, so whichever server is on screen by now can have it; that
    /// it failed only concerns one that asked.
    pub(super) fn share_sources_found(
        &mut self,
        result: Result<Vec<streaming::publishing::ShareSource>, String>,
    ) -> Task {
        let asked = std::mem::take(&mut self.server_mut().streaming.sharing.loading);
        match result {
            Ok(sources) => {
                let group = self.ui.share_group;
                let likely =
                    streaming::publishing::default_source(&sources, &self.ui.quick_sources);
                let sound = self.share_defaults.audio;
                let sharing = &mut self.server_mut().streaming.sharing;
                sharing.found(sources, sound);
                // The options of a running share have nothing to choose.
                if sharing.editing_share().is_some() {
                    return Task::none();
                }
                let selected = sharing.selected.as_ref();
                match group {
                    // The kind you switched to stays. Opened to choose a window, the dialog
                    // waits for you to pick one.
                    Some(group) => {
                        if selected.is_none_or(|source| sharing.in_use(source)) {
                            let next = (group != streaming::publishing::SourceGroup::Window)
                                .then(|| self.likely_source(group))
                                .flatten();
                            self.server_mut().streaming.sharing.select(next, sound);
                        }
                    }
                    None => {
                        if selected.is_none() {
                            sharing.select(likely, sound);
                        }
                        sharing.pick_free(sound);
                    }
                }
                self.follow_share_source();
                return self.take_share_preview();
            }
            Err(error) => {
                tracing::warn!(target: "flexspeak::stream", source = ?Source::StreamStart, error, "what can be shared couldn't be listed");
                if asked {
                    self.raise_active(
                        Source::StreamStart,
                        "Your screens and windows couldn't be listed. Try again.",
                    );
                }
            }
        }
        Task::none()
    }

    /// Switching to Screen, Window or Camera picks the likely one of that kind: the main
    /// screen, the game being played, the camera. Windows without a game wait for a pick.
    pub(super) fn pick_share_group(&mut self, group: streaming::publishing::SourceGroup) -> Task {
        use streaming::publishing::SourceGroup;
        if self.server().streaming.sharing.editing_share().is_some() {
            return Task::none();
        }
        self.ui.share_group = Some(group);
        let selected = self.server().streaming.sharing.selected.as_ref();
        if selected.map(|source| SourceGroup::of(&source.kind)) == Some(group) {
            return Task::none();
        }
        match self.likely_source(group) {
            Some(source) => return self.update(Message::ShareSource(source)),
            None => {
                let sound = self.share_defaults.audio;
                self.server_mut().streaming.sharing.select(None, sound);
                self.follow_share_source();
            }
        }
        Task::none()
    }

    /// The likely source of a kind among those that aren't live already.
    fn likely_source(
        &self,
        group: streaming::publishing::SourceGroup,
    ) -> Option<streaming::publishing::ShareSource> {
        use streaming::publishing::{ShareSource, SourceGroup, default_source};
        let sharing = &self.server().streaming.sharing;
        let quick = &self.ui.quick_sources;
        let free = |source: &ShareSource| {
            SourceGroup::of(&source.kind) == group && !sharing.in_use(source)
        };
        let main = (group == SourceGroup::Screen)
            .then(|| default_source(&sharing.sources, quick))
            .flatten()
            .filter(free);
        main.or_else(|| {
            let mut sources = sharing.sources.iter();
            let game = |source: &ShareSource| quick.iter().any(|q| q.kind == source.kind);
            sources
                .find(|source| free(source) && (group != SourceGroup::Window || game(source)))
                .cloned()
        })
    }

    pub(super) fn pick_share_source(&mut self, source: streaming::publishing::ShareSource) -> Task {
        let sharing = &self.server().streaming.sharing;
        if sharing.editing_share().is_none() && !sharing.in_use(&source) {
            let sound = self.share_defaults.audio;
            let sharing = &mut self.server_mut().streaming.sharing;
            sharing.select(Some(source), sound);
            self.follow_share_source();
            return self.take_share_preview();
        }
        Task::none()
    }

    /// Puts the quality kept for the kind of source now chosen in the share dialog there, once
    /// that is another kind than before. What was set for the last kind is kept for it first.
    fn follow_share_source(&mut self) {
        let sharing = &self.server().streaming.sharing;
        let subject = self.share_subject(sharing.selected.as_ref().map(|source| &source.kind));
        if sharing.editing_share().is_some() || sharing.subject == subject {
            return;
        }
        let mut next = self.share_defaults;
        // A closed dialog's was kept as it closed, and another server's may have come since.
        if self.server().streaming.share_open {
            next.keep(sharing.subject, sharing.quality);
            self.save_share_defaults(next);
        }
        let sharing = &mut self.server_mut().streaming.sharing;
        sharing.subject = subject;
        sharing.quality = next.quality_for(subject);
    }

    /// Takes one picture of each screen for its tile and of the chosen source, unless they
    /// have one already.
    fn take_share_preview(&mut self) -> Task {
        if !self.server().streaming.share_open
            || self.server().streaming.sharing.editing_share().is_some()
        {
            return Task::none();
        }
        let sharing = &self.server().streaming.sharing;
        let mut wanted: Vec<_> = sharing
            .sources
            .iter()
            .filter(|source| matches!(source.kind, streaming::publishing::SourceKind::Screen(_)))
            .cloned()
            .collect();
        if let Some(selected) = sharing.selected.clone()
            && !wanted.contains(&selected)
        {
            wanted.push(selected);
        }
        let tasks: Vec<Task> = wanted
            .into_iter()
            .filter(|source| self.server_mut().streaming.sharing.begin_preview(source))
            .map(|source| {
                let wanted = source.clone();
                Task::perform(
                    async move { streaming::share_still(wanted).await.ok().flatten() },
                    move |still| Message::SharePreview(source.clone(), still),
                )
            })
            .collect();
        Task::batch(tasks)
    }

    /// What a share of `kind` shows, as far as its quality goes.
    pub(super) fn share_subject(
        &self,
        kind: Option<&streaming::publishing::SourceKind>,
    ) -> streaming::publishing::Subject {
        use streaming::publishing::{SourceKind, Subject};
        let game = |kind: &SourceKind| {
            let known = &self.ui.quick_sources;
            known.iter().any(|source| source.kind == *kind) || self.ui.shared_games.contains(kind)
        };
        match kind {
            Some(SourceKind::Camera(_)) => Subject::Camera,
            Some(window @ SourceKind::Window(_)) if game(window) => Subject::Game,
            _ => Subject::Screen,
        }
    }

    pub(super) fn refresh_quick_sources(&mut self) -> Task {
        let session = self.server();
        if self.live()
            && self.tab == Tab::Home
            && streaming::AVAILABLE
            && session.state.server_version.starts_with("6.")
            // While you share, only the menu of the live bar's + offers what this finds.
            && (!session.streaming.sharing.active()
                || self.ui.share_menu == Some(ui::ShareMenu::Another))
            && !self.ui.quick_checking
            && screen_allowed()
        {
            self.ui.quick_checking = true;
            return Task::perform(
                async {
                    tokio::task::spawn_blocking(streaming::quick_share_sources)
                        .await
                        .map_err(|error| error.to_string())?
                        .map_err(|error| error.to_string())
                },
                Message::QuickSources,
            );
        }
        Task::none()
    }

    /// Goes live with one press, and leaves the dialog's choices as they were.
    pub(super) fn quick_share(&mut self, source: streaming::publishing::ShareSource) -> Task {
        self.leave_collection();
        // The dialog may have left the sound off for a camera, so the choice you made
        // counts; one share sending it is enough, and a camera starts without.
        let sound = self.share_defaults.audio && !source.kind.is_camera();
        let sharing = &mut self.server_mut().streaming.sharing;
        sharing.audio = sound && !sharing.shares.iter().any(|share| share.asks_sound());
        self.start_share(source, self.quick_access(), false)
    }

    /// Who may watch a share started with one press: anyone in the channel, unless you picked
    /// Private yourself in the share dialog, or a share that runs already asks first. A second
    /// one is never more open than the first.
    pub(crate) fn quick_access(&self) -> streaming::publishing::Access {
        use streaming::publishing::Access;
        let shares = &self.server().streaming.sharing.shares;
        let private = shares.iter().any(|share| share.access == Access::Private);
        if private || self.share_private == Some(true) {
            Access::Private
        } else {
            Access::Public
        }
    }

    /// Starts a share as the dialog has it, which the next one starts with on every server
    /// (`dialog`), or with one press, at the quality kept for that kind of source.
    pub(super) fn start_share(
        &mut self,
        source: streaming::publishing::ShareSource,
        access: streaming::publishing::Access,
        dialog: bool,
    ) -> Task {
        let sharing = &self.server().streaming.sharing;
        if !self.server().connected
            || sharing.full()
            || sharing.in_use(&source)
            || self.loopback
            || self.server().stopping
            || self.tab != Tab::Home
        {
            return Task::none();
        }
        self.begin_alert(Source::StreamStart);
        self.begin_alert(Source::StreamPublish);
        // Without an output it goes live all the same, and a notice says that it is silent.
        let audio = (self.server().streaming.sharing.audio)
            .then(|| self.sound_to_share())
            .flatten();
        let subject = self.share_subject(Some(&source.kind));
        let quality = if dialog {
            self.server().streaming.sharing.quality
        } else {
            self.share_defaults.quality_for(subject)
        };
        let kind = source.kind.clone();
        let options = self.share_options(source, audio, quality, access);
        if self.command(client::Command::StartSharing(options)) {
            if let Some(id) = self.active {
                self.end_reshare(id);
                self.alerts.begin_in(id.0, Source::StreamResume);
            }
            let server = self.server_mut();
            server.ended_shares = None;
            server.changed_channel = None;
            if dialog {
                // You saw who may watch and went live with it, which is picking it as well.
                self.set_share_access(access);
                self.remember_share();
            }
            self.close_share();
            if subject == streaming::publishing::Subject::Game {
                self.shared_game(kind);
            }
        }
        Task::none()
    }

    /// Ends one of your streams on a server, or all of them.
    pub(super) fn stop_sharing(&mut self, id: hub::SessionId, key: Option<u64>) {
        self.end_reshare(id);
        if let Some(session) = self.session(id) {
            session.streaming.sharing.stop_capture(key);
        }
        self.send_to(id, client::Command::StopSharing(key));
    }

    pub(super) fn share_options(
        &self,
        source: streaming::publishing::ShareSource,
        audio: Option<audio::DeviceChoice>,
        quality: streaming::publishing::Quality,
        access: streaming::publishing::Access,
    ) -> streaming::publishing::Options {
        let settings::Streaming {
            fast_capture,
            hardware_av1,
        } = self.stream_options;
        streaming::publishing::Options {
            source,
            audio,
            voice_output: self.output_now(),
            quality,
            access,
            // Windows only: elsewhere it isn't asked for, so the dialog doesn't report it.
            fast_capture: fast_capture && cfg!(windows),
            hardware_av1: hardware_av1 && cfg!(windows),
            drawing: self.viewers_draw(),
        }
    }

    /// Keeps that this window is a game, for the quality it is shared with.
    pub(super) fn shared_game(&mut self, kind: streaming::publishing::SourceKind) {
        if !self.ui.shared_games.contains(&kind) {
            self.ui.shared_games.push(kind);
        }
    }

    /// While sharing, the quality changes at once, for viewers already watching too.
    pub(super) fn set_share_quality(&mut self, quality: streaming::publishing::Quality) {
        if quality.validate().is_ok() {
            self.server_mut().streaming.sharing.quality = quality;
            self.server_mut().streaming.sharing.quality_chosen = true;
            self.configure_share();
        }
    }

    /// Sends the dialog's audio and quality to the running share it shows, if it shows one.
    fn configure_share(&mut self) {
        let Some(key) = self
            .server()
            .streaming
            .sharing
            .editing_share()
            .map(|share| share.key)
        else {
            return;
        };
        // Sliders land here many times a second, so this reads no devices; turning audio on
        // already looked for one.
        let sharing = &self.server().streaming.sharing;
        let audio = sharing.audio.then(|| self.share_sound_output()).flatten();
        let live = streaming::LiveShare {
            audio,
            quality: sharing.quality,
        };
        self.command(client::Command::ConfigureSharing(key, live));
    }

    fn save_share_defaults(&mut self, next: streaming::publishing::ShareDefaults) {
        if next == self.share_defaults {
            return;
        }
        self.share_defaults = next;
        self.save_preference(
            |saved| saved.share = next,
            "Your sharing settings apply for now but were not saved",
        );
    }

    /// Picks who may watch in the share dialog. Private counts for the shares started with one
    /// press as well from then on, until you pick Public. The dialog starts on Private, which
    /// alone doesn't count: you have to have pressed it, or gone live with it. Saved at once and on
    /// every server, so that nothing that happens while the dialog is open brings the last one back.
    pub(super) fn set_share_access(&mut self, access: streaming::publishing::Access) {
        if self.server().streaming.sharing.editing_share().is_some() {
            return;
        }
        for session in &mut self.sessions {
            // The dialog open on a running share shows that share's own.
            if session.streaming.sharing.editing_share().is_none() {
                session.streaming.sharing.access = access;
            }
        }
        let private = Some(access == streaming::publishing::Access::Private);
        if (self.share_defaults.access, self.share_private) == (access, private) {
            return;
        }
        self.share_defaults.access = access;
        self.share_private = private;
        self.save_preference(
            |saved| (saved.share.access, saved.share_private) = (access, private),
            "Who may watch your shares applies for now but was not saved",
        );
    }

    /// Keeps what you chose in the share dialog for the next share. Of a running one that is
    /// only a quality picked while it ran: the rest is how that share started, which with one
    /// press isn't always what the dialog says. The sound isn't read from the dialog at all,
    /// which switches it off by itself for a camera: it is kept as you switch it.
    pub(super) fn remember_share(&mut self) {
        let sharing = &self.server().streaming.sharing;
        let mut next = self.share_defaults;
        let running = sharing.editing_share().is_some();
        if !running {
            next.access = sharing.access;
        }
        if !running || sharing.quality_chosen {
            next.keep(sharing.subject, sharing.quality);
        }
        if next == self.share_defaults {
            return;
        }
        for session in &mut self.sessions {
            session.streaming.sharing.apply(next);
        }
        self.save_share_defaults(next);
    }

    pub(super) fn set_share_audio(&mut self, audio: bool) -> Task {
        let running = self.server().streaming.sharing.editing_share();
        let running = running.map(|share| share.key);
        if audio && running.is_some() {
            let device = self.sound_to_share();
            let found = device.is_some();
            let sharing = &mut self.server_mut().streaming.sharing;
            sharing.audio_device = device;
            // Without a device the switch stays off, as the button does.
            if !found {
                sharing.audio = false;
                return Task::none();
            }
        }
        self.server_mut().streaming.sharing.audio = audio;
        self.configure_share();
        if (self.server().streaming.sharing).sound_is_a_choice(running) {
            self.remember_share_sound(audio);
        }
        Task::none()
    }

    pub(super) fn share_system_audio(&mut self, key: u64, on: bool) -> Task {
        let sharing = &self.server().streaming.sharing;
        let Some(share) = sharing.share(key).cloned() else {
            return Task::none();
        };
        let audio = if on {
            // The output it came from before. Without any, turning it on would change
            // nothing, and a notice says so.
            self.begin_alert(Source::StreamAudio);
            let Some(device) = share.output.or_else(|| self.sound_to_share()) else {
                return Task::none();
            };
            Some(device)
        } else {
            None
        };
        let quality = share.quality;
        let live = streaming::LiveShare { audio, quality };
        // The open dialog showing this share follows.
        let sharing = &mut self.server_mut().streaming.sharing;
        if sharing.editing == Some(key) {
            sharing.audio = on;
        }
        if sharing.sound_is_a_choice(Some(key)) {
            self.remember_share_sound(on);
        }
        self.command(client::Command::ConfigureSharing(key, live));
        Task::none()
    }

    /// The output a share takes system audio from: the running share's own while the dialog
    /// shows one, else the one picked last, else the system's default. One that isn't plugged in
    /// stays picked: the share takes what plays instead until it is back.
    pub(crate) fn share_sound_output(&self) -> Option<audio::DeviceChoice> {
        let own = &self.server().streaming.sharing.audio_device;
        own.clone().or_else(|| {
            let picked = self.share_output.as_ref();
            audio::restore_choice(
                &self.devices.outputs,
                picked.map(|device| device.id.as_str()),
                picked.map(|device| device.name.as_str()),
                self.devices.output.as_ref(),
                "",
            )
        })
    }

    /// The output to take system audio from now, or a notice that says why the share is silent.
    /// The last failure is set aside first, so the message shows again even after it was closed.
    /// With none picked it is the system's default, which may be another one since the devices
    /// were last read, or the first there is (a headset still connecting at sign-in).
    fn sound_to_share(&mut self) -> Option<audio::DeviceChoice> {
        self.begin_alert(Source::StreamAudio);
        let own = &self.server().streaming.sharing.audio_device;
        if own.is_none() && self.share_output.is_none() {
            match (self.list_devices)() {
                Ok(devices) => self.devices = devices,
                Err(error) => tracing::warn!("Could not read the audio devices again: {error:#}"),
            }
        }
        let device = self.share_sound_output();
        if device.is_none() {
            self.raise_active(Source::StreamAudio, NO_SYSTEM_AUDIO_DEVICE);
        }
        device
    }

    pub(super) fn set_share_output(&mut self, device: audio::DeviceChoice) {
        let sharing = &mut self.server_mut().streaming.sharing;
        if sharing.editing_share().is_some() {
            sharing.audio_device = Some(device.clone());
        }
        self.keep_share_output(device);
        self.configure_share();
    }

    /// Keeps the output picked for a share's sound, for later ones and for the next start. The
    /// system's default isn't kept, so that a share goes on following it.
    fn keep_share_output(&mut self, device: audio::DeviceChoice) {
        let picked = Some(device).filter(|device| self.devices.output.as_ref() != Some(device));
        if self.share_output == picked {
            return;
        }
        self.share_output = picked.clone();
        self.save_preference(
            |saved| saved.share_output = picked,
            "What your shares take their sound from applies for now but was not saved",
        );
    }

    /// Whether a share sends system audio, kept for the next one at once: it is chosen beside
    /// the button that goes live and on a running share, not only in the dialog.
    pub(super) fn remember_share_sound(&mut self, on: bool) {
        for session in &mut self.sessions {
            // The dialog open on a running share shows that share's own.
            if session.streaming.sharing.editing.is_none() {
                session.streaming.sharing.audio = on;
            }
        }
        if self.share_defaults.audio == on {
            return;
        }
        self.save_share_defaults(streaming::publishing::ShareDefaults {
            audio: on,
            ..self.share_defaults
        });
    }
}
