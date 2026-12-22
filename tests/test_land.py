#!/usr/bin/env python3
"""`maintainer land`: the model-free step after the approval.

The review run earns the receipt and approves. `land` merges what the gate says is ready, and when
nothing is, updates one BEHIND pull request and carries the approval across the update. The first
class drives cmd_land with a scripted gate, so each case states which gate verbs a pass may call,
with which POST setting, and which it must not. The second runs `_land_carry` on real git
repositories, because the carry is the one step here that posts an approval on code nobody read.

Run: python3 -B tests/test_land.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and this checkout
otherwise.
"""
import io
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_refresh_pr_fetch import load_maintainer  # noqa: E402

ME = "testuser"
HEAD = "a" * 40


def row(number, *, state="CLEAN", approved=True, head=None, author="contrib", draft=False,
        checks=None, labels=(), verdicts=None):
    head = head or f"{number:040x}"
    reviews = verdicts if verdicts is not None else (
        [{"author": {"login": ME}, "state": "APPROVED", "commit": {"oid": head},
          "submittedAt": "2026-12-10T10:00:00Z"}] if approved else [])
    return {"number": number, "isDraft": draft, "author": {"login": author}, "headRefOid": head,
            "mergeStateStatus": state, "reviewDecision": "APPROVED", "labels": [{"name": n} for n in labels],
            "reviews": reviews,
            "statusCheckRollup": checks if checks is not None else
            [{"name": "ci", "status": "COMPLETED", "conclusion": "SUCCESS"}]}


PENDING = [{"name": "ci", "status": "IN_PROGRESS", "conclusion": None, "startedAt": "2099-01-01T00:00:00Z"}]


class Gate:
    """A scripted maintainer-merge: every call is recorded as (verb, pr, extra, post)."""

    def __init__(self, answers):
        self.answers = answers          # (verb, pr, post) -> (rc, stdout, stderr)
        self.calls = []

    def __call__(self, verb, pr, *extra, post):
        self.calls.append((verb, pr, extra, post))
        key = (verb, pr, post)
        if key not in self.answers:
            key = (verb, pr, None)
        return self.answers.get(key, (1, "", f"maintainer-merge: no answer scripted for {verb} #{pr}\n"))

    def real(self):
        return [c for c in self.calls if c[3]]


OK = (0, "  POST=off: every condition holds\n", "")
MERGED = (0, "  enqueued #1\n  merged #1\n", "")
BEHIND = (1, "", "maintainer-merge: #7 is BEHIND its base; its checks describe a different tree. Update the branch\n")
RED = (1, "", "maintainer-merge: #7 has 1 failing check(s)\n")
WAIT = (1, "", "maintainer-merge: #7 has 2 pending check(s)\n")
OTHER = (1, "", "maintainer-merge: #7 reviewDecision is 'REVIEW_REQUIRED', not APPROVED\n")
UPDATED = (0, "  #7 updated: new head 1234abcd (was 07070707), mergeStateStatus BLOCKED\n", "")


class Land(unittest.TestCase):
    def setUp(self):
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        argv = mock.patch.object(sys, "argv", list(sys.argv))
        argv.start()
        self.addCleanup(argv.stop)
        self.tmp = Path(tempfile.mkdtemp(prefix="land-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        (self.tmp / "repo").mkdir()
        self.mod = load_maintainer(self.tmp / "repo", self.tmp / "state")
        self.mod.ROOT = self.tmp / "state"
        os.environ["MAINTAINER_POST"] = "on"
        patch = mock.patch.object(self.mod, "_owner", return_value=ME)
        patch.start()
        self.addCleanup(patch.stop)
        patch = mock.patch.object(self.mod, "_deps_level", return_value="none")
        patch.start()
        self.addCleanup(patch.stop)
        self.carry_result = (True, "the update only merged the base branch in")
        self.carry_calls = []
        self.pinned = []
        patch = mock.patch.object(self.mod, "_land_pin_identity", lambda: self.pinned.append(True))
        patch.start()
        self.addCleanup(patch.stop)

    def land(self, rows, answers, *args, listing=True):
        gate = Gate(answers)

        def carry(pr, old):
            self.carry_calls.append((pr, old))
            return self.carry_result

        with mock.patch.object(self.mod, "gh_list", return_value=rows if listing else None), \
                mock.patch.object(self.mod, "_land_gate", gate), \
                mock.patch.object(self.mod, "_land_carry", carry):
            buf = io.StringIO()
            with redirect_stdout(buf):
                self.mod.cmd_land(list(args))
        return gate, buf.getvalue()

    # --- who is a candidate --------------------------------------------------------------

    def test_an_approval_at_the_head_counts_and_an_older_one_does_not(self):
        r = row(7, approved=False, head=HEAD, verdicts=[
            {"author": {"login": ME}, "state": "APPROVED", "commit": {"oid": "b" * 40}, "submittedAt": "2026-12-10T10:00:00Z"}])
        self.assertFalse(self.mod._land_standing_approval(r, ME))
        r["reviews"][0]["commit"]["oid"] = HEAD
        self.assertTrue(self.mod._land_standing_approval(r, ME))

    def test_a_later_change_request_or_a_dismissal_ends_the_approval(self):
        base = {"author": {"login": ME}, "commit": {"oid": HEAD}}
        approve = dict(base, state="APPROVED", submittedAt="2026-12-10T10:00:00Z")
        later_no = dict(base, state="CHANGES_REQUESTED", submittedAt="2026-12-10T11:00:00Z")
        dismissed = dict(base, state="DISMISSED", submittedAt="2026-12-10T10:00:00Z")
        comment = dict(base, state="COMMENTED", submittedAt="2026-12-10T12:00:00Z")
        stranger = dict(base, author={"login": "other"}, state="APPROVED", submittedAt="2026-12-10T12:00:00Z")
        self.assertFalse(self.mod._land_standing_approval(row(7, head=HEAD, verdicts=[approve, later_no]), ME))
        self.assertFalse(self.mod._land_standing_approval(row(7, head=HEAD, verdicts=[dismissed]), ME))
        self.assertTrue(self.mod._land_standing_approval(row(7, head=HEAD, verdicts=[approve, comment]), ME))
        self.assertFalse(self.mod._land_standing_approval(row(7, head=HEAD, verdicts=[stranger]), ME))

    def test_drafts_and_unapproved_pull_requests_are_never_asked_about(self):
        rows = [row(1, draft=True), row(2, approved=False), row(3)]
        gate, out = self.land(rows, {("merge", "3", False): (1, "", "x\n")})
        self.assertEqual({c[1] for c in gate.calls}, {"3"})

    def test_an_own_pull_request_needs_the_opt_in_label(self):
        rows = [row(1, author=ME, approved=False), row(2, author=ME, approved=False, labels=["ready-to-merge"])]
        gate, out = self.land(rows, {("merge", "2", False): OK, ("merge", "2", True): MERGED})
        self.assertEqual({c[1] for c in gate.calls}, {"2"})

    # --- what a pass does ----------------------------------------------------------------

    def test_it_merges_the_first_ready_pull_request_and_touches_nothing_else(self):
        rows = [row(5), row(6)]
        gate, out = self.land(rows, {("merge", "5", False): OK, ("merge", "6", False): OK,
                                     ("merge", "5", True): MERGED})
        self.assertEqual(gate.real(), [("merge", "5", (), True)])
        self.assertIn("#5: merged", out)

    def test_every_gate_call_that_decides_runs_as_a_rehearsal_first(self):
        gate, _ = self.land([row(5)], {("merge", "5", False): OK, ("merge", "5", True): MERGED})
        self.assertEqual([c[3] for c in gate.calls], [False, True])

    def test_with_nothing_ready_it_updates_one_behind_pull_request_and_carries_the_approval(self):
        rows = [row(7, state="BEHIND"), row(8, state="BEHIND")]
        answers = {("merge", "7", False): BEHIND, ("merge", "8", False): BEHIND,
                   ("update", "7", False): OK, ("update", "8", False): OK,
                   ("update", "7", True): UPDATED}
        gate, out = self.land(rows, answers)
        self.assertEqual(gate.real(), [("update", "7", (), True)])
        self.assertEqual(self.carry_calls, [("7", f"{7:040x}")], "the approval is carried from the head it was given at")
        self.assertIn("#7: updated, approval carried", out)

    def test_a_failing_required_check_is_cured_by_an_update_on_a_merge_queue_base(self):
        # sysknife#914: BEHIND is accepted by the gate under a queue, so the refusal is the red check.
        rows = [row(7, state="BEHIND")]
        answers = {("merge", "7", False): RED, ("update", "7", False): OK, ("update", "7", True): UPDATED}
        gate, _ = self.land(rows, answers)
        self.assertEqual(gate.real(), [("update", "7", (), True)])
        self.assertEqual(len(self.carry_calls), 1)

    def test_it_does_not_update_while_an_approved_pull_request_waits_on_its_checks(self):
        rows = [row(7, state="BEHIND"), row(8, state="CLEAN", checks=PENDING)]
        answers = {("merge", "7", False): BEHIND, ("merge", "8", False): WAIT, ("update", "7", False): OK}
        gate, out = self.land(rows, answers)
        self.assertEqual(gate.real(), [])
        self.assertNotIn(("update", "7", (), False), gate.calls)
        self.assertIn("#8 is waiting on its checks", out)

    def test_pending_checks_alone_are_not_curable(self):
        gate, _ = self.land([row(7, state="BEHIND", checks=PENDING)], {("merge", "7", False): WAIT})
        self.assertEqual(gate.real(), [])

    def test_a_refusal_an_update_cannot_cure_is_reported_and_nothing_is_updated(self):
        gate, out = self.land([row(7, state="BEHIND")], {("merge", "7", False): OTHER})
        self.assertEqual(gate.real(), [])
        self.assertNotIn("update", [c[0] for c in gate.calls])
        self.assertIn("#7: held: #7 reviewDecision is 'REVIEW_REQUIRED', not APPROVED", out)

    def test_a_dependabot_branch_is_never_updated_by_us(self):
        r = row(9, state="BEHIND", author=self.mod.DEPENDABOT_APP)
        gate, _ = self.land([r], {("merge", "9", False): BEHIND, ("update", "9", False): OK})
        self.assertEqual([c for c in gate.calls if c[0] == "update"], [])

    def test_an_update_whose_approval_could_not_be_carried_says_so(self):
        self.carry_result = (False, "the tree of 1234abcd is not the merge of 07070707 with the base branch")
        answers = {("merge", "7", False): BEHIND, ("update", "7", False): OK, ("update", "7", True): UPDATED}
        gate, out = self.land([row(7, state="BEHIND")], answers)
        self.assertIn("#7: updated, approval NOT carried: the tree of 1234abcd is not the merge", out)

    def test_an_update_that_did_not_land_carries_nothing(self):
        nothing = (0, "  #7 mergeStateStatus is CLEAN: nothing to update\n", "")
        answers = {("merge", "7", False): BEHIND, ("update", "7", False): OK, ("update", "7", True): nothing}
        gate, out = self.land([row(7, state="BEHIND")], answers)
        self.assertEqual(self.carry_calls, [])
        self.assertIn("#7: update did not land", out)

    def test_an_own_pull_request_is_updated_and_nothing_is_carried(self):
        # The gate account cannot approve its own pull request: path A or B stands in for the review.
        rows = [row(7, state="BEHIND", author=ME, approved=False, labels=["ready-to-merge"])]
        answers = {("merge", "7", False): BEHIND, ("update", "7", False): OK, ("update", "7", True): UPDATED}
        gate, out = self.land(rows, answers)
        self.assertEqual(gate.real(), [("update", "7", (), True)])
        self.assertEqual(self.carry_calls, [])
        self.assertIn("#7: updated", out)

    def test_an_update_the_gate_refuses_moves_on_to_the_next_pull_request(self):
        rows = [row(7, state="BEHIND"), row(8, state="BEHIND")]
        answers = {("merge", "7", False): BEHIND, ("merge", "8", False): BEHIND,
                   ("update", "7", False): (3, "", "maintainer-merge: will not update #7: the author must press Update branch\n"),
                   ("update", "8", False): OK,
                   ("update", "8", True): (0, UPDATED[1].replace("#7", "#8"), "")}
        gate, out = self.land(rows, answers)
        self.assertEqual(gate.real(), [("update", "8", (), True)])
        self.assertEqual(self.carry_calls, [("8", f"{8:040x}")])
        self.assertIn("#7: not updatable", out)

    def test_dry_run_calls_the_gate_only_as_a_rehearsal(self):
        gate, out = self.land([row(5)], {("merge", "5", False): OK}, "--dry-run")
        self.assertEqual(gate.real(), [])
        self.assertIn("#5: would merge", out)

    def test_posting_off_is_a_dry_run(self):
        os.environ["MAINTAINER_POST"] = "off"
        gate, out = self.land([row(5)], {("merge", "5", False): OK})
        self.assertEqual(gate.real(), [])

    def test_an_unreadable_listing_stops_the_pass_with_the_retry_code(self):
        err = io.StringIO()
        with self.assertRaises(SystemExit) as cm, mock.patch.object(sys, "stderr", err):
            self.land([], {}, listing=False)
        self.assertEqual(cm.exception.code, 75, "run.sh reads 75 as 'nothing was read, try again later'")
        self.assertIn("could not list the open pull requests", err.getvalue())

    def test_a_second_pass_does_not_run_beside_the_first(self):
        import fcntl
        self.mod.ROOT.mkdir(parents=True, exist_ok=True)
        fd = os.open(self.mod.ROOT / "land.lock", os.O_RDWR | os.O_CREAT, 0o600)
        fcntl.flock(fd, fcntl.LOCK_EX)
        try:
            gate, out = self.land([row(5)], {("merge", "5", False): OK})
        finally:
            os.close(fd)
        self.assertEqual(gate.calls, [])
        self.assertIn("another land pass holds land.lock", out)

    def test_a_pass_leaves_a_stamp_that_says_whether_it_acted(self):
        import json
        stamp = self.mod.ROOT / "state" / "last-land.json"
        self.land([], {})
        quiet = json.loads(stamp.read_text())
        self.assertEqual((quiet["acted"], quiet["posted"]), (False, True))
        self.land([row(5)], {("merge", "5", False): OK, ("merge", "5", True): MERGED})
        did = json.loads(stamp.read_text())
        self.assertEqual((did["acted"], did["posted"]), (True, True))
        self.assertTrue(any("#5: merged" in line for line in did["log"]))

    def test_status_shows_the_last_pass_and_whether_it_acted(self):
        self.assertIn("never", self.mod._land_status_row("in 9m"))
        self.land([row(5)], {("merge", "5", False): OK, ("merge", "5", True): MERGED})
        stamp = self.mod.ROOT / "state" / "last-land.json"
        mtime = stamp.stat().st_mtime
        line = self.mod._land_status_row("in 9m", now=mtime + 300)
        self.assertRegex(line, r"^land +20\d\d-\d\d-\d\dT\d\d:\d\d +5m +acted +- +in 9m$")
        self.land([], {})
        self.assertIn("idle", self.mod._land_status_row("in 9m"))
        self.land([row(5)], {("merge", "5", False): OK}, "--dry-run")
        self.assertIn("dry run", self.mod._land_status_row("in 9m"))
        self.assertIn("3h", self.mod._land_status_row("in 9m", now=stamp.stat().st_mtime + 3 * 3600))

    def test_the_identity_is_pinned_before_anything_is_read_or_posted(self):
        order = []
        self.mod._land_pin_identity = lambda: order.append("pin")
        gate = Gate({("merge", "5", False): OK})
        with mock.patch.object(self.mod, "gh_list", side_effect=lambda *a, **k: order.append("list") or [row(5)]), \
                mock.patch.object(self.mod, "_land_gate", gate), redirect_stdout(io.StringIO()):
            self.mod.cmd_land(["--dry-run"])
        self.assertEqual(order[:2], ["pin", "list"])

    # --- the author pressed Update branch, or has to -------------------------------------

    def old_approval(self, number, state="APPROVED", **kw):
        return row(number, approved=False, verdicts=[
            {"author": {"login": ME}, "state": state, "commit": {"oid": "b" * 40},
             "submittedAt": "2026-12-10T10:00:00Z"}], **kw)

    def test_an_approval_left_behind_by_an_authors_update_is_carried(self):
        _, out = self.land([self.old_approval(7)], {("merge", "7", False): OTHER})
        self.assertEqual(self.carry_calls, [("7", "b" * 40)])
        self.assertIn("#7: approval carried", out)

    def test_a_head_that_moved_with_new_work_is_left_alone_and_silent(self):
        self.carry_result = (False, "abc is not a merge of two commits")
        _, out = self.land([self.old_approval(7)], {})
        self.assertEqual(len(self.carry_calls), 1)
        self.assertNotIn("#7", out)

    def test_nothing_is_carried_for_a_change_request_a_draft_dependabot_or_my_own(self):
        rows = [self.old_approval(1, state="CHANGES_REQUESTED"), self.old_approval(2, draft=True),
                self.old_approval(3, author=self.mod.DEPENDABOT_APP), self.old_approval(4, author=ME)]
        self.land(rows, {})
        self.assertEqual(self.carry_calls, [])

    def test_a_dry_run_carries_nothing(self):
        self.land([self.old_approval(7)], {}, "--dry-run")
        self.assertEqual(self.carry_calls, [])

    ASK = (1, "", "maintainer-merge: will not update #7: the author must press Update branch; they have not "
                  "allowed maintainer edits\n")

    def ask(self, thread, *args):
        posted = []

        def spawn(argv, **kw):
            self.assertEqual(argv[:4], ("gh", "api", "-X", "POST"), argv)
            posted.append([a for a in argv if a.startswith("body=")][0])
            return mock.Mock(returncode=0, stdout="", stderr="")

        def lines(*a):
            if isinstance(thread, BaseException):
                raise thread
            return thread

        answers = {("merge", "7", False): BEHIND, ("update", "7", False): self.ASK}
        with mock.patch.object(self.mod, "_spawn", spawn), mock.patch.object(self.mod, "_gh_lines", lines):
            _, out = self.land([row(7, state="BEHIND")], answers, *args)
        return posted, out

    def test_a_fork_i_cannot_push_to_is_asked_once_for_an_update(self):
        posted, out = self.ask([])
        self.assertEqual(len(posted), 1, out)
        self.assertIn("press Update branch", posted[0])
        self.assertIn(self.mod._LAND_ASK_MARK.format(head=f"{7:040x}"), posted[0])
        self.assertIn("#7: asked its author", out)

    def test_it_does_not_ask_twice_for_the_same_head(self):
        thread = [{"user": ME, "body": "x " + self.mod._LAND_ASK_MARK.format(head=f"{7:040x}")}]
        posted, _ = self.ask(thread)
        self.assertEqual(posted, [])

    def test_a_marker_somebody_else_wrote_does_not_stop_the_request(self):
        thread = [{"user": "stranger", "body": self.mod._LAND_ASK_MARK.format(head=f"{7:040x}")}]
        posted, _ = self.ask(thread)
        self.assertEqual(len(posted), 1)

    def test_an_unreadable_thread_asks_nothing(self):
        posted, out = self.ask(SystemExit("no"))
        self.assertEqual(posted, [])
        self.assertIn("cannot read the thread", out)

    def test_a_dry_run_asks_nothing_and_says_so(self):
        posted, out = self.ask([], "--dry-run")
        self.assertEqual(posted, [])
        self.assertIn("would ask", out)

    def test_an_unknown_argument_is_a_usage_error(self):
        with self.assertRaises(self.mod._Usage):
            self.land([], {}, "--now")

    # --- Dependabot ----------------------------------------------------------------------

    def deps_pass(self, nxt, rows, answers=None):
        self.mod._deps_level.stop() if False else None
        with mock.patch.object(self.mod, "_deps_level", return_value="minor"), \
                mock.patch.object(self.mod, "_deps_block", return_value=[f"#{rows[0]['number']} x", f"  next: {nxt}"]), \
                mock.patch.object(self.mod, "_spawn") as spawn:
            spawn.return_value = mock.Mock(returncode=0, stdout="asked Dependabot to rebase\n", stderr="")
            gate, out = self.land(rows, answers or {})
        return gate, out, spawn

    def test_verify_means_a_receipt_then_an_approval(self):
        r = row(11, approved=False, author=self.mod.DEPENDABOT_APP, head="c" * 40)
        gate, out, spawn = self.deps_pass("verify", [r], {("verify-deps", "11", True): (0, "receipt\n", "")})
        self.assertEqual(gate.real(), [("verify-deps", "11", ("c" * 40,), True)])
        approve = [c.args[0] for c in spawn.call_args_list if "review" in c.args[0]]
        self.assertEqual(len(approve), 1)
        self.assertIn("--approve", approve[0])
        self.assertIn("Dependency receipt: maintainer-merge verify-deps at cccccccc.", approve[0])
        self.assertIn("#11: verify-deps receipt at cccccccc, approved", out)

    def test_a_refused_receipt_posts_no_approval(self):
        r = row(11, approved=False, author=self.mod.DEPENDABOT_APP)
        gate, out, spawn = self.deps_pass("verify", [r], {("verify-deps", "11", True): (1, "", "maintainer-merge: no\n")})
        self.assertEqual([c for c in spawn.call_args_list if "review" in c.args[0]], [])
        self.assertIn("#11: verify-deps refused: no", out)

    def test_rebase_asks_dependabot_once_through_deps_rebase(self):
        r = row(12, approved=False, author=self.mod.DEPENDABOT_APP, state="BEHIND")
        gate, out, spawn = self.deps_pass("rebase", [r])
        self.assertEqual(spawn.call_args_list[0].args[0][1:], ("deps", "rebase", "12"))
        self.assertEqual(gate.real(), [])

    def test_recreate_is_asked_through_deps_recreate_and_never_as_a_rebase(self):
        r = row(12, approved=False, author=self.mod.DEPENDABOT_APP, state="BEHIND")
        gate, out, spawn = self.deps_pass("recreate", [r])
        self.assertEqual([c.args[0][1:] for c in spawn.call_args_list], [("deps", "recreate", "12")])
        self.assertEqual(gate.real(), [])

    def test_a_dry_run_names_the_recreate_and_posts_nothing(self):
        r = row(12, approved=False, author=self.mod.DEPENDABOT_APP, state="BEHIND")
        with mock.patch.object(self.mod, "_deps_level", return_value="minor"), \
                mock.patch.object(self.mod, "_deps_block", return_value=["#12 x", "  next: recreate"]), \
                mock.patch.object(self.mod, "_spawn") as spawn:
            gate, out = self.land([r], {}, "--dry-run")
        self.assertEqual(spawn.call_args_list, [])
        self.assertIn("#12: would ask Dependabot to recreate", out)

    # --- receipts of merged pull requests -----------------------------------------------------

    def receipts(self, *numbers):
        d = self.mod.ROOT / "receipts"
        d.mkdir(parents=True, exist_ok=True)
        for n in numbers:
            (d / f"{n}.json").write_text("{}")
        return d

    def land_with_states(self, rows, states, *args):
        with mock.patch.object(self.mod, "gh_json", side_effect=lambda *a, **k: (
                {"state": states[a[2]]} if states.get(a[2]) else None)):
            return self.land(rows, {}, *args)

    def test_a_receipt_of_a_merged_pull_request_is_removed_and_the_report_says_so(self):
        d = self.receipts(893, 897)
        gate, out = self.land_with_states([], {"893": "MERGED", "897": "MERGED"})
        self.assertEqual(sorted(p.name for p in d.glob("*.json")), [])
        self.assertIn("#893: removed its receipt, the pull request is MERGED", out)
        self.assertIn("#897: removed its receipt, the pull request is MERGED", out)

    def test_a_receipt_of_an_open_closed_or_unreadable_pull_request_stays(self):
        d = self.receipts(5, 6, 7)
        gate, out = self.land_with_states([row(5, approved=False)], {"6": "CLOSED"})   # 7: gh answers nothing
        self.assertEqual(sorted(p.name for p in d.glob("*.json")), ["5.json", "6.json", "7.json"])
        self.assertNotIn("removed its receipt", out)

    def test_the_open_pull_request_is_not_even_asked_about(self):
        self.receipts(5)
        with mock.patch.object(self.mod, "gh_json") as asked:
            self.land([row(5, approved=False)], {})
        asked.assert_not_called()

    def test_a_dry_run_says_what_it_would_remove_and_removes_nothing(self):
        d = self.receipts(893)
        gate, out = self.land_with_states([], {"893": "MERGED"}, "--dry-run")
        self.assertTrue((d / "893.json").exists())
        self.assertIn("#893: would remove its receipt, the pull request is MERGED", out)

    def test_a_file_that_is_not_a_pull_request_number_is_left_alone(self):
        d = self.receipts("notes")
        gate, out = self.land_with_states([], {"notes": "MERGED"})
        self.assertTrue((d / "notes.json").exists())

    def test_wait_and_human_do_nothing(self):
        for word in ("wait", "human", "investigate"):
            r = row(13, approved=False, author=self.mod.DEPENDABOT_APP)
            gate, out, spawn = self.deps_pass(word, [r])
            self.assertEqual(spawn.call_args_list, [], word)
            self.assertEqual(gate.real(), [], word)

    def test_a_dry_run_asks_dependabot_for_nothing(self):
        r = row(12, approved=False, author=self.mod.DEPENDABOT_APP, state="BEHIND")
        with mock.patch.object(self.mod, "_deps_level", return_value="minor"), \
                mock.patch.object(self.mod, "_deps_block", return_value=["#12 x", "  next: rebase"]), \
                mock.patch.object(self.mod, "_spawn") as spawn:
            gate, out = self.land([r], {}, "--dry-run")
        self.assertEqual(spawn.call_args_list, [])
        self.assertIn("#12: would ask Dependabot to rebase", out)

    def test_a_dry_run_names_the_deps_steps_and_takes_none(self):
        r = row(11, approved=False, author=self.mod.DEPENDABOT_APP)
        with mock.patch.object(self.mod, "_deps_level", return_value="minor"), \
                mock.patch.object(self.mod, "_deps_block", return_value=["#11 x", "  next: verify"]), \
                mock.patch.object(self.mod, "_spawn") as spawn:
            gate, out = self.land([r], {}, "--dry-run")
        self.assertEqual(spawn.call_args_list, [])
        self.assertEqual(gate.real(), [])
        self.assertIn("#11: would verify-deps at", out)


class Identity(unittest.TestCase):
    """`_land_pin_identity`: the pass acts as the profile's account or not at all."""

    def setUp(self):
        env = mock.patch.dict(os.environ, {"MAINTAINER_ACCOUNT": "VladimirRott"})
        env.start()
        self.addCleanup(env.stop)
        argv = mock.patch.object(sys, "argv", list(sys.argv))
        argv.start()
        self.addCleanup(argv.stop)
        self.tmp = Path(tempfile.mkdtemp(prefix="identity-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        (self.tmp / "repo").mkdir()
        self.mod = load_maintainer(self.tmp / "repo", self.tmp / "state")
        os.environ["MAINTAINER_ACCOUNT"] = "VladimirRott"
        os.environ["GH_TOKEN"] = "stale-token"
        os.environ["GITHUB_TOKEN"] = "other-token"
        self.calls = []

    def pin(self, token=("tok-123", 0), login=("vladimirrott\n", 0)):
        def spawn(args, **kw):
            self.calls.append(args)
            if args[:3] == ("gh", "auth", "token"):
                return mock.Mock(returncode=token[1], stdout=token[0], stderr="")
            return mock.Mock(returncode=login[1], stdout=login[0], stderr="")
        with mock.patch.object(self.mod, "_spawn", spawn), mock.patch.object(sys, "stderr", io.StringIO()) as err:
            try:
                self.mod._land_pin_identity()
                return None, err.getvalue()
            except SystemExit as e:
                return e.code, err.getvalue()

    def test_the_token_of_the_profile_account_replaces_whatever_the_environment_held(self):
        code, _ = self.pin()
        self.assertIsNone(code)
        self.assertEqual(os.environ["GH_TOKEN"], "tok-123")
        self.assertNotIn("GITHUB_TOKEN", os.environ)
        self.assertEqual(self.calls[0], ("gh", "auth", "token", "--hostname", "github.com", "--user", "VladimirRott"))

    def test_no_token_for_the_account_refuses_and_leaves_the_environment_alone(self):
        code, err = self.pin(token=("", 1))
        self.assertEqual(code, 1)
        self.assertEqual(os.environ["GH_TOKEN"], "stale-token")
        self.assertIn("could not take a token for VladimirRott", err)

    def test_a_token_that_resolves_to_another_account_refuses(self):
        code, err = self.pin(login=("someone-else\n", 0))
        self.assertEqual(code, 1)
        self.assertIn("resolves to 'someone-else', not VladimirRott", err)
        self.assertNotIn("tok-123", err)

    def test_a_token_that_cannot_be_resolved_is_a_retry_not_a_refusal(self):
        for login in (("", 1), ("", 0)):
            code, err = self.pin(login=login)
            self.assertEqual(code, 75, login)
            self.assertNotIn("tok-123", err)


def git(cwd, *args, env=None):
    done = subprocess.run(("git", "-C", str(cwd), *args), capture_output=True, text=True,
                          env={**os.environ, "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.com",
                               "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.com",
                               "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null",
                               **(env or {})})
    if done.returncode != 0:
        raise AssertionError(f"git {' '.join(args)}: {done.stderr}")
    return done.stdout.strip()


class Carry(unittest.TestCase):
    """`_land_carry` on real repositories: origin holds main and refs/pull/7/head, REPO is a clone."""

    def setUp(self):
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        argv = mock.patch.object(sys, "argv", list(sys.argv))
        argv.start()
        self.addCleanup(argv.stop)
        self.tmp = Path(tempfile.mkdtemp(prefix="carry-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.origin, self.work = self.tmp / "origin.git", self.tmp / "work"
        git(self.tmp, "init", "-q", "--bare", "-b", "main", str(self.origin))
        git(self.tmp, "clone", "-q", str(self.origin), str(self.work))
        git(self.work, "checkout", "-q", "-b", "main")
        self.commit("a.txt", "one\n", "base")
        git(self.work, "push", "-q", "origin", "main")
        # The author's branch: one commit on top of the base. This is the head the account approved.
        git(self.work, "checkout", "-q", "-b", "feature")
        self.commit("feature.txt", "mine\n", "author's change")
        self.old = git(self.work, "rev-parse", "HEAD")
        # The base moves on with a change of its own.
        git(self.work, "checkout", "-q", "main")
        self.commit("b.txt", "base moved\n", "base moves")
        git(self.work, "push", "-q", "origin", "main")
        self.mod = load_maintainer(self.work, self.tmp / "state")
        patch = mock.patch.object(self.mod, "_owner", return_value=ME)
        patch.start()
        self.addCleanup(patch.stop)
        self.posted = []
        self.view = None
        self.post_rc = 0

    def commit(self, name, text, message):
        (self.work / name).write_text(text)
        git(self.work, "add", name)
        git(self.work, "commit", "-q", "-m", message)

    def update_merge(self):
        """What GitHub's Update branch button makes: a merge of the base into the feature branch."""
        git(self.work, "checkout", "-q", "feature")
        git(self.work, "merge", "-q", "--no-ff", "-m", "Merge branch main into feature", "main")
        return git(self.work, "rev-parse", "HEAD")

    def publish(self, head):
        git(self.work, "push", "-q", "origin", f"{head}:refs/pull/7/head", "--force")

    def carry(self, new, base="main", gh_head=None, reviews=None):
        def gh_json(*args):
            if "reviews" in args[-1] and "baseRefName" in args[-1]:
                return {"headRefOid": gh_head or new, "baseRefName": base, "reviews": []}
            if self.view is not None:
                return self.view
            return {"headRefOid": new, "reviews": [
                {"author": {"login": ME}, "state": "APPROVED", "commit": {"oid": new},
                 "submittedAt": "2026-12-10T12:00:00Z"}]}

        real = self.mod._spawn

        def spawn(args, **kw):
            if args[0] == "gh":
                self.posted.append(args)
                return mock.Mock(returncode=self.post_rc, stdout="", stderr="HTTP 422" if self.post_rc else "")
            return real(args, **kw)

        with mock.patch.object(self.mod, "gh_json", gh_json), mock.patch.object(self.mod, "_spawn", spawn):
            return self.mod._land_carry("7", self.old)

    def refs_left(self):
        return git(self.work, "for-each-ref", "refs/maintainer")

    def test_an_update_that_only_merged_the_base_in_carries_the_approval(self):
        new = self.update_merge()
        self.publish(new)
        ok, why = self.carry(new)
        self.assertTrue(ok, why)
        self.assertEqual(len(self.posted), 1)
        argv = self.posted[0]
        self.assertEqual(argv[:4], ("gh", "api", "-X", "POST"))
        self.assertIn("repos/", argv[4])
        self.assertIn("/pulls/7/reviews", argv[4])
        self.assertIn(f"commit_id={new}", argv)
        self.assertIn("event=APPROVE", argv)
        self.assertEqual(self.refs_left(), "", "no ref is left behind in the checkout")

    def test_the_approval_is_read_back_and_a_missing_one_is_not_carried(self):
        new = self.update_merge()
        self.publish(new)
        self.view = {"headRefOid": new, "reviews": []}
        ok, why = self.carry(new)
        self.assertFalse(ok)
        self.assertIn("does not list it", why)

    def test_a_refused_post_is_not_carried(self):
        new = self.update_merge()
        self.publish(new)
        self.post_rc = 1
        ok, why = self.carry(new)
        self.assertFalse(ok)
        self.assertIn("GitHub refused my approval", why)

    def test_a_head_that_moved_after_the_update_is_not_carried_and_posts_nothing(self):
        new = self.update_merge()
        self.commit("late.txt", "slipped in\n", "pushed after the update")
        self.publish(git(self.work, "rev-parse", "HEAD"))
        ok, why = self.carry(new)
        self.assertFalse(ok)
        self.assertIn("moved again", why)
        self.assertEqual(self.posted, [])

    def test_a_rebase_is_not_a_merge_of_the_approved_head_and_carries_nothing(self):
        git(self.work, "checkout", "-q", "feature")
        git(self.work, "rebase", "-q", "main")
        new = git(self.work, "rev-parse", "HEAD")
        self.publish(new)
        ok, why = self.carry(new)
        self.assertFalse(ok)
        self.assertIn("not a merge of two commits", why)
        self.assertEqual(self.posted, [])

    def test_a_merge_whose_first_parent_is_not_the_approved_head_carries_nothing(self):
        git(self.work, "checkout", "-q", "feature")
        self.commit("sneak.txt", "unreviewed\n", "a commit beside the approved head")
        git(self.work, "merge", "-q", "--no-ff", "-m", "merge main", "main")
        new = git(self.work, "rev-parse", "HEAD")
        self.publish(new)
        ok, why = self.carry(new)
        self.assertFalse(ok)
        self.assertIn("not the approved head", why)
        self.assertEqual(self.posted, [])

    def test_a_second_parent_that_is_not_on_the_base_branch_carries_nothing(self):
        git(self.work, "checkout", "-q", "-b", "other", "main")
        self.commit("other.txt", "not merged to main\n", "work that is not on main")
        git(self.work, "checkout", "-q", "feature")
        git(self.work, "merge", "-q", "--no-ff", "-m", "merge other", "other")
        new = git(self.work, "rev-parse", "HEAD")
        self.publish(new)
        ok, why = self.carry(new)
        self.assertFalse(ok)
        self.assertIn("not on the base branch", why)
        self.assertEqual(self.posted, [])

    def test_a_merge_commit_that_carries_an_extra_change_in_its_tree_carries_nothing(self):
        git(self.work, "checkout", "-q", "feature")
        git(self.work, "merge", "-q", "--no-ff", "--no-commit", "main")
        (self.work / "evil.txt").write_text("hand-edited into the merge\n")
        git(self.work, "add", "evil.txt")
        git(self.work, "commit", "-q", "-m", "Merge branch main into feature")
        new = git(self.work, "rev-parse", "HEAD")
        self.publish(new)
        ok, why = self.carry(new)
        self.assertFalse(ok)
        self.assertIn("carried something else in", why)
        self.assertEqual(self.posted, [])

    def test_a_base_branch_name_that_git_would_read_as_an_option_is_refused(self):
        new = self.update_merge()
        self.publish(new)
        ok, why = self.carry(new, base="--upload-pack=x")
        self.assertFalse(ok)
        self.assertIn("not one I will hand to git", why)
        self.assertEqual(self.posted, [])

    def test_a_head_that_is_not_forty_hex_digits_is_refused(self):
        new = self.update_merge()
        self.publish(new)
        ok, why = self.carry(new, gh_head="1234abcd")
        self.assertFalse(ok)
        self.assertIn("not a 40-hex commit", why)
        self.assertEqual(self.posted, [])

    def test_a_pull_request_that_cannot_be_read_is_not_carried(self):
        new = self.update_merge()
        self.publish(new)
        with mock.patch.object(self.mod, "gh_json", return_value=None):
            ok, why = self.mod._land_carry("7", self.old)
        self.assertFalse(ok)
        self.assertIn("could not read the pull request", why)


if __name__ == "__main__":
    unittest.main()
