//! The Flexspeak voice session behind a small C interface for the SwiftUI app.
//!
//! The session itself is the desktop app's code, compiled here unchanged. Commands arrive as
//! JSON and events leave as JSON, so Swift never sees a Rust type.
#![allow(dead_code, unused_imports)]

#[path = "../../../desktop/src/alerts.rs"]
mod alerts;
#[path = "../../../desktop/src/audio.rs"]
mod audio;
#[path = "../../../desktop/src/audio_processing.rs"]
mod audio_processing;
#[path = "../../../desktop/src/backend_api.rs"]
mod backend_api;
#[path = "../../../desktop/src/batches.rs"]
mod batches;
#[path = "../../../desktop/src/chat.rs"]
mod chat;
#[path = "../../../desktop/src/client.rs"]
mod client;
#[path = "../../../desktop/src/clock.rs"]
mod clock;
#[path = "../../../desktop/src/command_flow.rs"]
mod command_flow;
#[path = "../../../desktop/src/connection_charts.rs"]
mod connection_charts;
/// The desktop app's log file, which this has none of.
mod diagnostics {
    pub fn debug() -> bool {
        false
    }

    pub fn debug_lines() -> bool {
        false
    }

    pub fn folder() -> Option<std::path::PathBuf> {
        None
    }
}
#[path = "../../../desktop/src/file_words.rs"]
mod file_words;
#[path = "../../../desktop/src/hub.rs"]
mod hub;
#[path = "../../../desktop/src/icon_downloads.rs"]
mod icon_downloads;
#[path = "../../../desktop/src/memory.rs"]
mod memory;
#[path = "../../../desktop/src/monster.rs"]
mod monster;
#[path = "../../../desktop/src/network.rs"]
mod network;
#[path = "../../../desktop/src/presence.rs"]
mod presence;
#[path = "../../../desktop/src/profiler.rs"]
mod profiler;
#[path = "../../../desktop/src/server_layout.rs"]
mod server_layout;
#[path = "../../../desktop/src/stamp.rs"]
mod stamp;
#[path = "../../../desktop/src/streaming/mod.rs"]
mod streaming;
#[cfg(test)]
#[path = "../../../desktop/src/testing.rs"]
mod testing;
#[path = "../../../desktop/src/trackers.rs"]
mod trackers;
#[path = "../../../desktop/src/transmission.rs"]
mod transmission;
#[path = "../../../desktop/src/usage.rs"]
mod usage;
#[path = "../../../desktop/src/voice_levels.rs"]
mod voice_levels;
#[path = "../../../desktop/src/whisper.rs"]
mod whisper;

mod bridge;
mod collection;
