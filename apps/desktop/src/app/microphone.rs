//! Your microphone and what you hear: muting and deafening per server, what the buttons show, and
//! the notices about it.

use std::time::Instant;

use flexspeak_api::usage::Metric;

use super::notices::Toast;
use crate::alerts::Source;
use crate::icons::Icon;
use crate::{
    App, ServerSession, audio, audio_processing, client, hub, listed, notify, resume, settings,
    sounds, transmission, ui,
};

/// How the microphone and the sound were on a server before an update's restart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MicBack {
    pub(super) muted: bool,
    pub(super) deafened: bool,
}

impl MicBack {
    pub(super) fn new(saved: &resume::Server) -> Option<Self> {
        (!saved.untouched).then_some(Self {
            muted: saved.muted,
            deafened: saved.deafened,
        })
    }
}

/// What ended the shares that are to go live again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interruption {
    Update,
    LostConnection,
    /// A change of channel, or the server. You asked for them again yourself.
    Ended,
}

impl Interruption {
    /// When they ran, as a notice says it.
    pub(super) fn before(self) -> &'static str {
        match self {
            Self::Update => "before the update",
            Self::LostConnection => "before the connection dropped",
            Self::Ended => "before",
        }
    }
}

impl App {
    /// The servers whose microphone and sound can be switched, as the rail has them.
    pub(crate) fn switchable(&self) -> Vec<&ServerSession> {
        self.rail_sessions()
            .filter(|session| !self.loopback && session.controls_reachable())
            .collect()
    }

    /// Mutes or unmutes you on one server: its mark on the rail did, or the mute button, its key
    /// or the tray while it is on screen.
    pub(super) fn toggle_mute(&mut self, id: hub::SessionId) {
        let servers = self.switchable();
        if let Some(session) = servers.iter().find(|session| session.id == id) {
            let value = !session.muted;
            self.mute_on(&[id], value);
        }
    }

    pub(super) fn toggle_deafen(&mut self, id: hub::SessionId) {
        let servers = self.switchable();
        if let Some(session) = servers.iter().find(|session| session.id == id) {
            let value = !session.deafened;
            self.deafen_on(&[id], value);
        }
    }

    /// Whether you are muted on the server on screen and no other hears you either: what you say
    /// goes nowhere, and unmuting there changes that.
    pub(crate) fn muted_everywhere(&self) -> bool {
        let heard = self.switchable().iter().any(|s| !s.muted && !s.deafened);
        !heard && self.voice_server().is_some_and(|session| session.muted)
    }

    /// The server the voice buttons, their keys and the tray are about: the one on screen, unless
    /// its microphone can't be switched yet.
    pub(crate) fn voice_server(&self) -> Option<&ServerSession> {
        let shown = Some(self.server());
        shown.filter(|session| !self.loopback && session.controls_reachable())
    }

    /// Whether the channel you are in on the server on screen is what keeps you quiet there.
    pub(crate) fn blocked_here(&self) -> bool {
        self.voice_server().is_some_and(ServerSession::blocks_you)
    }

    /// Whether a missing device is what keeps you quiet there, as everywhere. That goes before
    /// what a channel says about it.
    pub(crate) fn lacking_here(&self) -> bool {
        self.voice_server()
            .is_some_and(ServerSession::lacks_devices)
    }

    /// Whether another server hears you while the one on screen doesn't.
    pub(crate) fn heard_elsewhere(&self) -> bool {
        self.voice_server()
            .is_some_and(|session| !session.hears_you())
            && self.microphone_open_anywhere()
    }

    /// Servers in a sentence, in the rail's order: their names, or how many past three.
    pub(crate) fn named(&self, ids: &[hub::SessionId]) -> String {
        if ids.len() > 3 {
            return format!("{} servers", ids.len());
        }
        let names: Vec<_> = self
            .rail_sessions()
            .filter(|session| ids.contains(&session.id))
            .map(ServerSession::title)
            .collect();
        listed(&names)
    }

    /// Unmutes you on this server and mutes you on every other.
    pub(super) fn talk_only_on(&mut self, id: hub::SessionId) {
        let servers = self.switchable();
        if !servers.iter().any(|session| session.id == id) {
            return;
        }
        let others = servers.iter().filter(|s| s.id != id && !s.muted);
        let others: Vec<_> = others.map(|session| session.id).collect();
        let deafened = servers.iter().any(|s| s.id == id && s.deafened);
        for other in others {
            self.set_muted(other, true);
            self.note_microphone(other);
        }
        if deafened {
            self.set_deafened(id, false);
        }
        self.mute_those_coming(id);
        self.mute_on(&[id], false);
    }

    /// Has every other server that hasn't got through yet come up muted, whatever it was to do.
    fn mute_those_coming(&mut self, but: hub::SessionId) {
        let as_left = self.mic_start == settings::MicStart::AsLeft;
        let left = self.saved.as_ref().filter(|_| as_left);
        for session in self.sessions.iter_mut().filter(|s| s.id != but) {
            if session.controls_reachable() {
                continue;
            }
            let left = left.and_then(|saved| saved.mic_left.get(session.address.trim()));
            let mic = session.mic.unwrap_or_else(|| MicBack {
                deafened: left.is_some_and(|left| left.deafened),
                ..MicBack::default()
            });
            session.mic = Some(MicBack { muted: true, ..mic });
        }
    }

    /// Switches the microphone on these servers, with one sound for all.
    fn mute_on(&mut self, ids: &[hub::SessionId], value: bool) {
        for id in ids {
            self.set_muted(*id, value);
            self.note_microphone(*id);
        }
        if value {
            self.recap_note(Metric::Mutes, 1);
        }
        self.ui.mic_open = None;
        self.ui.muted_talk = None;
        // Whoever just muted knows it, and goes on talking to somebody in the room.
        self.ui.muted_talk_after = Some(Instant::now() + ui::JUST_MUTED);
        self.play_sound(if value {
            sounds::Sound::MicOff
        } else {
            sounds::Sound::MicOn
        });
    }

    fn deafen_on(&mut self, ids: &[hub::SessionId], value: bool) {
        for id in ids {
            self.set_deafened(*id, value);
            self.note_microphone(*id);
        }
        if value {
            self.recap_note(Metric::Deafens, 1);
        }
        self.ui.mic_open = None;
        self.ui.muted_talk = None;
        self.play_sound(if value {
            sounds::Sound::Deafened
        } else {
            sounds::Sound::Undeafened
        });
    }

    pub(super) fn set_muted(&mut self, id: hub::SessionId, value: bool) {
        self.alerts.begin_in(id.0, Source::Controls);
        if self.send_to(id, client::Command::Mute(value))
            && let Some(session) = self.session_mut(id)
        {
            session.muted = value;
            session.controls_pending = true;
        }
    }

    pub(super) fn set_deafened(&mut self, id: hub::SessionId, value: bool) {
        self.alerts.begin_in(id.0, Source::Controls);
        if self.send_to(id, client::Command::Deafen(value))
            && let Some(session) = self.session_mut(id)
        {
            session.deafened = value;
            session.controls_pending = true;
        }
    }

    /// Notes how the microphone and the sound are left on a server, while connecting goes back
    /// to that. A file of this computer's own: it isn't synced.
    pub(super) fn note_microphone(&mut self, id: hub::SessionId) {
        if self.mic_start != settings::MicStart::AsLeft || self.loopback {
            return;
        }
        let Some(session) = self
            .session(id)
            .filter(|session| session.connected || session.reconnecting)
        else {
            return;
        };
        let address = session.address.trim().to_owned();
        let left = settings::MicLeft {
            muted: session.muted,
            deafened: session.deafened,
        };
        let known = |saved: &settings::Settings| saved.mic_left.get(&address) == Some(&left);
        if self.saved.as_ref().is_some_and(|saved| !known(saved)) {
            self.save_preference(
                |saved| {
                    saved.mic_left.insert(address, left);
                },
                "How you left the microphone was not saved",
            );
        }
    }

    /// Notes it on every server you are on. From when that is chosen it counts how you leave one,
    /// starting with how it is.
    pub(super) fn note_microphones(&mut self) {
        let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
        for id in ids {
            self.note_microphone(id);
        }
    }

    /// Whether what you say goes out to this server by itself, and not only while a key is held.
    pub(crate) fn microphone_open(&self, id: hub::SessionId) -> bool {
        !self.loopback
            && self.transmission.mode != transmission::Mode::PushToTalk
            && self.session(id).is_some_and(ServerSession::hears_you)
    }

    /// Whether anyone hears you, on any server: there is one microphone.
    pub(super) fn microphone_open_anywhere(&self) -> bool {
        if self.loopback {
            self.server().connected && !self.server().stopping
        } else {
            self.sessions.iter().any(ServerSession::hears_you)
        }
    }

    /// Says that people hear you on a server you came to, on screen or not: on the window, and
    /// in a system notification while that is out of sight, as when Flexspeak starts with
    /// Windows. Several that come up together share the notice.
    pub(super) fn microphone_came_on(&mut self, id: hub::SessionId) {
        if let Some(session) = self.session_mut(id) {
            session.mic_notice_due = session.lacks_devices();
        }
        if !self.mic_on_notice || !self.microphone_open(id) {
            return;
        }
        let mut servers = self.ui.mic_open.take().map_or(Vec::new(), |on| on.servers);
        servers.retain(|other| *other != id && self.microphone_open(*other));
        servers.push(id);
        self.ui.mic_open = Some(ui::MicOpen {
            servers,
            until: Instant::now() + ui::MIC_NOTICE,
        });
        if (self.window_hidden || self.ui.unseen)
            && let Some(session) = self.session(id)
        {
            let server = session.title().to_owned();
            self.show_toast(Toast {
                title: "Your microphone is on".into(),
                body: format!("You're connected to {server}, and people there can hear you."),
                about: notify::About::Microphone(id),
            });
        }
    }

    pub(super) fn mic_notice_mute(&mut self) {
        let named = self.ui.mic_open.take().map_or(Vec::new(), |on| on.servers);
        let named = named.into_iter().filter(|id| self.microphone_open(*id));
        let named: Vec<_> = named.collect();
        if !named.is_empty() {
            self.mute_on(&named, true);
        }
    }

    /// Once a second: tells you that you're muted when you talk all the same, at most once a
    /// minute. A notice does while the window is in view, and a sound while it isn't, be it
    /// hidden, minimized or `covered` by a full-screen game. Each has a switch of its own, and the
    /// microphone is listened to only while the one that is due could come. True when the notice
    /// came up.
    pub(crate) fn watch_muted_talk(&mut self, now: Instant, covered: bool) -> bool {
        use sounds::Sound::TalkingWhileMuted;
        let away = self.window_hidden || self.ui.unseen || covered;
        let heard = self.sound_cues && self.sounds.plays(TalkingWhileMuted);
        let could_talk = self.voice_server().is_some_and(|session| {
            session.connected
                && !session.deafened
                && !session.state.silenced
                && session.voiceless().is_none()
        });
        let wanted = if away { heard } else { self.muted_notice };
        let listen = wanted
            && self.muted_everywhere()
            && could_talk
            && self.ui.muted_talk_after.is_none_or(|at| now >= at);
        self.hub.listen_while_muted(listen);
        if !(self.hub.talked_while_muted() && listen) {
            return false;
        }
        if away {
            self.play_sound(TalkingWhileMuted);
        } else {
            self.ui.muted_talk = Some(now + ui::MIC_NOTICE);
        }
        self.ui.muted_talk_after = Some(now + ui::MUTED_TALK_GAP);
        self.recap_note(Metric::MutedTalk, 1);
        !away
    }

    pub(crate) fn microphone_status(&self) -> &'static str {
        if !self.server().connected || self.server().stopping {
            "Not in use"
        } else if self.loopback {
            match (self.transmission.mode, self.server().transmitting) {
                (transmission::Mode::PushToTalk, false) => "Hold your push-to-talk key",
                (transmission::Mode::VoiceActivation, false) => "Say something",
                _ => "Only you hear yourself",
            }
        } else if self.server().voiceless().is_some() {
            "Nobody hears you"
        } else if self.server().deafened {
            "Muted (deafened)"
        } else if self.server().muted {
            "Muted"
        } else if self.server().state.silenced {
            "Your channel doesn't let you talk"
        } else {
            match (self.transmission.mode, self.server().transmitting) {
                (transmission::Mode::PushToTalk, false) => "Waiting for push-to-talk",
                (transmission::Mode::VoiceActivation, false) => "Waiting for speech",
                (transmission::Mode::Continuous, _) => "Unmuted",
                _ => "Sending your voice",
            }
        }
    }

    /// Whether your microphone is on for the server on screen, as the button under its channels
    /// says. The rail has the others.
    pub(crate) fn microphone_icon(&self) -> Icon {
        if self.loopback && self.microphone_open_anywhere() || self.server().microphone_on() {
            Icon::Mic
        } else {
            Icon::MicOff
        }
    }

    /// Whether you hear the server on screen.
    pub(crate) fn playback_icon(&self) -> Icon {
        if self.server().deafened {
            Icon::HeadphoneOff
        } else {
            Icon::Headphones
        }
    }

    /// The bar under the voice buttons, moved to the level now while the server on screen hears
    /// you. It draws itself, so a new reading needs no new view.
    pub(crate) fn microphone_meter(&self) -> &rune::Live<f32> {
        let heard = if self.loopback {
            self.microphone_open_anywhere()
        } else {
            self.server().hears_you()
        };
        self.ui
            .microphone_meter
            .set(meter_step(self.microphone_meter_level(heard)));
        &self.ui.microphone_meter
    }

    /// The bar in Settings, which is about the microphone itself: any server will do.
    pub(crate) fn input_meter(&self) -> &rune::Live<f32> {
        let open = self.microphone_open_anywhere();
        self.ui
            .input_meter
            .set(meter_step(self.microphone_meter_level(open)));
        &self.ui.input_meter
    }

    pub(super) fn microphone_meter_level(&self, open: bool) -> f32 {
        if open {
            self.level.sqrt().min(1.0)
        } else {
            0.0
        }
    }

    pub(super) fn set_audio_processing(&mut self, options: audio_processing::Settings) {
        // Without WebRTC only strong suppression runs; refuse to turn the rest on. A
        // file from another computer may have it on, which stays for that computer.
        let suppression = options.suppression();
        let kept = suppression.available()
            && options == self.audio_processing.with_suppression(suppression);
        if kept || options.for_session(false) == options {
            self.audio_processing = options;
            self.save_audio();
        }
    }

    pub(super) fn set_transmission(&mut self, settings: transmission::Settings) {
        if settings.validate().is_ok() {
            let mode_changed = settings.mode != self.transmission.mode;
            self.transmission = settings;
            if mode_changed {
                self.save_audio();
            } else {
                // A slider: the running audio follows it, the file waits for the end.
                self.audio_unsaved = true;
                self.retune_audio();
            }
        }
    }

    /// Reopens whatever audio is running, the servers' or the microphone test's, with the
    /// devices and voice settings chosen now.
    pub(crate) fn retune_audio(&mut self) {
        self.hub.retune(hub::Retune {
            input: self.input.clone(),
            output: self.output.clone(),
            processing: self.audio_processing,
            transmission: self.transmission,
        });
    }

    /// Stores the playback volume and voice settings, and hands them to the devices that are
    /// open, so a change applies during a session too.
    pub(crate) fn save_audio(&mut self) {
        self.audio_unsaved = false;
        let volume = self.playback_volume.percent();
        let (processing, transmission) = (self.audio_processing, self.transmission);
        self.save_preference(
            |saved| {
                saved.playback_volume_percent = volume;
                saved.audio_processing = processing;
                saved.transmission = transmission;
            },
            "That audio choice applies for now but was not saved",
        );
        self.retune_audio();
    }

    /// Saves the chosen devices' names with their ids, and the new id Windows gave a device
    /// found by its name, so both find it next time. Only a choice that was saved, and only once
    /// it's plugged in: a default stays unsaved, and an unplugged one stays as saved.
    pub(crate) fn remember_devices(&mut self) {
        let Some(saved) = &self.saved else {
            return;
        };
        let plugged_in = |chosen: &Option<audio::DeviceChoice>,
                          devices: &[audio::DeviceChoice],
                          id: &Option<String>,
                          name: &Option<String>| {
            chosen
                .as_ref()
                .filter(|chosen| id.is_some() && devices.contains(chosen))
                .filter(|chosen| {
                    id.as_deref() != Some(&chosen.id) || name.as_deref() != Some(&chosen.name)
                })
                .cloned()
        };
        let input = plugged_in(
            &self.input,
            &self.devices.inputs,
            &saved.input_device_id,
            &saved.input_device_name,
        );
        let output = plugged_in(
            &self.output,
            &self.devices.outputs,
            &saved.output_device_id,
            &saved.output_device_name,
        );
        if input.is_none() && output.is_none() {
            return;
        }
        self.save_preference(
            |saved| {
                if let Some(input) = input {
                    saved.input_device_id = Some(input.id);
                    saved.input_device_name = Some(input.name);
                }
                if let Some(output) = output {
                    saved.output_device_id = Some(output.id);
                    saved.output_device_name = Some(output.name);
                }
            },
            "The audio devices were found but not saved",
        );
    }
}

/// "a", "a and b", "a, b and c".
pub(super) fn spoken_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the microphone meter shows for a reading from 0 to 1: one of 32 steps, as smaller moves
/// can't be told apart on its bar, and nothing below -60 dB. So a quiet room draws nothing.
fn meter_step(reading: f32) -> f32 {
    const STEPS: f32 = 32.0;
    const FLOOR: f32 = 0.031_6;
    if reading < FLOOR {
        0.0
    } else {
        (reading * STEPS).round() / STEPS
    }
}
