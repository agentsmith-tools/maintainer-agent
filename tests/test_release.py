#!/usr/bin/env python3
"""The release workflow and .github/scripts/release.py, which holds its decisions.

A tag is the one thing here that cannot be taken back once people have it, so the cases are the refusals:
a commit that is not on main, a version the tree does not carry, a tag that names something else. The tag
cases push to a real scratch origin. `gh` is a stub that records what it was asked.

Run: python3 -B tests/test_release.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and this checkout otherwise.
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(os.environ.get("MX_TREE") or Path(__file__).resolve().parent.parent)
SCRIPT = ROOT / ".github" / "scripts" / "release.py"
WORKFLOW = ROOT / ".github" / "workflows" / "release.yml"

GH_STUB = """#!/usr/bin/env python3
import os, sys
from pathlib import Path
d = Path(os.environ["GH_STUB"])
args = sys.argv[1:]
with open(d / "calls", "a") as f:
    f.write(" ".join(args) + "\\n")
release = d / "release"          # holds isDraft when a release exists
if args[:2] == ["release", "view"]:
    if not release.exists():
        sys.exit("release not found")
    print(release.read_text())
elif args[:2] == ["release", "create"]:
    if (d / "race").exists():    # somebody else's release landed first
        release.write_text("false")
    if release.exists() or (d / "broken").exists():
        sys.exit("HTTP 422: Release.tag_name already exists")
    release.write_text("false")
    print("https://example.invalid/releases/new")
"""


def changelog(unreleased, *versions):
    out = ["# Changelog", "", "## [Unreleased]", "", unreleased, ""]
    for version, body in versions:
        out += [f"## [{version}] - 2026-01-01", "", body, ""]
    return "\n".join(out)


class Base(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = Path(tempfile.mkdtemp(prefix="release-"))
        cls.addClassCleanup(shutil.rmtree, cls.tmp, ignore_errors=True)
        cls.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        cls.env.update(HOME=str(cls.tmp), GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1",
                       GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid",
                       GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid")
        work = cls.tmp / "work"
        cls.git(cls.tmp, "init", "-q", "-b", "main", str(work))

        def commit(text, message):
            (work / "CHANGELOG.md").write_text(text)
            cls.git(work, "add", "CHANGELOG.md")
            cls.git(work, "commit", "-q", "--allow-empty", "-m", message)
            return cls.git(work, "rev-parse", "HEAD")

        old = ("1.2.0", "- the old thing")
        new = ("1.3.0", "- the new thing")
        cls.old = commit(changelog("", old), "release 1.2.0")
        cls.git(work, "tag", "-a", "-m", "v1.2.0", "v1.2.0")
        cls.release = commit(changelog("", new, old), "release 1.3.0")
        cls.git(work, "checkout", "-q", "-b", "side")
        cls.side = commit(changelog("", new, old) + "side\n", "not on main")
        cls.git(work, "checkout", "-q", "main")
        cls.git(work, "merge", "-q", "--no-ff", "-m", "merge side", "side")
        cls.later = commit(changelog("- a later fix", new, old), "a fix after the release")
        cls.git(work, "checkout", "-q", "-b", "apart", cls.release)
        cls.apart = commit(changelog("", new, old) + "apart\n", "never merged")
        cls.git(work, "checkout", "-q", "main")
        cls.seed = cls.tmp / "seed.git"
        cls.git(cls.tmp, "clone", "-q", "--bare", str(work), str(cls.seed))

    @classmethod
    def git(cls, cwd, *args):
        return subprocess.run(("git", "-C", str(cwd), *args), capture_output=True, text=True, check=True,
                              env=cls.env).stdout.strip()

    def setUp(self):
        # An origin and a checkout of its own per case: a tag one case pushes must not exist in the next.
        here = Path(tempfile.mkdtemp(dir=self.tmp))
        self.origin, self.clone = here / "origin.git", here / "clone"
        shutil.copytree(self.seed, self.origin)
        self.git(here, "clone", "-q", str(self.origin), str(self.clone))
        self.stub = here / "stub"
        self.stub.mkdir()
        (self.stub / "gh").write_text(GH_STUB)
        (self.stub / "gh").chmod(0o755)

    def release_py(self, *args, **env):
        return subprocess.run((sys.executable, "-B", str(SCRIPT), *args), cwd=self.clone, capture_output=True,
                              text=True, env={**self.env, "GH_STUB": str(self.stub),
                                              "PATH": f"{self.stub}{os.pathsep}{self.env['PATH']}", **env})

    def plan(self, version="", sha="", tag="", event="workflow_dispatch", ref="refs/heads/main", ref_name="main"):
        return self.release_py("plan", EVENT=event, REF=ref, REF_NAME=ref_name, VERSION=version, SHA=sha, TAG=tag)

    def refused(self, p, why):
        self.assertEqual((p.returncode, p.stdout), (1, ""), f"not refused: {p.stdout}{p.stderr}")
        self.assertIn(why, p.stderr)
        self.assertTrue(p.stderr.startswith("::error::"), p.stderr)
        self.assertEqual(p.stderr.count("\n"), 1, f"a refusal is one annotation: {p.stderr!r}")

    def origin_tags(self):
        return self.git(self.origin, "for-each-ref", "--format=%(refname:short) %(objectname)", "refs/tags")


class Plan(Base):
    def test_a_release_commit_on_main_is_planned(self):
        want = f"mode=new\ntag=v1.3.0\ncommit={self.release}\n"
        self.assertEqual(self.plan("1.3.0", self.release).stdout, want)
        self.assertEqual(self.plan(" v1.3.0 ", f" {self.release.upper()} ").stdout, want)

    def test_text_that_is_not_a_version_is_refused(self):
        for version in ("1.3", "01.3.0", "1.3.0; id", "1.3.0\nmode=push", "latest"):
            with self.subTest(version=version):
                self.refused(self.plan(version, self.release), "not X.Y.Z")

    def test_anything_but_a_full_commit_sha_is_refused(self):
        for sha in (self.release[:12], "main", "HEAD", f"{self.release}~1"):
            with self.subTest(sha=sha):
                self.refused(self.plan("1.3.0", sha), "not a full 40-character commit SHA")
        tag_object = self.git(self.clone, "rev-parse", "refs/tags/v1.2.0")
        for sha in (tag_object, "0" * 40):
            with self.subTest(sha=sha):
                self.refused(self.plan("1.2.0", sha), "is not a commit")

    def test_a_commit_main_was_never_at_is_refused(self):
        self.refused(self.plan("1.3.0", self.apart), "is not on main")
        # Reachable from main through a merge, but main never pointed at it.
        self.refused(self.plan("1.3.0", self.side), "is not on main")

    def test_the_version_must_be_the_newest_one_at_that_commit(self):
        self.refused(self.plan("1.2.0", self.release), "the newest version in CHANGELOG.md")
        self.refused(self.plan("1.3.0", self.old), "the newest version in CHANGELOG.md")

    def test_unreleased_entries_at_the_commit_are_refused(self):
        self.refused(self.plan("1.3.0", self.later), "has entries under [Unreleased]")

    def test_only_main_can_cut_a_release(self):
        self.refused(self.plan("1.3.0", self.release, ref="refs/heads/side"), "cut from main")

    def test_a_tag_that_names_another_commit_is_refused(self):
        self.git(self.origin, "tag", "v1.3.0", self.old)
        self.refused(self.plan("1.3.0", self.release), "a tag is never moved")

    def test_a_tag_that_already_names_the_commit_is_planned_again(self):
        self.git(self.origin, "tag", "-a", "-m", "v1.3.0", "v1.3.0", self.release)
        self.assertEqual(self.plan("1.3.0", self.release).returncode, 0)

    def test_an_existing_tag_can_be_published_again(self):
        self.assertEqual(self.plan(tag="v1.2.0").stdout, f"mode=tag\ntag=v1.2.0\ncommit={self.old}\n")

    def test_a_tag_that_does_not_exist_is_refused(self):
        for tag in ("v9.9.9", "v1.2.0~0", "v1.2.0^{commit}", "main"):
            with self.subTest(tag=tag):
                self.refused(self.plan(tag=tag), "there is no tag")

    def test_the_two_requests_do_not_mix(self):
        self.refused(self.plan("1.3.0", self.release, tag="v1.2.0"), "`tag` alone")
        for version, sha in (("", ""), ("1.3.0", ""), ("", self.release)):
            with self.subTest(version=version, sha=sha):
                self.refused(self.plan(version, sha), "give `version` and `sha`")

    def test_a_pushed_tag_is_released_as_before(self):
        p = self.plan(event="push", ref="refs/tags/v1.2.0", ref_name="v1.2.0")
        self.assertEqual(p.stdout, f"mode=push\ntag=v1.2.0\ncommit={self.old}\n", p.stderr)


class Notes(Base):
    def test_the_notes_are_the_section_at_that_commit(self):
        # The working tree is at main's tip, where the file says more.
        p = self.release_py("notes", "v1.3.0", self.release)
        self.assertEqual((p.returncode, p.stdout), (0, "- the new thing\n"), p.stderr)

    def test_a_version_without_notes_is_refused(self):
        self.refused(self.release_py("notes", "v1.3.0", self.old), "refusing to invent release notes")


class Tag(Base):
    def test_it_pushes_an_annotated_tag(self):
        p = self.release_py("tag", "v1.3.0", self.release)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(self.git(self.origin, "cat-file", "-t", "refs/tags/v1.3.0"), "tag")
        self.assertEqual(self.git(self.origin, "rev-parse", "v1.3.0^{commit}"), self.release)

    def test_running_it_again_changes_nothing(self):
        self.release_py("tag", "v1.3.0", self.release)
        before = self.origin_tags()
        again = self.release_py("tag", "v1.3.0", self.release)
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertIn("(annotated)", again.stdout)
        self.assertEqual(self.origin_tags(), before)

    def test_a_tag_made_by_hand_is_left_as_it_is(self):
        self.git(self.origin, "tag", "v1.3.0", self.release)
        p = self.release_py("tag", "v1.3.0", self.release)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertIn("lightweight", p.stdout)
        self.assertEqual(self.git(self.origin, "cat-file", "-t", "refs/tags/v1.3.0"), "commit")

    def test_a_tag_is_never_moved(self):
        self.git(self.origin, "tag", "v1.3.0", self.old)
        before = self.origin_tags()
        self.refused(self.release_py("tag", "v1.3.0", self.release), "a tag is never moved")
        self.assertEqual(self.origin_tags(), before)

    def test_a_tag_that_appears_after_the_check_is_not_overwritten(self):
        self.git(self.origin, "tag", "v1.3.0", self.old)
        before = self.origin_tags()
        # A git that sees no tag on origin, as a run does that looked a moment before somebody else pushed one.
        (self.stub / "git").write_text(f'#!/bin/sh\n[ "$1" = ls-remote ] || exec {shutil.which("git")} "$@"\n')
        (self.stub / "git").chmod(0o755)
        self.refused(self.release_py("tag", "v1.3.0", self.release), "origin refused the tag v1.3.0")
        self.assertEqual(self.origin_tags(), before)

    def test_a_push_origin_refuses_is_reported_with_the_way_out(self):
        hook = self.origin / "hooks" / "pre-receive"
        hook.parent.mkdir(exist_ok=True)
        hook.write_text("#!/bin/sh\necho 'refusing to update a workflow' >&2\nexit 1\n")
        hook.chmod(0o755)
        p = self.release_py("tag", "v1.3.0", self.release)
        self.refused(p, "origin refused the tag v1.3.0")
        self.assertIn("refusing to update a workflow", p.stderr)
        self.assertIn("Create the release by hand", p.stderr)
        self.assertNotIn("v1.3.0", self.origin_tags())


class Publish(Base):
    def publish(self):
        return self.release_py("publish", "v1.3.0", "notes.md")

    def calls(self):
        return [c for c in (self.stub / "calls").read_text().splitlines() if not c.startswith("release view")]

    CREATE = "release create v1.3.0 --title v1.3.0 --notes-file notes.md --verify-tag"
    EDIT = "release edit v1.3.0 --notes-file notes.md"

    def test_a_new_release_is_created_for_the_existing_tag(self):
        self.assertEqual(self.publish().returncode, 0)
        self.assertEqual(self.calls(), [self.CREATE])

    def test_a_release_that_exists_gets_the_notes(self):
        (self.stub / "release").write_text("false")
        self.assertEqual(self.publish().returncode, 0)
        self.assertEqual(self.calls(), [self.EDIT])

    def test_a_release_made_during_the_run_gets_the_notes(self):
        (self.stub / "race").touch()
        p = self.publish()
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(self.calls(), [self.CREATE, self.EDIT])

    def test_a_draft_is_published(self):
        (self.stub / "release").write_text("true")
        self.assertEqual(self.publish().returncode, 0)
        self.assertEqual(self.calls(), [self.EDIT + " --draft=false"])

    def test_a_failed_create_with_no_release_fails_the_run(self):
        (self.stub / "broken").touch()
        self.refused(self.publish(), "`gh release create` failed")
        self.assertEqual(self.calls(), [self.CREATE])


class Workflow(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Comments describe the things the cases look for, so they go first.
        cls.text = "".join(line for line in WORKFLOW.read_text().splitlines(keepends=True)
                           if not line.lstrip().startswith("#"))
        head, jobs = cls.text.split("\njobs:\n")
        cls.head = head
        parts = re.split(r"(?m)^  ([a-z_-]+):\n", jobs)
        cls.jobs = dict(zip(parts[1::2], parts[2::2]))

    def run_blocks(self):
        lines = self.text.splitlines()
        for i, line in enumerate(lines):
            m = re.match(r"^(\s*(?:- )?)run:\s*(.*)$", line)
            if not m:
                continue
            if not m[2].startswith(("|", ">")):
                yield m[2]
                continue
            body = []
            for more in lines[i + 1:]:
                if more.strip() and len(more) - len(more.lstrip()) <= len(m[1]):
                    break
                body.append(more)
            yield "\n".join(body)

    def test_a_hand_pushed_tag_and_the_manual_form_both_trigger_it(self):
        self.assertIn('push:\n    tags: ["v*"]\n', self.head)
        self.assertEqual(re.findall(r"(?m)^      ([a-z]+):\n", self.head), ["version", "sha", "tag"])

    def test_no_expression_is_pasted_into_a_shell(self):
        blocks = list(self.run_blocks())
        self.assertGreaterEqual(len(blocks), 7)
        for block in blocks:
            self.assertNotIn("${{", block)

    def test_only_publish_can_write_and_it_waits_for_the_gates(self):
        self.assertIn("\npermissions:\n  contents: read\n", self.head)
        self.assertEqual(list(self.jobs), ["plan", "gates", "publish"])
        self.assertEqual([j for j, body in self.jobs.items() if "write" in body], ["publish"])
        self.assertIn("needs: [plan, gates]\n", self.jobs["publish"])
        self.assertNotIn("if: always()", self.jobs["publish"])

    def test_the_gates_run_the_released_commit_without_a_credential(self):
        self.assertIn("ref: ${{ needs.plan.outputs.commit }}\n", self.jobs["gates"])
        self.assertIn("persist-credentials: false\n", self.jobs["gates"])
        for gate in ("tests/run-tests.sh", "evals/run-evals.sh", "scripts/check_claims.sh"):
            self.assertIn(gate, self.jobs["gates"])
        # The jobs that hold the script take it from the workflow's own commit, so an old commit can be released.
        for job in ("plan", "publish"):
            self.assertNotIn("ref:", self.jobs[job])

    def test_the_tag_is_made_only_for_a_new_release(self):
        steps = [s for s in self.jobs["publish"].split("\n      - ") if "release.py tag " in s]
        self.assertEqual(len(steps), 1)
        self.assertIn("if: needs.plan.outputs.mode == 'new'\n", steps[0])


if __name__ == "__main__":
    unittest.main()
