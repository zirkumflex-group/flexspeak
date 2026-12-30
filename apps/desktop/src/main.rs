//! Flexspeak's desktop app: the command line, and the modules the app is made of.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alerts;
mod app;
mod armed;
mod audio;
mod audio_processing;
mod autostart;
mod backend_api;
mod batches;
mod changelog;
mod chat;
mod chat_files;
mod chat_preview;
mod chat_share;
mod chat_store;
mod client;
mod clock;
mod command_flow;
mod connection_charts;
mod contacts;
mod contacts_app;
mod devices_app;
mod diagnostics;
mod extras;
mod file_words;
mod folder_zip;
mod hub;
mod icon_downloads;
mod icons;
mod identities;
mod identity_app;
mod install;
mod keyboard;
mod large_chat;
mod lyl;
mod memory;
mod memory_log;
mod monster;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod native_audio;
mod network;
mod notify;
mod omarchy;
mod onboarding;
mod onboarding_app;
mod pacing;
mod permissions;
mod pokes;
mod presence;
mod profiler;
#[cfg(windows)]
mod push_to_talk;
mod recap;
mod recap_app;
mod reports;
mod resume;
mod reveal_sound;
mod role_icons;
mod secret;
mod server_icons;
mod server_layout;
mod server_log;
mod session_end;
mod settings;
mod settings_sync;
mod settings_writer;
mod shortcuts;
mod sounds;
mod stamp;
mod streaming;
mod system_appearance;
mod teamspeak_app;
#[cfg(test)]
mod testing;
mod themes;
mod trackers;
mod transmission;
mod tray;
mod ts3_import;
mod ts6_import;
mod ui;
mod updater;
mod usage;
mod voice_levels;
mod voice_memory;
mod whisper;
mod whisper_app;
mod window_icon;
mod window_place;

use app::{
    AWAY_LENGTH, App, BACK_SOON, CutOff, GroupEditDraft, GroupMark, KeyCapture, Message,
    ModerationDraft, NO_SYSTEM_AUDIO_DEVICE, Outage, Person, Pick, PokeDraft, Reshare,
    ServerEditor, ServerPasswordPrompt, ServerSession, SettingsPage, ShareEnd, Shareable, Tab,
    listed, trace_message,
};
use ui::Task;

const MIN_SIZE: (f32, f32) = (760.0, 560.0);

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    // The client and `--probe` keep a log file; previews and the other tools only print.
    let logged = match args.first().map(String::as_str) {
        None | Some("--probe") => true,
        Some(first) => first == autostart::MINIMIZED || notify::is_link(first),
    } && !args.iter().any(|arg| ui::is_tool_flag(arg));
    let terminal = !logged || args.first().is_some_and(|arg| arg == "--probe");
    diagnostics::init(logged, logged && settings::debug_logging_saved(), terminal);
    match args.first().map(String::as_str) {
        Some("--list-devices") => {
            let devices = audio::devices()?;
            println!("Microphones:");
            for device in &devices.inputs {
                println!(
                    "  {}{}",
                    device.name,
                    if Some(device) == devices.input.as_ref() {
                        " [default]"
                    } else {
                        ""
                    }
                );
            }
            println!("Playback devices:");
            for device in &devices.outputs {
                println!(
                    "  {}{}",
                    device.name,
                    if Some(device) == devices.output.as_ref() {
                        " [default]"
                    } else {
                        ""
                    }
                );
            }
            return Ok(());
        }
        Some("--probe") => {
            let probed = client::probe(
                args.get(1)
                    .map(String::as_str)
                    .unwrap_or("ts.zirkumflex.io"),
            );
            if let Err(error) = &probed {
                tracing::error!("Probe failed: {error:#}");
            }
            diagnostics::session_end();
            return probed;
        }
        Some("--help" | "-h") => {
            println!(
                "Flexspeak\n\nNo arguments       Open the client\n--list-devices     List audio inputs and outputs\n--probe ADDRESS    Connect muted, report server state, disconnect\n--identity-path    Print the local identity file path\n--settings-path    Print the portable settings JSON path\n--uninstall        Remove the installed Windows copy (settings stay)\n--version          Print the build and the newest change it lists"
            );
            return Ok(());
        }
        // A release is asked this before it goes out (`check_stamp` in scripts/release.py).
        Some("--version") => {
            match updater::Build::running() {
                Some(build) => println!("Flexspeak {}", build.label()),
                None => println!("Flexspeak {} · development", env!("CARGO_PKG_VERSION")),
            }
            if let Some(newest) = changelog::entries().first() {
                println!("Changes up to build {}", newest.build.number);
            }
            return Ok(());
        }
        Some("--identity-path") => {
            println!("{}", client::identity_path()?.display());
            return Ok(());
        }
        Some("--settings-path") => {
            println!("{}", settings::path()?.display());
            return Ok(());
        }
        Some("--uninstall") => return install::uninstall(),
        // Start with Windows, with Start Minimized: the window waits in the notification area.
        Some(autostart::MINIMIZED) => {}
        // A click on a notification. The window goes to what it was about (`ui::run`).
        Some(link) if notify::is_link(link) => {}
        // Rune's headless preview tooling (`--snap`, `--scene`, `--tree`, …) reads the rest.
        Some(other) if ui::is_tool_flag(other) => {}
        Some(other) => anyhow::bail!("Unknown argument '{other}'. Use --help."),
        None => {}
    }
    // Previews and other tools run beside the real client, so only the client itself is single.
    let tool = ui::tooling();
    if !tool {
        rune::url_schemes([notify::SCHEME]);
        // A second launch brings the running window forward, from the tray too, and ends.
        if !rune::single_instance("io.venator.flexspeak") {
            diagnostics::discard();
            return Ok(());
        }
        diagnostics::tidy_later();
        session_end::install();
        tray::allow();
        // Rune ends the process once the app has quit and never returns from `run`, so the
        // last settings and the log's last line are written from its last step.
        rune::fast_exit(last_step);
    }
    ui::run(ui::Launch {
        restore_place: !tool,
        minimized: !tool && args.iter().any(|arg| arg == autostart::MINIMIZED),
    });
    last_step();
    Ok(())
}

fn last_step() {
    settings_writer::finish();
    diagnostics::session_end();
}
