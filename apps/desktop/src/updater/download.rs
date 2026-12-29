//! The download: in parts where the server allows it, checked against its published sum.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::checking::{client, cut_short, describe, mirror_client};
use super::folder::{VERIFIED, updates_dir, verified_marker};
use super::install::prepare;
use super::releases::{Package, Release, checksum_for};
use super::{PROGRESS_INTERVAL, Progress};
use crate::file_words::why;

/// A download's speed, smoothed so the reading doesn't flicker between samples.
pub struct SpeedMeter {
    last: Instant,
    last_received: u64,
    speed: Option<f64>,
}

impl SpeedMeter {
    pub fn new(now: Instant) -> Self {
        Self {
            last: now,
            last_received: 0,
            speed: None,
        }
    }

    /// The speed once at least a progress interval has passed since the last reading; `None`
    /// means it's too soon to report.
    pub fn sample(&mut self, now: Instant, received: u64) -> Option<f64> {
        let elapsed = now.saturating_duration_since(self.last);
        if elapsed < PROGRESS_INTERVAL {
            return None;
        }
        let instant = received.saturating_sub(self.last_received) as f64 / elapsed.as_secs_f64();
        let speed = match self.speed {
            Some(previous) => previous * 0.6 + instant * 0.4,
            None => instant,
        };
        self.last = now;
        self.last_received = received;
        self.speed = Some(speed);
        Some(speed)
    }
}

pub(super) fn sha256_file(path: &Path) -> std::io::Result<String> {
    use std::io::{ErrorKind, Read};

    // Streamed in chunks: the hash crates no longer implement `io::Write`, and a whole
    // installer shouldn't sit in memory just to be hashed.
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => hasher.update(&chunk[..read]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(hex(&hasher.finalize()))
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Downloads and verifies `release`, then unpacks what [`install()`](super::install()) needs. Returns that payload.
pub async fn download(
    release: &Release,
    package: Package,
    cancel: &AtomicBool,
    on_progress: impl Fn(Progress),
) -> Result<PathBuf, String> {
    let dir = updates_dir()?.join(&release.tag);
    download_into(&dir, release, package, Ranges::DEFAULT, cancel, on_progress).await
}

/// How a download is split into parallel range requests.
#[derive(Debug, Clone, Copy)]
pub(super) struct Ranges {
    pub(super) connections: usize,
    pub(super) part: u64,
}

impl Ranges {
    /// GitHub's release CDN serves each connection at a few hundred KiB/s at best, far below a
    /// typical line, so the parts come over several connections at once. Parts are small enough
    /// that the last one doesn't trail alone for long, and a failed one is cheap to fetch again.
    pub(super) const DEFAULT: Ranges = Ranges {
        connections: 8,
        part: 2 * 1024 * 1024,
    };
    const ATTEMPTS: u32 = 3;
}

enum Failure {
    /// The server sent the whole file instead of a range; fetch it in one piece instead.
    NoRanges,
    Error(String),
}

impl From<String> for Failure {
    fn from(error: String) -> Self {
        Self::Error(error)
    }
}

/// What a download ends with once it was stopped, or a newer release took its place.
pub(super) const STOPPED: &str = "The download was stopped.";

/// Downloads started in this run: each writes a file of its own, so one that was stopped and
/// only notices later can't take away what the next one is writing.
static DOWNLOADS: AtomicU64 = AtomicU64::new(0);

fn write_error(error: std::io::Error) -> String {
    format!("The download can't be saved: {}.", why(&error))
}

/// Fetches `total` bytes of `url` into `file` as parts over `ranges.connections` connections,
/// each from its own client so the parts don't share one connection. `on_progress` gets the
/// bytes received so far.
async fn fetch_ranges(
    url: &str,
    make_client: MakeClient,
    total: u64,
    ranges: Ranges,
    file: &fs::File,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(u64),
) -> Result<(), Failure> {
    use std::cell::Cell;
    let next = &Cell::new(0u64);
    let received = &Cell::new(0u64);
    let workers = (0..ranges.connections).map(|_| async move {
        let client = make_client()?;
        loop {
            let start = next.get();
            if start >= total {
                return Ok(());
            }
            let end = (start + ranges.part).min(total);
            next.set(end);
            let mut attempt = 1;
            loop {
                let mut got = 0;
                let result = fetch_part(&client, url, start, end, file, cancel, &mut |bytes| {
                    got += bytes;
                    received.set(received.get() + bytes);
                    on_progress(received.get());
                })
                .await;
                match result {
                    Ok(()) => break,
                    Err(Failure::Error(_))
                        if attempt < Ranges::ATTEMPTS && !cancel.load(Ordering::Relaxed) =>
                    {
                        // Start the part over; what it already wrote is written again.
                        received.set(received.get() - got);
                        attempt += 1;
                    }
                    Err(failure) => return Err(failure),
                }
            }
        }
    });
    futures::future::try_join_all(workers).await.map(|_| ())
}

/// Fetches bytes `start..end` of `url` into the same place in `file`.
async fn fetch_part(
    client: &reqwest::Client,
    url: &str,
    start: u64,
    end: u64,
    file: &fs::File,
    cancel: &AtomicBool,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<(), Failure> {
    let mut response = client
        .get(url)
        .header(reqwest::header::RANGE, format!("bytes={start}-{}", end - 1))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(describe)?;
    let range = format!("bytes {start}-{}/", end - 1);
    let matches = response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with(&range));
    if response.status() != reqwest::StatusCode::PARTIAL_CONTENT || !matches {
        return Err(Failure::NoRanges);
    }
    let mut offset = start;
    while let Some(chunk) = response.chunk().await.map_err(describe)? {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failure::Error(STOPPED.into()));
        }
        if offset + chunk.len() as u64 > end {
            return Err(Failure::Error(
                "The server sent more than was asked for.".into(),
            ));
        }
        write_at(file, &chunk, offset).map_err(write_error)?;
        offset += chunk.len() as u64;
        on_bytes(chunk.len() as u64);
    }
    if offset != end {
        return Err(Failure::Error(cut_short(offset - start, end - start)));
    }
    Ok(())
}

/// Fetches all of `url` into `file` over one connection.
async fn fetch_whole(
    client: &reqwest::Client,
    url: &str,
    total: Option<u64>,
    file: &fs::File,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(u64, Option<u64>),
) -> Result<(), String> {
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(describe)?;
    let total = response.content_length().filter(|size| *size > 0).or(total);
    let mut received = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(describe)? {
        if cancel.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        write_at(file, &chunk, received).map_err(write_error)?;
        received += chunk.len() as u64;
        on_progress(received, total);
    }
    if total.is_some_and(|total| total != received) {
        return Err(cut_short(received, total.unwrap_or_default()));
    }
    Ok(())
}

fn write_at(file: &fs::File, mut bytes: &[u8], mut offset: u64) -> std::io::Result<()> {
    while !bytes.is_empty() {
        #[cfg(unix)]
        let written = std::os::unix::fs::FileExt::write_at(file, bytes, offset)?;
        #[cfg(windows)]
        let written = std::os::windows::fs::FileExt::seek_write(file, bytes, offset)?;
        if written == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[written..];
        offset += written as u64;
    }
    Ok(())
}

type MakeClient = fn() -> Result<reqwest::Client, String>;

/// Fetches `release`'s asset from `url` into `partial` and checks it against `expected`.
#[allow(clippy::too_many_arguments)]
async fn fetch_verified(
    url: &str,
    make_client: MakeClient,
    partial: &Path,
    release: &Release,
    expected: &str,
    ranges: Ranges,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(Progress),
) -> Result<(), String> {
    let file = fs::File::create(partial).map_err(write_error)?;
    let meter = std::cell::RefCell::new(SpeedMeter::new(Instant::now()));
    let total = Some(release.asset.size).filter(|size| *size > 0);
    let report = |received: u64, total: Option<u64>| {
        if let Some(speed) = meter.borrow_mut().sample(Instant::now(), received) {
            on_progress(Progress {
                received,
                total,
                bytes_per_second: Some(speed),
            });
        }
    };
    let ranged = match total {
        Some(total) if total > ranges.part => {
            file.set_len(total).map_err(write_error)?;
            match fetch_ranges(
                url,
                make_client,
                total,
                ranges,
                &file,
                cancel,
                &|received| report(received, Some(total)),
            )
            .await
            {
                Ok(()) => true,
                Err(Failure::NoRanges) => false,
                Err(Failure::Error(error)) => return Err(error),
            }
        }
        _ => false,
    };
    if !ranged {
        file.set_len(0).map_err(write_error)?;
        fetch_whole(&make_client()?, url, total, &file, cancel, &report).await?;
    }
    file.sync_all().map_err(write_error)?;
    drop(file);
    let actual = sha256_file(partial)
        .map_err(|error| format!("The download can't be read: {}.", why(&error)))?;
    if actual != expected {
        let name = release.asset.name.as_str();
        tracing::warn!(target: "flexspeak::update", name, actual, expected, "wrong checksum");
        return Err("The download arrived damaged and was thrown away. Try again.".into());
    }
    Ok(())
}

pub(super) async fn download_into(
    dir: &Path,
    release: &Release,
    package: Package,
    ranges: Ranges,
    cancel: &AtomicBool,
    on_progress: impl Fn(Progress),
) -> Result<PathBuf, String> {
    let _ = fs::remove_file(dir.join(VERIFIED));
    fs::create_dir_all(dir).map_err(write_error)?;
    let sums = client()?
        .get(&release.checksums_url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(describe)?
        .text()
        .await
        .map_err(describe)?;
    let expected = checksum_for(&sums, &release.asset.name)?;
    if release
        .asset
        .digest
        .as_ref()
        .is_some_and(|digest| *digest != expected)
    {
        return Err(format!(
            "GitHub has two checksums for {}, so it wasn't downloaded.",
            release.asset.name
        ));
    }

    let nth = DOWNLOADS.fetch_add(1, Ordering::Relaxed);
    let partial = dir.join(format!("{}.{nth}.part", release.asset.name));
    // The mirror first, GitHub if it fails for any reason: unreachable, not synced yet, or
    // bytes that don't match GitHub's checksums.
    let mirror = release
        .asset
        .mirror
        .as_deref()
        .map(|url| (url, mirror_client as MakeClient));
    let github = (release.asset.url.as_str(), client as MakeClient);
    let mut result = Err(String::new());
    for (url, make_client) in mirror.into_iter().chain([github]) {
        result = fetch_verified(
            url,
            make_client,
            &partial,
            release,
            &expected,
            ranges,
            cancel,
            &on_progress,
        )
        .await;
        match &result {
            Ok(()) => break,
            Err(_) if cancel.load(Ordering::Relaxed) => break,
            Err(error) if url != github.0 => {
                tracing::warn!(target: "flexspeak::update", "Update mirror failed, downloading from GitHub instead: {error}");
            }
            Err(_) => {}
        }
    }
    if cancel.load(Ordering::Relaxed) {
        result = Err(STOPPED.into());
    }
    if let Err(error) = result {
        let _ = fs::remove_file(&partial);
        return Err(error);
    }
    let archive = dir.join(&release.asset.name);
    fs::rename(&partial, &archive).map_err(write_error)?;
    let payload = prepare(dir, &archive, package)?;
    fs::write(
        dir.join(VERIFIED),
        verified_marker(&expected, &payload, package)?,
    )
    .map_err(write_error)?;
    Ok(payload)
}

/// Runs one of the system's tools; `failed` is the sentence for when it doesn't work. What the
/// tool said about it goes to the log.
pub(crate) fn run(command: &mut Command, failed: &str) -> Result<(), String> {
    match command.stdin(Stdio::null()).output() {
        Ok(output) if output.status.success() => return Ok(()),
        Ok(output) => {
            let said = String::from_utf8_lossy(&output.stderr);
            let status = output.status;
            tracing::warn!(target: "flexspeak::update", %status, said = said.trim(), "{failed}");
        }
        Err(error) => tracing::warn!(target: "flexspeak::update", %error, "{failed}"),
    }
    Err(failed.to_owned())
}
