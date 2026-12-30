"""Says which scenes look different from main, and takes pictures of them.

  python scripts/scenes.py                             the scenes this branch changes
  python scripts/scenes.py --pictures out              and a PNG of each, with --before main's too
  python scripts/scenes.py connected --pictures out    of these scenes, changed or not

A scene is drawn in several windows by the test that checks they all fit (ui/scenes/tests/fit.rs),
which writes down one number for each picture. Those of main come from a checkout of its own in
~/.fs-builds/scenes, which every branch shares; making it takes minutes the first time, and after
that about as long as your own build. Nothing outside the standard library."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import contextlib
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time

import ship

PLACE = Path.home() / ".fs-builds/scenes"
TEST = "ui::scenes::tests::fit::every_scene_builds_and_fits_its_window"
# The windows a picture can be taken of, the one the app opens with first. The test's others show
# made-up names, which no scene has.
WINDOWS = {"1180x790": ("", "1180x790"), "1600x1000": ("", "1600x1000"), "760x560": ("", "760x560"),
           "900x700, light": ("-light", "900x700")}


@contextlib.contextmanager
def alone():
    """Main's checkout is for one at a time. The lock goes with the process, however it ends."""
    PLACE.mkdir(parents=True, exist_ok=True)
    with open(PLACE / "lock", "a+b") as lock:
        if os.name == "nt":
            import msvcrt
            while True:
                try:
                    lock.seek(0)
                    msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                    break
                except OSError:
                    time.sleep(1)
        else:
            import fcntl
            fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def tidy():
    """Every version looked at leaves its numbers behind, which help for as long as it is worked on."""
    for kept in PLACE.glob("*.txt"):
        with contextlib.suppress(FileNotFoundError):
            if time.time() - kept.stat().st_mtime > 7 * 24 * 3600:
                kept.unlink()


def version(tree):
    """Names what a commit or tree builds: two that differ only in other files are the same app."""
    parts = [part.rstrip("/") for part in ship.APP]
    return hashlib.sha256(ship.output("git", "ls-tree", tree, *parts).encode()).hexdigest()[:16]


class Copy:
    """The app's files at one version, and where they are built."""

    def __init__(self, folder, tree, env):
        self.folder, self.version, self.env = folder, version(tree), {**os.environ, **env}

    def ready(self):
        pass

    def build(self):
        """Has Cargo make the app and its tests, which takes no longer than one of the two, and gives
        both programs."""
        self.ready()
        done = subprocess.run(["cargo", "build", "--locked", "-p", "flexspeak", "--bins", "--tests",
                               "--message-format=json-render-diagnostics"],
                              cwd=self.folder, env=self.env, stdout=subprocess.PIPE)
        if done.returncode:
            sys.exit(f"The build failed in {self.folder}.")
        steps = [json.loads(line) for line in done.stdout.splitlines() if line.startswith(b"{")]
        made = {step["profile"]["test"]: step["executable"] for step in steps if step.get("executable")}
        return made[False], made[True]

    def prints(self):
        """{scene: {window: number}}, from the last time this version was looked at if there was one."""
        kept = PLACE / f"{self.version}.txt"
        if not kept.is_file():
            PLACE.mkdir(parents=True, exist_ok=True)
            env = {**self.env, "FLEXSPEAK_SCENES": str(kept)}
            _, tests = self.build()
            done = subprocess.run([tests, "--exact", TEST], cwd=self.folder / "apps/desktop", env=env,
                                  capture_output=True, text=True, encoding="utf-8", errors="replace")
            if done.returncode:
                print(done.stdout + done.stderr)
            if not kept.is_file():
                sys.exit(f"The scenes in {self.folder} give no numbers to compare.")
        return read(kept.read_text(encoding="utf-8"))

    def pictures(self, shots, folder, ending):
        app, _ = self.build()
        return take(app, shots, folder, ending)


class Main(Copy):
    """The commit this branch left main at, in the checkout all branches share."""

    def __init__(self, commit):
        super().__init__(PLACE / "main", commit, {"CARGO_TARGET_DIR": str(PLACE / "target")})
        self.commit = commit

    def ready(self):
        if not (self.folder / ".git").exists():
            ship.output("git", "clone", "--quiet", "--shared", "--no-checkout", ship.ROOT, self.folder)
        ship.output("git", "-C", self.folder, "checkout", "--quiet", "--force", "--detach", self.commit)

    def prints(self):
        with alone():
            return super().prints()

    def pictures(self, *shots):
        with alone():
            return super().pictures(*shots)


def read(text):
    found = {}
    for line in text.splitlines():
        scene, window, number = line.split("\t")
        found.setdefault(scene, {})[window] = number
    return found


def differences(before, after):
    """{scene: the windows it looks different in}, of those that are in both; the new ones; and the
    ones that are gone."""
    changed = {}
    for scene in sorted(before.keys() & after.keys()):
        windows = [window for window, number in after[scene].items() if before[scene].get(window) != number]
        if windows:
            changed[scene] = windows
    return changed, sorted(after.keys() - before.keys()), sorted(before.keys() - after.keys())


def told(changed, windows):
    """The changed scenes as text, those that differ everywhere first."""
    groups = {}
    for scene, where in changed.items():
        groups.setdefault("" if len(where) == windows else "; ".join(where), []).append(scene)
    for where in sorted(groups, key=lambda where: (bool(where), where)):
        yield f"{f'Only at {where}' if where else 'Changed'}: {', '.join(groups[where])}"


def pictured(scene, where):
    """The scene and window to take: the first of WINDOWS the change shows in."""
    for window, (light, size) in WINDOWS.items():
        if window in where:
            return scene + light, size
    return None


def take(program, shots, folder, ending):
    """Takes the pictures, four at a time, and gives their paths. They show the settings Flexspeak
    starts with, as the test does, and not those of whoever takes them."""
    env = {"NATIVE_VOICE_SETTINGS": str(PLACE / "no-settings.json"), **os.environ}

    def one(shot):
        scene, size = shot
        path = folder / f"{scene}{ending}.png"
        done = subprocess.run([program, "--snap", path, "--scene", scene, "--size", size, "--scale", "1"],
                              env=env, capture_output=True, text=True, encoding="utf-8", errors="replace")
        return path if done.returncode == 0 and path.is_file() else f"{path}: {done.stderr.strip()[:300]}"
    with ThreadPoolExecutor(4) as pool:
        return list(pool.map(one, shots))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("scene", nargs="*", help="take these instead of the changed ones")
    parser.add_argument("--pictures", type=Path, metavar="FOLDER", help="take a PNG of each scene")
    parser.add_argument("--before", action="store_true", help="with --pictures: also as main has it")
    parser.add_argument("--base", help="compare with this commit instead of where the branch left main")
    parser.add_argument("--limit", type=int, default=40, help="take no more pictures than this (40)")
    options = parser.parse_args()
    tidy()
    here = Copy(ship.ROOT, ship.tree(), {})
    base = options.base or ship.output("git", "merge-base", "origin/main", "HEAD").strip()
    there = Main(ship.output("git", "rev-parse", f"{base}^{{commit}}").strip())

    if options.scene:
        shots = {scene: (scene, "1180x790") for scene in options.scene}
        gone = []
    else:
        if here.version == there.version:
            sys.exit("Nothing in the app differs from main.")
        with ThreadPoolExecutor() as both:
            after, before = both.map(lambda copy: copy.prints(), (here, there))
        changed, new, gone = differences(before, after)
        print(f"{len(changed)} of {len(after)} scenes look different from {there.commit[:8]}.")
        for line in told(changed, max(map(len, after.values()))):
            print(line)
        for what, scenes in (("New", new), ("Gone", gone)):
            if scenes:
                print(f"{what}: {', '.join(scenes)}")
        shots = {scene: pictured(scene, where) for scene, where in changed.items()}
        shots |= {scene: pictured(scene, WINDOWS) for scene in new}
    if not options.pictures:
        return
    wanted = [shot for shot in shots.values() if shot]
    if len(wanted) > options.limit:
        print(f"{len(wanted)} pictures wanted, the first {options.limit} taken (--limit).")
    wanted = wanted[:options.limit]
    folder = options.pictures.resolve()
    folder.mkdir(parents=True, exist_ok=True)
    old = [shot for shot in wanted if options.scene or shot[0].removesuffix("-light") in before]
    with ThreadPoolExecutor() as both:
        taken = [both.submit(here.pictures, wanted, folder, "")]
        if options.before:
            taken.append(both.submit(there.pictures, old, folder, "-before"))
        print("\n".join(sorted(str(path) for some in taken for path in some.result())))


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    main()
