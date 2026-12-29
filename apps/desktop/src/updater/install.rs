//! Putting a downloaded build in the place of this one, and starting it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::download::run;
use super::folder::payload_path;
use super::releases::{Package, app_bundle, unfound, unwritable};
use super::{BUNDLE_ID, PACMAN_EXECUTABLE, Stopped, WINDOWS_ZIP_EXE};
use crate::file_words::why;

/// Unpacks the verified archive into what [`install`] puts in place.
pub(super) fn prepare(dir: &Path, archive: &Path, package: Package) -> Result<PathBuf, String> {
    let payload = payload_path(dir, package);
    match package {
        Package::LinuxPacman => {}
        Package::WindowsExe => unzip_exe(archive, &payload)?,
        Package::MacApp => {
            let mount = dir.join("mount");
            let _ = fs::create_dir_all(&mount);
            run(
                Command::new("/usr/bin/hdiutil")
                    .args([
                        "attach",
                        "-nobrowse",
                        "-readonly",
                        "-noautoopen",
                        "-mountpoint",
                    ])
                    .arg(&mount)
                    .arg(archive),
                "The disk image can't be opened.",
            )?;
            let copied = (|| {
                let _ = fs::remove_dir_all(&payload);
                run(
                    Command::new("/usr/bin/ditto")
                        .arg(mount.join("Flexspeak.app"))
                        .arg(&payload),
                    "Flexspeak.app can't be copied from the disk image.",
                )?;
                verify_app(&payload)
            })();
            if run(
                Command::new("/usr/bin/hdiutil").arg("detach").arg(&mount),
                "detach",
            )
            .is_err()
            {
                let _ = run(
                    Command::new("/usr/bin/hdiutil")
                        .args(["detach", "-force"])
                        .arg(&mount),
                    "detach",
                );
            }
            copied?;
        }
        Package::LinuxTarball => {
            let extracted = dir.join("extracted");
            let _ = fs::remove_dir_all(&extracted);
            fs::create_dir_all(&extracted).map_err(unpack_error)?;
            run(
                Command::new("tar")
                    .arg("-xzf")
                    .arg(archive)
                    .arg("-C")
                    .arg(&extracted)
                    .arg("flexspeak"),
                NOT_UNPACKED,
            )?;
            if !payload.is_file() {
                return Err(EMPTY_ARCHIVE.into());
            }
        }
    }
    Ok(payload)
}

const NOT_UNPACKED: &str = "The update can't be unpacked.";

const EMPTY_ARCHIVE: &str = "There is no Flexspeak in the download.";

fn unpack_error(error: std::io::Error) -> String {
    format!("The update can't be unpacked: {}.", why(&error))
}

/// Writes the executable from the Windows ZIP to `payload`.
fn unzip_exe(archive: &Path, payload: &Path) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(unpack_error)?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|error| {
        tracing::warn!(target: "flexspeak::update", %error, "not a ZIP file");
        NOT_UNPACKED
    })?;
    let mut entry = zip.by_name(WINDOWS_ZIP_EXE).map_err(|_| EMPTY_ARCHIVE)?;
    let unpacking = sibling(payload, ".unpacking");
    let written = (|| {
        let mut out = fs::File::create(&unpacking)?;
        std::io::copy(&mut entry, &mut out)?;
        out.sync_all()?;
        fs::rename(&unpacking, payload)
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&unpacking);
        return Err(unpack_error(error));
    }
    Ok(())
}

/// The app is intact (signature) and is Flexspeak (bundle identifier).
pub(crate) fn verify_app(app: &Path) -> Result<(), String> {
    run(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(app),
        "The downloaded app's signature isn't valid.",
    )?;
    let output = Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Print :CFBundleIdentifier"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .map_err(|error| format!("The downloaded app can't be read: {}.", why(&error)))?;
    let identifier = String::from_utf8_lossy(&output.stdout);
    if identifier.trim() != BUNDLE_ID {
        return Err(format!(
            "The downloaded app is '{}', not Flexspeak.",
            identifier.trim()
        ));
    }
    Ok(())
}

// ---- installing ----

/// Puts the staged build in place of this one and starts a helper that opens it once this
/// process has exited. On failure the current installation is left as it was.
pub fn install(staged: &Path, package: Package) -> Result<(), Stopped> {
    still_there(staged, "The downloaded update")?;
    let exe = std::env::current_exe().map_err(|error| unfound(&error))?;
    let pid = std::process::id();
    match package {
        Package::WindowsExe => {
            swap_file(staged, &exe)?;
            relaunch_windows(pid, &exe)
        }
        Package::MacApp => {
            let bundle = app_bundle(&exe)?;
            let old = swap_app(staged, &bundle, pid)?;
            relaunch_unix(
                "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; rm -rf \"$2\"; exec /usr/bin/open \"$3\"",
                &[
                    pid.to_string().as_ref(),
                    old.as_os_str(),
                    bundle.as_os_str(),
                ],
            )
        }
        Package::LinuxPacman => {
            // pacman owns /usr/bin; polkit asks for the administrator password.
            let status = Command::new("pkexec")
                .args(["pacman", "-U", "--noconfirm"])
                .arg(staged)
                .stdin(Stdio::null())
                .status()
                .map_err(|error| {
                    format!(
                        "pkexec can't be started to install the package: {}.",
                        why(&error)
                    )
                })?;
            match status.code() {
                Some(0) => {}
                Some(126 | 127) => {
                    return Err(Stopped::Failed(
                        "Installing needs an administrator's approval, which wasn't given.".into(),
                    ));
                }
                _ => return Err(format!("pacman couldn't install the package ({status}).").into()),
            }
            relaunch_unix(
                "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec \"$2\"",
                &[pid.to_string().as_ref(), PACMAN_EXECUTABLE.as_ref()],
            )
        }
        Package::LinuxTarball => {
            swap_file(staged, &exe)?;
            relaunch_unix(
                "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec \"$2\"",
                &[pid.to_string().as_ref(), exe.as_os_str()],
            )
        }
    }
}

/// Whether what is to be installed can still be read, which is no matter of the folder it goes
/// to: a virus scanner may have taken it, or somebody tidied up. `what` names it.
pub(crate) fn still_there(file: &Path, what: &str) -> Result<(), Stopped> {
    match fs::File::open(file) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            tracing::warn!(target: "flexspeak::update", what, "not there any more");
            Err(Stopped::Gone)
        }
        Err(error) => Err(format!("{what} can't be read: {}.", why(&error)).into()),
    }
}

pub(super) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Replaces the running executable. Windows lets a running `.exe` be renamed but not
/// overwritten, so the old one steps aside to `.old` (removed by [`clean_up`] next launch);
/// on Linux the rename replaces the path while the running process keeps its inode.
pub(super) fn swap_file(staged: &Path, exe: &Path) -> Result<(), String> {
    let incoming = sibling(exe, ".new");
    let old = sibling(exe, ".old");
    let failed = |error: std::io::Error| unwritable(exe.parent().unwrap_or(exe), &error);
    fs::copy(staged, &incoming).map_err(failed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&incoming, fs::Permissions::from_mode(0o755)).map_err(failed)?;
    }
    if cfg!(windows) {
        let _ = fs::remove_file(&old);
        if let Err(error) = fs::rename(exe, &old) {
            let _ = fs::remove_file(&incoming);
            return Err(failed(error));
        }
    }
    if let Err(error) = fs::rename(&incoming, exe) {
        if cfg!(windows) {
            let _ = fs::rename(&old, exe);
        }
        let _ = fs::remove_file(&incoming);
        return Err(failed(error));
    }
    Ok(())
}

/// Moves the staged `.app` into `bundle`'s place and returns where the old one went. The copy
/// lands beside the target first, so the final swap is two renames on one volume.
pub(super) fn swap_app(staged: &Path, bundle: &Path, pid: u32) -> Result<PathBuf, String> {
    let parent = bundle
        .parent()
        .ok_or("Flexspeak.app has no parent folder.")?;
    let incoming = parent.join(".Flexspeak-update.app");
    let old = parent.join(format!(".Flexspeak-replaced-{pid}.app"));
    let _ = fs::remove_dir_all(&incoming);
    run(
        Command::new("/usr/bin/ditto").arg(staged).arg(&incoming),
        &format!("Flexspeak can't write to {}.", parent.display()),
    )?;
    if let Err(error) = verify_app(&incoming) {
        let _ = fs::remove_dir_all(&incoming);
        return Err(error);
    }
    if let Err(error) = fs::rename(bundle, &old) {
        let _ = fs::remove_dir_all(&incoming);
        return Err(unwritable(parent, &error));
    }
    if let Err(error) = fs::rename(&incoming, bundle) {
        let _ = fs::rename(&old, bundle);
        let _ = fs::remove_dir_all(&incoming);
        return Err(unwritable(parent, &error));
    }
    Ok(old)
}

/// The new version is in place and nothing opens it.
fn not_reopened(error: std::io::Error) -> Stopped {
    tracing::warn!(target: "flexspeak::update", %error, "no helper to reopen Flexspeak");
    Stopped::NotReopened
}

/// Runs `script` under `sh` with `args` as `$1…`, detached from this process's group so it
/// outlives the window.
pub(crate) fn relaunch_unix(script: &str, args: &[&std::ffi::OsStr]) -> Result<(), Stopped> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(script)
        .arg("flexspeak-relaunch")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn().map(drop).map_err(not_reopened)
}

pub(crate) fn relaunch_windows(pid: u32, exe: &Path) -> Result<(), Stopped> {
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &format!(
                "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; Start-Process -FilePath $env:FLEXSPEAK_RELAUNCH"
            ),
        ])
        // The path travels in the environment, so no quoting can break the command.
        .env("FLEXSPEAK_RELAUNCH", exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn().map(drop).map_err(not_reopened)
}

/// Removes what a previous update left beside the executable.
pub fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(sibling(&exe, ".old"));
    }
}
