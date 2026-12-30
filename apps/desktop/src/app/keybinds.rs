//! Shortcuts and push-to-talk: recording them, handing them to the system, and the permissions
//! that takes.

use super::microphone::spoken_list;
use crate::alerts::Source;
use crate::extras::Extra;
use crate::{
    App, Message, ServerSession, SettingsPage, Task, keyboard, onboarding, permissions, shortcuts,
    transmission, whisper,
};

/// A shortcut being recorded, and why the last key press wasn't accepted.
pub struct KeyCapture {
    pub binding: shortcuts::Binding,
    pub error: Option<String>,
    pub held: shortcuts::Held,
}

impl KeyCapture {
    fn new(binding: shortcuts::Binding) -> Self {
        Self {
            binding,
            error: None,
            held: shortcuts::Held::default(),
        }
    }

    /// Says why what was pressed can't be the shortcut. Another press is waited for.
    pub(crate) fn refuse(&mut self, error: impl Into<String>) {
        self.error = Some(error.into());
        self.held.used();
    }

    /// Follows what is held meanwhile, as [`shortcuts::Held::follow`] does. Only Windows tells
    /// the app about Shift, Ctrl or Alt by itself in other windows.
    pub(crate) fn follow(
        &mut self,
        input: &rune::PhysicalInput,
        alt_gr: bool,
    ) -> Option<shortcuts::Recorded> {
        let lone = cfg!(windows) && self.binding == shortcuts::Binding::PushToTalk;
        self.held.follow(input, alt_gr, lone)
    }
}

impl App {
    pub(super) fn record_shortcut(&mut self, binding: shortcuts::Binding) {
        // The keys are handed back meanwhile, so one held now would never be let go.
        if self.whispering.as_ref().is_some_and(|whisper| whisper.held) {
            self.stop_whisper();
        }
        if self.key_capture.is_none()
            && let Some(shortcuts) = &mut self.shortcuts
        {
            shortcuts.suspend();
        }
        self.key_capture = Some(KeyCapture::new(binding));
        self.ui.key_capture.focused = true;
        self.settings_message = None;
    }

    pub(super) fn shortcut_recorded(&mut self, recorded: shortcuts::Recorded) -> Task {
        let Some(capture) = &mut self.key_capture else {
            return Task::none();
        };
        let binding = capture.binding;
        let shortcut = match recorded {
            shortcuts::Recorded::Ignored => return Task::none(),
            shortcuts::Recorded::Cancel => {
                self.end_recording();
                return Task::none();
            }
            shortcuts::Recorded::Unusable => {
                capture.refuse("This key can't be a shortcut. Press another.");
                return Task::none();
            }
            // Any shortcut may be left unset.
            shortcuts::Recorded::Clear => String::new(),
            shortcuts::Recorded::Shortcut(shortcut) => shortcut,
        };
        if let shortcuts::Binding::Whisper(key) = binding {
            self.whisper_recorded(key, shortcut);
            return Task::none();
        }
        let next = self.keybind_draft.with(binding, shortcut);
        if let Err(error) = next.parse_with(&self.extras.whisper_in_use(&self.whisper)) {
            capture.refuse(format!("{error:#}"));
            return Task::none();
        }
        self.keybind_draft = next;
        self.end_recording();
        // Setup saves everything together at its last step.
        if self.onboarding.is_none() {
            self.save_keybinds();
        }
        Task::none()
    }

    /// Stops listening for a shortcut and gives the ones in use back to the system.
    pub(crate) fn end_recording(&mut self) {
        if self.key_capture.take().is_none() {
            return;
        }
        self.ui.key_capture.focused = false;
        self.give_back_shortcuts();
    }

    /// Applies the shortcuts as recorded and stores only them.
    pub(super) fn save_keybinds(&mut self) {
        let keys = self.keybind_draft.trimmed();
        let whisper = self.whisper_in_use();
        if let Err(error) = keys
            .parse_with(&whisper)
            .and_then(|_| self.configure_shortcuts(&keys, &whisper))
        {
            self.shortcuts_refused(&error);
            return;
        }
        self.keybinds = keys.clone();
        if self.extra_on(Extra::Drawing) {
            self.drawing.key.clone_from(&keys.toggle_drawing);
        }
        let drawing = self.drawing.clone();
        self.save_preference(
            |saved| {
                saved.keybinds = keys.with(shortcuts::Binding::Drawing, String::new());
                saved.drawing = drawing;
            },
            "That shortcut applies for now but was not saved",
        );
    }

    /// The shortcuts in use. In setup those are the ones chosen in it, which are saved only as it
    /// ends: its microphone test listens for them already.
    fn keys_in_use(&self) -> shortcuts::Keybinds {
        if self.onboarding.is_some() {
            self.keybind_draft.trimmed()
        } else {
            self.keybinds.clone()
        }
    }

    /// Has the system listen for the shortcuts in use. False if it won't, with the problem
    /// already shown.
    pub(crate) fn give_back_shortcuts(&mut self) -> bool {
        let keys = self.keys_in_use();
        let whisper = self.whisper_in_use();
        let result = self.configure_shortcuts(&keys, &whisper);
        if let Err(error) = &result {
            self.alerts.raise(Source::Shortcuts, format!("{error:#}"));
        }
        result.is_ok()
    }

    /// Shortcuts just chosen can't be used, as the card says each time.
    pub(crate) fn shortcuts_refused(&mut self, why: &anyhow::Error) {
        self.alerts.begin(Source::Shortcuts);
        self.alerts.raise(Source::Shortcuts, format!("{why:#}"));
    }

    pub(crate) fn configure_shortcuts(
        &mut self,
        keys: &shortcuts::Keybinds,
        whisper: &whisper::Settings,
    ) -> anyhow::Result<()> {
        #[cfg(test)]
        self.shortcuts_given.clone_from(keys);
        if !shortcuts::supported() {
            self.shortcut_error =
                Some("Global shortcuts need X11; native Wayland is not supported.".into());
        }
        if let Some(shortcuts) = &mut self.shortcuts
            && shortcuts::supported()
        {
            if let Err(error) = shortcuts.configure(keys, whisper) {
                if !shortcuts.is_active() {
                    self.shortcut_error = Some(format!("{error:#}"));
                }
                return Err(error);
            }
            self.shortcut_error = None;
            self.report_taken_shortcuts(keys, whisper);
        } else {
            self.alerts.recover(Source::Shortcuts);
        }
        Ok(())
    }

    /// Says which shortcuts another app holds, or clears that once none is.
    pub(super) fn report_taken_shortcuts(
        &mut self,
        keys: &shortcuts::Keybinds,
        whisper: &whisper::Settings,
    ) {
        let taken = self
            .shortcuts
            .as_ref()
            .map(shortcuts::Shortcuts::taken)
            .unwrap_or_default();
        self.taken_shortcuts = taken.clone();
        if taken.is_empty() {
            self.alerts.recover(Source::Shortcuts);
            return;
        }
        let one = taken.len() == 1;
        let shortcuts: Vec<String> = taken
            .iter()
            .map(|binding| match binding {
                shortcuts::Binding::Whisper(key) => keyboard::in_words(whisper.shortcut(*key)),
                _ => keyboard::in_words(keys.get(*binding)),
            })
            .collect();
        let actions: Vec<String> = taken
            .iter()
            .map(|binding| {
                match binding {
                    shortcuts::Binding::Mute => "mute",
                    shortcuts::Binding::Deafen => "deafen",
                    shortcuts::Binding::PushToTalk => "push-to-talk",
                    shortcuts::Binding::Drawing => "drawing",
                    shortcuts::Binding::Whisper(whisper::Key::List(_)) => "whisper list",
                    shortcuts::Binding::Whisper(whisper::Key::Reply) => "whisper back",
                }
                .to_owned()
            })
            .collect();
        // Closed by hand, the card stays closed while there is nothing new to say.
        self.alerts.raise_once(
            Source::Shortcuts,
            &format!(
                "Another app is using {}, so the {} {} off. Flexspeak takes {} as soon as {} free.",
                spoken_list(&shortcuts),
                spoken_list(&actions),
                if one { "shortcut is" } else { "shortcuts are" },
                if one { "it" } else { "them" },
                if one { "it's" } else { "they're" },
            ),
        );
    }
}

/// Why nobody would ever hear you in push-to-talk mode with these keys.
fn push_to_talk_trouble(keys: &shortcuts::Keybinds) -> Option<&'static str> {
    if !shortcuts::supported() {
        return Some("Push-to-talk needs a global shortcut, which native Wayland doesn't allow.");
    }
    let unset = keys.push_to_talk.trim().is_empty();
    unset.then_some("Push-to-talk has no key.")
}

impl App {
    /// Says that nobody hears you while push-to-talk has no key and you are on a server. The mode
    /// and its key are two steps in Settings and in setup, so it waits until those are closed.
    pub(crate) fn check_push_to_talk(&mut self) {
        let mut sessions = self.sessions.iter();
        let unheard = self.transmission.mode == transmission::Mode::PushToTalk
            && !self.loopback
            && sessions.any(ServerSession::controls_reachable)
            && push_to_talk_trouble(&self.keybinds).is_some();
        let setting_up = self.settings_page.is_some() || self.onboarding.is_some();
        if unheard == self.unheard || (unheard && setting_up) {
            return;
        }
        self.unheard = unheard;
        self.alerts.recover(Source::PushToTalk);
        if let Some(trouble) = push_to_talk_trouble(&self.keybinds).filter(|_| unheard) {
            self.alerts.raise(Source::PushToTalk, trouble);
        }
    }

    /// Has the push-to-talk key listened for while it is how you talk, and left alone otherwise.
    pub(crate) fn sync_push_to_talk(&mut self) {
        self.check_push_to_talk();
        let used = self.transmission.mode == transmission::Mode::PushToTalk;
        let Some(shortcuts) = &mut self.shortcuts else {
            return;
        };
        match shortcuts.set_ptt_used(used) {
            Ok(false) => {}
            Ok(true) => {
                let keys = self.keys_in_use();
                self.report_taken_shortcuts(&keys, &self.whisper_in_use());
            }
            Err(error) => self.alerts.raise(Source::Shortcuts, format!("{error:#}")),
        }
    }

    /// Whether any permission still needs the user, read fresh.
    pub(crate) fn permissions_needed(&mut self) -> bool {
        self.read_permissions();
        self.permissions.needs_action()
    }

    /// Reads what the system allows by now. Tests use what they set.
    fn read_permissions(&mut self) {
        #[cfg(not(test))]
        self.permissions.refresh();
    }

    /// Settings and setup show live status; re-read it while a page with it is open, so a
    /// change made in the OS's privacy settings appears on return without a restart.
    pub(crate) fn refresh_visible_permissions(&mut self) {
        use onboarding::Step;
        let showing = match self.onboarding {
            Some(step) => matches!(step, Step::Permissions | Step::Audio),
            None => matches!(
                self.settings_page,
                Some(SettingsPage::Permissions | SettingsPage::Audio)
            ),
        };
        if showing {
            self.read_permissions();
        }
    }

    pub(super) fn request_permission(&mut self, kind: permissions::Kind) -> Task {
        if self.idle() && self.permissions.pending.is_none() {
            self.permissions.pending = Some(kind);
            self.permissions.messages[kind.index()] =
                Some("Waiting for the operating system…".into());
            return Task::perform(
                permissions::request(kind, self.output_now()),
                move |result| {
                    Message::PermissionDone(kind, result.map_err(|error| format!("{error:#}")))
                },
            );
        }
        Task::none()
    }

    pub(super) fn permission_done(
        &mut self,
        kind: permissions::Kind,
        result: Result<String, String>,
    ) {
        if self.permissions.pending == Some(kind) {
            self.permissions.pending = None;
            self.permissions.messages[kind.index()] = Some(match result {
                Ok(message) => message,
                Err(error) => error,
            });
            self.permissions.refresh();
        }
    }

    pub(super) fn open_permission_settings(&mut self, kind: permissions::Kind) -> Task {
        if self.permissions.pending.is_none() {
            self.permissions.pending = Some(kind);
            return Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || permissions::open_settings(kind))
                        .await
                        .map_err(|error| error.to_string())?
                        .map(|_| {
                            "Allow it in the settings that opened, then come back here.".to_string()
                        })
                        .map_err(|error| error.to_string())
                },
                move |result| Message::PermissionDone(kind, result),
            );
        }
        Task::none()
    }
}
