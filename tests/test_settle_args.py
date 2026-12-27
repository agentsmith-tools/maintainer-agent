#!/usr/bin/env python3
"""Issue #124: `settle` must not ignore its arguments.

`settle --dry-run` and `settle --help` used to run the real assignment when
POST was on, because the dispatch table called cmd_settle() whatever followed
the verb. `--dry-run` must name the assignments and post nothing; any other
argument must be refused with the usage text and post nothing.
"""
import os
import sys
import unittest
from io import StringIO
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_refresh_pr_fetch import load_maintainer  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent


class SettleArguments(unittest.TestCase):
    def setUp(self):
        import tempfile
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        tmp = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: __import__("shutil").rmtree(tmp, ignore_errors=True))
        self.mod = load_maintainer(ROOT, tmp)
        os.environ["MAINTAINER_POST"] = "on"

        ledger = {
            "issues": [{"number": 53, "assignees": []}],
            "held": {"bob": [(53, "answered")]},
            "commenters_on": {53: {"bob"}},
            "closed_by": {},
        }
        self.posts = []

        def spawn(argv, **kw):
            if tuple(argv[:4]) == ("gh", "api", "-X", "POST"):
                self.posts.append(tuple(argv))
            return mock.Mock(returncode=0, stdout="", stderr="")

        def gh_json(*a):
            return ["bob"]  # the read-back (--jq "[.assignees[].login]"): bob is on the issue

        self.patches = [
            mock.patch.object(self.mod, "_offer_ledger", return_value=ledger),
            mock.patch.object(self.mod, "_spawn", side_effect=spawn),
            mock.patch.object(self.mod, "gh_json", side_effect=gh_json),
        ]
        for p in self.patches:
            p.start()
            self.addCleanup(p.stop)

    def run_settle(self, *args):
        out, err = StringIO(), StringIO()
        code = 0
        with mock.patch.object(sys, "argv", ["maintainer", "settle", *args]), \
                mock.patch("sys.stdout", out), mock.patch("sys.stderr", err):
            try:
                self.mod.main()
            except SystemExit as e:
                # A usage error exits with its message as the code; a plain exit(1) has none.
                code = e.code if isinstance(e.code, int) else (0 if e.code is None else 1)
                if isinstance(e.code, str):
                    err.write(e.code)
        return code, out.getvalue() + err.getvalue()

    def test_dry_run_names_the_assignment_and_posts_nothing(self):
        code, out = self.run_settle("--dry-run")
        self.assertEqual(self.posts, [], f"settle --dry-run: POST reached the stub: {self.posts}")
        self.assertEqual(code, 0)
        self.assertIn("would assign", out)

    def test_help_posts_nothing_and_exits_with_usage(self):
        code, out = self.run_settle("--help")
        self.assertEqual(self.posts, [], f"settle --help: POST reached the stub: {self.posts}")
        self.assertNotEqual(code, 0)
        self.assertIn("usage: maintainer settle", out)


if __name__ == "__main__":
    unittest.main()
