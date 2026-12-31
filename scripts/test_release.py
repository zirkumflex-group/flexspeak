import contextlib
import copy
import io
import json
import os
import re
import shutil
import subprocess
import tempfile
import textwrap
from pathlib import Path
import unittest
from unittest.mock import patch
import zipfile

import publish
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
            return release.changelog("0.1.0", number, self.path)

    def test_this_build_and_a_missed_one_come_newest_first_without_the_files_own(self):
        self.assertEqual(self.changelog(26, ["v0.1.0-build.24", "v0.1.0-build.25"]), [
            "# v0.1.0-build.26 · 2026-11-09\n\n## Fixed\n\n- Head fix\n\n",
            "# v0.1.0-build.25 · 2026-11-09\n\n## Changed\n\n- A subject\n\n",
        ])

    def test_commits_without_a_release_of_their_own_are_listed_under_this_build(self):
        # Build 25 was still building (or failed) when build 26 started.
        entries = self.changelog(26, ["v0.1.0-build.23", "v0.1.0-build.24"], (
            "Add themes (#31)\n\nNew: Themes\nFixed: Head fix\n\0\n"
            "Reword the docs (#30)\n\nProse.\n\0\n"
        ))
        self.assertEqual(entries, [
            "# v0.1.0-build.26 · 2026-11-09\n\n## New\n\n- Themes\n\n## Fixed\n\n- Head fix\n\n"])

    def test_two_tags_on_one_commit_both_get_their_entry(self):
        # A manual run releases the same commit again.
        entries = self.changelog(27, ["v0.1.0-build.24", "v0.1.0-build.26"])
        self.assertEqual([entry.split(" · ")[0] for entry in entries], ["# v0.1.0-build.27", "# v0.1.0-build.26"])
        for entry in entries:
            self.assertIn("- Head fix\n", entry)

    def test_a_build_already_in_the_file_is_not_listed_again(self):
        self.assertEqual(self.changelog(24, ["v0.1.0-build.24"]), [])


class StampTests(unittest.TestCase):
    """The build number and notes go into a program that is finished already."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.program = Path(directory.name) / "flexspeak"
        self.space = release.STAMP_MARK.ljust(release.STAMP_ROOM, b"\0")

    def written(self):
        data = self.program.read_bytes()
        at = data.index(release.STAMP_MARK) + len(release.STAMP_MARK)
        length = int.from_bytes(data[at:at + 4], "little")
        return data[at + 4:at + 4 + length].decode()

    def test_only_the_empty_space_changes(self):
        self.program.write_bytes(b"code" + self.space + b"more code")
        release.stamp(self.program, 180, ["# a\n\n", "# b · ü\n\n"])
        self.assertEqual(self.written(), "180\n# a\n\n# b · ü\n\n")
        data = self.program.read_bytes()
        self.assertEqual(len(data), 4 + release.STAMP_ROOM + 9)
        self.assertTrue(data.startswith(b"code" + release.STAMP_MARK) and data.endswith(b"\0more code"))

    def test_a_program_without_exactly_one_empty_space_is_refused(self):
        self.program.write_bytes(self.space)
        release.stamp(self.program, 1)
        stamped = self.program.read_bytes()
        for data in (b"an older program", self.space * 2, stamped, self.space[:-1]):
            self.program.write_bytes(data)
            with self.assertRaisesRegex(ValueError, "empty space"):
                release.stamp(self.program, 2)
            self.assertEqual(self.program.read_bytes(), data)

    def test_the_oldest_notes_make_room(self):
        self.program.write_bytes(self.space)
        entries = [f"# {number} {'x' * 90_000}\n" for number in (3, 2, 1)]
        with contextlib.redirect_stdout(io.StringIO()) as said:
            release.stamp(self.program, 3, entries)
        self.assertEqual(self.written(), "3\n" + entries[0] + entries[1])
        self.assertIn("::warning::", said.getvalue())

    def test_the_app_and_the_script_agree_on_the_space(self):
        source = (release.APP / "src/stamp.rs").read_text(encoding="utf-8")
        mark = re.search(r'let mark: &\[u8; MARK\] = b"([^"]+)";', source)[1]
        self.assertEqual(mark.replace("\\0", "\0").encode(), release.STAMP_MARK)
        self.assertIn(f"const MARK: usize = {len(release.STAMP_MARK)};", source)
        self.assertIn(f"const ROOM: usize = {release.STAMP_ROOM // 1024} * 1024;", source)
        # A number compiled in would be the pull request's, or none.
        for path in (release.APP / "src").rglob("*.rs"):
            self.assertNotIn("NATIVE_VOICE_BUILD_NUMBER", path.read_text(encoding="utf-8"), path)

    def test_a_program_that_ignores_its_stamp_is_not_released(self):
        self.program.write_bytes(self.space)
        for said, fine in (("Flexspeak 0.1.0 · build 987654\nChanges up to build 987654\n", True),
                           ("Flexspeak 0.1.0 · development\nChanges up to build 29\n", False)):
            with patch.object(release, "run") as run:
                run.return_value.stdout = said
                if fine:
                    release.check_stamp(self.program)
                else:
                    with self.assertRaisesRegex(ValueError, "build number"):
                        release.check_stamp(self.program)
        self.assertEqual(self.program.read_bytes(), self.space)  # a copy was stamped

    def test_a_package_says_what_it_is(self):
        stage = self.program.parent
        self.program.write_bytes(self.space)
        release.write_info(stage, {"version": "0.1.0", "platform": "win32"})
        release.number_package(stage, self.program, 180, "abc", ["# notes\n"])
        self.assertEqual(json.loads((stage / "BUILD-INFO.json").read_text(encoding="utf-8")),
                         {"version": "0.1.0", "build": 180, "commit": "abc", "platform": "win32"})
        self.assertEqual(self.written(), "180\n# notes\n")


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
        (self.work / "build").mkdir()
        self.assertEqual(self.build(), 3)
        # CMake refuses the folder of another version, and on the self-hosted runner it is still there.
        self.assertFalse((self.work / "build").exists())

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
        # Then the job for that runner has to have passed instead (ci.yml).
        self.assertEqual((both["self-hosted"], alone["self-hosted"]), ("true", "true"))
        # Without a self-hosted runner nothing is left out.
        with patch.dict(os.environ, {"FLEXSPEAK_WINDOWS_RUNNER": ""}):
            hosted = self.outputs({"windows": True, "macos": False, "linux": False}, hosted=True)
        self.assertEqual(json.loads(hosted["matrix"])["include"][0]["os"], "windows-2022")
        self.assertEqual(hosted["self-hosted"], "false")
        # Nor is there anything for it to pass while Windows is off.
        with patch.dict(os.environ, {"FLEXSPEAK_WINDOWS_RUNNER": "flexspeak-win"}):
            off = self.outputs({"windows": False, "macos": True, "linux": False}, hosted=True)
        self.assertEqual((off["self-hosted"], off["windows"]), ("false", "false"))

    def test_only_windows_alone_is_released_from_what_the_checks_compiled(self):
        for switches, wanted in (({"windows": True, "macos": False, "linux": False}, "true"),
                                 ({"windows": True, "macos": True, "linux": False}, "false"),
                                 ({"windows": False, "macos": False, "linux": True}, "false")):
            self.assertEqual(self.outputs(switches)["prebuilt"], wanted, switches)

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
        self.assertIn("run: python3 scripts/publish.py prebuilt\n", workflow)
        self.assertIn("run: python3 scripts/publish.py built\n", workflow)
        self.assertIn('tag = f"v{version}-build.{number}"',
                      (release.ROOT / "scripts/publish.py").read_text(encoding="utf-8"))

    def test_publishing_takes_turns_and_never_goes_backwards(self):
        workflow = (release.ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        before, publish = workflow.split("\n  publish:\n")
        # A newer push cancels the older one's test and builds, never a publish: that queues.
        self.assertNotIn("\nconcurrency:\n", before)
        self.assertIn("    concurrency:\n      group: release-test\n      cancel-in-progress: true\n", before)
        self.assertIn("      group: release-build-${{ matrix.platform }}\n      cancel-in-progress: true\n", before)
        # Both ways to a release take the same turns, and only main's.
        quick = before.split("\n  prebuilt:\n")[1].split("\n  platforms:\n")[0]
        for job in (quick, publish):
            self.assertIn("    concurrency:\n      group: release-publish\n      queue: max\n", job)
            self.assertIn("    environment: release\n", job)
        self.assertIn("    needs: [platforms, test, build]\n", publish)
        # The test may be skipped, but only for files a pull request already passed on. Nothing
        # else may be missing.
        condition = " ".join(re.search(r"\n    if: >-\n((?:      .+\n)+)    environment: release\n", publish)[1].split())
        self.assertEqual(condition, (
            "!cancelled() && github.ref == 'refs/heads/main' "
            "&& needs.platforms.result == 'success' && needs.build.result == 'success' "
            "&& (needs.test.result == 'success' "
            "|| (needs.test.result == 'skipped' && needs.platforms.outputs.tested == 'true'))"))
        self.assertIn("&& github.ref == 'refs/heads/main' && needs.platforms.outputs.tested != 'true'\n", before)
        # The slow way is taken when the quick one has said it did nothing, never after it failed
        # halfway, and a manual run, which skips the quick one, still gets there.
        self.assertIn("&& (needs.prebuilt.result == 'skipped' || needs.prebuilt.outputs.published == 'false')\n",
                      before)
        for job in ("test", "build"):
            text = before.split(f"\n  {job}:\n")[1].split("\n    steps:\n")[0]
            self.assertIn("!cancelled() && needs.platforms.result == 'success'", text)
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
        self_hosted = checks.split("\n  self-hosted:\n")[1].split("\n  prebuild:\n")[0]
        prebuild = checks.split("\n  prebuild:\n")[1].split("\n  check:\n")[0]
        check = checks.split("\n  check:\n")[1].split("\n  passed:\n")[0]
        for job in (self_hosted, check):
            env = re.search(r"\n    env:\n((?:      .+\n)+)", job)[1]
            for line in env.splitlines():
                if not line.lstrip().startswith("#"):
                    self.assertIn(line + "\n", test)
            self.assertIn("run: python scripts/ship.py app\n", job)
        for setup in ("drive-size: 20GB",
                      "workspaces: ${{ env.DEV_DRIVE_WORKSPACE || '.' }}"):
            self.assertIn(setup, check)
            self.assertIn(setup, test)
        self.assertIn("shared-key: ${{ matrix.cache }}\n", check)
        self.assertIn(directory, self_hosted)
        # Both workflows build their matrix from the switch file.
        self.assertIn("matrix: ${{ fromJSON(needs.platforms.outputs.matrix) }}\n", check)
        build = workflow.split("\n  build:\n")[1].split("\n  publish:\n")[0]
        # What a pull request compiles for its release is in the folder a release builds in.
        for job in (prebuild, build):
            self.assertIn("run: ./.github/runner/build-directory.ps1 release\n", job)
            self.assertIn("run: python scripts/release.py fetch\n", job)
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
        self.assertIn(
            "    name: Checks passed\n    needs: [platforms, format, self-hosted, check]\n    if: always()\n", checks)
        # The self-hosted runner's platform has a job of its own; an empty matrix skips the job
        # for the others, and only then does a skipped job pass.
        self.assertIn("release.py platforms --hosted $ALL | tee", checks)
        self.assertIn("""    if: needs.platforms.outputs.matrix != '{"include":[]}'\n""", checks)
        self.assertIn("""EXPECTED: ${{ needs.platforms.outputs.matrix == '{"include":[]}' && 'skipped' || 'success' }}""", checks)
        self.assertIn("NEEDED: ${{ needs.platforms.outputs.self-hosted == 'true' && github.event_name != 'push' }}", checks)

    @unittest.skipIf(shutil.which("bash") is None, "no bash")
    def test_nothing_merges_unless_every_job_that_counts_passed(self):
        checks = (release.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        passed = checks.split("\n  passed:\n")[1].split("\n  mark:\n")[0]
        script = textwrap.dedent(passed.split("        run: |\n")[1])
        good = {"PLATFORMS": "success", "FORMAT": "success", "RESULT": "skipped", "EXPECTED": "skipped",
                "SELF_HOSTED": "success", "NEEDED": "true"}
        cases = [(good, True)]
        for name in ("PLATFORMS", "FORMAT", "RESULT", "SELF_HOSTED"):
            cases += [({**good, name: result}, False) for result in ("failure", "cancelled")]
        # Skipped is fine only for what had nothing to do.
        cases += [({**good, "PLATFORMS": "skipped"}, False), ({**good, "SELF_HOSTED": "skipped"}, False),
                  ({**good, "SELF_HOSTED": "skipped", "NEEDED": "false"}, True),
                  ({**good, "SELF_HOSTED": "failure", "NEEDED": "false"}, False),
                  ({**good, "RESULT": "success"}, False), ({**good, "RESULT": "success", "EXPECTED": "success"}, True),
                  ({**good, "EXPECTED": "success"}, False)]
        # All in one bash, as GitHub runs each: starting one takes a moment on Windows.
        steps = "\n".join(
            "(" + " ".join(f"export {name}={value};" for name, value in case.items())
            + f' bash -e -c "$SCRIPT" > /dev/null; echo $?)' for case, _ in cases)
        done = subprocess.run([shutil.which("bash"), "-c", steps], env={**os.environ, "SCRIPT": script},
                              capture_output=True, text=True, timeout=120)
        answers = [line == "0" for line in done.stdout.split()]
        self.assertEqual(len(answers), len(cases), done.stderr)
        for (case, fine), answer in zip(cases, answers):
            self.assertEqual(answer, fine, case)

    def test_no_job_is_skipped_only_because_one_far_before_it_was(self):
        # GitHub puts success() before an `if` that has no such function, and that is false as soon
        # as any job in the whole chain before it was skipped, as one always is in both of these.
        for name in ("ci.yml", "release.yml"):
            text = (release.ROOT / ".github/workflows" / name).read_text(encoding="utf-8").split("\njobs:\n")[1]
            parts = re.split(r"^  ([\w-]+):\n", text, flags=re.M)[1:]
            jobs = {}
            for job, body in zip(parts[::2], parts[1::2]):
                needs = re.search(r"^    needs: \[(.+)\]$", body, re.M)
                rule = re.search(r"^    if: (.+(?:\n      .+)*)", body, re.M)
                jobs[job] = (needs[1].split(", ") if needs else [], rule[1] if rule else "")

            def before(job):
                return {found for need in jobs[job][0] for found in {need, *before(need)}}

            self.assertGreater(len(jobs), 4)
            for job, (_, rule) in jobs.items():
                if any(jobs[earlier][1] for earlier in before(job)):
                    self.assertRegex(rule, r"!cancelled\(\)|always\(\)", f"{job} in {name}")

    def test_the_checks_check_out_the_same_way(self):
        checks = (release.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        steps = re.findall(r"      - name: Check out\n((?:        .+\n)+)", checks)
        self.assertEqual(len(steps), 2)
        self.assertEqual(steps[0], steps[1])
        self.assertIn("TOKEN: ${{ github.token }}\n", steps[0])

    def test_only_required_checks_are_called_passed(self):
        # `ship.py follow` gives up when a check with such a name fails.
        for path in sorted((release.ROOT / ".github/workflows").glob("*.yml")):
            names = re.findall(r"^    name: (.+ passed)$", path.read_text(encoding="utf-8"), re.M)
            self.assertLessEqual(set(names), {"Checks passed", "Backend passed", "Description passed"}, path.name)

    def test_the_self_hosted_runner_works_for_the_same_people_everywhere(self):
        lists = []
        for path in ("workflows/ci.yml", "workflows/release.yml"):
            text = (release.ROOT / ".github" / path).read_text(encoding="utf-8")
            lists += re.findall(r"contains\(fromJSON\('(\[.+?\])'\), github\.(actor|triggering_actor)\)", text)
        # The platforms job of both, and the checks' two jobs on that runner.
        self.assertEqual([who for _, who in lists], ["actor", "triggering_actor"] * 4)
        hook = (release.ROOT / ".github/runner/oem/allow-job.ps1").read_text(encoding="utf-8")
        allowed = re.findall(r"'([^']+)'", re.search(r"\$allowed = @\((.+)\)", hook)[1])
        for people, _ in lists:
            self.assertEqual(json.loads(people), allowed)
        self.assertEqual(list(publish.TRUSTED), allowed)
        checks = (release.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        for job in ("self-hosted", "prebuild"):
            condition = checks.split(f"\n  {job}:\n")[1].split("\n    runs-on:")[0]
            self.assertIn("vars.WINDOWS_RUNNER != ''", condition)
            self.assertIn("github.event.pull_request.head.repo.full_name == github.repository", condition)

    def test_the_app_reads_the_tags_and_the_latest_release(self):
        updater = release.APP / "src/updater"
        self.assertIn('split_once("-build.")', (updater / "releases.rs").read_text(encoding="utf-8"))
        self.assertIn("releases/latest", (updater / "checking.rs").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
