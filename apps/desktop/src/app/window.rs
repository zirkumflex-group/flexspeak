//! The window and the tray icon: closing, hiding, coming back, and quitting.

use std::time::Instant;

#[cfg(windows)]
use crate::window_icon;
use crate::{
    App, Message, ServerSession, Task, client, hub, listed, settings, tray, updater, window_place,
};

/// How long a closed window's servers get to acknowledge the goodbye before the app quits
/// regardless: each session waits up to 2 s for its server, after stopping its streams.
const QUIT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(4);

/// Whether the window is in front: what the system says, or else what the window last heard.
pub fn in_front(focused: bool) -> bool {
    window_place::in_front().unwrap_or(focused)
}

impl App {
    /// Whether you have the window in front of you, so that you see what it shows. A minimized
    /// one can keep the focus.
    pub(super) fn in_front(&self) -> bool {
        in_front(self.window_focused) && !self.ui.unseen
    }

    pub(super) fn window_focus(&mut self, focused: bool) {
        self.window_focused = focused;
        if focused {
            // You may come from editing it.
            self.take_edits();
            self.window_hidden = false;
            self.missed.clear();
            self.losses_told.clear();
            self.tell_file_troubles();
            self.chat_seen();
        } else {
            // The next key pressed is for the other window, where the shortcuts have to
            // work.
            self.end_recording();
        }
    }

    /// Puts the window in front, out of the tray if need be, so a question in it is seen.
    fn come_forward(&self) {
        if !self.in_front()
            && let Some(handle) = &self.handle
        {
            handle.open();
        }
    }

    /// Hides the window and stays connected. Without a tray icon to come back from, the window
    /// is minimized instead.
    pub(super) fn hide_window(&mut self) {
        // Hiding it is an answer to whether to quit.
        self.close_prompt = false;
        self.window_focused = false;
        self.end_recording();
        // Hidden, the window can't be measured; its place is kept for saving at quit.
        if let Some(place) = window_place::current() {
            self.window_place = Some(place);
        }
        // Windows may shut down with the app in the tray, and nothing asks it to quit then.
        self.save_window_place();
        self.flush_unsaved();
        let Some(handle) = &self.handle else {
            self.window_hidden = self.tray_available();
            return;
        };
        if self.tray_available() {
            self.window_hidden = true;
            handle.hide();
        } else {
            #[cfg(windows)]
            window_icon::minimize();
            #[cfg(not(windows))]
            handle.minimize();
        }
    }

    /// Remembers where the window is, for the next launch to open there.
    pub(super) fn save_window_place(&mut self) {
        let Some(place) = window_place::current().or(self.window_place) else {
            return;
        };
        if self
            .saved
            .as_ref()
            .is_some_and(|saved| saved.window != Some(place))
        {
            self.save_preference(
                |saved| saved.window = Some(place),
                "The window's size and place were not saved",
            );
        }
    }
}

/// What leaving a server ends, or quitting.
#[derive(Debug, Clone, Copy, Default)]
pub struct CutOff {
    /// Your streams there.
    pub streams: usize,
    /// Files still being sent to its chat.
    pub sending: usize,
    /// Files being downloaded, which only quitting stops.
    pub saving: usize,
}

impl CutOff {
    /// Whether files wouldn't get through.
    pub(crate) fn files(self) -> bool {
        self.sending + self.saving > 0
    }
}

impl App {
    /// What leaving this server would cut off, or quitting, without one.
    pub(crate) fn cut_off(&self, server: Option<hub::SessionId>) -> CutOff {
        let mut cut = CutOff::default();
        if server.is_none() {
            cut.saving = self.previews.saving();
        }
        for session in self
            .sessions
            .iter()
            .filter(|session| !session.stopping && server.is_none_or(|server| server == session.id))
        {
            cut.streams += session.streaming.sharing.shares.len();
            cut.sending += session.files.under_way();
        }
        cut
    }

    /// Whether you are on a server or on your way to one: neither one you are leaving nor the
    /// microphone test counts.
    pub(crate) fn any_server(&self) -> bool {
        !self.loopback && self.sessions.iter().any(|session| !session.stopping)
    }

    /// What the window's close button does while connected.
    pub(crate) fn close_button(&self) -> settings::CloseButton {
        self.saved
            .as_ref()
            .map(|saved| saved.close_button)
            .unwrap_or_default()
    }

    pub(super) fn close_choice(&mut self, choice: Option<settings::CloseButton>) -> Task {
        self.close_prompt = false;
        let Some(choice) = choice else {
            return Task::none();
        };
        if self.close_remember {
            self.save_preference(
                |saved| saved.close_button = choice,
                "The close choice applies for now but was not saved",
            );
        }
        if choice == settings::CloseButton::HideToTray {
            self.hide_window();
        } else {
            return self.update(Message::Quit);
        }
        Task::none()
    }

    /// Asks whether to hide or quit.
    pub(super) fn ask_to_close(&mut self) {
        self.close_prompt = true;
        self.close_restarts = false;
        self.close_remember = false;
        self.come_forward();
    }

    /// Takes the question back once there is nothing left to stay for. One about a restart is
    /// answered then, by [`Self::restart_unasked`].
    pub(super) fn settle_close_prompt(&mut self) {
        self.close_prompt &= self.close_restarts || self.something_to_stay_for();
    }

    fn something_to_stay_for(&self) -> bool {
        self.any_server() || self.cut_off(None).files()
    }

    /// Restarts into the update that was asked for, once nothing the question was about is left.
    pub(super) fn restart_unasked(&mut self) -> Option<Task> {
        let over = self.close_prompt && self.close_restarts && !self.something_to_stay_for();
        over.then(|| self.restart_to_update())
    }

    /// Quits, but asks first while files are on their way. You can come back to a server and to a
    /// stream, so those are no reason to ask.
    pub(super) fn quit_or_ask(&mut self) -> Task {
        if self.cut_off(None).files() {
            self.ask_to_close();
            return Task::none();
        }
        self.update(Message::Quit)
    }

    /// Restarts into an update, but asks first while files are on their way, as quitting does.
    pub(super) fn restart_or_ask(&mut self) -> Task {
        if self.cut_off(None).files() {
            self.ask_to_close();
            self.close_restarts = true;
            return Task::none();
        }
        self.restart_to_update()
    }

    pub(super) fn restart_to_update(&mut self) -> Task {
        self.close_prompt = false;
        self.update_software(updater::Event::Restart)
    }

    pub(super) fn quit(&mut self) -> Task {
        self.close_prompt = false;
        self.save_rest();
        if self.idle() {
            return Task::Exit;
        }
        self.closing = true;
        // Quitting doesn't wait for a sound to finish.
        self.hub.hush();
        if let Some(handle) = &self.handle {
            // The window goes at once, so closing feels instant; each server is told
            // goodbye behind it. Should one not answer, the app quits anyway.
            handle.hide();
            let handle = handle.clone();
            let _ = std::thread::Builder::new()
                .name("quit-deadline".into())
                .spawn(move || {
                    std::thread::sleep(QUIT_DEADLINE);
                    handle.quit();
                });
        }
        let ids: Vec<_> = self.sessions.iter().map(|session| session.id).collect();
        for id in ids {
            if let Some(session) = self.session(id) {
                session.streaming.sharing.stop_capture(None);
            }
            self.send_to(id, client::Command::Stop);
            if let Some(session) = self.session_mut(id) {
                session.stopping = true;
            }
        }
        Task::none()
    }

    /// Whether the notification-area icon is there to bring a hidden window back.
    pub(crate) fn tray_available(&self) -> bool {
        tray::SUPPORTED && !self.appearance.hide_tray_icon
    }

    /// What the notification-area icon shows, or `None` for no icon: switched off, or quitting.
    pub(crate) fn tray_status(&self) -> Option<tray::Status> {
        if self.closing || self.appearance.hide_tray_icon || !tray::SUPPORTED {
            return None;
        }
        let (servers, coming): (Vec<_>, Vec<_>) = self
            .rail_sessions()
            .filter(|session| !session.stopping && !self.loopback)
            .partition(|session| session.connected);
        let deafened = servers.iter().all(|session| session.deafened);
        // Of the servers whose microphone is on: a server that hears you is never hidden
        // behind another one that doesn't.
        let open: Vec<_> = servers
            .iter()
            .filter(|session| !session.muted && !session.deafened)
            .copied()
            .collect();
        // Of those on their way, the ones you were on.
        let lost: Vec<_> = coming
            .iter()
            .filter(|session| session.reconnecting)
            .copied()
            .collect();
        let state = if servers.is_empty() {
            let waits = |session: &&ServerSession| session.retry_in(Instant::now()).is_some();
            if coming.is_empty() {
                tray::State::Offline
            } else if lost.is_empty() {
                tray::State::Connecting
            } else if lost.iter().all(waits) {
                tray::State::Lost
            } else {
                tray::State::Reconnecting
            }
        } else if open.iter().any(|session| session.hearing_you()) {
            tray::State::Talking
        } else if !open.is_empty() {
            tray::State::Open
        } else if deafened {
            tray::State::Deafened
        } else {
            tray::State::Muted
        };
        let about = [&open, &servers, &lost, &coming];
        let about = about.into_iter().find(|servers| !servers.is_empty());
        let about = about.unwrap_or(&coming);
        let names: Vec<_> = about.iter().map(|session| session.title()).collect();
        let shown = self.server();
        Some(tray::Status {
            state,
            server: listed(&names),
            // Which one the menu is about, where that isn't plain.
            shown: (self.rail_sessions().count() > 1).then(|| shown.title().to_owned()),
            leavable: self.active.is_some() && !shown.stopping && !self.loopback,
            switchable: self.voice_server().is_some(),
            muted: shown.muted,
            deafened: shown.deafened,
            unread: self.missed.iter().map(|missed| missed.count).sum(),
        })
    }

    pub(super) fn tray_disconnect(&mut self) {
        if let Some(id) = self.active {
            self.leave_server(id);
            if self.disconnect_prompt.is_some() {
                self.come_forward();
            }
        }
    }
}
