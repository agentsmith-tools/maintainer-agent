#!/usr/bin/env python3
"""start must stop when gh cannot list PRs or issues.

A failed listing used to become an empty tracker, so delta() reported every
open PR and issue as closed and finish() kept that as the baseline.
Run: python3 -B tests/test_snapshot_gh_failure.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and
this checkout otherwise.
"""
import importlib.machinery
import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = (Path(os.environ["MX_TREE"]).resolve() if os.environ.get("MX_TREE")
        else Path(__file__).resolve().parent.parent)


def load_maintainer(repo: Path, state: Path):
    os.environ["MAINTAINER_REPO"] = str(repo)
    os.environ["MAINTAINER_STATE"] = str(state)
    sys.argv = ["maintainer", "--help"]
    path = str(ROOT / "bin" / "maintainer")
    loader = importlib.machinery.SourceFileLoader("maintainer_under_test", path)
    spec = importlib.util.spec_from_loader("maintainer_under_test", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


class StartGhFailure(unittest.TestCase):
    def setUp(self):
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        argv = mock.patch.object(sys, "argv", list(sys.argv))
        argv.start()
        self.addCleanup(argv.stop)
        self.tmp = Path(tempfile.mkdtemp(prefix="start-gh-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.state = self.tmp / "state"
        self.mx = load_maintainer(self.tmp, self.state)

    def test_failed_listing_stops_start_and_writes_no_pending_file(self):
        real_spawn = self.mx._spawn

        def fake_spawn(args, **kw):
            # gh exits 1 for every call, which is what a rate limit or a bad
            # token looks like. Everything else goes to the real spawner.
            if args and args[0] == "gh":
                return subprocess.CompletedProcess(args, 1, "", "gh: HTTP 401\n")
            return real_spawn(args, **kw)

        # refresh() is git work that this test does not need; stub it out.
        with mock.patch.object(self.mx, "_spawn", side_effect=fake_spawn), \
             mock.patch.object(self.mx, "refresh",
                               return_value=("0" * 40, "0" * 40, [], [])), \
             mock.patch.object(self.mx, "TASKS", ("review",)):
            with self.assertRaises(SystemExit):
                self.mx.cmd_start("review")
        pending = list(self.state.glob("pending-*.json")) if self.state.exists() else []
        self.assertEqual(pending, [], "start wrote a pending file after gh failed")


if __name__ == "__main__":
    unittest.main()
