use super::*;
use std::fs;
use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::checking::{LIMITED, check_at, check_either, latest_on, listen};
use super::download::{Ranges, STOPPED, SpeedMeter, download_into, hex};
use super::folder::{VERIFIED, forget_installed, forget_other_downloads, staged};
use super::install::{prepare, swap_app};
#[cfg(unix)]
use super::install::{sibling, swap_file};
use super::releases::{checksum_for, notes_between, select};

#[test]
fn the_download_a_build_came_from_goes_and_a_newer_one_stays() {
    let cache = scratch("forget-installed");
    for tag in [
        "v0.1.0-build.5",
        "v0.1.0-build.6",
        "v0.1.0-build.7",
        "something-else",
    ] {
        fs::create_dir_all(cache.join(tag)).unwrap();
        fs::write(cache.join(tag).join(VERIFIED), "digest").unwrap();
        fs::write(cache.join(tag).join(WINDOWS_ZIP), "archive").unwrap();
    }
    forget_installed(&cache, RUNNING);
    let mut left: Vec<_> = fs::read_dir(&cache)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["something-else", "v0.1.0-build.7"]);
    assert!(cache.join("v0.1.0-build.7").join(WINDOWS_ZIP).exists());
    // Nothing to remove, or no cache at all, is fine.
    forget_installed(&cache, RUNNING);
    fs::remove_dir_all(&cache).unwrap();
    forget_installed(&cache, RUNNING);
}

/// Windows refuses to delete an open file. The rest goes, and what stays is no download.
#[cfg(windows)]
#[test]
fn a_download_in_use_is_left_for_the_next_launch() {
    use std::os::windows::fs::OpenOptionsExt;
    let cache = scratch("forget-installed-in-use");
    let folder = cache.join("v0.1.0-build.6");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(VERIFIED), "digest").unwrap();
    fs::write(folder.join(WINDOWS_EXE), "program").unwrap();
    let open = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(folder.join(WINDOWS_EXE))
        .unwrap();
    forget_installed(&cache, RUNNING);
    assert!(folder.join(WINDOWS_EXE).exists());
    assert!(!folder.join(VERIFIED).exists());
    drop(open);
    forget_installed(&cache, RUNNING);
    assert!(!folder.exists());
    fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn notes_are_sorted_into_sections_and_combined_across_skipped_builds() {
    let mut one = Notes::default();
    one.add("## New\n\n- Themes\n- Themes\n\n## Fixed\n* A crash\n\n## Other\n- Ignored");
    assert_eq!(one.new, ["Themes"]);
    assert_eq!(one.fixed, ["A crash"]);
    assert!(one.changed.is_empty());
    let mut old = Notes::default();
    old.add("Automatic build from main.\n\n- A plain list isn't a section");
    assert!(old.is_empty());

    let json = r###"[
            {"tag_name":"v0.1.0-build.23","body":"## New\n- Too new"},
            {"tag_name":"v0.1.0-build.22","body":"## New\n- Latest\n## Changed\n- Tweak"},
            {"tag_name":"v0.1.0-build.21","body":"## Fixed\n- Older fix"},
            {"tag_name":"v0.1.0-build.20","body":"## New\n- Already have it"}
        ]"###;
    let build = |n: &str| Build::parse_tag(&format!("v0.1.0-build.{n}")).unwrap();
    let notes = notes_between(json, build("20"), build("22")).unwrap();
    assert_eq!(notes.new, ["Latest"]);
    assert_eq!(notes.fixed, ["Older fix"]);
    assert_eq!(notes.changed, ["Tweak"]);
    assert!(notes_between("not json", build("20"), build("22")).is_none());
}

const RUNNING: Build = Build {
    major: 0,
    minor: 1,
    patch: 0,
    number: 6,
};

fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn release_json(tag: &str, assets: &[(&str, Option<&str>)]) -> String {
    let assets: Vec<_> = assets
        .iter()
        .map(|(name, digest)| {
            serde_json::json!({
                "name": name,
                "size": 10,
                "state": "uploaded",
                "digest": digest,
                "browser_download_url": format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{name}"),
            })
        })
        .collect();
    serde_json::json!({ "tag_name": tag, "draft": false, "prerelease": false, "assets": assets })
        .to_string()
}

fn release(number: u64) -> Release {
    let tag = format!("v0.1.0-build.{number}");
    select(
        &release_json(&tag, &[(MACOS_DMG, None), (CHECKSUMS, None)]),
        RUNNING,
        MACOS_DMG,
    )
    .unwrap()
    .unwrap()
}

#[test]
fn tags_parse_strictly_and_compare_by_version_then_build() {
    assert_eq!(
        Build::parse_tag("v0.1.0-build.12"),
        Some(Build {
            number: 12,
            ..RUNNING
        })
    );
    for bad in [
        "0.1.0-build.1",
        "v0.1-build.1",
        "v0.1.0.1-build.1",
        "v0.1.0-build.",
        "v0.1.0-build.+1",
        "v0.1.0-build.1a",
        "v0.1.x-build.1",
        "v0.1.0",
    ] {
        assert_eq!(Build::parse_tag(bad), None, "{bad}");
    }
    let at = |tag| Build::parse_tag(tag).unwrap();
    assert!(
        at("v0.1.0-build.10") > at("v0.1.0-build.9"),
        "numeric, not lexical"
    );
    assert!(
        at("v0.2.0-build.1") > at("v0.1.9-build.99"),
        "version first"
    );
    assert!(at("v1.0.0-build.1") > at("v0.10.0-build.1"));
    assert_eq!(RUNNING.label(), "0.1.0 · build 6");
    // A plain `cargo build` has no build number and never updates itself.
    assert_eq!(Build::running().is_some(), crate::stamp::build().is_some());
}

#[test]
fn each_platform_takes_its_own_package() {
    let pick = |os, arch, exe: &str| Package::for_platform(os, arch, Path::new(exe));
    assert_eq!(
        pick("windows", "x86_64", r"C:\Flexspeak\Flexspeak.exe"),
        Ok(Package::WindowsExe)
    );
    assert_eq!(
        pick(
            "macos",
            "aarch64",
            "/Applications/Flexspeak.app/Contents/MacOS/flexspeak"
        ),
        Ok(Package::MacApp)
    );
    assert!(pick("macos", "aarch64", "/Users/me/target/release/flexspeak").is_err());
    assert!(
        pick(
            "macos",
            "aarch64",
            "/private/var/folders/x/AppTranslocation/1/d/Flexspeak.app/Contents/MacOS/flexspeak"
        )
        .unwrap_err()
        .contains("Move Flexspeak.app")
    );
    assert_eq!(
        pick("linux", "x86_64", "/usr/bin/flexspeak"),
        Ok(Package::LinuxPacman)
    );
    assert_eq!(
        pick("linux", "x86_64", "/home/me/bin/flexspeak"),
        Ok(Package::LinuxTarball)
    );
    assert!(
        pick(
            "macos",
            "x86_64",
            "/Applications/Flexspeak.app/Contents/MacOS/flexspeak"
        )
        .is_err()
    );
    assert!(pick("linux", "aarch64", "/usr/bin/flexspeak").is_err());
    assert_eq!(
        [
            Package::WindowsExe,
            Package::MacApp,
            Package::LinuxPacman,
            Package::LinuxTarball
        ]
        .map(Package::asset),
        [WINDOWS_ZIP, MACOS_DMG, LINUX_PACKAGE, LINUX_TARBALL]
    );
}

#[test]
fn only_a_newer_complete_release_is_selected() {
    let hash = format!("sha256:{}", "AB".repeat(32));
    let newer = release_json(
        "v0.1.0-build.7",
        &[(LINUX_TARBALL, Some(&hash)), (CHECKSUMS, None)],
    );
    let found = select(&newer, RUNNING, LINUX_TARBALL).unwrap().unwrap();
    assert_eq!(found.build.number, 7);
    assert_eq!(found.asset.name, LINUX_TARBALL);
    assert_eq!(
        found.asset.digest.as_deref(),
        Some("ab".repeat(32).as_str())
    );
    assert!(found.checksums_url.ends_with("/SHA256SUMS.txt"));

    // The running build, and older ones, are not updates.
    for tag in ["v0.1.0-build.6", "v0.1.0-build.5", "v0.0.9-build.99"] {
        let json = release_json(tag, &[(LINUX_TARBALL, None), (CHECKSUMS, None)]);
        assert_eq!(select(&json, RUNNING, LINUX_TARBALL), Ok(None), "{tag}");
    }
    // Drafts and prereleases never count.
    for flag in ["draft", "prerelease"] {
        let mut json: serde_json::Value = serde_json::from_str(&newer).unwrap();
        json[flag] = true.into();
        assert_eq!(select(&json.to_string(), RUNNING, LINUX_TARBALL), Ok(None));
    }
    // A newer release without this platform's package was not built for it: no update.
    let other_platform = release_json("v0.1.0-build.7", &[(WINDOWS_EXE, None), (CHECKSUMS, None)]);
    assert_eq!(select(&other_platform, RUNNING, LINUX_TARBALL), Ok(None));
    // A newer release that can't be installed or verified is a (quiet) check failure.
    let unverifiable = release_json("v0.1.0-build.7", &[(LINUX_TARBALL, None)]);
    assert!(select(&unverifiable, RUNNING, LINUX_TARBALL).is_err());
    let doubled = release_json(
        "v0.1.0-build.7",
        &[
            (LINUX_TARBALL, None),
            (LINUX_TARBALL, None),
            (CHECKSUMS, None),
        ],
    );
    assert!(select(&doubled, RUNNING, LINUX_TARBALL).is_err());
    let bad_digest = release_json(
        "v0.1.0-build.7",
        &[(LINUX_TARBALL, Some("md5:00")), (CHECKSUMS, None)],
    );
    assert!(select(&bad_digest, RUNNING, LINUX_TARBALL).is_err());
    let mut uploading: serde_json::Value = serde_json::from_str(&newer).unwrap();
    uploading["assets"][0]["state"] = "starter".into();
    assert!(select(&uploading.to_string(), RUNNING, LINUX_TARBALL).is_err());
    assert!(select(&release_json("nightly", &[]), RUNNING, LINUX_TARBALL).is_err());
    assert!(select("<html>", RUNNING, LINUX_TARBALL).is_err());
}

#[test]
fn checksums_file_names_exactly_one_digest_per_asset() {
    let a = "a".repeat(64);
    let b = "B".repeat(64);
    let sums = format!("{a}  {MACOS_DMG}\n{b} *{WINDOWS_EXE}\n{a}  {MACOS_DMG}.sig\n");
    assert_eq!(checksum_for(&sums, MACOS_DMG), Ok(a.clone()));
    assert_eq!(checksum_for(&sums, WINDOWS_EXE), Ok("b".repeat(64)));
    assert!(checksum_for(&sums, LINUX_TARBALL).is_err());
    assert!(checksum_for(&format!("{a}  {MACOS_DMG}\n{a}  {MACOS_DMG}\n"), MACOS_DMG).is_err());
    assert!(checksum_for(&format!("abc  {MACOS_DMG}\n"), MACOS_DMG).is_err());
}

#[test]
fn speed_is_reported_a_few_times_a_second_and_smoothed() {
    let start = Instant::now();
    let mut meter = SpeedMeter::new(start);
    assert_eq!(
        meter.sample(start + Duration::from_millis(100), 1_000),
        None
    );
    assert_eq!(
        meter.sample(start + Duration::from_millis(500), 1_000_000),
        Some(2_000_000.0)
    );
    let next = meter
        .sample(start + Duration::from_millis(1_000), 1_500_000)
        .unwrap();
    assert!((next - 1_600_000.0).abs() < 1.0, "{next}");
    let progress = Progress {
        received: 50,
        total: Some(200),
        bytes_per_second: None,
    };
    assert_eq!(progress.fraction(), Some(0.25));
    assert_eq!(
        Progress {
            total: Some(0),
            ..progress
        }
        .fraction(),
        None
    );
}

fn updater(auto: bool) -> Updater {
    Updater::new(Some(RUNNING), Ok(Package::MacApp), auto)
}

fn found(number: u64) -> Event {
    Event::Checked(Ok(Some(Found {
        release: release(number),
        staged: None,
    })))
}

#[test]
fn manual_download_shows_progress_then_restart_installs_and_exits() {
    let now = Instant::now();
    let mut u = updater(false);
    assert!(matches!(u.handle(Event::Check, now), Effect::Check { .. }));
    assert!(u.checking);
    assert_eq!(u.next_check, Some(now + CHECK_INTERVAL));
    assert!(
        matches!(u.handle(Event::Check, now), Effect::None),
        "one check at a time"
    );
    assert!(matches!(u.handle(found(7), now), Effect::None));
    assert_eq!(u.phase, Phase::Available);
    assert!(u.notice_visible());

    let Effect::Download {
        generation,
        release,
        ..
    } = u.handle(Event::Download, now)
    else {
        panic!("download")
    };
    assert_eq!(release.build.number, 7);
    let progress = Progress {
        received: 4,
        total: Some(10),
        bytes_per_second: Some(2.0),
    };
    u.handle(
        Event::Progress {
            generation,
            progress,
        },
        now,
    );
    assert_eq!(u.phase, Phase::Downloading(progress));
    // Reports from a superseded download are ignored.
    u.handle(
        Event::Progress {
            generation: generation + 1,
            progress: Progress::default(),
        },
        now,
    );
    assert_eq!(u.phase, Phase::Downloading(progress));
    u.handle(
        Event::Downloaded {
            generation,
            result: Ok("/tmp/Flexspeak.app".into()),
        },
        now,
    );
    assert_eq!(u.phase, Phase::Ready);

    let Effect::Install { staged, package } = u.handle(Event::Restart, now) else {
        panic!("install")
    };
    assert_eq!(
        (staged.as_path(), package),
        (Path::new("/tmp/Flexspeak.app"), Package::MacApp)
    );
    assert_eq!(u.phase, Phase::Installing);
    assert!(
        matches!(u.handle(Event::Check, now), Effect::None),
        "no checks mid-install"
    );
    assert!(matches!(
        u.handle(Event::Installed(Ok(())), now),
        Effect::Exit
    ));
}

#[test]
fn automatic_download_starts_on_discovery_and_a_staged_build_is_ready_at_once() {
    let now = Instant::now();
    let mut u = updater(true);
    u.handle(Event::Check, now);
    assert!(matches!(u.handle(found(7), now), Effect::Download { .. }));
    assert!(matches!(u.phase, Phase::Downloading(_)));
    // Re-checking the same release doesn't restart the download.
    u.handle(Event::Check, now);
    assert!(matches!(u.handle(found(7), now), Effect::None));
    assert!(!u.notice_visible(), "nothing to decide yet");
    let fetched = |generation| Event::Downloaded {
        generation,
        result: Ok("/cache/Flexspeak.app".into()),
    };
    u.handle(fetched(u.generation), now);
    assert!(u.phase == Phase::Ready && u.notice_visible());

    let mut later = updater(true);
    let staged = Found {
        release: release(7),
        staged: Some("/cache/Flexspeak.app".into()),
    };
    assert!(matches!(
        later.handle(Event::Checked(Ok(Some(staged))), now),
        Effect::None
    ));
    assert_eq!(later.phase, Phase::Ready);

    // Stopped, it waits in Settings and isn't fetched by itself again, however often a check
    // finds it. A newer one is, and so is this one when asked for.
    let mut stopped = updater(true);
    let Effect::Download {
        generation, cancel, ..
    } = stopped.handle(found(7), now)
    else {
        panic!("automatic download")
    };
    assert!(stopped.waits_for(generation));
    assert!(matches!(stopped.handle(Event::Cancel, now), Effect::None));
    assert!(cancel.load(Ordering::Relaxed));
    assert!(!stopped.waits_for(generation), "its end is no failure");
    assert_eq!(stopped.phase, Phase::Available);
    assert!(!stopped.notice_visible());
    let late = Event::Downloaded {
        generation,
        result: Err(STOPPED.into()),
    };
    stopped.handle(late, now);
    assert_eq!(
        stopped.phase,
        Phase::Available,
        "it says nothing of its end"
    );
    assert!(matches!(stopped.handle(found(7), now), Effect::None));
    assert!(!stopped.notice_visible());
    assert!(matches!(
        stopped.handle(Event::Download, now),
        Effect::Download { .. }
    ));
    assert!(stopped.notice_visible(), "this one was asked for");
    stopped.handle(fetched(stopped.generation), now);
    assert!(stopped.phase == Phase::Ready && stopped.notice_visible());
    stopped.phase = Phase::Downloading(Progress::default());
    stopped.handle(Event::Cancel, now);
    assert!(matches!(
        stopped.handle(found(8), now),
        Effect::Download { .. }
    ));

    // Turning the setting on downloads what's already known.
    let mut off = updater(false);
    off.handle(found(7), now);
    assert!(matches!(
        off.handle(Event::AutoDownload(true), now),
        Effect::Download { .. }
    ));
    assert!(off.auto_download);
}

#[test]
fn failures_offer_a_retry_and_failed_checks_stay_quiet() {
    let now = Instant::now();
    let mut u = updater(false);
    u.handle(Event::Check, now);
    u.handle(Event::Checked(Err("offline".into())), now);
    assert!(!u.checking);
    assert_eq!(u.check_error.as_deref(), Some("offline"));
    assert!(!u.notice_visible(), "a failed check never interrupts");

    u.handle(found(7), now);
    assert_eq!(u.check_error, None);
    let Effect::Download {
        generation, cancel, ..
    } = u.handle(Event::Download, now)
    else {
        panic!()
    };
    u.handle(
        Event::Downloaded {
            generation,
            result: Err("reset".into()),
        },
        now,
    );
    assert_eq!(
        u.phase,
        Phase::Failed {
            retry: Retry::Download,
            detail: "reset".into()
        }
    );
    assert!(u.notice_visible());
    assert!(!cancel.load(Ordering::Relaxed));
    // A failed check later keeps the known release and its retry.
    u.handle(Event::Checked(Err("offline".into())), now);
    assert!(matches!(u.phase, Phase::Failed { .. }));
    let Effect::Download { generation, .. } = u.handle(Event::Download, now) else {
        panic!("retry")
    };
    u.handle(
        Event::Downloaded {
            generation,
            result: Ok("/tmp/a".into()),
        },
        now,
    );

    u.handle(Event::Dismiss, now);
    assert!(!u.notice_visible());
    u.handle(Event::Restart, now);
    let failed = Stopped::Failed("read-only".into());
    u.handle(Event::Installed(Err(failed)), now);
    assert_eq!(
        u.phase,
        Phase::Failed {
            retry: Retry::Install,
            detail: "read-only".into()
        }
    );
    assert!(
        u.notice_visible(),
        "an install the user asked for reports its failure"
    );
    assert!(matches!(
        u.handle(Event::Restart, now),
        Effect::Install { .. }
    ));
}

#[test]
fn a_download_that_is_gone_is_fetched_again() {
    let now = Instant::now();
    let mut u = updater(true);
    let Effect::Download { generation, .. } = u.handle(found(7), now) else {
        panic!("download")
    };
    let fetched = |generation| Event::Downloaded {
        generation,
        result: Ok("/tmp/a".into()),
    };
    u.handle(fetched(generation), now);
    u.handle(Event::Restart, now);
    let Effect::Download { generation, .. } = u.handle(Event::Installed(Err(Stopped::Gone)), now)
    else {
        panic!("download again")
    };
    assert!(matches!(u.phase, Phase::Downloading(_)) && u.notice_visible());
    u.handle(fetched(generation), now);
    assert_eq!(u.phase, Phase::Ready);

    let folder = scratch("still-there");
    let file = folder.join("Flexspeak.exe");
    assert_eq!(still_there(&file, "It"), Err(Stopped::Gone));
    fs::write(&file, "new").unwrap();
    assert_eq!(still_there(&file, "It"), Ok(()));
    fs::remove_dir_all(folder).unwrap();
}

/// Installing it once more could only fail: the new build is where the running one was.
#[test]
fn a_build_in_place_that_nothing_opens_waits_for_a_quit() {
    let now = Instant::now();
    let mut u = updater(true);
    assert!(matches!(u.handle(Event::Quit, now), Effect::None));
    let Effect::Download { generation, .. } = u.handle(found(7), now) else {
        panic!("download")
    };
    let result = Ok("/tmp/a".into());
    u.handle(Event::Downloaded { generation, result }, now);
    u.handle(Event::Dismiss, now);
    u.handle(Event::Restart, now);
    u.handle(Event::Installed(Err(Stopped::NotReopened)), now);
    assert!(u.phase == Phase::Installed && u.notice_visible());
    assert!(matches!(u.handle(Event::Restart, now), Effect::None));
    assert!(matches!(u.handle(Event::Check, now), Effect::None));
    // One that was being looked for meanwhile doesn't get in its way.
    assert!(matches!(u.handle(found(8), now), Effect::None));
    assert_eq!(u.phase, Phase::Installed);
    assert!(matches!(u.handle(Event::Quit, now), Effect::Exit));
}

#[test]
fn a_newer_release_supersedes_the_old_one_and_reappears_after_dismissal() {
    let now = Instant::now();
    let mut u = updater(true);
    let Effect::Download {
        generation, cancel, ..
    } = u.handle(found(7), now)
    else {
        panic!("automatic download")
    };
    u.handle(Event::Dismiss, now);
    assert!(matches!(u.handle(found(8), now), Effect::Download { .. }));
    assert!(cancel.load(Ordering::Relaxed), "the build 7 download stops");
    assert!(!u.dismissed, "it shows once it is ready");
    u.handle(
        Event::Downloaded {
            generation,
            result: Ok("/tmp/7".into()),
        },
        now,
    );
    assert!(
        matches!(u.phase, Phase::Downloading(_)),
        "late build 7 result ignored"
    );

    // Nothing newer any more: an undownloaded offer disappears, a ready one stays.
    let mut offered = updater(false);
    offered.handle(found(7), now);
    offered.handle(Event::Checked(Ok(None)), now);
    assert_eq!(
        (offered.phase.clone(), offered.release.is_none()),
        (Phase::Idle, true)
    );
    assert!(offered.up_to_date);
}

#[test]
fn a_named_release_is_checked_for_at_once_and_again_until_github_shows_it() {
    let now = Instant::now();
    let mut u = updater(true);
    assert!(matches!(
        u.handle(Event::Listen, now),
        Effect::Listen { after } if after == RUNNING
    ));
    let named = release(8).build;
    assert!(matches!(
        u.handle(Event::Announced(named), now),
        Effect::Check { .. }
    ));
    assert_eq!(u.next_listen, Some(now), "it goes on listening");
    assert!(matches!(
        u.handle(Event::Listen, now),
        Effect::Listen { after } if after == named
    ));
    // GitHub doesn't show it yet, then shows the one before, then can't be reached.
    for (miss, result) in [
        Event::Checked(Ok(None)),
        found(7),
        Event::Checked(Err("offline".into())),
    ]
    .into_iter()
    .enumerate()
    {
        u.handle(result, now);
        assert_eq!(u.next_check, Some(now + LOOK_AGAIN[miss]));
        u.handle(Event::Check, now);
    }
    assert!(matches!(u.handle(found(8), now), Effect::Download { .. }));
    assert_eq!(u.next_check, Some(now + CHECK_INTERVAL));

    // A release that never shows up is given up on, until the next one is named.
    u.handle(Event::Announced(release(9).build), now);
    for _ in LOOK_AGAIN {
        u.handle(found(8), now);
        assert!(u.next_check < Some(now + CHECK_INTERVAL));
        u.handle(Event::Check, now);
    }
    u.handle(found(8), now);
    assert_eq!(u.next_check, Some(now + CHECK_INTERVAL));

    // Named while a check was already on its way: that check's answer counts.
    let mut busy = updater(true);
    busy.handle(Event::Check, now);
    assert!(matches!(
        busy.handle(Event::Announced(named), now),
        Effect::None
    ));
    busy.handle(Event::Checked(Ok(None)), now);
    assert_eq!(busy.next_check, Some(now + LOOK_AGAIN[0]));
}

/// Answers one connection after another with these parts, a moment apart, then closes it.
fn live_mirror(answers: Vec<Vec<&'static str>>) -> String {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for parts in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n")
                .unwrap();
            for part in parts {
                let _ = stream.write_all(part.as_bytes());
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        // The next connection is accepted and never answered.
        std::thread::sleep(Duration::from_secs(30));
    });
    format!("http://{address}/flexspeak/live")
}

/// With time for an answer however busy the computer is.
fn heard(url: &str) -> Result<Option<Build>, String> {
    heard_within(url, Duration::from_secs(20))
}

fn heard_within(url: &str, silence: Duration) -> Result<Option<Build>, String> {
    block_on(listen(url, RUNNING, silence, || ()))
}

#[test]
fn the_mirror_names_a_newer_release_among_older_ones_and_beats() {
    let newer = format!("data: v0.1.0-build.{}\n\n", RUNNING.number + 1).leak();
    let (start, end) = newer.split_at(9);
    let url = live_mirror(vec![vec![
        ":\n\n",
        "data: v0.1.0-build.1\n\n:\n\n",
        "data: nonsense\n\n",
        // Split wherever the network likes.
        start,
        end,
    ]]);
    assert_eq!(heard(&url).unwrap().unwrap().number, RUNNING.number + 1);
}

#[test]
fn a_mirror_that_ends_babbles_or_goes_silent_is_left() {
    let babble = "x".repeat(5000).leak();
    let url = live_mirror(vec![vec![":\n\n"], vec![babble]]);
    assert_eq!(heard(&url), Ok(None), "it ended the connection");
    assert!(heard(&url).unwrap_err().contains("other than releases"));
    let silent = heard_within(&url, Duration::from_millis(500));
    assert!(silent.is_err(), "nothing came in time");
}

/// Against a running mirror: `FLEXSPEAK_LIVE_TEST` is the address its apps listen on.
#[test]
#[ignore = "needs a running update mirror, and asks GitHub"]
fn the_release_a_real_mirror_names_is_the_one_github_has() {
    let url = std::env::var("FLEXSPEAK_LIVE_TEST").expect("FLEXSPEAK_LIVE_TEST");
    let started = Instant::now();
    let old = Build::parse_tag("v0.1.0-build.1").unwrap();
    let named = block_on(async { Ok(announced(url, old).await) }).unwrap();
    println!("{} named after {:?}", named.label(), started.elapsed());
    let cache = std::env::temp_dir().join(format!("flexspeak-live-{}", std::process::id()));
    let api = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
    let found = block_on(check_at(&api, old, Package::WindowsExe, &cache)).unwrap();
    println!("found after {:?}", started.elapsed());
    assert_eq!(found.unwrap().release.build, named);
}

#[test]
fn development_builds_and_unsupported_platforms_never_check() {
    let now = Instant::now();
    let mut dev = Updater::new(None, Ok(Package::MacApp), true);
    dev.next_check = Some(now);
    assert!(matches!(dev.handle(Event::Check, now), Effect::None));
    assert_eq!(dev.next_check, None);
    assert!(matches!(dev.handle(Event::Listen, now), Effect::None));
    assert!(dev.unsupported().unwrap().contains("development build"));
    let mut other = Updater::new(Some(RUNNING), Err("No packages".into()), true);
    assert!(matches!(other.handle(Event::Check, now), Effect::None));
    assert_eq!(other.unsupported(), Some("No packages"));
    assert_eq!(updater(true).unsupported(), None);
}

/// Serves `routes` over plain HTTP on localhost, ignoring `Range`.
fn serve(routes: Vec<(&'static str, Vec<u8>)>) -> String {
    serve_with(routes, false, false).0
}

/// Serves `routes` over plain HTTP on localhost, one request per connection. With `ranges`
/// it answers `Range` requests with 206 and counts them; with `flaky` the first ranged
/// answer stops halfway.
fn serve_with(
    routes: Vec<(&'static str, Vec<u8>)>,
    ranges: bool,
    flaky: bool,
) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let ranged = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = ranged.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let path = line
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned();
            let mut range = None;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                let lower = header.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("range: bytes=") {
                    let (start, end) = value.trim().split_once('-').unwrap();
                    range = Some((
                        start.parse::<usize>().unwrap(),
                        end.parse::<usize>().unwrap(),
                    ));
                }
            }
            let body = routes
                .iter()
                .find(|(route, _)| *route == path)
                .map(|(_, body)| body.clone());
            let (head, body) = match (body, range) {
                (Some(body), Some((start, end))) if ranges => {
                    let n = counter.fetch_add(1, Ordering::Relaxed);
                    let part = body[start..=end].to_vec();
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len(),
                        part.len()
                    );
                    let sent = if flaky && n == 0 {
                        part[..part.len() / 2].to_vec()
                    } else {
                        part
                    };
                    (head, sent)
                }
                (Some(body), _) => (
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    ),
                    body,
                ),
                (None, _) => (
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .into(),
                    Vec::new(),
                ),
            };
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (address, ranged)
}

/// A Windows release ZIP holding `exe`, laid out as scripts/release.py writes it.
fn windows_zip(exe: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("README.md", options).unwrap();
    zip.write_all(b"read me").unwrap();
    zip.start_file(WINDOWS_ZIP_EXE, options).unwrap();
    zip.write_all(exe).unwrap();
    zip.finish().unwrap().into_inner()
}

fn windows_release(base: &str, archive: &[u8], digest: Option<String>) -> Release {
    Release {
        tag: "v0.1.0-build.7".into(),
        build: Build {
            number: 7,
            ..RUNNING
        },
        asset: Asset {
            name: WINDOWS_ZIP.into(),
            url: format!("{base}/zip"),
            size: archive.len() as u64,
            digest,
            mirror: None,
        },
        checksums_url: format!("{base}/sums"),
        notes: Box::default(),
    }
}

#[test]
fn the_mirror_is_tried_first_and_github_takes_over_when_it_fails() {
    let exe = b"flexspeak from the mirror".repeat(500);
    let archive = windows_zip(&exe);
    let sums = format!("{}  {WINDOWS_ZIP}\n", digest(&archive));
    let mut corrupt = archive.clone();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 1;
    let cases = [
        // GitHub has no /zip, so this passes only if the mirror served it.
        ("good", Some(archive.clone()), false),
        ("missing", None, true),
        ("corrupt", Some(corrupt), true),
    ];
    for (case, on_mirror, github_has_it) in cases {
        let mirror = serve(on_mirror.map(|body| ("/zip", body)).into_iter().collect());
        let mut routes = vec![("/sums", sums.clone().into_bytes())];
        if github_has_it {
            routes.push(("/zip", archive.clone()));
        }
        let github = serve(routes);
        let mut release = windows_release(&github, &archive, Some(digest(&archive)));
        release.asset.mirror = Some(format!("{mirror}/zip"));
        let dir = scratch("mirror");
        let staged_path = block_on(download_into(
            &dir,
            &release,
            Package::WindowsExe,
            TEST_RANGES,
            &AtomicBool::new(false),
            |_| {},
        ))
        .unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(fs::read(&staged_path).unwrap(), exe, "{case}");
        fs::remove_dir_all(dir).unwrap();
    }
}

/// Small parts, so a test-sized file takes several.
const TEST_RANGES: Ranges = Ranges {
    connections: 3,
    part: 4096,
};

#[test]
fn downloads_come_in_parallel_parts_retry_a_dropped_one_and_fall_back_to_one_piece() {
    // Noise, so the ZIP doesn't deflate it below a few parts.
    let mut state = 0x2545_f491_u32;
    let exe: Vec<u8> = (0..40_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    let archive = windows_zip(&exe);
    assert!(archive.len() as u64 > TEST_RANGES.part * 4, "several parts");
    for (ranges, flaky) in [(true, false), (true, true), (false, false)] {
        let sums = format!("{}  {WINDOWS_ZIP}\n", digest(&archive));
        let (base, ranged) = serve_with(
            vec![("/sums", sums.into_bytes()), ("/zip", archive.clone())],
            ranges,
            flaky,
        );
        let release = windows_release(&base, &archive, Some(digest(&archive)));
        let dir = scratch("parts");
        let staged_path = block_on(download_into(
            &dir,
            &release,
            Package::WindowsExe,
            TEST_RANGES,
            &AtomicBool::new(false),
            |_| {},
        ))
        .unwrap_or_else(|error| panic!("ranges {ranges}, flaky {flaky}: {error}"));
        assert_eq!(
            fs::read(&staged_path).unwrap(),
            exe,
            "ranges {ranges}, flaky {flaky}"
        );
        let parts = (archive.len() as u64).div_ceil(TEST_RANGES.part) as usize;
        let expected = if !ranges {
            0
        } else {
            parts + usize::from(flaky)
        };
        assert_eq!(
            ranged.load(Ordering::Relaxed),
            expected,
            "ranges {ranges}, flaky {flaky}"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}

/// A fresh directory per call. Only digits after the name: `{:?}` of an `Instant` has
/// `:` and spaces, which Windows refuses in a directory name.
fn scratch(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flexspeak-update-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    // A reused process id may have left one behind.
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn downloads_are_verified_staged_and_found_again_after_a_restart() {
    let payload = b"#!/bin/sh\necho new flexspeak\n".repeat(4096);
    let archive = windows_zip(&payload);
    let sums = format!("{}  {WINDOWS_ZIP}\n", digest(&archive));
    let base = serve(vec![
        ("/sums", sums.into_bytes()),
        ("/zip", archive.clone()),
    ]);
    let release = windows_release(&base, &archive, Some(digest(&archive)));
    let cache = scratch("verified");
    let dir = cache.join(&release.tag);
    let reports = std::cell::RefCell::new(Vec::new());
    let staged_path = block_on(download_into(
        &dir,
        &release,
        Package::WindowsExe,
        Ranges::DEFAULT,
        &AtomicBool::new(false),
        |progress| reports.borrow_mut().push(progress),
    ))
    .unwrap();
    assert_eq!(staged_path, dir.join(WINDOWS_EXE));
    assert_eq!(fs::read(&staged_path).unwrap(), payload);
    assert!(
        reports
            .borrow()
            .iter()
            .all(|p| p.total == Some(archive.len() as u64))
    );
    assert_eq!(
        staged(&dir, &release, Package::WindowsExe),
        Some(staged_path.clone())
    );

    // Tampering after the download, or a different expected digest, voids it.
    let changed = Release {
        asset: Asset {
            digest: Some("0".repeat(64)),
            ..release.asset.clone()
        },
        ..release.clone()
    };
    assert_eq!(staged(&dir, &changed, Package::WindowsExe), None);
    fs::write(&staged_path, b"tampered").unwrap();
    assert_eq!(staged(&dir, &release, Package::WindowsExe), None);

    // Older downloads are cleared when a newer release is found.
    fs::create_dir_all(cache.join("v0.1.0-build.5")).unwrap();
    forget_other_downloads(&cache, &release.tag);
    assert!(!cache.join("v0.1.0-build.5").exists());
    assert!(dir.exists());
    fs::remove_dir_all(cache).unwrap();
}

#[test]
fn a_corrupt_download_is_discarded() {
    let archive = windows_zip(b"the real build");
    let sums = format!("{}  {WINDOWS_ZIP}\n", digest(b"a different build"));
    let base = serve(vec![
        ("/sums", sums.into_bytes()),
        ("/zip", archive.clone()),
    ]);
    let release = windows_release(&base, &archive, None);
    let dir = scratch("corrupt");
    let error = block_on(download_into(
        &dir,
        &release,
        Package::WindowsExe,
        Ranges::DEFAULT,
        &AtomicBool::new(false),
        |_| {},
    ))
    .unwrap_err();
    assert!(error.contains("arrived damaged"), "{error}");
    assert_eq!(
        fs::read_dir(&dir).unwrap().count(),
        0,
        "nothing of it stays"
    );
    fs::remove_dir_all(dir).unwrap();
}

/// Answers every request for a path with these exact bytes, or closes the connection.
fn serve_answers(answers: Vec<(&'static str, String)>) -> String {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 2 {
                line.clear();
            }
            let asked = first.rsplit_once(' ').unwrap_or_default().0;
            if let Some((_, answer)) = answers.iter().find(|(line, _)| *line == asked) {
                let _ = stream.write_all(answer.as_bytes());
            }
        }
    });
    address
}

#[test]
fn github_s_website_answers_once_its_api_allows_no_more_requests() {
    let answer = |status: &str, headers: &str, body: &str| {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{headers}Connection: close\r\n\r\n{body}",
            body.len()
        )
    };
    let limited = || answer("403 Forbidden", "", "rate limit exceeded");
    let latest = |number: u64| {
        let page = format!("https://github.com/o/r/releases/tag/v0.1.0-build.{number}");
        answer("302 Found", &format!("Location: {page}\r\n"), "")
    };
    let check = |base: &str, package| {
        block_on(check_either(
            &format!("{base}/api"),
            base,
            RUNNING,
            package,
            &scratch("website"),
        ))
    };

    assert_eq!(RUNNING.number, 6, "the paths below name the next build");
    let base = serve_answers(vec![
        ("GET /api", limited()),
        ("HEAD /latest", latest(7)),
        (
            "GET /download/v0.1.0-build.7/SHA256SUMS.txt",
            answer(
                "200 OK",
                "",
                &format!("{}  {WINDOWS_ZIP}\n", "a".repeat(64)),
            ),
        ),
        (
            "HEAD /download/v0.1.0-build.7/Flexspeak-windows-x64.zip",
            "HTTP/1.1 200 OK\r\nContent-Length: 1234\r\nConnection: close\r\n\r\n".into(),
        ),
    ]);
    let found = check(&base, Package::WindowsExe).unwrap().unwrap();
    assert_eq!(found.staged, None);
    let release = found.release;
    assert_eq!(
        (release.tag.as_str(), release.build.number),
        ("v0.1.0-build.7", 7)
    );
    let files = format!("{base}/download/v0.1.0-build.7");
    assert_eq!(release.checksums_url, format!("{files}/{CHECKSUMS}"));
    assert_eq!(release.asset.url, format!("{files}/{WINDOWS_ZIP}"));
    assert_eq!((release.asset.size, release.asset.digest), (1234, None));
    assert!(release.notes.is_empty());
    assert_eq!(check(&base, Package::MacApp), Ok(None), "not built for it");

    let base = serve_answers(vec![("GET /api", limited()), ("HEAD /latest", latest(6))]);
    assert_eq!(check(&base, Package::WindowsExe), Ok(None), "up to date");

    // The website may refuse too, or not answer. The API's limit is what to tell then.
    for answers in [
        vec![("GET /api", limited()), ("HEAD /latest", limited())],
        vec![("GET /api", limited())],
    ] {
        let error = check(&serve_answers(answers), Package::WindowsExe).unwrap_err();
        assert_eq!(error, LIMITED);
    }

    // Any other trouble with the API is not a reason to ask elsewhere.
    let base = serve_answers(vec![
        ("GET /api", answer("500 Internal Server Error", "", "")),
        ("HEAD /latest", latest(6)),
    ]);
    assert!(
        check(&base, Package::WindowsExe)
            .unwrap_err()
            .contains("500")
    );
}

/// GitHub's website and API have to agree about the latest release.
#[test]
#[ignore = "asks GitHub"]
fn the_website_has_the_same_latest_release_as_the_api() {
    let old = Build::parse_tag("v0.1.0-build.1").unwrap();
    let api = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
    let site = format!("https://github.com/{REPOSITORY}/releases");
    let cache = scratch("same");
    let by_api = block_on(check_at(&api, old, Package::WindowsExe, &cache))
        .unwrap()
        .unwrap()
        .release;
    let by_site = block_on(latest_on(&site, old, WINDOWS_ZIP))
        .unwrap()
        .unwrap();
    let expected = Release {
        asset: Asset {
            digest: None,
            ..by_api.asset
        },
        notes: Box::default(),
        ..by_api
    };
    assert_eq!(by_site, expected);
}

#[test]
fn a_missing_release_explains_private_repositories() {
    let base = serve(vec![]);
    let error = block_on(check_at(
        &format!("{base}/latest"),
        RUNNING,
        Package::MacApp,
        &scratch("missing"),
    ))
    .unwrap_err();
    assert!(error.contains("private"), "{error}");
}

#[cfg(unix)]
#[test]
fn swapping_a_file_replaces_it_executable() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("swap");
    let (staged, exe) = (dir.join("staged"), dir.join("flexspeak"));
    fs::write(&staged, b"new").unwrap();
    fs::write(&exe, b"old").unwrap();
    swap_file(&staged, &exe).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), b"new");
    assert_eq!(
        fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert!(!sibling(&exe, ".new").exists());
    fs::remove_dir_all(dir).unwrap();
}

/// Downloads the latest real Windows update from GitHub and reports how long it took.
#[test]
#[ignore = "Downloads the latest release from GitHub"]
fn the_latest_github_release_downloads_and_unpacks() {
    let cache = scratch("github");
    let oldest = Build {
        number: 0,
        ..RUNNING
    };
    let found = block_on(check_at(
        &format!("https://api.github.com/repos/{REPOSITORY}/releases/latest"),
        oldest,
        Package::WindowsExe,
        &cache,
    ))
    .unwrap()
    .expect("a release");
    let started = Instant::now();
    let exe = block_on(download_into(
        &cache.join(&found.release.tag),
        &found.release,
        Package::WindowsExe,
        Ranges::DEFAULT,
        &AtomicBool::new(false),
        |_| {},
    ))
    .unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    let size = found.release.asset.size as f64;
    println!(
        "{} ({:.1} MB) in {elapsed:.1} s, {:.0} KiB/s; unpacked {:.1} MB",
        found.release.asset.name,
        size / 1e6,
        size / 1024.0 / elapsed,
        fs::metadata(&exe).unwrap().len() as f64 / 1e6
    );
    fs::remove_dir_all(cache).unwrap();
}

/// Unpacks a real release DMG and swaps it over a stand-in installation (no relaunch).
#[test]
#[ignore = "Needs a release DMG: FLEXSPEAK_TEST_DMG=path/to/Flexspeak-macos-arm64.dmg"]
fn macos_dmg_is_unpacked_verified_and_swapped() {
    let Some(dmg) = std::env::var_os("FLEXSPEAK_TEST_DMG") else {
        return;
    };
    let dir = scratch("dmg");
    let archive = dir.join(MACOS_DMG);
    fs::copy(&dmg, &archive).unwrap();
    let app = prepare(&dir, &archive, Package::MacApp).unwrap();
    assert!(app.join("Contents/MacOS/flexspeak").is_file());
    assert!(
        !dir.join("mount/Flexspeak.app").exists(),
        "the image is detached"
    );

    let installed = dir.join("Applications/Flexspeak.app");
    fs::create_dir_all(installed.join("Contents")).unwrap();
    fs::write(installed.join("Contents/old"), b"old build").unwrap();
    let old = swap_app(&app, &installed, 1).unwrap();
    assert!(installed.join("Contents/MacOS/flexspeak").is_file());
    assert!(
        old.join("Contents/old").is_file(),
        "kept until the helper removes it"
    );
    assert!(!dir.join("Applications/.Flexspeak-update.app").exists());
    fs::remove_dir_all(dir).unwrap();
}
