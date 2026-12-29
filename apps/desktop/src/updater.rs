//! In-app updates from GitHub Releases.
//!
//! [`Updater`] is the state machine: it takes [`Event`]s and answers with an [`Effect`] the app
//! runs on a worker thread ([`check`], [`download()`], [`install()`]). It does no I/O itself, so
//! every transition is testable without a network.
//!
//! The release workflow tags builds `v{Cargo version}-build.{run number}`. Every package goes into
//! a draft, which is published and marked "latest" in one step, before the Homebrew tap is updated.
//! That mark is the newest *complete* release and never moves backwards, so the app reads
//! `releases/latest` rather than guessing from the list. A release is an update when its
//! `(version, build)` is greater than the running one's and it carries this platform's package:
//! a platform can be left out of releases (`.github/platforms.json`), and its installs then stay
//! where they are instead of reporting an error.
//!
//! The app hears of a release from the update mirror, over a connection it keeps open
//! ([`announced`]), and then checks GitHub as it does at launch and every few hours. What the
//! mirror says only brings that check forward.

mod checking;
mod download;
mod folder;
mod install;
mod releases;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::file_words::why;

pub use checking::{announced, check, live_url};
pub use download::download;
pub(crate) use download::run;
pub use folder::forget_installed_later;
pub use install::{clean_up, install};
pub(crate) use install::{relaunch_unix, relaunch_windows, still_there, verify_app};
pub(crate) use releases::unwritable;
pub use releases::{Asset, Build, Notes, Package, Release};

pub const REPOSITORY: &str = "zirkumflex-group/flexspeak";

/// Checks after the first, while the app stays open. The mirror says when a release is out, so
/// these only matter while it can't be reached.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// The checks after one that didn't find the release the mirror named: GitHub may take a moment
/// to show it everywhere, now and then more than three. After the last, it waits for the regular
/// check.
const LOOK_AGAIN: [Duration; 6] = [
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
];

/// The mirror sends something at least every 30 seconds (`BEAT` in infra/mirror/src/live.rs).
/// After this long without a word, as after sleep or a change of network, the app connects again.
const LIVE_SILENCE: Duration = Duration::from_secs(75);

/// Between attempts to reach the mirror: the first pause, doubled up to the second.
const LIVE_PAUSE: (Duration, Duration) = (Duration::from_secs(5), Duration::from_secs(5 * 60));

/// The first check waits for the window and any session to settle.
pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(5);

/// Progress reaches the window at most this often.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

// Asset names written by scripts/release.py (scripts/test_release.py keeps them in step).
pub const CHECKSUMS: &str = "SHA256SUMS.txt";

/// Release files are fetched from here first (see `checking::mirror_base`), then from GitHub.
const MIRROR: &str = "https://updates.zirkumflex.io/flexspeak";

pub const WINDOWS_EXE: &str = "Flexspeak-windows-x64.exe";

/// What Windows installs update from: the executable deflates to well under half its size.
pub const WINDOWS_ZIP: &str = "Flexspeak-windows-x64.zip";

/// The executable's name inside [`WINDOWS_ZIP`].
const WINDOWS_ZIP_EXE: &str = "Flexspeak.exe";

pub const MACOS_DMG: &str = "Flexspeak-macos-arm64.dmg";

pub const LINUX_PACKAGE: &str = "Flexspeak-linux-x64.pkg.tar.zst";

pub const LINUX_TARBALL: &str = "Flexspeak-linux-x64.tar.gz";

const BUNDLE_ID: &str = "io.venator.flexspeak";

const PACMAN_EXECUTABLE: &str = "/usr/bin/flexspeak";

const MAX_NOTES: usize = 40;

const MAX_NOTE_CHARS: usize = 200;

/// Downloaded bytes so far and a smoothed speed.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Progress {
    pub received: u64,
    pub total: Option<u64>,
    pub bytes_per_second: Option<f64>,
}

impl Progress {
    pub fn fraction(&self) -> Option<f32> {
        self.total
            .filter(|total| *total > 0)
            .map(|total| (self.received as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    Download,
    Install,
}

/// What kept Restart, or Install, from bringing up the new copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stopped {
    /// The file to install isn't there any more.
    Gone,
    /// It is in place, but nothing opens it.
    NotReopened,
    /// Nothing was installed, and why.
    Failed(String),
}

impl From<String> for Stopped {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// No newer build is known.
    Idle,
    /// A newer build exists and hasn't been downloaded.
    Available,
    Downloading(Progress),
    /// Downloaded and verified; Restart installs it.
    Ready,
    Installing,
    /// In place, but nothing could open it: it runs once Flexspeak is started again.
    Installed,
    Failed {
        retry: Retry,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub release: Release,
    /// A verified download of this release left by an earlier run.
    pub staged: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum Event {
    Check,
    Checked(Result<Option<Found>, String>),
    /// Start waiting for the mirror to name a newer release.
    Listen,
    /// The mirror named this one.
    Announced(Build),
    Download,
    Progress {
        generation: u64,
        progress: Progress,
    },
    Downloaded {
        generation: u64,
        result: Result<PathBuf, String>,
    },
    /// Stop the download under way.
    Cancel,
    Restart,
    Installed(Result<(), Stopped>),
    /// Makes way for a build that is in place, which is opened by hand.
    Quit,
    Dismiss,
    AutoDownload(bool),
}

/// Work an event asks the app to start.
#[derive(Debug)]
pub enum Effect {
    None,
    Check {
        running: Build,
        package: Package,
    },
    /// Wait for the mirror to name a release newer than this.
    Listen {
        after: Build,
    },
    Download {
        generation: u64,
        release: Release,
        package: Package,
        cancel: Arc<AtomicBool>,
    },
    Install {
        staged: PathBuf,
        package: Package,
    },
    /// The new build is in place and will open once this process has exited.
    Exit,
}

pub struct Updater {
    /// `None` for development builds, which never update.
    pub running: Option<Build>,
    pub package: Result<Package, String>,
    pub auto_download: bool,
    pub phase: Phase,
    /// The newer release the phase refers to.
    pub release: Option<Release>,
    pub staged: Option<PathBuf>,
    pub checking: bool,
    /// The last check found nothing newer.
    pub up_to_date: bool,
    /// Why the last check failed. Shown only on the Settings page.
    pub check_error: Option<String>,
    /// The notice was closed; it returns for a newer release, a download you ask for, a failed
    /// install, or the next launch.
    pub dismissed: bool,
    /// The download started by itself, so there is no notice until there is something to do.
    by_itself: bool,
    /// The release whose download was stopped: it doesn't start by itself again in this run.
    declined: Option<String>,
    pub next_check: Option<Instant>,
    pub next_listen: Option<Instant>,
    /// The release the mirror named last, and how many checks since didn't find it.
    announced: Option<Build>,
    missed: usize,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
}

impl Updater {
    pub fn new(running: Option<Build>, package: Result<Package, String>, auto: bool) -> Self {
        Self {
            running,
            package,
            auto_download: auto,
            phase: Phase::Idle,
            release: None,
            staged: None,
            checking: false,
            up_to_date: false,
            check_error: None,
            dismissed: false,
            by_itself: false,
            declined: None,
            next_check: None,
            next_listen: None,
            announced: None,
            missed: 0,
            generation: 0,
            cancel: None,
        }
    }

    /// Why this copy can't update itself, if it can't.
    pub fn unsupported(&self) -> Option<&str> {
        match (&self.running, &self.package) {
            (None, _) => Some("This is a development build. Release builds update themselves."),
            (Some(_), Err(reason)) => Some(reason),
            (Some(_), Ok(_)) => None,
        }
    }

    /// Whether the top-right notice shows.
    pub fn notice_visible(&self) -> bool {
        let quiet = self.by_itself && matches!(self.phase, Phase::Downloading(_));
        self.release.is_some() && !self.dismissed && self.phase != Phase::Idle && !quiet
    }

    /// Whether what this download reports is still of interest: it wasn't stopped, nor given up
    /// for a newer release.
    pub fn waits_for(&self, generation: u64) -> bool {
        generation == self.generation && matches!(self.phase, Phase::Downloading(_))
    }

    pub fn handle(&mut self, event: Event, now: Instant) -> Effect {
        match event {
            Event::Check => {
                let (Some(running), Ok(package)) = (self.running, self.package.clone()) else {
                    self.next_check = None;
                    return Effect::None;
                };
                self.next_check = Some(now + CHECK_INTERVAL);
                if self.checking || matches!(self.phase, Phase::Installing | Phase::Installed) {
                    return Effect::None;
                }
                self.checking = true;
                Effect::Check { running, package }
            }
            Event::Listen => {
                self.next_listen = None;
                let (Some(running), Ok(_)) = (self.running, &self.package) else {
                    return Effect::None;
                };
                Effect::Listen {
                    after: self.announced.map_or(running, |build| build.max(running)),
                }
            }
            Event::Announced(build) => {
                self.announced = Some(build);
                self.missed = 0;
                self.next_listen = Some(now);
                self.handle(Event::Check, now)
            }
            Event::Checked(result) => {
                self.checking = false;
                self.look_again(&result, now);
                match result {
                    Err(detail) => {
                        self.check_error = Some(detail);
                        Effect::None
                    }
                    Ok(None) => {
                        self.check_error = None;
                        self.up_to_date = true;
                        if matches!(
                            self.phase,
                            Phase::Idle
                                | Phase::Available
                                | Phase::Failed {
                                    retry: Retry::Download,
                                    ..
                                }
                        ) {
                            self.release = None;
                            self.phase = Phase::Idle;
                        }
                        Effect::None
                    }
                    Ok(Some(found)) => {
                        self.check_error = None;
                        self.up_to_date = false;
                        self.found(found)
                    }
                }
            }
            Event::Download => match self.phase {
                Phase::Available
                | Phase::Failed {
                    retry: Retry::Download,
                    ..
                } => {
                    self.dismissed = false;
                    self.start_download(false)
                }
                _ => Effect::None,
            },
            Event::Cancel => {
                if matches!(self.phase, Phase::Downloading(_)) {
                    if let Some(cancel) = self.cancel.take() {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    // Whatever it still reports is about a download nobody waits for.
                    self.generation += 1;
                    self.declined = self.release.as_ref().map(|release| release.tag.clone());
                    self.phase = Phase::Available;
                    self.dismissed = true;
                }
                Effect::None
            }
            Event::Progress {
                generation,
                progress,
            } => {
                if self.waits_for(generation) {
                    self.phase = Phase::Downloading(progress);
                }
                Effect::None
            }
            Event::Downloaded { generation, result } => {
                if !self.waits_for(generation) {
                    return Effect::None;
                }
                self.cancel = None;
                match result {
                    Ok(staged) => {
                        self.staged = Some(staged);
                        self.phase = Phase::Ready;
                    }
                    Err(detail) => {
                        self.phase = Phase::Failed {
                            retry: Retry::Download,
                            detail,
                        }
                    }
                }
                Effect::None
            }
            Event::Restart => {
                match (
                    self.can_restart(),
                    self.staged.clone(),
                    self.package.clone(),
                ) {
                    (true, Some(staged), Ok(package)) => {
                        self.phase = Phase::Installing;
                        Effect::Install { staged, package }
                    }
                    _ => Effect::None,
                }
            }
            Event::Installed(result) => {
                if self.phase != Phase::Installing {
                    return Effect::None;
                }
                if result.is_err() {
                    // The user asked for this; show what went wrong even after a dismissal.
                    self.dismissed = false;
                }
                match result {
                    Ok(()) => return Effect::Exit,
                    // Fetched once more, it is ready again.
                    Err(Stopped::Gone) => return self.start_download(false),
                    Err(Stopped::NotReopened) => self.phase = Phase::Installed,
                    Err(Stopped::Failed(detail)) => {
                        self.phase = Phase::Failed {
                            retry: Retry::Install,
                            detail,
                        }
                    }
                }
                Effect::None
            }
            Event::Quit => match self.phase {
                Phase::Installed => Effect::Exit,
                _ => Effect::None,
            },
            Event::Dismiss => {
                self.dismissed = true;
                Effect::None
            }
            Event::AutoDownload(on) => {
                self.auto_download = on;
                if on && self.phase == Phase::Available {
                    self.start_download(true)
                } else {
                    Effect::None
                }
            }
        }
    }

    /// Checks again soon when `result` lacks the release the mirror named.
    fn look_again(&mut self, result: &Result<Option<Found>, String>, now: Instant) {
        let found = match result {
            Ok(Some(found)) => Some(found.release.build),
            _ => None,
        };
        if self.announced.is_some_and(|named| found < Some(named))
            && let Some(delay) = LOOK_AGAIN.get(self.missed)
        {
            self.missed += 1;
            self.next_check = Some(now + *delay);
        }
    }

    /// Whether a restart would put an update in place now.
    pub fn can_restart(&self) -> bool {
        matches!(
            self.phase,
            Phase::Ready
                | Phase::Failed {
                    retry: Retry::Install,
                    ..
                }
        )
    }

    fn found(&mut self, found: Found) -> Effect {
        // The one in place looks for newer ones itself, once it runs.
        if self.phase == Phase::Installed {
            return Effect::None;
        }
        let same = self
            .release
            .as_ref()
            .is_some_and(|release| release.tag == found.release.tag);
        if same
            && matches!(
                self.phase,
                Phase::Downloading(_)
                    | Phase::Ready
                    | Phase::Installing
                    | Phase::Failed {
                        retry: Retry::Install,
                        ..
                    }
            )
        {
            return Effect::None;
        }
        if !same {
            // A newer build supersedes whatever was under way for the previous one.
            self.dismissed = false;
            self.staged = None;
            if let Some(cancel) = self.cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        let declined = self.declined.as_ref() == Some(&found.release.tag);
        self.release = Some(found.release);
        if let Some(staged) = found.staged {
            self.staged = Some(staged);
            self.phase = Phase::Ready;
            Effect::None
        } else if self.auto_download
            && !declined
            && !matches!(self.phase, Phase::Failed { .. } if same)
        {
            self.start_download(true)
        } else if !same || self.phase == Phase::Idle {
            self.phase = Phase::Available;
            Effect::None
        } else {
            Effect::None
        }
    }

    fn start_download(&mut self, by_itself: bool) -> Effect {
        let (Some(release), Ok(package)) = (self.release.clone(), self.package.clone()) else {
            return Effect::None;
        };
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.generation += 1;
        self.by_itself = by_itself;
        self.declined = None;
        self.staged = None;
        self.phase = Phase::Downloading(Progress {
            received: 0,
            total: Some(release.asset.size).filter(|size| *size > 0),
            bytes_per_second: None,
        });
        Effect::Download {
            generation: self.generation,
            release,
            package,
            cancel,
        }
    }
}

/// Runs `future` on this worker thread.
pub fn block_on<T>(future: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("Flexspeak can't work in the background: {}.", why(&error)))?
        .block_on(future)
}

#[cfg(test)]
mod tests;
