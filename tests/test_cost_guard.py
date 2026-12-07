#!/usr/bin/env python3
"""scripts/cost-guard.py: the per-run cap, the day and month limits, the doctor's
suggestions and the suspect-run record (magent#358).

Run: python3 -B tests/test_cost_guard.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and
this checkout otherwise.

Every case runs the program the way run.sh and the doctor run it, as a child
process with an explicit clock (`--now`) and TZ=UTC, over usage records written
in the shape scripts/transcript.py writes them. No case calls the network, gh or
the real claude: `claude` on the PATH of the billing cases is a stub.

The figures in the expected values are computed here, by a second path that
shares no code with the program: a plain list of (profile, stamp, cost) triples
summed with decimal arithmetic.
"""
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from decimal import ROUND_CEILING, Decimal
from pathlib import Path

ROOT = (Path(os.environ["MX_TREE"]).resolve() if os.environ.get("MX_TREE")
        else Path(__file__).resolve().parent.parent)
SCRIPT = ROOT / "scripts" / "cost-guard.py"
TRANSCRIPT = ROOT / "scripts" / "transcript.py"

os.environ["TZ"] = "UTC"
time.tzset()


def load_module():
    spec = importlib.util.spec_from_file_location("cost_guard", SCRIPT)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def epoch(stamp: str) -> int:
    """UTC epoch of a run stamp, written without the module under test."""
    return int(time.mktime(time.strptime(stamp, "%Y-%m-%dT%H-%M")))


# Policy and tunables a profile and lib/defaults.env would supply. The tunables
# repeat the defaults the issue names; run.sh passes whatever the profile says.
BASE = {
    "COST_DAY_MAX_USD": "40",
    "COST_MONTH_MAX_USD": "400",
    "COST_RUN_MAX_USD": "30",
    "COST_RUN_FLOOR_USD": "3",
    "COST_RUN_MIN_RUNS": "5",
    "COST_RUN_P95_FACTOR": "2",
    "COST_HISTORY_DAYS": "30",
    "COST_SUGGEST_FACTOR": "1.5",
    "COST_ALERT_PERCENT": "80",
    "COST_SETTLE_HOURS": "4",
}

NOW = epoch("2026-12-06T12-00")


def usage_record(cost, turns=12, subtype="success", is_error=False):
    """The record scripts/transcript.py writes, key for key."""
    tot = {"input_tokens": 98, "output_tokens": 38343,
           "cache_creation_input_tokens": 412000, "cache_read_input_tokens": 9800000}
    tot["billable_input_tokens"] = (tot["input_tokens"] + tot["cache_creation_input_tokens"]
                                    + tot["cache_read_input_tokens"])
    return {
        "subtype": subtype, "is_error": is_error, "duration_ms": 1085000,
        "duration_api_ms": 900000, "num_turns": turns, "cost_usd_estimate": cost,
        "session_id": "s", "main_loop": {k: tot[k] for k in tot if k != "billable_input_tokens"},
        "by_model": {"opus": {**{k: tot[k] for k in tot if k != "billable_input_tokens"},
                              "cost_usd_estimate": cost}},
        "totals": tot,
    }


class Host:
    """One fixture machine: a tree with profiles, and a state directory for each."""

    def __init__(self, test, profiles=("fx",), env_state=None):
        self.tmp = Path(tempfile.mkdtemp(prefix="cost-guard-"))
        test.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.tree = self.tmp / "tree"
        (self.tree / "scripts").mkdir(parents=True)
        shutil.copy(SCRIPT, self.tree / "scripts" / "cost-guard.py")
        self.home = self.tmp / "home"
        self.home.mkdir()
        self.profiles = {}
        for name in profiles:
            pdir = self.tree / "profiles" / name
            pdir.mkdir(parents=True)
            (pdir / "profile.env").write_text(
                f'STATE_DIR="${{MAINTAINER_STATE_DIR:-$HOME/.local/state/{name}-maint}}"\n')
            self.profiles[name] = self.home / ".local" / "state" / f"{name}-maint"
        # The template is scaffolding, never a profile with spend.
        tpl = self.tree / "profiles" / "_template"
        tpl.mkdir(parents=True)
        (tpl / "profile.env").write_text('STATE_DIR="$HOME/.local/state/__PROFILE__-maint"\n')
        self.stub_dir = self.tmp / "bin"
        self.stub_dir.mkdir()
        self.env_state = env_state
        # The real claude must never be reachable from a case. This one records the call
        # and answers like a CLI that has nothing to say.
        self.stub("claude", f'echo "$*" >> "{self.tmp}/claude.calls"; exit 97')

    def state(self, name):
        d = self.profiles[name]
        (d / "logs").mkdir(parents=True, exist_ok=True)
        (d / "state").mkdir(parents=True, exist_ok=True)
        return d

    def usage(self, name, stamp, task, cost, **kw):
        path = self.state(name) / "logs" / f"{stamp}-{task}.usage.json"
        path.write_text(json.dumps(usage_record(cost, **kw), indent=2) + "\n")
        return path

    def commands_only(self, name, stamp, task):
        path = self.state(name) / "logs" / f"{stamp}-{task}.commands"
        path.write_text("$ ls\n")
        return path

    def stub(self, name, body):
        path = self.stub_dir / name
        path.write_text("#!/bin/bash\n" + body + "\n")
        path.chmod(0o755)

    def run(self, mode, *args, pairs=None, now=NOW, state=None, profile="fx", extra_env=None,
            use_path=True):
        cfg = dict(BASE)
        cfg.update(pairs or {})
        cmd = [sys.executable, "-B", str(self.tree / "scripts" / "cost-guard.py"), mode, profile, *args]
        cmd += ["--state-dir", str(state or self.state(profile)), "--now", str(now)]
        cmd += [f"{k}={v}" for k, v in cfg.items() if v is not None]
        env = {"HOME": str(self.home), "TZ": "UTC",
               "PATH": str(self.stub_dir) if use_path else "/nonexistent"}
        if self.env_state:
            env["MAINTAINER_STATE_DIR"] = self.env_state
        env.update(extra_env or {})
        p = subprocess.run(cmd, capture_output=True, text=True, env=env, timeout=60)
        return p

    def claude_calls(self):
        path = self.tmp / "claude.calls"
        return path.read_text().splitlines() if path.exists() else []

    def check(self, task="review", **kw):
        p = self.run("check", task, **kw)
        return p, parse(p.stdout)


def parse(text):
    out = {}
    for line in text.splitlines():
        if "=" in line:
            k, _, v = line.partition("=")
            out[k] = v
    return out


def d(x):
    return Decimal(str(x))


def total(rows, since=None, month=None):
    """The independent sum: rows are (profile, stamp, cost)."""
    s = Decimal("0")
    for _, stamp, cost in rows:
        if since is not None and not epoch(stamp) > since:
            continue
        if month is not None and stamp[:7] != month:
            continue
        s += d(cost)
    return s


class Percentile(unittest.TestCase):
    def setUp(self):
        self.m = load_module()

    def test_linear_interpolation_between_ranks(self):
        # numpy.percentile([1,2,3,4,5], 95) is 4.8 under the default method.
        self.assertAlmostEqual(self.m.percentile([1, 2, 3, 4, 5], 0.95), 4.8, places=9)
        self.assertAlmostEqual(self.m.percentile([2, 4], 0.5), 3.0, places=9)
        self.assertEqual(self.m.percentile([7], 0.95), 7)

    def test_input_order_does_not_matter(self):
        self.assertAlmostEqual(self.m.percentile([5, 1, 4, 2, 3], 0.95), 4.8, places=9)

    def test_it_reproduces_the_figure_the_issue_quotes_for_magent_review(self):
        # The 26 review costs of one profile between 2026-11-06 and 2026-12-04, as
        # its usage files recorded them (four decimals). The issue reads their
        # 95th percentile as about 11.89, which only the linear method gives:
        # the nearest-rank method gives 13.55.
        costs = [0.5508, 2.5397, 4.8365, 0.9296, 1.1009, 0.9872, 1.0623, 4.3723, 0.7395, 6.8971,
                 0.7543, 1.6318, 2.9933, 15.4077, 6.4726, 0.7047, 0.6985, 13.5508, 2.789, 3.6466,
                 2.0481, 3.8802, 6.8056, 1.3262, 1.016, 0.9095]
        self.assertEqual(len(costs), 26)
        self.assertEqual(round(self.m.percentile(costs, 0.95), 2), 11.89)

    def test_an_empty_list_has_no_percentile(self):
        with self.assertRaises(self.m.Refuse):
            self.m.percentile([], 0.95)


class RunCap(unittest.TestCase):
    def setUp(self):
        self.m = load_module()

    def cap(self, costs, floor=3, ceiling=30, min_runs=5, factor=2):
        return self.m.run_cap(costs, floor, ceiling, min_runs, factor)

    def test_fewer_than_five_runs_uses_the_ceiling(self):
        cap, basis = self.cap([1, 2, 3, 4])
        self.assertEqual((cap, basis), (30, ("ceiling", 4)))

    def test_five_runs_use_twice_the_95th_percentile(self):
        cap, basis = self.cap([5, 6, 7, 8, 9])
        # p95 of 5..9 is 8.8, twice that is 17.6
        self.assertAlmostEqual(cap, 17.6, places=9)
        self.assertEqual(basis, ("history", 5))

    def test_the_floor_lifts_a_cheap_task(self):
        cap, _ = self.cap([0.2, 0.3, 0.4, 0.5, 0.6])
        self.assertEqual(cap, 3)

    def test_the_ceiling_cuts_an_expensive_task(self):
        cap, _ = self.cap([20, 21, 22, 23, 24])
        self.assertEqual(cap, 30)

    def test_a_ceiling_under_the_floor_is_refused(self):
        with self.assertRaises(self.m.Refuse):
            self.cap([5, 6, 7, 8, 9], floor=3, ceiling=2)

    def test_runs_that_cost_nothing_are_not_evidence_of_the_task_cost(self):
        # Four real runs and three that never reached the model: still four runs.
        cap, basis = self.cap([0, 0, 0, 5, 6, 7, 8])
        self.assertEqual(basis, ("ceiling", 4))
        self.assertEqual(cap, 30)


class Guard(unittest.TestCase):
    """cost-guard.py check: the limits across every profile on the machine."""

    def two_profile_host(self):
        h = Host(self, profiles=("fx", "fy"))
        rows = [
            ("fx", "2026-12-06T08-00", "review", 5.25),
            ("fx", "2026-12-06T09-30", "issues", 1.10),
            ("fy", "2026-12-06T10-15", "review", 7.40),
            ("fy", "2026-12-05T13-00", "review", 4.05),   # 23 h before NOW: inside
            ("fx", "2026-12-05T11-00", "review", 9.99),   # 25 h before NOW: outside the day
            ("fy", "2026-12-01T09-00", "issues", 2.50),   # this month, outside the day
            ("fx", "2026-11-30T23-59", "review", 6.66),   # last month
        ]
        for prof, stamp, task, cost in rows:
            h.usage(prof, stamp, task, cost)
        return h, [(p, s, c) for p, s, _, c in rows]

    def test_the_day_and_month_totals_equal_an_independent_sum_over_both_profiles(self):
        h, rows = self.two_profile_host()
        p, out = h.check()
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(d(out["day_usd"]), total(rows, since=NOW - 86400))
        self.assertEqual(d(out["month_usd"]), total(rows, month="2026-12"))
        # And the figures are not the single-profile sums.
        self.assertNotEqual(d(out["day_usd"]), total([r for r in rows if r[0] == "fx"], since=NOW - 86400))
        self.assertEqual(out["verdict"], "ok")
        self.assertEqual(h.claude_calls(), [], "the guard must never start the backend")

    def test_a_record_exactly_a_day_old_is_outside_the_day_and_one_minute_younger_is_inside(self):
        h = Host(self)
        h.usage("fx", "2026-12-05T12-00", "review", 11.0)   # exactly 24 h
        h.usage("fx", "2026-12-05T12-01", "review", 3.0)    # 23 h 59 m
        _, out = h.check()
        self.assertEqual(d(out["day_usd"]), d(3.0))

    def test_the_month_is_the_calendar_month_at_a_boundary(self):
        h = Host(self)
        now = epoch("2026-12-01T00-30")
        h.usage("fx", "2026-11-30T23-59", "review", 6.0)
        h.usage("fx", "2026-12-01T00-05", "review", 1.5)
        _, out = h.check(now=now)
        self.assertEqual(d(out["month_usd"]), d(1.5))
        self.assertEqual(d(out["day_usd"]), d(7.5))

    def test_the_month_of_a_year_boundary_is_the_new_year_only(self):
        h = Host(self)
        now = epoch("2027-01-01T00-10")
        h.usage("fx", "2026-12-31T23-58", "review", 8.0)
        h.usage("fx", "2027-01-01T00-02", "review", 2.0)
        _, out = h.check(now=now)
        self.assertEqual(d(out["month_usd"]), d(2.0))

    def test_over_the_day_limit_stops_with_the_budget_message(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T08-00", "review", 25.0)
        h.usage("fx", "2026-12-06T09-00", "review", 16.0)
        p, out = h.check()
        self.assertEqual(p.returncode, 3, p.stdout + p.stderr)
        self.assertEqual(out["verdict"], "stop")
        self.assertIn("spend limit reached", out["message"])
        self.assertIn("COST_DAY_MAX_USD", out["message"])

    def test_spend_exactly_at_the_limit_stops(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T08-00", "review", 40.0)
        p, out = h.check()
        self.assertEqual((p.returncode, out["verdict"]), (3, "stop"))

    def month_host(self, per_record):
        h = Host(self)
        for day in range(1, 6):
            for hour in ("08", "09"):
                h.usage("fx", f"2026-12-0{day}T{hour}-00", "review", per_record)
        return h

    def test_the_month_stops_at_exactly_the_limit_and_not_a_cent_below_it(self):
        p, out = self.month_host(40.0).check()                 # ten records, 400.00 = the limit
        self.assertEqual((p.returncode, out["verdict"]), (3, "stop"), p.stdout)
        self.assertEqual(out["day_usd"], "0.000000", "the day must be quiet, so only the month can stop")
        self.assertIn("COST_MONTH_MAX_USD", out["message"])
        p, out = self.month_host(39.999).check()               # 399.99
        self.assertEqual((p.returncode, out["verdict"]), (0, "ok"), p.stdout)

    def test_a_record_dated_in_the_future_counts_toward_the_day_and_the_month(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T23-00", "review", 7.0)       # NOW is 12:00
        _, out = h.check()
        self.assertEqual(d(out["day_usd"]), d(7.0))
        self.assertEqual(d(out["month_usd"]), d(7.0))

    def raw_record(self, h, cost_text):
        path = h.state("fx") / "logs" / "2026-12-06T08-00-review.usage.json"
        path.write_text('{"cost_usd_estimate": %s, "num_turns": 3}\n' % cost_text)
        return path

    def test_a_negative_cost_refuses_the_run(self):
        h = Host(self)
        self.raw_record(h, "-1.5")
        p, _ = h.check()
        self.assertEqual(p.returncode, 2, p.stdout)
        self.assertIn("negative", p.stderr)

    def test_a_cost_that_is_not_a_finite_number_refuses_like_a_corrupt_record(self):
        for text in ("NaN", "Infinity", "-Infinity", "1e999", '"5.00"', "true", "[1]", "{}"):
            with self.subTest(cost=text):
                h = Host(self)
                self.raw_record(h, text)
                p, _ = h.check()
                self.assertEqual(p.returncode, 2, p.stdout)
                self.assertIn("usage.json", p.stderr)
                self.assertIn("cost", p.stderr)

    def test_a_cost_of_null_or_a_missing_key_is_still_unknown_not_a_refusal(self):
        h = Host(self)
        self.raw_record(h, "null")
        p, out = h.check()
        self.assertEqual((p.returncode, out["unknown_runs"]), (0, "1"))

    def test_the_sum_across_profiles_can_cross_the_limit_that_neither_profile_reaches(self):
        h = Host(self, profiles=("fx", "fy"))
        h.usage("fx", "2026-12-06T08-00", "review", 22.0)
        h.usage("fy", "2026-12-06T09-00", "review", 21.0)
        p, out = h.check()
        self.assertEqual((p.returncode, out["verdict"]), (3, "stop"), p.stdout)

    def test_over_the_month_limit_stops_even_when_the_day_is_quiet(self):
        h = Host(self)
        h.usage("fx", "2026-12-01T08-00", "review", 390.0)
        h.usage("fx", "2026-12-03T08-00", "review", 15.0)
        p, out = h.check()
        self.assertEqual(p.returncode, 3)
        self.assertIn("COST_MONTH_MAX_USD", out["message"])

    def test_the_template_profile_is_not_a_profile_with_spend(self):
        h = Host(self)
        tpl_state = h.home / ".local/state/__PROFILE__-maint/logs"
        tpl_state.mkdir(parents=True)
        (tpl_state / "2026-12-06T08-00-review.usage.json").write_text(json.dumps(usage_record(99.0)))
        _, out = h.check()
        self.assertEqual(d(out["day_usd"]), d(0))

    def test_a_state_override_in_the_environment_counts_one_directory_once(self):
        # The suite sets MAINTAINER_STATE_DIR so that no case reads the real
        # state. Every profile then resolves to that one directory.
        tmp = Path(tempfile.mkdtemp(prefix="cost-override-"))
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        h = Host(self, profiles=("fx", "fy"), env_state=str(tmp / "only"))
        (tmp / "only" / "logs").mkdir(parents=True)
        (tmp / "only" / "logs" / "2026-12-06T08-00-review.usage.json").write_text(
            json.dumps(usage_record(5.0)))
        _, out = h.check(state=tmp / "only")
        self.assertEqual(d(out["day_usd"]), d(5.0))

    def test_a_profile_that_has_never_run_adds_nothing_and_does_not_fail(self):
        h = Host(self, profiles=("fx", "fy"))
        h.usage("fx", "2026-12-06T08-00", "review", 5.0)
        p, out = h.check()
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(d(out["day_usd"]), d(5.0))

    def test_a_missing_limit_refuses_and_names_the_key(self):
        for key in ("COST_DAY_MAX_USD", "COST_MONTH_MAX_USD", "COST_RUN_MAX_USD"):
            with self.subTest(key=key):
                h = Host(self)
                p, out = h.check(pairs={key: ""})
                self.assertEqual(p.returncode, 2, p.stdout)
                self.assertIn(key, p.stderr)
                self.assertNotIn("verdict", out)

    def test_a_limit_that_is_not_a_positive_number_refuses(self):
        for bad in ("abc", "0", "-5", "1e3", "NaN", "inf", "12,5"):
            with self.subTest(value=bad):
                h = Host(self)
                p, out = h.check(pairs={"COST_DAY_MAX_USD": bad})
                self.assertEqual(p.returncode, 2, p.stdout)
                self.assertNotIn("verdict", out)

    def test_a_missing_tunable_refuses_rather_than_assume_a_value(self):
        h = Host(self)
        p, _ = h.check(pairs={"COST_RUN_FLOOR_USD": None})
        self.assertEqual(p.returncode, 2)
        self.assertIn("COST_RUN_FLOOR_USD", p.stderr)

    def test_an_unreadable_usage_record_refuses(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T08-00", "review", 5.0)
        (h.state("fx") / "logs" / "2026-12-06T09-00-review.usage.json").write_text('{"cost_usd_est')
        p, out = h.check()
        self.assertEqual(p.returncode, 2)
        self.assertIn("2026-12-06T09-00-review.usage.json", p.stderr)
        self.assertNotIn("verdict", out)

    def test_a_usage_record_whose_name_carries_no_stamp_refuses(self):
        h = Host(self)
        (h.state("fx") / "logs" / "scratch.usage.json").write_text(json.dumps(usage_record(5.0)))
        p, _ = h.check()
        self.assertEqual(p.returncode, 2)
        self.assertIn("scratch.usage.json", p.stderr)

    def test_a_profile_whose_state_directory_cannot_be_read_refuses(self):
        h = Host(self, profiles=("fx", "fy"))
        (h.tree / "profiles" / "fy" / "profile.env").write_text("STATE_DIR=\n")
        p, _ = h.check()
        self.assertEqual(p.returncode, 2)
        self.assertIn("fy", p.stderr)

    def test_a_run_that_started_the_model_and_left_no_usage_file_is_counted_unknown_not_zero(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T08-00", "review", 5.0)
        h.commands_only("fx", "2026-12-06T06-00", "review")      # 6 h old, settled
        _, out = h.check()
        self.assertEqual(out["unknown_runs"], "1")
        self.assertEqual(d(out["day_usd"]), d(5.0))

    def test_a_run_still_inside_the_settle_window_is_not_unknown(self):
        h = Host(self)
        h.commands_only("fx", "2026-12-06T10-00", "review")      # 2 h old
        _, out = h.check()
        self.assertEqual(out["unknown_runs"], "0")

    def test_a_record_with_no_cost_figure_is_unknown(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T08-00", "review", None)
        _, out = h.check()
        self.assertEqual(out["unknown_runs"], "1")
        self.assertEqual(d(out["day_usd"]), d(0))

    def test_the_run_cap_comes_from_this_profiles_history_of_this_task(self):
        h = Host(self, profiles=("fx", "fy"))
        costs = [5.0, 6.0, 7.0, 8.0, 9.0]
        for i, c in enumerate(costs):
            h.usage("fx", f"2026-11-{20 + i:02d}T10-00", "review", c)
        for i in range(6):                                  # another task, another profile
            h.usage("fx", f"2026-11-{10 + i:02d}T10-00", "issues", 0.5)
            h.usage("fy", f"2026-11-{10 + i:02d}T10-00", "review", 25.0)
        _, out = h.check(task="review")
        self.assertEqual(out["cap_usd"], "17.60")            # 2 x p95(5..9) = 2 x 8.8
        self.assertEqual(out["cap_basis"], "history:5")
        _, out = h.check(task="issues")
        self.assertEqual(out["cap_usd"], "3.00")             # 2 x 0.5 is under the floor
        _, out = h.check(task="audit")
        self.assertEqual(out["cap_usd"], "30.00")            # no history: the ceiling
        self.assertEqual(out["cap_basis"], "ceiling:0")

    def test_a_run_older_than_the_history_window_is_not_in_the_cap(self):
        h = Host(self)
        for i in range(5):
            h.usage("fx", f"2026-10-{10 + i:02d}T10-00", "review", 9.0)     # 50+ days old
        _, out = h.check()
        self.assertEqual(out["cap_basis"], "ceiling:0")


class Alerts(unittest.TestCase):
    def test_eighty_percent_announces_once_per_day_and_the_hundred_percent_after_it(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T08-00", "review", 33.0)      # 82.5 % of 40
        _, out = h.check()
        self.assertEqual((out["alert"], out["alert_scope"]), ("80", "day"))
        _, out = h.check()
        self.assertEqual(out["alert"], "none")                  # already said today
        h.usage("fx", "2026-12-06T09-00", "review", 8.0)       # 102.5 %
        p, out = h.check()
        self.assertEqual((p.returncode, out["alert"]), (3, "100"))
        _, out = h.check()
        self.assertEqual(out["alert"], "none")

    def test_two_profiles_over_the_line_announce_once_for_the_machine(self):
        h = Host(self, profiles=("fx", "fy"))
        h.usage("fx", "2026-12-06T08-00", "review", 20.0)
        h.usage("fy", "2026-12-06T09-00", "review", 13.0)      # 33 of 40, 82.5 % together
        _, first = h.check(profile="fx")
        _, second = h.check(profile="fy")
        self.assertEqual(first["alert"], "80")
        self.assertEqual(second["alert"], "none")

    def test_the_next_day_announces_again(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T08-00", "review", 33.0)
        h.check()
        h.usage("fx", "2026-12-07T08-00", "review", 33.0)
        _, out = h.check(now=epoch("2026-12-07T09-00"))
        self.assertEqual(out["alert"], "80")

    def test_the_month_limit_announces_in_its_own_right(self):
        h = Host(self)
        h.usage("fx", "2026-12-01T08-00", "review", 330.0)
        _, out = h.check()
        self.assertEqual((out["alert"], out["alert_scope"]), ("80", "month"))

    def test_below_the_threshold_says_nothing(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T08-00", "review", 31.0)       # 77.5 %
        _, out = h.check()
        self.assertEqual(out["alert"], "none")

    def test_exactly_at_the_threshold_announces_and_a_cent_below_it_does_not(self):
        h = Host(self)
        h.usage("fx", "2026-12-06T08-00", "review", 31.99)      # 79.975 % of 40
        _, out = h.check()
        self.assertEqual(out["alert"], "none")
        h.usage("fx", "2026-12-06T09-00", "review", 0.01)       # 32.00, exactly 80 %
        p, out = h.check()
        self.assertEqual((p.returncode, out["alert"], out["alert_scope"]), (0, "80", "day"))


class Doctor(unittest.TestCase):
    def history_host(self):
        h = Host(self, profiles=("fx", "fy"))
        # 30-day window: 2026-11-06 .. 2026-12-06
        rows = [("fx", "2026-11-10T09-00", "review", 10.0), ("fy", "2026-11-10T10-00", "review", 6.0),
                ("fx", "2026-11-20T09-00", "review", 4.0), ("fx", "2026-11-20T20-00", "issues", 2.0),
                ("fx", "2026-11-25T09-00", "review", 1.0), ("fx", "2026-11-26T09-00", "review", 1.0),
                ("fy", "2026-12-02T09-00", "review", 8.0),
                ("fx", "2026-10-01T09-00", "review", 100.0)]    # outside 30 days
        for p, s, t, c in rows:
            h.usage(p, s, t, c)
        return h, rows

    def doctor(self, h, **kw):
        p = h.run("doctor", "--backend", kw.pop("backend", "claude"), **kw)
        lines = [ln.split("\t") for ln in p.stdout.splitlines() if ln]
        return p, lines

    def test_missing_keys_fail_and_carry_a_suggested_value(self):
        h, rows = self.history_host()
        p, lines = self.doctor(h, pairs={"COST_DAY_MAX_USD": "", "COST_MONTH_MAX_USD": "", "COST_RUN_MAX_USD": ""})
        self.assertEqual(p.returncode, 0, p.stderr)
        fails = {ln[1].split(" ")[0]: ln for ln in lines if ln[0] == "fail"}
        self.assertEqual(set(fails), {"COST_DAY_MAX_USD", "COST_MONTH_MAX_USD", "COST_RUN_MAX_USD"})
        window = [(r[0], r[1], r[3]) for r in rows if epoch(r[1]) > NOW - 30 * 86400]
        month = (d("1.5") * total(window)).quantize(Decimal("0.01"), rounding=ROUND_CEILING)
        self.assertIn(f"{month}", fails["COST_MONTH_MAX_USD"][1])
        # largest 24-hour window of the 30 days: the two 2026-11-10 runs, 10 + 6 = 16
        day = (d("1.5") * d(16)).quantize(Decimal("0.01"), rounding=ROUND_CEILING)
        self.assertIn(f"{day}", fails["COST_DAY_MAX_USD"][1])
        # the run ceiling: 2 x the dearest single run of this profile in the window, 10
        self.assertIn("20.00", fails["COST_RUN_MAX_USD"][1])

    def test_a_profile_with_too_few_runs_gets_no_suggestion_and_says_why(self):
        h = Host(self)
        for i in range(3):
            h.usage("fx", f"2026-12-0{i + 1}T09-00", "review", 4.0)
        _, lines = self.doctor(h, pairs={"COST_DAY_MAX_USD": ""})
        row = next(ln for ln in lines if ln[1].startswith("COST_DAY_MAX_USD"))
        self.assertEqual(row[0], "fail")
        self.assertIn("3 run", row[1])
        self.assertNotIn("suggest 6", row[1])

    def test_no_history_at_all_suggests_nothing(self):
        h = Host(self)
        _, lines = self.doctor(h, pairs={"COST_MONTH_MAX_USD": ""})
        row = next(ln for ln in lines if ln[1].startswith("COST_MONTH_MAX_USD"))
        self.assertEqual(row[0], "fail")
        self.assertIn("no usage record", row[1])

    def test_set_keys_pass_and_show_the_suggestion_beside_them(self):
        h, _ = self.history_host()
        _, lines = self.doctor(h)
        oks = [ln for ln in lines if ln[0] == "ok" and ln[1].startswith("COST_")]
        self.assertEqual(len(oks), 3, lines)

    def test_an_unknown_run_is_a_warning_naming_it(self):
        h = Host(self)
        h.usage("fx", "2026-12-04T09-00", "review", 4.0)
        h.commands_only("fx", "2026-12-03T09-00", "review")
        _, lines = self.doctor(h)
        warn = [ln for ln in lines if ln[0] == "warn" and "started the model" in ln[1]]
        self.assertEqual(len(warn), 1, lines)
        self.assertIn("2026-12-03T09-00-review", warn[0][1])

    def test_a_missing_usage_file_is_not_counted_as_zero_spend_by_the_doctor(self):
        h = Host(self)
        h.usage("fx", "2026-12-04T09-00", "review", 4.0)
        h.commands_only("fx", "2026-12-03T09-00", "review")
        _, lines = self.doctor(h)
        self.assertFalse(any(ln[0] == "ok" and "has a usage record" in ln[1] for ln in lines), lines)

    def test_every_started_run_having_a_record_is_a_pass(self):
        h = Host(self)
        h.usage("fx", "2026-12-04T09-00", "review", 4.0)
        h.commands_only("fx", "2026-12-04T09-00", "review")
        _, lines = self.doctor(h)
        self.assertTrue(any(ln[0] == "ok" and "has a usage record" in ln[1] for ln in lines), lines)

    def test_a_suspect_marker_is_a_warning(self):
        h = Host(self)
        (h.state("fx") / "state" / "suspect-review.json").write_text(
            json.dumps({"task": "review", "run_id": "2026-12-04T09-00-review", "reason": "zero cost"}))
        _, lines = self.doctor(h)
        warn = [ln for ln in lines if ln[0] == "warn" and "suspect" in ln[1]]
        self.assertEqual(len(warn), 1, lines)
        self.assertIn("zero cost", warn[0][1])

    def test_a_backend_that_writes_no_usage_record_is_a_warning(self):
        h = Host(self)
        _, lines = self.doctor(h, backend="codex")
        self.assertTrue(any(ln[0] == "warn" and "codex" in ln[1] and "usage" in ln[1] for ln in lines), lines)

    def cost_basis(self, h, auth_json, rc=0):
        h.stub("claude", f"""
if [ "$1 $2" = "auth status" ]; then
    printf '%s\\n' '{auth_json}'
    exit {rc}
fi
echo "unexpected claude call: $*" >&2; exit 97""")
        _, lines = self.doctor(h)
        return [ln for ln in lines if "billing" in ln[1]]

    def test_a_claude_ai_login_reads_as_a_subscription_window(self):
        h = Host(self)
        row = self.cost_basis(h, '{"loggedIn": true, "authMethod": "claude.ai", "subscriptionType": "team", '
                              '"email": "someone@example.test", "orgName": "Org"}')
        self.assertEqual(len(row), 1)
        self.assertEqual(row[0][0], "ok")
        self.assertIn("subscription", row[0][1])
        self.assertIn("transient", row[0][1])
        self.assertNotIn("someone@example.test", row[0][1])
        self.assertNotIn("Org", row[0][1])

    def test_an_api_key_reads_as_per_token_billing(self):
        h = Host(self)
        for method in ("api_key", "api_key_helper", "third_party"):
            with self.subTest(method=method):
                row = self.cost_basis(h, '{"loggedIn": true, "authMethod": "%s"}' % method)
                self.assertEqual(row[0][0], "ok")
                self.assertIn("per token", row[0][1])

    def test_an_oauth_token_reads_as_a_subscription(self):
        h = Host(self)
        row = self.cost_basis(h, '{"loggedIn": true, "authMethod": "oauth_token"}')
        self.assertIn("subscription", row[0][1])

    def test_a_method_it_does_not_know_is_reported_as_unknown_not_guessed(self):
        h = Host(self)
        row = self.cost_basis(h, '{"loggedIn": true, "authMethod": "something_new"}')
        self.assertEqual(row[0][0], "warn")
        self.assertIn("cannot tell", row[0][1])

    def test_no_row_repeats_a_value_read_from_the_login_answer(self):
        h = Host(self)
        cases = [('claude.ai', 'team'), ('oauth_token', 'enterprise'), ('api_key', 'x'),
                 ('third_party', 'x'), ('something_new', 'proplan')]
        for method, plan in cases:
            with self.subTest(method=method):
                row = self.cost_basis(h, '{"loggedIn": true, "authMethod": "%s", "subscriptionType": "%s"}'
                                      % (method, plan))
                self.assertEqual(len(row), 1)
                for raw in (method, plan):
                    if raw != "x":
                        self.assertNotIn(raw, row[0][1] + row[0][2])
                if method == "something_new":
                    self.assertEqual(row[0][0], "warn")
                    self.assertIn("login method is not one this tool knows", row[0][1])

    def test_an_unreadable_answer_is_unknown(self):
        h = Host(self)
        row = self.cost_basis(h, "not json")
        self.assertEqual(row[0][0], "warn")
        self.assertIn("cannot tell", row[0][1])

    def test_not_logged_in_is_unknown(self):
        h = Host(self)
        row = self.cost_basis(h, '{"loggedIn": false, "authMethod": "none"}', rc=1)
        self.assertEqual(row[0][0], "warn")

    def test_claude_missing_from_the_path_is_unknown(self):
        h = Host(self)
        _, lines = self.doctor(h, use_path=False)
        row = [ln for ln in lines if "billing" in ln[1]]
        self.assertEqual(row[0][0], "warn")
        self.assertIn("cannot tell", row[0][1])


class Suspect(unittest.TestCase):
    def suspect(self, h, stamp="2026-12-04T09-00", task="review"):
        p = h.run("suspect", task, f"{stamp}-{task}")
        return p

    def marker(self, h, task="review"):
        return h.state("fx") / "state" / f"suspect-{task}.json"

    def test_a_cost_that_is_no_usable_number_is_a_reason_not_a_crash(self):
        h = Host(self)
        path = h.state("fx") / "logs" / "2026-12-04T09-00-review.usage.json"
        path.write_text('{"cost_usd_estimate": "5", "num_turns": 3}\n')
        p = h.run("suspect", "review", "2026-12-04T09-00-review")
        self.assertEqual(p.returncode, 0, p.stderr)
        marker = h.state("fx") / "state" / "suspect-review.json"
        self.assertIn("not a usable number", marker.read_text())

    def test_zero_cost_is_recorded(self):
        h = Host(self)
        h.usage("fx", "2026-12-04T09-00", "review", 0)
        p = self.suspect(h)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertIn("zero cost", p.stdout)
        rec = json.loads(self.marker(h).read_text())
        self.assertEqual(rec["run_id"], "2026-12-04T09-00-review")

    def test_zero_turns_is_recorded_as_zero_model_calls(self):
        h = Host(self)
        h.usage("fx", "2026-12-04T09-00", "review", 1.5, turns=0)
        p = self.suspect(h)
        self.assertIn("zero model calls", p.stdout)
        self.assertTrue(self.marker(h).exists())

    def test_a_run_with_a_cost_and_turns_is_not_suspect_and_clears_an_older_marker(self):
        h = Host(self)
        self.marker(h).write_text(json.dumps({"run_id": "old"}))
        h.usage("fx", "2026-12-04T09-00", "review", 3.2, turns=9)
        p = self.suspect(h)
        self.assertEqual(p.stdout.strip(), "")
        self.assertFalse(self.marker(h).exists())

    def test_a_run_that_started_the_model_and_left_no_usage_file_is_recorded(self):
        h = Host(self)
        h.commands_only("fx", "2026-12-04T09-00", "review")
        p = self.suspect(h)
        self.assertIn("no usage record", p.stdout)
        self.assertTrue(self.marker(h).exists())

    def test_a_cost_the_record_does_not_state_is_suspect(self):
        h = Host(self)
        h.usage("fx", "2026-12-04T09-00", "review", None)
        p = self.suspect(h)
        self.assertIn("no cost figure", p.stdout)

    def test_a_run_that_never_reached_the_model_leaves_no_marker(self):
        # No transcript and no usage file: the model was never started, which is
        # a refusal before the model and not a silent run.
        h = Host(self)
        h.state("fx")
        p = self.suspect(h)
        self.assertEqual(p.returncode, 0)
        self.assertFalse(self.marker(h).exists())


class FixtureShape(unittest.TestCase):
    def test_the_fixture_record_has_the_keys_transcript_py_writes(self):
        tmp = Path(tempfile.mkdtemp(prefix="cost-shape-"))
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        ev = {"type": "result", "subtype": "success", "is_error": False, "num_turns": 12,
              "duration_ms": 1, "total_cost_usd": 4.5, "result": "x",
              "usage": {"input_tokens": 1}, "modelUsage": {"opus": {"inputTokens": 1, "costUSD": 4.5}}}
        p = subprocess.run([sys.executable, "-B", str(TRANSCRIPT), str(tmp / "r.log"), str(tmp / "r.commands")],
                           input=json.dumps(ev) + "\n", capture_output=True, text=True)
        self.assertEqual(p.returncode, 0, p.stderr)
        real = json.loads((tmp / "r.usage.json").read_text())
        mine = usage_record(4.5)
        self.assertEqual(set(real), set(mine))
        self.assertEqual(set(real["totals"]), set(mine["totals"]))


if __name__ == "__main__":
    ran = unittest.main(exit=False, verbosity=1).result
    # A suite that selected nothing is not a pass.
    if ran.testsRun < 59:
        sys.exit(f"only {ran.testsRun} cases ran; the file defines more")
    sys.exit(0 if ran.wasSuccessful() else 1)
