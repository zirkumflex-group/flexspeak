import os
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

import scenes


class ScenesTests(unittest.TestCase):
    before = scenes.read("chat\t1180x790\taa\nchat\t900x700, light\tab\nhome\t1180x790\tba\nhome\t900x700, light\tbb\n"
                         "old\t1180x790\tca")

    def test_only_what_looks_different_is_listed(self):
        after = scenes.read("chat\t1180x790\taa\nchat\t900x700, light\tff\nhome\t1180x790\tba\n"
                            "home\t900x700, light\tbb\nnew\t1180x790\tda")
        self.assertEqual(scenes.differences(self.before, after), ({"chat": ["900x700, light"]}, ["new"], ["old"]))
        self.assertEqual(scenes.differences(self.before, self.before), ({}, [], []))

    def test_scenes_that_differ_in_some_windows_say_which(self):
        changed = {"chat": ["900x700, light"], "home": ["1180x790", "900x700, light"], "log": ["900x700, light"]}
        self.assertEqual(list(scenes.told(changed, 2)), ["Changed: home", "Only at 900x700, light: chat, log"])

    def test_a_picture_shows_the_change(self):
        for where, shot in ((["760x560", "1180x790"], ("chat", "1180x790")), (["760x560"], ("chat", "760x560")),
                            (["900x700, light"], ("chat-light", "900x700")), (["760x560, longest names"], None)):
            self.assertEqual(scenes.pictured("chat", where), shot)

    def test_numbers_go_after_a_week(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(scenes, "PLACE", Path(folder)):
            old, new = Path(folder, "old.txt"), Path(folder, "new.txt")
            for file in (old, new):
                file.touch()
            os.utime(old, (time.time() - 8 * 24 * 3600,) * 2)
            scenes.tidy()
            self.assertEqual((old.exists(), new.exists()), (False, True))

    def test_the_test_writes_down_the_windows_named_here(self):
        """Both sides know them by the same names, and the test by its own."""
        test = (scenes.ship.ROOT / "apps/desktop/src/ui/scenes/tests/fit.rs").read_text(encoding="utf-8")
        for window in scenes.WINDOWS:
            self.assertIn(f'"{window}"', test)
        self.assertIn(f"fn {scenes.TEST.rsplit('::', 1)[1]}()", test)
        self.assertIn('"FLEXSPEAK_SCENES"', test)


if __name__ == "__main__":
    unittest.main()
