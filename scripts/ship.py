"""Takes a change to main: checks it, says what merging publishes, and follows it out.

docs/shipping.md has the whole way from a branch to a release. Needs git, cargo and a signed-in
gh; nothing outside the standard library."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

import release

ROOT = release.ROOT
WORKFLOWS = ROOT / ".github/workflows"
REPOSITORY = "zirkumflex-group/flexspeak"
LOGS = ROOT / "target/ship"
SHOTS = "pr-screenshots"
# The updater cuts a longer line off (MAX_NOTE_CHARS in apps/desktop/src/updater.rs).
NOTE_LIMIT = 200

APP = ("apps/desktop/", "packages/api/", "vendor/", ".cargo/", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml")
# .cargo/config.toml reaches the projects inside the folder too.
BACKEND = ("packages/backend/", "packages/api/", ".cargo/", "rust-toolchain.toml")
MIRROR = ("infra/mirror/", ".cargo/", "rust-toolchain.toml")

CRATES = ["--locked", "-p", "flexspeak", "-p", "flexspeak-api", "-p", "flexspeak-fluid",
          "-p", "flexspeak-leveler", "-p", "flexspeak-synth"]
APP_LINT = ["cargo", "clippy", *CRATES, "--all-targets", "--", "-D", "warnings"]
APP_TEST = ["cargo", "test", *CRATES]
VENDOR_TEST = ["cargo", "test", "--locked", "-p", "tsclientlib", "-p", "tsproto"]


def output(*args, **kwargs):
    done = subprocess.run([str(arg) for arg in args], cwd=ROOT, capture_output=True,
                          text=True, encoding="utf-8", **kwargs)
    if done.returncode:
        sys.exit(f"{' '.join(map(str, args[:3]))} failed: {(done.stderr or done.stdout).strip()}")
    return done.stdout


def gh(*args, **kwargs):
    return output("gh", *args, **kwargs)


# What a change touches, and what merging it publishes.

def changed_files():
    """Every file that differs from where the branch left main, uncommitted ones included."""
    base = output("git", "merge-base", "origin/main", "HEAD").strip()
    names = output("git", "diff", "--name-only", "--no-renames", base).splitlines()
    return sorted({*names, *output("git", "ls-files", "--others", "--exclude-standard").splitlines()})


def pull_request_files(number):
    """Every file of a pull request. `gh pr diff` refuses one of more than 20,000 lines, and `files`
    from `gh pr view` stops at 100."""
    return gh("api", "--paginate", f"repos/{REPOSITORY}/pulls/{number}/files?per_page=100",
              "--jq", ".[] | .filename, (.previous_filename // empty)").splitlines()


def push_paths(workflow):
    """The `paths` filter of a workflow's `push` trigger, in order."""
    text = (WORKFLOWS / workflow).read_text(encoding="utf-8")
    trigger = re.search(r"\n  push:\n((?:    .*\n|\n)+)", text)[1]
    patterns = re.findall(r"^      - (\S+)", trigger.split("    paths:\n")[1], re.M)
    return [pattern.strip("'\"") for pattern in patterns]


def matches(path, patterns):
    """GitHub's rule: the last pattern that matches decides, and `!` turns it around."""
    wanted = False
    for pattern in patterns:
        glob = re.escape(pattern.removeprefix("!")).replace(r"\*\*", ".*").replace(r"\*", "[^/]*")
        if re.fullmatch(glob, path):
            wanted = not pattern.startswith("!")
    return wanted


def triggers(workflow, files):
    patterns = push_paths(workflow)
    return any(matches(path, patterns) for path in files)


def consequences(files):
    """What merging these files does, one line each."""
    says = []
    if triggers("release.yml", files):
        says.append("App release: every installed copy is offered it.")
    if triggers("backend.yml", files):
        says.append("Backend image: published only. The live backend is pinned until someone deploys it.")
    if triggers("mirror.yml", files):
        says.append("Update mirror: checked only. The running one is rebuilt on its server by hand.")
    if triggers("ios.yml", files) and release.switches()[release.IPHONE]:
        says.append("iPhone app: built as a check that isn't required. Nothing is released.")
    return says or ["Nothing: no release and no image."]


# The description, which becomes the changelog.

def problems(body):
    """What keeps a pull request description from being the changelog the app shows."""
    notes = release.note_lines(body)
    quiet = release.says_no_change(body)
    if not notes and not quiet:
        return ["Start the description with a line for each change people can notice (`New: …`, `Fixed: …` or "
                f"`Changed: …`), or say `{release.NO_CHANGE}` on a line of its own."]
    found = []
    if notes and quiet:
        found.append(f"It lists changes and also says `{release.NO_CHANGE}`. Keep one of the two.")
    found += [f"{len(text)} characters, and the app cuts a line off at {NOTE_LIMIT}: {section}: {text}"
              for section, text in notes if len(text) > NOTE_LIMIT]
    return found


def commit_body(body):
    notes = release.note_lines(body)
    return "\n".join(f"{section}: {text}" for section, text in notes) or release.NO_CHANGE


# The checks CI runs, for the parts a change touches.

def touches(files, parts):
    return any(path.startswith(parts) for path in files)


def checks(files):
    """(name, folder, commands), the quick ones and the ones that compile."""
    quick = [("scripts", ".", [[sys.executable, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_*.py"]])]
    heavy = []
    if touches(files, (*APP, "apps/ios/rust/")):
        quick.append(("format", ".", [["cargo", "fmt", "--check"]]))
    if touches(files, APP):
        heavy.append(("app", ".", [[sys.executable, "scripts/ship.py", "app"]]))
    for name, parts, folder, scope in (("backend", BACKEND, "packages/backend", ["--all"]),
                                       ("mirror", MIRROR, "infra/mirror", [])):
        if touches(files, parts) and not (name == "mirror" and os.name == "nt"):  # Linux only; CI has it
            quick.append((f"{name}-format", folder, [["cargo", "fmt", *scope, "--check"]]))
            heavy.append((name, folder, [["cargo", "clippy", "--locked", "--all-targets", "--", "-D", "warnings"],
                                         ["cargo", "test", "--locked"]]))
    return quick, heavy


def vendored():
    """The tests of the patched TeamSpeak library in vendor/, unless it is what last passed them in
    this build folder. It changes every few weeks, and building them takes minutes."""
    mark = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target", "ship/vendored")
    now = output("git", "rev-parse", f"{tree()}:vendor").strip()
    if mark.is_file() and mark.read_text() == now:
        return True
    if subprocess.run(VENDOR_TEST, cwd=ROOT, stderr=subprocess.STDOUT).returncode:
        return False
    mark.parent.mkdir(parents=True, exist_ok=True)
    mark.write_text(now)
    return True


def app(_options):
    """The app's tests, with Clippy beside them (ci.yml). Cargo compiles for one command at a time
    in a folder, so Clippy starts once the tests are built and run, and Cargo is free again: before
    that, one would only wait for the other. Both run to the end, whatever the other says. A Clippy
    that found nothing gets one line, so that failed tests stay at the end, where `check` looks."""
    library = vendored()
    with tempfile.TemporaryFile() as report:
        def lint():
            return subprocess.Popen(APP_LINT, cwd=ROOT, stdout=report, stderr=subprocess.STDOUT)

        clippy = None
        tests = subprocess.Popen(APP_TEST, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        for line in tests.stdout:
            sys.stdout.buffer.write(line)
            sys.stdout.buffer.flush()
            if clippy is None and re.search(rb"Running\b.*\bunittests\b", line):
                clippy = lint()
        clippy = clippy or lint()  # the tests didn't compile
        failed = [name for name, process in (("Clippy", clippy), ("The tests", tests)) if process.wait()]
        if not library:
            failed.append("The TeamSpeak library's tests")
        report.seek(0)
        said = report.read().splitlines(keepends=True)
        sys.stdout.buffer.write(b"\nClippy:\n" + b"".join(said if clippy.returncode else said[-1:]))
        sys.stdout.buffer.flush()
    if failed:
        sys.exit(f"{' and '.join(failed)} failed.")


def run_check(check):
    name, folder, commands = check
    started = time.monotonic()
    log = LOGS / f"{name}.log"
    with log.open("wb") as file:
        ok = all(subprocess.run(command, cwd=ROOT / folder, stdout=file, stderr=subprocess.STDOUT).returncode == 0
                 for command in commands)
    print(f"{'ok    ' if ok else 'FAILED'} {name} ({time.monotonic() - started:.0f} s)", flush=True)
    if not ok:
        tail = log.read_text(encoding="utf-8", errors="replace").splitlines()[-40:]
        print("\n".join(tail) + f"\nFull log: {log}", flush=True)
    return ok


def tree():
    """The working copy as git would store it, uncommitted and new files included."""
    with tempfile.TemporaryDirectory() as directory:
        index = Path(directory, "index")
        real = ROOT / output("git", "rev-parse", "--git-path", "index").strip()
        index.write_bytes(real.read_bytes())
        env = {**os.environ, "GIT_INDEX_FILE": str(index)}
        output("git", "add", "--all", env=env)
        return output("git", "write-tree", env=env).strip()


def check(options):
    files = changed_files()
    if not files:
        sys.exit("Nothing differs from origin/main.")
    LOGS.mkdir(parents=True, exist_ok=True)
    passed = LOGS / "passed"
    now = tree()
    if not options.again and passed.is_file() and passed.read_text().strip() == now:
        print("These exact files already passed. --again runs the checks anyway.")
        return
    quick, heavy = checks(files)
    if options.quick:
        # Not noted as passed: that is said of all of them.
        with ThreadPoolExecutor() as pool:
            if not all(pool.map(run_check, quick)):
                sys.exit(1)
        if heavy:
            print(f"Left to the pull request: {', '.join(name for name, _, _ in heavy)}.")
        return
    with ThreadPoolExecutor() as pool:
        first = list(pool.map(run_check, quick))
    # One at a time: each of these uses every core.
    if not all([*first, *map(run_check, heavy if all(first) else [])]):
        sys.exit(1)
    passed.write_text(now)


# Pull requests, through gh.

def pull_request(number, *fields):
    args = [str(number)] if number else []
    return json.loads(gh("pr", "view", *args, "--json", ",".join(("number", "state", "title", "body", *fields))))


def plan(options):
    files = pull_request_files(options.number) if options.number else changed_files()
    print("Merging publishes:")
    print("\n".join(f"- {line}" for line in consequences(files)))


def describe(_options):
    """For pull-request.yml, which passes the description in BODY."""
    found = problems(os.environ["BODY"])
    print("\n".join(found) or "The description works as a changelog.")
    sys.exit(bool(found))


def tested(options):
    """For the runs on main: whether a pull request already passed `workflow` on exactly the
    files checked out here. A pull request's run leaves a mark named after them (its last
    steps). Prints a job output, and says no whenever it can't tell."""
    print(f"tested={json.dumps(passed_already(options.workflow))}")


def passed_already(workflow):
    try:
        tree = output("git", "rev-parse", "HEAD^{tree}").strip()
        marks = json.loads(gh("api", f"repos/{REPOSITORY}/actions/artifacts?name=passed-{workflow}-{tree}"))
        for mark in marks["artifacts"]:
            run = json.loads(gh("api", f"repos/{REPOSITORY}/actions/runs/{mark['workflow_run']['id']}"))
            # A fork's pull request can rewrite the workflow and leave any mark it likes.
            if (not mark["expired"] and run["event"] == "pull_request"
                    and run["path"].split("@")[0] == f".github/workflows/{workflow}"
                    and (run["head_repository"] or {}).get("full_name") == REPOSITORY):
                print(f"These files already passed: {run['html_url']}", file=sys.stderr)
                return True
        print("No pull request passed on exactly these files.", file=sys.stderr)
    except (SystemExit, KeyError, TypeError, ValueError) as error:
        print(f"Could not look for an earlier pass: {error}", file=sys.stderr)
    return False


def shots(options):
    """Puts PNGs on the screenshots branch and prints the section for the description. No
    checkout: the commit is built from the files directly."""
    branch = options.branch or output("git", "branch", "--show-current").strip()
    if branch in ("", "main", SHOTS):
        sys.exit("Run it on the pull request's branch, or name that with --branch.")
    files = []
    for path in map(Path, options.png):
        data = path.read_bytes()
        if not data.startswith(b"\x89PNG"):
            sys.exit(f"Not a PNG: {path}")
        # GitHub caches pictures by address, so a new picture gets a new name.
        files.append((path, f"{branch}/{path.stem}-{hashlib.sha256(data).hexdigest()[:8]}.png"))
    with tempfile.TemporaryDirectory() as directory:
        env = {**os.environ, "GIT_INDEX_FILE": str(Path(directory, "index"))}
        for attempt in range(3):
            output("git", "fetch", "--quiet", "origin", SHOTS)
            parent = output("git", "rev-parse", "FETCH_HEAD").strip()
            output("git", "read-tree", parent, env=env)
            for path, name in files:
                blob = output("git", "hash-object", "-w", path.resolve()).strip()
                output("git", "update-index", "--add", "--cacheinfo", f"100644,{blob},{name}", env=env)
            commit = output("git", "commit-tree", output("git", "write-tree", env=env).strip(),
                            "-p", parent, "-m", f"Screenshots for {branch}").strip()
            push = subprocess.run(["git", "push", "--quiet", "origin", f"{commit}:refs/heads/{SHOTS}"],
                                  cwd=ROOT, capture_output=True, text=True)
            if push.returncode == 0:
                break
        else:
            sys.exit(f"Could not push the screenshots: {push.stderr.strip()}")
    print("## Screenshots\n")
    for path, name in files:
        print(f"### {path.stem}\n![{path.stem}](https://raw.githubusercontent.com/{REPOSITORY}/{SHOTS}/{name})\n")


def merge(options):
    """Has GitHub squash the pull request the moment its required checks pass."""
    pr = pull_request(options.number, "author", "headRefName", "headRefOid", "isDraft", "autoMergeRequest")
    number, head = str(pr["number"]), pr["headRefOid"]
    if pr["state"] != "OPEN" or pr["isDraft"]:
        sys.exit(f"#{number} is {'a draft' if pr['isDraft'] else pr['state'].lower()}.")
    if pr["author"]["login"] == "app/dependabot":
        pr["body"] = release.NO_CHANGE  # it writes about its dependencies, not about the app
    if found := problems(pr["body"]):
        sys.exit("\n".join(found))
    local = subprocess.run(["git", "rev-parse", "--verify", "--quiet", f"refs/heads/{pr['headRefName']}"],
                           cwd=ROOT, capture_output=True, text=True).stdout.strip()
    if local and local != head:
        sys.exit(f"#{number} is at {head[:7]}, but {pr['headRefName']} is at {local[:7]} here. Push or pull first.")
    if pr["autoMergeRequest"]:
        # It keeps the text it was given, so it is set again with the current one.
        gh("pr", "merge", number, "--disable-auto")
    options.number = number
    plan(options)
    gh("pr", "merge", number, "--squash", "--auto", "--match-head-commit", head,
       "--subject", f"{pr['title']} (#{number})", "--body-file", "-", input=commit_body(pr["body"]))
    print(f"#{number} merges as soon as its required checks pass.")


def wait(what, ready, minutes):
    """Asks every 3 seconds until `ready` answers."""
    deadline = time.monotonic() + minutes * 60
    while not (answer := ready()):
        if time.monotonic() > deadline:
            sys.exit(f"Gave up waiting for {what} after {minutes} minutes.")
        time.sleep(3)
    return answer


def follow(options):
    """Waits for the merge, then for what it publishes, and says how each ended."""
    def merged():
        pr = pull_request(options.number, "mergeCommit", "autoMergeRequest", "mergeable", "statusCheckRollup")
        if pr["state"] == "MERGED":
            return pr
        failed = [job["name"] for job in pr["statusCheckRollup"]
                  if job.get("conclusion") in ("FAILURE", "TIMED_OUT") and job.get("name", "").endswith(" passed")]
        if pr["state"] == "CLOSED" or failed or not pr["autoMergeRequest"]:
            sys.exit(f"#{pr['number']} won't merge: " + (", ".join(failed) or "closed, or not set to merge") + ".")
        if pr["mergeable"] == "CONFLICTING":
            sys.exit(f"#{pr['number']} conflicts with main. Merge origin/main into its branch and push.")

    pr = wait("the merge", merged, 40)
    commit = pr["mergeCommit"]["oid"]
    print(f"#{pr['number']} is on main as {commit[:7]}.", flush=True)
    files = pull_request_files(pr["number"])

    def finished(workflow):
        def ready():
            runs = json.loads(gh("run", "list", "--workflow", workflow, "--commit", commit, "--event", "push",
                                 "--json", "number,status,conclusion,url"))
            return runs and runs[0]["status"] == "completed" and runs[0]
        return ready

    ok = True
    if triggers("release.yml", files):
        run = wait("the release", finished("release.yml"), 60)
        if run["conclusion"] == "success":
            latest = json.loads(gh("release", "view", "--json", "tagName,url,body"))
            build = int(latest["tagName"].rsplit(".", 1)[1])
            print(f"Build {run['number']} is out" + (", and is the latest." if build == run["number"] else
                  f". The latest is {build}, which has it too."))
            print(f"{latest['url']}\n\n{latest['body'].strip()}\n")
        elif run["conclusion"] == "cancelled":
            print(f"A newer push took over; its release carries this change: {run['url']}")
        else:
            ok = False
            print(f"The release FAILED, and nobody has this change yet: {run['url']}")
    if triggers("backend.yml", files):
        run = wait("the backend image", finished("backend.yml"), 60)
        ok &= run["conclusion"] == "success"
        print(f"Backend image {commit}: {run['conclusion']} ({run['url']}). The live backend still runs the old one.")
    if triggers("ios.yml", files) and release.switches()[release.IPHONE]:
        print("The iPhone app's build isn't waited for: gh run list --workflow ios.yml --limit 1")
    sys.exit(not ok)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(required=True)

    def command(name, action, text):
        added = commands.add_parser(name, help=text, description=text)
        added.set_defaults(action=action)
        return added

    local = command("check", check, "Run CI's checks for the parts this branch changes.")
    local.add_argument("--again", action="store_true", help="also when these files already passed")
    local.add_argument("--quick", action="store_true",
                       help="only what needs no compiling; the pull request runs the rest anyway")
    command("app", app, "Run the app's tests, with Clippy beside them (CI, and part of check).")
    command("plan", plan, "Say what merging this branch, or a pull request, publishes.").add_argument(
        "number", nargs="?")
    pictures = command("shots", shots, "Upload screenshots and print the description's section for them.")
    pictures.add_argument("png", nargs="+")
    pictures.add_argument("--branch", help="the pull request's branch, if not the current one")
    command("merge", merge, "Squash a pull request once its required checks pass.").add_argument("number", nargs="?")
    command("follow", follow, "Wait for the merge and the release, and report both.").add_argument("number")
    command("describe", describe, "Check the description in the BODY variable (CI).")
    command("tested", tested, "Say whether a pull request already passed on these files (CI).").add_argument(
        "workflow", help="ci.yml or ios.yml")
    options = parser.parse_args()
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    options.action(options)


if __name__ == "__main__":
    main()
