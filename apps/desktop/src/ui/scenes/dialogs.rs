//! What stands over the window: closing it, passwords, alerts, and updates.

use std::time::Duration;

use super::super::settings::Fold;
use super::chat_files::{chat_files, chat_files_everywhere};
use super::connected::{connected, home};
use super::server_list::home_connecting_several;
use super::settings_pages::{settings_at, unfold};
use super::sharing::sharing;
use crate::alerts::Source;
use crate::updater::{self, Build, Phase, Progress, Retry};
use crate::{App, SettingsPage, client, hub, settings};

scenes! {
    install, close_prompt, close_prompt_no_tray, close_prompt_live, close_prompt_connecting,
    close_prompt_files, close_prompt_transfers, disconnect_files, password, server_password,
    server_password_wrong, alert, alert_dropped, alert_kicked, alert_banned, alert_nickname_taken,
    alert_audio_fallback, alert_no_audio, alert_no_microphone, alert_microphone_fallback,
    alert_shortcut_taken, alert_several, alert_move, alert_details, update_available,
    update_whats_new, update_downloading, update_ready, update_restart_files, update_installing,
    update_download_failed, update_install_failed, update_installed, update_settings,
    update_settings_first_check, update_settings_changelog, update_settings_downloading,
    update_check_failed,
}

pub fn install(s: &mut App) {
    home(s);
    s.install_offer = Some(crate::install::Offer {
        from: "/Users/jan/Downloads/Flexspeak.app".into(),
        to: "/Applications/Flexspeak.app".into(),
    });
    s.install_prompt = true;
}

/// The window's close button was pressed, set to ask each time or as it is usually.
pub fn closing(s: &mut App, close_button: settings::CloseButton) {
    s.saved = Some(settings::Settings {
        close_button,
        ..Default::default()
    });
    s.appearance.hide_tray_icon = false;
    s.close_prompt = true;
}

/// Set to ask each time, while connected and with the tray icon on.
pub fn close_prompt(s: &mut App) {
    connected(s);
    closing(s, settings::CloseButton::Ask);
}

/// The same while you share.
pub fn close_prompt_live(s: &mut App) {
    sharing(s);
    closing(s, settings::CloseButton::Ask);
}

/// The same with the tray icon switched off: nowhere to hide, so Quit is the default.
pub fn close_prompt_no_tray(s: &mut App) {
    close_prompt(s);
    s.appearance.hide_tray_icon = true;
}

/// Nothing is up yet, but two servers are still being tried.
pub fn close_prompt_connecting(s: &mut App) {
    home_connecting_several(s);
    closing(s, settings::CloseButton::Ask);
}

/// Two files are on their way to the chat, which is asked about however it is set.
pub fn close_prompt_files(s: &mut App) {
    chat_files(s);
    closing(s, settings::CloseButton::Quit);
}

/// The same with files being downloaded too, and nowhere to hide.
pub fn close_prompt_transfers(s: &mut App) {
    chat_files_everywhere(s);
    closing(s, settings::CloseButton::Quit);
    s.appearance.hide_tray_icon = true;
}

/// Restart was pressed for an update while two files are on their way.
pub fn update_restart_files(s: &mut App) {
    chat_files(s);
    with_update(s, Phase::Ready);
    s.close_prompt = true;
    s.close_restarts = true;
}

/// Disconnect while two files are on their way asks first.
pub fn disconnect_files(s: &mut App) {
    chat_files(s);
    s.disconnect_prompt = s.active;
}

pub fn password(s: &mut App) {
    connected(s);
    s.server_mut().password_channel = Some(3);
}

/// The server refused to let you in without its password.
pub fn server_password(s: &mut App) {
    home(s);
    s.ask_password(crate::ServerPasswordPrompt {
        index: 0,
        title: "Zirkumflex".into(),
        ..Default::default()
    });
}

/// The password tried was wrong: the prompt stays with a reason.
pub fn server_password_wrong(s: &mut App) {
    server_password(s);
    if let Some(prompt) = s.server_password_prompts.front_mut() {
        prompt.error = Some("That password is wrong.".into());
    }
}

/// A saved server that never answered: the strip offers to try again.
pub fn alert(s: &mut App) {
    home(s);
    s.alerts.raise_at(
        "ts.zirkumflex.io",
        Some("Zirkumflex".into()),
        Source::Connection,
        "The server didn't answer. Check the address and port, or try again later.",
    );
}

/// Thrown off a server: back on the saved servers, with a way back in.
pub fn alert_dropped(s: &mut App) {
    home(s);
    ended(s, &client::Refusal::Other("The connection broke off"));
}

/// Kicked: the strip says by whom and why, and offers no Reconnect.
pub fn alert_kicked(s: &mut App) {
    home(s);
    sent_away(s, client::Refusal::Kicked, "Take a break", None);
}

/// Banned for a while, for a reason that takes some words.
pub fn alert_banned(s: &mut App) {
    home(s);
    sent_away(
        s,
        client::Refusal::Banned,
        "You were asked three times to stop playing music into Raid night. Come back tomorrow \
         and we'll talk about it",
        Some(Duration::from_secs(7200)),
    );
}

fn sent_away(
    s: &mut App,
    refusal: fn(client::By) -> client::Refusal,
    reason: &str,
    ban: Option<Duration>,
) {
    let by = client::By {
        name: "Mara".into(),
        reason: client::Typed(reason.into()),
        ban,
    };
    ended(s, &refusal(by));
}

/// The connection to a server is over for this reason, with the library's words behind it.
pub fn ended(s: &mut App, refusal: &client::Refusal) {
    s.alerts.raise_refused_at(
        "ts.zirkumflex.io",
        Some("Zirkumflex".into()),
        Source::Dropped,
        &refusal.sentence(),
        &format!("TeamSpeak connection failed: {refusal}: Connection aborted"),
        !refusal.deliberate(),
    );
}

/// A name you chose in Settings, which someone on this server goes by already.
pub fn alert_nickname_taken(s: &mut App) {
    connected(s);
    let Some(id) = s.active else { return };
    let refused = client::Event::NameRefused {
        wanted: "Mara".into(),
        still: "Jan".into(),
        taken: true,
    };
    let _ = s.update(crate::Message::Backend(id, refused));
}

/// Every server telling the same of the devices they share: which ends there are, and what is
/// wrong with them.
fn devices_told(s: &mut App, microphone: bool, output: bool, trouble: (hub::Problem, &str, &str)) {
    let (problem, what, so) = trouble;
    let devices = hub::Devices {
        ends: hub::Ends { microphone, output },
        trouble: Some(hub::Trouble {
            problem,
            what: what.into(),
            so: so.into(),
            cause: None,
        }),
    };
    let voice = microphone && output;
    if !voice {
        s.level = 0.0;
    }
    let servers: Vec<_> = s.sessions.iter().map(|session| session.id).collect();
    for id in servers {
        s.session_mut(id).expect("listed").transmitting &= voice;
        let told = client::Event::Devices(devices.clone());
        let _ = s.update(crate::Message::Backend(id, told));
    }
}

pub const FALLBACK: &str = "“Arctis Nova 7” isn't connected. You hear everyone through “Speakers (Realtek Audio)” until it's back.";

/// Headphones unplugged mid-call: still connected, playing through the speakers.
pub fn alert_audio_fallback(s: &mut App) {
    connected(s);
    let (what, so) = FALLBACK.split_once(". ").expect("two sentences");
    devices_told(s, true, true, (hub::Problem::OutputAway, what, so));
}

/// Nothing to play through: still connected, to read and to watch.
pub fn alert_no_audio(s: &mut App) {
    connected(s);
    let missing = (
        hub::Problem::NoOutput,
        "No headphones or speakers are connected",
        "You can read and watch, but you hear nobody and nobody hears you.",
    );
    devices_told(s, true, false, missing);
}

pub fn microphone_missing(s: &mut App) {
    let missing = (
        hub::Problem::NoMicrophone,
        "No microphone is connected",
        "You hear everyone, but nobody hears you.",
    );
    devices_told(s, false, true, missing);
}

/// No microphone: the card says so, and the button and your own row show it like anybody else's.
pub fn alert_no_microphone(s: &mut App) {
    connected(s);
    microphone_missing(s);
}

/// The chosen microphone unplugged, and the system's default in its place.
pub fn alert_microphone_fallback(s: &mut App) {
    connected(s);
    let away = (
        hub::Problem::MicrophoneAway,
        "“Yeti Stereo Microphone” isn't connected",
        "You talk through “Microphone (Arctis Nova 7)” until it's back.",
    );
    devices_told(s, true, true, away);
}

pub const TAKEN: &str = "Another app is using Ctrl+Shift+M, so the mute shortcut is off. Flexspeak takes it as soon as it's free.";

/// Launched while another app holds a shortcut: the other shortcuts work.
pub fn alert_shortcut_taken(s: &mut App) {
    connected(s);
    s.alerts.raise(Source::Shortcuts, TAKEN);
}

pub fn alert_several(s: &mut App) {
    alert_shortcut_taken(s);
    s.alerts.raise(Source::AudioFallback, FALLBACK);
    let id = s.active.expect("connected").0;
    for _ in 0..2 {
        s.alerts.raise_in(
            id,
            None,
            Source::Poke,
            "Theo couldn't be poked: they're no longer on the server.",
        );
    }
}

/// Several people moved at once, and some of them stayed: one card says who, and why.
pub fn alert_move(s: &mut App) {
    connected(s);
    let id = s.active.expect("connected").0;
    s.alerts.raise_in(
        id,
        None,
        Source::Move,
        "Theo and Mara couldn't be moved: you don't have permission.",
    );
}

/// A long detail, cut to fit the card.
pub fn alert_details(s: &mut App) {
    home(s);
    s.alerts.raise(
        Source::SettingsLoad,
        "The settings file can't be read: something is wrong in line 14. What you change isn't \
         kept until it is repaired or you start over.",
    );
}

const RUNNING: Build = Build {
    major: 0,
    minor: 1,
    patch: 0,
    number: 25,
};

/// A release build that has found build 26. Nothing is fetched; the scene only sets state.
pub fn with_update(s: &mut App, phase: Phase) {
    let mut u = updater::Updater::new(Some(RUNNING), Ok(updater::Package::MacApp), true);
    u.release = Some(updater::Release {
        tag: "v0.1.0-build.7".into(),
        build: Build {
            number: 26,
            ..RUNNING
        },
        asset: updater::Asset {
            name: updater::MACOS_DMG.into(),
            url: String::new(),
            size: 25_237_970,
            digest: None,
            mirror: None,
        },
        checksums_url: String::new(),
        notes: Box::new(demo_notes()),
    });
    u.phase = phase;
    s.updater = u;
}

fn downloading() -> Phase {
    Phase::Downloading(Progress {
        received: 12_118_000,
        total: Some(25_237_970),
        bytes_per_second: Some(3_420_000.0),
    })
}

/// The notice with its list of what's new open under the buttons.
pub fn update_whats_new(s: &mut App) {
    update_available(s);
    s.ui.update_notes = true;
}

fn demo_notes() -> updater::Notes {
    updater::Notes {
        new: vec![
            "Tokyo Night, Catppuccin and Omarchy themes".into(),
            "Your own themes in the settings file".into(),
        ],
        fixed: vec!["The channel error after restarting".into()],
        changed: vec!["Shortcuts can be a single key".into()],
    }
}

pub fn update_available(s: &mut App) {
    home(s);
    with_update(s, Phase::Available);
}

pub fn update_downloading(s: &mut App) {
    connected(s);
    with_update(s, downloading());
}

pub fn update_ready(s: &mut App) {
    connected(s);
    with_update(s, Phase::Ready);
}

pub fn update_installing(s: &mut App) {
    connected(s);
    with_update(s, Phase::Installing);
}

pub fn update_download_failed(s: &mut App) {
    home(s);
    with_update(
        s,
        Phase::Failed {
            retry: Retry::Download,
            detail: "The connection to the update server was lost.".into(),
        },
    );
}

/// In place, where nothing could open it.
pub fn update_installed(s: &mut App) {
    connected(s);
    with_update(s, Phase::Installed);
}

pub fn update_install_failed(s: &mut App) {
    home(s);
    with_update(
        s,
        Phase::Failed {
            retry: Retry::Install,
            detail: crate::updater::unwritable(
                std::path::Path::new(
                    "C:\\Users\\anna.schmidt\\AppData\\Local\\Programs\\Flexspeak",
                ),
                &std::io::ErrorKind::PermissionDenied.into(),
            ),
        },
    );
}

/// Settings with a downloaded build waiting, which needs no notice there. What's New leads with the
/// waiting build's notes.
pub fn update_settings(s: &mut App) {
    settings_at(s, SettingsPage::General);
    unfold(s, Fold::WhatsNew);
    with_update(s, Phase::Ready);
}

/// The same page with every earlier release listed.
pub fn update_settings_changelog(s: &mut App) {
    update_settings(s);
    s.ui.changelog_open = true;
}

pub fn update_settings_downloading(s: &mut App) {
    settings_at(s, SettingsPage::General);
    with_update(s, downloading());
    s.updater.auto_download = false;
}

/// Just launched, before the first check.
pub fn update_settings_first_check(s: &mut App) {
    settings_at(s, SettingsPage::General);
    s.updater = updater::Updater::new(Some(RUNNING), Ok(updater::Package::MacApp), true);
}

/// A failed check stays on the Settings page; nothing pops up.
pub fn update_check_failed(s: &mut App) {
    settings_at(s, SettingsPage::General);
    s.updater = updater::Updater::new(Some(RUNNING), Ok(updater::Package::MacApp), false);
    s.updater.check_error =
        Some("The update server can't be reached. Check your internet connection.".into());
}
