#!/usr/bin/env python3
"""Replay the mutation proof for the retry rule (magent#416).

  python3 tests/characterization/mutants-attempts.py              # every mutant
  python3 tests/characterization/mutants-attempts.py A-repeat-on-pass   # only these

Each mutant is applied to a fresh, touched COPY of the tree (the checkout is never edited): the old
text must occur exactly once, the edit is read back and the file's hash must differ from the pristine
one, and the mutated file must still parse. Then the cases the mutant names run against the copy:

  PY    tests/test_attempts.py, the unit cases of the helper verbs
  SUITE tests/run-tests.sh trimmed to parts 05 and 06, which hold the cases that run the real
        `maintainer-merge verify` against a stub container runtime
  GS    tests/characterization/gate-signals.sh, which signals a running verify

A mutant is CAUGHT when a case fails by assertion AND a failing case matches the pattern the table
names. A mutant that fails only other cases reads NAMED-MISSING and counts as a defect of this table.
The control runs first and last on the pristine copy and must be clean with the same number of cases.
Every run is capped at CAP_SECONDS and CAP_BYTES of address space; a run that hits either cap prints
CAP, which is neither CAUGHT nor SURVIVED.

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

CAP_SECONDS = 1500
CAP_BYTES = 8 << 30

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
MAINT = "bin/maintainer"
MERGE = "bin/maintainer-merge"

PY, SUITE, GS = "py", "suite", "gate-signals"

# id, file, old (exactly once), new, what runs, a pattern a failing case's name must match
MUTANTS = [
    # --- the retry rule (bin/maintainer) -------------------------------------------------------
    ("A-gate-fp-ignored-always-due", MAINT,
     '        due = here and rec["class"] in ATTEMPT_FAULTS and rec.get("gate_fp") != fp\n',
     '        due = here and rec["class"] in ATTEMPT_FAULTS\n',
     [PY], r"unchanged gate triggers none|second run with the same head and gate"),
    ("A-gate-fp-ignored-never-due", MAINT,
     '        due = here and rec["class"] in ATTEMPT_FAULTS and rec.get("gate_fp") != fp\n',
     '        due = here and rec["class"] in ATTEMPT_FAULTS and False\n',
     [PY], r"same head and a changed gate triggers one verify"),
    ("A-repeat-on-pass", MAINT,
     '        due = here and rec["class"] in ATTEMPT_FAULTS and rec.get("gate_fp") != fp\n',
     '        due = here and rec["class"] in ATTEMPT_FAULTS + ("pass",) and rec.get("gate_fp") != fp\n',
     [PY], r"pass record never triggers a repeat"),
    ("A-repeat-on-fail", MAINT,
     '        due = here and rec["class"] in ATTEMPT_FAULTS and rec.get("gate_fp") != fp\n',
     '        due = here and rec["class"] in ATTEMPT_FAULTS + ("fail",) and rec.get("gate_fp") != fp\n',
     [PY], r"own test never triggers a repeat"),
    ("A-no-suite-not-a-fault", MAINT,
     'ATTEMPT_FAULTS = ("env", "no-suite")', 'ATTEMPT_FAULTS = ("env",)',
     [PY], r"no suite record repeats like an env record"),
    ("A-head-not-compared", MAINT,
     '        here = rec is not None and rec["head"] == head\n',
     '        here = rec is not None\n',
     [PY], r"moved head is the ordinary review"),
    ("A-bound-fingerprint-not-refreshed", MAINT,
     '    rec = {"pr": int(pr), "head": head, "class": cls, "gate_fp": _gate_fp(),',
     '    rec = {"pr": int(pr), "head": head, "class": cls, "gate_fp": (prior or {}).get("gate_fp") or _gate_fp(),',
     [PY], r"second run with the same head and gate triggers none|new gate is one more attempt"),
    ("A-update-with-blocking-item", MAINT,
     '    return last["state"] == "APPROVED" and (last.get("commit") or {}).get("oid") == row.get("headRefOid")',
     '    return (last.get("commit") or {}).get("oid") == row.get("headRefOid")',
     [PY], r"last review has a blocking item is not updated"),
    ("A-merge-main-line-deleted", MAINT,
     '        elif behind_fault:\n            lines.append(f"#{pr}: its verify ended {rec[\'class\']} and it is BEHIND, so its author has to merge main first")\n',
     '',
     [PY], r"whose verify ended env says its author must merge main"),
    ("A-merge-main-line-for-any-state", MAINT,
     '        behind_fault = (here and rec["class"] in ATTEMPT_FAULTS and row.get("mergeStateStatus") == "BEHIND"',
     '        behind_fault = (here and rec["class"] in ATTEMPT_FAULTS',
     [PY], r"clean comment only pull request whose verify ended env"),
    ("A-merge-main-line-for-an-approval", MAINT,
     '                        and _attempt_commented_here(row, me))\n        new = None',
     '                        )\n        new = None',
     [PY], r"behind approved pull request whose verify ended env gets no merge main line"),
    ("A-merge-main-line-for-a-pass", MAINT,
     '        behind_fault = (here and rec["class"] in ATTEMPT_FAULTS and row.get("mergeStateStatus") == "BEHIND"',
     '        behind_fault = (here and row.get("mergeStateStatus") == "BEHIND"',
     [PY], r"behind comment only pull request whose verify passed"),
    ("A-update-on-a-comment-only-review", MAINT,
     '    return last["state"] == "APPROVED" and (last.get("commit") or {}).get("oid") == row.get("headRefOid")',
     '    return last["state"] != "CHANGES_REQUESTED" and (last.get("commit") or {}).get("oid") == row.get("headRefOid")',
     [PY], r"behind comment only pull request is not updated and gets its verify"),
    ("A-no-record-never-listed", MAINT,
     '        unrecorded = (rec is None and not unreadable and _attempt_commented_here(row, me)',
     '        unrecorded = (False and _attempt_commented_here(row, me)',
     [PY], r"comment only review with no record gets one verify line"),
    ("A-no-record-listed-under-a-receipt", MAINT,
     '                      and not (ROOT / "receipts" / f"{pr}.json").exists())',
     '                      )',
     [PY], r"receipt with no record is left alone"),
    ("A-unreadable-record-taken-for-no-record", MAINT,
     '        unrecorded = (rec is None and not unreadable and _attempt_commented_here(row, me)',
     '        unrecorded = (rec is None and _attempt_commented_here(row, me)',
     [PY], r"record that cannot be read is not taken for no record"),
    ("A-update-without-a-review-at-the-head", MAINT,
     '    return last["state"] == "APPROVED" and (last.get("commit") or {}).get("oid") == row.get("headRefOid")',
     '    return last["state"] == "APPROVED"',
     [PY], r"older head does not clear a newer one"),
    ("A-update-never-reviewed", MAINT,
     '    with nothing in it.\n    """\n    mine = [r for r in row.get("reviews") or []\n            if _land_login(r.get("author")) == me and r.get("state") in ("APPROVED", "CHANGES_REQUESTED", "COMMENTED")]\n    if not mine:\n        return False\n',
     '    with nothing in it.\n    """\n    mine = [r for r in row.get("reviews") or []\n            if _land_login(r.get("author")) == me and r.get("state") in ("APPROVED", "CHANGES_REQUESTED", "COMMENTED")]\n    if not mine:\n        return True\n',
     [PY], r"never reviewed is not updated"),
    ("A-update-again-when-owed", MAINT,
     '        if row.get("mergeStateStatus") == "BEHIND" and not owes and _attempt_review_clear(row, me):',
     '        if row.get("mergeStateStatus") == "BEHIND" and _attempt_review_clear(row, me):',
     [PY], r"updated and still unverified is not updated again"),
    ("A-update-not-behind", MAINT,
     '        if row.get("mergeStateStatus") == "BEHIND" and not owes and _attempt_review_clear(row, me):',
     '        if not owes and _attempt_review_clear(row, me):',
     [PY], r"not behind is never updated"),
    ("A-rehearsal-updates", MAINT,
     '    post = "--dry-run" not in args and _setting("MAINTAINER_POST", "POST", "off").strip().lower() == "on"\n    rows = gh_list("pr", "list", "--repo", SLUG, "--state", "open", "--json", _ATTEMPT_FIELDS)',
     '    post = _setting("MAINTAINER_POST", "POST", "off").strip().lower() == "on"\n    rows = gh_list("pr", "list", "--repo", SLUG, "--state", "open", "--json", _ATTEMPT_FIELDS)',
     [PY], r"rehearsal updates nothing"),
    ("A-carry-without-approval", MAINT,
     '    if _land_login(row.get("author")) != me and _land_standing_approval(row, me):',
     '    if True:',
     [PY], r"comment only review has no approval to carry"),
    ("A-draft-listed", MAINT,
     '        if row.get("isDraft") or (row.get("author") or {}).get("login") == DEPENDABOT_APP:',
     '        if (row.get("author") or {}).get("login") == DEPENDABOT_APP:',
     [PY], r"drafts and dependabot are never listed"),
    ("A-unreadable-listing-as-none", MAINT,
     '    if rows is None:\n        print("maintainer attempts retry:',
     '    if False:\n        print("maintainer attempts retry:',
     [PY], r"unreadable listing stops the pass"),
    # --- the comment ---------------------------------------------------------------------------
    ("A-comment-when-unchanged", MAINT,
     '            and rec["class"] in _ATTEMPT_RESULT_TEXT and rec["class"] != rec["was"])',
     '            and rec["class"] in _ATTEMPT_RESULT_TEXT)',
     [PY], r"same outcome posts nothing"),
    ("A-comment-on-a-pass-that-was-never-a-fault", MAINT,
     '    return (not rec.get("told") and rec.get("was") in ATTEMPT_FAULTS\n',
     '    return (not rec.get("told") and rec.get("was") is not None\n',
     [PY], r"pass that was never a fault posts nothing"),
    ("A-comment-reposted-no-marker-check", MAINT,
     '        said = any(_login(c.get("user")) == me and mark in str(c.get("body") or "") for c in thread)',
     '        said = False',
     [PY], r"already on the pull request is not posted again"),
    ("A-comment-marker-from-anyone", MAINT,
     '        said = any(_login(c.get("user")) == me and mark in str(c.get("body") or "") for c in thread)',
     '        said = any(mark in str(c.get("body") or "") for c in thread)',
     [PY], r"marker from somebody else does not count"),
    ("A-comment-told-not-noted", MAINT,
     '        _attempt_write(pr, dict(rec, told=True))\n',
     '        pass\n',
     [PY], r"posted once however many passes|already on the pull request is not posted again"),
    ("A-comment-told-ignored", MAINT,
     '    return (not rec.get("told") and rec.get("was") in ATTEMPT_FAULTS\n',
     '    return (rec.get("was") in ATTEMPT_FAULTS\n',
     [PY], r"posted once however many passes"),
    ("A-comment-for-a-moved-head", MAINT,
     '        if rec is None or not _attempt_owes_comment(rec) or rec["head"] != row.get("headRefOid"):',
     '        if rec is None or not _attempt_owes_comment(rec):',
     [PY], r"moved since is not commented on"),
    ("A-comment-when-the-thread-is-unreadable", MAINT,
     '            out.append(f"#{pr}: cannot read the thread, so no comment is posted (it could be a second one)")\n            continue\n',
     '            thread = []\n',
     [PY], r"thread that cannot be read posts nothing"),
    # --- the fingerprint -----------------------------------------------------------------------
    ("A-fp-ignores-the-rust-stamp", MAINT,
     '"rust_stamp=" + (hashlib.sha256(stamp).hexdigest() if stamp is not None else "none")]',
     '"rust_stamp=none"]',
     [PY], r"fingerprint is the version the rust stamp and every recipe"),
    ("A-fp-ignores-the-recipes", MAINT,
     '    parts += [f"recipe {name}={hashlib.sha256(data).hexdigest()}" for name, data in recipes]\n',
     '',
     [PY], r"fingerprint is the version the rust stamp and every recipe"),
    ("A-fp-ignores-the-version", MAINT,
     '    parts = [f"version={version.get(\'version\', \'unstamped\')}", f"commit={version.get(\'commit\', \'?\')}",',
     '    parts = [f"version=x", f"commit=y",',
     [PY], r"fingerprint is the version the rust stamp and every recipe|missing version file"),
    ("A-fp-includes-installed-at", MAINT,
     '    parts += [f"recipe {name}=',
     '    parts += [f"installed_at={version.get(\'installed_at\', \'\')}"]\n    parts += [f"recipe {name}=',
     [PY], r"reinstall that changes nothing else is not a new gate"),
    # --- the record ----------------------------------------------------------------------------
    ("A-record-accepts-behind", MAINT,
     '    ended = tuple(c for c in ATTEMPT_CLASSES if c != "behind")',
     '    ended = ATTEMPT_CLASSES',
     [PY], r"record refuses what is not a pull request a head or a class"),
    ("A-record-accepts-a-short-head", MAINT,
     '    if not _LAND_SHA.fullmatch(head):\n        raise SystemExit(f"maintainer attempts record:',
     '    if False:\n        raise SystemExit(f"maintainer attempts record:',
     [PY], r"record refuses what is not a pull request a head or a class"),
    ("A-record-forgets-the-prior-class", MAINT,
     '        rec["was"] = prior["class"]',
     '        pass',
     [PY], r"record for the same head remembers what the last one said"),
    ("A-record-not-atomic", MAINT,
     '        os.replace(tmp, ATTEMPTS / f"{pr}.json")\n',
     '        (ATTEMPTS / f"{pr}.json").write_text(tmp.read_text())\n',
     [PY], r"record is written whole and privately"),
    # --- the gate's own hand-over (bin/maintainer-merge) ---------------------------------------
    ("B-default-class-before-a-verdict", MERGE,
     '    ATTEMPT_PR="$pr"; ATTEMPT_HEAD="$sha"\n',
     '    ATTEMPT_PR="$pr"; ATTEMPT_HEAD="$sha"; ATTEMPT_CLASS="fail"\n',
     [SUITE, GS], r"left a record|attempt records after the gate ended"),
    ("B-abbreviated-head-reaches-the-helper", MERGE,
     '    [[ "$ATTEMPT_PR" =~ ^[0-9]+$ ]] && [[ "$ATTEMPT_HEAD" =~ ^[0-9a-f]{40}$ ]] || return 0\n',
     '    [[ "$ATTEMPT_PR" =~ ^[0-9]+$ ]] || return 0\n',
     [SUITE], r"abbreviated head"),
    ("B-head-not-refreshed-after-extraction", MERGE,
     '    ATTEMPT_HEAD="$real_head"\n', '',
     [SUITE], r"abbreviated head of a verify that earned a receipt"),
    ("B-pass-never-set", MERGE,
     '    ATTEMPT_CLASS="pass"\n    say "receipt recorded for', '    say "receipt recorded for',
     [SUITE], r"earned a receipt records class pass|pass left no record"),
    ("B-pass-set-before-the-receipt-is-sealed", MERGE,
     '    receipt_seal "$RECEIPTS/$pr.json"\n    ATTEMPT_CLASS="pass"\n',
     '    ATTEMPT_CLASS="pass"\n    receipt_seal "$RECEIPTS/$pr.json"\n',
     [SUITE], r"no receipt key|key"),
    ("B-post-proof-fault-is-not-the-gates", MERGE,
     '    # The proof held. What can still stop the receipt is the gate\'s own: a missing key, a state\n    # directory it cannot write, a receipt it cannot trust.\n    ATTEMPT_CLASS="env"\n',
     '    # The proof held. What can still stop the receipt is the gate\'s own: a missing key, a state\n    # directory it cannot write, a receipt it cannot trust.\n    ATTEMPT_CLASS="fail"\n',
     [SUITE], r"no receipt key|key"),
    ("B-killed-clean-run-is-the-changes", MERGE,
     '            ATTEMPT_CLASS="env"\n            die "the unmutated run was KILLED',
     '            ATTEMPT_CLASS="fail"\n            die "the unmutated run was KILLED',
     [SUITE], r"killed clean run recorded"),
    ("B-environment-fault-is-the-changes", MERGE,
     '            ATTEMPT_CLASS="env"\n            die "the unmutated test failed on my suite environment',
     '            ATTEMPT_CLASS="fail"\n            die "the unmutated test failed on my suite environment',
     [SUITE], r"gate's own tools records class env|environmental refusal"),
    ("B-runtime-125-is-the-changes", MERGE,
     '        [ "$clean_rc" != 125 ] || ATTEMPT_CLASS="env"\n', '',
     [SUITE], r"runtime that could not run the image"),
    ("B-own-failure-is-not-recorded", MERGE,
     '        [ "$clean_rc" = 125 ] || ATTEMPT_CLASS="fail"\n', '',
     [SUITE], r"own assertion records class fail|ordinary failure"),
    ("B-killed-mutated-run-is-the-changes", MERGE,
     '        ATTEMPT_CLASS="env"\n        die "the mutated run was KILLED',
     '        ATTEMPT_CLASS="fail"\n        die "the mutated run was KILLED',
     [SUITE], r"killed mutated run"),
    ("B-guard-does-not-bite-is-the-gates", MERGE,
     '        ATTEMPT_CLASS="fail"\n        die "THE GUARD DOES NOT BITE',
     '        ATTEMPT_CLASS="env"\n        die "THE GUARD DOES NOT BITE',
     [SUITE], r"guard that does not bite recorded"),
    ("B-no-suite-not-recorded", MERGE,
     '        suite="$(pick_suite "$named" "${path_list[@]}")" || { attempt_unless_signalled $? no-suite; exit 1; }\n',
     '        suite="$(pick_suite "$named" "${path_list[@]}")" || exit 1\n',
     [SUITE], r"path no suite covers recorded"),
    ("B-no-suite-class-held-during-the-pick", MERGE,
     '        suite="$(pick_suite "$named" "${path_list[@]}")" || { attempt_unless_signalled $? no-suite; exit 1; }\n',
     '        ATTEMPT_CLASS=no-suite\n        suite="$(pick_suite "$named" "${path_list[@]}")" || exit 1\n        ATTEMPT_CLASS=""\n',
     [SUITE], r"sets the no-suite class ahead of the suite pick"),
    ("B-a-signalled-failure-names-a-class", MERGE,
     'attempt_unless_signalled() { [ "$1" -ge 128 ] || ATTEMPT_CLASS="$2"; }',
     'attempt_unless_signalled() { ATTEMPT_CLASS="$2"; }',
     [SUITE], r"signalled failure was given a class"),
    ("B-a-verdict-failure-names-no-class", MERGE,
     'attempt_unless_signalled() { [ "$1" -ge 128 ] || ATTEMPT_CLASS="$2"; }',
     'attempt_unless_signalled() { [ "$1" -ge 0 ] || ATTEMPT_CLASS="$2"; }',
     [SUITE], r"status 1 was not given its class|path no suite covers recorded"),
    ("B-flush-never-runs", MERGE,
     '_on_exit() { attempt_flush; _remove_scratch;', '_on_exit() { _remove_scratch;',
     [SUITE], r"earned a receipt records class pass|pass left no record"),
    ("B-record-failure-is-silent", MERGE,
     '        printf \'maintainer-merge: could not record this attempt of #%s (%s), so a fix of the gate will not repeat it\\n\' \\\n            "$ATTEMPT_PR" "$class" >&2\n',
     '        :\n',
     [SUITE], r"record that cannot be written was not said"),
]


def sha(path):
    with open(path, "rb") as handle:
        return hashlib.sha256(handle.read()).hexdigest()


TREE_DIRS = ("bin", "lib", "scripts", "tests", "profiles", "docs", "platform", "evals")


def fresh(work):
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    for d in TREE_DIRS:
        if os.path.isdir(os.path.join(ROOT, d)):
            shutil.copytree(os.path.join(ROOT, d), os.path.join(work, d), symlinks=True,
                            ignore=shutil.ignore_patterns("__pycache__"))
    for name in ("README.md", "CHANGELOG.md", "VERSION", "install.sh", "new-profile.sh"):
        if os.path.exists(os.path.join(ROOT, name)):
            shutil.copy2(os.path.join(ROOT, name), os.path.join(work, name))
    # Trim the suite to the two parts that run the gate against a stub container runtime. The driver
    # refuses a part that is not in its list, so the others are removed from the copy too.
    keep = ("05-merge-gate-dependency-bump.sh", "06-verify-receipts-mcp.sh")
    suites = os.path.join(work, "tests", "suites")
    for name in os.listdir(suites):
        if name not in keep:
            os.remove(os.path.join(suites, name))
    driver = os.path.join(work, "tests", "run-tests.sh")
    text = open(driver).read()
    # Part 02 defines `mg`, the gate under test, and part 04 defines `vp`; parts 05 and 06 read them.
    prelude = 'mg="$root/bin/maintainer-merge"\nvp="$root/scripts/verify-action-pins.sh"\n'
    trimmed = re.sub(r"mx_parts=\(\n(?:    \S+\n)+\)",
                     lambda _: prelude + "mx_parts=(\n    %s\n)" % "\n    ".join(keep), text, count=1)
    assert trimmed != text, "could not trim the part list of run-tests.sh"
    open(driver, "w").write(trimmed)
    for base, _, files in os.walk(work):
        for name in files:
            os.utime(os.path.join(base, name))
    # Cases ask `git ls-files`, so the copy is a repository of one commit, as assemble-tree.sh makes it.
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update({"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"})
    for argv in (["init", "-q"], ["add", "-A"], ["commit", "-q", "-m", "tree"]):
        subprocess.run(["git", "-C", work, *argv], check=True, capture_output=True, env=env)


def limited():
    resource.setrlimit(resource.RLIMIT_AS, (CAP_BYTES, CAP_BYTES))


def run_one(work, what):
    """-> (state, cases, failed names, text). state is 'CAP' when a cap was hit."""
    env = {k: v for k, v in os.environ.items() if k != "MX_TREE"}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    try:
        if what == PY:
            env["MX_TREE"] = work
            cp = subprocess.run([sys.executable, "-B", os.path.join(work, "tests/test_attempts.py")],
                                capture_output=True, text=True, env=env, timeout=CAP_SECONDS, preexec_fn=limited)
            text = cp.stdout + cp.stderr
            ran = re.findall(r"^Ran (\d+) tests?", text, re.M)
            fails = re.findall(r"^(?:FAIL|ERROR): (\S+)", text, re.M)
            return "OK", int(ran[-1]) if ran else 0, fails, text
        if what == SUITE:
            cp = subprocess.run(["bash", os.path.join(work, "tests/run-tests.sh")], cwd=work,
                                capture_output=True, text=True, env=env, timeout=CAP_SECONDS, preexec_fn=limited)
            text = cp.stdout + cp.stderr
            fails = [line.strip()[6:].strip() for line in text.splitlines() if line.startswith("  FAIL")]
            passed = re.findall(r"^\s+(\d+) passed, (\d+) failed", text, re.M)
            cases = int(passed[-1][0]) + int(passed[-1][1]) if passed else 0
            return "OK", cases, fails, text
        cp = subprocess.run(["bash", os.path.join(work, "tests/run-characterization.sh"), "gate-signals.sh"],
                            capture_output=True, text=True, env=env, timeout=CAP_SECONDS, preexec_fn=limited)
    except subprocess.TimeoutExpired:
        return "CAP", 0, ["timeout after %d s" % CAP_SECONDS], ""
    text = cp.stdout + cp.stderr
    if re.search(r"Cannot allocate memory|MemoryError", text):
        return "CAP", 0, ["address space cap of %d bytes" % CAP_BYTES], text
    summary = re.findall(r"^(\d+) cases, (\d+) passed, (\d+) failed", cp.stdout, re.M)
    cases = int(summary[-1][0]) if summary else 0
    # A case prints what it found wrong, indented, before its FAIL line, so the name of a red case
    # carries those lines: a mutant is matched against what the case said, not only against its title.
    fails, detail = [], []
    for line in text.splitlines():
        if line.startswith("    "):
            detail.append(line.strip())
        elif line.startswith("FAIL  "):
            fails.append(" ".join([line[6:]] + detail))
            detail = []
        else:
            detail = []
    return "OK", cases, fails, text


def parses(path):
    if path.endswith("maintainer-merge"):
        return subprocess.run(["bash", "-n", path], capture_output=True).returncode == 0
    ast.parse(open(path).read())
    return True


def control(work, label, expect):
    fresh(work)
    got, bad = {}, False
    for what in (PY, SUITE, GS):
        state, cases, fails, _ = run_one(work, what)
        got[what] = cases
        ok = state == "OK" and not fails and cases > 0 and (not expect or expect[what] == cases)
        bad |= not ok
        print("  control %-7s %-13s %4d cases, %d red %s" % (label, what, cases, len(fails), "" if ok else "<-- NOT CLEAN"))
        if fails:
            print("    first red: " + fails[0][:140])
    return got, bad


def main():
    want = sys.argv[1:]
    files = sorted({m[1] for m in MUTANTS})
    before = {f: sha(os.path.join(ROOT, f)) for f in files}
    tmp = tempfile.mkdtemp(prefix="mut-attempts-")
    work = os.path.join(tmp, "w")
    problems = 0
    first, bad = control(work, "before", None)
    problems += bad
    print("%-44s %-24s %s" % ("mutant", "file:line", "result"))
    for mid, rel, old, new, what, named in MUTANTS:
        if want and mid not in want:
            continue
        fresh(work)
        path = os.path.join(work, rel)
        text = open(path).read()
        if text.count(old) != 1:
            print("%-44s %-24s BAD-ANCHOR (%d occurrences)" % (mid, rel, text.count(old)))
            problems += 1
            continue
        line = text[:text.index(old)].count("\n") + 1
        pristine = sha(path)
        mutated = text.replace(old, new)
        open(path, "w").write(mutated)
        back = open(path).read()
        if back != mutated or sha(path) == pristine:
            print("%-44s %-24s EDIT-DID-NOT-LAND" % (mid, rel))
            problems += 1
            continue
        if not parses(path):
            print("%-44s %-24s BUILD-ERR (the mutant does not parse)" % (mid, rel))
            problems += 1
            continue
        red, capped = [], False
        for one in what:
            state, cases, fails, _ = run_one(work, one)
            if state == "CAP":
                capped = True
                print("%-44s %-24s CAP (%s)" % (mid, "%s:%d" % (rel, line), fails[0]))
                break
            if cases != first[one]:
                red.append("<%s ran %d cases, the control ran %d>" % (one, cases, first[one]))
            red += fails
        if capped:
            problems += 1
            continue
        hit = [name for name in red if re.search(named, name.replace("_", " "), re.I)]
        if not red:
            verdict = "SURVIVED"
            problems += 1
        elif not hit:
            verdict = "NAMED-MISSING (red, but not /%s/): %s" % (named, red[0][:90])
            problems += 1
        else:
            verdict = "CAUGHT (%d red) %s" % (len(red), hit[0][:80])
        print("%-44s %-24s %s" % (mid, "%s:%d" % (rel, line), verdict))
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
