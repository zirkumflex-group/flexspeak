# Installing, updates and releases

Every push to `main` builds a release, unless it changes only documentation or tooling. Packages are on the [releases page](https://github.com/zirkumflex-group/flexspeak/releases/latest).

`.github/platforms.json` says which platforms are built (see [Platforms](#platforms)). While one is off, new releases have no package for it and installed copies there see no update.

## Install

### Windows (x64)

Open `Flexspeak-windows-x64.exe`, or extract `Flexspeak-windows-x64.zip` and open `Flexspeak.exe`. The ZIP also has a settings template, build metadata and the dependency notices. The packages are not Authenticode-signed, so Windows may warn you.

### macOS (Apple Silicon, 14.2 or later)

Open the DMG and drag Flexspeak into Applications. The app is ad-hoc signed and not notarized, so macOS may ask for approval in Privacy & Security.

With access to the private Homebrew tap, install [GitHub CLI](https://cli.github.com) and run:

```sh
gh auth login
gh auth setup-git
brew tap zirkumflex-group/flexspeak
brew install --cask zirkumflex-group/flexspeak/flexspeak
```

To update, close the app and run:

```sh
brew update
brew upgrade --cask zirkumflex-group/flexspeak/flexspeak
```

Uninstalling the cask keeps your settings and identity.

### Linux (x86_64)

On Arch or Omarchy:

```sh
sudo pacman -U ./Flexspeak-linux-x64.pkg.tar.zst
```

Install a newer package the same way, and remove it with `sudo pacman -R flexspeak`. It is in no repository, so `pacman -Syu` doesn't update it.

Elsewhere, use `Flexspeak-linux-x64.tar.gz`. It needs glibc 2.39 or newer, ALSA, Wayland or X11, xkbcommon and a working graphics driver. Global shortcuts need X11.

## Installing from a download

A copy that runs from a temporary place, such as Downloads, offers to install itself, so that updates replace a copy that stays put. **Install & Reopen** copies and reopens it; **Not Now** asks again at the next launch, unless you tick **Don't ask again**. **Settings → General → Install Flexspeak** does it later. Settings and identity stay in the per-user data folder either way.

| Platform | Installed copy | Also |
| --- | --- | --- |
| Windows | `%LOCALAPPDATA%\Programs\Flexspeak\Flexspeak.exe`, no administrator rights | A Start menu shortcut and an entry in Installed apps. Uninstall runs `Flexspeak.exe --uninstall`, which removes the program and its Start with Windows entry and keeps settings |
| macOS | `/Applications/Flexspeak.app`, or `~/Applications` if that isn't writable | Checked with `codesign`; the download quarantine is removed |
| Linux tarball | `~/.local/bin/flexspeak` | A launcher entry in `~/.local/share/applications` |

Homebrew installs, the Arch package and development builds never offer this.

## In-app updates

The app hears of a release within seconds through the [update mirror](../infra/mirror/README.md), then checks GitHub. It also checks five seconds after launch and every six hours. An update is the release GitHub marks **latest**, if its version and build number are higher than the running build's. Local `cargo` builds have no build number and never update.

GitHub allows 60 anonymous API requests an hour per network. Past that, the app reads the release from GitHub's website, without its notes. If GitHub can't be reached, **Settings → General** shows why.

With **Download updates automatically** on (the default), the download runs in the background and a notice offers **Restart**. With it off, the notice offers **Download** first. Installing always waits for **Restart**.

| Installation | Package | On Restart |
| --- | --- | --- |
| Windows | `Flexspeak-windows-x64.zip` | The running `.exe` is renamed to `.exe.old`, the new one takes its name and starts once the old process exits. The next launch removes `.old` |
| macOS | `Flexspeak-macos-arm64.dmg` | The app's signature and bundle ID are checked, then it is swapped in, and rolled back if that fails. A translocated app must be moved to Applications first |
| Arch package | `Flexspeak-linux-x64.pkg.tar.zst` | `pkexec pacman -U --noconfirm`, then relaunch |
| Linux tarball | `Flexspeak-linux-x64.tar.gz` | The new program replaces the running one, then relaunch |

**Integrity.** The release and its checksums always come from GitHub. The file comes from the mirror first, and from GitHub when the mirror is missing it or sends something else. Every download must match `SHA256SUMS.txt` and GitHub's own digest where there is one, or it is discarded. This checks integrity; it is not code signing.

**Environment.** `FLEXSPEAK_UPDATE_MIRROR` names another mirror, or none when empty. `FLEXSPEAK_UPDATES_DIR` moves the download folder.

### Back where you were

Before an update restart, the app writes `resume.json` beside `settings.json`: readable by you alone, deleted when read, ignored after ten minutes. The new build returns to the same page, server and channel, restores mute and deafen, and reopens the streams you watched. Streams whose streamer let you in by hand stay closed. **Restart** asks first while a chat file is being sent or downloaded, because the transfer would stop.

With **Settings → Streaming → Share again by itself** on (the default), your shares go live again in the channel they ran in, with the same source, access, quality and sound. This also applies after a [lost connection](error-handling.md#lost-connections).

- Nothing else is ever shown instead. A closed window or unplugged screen doesn't come back, and a notice says so. A minimized window is waited for.
- If the sound's output is gone, the share continues without sound.
- The app gives up two minutes after Restart, or earlier if you leave the channel, start or stop a share there, or switch the setting off.
- People let into a private share must ask again.
- On macOS only cameras and a quick share's game window come back, since the system's picker asks each time.

## Platforms

`.github/platforms.json` lists every platform as `true` or `false`. It applies to pull request checks and releases. At least one of Windows, macOS and Linux must be on. Runners, caches and packages are in `PLATFORMS` in `scripts/release.py`.

- A platform that is off is not compiled anywhere, so its code can drift. Before turning it on, run the **Checks** workflow with **Also check the platforms .github/platforms.json turns off** ticked, and fix what fails in the same pull request.
- `ios` only controls the **iOS** workflow; no release carries the iPhone app. To build it while it is off, run that workflow with **Also build it while .github/platforms.json turns it off** ticked.
- With macOS off, the Homebrew cask stays on its last build.

## Automation

**Pull requests**

- Clippy and tests run on every platform that is on. `Checks passed`, `Backend passed` and `Description passed` are required, for documentation too.
- The release is compiled beside the checks and kept for seven days, named after the files it was built from. This needs the [self-hosted runner](../.github/runner/README.md).
- Pull request code gets a read-only token and no publishing secret. Workflows of forks need approval.

**After the merge**

- If `main` has exactly the files the pull request's checks built, one short job writes the build number and changelog into that program, packs and publishes it. It accepts only a program from the merged pull request's last passing run, started by a trusted maintainer.
- Otherwise the release is built after the merge. The tests run once more, unless they already passed on the same files.
- The checks also run again on `main`. They don't hold up the release; they save the build caches and catch merges that only break together.
- A newer push cancels an unfinished build that isn't publishing yet. Its changes and notes are then in the next build.

**Publishing**

- Tags are `v<version>-build.<N>`. `N` is the `Release` workflow's run number: renaming or recreating `release.yml` would restart it at 1 and break updates, so keep the file in place.
- All packages upload to a draft that is published once complete, with SHA-256 checksums. "Latest" and the Homebrew tap never move back to a lower build.
- Publishing runs only on `main`, in the `release` environment, which holds the tap's deploy key.
- Build number and notes go into a 256 KB space the program carries for them (`apps/desktop/src/stamp.rs`). When it is full, the oldest entries are left out with a warning until they are moved into `CHANGELOG.md`.
- Opus is built with a pinned version, checksum and options (`scripts/opus.json`). The build fails if the program contains another copy of it.

**What releases nothing:** `docs/`, Markdown, the other workflows, `scripts/ship.py` and the script tests. The exceptions are files a release carries: `README.md`, `docs/releases.md` (the tap's README), `apps/desktop/CHANGELOG.md` and `apps/desktop/assets/webrtc/LICENSE.md`. List a new one in `release.yml`.

A manual run of `Release` from `main` publishes. From another branch it only builds the packages and keeps them for seven days.

## Building packages locally

```sh
python scripts/release.py build
python3 -m unittest discover -s scripts -p 'test_*.py'
actionlint
```

- **macOS** needs dmgbuild in a virtual environment (`pip install --require-hashes -r scripts/dmg-requirements.txt`), with `FLEXSPEAK_DMGBUILD` pointing at its `bin/dmgbuild`. Regenerate the DMG background with `swift scripts/dmg-background.swift`. After changing the Icon Composer icon, regenerate `Flexspeak.icns` as `scripts/render-icns.swift` describes.
- **Linux** needs Docker and `desktop-file-validate`.

A packaged build is no substitute for a voice test between two clients.
