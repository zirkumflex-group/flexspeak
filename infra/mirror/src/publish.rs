//! Publishing a verified release under the mirror's root, and removing old ones.

use std::fs::{self, DirBuilder, File};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::Error;
use crate::release::{CHECKSUMS, checksums, plan, tag_key};

/// How many releases stay on the mirror.
pub const KEEP: usize = 3;
/// Staging directories older than this were left by an interrupted run.
const ABANDONED: Duration = Duration::from_secs(3600);

/// The lowercase hex SHA-256 of a file.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut context = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(crate::hex(context.finish().as_ref()));
        }
        context.update(&buffer[..read]);
    }
}

/// A staging directory that is removed again unless it was published, whatever ends the run
/// early: an error, or a panic.
struct Staging(Option<PathBuf>);

impl Staging {
    /// A new, empty `.<tag>.<unique>` directory in `root`, readable only by this user until it
    /// is published. Dot names are never served (Caddy matches build tags only) and are pruned
    /// when abandoned.
    fn create(root: &Path, tag: &str) -> io::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let mut attempt = 0;
        loop {
            let path = root.join(format!(".{tag}.{}-{nanos}-{attempt}", std::process::id()));
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(Some(path))),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempt < 100 => {
                    attempt += 1
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn path(&self) -> &Path {
        self.0
            .as_deref()
            .expect("staging is in use until published")
    }

    /// Moves the complete directory to `target` in one rename, so the release appears whole.
    fn publish(mut self, target: &Path) -> io::Result<()> {
        let path = self.0.take().expect("staging is published once");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        match fs::rename(&path, target) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.0 = Some(path);
                Err(error)
            }
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// Publishes `release` under `root` as `<root>/<tag>/`. Returns its tag when something new
/// was published, `None` when the mirror has it already.
///
/// Nothing is downloaded unless the checksums file and GitHub agree on every digest, and
/// nothing is published unless every downloaded file has its size and digest. `fetch` writes
/// `size` bytes of a URL to a path; `read` returns a small text file (the checksums).
pub fn mirror(
    release: &Value,
    root: &Path,
    fetch: impl Fn(&str, u64, &Path) -> Result<(), Error>,
    read: impl Fn(&str) -> Result<String, Error>,
) -> Result<Option<String>, Error> {
    let plan = plan(release)?;
    let tag = plan.tag;
    let target = root.join(&tag);
    if target.is_dir() {
        return Ok(None);
    }
    let sums = checksums(&read(&plan.sums_url)?);
    for asset in &plan.assets {
        if sums.get(&asset.name) != Some(&asset.digest) {
            return Err(Error::new(format!(
                "{tag}: {CHECKSUMS} and GitHub disagree about {}; nothing was published.",
                asset.name
            )));
        }
    }
    let staging = Staging::create(root, &tag)?;
    for asset in &plan.assets {
        let path = staging.path().join(&asset.name);
        fetch(&asset.url, asset.size, &path)?;
        if fs::metadata(&path)?.len() != asset.size {
            return Err(Error::new(format!(
                "{tag}: {} has the wrong size.",
                asset.name
            )));
        }
        let actual = sha256_file(&path)?;
        if actual != asset.digest {
            return Err(Error::new(format!(
                "{tag}: {} failed verification (SHA-256 {actual}).",
                asset.name
            )));
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    }
    staging.publish(&target)?;
    Ok(Some(tag))
}

/// Removes all but the newest `keep` releases, and staging left by an interrupted run.
/// Returns the removed tags. Directories of any other name are left alone.
pub fn prune(root: &Path, keep: usize) -> Result<Vec<String>, Error> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let abandoned = fs::metadata(&path)
            .ok()
            .filter(|metadata| metadata.is_dir())
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > ABANDONED);
        if entry.file_name().to_string_lossy().starts_with('.') && abandoned {
            let _ = fs::remove_dir_all(&path);
        }
    }
    let mut tags = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if let Some(key) = tag_key(&name)
            && entry.path().is_dir()
        {
            tags.push((key, name));
        }
    }
    tags.sort_by(|a, b| b.cmp(a));
    let mut removed = Vec::new();
    for (_, tag) in tags.into_iter().skip(keep) {
        fs::remove_dir_all(root.join(&tag))?;
        removed.push(tag);
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::tests::{ZIP, good, sha256_hex};
    use crate::tests::TestDir;

    fn run_mirror(
        root: &Path,
        release: &Value,
        served: &[u8],
        listed: &[u8],
    ) -> Result<Option<String>, Error> {
        let served = served.to_vec();
        let listing = format!("{}  {ZIP}\n", sha256_hex(listed));
        mirror(
            release,
            root,
            move |_url, _size, path| Ok(fs::write(path, &served)?),
            move |_url| Ok(listing.clone()),
        )
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_verified_release_is_published_whole_and_only_once() {
        let dir = TestDir::new();
        let root = dir.path();
        assert_eq!(
            run_mirror(root, &good(), b"zip bytes", b"zip bytes")
                .unwrap()
                .as_deref(),
            Some("v0.1.0-build.9")
        );
        let published = root.join("v0.1.0-build.9");
        assert_eq!(fs::read(published.join(ZIP)).unwrap(), b"zip bytes");
        assert_eq!(names(&published), [ZIP], "only what the app downloads");
        assert_eq!(
            fs::metadata(&published).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::metadata(published.join(ZIP))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        assert_eq!(
            run_mirror(root, &good(), b"zip bytes", b"zip bytes").unwrap(),
            None,
            "already mirrored"
        );
    }

    #[test]
    fn bad_bytes_or_disagreeing_checksums_publish_nothing() {
        let dir = TestDir::new();
        let root = dir.path();
        let error = run_mirror(root, &good(), b"zip bytez", b"zip bytes").unwrap_err();
        assert!(error.to_string().contains("failed verification"), "{error}");
        let error = run_mirror(root, &good(), b"zip bytes", b"other").unwrap_err();
        assert!(error.to_string().contains("disagree"), "{error}");
        let error = run_mirror(root, &good(), b"zip", b"zip bytes").unwrap_err();
        assert!(error.to_string().contains("wrong size"), "{error}");
        assert!(names(root).is_empty(), "no release and no staging left");
    }

    #[test]
    fn a_failed_download_leaves_no_staging() {
        let dir = TestDir::new();
        let root = dir.path();
        let error = mirror(
            &good(),
            root,
            |url, _, _| Err(Error::new(format!("Cannot download {url}"))),
            |_| Ok(format!("{}  {ZIP}\n", sha256_hex(b"zip bytes"))),
        )
        .unwrap_err();
        assert!(error.to_string().starts_with("Cannot download"), "{error}");
        assert!(names(root).is_empty());
    }

    #[test]
    fn the_newest_releases_are_kept() {
        let dir = TestDir::new();
        let root = dir.path();
        for number in [3, 10, 9, 1] {
            fs::create_dir(root.join(format!("v0.1.0-build.{number}"))).unwrap();
        }
        fs::create_dir(root.join("unrelated")).unwrap();
        assert_eq!(prune(root, KEEP).unwrap(), ["v0.1.0-build.1"]);
        assert_eq!(
            names(root),
            [
                "unrelated",
                "v0.1.0-build.10",
                "v0.1.0-build.3",
                "v0.1.0-build.9"
            ]
        );
    }

    #[test]
    fn only_abandoned_staging_is_removed() {
        let dir = TestDir::new();
        let root = dir.path();
        let old = root.join(".v0.1.0-build.9.old");
        fs::create_dir(&old).unwrap();
        File::open(&old)
            .unwrap()
            .set_modified(SystemTime::now() - 2 * ABANDONED)
            .unwrap();
        fs::create_dir(root.join(".v0.1.0-build.9.running")).unwrap();
        assert!(prune(root, KEEP).unwrap().is_empty());
        assert_eq!(names(root), [".v0.1.0-build.9.running"]);
    }
}
