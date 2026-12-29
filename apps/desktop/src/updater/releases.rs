//! Published builds: which one is newer, what is new in it, and the file this computer needs.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::checking::client;
use super::{
    CHECKSUMS, LINUX_PACKAGE, LINUX_TARBALL, MACOS_DMG, MAX_NOTE_CHARS, MAX_NOTES,
    PACMAN_EXECUTABLE, WINDOWS_ZIP,
};
use crate::file_words::why;

/// A release build: the Cargo version and the workflow run that built it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Build {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub number: u64,
}

impl Build {
    /// `v1.2.3-build.45`, the only tag shape the release workflow creates.
    pub fn parse_tag(tag: &str) -> Option<Build> {
        let (version, number) = tag.strip_prefix('v')?.split_once("-build.")?;
        Self::parse(version, number)
    }

    fn parse(version: &str, number: &str) -> Option<Build> {
        let mut parts = version.split('.');
        let mut part = || -> Option<u64> {
            let text = parts.next()?;
            // Plain decimal only: no signs, no leading `+`, nothing u64::from_str would forgive.
            (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
                .then(|| text.parse().ok())
                .flatten()
        };
        let (major, minor, patch) = (part()?, part()?, part()?);
        if parts.next().is_some()
            || number.is_empty()
            || !number.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        Some(Build {
            major,
            minor,
            patch,
            number: number.parse().ok()?,
        })
    }

    /// The running executable's build. Only release builds carry a build number, so a local
    /// `cargo run` never offers to replace itself.
    pub fn running() -> Option<Build> {
        Self::parse(env!("CARGO_PKG_VERSION"), crate::stamp::build()?)
    }

    pub fn label(&self) -> String {
        format!(
            "{}.{}.{} · build {}",
            self.major, self.minor, self.patch, self.number
        )
    }
}

/// What this installation is, and so which asset replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
    /// The standalone executable, updated from the Windows ZIP that holds it.
    WindowsExe,
    /// `Flexspeak.app`, from the DMG.
    MacApp,
    /// `/usr/bin/flexspeak`, owned by the Arch/Omarchy package.
    LinuxPacman,
    /// The executable from the Linux tarball, wherever it was unpacked.
    LinuxTarball,
}

impl Package {
    pub fn asset(self) -> &'static str {
        match self {
            Self::WindowsExe => WINDOWS_ZIP,
            Self::MacApp => MACOS_DMG,
            Self::LinuxPacman => LINUX_PACKAGE,
            Self::LinuxTarball => LINUX_TARBALL,
        }
    }

    /// This process's package, or why it can't update itself.
    pub fn detect() -> Result<Package, String> {
        let exe = std::env::current_exe().map_err(|error| unfound(&error))?;
        Self::for_platform(std::env::consts::OS, std::env::consts::ARCH, &exe)
    }

    /// Chosen at run time rather than with `cfg`, so every installer compiles and is linted on
    /// every platform.
    pub fn for_platform(os: &str, arch: &str, exe: &Path) -> Result<Package, String> {
        match (os, arch) {
            ("windows", "x86_64") => Ok(Self::WindowsExe),
            ("macos", "aarch64") => app_bundle(exe).map(|_| Self::MacApp),
            ("linux", "x86_64") if exe == Path::new(PACMAN_EXECUTABLE) => Ok(Self::LinuxPacman),
            ("linux", "x86_64") => Ok(Self::LinuxTarball),
            _ => Err(format!(
                "No release packages are published for {os} on {arch}."
            )),
        }
    }
}

/// The program can't tell where its own file is.
pub(super) fn unfound(error: &std::io::Error) -> String {
    format!("Flexspeak can't find its own file: {}.", why(error))
}

/// Nothing can be put into `folder`, and why.
pub(crate) fn unwritable(folder: &Path, error: &std::io::Error) -> String {
    format!(
        "Flexspeak can't write to {}: {}.",
        folder.display(),
        why(error)
    )
}

/// The `.app` that holds `exe`, if it runs from one macOS hasn't translocated.
pub(super) fn app_bundle(exe: &Path) -> Result<PathBuf, String> {
    if exe
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return Err("macOS is running Flexspeak from a temporary copy. Move Flexspeak.app to Applications and open it from there to install updates.".into());
    }
    exe.ancestors()
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            "Flexspeak isn't running from Flexspeak.app, so it can't replace itself.".into()
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// GitHub's own SHA-256 of the upload, lowercase hex, when the API reports one.
    pub digest: Option<String>,
    /// The same file on the update mirror, tried before `url`. Only the bytes come from there:
    /// they're checked against GitHub's checksums, so a mirror can fail an update but never
    /// change one.
    pub mirror: Option<String>,
}

/// A newer release with a package for this installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub build: Build,
    pub asset: Asset,
    pub checksums_url: String,
    /// Boxed because `Release` travels inside event enums.
    pub notes: Box<Notes>,
}

/// What a release changed, from the `## New`, `## Fixed` and `## Changed` sections of its notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notes {
    pub new: Vec<String>,
    pub fixed: Vec<String>,
    pub changed: Vec<String>,
}

impl Notes {
    pub fn is_empty(&self) -> bool {
        self.new.is_empty() && self.fixed.is_empty() && self.changed.is_empty()
    }

    /// Adds a release's notes. Bodies without these sections add nothing.
    pub(crate) fn add(&mut self, body: &str) {
        let mut section = None;
        for line in body.lines().map(str::trim) {
            if let Some(heading) = line.strip_prefix('#') {
                let heading = heading.trim_start_matches('#').trim();
                section = match heading.to_ascii_lowercase().as_str() {
                    "new" => Some(&mut self.new),
                    "fixed" => Some(&mut self.fixed),
                    "changed" => Some(&mut self.changed),
                    _ => None,
                };
            } else if let (Some(list), Some(item)) = (
                section.as_deref_mut(),
                line.strip_prefix("- ").or(line.strip_prefix("* ")),
            ) {
                let item: String = item
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(MAX_NOTE_CHARS)
                    .collect();
                if list.len() < MAX_NOTES && !item.is_empty() && !list.contains(&item) {
                    list.push(item);
                }
            }
        }
    }
}

/// Combines the notes of every published build after `running`, up to `target`, newest first.
pub(super) fn notes_between(json: &str, running: Build, target: Build) -> Option<Notes> {
    let releases: Vec<GitHubRelease> = serde_json::from_str(json).ok()?;
    let mut notes = Notes::default();
    for release in &releases {
        if !release.draft
            && !release.prerelease
            && Build::parse_tag(&release.tag_name).is_some_and(|b| b > running && b <= target)
            && let Some(body) = &release.body
        {
            notes.add(body);
        }
    }
    Some(notes)
}

/// Notes covering every build being skipped. Only worth a request when more than the latest
/// is missing, and a failure just leaves the latest build's own notes.
pub(super) async fn missed_notes(url: &str, running: Build, target: Build) -> Option<Notes> {
    let response = client()
        .ok()?
        .get(format!("{}?per_page=30", url.strip_suffix("/latest")?))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    notes_between(&response.text().await.ok()?, running, target)
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
    #[serde(default)]
    state: Option<String>,
}

/// Reads a `releases/latest` response: `Ok(None)` when it's not newer than `running`, or has no
/// package for this platform at all.
pub fn select(json: &str, running: Build, asset_name: &str) -> Result<Option<Release>, String> {
    let release: GitHubRelease = serde_json::from_str(json).map_err(|error| {
        tracing::warn!(target: "flexspeak::update", %error, "GitHub's answer can't be read");
        "GitHub's answer can't be read. Try again later.".to_owned()
    })?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let Some(build) = Build::parse_tag(&release.tag_name) else {
        return Err(format!(
            "The latest release, {}, isn't a build of Flexspeak.",
            release.tag_name
        ));
    };
    if build <= running {
        return Ok(None);
    }
    let uploaded = |name: &str| {
        let mut matches = release.assets.iter().filter(|asset| {
            asset.name == name
                && asset
                    .state
                    .as_deref()
                    .is_none_or(|state| state == "uploaded")
        });
        match (matches.next(), matches.next()) {
            (Some(asset), None) if asset.browser_download_url.starts_with("https://") => Ok(asset),
            _ => {
                tracing::warn!(target: "flexspeak::update", tag = release.tag_name, name, "not there once");
                Err(format!(
                    "Release {} isn't complete. Try again later.",
                    release.tag_name
                ))
            }
        }
    };
    // Not built for this platform: nothing to install, and nothing wrong either.
    if !release.assets.iter().any(|asset| asset.name == asset_name) {
        return Ok(None);
    }
    let asset = uploaded(asset_name)?;
    let checksums = uploaded(CHECKSUMS)?;
    let digest = match &asset.digest {
        None => None,
        Some(digest) => Some(
            digest
                .strip_prefix("sha256:")
                .filter(|hex| is_sha256(hex))
                .map(str::to_ascii_lowercase)
                .ok_or_else(|| format!("GitHub's checksum for {asset_name} can't be read."))?,
        ),
    };
    let mut notes = Notes::default();
    notes.add(release.body.as_deref().unwrap_or_default());
    Ok(Some(Release {
        tag: release.tag_name.clone(),
        build,
        asset: Asset {
            name: asset.name.clone(),
            url: asset.browser_download_url.clone(),
            size: asset.size,
            digest,
            mirror: None,
        },
        checksums_url: checksums.browser_download_url.clone(),
        notes: Box::new(notes),
    }))
}

fn is_sha256(hex: &str) -> bool {
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The checksum `SHA256SUMS.txt` lists for `name` (`sha256sum` format).
pub fn checksum_for(sums: &str, name: &str) -> Result<String, String> {
    let mut found = sums.lines().filter_map(|line| {
        let (hex, file) = line.split_once(char::is_whitespace)?;
        let file = file.trim_start();
        let file = file.strip_prefix('*').unwrap_or(file);
        (file == name && is_sha256(hex)).then(|| hex.to_ascii_lowercase())
    });
    match (found.next(), found.next()) {
        (Some(hex), None) => Ok(hex),
        _ => Err(format!("The release has no checksum for {name}.")),
    }
}
