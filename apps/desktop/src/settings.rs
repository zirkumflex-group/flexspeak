use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::shortcuts::Keybinds;
pub use crate::{chat::Settings as Chat, client::UserAudio};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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

/// A saved server: an optional name to show, and the address to connect to.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub address: String,
    /// Connect when Flexspeak opens.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_connect: bool,
    /// The password, when you chose to remember it, sealed by `crate::secret` (DPAPI on
    /// Windows); empty when it isn't remembered.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub password: String,
    /// The channel to join on connecting, instead of the one the server puts you in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_channel: Option<DefaultChannel>,
    /// The id of the identity to connect with (`crate::identities`); empty for Flexspeak's own.
    /// Stays on this computer, as the identity does.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub identity: String,
    /// You said that you haven't used TeamSpeak there, or went back to Flexspeak's own identity,
    /// so it isn't asked again (`crate::identity_app`). Stays on this computer, as the identity
    /// does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub new_there: bool,
    /// What you are called there; empty for the nickname you have everywhere.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nickname: String,
    /// What the server called itself when you were last on it, to know it by while you aren't.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub own_name: String,
    /// The picture chosen for it: a file in this computer's `crate::server_icons` folder. Empty
    /// for the one Flexspeak knows it by, or its initials.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// Settings > Extras: the chat takes the place of the stage there (`crate::large_chat`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub large_chat: bool,
}

/// A saved server's channel to join on connecting: the server's ID for it, and the name it
/// had when it was chosen, to show while disconnected.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DefaultChannel {
    pub id: u64,
    pub name: String,
}

/// The identity a server that is added starts with: the one more than half of the others use.
/// Where no single one is usual it is Flexspeak's own, which tells the server nothing about you.
pub fn usual_identity(servers: &[Server]) -> String {
    let usual = servers.iter().find(|server| {
        let using = servers
            .iter()
            .filter(|other| other.identity == server.identity);
        using.count() * 2 > servers.len()
    });
    usual
        .map(|server| server.identity.clone())
        .unwrap_or_default()
}

impl Server {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            name: String::new(),
            address: address.into(),
            auto_connect: false,
            password: String::new(),
            default_channel: None,
            identity: String::new(),
            new_there: false,
            nickname: String::new(),
            own_name: String::new(),
            icon: String::new(),
            large_chat: false,
        }
    }

    /// The nickname that is this server's alone, if it has one.
    pub fn own_nickname(&self) -> Option<&str> {
        Some(self.nickname.trim()).filter(|nickname| !nickname.is_empty())
    }

    /// The name you gave it, else what it calls itself, else its address.
    pub fn title(&self) -> &str {
        [&self.name, &self.own_name]
            .into_iter()
            .map(|name| name.trim())
            .find(|name| !name.is_empty())
            .unwrap_or(&self.address)
    }

    /// What it calls itself, where the name you gave it hides that.
    pub fn also_called(&self) -> Option<&str> {
        also_called(&self.name, &self.own_name)
    }

    /// The line under its title: what else it is known by, down to its address.
    pub fn subtitle(&self) -> Option<String> {
        match self.also_called() {
            Some(own) => Some(format!("{own} · {}", self.address)),
            None => (self.title() != self.address).then(|| self.address.clone()),
        }
    }
}

/// The name a server has for itself, unless the one given to it is empty or the same.
pub fn also_called<'a>(given: &str, own: &'a str) -> Option<&'a str> {
    let (given, own) = (given.trim(), own.trim());
    (!given.is_empty() && !own.is_empty() && !given.eq_ignore_ascii_case(own)).then_some(own)
}

/// Whether the window follows the system's light or dark appearance or keeps one.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ColorScheme {
    #[default]
    System,
    Light,
    Dark,
}

impl ColorScheme {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn title(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

/// The supplied colour themes. Each has a light and a dark palette.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeName {
    #[default]
    Flexspeak,
    Grove,
    Ocean,
    Ember,
    Iris,
}

impl ThemeName {
    pub const ALL: [Self; 5] = [
        Self::Flexspeak,
        Self::Grove,
        Self::Ocean,
        Self::Ember,
        Self::Iris,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Flexspeak => "Flexspeak",
            Self::Grove => "Grove",
            Self::Ocean => "Ocean",
            Self::Ember => "Ember",
            Self::Iris => "Iris",
        }
    }
}

/// The colour scheme, and the theme used while the window is light and while it is dark.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub scheme: ColorScheme,
    pub light_theme: ThemeName,
    pub dark_theme: ThemeName,
    /// A theme from the More Themes section, used instead of the built-in one above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light_theme_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark_theme_id: Option<String>,
    /// Keeps the theme chosen here on an Omarchy desktop, instead of following Omarchy's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ignore_omarchy: bool,
    /// Written only when on, so settings stay readable by builds without this option.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disable_animations: bool,
    /// The notification-area or menu-bar icon is on unless this is set; written only when set.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_tray_icon: bool,
}

impl Appearance {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether the window is dark, given whether the system currently is.
    pub fn is_dark(&self, system_dark: bool) -> bool {
        match self.scheme {
            ColorScheme::System => system_dark,
            ColorScheme::Light => false,
            ColorScheme::Dark => true,
        }
    }

    /// The More Themes entry chosen for that appearance, if any.
    pub fn extra_theme(&self, dark: bool) -> Option<&str> {
        if dark {
            self.dark_theme_id.as_deref()
        } else {
            self.light_theme_id.as_deref()
        }
    }

    /// The theme in use for that appearance.
    pub fn theme(&self, dark: bool) -> ThemeName {
        if dark {
            self.dark_theme
        } else {
            self.light_theme
        }
    }
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

/// The settings that travel between computers through the collection server: an allow-list,
/// so a setting added to [`Settings`] later stays on its computer until someone adds it here.
///
/// Every field is optional and read on its own: one this version doesn't know is ignored, one
/// missing or unreadable keeps this computer's value. So older and newer versions of the app
/// can share one copy. Devices, shortcuts, the window and everything bound to one computer stay
/// out, and so does every server password.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Synced {
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub servers: Option<Vec<SyncedServer>>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub nickname: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub audio_processing: Option<crate::audio_processing::Settings>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub transmission: Option<crate::transmission::Settings>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub appearance: Option<Appearance>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub custom_themes: Option<Vec<serde_json::Value>>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub chat: Option<Chat>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub message_notices: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub mic_start: Option<MicStart>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub muted_notice: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub mic_on_notice: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub sound_cues: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub hide_system_clients: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub even_out_voices: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub even_out_streams: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub lower_streams: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub sounds: Option<crate::sounds::Settings>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub share: Option<crate::streaming::publishing::ShareDefaults>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub stream_view: Option<StreamView>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub close_button: Option<CloseButton>,
    /// Says that an "ask" in `close_button` was chosen. Builds up to 181 asked unless told
    /// otherwise and saved that for everyone, so without this it reads as what is usual now.
    /// They leave it as it is, so what is chosen on one of them counts as well.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub close_button_chosen: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub footer_hidden: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_download_updates: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub share_after_update: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub user_audio: Option<BTreeMap<String, UserAudio>>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub contacts: Option<crate::contacts::Settings>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub extras: Option<crate::extras::Chosen>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub stream_volumes: Option<BTreeMap<String, u16>>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub stream_muted: Option<BTreeSet<String>>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub caffeine: Option<Caffeine>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub announce_cards: Option<bool>,
}

/// A saved server as it travels: never its password, which stays sealed on its computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncedServer {
    pub name: String,
    pub address: String,
    pub auto_connect: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_channel: Option<DefaultChannel>,
    /// Your nickname there, empty for the usual one. `None` is a version of the app that doesn't
    /// know of it, which says nothing about the one a computer has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    /// Whether it has the large chat; `None` from a version that doesn't know of it, as above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_chat: Option<bool>,
}

/// Reads a value that may be from another version of the app: one that doesn't fit is
/// dropped, so the computer keeps its own.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value)
        .map_err(|error| tracing::debug!("A synced setting was left out: {error}"))
        .ok())
}

impl Synced {
    /// What travels from these settings.
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            servers: Some(
                settings
                    .servers
                    .iter()
                    .map(|server| SyncedServer {
                        name: server.name.clone(),
                        address: server.address.clone(),
                        auto_connect: server.auto_connect,
                        default_channel: server.default_channel.clone(),
                        nickname: Some(server.nickname.clone()),
                        large_chat: Some(server.large_chat),
                    })
                    .collect(),
            ),
            nickname: Some(settings.nickname.clone()),
            audio_processing: Some(settings.audio_processing),
            transmission: Some(settings.transmission),
            appearance: Some(settings.appearance.clone()),
            custom_themes: Some(settings.custom_themes.clone()),
            // Whether it stands open stays here, so opening or folding it is no change to send.
            chat: Some(Chat {
                hidden: Chat::default().hidden,
                ..settings.chat
            }),
            message_notices: Some(settings.message_notices),
            mic_start: Some(settings.mic_start),
            muted_notice: Some(settings.muted_notice),
            mic_on_notice: Some(settings.mic_on_notice),
            sound_cues: Some(settings.sound_cues),
            hide_system_clients: Some(settings.hide_system_clients),
            even_out_voices: Some(settings.even_out_voices),
            even_out_streams: Some(settings.even_out_streams),
            lower_streams: Some(settings.lower_streams),
            sounds: Some(settings.sounds.clone()),
            share: Some(settings.share),
            stream_view: Some(settings.stream_view),
            close_button: Some(settings.close_button),
            close_button_chosen: Some(true),
            footer_hidden: Some(settings.footer_hidden),
            auto_download_updates: Some(settings.auto_download_updates),
            share_after_update: Some(settings.share_after_update),
            user_audio: Some(settings.user_audio.clone()),
            contacts: Some(settings.contacts.clone()),
            extras: Some(settings.extras),
            stream_volumes: Some(settings.stream_volumes.clone()),
            stream_muted: Some(settings.stream_muted.clone()),
            caffeine: Some(settings.caffeine),
            announce_cards: Some(settings.announce_cards),
        }
    }

    /// Reads a copy fetched from the server; anything unreadable is left out.
    pub fn read(data: &serde_json::Value) -> Self {
        serde_json::from_value(data.clone()).unwrap_or_default()
    }

    /// Puts what travelled onto this computer's settings. A field that is missing, or would
    /// make the settings invalid, keeps this computer's value. A server already saved here
    /// keeps its remembered password, and the identity and picture chosen for it. One whose
    /// address changed keeps those two, by its name or as the only one that differs at its place
    /// in the list, but not the password: that never goes to another address.
    /// A new one starts with the identity most servers here use, as one added here does.
    pub fn apply(self, settings: &mut Settings) {
        if let Some(servers) = self.servers.filter(|servers| {
            !servers.is_empty()
                && servers
                    .iter()
                    .all(|server| !server.address.trim().is_empty())
        }) {
            use crate::onboarding::address_key as key;
            let usual = usual_identity(&settings.servers);
            let here = std::mem::take(&mut settings.servers);
            let same: Vec<_> = servers
                .iter()
                .map(|server| {
                    let address = key(&server.address);
                    here.iter().position(|here| key(&here.address) == address)
                })
                .collect();
            let mut was = same.clone();
            let left = |was: &[Option<usize>]| -> Vec<usize> {
                let places = 0..here.len();
                places.filter(|n| !was.contains(&Some(*n))).collect()
            };
            for (place, server) in servers.iter().enumerate() {
                let name = server.name.trim();
                if was[place].is_none() && !name.is_empty() {
                    let named = |n: &usize| here[*n].name.trim() == name;
                    was[place] = left(&was).into_iter().find(named);
                }
            }
            let new = |was: &[Option<usize>]| -> Vec<usize> {
                let places = 0..was.len();
                places.filter(|place| was[*place].is_none()).collect()
            };
            if let ([old], [new]) = (&left(&was)[..], &new(&was)[..])
                && old == new
                && (here[*old].name.trim().is_empty() || servers[*new].name.trim().is_empty())
            {
                was[*new] = Some(*old);
            }
            settings.servers = servers
                .into_iter()
                .zip(same.into_iter().zip(was))
                .map(|(server, (same, was))| {
                    let password = same.map(|n| here[n].password.clone()).unwrap_or_default();
                    let identity = was.map_or_else(|| usual.clone(), |n| here[n].identity.clone());
                    let new_there = was.is_some_and(|n| here[n].new_there);
                    let icon = was.map(|n| here[n].icon.clone()).unwrap_or_default();
                    let nickname = server
                        .nickname
                        .map(|nickname| nickname.trim().to_owned())
                        .filter(|nickname| {
                            nickname.is_empty()
                                || crate::onboarding::nickname_problem(nickname).is_none()
                        })
                        .or_else(|| was.map(|n| here[n].nickname.clone()))
                        .unwrap_or_default();
                    // What another address calls itself isn't known yet.
                    let own_name = same.map(|n| here[n].own_name.clone()).unwrap_or_default();
                    let large_chat = (server.large_chat)
                        .unwrap_or_else(|| was.is_some_and(|n| here[n].large_chat));
                    Server {
                        password,
                        name: server.name,
                        address: server.address,
                        auto_connect: server.auto_connect,
                        default_channel: server.default_channel,
                        identity,
                        new_there,
                        nickname,
                        own_name,
                        icon,
                        large_chat,
                    }
                })
                .collect();
        }
        if let Some(nickname) = self
            .nickname
            .filter(|nickname| crate::onboarding::nickname_problem(nickname).is_none())
        {
            settings.nickname = nickname.trim().to_owned();
        }
        if let Some(processing) = self.audio_processing {
            settings.audio_processing = processing;
        }
        if let Some(transmission) = self
            .transmission
            .filter(|transmission| transmission.validate().is_ok())
        {
            settings.transmission = transmission;
        }
        if let Some(appearance) = self.appearance {
            settings.appearance = appearance;
        }
        if let Some(themes) = self.custom_themes {
            settings.custom_themes = themes;
        }
        if let Some(chat) = self.chat {
            // Whether it stands open is this window's, as its height is.
            settings.chat = Chat {
                hidden: settings.chat.hidden,
                ..chat
            };
        }
        if let Some(on) = self.message_notices {
            settings.message_notices = on;
        }
        if let Some(start) = self.mic_start {
            settings.mic_start = start;
        }
        if let Some(on) = self.muted_notice {
            settings.muted_notice = on;
        }
        if let Some(on) = self.mic_on_notice {
            settings.mic_on_notice = on;
        }
        if let Some(on) = self.sound_cues {
            settings.sound_cues = on;
        }
        if let Some(on) = self.hide_system_clients {
            settings.hide_system_clients = on;
        }
        if let Some(on) = self.even_out_voices {
            settings.even_out_voices = on;
        }
        if let Some(on) = self.even_out_streams {
            settings.even_out_streams = on;
        }
        if let Some(on) = self.lower_streams {
            settings.lower_streams = on;
        }
        if let Some(sounds) = self.sounds {
            settings.sounds = sounds;
        }
        if let Some(share) = self.share {
            settings.share = share;
        }
        if let Some(view) = self.stream_view {
            settings.stream_view = view;
        }
        if let Some(close) = self.close_button {
            let chosen = close != CloseButton::Ask || self.close_button_chosen == Some(true);
            settings.close_button = if chosen {
                close
            } else {
                CloseButton::default()
            };
        }
        if let Some(hidden) = self.footer_hidden {
            settings.footer_hidden = hidden;
        }
        if let Some(on) = self.auto_download_updates {
            settings.auto_download_updates = on;
        }
        if let Some(on) = self.share_after_update {
            settings.share_after_update = on;
        }
        if let Some(audio) = self.user_audio {
            settings.user_audio = audio;
        }
        if let Some(contacts) = self.contacts {
            settings.contacts = contacts;
        }
        if let Some(extras) = self.extras {
            settings.extras.take(extras);
            // Whispering switched on elsewhere: a shortcut given away here meanwhile stays given.
            if settings
                .keybinds
                .parse_with(&settings.whisper_in_use())
                .is_err()
            {
                settings.whisper =
                    crate::extras::without_taken_keys(&settings.whisper, &settings.keybinds);
            }
        }
        if let Some(volumes) = self.stream_volumes {
            settings.stream_volumes = volumes;
        }
        if let Some(muted) = self.stream_muted {
            settings.stream_muted = muted;
        }
        if let Some(caffeine) = self.caffeine {
            settings.caffeine = caffeine;
        }
        if let Some(on) = self.announce_cards {
            settings.announce_cards = on;
        }
    }

    /// Whether taking this copy would change nothing on a computer with `settings`.
    pub fn matches(&self, settings: &Settings) -> bool {
        let mut taken = settings.clone();
        self.clone().apply(&mut taken);
        taken == *settings
    }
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
            share_output: None,
            streaming: Streaming::default(),
            stream_view: StreamView::default(),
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

/// Whether the saved settings turn debug logging on, read before anything else so the log
/// has the detail from the first line. Only that one value is looked at: a file that doesn't
/// load otherwise is reported later, by the app.
pub fn debug_logging_saved() -> bool {
    path()
        .ok()
        .and_then(|path| read(&path).ok())
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
        .and_then(|value| value.get("debug_logging")?.as_bool())
        .unwrap_or(false)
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
}

/// What follows while the file couldn't be read at launch.
pub const NOT_KEPT: &str = "What you change isn't kept until it is repaired or you start over.";

/// What follows from an edit that can't be read, while the app runs.
pub const GOES_ON: &str = "Flexspeak goes on with the settings it has.";

pub fn path() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("NATIVE_VOICE_SETTINGS") {
        return Ok(PathBuf::from(path));
    }
    let dirs = directories::ProjectDirs::from("io", "Venator", "TeamSpeakNative")
        .context("Can't find a folder for the settings")?;
    Ok(dirs.data_local_dir().join("settings.json"))
}

/// The file's text. Editors on Windows may put a mark before it that says it is UTF-8.
fn read(path: &Path) -> std::io::Result<String> {
    let text = fs::read_to_string(path)?;
    Ok(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    })
}

pub fn load(path: &Path) -> Result<Option<Settings>> {
    match read(path) {
        Ok(json) => {
            let settings = serde_json::from_str::<Settings>(&json)
                .context("Invalid settings.json; the file was not changed")?
                .migrate();
            settings.validate()?;
            Ok(Some(settings))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("Cannot read settings.json"),
    }
}

/// What is wrong with a settings file that didn't load. It quotes nothing from it: what stands
/// in the wrong place may be a password.
pub fn unreadable(error: &anyhow::Error) -> String {
    let parse = error.downcast_ref::<serde_json::Error>();
    match parse.map(serde_json::Error::line) {
        Some(line) if line > 0 => {
            format!("The settings file can't be read: something is wrong in line {line}.")
        }
        Some(_) => "The settings file can't be read.".into(),
        None => {
            let encoded = |error: &std::io::Error| error.kind() == std::io::ErrorKind::InvalidData;
            if error.downcast_ref().is_some_and(encoded) {
                return "The settings file can't be read: it has to be saved as UTF-8.".into();
            }
            let why = crate::file_words::why_any(error);
            format!(
                "The settings file can't be used: {}.",
                why.trim_end_matches('.')
            )
        }
    }
}

/// A free name beside the settings file for one that can't be read, so nothing in it is lost.
pub fn spare_name(path: &Path) -> PathBuf {
    let names = (1..).map(|n| match n {
        1 => "settings.damaged.json".to_owned(),
        n => format!("settings.damaged-{n}.json"),
    });
    let mut spare = names.map(|name| path.with_file_name(name));
    spare.find(|spare| !spare.exists()).unwrap_or_default()
}

/// What tells one state of a file from another: when it was last written, and its length.
pub type Stamp = (SystemTime, u64);

pub fn stamp(path: &Path) -> Option<Stamp> {
    let file = fs::metadata(path).ok()?;
    Some((file.modified().ok()?, file.len()))
}

pub fn save(path: &Path, settings: &Settings) -> Result<()> {
    save_over(path, settings, None).map(drop)
}

/// Saves over a file that was last `known` like this, and says how it is now. What somebody else
/// wrote to it since is kept beside it, under a name of its own.
pub fn save_over(path: &Path, settings: &Settings, known: Option<Stamp>) -> Result<Option<Stamp>> {
    settings.validate()?;
    let parent = path
        .parent()
        .context("Settings path has no parent directory")?;
    fs::create_dir_all(parent)?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let temporary = parent.join(format!(".settings-{}-{nonce}.tmp", std::process::id()));
    let result = (|| -> Result<Option<Stamp>> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        let mut json = serde_json::to_vec_pretty(settings)?;
        json.push(b'\n');
        file.write_all(&json)?;
        file.sync_all()?;
        drop(file);
        // Taken before the new name: from then on somebody else can write to it.
        let written = stamp(&temporary);
        if known.is_some() && stamp(path).is_some_and(|now| Some(now) != known) {
            let kept = spare_name(path);
            let copied = fs::copy(path, &kept).is_ok();
            tracing::warn!(copied, kept = %kept.display(), "an edit that wasn't taken over is replaced");
        }
        fs::rename(&temporary, path)?;
        Ok(written)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.context("Cannot save settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_described_without_quoting_from_it_and_kept_under_a_free_name() {
        let folder = std::env::temp_dir().join(format!("flexspeak-damaged-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("settings.json");
        fs::write(
            &path,
            "{\n  \"nickname\": \"Sam\",\n  \"servers\": \"hunter2\"\n}",
        )
        .unwrap();
        let error = load(&path).unwrap_err();
        assert_eq!(
            unreadable(&error),
            "The settings file can't be read: something is wrong in line 3."
        );
        assert!(
            format!("{error:#}").contains("hunter2"),
            "why it isn't shown"
        );
        // Notepad's "Unicode" isn't UTF-8, and its UTF-8 may start with a mark.
        fs::write(&path, b"\xff\xfe{\0}\0").unwrap();
        assert_eq!(
            unreadable(&load(&path).unwrap_err()),
            "The settings file can't be read: it has to be saved as UTF-8."
        );
        let good = r#"{"nickname": "Sam", "servers": [{"address": "one.example"}]}"#;
        fs::write(&path, format!("\u{feff}{good}")).unwrap();
        assert_eq!(load(&path).unwrap().unwrap().nickname, "Sam");
        fs::write(&path, good.replace("Sam", " ")).unwrap();
        assert_eq!(
            unreadable(&load(&path).unwrap_err()),
            "The settings file can't be used: Enter a nickname."
        );
        assert_eq!(spare_name(&path), folder.join("settings.damaged.json"));
        fs::write(spare_name(&path), "").unwrap();
        assert_eq!(spare_name(&path), folder.join("settings.damaged-2.json"));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_caffeine_extras_are_on_until_turned_off_and_travel_with_the_account() {
        // A file from before them gets both, at the usual level, and stays as short.
        let old: Settings = serde_json::from_str(r#"{"nickname":"Sam"}"#).unwrap();
        assert_eq!(old.caffeine, Caffeine::default());
        assert!(old.caffeine.beside_names && old.caffeine.low_notice);
        assert!(old.announce_cards);
        assert_eq!(old.caffeine.low(), crate::monster::CAFFEINE_LOW_MG);
        let untouched = serde_json::to_string(&old).unwrap();
        assert!(!untouched.contains("caffeine") && !untouched.contains("announce_cards"));

        let changed = Settings {
            caffeine: Caffeine {
                beside_names: false,
                low_notice: true,
                low_mg: 120,
            },
            announce_cards: false,
            ..Settings::default()
        };
        let text = serde_json::to_string(&changed).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), changed);
        // One switch written alone leaves the other on.
        let part: Settings = serde_json::from_str(r#"{"caffeine":{"low_notice":false}}"#).unwrap();
        assert!(part.caffeine.beside_names && !part.caffeine.low_notice);
        // A level from a hand-edited file is kept inside what the page offers.
        let wild = Caffeine {
            low_mg: 5000,
            ..Caffeine::default()
        };
        assert_eq!(wild.low(), *crate::monster::CAFFEINE_LOW_RANGE.end());

        let mut onto = Settings::default();
        Synced::from_settings(&changed).apply(&mut onto);
        assert_eq!(onto.caffeine, changed.caffeine);
        assert!(!onto.announce_cards);
        // A copy from a version without the switch, or with one this version can't read,
        // leaves it as it is here.
        for copy in ["{}", r#"{"announce_cards":"loudly"}"#] {
            Synced::read(&serde_json::from_str(copy).unwrap()).apply(&mut onto);
            assert!(!onto.announce_cards, "{copy}");
        }
    }

    #[test]
    fn older_files_start_muted_and_are_told_of_messages_and_how_a_microphone_was_left_stays_here() {
        let old: Settings = serde_json::from_str(r#"{"nickname":"Sam"}"#).unwrap();
        assert_eq!(old.mic_start, MicStart::Muted);
        assert!(old.message_notices && old.muted_notice && old.mic_left.is_empty());
        assert!(old.mic_on_notice && old.share_after_update, "on by default");
        let untouched = serde_json::to_string(&old).unwrap();
        for field in [
            "message_notices",
            "mic_start",
            "mic_left",
            "muted_notice",
            "mic_on_notice",
            "share_after_update",
        ] {
            assert!(!untouched.contains(field), "{field}: {untouched}");
        }

        let left = MicLeft {
            muted: false,
            deafened: true,
        };
        let changed = Settings {
            message_notices: false,
            mic_start: MicStart::AsLeft,
            mic_left: BTreeMap::from([("voice.example".into(), left)]),
            muted_notice: false,
            mic_on_notice: false,
            share_after_update: false,
            ..Settings::default()
        };
        let text = serde_json::to_string(&changed).unwrap();
        assert!(text.contains(r#""mic_start":"as_left""#), "{text}");
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), changed);

        let travelling = Synced::from_settings(&changed);
        assert!(
            !serde_json::to_string(&travelling)
                .unwrap()
                .contains("mic_left")
        );
        let mut onto = Settings::default();
        travelling.apply(&mut onto);
        assert!(!onto.message_notices && !onto.muted_notice);
        assert!(!onto.mic_on_notice && !onto.share_after_update);
        assert_eq!(onto.mic_start, MicStart::AsLeft);
        assert!(onto.mic_left.is_empty());
    }

    /// A file as builds before December 2026 wrote it, with something chosen in every group.
    #[test]
    fn a_full_file_from_an_older_build_keeps_every_choice() -> Result<()> {
        let old = serde_json::json!({
            "servers": [
                {"address": "voice.example", "name": "Friends", "auto_connect": true},
                {"address": "other.example"}
            ],
            "nickname": "Alex",
            "playback_volume_percent": 80,
            "even_out_voices": true,
            "even_out_streams": true,
            "audio_processing": {
                "noise_suppression": true,
                "suppression_level": "very_high",
                "automatic_gain": true,
                "echo_cancellation": true,
                "typing_suppression": false
            },
            "transmission": {
                "mode": "push_to_talk", "ptt_release_ms": 300, "voice_threshold_db": -35
            },
            "keybinds": {
                "toggle_mute": "F8", "toggle_deafen": "", "push_to_talk": "CapsLock"
            },
            "input_device_id": "in", "output_device_id": "out",
            "input_device_name": "Microphone", "output_device_name": "Speakers",
            "auto_download_updates": false,
            "appearance": {
                "scheme": "dark", "light_theme": "grove", "dark_theme": "ember",
                "disable_animations": true, "hide_tray_icon": true
            },
            "user_audio": {"uid=": {"volume_percent": 150, "even_out": false}},
            "stream_volumes": {"uid=": 60},
            "stream_muted": ["uid="],
            "auto_watch": ["uid="],
            "contacts": {"on": true, "people": {"uid=": {"standing": "friend", "name": "Mara"}}},
            "sound_cues": false,
            "hide_system_clients": false,
            "share": {
                "quality": {
                    "resolution": "p1440", "frame_rate": 60, "video_kbps": 9000,
                    "audio_kbps": 128, "struggle": "smoothness"
                },
                "access": "public",
                "audio": false
            },
            "streaming": {"hardware_av1": false, "fast_capture": false},
            "stream_view": {"beside": true, "details": true, "hide_unjoined": true},
            "skip_install_prompt": true,
            "close_button": "hide_to_tray",
            "window": {"x": 10, "y": 20, "width": 900, "height": 700, "maximized": true},
            "log_pane": {"height": 200, "collapsed": true},
            "chat_height": 400,
            "collapsed_channels": {"voice.example": [1, 2]},
            "open_sections": {"voice.example": [3]},
            "closed_sections": {"voice.example": [5]},
            "chat": {
                "layout": "feed", "hidden": true, "popups": false, "popups_private_only": true,
                "hide_while_watching": true, "tab_bar": "grouped", "history": false,
                "shared_history": false
            },
            "caffeine": {"low_notice": false},
            "caffeine_weight_kg": 70,
            "backend_session": "sealed",
            "settings_sync_version": 12,
            "debug_logging": true,
            "interface_size": 110
        });
        let root = std::env::temp_dir().join(format!("flexspeak-old-file-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        let path = root.join("settings.json");
        fs::write(&path, serde_json::to_vec(&old)?)?;
        let read = load(&path)?.context("the file is there")?;
        save(&path, &read)?;
        assert_eq!(load(&path)?.as_ref(), Some(&read));
        let written: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
        for (key, value) in old.as_object().unwrap() {
            match value.as_object() {
                // A group may have learned new choices, which are written beside the old ones.
                Some(group) => {
                    for (name, value) in group {
                        assert_eq!(&written[key][name], value, "{key}.{name}");
                    }
                }
                None => assert_eq!(&written[key], value, "{key}"),
            }
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    /// Older builds refuse a file with a field they don't know.
    #[test]
    fn the_servers_with_only_your_channels_people_are_written_once_there_are_any() {
        let untouched = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!untouched.contains("own_channel_only"), "{untouched}");
        let read: Settings = serde_json::from_str(&untouched).unwrap();
        assert!(read.own_channel_only.is_empty());

        let narrowed = Settings {
            own_channel_only: BTreeSet::from(["voice.example".into()]),
            ..Settings::default()
        };
        let text = serde_json::to_string(&narrowed).unwrap();
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(read, narrowed);
    }

    #[test]
    fn a_body_weight_is_saved_here_and_never_travels_with_the_account() {
        let weighed = Settings {
            caffeine_weight_kg: Some(82),
            ..Settings::default()
        };
        let text = serde_json::to_string(&weighed).unwrap();
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(read.caffeine_weight_kg, Some(82));
        assert!(
            !serde_json::to_string(&Settings::default())
                .unwrap()
                .contains("caffeine_weight_kg")
        );

        let travelling = serde_json::to_string(&Synced::from_settings(&weighed)).unwrap();
        assert!(!travelling.contains("82") && !travelling.contains("weight"));
        let mut onto = Settings::default();
        Synced::from_settings(&weighed).apply(&mut onto);
        assert_eq!(onto.caffeine_weight_kg, None);
    }

    #[test]
    fn the_output_a_share_takes_its_sound_from_is_kept_on_this_computer_only() {
        let picked = Settings {
            share_output: Some(crate::audio::DeviceChoice {
                id: "wasapi:{headset}".into(),
                name: "Headset".into(),
            }),
            ..Settings::default()
        };
        let text = serde_json::to_string(&picked).unwrap();
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(read, picked);
        let untouched = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!untouched.contains("share_output"), "{untouched}");
        // One written in another way costs only itself, never the rest of the file.
        let other = r#"{"share_output":{"device":7},"share":{"access":"public"}}"#;
        let read: Settings = serde_json::from_str(other).unwrap();
        assert_eq!(read.share_output, None);
        assert_eq!(
            read.share.access,
            crate::streaming::publishing::Access::Public
        );

        let travelling = serde_json::to_string(&Synced::from_settings(&picked)).unwrap();
        assert!(!travelling.contains("eadset"), "{travelling}");
    }

    #[test]
    fn a_remembered_password_round_trips_sealed_and_is_left_out_when_not_remembered() {
        let plain = serde_json::to_string(&Server::new("one.example")).unwrap();
        assert!(!plain.contains("password"), "{plain}");
        let Some(sealed) = crate::secret::protect("server-secret") else {
            return;
        };
        let server = Server {
            password: sealed,
            ..Server::new("one.example")
        };
        let json = serde_json::to_string(&server).unwrap();
        assert!(!json.contains("server-secret"), "{json}");
        let back: Server = serde_json::from_str(&json).unwrap();
        assert_eq!(back, server);
        assert_eq!(
            crate::secret::unprotect(&back.password).as_deref(),
            Some("server-secret")
        );
    }

    #[test]
    fn streaming_options_round_trip_and_stay_out_of_the_file_when_untouched() {
        let untouched = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!untouched.contains("streaming"), "{untouched}");
        // Both are on until someone turns them off, and off is kept by name.
        assert!(Streaming::default().fast_capture && Streaming::default().hardware_av1);
        for streaming in [
            Streaming {
                hardware_av1: true,
                fast_capture: false,
            },
            Streaming {
                hardware_av1: false,
                fast_capture: true,
            },
        ] {
            let settings = Settings {
                streaming,
                ..Settings::default()
            };
            let json = serde_json::to_string(&settings).unwrap();
            let off = if streaming.fast_capture {
                "\"hardware_av1\":false"
            } else {
                "\"fast_capture\":false"
            };
            assert!(json.contains(off), "{json}");
            let back: Settings = serde_json::from_str(&json).unwrap();
            assert_eq!(back.streaming, streaming);
        }
        // A file from before a default changed that only names the other option.
        let older: Streaming = serde_json::from_str(r#"{"hardware_av1":true}"#).unwrap();
        assert!(older.fast_capture);
        // Turning fast capture off always wrote AV1 beside it, which was off then and stays so.
        let older: Streaming =
            serde_json::from_str(r#"{"hardware_av1":false,"fast_capture":false}"#).unwrap();
        assert!(!older.hardware_av1);
    }

    /// Older builds refuse a file with a field they don't know.
    #[test]
    fn lowering_streams_is_only_written_when_switched_on() {
        let untouched = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!untouched.contains("lower_streams"), "{untouched}");
        let on = Settings {
            lower_streams: true,
            ..Settings::default()
        };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&on).unwrap()).unwrap();
        assert!(back.lower_streams);
    }

    #[test]
    fn animations_default_on_and_the_option_is_only_written_when_used() {
        let appearance = Appearance {
            scheme: ColorScheme::Light,
            ..Appearance::default()
        };
        let json = serde_json::to_string(&appearance).unwrap();
        assert!(!json.contains("disable_animations"));
        let read: Appearance = serde_json::from_str(&json).unwrap();
        assert!(!read.disable_animations);
    }

    #[test]
    fn settings_are_portable_and_missing_fields_have_defaults() -> Result<()> {
        assert_eq!(
            serde_json::from_str::<Settings>(include_str!("../settings.example.json"))?,
            Settings::default()
        );
        let settings = Settings {
            servers: vec![
                Server::new("[::1]:9987"),
                Server {
                    name: "Friends".into(),
                    address: "voice.example".into(),
                    ..Default::default()
                },
            ],
            nickname: "Älex".into(),
            playback_volume_percent: 37,
            audio_processing: crate::audio_processing::Settings {
                noise_suppression: true,
                automatic_gain: true,
                echo_cancellation: true,
                typing_suppression: true,
                ..crate::audio_processing::Settings::default()
            },
            keybinds: Keybinds {
                toggle_mute: "F8".into(),
                toggle_deafen: "Ctrl+Alt+D".into(),
                ..Keybinds::default()
            },
            transmission: crate::transmission::Settings {
                mode: crate::transmission::Mode::VoiceActivation,
                voice_threshold_db: -35,
                ptt_release_ms: 100,
            },
            input_device_id: Some("input-id".into()),
            output_device_id: Some("output-id".into()),
            footer_hidden: true,
            auto_download_updates: false,
            appearance: Appearance {
                scheme: ColorScheme::Light,
                light_theme: ThemeName::Grove,
                dark_theme: ThemeName::Iris,
                disable_animations: true,
                ..Appearance::default()
            },
            ..Settings::default()
        };
        settings.validate()?;
        assert_eq!(
            serde_json::from_str::<Settings>(&serde_json::to_string(&settings)?)?,
            settings
        );
        // A file from before the server list keeps its server, now the only one in the list.
        let minimal = serde_json::from_str::<Settings>(
            r#"{"server_address":"voice.example:9987","nickname":"Alex"}"#,
        )?
        .migrate();
        assert_eq!(minimal.servers, [Server::new("voice.example:9987")]);
        assert!(minimal.server_address.is_empty());
        assert!(!serde_json::to_string(&minimal)?.contains("server_address"));
        minimal.validate()?;
        // Somebody may not know a server yet, or have removed the last one.
        let with = |servers| Settings {
            servers,
            nickname: "Alex".into(),
            ..Settings::default()
        };
        with(Vec::new()).validate()?;
        assert!(with(vec![Server::new(" ")]).validate().is_err());
        assert_eq!(minimal.playback_volume_percent, 100);
        assert_eq!(
            minimal.transmission,
            crate::transmission::Settings::default()
        );
        let old_processing: Settings =
            serde_json::from_str(r#"{"audio_processing":{"noise_suppression":true}}"#)?;
        assert_eq!(
            old_processing.audio_processing.suppression_level,
            crate::audio_processing::SuppressionLevel::Moderate
        );
        // One noise suppression choice, in the two fields older versions read and write.
        let both = serde_json::to_value(settings.audio_processing)?;
        assert_eq!(both["noise_suppression"], true);
        assert_eq!(both["typing_suppression"], true);
        assert_eq!(
            both.as_object().unwrap().len(),
            5,
            "older versions refuse any other"
        );
        let suppression = |json: &str| -> Result<_> {
            Ok(serde_json::from_str::<Settings>(json)?
                .audio_processing
                .suppression())
        };
        use crate::audio_processing::Suppression;
        for (json, choice) in [
            (r#"{}"#, Suppression::Off),
            (
                r#"{"audio_processing":{"noise_suppression":true}}"#,
                Suppression::Standard,
            ),
            (
                r#"{"audio_processing":{"typing_suppression":true}}"#,
                Suppression::Strong,
            ),
            (
                r#"{"audio_processing":{"noise_suppression":true,"typing_suppression":true}}"#,
                Suppression::Strong,
            ),
        ] {
            assert_eq!(suppression(json)?, choice, "{json}");
        }
        let invalid: Settings = serde_json::from_str(r#"{"transmission":{"ptt_release_ms":501}}"#)?;
        assert!(invalid.validate().is_err());
        assert_eq!(
            minimal.audio_processing,
            crate::audio_processing::Settings::default()
        );
        assert!(
            serde_json::from_str::<Settings>(r#"{"audio_processing":{"noise_suppresion":true}}"#)
                .is_err()
        );
        assert_eq!(minimal.keybinds, Keybinds::default());
        assert!(
            minimal.auto_download_updates,
            "updates download unless turned off"
        );
        assert!(
            !serde_json::to_string(&Settings::default())?.contains("auto_download_updates"),
            "the default stays out of the file"
        );
        assert!(serde_json::to_string(&settings)?.contains(r#""auto_download_updates":false"#));
        assert!(serde_json::from_str::<Settings>(r#"{"nicknmae":"Alex"}"#).is_err());
        let themed: Settings =
            serde_json::from_str(r#"{"appearance":{"scheme":"dark","dark_theme":"ember"}}"#)?;
        assert_eq!(themed.appearance.light_theme, ThemeName::Flexspeak);
        assert_eq!(themed.appearance.theme(true), ThemeName::Ember);
        assert!(
            !serde_json::to_string(&Settings::default())?.contains("appearance"),
            "the default appearance stays out of the file"
        );
        assert!(
            Settings {
                playback_volume_percent: 101,
                ..Settings::default()
            }
            .validate()
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn save_replaces_complete_settings_and_failed_load_preserves_the_file() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "flexspeak-settings-test-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        let path = root.join("settings.json");
        assert_eq!(load(&path)?, None);
        assert!(
            !path.exists(),
            "Starting setup must not create a completed config"
        );
        let mut settings = Settings {
            nickname: "Saved name".into(),
            ..Settings::default()
        };
        save(&path, &settings)?;
        assert_eq!(load(&path)?, Some(settings.clone()));
        let old = fs::read(&path)?;
        settings.playback_volume_percent = 200;
        assert!(save(&path, &settings).is_err());
        assert_eq!(fs::read(&path)?, old);
        fs::write(&path, "{ malformed")?;
        assert!(load(&path).is_err());
        assert_eq!(fs::read_to_string(&path)?, "{ malformed");
        fs::remove_dir_all(root)?;
        Ok(())
    }

    fn travelling() -> Settings {
        Settings {
            servers: vec![
                Server {
                    name: "Friends".into(),
                    address: "voice.example".into(),
                    auto_connect: true,
                    password: "sealed-secret".into(),
                    default_channel: Some(DefaultChannel {
                        id: 7,
                        name: "Raid night".into(),
                    }),
                    identity: "ab".repeat(20),
                    new_there: true,
                    nickname: "Sammy".into(),
                    own_name: "The Friends' Place".into(),
                    icon: "ab12.png".into(),
                    large_chat: true,
                },
                Server::new("other.example:9988"),
            ],
            nickname: "Sam".into(),
            transmission: crate::transmission::Settings {
                mode: crate::transmission::Mode::VoiceActivation,
                voice_threshold_db: -30,
                ptt_release_ms: 200,
            },
            appearance: Appearance {
                scheme: ColorScheme::Light,
                light_theme: ThemeName::Ocean,
                ..Appearance::default()
            },
            footer_hidden: true,
            chat: Chat {
                hidden: false,
                popups: false,
                ..Chat::default()
            },
            close_button: CloseButton::HideToTray,
            sound_cues: false,
            hide_system_clients: false,
            even_out_voices: true,
            even_out_streams: true,
            lower_streams: true,
            user_audio: BTreeMap::from([(
                "uid-1".into(),
                UserAudio {
                    volume_percent: 150,
                    muted: true,
                    even_out: false,
                },
            )]),
            stream_volumes: BTreeMap::from([("uid-2".into(), 60)]),
            stream_muted: BTreeSet::from(["uid-3".into()]),
            contacts: crate::contacts::Settings {
                on: true,
                people: BTreeMap::from([(
                    "uid-1".into(),
                    crate::contacts::Contact {
                        standing: crate::contacts::Standing::Blocked,
                        name: "Theo".into(),
                    },
                )]),
            },
            ..Settings::default()
        }
    }

    #[test]
    fn closing_quits_unless_told_otherwise_also_for_an_account_that_had_the_old_default() {
        assert_eq!(Settings::default().close_button, CloseButton::Quit);
        let closing = |close_button| Settings {
            close_button,
            ..Settings::default()
        };
        let taken = |copy: serde_json::Value, here| {
            let mut onto = closing(here);
            Synced::read(&copy).apply(&mut onto);
            onto.close_button
        };
        for here in CloseButton::ALL {
            let old = serde_json::json!({"close_button": "ask"});
            assert_eq!(taken(old, here), CloseButton::Quit);
            assert_eq!(taken(serde_json::json!({}), here), here);
            for choice in CloseButton::ALL {
                let copy = serde_json::to_value(Synced::from_settings(&closing(choice))).unwrap();
                assert_eq!(taken(copy, here), choice);
            }
        }
    }

    #[test]
    fn synced_settings_round_trip_what_travels() {
        let from = travelling();
        let json = serde_json::to_value(Synced::from_settings(&from)).unwrap();
        assert_eq!(Synced::read(&json), Synced::from_settings(&from));
        let mut onto = Settings::default();
        Synced::read(&json).apply(&mut onto);
        assert_eq!(onto.nickname, "Sam");
        assert_eq!(onto.transmission, from.transmission);
        assert_eq!(onto.appearance, from.appearance);
        assert!(onto.footer_hidden);
        assert!(!onto.chat.popups);
        assert!(onto.chat.hidden, "each computer opens its own");
        assert_eq!(onto.close_button, CloseButton::HideToTray);
        assert!(!onto.sound_cues);
        assert!(!onto.hide_system_clients);
        assert!(onto.even_out_voices);
        assert!(onto.even_out_streams);
        assert!(onto.lower_streams);
        assert_eq!(onto.user_audio, from.user_audio);
        assert_eq!(onto.contacts, from.contacts);
        assert_eq!(onto.stream_volumes, from.stream_volumes);
        assert_eq!(onto.stream_muted, from.stream_muted);
        assert_eq!(onto.servers.len(), 2);
        assert!(onto.servers[0].auto_connect);
        assert_eq!(onto.servers[0].name, "Friends");
        assert_eq!(onto.servers[0].nickname, "Sammy");
        assert!(Synced::read(&json).matches(&onto));
    }

    #[test]
    fn opening_or_folding_the_chat_changes_nothing_that_travels() {
        let folded = travelling();
        let mut open = folded.clone();
        open.chat.hidden = !folded.chat.hidden;
        assert_eq!(Synced::from_settings(&open), Synced::from_settings(&folded));
        // Neither does a copy from a version that sends it.
        let mut copy = Synced::from_settings(&folded);
        copy.chat = Some(open.chat);
        let mut onto = folded.clone();
        copy.apply(&mut onto);
        assert_eq!(onto.chat, folded.chat);
    }

    #[test]
    fn passwords_never_travel_and_a_local_one_survives() {
        let from = travelling();
        let text = serde_json::to_string(&Synced::from_settings(&from)).unwrap();
        assert!(!text.contains("password"), "{text}");
        assert!(!text.contains("sealed-secret"), "{text}");
        // Neither does the identity chosen for a server: it is a file on this computer. And so
        // it is asked on each of them whether a server knows you by another.
        assert!(
            !text.contains("identity") && !text.contains("abab"),
            "{text}"
        );
        assert!(!text.contains("new_there"), "{text}");
        // This computer remembers a password for voice.example; the fetched list keeps it.
        let mut here = Settings {
            servers: vec![Server {
                password: "kept-here".into(),
                identity: "cd".repeat(20),
                new_there: true,
                ..Server::new(" voice.example ")
            }],
            ..Settings::default()
        };
        let fetched = Synced {
            servers: Some(vec![
                SyncedServer {
                    name: "Renamed".into(),
                    address: "voice.example".into(),
                    auto_connect: false,
                    default_channel: None,
                    nickname: None,
                    large_chat: None,
                },
                SyncedServer {
                    address: "new.example".into(),
                    ..SyncedServer::default()
                },
            ]),
            ..Synced::default()
        };
        fetched.apply(&mut here);
        assert_eq!(here.servers[0].password, "kept-here");
        assert_eq!(here.servers[0].identity, "cd".repeat(20));
        assert_eq!(
            here.servers[1].identity,
            "cd".repeat(20),
            "as one added here"
        );
        assert_eq!(here.servers[0].name, "Renamed");
        assert!(here.servers[0].new_there && !here.servers[1].new_there);
        assert_eq!(here.servers[1].password, "");
    }

    /// A version of the app from before nicknames for one server sends its list without them.
    #[test]
    fn a_servers_nickname_travels_and_an_older_version_doesnt_clear_it() {
        let nickname_after = |sent: Option<&str>| {
            let mut here = Settings {
                servers: vec![Server {
                    nickname: "Sammy".into(),
                    ..Server::new("voice.example")
                }],
                ..Settings::default()
            };
            let fetched = Synced {
                servers: Some(vec![SyncedServer {
                    address: "voice.example".into(),
                    nickname: sent.map(str::to_owned),
                    ..SyncedServer::default()
                }]),
                ..Synced::default()
            };
            fetched.apply(&mut here);
            here.servers.remove(0).nickname
        };
        assert_eq!(nickname_after(Some(" Robin ")), "Robin");
        assert_eq!(nickname_after(Some("")), "", "back to the usual one");
        assert_eq!(nickname_after(None), "Sammy");
        assert_eq!(nickname_after(Some("x")), "Sammy", "no server takes it");
    }

    #[test]
    fn a_servers_large_chat_travels_and_an_older_version_doesnt_switch_it() {
        for (here, sent, after) in [
            (false, Some(true), true),
            (true, Some(false), false),
            (true, None, true),
            (false, None, false),
        ] {
            let mut settings = Settings {
                servers: vec![Server {
                    large_chat: here,
                    ..Server::new("voice.example")
                }],
                ..Settings::default()
            };
            let fetched = Synced {
                servers: Some(vec![SyncedServer {
                    address: "voice.example".into(),
                    large_chat: sent,
                    ..SyncedServer::default()
                }]),
                ..Synced::default()
            };
            fetched.apply(&mut settings);
            assert_eq!(settings.servers[0].large_chat, after, "{here} and {sent:?}");
        }
    }

    #[test]
    fn a_server_whose_address_was_changed_elsewhere_keeps_its_identity_but_no_password() {
        let server = |name: &str, address: &str, identity: &str| Server {
            name: name.into(),
            password: "sealed".into(),
            identity: identity.into(),
            own_name: address.into(),
            icon: format!("{identity}.png"),
            ..Server::new(address)
        };
        let mut here = Settings {
            servers: vec![
                server("Guild", "old.example", "ab"),
                server("", "ts.example", "cd"),
                server("Gone", "gone.example", "ef"),
            ],
            ..Settings::default()
        };
        let there = |name: &str, address: &str| SyncedServer {
            name: name.into(),
            address: address.into(),
            ..SyncedServer::default()
        };
        let fetched = Synced {
            servers: Some(vec![
                there("Guild", "new.example"),
                there("Added", "added.example"),
                there("Named", "TS.example:9987"),
            ]),
            ..Synced::default()
        };
        fetched.apply(&mut here);
        let kept: Vec<_> = here
            .servers
            .iter()
            .map(|server| (server.identity.as_str(), server.password.as_str()))
            .collect();
        assert_eq!(kept, [("ab", ""), ("", ""), ("cd", "sealed")]);
        // So does its picture; what it calls itself was the old address's own.
        let looks: Vec<_> = here
            .servers
            .iter()
            .map(|server| (server.icon.as_str(), server.own_name.as_str()))
            .collect();
        assert_eq!(looks, [("ab.png", ""), ("", ""), ("cd.png", "ts.example")]);

        // Without a name, it is the one that differs where it stood.
        let list = || vec![server("", "a.example", "ab"), server("", "b.example", "cd")];
        for (addresses, identities) in [
            (&["moved.example", "b.example"][..], &["ab", "cd"][..]),
            (
                &["a.example", "b.example", "added.example"],
                &["ab", "cd", ""],
            ),
            (&["b.example", "added.example"], &["cd", ""]),
        ] {
            let mut here = Settings {
                servers: list(),
                ..Settings::default()
            };
            let servers = addresses.iter().map(|address| there("", address)).collect();
            let fetched = Synced {
                servers: Some(servers),
                ..Synced::default()
            };
            fetched.apply(&mut here);
            let kept: Vec<_> = here.servers.iter().map(|s| s.identity.as_str()).collect();
            assert_eq!(kept, identities, "{addresses:?}");
        }
    }

    #[test]
    fn applying_leaves_what_stays_on_this_computer_alone() {
        let mut here = Settings {
            playback_volume_percent: 30,
            input_device_id: Some("input-id".into()),
            output_device_id: Some("output-id".into()),
            input_device_name: Some("Desk Microphone".into()),
            output_device_name: Some("Headset".into()),
            keybinds: Keybinds {
                toggle_mute: "F8".into(),
                ..Keybinds::default()
            },
            window: Some(WindowPlace {
                x: 1,
                y: 2,
                width: 800,
                height: 600,
                maximized: false,
            }),
            sidebar_width: Some(300),
            chat_height: Some(320),
            log_pane: LogPane {
                height: 200,
                collapsed: true,
            },
            share_viewers_open: true,
            collapsed_channels: BTreeMap::from([("voice.example".into(), BTreeSet::from([4]))]),
            open_sections: BTreeMap::from([("voice.example".into(), BTreeSet::from([5]))]),
            closed_sections: BTreeMap::from([("voice.example".into(), BTreeSet::from([6]))]),
            own_channel_only: BTreeSet::from(["voice.example".into()]),
            streaming: Streaming {
                hardware_av1: true,
                fast_capture: false,
            },
            skip_install_prompt: true,
            backend_session: Some("sealed".into()),
            settings_sync_version: 7,
            whisper: crate::whisper::Settings {
                reply_key: "F9".into(),
                ..Default::default()
            },
            ..Settings::default()
        };
        let before = here.clone();
        let text = serde_json::to_string(&Synced::from_settings(&here)).unwrap();
        for local in [
            "playback_volume",
            "input_device",
            "output_device",
            "keybinds",
            "window",
            "sidebar",
            "log_pane",
            "share_viewers",
            "collapsed",
            "open_sections",
            "closed_sections",
            "own_channel_only",
            "own_name",
            "icon",
            "streaming",
            "skip_install",
            "monster",
            "settings_sync",
            "whisper",
        ] {
            assert!(!text.contains(local), "{local} travelled: {text}");
        }
        Synced::from_settings(&travelling()).apply(&mut here);
        assert_eq!(here.nickname, "Sam");
        here.servers = before.servers.clone();
        here.nickname = before.nickname.clone();
        assert_eq!(here.playback_volume_percent, 30);
        assert_eq!(here.input_device_id, before.input_device_id);
        assert_eq!(here.output_device_id, before.output_device_id);
        assert_eq!(here.input_device_name, before.input_device_name);
        assert_eq!(here.output_device_name, before.output_device_name);
        assert_eq!(here.keybinds, before.keybinds);
        assert_eq!(here.whisper, before.whisper);
        assert_eq!(here.window, before.window);
        assert_eq!(here.sidebar_width, before.sidebar_width);
        assert_eq!(here.chat_height, before.chat_height);
        assert_eq!(here.log_pane, before.log_pane);
        assert!(here.share_viewers_open);
        assert_eq!(here.collapsed_channels, before.collapsed_channels);
        assert_eq!(here.open_sections, before.open_sections);
        assert_eq!(here.closed_sections, before.closed_sections);
        assert_eq!(here.own_channel_only, before.own_channel_only);
        assert_eq!(here.streaming, before.streaming);
        assert!(here.skip_install_prompt);
        assert_eq!(here.backend_session, before.backend_session);
        assert_eq!(here.settings_sync_version, 7);
    }

    #[test]
    fn unknown_missing_and_unreadable_synced_fields_are_tolerated() {
        let mut here = Settings {
            nickname: "Here".into(),
            footer_hidden: true,
            ..Settings::default()
        };
        // From a newer version: a field this one doesn't know, a nickname, and a footer value
        // of a shape it can't read. Everything else is missing.
        let fetched = Synced::read(&serde_json::json!({
            "laser_mode": true,
            "nickname": "Sam",
            "footer_hidden": { "new": "shape" },
            "transmission": { "mode": "push_to_talk", "voice_threshold_db": 5, "ptt_release_ms": 9999 },
        }));
        assert_eq!(fetched.nickname.as_deref(), Some("Sam"));
        assert_eq!(fetched.footer_hidden, None);
        let before = here.clone();
        fetched.apply(&mut here);
        assert_eq!(here.nickname, "Sam");
        assert!(here.footer_hidden, "unreadable keeps this computer's");
        assert_eq!(
            here.transmission, before.transmission,
            "invalid keeps this computer's"
        );
        assert_eq!(
            here.servers, before.servers,
            "missing keeps this computer's"
        );
        assert_eq!(here.appearance, before.appearance);
        // Something that isn't an object at all changes nothing.
        let mut same = before.clone();
        Synced::read(&serde_json::json!([1, 2])).apply(&mut same);
        assert_eq!(same, before);
        // An empty server list or a blank nickname would make the settings invalid.
        let mut kept = before.clone();
        Synced::read(&serde_json::json!({ "servers": [], "nickname": "  " })).apply(&mut kept);
        assert_eq!(kept, before);
    }
}
