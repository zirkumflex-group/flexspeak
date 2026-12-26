//! The microphone and the headphones or speakers on the app's side: which there are, which are
//! chosen, and the notice about what is wrong with those in use.

use std::time::Instant;

use crate::alerts::Source;
use crate::audio::{self, DeviceChoice, Devices};
use crate::hub::{self, Problem};
use crate::{App, Message, SettingsPage, Task, onboarding, ui};

/// Every notice about the devices. At most one of them is up.
const NOTICES: [Source; 4] = [
    Source::Audio,
    Source::AudioFallback,
    Source::Microphone,
    Source::MicrophoneFallback,
];

fn notice(problem: Problem) -> Source {
    match problem {
        Problem::NoOutput => Source::Audio,
        Problem::OutputAway => Source::AudioFallback,
        Problem::NoMicrophone => Source::Microphone,
        Problem::MicrophoneAway => Source::MicrophoneFallback,
    }
}

impl App {
    /// Whether a list of devices is on screen.
    pub fn devices_listed(&self) -> bool {
        matches!(
            self.settings_page,
            Some(SettingsPage::Microphone | SettingsPage::Sound)
        ) || self.onboarding == Some(onboarding::Step::Devices)
    }

    /// Looks which devices there are, beside this thread and one look at a time.
    pub fn read_devices(&mut self) -> Task {
        if std::mem::replace(&mut self.ui.reading_devices, true) {
            return Task::none();
        }
        let read = self.list_devices;
        Task::Perform(Box::new(move || {
            Message::DevicesRead(read().map_err(|error| format!("{error:#}")))
        }))
    }

    /// Takes in what [`Self::read_devices`] found. A chosen device that is unplugged stays
    /// chosen: the hub stands in for it and goes back to it once it returns. One the system gave
    /// a new id is found by its name.
    pub fn devices_read(&mut self, read: Result<Devices, String>) {
        self.ui.reading_devices = false;
        self.ui.next_device_read = Instant::now() + ui::DEVICE_REFRESH;
        let devices = match read {
            Ok(devices) => devices,
            Err(error) => {
                tracing::debug!(error, "audio devices not listed");
                return;
            }
        };
        for (chosen, list) in [
            (&mut self.input, &devices.inputs),
            (&mut self.output, &devices.outputs),
        ] {
            if let Some(device) = chosen
                && let Some(found) = audio::find_choice(list, &device.id, Some(&device.name))
            {
                *device = found.clone();
            }
        }
        // What stopped a microphone test is there now. While a server is connected, the hub
        // says so.
        if self.idle() {
            let came = |before: &Option<_>, now: &Option<_>| before.is_none() && now.is_some();
            if came(&self.devices.input, &devices.input) {
                self.alerts.recover(Source::Microphone);
            }
            if came(&self.devices.output, &devices.output) {
                self.alerts.recover(Source::Audio);
            }
        }
        self.devices = devices;
        self.remember_devices();
    }

    /// Saves the devices as chosen, with none for the system's default, and moves the sound
    /// over to them. Nothing else saves them, so that one nobody picked goes on following the
    /// system's.
    pub fn devices_chosen(&mut self) {
        let (input, output) = (self.input.clone(), self.output.clone());
        self.save_preference(
            |saved| {
                saved.input_device_id = input.as_ref().map(|device| device.id.clone());
                saved.input_device_name = input.map(|device| device.name);
                saved.output_device_id = output.as_ref().map(|device| device.id.clone());
                saved.output_device_name = output.map(|device| device.name);
            },
            "That device applies for now but was not saved",
        );
        self.retune_audio();
    }

    /// The output that is chosen, or the one that stands for it: the system's default.
    pub fn output_now(&self) -> Option<DeviceChoice> {
        self.output.clone().or_else(|| self.devices.output.clone())
    }

    /// Something else is wrong with the devices, or nothing any more. Every server tells of it,
    /// as they share them, so only the first to do so changes the notice.
    pub fn follow_trouble(&mut self, trouble: Option<hub::Trouble>) -> Task {
        if self.device_trouble == trouble {
            return Task::none();
        }
        let about = trouble.as_ref().map(|trouble| notice(trouble.problem));
        for over in NOTICES.into_iter().filter(|over| Some(*over) != about) {
            self.alerts.recover(over);
        }
        if let (Some(trouble), Some(about)) = (&trouble, about) {
            let text = trouble.text();
            self.alerts
                .raise_caused(about, &text, trouble.cause.as_deref());
        }
        self.device_trouble = trouble;
        self.read_devices()
    }

    /// The devices closed with the last connection, and with them what was wrong. The notice of
    /// a microphone test that couldn't go on without one stays for `kept`.
    pub fn devices_closed(&mut self, kept: bool) {
        self.device_trouble = None;
        if !kept {
            for notice in NOTICES {
                self.alerts.recover(notice);
            }
        }
    }

    /// The first connection opens the devices anew, so what an earlier one said of them is over.
    pub fn devices_opening(&mut self) {
        for notice in NOTICES {
            self.alerts.begin(notice);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Event;
    use crate::hub::{Ends, Trouble};
    use crate::tests::{connection, saved_fixture};
    use crate::{audio_processing, settings, transmission};
    use tokio::sync::mpsc;

    fn trouble(problem: Problem, what: &str) -> Trouble {
        Trouble {
            problem,
            what: what.into(),
            so: "You hear everyone, but nobody hears you.".into(),
            cause: None,
        }
    }

    fn told(microphone: bool, output: bool, trouble: Option<Trouble>) -> Event {
        Event::Devices(hub::Devices {
            ends: Ends { microphone, output },
            trouble,
        })
    }

    fn device(id: &str, name: &str) -> DeviceChoice {
        DeviceChoice {
            id: id.into(),
            name: name.into(),
        }
    }

    /// The one notice that is up, and what it says.
    fn notice_up(app: &App) -> Option<(Source, &str)> {
        let up = app.alerts.visible();
        assert!(up.len() < 2, "{up:?}");
        up.first()
            .map(|alert| (alert.source, alert.detail.as_str()))
    }

    #[test]
    fn a_computer_without_devices_connects_all_the_same() {
        let mut app = App::with_devices(Devices::default(), None);
        app.servers = vec![settings::Server::new("ts.example")];
        app.nickname = "Ada".into();
        app.start_client = |config, loopback| {
            assert!(config.input.is_none() && config.output.is_none() && !loopback);
            let ((commands, _), (_, events)) = (mpsc::channel(1), mpsc::channel(1));
            Ok((commands, events))
        };
        let _ = app.update(Message::Connect(0));
        assert!(app.session_at("ts.example").is_some());
        assert_eq!(notice_up(&app), None);
    }

    #[test]
    fn one_notice_says_what_is_missing_and_goes_with_it() {
        let mut app = App::with_devices(Devices::default(), None);
        let (one, _first) = connection(&mut app);
        let (two, _second) = connection(&mut app);
        let silent = trouble(Problem::NoMicrophone, "No microphone is connected");
        let _ = app.update(Message::Backend(
            one,
            told(false, true, Some(silent.clone())),
        ));
        let said = "No microphone is connected. You hear everyone, but nobody hears you.";
        assert_eq!(notice_up(&app), Some((Source::Microphone, said)));
        // The other server tells of the same thing, which was closed meanwhile.
        let _ = app.update(Message::DismissAlert(app.alerts.current().unwrap().id));
        let _ = app.update(Message::Backend(two, told(false, true, Some(silent))));
        assert_eq!(notice_up(&app), None);
        assert_eq!(app.alerts.history().count(), 1);

        // With the headphones gone as well, that is the notice, and the system's words for it
        // are in the Error Log alone.
        let deaf = Trouble {
            so: "You can read and watch.".into(),
            cause: Some("OS Error -2004287484".into()),
            ..trouble(Problem::NoOutput, "No headphones or speakers are connected")
        };
        let _ = app.update(Message::Backend(one, told(false, false, Some(deaf))));
        assert_eq!(
            notice_up(&app),
            Some((
                Source::Audio,
                "No headphones or speakers are connected. You can read and watch."
            ))
        );
        assert!(app.alerts.history_text().contains("OS Error -2004287484"));
        let _ = app.update(Message::Backend(one, told(true, true, None)));
        assert_eq!(notice_up(&app), None);
        assert!(app.alerts.history().all(|line| line.resolved));
    }

    #[test]
    fn a_microphone_test_leaves_word_of_what_it_missed_until_that_is_there() {
        let mut app = App::with_devices(Devices::default(), None);
        let missing = |app: &mut App| {
            let (id, _commands) = connection(app);
            app.loopback = true;
            let trouble = trouble(Problem::NoMicrophone, "No microphone is connected");
            let _ = app.update(Message::Backend(id, told(false, true, Some(trouble))));
            id
        };
        let id = missing(&mut app);
        let _ = app.update(Message::Backend(id, Event::Stopped(None)));
        assert!(app.idle());
        assert!(matches!(notice_up(&app), Some((Source::Microphone, _))));
        let here = Devices {
            inputs: vec![device("usb", "USB")],
            input: Some(device("usb", "USB")),
            ..Devices::default()
        };
        let _ = app.update(Message::DevicesRead(Ok(here)));
        assert_eq!(notice_up(&app), None);
        // Stopped by you, it has nothing left to say.
        let id = missing(&mut app);
        app.session_mut(id).unwrap().stopping = true;
        let _ = app.update(Message::Backend(id, Event::Stopped(None)));
        assert_eq!(notice_up(&app), None);
    }

    #[test]
    fn only_a_choice_of_a_device_saves_one() {
        let (mut app, root) = saved_fixture("chosen-device");
        let path = root.join("settings.json");
        let saved = || {
            let saved = settings::load(&path).unwrap().unwrap();
            (
                saved.input_device_id.zip(saved.input_device_name),
                saved.output_device_id.zip(saved.output_device_name),
            )
        };
        let _ = app.update(Message::PlaybackVolume(80));
        app.save_audio();
        let _ = app.update(Message::AudioProcessing(audio_processing::Settings {
            echo_cancellation: true,
            ..app.audio_processing
        }));
        let _ = app.update(Message::Transmission(transmission::Settings {
            mode: transmission::Mode::Continuous,
            ..app.transmission
        }));
        assert_eq!(saved(), (None, None));
        assert_eq!(
            settings::load(&path)
                .unwrap()
                .unwrap()
                .playback_volume_percent,
            80
        );

        let chosen = app.devices.inputs[1].clone();
        let _ = app.update(Message::Input(Some(chosen.clone())));
        assert_eq!(
            saved(),
            (Some((chosen.id.clone(), chosen.name.clone())), None)
        );
        let retuned = app.hub.pending_retune().unwrap();
        assert_eq!((retuned.input, retuned.output), (Some(chosen), None));
        // And back to the system's default.
        let _ = app.update(Message::Input(None));
        assert_eq!(saved(), (None, None));
        assert_eq!(app.hub.pending_retune().unwrap().input, None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_look_at_the_devices_updates_the_lists_and_keeps_what_is_chosen() {
        let (mut app, root) = saved_fixture("listed-devices");
        let _ = app.update(Message::Input(Some(device("mic-b", "Microphone B"))));
        // One look at a time, beside this thread.
        let Task::Perform(look) = app.update(Message::ReadDevices) else {
            panic!("not read beside this thread");
        };
        assert!(matches!(app.update(Message::ReadDevices), Task::None));
        // One that fails changes nothing, and the next may do better.
        let _ = app.update(look());
        assert_eq!(app.devices.inputs.len(), 2);
        assert_eq!(notice_up(&app), None);
        assert!(matches!(app.update(Message::ReadDevices), Task::Perform(_)));
        // Unplugged, it stays chosen.
        let left = Devices {
            inputs: vec![device("mic-a", "Microphone A")],
            input: Some(device("mic-a", "Microphone A")),
            ..Devices::default()
        };
        let _ = app.update(Message::DevicesRead(Ok(left.clone())));
        assert_eq!(app.devices.inputs.len(), 1);
        assert_eq!(app.input, Some(device("mic-b", "Microphone B")));
        // Back under another id, it is the same one.
        let _ = app.update(Message::DevicesRead(Ok(Devices {
            inputs: vec![device("mic-b2", "Microphone B")],
            ..left
        })));
        assert_eq!(app.input, Some(device("mic-b2", "Microphone B")));
        let saved = settings::load(&root.join("settings.json"))
            .unwrap()
            .unwrap();
        assert_eq!(saved.input_device_id.as_deref(), Some("mic-b2"));
        assert_eq!(saved.output_device_id, None, "never chosen, never saved");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_devices_are_looked_at_while_their_lists_show_and_when_one_goes() {
        let mut app = App::with_devices(Devices::default(), None);
        assert!(!app.devices_listed());
        for (page, listed) in [
            (SettingsPage::Microphone, true),
            (SettingsPage::Sound, true),
            (SettingsPage::Shortcuts, false),
        ] {
            app.settings_page = Some(page);
            assert_eq!(app.devices_listed(), listed, "{page:?}");
        }
        app.settings_page = None;
        app.onboarding = Some(onboarding::Step::Devices);
        assert!(app.devices_listed());
        app.onboarding = None;

        let (id, _commands) = connection(&mut app);
        let gone = trouble(Problem::MicrophoneAway, "“USB” isn't connected");
        let told = Message::Backend(id, told(true, true, Some(gone)));
        assert!(matches!(app.update(told), Task::Perform(_)));
    }
}
