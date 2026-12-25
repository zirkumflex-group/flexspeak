import argparse
import contextlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import release
import ship


class PublishTests(unittest.TestCase):
    def test_the_last_matching_pattern_decides(self):
        patterns = ["**", "!docs/**", "!**.md", "docs/releases.md", "!scripts/test_*.py"]
        for path, wanted in {"apps/desktop/src/main.rs": True, "docs/a.png": False, "AGENTS.md": False,
                             "apps/ios/HANDOFF.md": False, "docs/releases.md": True,
                             "scripts/test_ship.py": False, "scripts/test/x.py": True}.items():
            self.assertEqual(ship.matches(path, patterns), wanted, path)

    def test_only_what_the_app_carries_releases_it(self):
        def releases(*files):
            return ship.triggers("release.yml", files)

        for path in ("apps/desktop/src/main.rs", "packages/api/src/lib.rs", "Cargo.lock", ".cargo/config.toml",
                     "README.md", "scripts/release.py", ".github/platforms.json", ".github/workflows/release.yml"):
            self.assertTrue(releases(path), path)
        for path in ("AGENTS.md", "docs/shipping.md", "packages/backend/src/db.rs", "infra/mirror/src/main.rs",
                     "apps/ios/project.yml", "apps/web/src/pages/index.astro", "scripts/ship.py",
                     "scripts/test_release.py", ".gitattributes"):
            self.assertFalse(releases(path), path)
        # A new workflow that only checks belongs on release.yml's list too.
        for workflow in ship.WORKFLOWS.glob("*.yml"):
            path = f".github/workflows/{workflow.name}"
            self.assertEqual(releases(path), workflow.name == "release.yml", path)

    def test_every_change_says_what_it_publishes(self):
        self.assertIn("Nothing", ship.consequences(["docs/shipping.md"])[0])
        contract = " ".join(ship.consequences(["packages/api/src/lib.rs"]))
        for part in ("App release", "Backend image"):
            self.assertIn(part, contract)
        website = ship.consequences(["apps/web/src/pages/index.astro"])
        self.assertEqual(len(website), 1)
        self.assertIn("Website: checked only", website[0])

    def test_the_iphone_build_runs_only_for_the_iphone_app(self):
        for path in ("apps/ios/project.yml", "apps/ios/rust/src/lib.rs", ".github/workflows/ios.yml"):
            self.assertTrue(ship.triggers("ios.yml", [path]), path)
        for path in ("apps/desktop/src/client.rs", "packages/api/src/lib.rs", "vendor/tsclientlib/src/lib.rs",
                     "Cargo.lock", "apps/ios/HANDOFF.md"):
            self.assertFalse(ship.triggers("ios.yml", [path]), path)
        workflow = (ship.WORKFLOWS / "ios.yml").read_text(encoding="utf-8")
        lists = re.findall(r"    paths:\n((?:      .+\n)+)", workflow)
        self.assertEqual(len(lists), 2)
        self.assertEqual(lists[0], lists[1])


class DescriptionTests(unittest.TestCase):
    def test_a_description_needs_changelog_lines_or_says_there_are_none(self):
        self.assertEqual(ship.problems("New: Themes\n\n## Checks\n\nAll."), [])
        self.assertEqual(ship.problems("Quicker CI.\r\n\r\nNo app change.\r\n"), [])
        for body in ("", "Some prose.", "New:\nFixed: \n", "## What\n\nNew: Themes"):
            self.assertEqual(len(ship.problems(body)), 1, body)
        self.assertEqual(len(ship.problems("New: Themes\nNo app change.")), 1)

    def test_a_line_the_app_would_cut_off_is_refused(self):
        self.assertEqual(ship.problems("New: " + "x" * ship.NOTE_LIMIT), [])
        self.assertEqual(len(ship.problems("New: " + "x" * (ship.NOTE_LIMIT + 1))), 1)
        updater = (release.APP / "src/updater.rs").read_text(encoding="utf-8")
        self.assertIn(f"const MAX_NOTE_CHARS: usize = {ship.NOTE_LIMIT};", updater)

    def test_main_gets_the_lines_and_not_the_rest(self):
        self.assertEqual(ship.commit_body("- new: Themes\nFixed: A crash\n\n## Screenshots\n"),
                         "New: Themes\nFixed: A crash")
        self.assertEqual(ship.commit_body("Quicker CI.\n\nNo app change.\n"), "No app change.")


class CheckTests(unittest.TestCase):
    def names(self, *files):
        quick, heavy = ship.checks(files)
        return {name for name, _, _ in (*quick, *heavy)}

    def test_each_part_gets_its_own_checks(self):
        self.assertEqual(self.names("docs/shipping.md"), {"scripts"})
        self.assertEqual(self.names("apps/desktop/src/main.rs"), {"scripts", "format", "app"})
        with patch.object(ship.os, "name", "posix"):
            self.assertEqual(self.names("infra/mirror/src/main.rs"), {"scripts", "mirror-format", "mirror"})
        with patch.object(ship.os, "name", "nt"):
            self.assertEqual(self.names("infra/mirror/src/main.rs"), {"scripts"})
        contract = {"scripts", "format", "app", "backend-format", "backend"}
        self.assertEqual(self.names("packages/api/src/lib.rs"), contract)
        self.assertEqual(self.names("apps/web/src/pages/index.astro"), {"scripts", "web"})
        self.assertEqual(self.names("packages/api/src/monster.rs"), contract | {"web"})

    def test_quick_leaves_what_compiles_to_the_pull_request_and_is_no_pass(self):
        ran = []

        def run_check(check):
            ran.append(check[0])
            return check[0] != broken

        with tempfile.TemporaryDirectory() as logs, contextlib.redirect_stdout(io.StringIO()) as said:
            with (patch.object(ship, "changed_files", lambda: ["packages/api/src/lib.rs"]),
                  patch.object(ship, "tree", lambda: "abc"), patch.object(ship, "LOGS", Path(logs)),
                  patch.object(ship, "run_check", run_check)):
                broken = None
                ship.check(argparse.Namespace(quick=True, again=False))
                self.assertEqual(set(ran), {"scripts", "format", "backend-format"})
                self.assertIn("Left to the pull request: app, backend.", said.getvalue())
                self.assertFalse(Path(logs, "passed").exists())
                broken = "format"
                with self.assertRaises(SystemExit):
                    ship.check(argparse.Namespace(quick=True, again=False))
                broken = None
                ran.clear()
                ship.check(argparse.Namespace(quick=False, again=False))
                self.assertEqual(ran[-2:], ["app", "backend"])
                self.assertEqual(Path(logs, "passed").read_text(), "abc")

    def test_the_commands_are_the_ones_ci_runs(self):
        with patch.object(ship.os, "name", "posix"):
            quick, heavy = ship.checks(["packages/api/src/monster.rs", "infra/mirror/src/main.rs"])
        workflows = {"app": "ci.yml", "backend": "backend.yml", "mirror": "mirror.yml", "web": "web.yml"}
        found = [check for check in (*quick, *heavy) if check[0] in workflows]
        self.assertEqual({name for name, _, _ in found}, set(workflows))
        names = {sys.executable: "python", ship.PNPM: "pnpm"}
        for name, _, commands in found:
            workflow = (ship.WORKFLOWS / workflows[name]).read_text(encoding="utf-8")
            for command in commands:
                command = [names.get(part, part) for part in command]
                self.assertIn(f"run: {' '.join(command)}\n", workflow)

    def test_the_website_is_checked_for_what_it_is_made_of(self):
        """Its check and its workflow start for the same files."""
        for path in ("apps/web/src/pages/index.astro", "apps/web/pnpm-lock.yaml", "packages/api/src/monster.rs",
                     "packages/api/src/lib.rs", "apps/desktop/src/main.rs", "docs/shipping.md"):
            self.assertEqual(ship.triggers("web.yml", [path]), "web" in self.names(path), path)
        workflow = (ship.WORKFLOWS / "web.yml").read_text(encoding="utf-8")
        lists = re.findall(r"    paths:\n((?:      .+\n)+)", workflow)
        self.assertEqual(len(lists), 2)
        self.assertEqual(lists[0], lists[1])


class AppTests(unittest.TestCase):
    """Clippy runs beside the tests, and neither hides the other's failure."""

    def run_app(self, tests, clippy):
        """Runs Python code in place of the two commands. Gives what was printed and how it ended."""
        python = [sys.executable, "-c"]
        code = f"import ship; ship.APP_TEST = {[*python, tests]!r}; ship.APP_LINT = {[*python, clippy]!r}; ship.app(None)"
        done = subprocess.run([*python, code], cwd=ship.ROOT / "scripts", capture_output=True, text=True, timeout=60)
        return done.stdout, done.stderr.strip(), done.returncode

    def test_clippy_starts_when_the_tests_run_and_not_before(self):
        with tempfile.TemporaryDirectory() as directory:
            built, linted = (Path(directory, name).as_posix() for name in ("built", "linted"))
            printed, _, code = self.run_app(
                f"""if 1:
                import pathlib, time
                print("   Compiling flexspeak", flush=True)
                time.sleep(0.5)
                pathlib.Path({built!r}).touch()
                print("\x1b[1m     Running\x1b[0m unittests src/main.rs", flush=True)
                while not pathlib.Path({linted!r}).exists(): time.sleep(0.02)
                print("test result: ok")""",
                f"""if 1:
                import pathlib
                assert pathlib.Path({built!r}).exists(), "too early"
                pathlib.Path({linted!r}).touch()
                print("no warnings")""")
        self.assertEqual(code, 0, printed)
        self.assertLess(printed.index("test result: ok"), printed.index("no warnings"))

    def test_either_failing_fails_and_both_are_shown(self):
        fine, broken = "print('Running unittests; fine')", "print('broken'); raise SystemExit(101)"
        for tests, clippy, said in ((broken, fine, "The tests failed."), (fine, broken, "Clippy failed."),
                                    (broken, broken, "Clippy and The tests failed.")):
            printed, error, code = self.run_app(tests, clippy)
            self.assertEqual((error, code), (said, 1))
            self.assertIn("broken", printed)
            self.assertEqual("fine" in printed, fine in (tests, clippy))

    def test_a_clippy_that_passed_leaves_the_failed_test_in_sight(self):
        printed, _, code = self.run_app("print('Running unittests; a test broke'); raise SystemExit(101)",
                                        "print('Checking a crate\\n' * 600 + 'Finished')")
        self.assertEqual(code, 1)
        self.assertEqual(printed.split("\n")[-5:], ["Running unittests; a test broke", "", "Clippy:", "Finished", ""])


class FollowTests(unittest.TestCase):
    """Nothing else watches the pull request, so what keeps it from merging has to end the wait."""

    def ends(self, **pr):
        pr = {"number": 7, "state": "OPEN", "title": "", "body": "", "autoMergeRequest": {}, "mergeable": "MERGEABLE",
              "statusCheckRollup": [], **pr}
        with (patch.object(ship, "gh", lambda *_: json.dumps(pr)), patch.object(ship.time, "sleep", side_effect=EOFError),
              contextlib.redirect_stdout(io.StringIO())):
            try:
                ship.follow(argparse.Namespace(number=7))
            except EOFError:
                return None  # it would have asked again
            except SystemExit as end:
                return str(end)

    def test_it_stops_at_once_when_nothing_will_merge(self):
        waiting = {"autoMergeRequest": {"mergeMethod": "SQUASH"}}
        self.assertIsNone(self.ends(**waiting))
        # GitHub works that out after every push, and says so meanwhile.
        self.assertIsNone(self.ends(**waiting, mergeable="UNKNOWN"))
        self.assertIn("conflicts with main", self.ends(**waiting, mergeable="CONFLICTING"))
        self.assertIn("Checks passed", self.ends(**waiting, statusCheckRollup=[
            {"name": "Checks passed", "conclusion": "FAILURE"}]))
        self.assertIn("not set to merge", self.ends())


class PassedAlreadyTests(unittest.TestCase):
    """The runs on main skip their tests only for files a pull request here passed on."""

    def passed(self, run=None, expired=False, marks=1):
        run = {"event": "pull_request", "path": ".github/workflows/ci.yml", "html_url": "https://github.com/run",
               "head_repository": {"full_name": ship.REPOSITORY}, **(run or {})}

        def gh(_, path):
            if "/actions/runs/7" in path:
                return json.dumps(run)
            self.assertTrue(path.endswith("/actions/artifacts?name=passed-ci.yml-abc123"), path)
            return json.dumps({"artifacts": [{"expired": expired, "workflow_run": {"id": 7}}] * marks})

        with (patch.object(ship, "gh", gh), patch.object(ship, "output", lambda *_: "abc123\n"),
              contextlib.redirect_stderr(io.StringIO())):
            return ship.passed_already("ci.yml")

    def test_a_pull_request_that_passed_on_these_files_counts(self):
        self.assertTrue(self.passed())
        self.assertFalse(self.passed(marks=0))
        self.assertFalse(self.passed(expired=True))

    def test_a_fork_or_another_workflow_cannot_leave_the_mark(self):
        for run in ({"head_repository": {"full_name": "someone/flexspeak"}}, {"head_repository": None},
                    {"path": ".github/workflows/ios.yml"}, {"event": "workflow_dispatch"}):
            self.assertFalse(self.passed(run), run)

    def test_not_knowing_means_testing_again(self):
        def fails(*_):
            raise SystemExit("gh api failed: HTTP 502")

        with patch.object(ship, "gh", fails), contextlib.redirect_stderr(io.StringIO()):
            self.assertFalse(ship.passed_already("ci.yml"))

    def test_the_workflows_leave_the_mark_they_look_for(self):
        texts = {name: (ship.WORKFLOWS / name).read_text(encoding="utf-8")
                 for name in ("ci.yml", "ios.yml", "release.yml")}
        for name, reader in (("ci.yml", "release.yml"), ("ios.yml", "ios.yml")):
            self.assertIn(f"          name: passed-{name}-${{{{ ", texts[name])
            self.assertIn(f"python3 scripts/ship.py tested {name} | tee", texts[reader])
        # Left last, once everything before it passed.
        mark = texts["ci.yml"].split("\n  mark:\n")[1]
        self.assertIn("if: ${{ !cancelled() && needs.passed.result == 'success' && github.event_name == 'pull_request' }}\n",
                      mark)
        self.assertIn("name: passed-ci.yml-", mark)
        self.assertLess(texts["ios.yml"].index("xcodebuild -project"), texts["ios.yml"].index("name: passed-ios.yml-"))


if __name__ == "__main__":
    unittest.main()
