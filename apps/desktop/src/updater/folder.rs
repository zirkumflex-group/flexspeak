//! The folder the downloads are in, and what of it is forgotten when.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::download::sha256_file;
use super::releases::{Build, Package, Release};
use super::{LINUX_PACKAGE, WINDOWS_EXE};
use crate::file_words::why;

/// Where downloads wait to be installed.
pub(super) fn updates_dir() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("FLEXSPEAK_UPDATES_DIR") {
        return Ok(PathBuf::from(path));
    }
    directories::ProjectDirs::from("io", "Venator", "TeamSpeakNative")
        .map(|dirs| dirs.cache_dir().join("updates"))
        .ok_or_else(|| "There is no folder to keep updates in.".into())
}

/// Removes downloads of other releases; they'd never be installed.
pub(super) fn forget_other_downloads(cache: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name() != keep {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// How long a new build runs before its download goes. One that crashes at launch, or was never
/// put in place, leaves it there, and nothing has to be fetched twice.
const SETTLED: Duration = Duration::from_secs(60);

/// Removes the download this build was installed from, and older ones, once the app has run for
/// a while. It is well over a hundred megabytes, and nothing reads it again.
pub fn forget_installed_later() {
    let Some(running) = Build::running() else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("update-cache".into())
        .spawn(move || {
            std::thread::sleep(SETTLED);
            if let Ok(cache) = updates_dir() {
                forget_installed(&cache, running);
            }
        });
}

/// Removes the downloads of `running` and builds before it. A newer one waits to be installed.
/// What can't be removed, because something has it open, is tried again at the next launch.
pub(super) fn forget_installed(cache: &Path, running: Build) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        let build = entry.file_name().to_str().and_then(Build::parse_tag);
        if build.is_none_or(|build| build > running) {
            continue;
        }
        let folder = entry.path();
        // Without its marker what is left of a folder counts as no download.
        let _ = fs::remove_file(folder.join(VERIFIED));
        match fs::remove_dir_all(&folder) {
            Ok(()) => tracing::info!(target: "flexspeak::update", ?build, "removed its download"),
            Err(error) => {
                tracing::debug!(target: "flexspeak::update", ?build, %error, "its download stays for now")
            }
        }
    }
}

/// The marker a finished download leaves: the checksum it was verified against.
pub(super) const VERIFIED: &str = "verified";

/// A verified, prepared download of `release` in `dir`, if one is complete and unchanged.
pub(super) fn staged(dir: &Path, release: &Release, package: Package) -> Option<PathBuf> {
    let marker = fs::read_to_string(dir.join(VERIFIED)).ok()?;
    let mut lines = marker.lines();
    let expected = lines.next()?;
    if release
        .asset
        .digest
        .as_ref()
        .is_some_and(|digest| digest != expected)
    {
        return None;
    }
    let payload = payload_path(dir, package);
    if !payload.exists() || sha256_file(&dir.join(&release.asset.name)).ok()? != expected {
        return None;
    }
    // An executable unpacked from the archive is checked as well.
    match lines.next() {
        Some(unpacked) if sha256_file(&payload).ok()? != unpacked => None,
        _ => Some(payload),
    }
}

/// What [`VERIFIED`] holds: the archive's digest, then an unpacked executable's.
pub(super) fn verified_marker(
    expected: &str,
    payload: &Path,
    package: Package,
) -> Result<String, String> {
    match package {
        Package::WindowsExe | Package::LinuxTarball => {
            let unpacked = sha256_file(payload)
                .map_err(|error| format!("The unpacked update can't be read: {}.", why(&error)))?;
            Ok(format!("{expected}\n{unpacked}"))
        }
        Package::MacApp | Package::LinuxPacman => Ok(expected.to_owned()),
    }
}

pub(super) fn payload_path(dir: &Path, package: Package) -> PathBuf {
    match package {
        Package::WindowsExe => dir.join(WINDOWS_EXE),
        Package::MacApp => dir.join("Flexspeak.app"),
        Package::LinuxPacman => dir.join(LINUX_PACKAGE),
        Package::LinuxTarball => dir.join("extracted").join("flexspeak"),
    }
}
