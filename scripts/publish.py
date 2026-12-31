"""Publishes a release on GitHub, for release.yml.

`publish.py prebuilt` publishes the program the merged pull request's checks compiled, when that
was from exactly the files now on main: only the build number and the notes are still to be written
into it. It says whether it did, and release.yml builds and tests here only when it didn't.
`publish.py built` publishes what those jobs built."""

from concurrent.futures import ThreadPoolExecutor
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
import zipfile

import release
import ship

# The people the self-hosted runner works for (ci.yml, .github/runner/oem/allow-job.ps1).
TRUSTED = ("yungtristxn", "Jan-GJ")
# ci.yml's job that compiles the release, and the one that says every check passed.
PREBUILD = "Release build"
PASSED = "Checks passed"
# After a change of dependencies the pull request's build takes minutes. Another one would wait
# for the same runner and then do the same work, so waiting is still the quickest.
PATIENCE = 20 * 60
# But not for one that no runner takes: either another build is before it, and then one from here
# waits no longer, or the runner is down, and then WINDOWS_RUNNER may have been taken off it.
UNTAKEN = 3 * 60
# Seconds between two looks: at first often, since the build usually ends about when the merge
# does. Then seldom, because GitHub answers a workflow's repository 1,000 times an hour.
SOON, LATER, HURRY = 2, 15, 90


def attempt(*args, binary=False):
    """What `gh` answers, or None. GitHub sometimes answers with an error, or lets an upload hang
    for minutes, so a call gets two minutes. What a failed one printed is dropped: gh puts GitHub's
    error where the answer would be."""
    command = ["gh", *map(str, args)]
    try:
        done = subprocess.run(command, capture_output=True, timeout=120)
    except subprocess.TimeoutExpired:
        problem = "no answer in two minutes"
    else:
        if done.returncode == 0:
            return done.stdout if binary else done.stdout.decode("utf-8")
        problem = done.stderr.decode("utf-8", errors="replace").strip()
    print(f"::warning::gh {' '.join(command[1:3])} failed: {problem}", file=sys.stderr)
    return None


def retry(*args, **kwargs):
    """The same with three tries, only for what can be done twice."""
    for pause in (5, 10, 0):
        if (answer := attempt(*args, **kwargs)) is not None:
            return answer
        time.sleep(pause)
    sys.exit(f"GitHub didn't answer: gh {' '.join(map(str, args[:3]))}")


def api(path, **kwargs):
    return json.loads(retry("api", f"repos/{ship.REPOSITORY}/{path}", **kwargs))


# The program a pull request's checks compiled.

def pull_request(commit):
    """The pull request that `commit` on main is, if it came from a branch of this repository."""
    subject = release.git_output("log", "-1", "--format=%s", commit).strip()
    number = re.search(r"\(#(\d+)\)$", subject)
    if not number:
        return None
    pr = api(f"pulls/{number[1]}")
    ours = pr["merge_commit_sha"] == commit and (pr["head"]["repo"] or {}).get("full_name") == ship.REPOSITORY
    return pr if pr["merged"] and ours else None


def check_runs(head):
    """The runs of ci.yml on `head`, the last commit of a merged pull request, by people whose jobs
    the self-hosted runner takes. A pull request runs its own ci.yml, but one that was merged runs the one that
    is on main now: whoever could change what these runs hand over has changed main already."""
    runs = api(f"actions/workflows/ci.yml/runs?event=pull_request&head_sha={head}")["workflow_runs"]
    return [run for run in runs
            if run["head_sha"] == head and run["event"] == "pull_request"
            and run["path"].split("@")[0] == ".github/workflows/ci.yml"
            and (run["head_repository"] or {}).get("full_name") == ship.REPOSITORY
            and all((run[who] or {}).get("login") in TRUSTED for who in ("actor", "triggering_actor"))]


def find(commit, tree):
    """The artifact with the program compiled from exactly the files of `tree`, once it is there, or
    None when there won't be one."""
    pr = pull_request(commit)
    if not pr:
        print("This commit is not a pull request from here.")
        return None
    started = time.monotonic()
    runs = check_runs(pr["head"]["sha"])
    while runs:
        waited = time.monotonic() - started
        for run in list(runs):
            # In this order: a job that has ended by now has left its artifact by the next answer.
            jobs = {job["name"]: job for job in api(f"actions/runs/{run['id']}/jobs?per_page=100")["jobs"]}
            artifacts = {artifact["name"]: artifact
                         for artifact in api(f"actions/runs/{run['id']}/artifacts?per_page=100")["artifacts"]
                         if not artifact["expired"]}
            passed = jobs.get(PASSED, {}).get("conclusion") == "success"
            found = artifacts.get(f"prebuilt-{tree}")
            if found and passed:
                print(f"Compiled and checked from these files: {run['html_url']}")
                return found
            # Something else reached main in between, so these checks were for other files.
            others = any(name.startswith(("passed-ci.yml-", "prebuilt-")) and not name.endswith(tree)
                         for name in artifacts)
            status = jobs.get(PREBUILD, {}).get("status")
            ended = status in (None, "completed") or status != "in_progress" and waited > UNTAKEN
            if others or not passed or ended:
                runs.remove(run)
        if not runs or waited > PATIENCE:
            break
        time.sleep(SOON if waited < HURRY else LATER)
    print("No pull request compiled exactly these files.")
    return None


def unpack(artifact, folder):
    data = retry("api", f"repos/{ship.REPOSITORY}/actions/artifacts/{artifact['id']}/zip", binary=True)
    digest = f"sha256:{hashlib.sha256(data).hexdigest()}"
    if artifact.get("digest") not in (None, digest):
        sys.exit(f"The download has the checksum {digest}, not {artifact['digest']}.")
    shutil.rmtree(folder, ignore_errors=True)
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        archive.extractall(folder)


# The release.

def releases(tag):
    """Every release with this tag, drafts too. `gh release view` says "not found" for an error as
    well, and taking that for "none" would end in a second release or in files replaced in a
    published one."""
    pages = json.loads(retry("api", "--paginate", "--slurp",
                             f"repos/{ship.REPOSITORY}/releases?per_page=100"))
    return [found for page in pages for found in page if found["tag_name"] == tag]


def draft(tag, version, number, commit):
    """Makes sure there is a draft for this build. False when it is published already."""
    found = releases(tag)
    if any(not one["draft"] for one in found):
        return False
    if not found:
        folder = Path(os.environ["RUNNER_TEMP"])
        (folder / "commit.txt").write_text(release.git_output("log", "-1", "--format=%B", commit), encoding="utf-8")
        release.notes(folder / "commit.txt", folder / "notes.md", number)
        for pause in (5, 10, 0):
            if attempt("release", "create", tag, "--draft", "--target", commit,
                       "--title", f"Flexspeak {version} — build {number}",
                       "--notes-file", folder / "notes.md") is not None:
                return True
            time.sleep(pause)
            # The release can be there although GitHub answered with an error.
            if releases(tag):
                return True
        # For good, once the workflow files on main are others than this commit's: the token may not
        # name a commit then. A merge that changed only those starts no release to carry this one.
        sys.exit(f"::error::GitHub doesn't take a draft of {tag}. If it says 403 above and a workflow file on main "
                 "changed since this commit, rerunning never helps: gh workflow run release.yml --ref main")
    return True


def upload(tag, *files):
    if files:
        retry("release", "upload", tag, *files, "--clobber")


def complete(tag, files):
    """The id of the draft that has exactly these files. After an error there can be two drafts for
    the tag, one of them empty."""
    wanted = {path.name: path.stat().st_size for path in files}
    for pause in (5, 10, 20, 0):
        for found in releases(tag):
            if found["draft"] and wanted == {asset["name"]: asset["size"] for asset in found["assets"]
                                             if asset["state"] == "uploaded"}:
                return found["id"]
        time.sleep(pause)
    sys.exit(f"::error::No draft of {tag} has all {len(files)} files.")


def go(tag, number, identifier):
    """Publishes a draft. It is the latest as soon as every package is up, so in-app updates never
    wait for Homebrew. An older build that publishes late never moves the mark back."""
    # Without an answer this stops: taking that for "no newer one" would move it back too.
    current = json.loads(retry("release", "view", "--json", "tagName"))["tagName"]
    newest = re.search(r"-build\.(\d+)$", current)
    latest = not (newest and int(newest[1]) > number)
    retry("api", "--method", "PATCH", f"repos/{ship.REPOSITORY}/releases/{identifier}", "--silent",
          "-f", f"tag_name={tag}", "-F", "draft=false", "-f", f"make_latest={json.dumps(latest)}")


def publish(number, commit, package):
    """Publishes the files `package` leaves in release.OUTPUT. It gets a function to hand over the
    ones that are ready before the others. False when this build was published before."""
    version = release.app_version()
    tag = f"v{version}-build.{number}"
    with ThreadPoolExecutor() as pool:
        # GitHub's part that needs no files goes on beside the packing.
        drafted = pool.submit(draft, tag, version, number, commit)
        early = []

        def ready(*files):
            early.append((files, pool.submit(lambda: drafted.result() and upload(tag, *files))))

        package(ready)
        if not drafted.result():
            print(f"{tag} is already published and stays as it is.")
            return False
        files = sorted(release.OUTPUT.iterdir())
        sent = {path for paths, _ in early for path in paths}
        upload(tag, *(path for path in files if path not in sent))
        for _, sending in early:
            sending.result()
        go(tag, number, complete(tag, files))
    print(f"{tag} is out.")
    return True


def tell(**outputs):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
        file.writelines(f"{name}={value}\n" for name, value in outputs.items())


def prebuilt(number, commit):
    if not release.prebuilt_counts():
        print("Only the Windows package can be finished here, and another platform is on.")
        return False
    stage = release.PREBUILT
    try:
        artifact = find(commit, release.git_output("rev-parse", f"{commit}^{{tree}}").strip())
        if not artifact:
            return False
        unpack(artifact, stage)
    except (SystemExit, KeyError, TypeError, ValueError, zipfile.BadZipFile) as error:
        # Nothing is on GitHub yet, so not knowing only means building it here.
        print(f"::warning::Could not take what the checks built: {error}")
        return False

    def package(ready):
        program = stage / "Flexspeak.exe"
        release.number_package(stage, program, number, commit, release.changelog(release.app_version(), number))
        release.OUTPUT.mkdir(parents=True, exist_ok=True)
        alone = release.OUTPUT / "Flexspeak-windows-x64.exe", release.OUTPUT / "THIRD-PARTY-LICENSES.txt"
        shutil.copy2(program, alone[0])
        shutil.copy2(stage / alone[1].name, alone[1])
        ready(*alone)
        release.pack_windows(stage)
        release.checksums()

    publish(number, commit, package)
    return True


def built(number, commit):
    def package(_ready):
        release.unpack()
        release.checksums()

    if not publish(number, commit, package):
        # A full rerun has built the packages again, and the Homebrew step needs the published ones.
        retry("release", "download", f"v{release.app_version()}-build.{number}",
              "--dir", release.OUTPUT, "--clobber")


def main():
    number, commit = int(os.environ["GITHUB_RUN_NUMBER"]), os.environ["GITHUB_SHA"]
    os.chdir(release.ROOT)
    if sys.argv[1:] == ["prebuilt"]:
        done = prebuilt(number, commit)
        tell(published=json.dumps(done))
    elif sys.argv[1:] == ["built"]:
        built(number, commit)
    else:
        sys.exit("Usage: publish.py prebuilt | built")
    tell(tag=f"v{release.app_version()}-build.{number}")


if __name__ == "__main__":
    main()
