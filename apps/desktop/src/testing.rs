//! What tests in several files share.

use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A new, empty folder for one test. It needn't be deleted: a run of the tests first deletes what
/// earlier ones left, once that is an hour old.
pub fn folder(name: &str) -> PathBuf {
    static RUN: LazyLock<PathBuf> = LazyLock::new(|| {
        let runs = std::env::temp_dir().join("flexspeak-tests");
        for run in std::fs::read_dir(&runs).into_iter().flatten().flatten() {
            let written = run.metadata().and_then(|about| about.modified()).ok();
            let age = written.and_then(|at| at.elapsed().ok());
            if age.is_some_and(|age| age > Duration::from_secs(3600)) {
                let _ = std::fs::remove_dir_all(run.path());
            }
        }
        runs.join(std::process::id().to_string())
    });
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let folder = RUN.join(format!("{number}-{name}"));
    // The number of a process comes round again.
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}
