//! Copies the latest Flexspeak release from GitHub to the update mirror, and tells open apps.
//!
//! Each run asks GitHub which release is marked latest. A release the mirror doesn't have yet is
//! downloaded, checked against both SHA256SUMS.txt and GitHub's own digest of every file, and
//! only then published as `<root>/<tag>/` with one rename. Older releases beyond the newest few
//! are removed. Finally each published file is fetched once through the public address, which
//! warms Cloudflare's cache and checks the whole path.
//!
//! With `--live`, as flexspeak-mirror.service runs it, it keeps looking and holds a connection
//! open for every running app, to say when a release is out ([`live`]).
//!
//! The app checks the release and the files against GitHub again, so this mirror can fail an
//! update but never change one.

mod http;
mod live;
mod publish;
mod release;

use std::fmt;
use std::fs;
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::live::{Live, Pace, keep_looking};
use crate::publish::{KEEP, mirror, prune};
use crate::release::tag_key;

/// Something that stops a run. The message is printed as is, so it says what happened.
#[derive(Debug)]
pub struct Error(String);

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<ureq::Error> for Error {
    fn from(error: ureq::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self(format!("GitHub's answer is not JSON: {error}"))
    }
}

/// Lowercase hex of a digest.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// One line to the journal. A run with nothing new logs nothing.
pub fn log(message: &str) {
    println!("{message}");
}

/// The release workflow says when a release is out, so the two minutes only matter when that
/// word gets lost.
const PACE: Pace = Pace {
    every: Duration::from_secs(120),
    apart: Duration::from_secs(10),
    hurry: Duration::from_secs(5 * 60),
};

const USAGE: &str = "\
Usage: flexspeak-mirror [--root DIR] [--state DIR] [--public URL] [--live ADDR:PORT]

Copies the latest Flexspeak release from GitHub to the update mirror, once.

  --root DIR    where releases are published (default /srv/flexspeak-updates/public/flexspeak)
  --state DIR   where the last tag is kept (default $STATE_DIRECTORY, else /var/lib/flexspeak-mirror)
  --public URL  the public address of --root (default https://updates.zirkumflex.io/flexspeak)
  --live ADDR   keep running, and tell apps connected here when a release is out";

struct Args {
    root: PathBuf,
    state: PathBuf,
    public: String,
    live: Option<SocketAddr>,
}

/// `--name value` or `--name=value`; `None` asks for the usage text.
fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Option<Args>, String> {
    let mut parsed = Args {
        root: PathBuf::from("/srv/flexspeak-updates/public/flexspeak"),
        state: std::env::var_os("STATE_DIRECTORY")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/var/lib/flexspeak-mirror")),
        public: "https://updates.zirkumflex.io/flexspeak".to_owned(),
        live: None,
    };
    while let Some(arg) = args.next() {
        if arg == "-h" || arg == "--help" {
            return Ok(None);
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
            None => (arg, None),
        };
        if !matches!(name.as_str(), "--root" | "--state" | "--public" | "--live") {
            return Err(format!("unknown argument {name}"));
        }
        let value = inline
            .or_else(|| args.next())
            .ok_or_else(|| format!("{name} needs a value"))?;
        match name.as_str() {
            "--root" => parsed.root = value.into(),
            "--state" => parsed.state = value.into(),
            "--live" => {
                let address = value
                    .parse()
                    .map_err(|_| format!("{value} is not an address and port"))?;
                parsed.live = Some(address);
            }
            _ => parsed.public = value.trim_end_matches('/').to_owned(),
        }
    }
    Ok(Some(parsed))
}

/// The release to have: the latest, or the `named` one if that is newer and out. GitHub can go on
/// calling the release before it the latest for some minutes.
fn newer(
    latest: String,
    named: Option<&str>,
    is_out: impl FnOnce(&str) -> Result<bool, Error>,
) -> Result<String, Error> {
    Ok(match named {
        Some(named) if tag_key(named) > tag_key(&latest) && is_out(named)? => named.to_owned(),
        _ => latest,
    })
}

/// One look at GitHub: copies the latest release, or the one `named`, unless the last run did.
/// `announce` gets its tag once the files are here, or couldn't be: the app then takes them from
/// GitHub.
fn run(
    args: &Args,
    agent: &ureq::Agent,
    named: Option<&str>,
    announce: impl FnOnce(&str),
) -> Result<(), Error> {
    let latest = http::latest_tag(agent, &http::latest_url())?;
    let tag = newer(latest, named, |tag| {
        http::is_out(agent, &http::checksums_url(tag))
    })?;
    let done = args.state.join("latest.tag");
    let copied = if fs::read_to_string(&done).is_ok_and(|last| last == tag) {
        Ok(())
    } else {
        // Remembered only after the check through the public address, so a failed run (sync or
        // check) tries again.
        copy(args, agent, &tag).and_then(|()| Ok(fs::write(&done, &tag)?))
    };
    announce(&tag);
    copied
}

fn copy(args: &Args, agent: &ureq::Agent, tag: &str) -> Result<(), Error> {
    fs::create_dir_all(&args.root)?;
    let release = http::release(agent, &http::release_url(tag))?;
    let published = mirror(
        &release,
        &args.root,
        |url, size, path| http::download(agent, url, size, path),
        |url| http::read_text(agent, url),
    )?;
    if let Some(tag) = published {
        log(&format!("published {tag}"));
    }
    for tag in prune(&args.root, KEEP)? {
        log(&format!("removed {tag}"));
    }
    http::warm(agent, &args.public, &args.root, tag)
}

/// Keeps looking for releases, and serves the open apps at `address`.
fn watch(args: &Args, agent: &ureq::Agent, address: SocketAddr) -> Result<(), Error> {
    let listener = TcpListener::bind(address)
        .map_err(|error| Error::new(format!("Cannot listen on {address}: {error}")))?;
    let live = Arc::new(Live::default());
    let served = live.clone();
    thread::spawn(move || live::serve(&listener, &served));
    log(&format!("listening on {address}"));
    keep_looking(&live, PACE, |named| {
        let mut latest = None;
        let looked = run(args, agent, named, |tag| {
            live.announce(tag);
            latest = Some(tag.to_owned());
        });
        if let Err(error) = looked {
            eprintln!("error: {error}");
        }
        latest
    })
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Some(args)) => args,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("error: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let agent = http::agent();
    let result = match args.live {
        Some(address) => watch(&args, &agent, address),
        None => run(&args, &agent, None, |_| ()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    /// A fresh directory under the system's temporary directory, removed when dropped.
    pub struct TestDir(PathBuf);

    impl TestDir {
        pub fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!(
                "flexspeak-mirror-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&path);
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn parse(args: &[&str]) -> Result<Option<Args>, String> {
        parse_args(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn a_named_release_counts_when_it_is_newer_and_out() {
        let tag = |number: u32| format!("v0.1.0-build.{number}");
        let have = |named: Option<u32>, out: bool| {
            newer(tag(9), named.map(tag).as_deref(), |_| Ok(out)).unwrap()
        };
        assert_eq!(have(None, true), tag(9));
        assert_eq!(have(Some(10), true), tag(10));
        assert_eq!(have(Some(10), false), tag(9), "not published yet");
        assert_eq!(have(Some(8), true), tag(9), "an older one");
        assert!(newer(tag(9), Some(&tag(10)), |_| Err(Error::new("offline"))).is_err());
    }

    #[test]
    fn arguments_take_either_form() {
        let args = parse(&[
            "--root",
            "/r",
            "--state=/s",
            "--public",
            "https://example.com/f/",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(args.root, Path::new("/r"));
        assert_eq!(args.state, Path::new("/s"));
        assert_eq!(args.public, "https://example.com/f");
        assert_eq!(args.live, None);
        let args = parse(&["--live", "127.0.0.1:3350"]).unwrap().unwrap();
        assert_eq!(args.live, Some(([127, 0, 0, 1], 3350).into()));
        assert!(parse(&["--live", "3350"]).is_err());
        assert!(parse(&["--help"]).unwrap().is_none());
        assert!(parse(&["--root"]).is_err());
        assert!(parse(&["--rooot", "/r"]).is_err());
    }
}
