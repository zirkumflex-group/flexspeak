//! The settings that follow your account from one computer to the next.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::look::Appearance;
use super::server::{DefaultChannel, Server, usual_identity};
use super::{Caffeine, CloseButton, MicStart, Settings, StreamView};
use crate::chat::Settings as Chat;
use crate::client::UserAudio;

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
    /// Left out until somebody picks who may watch, so that a computer where nobody did never
    /// says "public" to one where Private was picked.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub share_private: Option<bool>,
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
    /// Without its shortcut, as those belong to one computer.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub drawing: Option<super::Drawing>,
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
            share_private: settings.share_private,
            stream_view: Some(settings.stream_view),
            drawing: Some(super::Drawing {
                key: String::new(),
                ..settings.drawing.clone()
            }),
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
        if let Some(private) = self.share_private {
            settings.share_private = Some(private);
        }
        if let Some(view) = self.stream_view {
            settings.stream_view = view;
        }
        if let Some(drawing) = self.drawing {
            let key = std::mem::take(&mut settings.drawing.key);
            settings.drawing = super::Drawing { key, ..drawing };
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
pub(super) fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value)
        .map_err(|error| tracing::debug!("A synced setting was left out: {error}"))
        .ok())
}
