#!/usr/bin/env python3
"""gc must refuse a RETENTION_DAYS below 1, and must not delete anything when it does.

A value of 0 puts the cutoff at now, and a negative value puts it in the future,
so every log and draft (including the run in progress) counted as expired.
Run: python3 -B tests/test_gc_retention_range.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and
this checkout otherwise.
"""
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = (Path(os.environ["MX_TREE"]).resolve() if os.environ.get("MX_TREE")
        else Path(__file__).resolve().parent.parent)


def run_gc(state: Path, home: Path, days: str, *args: str):
    env = {
        "HOME": str(home),
        "PATH": os.environ.get("PATH", ""),
        "MAINTAINER_PROFILE": "gc",
        "MAINTAINER_STATE": str(state),
        "MAINTAINER_SLUG": "o/r",
        "MAINTAINER_REPO": "/tmp",
        "MAINTAINER_ACCOUNT": "t",
        "MAINTAINER_RETENTION_DAYS": days,
    }
    return subprocess.run([sys.executable, "-B", str(ROOT / "bin" / "maintainer"), "gc", *args],
                          env=env, capture_output=True, text=True)


class GcRetentionRange(unittest.TestCase):
    def check(self, days: str, *args: str):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "home"
            (home / ".local/share/maintainer/profiles/gc").mkdir(parents=True)
            (home / ".local/share/maintainer/profiles/gc/profile.env").write_text("")
            state = Path(tmp) / "state"
            (state / "logs").mkdir(parents=True)
            log = state / "logs" / "live.log"
            log.write_text("x\n")  # fresh: written just now
            r = run_gc(state, home, days, *args)
            out = r.stdout + r.stderr
            self.assertNotEqual(r.returncode, 0,
                                f"gc with RETENTION_DAYS={days}: expected a non-zero exit, got {r.returncode}")
            self.assertIn("RETENTION_DAYS", out,
                          f"gc with RETENTION_DAYS={days}: the message does not name the setting: {out!r}")
            self.assertTrue(log.exists(),
                            f"gc with RETENTION_DAYS={days}: removed a fresh log")

    def test_zero_is_refused(self):
        self.check("0")

    def test_negative_is_refused(self):
        self.check("-3")

    def test_zero_and_negative_are_refused_under_dry_run_too(self):
        # The guard sits above the dry-run branch. A check skipped for --dry-run would
        # let a rehearsal report every log as expired, and the real run would delete them.
        self.check("0", "--dry-run")
        self.check("-3", "--dry-run")

    def test_one_day_is_accepted_and_keeps_what_is_younger_than_a_day(self):
        # 1 is the smallest value the setting allows. A guard that refuses it (`< 2`, `<= 1`)
        # would stop every profile that keeps logs for a day.
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "home"
            (home / ".local/share/maintainer/profiles/gc").mkdir(parents=True)
            (home / ".local/share/maintainer/profiles/gc/profile.env").write_text("")
            state = Path(tmp) / "state"
            (state / "logs").mkdir(parents=True)
            fresh, old = state / "logs" / "fresh.log", state / "logs" / "old.log"
            fresh.write_text("x\n")
            old.write_text("x\n")
            three_days_ago = time.time() - 3 * 86400
            os.utime(old, (three_days_ago, three_days_ago))
            r = run_gc(state, home, "1")
            out = r.stdout + r.stderr
            self.assertEqual(r.returncode, 0, f"gc with RETENTION_DAYS=1 refused: {out!r}")
            self.assertTrue(fresh.exists(), "gc with RETENTION_DAYS=1 removed a fresh log")
            self.assertFalse(old.exists(), "gc with RETENTION_DAYS=1 kept a log three days old")


if __name__ == "__main__":
    unittest.main()
