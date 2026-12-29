//! Asking for the latest build, of the mirror first and of GitHub, and hearing of a new one.

use std::path::Path;
use std::time::{Duration, Instant};

use super::folder::{forget_other_downloads, staged, updates_dir};
use super::releases::{Asset, Build, Package, Release, checksum_for, missed_notes, select};
use super::{CHECKSUMS, Found, LIVE_PAUSE, LIVE_SILENCE, MIRROR, REPOSITORY};

pub(super) fn client() -> Result<reqwest::Client, String> {
    client_with(Duration::from_secs(15), Duration::from_secs(30))
}

/// The mirror is a box at home: give up on it quickly when it's away, since GitHub is next.
pub(super) fn mirror_client() -> Result<reqwest::Client, String> {
    client_with(Duration::from_secs(5), Duration::from_secs(10))
}

/// A client that gives up on a connection after `connect`, and on the next bytes after `read`.
fn client_with(connect: Duration, read: Duration) -> Result<reqwest::Client, String> {
    finished(client_builder(connect, read))
}

fn finished(builder: reqwest::ClientBuilder) -> Result<reqwest::Client, String> {
    builder.build().map_err(|error| {
        tracing::warn!(target: "flexspeak::update", %error, "no HTTPS client");
        "A secure connection can't be set up.".to_owned()
    })
}

fn client_builder(connect: Duration, read: Duration) -> reqwest::ClientBuilder {
    // reqwest is built without a default provider so TLS uses ring, which needs no C toolchain
    // beyond the one Rust already has. Installing twice is harmless. rustls 0.23.48 marks
    // ring's provider deprecated, as ring has no post-quantum key exchange.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .user_agent(concat!("Flexspeak/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(connect)
        .read_timeout(read)
}

/// What went wrong with a request, in a sentence; the library's own words go to the log.
pub(super) fn describe(error: reqwest::Error) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    tracing::info!(target: "flexspeak::update", error = text, "a request failed");
    if let Some(status) = error.status() {
        format!(
            "The update server answered with an error ({}).",
            status.as_u16()
        )
    } else if error.is_timeout() {
        "The update server didn't answer. Try again later.".into()
    } else if error.is_connect() {
        "The update server can't be reached. Check your internet connection.".into()
    } else {
        LOST.into()
    }
}

const LOST: &str = "The connection to the update server was lost.";

/// The connection ended before everything had arrived.
pub(super) fn cut_short(received: u64, total: u64) -> String {
    tracing::info!(target: "flexspeak::update", received, total, "the download ended early");
    LOST.into()
}

/// Asks GitHub for the latest release and whether this copy already downloaded it.
pub async fn check(running: Build, package: Package) -> Result<Option<Found>, String> {
    check_either(
        &format!("https://api.github.com/repos/{REPOSITORY}/releases/latest"),
        &format!("https://github.com/{REPOSITORY}/releases"),
        running,
        package,
        &updates_dir()?,
    )
    .await
}

/// GitHub's API allows 60 anonymous requests an hour from one network, which everyone and
/// everything in the house shares.
pub(super) const LIMITED: &str =
    "GitHub is limiting update checks from this network. Flexspeak tries again later.";

/// Asks GitHub's API at `api`, and its website at `site` once the API allows no more requests.
pub(super) async fn check_either(
    api: &str,
    site: &str,
    running: Build,
    package: Package,
    cache: &Path,
) -> Result<Option<Found>, String> {
    match check_at(api, running, package, cache).await {
        Err(limited) if limited == LIMITED => {
            tracing::info!(target: "flexspeak::update", "GitHub's API is limited here, asking its website");
            let latest = latest_on(site, running, package.asset()).await;
            let latest = latest.map_err(|error| {
                tracing::info!(target: "flexspeak::update", error, "its website didn't help");
                limited
            })?;
            Ok(latest.map(|release| known(release, package, cache)))
        }
        answer => answer,
    }
}

/// The latest release as [`select`] has it, from the website's release pages at `site`: where
/// `latest` leads, and that release's checksums. They have no digest from the API to compare
/// with, and no notes; Settings shows those once the build runs.
pub(super) async fn latest_on(
    site: &str,
    running: Build,
    asset_name: &str,
) -> Result<Option<Release>, String> {
    let (connect, read) = (Duration::from_secs(15), Duration::from_secs(30));
    let latest =
        finished(client_builder(connect, read).redirect(reqwest::redirect::Policy::none()))?
            .head(format!("{site}/latest"))
            .send()
            .await
            .map_err(describe)?;
    let tag = latest
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|page| page.to_str().ok()?.rsplit_once("/releases/tag/"))
        .and_then(|(_, tag)| Some((tag.to_owned(), Build::parse_tag(tag)?)));
    let Some((tag, build)) = tag else {
        return Err(format!(
            "GitHub answered {} without naming the latest release.",
            latest.status()
        ));
    };
    if build <= running {
        return Ok(None);
    }
    let client = client()?;
    let checksums_url = format!("{site}/download/{tag}/{CHECKSUMS}");
    let sums = client
        .get(&checksums_url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(describe)?
        .text()
        .await
        .map_err(describe)?;
    // Not built for this platform, as in `select`.
    if !sums.lines().any(|line| line.ends_with(asset_name)) {
        return Ok(None);
    }
    checksum_for(&sums, asset_name)?;
    let url = format!("{site}/download/{tag}/{asset_name}");
    let file = client
        .head(&url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(describe)?;
    let size = file
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|size| size.to_str().ok()?.parse().ok());
    Ok(Some(Release {
        asset: Asset {
            name: asset_name.to_owned(),
            url,
            // Unknown is 0: the file then comes in one piece.
            size: size.unwrap_or(0),
            digest: None,
            mirror: mirrored(&tag, asset_name),
        },
        tag,
        build,
        checksums_url,
        notes: Box::default(),
    }))
}

/// Where the update mirror has a release's file.
fn mirrored(tag: &str, asset_name: &str) -> Option<String> {
    mirror_base().map(|base| format!("{base}/{tag}/{asset_name}"))
}

/// `release`, and its download if this copy has it already. Other downloads go.
fn known(release: Release, package: Package, cache: &Path) -> Found {
    forget_other_downloads(cache, &release.tag);
    let staged = staged(&cache.join(&release.tag), &release, package);
    Found { release, staged }
}

pub(super) async fn check_at(
    url: &str,
    running: Build,
    package: Package,
    cache: &Path,
) -> Result<Option<Found>, String> {
    let response = client()?
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(describe)?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(format!(
            "GitHub shows no public release for {REPOSITORY}. Releases of a private repository aren't visible to the app."
        ));
    }
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        return Err(LIMITED.into());
    }
    if !status.is_success() {
        return Err(format!("GitHub answered {status}."));
    }
    let body = response.text().await.map_err(describe)?;
    let Some(mut release) = select(&body, running, package.asset())? else {
        return Ok(None);
    };
    release.asset.mirror = mirrored(&release.tag, &release.asset.name);
    if let Some(notes) = missed_notes(url, running, release.build)
        .await
        .filter(|notes| !notes.is_empty())
    {
        *release.notes = notes;
    }
    Ok(Some(known(release, package, cache)))
}

/// Where the mirror names the release that is out, unless it's turned off.
pub fn live_url() -> Option<String> {
    mirror_base().map(|base| format!("{base}/live"))
}

/// Waits for the mirror to name a release newer than `after` at `url`, however long that takes:
/// a lost connection is made again, sooner at first and then every few minutes.
pub async fn announced(url: String, after: Build) -> Build {
    let mut pause = LIVE_PAUSE.0;
    // Logged when it changes, not for every attempt while offline.
    let mut reached = None;
    loop {
        let started = Instant::now();
        let result = listen(&url, after, LIVE_SILENCE, || {
            if reached.replace(true) != Some(true) {
                tracing::info!(target: "flexspeak::update", "the mirror says when a release is out");
            }
        })
        .await;
        match result {
            Ok(Some(build)) => return build,
            // The mirror ends every connection after a while.
            Ok(None) => {}
            Err(error) => {
                if reached.replace(false) != Some(false) {
                    tracing::info!(target: "flexspeak::update", error, "not connected to the mirror");
                }
            }
        }
        if started.elapsed() > LIVE_SILENCE {
            pause = LIVE_PAUSE.0;
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(LIVE_PAUSE.1);
    }
}

/// One connection to the mirror's server-sent events, until it names a release newer than
/// `after` or ends.
pub(super) async fn listen(
    url: &str,
    after: Build,
    silence: Duration,
    connected: impl FnOnce(),
) -> Result<Option<Build>, String> {
    let mut response = client_with(Duration::from_secs(15), silence)?
        .get(url)
        .header("Accept", "text/event-stream")
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(describe)?;
    connected();
    let mut unread = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(describe)? {
        unread.extend_from_slice(&chunk);
        while let Some(end) = unread.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = unread.drain(..=end).collect();
            let named = std::str::from_utf8(&line)
                .ok()
                .and_then(|line| line.strip_prefix("data:"))
                .and_then(|tag| Build::parse_tag(tag.trim()));
            if named.is_some_and(|build| build > after) {
                return Ok(named);
            }
        }
        if unread.len() > 4096 {
            return Err("The mirror sent something other than releases.".into());
        }
    }
    Ok(None)
}

/// The update mirror: releases copied to `<base>/<tag>/<asset>` by `infra/mirror/` in this
/// repository. `FLEXSPEAK_UPDATE_MIRROR` points elsewhere, or turns the mirror off when empty.
fn mirror_base() -> Option<String> {
    let base = match std::env::var("FLEXSPEAK_UPDATE_MIRROR") {
        Ok(base) => base,
        Err(_) => MIRROR.to_owned(),
    };
    let base = base.trim().trim_end_matches('/');
    base.starts_with("https://").then(|| base.to_owned())
}
