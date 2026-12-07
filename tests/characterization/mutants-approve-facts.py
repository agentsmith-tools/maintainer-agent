#!/usr/bin/env python3
"""Replay the mutation proof for the base-branch facts of `maintainer-merge approve-runs` (issue 333).

  python3 tests/characterization/mutants-approve-facts.py            # every mutant
  python3 tests/characterization/mutants-approve-facts.py F03 F09    # named mutants
  python3 tests/characterization/mutants-approve-facts.py --check    # only validate the list

Each mutant is applied to bin/maintainer-merge in a fresh, touched copy of the checkout (the checkout is never
edited): the old text must occur exactly once, the mutated gate is read back and parsed with bash -n, and
gate-approve-runs.sh runs against it under a time limit and an address-space cap. A mutant is CAUGHT only when the
runner printed its summary and the case named for the mutant printed FAIL. A run that printed no summary, ran
out of time or address space, or failed other cases only is reported as its own outcome and never counts as
caught. The pristine copy runs first and last and must pass every case with the same count, and the checkout's
gate is hashed before and after.
"""
import hashlib, os, re, resource, shutil, subprocess, sys, tempfile

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
ITEMS = ["bin", "lib", "scripts", "profiles", "tests", "README.md"]
GATE = "bin/maintainer-merge"
CASES = "gate-approve-runs.sh"
TIMEOUT = 900
CAP_BYTES = 8 << 30

# id, what the mutant does, old text (exactly once in the gate), new text, a part of the title of the case that must fail
M = []
def m(mid, what, old, new, case): M.append((mid, what, old, new, case))

m("F01", "workflow_run is no trigger word",
  'for w in (b"pull_request_target", b"workflow_run"):', 'for w in (b"pull_request_target",):',
  "a workflow with a workflow_run trigger is exit 3")
m("F02", "the trigger match is case-sensitive",
  "low = data.lower()", "low = data",
  "the trigger word is matched in any case")
m("F03", "a permissions key below column 0 counts",
  'if not re.search(rb"(?m)^permissions:(?:[ \\t\\r]|$)", data):', 'if not re.search(rb"(?m)permissions:(?:[ \\t\\r]|$)", data):',
  "only permissions: block is inside a job")
m("F04", "permissions:value counts as the key",
  'if not re.search(rb"(?m)^permissions:(?:[ \\t\\r]|$)", data):', 'if not re.search(rb"(?m)^permissions:", data):',
  "no space after the colon is not the key")
m("F05", "a token value that is not read or write passes",
  'sys.exit(0 if v == "read" else 3 if v == "write" else 1)', 'sys.exit(0 if v != "write" else 3)',
  "is not the value read")
m("F06", "a write token passes",
  'sys.exit(0 if v == "read" else 3 if v == "write" else 1)', "sys.exit(0)",
  "a default workflow token that is not read-only is exit 3")
m("F07", "a listing with no workflow file passes",
  "if not names:\n    sys.exit(5)", "if False:\n    sys.exit(5)",
  "a listing with no .yml or .yaml file proves nothing")
m("F08", "a workflow entry that is not a plain file is read",
  '    if t != "file":\n        print("bad=" + esc(n)); print("why=its type', '    if False:\n        print("bad=" + esc(n)); print("why=its type',
  "a workflow entry that is not a plain file")
m("F09", "a workflow name with odd characters reaches the URL",
  'if not re.fullmatch(r"[A-Za-z0-9._-]+", n):', "if False:",
  "a workflow name with a space or a newline")
m("F10", "workflow files are not taken in name order",
  "rows.sort()\nnames = []", "rows.sort(reverse=True)\nnames = []",
  "workflow files are read in name order")
m("F11", ".yaml workflow files are not read",
  'if not re.search(r"\\.ya?ml\\Z", n, re.I | re.A):', 'if not re.search(r"\\.yml\\Z", n, re.I | re.A):',
  "a workflow with a pull_request_target trigger is exit 3")
m("F12", "a base branch with any character reaches the URL",
  '"base_ref": r"[A-Za-z0-9._/-]+"}', '"base_ref": r".+"}',
  "is not read into a URL")
m("F13", "the facts are never read",
  '    approve_workflows "$pr" "$base_ref"\n', "    :\n",
  "the invariants are read before the run list")
m("F14", "only the first workflow file is read",
  'for name in "${names[@]}"; do\n        file=".github/workflows/$name"', 'for name in "${names[0]}"; do\n        file=".github/workflows/$name"',
  "a workflow with a pull_request_target trigger is exit 3")
m("F15", "a token answer that is not read or write passes",
  'A maintainer reads that setting before any run is approved." ;;\n        *) approve_unread "$pr" "$what" ;;',
  'A maintainer reads that setting before any run is approved." ;;\n        *) ;;',
  "is not the value read, so it refuses as unreadable")
m("F16", "a listing that cannot be read passes",
  '        *) approve_unread "$pr" "$what" ;;\n    esac\n    mapfile -t names',
  '        *) ;;\n    esac\n    mapfile -t names',
  "an answer that is not a list of directory entries is unreadable")
m("F17", "a workflow file that cannot be read is judged on nothing",
  '            || approve_unread "$pr" "$file on $base"\n', "            || true\n",
  "a workflow file that cannot be read is exit 3 naming it")
m("F18", "the base branch is not read from the pull request",
  "for k in head state changed head_repo base_repo base_ref; do", "for k in head state changed head_repo base_repo; do",
  "read on the base branch of the pull request")
m("F19", "a token setting that cannot be fetched counts as read",
  '2>/dev/null)" || approve_unread "$pr" "$what"\n    rc=0; approve_py "$APPROVE_PY_TOKEN"',
  '2>/dev/null)" || json=\'{"default_workflow_permissions":"read"}\'\n    rc=0; approve_py "$APPROVE_PY_TOKEN"',
  "a default token setting that cannot be read is exit 3, not a pass")


def sha(p): return hashlib.sha256(open(p, "rb").read()).hexdigest()

def fresh(work):
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    for it in ITEMS:
        src = os.path.join(ROOT, it)
        if os.path.isdir(src): shutil.copytree(src, os.path.join(work, it), symlinks=True, ignore=shutil.ignore_patterns("__pycache__", "target"))
        elif os.path.exists(src): shutil.copy2(src, os.path.join(work, it))
    for base, _, fs in os.walk(work):
        for f in fs: os.utime(os.path.join(base, f))

def run(work):
    env = {k: v for k, v in os.environ.items() if k != "MX_TREE"}
    try:
        cp = subprocess.run(["bash", work + "/tests/run-characterization.sh", CASES], capture_output=True, text=True, env=env, timeout=TIMEOUT,
                            preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_AS, (CAP_BYTES, CAP_BYTES)))
    except subprocess.TimeoutExpired:
        return "CAP", [], "timeout after %d s" % TIMEOUT
    out = cp.stdout + cp.stderr
    if re.search(r"Cannot allocate memory|MemoryError", out):
        return "CAP", [], "address space cap of %d bytes" % CAP_BYTES
    m_ = re.findall(r"^(\d+) cases, (\d+) passed, (\d+) failed", out, re.M)
    fails = [l[6:] for l in out.splitlines() if l.startswith("FAIL  ")]
    return (tuple(map(int, m_[-1])) if m_ else None), fails, ""

def check_list():
    s = open(os.path.join(ROOT, GATE)).read()
    bad = [(mid, s.count(old)) for mid, _, old, _, _ in M if s.count(old) != 1]
    for mid, n in bad: print("%s: the old text occurs %d times" % (mid, n))
    print("anchors: %d mutants, %d bad" % (len(M), len(bad)))
    return 1 if bad else 0

def main():
    args = [a for a in sys.argv[1:] if a != "--check"]
    if "--check" in sys.argv[1:]: return check_list()
    if check_list(): return 1
    before = sha(os.path.join(ROOT, GATE))
    tmp = tempfile.mkdtemp(prefix="mut-af-")
    work = os.path.join(tmp, "w")
    status = 0
    fresh(work)
    control, fails, why = run(work)
    print("control before: %s" % (str(control) if control != "CAP" else "CAP " + why,))
    if not control or control == "CAP" or control[2] or control[0] < 80:
        print("the pristine copy does not pass every case; nothing proven"); shutil.rmtree(tmp, ignore_errors=True); return 1
    want = control[0]
    caught = survived = other = 0
    for mid, what, old, new, case in M:
        if args and mid not in args: continue
        fresh(work)
        p = os.path.join(work, GATE); s = open(p).read()
        assert s.count(old) == 1, mid + ": old text occurs %d times" % s.count(old)
        open(p, "w").write(s.replace(old, new))
        back = open(p).read()
        assert new in back and back != s, mid + ": the mutation did not land"
        assert subprocess.run(["bash", "-n", p]).returncode == 0, mid + ": does not parse"
        res, fails, why = run(work)
        if res == "CAP": other += 1; print("%-4s CAP (%s)  [%s]" % (mid, why, what)); continue
        if res is None: other += 1; print("%-4s NO_SUMMARY  [%s]" % (mid, what)); continue
        named = [f for f in fails if case in f]
        if named: caught += 1; print("%-4s CAUGHT  %d red, named case red: %s  [%s]" % (mid, res[2], named[0][:90], what))
        elif res[2]: other += 1; print("%-4s OTHER   %d red, but not the case named for it (%s)  [%s]" % (mid, res[2], case, what))
        else: survived += 1; print("%-4s SURVIVED  [%s]" % (mid, what))
    fresh(work)
    control2, fails, why = run(work)
    print("control after:  %s" % (str(control2) if control2 != "CAP" else "CAP " + why,))
    after = sha(os.path.join(ROOT, GATE))
    print("mutants: %d caught, %d survived, %d other; controls %s; checkout gate unchanged: %s" % (caught, survived, other, "equal" if control == control2 and control2 and control2[0] == want else "DIFFER", before == after))
    shutil.rmtree(tmp, ignore_errors=True)
    return 0 if (survived == 0 and other == 0 and before == after and control == control2) else 1

if __name__ == "__main__":
    sys.exit(main())
