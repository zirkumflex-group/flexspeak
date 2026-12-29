//! The settings file: read with what it can't make sense of set aside, and written whole.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use super::Settings;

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
pub(super) fn read(path: &Path) -> std::io::Result<String> {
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
