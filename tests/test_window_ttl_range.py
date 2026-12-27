#!/usr/bin/env python3
"""`lease take --window` must refuse a MERGE_WINDOW_TTL_SECONDS below 1, and write no window lease.

A window written with a TTL of 0 or below has already expired, so a second actor takes
it over at once and both update or merge (the overlap #315 added the window to prevent).
An explicit --ttl already rejects zero; the default path must too.
Run: python3 -B tests/test_window_ttl_range.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and
this checkout otherwise.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = (Path(os.environ["MX_TREE"]).resolve() if os.environ.get("MX_TREE")
        else Path(__file__).resolve().parent.parent)


class WindowTtlRange(unittest.TestCase):
    def test_zero_default_ttl_is_refused_and_writes_no_window(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "home"
            (home / ".local/share/maintainer/profiles/lease").mkdir(parents=True)
            (home / ".local/share/maintainer/profiles/lease/profile.env").write_text("")
            state = Path(tmp) / "state"
            state.mkdir()
            env = {
                "HOME": str(home),
                "PATH": os.environ.get("PATH", ""),
                "MAINTAINER_PROFILE": "lease",
                "MAINTAINER_STATE": str(state),
                "MAINTAINER_SLUG": "o/r",
                "MAINTAINER_REPO": "/tmp",
                "MAINTAINER_ACCOUNT": "t",
                "MAINTAINER_IN_RUN": "magent/review",
                "MAINTAINER_MERGE_WINDOW_TTL_SECONDS": "0",
            }
            r = subprocess.run([sys.executable, "-B", str(ROOT / "bin" / "maintainer"),
                                "lease", "take", "--window", "--for", "run:A"],
                               env=env, capture_output=True, text=True)
            out = r.stdout + r.stderr
            self.assertNotEqual(r.returncode, 0,
                                f"take --window with MERGE_WINDOW_TTL_SECONDS=0: expected a non-zero exit, got 0: {out!r}")
            self.assertIn("MERGE_WINDOW_TTL_SECONDS", out,
                          f"take --window with TTL 0: the message does not name the setting: {out!r}")
            self.assertFalse((state / "leases" / "window.json").exists(),
                             "take --window with TTL 0 wrote a window lease that has already expired")


if __name__ == "__main__":
    unittest.main()
