"""python3 scripts/test_clean_builds.py"""

import fcntl
import os
import tempfile
import time
import unittest
from pathlib import Path

import clean_builds

DAY_S = 24 * 3600


class CleanBuilds(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.target = Path(folder.name)
        self.debug = self.target / "debug"
        self.debug.mkdir()
        (self.debug / ".cargo-lock").touch()

    def unit(self, name, read_days, written_days):
        """A unit whose file was last read and written so many days ago."""
        file = self.debug / name / "out" / "lib.rlib"
        file.parent.mkdir(parents=True)
        file.write_bytes(b"x" * 5000)
        now = time.time()
        os.utime(file, (now - read_days * DAY_S, now - written_days * DAY_S))
        written = now - written_days * DAY_S
        for folder in (file.parent, self.debug / name):
            os.utime(folder, (written, written))
        return self.debug / name

    def test_only_what_no_build_used_for_a_day_goes(self):
        stale = self.unit("build/fades-app/aa", 3, 5)
        cache = self.unit("incremental/app-1", 2, 2)
        read = self.unit("build/fades-app/bb", 0, 5)
        new = self.unit("incremental/app-2", 0, 0)
        clean_builds.main([str(self.target)])
        self.assertEqual([u.exists() for u in (stale, cache, read, new)], [False, False, True, True])

    def test_crates_from_outside_stay_a_week(self):
        stale = self.unit("build/serde/aa", 8, 9)
        recent = self.unit("build/serde/bb", 6, 9)
        clean_builds.main([str(self.target)])
        self.assertEqual([u.exists() for u in (stale, recent)], [False, True])

    def test_release_builds_stay(self):
        stale = self.unit("../release/build/fades-app/aa", 3, 5)
        (self.target / "release" / ".cargo-lock").touch()
        clean_builds.main([str(self.target)])
        self.assertTrue(stale.exists())

    def test_a_folder_a_build_works_in_is_left_alone(self):
        stale = self.unit("build/fades-app/aa", 3, 5)
        with open(self.debug / ".cargo-lock", "rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            clean_builds.main(["--daily", str(self.target)])
            self.assertTrue(stale.exists())
        clean_builds.main(["--daily", str(self.target)])
        self.assertFalse(stale.exists(), "not counted as cleaned before")

    def test_a_dry_run_deletes_nothing_and_daily_is_once_a_day(self):
        stale = self.unit("build/fades-app/aa", 3, 5)
        clean_builds.main(["--dry-run", str(self.target)])
        self.assertTrue(stale.exists())
        (self.target / clean_builds.STAMP).touch()
        clean_builds.main(["--daily", str(self.target)])
        self.assertTrue(stale.exists())


if __name__ == "__main__":
    unittest.main()
