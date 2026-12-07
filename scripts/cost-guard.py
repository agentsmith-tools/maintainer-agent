#!/usr/bin/env python3
"""Cap what a run may spend, and what every profile on this machine may spend in a day and a month.

    cost-guard.py check   PROFILE TASK        --state-dir DIR --now EPOCH [KEY=VALUE ...]
    cost-guard.py doctor  PROFILE --backend B --state-dir DIR --now EPOCH [KEY=VALUE ...]
    cost-guard.py suspect PROFILE TASK RUN_ID --state-dir DIR --now EPOCH

`check` runs before every model task (lib/run.sh and the Rust run). It sums
`cost_usd_estimate` over the `*.usage.json` records that scripts/transcript.py writes
beside each run log, for every profile of the tree this file sits in, and prints
`key=value` lines: the verdict, the per-run cap to hand the backend, the two sums and
whether an alert is due. Exit 0 means go, 3 means a limit is reached (a `budget`
failure), 2 means the guard could not decide and the run must not start.

`doctor` prints `level<TAB>message<TAB>fix` lines for maintainer-doctor: which limit keys
are missing and what to set them to, runs whose spend is unknown, suspect runs, and
how the backend bills.

`suspect` judges one finished run and records it when it ran no model call or cost
nothing.

Every number this reads arrives as KEY=VALUE from the caller, which got it from
profile.env and lib/defaults.env. This file holds no default: a missing or malformed
value is a refusal, because a guard that guesses a limit guards nothing.

What the sums mean:

- A run belongs to the time in its stamp, `<YYYY-MM-DDTHH-MM>-<task>`, which is the local
  time it started. The trailing 24 hours are the records stamped later than now minus
  24 hours. The month is the local calendar month of `--now`. A record dated in the
  future counts: a wrong clock must not hide spend.
- `cost_usd_estimate` is Claude Code's estimate from a price table bundled with the CLI.
  It is not an invoice.
- A run that started the model (it has a `.commands` file) and left no usage record has an
  unknown cost. It is reported, never added as zero. A run younger than COST_SETTLE_HOURS
  may still be writing its record and is not reported.
"""
from __future__ import annotations

import json
import math
import os
import re
import shutil
import subprocess
import sys
import time
from decimal import ROUND_CEILING, ROUND_HALF_UP, Decimal
from pathlib import Path

sys.dont_write_bytecode = True

DAY_SECONDS = 86400
EXIT_STOP = 3
EXIT_REFUSED = 2
EXIT_USAGE = 64

# What a profile must say. No default exists for any of them.
POLICY_KEYS = ("COST_DAY_MAX_USD", "COST_MONTH_MAX_USD", "COST_RUN_MAX_USD")
# What lib/defaults.env says, handed over by the caller.
TUNABLE_KEYS = ("COST_RUN_FLOOR_USD", "COST_RUN_MIN_RUNS", "COST_RUN_P95_FACTOR",
                "COST_HISTORY_DAYS", "COST_SUGGEST_FACTOR", "COST_ALERT_PERCENT",
                "COST_SETTLE_HOURS")

STEM = re.compile(r"^(\d{4}-\d{2}-\d{2}T\d{2}-\d{2})-(.+)$")
NUMBER = re.compile(r"^[0-9]+(\.[0-9]+)?$")
INTEGER = re.compile(r"^[0-9]+$")
SAFE_WORD = re.compile(r"^[A-Za-z0-9_.-]{1,40}$")

SUBSCRIPTION_METHODS = ("claude.ai", "oauth_token")
PER_USE_METHODS = ("api_key", "api_key_helper", "third_party")


class Refuse(Exception):
    """The guard cannot decide. The run must not start on this answer."""


# ----------------------------------------------------------------------------- numbers

def percentile(values, q):
    """The q-th quantile (0 to 1) by linear interpolation between ranks.

    This is numpy's default method and the one the issue's own figures use: the 26 review
    costs of 2026-11-06 to 2026-12-04 give 11.89 here and 13.55 by nearest rank.
    """
    ordered = sorted(float(v) for v in values)
    if not ordered:
        raise Refuse("a percentile of no values")
    k = (len(ordered) - 1) * q
    lo, hi = math.floor(k), math.ceil(k)
    return ordered[lo] + (ordered[hi] - ordered[lo]) * (k - lo)


def run_cap(costs, floor, ceiling, min_runs, factor):
    """The per-run cap for one task and the basis it came from.

    `costs` are what the task's runs cost in the history window. A run that cost nothing
    never reached the model, so it says nothing about what the task costs and is not one of
    the runs. With fewer than `min_runs` runs the ceiling is the cap. Otherwise the cap is
    `factor` times the 95th percentile, held between the floor and the ceiling.
    """
    floor, ceiling = float(floor), float(ceiling)
    if ceiling < floor:
        raise Refuse(f"COST_RUN_MAX_USD ({ceiling:g}) is below COST_RUN_FLOOR_USD ({floor:g})")
    paid = [float(c) for c in costs if c > 0]
    if len(paid) < int(min_runs):
        return ceiling, ("ceiling", len(paid))
    cap = float(factor) * percentile(paid, 0.95)
    return max(floor, min(ceiling, cap)), ("history", len(paid))


def money(x, places="0.01", rounding=ROUND_HALF_UP):
    return Decimal(x).quantize(Decimal(places), rounding=rounding)


def money_up(x):
    """Round up to the cent, so a cap is never below what it was computed to be."""
    return money(Decimal(f"{float(x):.9f}"), rounding=ROUND_CEILING)


def to_cost(value, where="a usage record"):
    """A cost from a usage record: None when it states none (absent or null), a refusal when it
    states something that is no usable amount (a string, a boolean, NaN, infinity, a negative)."""
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise Refuse(f"{where}: cost_usd_estimate is not a finite number; remove the record or repair it")
    if value < 0:
        raise Refuse(f"{where}: a usage record states a negative cost")
    return Decimal(str(value))


# ----------------------------------------------------------------------------- config

class Config:
    """The policy keys and tunables, parsed and checked, or a refusal that names the key."""

    def __init__(self, pairs, require_policy=True):
        self.raw = pairs
        self.missing_policy = []
        self.bad_policy = {}
        self.day_max = self.month_max = self.run_max = None
        for key in POLICY_KEYS:
            text = pairs.get(key, "")
            if text == "":
                self.missing_policy.append(key)
                continue
            if not NUMBER.match(text) or Decimal(text) <= 0:
                self.bad_policy[key] = text
                continue
            setattr(self, {"COST_DAY_MAX_USD": "day_max", "COST_MONTH_MAX_USD": "month_max",
                           "COST_RUN_MAX_USD": "run_max"}[key], Decimal(text))
        if require_policy:
            if self.missing_policy:
                key = self.missing_policy[0]
                raise Refuse(f"{key} is not set in profile.env, and no default stands in for it; "
                             f"maintainer-doctor prints a value to start from")
            if self.bad_policy:
                key, text = next(iter(self.bad_policy.items()))
                raise Refuse(f"{key} is '{text}', which is not a positive number of US dollars")
        self.floor = self._number("COST_RUN_FLOOR_USD", positive=True)
        self.min_runs = int(self._whole("COST_RUN_MIN_RUNS", minimum=1))
        self.p95_factor = self._number("COST_RUN_P95_FACTOR", positive=True)
        self.history_days = int(self._whole("COST_HISTORY_DAYS", minimum=1))
        self.suggest_factor = self._number("COST_SUGGEST_FACTOR", positive=True)
        self.alert_percent = int(self._whole("COST_ALERT_PERCENT", minimum=1, maximum=99))
        self.settle_seconds = int(self._number("COST_SETTLE_HOURS", positive=False) * 3600)

    def _text(self, key):
        text = self.raw.get(key, "")
        if text == "":
            raise Refuse(f"{key} is not set; lib/defaults.env gives it a value, so the profile "
                         f"loader did not run")
        return text

    def _number(self, key, positive):
        text = self._text(key)
        if not NUMBER.match(text) or (positive and Decimal(text) <= 0):
            raise Refuse(f"{key} is '{text}', which is not a number")
        return Decimal(text)

    def _whole(self, key, minimum, maximum=None):
        text = self._text(key)
        if not INTEGER.match(text) or int(text) < minimum or (maximum and int(text) > maximum):
            raise Refuse(f"{key} is '{text}', which is not a whole number in range")
        return Decimal(text)


# ----------------------------------------------------------------------------- records

class Rec:
    """One run: its stamp, its task, what it cost (None when unknown) and where it lives."""

    def __init__(self, state, stem, stamp, task, cost, turns, kind):
        self.state, self.stem, self.stamp, self.task = state, stem, stamp, task
        self.cost, self.turns, self.kind = cost, turns, kind
        self.epoch = int(time.mktime(time.strptime(stamp, "%Y-%m-%dT%H-%M")))


def split_stem(stem, where):
    m = STEM.match(stem)
    if not m:
        raise Refuse(f"{where}: the name carries no run stamp (YYYY-MM-DDTHH-MM-<task>), so its "
                     f"time is unknown; move it out of logs/")
    try:
        time.strptime(m.group(1), "%Y-%m-%dT%H-%M")
    except ValueError:
        raise Refuse(f"{where}: '{m.group(1)}' is not a date") from None
    return m.group(1), m.group(2)


def gather(state_dirs):
    """Every usage record and every started-without-a-record run under the state directories."""
    records = []
    for state in state_dirs:
        logs = state / "logs"
        if not logs.is_dir():
            continue
        seen = set()
        for path in sorted(logs.glob("*.usage.json")):
            stem = path.name[:-len(".usage.json")]
            stamp, task = split_stem(stem, path)
            try:
                data = json.loads(path.read_text())
            except (OSError, ValueError) as exc:
                raise Refuse(f"{path}: cannot read the usage record ({exc.__class__.__name__}); "
                             f"remove it or repair it") from None
            if not isinstance(data, dict):
                raise Refuse(f"{path}: the usage record is not a JSON object")
            turns = data.get("num_turns")
            turns = turns if isinstance(turns, int) and not isinstance(turns, bool) else None
            records.append(Rec(state, stem, stamp, task, to_cost(data.get("cost_usd_estimate"), path),
                               turns, "usage"))
            seen.add(stem)
        for path in sorted(logs.glob("*.commands")):
            stem = path.name[:-len(".commands")]
            if stem in seen or not STEM.match(stem):
                continue
            stamp, task = split_stem(stem, path)
            records.append(Rec(state, stem, stamp, task, None, None, "started"))
    return records


def profile_state_dir(profile_env):
    """STATE_DIR as the profile evaluates it, read the way run.sh reads it: by sourcing."""
    bash = shutil.which("bash") or "/bin/bash"
    env = {k: v for k, v in os.environ.items() if k not in ("BASH_ENV", "ENV")}
    try:
        p = subprocess.run([bash, "-c", '. "$1" >/dev/null 2>&1; printf %s "${STATE_DIR:-}"',
                            "_", str(profile_env)], capture_output=True, text=True, env=env,
                           timeout=30)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise Refuse(f"{profile_env}: cannot be evaluated ({exc.__class__.__name__})") from None
    if p.returncode != 0 or not p.stdout.strip():
        raise Refuse(f"{profile_env}: no STATE_DIR comes out of it, so this profile's spend cannot "
                     f"be counted")
    return Path(p.stdout.strip())


def state_dirs(tree, current_profile, current_state):
    """The state directory of every profile in the tree, once each.

    The caller's own directory is the one it names. The others are read from their
    profile.env under this process's environment, so MAINTAINER_STATE_DIR, which the test
    suites set to keep every case away from the real state, moves them all to one directory.
    Directories are compared by their real path, so one directory is never counted twice.
    """
    found = {os.path.realpath(current_state): Path(current_state)}
    for env in sorted((tree / "profiles").glob("*/profile.env")):
        name = env.parent.name
        if name.startswith("_") or name == current_profile:
            continue
        path = profile_state_dir(env)
        found.setdefault(os.path.realpath(path), path)
    return list(found.values())


# ----------------------------------------------------------------------------- windows

def local_month(now):
    return time.strftime("%Y-%m", time.localtime(now))


def local_day(now):
    return time.strftime("%Y-%m-%d", time.localtime(now))


def day_window(records, now):
    return [r for r in records if r.epoch > now - DAY_SECONDS]


def month_window(records, now):
    month = local_month(now)
    return [r for r in records if r.stamp[:7] == month]


def spend(records):
    return sum((r.cost for r in records if r.cost is not None), Decimal(0))


def unknown(records, now, settle_seconds):
    """Runs in the windows whose cost is not known: no cost figure, or no record at all."""
    out = []
    for r in records:
        if r.kind == "usage" and r.cost is not None:
            continue
        if r.kind == "started" and now - r.epoch < settle_seconds:
            continue
        out.append(r)
    return out


def largest_day(records):
    """The most spent inside any 24 hours, which is what the day limit is compared with."""
    stamps = sorted((r.epoch, r.cost) for r in records if r.cost is not None)
    best = Decimal(0)
    for i, (start, _) in enumerate(stamps):
        window = sum((c for t, c in stamps[i:] if t < start + DAY_SECONDS), Decimal(0))
        best = max(best, window)
    return best


# ----------------------------------------------------------------------------- check

def marker_path(state, scope, level):
    return state / "state" / f"cost-alert-{scope}-{level}"


def due_alert(anchor, now, cfg, day, month):
    """The alert to raise now, at most one, recorded so it is raised once per period."""
    period = {"day": local_day(now), "month": local_month(now)}
    best = None
    for scope, used, limit in (("day", day, cfg.day_max), ("month", month, cfg.month_max)):
        if used >= limit:
            level = 100
        elif used * 100 >= limit * cfg.alert_percent:
            level = cfg.alert_percent
        else:
            continue
        try:
            said = marker_path(anchor, scope, level).read_text().strip()
        except OSError:
            said = ""
        if said == period[scope]:
            continue
        if best is None or level > best[1]:
            best = (scope, level, used, limit)
    if best is None:
        return None
    scope, level, used, limit = best
    levels = {level} | ({cfg.alert_percent} if level == 100 else set())
    for lv in levels:
        path = marker_path(anchor, scope, lv)
        tmp = path.with_name(path.name + f".{os.getpid()}.tmp")
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            tmp.write_text(period[scope] + "\n")
            os.replace(tmp, path)
        except OSError:
            tmp.unlink(missing_ok=True)
    return best


def check(profile, task, state, now, cfg, tree):
    dirs = state_dirs(tree, profile, state)
    records = gather(dirs)
    today, this_month = day_window(records, now), month_window(records, now)
    day, month = spend(today), spend(this_month)
    window = now - cfg.history_days * DAY_SECONDS
    mine = os.path.realpath(state)
    history = [r.cost for r in records
               if r.kind == "usage" and r.cost is not None and r.task == task
               and os.path.realpath(r.state) == mine and r.epoch > window]
    cap, basis = run_cap(history, cfg.floor, cfg.run_max, cfg.min_runs, cfg.p95_factor)
    pending = {id(r): r for r in today + this_month}
    n_unknown = len(unknown(list(pending.values()), now, cfg.settle_seconds))

    stops = []
    if day >= cfg.day_max:
        stops.append(f"the last 24 hours cost {money(day)} USD across all profiles, at or over "
                     f"COST_DAY_MAX_USD {money(cfg.day_max)}")
    if month >= cfg.month_max:
        stops.append(f"{local_month(now)} cost {money(month)} USD across all profiles, at or over "
                     f"COST_MONTH_MAX_USD {money(cfg.month_max)}")
    # The sums are machine-wide, so the alert markers are too: one directory, the same for every
    # profile that asks, the first state directory by real path.
    anchor = min(dirs, key=lambda d: os.path.realpath(d))
    alert = due_alert(anchor, now, cfg, day, month)

    lines = [
        f"verdict={'stop' if stops else 'ok'}",
        f"cap_usd={money_up(cap)}",
        f"cap_basis={basis[0]}:{basis[1]}",
        f"day_usd={money(day, '0.000001')}",
        f"day_max_usd={money(cfg.day_max)}",
        f"month_usd={money(month, '0.000001')}",
        f"month_max_usd={money(cfg.month_max)}",
        f"unknown_runs={n_unknown}",
    ]
    if stops:
        lines.append("message=spend limit reached: " + "; ".join(stops))
    if alert:
        scope, level, used, limit = alert
        label = "the last 24 hours" if scope == "day" else local_month(now)
        key = "COST_DAY_MAX_USD" if scope == "day" else "COST_MONTH_MAX_USD"
        lines += [f"alert={level}", f"alert_scope={scope}",
                  f"alert_text={label} cost {money(used)} USD across all profiles, "
                  f"{int(used * 100 / limit)} percent of {key} ({money(limit)})"]
    else:
        lines += ["alert=none", "alert_scope=", "alert_text="]
    print("\n".join(lines))
    return EXIT_STOP if stops else 0


# ----------------------------------------------------------------------------- doctor

UNKNOWN_LOGIN = "billing: cannot tell, the login method is not one this tool knows"


def cost_basis(env_path):
    """How the backend bills, read from `claude auth status`, or an honest "cannot tell"."""
    fix = "run `claude auth status` and read authMethod"
    claude = shutil.which("claude", path=env_path)
    if not claude:
        return ("warn", "billing: cannot tell, claude is not on the search path", fix)
    try:
        p = subprocess.run([claude, "auth", "status", "--json"], capture_output=True, text=True,
                           timeout=30, stdin=subprocess.DEVNULL)
        status = json.loads(p.stdout)
    except (OSError, ValueError, subprocess.TimeoutExpired):
        return ("warn", "billing: cannot tell, `claude auth status --json` gave no readable answer", fix)
    if not isinstance(status, dict):
        return ("warn", "billing: cannot tell, `claude auth status --json` gave no readable answer", fix)
    method = status.get("authMethod")
    if status.get("loggedIn") is not True or method in (None, "none"):
        return ("warn", "billing: cannot tell, claude is not logged in", "claude auth login")
    if not isinstance(method, str) or not SAFE_WORD.match(method):
        return ("warn", UNKNOWN_LOGIN, fix)
    # Each row is a fixed text chosen by which known set matched. Nothing read from the answer
    # is printed, so no field of it can reach the output.
    if method in SUBSCRIPTION_METHODS:
        return ("ok", "billing: subscription window. cost_usd_estimate is "
                      "Claude Code's own estimate at list prices and no invoice follows it, so the "
                      "binding limit is the usage window and a stop on it classifies as transient", "")
    if method in PER_USE_METHODS:
        return ("ok", "billing: per token. cost_usd_estimate approximates the "
                      "invoice, so the day and month limits are the binding ones", "")
    return ("warn", UNKNOWN_LOGIN, fix)


def suggestions(records, profile_state, now, cfg):
    """(day, month, ceiling, runs) in the history window, or None for the figures it cannot give."""
    window = [r for r in records if r.kind == "usage" and r.cost is not None
              and r.epoch > now - cfg.history_days * DAY_SECONDS]
    mine = os.path.realpath(profile_state)
    own = [r for r in window if os.path.realpath(r.state) == mine and r.cost > 0]
    if not window:
        return None, 0
    if len(own) < cfg.min_runs:
        return None, len(own)
    factor = cfg.suggest_factor
    return {
        "COST_DAY_MAX_USD": (money_up(factor * largest_day(window)), factor, largest_day(window),
                             "the largest 24-hour spend across all profiles"),
        "COST_MONTH_MAX_USD": (money_up(factor * spend(window)), factor, spend(window),
                               "the spend across all profiles"),
        "COST_RUN_MAX_USD": (money_up(cfg.p95_factor * max(r.cost for r in own)), cfg.p95_factor,
                             max(r.cost for r in own), "the dearest single run of this profile"),
    }, len(own)


def doctor(profile, backend, state, now, cfg, tree, env_path):
    dirs = state_dirs(tree, profile, state)
    records = gather(dirs)
    rows = []
    if backend == "claude":
        rows.append(cost_basis(env_path))
    else:
        rows.append(("warn", f"backend {backend} writes no usage record, so the day and month sums "
                             f"never see its runs and no per-run cap is passed to it",
                     "run model tasks on the claude backend, or accept that spend is unmeasured"))
    suggested, n_runs = suggestions(records, state, now, cfg)
    setting = {"COST_DAY_MAX_USD": cfg.day_max, "COST_MONTH_MAX_USD": cfg.month_max,
               "COST_RUN_MAX_USD": cfg.run_max}
    for key in ("COST_RUN_MAX_USD", "COST_DAY_MAX_USD", "COST_MONTH_MAX_USD"):
        if suggested:
            value, factor, base, what = suggested[key]
            hint = (f"suggested {value} = {factor} x {money(base)}, {what} in the last "
                    f"{cfg.history_days} days")
        elif n_runs == 0 and not any(r.kind == "usage" for r in records):
            hint = "no usage record exists under any profile's state directory, so nothing suggests a figure"
        else:
            hint = (f"{n_runs} run(s) with a cost in the last {cfg.history_days} days is fewer than "
                    f"the {cfg.min_runs} a suggestion needs")
        if key in cfg.bad_policy:
            rows.append(("fail", f"{key} is '{cfg.bad_policy[key]}', which is not a positive number of "
                                 f"US dollars; {hint}", f"set {key} in profiles/{profile}/profile.env"))
        elif key in cfg.missing_policy:
            rows.append(("fail", f"{key} is not set, and no default stands in for it; {hint}",
                         f"set {key} in profiles/{profile}/profile.env with a `# reason:` comment"))
        else:
            rows.append(("ok", f"{key}={money(setting[key])} ({hint})", ""))
    window = [r for r in records if r.epoch > now - cfg.history_days * DAY_SECONDS]
    lost = unknown(window, now, cfg.settle_seconds)
    if lost:
        names = ", ".join(f"{r.state.name}/{r.stem}" for r in lost[:5]) + (", ..." if len(lost) > 5 else "")
        rows.append(("warn", f"{len(lost)} run(s) in the last {cfg.history_days} days started the model "
                             f"and left no cost figure, so their spend is unknown and the sums miss it: "
                             f"{names}", "read their logs; scripts/transcript.py writes the record"))
    elif window:
        rows.append(("ok", f"every run in the last {cfg.history_days} days that started the model has "
                           f"a usage record", ""))
    for marker in sorted((state / "state").glob("suspect-*.json")):
        try:
            rec = json.loads(marker.read_text())
            what = f"{rec.get('run_id', '?')}: {rec.get('reason', '?')}"
        except (OSError, ValueError):
            what = f"{marker.name} is unreadable"
        rows.append(("warn", f"suspect run, {what}", f"read the log, then remove {marker.name}"))
    for level, message, fix in rows:
        print(f"{level}\t{message}\t{fix}")
    return 0


# ----------------------------------------------------------------------------- suspect

def suspect(profile, task, run_id, state, now):
    """Record a finished run that ran no model call or cost nothing; clear the mark otherwise."""
    marker = state / "state" / f"suspect-{task}.json"
    stem = run_id.rsplit(".", 1)[0] if re.search(r"\.[0-9]+$", run_id) else run_id
    split_stem(stem, run_id)
    usage = state / "logs" / f"{stem}.usage.json"
    reasons = []
    if not usage.is_file():
        if (state / "logs" / f"{stem}.commands").is_file():
            reasons.append("no usage record")
    else:
        try:
            data = json.loads(usage.read_text())
            if not isinstance(data, dict):
                raise ValueError("not an object")
        except (OSError, ValueError):
            data = None
            reasons.append("the usage record is unreadable")
        if data is not None:
            try:
                cost = to_cost(data.get("cost_usd_estimate"), usage)
            except Refuse:
                cost = False
                reasons.append("the cost figure is not a usable number")
            if cost is None:
                reasons.append("no cost figure")
            elif cost is not False and cost == 0:
                reasons.append("zero cost")
            if data.get("num_turns") == 0:
                reasons.insert(0, "zero model calls")
    if not reasons:
        marker.unlink(missing_ok=True)
        return 0
    reason = "; ".join(reasons)
    tmp = marker.with_name(marker.name + f".{os.getpid()}.tmp")
    try:
        marker.parent.mkdir(parents=True, exist_ok=True)
        tmp.write_text(json.dumps({"task": task, "run_id": run_id, "reason": reason, "at": now}) + "\n")
        os.replace(tmp, marker)
    except OSError:
        tmp.unlink(missing_ok=True)
        print(f"cost-guard: could not write {marker}", file=sys.stderr)
    print(f"suspect: {run_id}: {reason}")
    return 0


# ----------------------------------------------------------------------------- main

def parse_args(argv):
    opts, pairs, words = {}, {}, []
    it = iter(argv)
    for arg in it:
        if arg in ("--state-dir", "--now", "--backend"):
            try:
                opts[arg[2:]] = next(it)
            except StopIteration:
                raise SystemExit(f"cost-guard: {arg} needs a value") from None
        elif re.match(r"^[A-Z][A-Z0-9_]*=", arg):
            key, _, value = arg.partition("=")
            pairs[key] = value
        else:
            words.append(arg)
    return words, opts, pairs


def main(argv):
    if len(argv) < 2 or argv[0] not in ("check", "doctor", "suspect"):
        sys.stderr.write(__doc__ or "")
        return EXIT_USAGE
    mode = argv[0]
    words, opts, pairs = parse_args(argv[1:])
    need = {"check": 2, "doctor": 1, "suspect": 3}[mode]
    if len(words) != need or "state-dir" not in opts or "now" not in opts \
            or (mode == "doctor" and "backend" not in opts):
        sys.stderr.write(__doc__ or "")
        return EXIT_USAGE
    try:
        if not INTEGER.match(opts["now"]):
            raise Refuse(f"--now '{opts['now']}' is not a whole number of seconds")
        now, state = int(opts["now"]), Path(opts["state-dir"])
        tree = Path(__file__).resolve().parent.parent
        profile = words[0]
        if mode == "suspect":
            return suspect(profile, words[1], words[2], state, now)
        cfg = Config(pairs, require_policy=(mode == "check"))
        if mode == "check":
            return check(profile, words[1], state, now, cfg, tree)
        return doctor(profile, opts["backend"], state, now, cfg, tree, os.environ.get("PATH", ""))
    except Refuse as exc:
        print(f"cost-guard: {exc}", file=sys.stderr)
        return EXIT_REFUSED


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
