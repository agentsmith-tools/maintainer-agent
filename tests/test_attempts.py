#!/usr/bin/env python3
"""`maintainer attempts`: a pull request held for a gate fault is verified again when the gate changes.

The verify gate records what each attempt ended in (`record`), and the review run asks
`retry` which pull requests to verify again. The cases drive cmd_attempts with a scripted
`gh` and a scripted gate, so each one states which gate verbs a pass may call and which
lines it may print. The rule under test:

  - a pull request at an unchanged head is verified again when its last attempt had class
    env or no-suite and the gate fingerprint has changed since, once per head and fingerprint;
  - a pass record never repeats, and neither does a failure of the pull request's own test;
  - a BEHIND pull request whose last review is an approval at its head goes through
    `maintainer-merge update`, and the new head is verified; a COMMENTED one is not updated
    (that update refuses on a base that requires a review), and a COMMENTED one with no record
    is listed once for its verify;
  - one comment says what was fixed when a repeat changed the outcome, and none when it did not.

Run: python3 -B tests/test_attempts.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and this checkout
otherwise.
"""
import io
import json
import os
import shutil
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_refresh_pr_fetch import load_maintainer  # noqa: E402

ME = "testuser"
HEAD = "a" * 40
HEAD2 = "b" * 40


def row(number, *, state="CLEAN", head=None, author="contrib", draft=False, verdict="COMMENTED",
        reviewed_at=None):
    """A `gh pr list` row. `verdict` is the state of this account's one review, at `reviewed_at`
    (the head by default), or None for a pull request this account never reviewed."""
    head = head or f"{number:040x}"
    reviews = [] if verdict is None else [
        {"author": {"login": ME}, "state": verdict, "commit": {"oid": reviewed_at or head},
         "submittedAt": "2026-12-10T10:00:00Z"}]
    return {"number": number, "isDraft": draft, "author": {"login": author}, "headRefOid": head,
            "mergeStateStatus": state, "reviews": reviews}


class Gate:
    """A scripted maintainer-merge: every call is recorded as (verb, pr, post)."""

    def __init__(self, answers):
        self.answers = answers
        self.calls = []

    def __call__(self, verb, pr, *extra, post):
        self.calls.append((verb, pr, post))
        return self.answers.get((verb, pr, post), (1, "", f"maintainer-merge: no answer for {verb} #{pr}\n"))

    def real(self):
        return [c for c in self.calls if c[2]]


def updated(pr, new="1234abcd"):
    return (0, f"  #{pr} updated: new head {new} (was 07070707), mergeStateStatus BLOCKED\n", "")


REHEARSED = (0, "  POST=off: every condition holds and the branch is NOT being updated\n", "")
NOT_APPROVED = (1, "", "maintainer-merge: #7 reviewDecision is '', not APPROVED. An unapproved pull request "
                       "is not waiting only for Update branch.\n")


class Attempts(unittest.TestCase):
    def setUp(self):
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        argv = mock.patch.object(sys, "argv", list(sys.argv))
        argv.start()
        self.addCleanup(argv.stop)
        self.tmp = Path(tempfile.mkdtemp(prefix="attempts-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        (self.tmp / "repo").mkdir()
        # A deployed tree of its own: the fingerprint reads VERSION, RUST_STAMP and the recipes.
        self.home = self.tmp / "home"
        self.share = self.home / ".local/share/maintainer"
        self.suites = self.tmp / "profile" / "verify.d"
        self.suites.mkdir(parents=True)
        self.share.mkdir(parents=True)
        self.set_version("v0.14.3", "0ea194d")
        (self.suites / "shell.Containerfile").write_text("FROM bash:5\n")
        os.environ["HOME"] = str(self.home)
        os.environ["PROFILE_DIR"] = str(self.tmp / "profile")
        os.environ["MAINTAINER_POST"] = "on"
        self.mod = load_maintainer(self.tmp / "repo", self.tmp / "state")
        self.mod.ROOT = self.tmp / "state"
        self.mod.ATTEMPTS = self.mod.ROOT / "verify-attempts"
        for name, value in (("_owner", ME), ("SLUG", "o/r")):
            patch = mock.patch.object(self.mod, name, return_value=value) if name == "_owner" \
                else mock.patch.object(self.mod, name, value)
            patch.start()
            self.addCleanup(patch.stop)
        self.comments = []        # what the scripted GitHub holds as issue comments: (user, body)
        self.posted = []          # every comment body this pass posted
        self.thread_reads = 0     # how many times a pass read the comment thread
        self.carry_calls = []
        self.carry_result = (True, "the update only merged the base branch in")
        self.heads = {}           # pr -> head read back after an update

    # --- helpers ---------------------------------------------------------------------------

    def set_version(self, version, commit):
        (self.share / "VERSION").write_text(
            f"version={version}\ncommit={commit}\ninstalled_at=2026-12-12T21:55:12-06:00\n"
            f"installed_from=/somewhere\n")

    def record(self, pr, head, cls):
        with redirect_stdout(io.StringIO()):
            self.mod.cmd_attempts(["record", str(pr), head, cls])

    def read(self, pr):
        return json.loads((self.mod.ATTEMPTS / f"{pr}.json").read_text())

    def write_old(self, pr, head, cls, fp="0" * 64, **more):
        self.mod.ATTEMPTS.mkdir(parents=True, exist_ok=True)
        rec = {"pr": pr, "head": head, "class": cls, "gate_fp": fp, "at": "2026-12-11T10:00:00+00:00"}
        rec.update(more)
        (self.mod.ATTEMPTS / f"{pr}.json").write_text(json.dumps(rec))

    def run_verb(self, args, rows=None, answers=None, listing=True):
        gate = Gate(answers or {})

        def carry(pr, old):
            self.carry_calls.append((pr, old))
            return self.carry_result

        def spawn(argv, **kw):
            if argv[:4] == ("gh", "api", "-X", "POST"):
                body = [a.split("=", 1)[1] for a in argv if a.startswith("body=")][0]
                self.posted.append(body)
                self.comments.append((ME, body))
                return mock.Mock(returncode=0, stdout="", stderr="")
            raise AssertionError(f"an unscripted process: {argv}")

        def gh_json(*a):
            if a[:2] == ("pr", "view"):
                pr = a[2]
                return {"headRefOid": self.heads.get(pr, HEAD), "state": "OPEN"}
            raise AssertionError(f"an unscripted gh read: {a}")

        def gh_lines(*a):
            self.thread_reads += 1
            return [{"user": u, "body": b} for u, b in self.comments]

        out, err = io.StringIO(), io.StringIO()
        self.stderr = err
        with mock.patch.object(self.mod, "gh_list", return_value=rows if listing else None), \
                mock.patch.object(self.mod, "_land_gate", gate), \
                mock.patch.object(self.mod, "_land_carry", carry), \
                mock.patch.object(self.mod, "_spawn", spawn), \
                mock.patch.object(self.mod, "gh_json", gh_json), \
                mock.patch.object(self.mod, "_gh_lines", gh_lines), \
                redirect_stdout(out), redirect_stderr(err):
            self.mod.cmd_attempts(list(args))
        return gate, out.getvalue()

    def verify_lines(self, out):
        return [ln for ln in out.splitlines() if ln.startswith("verify ")]

    def retry(self, rows, answers=None, *flags):
        return self.run_verb(["retry", *flags], rows=rows, answers=answers)

    # --- the fingerprint -------------------------------------------------------------------

    def test_the_fingerprint_is_the_version_the_rust_stamp_and_every_recipe(self):
        base = self.mod._gate_fp()
        self.assertRegex(base, r"^[0-9a-f]{64}$")
        self.assertEqual(self.mod._gate_fp(), base, "the same gate reads the same fingerprint twice")
        self.set_version("v0.14.4", "9999999")
        bumped = self.mod._gate_fp()
        self.assertNotEqual(bumped, base, "a new release is a new gate")
        self.set_version("v0.14.3", "0ea194d")
        (self.share / "RUST_STAMP").write_text("deadbeef  /bin/maintainer-doctor\n")
        stamped = self.mod._gate_fp()
        self.assertNotEqual(stamped, base, "swapping in a Rust build is a new gate")
        (self.suites / "shell.Containerfile").write_text("FROM bash:5\nRUN apk add python3\n")
        self.assertNotEqual(self.mod._gate_fp(), stamped, "a changed recipe is a new gate")
        (self.suites / "rust.Containerfile").write_text("FROM rust:1\n")
        self.assertNotEqual(self.mod._gate_fp(), stamped, "and so is a new one")

    def test_a_reinstall_that_changes_nothing_else_is_not_a_new_gate(self):
        base = self.mod._gate_fp()
        (self.share / "VERSION").write_text(
            "version=v0.14.3\ncommit=0ea194d\ninstalled_at=2027-01-01T00:00:00+00:00\ninstalled_from=/elsewhere\n")
        self.assertEqual(self.mod._gate_fp(), base, "installed_at and installed_from say when and where, not what")

    def test_a_missing_version_file_is_a_gate_of_its_own(self):
        base = self.mod._gate_fp()
        (self.share / "VERSION").unlink()
        self.assertNotEqual(self.mod._gate_fp(), base)

    # --- the record ------------------------------------------------------------------------

    def test_a_record_holds_the_head_the_class_the_fingerprint_and_the_time(self):
        self.record(391, HEAD, "env")
        rec = self.read(391)
        self.assertEqual((rec["head"], rec["class"], rec["gate_fp"]), (HEAD, "env", self.mod._gate_fp()))
        self.assertRegex(rec["at"], r"^20\d\d-\d\d-\d\dT\d\d:\d\d:\d\d")
        self.assertEqual(rec["pr"], 391)

    def test_a_record_refuses_what_is_not_a_pull_request_a_head_or_a_class(self):
        for bad in (["x", HEAD, "env"], ["5", "abc", "env"], ["5", HEAD.upper(), "env"],
                    ["5", HEAD, "ENV"], ["5", HEAD, "weird"], ["../5", HEAD, "env"], ["05", HEAD, "env"],
                    ["5", HEAD, "behind"]):  # `behind` is written by `retry` only, never by a verify
            with self.assertRaises(SystemExit, msg=str(bad)), redirect_stderr(io.StringIO()):
                self.mod.cmd_attempts(["record", *bad])
        for wrong in (["5", HEAD], ["5", HEAD, "env", "extra"]):
            with self.assertRaises(self.mod._Usage, msg=str(wrong)):
                self.mod.cmd_attempts(["record", *wrong])
        self.assertFalse(self.mod.ATTEMPTS.exists() and list(self.mod.ATTEMPTS.iterdir()),
                         "a refused record leaves no file behind")

    def test_a_record_for_the_same_head_remembers_what_the_last_one_said(self):
        self.record(5, HEAD, "env")
        self.assertNotIn("was", self.read(5))
        self.record(5, HEAD, "pass")
        self.assertEqual(self.read(5)["was"], "env")
        self.record(5, HEAD2, "env")
        self.assertNotIn("was", self.read(5), "another head is another story")

    def test_a_record_is_written_whole_and_privately(self):
        self.record(5, HEAD, "pass")
        mode = (self.mod.ATTEMPTS / "5.json").stat().st_mode & 0o777
        self.assertEqual(mode, 0o600)
        self.assertEqual([p.name for p in self.mod.ATTEMPTS.iterdir()], ["5.json"], "no temporary file is left")

    def test_the_record_verb_runs_with_a_state_directory_and_no_profile(self):
        # The gate calls `record` as it calls `lease`: MAINTAINER_STATE, no MAINTAINER_PROFILE, and a
        # machine that may hold several deployed profiles, which would stop any other verb.
        import subprocess
        for name in ("one", "two"):
            d = self.share / "profiles" / name
            d.mkdir(parents=True)
            (d / "profile.env").write_text('REPO_SLUG="o/r"\n')
        tree = Path(os.environ.get("MX_TREE") or Path(__file__).resolve().parent.parent)
        env = {k: v for k, v in os.environ.items() if k not in ("MAINTAINER_PROFILE", "MAINTAINER_REPO")}
        env.update(HOME=str(self.home), MAINTAINER_STATE=str(self.tmp / "gate-state"))
        ran = subprocess.run([sys.executable, "-B", str(tree / "bin/maintainer"), "attempts", "record", "5", HEAD, "env"],
                             env=env, capture_output=True, text=True)
        self.assertEqual(ran.returncode, 0, ran.stderr)
        self.assertTrue((self.tmp / "gate-state/verify-attempts/5.json").is_file())

    # --- verify again: the rule ------------------------------------------------------------

    def test_the_same_head_and_a_changed_gate_triggers_one_verify(self):
        self.write_old(7, HEAD, "env", fp="1" * 64)
        _, out = self.retry([row(7, head=HEAD)])
        lines = self.verify_lines(out)
        self.assertEqual(len(lines), 1, out)
        self.assertIn(f"verify #7 {HEAD}", lines[0])

    def test_an_unchanged_gate_triggers_none(self):
        self.write_old(7, HEAD, "env", fp=self.mod._gate_fp())
        _, out = self.retry([row(7, head=HEAD)])
        self.assertEqual(self.verify_lines(out), [], out)

    def test_a_second_run_with_the_same_head_and_gate_triggers_none(self):
        self.write_old(7, HEAD, "env", fp="1" * 64)
        _, first = self.retry([row(7, head=HEAD)])
        self.assertEqual(len(self.verify_lines(first)), 1)
        self.record(7, HEAD, "env")      # what the repeat attempt ends in: the same fault again
        _, second = self.retry([row(7, head=HEAD)])
        self.assertEqual(self.verify_lines(second), [], second)
        _, third = self.retry([row(7, head=HEAD)])
        self.assertEqual(self.verify_lines(third), [], third)

    def test_a_new_gate_is_one_more_attempt_and_no_more(self):
        self.record(7, HEAD, "no-suite")
        self.set_version("v0.14.4", "aaaaaaa")
        self.assertEqual(len(self.verify_lines(self.retry([row(7, head=HEAD)])[1])), 1)
        self.record(7, HEAD, "no-suite")
        self.assertEqual(self.verify_lines(self.retry([row(7, head=HEAD)])[1]), [])
        self.set_version("v0.14.5", "bbbbbbb")
        self.assertEqual(len(self.verify_lines(self.retry([row(7, head=HEAD)])[1])), 1)

    def test_a_no_suite_record_repeats_like_an_env_record(self):
        self.write_old(7, HEAD, "no-suite", fp="1" * 64)
        self.assertEqual(len(self.verify_lines(self.retry([row(7, head=HEAD)])[1])), 1)

    def test_a_pass_record_never_triggers_a_repeat(self):
        self.write_old(7, HEAD, "pass", fp="1" * 64)
        _, out = self.retry([row(7, head=HEAD)])
        self.assertEqual(self.verify_lines(out), [], out)

    def test_a_failure_of_the_pull_requests_own_test_never_triggers_a_repeat(self):
        self.write_old(7, HEAD, "fail", fp="1" * 64)
        _, out = self.retry([row(7, head=HEAD)])
        self.assertEqual(self.verify_lines(out), [], out)

    def test_a_moved_head_is_the_ordinary_review_and_not_a_repeat(self):
        self.write_old(7, HEAD, "env", fp="1" * 64)
        _, out = self.retry([row(7, head=HEAD2)])
        self.assertEqual(self.verify_lines(out), [], out)

    def test_a_comment_only_review_with_no_record_gets_one_verify_line(self):
        _, out = self.retry([row(7, head=HEAD)])
        self.assertEqual(len(self.verify_lines(out)), 1, out)
        self.assertIn(f"verify #7 {HEAD} (no attempt on record)", out)
        self.record(7, HEAD, "fail")
        _, again = self.retry([row(7, head=HEAD)])
        self.assertEqual(self.verify_lines(again), [], again)

    def test_an_approval_with_no_record_is_left_to_the_ordinary_review(self):
        _, out = self.retry([row(7, head=HEAD, verdict="APPROVED")])
        self.assertEqual(self.verify_lines(out), [], out)

    def test_a_receipt_with_no_record_is_left_alone(self):
        (self.mod.ROOT / "receipts").mkdir(parents=True)
        (self.mod.ROOT / "receipts" / "7.json").write_text("{}")
        _, out = self.retry([row(7, head=HEAD)])
        self.assertEqual(self.verify_lines(out), [], out)

    def test_a_record_that_cannot_be_read_is_not_taken_for_no_record(self):
        self.mod.ATTEMPTS.mkdir(parents=True)
        (self.mod.ATTEMPTS / "7.json").write_text("{not json")
        _, out = self.retry([row(7, head=HEAD)])
        self.assertEqual(self.verify_lines(out), [], out)

    def test_drafts_and_dependabot_are_never_listed(self):
        self.write_old(7, HEAD, "env", fp="1" * 64)
        self.write_old(8, HEAD, "env", fp="1" * 64)
        rows = [row(7, head=HEAD, draft=True), row(8, head=HEAD, author=self.mod.DEPENDABOT_APP)]
        _, out = self.retry(rows)
        self.assertEqual(self.verify_lines(out), [], out)

    def test_a_record_that_cannot_be_read_repeats_nothing_and_says_so(self):
        self.mod.ATTEMPTS.mkdir(parents=True)
        (self.mod.ATTEMPTS / "7.json").write_text("{not json")
        _, out = self.retry([row(7, head=HEAD)])
        self.assertEqual(self.verify_lines(out), [])
        self.assertIn("#7: its attempt record cannot be read", out)

    def test_an_unreadable_listing_stops_the_pass_with_the_retry_code(self):
        with self.assertRaises(SystemExit) as cm:
            self.run_verb(["retry"], rows=None, listing=False)
        self.assertEqual(cm.exception.code, 75)
        self.assertIn("could not list the open pull requests", self.stderr.getvalue())

    # --- BEHIND ---------------------------------------------------------------------------

    def test_a_behind_pull_request_with_no_blocking_item_goes_through_the_gates_update(self):
        rows = [row(7, state="BEHIND", head=HEAD, verdict="APPROVED")]
        self.heads["7"] = HEAD2
        gate, out = self.retry(rows, {("update", "7", False): REHEARSED, ("update", "7", True): updated(7)})
        self.assertEqual(gate.real(), [("update", "7", True)])
        self.assertEqual(len(self.verify_lines(out)), 1, out)
        self.assertIn(f"verify #7 {HEAD2}", out)

    def test_a_behind_comment_only_pull_request_is_not_updated_and_gets_its_verify(self):
        # `update` refuses a COMMENTED review on a base that requires one, so the update is never asked
        # for; the pull request is listed for its verify at the head it has, once.
        rows = [row(7, state="BEHIND", head=HEAD, verdict="COMMENTED")]
        self.heads["7"] = HEAD2
        gate, out = self.retry(rows, {("update", "7", False): REHEARSED, ("update", "7", True): updated(7)})
        self.assertEqual([c for c in gate.calls if c[0] == "update"], [], gate.calls)
        self.assertEqual(self.verify_lines(out), [f"verify #7 {HEAD} (no attempt on record)"], out)

    def test_a_behind_comment_only_pull_request_whose_verify_ended_env_says_its_author_must_merge_main(self):
        # The verify at this head ended env under the gate as it is now: nothing repeats it, and `update`
        # is not asked for, so the run is told the branch needs main before it can be verified.
        self.write_old(7, HEAD, "env", fp=self.mod._gate_fp())
        rows = [row(7, state="BEHIND", head=HEAD, verdict="COMMENTED")]
        gate, out = self.retry(rows, {("update", "7", False): REHEARSED, ("update", "7", True): updated(7)})
        self.assertEqual([c for c in gate.calls if c[0] == "update"], [], gate.calls)
        self.assertEqual(self.verify_lines(out), [], out)
        self.assertIn("#7: its verify ended env and it is BEHIND, so its author has to merge main first", out)
        self.assertEqual(out.count("#7:"), 1, out)

    def test_a_clean_comment_only_pull_request_whose_verify_ended_env_gets_no_merge_main_line(self):
        self.write_old(7, HEAD, "env", fp=self.mod._gate_fp())
        _, out = self.retry([row(7, state="CLEAN", head=HEAD, verdict="COMMENTED")])
        self.assertNotIn("merge main first", out)

    def test_a_behind_comment_only_pull_request_whose_verify_passed_gets_no_merge_main_line(self):
        self.write_old(7, HEAD, "pass", fp=self.mod._gate_fp())
        _, out = self.retry([row(7, state="BEHIND", head=HEAD, verdict="COMMENTED")])
        self.assertNotIn("merge main first", out)

    def test_a_behind_approved_pull_request_whose_verify_ended_env_gets_no_merge_main_line(self):
        # An approval at the head is the case `update` is for. When the gate refuses that update, the
        # run is told why the update was refused, and the line about main is not added for an approval.
        self.write_old(7, HEAD, "env", fp=self.mod._gate_fp())
        rows = [row(7, state="BEHIND", head=HEAD, verdict="APPROVED")]
        gate, out = self.retry(rows, {})
        self.assertEqual([c[0] for c in gate.calls], ["update"], gate.calls)
        self.assertIn("#7: not updated:", out)
        self.assertNotIn("merge main first", out)

    def test_the_new_head_is_marked_as_owing_a_verify(self):
        rows = [row(7, state="BEHIND", head=HEAD, verdict="APPROVED")]
        self.heads["7"] = HEAD2
        self.retry(rows, {("update", "7", False): REHEARSED, ("update", "7", True): updated(7)})
        rec = self.read(7)
        self.assertEqual((rec["head"], rec["class"]), (HEAD2, "behind"))
        # and the pass after it, at that head, still asks for the verify, with the gate unchanged
        gate, out = self.retry([row(7, state="CLEAN", head=HEAD2, verdict=None)])
        self.assertEqual(len(self.verify_lines(out)), 1, out)

    def test_a_behind_pull_request_whose_last_review_has_a_blocking_item_is_not_updated(self):
        rows = [row(7, state="BEHIND", head=HEAD, verdict="CHANGES_REQUESTED")]
        gate, out = self.retry(rows, {("update", "7", False): REHEARSED, ("update", "7", True): updated(7)})
        self.assertEqual([c for c in gate.calls if c[0] == "update"], [], gate.calls)

    def test_a_behind_pull_request_this_account_never_reviewed_is_not_updated(self):
        gate, _ = self.retry([row(7, state="BEHIND", verdict=None)])
        self.assertEqual(gate.calls, [])

    def test_a_review_of_an_older_head_does_not_clear_a_newer_one(self):
        rows = [row(7, state="BEHIND", head=HEAD2, verdict="APPROVED", reviewed_at=HEAD)]
        gate, _ = self.retry(rows)
        self.assertEqual(gate.calls, [])

    def test_a_dismissed_review_clears_nothing(self):
        gate, _ = self.retry([row(7, state="BEHIND", head=HEAD, verdict="DISMISSED")])
        self.assertEqual(gate.calls, [])

    def test_only_the_latest_review_counts(self):
        r = row(7, state="BEHIND", head=HEAD, verdict="COMMENTED")
        r["reviews"] = [
            {"author": {"login": ME}, "state": "COMMENTED", "commit": {"oid": HEAD}, "submittedAt": "2026-12-10T10:00:00Z"},
            {"author": {"login": ME}, "state": "CHANGES_REQUESTED", "commit": {"oid": HEAD}, "submittedAt": "2026-12-10T11:00:00Z"},
            {"author": {"login": "someone"}, "state": "COMMENTED", "commit": {"oid": HEAD}, "submittedAt": "2026-12-10T12:00:00Z"},
        ]
        gate, _ = self.retry([r])
        self.assertEqual(gate.calls, [])

    def test_a_pull_request_that_is_not_behind_is_never_updated(self):
        for state in ("CLEAN", "BLOCKED", "DIRTY", "UNSTABLE", "UNKNOWN"):
            gate, _ = self.retry([row(7, state=state, head=HEAD, verdict="APPROVED")])
            self.assertEqual(gate.calls, [], state)

    def test_dependabot_is_never_updated_and_neither_is_a_draft(self):
        gate, _ = self.retry([row(7, state="BEHIND", author=self.mod.DEPENDABOT_APP),
                              row(8, state="BEHIND", draft=True)])
        self.assertEqual(gate.calls, [])

    def test_a_refused_update_is_reported_with_the_gates_reason_and_changes_nothing(self):
        rows = [row(7, state="BEHIND", head=HEAD, verdict="APPROVED")]
        gate, out = self.retry(rows, {("update", "7", False): NOT_APPROVED})
        self.assertEqual(gate.real(), [])
        self.assertIn("#7: not updated: #7 reviewDecision is '', not APPROVED", out)
        self.assertFalse((self.mod.ATTEMPTS / "7.json").exists())

    def test_a_refused_update_still_lets_a_due_repeat_verify_go_ahead(self):
        self.write_old(7, HEAD, "env", fp="1" * 64)
        rows = [row(7, state="BEHIND", head=HEAD, verdict="APPROVED")]
        _, out = self.retry(rows, {("update", "7", False): NOT_APPROVED})
        self.assertEqual(len(self.verify_lines(out)), 1, out)
        self.assertIn(f"verify #7 {HEAD}", out)

    def test_an_update_the_gate_says_is_not_needed_is_not_a_landed_update(self):
        nothing = (0, "  #7 is CLEAN: nothing to update\n", "")
        rows = [row(7, state="BEHIND", head=HEAD, verdict="APPROVED")]
        gate, out = self.retry(rows, {("update", "7", False): REHEARSED, ("update", "7", True): nothing})
        self.assertIn("#7: update did not land", out)
        self.assertEqual(self.verify_lines(out), [])
        self.assertFalse((self.mod.ATTEMPTS / "7.json").exists())

    def test_an_update_whose_new_head_cannot_be_read_back_is_not_recorded(self):
        self.heads["7"] = HEAD          # GitHub still answers the old head
        rows = [row(7, state="BEHIND", head=HEAD, verdict="APPROVED")]
        gate, out = self.retry(rows, {("update", "7", False): REHEARSED, ("update", "7", True): updated(7)})
        self.assertIn("#7: update did not land", out)
        self.assertFalse((self.mod.ATTEMPTS / "7.json").exists())

    def test_a_pull_request_updated_and_still_unverified_is_not_updated_again(self):
        self.write_old(7, HEAD, "behind")
        gate, out = self.retry([row(7, state="BEHIND", head=HEAD, verdict="APPROVED")])
        self.assertEqual([c for c in gate.calls if c[0] == "update"], [])
        self.assertEqual(len(self.verify_lines(out)), 1, "the verify it owes goes first")

    def test_an_approved_pull_request_keeps_its_approval_across_the_update(self):
        rows = [row(7, state="BEHIND", head=HEAD, verdict="APPROVED")]
        self.heads["7"] = HEAD2
        gate, out = self.retry(rows, {("update", "7", False): REHEARSED, ("update", "7", True): updated(7)})
        self.assertEqual(self.carry_calls, [("7", HEAD)])
        self.assertIn("#7: updated, approval carried", out)

    def test_a_comment_only_review_has_no_approval_to_carry(self):
        rows = [row(7, state="BEHIND", head=HEAD, verdict="COMMENTED")]
        self.heads["7"] = HEAD2
        self.retry(rows, {("update", "7", False): REHEARSED, ("update", "7", True): updated(7)})
        self.assertEqual(self.carry_calls, [])

    def test_a_rehearsal_updates_nothing_and_records_nothing(self):
        self.write_old(9, HEAD, "env", fp="1" * 64)
        rows = [row(7, state="BEHIND", head=HEAD, verdict="APPROVED"), row(9, head=HEAD)]
        for flag, post in (("--dry-run", "on"), (None, "off")):
            os.environ["MAINTAINER_POST"] = post
            gate, out = self.retry(rows, {("update", "7", False): REHEARSED}, *([flag] if flag else []))
            self.assertEqual(gate.real(), [], (flag, post))
            self.assertIn("#7: would update", out)
            self.assertFalse((self.mod.ATTEMPTS / "7.json").exists())
            self.assertEqual(len(self.verify_lines(out)), 1, "a repeat verify is only a line to read")

    def test_an_unknown_argument_is_a_usage_error(self):
        for args in (["retry", "--now"], ["settle", "x"], ["nonsense"], []):
            with self.assertRaises(self.mod._Usage, msg=str(args)):
                self.run_verb(args, rows=[])

    # --- the one comment -------------------------------------------------------------------

    def test_a_repeat_that_changed_the_outcome_gets_one_comment_naming_the_fault_the_version_and_the_result(self):
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "pass")
        rows = [row(391, head=HEAD)]
        _, out = self.run_verb(["settle"], rows=rows)
        self.assertEqual(len(self.posted), 1, out)
        body = self.posted[0]
        self.assertIn("v0.14.3", body)
        self.assertIn(HEAD[:8], body)
        self.assertRegex(body, r"my (side|environment)")
        self.assertIn("receipt", body)
        self.assertIn(f"<!-- maintainer: verify-retry v1 head={HEAD} -->", body)

    def test_a_repeat_with_the_same_outcome_posts_nothing(self):
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "env")
        self.run_verb(["settle"], rows=[row(391, head=HEAD)])
        self.assertEqual(self.posted, [])

    def test_a_no_suite_repeat_that_turns_into_a_pass_is_told_in_its_own_words(self):
        self.write_old(5, HEAD, "no-suite", fp="1" * 64)
        self.record(5, HEAD, "pass")
        self.run_verb(["settle"], rows=[row(5, head=HEAD)])
        self.assertEqual(len(self.posted), 1)
        self.assertIn("suite", self.posted[0])

    def test_a_fault_that_gave_way_to_a_run_without_a_receipt_is_told_without_blaming_the_change(self):
        # `fail` also covers a proof the caller asked for badly (a mutation that changed nothing), so the
        # comment says the suite ran and the review will say more, and never that the change failed.
        self.write_old(5, HEAD, "env", fp="1" * 64)
        self.record(5, HEAD, "fail")
        self.run_verb(["settle"], rows=[row(5, head=HEAD)])
        self.assertEqual(len(self.posted), 1)
        self.assertIn("next review", self.posted[0])
        self.assertIn("suite ran", self.posted[0])
        self.assertNotRegex(self.posted[0], r"did not pass|failed your|your change failed")

    def test_the_comment_is_posted_once_however_many_passes_run(self):
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "pass")
        self.run_verb(["settle"], rows=[row(391, head=HEAD)])
        self.assertEqual(len(self.posted), 1)
        self.assertTrue(self.read(391)["told"])
        reads = self.thread_reads
        for _ in range(2):
            self.run_verb(["settle"], rows=[row(391, head=HEAD)])
        self.assertEqual(len(self.posted), 1)
        self.assertEqual(self.thread_reads, reads, "a pass that has nothing to say does not read the thread")

    def test_a_comment_already_on_the_pull_request_is_not_posted_again_when_the_note_was_lost(self):
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "pass")
        self.comments.append((ME, f"earlier text\n<!-- maintainer: verify-retry v1 head={HEAD} -->"))
        self.run_verb(["settle"], rows=[row(391, head=HEAD)])
        self.assertEqual(self.posted, [])
        self.assertTrue(self.read(391)["told"], "and the note is made so the next pass need not read the thread")

    def test_a_marker_from_somebody_else_does_not_count(self):
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "pass")
        self.comments.append(("someone-else", f"<!-- maintainer: verify-retry v1 head={HEAD} -->"))
        self.run_verb(["settle"], rows=[row(391, head=HEAD)])
        self.assertEqual(len(self.posted), 1)

    def test_a_pass_that_was_never_a_fault_posts_nothing(self):
        for first in ("pass", "fail", "behind"):
            self.write_old(5, HEAD, first, fp="1" * 64)
            self.record(5, HEAD, "pass")
            self.run_verb(["settle"], rows=[row(5, head=HEAD)])
        self.assertEqual(self.posted, [])

    def test_a_head_that_has_moved_since_is_not_commented_on(self):
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "pass")
        self.run_verb(["settle"], rows=[row(391, head=HEAD2)])
        self.assertEqual(self.posted, [])

    def test_settling_one_named_pull_request_leaves_the_others(self):
        for pr in (1, 2):
            self.write_old(pr, HEAD, "env", fp="1" * 64)
            self.record(pr, HEAD, "pass")
        self.run_verb(["settle", "2"], rows=[row(1, head=HEAD), row(2, head=HEAD)])
        self.assertEqual(len(self.posted), 1)
        self.assertFalse(self.read(1).get("told"))
        self.assertTrue(self.read(2)["told"])

    def test_posting_off_says_what_it_would_say_and_marks_nothing(self):
        os.environ["MAINTAINER_POST"] = "off"
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "pass")
        _, out = self.run_verb(["settle"], rows=[row(391, head=HEAD)])
        self.assertEqual(self.posted, [])
        self.assertIn("#391: would comment", out)
        self.assertFalse(self.read(391).get("told"))

    def test_a_thread_that_cannot_be_read_posts_nothing_rather_than_twice(self):
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "pass")

        def broken(*a):
            raise SystemExit("maintainer reviewed: could not read `gh api`: 502")

        with mock.patch.object(self.mod, "_gh_lines", broken), \
                mock.patch.object(self.mod, "_spawn", side_effect=AssertionError("posted")), \
                mock.patch.object(self.mod, "gh_json", return_value={"headRefOid": HEAD, "state": "OPEN"}), \
                mock.patch.object(self.mod, "gh_list", return_value=[row(391, head=HEAD)]), \
                redirect_stdout(io.StringIO()) as out:
            self.mod.cmd_attempts(["settle"])
        self.assertIn("#391: cannot read the thread", out.getvalue())
        self.assertFalse(self.read(391).get("told"))

    def test_the_comment_is_built_from_fixed_text_and_nothing_a_stranger_wrote(self):
        # No field of the record takes text: the class, the version and the head are the only
        # inputs, and each is checked against a closed set or a shape before it is used.
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "pass")
        self.set_version("v9.9.9 `rm -rf`\n@everyone", "abc")
        self.run_verb(["settle"], rows=[row(391, head=HEAD)])
        body = self.posted[0]
        self.assertNotIn("@everyone", body)
        self.assertNotIn("`", body)
        self.assertNotIn("\n@", body)

    def test_the_retry_pass_settles_the_comments_it_owes_first(self):
        self.write_old(391, HEAD, "env", fp="1" * 64)
        self.record(391, HEAD, "pass")
        self.retry([row(391, head=HEAD)])
        self.assertEqual(len(self.posted), 1)


if __name__ == "__main__":
    unittest.main()
