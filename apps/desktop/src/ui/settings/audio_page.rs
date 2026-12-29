//! Settings > Audio: your microphone, how you talk with it, and where you hear the others. Setup
//! shows the first of it.

use rune::{El, Tx, col, el, row};
use rune_kit::{Kit, Select, SelectOption};

use super::super::dispatch::dispatch;
use super::super::theme::{Theme, size};
use super::super::widgets::{
    Range, Variant, button, choice_of_words, form_row, live_meter, percent_slider, picker,
    select_field, slider, threshold_slider, with_figure,
};
use super::permissions_page::permission_row;
use super::shortcuts_page::shortcut_row;
use super::{Row, Section, advanced, control_width, item, offered, switch, trailing, whisper_page};
use crate::audio::DeviceChoice;
use crate::{
    App, Message, SettingsPage, audio_processing, keyboard, permissions, shortcuts, teamspeak_app,
    transmission,
};

pub(super) fn sections(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Section> {
    let [mut talking, mut listening] = basics(s, t, k, layer);
    talking.rows.push(suppression_row(s, t, k, layer));
    talking.rows.push(mic_start_row(s, t));
    listening.rows.push(even_out_voices_row(s, t, k));
    let mut rare = processing_rows(s, t, k, layer);
    rare.extend(release_row(s, t));
    rare.extend(whisper_page::to_you(s, t, k));
    vec![
        talking,
        listening,
        advanced(s, t, SettingsPage::Audio, rare),
    ]
}

/// What setup asks about sound: the devices, how loud, and when your voice is sent. The rest can
/// wait until somebody misses it.
pub fn audio(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
    let sections = basics(s, t, k, layer);
    col()
        .w_full()
        .gap(18.0)
        .children(sections.map(|section| section.render(t, None)))
}

/// Talking and Listening, as much of them as everybody needs.
fn basics(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> [Section; 2] {
    let mut talking = microphone_rows(s, t, k, layer);
    talking.extend(mode_rows(s, t, k));
    [
        Section::boxed(
            "talking",
            "Talking",
            "audio sound voice microphone capture transmission transmit send",
            talking,
        ),
        Section::boxed(
            "listening",
            "Listening",
            "audio sound playback hear",
            listening_rows(s, t, k, layer),
        ),
    ]
}

/// The microphone's row or the output's: what it is called, and what there is of its kind.
struct DeviceRow<'a> {
    key: &'static str,
    label: &'static str,
    /// What to say with none connected.
    none: &'static str,
    devices: &'a [DeviceChoice],
    /// The system's default, which stands for a device that is gone, too.
    default: Option<&'a DeviceChoice>,
    chosen: Option<&'a DeviceChoice>,
    choose: fn(Option<DeviceChoice>) -> Message,
}

impl DeviceRow<'_> {
    /// Offers the system's default and then every device, and names the one in use in the small
    /// line where the picker doesn't. A device that's unplugged stays chosen, and says so. The
    /// list goes by the devices' ids, so one that comes or goes while it is open moves no other.
    fn render(self, s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> El {
        /// Devices' own ids begin with the name of the system's audio, so none is this.
        const SYSTEM_DEFAULT: &str = "default";
        let gone = self.chosen.filter(|chosen| !self.devices.contains(chosen));
        let in_use = match (self.chosen, self.default) {
            (None, Some(device)) => Some(device.name.clone()),
            (None, None) => Some(self.none.to_owned()),
            (Some(_), Some(device)) if gone.is_some() => {
                Some(format!("Using {} until it's back.", device.name))
            }
            (Some(_), _) => None,
        };
        // The small line says so as well, and a narrow field has no room for both.
        let brief = self.default.is_some() && control_width(s) < size::FORM_CONTROL;
        let gone = gone.map(|device| match brief {
            true => device.name.clone(),
            false => format!("{} (not connected)", device.name),
        });
        let options = std::iter::once(SelectOption::new(SYSTEM_DEFAULT, "System default")).chain(
            self.devices
                .iter()
                .map(|device| SelectOption::new(device.id.as_str(), device.name.as_str())),
        );
        let (devices, choose) = (self.devices.to_vec(), self.choose);
        let select = Select::options(self.key, options)
            .current(Some(
                self.chosen.map_or(SYSTEM_DEFAULT, |device| &device.id),
            ))
            .current_label(gone)
            .label(self.label)
            .on_choose(move |s: &mut App, id: &str, tx: &mut Tx| {
                s.ui.open = None;
                let device = devices.iter().find(|device| device.id == id);
                if device.is_some() || id == SYSTEM_DEFAULT {
                    dispatch(s, tx, choose(device.cloned()));
                }
            });
        form_row(
            t,
            self.label,
            in_use.as_deref(),
            select_field(k, s, self.key, select, control_width(s), layer),
        )
    }
}

/// Which microphone, whether the system lets Flexspeak use it, and how loud it hears you.
fn microphone_rows(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    let busy = !s.idle();
    let testing = busy && s.loopback;
    let input_status: String = if busy {
        s.microphone_status().to_string()
    } else {
        "Test with headphones.".into()
    };
    let test = button(
        t,
        "mic-test",
        if testing { "Stop Test" } else { "Test" },
        None,
        if testing {
            Variant::Danger
        } else {
            Variant::Secondary
        },
        if s.server().stopping {
            None
        } else if testing {
            Some(Message::Stop)
        } else if !busy {
            Some(Message::TestAudio)
        } else {
            None
        },
    )
    .help(if busy && !testing {
        "Disconnect to test your microphone"
    } else {
        "Hear your own microphone"
    });
    let mut rows = vec![
        item(
            "Microphone",
            "microphone input device mic headset capture recording permission access privacy \
             allow system default",
            DeviceRow {
                key: "input-device",
                label: "Microphone",
                none: "No microphone is connected.",
                devices: &s.devices.inputs,
                default: s.devices.input.as_ref(),
                chosen: s.input.as_ref(),
                choose: Message::Input,
            }
            .render(s, t, k, layer),
        ),
        item(
            "Input level",
            "input level meter test microphone loopback hear myself",
            form_row(
                t,
                "Input level",
                Some(input_status.as_str()),
                trailing(
                    s,
                    row()
                        .w_full()
                        .gap(12.0)
                        .center_y()
                        .child(el().grow(1.0).min_w(0.0).child(live_meter(
                            t,
                            "input-meter",
                            s.input_meter(),
                            t.good,
                        )))
                        .child(test),
                ),
            ),
        ),
    ];
    rows.splice(1..1, access_row(s, t));
    rows
}

/// What the system says about the microphone, where it refuses it and there is no Permissions
/// page to say so.
fn access_row(s: &App, t: &Theme) -> Option<Row> {
    use permissions::Status;
    let kind = permissions::Kind::Microphone;
    let refused = matches!(
        s.permissions.status[kind.index()],
        Status::Denied | Status::NotDetermined
    );
    (refused && !offered(s, SettingsPage::Permissions)).then(|| {
        permission_row(
            s,
            t,
            kind,
            "Microphone access",
            "Nobody hears you until Flexspeak may use it.",
        )
    })
}

/// What you hear people through, and how loud.
fn listening_rows(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    let volume = s.playback_volume.percent();
    vec![
        item(
            "Headphones or speakers",
            "output playback device speakers headphones headset system default",
            DeviceRow {
                key: "output-device",
                label: "Headphones or speakers",
                none: "No headphones or speakers are connected.",
                devices: &s.devices.outputs,
                default: s.devices.output.as_ref(),
                chosen: s.output.as_ref(),
                choose: Message::Output,
            }
            .render(s, t, k, layer),
        ),
        item(
            "Volume",
            "output playback volume loudness louder quieter",
            form_row(
                t,
                "Volume",
                None,
                trailing(
                    s,
                    with_figure(
                        t,
                        percent_slider(
                            t,
                            "volume",
                            "Volume",
                            volume,
                            |s| s.playback_volume.percent(),
                            Message::PlaybackVolume,
                        ),
                        format!("{volume}%"),
                    ),
                ),
            ),
        ),
    ]
}

fn even_out_voices_row(s: &App, t: &Theme, k: &Kit) -> Row {
    item(
        "Even out voices",
        "even out voices level loudness quiet loud normalize equalize volume",
        form_row(
            t,
            "Even out voices",
            Some("Turns quiet people up and loud people down."),
            switch(
                "even-out-voices",
                "Even out voices",
                s.even_out_voices,
                true,
                k,
                |_, on| Message::EvenOutVoices(on),
            ),
        ),
    )
}

/// A processing change built from the applied options; `update` refuses it during a session.
fn processing_with(s: &App, change: impl FnOnce(&mut audio_processing::Settings)) -> Message {
    let mut next = s.audio_processing;
    change(&mut next);
    Message::AudioProcessing(next)
}

/// The one choice of what takes noise out of the microphone, of those this computer can run.
fn suppression_row(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Row {
    use audio_processing::Suppression;
    let options = s.audio_processing;
    let choices: Vec<Suppression> = Suppression::ALL
        .into_iter()
        .filter(|choice| choice.available())
        .collect();
    // Standard, chosen on another computer, does nothing on one that can't run it.
    let chosen = options.for_session(false).suppression();
    let detail = match chosen {
        Suppression::Off => "People hear your fans, hum and keyboard clicks.",
        Suppression::Standard => "Takes out fans, hum and other steady noise.",
        Suppression::Strong => "Takes out fans, hum, keyboard clicks and other clatter.",
    };
    item(
        "Noise suppression",
        "background fans hum noise strength level typing keyboard clicks clatter rnnoise webrtc off standard strong",
        form_row(
            t,
            "Noise suppression",
            Some(detail),
            picker(
                k,
                s,
                "noise-suppression",
                choices.iter().map(ToString::to_string).collect(),
                Some(chosen.to_string().as_str()),
                "Choose…",
                true,
                control_width(s),
                move |index| Message::AudioProcessing(options.with_suppression(choices[index])),
                layer,
            ),
        )
        .key("noise-suppression"),
    )
}

/// What else is done to your voice on its way out.
fn processing_rows(s: &App, t: &Theme, k: &Kit, layer: &mut Vec<El>) -> Vec<Row> {
    let mut rows = Vec::new();
    if !audio_processing::AVAILABLE {
        return rows;
    }
    let options = s.audio_processing;
    if options.suppression() == audio_processing::Suppression::Standard {
        let levels: Vec<String> = audio_processing::SuppressionLevel::ALL
            .iter()
            .map(ToString::to_string)
            .collect();
        rows.push(item(
            "Suppression level",
            "noise suppression strength",
            form_row(
                t,
                "Suppression level",
                Some("Higher levels take some voice with them."),
                picker(
                    k,
                    s,
                    "suppression-level",
                    levels,
                    Some(options.suppression_level.to_string().as_str()),
                    "Choose…",
                    true,
                    control_width(s),
                    move |index| {
                        Message::AudioProcessing(audio_processing::Settings {
                            suppression_level: audio_processing::SuppressionLevel::ALL[index],
                            ..options
                        })
                    },
                    layer,
                ),
            )
            .key("suppression-level"),
        ));
    }
    let switches = [
        form_row(
            t,
            "Automatic gain",
            Some("Keeps your voice at one level."),
            switch(
                "automatic-gain-switch",
                "Automatic gain",
                options.automatic_gain,
                true,
                k,
                |s, on| processing_with(s, |o| o.automatic_gain = on),
            ),
        )
        .key("automatic-gain"),
        form_row(
            t,
            "Echo cancellation",
            Some("Experimental. For loudspeakers only: with headphones it can swallow words."),
            switch(
                "echo-cancellation-switch",
                "Echo cancellation",
                options.echo_cancellation,
                true,
                k,
                |s, on| processing_with(s, |o| o.echo_cancellation = on),
            ),
        )
        .key("echo-cancellation"),
    ];
    let names = [
        (
            "Automatic gain",
            "control microphone volume loudness agc boost level my voice processing",
        ),
        (
            "Echo cancellation",
            "playback feedback loudspeakers processing aec",
        ),
    ];
    rows.extend(
        switches
            .into_iter()
            .zip(names)
            .map(|(e, (title, terms))| item(title, terms, e)),
    );
    rows
}

/// The three ways to talk, best for most people first.
const MODES: [(transmission::Mode, &str); 3] = [
    (transmission::Mode::VoiceActivation, "Voice Activation"),
    (transmission::Mode::PushToTalk, "Push to Talk"),
    (transmission::Mode::Continuous, "Always On"),
];

/// When people hear you, and what that needs: the key you hold, or how loud you have to be.
fn mode_rows(s: &App, t: &Theme, k: &Kit) -> Vec<Row> {
    const HOW: &str = "How you talk";
    const TERMS: &str = "transmission mode push to talk ptt voice activation activity vad \
                         continuous always on open microphone";
    let settings = s.transmission;
    // As its row shows it. In setup a key just chosen counts, though it isn't saved yet.
    let ptt_key = s.keybind_draft.push_to_talk.trim();
    let detail: String = match settings.mode {
        transmission::Mode::Continuous => "People hear you whenever you're unmuted.".into(),
        transmission::Mode::PushToTalk if !shortcuts::supported() => {
            "Global shortcuts are unavailable here. Choose another way.".into()
        }
        transmission::Mode::PushToTalk if ptt_key.is_empty() => {
            "Choose the key to hold below.".into()
        }
        transmission::Mode::PushToTalk => {
            format!(
                "People hear you while you hold {}.",
                keyboard::in_words(ptt_key)
            )
        }
        transmission::Mode::VoiceActivation if !audio_processing::AVAILABLE => {
            "Voice Activation needs Mac or Windows. Choose another way.".into()
        }
        transmission::Mode::VoiceActivation => "People hear you while you speak.".into(),
    };
    let choices = MODES.map(|(mode, name)| {
        let next = transmission::Settings { mode, ..settings };
        (name.to_owned(), Message::Transmission(next))
    });
    let chosen = MODES.iter().position(|(mode, _)| *mode == settings.mode);
    let mut rows = vec![item(
        HOW,
        format!("sensitivity threshold {TERMS}"),
        form_row(
            t,
            HOW,
            Some(detail.as_str()),
            choice_of_words(t, "transmission-mode", HOW, choices.into(), chosen),
        ),
    )];
    match settings.mode {
        transmission::Mode::Continuous => {}
        // The key itself, so push-to-talk is set up in one place.
        transmission::Mode::PushToTalk if shortcuts::supported() => {
            let name = "Push-to-talk key";
            // Said until another one than the usual is chosen.
            let usual = shortcuts::Keybinds::default().push_to_talk;
            let taken = s
                .teamspeak
                .taken
                .as_ref()
                .and_then(teamspeak_app::talk_here);
            let theirs = taken.is_some_and(|(_, talk)| talk.mode == settings.mode);
            let detail = (theirs && ptt_key == usual)
                .then_some("Your TeamSpeak key can't come over. Choose it here.");
            let binding = shortcuts::Binding::PushToTalk;
            rows.push(item(
                name,
                TERMS,
                shortcut_row(s, t, k, binding, name, detail).key("transmission-ptt-key"),
            ));
        }
        transmission::Mode::PushToTalk => {}
        transmission::Mode::VoiceActivation => rows.push(item(
            "Sensitivity",
            format!("voice threshold level decibel quiet loud {TERMS}"),
            form_row(
                t,
                "Sensitivity",
                Some("The bar turns green when you're loud enough to be heard."),
                trailing(
                    s,
                    with_figure(
                        t,
                        threshold_slider(
                            t,
                            "voice-threshold",
                            "Sensitivity",
                            i32::from(settings.voice_threshold_db),
                            format!("{} decibels", settings.voice_threshold_db),
                            THRESHOLD,
                            voice_meter(s),
                            |s| i32::from(s.transmission.voice_threshold_db),
                            move |value| {
                                Message::Transmission(transmission::Settings {
                                    voice_threshold_db: value.clamp(-60, 0) as i16,
                                    ..settings
                                })
                            },
                        ),
                        format!("{} dB", settings.voice_threshold_db),
                    ),
                ),
            )
            .key("voice-threshold"),
        )),
    }
    rows
}

/// How long you are still heard after letting go of push-to-talk, in that mode.
fn release_row(s: &App, t: &Theme) -> Option<Row> {
    let settings = s.transmission;
    if settings.mode != transmission::Mode::PushToTalk {
        return None;
    }
    let name = "Release delay";
    let delay = slider(
        t,
        "ptt-release",
        "Push-to-talk release delay",
        i32::from(settings.ptt_release_ms),
        format!("{} milliseconds", settings.ptt_release_ms),
        Range {
            min: 0,
            max: 500,
            step: 25,
            key_step: 25,
        },
        |s| i32::from(s.transmission.ptt_release_ms),
        move |value| {
            Message::Transmission(transmission::Settings {
                ptt_release_ms: value.clamp(0, 500) as u16,
                ..settings
            })
        },
    );
    let delay = with_figure(t, delay, format!("{} ms", settings.ptt_release_ms));
    Some(item(
        name,
        "push to talk ptt transmission delay releasing key",
        form_row(
            t,
            name,
            Some("People still hear you this long after you let go of the push-to-talk key."),
            trailing(s, delay),
        )
        .key("ptt-release"),
    ))
}

/// The voice threshold's scale in dBFS, on which your voice shows as well.
const THRESHOLD: Range = Range {
    min: -60,
    max: 0,
    step: 1,
    key_step: 2,
};

/// Your voice in the threshold's slider, moved to how loud it is now against where the handle is
/// now. It draws itself, so a new reading needs no new view.
fn voice_meter(s: &App) -> &[rune::Live<f32>; 2] {
    let handle = THRESHOLD.fraction(s.transmission.voice_threshold_db.into());
    // To a decibel, as the handle goes: a smaller move can't be told apart.
    let level =
        s.ui.voice_db
            .map_or(0.0, |db| THRESHOLD.fraction(db.round() as i32));
    let share = |of: f32, whole: f32| if whole > 0.0 { of / whole } else { 1.0 };
    let [under, over] = &s.ui.voice_meter;
    under.set(if level == 0.0 {
        0.0
    } else {
        share(level.min(handle), handle)
    });
    over.set(if level <= handle {
        0.0
    } else {
        share(level - handle, 1.0 - handle)
    });
    &s.ui.voice_meter
}

/// Reads how loud your voice is while the voice threshold is on screen, whether anybody hears it
/// or not, and moves it in the slider. False while there is nothing to read.
pub fn follow_voice(s: &mut App) -> bool {
    let shown = s.transmission.mode == transmission::Mode::VoiceActivation
        && (s.settings_page == Some(SettingsPage::Audio)
            || s.onboarding == Some(crate::onboarding::Step::Audio))
        && !s.ui.unseen;
    s.hub.measure_voice(shown);
    let running = shown && !s.idle();
    if !running {
        s.ui.voice_db = None;
    } else if let Some(db) = s.hub.voice_level() {
        s.ui.voice_db = Some(db);
    }
    voice_meter(s);
    running
}

/// Whether you arrive on a server muted.
fn mic_start_row(s: &App, t: &Theme) -> Row {
    use crate::settings::MicStart;
    let name = "When you connect";
    item(
        name,
        "when connecting start muted unmuted open microphone as i left it last remember join afk \
         muting",
        form_row(
            t,
            name,
            Some(match s.mic_start {
                MicStart::Muted => "You unmute yourself on every server.",
                MicStart::AsLeft => {
                    "Each server's microphone and sound go back to how you left them."
                }
            }),
            choice_of_words(
                t,
                "mic-start",
                name,
                MicStart::ALL
                    .into_iter()
                    .map(|start| (start.title().to_owned(), Message::MicStart(start)))
                    .collect(),
                MicStart::ALL.iter().position(|start| *start == s.mic_start),
            ),
        ),
    )
}
