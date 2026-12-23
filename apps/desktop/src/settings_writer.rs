//! Writes `settings.json` on a thread of its own.
//!
//! A save ends with the disk confirming it has the file, which takes from milliseconds to, on a
//! busy hard disk, a second and more. The window used to stand still for that on every switch
//! turned and slider let go. Now it hands the settings over and carries on: one thread writes
//! them, always the newest version, so older ones still waiting are left out and a file is never
//! overtaken by an earlier one. Everything that ends the app waits for it (`finish`).

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use anyhow::Result;
use tokio::sync::mpsc;

use crate::settings::{self, Settings};

/// How long the app waits at its end for the last settings. Far longer than any healthy disk
/// takes, and short enough that a hanging one doesn't keep the app alive.
pub const FINISH_LIMIT: Duration = Duration::from_secs(5);

/// What the window hears about writing: the words for a failure, or that a write worked again
/// after one that didn't. A write that simply works says nothing.
pub type Report = Result<(), String>;

struct Job {
    path: PathBuf,
    settings: Settings,
    /// What to say in front of the error if it can't be written.
    failed: String,
}

#[derive(Default)]
struct State {
    /// The newest settings not yet being written.
    waiting: Option<Job>,
    /// Something is being written, here or by `save_now`.
    busy: bool,
    /// The newest settings, if writing them failed. Tried once more as the app ends.
    unwritten: Option<Job>,
    /// The last write failed and the window was told.
    trouble: bool,
    report: Option<mpsc::UnboundedSender<Report>>,
}

type Write = dyn Fn(&Path, &Settings) -> Result<()> + Send + Sync;

pub struct Writer {
    state: Mutex<State>,
    changed: Condvar,
    write: Box<Write>,
}

/// The one writer behind the client's settings file.
pub fn shared() -> Arc<Writer> {
    SHARED
        .get_or_init(|| Arc::new(Writer::new(settings::save)))
        .clone()
}
static SHARED: OnceLock<Arc<Writer>> = OnceLock::new();

/// Waits until the settings are on disk, as the app ends. Costs nothing if none were saved.
pub fn finish() {
    if let Some(writer) = SHARED.get() {
        writer.finish(FINISH_LIMIT);
    }
}

impl Writer {
    pub fn new(write: impl Fn(&Path, &Settings) -> Result<()> + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::default(),
            changed: Condvar::new(),
            write: Box::new(write),
        }
    }

    /// Where the window hears about failures and recoveries from here on.
    pub fn reports(&self) -> mpsc::UnboundedReceiver<Report> {
        let (report, reports) = mpsc::unbounded_channel();
        self.lock().report = Some(report);
        reports
    }

    /// Takes over writing these settings, in place of older ones still waiting. Only settings
    /// that don't add up are refused here; a failure to write them is reported later, with
    /// `failed` in front of it.
    pub fn save(self: &Arc<Self>, path: &Path, settings: &Settings, failed: &str) -> Result<()> {
        settings.validate()?;
        let mut state = self.lock();
        state.waiting = Some(Job {
            path: path.into(),
            settings: settings.clone(),
            failed: failed.into(),
        });
        if state.busy {
            return Ok(());
        }
        state.busy = true;
        drop(state);
        // A thread per burst rather than one waiting forever: saves are rare.
        let writer = self.clone();
        let spawned = std::thread::Builder::new()
            .name("settings-writer".into())
            .spawn(move || writer.work());
        if spawned.is_err() {
            self.work();
        }
        Ok(())
    }

    /// Writes these settings before returning, for setup, which goes on only once they are
    /// kept. Whatever was still waiting is older and is dropped.
    pub fn save_now(&self, path: &Path, settings: &Settings) -> Result<()> {
        let mut state = self.lock();
        state.waiting = None;
        while state.busy {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.busy = true;
        state.unwritten = None;
        drop(state);
        let result = (self.write)(path, settings);
        self.lock().busy = false;
        self.changed.notify_all();
        result
    }

    /// Waits until nothing is being written, or `limit` has passed. What could not be written is
    /// forgotten: the file is about to be read again, and what it says counts.
    pub fn settle(&self, limit: Duration) {
        self.settled(limit).unwritten = None;
    }

    /// Waits until everything handed over is written, and tries what failed once more.
    pub fn finish(&self, limit: Duration) {
        let unwritten = self.settled(limit).unwritten.take();
        if let Some(job) = unwritten
            && let Err(error) = (self.write)(&job.path, &job.settings)
        {
            tracing::warn!(error = %format!("{error:#}"), "the last settings were not saved");
        }
    }

    fn settled(&self, limit: Duration) -> MutexGuard<'_, State> {
        let deadline = Instant::now() + limit;
        let mut state = self.lock();
        while state.busy {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                tracing::warn!("settings are still being written; going on without them");
                break;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        state
    }

    /// Writes until nothing is waiting.
    fn work(&self) {
        loop {
            let mut state = self.lock();
            let Some(job) = state.waiting.take() else {
                state.busy = false;
                drop(state);
                self.changed.notify_all();
                return;
            };
            drop(state);
            let result = (self.write)(&job.path, &job.settings);
            let mut state = self.lock();
            let report = match result {
                Ok(()) => {
                    state.unwritten = None;
                    std::mem::take(&mut state.trouble).then_some(Ok(()))
                }
                Err(error) => {
                    let words = format!("{}: {error:#}", job.failed);
                    state.unwritten = Some(job);
                    state.trouble = true;
                    Some(Err(words))
                }
            };
            if let (Some(report), Some(window)) = (report, &state.report) {
                let _ = window.send(report);
            }
        }
    }

    /// A panic elsewhere must not cost the settings, so a poisoned lock is still used.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::mpsc as std_mpsc;

    const LONG: Duration = Duration::from_secs(30);

    fn named(nickname: &str) -> Settings {
        Settings {
            nickname: nickname.into(),
            ..Settings::default()
        }
    }

    /// A disk that is told how each write goes, and says which one it has begun.
    pub struct Disk {
        pub begun: std_mpsc::Receiver<String>,
        pub answer: std_mpsc::Sender<bool>,
        pub written: Arc<Mutex<Vec<String>>>,
    }

    pub fn slow_disk() -> (Arc<Writer>, Disk) {
        let (begin, begun) = std_mpsc::channel();
        let (answer, answers) = std_mpsc::channel();
        let written = Arc::new(Mutex::new(Vec::new()));
        let (answers, log) = (Mutex::new(answers), written.clone());
        let writer = Writer::new(move |_, settings| {
            let _ = begin.send(settings.nickname.clone());
            let works = answers.lock().unwrap().recv_timeout(LONG).unwrap_or(false);
            anyhow::ensure!(works, "The disk is full");
            log.lock().unwrap().push(settings.nickname.clone());
            Ok(())
        });
        let disk = Disk {
            begun,
            answer,
            written,
        };
        (Arc::new(writer), disk)
    }

    #[test]
    fn saving_never_waits_for_the_disk_and_only_the_newest_waiting_version_is_written() {
        let (writer, disk) = slow_disk();
        let path = Path::new("settings.json");
        for name in ["one", "two", "three"] {
            writer.save(path, &named(name), "Not saved").unwrap();
            if name == "one" {
                assert_eq!(disk.begun.recv_timeout(LONG).unwrap(), "one");
            }
        }
        assert!(disk.written.lock().unwrap().is_empty());
        disk.answer.send(true).unwrap();
        disk.answer.send(true).unwrap();
        writer.finish(LONG);
        assert_eq!(*disk.written.lock().unwrap(), ["one", "three"]);
        // A later burst starts writing again.
        disk.answer.send(true).unwrap();
        writer.save(path, &named("four"), "Not saved").unwrap();
        writer.finish(LONG);
        assert_eq!(*disk.written.lock().unwrap(), ["one", "three", "four"]);
    }

    #[test]
    fn a_failed_write_is_reported_and_tried_again_as_the_app_ends() {
        let (writer, disk) = slow_disk();
        let mut reports = writer.reports();
        let path = Path::new("settings.json");
        disk.answer.send(false).unwrap();
        writer.save(path, &named("one"), "Not saved").unwrap();
        drop(writer.settled(LONG));
        assert_eq!(
            reports.try_recv().unwrap(),
            Err("Not saved: The disk is full".into())
        );
        disk.answer.send(true).unwrap();
        writer.finish(LONG);
        assert_eq!(*disk.written.lock().unwrap(), ["one"]);
        // The next one that works says so once; those after it say nothing.
        for name in ["two", "three"] {
            disk.answer.send(true).unwrap();
            writer.save(path, &named(name), "Not saved").unwrap();
            drop(writer.settled(LONG));
        }
        assert_eq!(reports.try_recv().unwrap(), Ok(()));
        assert!(reports.try_recv().is_err());
    }

    #[test]
    fn settings_read_again_from_the_file_are_not_overwritten_by_a_write_that_failed() {
        let (writer, disk) = slow_disk();
        disk.answer.send(false).unwrap();
        let path = Path::new("settings.json");
        writer.save(path, &named("one"), "Not saved").unwrap();
        writer.settle(LONG);
        writer.finish(LONG);
        assert!(disk.written.lock().unwrap().is_empty());
    }

    #[test]
    fn a_save_that_waits_comes_after_what_is_being_written_and_drops_what_is_older() {
        let (writer, disk) = slow_disk();
        let path = Path::new("settings.json");
        writer.save(path, &named("one"), "Not saved").unwrap();
        assert_eq!(disk.begun.recv_timeout(LONG).unwrap(), "one");
        writer.save(path, &named("two"), "Not saved").unwrap();
        disk.answer.send(true).unwrap();
        disk.answer.send(true).unwrap();
        disk.answer.send(true).unwrap();
        writer.save_now(path, &named("setup")).unwrap();
        let written = disk.written.lock().unwrap().clone();
        assert_eq!(written.first().map(String::as_str), Some("one"));
        assert_eq!(written.last().map(String::as_str), Some("setup"));
        assert!(writer.lock().waiting.is_none());
    }

    #[test]
    fn a_disk_that_hangs_holds_up_the_end_only_so_long() {
        let (writer, disk) = slow_disk();
        writer
            .save(Path::new("settings.json"), &named("one"), "Not saved")
            .unwrap();
        writer.finish(Duration::from_millis(1));
        assert!(disk.written.lock().unwrap().is_empty());
        drop(disk.answer);
    }

    #[test]
    fn settings_that_do_not_add_up_are_refused_at_once() {
        let writer = Arc::new(Writer::new(|_, _| panic!("never written")));
        let path = Path::new("settings.json");
        assert!(writer.save(path, &named(" "), "Not saved").is_err());
    }
}
