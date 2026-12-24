import copy
import json
import os
import re
import tempfile
from pathlib import Path
import unittest
from unittest.mock import patch
import zipfile

import release
import ship


class ChangelogTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "CHANGELOG.md"
        self.path.write_text("<!-- note -->\n\n# v0.1.0-build.24 · 2026-11-08\n\n## New\n\n- Old\n", encoding="utf-8")

    def changelog(self, number, tags=(), unreleased=""):
        commits = {"HEAD": "Latest thing\n\nFixed: Head fix\n", "v0.1.0-build.25": "A subject (#30)\n"}
        commits["v0.1.0-build.26"] = commits["HEAD"]  # HEAD's own tag, on the same commit
        hashes = {"HEAD": "aaa", "v0.1.0-build.26": "aaa", "v0.1.0-build.25": "bbb"}

        def git(*args, input=""):
            if args[0] == "tag":
                return "\n".join(tags) + "\n"
            if args[-1].endswith("..HEAD"):
                self.assertEqual(args[-1], f"{max(tags, key=lambda tag: int(tag.rsplit('.', 1)[1]))}..HEAD")
                return unreleased
            if args[0] == "cat-file":
                return "".join(f"{hashes[ref.removesuffix('^{commit}')]}\n" for ref in input.split())
            self.assertEqual(args, ("log", "--no-walk=unsorted", "--stdin", "--format=%H%n%cs%n%B%x00"))
            messages = {hashes[ref]: message for ref, message in commits.items()}
            # As git does: each commit once, whatever was asked, and a newline after each.
            return "".join(f"{commit}\n2026-11-09\n{messages[commit]}\0\n" for commit in input.split())

        with patch.object(release, "git_output", git):
            release.changelog("0.1.0", number, self.path)
        return self.path.read_text(encoding="utf-8")

    def test_this_build_and_a_missed_one_go_on_top_newest_first(self):
        text = self.changelog(26, ["v0.1.0-build.24", "v0.1.0-build.25"])
        self.assertLess(text.index("build.26 · 2026-11-09"), text.index("build.25 · 2026-11-09"))
        self.assertLess(text.index("build.25 · 2026-11-09"), text.index("build.24 · 2026-11-08"))
        self.assertIn("## Fixed\n\n- Head fix\n", text)
        self.assertIn("## Changed\n\n- A subject\n", text)
        self.assertTrue(text.startswith("<!-- note -->"))

    def test_commits_without_a_release_of_their_own_are_listed_under_this_build(self):
        # Build 25 was still building (or failed) when build 26 started.
        text = self.changelog(26, ["v0.1.0-build.23", "v0.1.0-build.24"], (
            "Add themes (#31)\n\nNew: Themes\nFixed: Head fix\n\0\n"
            "Reword the docs (#30)\n\nProse.\n\0\n"
        ))
        self.assertTrue(text.startswith(
            "<!-- note -->\n\n# v0.1.0-build.26 · 2026-11-09\n\n"
            "## New\n\n- Themes\n\n## Fixed\n\n- Head fix\n\n# v0.1.0-build.24 · 2026-11-08\n"
        ), text)

    def test_two_tags_on_one_commit_both_get_their_entry(self):
        # A manual run releases the same commit again.
        text = self.changelog(27, ["v0.1.0-build.24", "v0.1.0-build.26"])
        self.assertEqual(text.count("- Head fix\n"), 2)
        self.assertLess(text.index("build.27 · 2026-11-09"), text.index("build.26 · 2026-11-09"))

    def test_a_build_already_in_the_file_is_left_alone(self):
        before = self.path.read_text(encoding="utf-8")
        self.assertEqual(self.changelog(24, ["v0.1.0-build.24"]), before)


class HomebrewReleaseTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.output = self.root / "Casks/flexspeak.rb"
        asset = self.root / "Flexspeak-macos-arm64.dmg"
        asset.write_bytes(b"arm64")
        self.data = {"tag_name": "v0.1.0-build.12", "assets": [{
            "id": 1, "name": asset.name, "digest": f"sha256:{release.sha256(asset)}",
        }]}

    def test_arm_only_release_generates_cask_with_matching_checksum(self):
        release.cask(self.data, self.output, self.root)
        cask = self.output.read_text(encoding="utf-8")
        self.assertIn('version "0.1.0,12"', cask)
        for asset in self.data["assets"]:
            self.assertIn(f'releases/download/v0.1.0-build.12/{asset["name"]}"', cask)
            self.assertIn(asset["digest"].removeprefix("sha256:"), cask)
        self.assertNotIn("${", cask)
        self.assertIn('app "Flexspeak.app"', cask)
        self.assertIn("depends_on arch: :arm64", cask)

    def test_missing_duplicate_or_corrupt_assets_never_replace_cask(self):
        self.output.parent.mkdir()
        self.output.write_text("previous cask", encoding="utf-8")
        for invalid in ("missing", "duplicate", "checksum", "id", "tag"):
            with self.subTest(invalid=invalid):
                data = copy.deepcopy(self.data)
                if invalid == "missing":
                    data["assets"].pop()
                elif invalid == "duplicate":
                    data["assets"].append(data["assets"][0])
                elif invalid == "checksum":
                    data["assets"][0]["digest"] = "sha256:" + "0" * 64
                elif invalid == "id":
                    data["assets"][0]["id"] = "not-an-id"
                else:
                    data["tag_name"] = 'v0.1.0-build.12"; exit'
                with self.assertRaises(ValueError):
                    release.cask(data, self.output, self.root)
                self.assertEqual(self.output.read_text(encoding="utf-8"), "previous cask")

    def test_release_requires_every_enabled_platforms_packages_before_writing_checksums(self):
        names = ["Flexspeak-windows-x64.exe", "Flexspeak-windows-x64.zip",
                 "Flexspeak-macos-arm64.dmg", "THIRD-PARTY-LICENSES.txt"]
        for name in names:
            (self.root / name).write_bytes(b"test artifact")
        switches = self.root / "platforms.json"
        with patch.object(release, "OUTPUT", self.root), patch.object(release, "SWITCHES", switches):
            switches.write_text('{"windows": true, "macos": true, "linux": true, "ios": false}', encoding="utf-8")
            with self.assertRaises(ValueError):
                release.checksums()
            self.assertFalse((self.root / "SHA256SUMS.txt").exists())
            # With Linux off, a release is complete without its packages.
            switches.write_text('{"windows": true, "macos": true, "linux": false, "ios": false}', encoding="utf-8")
            release.checksums()
            listed = (self.root / "SHA256SUMS.txt").read_text(encoding="utf-8").splitlines()
            self.assertEqual(len(listed), 4)
            switches.write_text('{"windows": true, "macos": true, "linux": true, "ios": false}', encoding="utf-8")
            for name in ("Flexspeak-linux-x64.tar.gz", "Flexspeak-linux-x64.pkg.tar.zst"):
                (self.root / name).write_bytes(b"linux artifact")
            release.checksums()
        sums = (self.root / "SHA256SUMS.txt").read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(sums), 6)
        for line in sums:
            digest, name = line.split("  ")
            self.assertEqual(digest, release.sha256(self.root / name))


    def test_the_programs_own_files_come_out_of_the_windows_package(self):
        with patch.object(release, "OUTPUT", self.root):
            release.unpack()  # Windows is off
            self.assertFalse((self.root / "Flexspeak-windows-x64.exe").exists())
            with zipfile.ZipFile(self.root / "Flexspeak-windows-x64.zip", "w") as archive:
                for name in ("Flexspeak.exe", "README.md", "THIRD-PARTY-LICENSES.txt"):
                    archive.writestr(name, f"this is {name}")
            release.unpack()
        self.assertEqual((self.root / "Flexspeak-windows-x64.exe").read_text(), "this is Flexspeak.exe")
        self.assertEqual((self.root / "THIRD-PARTY-LICENSES.txt").read_text(), "this is THIRD-PARTY-LICENSES.txt")
        self.assertFalse((self.root / "README.md").exists())
        workflow = (release.ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertLess(workflow.index("release.py unpack\n"), workflow.index("release.py checksums\n"))


class NotesTests(unittest.TestCase):
    def render(self, message):
        with tempfile.TemporaryDirectory() as directory:
            commit = Path(directory, "commit.txt")
            output = Path(directory, "notes.md")
            commit.write_text(message, encoding="utf-8")
            release.notes(commit, output)
            return output.read_text(encoding="utf-8")

    def test_commit_lines_become_sections_in_a_fixed_order(self):
        notes = self.render(
            "Subject (#9)\n\nFixed: A crash\nSome prose\nnew: Themes\n- Changed: Single keys\n"
        )
        self.assertEqual(
            notes,
            "## New\n\n- Themes\n\n## Fixed\n\n- A crash\n\n## Changed\n\n- Single keys\n",
        )

    def test_a_commit_without_lines_falls_back_to_its_subject(self):
        self.assertEqual(self.render("Tidy the footer (#12)\n\nProse.\n"), "## Changed\n\n- Tidy the footer\n")

    def test_lines_below_a_heading_or_a_tag_are_prose(self):
        self.assertEqual(
            self.render("Subject (#9)\n\nNew: Themes\n\n## What changed\n\nFixed: quoted\n"), "## New\n\n- Themes\n")
        self.assertEqual(
            self.render("Bump actions (#9)\n\nBumps two.\n<details>\n- Fixed: theirs\n"), "## Changed\n\n- Bump actions\n")

    def test_a_commit_without_an_app_change_never_shows_its_subject(self):
        notes = self.render("CI: quicker (#9)\n\nNo app change.\n")
        self.assertNotIn("CI", notes)
        self.assertRegex(notes, r"^## Changed\n\n- .+\n$")

    def test_with_the_build_number_commits_without_a_release_add_their_lines(self):
        # Build 121 was cancelled, so build 122 carries its commit; build 123 is newer.
        def git(*args):
            if args[0] == "tag":
                return "v0.1.0-build.120\nv0.1.0-build.123\n"
            self.assertEqual(args[-1], "v0.1.0-build.120..HEAD")
            return "Chat history (#121)\n\nNew: Shared history\nFixed: Head fix\n\0\n"

        with tempfile.TemporaryDirectory() as directory, patch.object(release, "git_output", git):
            commit = Path(directory, "commit.txt")
            output = Path(directory, "notes.md")
            commit.write_text("Chat files (#124)\n\nFixed: Head fix\n", encoding="utf-8")
            release.notes(commit, output, 122)
            self.assertEqual(
                output.read_text(encoding="utf-8"),
                "## New\n\n- Shared history\n\n## Fixed\n\n- Head fix\n",
            )

    def test_without_an_earlier_release_only_the_commit_counts(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(release, "git_output", lambda *args: ""):
            commit = Path(directory, "commit.txt")
            output = Path(directory, "notes.md")
            commit.write_text("First (#1)\n\nNew: Everything\n", encoding="utf-8")
            release.notes(commit, output, 1)
            self.assertEqual(output.read_text(encoding="utf-8"), "## New\n\n- Everything\n")


class DownloadTests(unittest.TestCase):
    def test_a_reset_connection_is_retried_and_never_leaves_a_partial_file(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "opus.tar.gz"
            calls = []

            def flaky(url, path):
                calls.append(url)
                Path(path).write_bytes(b"partial")
                if len(calls) < 3:
                    raise OSError("EOF occurred in violation of protocol")
                Path(path).write_bytes(b"complete")

            with patch.object(release.urllib.request, "urlretrieve", side_effect=flaky), \
                    patch.object(release.time, "sleep"):
                release.download("https://example.invalid/opus.tar.gz", target)
            self.assertEqual(len(calls), 3)
            self.assertEqual(target.read_bytes(), b"complete")
            self.assertEqual(sorted(p.name for p in Path(directory).iterdir()), ["opus.tar.gz"])

            target.unlink()
            with patch.object(release.urllib.request, "urlretrieve", side_effect=OSError("down")), \
                    patch.object(release.time, "sleep"), self.assertRaises(OSError):
                release.download("https://example.invalid/opus.tar.gz", target, attempts=2)
            self.assertEqual(list(Path(directory).iterdir()), [])


class OpusBuildTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.work = Path(self.directory.name)
        (self.work / f"opus-{release.OPUS_VERSION}.tar.gz").write_bytes(b"source")
        (self.work / f"opus-{release.OPUS_VERSION}").mkdir()

    def build(self):
        env = {"FLEXSPEAK_OPUS_DIR": str(self.work)}
        with patch.object(release, "sha256", return_value=release.OPUS_SHA256), \
                patch.object(release, "run") as run:
            run.side_effect = lambda *args, **kwargs: (self.work / "install").mkdir(exist_ok=True)
            release.build_opus(env)
        self.assertEqual(env["OPUS_LIB_DIR"], str(self.work / "install"))
        if run.called:
            # The voice of someone whose packets get lost depends on it.
            self.assertIn("-DOPUS_DEEP_PLC=ON", run.call_args_list[0].args)
        return run.call_count

    def test_cached_opus_build_is_reused_until_its_settings_change(self):
        self.assertEqual(self.build(), 3)
        self.assertEqual(self.build(), 0)
        stamp = self.work / "install/flexspeak-build.json"
        stamp.write_text(stamp.read_text(encoding="utf-8").replace(release.OPUS_VERSION, "0.0.0"), encoding="utf-8")
        self.assertEqual(self.build(), 3)

    def test_a_program_with_another_opus_is_not_released(self):
        program = self.work / "flexspeak"
        program.write_bytes(b"\0libopus " + release.OPUS_VERSION.encode() + b"\0")
        release.check_opus(program)
        program.write_bytes(b"\0libopus unknown\0")
        with self.assertRaisesRegex(ValueError, "Opus"):
            release.check_opus(program)


class PlatformSwitchTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.switches = Path(self.directory.name) / "platforms.json"
        patcher = patch.object(release, "SWITCHES", self.switches)
        patcher.start()
        self.addCleanup(patcher.stop)

    def outputs(self, switches, **options):
        if isinstance(switches, dict):
            switches = {"ios": False, **switches}
        self.switches.write_text(json.dumps(switches), encoding="utf-8")
        return release.platform_outputs(**options)

    def test_the_committed_switch_file_is_valid(self):
        with patch.object(release, "SWITCHES", release.ROOT / ".github/platforms.json"):
            self.assertTrue(release.enabled_platforms())

    def test_a_platform_that_is_off_is_neither_checked_nor_built(self):
        outputs = self.outputs({"windows": True, "macos": True, "linux": False})
        matrix = json.loads(outputs["matrix"])["include"]
        self.assertEqual([entry["platform"] for entry in matrix], ["windows-x64", "macos-arm64"])
        self.assertEqual(matrix[0], {"os": "windows-2022", "platform": "windows-x64", "cache": "windows-checks"})
        # The release's test moves to the first platform that is on, with that one's cache.
        self.assertEqual((outputs["test-os"], outputs["test-cache"]), ("windows-2022", "windows-checks"))
        self.assertEqual(outputs["macos"], "true")
        self.assertEqual(self.outputs({"windows": True, "macos": False, "linux": False})["macos"], "false")

    def test_the_iphone_app_has_a_switch_and_is_in_no_release(self):
        desktop = {"windows": True, "macos": False, "linux": False}
        off, on = (self.outputs({**desktop, "ios": built}) for built in (False, True))
        self.assertEqual((off["ios"], on["ios"]), ("false", "true"))
        self.assertEqual(off["matrix"], on["matrix"])
        self.assertEqual(self.outputs(desktop, everything=True)["ios"], "true")
        # It can't stand in for a platform a release is built for.
        with self.assertRaises(ValueError):
            self.outputs({"windows": False, "macos": False, "linux": False, "ios": True})
        # Nothing takes a Mac before the switch was asked.
        workflow = (release.ROOT / ".github/workflows/ios.yml").read_text(encoding="utf-8")
        jobs = re.split(r"\n  (?=\w+:\n)", workflow.split("\njobs:\n")[1])
        for job in jobs:
            if "runs-on: macos" in job:
                self.assertIn("needs: [platforms, ", job)
                self.assertIn("&& needs.platforms.outputs.ios == 'true' &&", job)

    def test_linux_runs_the_release_test_while_it_is_on(self):
        outputs = self.outputs({"windows": True, "macos": True, "linux": True})
        self.assertEqual((outputs["test-os"], outputs["test-cache"]), ("ubuntu-24.04", "linux-checks"))

    def test_windows_moves_to_the_self_hosted_runner_only_when_one_is_named(self):
        switches = {"windows": True, "macos": True, "linux": False}
        with patch.dict(os.environ, {"FLEXSPEAK_WINDOWS_RUNNER": "flexspeak-win"}):
            outputs = self.outputs(switches)
            builds = self.outputs(switches, builds=True)
        matrix = json.loads(outputs["matrix"])["include"]
        self.assertEqual([entry["os"] for entry in matrix], ["flexspeak-win-checks", "macos-26"])
        # The cache key stays: GitHub's runner still finds its cache when it takes over again.
        self.assertEqual(matrix[0]["cache"], "windows-checks")
        self.assertEqual(outputs["test-os"], "flexspeak-win-checks")
        # A release builds on the other machine, and tests where the checks already compiled.
        self.assertEqual([entry["os"] for entry in json.loads(builds["matrix"])["include"]],
                         ["flexspeak-win-release", "macos-26"])
        self.assertEqual(builds["test-os"], "flexspeak-win-checks")
        workflow = (release.ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertIn("scripts/release.py platforms --builds | tee", workflow)
        # An untrusted run gets an empty name, and stays on GitHub's runner.
        with patch.dict(os.environ, {"FLEXSPEAK_WINDOWS_RUNNER": ""}):
            matrix = json.loads(self.outputs(switches)["matrix"])["include"]
        self.assertEqual(matrix[0]["os"], "windows-2022")

    def test_the_checks_after_a_merge_leave_the_self_hosted_runner_out(self):
        with patch.dict(os.environ, {"FLEXSPEAK_WINDOWS_RUNNER": "flexspeak-win"}):
            both = self.outputs({"windows": True, "macos": True, "linux": False}, hosted=True)
            alone = self.outputs({"windows": True, "macos": False, "linux": False}, hosted=True)
        self.assertEqual([entry["os"] for entry in json.loads(both["matrix"])["include"]], ["macos-26"])
        self.assertEqual(alone["matrix"], '{"include":[]}')
        # Without a self-hosted runner nothing is left out.
        with patch.dict(os.environ, {"FLEXSPEAK_WINDOWS_RUNNER": ""}):
            hosted = self.outputs({"windows": True, "macos": False, "linux": False}, hosted=True)
        self.assertEqual(json.loads(hosted["matrix"])["include"][0]["os"], "windows-2022")

    def test_a_manual_check_of_everything_ignores_the_switches(self):
        outputs = self.outputs({"windows": True, "macos": False, "linux": False}, everything=True)
        self.assertEqual(len(json.loads(outputs["matrix"])["include"]), len(release.PLATFORMS))

    def test_a_typo_or_nothing_on_fails_instead_of_dropping_a_platform(self):
        for switches in ({"windows": True, "macos": True},
                         {"windows": True, "macos": True, "linux": False, "freebsd": True},
                         {"windows": True, "macos": "false", "linux": False},
                         {"windows": False, "macos": False, "linux": False},
                         [True, True, True]):
            with self.subTest(switches=switches), self.assertRaises(ValueError):
                self.outputs(switches)


class InAppUpdaterContractTests(unittest.TestCase):
    """The app downloads release assets by name; renaming one here must not strand it."""

    def test_updater_asset_names_are_published_with_checksums(self):
        source = (release.APP / "src/updater.rs").read_text(encoding="utf-8")
        names = dict(re.findall(r'pub const ([A-Z_]+): &str = "(Flexspeak-[^"]+|SHA256SUMS\.txt)";', source))
        self.assertEqual(set(names), {"CHECKSUMS", "WINDOWS_EXE", "WINDOWS_ZIP", "MACOS_DMG", "LINUX_PACKAGE", "LINUX_TARBALL"})
        self.assertEqual(names.pop("CHECKSUMS"), "SHA256SUMS.txt")
        for name in names.values():
            (self.root / name).write_bytes(name.encode())
        (self.root / "Flexspeak-windows-x64.zip").write_bytes(b"zip")
        (self.root / "THIRD-PARTY-LICENSES.txt").write_bytes(b"notices")
        packages = {name for platform in release.PLATFORMS.values() for name in platform["packages"]}
        self.assertTrue(set(names.values()) <= packages)
        switches = self.root / "platforms.json"
        switches.write_text(json.dumps({**dict.fromkeys(release.PLATFORMS, True), "ios": False}), encoding="utf-8")
        with patch.object(release, "OUTPUT", self.root), patch.object(release, "SWITCHES", switches):
            release.checksums()
        listed = {line.split("  ", 1)[1] for line in (self.root / "SHA256SUMS.txt").read_text(encoding="utf-8").splitlines()}
        self.assertTrue(set(names.values()) <= listed)

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)

    def test_updater_reads_the_tag_the_workflow_creates(self):
        workflow = (release.ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        self.assertIn('tag="v${version}-build.${GITHUB_RUN_NUMBER}"', workflow)
        self.assertIn('-f tag_name="$tag" -F draft=false -f make_latest="$latest"', workflow)

    def test_publishing_takes_turns_and_never_goes_backwards(self):
        workflow = (release.ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        before, publish = workflow.split("\n  publish:\n")
        # A newer push cancels the older one's test and builds, never a publish: that queues.
        self.assertNotIn("\nconcurrency:\n", before)
        self.assertIn("    concurrency:\n      group: release-test\n      cancel-in-progress: true\n", before)
        self.assertIn("      group: release-build-${{ matrix.platform }}\n      cancel-in-progress: true\n", before)
        self.assertIn("    concurrency:\n      group: release-publish\n      queue: max\n", publish)
        self.assertIn("    needs: [platforms, test, build]\n", publish)
        # The test may be skipped, but only for files a pull request already passed on. Nothing
        # else may be missing.
        condition = " ".join(re.search(r"\n    if: >-\n((?:      .+\n)+)    environment: release\n", publish)[1].split())
        self.assertEqual(condition, (
            "!cancelled() && github.ref == 'refs/heads/main' "
            "&& needs.platforms.result == 'success' && needs.build.result == 'success' "
            "&& (needs.test.result == 'success' "
            "|| (needs.test.result == 'skipped' && needs.platforms.outputs.tested == 'true'))"))
        self.assertIn("    if: github.ref == 'refs/heads/main' && needs.platforms.outputs.tested != 'true'\n", before)
        # A quick build can publish before an older, slower one.
        self.assertIn("(( BASH_REMATCH[1] > GITHUB_RUN_NUMBER ))", publish)
        self.assertIn("(( GITHUB_RUN_NUMBER < $(cat homebrew-tap/.release-run) ))", publish)

    def test_a_release_is_tested_on_one_platform_from_the_checks_cache(self):
        workflow = (release.ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        test = workflow.split("\n  test:\n")[1].split("\n  build:\n")[0]
        self.assertNotIn("uses: ./.github/workflows", workflow)
        self.assertIn("runs-on: ${{ needs.platforms.outputs.test-os }}\n", test)
        self.assertIn("shared-key: ${{ needs.platforms.outputs.test-cache }}\n", test)
        self.assertIn("save-if: false\n", test)
        # The checks' command (ship.py app), so the self-hosted runner reuses their build directory.
        self.assertIn(f"run: {' '.join(ship.APP_TEST)}\n", test)
        directory = "run: ./.github/runner/build-directory.ps1 checks\n"
        self.assertIn(directory, test)
        # rust-cache keys on Cargo's environment and the workspace: the cache is only found
        # with the checks' own setup, on whichever platform the test lands.
        checks = (release.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        check = checks.split("\n  check:\n")[1].split("\n  passed:\n")[0]
        env = re.search(r"\n    env:\n((?:      .+\n)+)", check)[1]
        for line in env.splitlines():
            if not line.lstrip().startswith("#"):
                self.assertIn(line + "\n", test)
        for setup in ("drive-size: 20GB",
                      "workspaces: ${{ env.DEV_DRIVE_WORKSPACE || '.' }}"):
            self.assertIn(setup, check)
            self.assertIn(setup, test)
        self.assertIn("shared-key: ${{ matrix.cache }}\n", check)
        self.assertIn("run: python scripts/ship.py app\n", check)
        self.assertIn(directory, check)
        # Both workflows build their matrix from the switch file.
        self.assertIn("matrix: ${{ fromJSON(needs.platforms.outputs.matrix) }}\n", check)
        build = workflow.split("\n  build:\n")[1].split("\n  publish:\n")[0]
        self.assertIn("run: ./.github/runner/build-directory.ps1 release\n", build)
        self.assertIn("matrix: ${{ fromJSON(needs.platforms.outputs.matrix) }}\n", build)

    def test_documentation_alone_releases_nothing_but_shipped_files_do(self):
        workflow = (release.ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        paths = re.search(r"\n    paths:\n((?:      - .+\n)+)", workflow)[1]
        patterns = [line.split("#")[0].strip()[2:].strip("'") for line in paths.splitlines()]
        self.assertEqual(patterns[:3], ["**", "!docs/**", "!**.md"])
        shipped = {"apps/desktop/CHANGELOG.md", "docs/releases.md"}  # the app's notes, the tap's README
        source = (release.ROOT / "scripts/release.py").read_text(encoding="utf-8")
        shipped.update(re.findall(r'ROOT / "([^"]+\.md)"', source))
        self.assertLessEqual({"README.md", "apps/desktop/assets/webrtc/LICENSE.md"}, shipped)
        self.assertEqual(set(patterns[3:]), shipped)

    def test_checks_run_after_every_merge_and_report_one_status(self):
        checks = (release.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        self.assertIn("\n  pull_request:\n  push:\n    branches: [main]\n", checks)
        self.assertNotIn("workflow_call", checks)
        self.assertIn("    name: Checks passed\n    needs: [platforms, format, check]\n    if: always()\n", checks)
        self.assertIn('[ "$PLATFORMS" = success ] && [ "$FORMAT" = success ] && [ "$RESULT" = "$EXPECTED" ]', checks)
        # After a merge the self-hosted runner's platform is left out; an empty matrix skips
        # the job, and only then does a skipped job pass.
        self.assertIn("github.event_name == 'push' && '--hosted'", checks)
        self.assertIn("""    if: needs.platforms.outputs.matrix != '{"include":[]}'\n""", checks)
        self.assertIn("""EXPECTED: ${{ needs.platforms.outputs.matrix == '{"include":[]}' && 'skipped' || 'success' }}""", checks)
        source = (release.APP / "src/updater.rs").read_text(encoding="utf-8")
        self.assertIn('split_once("-build.")', source)
        self.assertIn("releases/latest", source)


if __name__ == "__main__":
    unittest.main()
