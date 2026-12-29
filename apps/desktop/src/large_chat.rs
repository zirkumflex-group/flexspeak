//! The large chat, for servers where nobody shares a screen: there the chat takes the place of
//! the empty stage, and the line beside the channels can be dragged. Each saved server has its
//! own switch on Settings > Extras, off until somebody touches it. Without it a server looks as
//! it always did: its sidebar has one width and its chat stands over the stage's corner.
//!
//! A stream still gets the whole stage while you watch it, with the chat over its corner as
//! anywhere else. The large chat is back once you stop.

use crate::ui::{SIDEBAR, rail_width};
use crate::{App, Tab, settings};

/// The least the chat keeps beside a sidebar that is dragged wider.
pub const LEAST_CHAT: f32 = 360.0;
/// The narrowest the sidebar gets: any less, and its share row and buttons are cut.
pub const LEAST_SIDE: f32 = 180.0;

impl App {
    /// Whether the server on screen is one with the large chat.
    pub(crate) fn large_chat(&self) -> bool {
        !self.loopback
            && self
                .saved_at(&self.server().address)
                .is_some_and(|server| server.large_chat)
    }

    /// Whether the chat stands where the stage would, rather than over its corner or folded.
    pub(crate) fn chat_fills(&self) -> bool {
        let session = self.server();
        self.tab == Tab::Home
            && (session.connected || session.reconnecting)
            && !session.streaming.active()
            && self.large_chat()
    }

    /// Whether the chat is folded away to its button. The large one never is.
    pub(crate) fn chat_folded(&self) -> bool {
        self.chat_options.hidden && !self.chat_fills()
    }

    /// How wide the sidebar stands: as it was dragged where the server has the large chat, no
    /// wider than leaves the chat its room, and its one width everywhere else.
    pub(crate) fn side_width(&self) -> f32 {
        match self.sidebar_width {
            Some(width) if self.large_chat() => self.side_within(f32::from(width)),
            _ => SIDEBAR,
        }
    }

    /// `width` as far as the window has room for it.
    pub(crate) fn side_within(&self, width: f32) -> f32 {
        let most = self.window_size.0 - rail_width(self) - LEAST_CHAT;
        width.min(most).max(LEAST_SIDE).round()
    }

    /// Settings > Extras: a server's switch.
    pub(crate) fn switch_large_chat(&mut self, address: &str, on: bool) {
        tracing::info!(target: "flexspeak::extras", on, "large chat switched");
        let mut servers = self.servers.clone();
        let here = |server: &&mut settings::Server| server.address.trim() == address.trim();
        for server in servers.iter_mut().filter(here) {
            server.large_chat = on;
        }
        self.set_servers(servers);
    }

    /// Keeps the sidebar's width once a drag of it ended.
    pub(crate) fn save_side_width(&mut self) {
        let width = self.sidebar_width;
        self.save_preference(
            |saved| saved.sidebar_width = width,
            "The width applies for now but was not saved",
        );
    }
}
