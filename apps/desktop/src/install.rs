//! Installing Flexspeak where it stays: a release opened from Downloads, a mounted disk image or
//! an unpacked ZIP copies itself to the platform's usual place for apps, and runs from there.
//! In-app updates then replace that installed copy, so they survive the download folder being
//! cleaned out, and the app appears in Start, Launchpad or the application launcher.
//!
//! | Platform | Installed copy | Also |
//! | --- | --- | --- |
//! | Windows | `%LOCALAPPDATA%\Programs\Flexspeak\Flexspeak.exe` | Start menu shortcut, an entry in Installed apps (uninstall runs `--uninstall`) |
//! | macOS | `/Applications/Flexspeak.app`, or `~/Applications` when that isn't writable | The copy loses the download quarantine, as when dragged there |
//! | Linux tarball | `~/.local/bin/flexspeak` | A launcher entry in `~/.local/share/applications` |
//!
//! The Arch package and Homebrew already install system-wide and are left alone. Settings and
//! the identity live in the per-user data directory either way, so nothing is lost.

use crate::file_words;
use crate::updater::{Stopped, still_there, unwritable};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Where this build runs from, and where installing would put it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// The executable, or on macOS the `.app`, that is running.
    pub from: PathBuf,
    /// What installing creates or replaces.
    pub to: PathBuf,
}

/// Directories the plan depends on, read from the environment for the running process.
#[derive(Debug, Clone, Default)]
pub struct Places {
    pub home: Option<PathBuf>,
    /// `%LOCALAPPDATA%` on Windows.
    pub local_data: Option<PathBuf>,
    /// Whether `/Applications` accepts new apps from this user.
    pub applications_writable: bool,
}

impl Places {
    fn current() -> Self {
        let home =
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
        Self {
            home,
            local_data: std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
            applications_writable: writable(Path::new("/Applications")),
        }
    }
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".flexspeak-write-test-{}", std::process::id()));
    let ok = fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// The install offer for this process, if it runs a release from somewhere temporary.
/// Development builds (no build number) never offer to install.
pub fn offer() -> Option<Offer> {
    crate::updater::Build::running()?;
    let exe = std::env::current_exe().ok()?;
    plan(std::env::consts::OS, &exe, &Places::current())
}

/// Whether this process is the installed copy on Windows, not one from Downloads or a build
/// folder.
pub fn is_installed() -> bool {
    let places = Places::current();
    cfg!(windows)
        && crate::updater::Build::running().is_some()
        && windows_copy(&places).is_some()
        && std::env::current_exe().is_ok_and(|exe| plan("windows", &exe, &places).is_none())
}

/// Where Windows keeps the installed copy: `%LOCALAPPDATA%\Programs\Flexspeak\Flexspeak.exe`.
fn windows_copy(places: &Places) -> Option<PathBuf> {
    Some(
        places
            .local_data
            .as_ref()?
            .join("Programs")
            .join("Flexspeak")
            .join("Flexspeak.exe"),
    )
}

/// Decides whether `exe` is installed, and where it would go otherwise.
pub fn plan(os: &str, exe: &Path, places: &Places) -> Option<Offer> {
    match os {
        "windows" => {
            let to = windows_copy(places)?;
            let same = exe.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
            (!same).then(|| Offer {
                from: exe.to_path_buf(),
                to,
            })
        }
        "macos" => {
            let bundle = exe
                .ancestors()
                .find(|path| path.extension().is_some_and(|extension| extension == "app"))?;
            let user_apps = places.home.as_ref().map(|home| home.join("Applications"));
            let parent = bundle.parent()?;
            let translocated = bundle
                .components()
                .any(|part| part.as_os_str() == "AppTranslocation");
            let installed = !translocated
                && (parent == Path::new("/Applications")
                    || user_apps.as_deref() == Some(parent)
                    // Homebrew and admins may use a subfolder such as /Applications/Utilities.
                    || parent.starts_with("/Applications/"));
            if installed {
                return None;
            }
            let folder = if places.applications_writable {
                PathBuf::from("/Applications")
            } else {
                user_apps?
            };
            Some(Offer {
                from: bundle.to_path_buf(),
                to: folder.join("Flexspeak.app"),
            })
        }
        "linux" => {
            let to = places.home.as_ref()?.join(".local/bin/flexspeak");
            let system = exe.starts_with("/usr/") || exe.starts_with("/opt/");
            (!system && exe != to).then(|| Offer {
                from: exe.to_path_buf(),
                to,
            })
        }
        _ => None,
    }
}

/// Copies this build into place and registers it, then starts a helper that opens the
/// installed copy once this process has exited. The running copy is left where it was.
pub fn install(offer: &Offer) -> Result<(), Stopped> {
    let pid = std::process::id();
    let parent = offer
        .to
        .parent()
        .ok_or_else(|| "The install location has no parent folder.".to_owned())?;
    still_there(&offer.from, "This copy of Flexspeak")?;
    fs::create_dir_all(parent).map_err(|error| unwritable(parent, &error))?;
    if cfg!(target_os = "macos") {
        install_app(offer, parent)?;
        crate::updater::relaunch_unix(
            "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open \"$2\"",
            &[pid.to_string().as_ref(), offer.to.as_os_str()],
        )
    } else {
        replace_file(&offer.from, &offer.to)?;
        if cfg!(windows) {
            if let Err(error) = register_windows(&offer.to) {
                tracing::warn!("Installed, but the Start menu entry is missing: {error}");
            }
            crate::updater::relaunch_windows(pid, &offer.to)
        } else {
            if let Err(error) = register_linux(&offer.to) {
                tracing::warn!("Installed, but the launcher entry is missing: {error}");
            }
            crate::updater::relaunch_unix(
                "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec \"$2\"",
                &[pid.to_string().as_ref(), offer.to.as_os_str()],
            )
        }
    }
}

/// Copies `from` beside `to` and renames it over, so a failed copy leaves `to` as it was.
fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    let incoming = to.with_extension("install");
    let folder = to.parent().unwrap_or(to);
    fs::copy(from, &incoming).map_err(|error| unwritable(folder, &error))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&incoming, fs::Permissions::from_mode(0o755))
            .map_err(|error| unwritable(folder, &error))?;
    }
    if cfg!(windows) && to.exists() {
        // A running copy can't be overwritten on Windows, but it can be renamed aside.
        let old = to.with_extension("exe.old");
        let _ = fs::remove_file(&old);
        if let Err(error) = fs::rename(to, &old) {
            let _ = fs::remove_file(&incoming);
            return Err(format!(
                "The installed Flexspeak can't be replaced: {}. Quit it first.",
                file_words::why(&error)
            ));
        }
    }
    fs::rename(&incoming, to).map_err(|error| {
        let _ = fs::remove_file(&incoming);
        unwritable(folder, &error)
    })
}

/// Copies the bundle with `ditto`, checks it, and swaps it in for any older installed copy.
fn install_app(offer: &Offer, parent: &Path) -> Result<(), String> {
    let incoming = parent.join(".Flexspeak-install.app");
    let old = parent.join(format!(".Flexspeak-replaced-{}.app", std::process::id()));
    let _ = fs::remove_dir_all(&incoming);
    crate::updater::run(
        Command::new("/usr/bin/ditto")
            .arg(&offer.from)
            .arg(&incoming),
        &format!("Flexspeak can't write to {}.", parent.display()),
    )?;
    // The user already opened this build; the installed copy shouldn't be translocated again.
    let _ = Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&incoming)
        .status();
    if let Err(error) = crate::updater::verify_app(&incoming) {
        let _ = fs::remove_dir_all(&incoming);
        return Err(error);
    }
    let replacing = offer.to.exists();
    if replacing && let Err(error) = fs::rename(&offer.to, &old) {
        let _ = fs::remove_dir_all(&incoming);
        return Err(unwritable(parent, &error));
    }
    if let Err(error) = fs::rename(&incoming, &offer.to) {
        if replacing {
            let _ = fs::rename(&old, &offer.to);
        }
        let _ = fs::remove_dir_all(&incoming);
        return Err(unwritable(parent, &error));
    }
    if replacing {
        let _ = fs::remove_dir_all(&old);
    }
    Ok(())
}

/// The Start menu shortcut and the Installed apps entry, through Windows PowerShell. Paths
/// travel in environment variables, so no quoting can break the script.
fn register_windows(exe: &Path) -> Result<(), String> {
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$exe = $env:FLEXSPEAK_EXE
$programs = [Environment]::GetFolderPath('Programs')
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut((Join-Path $programs 'Flexspeak.lnk'))
$link.TargetPath = $exe
$link.WorkingDirectory = Split-Path $exe
$link.IconLocation = "$exe,0"
$link.Save()
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Flexspeak'
New-Item -Path $key -Force | Out-Null
$values = @{
  DisplayName = 'Flexspeak'
  DisplayIcon = "$exe,0"
  Publisher = 'Zirkumflex'
  InstallLocation = (Split-Path $exe)
  UninstallString = "`"$exe`" --uninstall"
  QuietUninstallString = "`"$exe`" --uninstall"
}
foreach ($name in $values.Keys) { New-ItemProperty -Path $key -Name $name -Value $values[$name] -PropertyType String -Force | Out-Null }
New-ItemProperty -Path $key -Name NoModify -Value 1 -PropertyType DWord -Force | Out-Null
New-ItemProperty -Path $key -Name NoRepair -Value 1 -PropertyType DWord -Force | Out-Null
"#;
    powershell(SCRIPT, &[("FLEXSPEAK_EXE", exe.as_os_str())])
}

/// Runs `script` in Windows PowerShell with `env` set, and this process's id in `FLEXSPEAK_PID`.
fn powershell(script: &str, env: &[(&str, &std::ffi::OsStr)]) -> Result<(), String> {
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .envs(env.iter().copied())
        .env("FLEXSPEAK_PID", std::process::id().to_string());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    crate::updater::run(&mut command, "PowerShell failed.")
}

/// A launcher entry for desktops that follow the XDG layout.
fn register_linux(exe: &Path) -> Result<(), String> {
    let home = Places::current().home.ok_or("No home directory")?;
    let applications = home.join(".local/share/applications");
    fs::create_dir_all(&applications).map_err(|error| error.to_string())?;
    fs::write(applications.join("flexspeak.desktop"), desktop_entry(exe))
        .map_err(|error| error.to_string())
}

pub fn desktop_entry(exe: &Path) -> String {
    // Spaces in a path need quoting in Exec; quotes and backslashes are escaped inside.
    let path = exe
        .display()
        .to_string()
        .replace('\\', "\\\\\\\\")
        .replace('"', "\\\\\"");
    format!(
        "[Desktop Entry]\nType=Application\nName=Flexspeak\nComment=TeamSpeak voice client\nExec=\"{path}\"\nIcon=flexspeak\nTerminal=false\nCategories=Network;Chat;AudioVideo;\nStartupWMClass=flexspeak\n"
    )
}

/// What `--uninstall` deletes on Windows: the installed copy's folder, which may not be the
/// running copy's. A copy run from Downloads must never delete the folder it sits in.
#[derive(Debug, PartialEq, Eq)]
struct Removal {
    /// `%LOCALAPPDATA%\Programs\Flexspeak`.
    folder: PathBuf,
    /// The installed copy is the one running, so its files can go only once this process exits.
    wait: bool,
}

fn removal(exe: &Path, places: &Places) -> Option<Removal> {
    let installed = windows_copy(places)?;
    Some(Removal {
        folder: installed.parent()?.to_path_buf(),
        wait: plan("windows", exe, places).is_none(),
    })
}

/// Only the files Flexspeak puts there are deleted (the updater's `.new` and `.old`, the
/// installer's `.install`), and the folder only when that leaves it empty. A copy still running
/// from there, usually in the notification area, is ended first: Windows keeps the file of a
/// running program. Its Start with Windows entry goes too, unless it opens another copy. The
/// cleanup gets the folder through the environment and its script as -EncodedCommand, so no
/// path or quote can change what it runs.
pub(crate) const UNINSTALL: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
Remove-Item -Path (Join-Path ([Environment]::GetFolderPath('Programs')) 'Flexspeak.lnk') -Force
Remove-Item -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Flexspeak' -Recurse -Force
Remove-Item -Path 'HKCU:\Software\Classes\AppUserModelId\io.venator.flexspeak' -Recurse -Force
Remove-Item -Path 'HKCU:\Software\Classes\flexspeak-notice' -Recurse -Force
if ($env:FLEXSPEAK_FOLDER) {
  $startup = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
  $entry = (Get-ItemProperty -Path $startup -Name 'Flexspeak').Flexspeak
  if ($entry -like ('"' + [WildcardPattern]::Escape($env:FLEXSPEAK_FOLDER) + '\*')) {
    Remove-ItemProperty -Path $startup -Name 'Flexspeak' -Force
    Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run' -Name 'Flexspeak' -Force
  }
  $cleanup = {
    $ErrorActionPreference = 'SilentlyContinue'
    if ($env:FLEXSPEAK_WAIT -eq '1') { Wait-Process -Id $env:FLEXSPEAK_PID }
    $installed = Join-Path $env:FLEXSPEAK_FOLDER 'Flexspeak.exe'
    Get-Process -Name 'Flexspeak' | Where-Object { $_.Path -eq $installed } | ForEach-Object {
      $_.Kill()
      [void]$_.WaitForExit(10000)
    }
    foreach ($name in 'Flexspeak.exe', 'Flexspeak.exe.old', 'Flexspeak.exe.new', 'Flexspeak.install') {
      Remove-Item -LiteralPath (Join-Path $env:FLEXSPEAK_FOLDER $name) -Force
    }
    try { [IO.Directory]::Delete($env:FLEXSPEAK_FOLDER) } catch {}
  }
  $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($cleanup.ToString()))
  Start-Process -WindowStyle Hidden -FilePath powershell.exe -ArgumentList @('-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded)
}
"#;

/// `--uninstall`, as Windows' Installed apps runs it: removes the shortcut and the entry, then
/// the installed copy's files once this process has exited, and its folder if nothing else is
/// left in it. Run from another copy (one still in Downloads, say), it removes the installed
/// copy the same way and leaves the running one where it is. Settings and the identity stay.
pub fn uninstall() -> anyhow::Result<()> {
    if !cfg!(windows) {
        anyhow::bail!(
            "Uninstall Flexspeak with your package manager, or delete the app; settings stay."
        );
    }
    let exe = std::env::current_exe()?;
    let removal = removal(&exe, &Places::current());
    let (folder, wait) = match &removal {
        Some(removal) => (
            removal.folder.as_os_str(),
            if removal.wait { "1" } else { "0" },
        ),
        None => (std::ffi::OsStr::new(""), "0"),
    };
    powershell(
        UNINSTALL,
        &[
            ("FLEXSPEAK_FOLDER", folder),
            ("FLEXSPEAK_WAIT", wait.as_ref()),
        ],
    )
    .map_err(anyhow::Error::msg)?;
    match removal {
        Some(Removal { wait: false, .. }) => println!(
            "The installed Flexspeak was removed. This copy at {} was left as it is; delete it \
             yourself if you no longer need it. Your settings and identity were kept.",
            exe.display()
        ),
        _ => println!("Flexspeak was removed. Your settings and identity were kept."),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places() -> Places {
        Places {
            home: Some(PathBuf::from("/Users/alex")),
            local_data: Some(PathBuf::from(r"C:\Users\alex\AppData\Local")),
            applications_writable: true,
        }
    }

    #[test]
    fn windows_installs_per_user_and_recognises_its_copy_in_any_case() {
        let installed = PathBuf::from(r"C:\Users\alex\AppData\Local")
            .join("Programs")
            .join("Flexspeak")
            .join("Flexspeak.exe");
        let downloaded = PathBuf::from(r"C:\Users\alex\Downloads\Flexspeak.exe");
        let offer = plan("windows", &downloaded, &places()).unwrap();
        assert_eq!(offer.to, installed);
        assert_eq!(offer.from, downloaded);
        assert!(plan("windows", &installed, &places()).is_none());
        let shouting = PathBuf::from(installed.to_string_lossy().to_uppercase());
        assert!(plan("windows", &shouting, &places()).is_none());
    }

    #[test]
    fn uninstalling_from_downloads_removes_the_installed_copy_and_never_the_downloads_folder() {
        let folder = PathBuf::from(r"C:\Users\alex\AppData\Local")
            .join("Programs")
            .join("Flexspeak");
        let installed = folder.join("Flexspeak.exe");
        assert_eq!(
            removal(&installed, &places()),
            Some(Removal {
                folder: folder.clone(),
                wait: true
            })
        );
        let downloaded = PathBuf::from(r"C:\Users\alex\Downloads\Flexspeak.exe");
        assert_eq!(
            removal(&downloaded, &places()),
            Some(Removal {
                folder,
                wait: false
            })
        );
        let unknown = Places {
            local_data: None,
            ..places()
        };
        assert_eq!(removal(&downloaded, &unknown), None);
    }

    #[test]
    fn macos_installs_apps_outside_applications_and_falls_back_to_the_home_folder() {
        let exe = |bundle: &str| PathBuf::from(bundle).join("Contents/MacOS/flexspeak");
        assert!(plan("macos", &exe("/Applications/Flexspeak.app"), &places()).is_none());
        assert!(
            plan(
                "macos",
                &exe("/Users/alex/Applications/Flexspeak.app"),
                &places()
            )
            .is_none()
        );
        let mounted = plan("macos", &exe("/Volumes/Flexspeak/Flexspeak.app"), &places()).unwrap();
        assert_eq!(
            mounted.from,
            PathBuf::from("/Volumes/Flexspeak/Flexspeak.app")
        );
        assert_eq!(mounted.to, PathBuf::from("/Applications/Flexspeak.app"));
        let translocated = exe("/private/var/folders/x/AppTranslocation/ABC/d/Flexspeak.app");
        assert!(plan("macos", &translocated, &places()).is_some());
        let locked = Places {
            applications_writable: false,
            ..places()
        };
        let offer = plan(
            "macos",
            &exe("/Users/alex/Downloads/Flexspeak.app"),
            &locked,
        )
        .unwrap();
        assert_eq!(
            offer.to,
            PathBuf::from("/Users/alex/Applications/Flexspeak.app")
        );
        assert!(plan("macos", Path::new("/tmp/flexspeak"), &places()).is_none());
    }

    #[test]
    fn linux_leaves_packages_alone_and_installs_tarballs_for_the_user() {
        assert!(plan("linux", Path::new("/usr/bin/flexspeak"), &places()).is_none());
        assert!(plan("linux", Path::new("/opt/flexspeak/flexspeak"), &places()).is_none());
        let offer = plan(
            "linux",
            Path::new("/Users/alex/Downloads/flexspeak"),
            &places(),
        )
        .unwrap();
        assert_eq!(offer.to, PathBuf::from("/Users/alex/.local/bin/flexspeak"));
        assert!(plan("linux", &offer.to, &places()).is_none());
    }

    #[test]
    fn the_launcher_entry_quotes_its_path() {
        let entry = desktop_entry(Path::new("/home/a b/.local/bin/flexspeak"));
        assert!(entry.contains("Exec=\"/home/a b/.local/bin/flexspeak\"\n"));
        assert!(entry.starts_with("[Desktop Entry]\n"));
    }

    #[test]
    fn replacing_keeps_the_old_file_until_the_copy_is_complete() {
        let dir = std::env::temp_dir().join(format!("flexspeak-install-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("download"), dir.join("installed"));
        fs::write(&from, b"new").unwrap();
        fs::write(&to, b"old").unwrap();
        replace_file(&from, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"new");
        assert!(replace_file(&dir.join("missing"), &to).is_err());
        assert_eq!(
            fs::read(&to).unwrap(),
            b"new",
            "A failed copy changes nothing"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
