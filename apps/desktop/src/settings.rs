//! What is kept between launches, as `settings.json` has it.

mod file;
mod look;
mod server;
mod synced;

use crate::shortcuts::Keybinds;
pub use crate::{chat::Settings as Chat, client::UserAudio};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub use file::{
    GOES_ON, NOT_KEPT, Stamp, debug_logging_saved, load, path, save, save_over, spare_name, stamp,
    unreadable,
};
pub use look::{Appearance, ColorScheme, ThemeName};
pub use server::{DefaultChannel, Server, also_called, usual_identity};
pub use synced::Synced;
use synced::lenient;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Saved servers, in the order the home screen lists them. One is connected at a time.
    #[serde(default)]
    pub servers: Vec<Server>,
    /// The single server of files written before the list. Loading moves it to the front of
    /// `servers`, and it is never written again.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub server_address: String,
    pub nickname: String,
    pub playback_volume_percent: u8,
    /// Brings everyone you hear to one level (`flexspeak_leveler`). People can be left out one
    /// by one in `user_audio`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub even_out_voices: bool,
    /// Brings every watched stream's sound to one level, a little under voices
    /// (`flexspeak_leveler::STREAMS`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub even_out_streams: bool,
    /// Turns every watched stream down while someone talks (`crate::streaming::duck`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lower_streams: bool,
    pub audio_processing: crate::audio_processing::Settings,
    pub transmission: crate::transmission::Settings,
    pub keybinds: Keybinds,
    /// Settings > Whisper: the lists, the reply key, and whether whispers to you are heard.
    #[serde(skip_serializing_if = "crate::whisper::Settings::is_default")]
    pub whisper: crate::whisper::Settings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_device_id: Option<String>,
    /// The chosen devices' names: they find a device again when Windows gives it a new id, and
    /// name it while it's unplugged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_device_name: Option<String>,
    /// Whether the status bar was folded, in the versions that had one. Kept as read, so older
    /// files still load and an older version finds its own again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub footer_hidden: bool,
    /// New releases download in the background; installing still waits for Restart.
    #[serde(skip_serializing_if = "is_true")]
    pub auto_download_updates: bool,
    /// Settings > Streaming: what you share as an update restarts the app, or as the connection
    /// drops, goes live again afterwards (`crate::resume::Share`).
    #[serde(skip_serializing_if = "is_true")]
    pub share_after_update: bool,
    /// Saved straight away when changed.
    #[serde(skip_serializing_if = "Appearance::is_default")]
    pub appearance: Appearance,
    /// What you've set for other people, by identity. Only changes what you hear.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub user_audio: BTreeMap<String, UserAudio>,
    /// Each streamer's stream volume in percent, by identity; streams at 100% stay out.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub stream_volumes: BTreeMap<String, u16>,
    /// The streamers whose stream sound you muted, by identity. Their saved volume stays,
    /// for when you unmute them.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub stream_muted: BTreeSet<String>,
    /// The people whose streams are joined as soon as they go live in your channel, by identity.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub auto_watch: BTreeSet<String>,
    /// Settings > Friends: your friends and blocked people, and whether they are marked. Blocking
    /// somebody also mutes them, which is in `user_audio`.
    #[serde(skip_serializing_if = "crate::contacts::Settings::is_default")]
    pub contacts: crate::contacts::Settings,
    /// Settings > Extras: the switches somebody touched.
    #[serde(skip_serializing_if = "crate::extras::Chosen::is_default")]
    pub extras: crate::extras::Chosen,
    /// Whether the account had cans when it was last looked at: the Monster page is on for those
    /// who use it and never chose. It stays here, as every computer finds it out by itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monster_used: Option<bool>,
    /// Whether the app plays its short event sounds at all.
    #[serde(skip_serializing_if = "is_true")]
    pub sound_cues: bool,
    /// Leaves server query logins (`serveradmin`, bots on the query port) out of the channel
    /// tree and the activity feed.
    #[serde(skip_serializing_if = "is_true")]
    pub hide_system_clients: bool,
    #[serde(skip_serializing_if = "crate::sounds::Settings::is_default")]
    pub sounds: crate::sounds::Settings,
    /// The quality, access and sound screen sharing last used.
    #[serde(skip_serializing_if = "crate::streaming::publishing::ShareDefaults::is_default")]
    pub share: crate::streaming::publishing::ShareDefaults,
    /// Whether you picked Private in the share dialog yourself, or Public since: then a share
    /// started with one press is private, too. `None` until you pick either. The `access` in
    /// `share` can't tell, as it starts on private. Beside `share` rather than in it: builds up to
    /// 192 can't read a `share` with something new in it.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub share_private: Option<bool>,
    /// The output picked last in the share dialog to take the sound from, unless that is the
    /// system's default. Beside `share` rather than in it: that travels with the account, and an
    /// output belongs to one computer.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub share_output: Option<crate::audio::DeviceChoice>,
    /// Settings > Streaming. Saved straight away when changed.
    #[serde(skip_serializing_if = "Streaming::is_default")]
    pub streaming: Streaming,
    /// Where the other streams go and whether stream details show.
    #[serde(skip_serializing_if = "StreamView::is_default")]
    pub stream_view: StreamView,
    /// Drawing on streams, for whoever has that on in Settings > Extras. Saved straight away when
    /// changed.
    #[serde(skip_serializing_if = "Drawing::is_default")]
    pub drawing: Drawing,
    /// Kept as written, so one bad entry can't stop the settings from loading.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub custom_themes: Vec<serde_json::Value>,
    /// A release running from Downloads or a disk image no longer offers to install itself.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip_install_prompt: bool,
    /// What the window's close button does while a server is connected.
    #[serde(skip_serializing_if = "CloseButton::is_default")]
    pub close_button: CloseButton,
    /// Where the window was and how big when it last closed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowPlace>,
    /// The server log's height at the sidebar's foot, and whether it is folded away.
    #[serde(skip_serializing_if = "LogPane::is_default")]
    pub log_pane: LogPane,
    /// Whether your share in the sidebar listed who watches under it, in the versions where that
    /// unfolded. Kept as read, as `footer_hidden` is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub share_viewers_open: bool,
    /// The sidebar's width, in points, once dragged. It counts on servers with the large chat
    /// only (`crate::large_chat`); versions before that had it for all of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<u16>,
    /// How tall the chat stands over the stage's corner, in points, once dragged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_height: Option<u16>,
    /// The channels folded away in the tree, by server address, as they were left.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub collapsed_channels: BTreeMap<String, BTreeSet<u64>>,
    /// The sections of a large server's tree opened by hand, so they show their empty channels
    /// too, by server address and the spacer that heads each.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub open_sections: BTreeMap<String, BTreeSet<u64>>,
    /// Those closed by hand. The rest are as `crate::ui::sections` has them.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub closed_sections: BTreeMap<String, BTreeSet<u64>>,
    /// The servers, by address, where you see the people of your own channel only.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub own_channel_only: BTreeSet<String>,
    /// Settings > Chat. Saved straight away when changed.
    #[serde(skip_serializing_if = "Chat::is_default")]
    pub chat: Chat,
    /// Settings > Notifications: while the window is out of sight, a notification says who wrote
    /// to you.
    /// Beside `chat` rather than in it, so a version of the app without it keeps the rest of
    /// what travels there.
    #[serde(skip_serializing_if = "is_true")]
    pub message_notices: bool,
    /// Settings > Profile: crashes and problems are reported. Asked on each computer, so it
    /// doesn't travel; left out until it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem_reports: Option<bool>,
    /// Settings > Audio: whether the microphone comes on by itself on connecting.
    #[serde(skip_serializing_if = "MicStart::is_default")]
    pub mic_start: MicStart,
    /// How the microphone and the sound were left on each server, by its address, for
    /// `MicStart::AsLeft`. Noted only while that is chosen, and kept on this computer.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mic_left: BTreeMap<String, MicLeft>,
    /// Settings > Notifications: a notice says that you're muted when you talk all the same.
    #[serde(skip_serializing_if = "is_true")]
    pub muted_notice: bool,
    /// Settings > Notifications: a notice says that your microphone is on when a server connects
    /// with it open.
    #[serde(skip_serializing_if = "is_true")]
    pub mic_on_notice: bool,
    /// The switches under the Monster page's caffeine chart. Saved straight away when changed.
    #[serde(skip_serializing_if = "Caffeine::is_default")]
    pub caffeine: Caffeine,
    /// The switch among those for telling your channel about a card you opened. Beside
    /// `caffeine`, as `message_notices` is beside `chat`.
    #[serde(skip_serializing_if = "is_true")]
    pub announce_cards: bool,
    /// Your weight in kilograms, if you gave it under the caffeine chart, for a half-life
    /// nearer your own. Kept on this computer: it is no part of `Synced`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caffeine_weight_kg: Option<u32>,
    /// The backend address typed in Settings before it was built into the app
    /// (`FLEXSPEAK_BACKEND_URL`). Read so older files still load, and so a session from
    /// another server is dropped; never written again.
    #[serde(rename = "monster_server", skip_serializing)]
    pub retired_server: Option<String>,
    /// The session with the backend, sealed with DPAPI (`secret::protect`). Windows only:
    /// other systems keep it in `backend-session` beside this file. Older files call it
    /// `monster_session`; the next save writes the new name.
    #[serde(alias = "monster_session", skip_serializing_if = "Option::is_none")]
    pub backend_session: Option<String>,
    /// The old switch for settings sync, which is now always on while signed in. Read so older
    /// files still load; never written again.
    #[serde(rename = "settings_sync", skip_serializing)]
    pub retired_settings_sync: Option<bool>,
    /// The version of the account's settings this computer last saw; 0 for none. Forgotten on
    /// signing out, so the next account starts by comparing.
    #[serde(skip_serializing_if = "is_zero")]
    pub settings_sync_version: i64,
    /// Settings > General: the log file gets debug detail too (`crate::diagnostics`). Stays
    /// on this computer; saved straight away when changed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub debug_logging: bool,
    /// Settings > Appearance > Interface Size, in percent of the usual size. Stays on this
    /// computer, since it suits one screen and not another; saved straight away when changed.
    #[serde(skip_serializing_if = "is_usual_size")]
    pub interface_size: u16,
}

/// The sizes Settings > Appearance offers, in percent.
pub const INTERFACE_SIZES: [u16; 4] = [100, 110, 125, 150];

fn is_usual_size(value: &u16) -> bool {
    *value == 100
}

/// What the window's close button does while connected (Settings > General).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CloseButton {
    /// The app disconnects and quits, as it does when nothing is connected.
    #[default]
    Quit,
    /// The window hides and every server stays connected.
    HideToTray,
    /// A dialog offers to hide to the tray or quit.
    Ask,
}

impl CloseButton {
    pub const ALL: [Self; 3] = [Self::Quit, Self::HideToTray, Self::Ask];

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Quit => "Quit",
            Self::HideToTray => "Hide to Tray",
            Self::Ask => "Ask",
        }
    }
}

/// How the microphone starts on a server you connect to (Settings > Audio).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum MicStart {
    /// Muted, whatever it was before: nobody hears you until you say so.
    #[default]
    Muted,
    /// As it was when you were last on that server, and muted where you never were.
    AsLeft,
}

impl MicStart {
    pub const ALL: [Self; 2] = [Self::Muted, Self::AsLeft];

    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Muted => "Start Muted",
            Self::AsLeft => "As I Left It",
        }
    }
}

/// How the microphone and the sound were left on a server.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MicLeft {
    pub muted: bool,
    pub deafened: bool,
}

/// The window's outer position and inner size in physical pixels, and whether it was maximized.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields)]
pub struct WindowPlace {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maximized: bool,
}

/// What the caffeine estimate does outside the Monster page. Both are on unless turned off,
/// so a file from before them gets them.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(default, deny_unknown_fields)]
pub struct Caffeine {
    /// The level shows beside names in the channel tree: yours, and other people's.
    pub beside_names: bool,
    /// A notice says when your level falls under `low_mg`.
    pub low_notice: bool,
    pub low_mg: u32,
}

impl Default for Caffeine {
    fn default() -> Self {
        Self {
            beside_names: true,
            low_notice: true,
            low_mg: crate::monster::CAFFEINE_LOW_MG,
        }
    }
}

impl Caffeine {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The level the notice goes by, kept inside what the page offers whatever the file says.
    pub fn low(&self) -> u32 {
        self.low_mg.clamp(
            *crate::monster::CAFFEINE_LOW_RANGE.start(),
            *crate::monster::CAFFEINE_LOW_RANGE.end(),
        )
    }
}

/// How screen sharing encodes and captures (Settings > Streaming). Both apply to the next
/// share, and both are Windows only.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Streaming {
    /// Offer AV1 from the NVIDIA hardware encoder before VP8. On unless turned off; a computer
    /// without one sends VP8.
    pub hardware_av1: bool,
    /// Capture that never waits for the GPU (`streaming/wgc.rs`). On unless turned off; a
    /// share it cannot serve uses the standard capture.
    pub fast_capture: bool,
}

impl Default for Streaming {
    fn default() -> Self {
        Self {
            hardware_av1: true,
            fast_capture: true,
        }
    }
}

impl Streaming {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Drawing on streams (`crate::streaming::draw`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Drawing {
    /// Viewers can draw on what you share.
    #[serde(skip_serializing_if = "is_true")]
    pub open: bool,
    /// The colour you draw in, by its number. Without one it is whichever is free on a stream.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<u8>,
    /// The shortcut that switches `open`. It joins the other shortcuts only while drawing is on
    /// (`Settings::keybinds_in_use`), and stays on this computer as they do.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
}

impl Default for Drawing {
    fn default() -> Self {
        Self {
            open: true,
            colour: None,
            key: String::new(),
        }
    }
}

impl Drawing {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// How watched streams are laid out. Saved straight away when changed.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct StreamView {
    /// The other streams line up beside the large one rather than below it.
    pub beside: bool,
    /// Codec, resolution, frame rate and transport show over each stream.
    pub details: bool,
    /// Streams in your channel that you don't watch take no room on the stage, only a button
    /// each in an "Also live" row.
    pub hide_unjoined: bool,
}

impl StreamView {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// How much of the sidebar the server log takes. Saved straight away.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct LogPane {
    /// The height of its list, in points. The sidebar caps it to leave the channels room.
    pub height: u16,
    /// Only its heading shows.
    pub collapsed: bool,
}

impl Default for LogPane {
    fn default() -> Self {
        Self {
            height: 144,
            collapsed: false,
        }
    }
}

impl LogPane {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            servers: vec![Server::new("ts.zirkumflex.io")],
            server_address: String::new(),
            nickname: "Flexspeak".into(),
            playback_volume_percent: 100,
            even_out_voices: false,
            even_out_streams: false,
            lower_streams: false,
            audio_processing: crate::audio_processing::Settings::default(),
            transmission: crate::transmission::Settings::default(),
            keybinds: Keybinds::default(),
            whisper: crate::whisper::Settings::default(),
            input_device_id: None,
            output_device_id: None,
            input_device_name: None,
            output_device_name: None,
            footer_hidden: false,
            log_pane: LogPane::default(),
            share_viewers_open: false,
            sidebar_width: None,
            chat_height: None,
            collapsed_channels: BTreeMap::new(),
            open_sections: BTreeMap::new(),
            closed_sections: BTreeMap::new(),
            own_channel_only: BTreeSet::new(),
            auto_download_updates: true,
            share_after_update: true,
            appearance: Appearance::default(),
            user_audio: BTreeMap::new(),
            stream_volumes: BTreeMap::new(),
            stream_muted: BTreeSet::new(),
            auto_watch: BTreeSet::new(),
            contacts: crate::contacts::Settings::default(),
            extras: crate::extras::Chosen::default(),
            monster_used: None,
            sound_cues: true,
            hide_system_clients: true,
            sounds: crate::sounds::Settings::default(),
            share: Default::default(),
            share_private: None,
            share_output: None,
            streaming: Streaming::default(),
            stream_view: StreamView::default(),
            drawing: Drawing::default(),
            custom_themes: Vec::new(),
            skip_install_prompt: false,
            close_button: CloseButton::default(),
            window: None,
            chat: Chat::default(),
            problem_reports: None,
            message_notices: true,
            mic_start: MicStart::default(),
            mic_left: BTreeMap::new(),
            muted_notice: true,
            mic_on_notice: true,
            caffeine: Caffeine::default(),
            announce_cards: true,
            caffeine_weight_kg: None,
            retired_server: None,
            backend_session: None,
            retired_settings_sync: None,
            settings_sync_version: 0,
            debug_logging: false,
            interface_size: 100,
        }
    }
}

impl Settings {
    /// Moves a pre-list file's `server_address` to the front of `servers`.
    pub fn migrate(mut self) -> Self {
        let legacy = std::mem::take(&mut self.server_address);
        let legacy = legacy.trim();
        if !legacy.is_empty() && !self.servers.iter().any(|server| server.address == legacy) {
            self.servers.insert(0, Server::new(legacy));
        }
        self
    }

    pub fn validate(&self) -> Result<()> {
        if self
            .servers
            .iter()
            .any(|server| server.address.trim().is_empty())
        {
            bail!("Enter an address for every server.");
        }
        if self.nickname.trim().is_empty() {
            bail!("Enter a nickname.");
        }
        if self.playback_volume_percent > 100 {
            bail!("Playback volume must be between 0 and 100.");
        }
        self.keybinds.parse_with(&self.whisper_in_use())?;
        self.transmission.validate()?;
        Ok(())
    }

    /// The shortcuts that count.
    pub fn keybinds_in_use(&self) -> Keybinds {
        let drawing = self.extras.drawing() && !self.drawing.key.is_empty();
        let key = if drawing { &self.drawing.key } else { "" };
        self.keybinds.with_drawing(key, &self.whisper_in_use())
    }
}

#[cfg(test)]
mod tests;
