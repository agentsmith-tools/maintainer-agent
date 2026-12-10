#!/usr/bin/env python3
"""refresh() must survive a ref whose object an unclean shutdown took, and harden git's writes.

On 2026-12-05 the laptop lost power at 21:41:27, 24 seconds after three review runs started.
The next morning every refresh of the mojo-dllm checkout stopped on
`fatal: bad object refs/heads/p325` and five runs failed with an alert until somebody dropped
the ref by hand. git's default is core.fsync=committed,-loose-object: a fetch of fewer than 100
objects (a pull request head, the usual case) is written as loose objects that are not flushed,
and the ref that names them is. After a power cut the ref can outlive its object.

Run: python3 -B tests/test_refresh_broken_refs.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and this checkout
otherwise.
"""
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_refresh_pr_fetch import git, load_maintainer  # noqa: E402

PR = 41


def lose_object(repo: Path, sha: str) -> None:
    """What the power cut did: the loose object file never reached the disk."""
    path = repo / ".git" / "objects" / sha[:2] / sha[2:]
    os.chmod(path.parent, 0o755)
    path.unlink()


class RefreshAfterAnUncleanShutdown(unittest.TestCase):
    def setUp(self):
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        argv = mock.patch.object(sys, "argv", list(sys.argv))
        argv.start()
        self.addCleanup(argv.stop)
        self.tmp = Path(tempfile.mkdtemp(prefix="refresh-broken-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.origin = self.tmp / "origin.git"
        self.seed = self.tmp / "seed"
        self.clone = self.tmp / "clone"
        git("init", "-q", "--bare", "-b", "main", str(self.origin))
        git("init", "-q", "-b", "main", str(self.seed))
        self.commit_on_seed("v1\n", "init")
        git("remote", "add", "origin", str(self.origin), cwd=self.seed)
        git("push", "-q", "origin", "main", cwd=self.seed)
        # The pull request head: one commit on top of main, kept off main.
        self.commit_on_seed("v2\n", "the pull request")
        git("push", "-q", str(self.origin), f"HEAD:refs/pull/{PR}/head", cwd=self.seed)
        git("reset", "-q", "--hard", "HEAD~1", cwd=self.seed)
        git("clone", "-q", str(self.origin), str(self.clone))
        # An isolated global config would hide a core.fsync the machine sets, so the test
        # measures what the repository itself carries.
        os.environ["GIT_CONFIG_GLOBAL"] = os.devnull
        os.environ["GIT_CONFIG_NOSYSTEM"] = "1"
        self.mod = load_maintainer(self.clone, self.tmp / "state")
        self.mod.REPO = self.clone
        self.mod.gh_list = lambda *a, **k: [{"number": PR, "headRefOid": "0" * 40,
                                             "updatedAt": "2026-01-01T00:00:00Z",
                                             "title": "t", "author": {"login": "a"}}]

    def commit_on_seed(self, text: str, message: str) -> str:
        (self.seed / "f.txt").write_text(text)
        git("add", "f.txt", cwd=self.seed)
        git("commit", "-q", "-m", message, cwd=self.seed)
        return git("rev-parse", "HEAD", cwd=self.seed)

    def fetch_pr_head(self) -> str:
        git("fetch", "-q", "origin", f"refs/pull/{PR}/head:p{PR}", "--force", cwd=self.clone)
        return git("rev-parse", f"p{PR}", cwd=self.clone)

    def test_a_pull_request_ref_whose_object_is_gone_is_dropped_and_fetched_again(self):
        tip = self.fetch_pr_head()
        lose_object(self.clone, tip)
        # The fault is the one the incident logged: a plain fetch cannot get past it.
        broken = subprocess.run(["git", "fetch", "origin", "--prune", "--tags", "--quiet"],
                                cwd=self.clone, capture_output=True, text=True)
        self.assertNotEqual(broken.returncode, 0)
        self.assertIn(f"bad object refs/heads/p{PR}", broken.stderr)

        _, _, _, notes = self.mod.refresh()

        self.assertEqual(git("rev-parse", f"p{PR}", cwd=self.clone), tip,
                         "p41 must be fetched again from origin, not left dropped")
        self.assertEqual(len([n for n in notes if f"refs/heads/p{PR}" in n]), 1,
                         f"the drop must be noted once, got {notes!r}")

    def test_a_remote_tracking_ref_whose_object_is_gone_is_left_to_fetch(self):
        # Measured: git fetch downloads the lost commit itself. Only a local branch stops it, so
        # refs/remotes is not the heal's business and the heal must not touch it.
        new_main = self.commit_on_seed("v3\n", "a merge on main")
        git("push", "-q", "origin", "main", cwd=self.seed)
        git("fetch", "-q", "origin", cwd=self.clone)
        lose_object(self.clone, new_main)
        self.assertEqual(self.mod.heal_broken_refs(), [])

        _, after, _, notes = self.mod.refresh()

        self.assertEqual(after, new_main, "main must fast-forward to the commit that was lost")
        self.assertEqual(notes, [], f"nothing was dropped, so nothing is noted: {notes!r}")

    def test_only_the_pull_request_refs_the_refresh_writes_are_dropped(self):
        fake = "1" * 40
        names = ("refs/heads/main", "refs/heads/work", "refs/heads/pull-notes", "refs/heads/p7-old")
        for ref in names:
            path = self.clone / ".git" / ref
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(fake + "\n")
        dropped = self.mod.heal_broken_refs()
        self.assertEqual(dropped, [], f"a branch a person or the tree sits on is never dropped: {dropped!r}")
        for ref in names:
            self.assertEqual((self.clone / ".git" / ref).read_text().strip(), fake, ref)

    def test_a_symbolic_pn_ref_is_dropped_itself_and_never_the_branch_it_names(self):
        fake = "2" * 40
        (self.clone / ".git" / "refs" / "heads" / "main").write_text(fake + "\n")
        git("symbolic-ref", "refs/heads/p9", "refs/heads/main", cwd=self.clone)
        dropped = self.mod.heal_broken_refs()
        self.assertEqual(dropped, ["refs/heads/p9"])
        self.assertFalse((self.clone / ".git" / "refs" / "heads" / "p9").exists())
        self.assertEqual((self.clone / ".git" / "refs" / "heads" / "main").read_text().strip(), fake)

    def test_a_check_that_cannot_run_raises_instead_of_reading_as_healthy(self):
        self.fetch_pr_head()
        real = self.mod._spawn

        def spawn(args, **kw):
            if tuple(args[:2]) == ("git", "cat-file"):
                return subprocess.CompletedProcess(args, 128, "", "fatal: the object store is unreadable")
            return real(args, **kw)

        with mock.patch.object(self.mod, "_spawn", spawn):
            with self.assertRaises(SystemExit) as caught:
                self.mod.heal_broken_refs()
        self.assertIn("could not check", str(caught.exception))
        self.assertTrue((self.clone / ".git" / "refs" / "heads" / f"p{PR}").exists())

    def test_a_healthy_checkout_drops_nothing(self):
        self.fetch_pr_head()
        self.assertEqual(self.mod.heal_broken_refs(), [])

    def test_every_git_write_of_the_checkout_is_hardened(self):
        self.mod.refresh()
        self.assertEqual(git("config", "--get", "core.fsync", cwd=self.clone), "all")

    def test_a_core_fsync_the_owner_chose_is_left_alone(self):
        git("config", "core.fsync", "committed", cwd=self.clone)
        self.mod.refresh()
        self.assertEqual(git("config", "--get", "core.fsync", cwd=self.clone), "committed")


if __name__ == "__main__":
    unittest.main()
