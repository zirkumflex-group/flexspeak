"""Build native release packages and generate the Homebrew cask."""

from concurrent.futures import ThreadPoolExecutor
import ctypes
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
from string import Template
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent.parent
# The desktop app, the only thing a release packages (paths below spell it out, so
# test_release.py can read which shipped files they are).
APP = ROOT / "apps/desktop"
OUTPUT = ROOT / "dist/releases"
# A Windows release before it has a number: what a pull request's checks compile and hand over
# (ci.yml), to be finished once the change is on main (scripts/publish.py).
PREBUILT = ROOT / "dist/prebuilt"
# The empty space in the program for its build number and notes (apps/desktop/src/stamp.rs).
STAMP_MARK = b"flexspeak release stamp, v1 ->\0\0"
STAMP_ROOM = 256 * 1024
# In its own file so CI can key the Opus cache on it alone.
OPUS = json.loads((ROOT / "scripts/opus.json").read_text(encoding="utf-8"))
OPUS_VERSION = OPUS["version"]
OPUS_SHA256 = OPUS["sha256"]
# The Arch packaging container, by digest so a new image can't change a release silently.
ARCH_IMAGE = "archlinux:base-devel@sha256:2de80105abb49f813a85393c6758a4334deb6bcec4a2411bd2f059c0bee6ee4c"
# Every platform Flexspeak builds for: its runner, the cache its checks save, and the packages
# a release carries for it. Which of them PRs check and releases build is the switch file.
PLATFORMS = {
    # First: the release's safety-net test runs on the first enabled platform, and Linux is
    # the quickest runner.
    "linux": {"os": "ubuntu-24.04", "platform": "linux-x64", "cache": "linux-checks",
              "packages": ["Flexspeak-linux-x64.tar.gz", "Flexspeak-linux-x64.pkg.tar.zst"]},
    "windows": {"os": "windows-2022", "platform": "windows-x64", "cache": "windows-checks",
                "packages": ["Flexspeak-windows-x64.exe", "Flexspeak-windows-x64.zip"]},
    # macOS 26 for its Xcode: the Liquid Glass icon only compiles there (Xcode 26 crashes on it
    # under 15), and a cache from another image holds that image's Xcode paths and won't link.
    "macos": {"os": "macos-26", "platform": "macos-arm64", "cache": "macos-26-checks",
              "packages": ["Flexspeak-macos-arm64.dmg"]},
}
SWITCHES = ROOT / ".github/platforms.json"
# On the switch file too, but no platform above: ios.yml only checks that the iPhone app builds,
# and no release carries it.
IPHONE = "ios"
# How a Windows release compiles the app's own crate, which is nearly all there is to compile: in
# more parts at once, and without the pass that afterwards optimizes across these parts. That pass
# took 19 of 51 seconds and a third of the CPU time (2026-12-25). Without it the tests' audio and
# drawing code runs 2% slower, all but the leveler, which is a crate of its own for that reason.
# The other crates aren't touched, so nothing of theirs has to be compiled again.
APP_FLAGS = ["-C", "lto=off", "-C", "codegen-units=48"]
# What a pull request says when people using the app see nothing of it.
NO_CHANGE = "No app change."


def run(*args, **kwargs):
    return subprocess.run([str(arg) for arg in args], check=True, cwd=ROOT, **kwargs)


def target():
    """The one target this runner builds. Fetching, license notices and the build all use
    it, so nothing needs another platform's crates."""
    if os.name == "nt":
        return "x86_64-pc-windows-msvc"
    if sys.platform == "darwin":
        return "aarch64-apple-darwin"
    return "x86_64-unknown-linux-gnu"


def fetch(env=None):
    """Downloads every crate and git dependency the build needs, before anything else runs
    Cargo. `build()` runs `cargo metadata` and `cargo build` side by side; if either had to
    fetch, it would hold Cargo's package lock while the other waits."""
    run("cargo", "fetch", "--locked", "--target", target(), env=env)


def sha256(path):
    with Path(path).open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def note_lines(body):
    """The changelog lines of a pull request description or a commit body, as (section, text).
    They come first: a heading or an HTML tag ends them, so a description that quotes a
    `Fixed:` further down, as Dependabot's do, adds nothing to the app's changelog."""
    found = []
    for line in body.splitlines():
        if line.lstrip().startswith(("#", "<")):
            break
        match = re.fullmatch(r"\s*(?:[-*]\s*)?(New|Fixed|Changed):\s+(.+?)\s*", line, re.I)
        if match:
            found.append((match[1].capitalize(), match[2]))
    return found


def says_no_change(body):
    """Whether a description says on a line of its own that people using the app see nothing."""
    return any(line.strip() == NO_CHANGE for line in body.splitlines())


def release_notes(message, earlier=()):
    """Release notes from a commit message: its `New:`, `Fixed:` and `Changed:` lines, or the
    subject under Changed when it has none. The app reads these sections. `earlier` holds
    the messages of older commits the same build carries; only their lines are added."""
    subject, _, body = message.partition("\n")
    sections = {"New": [], "Fixed": [], "Changed": []}

    def collect(text):
        for section, line in note_lines(text):
            if line not in sections[section]:
                sections[section].append(line)

    collect(body)
    if not any(sections.values()) and not says_no_change(body):
        sections["Changed"].append(re.sub(r"\s*\(#\d+\)$", "", subject).strip())
    for other in earlier:
        collect(other.partition("\n")[2])
    if not any(sections.values()):
        # Every release says something, or the app has nothing to show for it.
        sections["Changed"].append("Upkeep behind the scenes. Nothing looks or works differently.")
    return (
        "\n\n".join(
            f"## {name}\n\n" + "\n".join(f"- {item}" for item in items)
            for name, items in sections.items()
            if items
        )
        + "\n"
    )


def notes(commit, output, number=None):
    """The GitHub release's notes. With the build `number`, they also carry the lines of
    earlier commits no release has, as the changelog does."""
    earlier = ()
    if number is not None:
        released = released_before(number)
        if released:
            earlier = unreleased(released[max(released)])
    output.write_text(release_notes(commit.read_text(encoding="utf-8"), earlier), encoding="utf-8")


def git_output(*args, **kwargs):
    return run("git", *args, capture_output=True, text=True, encoding="utf-8", **kwargs).stdout


def released_before(number):
    """The release tags of builds before `number`, by build number."""
    tags = {}
    for tag in git_output("tag", "--list", "v*-build.*").split():
        built = int(tag.rsplit(".", 1)[1])
        if built < number:
            tags[built] = tag
    return tags


def unreleased(last):
    """The messages of the commits between the release tagged `last` and HEAD, HEAD left out.

    A newer push cancels the build before it, and a build can fail, so those commits get no
    release of their own: the build at HEAD carries them, and lists their lines."""
    log = git_output("log", "--first-parent", "--skip=1", "--format=%B%x00", f"{last}..HEAD")
    return [message.strip() for message in log.split("\0") if message.strip()]


def changelog(version, number, path=None):
    """The entries of this build and of any released build CHANGELOG.md doesn't have, newest
    first, for the program to show above the ones compiled into it.

    The push before this one may have no release yet, or never get one: a newer push
    cancels its build, and a build can fail. This build carries those commits
    all the same, so their changelog lines go into its own entry."""
    path = path or APP / "CHANGELOG.md"
    text = path.read_text(encoding="utf-8")
    newest = max(map(int, re.findall(r"^# v\S+-build\.(\d+) · ", text, re.M)), default=0)
    missing = [("HEAD", f"v{version}-build.{number}", number)] if number > newest else []
    released = released_before(number)
    missing += [(tag, tag, built) for built, tag in released.items() if built > newest]
    if not missing:
        return []
    missing.sort(key=lambda entry: entry[2], reverse=True)
    # All of them in one call: Windows took 8 seconds of every release to start git for each.
    # Two tags can sit on one commit, which git then lists once, so this goes by commit. The
    # list goes in through stdin, because Windows limits how long a command can be.
    refs = [ref for ref, _, _ in missing]
    commits = dict(zip(refs, git_output("cat-file", "--batch-check=%(objectname)",
                                        input="".join(f"{ref}^{{commit}}\n" for ref in refs)).split()))
    log = git_output("log", "--no-walk=unsorted", "--stdin", "--format=%H%n%cs%n%B%x00",
                     input="".join(f"{commit}\n" for commit in dict.fromkeys(commits.values())))
    described = {}
    for record in filter(None, (record.lstrip("\n") for record in log.split("\0"))):
        commit, date, message = record.split("\n", 2)
        described[commit] = date, message
    entries = []
    for ref, tag, _ in missing:
        date, message = described[commits[ref]]
        earlier = unreleased(released[max(released)]) if ref == "HEAD" and released else ()
        entries.append(f"# {tag} · {date}\n\n{release_notes(message, earlier)}\n")
    return entries


def stamp(program, number, entries=()):
    """Writes the build number, and the changelog entries the program doesn't have, into the space
    it carries for them. Nothing else in it changes. Entries that don't fit are left out, oldest
    first; moving some into CHANGELOG.md makes room again."""
    data = bytearray(Path(program).read_bytes())
    at = data.find(STAMP_MARK)
    space = slice(at + len(STAMP_MARK), at + STAMP_ROOM)
    if at < 0 or data.find(STAMP_MARK, at + 1) >= 0 or data[space].strip(b"\0") or len(data) < space.stop:
        raise ValueError(f"{Path(program).name} doesn't have exactly one empty space for its build number")
    entries, listed = list(entries), len(entries)
    while len(text := f"{number}\n{''.join(entries)}".encode()) > STAMP_ROOM - len(STAMP_MARK) - 4:
        entries.pop()
    if len(entries) < listed:
        print(f"::warning::No room for the oldest {listed - len(entries)} changelog entries. Move some into "
              "apps/desktop/CHANGELOG.md.")
    data[space] = (len(text).to_bytes(4, "little") + text).ljust(space.stop - space.start, b"\0")
    Path(program).write_bytes(data)


def check_stamp(program):
    """Whether a program on this computer shows what `stamp` wrote into a copy of it. Where the
    compiler put the space, and whether it still reads it, is seen nowhere else."""
    with tempfile.TemporaryDirectory() as directory:
        copy = Path(directory, Path(program).name)
        shutil.copy2(program, copy)
        stamp(copy, 987654, ["# v0.1.0-build.987654 · 2026-01-01\n\n## New\n\n- A test\n\n"])
        said = run(copy, "--version", capture_output=True, encoding="utf-8").stdout
    if "build 987654\n" not in said or "Changes up to build 987654\n" not in said:
        raise ValueError(f"The program doesn't show the build number written into it, but: {said!r}")


def download(url, destination, attempts=5):
    """Fetch through a temporary name, so an interrupted download is never mistaken for
    the finished file, and retry the transient TLS resets hosted runners see."""
    partial = destination.with_name(destination.name + ".part")
    for attempt in range(1, attempts + 1):
        try:
            urllib.request.urlretrieve(url, partial)
            partial.replace(destination)
            return
        except OSError as error:
            partial.unlink(missing_ok=True)
            if attempt == attempts:
                raise
            print(f"Download failed ({error}); retrying {url}", file=sys.stderr)
            time.sleep(5 * attempt)


def build_opus(env):
    # CI points this outside target/ so it can be cached apart from Cargo's artifacts.
    work = Path(env.get("FLEXSPEAK_OPUS_DIR") or ROOT / "target/release-opus")
    work.mkdir(parents=True, exist_ok=True)
    archive = work / f"opus-{OPUS_VERSION}.tar.gz"
    if not archive.exists():
        download(f"https://downloads.xiph.org/releases/opus/{archive.name}", archive)
    if sha256(archive) != OPUS_SHA256:
        raise ValueError("Opus source checksum mismatch")
    source = work / f"opus-{OPUS_VERSION}"
    if not source.exists():
        with tarfile.open(archive) as file:
            file.extractall(work, filter="data")
    install = work / "install"
    options = []
    if os.name == "nt":
        options = ["-G", "Visual Studio 17 2022", "-A", "x64"]
    elif sys.platform == "darwin":
        options = ["-DCMAKE_OSX_DEPLOYMENT_TARGET=14.2"]
    # What goes into Opus stands beside its version: CI's cache goes by that file, and would
    # keep handing out a build made with other options, for every release to build again.
    options += ["-DCMAKE_BUILD_TYPE=Release", f"-DCMAKE_INSTALL_PREFIX={install}",
                "-DBUILD_SHARED_LIBS=OFF", "-DOPUS_STATIC_RUNTIME=ON",
                "-DOPUS_BUILD_TESTING=OFF", "-DOPUS_BUILD_PROGRAMS=OFF", *OPUS["options"]]
    stamp = install / "flexspeak-build.json"
    settings = json.dumps({"version": OPUS_VERSION, "options": options})
    if not stamp.is_file() or stamp.read_text(encoding="utf-8") != settings:
        shutil.rmtree(install, ignore_errors=True)
        # Kept between jobs too, and CMake refuses one it made from another version's sources.
        shutil.rmtree(work / "build", ignore_errors=True)
        run("cmake", "-S", source, "-B", work / "build", *options, env=env)
        run("cmake", "--build", work / "build", "--config", "Release", "--parallel", "3", env=env)
        run("cmake", "--install", work / "build", "--config", "Release", env=env)
        stamp.write_text(settings, encoding="utf-8")
    env.update(OPUS_NO_PKG="1", OPUS_LIB_DIR=str(install))
    return source


def check_opus(executable):
    """WebRTC has an Opus of its own, without the neural concealment. Which of the two the
    linker took (`apps/desktop/build.rs`) shows nowhere else, only in how lost packets sound."""
    if f"libopus {OPUS_VERSION}\0".encode() not in Path(executable).read_bytes():
        raise ValueError(f"The program doesn't contain Opus {OPUS_VERSION}, but another one")


def write_notices(destination, opus_source):
    # Offline and for this platform only: `fetch()` has the crates, and the notices cover
    # what this package contains. Cargo's errors go to the log instead of being swallowed.
    metadata = json.loads(run("cargo", "metadata", "--locked", "--offline", "--format-version=1",
                              "--filter-platform", target(),
                              stdout=subprocess.PIPE, encoding="utf-8").stdout)
    with destination.open("w", encoding="utf-8") as output:
        output.write("Dependency license notices\n")
        for package in sorted(metadata["packages"], key=lambda item: (item["name"], item["version"])):
            if Path(package["manifest_path"]).resolve() == (APP / "Cargo.toml").resolve():
                continue
            directory = Path(package["manifest_path"]).parent
            files = {path for path in directory.rglob("*") if path.is_file()
                     and path.name.upper().startswith(("LICENSE", "COPYING", "NOTICE"))}
            if package.get("license_file"):
                files.add(directory / package["license_file"])
            # Git workspace crates sometimes keep their license at the workspace root.
            if not files:
                for parent in list(directory.parents)[:3]:
                    files.update(path for path in parent.glob("*") if path.is_file()
                                 and path.name.upper().startswith(("LICENSE", "COPYING", "NOTICE")))
                    if files:
                        break
            output.write(f"\n--- {package['name']} {package['version']} ---\n")
            output.write(f"License: {package.get('license')}\nSource: {package.get('repository')}\n")
            for path in sorted(files):
                output.write(f"\n{path.name}\n{path.read_text(encoding='utf-8', errors='replace')}\n")
        output.write(f"\n--- Native Opus {OPUS_VERSION} ---\n")
        # UTF-8 explicitly: Windows would read these as cp1252 and garble names and ©.
        output.write((opus_source / "COPYING").read_text(encoding="utf-8"))
        output.write("\n--- Lucide status icons ---\n")
        output.write((ROOT / "apps/desktop/assets/lucide/LICENSE").read_text(encoding="utf-8"))
        output.write("\n--- Native WebRTC ---\n")
        output.write((ROOT / "apps/desktop/assets/webrtc/LICENSE.md").read_text(encoding="utf-8"))
        output.write((ROOT / "apps/desktop/assets/webrtc/NOTICE.txt").read_text(encoding="utf-8"))


def package_linux(stage, version, number):
    archive = OUTPUT / "Flexspeak-linux-x64.tar.gz"
    with tarfile.open(archive, "w:gz") as file:
        for path in sorted(stage.iterdir()):
            file.add(path, arcname=path.name)
    work = ROOT / "target/arch-package"
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    shutil.copy2(archive, work)
    recipe = (ROOT / "scripts/PKGBUILD.in").read_text(encoding="utf-8")
    (work / "PKGBUILD").write_text(recipe.replace("@VERSION@", f"{version}.r{number}")
                                  .replace("@SHA256@", sha256(archive)), encoding="utf-8")
    # makepkg packages the already-built binary; it does not compile a second copy.
    run("docker", "run", "--rm", "--platform", "linux/amd64",
        "-e", f"PACKAGER_UID={os.getuid()}", "-v", f"{work}:/work",
        "-w", "/work", ARCH_IMAGE, "bash", "-euc", """
pacman -Syu --noconfirm
useradd --uid "$PACKAGER_UID" --create-home packager
chown -R packager:packager /work
runuser -u packager -- makepkg --nodeps --noconfirm
pacman -U --noconfirm /work/flexspeak-*.pkg.tar.zst
cmp /work/src/flexspeak /usr/bin/flexspeak
flexspeak --help
""")
    packages = list(work.glob("*.pkg.tar.zst"))
    if len(packages) != 1:
        raise ValueError("Expected exactly one Arch package")
    shutil.copy2(packages[0], OUTPUT / "Flexspeak-linux-x64.pkg.tar.zst")


def app_version():
    return tomllib.loads((APP / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]


def compile_app(stage, env):
    """Compiles the program and puts into `stage` what a package has beside it. Nothing here
    depends on the build number, the commit or the date, so a pull request's checks can do it
    for the release its merge will be. Gives the program's path."""
    opus_source = build_opus(env)
    if stage.exists():
        shutil.rmtree(stage)
    stage.mkdir(parents=True)
    shutil.copy2(APP / "settings.example.json", stage)
    shutil.copy2(ROOT / "README.md", stage)
    def output(*args):
        return run(*args, capture_output=True, encoding="utf-8").stdout.strip()

    info = {
        "version": app_version(), "platform": sys.platform, "architecture": platform.machine(),
        "opus": OPUS_VERSION, "rustc": output("rustc", "--version"),
    }
    if sys.platform == "darwin":
        # The runner image's default Xcode builds the app; record which one it was.
        info["xcode"] = output("xcodebuild", "-version").replace("\n", ", ")
    write_info(stage, info)
    fetch(env)
    # Collecting license files walks every dependency's source tree, which takes
    # most of a minute on Windows; do it while Cargo compiles. Both run offline now.
    with ThreadPoolExecutor(max_workers=1) as pool:
        notices = pool.submit(write_notices, stage / "THIRD-PARTY-LICENSES.txt", opus_source)
        if os.name == "nt":
            run("cargo", "rustc", "-p", "flexspeak", "--release", "--locked", "--target", target(), "--", *APP_FLAGS,
                env=env)
        elif sys.platform == "darwin":
            run("sh", "scripts/macos-app.sh", "release", env=env)
        else:
            run("cargo", "build", "--release", "--locked", env=env)
        notices.result()
    if sys.platform == "darwin":
        return ROOT / "dist/Flexspeak.app"  # checked once it has its files and its signature
    built = ROOT / env.get("CARGO_TARGET_DIR", "target")
    program = built / (f"{target()}/release/flexspeak.exe" if os.name == "nt" else "release/flexspeak")
    run(program, "--help")
    check_opus(program)
    check_stamp(program)
    return program


def write_info(stage, info):
    (stage / "BUILD-INFO.json").write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")


def compile_windows(stage, env):
    shutil.copy2(compile_app(stage, env), stage / "Flexspeak.exe")


def number_package(stage, program, number, commit, entries):
    """Makes what `compile_app` left this build: its number, commit and notes."""
    stamp(program, number, entries)
    info = json.loads((stage / "BUILD-INFO.json").read_text(encoding="utf-8"))
    write_info(stage, {"version": info.pop("version"), "build": number, "commit": commit, **info})


def pack_windows(stage):
    OUTPUT.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(OUTPUT / "Flexspeak-windows-x64.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(stage.iterdir()):
            archive.write(path, path.name)


def prebuild():
    """What a pull request's checks hand over to the release (see PREBUILT)."""
    if os.name != "nt":
        raise ValueError("Only the Windows package can be finished on another computer")
    # The checks run beside this on the same computer, and the merge waits for them alone. With
    # this behind them they take 65 seconds instead of 89, nearly as if they were by themselves,
    # and this takes as long as before (12 CPUs, 2026-12-25). What it starts gets its priority.
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.GetCurrentProcess.restype = ctypes.c_void_p
    kernel.SetPriorityClass.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    if not kernel.SetPriorityClass(kernel.GetCurrentProcess(), subprocess.BELOW_NORMAL_PRIORITY_CLASS):
        print(f"::warning::Compiling at normal priority: {ctypes.WinError(ctypes.get_last_error())}")
    compile_windows(PREBUILT, os.environ.copy())


def build():
    if sys.platform not in ("darwin", "win32", "linux"):
        raise ValueError("Release packaging needs a native macOS, Windows or Linux runner")
    if sys.platform == "darwin" and platform.machine() != "arm64":
        raise ValueError("macOS releases require an Apple Silicon runner")
    if sys.platform == "linux" and platform.machine() != "x86_64":
        raise ValueError("Linux releases require an x86_64 runner")
    env = os.environ.copy()
    version = app_version()
    number = int(env.get("GITHUB_RUN_NUMBER", "1"))
    entries = changelog(version, number) if "GITHUB_RUN_NUMBER" in env else []
    commit = env.get("GITHUB_SHA") or git_output("rev-parse", "HEAD").strip()
    if sys.platform == "darwin":
        # The numbers are for Info.plist (macos-app.sh); the program itself is stamped.
        env.update(MACOSX_DEPLOYMENT_TARGET="14.2", NATIVE_VOICE_APP_VERSION=version,
                   NATIVE_VOICE_BUILD_NUMBER=str(number))
    OUTPUT.mkdir(parents=True, exist_ok=True)
    stage = ROOT / "target/release-package"
    if os.name == "nt":
        compile_windows(stage, env)
        number_package(stage, stage / "Flexspeak.exe", number, commit, entries)
        pack_windows(stage)
        return
    built = compile_app(stage, env)
    if sys.platform == "darwin":
        app = stage / "Flexspeak.app"
        shutil.copytree(built, app)
        binary = app / "Contents/MacOS/flexspeak"
        # Before the signature, which covers the program and BUILD-INFO.json.
        number_package(stage, binary, number, commit, entries)
        resources = app / "Contents/Resources"
        # Build 16 shipped without an icon: CI's actool exited 0 but wrote nothing.
        if not (resources / "Flexspeak.icns").is_file():
            raise ValueError("Flexspeak.app has no Flexspeak.icns; Finder would show a blank icon")
        if not (resources / "Assets.car").is_file():
            raise ValueError("Flexspeak.app has no Assets.car; macOS 26 would lose the Liquid Glass icon")
        for name in ("THIRD-PARTY-LICENSES.txt", "BUILD-INFO.json", "README.md", "settings.example.json"):
            shutil.copy2(stage / name, resources)
        run("codesign", "--force", "--sign", "-", app)
        run("codesign", "--verify", "--strict", app)
        dependencies = run("otool", "-L", binary, capture_output=True, encoding="utf-8").stdout
        if any(path in dependencies for path in ("/opt/homebrew/", "/usr/local/")):
            raise ValueError("App links to a Homebrew library instead of being standalone")
        run(binary, "--help")
        if f"build {number}\n" not in run(binary, "--version", capture_output=True, encoding="utf-8").stdout:
            raise ValueError("The program doesn't show the build number written into it")
        check_opus(binary)
        dmg = OUTPUT / "Flexspeak-macos-arm64.dmg"
        # dmgbuild writes Finder's layout directly, including icon positions and the
        # background arrow, on CI as well as on Macs with a desktop session.
        run(os.environ.get("FLEXSPEAK_DMGBUILD", "dmgbuild"),
            "-s", ROOT / "scripts/dmg-settings.py", "-D", f"app={app}",
            "-D", f"background={APP / 'assets/installer/background.png'}", "Flexspeak", dmg)
        run("hdiutil", "verify", dmg)
    else:
        shutil.copy2(built, stage / "flexspeak")
        number_package(stage, stage / "flexspeak", number, commit, entries)
        shutil.copy2(ROOT / "scripts/flexspeak.desktop", stage)
        shutil.copy2(APP / "assets/icon/flexspeak.svg", stage)
        run("desktop-file-validate", stage / "flexspeak.desktop")
        package_linux(stage, version, number)


def cask(release, output, artifacts=OUTPUT):
    match = re.fullmatch(r"v(\d+\.\d+\.\d+)-build\.(\d+)", release["tag_name"])
    if not match:
        raise ValueError("Unexpected release tag")
    values = {"VERSION": f"{match[1]},{match[2]}", "TAG": release["tag_name"]}
    name = "Flexspeak-macos-arm64.dmg"
    assets = [asset for asset in release["assets"] if asset["name"] == name]
    if len(assets) != 1 or type(assets[0]["id"]) is not int or assets[0]["id"] <= 0:
        raise ValueError(f"Expected one uploaded asset: {name}")
    digest = sha256(artifacts / name)
    if assets[0].get("digest") != f"sha256:{digest}":
        raise ValueError(f"Uploaded asset checksum does not match: {name}")
    values.update(ARM_ID=assets[0]["id"], ARM_SHA=digest)
    rendered = Template((ROOT / "scripts/flexspeak.rb.in").read_text(encoding="utf-8")).substitute(values)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(rendered, encoding="utf-8")


def switches():
    """The switch file. A typo there fails loudly rather than dropping a platform."""
    known = [*PLATFORMS, IPHONE]
    switched = json.loads(SWITCHES.read_text(encoding="utf-8"))
    if (not isinstance(switched, dict) or set(switched) != set(known)
            or not all(type(on) is bool for on in switched.values())):
        raise ValueError(f"{SWITCHES.name} must set each of {', '.join(known)} to true or false")
    return switched


def enabled_platforms(everything=False):
    """The platforms a release is built for that the switch file turns on, in `PLATFORMS` order
    (all of them with `everything`)."""
    switched = switches()
    names = [name for name in PLATFORMS if everything or switched[name]]
    if not names:
        raise ValueError(f"{SWITCHES.name} turns every platform off")
    return names


def platform_outputs(everything=False, hosted=False, builds=False):
    """GitHub Actions job outputs: the matrix the checks and builds run, where the release's
    test runs, whether Homebrew gets a cask, and whether the iPhone app is built. `FLEXSPEAK_WINDOWS_RUNNER` names the
    self-hosted runner Windows moves to; the workflows set it only for trusted runs
    (.github/runner/README.md), and without it Windows stays on GitHub's runner. One of the
    machines behind that name takes the checks and the release's test, the other the release's
    `builds`, so each finds what its last run of the same kind compiled. `hosted` leaves the
    self-hosted runner's platform out of the matrix, which can then be empty, and says so in
    `self-hosted`: the checks have a job of its own for it, which waits for no other."""
    names = enabled_platforms(everything)
    runner = os.environ.get("FLEXSPEAK_WINDOWS_RUNNER", "").strip()

    def machine(name, work):
        return f"{runner}-{work}" if runner and name == "windows" else PLATFORMS[name]["os"]

    include = [{"os": machine(name, "release" if builds else "checks"),
                "platform": PLATFORMS[name]["platform"], "cache": PLATFORMS[name]["cache"]}
               for name in names if not (hosted and runner and name == "windows")]
    return {
        "matrix": json.dumps({"include": include}, separators=(",", ":")),
        "test-os": machine(names[0], "checks"),
        "test-cache": PLATFORMS[names[0]]["cache"],
        "macos": json.dumps("macos" in names),
        "ios": json.dumps(everything or switches()[IPHONE]),
        "windows": json.dumps("windows" in names),
        "self-hosted": json.dumps(bool(hosted and runner and "windows" in names)),
        "prebuilt": json.dumps(prebuilt_counts()),
    }


def prebuilt_counts():
    """Whether a release can be made of what a pull request's checks compiled (see PREBUILT). Only
    the Windows package is finished on any computer, so no other platform may be on."""
    return enabled_platforms() == ["windows"]


def unpack():
    """Takes the files a release also has by themselves out of the Windows package. The build hands
    over only the package: the program beside it would triple what goes up to GitHub and back."""
    package = OUTPUT / "Flexspeak-windows-x64.zip"
    if package.exists():  # it doesn't while Windows is off
        with zipfile.ZipFile(package) as archive:
            for name, alone in (("Flexspeak.exe", "Flexspeak-windows-x64.exe"),
                                ("THIRD-PARTY-LICENSES.txt", "THIRD-PARTY-LICENSES.txt")):
                (OUTPUT / alone).write_bytes(archive.read(name))


def checksums():
    required = {"THIRD-PARTY-LICENSES.txt"}
    for name in enabled_platforms():
        required.update(PLATFORMS[name]["packages"])
    if not required.issubset(path.name for path in OUTPUT.iterdir()):
        raise ValueError("Missing release artifacts")
    (OUTPUT / "SHA256SUMS.txt").write_text("".join(
        f"{sha256(OUTPUT / name)}  {name}\n" for name in sorted(required)
    ), encoding="utf-8")


if __name__ == "__main__":
    os.chdir(ROOT)
    if sys.argv[1:] == ["build"]:
        build()
    elif sys.argv[1:] == ["prebuild"]:
        prebuild()
    elif sys.argv[1:] == ["fetch"]:
        fetch()
    elif sys.argv[1:] == ["unpack"]:
        unpack()
    elif sys.argv[1:] == ["checksums"]:
        checksums()
    elif sys.argv[1:2] == ["platforms"] and set(sys.argv[2:]) <= {"--all", "--hosted", "--builds"}:
        for key, value in platform_outputs(everything="--all" in sys.argv, hosted="--hosted" in sys.argv,
                                           builds="--builds" in sys.argv).items():
            print(f"{key}={value}")
    elif len(sys.argv) in (4, 5) and sys.argv[1] == "notes":
        notes(Path(sys.argv[2]), Path(sys.argv[3]), int(sys.argv[4]) if len(sys.argv) == 5 else None)
    elif len(sys.argv) == 4 and sys.argv[1] == "cask":
        cask(json.loads(Path(sys.argv[2]).read_text(encoding="utf-8")), Path(sys.argv[3]))
    else:
        sys.exit("Usage: release.py build | prebuild | fetch | unpack | checksums | platforms [--all] [--hosted] [--builds]"
                 " | notes COMMIT OUTPUT [BUILD] | cask RELEASE_JSON OUTPUT_RB")
