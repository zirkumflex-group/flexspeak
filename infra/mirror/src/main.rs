//! Copies the latest Flexspeak release from GitHub to the update mirror.
//!
//! Runs from flexspeak-mirror.timer. Each run asks GitHub for the release marked latest. A
//! release the mirror doesn't have yet is downloaded, checked against both SHA256SUMS.txt and
//! GitHub's own digest of every file, and only then published as `<root>/<tag>/` with one
//! rename. Older releases beyond the newest few are removed. Finally each published file is
//! fetched once through the public address, which warms Cloudflare's cache and checks the
//! whole path.
//!
//! The app checks the files against GitHub again, so this mirror can fail an update but never
//! change one.

mod http;
mod publish;
mod release;

use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::publish::{KEEP, mirror, prune};
use crate::release::plan;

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

const USAGE: &str = "\
Usage: flexspeak-mirror [--root DIR] [--state DIR] [--public URL]

Copies the latest Flexspeak release from GitHub to the update mirror.

  --root DIR    where releases are published (default /srv/flexspeak-updates/public/flexspeak)
  --state DIR   where the last ETag is kept (default $STATE_DIRECTORY, else /var/lib/flexspeak-mirror)
  --public URL  the public address of --root (default https://updates.zirkumflex.io/flexspeak)";

struct Args {
    root: PathBuf,
    state: PathBuf,
    public: String,
}

/// `--name value` or `--name=value`; `None` asks for the usage text.
fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Option<Args>, String> {
    let mut parsed = Args {
        root: PathBuf::from("/srv/flexspeak-updates/public/flexspeak"),
        state: std::env::var_os("STATE_DIRECTORY")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/var/lib/flexspeak-mirror")),
        public: "https://updates.zirkumflex.io/flexspeak".to_owned(),
    };
    while let Some(arg) = args.next() {
        if arg == "-h" || arg == "--help" {
            return Ok(None);
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
            None => (arg, None),
        };
        if !matches!(name.as_str(), "--root" | "--state" | "--public") {
            return Err(format!("unknown argument {name}"));
        }
        let value = inline
            .or_else(|| args.next())
            .ok_or_else(|| format!("{name} needs a value"))?;
        match name.as_str() {
            "--root" => parsed.root = value.into(),
            "--state" => parsed.state = value.into(),
            _ => parsed.public = value.trim_end_matches('/').to_owned(),
        }
    }
    Ok(Some(parsed))
}

fn run(args: &Args) -> Result<(), Error> {
    fs::create_dir_all(&args.root)?;
    let agent = http::agent();
    let Some((release, etag)) = http::latest(&agent, &http::latest_url(), &args.state)? else {
        return Ok(());
    };
    let published = mirror(
        &release,
        &args.root,
        |url, size, path| http::download(&agent, url, size, path),
        |url| http::read_text(&agent, url),
    )?;
    if let Some(tag) = published {
        log(&format!("published {tag}"));
    }
    for tag in prune(&args.root, KEEP)? {
        log(&format!("removed {tag}"));
    }
    // Checked until it passes once: the ETag is remembered only after that, so a failed run
    // (sync or check) tries again.
    http::warm(&agent, &args.public, &args.root, &plan(&release)?.tag)?;
    if let Some(etag) = etag {
        fs::write(args.state.join("latest.etag"), etag)?;
    }
    Ok(())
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
    match run(&args) {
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
        assert!(parse(&["--help"]).unwrap().is_none());
        assert!(parse(&["--root"]).is_err());
        assert!(parse(&["--rooot", "/r"]).is_err());
    }
}
