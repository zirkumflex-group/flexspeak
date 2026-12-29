//! What the computer has to share.

use super::*;

/// A screen shared again after an update has to be the same one: no two may share a name,
/// and one that isn't there has none.
#[cfg(target_os = "windows")]
#[test]
fn every_monitor_has_a_name_of_its_own() {
    let monitors: Vec<_> = (0..64).filter_map(monitor).collect();
    let mut own = monitors.clone();
    own.sort();
    own.dedup();
    assert_eq!(own.len(), monitors.len(), "{monitors:?}");
    assert_eq!(monitors, (0..64).filter_map(monitor).collect::<Vec<_>>());
    assert_eq!(monitor(4000), None);
    assert_eq!(monitor(u64::MAX), None);
}

/// The quick check runs every 15 seconds for as long as the app is open, so it must
/// leave nothing behind. Ignored: it reads this computer's real screens and windows.
#[cfg(target_os = "windows")]
#[test]
#[ignore = "Reads the real desktop; run by hand to measure the quick-share check"]
fn quick_checks_leave_no_handles_behind() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let handles = || {
        let mut count = 0_u32;
        // SAFETY: the pseudo-handle names this process; the count is a plain out value.
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
        i64::from(count)
    };
    // The first check loads what stays loaded for good.
    let found = quick_sources().expect("quick sources");
    let before = handles();
    let started = Instant::now();
    for _ in 0..40 {
        quick_sources().expect("quick sources");
    }
    let grown = handles() - before;
    eprintln!(
        "40 quick checks: {grown} handles more, {:?} each; found {found:?}",
        started.elapsed() / 40
    );
    assert!(grown <= 8, "40 quick checks left {grown} handles behind");
    // What one click shares has to be something the capturer can open.
    for quick in &found {
        let (window, id) = match quick.kind {
            SourceKind::Screen(Some(id)) => (false, id),
            SourceKind::Window(id) => (true, id),
            _ => continue,
        };
        let listed = capturer(window, false).expect("capturer").get_source_list();
        assert!(
            listed.iter().any(|source| source.id() == id),
            "the capturer doesn't list {quick:?}"
        );
    }
}

/// The game window is looked up without the capturer, so its filter has to keep to
/// windows the capturer lists. Checked with every window, since a game may not be open.
#[cfg(target_os = "windows")]
#[test]
#[ignore = "Reads the real desktop; run by hand"]
fn windows_found_without_the_capturer_are_ones_it_lists() {
    let ours: Vec<(u64, String)> =
        super::super::super::super::games::capturable_windows(|_| true).collect();
    let listed: Vec<(u64, String)> = capturer(true, false)
        .expect("capturer")
        .get_source_list()
        .iter()
        .map(|source| (source.id(), source.title()))
        .collect();
    let missing: Vec<_> = ours
        .iter()
        .filter(|(id, _)| !listed.iter().any(|(listed, _)| listed == id))
        .collect();
    let extra: Vec<_> = listed
        .iter()
        .filter(|(id, _)| !ours.iter().any(|(ours, _)| ours == id))
        .collect();
    eprintln!(
        "{} windows found, {} listed by the capturer; only found: {missing:?}; only \
         listed: {extra:?}",
        ours.len(),
        listed.len()
    );
    assert!(!ours.is_empty(), "no windows found");
    assert!(missing.is_empty(), "the capturer doesn't list {missing:?}");
}
