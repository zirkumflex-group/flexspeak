//! What reaches you while you look elsewhere: system notifications, sounds, and the log's lines.

use std::time::Instant;

use crate::{
    App, Message, ServerSession, Task, audio, chat, client, hub, notify, server_log, sounds, ui,
    window_place,
};

/// At most one system notification this often; the rest of a burst only flashes the taskbar.
const TOAST_GAP: std::time::Duration = std::time::Duration::from_secs(10);

/// A system notification, and what a click on it leads to.
pub(super) struct Toast {
    pub(super) title: String,
    pub(super) body: String,
    pub(super) about: notify::About,
}

/// Private messages and lines that name you, in one conversation, that came while another
/// window was in front.
pub struct Missed {
    pub(super) session: hub::SessionId,
    scope: chat::Scope,
    pub(super) count: u32,
    /// A notification said so: one for each conversation until you come back.
    told: bool,
}

impl App {
    /// Asks for attention to something the window doesn't show: while it is in the background,
    /// when its taskbar button flashes until it comes to the front, or because it is about a
    /// server that isn't on screen. `toast` shows as a system notification, one per `TOAST_GAP`
    /// at most.
    pub(super) fn background_attention(
        &mut self,
        id: Option<hub::SessionId>,
        toast: Option<Toast>,
    ) {
        let in_front = self.in_front();
        if in_front && (id.is_none() || id == self.active) {
            return;
        }
        if !in_front {
            window_place::flash(true);
        }
        let Some(toast) = toast else {
            return;
        };
        let now = Instant::now();
        if self
            .last_toast
            .is_some_and(|at| now.saturating_duration_since(at) < TOAST_GAP)
        {
            return;
        }
        self.last_toast = Some(now);
        self.show_toast(toast);
    }

    /// Shows a system notification.
    pub(super) fn show_toast(&mut self, toast: Toast) {
        let Toast { title, body, about } = toast;
        let link = self.notice_links.link(about);
        #[cfg(test)]
        {
            self.shown_toasts.push(title);
            self.toast_bodies.push(body);
            self.toast_links.push(link);
        }
        #[cfg(not(test))]
        notify::show(&title, &body, link);
    }

    /// Takes away the notifications of what is over by now: seen, answered or withdrawn. They
    /// would wait in Windows' notification centre for a click otherwise.
    pub(crate) fn settle_notices(&mut self) {
        let out = self.notice_links.out();
        let over: Vec<_> = out
            .filter(|about| !self.still_due(about))
            .cloned()
            .collect();
        for about in over {
            let Some(link) = self.notice_links.take_back(&about) else {
                continue;
            };
            #[cfg(test)]
            self.toast_links.retain(|shown| *shown != link);
            #[cfg(not(test))]
            notify::withdraw(link);
        }
    }

    /// Whether what a notification said still waits for you.
    fn still_due(&self, about: &notify::About) -> bool {
        use notify::About;
        match about {
            // Until you are back at the window, even from a server that is gone by then.
            About::Messages(id, scope) => self
                .missed
                .iter()
                .any(|missed| missed.told && missed.session == *id && missed.scope == *scope),
            About::Poke(id, key) => self.session(*id).map_or(!self.in_front(), |session| {
                session.pokes.iter().any(|poke| poke.key == *key)
            }),
            About::Watch(id) => self.session(*id).is_some_and(|session| {
                let mut shares = session.streaming.sharing.shares.iter();
                shares.any(|share| !share.requests.is_empty())
            }),
            About::Microphone(id) => {
                let on = self.ui.mic_open.as_ref();
                self.session(*id).is_some() && on.is_some_and(|on| on.servers.contains(id))
            }
            About::Server(address) => self.losses_told.contains(address),
            About::Caffeine => self.caffeine_low,
        }
    }

    /// Goes to what the clicked notification with this link was about. The window is on its way
    /// to the front, and stays as it is for a link from an earlier run or a server you've left.
    pub(super) fn open_notice(&mut self, link: &str) -> Task {
        use notify::About;
        if self.onboarding.is_some() {
            return Task::none();
        }
        let Some(about) = self.notice_links.about(link).cloned() else {
            return Task::none();
        };
        if let About::Messages(id, _)
        | About::Poke(id, _)
        | About::Watch(id)
        | About::Microphone(id) = &about
        {
            if self.session(*id).is_none_or(|session| session.stopping) {
                return Task::none();
            }
            let _ = self.update(Message::SwitchServer(*id));
        }
        match about {
            About::Messages(_, scope) => {
                return self.update(Message::Chat(chat::Action::Open(scope)));
            }
            // Its card lies over whatever is open, ready to answer; the others come after it.
            About::Poke(_, key) => {
                if self.server().pokes.has(&key) {
                    self.server_mut().pokes.bring_forward(&key);
                    self.ui.poke_reply.focused = true;
                }
            }
            About::Watch(_) | About::Microphone(_) => {
                self.leave_collection();
                self.chat_come_back();
            }
            // Its card, or the question for its password, lies over whatever is open.
            About::Server(_) => {}
            About::Caffeine => return self.update(Message::CaffeineLowClose(true)),
        }
        Task::none()
    }

    /// “ on Zirkumflex”, for the end of a sentence, while there are several servers it could be.
    pub(super) fn on_server(&self, id: hub::SessionId) -> String {
        let session = self.session(id).filter(|_| self.sessions.len() > 1);
        session.map_or_else(String::new, |session| format!(" on {}", session.title()))
    }

    /// Counts a message for you that came while another window was in front, for the tray icon,
    /// and says who it is from in a notification: only while the window is out of sight, where
    /// a flashing taskbar button may not be seen or isn't there, and once for a conversation
    /// until you come back. Never what was said, as notifications show on a locked screen too.
    pub(super) fn message_missed(&mut self, id: hub::SessionId, entry: &chat::Entry) {
        let known = self
            .missed
            .iter()
            .position(|missed| missed.session == id && missed.scope == entry.scope);
        let index = known.unwrap_or_else(|| {
            self.missed.push(Missed {
                session: id,
                scope: entry.scope.clone(),
                count: 0,
                told: false,
            });
            self.missed.len() - 1
        });
        let away = self.window_hidden || self.ui.unseen;
        let missed = &mut self.missed[index];
        missed.count = missed.count.saturating_add(1);
        if missed.told || !away || !self.message_notices {
            return;
        }
        missed.told = true;
        let on = self.on_server(id);
        self.show_toast(Toast {
            title: if entry.scope.is_private() {
                format!("{} sent you a message{on}", entry.from)
            } else {
                format!("{} mentioned you{on}", entry.from)
            },
            body: "Open Flexspeak to read it.".into(),
            about: notify::About::Messages(id, entry.scope.clone()),
        });
    }

    /// Plays an event's sound, if sounds are on and that one isn't turned off. It plays
    /// over any other that is going.
    pub(super) fn play_sound(&mut self, heard: impl Into<sounds::Heard>) {
        let heard = heard.into();
        let sound = heard.listed();
        if self.sound_cues && self.sounds.plays(sound) {
            #[cfg(test)]
            self.played_sounds.push(sound);
            self.send_sound(heard, sound.urgent());
        }
    }

    /// Plays a sound of something that happened on a server. Who comes and goes on one you
    /// aren't looking at isn't heard while you are deafened there. What is for you always is.
    pub(super) fn play_sound_from(&mut self, id: hub::SessionId, heard: impl Into<sounds::Heard>) {
        let heard = heard.into();
        let sound = heard.listed();
        let passing = match sound.group() {
            sounds::Group::People | sounds::Group::Contacts => true,
            sounds::Group::Streams => sound != sounds::Sound::WatchRequested,
            _ => false,
        };
        let deafened = self.session(id).is_some_and(|session| session.deafened);
        if !(passing && deafened && self.active != Some(id)) {
            self.play_sound(heard);
        }
    }

    /// Plays the sound now, for hearing it in Settings, whether or not it is switched on. With
    /// no server's devices open, it plays on its own.
    pub(super) fn preview_sound(&self, sound: sounds::Sound) {
        if !self.loopback && self.sessions.iter().any(|session| session.connected) {
            self.send_sound(sound.into(), true);
            return;
        }
        let gain = self.sounds.gain();
        if gain == 0.0 || cfg!(test) || ui::headless() {
            return;
        }
        let mut samples = sounds::samples(&self.sounds.pack, sound, &self.sound_bank);
        samples.iter_mut().for_each(|sample| *sample *= gain);
        audio::play_alone(self.output.clone(), samples, self.playback_volume.clone());
    }

    /// Hands the sound, from the chosen pack, to the output at the chosen volume.
    fn send_sound(&self, heard: sounds::Heard, urgent: bool) {
        let gain = self.sounds.gain();
        if gain == 0.0 {
            return;
        }
        let mut samples = sounds::samples(&self.sounds.pack, heard, &self.sound_bank);
        samples.iter_mut().for_each(|sample| *sample *= gain);
        self.hub.play(audio::Chime {
            id: heard.id(),
            urgent,
            samples,
        });
    }

    pub(super) fn save_sounds(&mut self) {
        let sounds = self.sounds.clone();
        self.save_preference(
            |saved| saved.sounds = sounds,
            "That sound choice applies for now but was not saved",
        );
    }
}

/// Which sound a channel change deserves. Connecting isn't a change, and neither is losing it.
pub(super) fn channel_sound(
    session: &mut ServerSession,
    next: &client::Snapshot,
) -> Option<sounds::Sound> {
    let kicked = std::mem::take(&mut session.kicked);
    let before = session.state.current.as_ref().map(|channel| channel.id);
    let after = next.current.as_ref().map(|channel| channel.id);
    let (Some(before), Some(after)) = (before, after) else {
        return None;
    };
    if before == after {
        return None;
    }
    let expected = session.expected_channel.take();
    if std::mem::take(&mut session.quiet_channel_change) || kicked {
        return None;
    }
    Some(if expected == Some(after) {
        sounds::Sound::JoinedChannel
    } else {
        sounds::Sound::MovedChannel
    })
}

/// The sound for what someone did. Your own moves already have their channel sounds.
pub(super) fn activity_sound(activity: &client::Activity) -> Option<sounds::Sound> {
    use client::ActivityKind::{
        Banned, ChannelGroupChanged, Connected, Disconnected, KickedFromChannel, KickedFromServer,
        LostConnection, Moved, MovedAway, RecordingStarted, RecordingStopped, ServerGroupAssigned,
        ServerGroupRevoked, TalkPowerGranted, TalkPowerRevoked, Whispered,
    };
    use sounds::Sound;
    if activity.is_self {
        return match activity.kind {
            KickedFromChannel => Some(Sound::KickedFromChannel),
            KickedFromServer => Some(Sound::Kicked),
            Banned => Some(Sound::Banned),
            TalkPowerGranted => Some(Sound::TalkPowerGranted),
            TalkPowerRevoked => Some(Sound::TalkPowerRevoked),
            ServerGroupAssigned => Some(Sound::ServerGroupAssigned),
            ServerGroupRevoked => Some(Sound::ServerGroupRevoked),
            ChannelGroupChanged => Some(Sound::ChannelGroupChanged),
            _ => None,
        };
    }
    if activity.entered_yours {
        return Some(match activity.kind {
            Connected => Sound::PersonConnected,
            Moved => Sound::PersonMovedIn,
            KickedFromChannel => Sound::PersonKickedIntoChannel,
            RecordingStarted => Sound::PersonRecordingStarted,
            RecordingStopped => Sound::PersonRecordingStopped,
            Whispered => Sound::WhisperReceived,
            _ => Sound::PersonJoinedChannel,
        });
    }
    activity.left_yours.then_some(match activity.kind {
        Disconnected => Sound::PersonDisconnected,
        LostConnection => Sound::PersonLostConnection,
        Moved | MovedAway => Sound::PersonMovedOut,
        KickedFromChannel => Sound::PersonKickedFromChannel,
        KickedFromServer => Sound::PersonKickedFromServer,
        Banned => Sound::PersonBanned,
        _ => Sound::PersonLeftChannel,
    })
}

pub(super) fn log_activity(log: &mut server_log::Log, activity: &client::Activity) {
    use client::ActivityKind::{
        Banned, ChannelGroupChanged, Connected, Disconnected, KickedFromChannel, KickedFromServer,
        LostConnection, Moved, MovedAway, RecordingStarted, RecordingStopped, ServerGroupAssigned,
        ServerGroupRevoked, Switched, SwitchedAway, TalkPowerGranted, TalkPowerRevoked, Whispered,
    };
    use server_log::Tone;
    let tone = match activity.kind {
        Connected => Tone::Arrived,
        Moved | Switched | RecordingStarted | RecordingStopped | TalkPowerGranted
        | TalkPowerRevoked | Whispered | ServerGroupAssigned | ServerGroupRevoked
        | ChannelGroupChanged => Tone::Moved,
        _ => Tone::Left,
    };
    // Who did it, and what they gave as the reason.
    let by = activity.by.words();
    let action = match (activity.kind, activity.is_self) {
        (Switched, true) => format!("joined {}", activity.channel),
        // They went themselves, or someone put them there.
        (Switched, false) => format!("joined {}", activity.channel),
        (Moved, true) => format!("were moved to {}{by}", activity.channel),
        (Moved, false) => format!("was moved to {}{by}", activity.channel),
        (SwitchedAway, _) => format!("left {}", activity.channel),
        (MovedAway, true) => format!("were moved out of {}{by}", activity.channel),
        (MovedAway, false) => format!("was moved out of {}{by}", activity.channel),
        (Connected, _) => "connected".to_owned(),
        (Disconnected, _) => "disconnected".to_owned(),
        (LostConnection, _) => "lost connection".to_owned(),
        (KickedFromChannel, true) => format!("were kicked from the channel{by}"),
        (KickedFromChannel, false) => format!("was kicked from the channel{by}"),
        (KickedFromServer, true) => format!("were kicked{by}"),
        (KickedFromServer, false) => format!("was kicked{by}"),
        (Banned, true) => format!("were banned{by}"),
        (Banned, false) => format!("was banned{by}"),
        (RecordingStarted, _) => "started recording".to_owned(),
        (RecordingStopped, _) => "stopped recording".to_owned(),
        (TalkPowerGranted, _) => "got talk power".to_owned(),
        (TalkPowerRevoked, _) => "lost talk power".to_owned(),
        (Whispered, _) => "whispered to you".to_owned(),
        (ServerGroupAssigned, _) => format!("were added to {}", activity.channel),
        (ServerGroupRevoked, _) => format!("were removed from {}", activity.channel),
        (ChannelGroupChanged, _) => format!("are now in {}", activity.channel),
    };
    let name = if activity.is_self {
        "You"
    } else {
        activity.name.as_str()
    };
    log.add(tone, name, action);
}
