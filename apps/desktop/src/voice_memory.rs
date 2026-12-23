//! How loud the people you hear are, kept from one run to the next, so Even Out Voices starts
//! each of them at the right volume instead of learning it again in their first words.
//!
//! The hub knows the levels ([`AudioHub::known_levels`]); this writes them to
//! `voice-levels.json` beside `settings.json`, every few minutes and on quitting. They are not a
//! setting: the file holds a list of pairs, the start of an identity as a number and a level in
//! LKFS, the latest heard last. It stays on this computer, and without it the levels are only
//! learned again.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::hub::AudioHub;

/// How often the file is written while levels change.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// Speech is within these, in LKFS; anything else in the file is not from here.
const LEVELS: std::ops::RangeInclusive<f32> = -70.0..=0.0;

#[derive(Default)]
pub struct VoiceMemory {
    /// Known once the settings are.
    path: Option<PathBuf>,
    written: Vec<(u64, f32)>,
    /// When it was last written or found unchanged.
    looked: Option<Instant>,
}

impl VoiceMemory {
    /// Reads the levels of earlier runs, once, and hands them to the hub.
    pub fn open(&mut self, settings: &Path, hub: &AudioHub) {
        if self.path.is_some() {
            return;
        }
        let path = settings.with_file_name("voice-levels.json");
        self.written = read(&path);
        self.path = Some(path);
        hub.know_levels(self.written.iter().copied());
    }

    /// Writes them now and then, so a crash loses little.
    pub fn tick(&mut self, hub: &AudioHub, now: Instant) {
        let looked = *self.looked.get_or_insert(now);
        if now.saturating_duration_since(looked) >= EVERY {
            self.looked = Some(now);
            self.save(hub);
        }
    }

    pub fn save(&mut self, hub: &AudioHub) {
        let levels = hub.known_levels();
        let Some(path) = self.path.as_deref().filter(|_| levels != self.written) else {
            return;
        };
        match write(path, &levels) {
            Ok(()) => self.written = levels,
            Err(error) => tracing::warn!(%error, "Voice levels not saved"),
        }
    }
}

/// None if there is no such file, or it isn't one of these.
fn read(path: &Path) -> Vec<(u64, f32)> {
    let Ok(json) = fs::read(path) else {
        return Vec::new();
    };
    let mut levels: Vec<(u64, f32)> = serde_json::from_slice(&json).unwrap_or_else(|error| {
        tracing::warn!(%error, "Voice levels not read; they are learned again");
        Vec::new()
    });
    levels.retain(|(_, level)| LEVELS.contains(level));
    levels
}

/// Written beside and renamed over, so half a file is never read.
fn write(path: &Path, levels: &[(u64, f32)]) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = fs::write(&temporary, serde_json::to_vec(levels)?)
        .and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_come_back_in_the_next_run_and_a_broken_file_does_no_harm() {
        let dir =
            std::env::temp_dir().join(format!("flexspeak-voice-memory-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        let file = dir.join("voice-levels.json");
        let _ = fs::remove_file(&file);

        // Nothing heard, nothing written.
        let (mut memory, hub) = (VoiceMemory::default(), AudioHub::default());
        memory.open(&settings, &hub);
        memory.save(&hub);
        assert!(!file.exists());

        let heard = [(u64::MAX, -31.5), (7, -18.25)];
        hub.know_levels(heard);
        let start = Instant::now();
        memory.tick(&hub, start);
        assert!(!file.exists(), "not on every tick");
        memory.tick(&hub, start + EVERY);
        assert!(file.exists());

        let (mut memory, hub) = (VoiceMemory::default(), AudioHub::default());
        memory.open(&settings, &hub);
        assert_eq!(hub.known_levels(), heard);
        // Opening it again, as reading the settings again does, brings back nothing old.
        hub.know_levels([(7, -20.0)]);
        memory.open(&settings, &hub);
        assert_eq!(hub.known_levels(), [heard[0], (7, -20.0)]);

        // Levels no voice has are left out, and a file that isn't one is no file.
        for (json, expected) in [
            ("[[1,5.0],[2,-30.0],[3,-1e9]]", &[(2, -30.0)][..]),
            ("{\"half\":", &[]),
        ] {
            fs::write(&file, json).unwrap();
            let (mut memory, hub) = (VoiceMemory::default(), AudioHub::default());
            memory.open(&settings, &hub);
            assert_eq!(hub.known_levels(), expected);
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
