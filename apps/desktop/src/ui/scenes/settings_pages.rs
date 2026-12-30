//! The pages of the settings, but for those that have a file of their own.

use super::super::settings::Fold;
use super::connected::{connected, member_states};
use super::dialogs::{FALLBACK, TAKEN, alert_details, ended};
use super::people::member_volume;
use super::saved;
use super::setup::plugged_in;
use crate::alerts::Source;
use crate::permissions::Status;
use crate::{App, SettingsPage, audio_processing, client, settings, transmission};

scenes! {
    settings_page, settings_nickname_empty, settings_appearance, settings_general, settings_omarchy,
    settings_sounds, settings_sounds_pack, settings_sounds_no_teamspeak, settings_sounds_open,
    settings_sounds_search, settings_appearance_extra, settings_more_themes,
    settings_more_themes_open, settings_audio, settings_audio_devices, settings_audio_no_microphone,
    settings_audio_voice, settings_audio_voice_quiet, settings_audio_ptt,
    settings_audio_ptt_recording, settings_audio_as_left, settings_audio_even_out,
    settings_audio_unplugged, settings_audio_refused, member_volume_even_out,
    member_volume_left_out, settings_streaming, settings_streaming_even_out, settings_picker,
    settings_shortcuts, settings_shortcuts_recording, settings_shortcuts_held,
    settings_shortcuts_layout, settings_shortcuts_taken, settings_shortcuts_none,
    settings_shortcuts_extra, settings_shortcuts_extra_pad, settings_permissions, settings_file,
    settings_file_unread, settings_search, settings_tray, settings_empty_search,
    settings_search_opened, settings_search_picked, settings_connected, themes, connected_tokyo_day,
    interface_size_large, settings_interface_size, audio_processing_page, audio_processing_standard,
    alert_settings, settings_file_damaged, settings_error_log, settings_error_log_empty,
    settings_diagnostics_debug,
}

pub fn settings_page(s: &mut App) {
    settings_at(s, SettingsPage::Servers);
}

pub fn settings_at(s: &mut App, page: SettingsPage) {
    saved(s);
    s.settings_path = Some("/Users/jan/Library/Application Support/Flexspeak/settings.json".into());
    s.log_folder = Some("/Users/jan/Library/Application Support/Flexspeak/logs".into());
    s.open_settings(page);
}

/// Searching for a theme by name, with the long theme list further down the page.
pub fn settings_more_themes(s: &mut App) {
    settings_appearance(s);
    s.settings_path = Some("/home/jan/.config/flexspeak/settings.json".into());
    s.settings_query = "mocha".into();
}

/// More Themes opened, with Catppuccin's collection just found by search.
pub fn settings_more_themes_open(s: &mut App) {
    settings_appearance(s);
    s.ui.more_themes = Some(true);
    s.ui.settings_target = Some(("row-more-themes-catppuccin".into(), 1));
}

/// Opens a part of Settings that starts folded.
pub fn unfold(s: &mut App, fold: Fold) {
    s.ui.unfolded.insert(fold);
}

/// Settings › Notifications while connected: the sounds, messages and what is said of your
/// microphone.
pub fn settings_sounds(s: &mut App) {
    connected(s);
    plugged_in(s);
    s.sound_bank = std::sync::Arc::new(crate::sounds::Bank::offering(&[
        ("default_male", "Default Sound Pack (Male)"),
        ("Clean", "Clean sounds & Short TTS"),
        ("Polish", "Female Polish Soundpack - Marshmallow"),
    ]));
    s.settings_page = Some(SettingsPage::Notifications);
}

/// Settings › General: the tray icon and running setup again.
pub fn settings_general(s: &mut App) {
    settings_at(s, SettingsPage::General);
}

/// One of the packs TeamSpeak has besides its own chosen, with the pack menu open.
pub fn settings_sounds_pack(s: &mut App) {
    settings_sounds(s);
    s.sounds.pack = crate::sounds::Pack::Listed("default_male".into());
    s.ui.open = Some("sound-pack");
}

/// Two groups opened to their sounds, one of which is off, and another group switched off whole.
pub fn settings_sounds_open(s: &mut App) {
    use crate::sounds::{Group, Sound};
    settings_sounds(s);
    unfold(s, Fold::Events);
    unfold(s, Fold::Sounds(Group::Controls));
    unfold(s, Fold::Sounds(Group::Streams));
    s.sounds.set_sound(Sound::ViewerLeft, false);
    s.sounds.set_group(Group::Channel, false);
}

/// Searching for one sound lists it while its group is still closed.
pub fn settings_sounds_search(s: &mut App) {
    settings_sounds(s);
    s.settings_query = "whisper".into();
}

/// On a computer without TeamSpeak, with the pack menu open.
pub fn settings_sounds_no_teamspeak(s: &mut App) {
    settings_sounds(s);
    s.sound_bank = std::sync::Arc::default();
    s.ui.open = Some("sound-pack");
}

/// On an Omarchy desktop, following its Nord theme.
pub fn settings_omarchy(s: &mut App) {
    settings_appearance(s);
    s.settings_path = Some("/home/jan/.config/flexspeak/settings.json".into());
    let nord = s.theme_library.find("omarchy-nord").and_then(|t| t.dark);
    s.omarchy = nord.map(|colors| crate::omarchy::Current {
        name: "Nord".into(),
        dark: true,
        colors,
    });
}

pub fn settings_appearance(s: &mut App) {
    settings_at(s, SettingsPage::Appearance);
}

/// A theme from More Themes for dark: the Dark card shows it.
pub fn settings_appearance_extra(s: &mut App) {
    settings_appearance(s);
    s.appearance.dark_theme_id = Some("catppuccin-mocha".into());
}

/// Settings › Audio with nothing chosen: the system's default, named under its label.
pub fn settings_audio(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    plugged_in(s);
}

/// The list of microphones, which begins with the system's default.
pub fn settings_audio_devices(s: &mut App) {
    settings_audio(s);
    s.ui.open = Some("input-device");
}

/// None is connected, and none was chosen.
pub fn settings_audio_no_microphone(s: &mut App) {
    settings_audio(s);
    s.devices.inputs.clear();
    s.devices.input = None;
}

/// Connected and muted, you say something: loud enough to be sent if you weren't.
pub fn settings_audio_voice(s: &mut App) {
    connected(s);
    plugged_in(s);
    s.server_mut().muted = true;
    s.transmission.mode = crate::transmission::Mode::VoiceActivation;
    s.open_settings(SettingsPage::Audio);
    s.ui.voice_db = Some(-18.0);
}

/// The same with the noise of a quiet room, which stays under the threshold.
pub fn settings_audio_voice_quiet(s: &mut App) {
    settings_audio_voice(s);
    s.ui.voice_db = Some(-52.0);
}

/// What you hear: the output, its volume and voices evened out.
pub fn settings_audio_even_out(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    plugged_in(s);
    s.even_out_voices = true;
}

/// Windows refuses the microphone: the page says so first, with the way to allow it.
pub fn settings_audio_refused(s: &mut App) {
    settings_audio(s);
    s.permissions.status = [Status::Denied, Status::NotRequired, Status::NotRequired];
}

/// The chosen microphone isn't plugged in: it stays chosen, and says so.
pub fn settings_audio_unplugged(s: &mut App) {
    settings_audio(s);
    s.input = Some(crate::audio::DeviceChoice {
        id: "unplugged".into(),
        name: "Yeti Stereo Microphone".into(),
    });
}

/// Someone's volume while voices are evened out: they can be left out of it.
pub fn member_volume_even_out(s: &mut App) {
    member_volume(s);
    s.even_out_voices = true;
}

/// A music bot left out of evening out.
pub fn member_volume_left_out(s: &mut App) {
    member_volume_even_out(s);
    s.user_audio.get_mut("uid-3").unwrap().even_out = false;
}

/// Push to talk chosen: its key is set right there, under the mode.
pub fn settings_audio_ptt(s: &mut App) {
    settings_audio(s);
    s.transmission.mode = crate::transmission::Mode::PushToTalk;
}

/// Its key being recorded; on Windows a mouse button will do as well.
pub fn settings_audio_ptt_recording(s: &mut App) {
    settings_audio_ptt(s);
    let _ = s.update(crate::Message::RecordShortcut(
        crate::shortcuts::Binding::PushToTalk,
    ));
    s.sync_fields();
}

/// The microphone goes back to how it was left on each server.
pub fn settings_audio_as_left(s: &mut App) {
    settings_audio(s);
    s.mic_start = settings::MicStart::AsLeft;
    s.muted_notice = false;
}

/// An emptied nickname, committed: the reason shows under the field.
pub fn settings_nickname_empty(s: &mut App) {
    settings_page(s);
    let _ = s.update(crate::Message::Nickname(String::new()));
    let _ = s.update(crate::Message::CommitNickname);
    s.sync_fields();
}

/// Settings > Streaming with both options on.
pub fn settings_streaming(s: &mut App) {
    settings_at(s, SettingsPage::Streaming);
    s.stream_options = crate::settings::Streaming {
        hardware_av1: true,
        fast_capture: true,
    };
}

/// Streams evened out and lowered for voices, under Watching.
pub fn settings_streaming_even_out(s: &mut App) {
    settings_streaming(s);
    s.even_out_streams = true;
    s.home.streaming.surfaces.set_lower(true);
}

/// The microphone menu open inside the window: it draws above the panel.
pub fn settings_picker(s: &mut App) {
    settings_audio(s);
    s.ui.open = Some("input-device");
}

pub fn settings_shortcuts_recording(s: &mut App) {
    settings_shortcuts(s);
    let _ = s.update(crate::Message::RecordShortcut(
        crate::shortcuts::Binding::Deafen,
    ));
    s.sync_fields();
}

/// Ctrl and Shift held down while the new key for deafen is awaited: one more is needed.
pub fn settings_shortcuts_held(s: &mut App) {
    settings_shortcuts_recording(s);
    let held = rune::Mods {
        ctrl: true,
        shift: true,
        ..rune::Mods::default()
    };
    if let Some(capture) = &mut s.key_capture {
        capture.follow(&rune::PhysicalInput::Modifiers(held), false);
    }
}

pub fn settings_shortcuts(s: &mut App) {
    settings_at(s, SettingsPage::Shortcuts);
    s.keybind_draft.toggle_mute = "Ctrl+Shift+M".into();
    s.keybind_draft.toggle_deafen = "Ctrl+Shift+D".into();
    // A Flexspeak running meanwhile holds the ones in the settings file.
    s.taken_shortcuts.clear();
    s.sync_fields();
}

/// Keys that are named by what this computer's keyboard layout types with them: on a German one
/// `#` and `Ctrl+^`. The one just pressed for deafen can't be a shortcut.
pub fn settings_shortcuts_layout(s: &mut App) {
    settings_shortcuts_recording(s);
    s.keybinds.toggle_mute = "Slash".into();
    s.keybinds.push_to_talk = "Ctrl+Backslash".into();
    s.keybind_draft = s.keybinds.clone();
    let unusable = crate::shortcuts::Recorded::Unusable;
    let _ = s.update(crate::Message::Recorded(unusable));
}

/// Mute cleared, and another app holding the deafen shortcut.
pub fn settings_shortcuts_taken(s: &mut App) {
    settings_shortcuts(s);
    s.keybind_draft.toggle_mute.clear();
    s.taken_shortcuts = vec![crate::shortcuts::Binding::Deafen];
    s.sync_fields();
}

/// The system gives this app no shortcuts at all.
pub fn settings_shortcuts_none(s: &mut App) {
    settings_shortcuts(s);
    let told = "Global shortcuts don't work now. Restart Flexspeak to try again.";
    s.shortcut_error = Some(told.into());
}

/// Shortcuts that also work while Shift, Ctrl or Alt is held: `#` on a German keyboard.
pub fn settings_shortcuts_extra(s: &mut App) {
    settings_shortcuts(s);
    s.keybind_draft.toggle_mute = "Slash".into();
    s.keybind_draft.extra_modifiers = true;
}

/// The same with a number pad digit, which Shift makes another key on Windows.
pub fn settings_shortcuts_extra_pad(s: &mut App) {
    settings_shortcuts_extra(s);
    s.keybind_draft.toggle_mute = "Numpad0".into();
}

/// A mix of answers, to show the same live status outside setup.
pub fn settings_permissions(s: &mut App) {
    settings_at(s, SettingsPage::Permissions);
    s.permissions.status = [Status::Granted, Status::Denied, Status::NotDetermined];
}

/// The settings file was edited by hand while the app runs, and taken over.
pub fn settings_file(s: &mut App) {
    settings_at(s, SettingsPage::General);
    unfold(s, Fold::Advanced(SettingsPage::General));
    s.settings_message = Some("Settings reloaded".into());
}

/// An edit to it that can't be read: the card and the place it leads to.
pub fn settings_file_unread(s: &mut App) {
    settings_at(s, SettingsPage::General);
    let why = "The settings file can't be read: something is wrong in line 14.";
    s.settings_edit_problem = Some(why.into());
    s.alerts.raise_once(
        Source::SettingsLoad,
        &format!("{why} Flexspeak goes on with the settings it has."),
    );
}

/// A query that finds rows on several pages, listed in the pages' place.
pub fn settings_search(s: &mut App) {
    settings_at(s, SettingsPage::Servers);
    s.settings_query = "mic".into();
    s.sync_fields();
}

/// Settings searched for the notification-area icon's switch (Windows and macOS only).
pub fn settings_tray(s: &mut App) {
    settings_at(s, SettingsPage::Appearance);
    s.settings_query = "tray".into();
    s.sync_fields();
}

pub fn settings_empty_search(s: &mut App) {
    settings_at(s, SettingsPage::Servers);
    s.settings_query = "bluetooth".into();
    s.sync_fields();
}

/// A search result just opened: its page, with the row it names marked.
pub fn settings_search_opened(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    s.ui.settings_target = Some(("row-talking-noise-suppression".into(), 1));
}

/// The arrow keys have moved down the results.
pub fn settings_search_picked(s: &mut App) {
    settings_search(s);
    s.ui.settings_pick = 2;
}

/// Settings over the connected server, with the server fields locked.
pub fn settings_connected(s: &mut App) {
    connected(s);
    s.settings_path = Some("/Users/jan/Library/Application Support/Flexspeak/settings.json".into());
    s.open_settings(SettingsPage::Servers);
}

/// Different themes for light and dark, in dark.
pub fn themes(s: &mut App) {
    settings_appearance(s);
    s.appearance.light_theme = settings::ThemeName::Grove;
    s.appearance.dark_theme = settings::ThemeName::Ember;
}

/// A bundled light theme whose own colours are too pale for the channels' background.
pub fn connected_tokyo_day(s: &mut App) {
    connected(s);
    s.appearance.scheme = settings::ColorScheme::Light;
    s.appearance.light_theme_id = Some("tokyo-night-day".into());
}

/// Settings > Appearance > Interface Size at 125%: the whole window drawn a quarter larger.
pub fn interface_size_large(s: &mut App) {
    member_states(s);
    s.interface_size = 125;
}

/// Settings opened at Interface Size, with 125% chosen.
pub fn settings_interface_size(s: &mut App) {
    settings_at(s, SettingsPage::Appearance);
    s.interface_size = 125;
}

/// Settings with every microphone effect on and voice activation chosen.
pub fn audio_processing_page(s: &mut App) {
    settings_at(s, SettingsPage::Audio);
    unfold(s, Fold::Advanced(SettingsPage::Audio));
    s.audio_processing = audio_processing::Settings {
        noise_suppression: true,
        suppression_level: audio_processing::SuppressionLevel::High,
        automatic_gain: true,
        echo_cancellation: true,
        typing_suppression: true,
    };
    s.transmission = transmission::Settings {
        mode: transmission::Mode::VoiceActivation,
        voice_threshold_db: -45,
        ..transmission::Settings::default()
    };
}

/// Standard noise suppression, which has a level of its own.
pub fn audio_processing_standard(s: &mut App) {
    audio_processing_page(s);
    s.audio_processing.typing_suppression = false;
}

/// The page it leads to, with the way out.
pub fn settings_file_damaged(s: &mut App) {
    settings_at(s, SettingsPage::General);
    alert_details(s);
    s.settings_damaged =
        Some("The settings file can't be read: something is wrong in line 14.".into());
}

pub fn settings_error_log_empty(s: &mut App) {
    settings_at(s, SettingsPage::General);
}

/// Debug logging on, and a diagnostics bundle just saved for a bug report.
pub fn settings_diagnostics_debug(s: &mut App) {
    settings_at(s, SettingsPage::General);
    unfold(s, Fold::Advanced(SettingsPage::General));
    s.debug_logging = true;
    s.diagnostics_path =
        Some("/Users/jan/Downloads/flexspeak-diagnostics-20261113-142210.zip".into());
}

/// A session where a few things went wrong: some recovered, one repeated.
pub fn settings_error_log(s: &mut App) {
    connected(s);
    let id = s.active.expect("connected").0;
    s.alerts.raise(Source::Shortcuts, TAKEN);
    s.alerts.recover(Source::Shortcuts);
    s.alerts.raise(Source::AudioFallback, FALLBACK);
    s.alerts.raise(Source::AudioFallback, FALLBACK);
    s.alerts.recover(Source::AudioFallback);
    ended(s, &client::Refusal::Other("The connection broke off"));
    s.alerts.recover_at("ts.zirkumflex.io");
    for _ in 0..3 {
        s.alerts
            .raise_in(id, None, Source::Poke, "They're no longer on the server.");
    }
    s.alerts = {
        // Their notices are long gone; only the log remains.
        let mut alerts = std::mem::take(&mut s.alerts);
        for incident in alerts
            .visible()
            .iter()
            .map(|incident| incident.id)
            .collect::<Vec<_>>()
        {
            alerts.dismiss(incident);
        }
        alerts
    };
    s.settings_path = Some("/Users/jan/Library/Application Support/Flexspeak/settings.json".into());
    s.log_folder = Some("/Users/jan/Library/Application Support/Flexspeak/logs".into());
    s.open_settings(SettingsPage::General);
    unfold(s, Fold::ErrorLog);
}

/// Over Settings, the cards move to the bottom corner, clear of its header.
pub fn alert_settings(s: &mut App) {
    settings_shortcuts(s);
    s.alerts.raise(Source::Shortcuts, TAKEN);
}
