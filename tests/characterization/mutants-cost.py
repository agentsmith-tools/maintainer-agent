#!/usr/bin/env python3
"""Replay the mutation proof for the spend guard (magent#358).

  python3 tests/characterization/mutants-cost.py                 # every mutant
  python3 tests/characterization/mutants-cost.py G-one-profile   # only these

Each mutant is applied to a fresh, touched COPY of bin/, lib/, scripts/, tests/ and profiles/ (the
checkout is never edited): the old text must occur exactly once, the edit is read back and the file's
hash must differ from the pristine one, and the mutated file must still parse. Then the unit cases
(tests/test_cost_guard.py) and the characterization case files named for the mutant run against the
copy. A mutant is CAUGHT when a case fails by assertion AND the case it names is among the failures.
A mutant that fails only other cases reads NAMED-MISSING and counts as a defect of this table: the
case the table points at does not guard that line.

The control runs first and last on the pristine copy. Each file must report the same number of
cases, all passing, both times: a control that ran fewer cases than it should reads as green.
Every run is capped at CAP_SECONDS and CAP_BYTES of address space. A run that hits either cap
prints CAP, which is neither CAUGHT nor SURVIVED, and the exit status says so.

Exit 0 when both controls pass, every mutant is CAUGHT with its named case, and the checkout's
mutated files hash the same before and after.
"""
import ast
import hashlib
import os
import re
import resource
import shutil
import subprocess
import sys
import tempfile

CAP_SECONDS = 1200
CAP_BYTES = 8 << 30

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
G = "scripts/cost-guard.py"
RUN = "lib/run.sh"
CLAUDE = "lib/backends/claude.sh"
MAINT = "bin/maintainer"
DOCTOR = "bin/maintainer-doctor"

PY = "py"          # tests/test_cost_guard.py
RC = "run-cost.sh"
RB = "run-backends.sh"
RL = "run-lifecycle.sh"
RCL = "run-classify.sh"
DC = "doctor-cost.sh"

# id, file, old (exactly once), new, what runs, the case that must be red (a regular expression)
MUTANTS = [
    # The five mutants the issue names.
    ("G-one-profile", G, 'if name.startswith("_") or name == current_profile:', "if True:",
     [PY, RC, DC], r"every profile|both profiles|across profiles|other profile"),
    ("G-month-30-days", G, "    return [r for r in records if r.stamp[:7] == month]",
     "    return [r for r in records if r.epoch > now - 30 * DAY_SECONDS]",
     [PY, RC], r"calendar month|month"),
    ("C-no-run-cap", CLAUDE, '            --add-dir "$extra_dir" \\\n            --max-budget-usd "$cap" \\\n            --output-format',
     '            --add-dir "$extra_dir" \\\n            --output-format', [RB, RL], r"cap|budget"),
    ("C-no-run-cap-text", CLAUDE, '            --max-budget-usd "$cap" \\\n            < "$prompt_file" >>"$log" 2>&1',
     '            < "$prompt_file" >>"$log" 2>&1', [RB, RL], r"cap|budget"),
    ("V-verbs-stopped", MAINT, "    try:\n        spec.run(args)\n",
     "    _g = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'scripts', 'cost-guard.py')\n"
     "    _k = ['COST_RUN_MAX_USD=25', 'COST_DAY_MAX_USD=100', 'COST_MONTH_MAX_USD=100', 'COST_RUN_FLOOR_USD=3',\n"
     "          'COST_RUN_MIN_RUNS=5', 'COST_RUN_P95_FACTOR=2', 'COST_HISTORY_DAYS=30', 'COST_SUGGEST_FACTOR=1.5',\n"
     "          'COST_ALERT_PERCENT=80', 'COST_SETTLE_HOURS=4']\n"
     "    if os.path.exists(_g) and subprocess.run([sys.executable, _g, 'check', os.environ.get('MAINTAINER_PROFILE', 'x'), 't',\n"
     "            '--state-dir', os.environ.get('MAINTAINER_STATE', ''), '--now', str(int(time.time()))] + _k,\n"
     "            capture_output=True).returncode == 3:\n"
     "        raise SystemExit(75)\n"
     "    try:\n        spec.run(args)\n",
     [RC], r"merge window and status still work"),
    ("G-unknown-as-zero", G, 'records.append(Rec(state, stem, stamp, task, None, None, "started"))',
     'records.append(Rec(state, stem, stamp, task, Decimal(0), None, "usage"))', [PY, DC], r"unknown|no usage"),
    ("G-no-cost-as-zero", G, 'records.append(Rec(state, stem, stamp, task, to_cost(data.get("cost_usd_estimate"), path),',
     'records.append(Rec(state, stem, stamp, task, to_cost(data.get("cost_usd_estimate"), path) or Decimal(0),',
     [PY, DC], r"unknown|no cost|without a cost|no usage"),
    # The stop itself, on each limit and each edge.
    ("G-day-stop-removed", G, "    if day >= cfg.day_max:", "    if False:", [PY, RC], r"day|24 hours"),
    ("G-month-stop-removed", G, "    if month >= cfg.month_max:", "    if False:", [PY, RC], r"month"),
    ("G-day-at-limit", G, "    if day >= cfg.day_max:", "    if day > cfg.day_max:", [PY, RC], r"at the limit|at limit|exactly"),
    ("G-day-window-edge", G, "    return [r for r in records if r.epoch > now - DAY_SECONDS]",
     "    return [r for r in records if r.epoch >= now - DAY_SECONDS]", [PY], r"exactly a day|one minute younger|24|edge|boundary|trailing"),
    ("G-verdict-ok-always", G, "    return EXIT_STOP if stops else 0", "    return 0", [PY, RC], r"stop|over"),
    # The cap.
    ("G-floor-dropped", G, "    return max(floor, min(ceiling, cap)), (\"history\", len(paid))",
     "    return min(ceiling, cap), (\"history\", len(paid))", [PY, RB], r"floor"),
    ("G-ceiling-dropped", G, "    return max(floor, min(ceiling, cap)), (\"history\", len(paid))",
     "    return max(floor, cap), (\"history\", len(paid))", [PY, RB], r"ceiling"),
    ("G-min-runs-edge", G, "    if len(paid) < int(min_runs):", "    if len(paid) <= int(min_runs):", [PY, RB], r"fewer|five|min|ceiling"),
    ("G-free-runs-count", G, "    paid = [float(c) for c in costs if c > 0]", "    paid = [float(c) for c in costs]", [PY, RB], r"free|nothing|zero"),
    ("G-p95-nearest-rank", G, "    k = (len(ordered) - 1) * q", "    k = round((len(ordered) - 1) * q)", [PY], r"percentile|interpolat"),
    # The alerts.
    ("G-alert-every-run", G, "        if said == period[scope]:\n            continue\n", "", [PY, RC], r"once|twice|again"),
    ("G-alert-80-edge", G, "        elif used * 100 >= limit * cfg.alert_percent:", "        elif used * 100 > limit * cfg.alert_percent:", [PY], r"exactly at the threshold"),
    # The fix round: guards the first review found without a test.
    ("G-negative-none", G, '        raise Refuse(f"{where}: a usage record states a negative cost")', "        return None",
     [PY], r"negative cost"),
    ("G-future-day", G, "    return [r for r in records if r.epoch > now - DAY_SECONDS]",
     "    return [r for r in records if r.epoch > now - DAY_SECONDS and r.epoch <= now]", [PY], r"dated in the future"),
    ("G-future-month", G, "    return [r for r in records if r.stamp[:7] == month]",
     "    return [r for r in records if r.stamp[:7] == month and r.epoch <= now]", [PY], r"dated in the future"),
    ("G-month-over-only", G, "    if month >= cfg.month_max:", "    if month > cfg.month_max:", [PY], r"exactly the limit"),
    ("G-nonfinite-unknown", G, '        raise Refuse(f"{where}: cost_usd_estimate is not a finite number; remove the record or repair it")',
     "        return None", [PY], r"not a finite number"),
    ("G-nan-passes", G, " or not math.isfinite(value):", ":", [PY], r"not a finite number"),
    ("G-alert-per-profile", G, "    anchor = min(dirs, key=lambda d: os.path.realpath(d))", "    anchor = state",
     [PY], r"once for the machine"),
    ("G-billing-echoes", G, '"billing: per token. cost_usd_estimate approximates the "',
     'f"billing: per token {method}. cost_usd_estimate approximates the "', [PY], r"repeats a value"),
    # run.sh: what it does with the answer.
    ("R-answer-unchecked", RUN, "    0:ok|3:stop) ;;\n    *) cost_refuse \"its answer holds no verdict\" ;;",
     "    *) ;;", [RC], r"guard that exits 0 and says nothing|verdict"),
    ("R-stop-exit-1", RUN, "    exit 75\nfi\ncost_cap=", "    exit 1\nfi\ncost_cap=", [RC], r"stop|75|over"),
    ("R-stop-unrecorded", RUN, '    record_budget_stop "$cost_msg"\n', "", [RC], r"recorded|marker|failure|stops"),
    ("R-cap-not-exported", RUN, '\nexport MAINTAINER_RUN_BUDGET_USD="$cost_cap"\n', "\n", [RC, RB, RL], r"cap|budget|refuses"),
    ("R-guard-skipped", RUN, '[ -f "$cost_guard" ] || cost_refuse "$cost_guard is missing"\n', "", [RC], r"no cost-guard|without the script|missing"),
    ("R-suspect-removed", RUN, 'if suspect_out="$(python3 "$cost_guard" suspect', 'if false && suspect_out="$(python3 "$cost_guard" suspect', [RC, RL], r"suspect|no usage record"),
    ("R-no-cap-accepted", RUN, '[[ "$cost_cap" =~ ^[0-9]+(\\.[0-9]+)?$ ]] || cost_refuse "its answer holds no cap"\n', "", [RC], r"no cap"),
    # The backend and the doctor.
    ("C-cap-zero-ok", CLAUDE, '[[ "$cap" =~ [1-9] ]]', "true", [RB], r"zero|cap"),
    ("C-no-cap-runs", CLAUDE, 'if ! [[ "$cap" =~ ^[0-9]+(\\.[0-9]+)?$ ]] || ! [[ "$cap" =~ [1-9] ]]; then', "if false; then",
     [RB], r"missing|refus|cap"),
    ("C-zero-cap-runs", CLAUDE, ' || ! [[ "$cap" =~ [1-9] ]]; then', "; then", [RB], r"zero|positive|cap"),
    ("D-spend-unchecked", DOCTOR, 'if [ "$_cg_rc" -ne 0 ]; then', 'if false; then', [DC], r"exits non.zero"),
    ("D-spend-fail-as-warn", DOCTOR, "                fail) red \"$_cg_msg\" \"$_cg_fix\" ;;", "                fail) yellow \"$_cg_msg\" \"$_cg_fix\" ;;", [DC], r"missing|key|fail"),
]


def sha(path):
    with open(path, "rb") as handle:
        return hashlib.sha256(handle.read()).hexdigest()


def fresh(work):
    shutil.rmtree(work, ignore_errors=True)
    for d in ("bin", "lib", "scripts", "tests", "profiles"):
        shutil.copytree(os.path.join(ROOT, d), os.path.join(work, d), symlinks=True,
                        ignore=shutil.ignore_patterns("__pycache__"))
    for base, _, files in os.walk(work):
        for name in files:
            os.utime(os.path.join(base, name))


def limited():
    resource.setrlimit(resource.RLIMIT_AS, (CAP_BYTES, CAP_BYTES))


def run_one(work, what):
    """-> (state, cases, failed names). state is 'CAP' when a cap was hit."""
    env = {k: v for k, v in os.environ.items() if k != "MX_TREE"}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    try:
        if what == PY:
            env["MX_TREE"] = work
            cp = subprocess.run([sys.executable, "-B", os.path.join(work, "tests/test_cost_guard.py")],
                                capture_output=True, text=True, env=env, timeout=CAP_SECONDS, preexec_fn=limited)
            text = cp.stdout + cp.stderr
            ran = re.findall(r"^Ran (\d+) tests?", text, re.M)
            cases = int(ran[-1]) if ran else 0
            fails = [m for m in re.findall(r"^(?:FAIL|ERROR): (\S+)", text, re.M)]
            return "OK", cases, fails, text
        cp = subprocess.run(["bash", os.path.join(work, "tests/run-characterization.sh"), what],
                            capture_output=True, text=True, env=env, timeout=CAP_SECONDS, preexec_fn=limited)
    except subprocess.TimeoutExpired:
        return "CAP", 0, ["timeout after %d s" % CAP_SECONDS], ""
    text = cp.stdout + cp.stderr
    if re.search(r"Cannot allocate memory|MemoryError", text):
        return "CAP", 0, ["address space cap of %d bytes" % CAP_BYTES], text
    summary = re.findall(r"^(\d+) cases, (\d+) passed, (\d+) failed", cp.stdout, re.M)
    cases = int(summary[-1][0]) if summary else 0
    fails = [line[6:] for line in text.splitlines() if line.startswith("FAIL  ")]
    return "OK", cases, fails, text


def parses(path):
    if path.endswith(".sh") or path.endswith("maintainer-doctor"):
        return subprocess.run(["bash", "-n", path], capture_output=True).returncode == 0
    ast.parse(open(path).read())
    return True


def control(work, label, expect):
    fresh(work)
    got = {}
    bad = False
    for what in (PY, RC, RB, RL, RCL, DC):
        state, cases, fails, _ = run_one(work, what)
        got[what] = cases
        ok = state == "OK" and not fails and cases > 0 and (not expect or expect[what] == cases)
        bad |= not ok
        print("  control %-8s %-16s %3d cases, %d red %s" % (label, what, cases, len(fails), "" if ok else "<-- NOT CLEAN"))
    return got, bad


def main():
    want = sys.argv[1:]
    files = sorted({m[1] for m in MUTANTS})
    before = {f: sha(os.path.join(ROOT, f)) for f in files}
    tmp = tempfile.mkdtemp(prefix="mut-cost-")
    work = os.path.join(tmp, "w")
    problems = 0
    first, bad = control(work, "before", None)
    problems += bad
    print("%-22s %-26s %s" % ("mutant", "file:line", "result"))
    for mid, rel, old, new, what, named in MUTANTS:
        if want and mid not in want:
            continue
        fresh(work)
        path = os.path.join(work, rel)
        text = open(path).read()
        if text.count(old) != 1:
            print("%-22s %-26s BAD-ANCHOR (%d occurrences)" % (mid, rel, text.count(old)))
            problems += 1
            continue
        line = text[:text.index(old)].count("\n") + 1
        pristine = sha(path)
        mutated = text.replace(old, new)
        open(path, "w").write(mutated)
        back = open(path).read()
        if new not in back or sha(path) == pristine or sha(path) != hashlib.sha256(mutated.encode()).hexdigest():
            print("%-22s %-26s EDIT-DID-NOT-LAND" % (mid, rel))
            problems += 1
            continue
        if not parses(path):
            print("%-22s %-26s BUILD-ERR (the mutant does not parse)" % (mid, rel))
            problems += 1
            continue
        red, capped = [], False
        for one in what:
            state, cases, fails, _ = run_one(work, one)
            if state == "CAP":
                capped = True
                print("%-22s %-26s CAP (%s)" % (mid, "%s:%d" % (rel, line), fails[0]))
                break
            if cases != first[one]:
                red.append("<%s ran %d cases, the control ran %d>" % (one, cases, first[one]))
            red += fails
        if capped:
            problems += 1
            continue
        # unittest names are snake_case; the table names a case in words
        hit = [name for name in red if re.search(named, name.replace("_", " "), re.I)]
        if not red:
            verdict = "SURVIVED"
            problems += 1
        elif not hit:
            verdict = "NAMED-MISSING (red, but not /%s/): %s" % (named, red[0][:90])
            problems += 1
        else:
            verdict = "CAUGHT (%d red) %s" % (len(red), hit[0][:80])
        print("%-22s %-26s %s" % (mid, "%s:%d" % (rel, line), verdict))
        shutil.copy2(os.path.join(ROOT, rel), path)
        if sha(path) != pristine:
            print("  restore did not give back the pristine hash")
            problems += 1
    _, bad = control(work, "after", first)
    problems += bad
    after = {f: sha(os.path.join(ROOT, f)) for f in files}
    print("checkout files unchanged:", before == after)
    shutil.rmtree(tmp, ignore_errors=True)
    return 1 if (problems or before != after) else 0


if __name__ == "__main__":
    sys.exit(main())
