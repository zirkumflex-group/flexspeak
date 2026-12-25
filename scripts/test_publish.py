import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import publish
import release
import ship

COMMIT, HEAD, TREE = "c" * 40, "a" * 40, "7" * 40


def package(program=b"code" + release.STAMP_MARK.ljust(release.STAMP_ROOM, b"\0")):
    """What ci.yml's prebuild job hands over, as GitHub gives it out."""
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as archive:
        archive.writestr("Flexspeak.exe", program)
        archive.writestr("BUILD-INFO.json", json.dumps({"version": "0.1.0", "platform": "win32"}))
        archive.writestr("THIRD-PARTY-LICENSES.txt", "notices")
        archive.writestr("README.md", "read me")
    return data.getvalue()


class GitHub:
    """Stands in for gh: a pull request, its checks, and the releases."""

    def __init__(self):
        self.pr = {"merged": True, "merge_commit_sha": COMMIT,
                   "head": {"sha": HEAD, "repo": {"full_name": ship.REPOSITORY}}}
        person = {"login": publish.TRUSTED[0]}
        self.run = {"id": 7, "head_sha": HEAD, "event": "pull_request", "path": ".github/workflows/ci.yml",
                    "head_repository": {"full_name": ship.REPOSITORY}, "actor": person, "triggering_actor": person,
                    "html_url": "https://github.com/run"}
        self.data = package()
        self.jobs = {publish.PASSED: "success", publish.PREBUILD: "success"}
        self.running = "in_progress"  # of a job without a result
        self.artifacts = [f"prebuilt-{TREE}", f"passed-ci.yml-{TREE}"]
        self.digest = f"sha256:{hashlib.sha256(self.data).hexdigest()}"
        self.releases, self.latest = [], "v0.1.0-build.179"
        self.sent = {}  # what was uploaded, by name
        self.broken = {}  # how often a call fails first, by its first two words
        self.calls = []

    def __call__(self, *args, binary=False):
        args = [str(arg) for arg in args]
        self.calls.append(args)
        what = " ".join(args[:2])
        if self.broken.get(what, 0):
            self.broken[what] -= 1
            return None
        answer = getattr(self, f"{args[0]}_{args[1]}" if args[0] == "release" else "api")(args)
        return answer if binary else answer if isinstance(answer, str) else json.dumps(answer)

    def api(self, args):
        path = next(arg for arg in args if arg.startswith("repos/")).split(f"{ship.REPOSITORY}/")[1]
        if "PATCH" in args:
            found = next(one for one in self.releases if one["id"] == int(path.rsplit("/", 1)[1]))
            # Like GitHub: what the call doesn't say stays as it was.
            assert f"tag_name={found['tag_name']}" in args, args
            found["draft"] = "draft=false" not in args
            if "make_latest=true" in args:
                self.latest = found["tag_name"]
            return ""
        if path.startswith("releases"):
            return [self.releases]
        if path.startswith("pulls/"):
            assert path == "pulls/184", path
            return self.pr
        if path.startswith("actions/workflows/ci.yml/runs"):
            assert f"head_sha={HEAD}" in path, path
            return {"workflow_runs": [self.run] if self.run else []}
        if path.startswith("actions/runs/7/jobs"):
            return {"jobs": [{"name": name, "status": "completed" if result else self.running, "conclusion": result}
                             for name, result in self.jobs.items()]}
        if path.startswith("actions/runs/7/artifacts"):
            return {"artifacts": [{"id": at, "name": name, "expired": False, "digest": self.digest}
                                  for at, name in enumerate(self.artifacts)]}
        assert path.startswith("actions/artifacts/"), path
        return self.data

    def release_create(self, args):
        self.releases.append({"id": len(self.releases) + 1, "tag_name": args[2], "draft": True, "assets": [],
                              "target": args[args.index("--target") + 1],
                              "notes": Path(args[args.index("--notes-file") + 1]).read_text(encoding="utf-8")})
        return "https://github.com/release"

    def release_upload(self, args):
        found = next(one for one in self.releases if one["tag_name"] == args[2])
        for path in map(Path, args[3:-1]):
            found["assets"] = [asset for asset in found["assets"] if asset["name"] != path.name]
            found["assets"].append({"name": path.name, "size": path.stat().st_size, "state": "uploaded"})
            self.sent[path.name] = path.read_bytes()
        return ""

    def release_view(self, _args):
        return {"tagName": self.latest}

    def release_download(self, _args):
        return ""


class PublishTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.folder = Path(directory.name)
        self.github = GitHub()
        self.subject = "Shortcuts: mute works (#184)"
        self.pauses = []

        def git(*args, **_):
            if args[0] == "rev-parse":
                return TREE + "\n"
            return self.subject + ("\n\nFixed: Mute in games\n" if "--format=%B" in args else "\n")

        switches = self.folder / "platforms.json"
        switches.write_text('{"windows": true, "macos": false, "linux": false, "ios": false}', encoding="utf-8")
        for patcher in (
                patch.object(publish, "attempt", self.github), patch.object(release, "git_output", git),
                patch.object(publish.time, "sleep", self.pauses.append), patch.object(release, "SWITCHES", switches),
                patch.object(release, "OUTPUT", self.folder / "releases"),
                patch.object(release, "PREBUILT", self.folder / "prebuilt"),
                patch.object(release, "app_version", lambda: "0.1.0"),
                patch.object(release, "changelog", lambda version, number: [f"# v{version}-build.{number} · today\n\n"]),
                patch.object(release, "released_before", lambda _: {}),
                patch.dict(os.environ, {"RUNNER_TEMP": str(self.folder)})):
            patcher.start()
            self.addCleanup(patcher.stop)
        said = contextlib.redirect_stdout(io.StringIO())
        self.said = said.__enter__()
        self.addCleanup(said.__exit__, None, None, None)
        errors = contextlib.redirect_stderr(io.StringIO())
        errors.__enter__()
        self.addCleanup(errors.__exit__, None, None, None)

    def files(self):
        [found] = self.github.releases
        return {asset["name"]: self.github.sent[asset["name"]] for asset in found["assets"]}

    def test_what_the_checks_compiled_goes_out_with_its_number_and_notes(self):
        self.assertTrue(publish.prebuilt(180, COMMIT))
        [out] = self.github.releases
        self.assertEqual((out["tag_name"], out["draft"], out["target"]), ("v0.1.0-build.180", False, COMMIT))
        self.assertEqual(out["notes"], "## Fixed\n\n- Mute in games\n")
        self.assertEqual(self.github.latest, "v0.1.0-build.180")
        files = self.files()
        self.assertEqual(set(files), {"Flexspeak-windows-x64.exe", "Flexspeak-windows-x64.zip",
                                      "THIRD-PARTY-LICENSES.txt", "SHA256SUMS.txt"})
        # The program alone and the one in the package are the same, with the stamp.
        with zipfile.ZipFile(io.BytesIO(files["Flexspeak-windows-x64.zip"])) as archive:
            self.assertEqual(archive.read("Flexspeak.exe"), files["Flexspeak-windows-x64.exe"])
            info = json.loads(archive.read("BUILD-INFO.json"))
        self.assertEqual((info["build"], info["commit"]), (180, COMMIT))
        self.assertIn(b"180\n# v0.1.0-build.180 ", files["Flexspeak-windows-x64.exe"])
        for line in files["SHA256SUMS.txt"].decode().splitlines():
            digest, name = line.split("  ")
            self.assertEqual(digest, hashlib.sha256(files[name]).hexdigest())

    def refused(self):
        self.assertFalse(publish.prebuilt(180, COMMIT))
        self.assertEqual(self.github.releases, [])

    def test_only_the_merged_pull_requests_own_run_counts(self):
        """A pull request can rewrite its workflow and leave any file under any name."""
        other = {"full_name": "someone/flexspeak"}
        for change in ({"head_sha": "b" * 40}, {"event": "workflow_dispatch"}, {"path": ".github/workflows/x.yml"},
                       {"head_repository": other}, {"head_repository": None}, {"actor": {"login": "dependabot[bot]"}},
                       {"triggering_actor": {"login": "someone"}}, {"actor": None}):
            with self.subTest(change=change), patch.dict(self.github.run, change):
                self.refused()

    def test_only_a_pull_request_merged_from_here_counts(self):
        for change in ({"merged": False}, {"merge_commit_sha": "b" * 40},
                       {"head": {"sha": HEAD, "repo": {"full_name": "someone/flexspeak"}}},
                       {"head": {"sha": HEAD, "repo": None}}):
            with self.subTest(change=change), patch.dict(self.github.pr, change):
                self.refused()
        self.subject = "Pushed straight to main"
        self.refused()

    def test_only_checked_programs_from_exactly_these_files_count(self):
        for jobs in ({publish.PASSED: "failure", publish.PREBUILD: "success"}, {publish.PREBUILD: "success"}):
            with self.subTest(jobs=jobs), patch.object(self.github, "jobs", jobs):
                self.refused()
        # Something else was merged in between, so the checks ran on other files.
        with patch.object(self.github, "artifacts", ["prebuilt-" + "8" * 40, "passed-ci.yml-" + "8" * 40]):
            self.refused()
        # The build failed, or there was none.
        for jobs in ({publish.PASSED: "success", publish.PREBUILD: "failure"}, {publish.PASSED: "success"}):
            with (self.subTest(jobs=jobs), patch.object(self.github, "jobs", jobs),
                  patch.object(self.github, "artifacts", [f"passed-ci.yml-{TREE}"])):
                self.refused()
        self.github.run = None
        self.refused()

    def test_a_build_that_is_still_going_is_waited_for(self):
        self.github.jobs[publish.PREBUILD] = None
        self.github.artifacts.remove(f"prebuilt-{TREE}")

        def finish(_):
            self.pauses.append(1)
            if len(self.pauses) == 3:
                # The file is there before the job has cleaned up, and that is enough.
                self.github.artifacts.append(f"prebuilt-{TREE}")

        with patch.object(publish.time, "sleep", finish):
            self.assertTrue(publish.prebuilt(180, COMMIT))
        self.assertEqual(len(self.pauses), 3)

    def test_waiting_ends(self):
        self.github.jobs[publish.PREBUILD] = None
        self.github.artifacts = []
        # A build no runner takes is given up on much sooner than one that is going on.
        for state, patience in (("in_progress", publish.PATIENCE), ("queued", publish.UNTAKEN)):
            now = [0.0]

            def sleep(seconds):
                now[0] += seconds + .5  # what asking takes

            self.github.running = state
            self.github.calls.clear()
            with (patch.object(publish.time, "sleep", sleep),
                  patch.object(publish.time, "monotonic", lambda: now[0])):
                self.refused()
            self.assertGreater(now[0], patience)
            self.assertLess(now[0], patience + 60)
            # GitHub answers 1,000 of these an hour, and another release may wait in the same one.
            self.assertLess(len(self.github.calls), 400)

    def test_not_knowing_means_building_it_here(self):
        self.github.broken = {"api repos/" + ship.REPOSITORY + "/pulls/184": 3}
        self.refused()
        self.github.digest = "sha256:" + "0" * 64
        self.refused()
        self.github.digest, self.github.data = None, b"not a zip"
        self.refused()

    def test_with_another_platform_on_there_is_nothing_to_look_for(self):
        release.SWITCHES.write_text('{"windows": true, "macos": true, "linux": false, "ios": false}', encoding="utf-8")
        self.refused()
        self.assertEqual(self.github.calls, [])

    def test_github_may_fail_twice_at_every_step(self):
        for what in ("release create", "release upload", "release view", "api --paginate", "api --method"):
            with self.subTest(what=what):
                self.github.releases, self.github.latest = [], "v0.1.0-build.179"
                self.github.broken = {what: 2}
                self.assertTrue(publish.prebuilt(180, COMMIT))
                self.assertEqual(self.github.latest, "v0.1.0-build.180")
                self.assertEqual(len(self.github.releases), 1)

    def test_a_draft_github_refuses_for_good_says_what_helps(self):
        self.github.broken = {"release create": 99}
        with self.assertRaisesRegex(SystemExit, "gh workflow run release.yml --ref main"):
            publish.prebuilt(180, COMMIT)
        self.assertEqual(self.github.releases, [])
        self.assertEqual(self.github.latest, "v0.1.0-build.179")

    def test_an_upload_that_never_works_publishes_nothing(self):
        self.github.broken = {"release upload": 99}
        with self.assertRaises(SystemExit):
            publish.prebuilt(180, COMMIT)
        self.assertTrue(all(one["draft"] for one in self.github.releases))
        self.assertEqual(self.github.latest, "v0.1.0-build.179")

    def test_a_draft_without_every_file_is_never_published(self):
        send = self.github.release_upload

        def lose(args):
            return send([arg for arg in args if not arg.endswith(".zip")])

        with patch.object(self.github, "release_upload", lose), self.assertRaisesRegex(SystemExit, "has all 4 files"):
            publish.prebuilt(180, COMMIT)
        self.assertTrue(self.github.releases[0]["draft"])

    def test_a_rerun_leaves_a_published_release_alone_and_finishes_a_draft(self):
        self.assertTrue(publish.prebuilt(180, COMMIT))
        before = self.files()
        self.assertTrue(publish.prebuilt(180, COMMIT))
        self.assertEqual(self.files(), before)
        self.github.releases[0].update(draft=True, assets=[])
        self.assertTrue(publish.prebuilt(180, COMMIT))
        self.assertEqual(len(self.github.releases), 1)
        self.assertEqual(set(self.files()), set(before))

    def test_an_older_build_never_takes_the_mark_back(self):
        self.github.latest = "v0.1.0-build.181"
        self.assertTrue(publish.prebuilt(180, COMMIT))
        self.assertFalse(self.github.releases[0]["draft"])
        self.assertEqual(self.github.latest, "v0.1.0-build.181")

    def test_what_release_yml_built_goes_out_the_same_way(self):
        release.OUTPUT.mkdir()
        with zipfile.ZipFile(release.OUTPUT / "Flexspeak-windows-x64.zip", "w") as archive:
            for name in ("Flexspeak.exe", "THIRD-PARTY-LICENSES.txt"):
                archive.writestr(name, name)
        publish.built(180, COMMIT)
        self.assertEqual(self.github.latest, "v0.1.0-build.180")
        self.assertEqual(self.files()["Flexspeak-windows-x64.exe"], b"Flexspeak.exe")
        self.assertEqual(len(self.files()), 4)

    def test_the_names_are_the_ones_in_the_checks(self):
        checks = (ship.WORKFLOWS / "ci.yml").read_text(encoding="utf-8")
        self.assertIn(f"\n  prebuild:\n    name: {publish.PREBUILD}\n", checks)
        self.assertIn(f"\n  passed:\n    name: {publish.PASSED}\n", checks)
        self.assertIn("          name: prebuilt-${{ steps.platforms.outputs.tree }}\n          path: dist/prebuilt/*\n",
                      checks)
        self.assertEqual(release.PREBUILT.name, "prebuilt")
        self.assertEqual(re.findall(r"python scripts/release\.py prebuild\n", checks), ["python scripts/release.py prebuild\n"])


if __name__ == "__main__":
    unittest.main()
