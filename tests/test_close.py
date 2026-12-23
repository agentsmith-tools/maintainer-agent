#!/usr/bin/env python3
"""`maintainer close`: an issue is closed only when a merged commit fixed it and nobody holds it (#421).

The issues task is told to close a fixed issue and every wall denies `gh issue close`, so runs left the
close to a person. The verb is the one way through, so each refusal is a case: a commit that is not on
the default branch, a comment that does not name it, an issue that is assigned, claimed or covered by an
open pull request, and every answer it cannot get.

Run: python3 -B tests/test_close.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and this checkout otherwise.
"""
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_refresh_pr_fetch import load_maintainer  # noqa: E402


def git(cwd, *args):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid", GIT_COMMITTER_NAME="t",
               GIT_COMMITTER_EMAIL="t@example.invalid")
    return subprocess.run(("git", "-C", str(cwd), "-c", "commit.gpgsign=false", *args), capture_output=True,
                          text=True, check=True, env=env).stdout.strip()


class Close(unittest.TestCase):
    def setUp(self):
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        for name in [k for k in os.environ if k.startswith("GIT_")]:
            del os.environ[name]
        argv = mock.patch.object(sys, "argv", list(sys.argv))
        argv.start()
        self.addCleanup(argv.stop)
        self.tmp = Path(tempfile.mkdtemp(prefix="close-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        origin = self.tmp / "origin"
        origin.mkdir()
        git(origin, "init", "-q", "-b", "main")
        (origin / "f").write_text("a\n")
        git(origin, "add", "f")
        git(origin, "commit", "-q", "-m", "one")
        self.merged = git(origin, "rev-parse", "HEAD")
        git(origin, "checkout", "-q", "-b", "side")
        (origin / "f").write_text("b\n")
        git(origin, "commit", "-q", "-am", "two")
        self.unmerged = git(origin, "rev-parse", "HEAD")
        git(origin, "checkout", "-q", "main")
        git(self.tmp, "clone", "-q", str(origin), "repo")
        git(self.tmp / "repo", "fetch", "-q", "origin", "side")

        os.environ["MAINTAINER_POST"] = "on"
        os.environ["CLAIM_LABEL"] = "claimed"
        os.environ["HOME"] = str(self.tmp / "home")
        self.mod = load_maintainer(self.tmp / "repo", self.tmp / "state")
        patch = mock.patch.object(self.mod, "SLUG", "o/r")
        patch.start()
        self.addCleanup(patch.stop)
        self.issue = {"state": "OPEN", "assignees": [], "labels": []}
        self.prs = []
        self.branch = "main"
        self.writes = []
        self.fail = set()
        self.stays_open = False
        self.comments = []

        def gh_json(*args):
            if args[:2] == ("repo", "view"):
                return None if "repo" in self.fail else {"defaultBranchRef": {"name": self.branch}}
            if args[:2] == ("issue", "view"):
                if "issue" in self.fail:
                    return None
                return dict(self.issue)
            raise AssertionError(args)

        real_spawn = self.mod._spawn

        def spawn(cmd, **kw):
            if cmd[0] != "gh":
                return real_spawn(cmd, **kw)
            self.writes.append(tuple(cmd))
            if "PATCH" in cmd and not self.stays_open:
                self.issue["state"] = "CLOSED"
            rc = 1 if ("comment" in self.fail and "POST" in cmd) else 0
            return subprocess.CompletedProcess(cmd, rc, "{}", "boom\n" if rc else "")

        def gh_ndjson(*args):
            return None if "comments" in self.fail else list(self.comments)

        for name, value in (("gh_json", gh_json), ("_spawn", spawn),
                            ("_gh_ndjson", gh_ndjson), ("_owner", lambda: "boss"),
                            ("_open_prs", lambda: None if "prs" in self.fail else list(self.prs))):
            p = mock.patch.object(self.mod, name, value)
            p.start()
            self.addCleanup(p.stop)
        self.body = self.tmp / "body.md"
        self.body.write_text(f"Fixed by {self.merged[:8]}.\n")

    def close(self, issue="12", sha=None, body=None):
        out, err = io.StringIO(), io.StringIO()
        code = 0
        with redirect_stdout(out), redirect_stderr(err):
            try:
                self.mod.cmd_close([issue, "--commit", sha or self.merged, "--body-file", str(body or self.body)])
            except SystemExit as e:
                code = e.code
        return code, out.getvalue() + str(code if isinstance(code, str) else "")

    def refused(self, needle, **kw):
        code, text = self.close(**kw)
        self.assertNotEqual(code, 0, text)
        self.assertIn(needle, text)
        self.assertEqual(self.writes, [], "a refusal wrote to the tracker")

    def test_a_fixed_free_issue_is_commented_and_closed_as_completed(self):
        code, text = self.close()
        self.assertEqual(code, 0, text)
        self.assertEqual(len(self.writes), 2, self.writes)
        self.assertIn("repos/o/r/issues/12/comments", self.writes[0])
        self.assertIn("state_reason=completed", self.writes[1])
        self.assertIn("#12 closed", text)

    def test_an_issue_offered_in_a_comment_is_refused(self):
        # No assignee and no label: only the thread says who holds it.
        self.comments = [{"u": "boss", "b": "@Friend this one is yours if you want it", "at": "2026-12-01T00:00:00Z"}]
        self.refused("is held by @friend")

    def test_a_released_offer_does_not_hold_the_issue(self):
        self.comments = [{"u": "boss", "b": "@friend this one is yours", "at": "2026-12-01T00:00:00Z"},
                         {"u": "boss", "b": f"@friend released {self.mod.RELEASE_MARKER}", "at": "2026-12-09T00:00:00Z"}]
        code, text = self.close()
        self.assertEqual(code, 0, text)

    def test_comments_nobody_can_read_refuse(self):
        self.fail.add("comments")
        self.refused("could not read the comments")

    def test_a_commit_that_is_not_on_the_default_branch_is_refused(self):
        self.body.write_text(f"Fixed by {self.unmerged[:8]}.\n")
        self.refused("is not on main", sha=self.unmerged)

    def test_a_commit_nobody_has_is_refused(self):
        self.body.write_text("Fixed by 0123456.\n")
        self.refused("no such commit", sha="0123456" + "0" * 33)

    def test_a_comment_that_does_not_name_the_commit_is_refused(self):
        self.body.write_text("Fixed.\n")
        self.refused("does not name")

    def test_an_assigned_issue_is_refused(self):
        self.issue["assignees"] = [{"login": "kim"}]
        self.refused("assigned to kim")

    def test_a_claimed_issue_is_refused(self):
        self.issue["labels"] = [{"name": "claimed"}]
        self.refused("claimed")

    def test_a_reservation_label_is_refused(self):
        self.issue["labels"] = [{"name": "for:kim"}]
        self.refused("for:kim")

    def test_an_open_pull_request_that_closes_it_is_refused(self):
        self.prs = [{"number": 61, "author": {"login": "kim"}, "title": "fix", "body": "Closes #12"}]
        self.refused("#61")

    def test_a_pull_request_closing_another_issue_does_not_block(self):
        self.prs = [{"number": 61, "author": {"login": "kim"}, "title": "fix", "body": "Closes #13"}]
        code, text = self.close()
        self.assertEqual(code, 0, text)

    def test_a_closed_issue_is_refused(self):
        self.issue["state"] = "CLOSED"
        self.refused("is not open")

    def test_an_unreadable_issue_is_refused(self):
        self.fail = {"issue"}
        self.refused("could not read")

    def test_unreadable_pull_requests_are_refused(self):
        self.fail = {"prs"}
        self.refused("could not list")

    def test_an_unreadable_default_branch_is_refused(self):
        self.fail = {"repo"}
        self.refused("default branch")

    def test_post_off_writes_nothing_and_says_what_it_would_do(self):
        os.environ["MAINTAINER_POST"] = "off"
        code, text = self.close()
        self.assertEqual(code, 0, text)
        self.assertEqual(self.writes, [])
        self.assertIn("would", text)

    def test_a_failed_comment_leaves_the_issue_open(self):
        self.fail = {"comment"}
        code, text = self.close()
        self.assertNotEqual(code, 0, text)
        self.assertEqual(len(self.writes), 1, "it closed an issue whose comment never posted")

    def test_a_close_that_does_not_read_back_closed_is_reported(self):
        self.stays_open = True
        code, text = self.close()
        self.assertNotEqual(code, 0, text)
        self.assertIn("still open", text)


if __name__ == "__main__":
    unittest.main()
