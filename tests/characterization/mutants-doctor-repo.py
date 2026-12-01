#!/usr/bin/env python3
"""Replay the mutation proof for the doctor and repo characterization cases.

  python3 tests/characterization/mutants-doctor-repo.py            # every mutant
  python3 tests/characterization/mutants-doctor-repo.py D-lease-limit R-fix-signoff

Each mutant is applied to a fresh, touched copy of bin/, lib/ and tests/ (the
checkout is never edited), read back, syntax-checked, and run against the case
files of its program. A mutant is CAUGHT when at least one case fails by
assertion. The checkout's two programs are hashed before and after.
Also runs each program replaced by `exit 0` and by `exit 1`: no case may pass.
A run is capped at CAP_SECONDS and CAP_BYTES of address space. A run that hits either cap
prints CAP and counts as neither caught nor survived: it proves nothing, and the exit status says so.
The R-frag-* mutants change only the release-check reader, so they run repo-release.sh alone.
"""
import hashlib, os, re, resource, shutil, subprocess, sys, tempfile

CAP_SECONDS = 900
CAP_BYTES = 8 << 30

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
DOC = ["doctor-core.sh", "doctor-ci-scheduler-podman.sh", "doctor-sandbox-audit.sh"]
REP = ["repo-prune.sh", "repo-release.sh", "repo-fixup.sh"]
D, R = "bin/maintainer-doctor", "bin/maintainer-repo"

# id, program, old text (must occur exactly once), new text
MUTANTS = [
    ("D-other-os-warmup", D, 'if [ "$(uname -s)" = Linux ] && [ -f "$HOME/.config/systemd/user/podman-userns', 'if [ "$(uname -s)" != Darwin ] && [ -f "$HOME/.config/systemd/user/podman-userns'),
    ("D-other-os-run-instance", D, '[ "$f" = run-instance.sh ] && [ "$(uname -s)" != Linux ]', '[ "$f" = run-instance.sh ] && [ "$(uname -s)" = Darwin ]'),
    ("D-lease-limit", D, 'limit = float(os.environ["LEASE_H"]) * 3600', 'limit = float(os.environ["LEASE_H"]) * 3000'),
    ("D-lease-typeerror", D, 'except (OSError, ValueError, KeyError, TypeError):', 'except (OSError, ValueError, KeyError):'),
    ("D-token-drafts", D, 'for _d in logs runs drafts state receipts; do', 'for _d in logs runs state receipts; do'),
    ("D-token-state", D, 'for _d in logs runs drafts state receipts; do', 'for _d in logs runs drafts receipts; do'),
    ("R-behind-one", R, 'if [ "${_behind:-0}" -gt 0 ]; then', 'if [ "${_behind:-0}" -gt 1 ]; then'),
    ("R-fix-break", R, '*[!0-9]*|"") pr="" ; break ;;', '*[!0-9]*|"") pr="" ;;'),
    ("R-fix-signoff", R, "grep -q '^Signed-off-by:' <<<\"$msgs\"", "grep -q 'Signed-off-by:' <<<\"$msgs\""),
    ("R-fix-count-trailing", R, '("(^|[^0-9])" n "([^0-9]|$)")', '("(^|[^0-9])" n)'),
    ("R-open-pr-guard-alive", R, 'grep -qx -F -- "$br" <<<"$open_heads"', 'grep -q -F -- "$br" <<<"$open_heads"'),
    ("D-token-argv-free", D, 'grep -rlaF -e "$_tok"', 'grep -rlF -e "$_tok"'),
    ("R-since-count", R, 'say "commits since: $n"', 'say "commits since: ${n}0"'),
    # changelog.d fragments (agentsmith-tools/maintainer-agent#321). Each one removes or flips a guard of the reader.
    ("R-frag-skip-read", R, "| grep -v '^## \\[')\"; release_read_fragments\n", "| grep -v '^## \\[')\"\n"),
    ("R-frag-readme", R, '[ "$name" = README.md ] && continue', '[ "$name" = NOPE.md ] && continue'),
    ("R-frag-readme-any-case", R, '[ "$name" = README.md ] && continue', '[ "${name,,}" = readme.md ] && continue'),
    ("R-frag-none", R, 'case "${rest#"$lead"}" in none:*) continue ;; esac', 'case "${rest#"$lead"}" in none:*) : ;; esac'),
    ("R-frag-none-after-blank", R, 'lead="${rest%%[![:space:]]*}"', 'lead=""'),
    ("R-frag-unknown", R, "                continue ;;\n        esac\n        lead=", "                : ;;\n        esac\n        lead="),
    ("R-frag-unreadable-absent", R, "            frag_bad=$((frag_bad + 1))\n            frag_notes+=\"${frag_notes:+$'\\n'}could not read: changelog.d/$name\"\n            continue", "            continue"),
    ("R-frag-not-a-file", R, '[ ! -f "$f" ] || ! { content=', '! { content='),
    ("R-frag-unlistable", R, "    if [ ! -r changelog.d ]; then", "    if false; then"),
    ("R-frag-status-path", R, "        git status --porcelain CHANGELOG.md changelog.d", "        git status --porcelain CHANGELOG.md"),
    ("R-frag-dir-is-a-file", R, "    [ -d changelog.d ] || return 0\n    local line\n", "    [ -e changelog.d ] || return 0\n    local line\n"),
    ("R-frag-line-always", R, "    [ -d changelog.d ] || return 0\n    local line\n", "    local line\n"),
    ("R-frag-dotglob", R, "shopt -s dotglob nullglob", "shopt -s nullglob"),
    ("R-frag-all-extensions", R, "for f in changelog.d/*.md; do", "for f in changelog.d/*; do"),
    ("R-frag-rstrip", R, 'first="${first%"${first##*[![:space:]]}"}"', ":"),
    ("R-frag-section-case", R, "Added|Changed|Fixed|Security) ;;", "Added|Changed|Fixed|Security|security) ;;"),
    ("R-frag-heading", R, 'unrel+=$\'\\n\'"### $first"$\'\\n\'"$rest"', 'unrel+=$\'\\n\'"$rest"'),
    ("R-frag-body", R, 'unrel+=$\'\\n\'"### $first"$\'\\n\'"$rest"', 'unrel+=$\'\\n\'"### $first"'),
    ("R-frag-read-count", R, "frag_read=$((frag_read + 1))", ":"),
    ("R-frag-plain-name", R, 'name="${name//[^A-Za-z0-9 ._\\/+@=,:#()-]/?}"', 'name="$name"'),
    ("R-frag-cut", R, 'if [ "${#shown}" -gt 40 ]; then shown="${shown:0:40}..."; fi', ":"),
    ("R-frag-warn-partial", R, '    [ "$frag_bad" -gt 0 ] || return 0\n', "    return 0\n"),
]


def sha(p): return hashlib.sha256(open(p, "rb").read()).hexdigest()

def fresh(work):
    shutil.rmtree(work, ignore_errors=True)
    for d in ("bin", "lib", "tests"):
        shutil.copytree(os.path.join(ROOT, d), os.path.join(work, d), symlinks=True)
    for base, _, fs in os.walk(work):
        for f in fs: os.utime(os.path.join(base, f))

def run(work, files):
    env = {k: v for k, v in os.environ.items() if k != "MX_TREE"}
    try:
        cp = subprocess.run(["bash", work + "/tests/run-characterization.sh"] + files, capture_output=True, text=True, env=env, timeout=CAP_SECONDS,
                            preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_AS, (CAP_BYTES, CAP_BYTES)))
    except subprocess.TimeoutExpired:
        return "CAP", ["timeout after %d s" % CAP_SECONDS]
    if re.search(r"Cannot allocate memory|MemoryError", cp.stdout + cp.stderr):
        return "CAP", ["address space cap of %d bytes" % CAP_BYTES]
    m = re.findall(r"^(\d+) cases, (\d+) passed, (\d+) failed", cp.stdout, re.M)
    fails = [l[6:] for l in cp.stdout.splitlines() if l.startswith("FAIL  ")]
    return (tuple(map(int, m[-1])) if m else None), fails

def main():
    want = sys.argv[1:]
    before = {p: sha(os.path.join(ROOT, p)) for p in (D, R)}
    tmp = tempfile.mkdtemp(prefix="mut-")
    work = os.path.join(tmp, "w")
    bad = 0
    capped = 0
    print("%-26s %-22s %s" % ("mutant", "file:line", "result (first red case)"))
    for mid, prog, old, new in MUTANTS:
        if want and mid not in want: continue
        fresh(work)
        p = os.path.join(work, prog); s = open(p).read()
        assert s.count(old) == 1, mid + ": old text occurs %d times" % s.count(old)
        line = s[:s.index(old)].count("\n") + 1
        open(p, "w").write(s.replace(old, new))
        assert new in open(p).read() and open(p).read() != s, mid + ": mutation did not land"
        assert subprocess.run(["bash", "-n", p]).returncode == 0, mid + ": does not parse"
        res, fails = run(work, ["repo-release.sh"] if mid.startswith("R-frag-") else DOC if prog == D else REP)
        if res == "CAP":
            capped += 1
            print("%-26s %-22s CAP (%s)" % (mid, "%s:%d" % (prog.split("/")[-1], line), fails[0]))
            continue
        caught = bool(res) and res[2] > 0
        if not caught: bad += 1
        print("%-26s %-22s %s" % (mid, "%s:%d" % (prog.split("/")[-1], line), ("CAUGHT (%d red) %s" % (res[2], fails[0][:70])) if caught else "SURVIVED"))
    for prog, files in ((D, DOC), (R, REP)):
        for code in (0, 1):
            if want: continue
            fresh(work)
            p = os.path.join(work, prog); open(p, "w").write("#!/usr/bin/env bash\nexit %d\n" % code)
            res, fails = run(work, files)
            if res == "CAP":
                capped += 1
                print("do-nothing %-22s exit %d: CAP (%s)" % (prog.split("/")[-1], code, fails[0]))
                continue
            if res and res[1] > 0: bad += 1
            print("do-nothing %-22s exit %d: %s cases pass" % (prog.split("/")[-1], code, res[1] if res else "?"))
    after = {p: sha(os.path.join(ROOT, p)) for p in (D, R)}
    print("checkout programs unchanged:", before == after)
    print("runs that hit a cap (neither caught nor survived):", capped)
    shutil.rmtree(tmp, ignore_errors=True)
    return 1 if (bad or capped or before != after) else 0

if __name__ == "__main__":
    sys.exit(main())
