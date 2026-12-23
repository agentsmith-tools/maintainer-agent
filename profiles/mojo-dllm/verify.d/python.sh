# shellcheck shell=bash
# Python suite for dllm-labs/mojo-dllm: pytest over tests/python, with the three
# dependency groups CI installs for those tests (test, fixtures, lint). CI runs
# them in two steps, `pytest tests/python` with the test group and
# scripts/run_extra_group_tests.sh with all three; one run with all three runs
# both, and the files that skip without numpy, gguf or PyYAML run instead.
#
# Until this existed a pull request touching the launcher, the bench harness or
# a script could earn no receipt (issue #332).

# pyproject.toml, uv.lock, mojo-dllm.lock and .python-version are never claimed.
# The image holds main's lock, so a receipt for a change to one would be about
# packages the pull request does not ship. PROD_GLOBS lists two of them and a
# path no suite claims refuses, so leaving them out is what refuses the change.
#
# The rest is what a full run opens, imports or executes, measured with strace
# over 2139 passing tests. Left out because that run never reaches them:
# scripts/check_weights.py (ci-local's tests hand it to a stub uv),
# gen_brand.py and gen_unicode_tables.py (nothing opens them), the DG reference
# sources (their tests skip without DG_REF and DG_MATMUL, and the build test
# hands them to a stub c++), and the one-off script under bench/results/.
suite_covers() {  # $1 = a path from the pull request
    case "$1" in
        tests/python/*|launcher/*|mojo-dllm) return 0 ;;
        # Compiled with the real c++ against tests/python/stubs and run.
        tools/ref/llada_ref.cpp) return 0 ;;
        scripts/check_weights.py|scripts/gen_brand.py|scripts/gen_unicode_tables.py) return 1 ;;
        # Every script under scripts/ is a direct child; the tests run each .sh.
        scripts/*.py|scripts/*.sh)
            case "${1#scripts/}" in */*) return 1 ;; esac
            return 0 ;;
        bench/engines/*.py) return 0 ;;
        bench/*.py)
            case "${1#bench/}" in */*) return 1 ;; esac
            return 0 ;;
    esac
    return 1
}

# python 3.13 (.python-version), uv at CI's pin, and the three groups installed
# from main's uv.lock at the commit python.Containerfile names. Built from
# python.Containerfile beside this file; maintainer-doctor prints the build
# when the image is missing.
suite_image() { printf 'localhost/mojo-verify-python:1'; }

# kill and time are dash builtins, so `command -v kill` answers yes in an image
# without procps, and the tests look the binaries up by path (/usr/bin/time in
# bench/run_bench.py, shutil.which("kill") in test_bench_quiet.py). The probe is
# given the paths. g++ builds tools/ref/llada_ref.cpp against the llama stub;
# git builds fixture repositories; uv compares the tree's lock with the image's.
suite_needs() { printf 'bash python3 pytest git uv g++ timeout /usr/bin/kill /usr/bin/time'; }

# What `maintainer repair-images` runs in a fresh build before the live tag moves to it.
suite_smoke() { printf 'test -r /opt/mojo-verify/lock/uv.lock'; }

# One glob per shape suite_covers claims. `mojo-dllm` is the extensionless
# launcher script; tools/ref and the llama stub are C++.
suite_mutate_glob() { printf '%s\n' '*.py' '*.sh' 'mojo-dllm' '*.cpp' '*.h' '*.txt'; }

# The tests write fixture trees under /tmp. 256m filled on the first measured
# run (461 `No space left on device` errors), and a full run left 550 MB there
# at its end, so the tmpfs is larger, and the memory with it: tmpfs pages count
# against the container's limit.
suite_tmpfs() { printf '2g'; }
suite_memory() { printf '4g'; }

# Not uid 0, as in the other suites: several tests skip as root, and the allowed
# skips name those reasons. PYTHONDONTWRITEBYTECODE keeps the clean run from
# leaving bytecode beside the sources the mutation then edits.
suite_podman_args() {  # $1 = the container runtime
    printf '%s\n' -e HOME=/tmp -e PYTHONDONTWRITEBYTECODE=1
    case "${1:-podman}" in
        *podman*) printf '%s\n' --userns=keep-id ;;
        *)        printf '%s\n' --user "$(id -u):$(id -g)" ;;
    esac
}

# $1 = the filter: tests/python, a file under it, or file::test. The gate's
# charset lets a space and a dash through, so `x.py -p no:skip_policy` would reach
# pytest as an option; anything but one test path becomes a command that prints
# the rule and exits 64.
suite_command() {  # $1 = the test path
    local bad=0
    case "$1" in
        tests/python|tests/python/*) ;;
        *) bad=1 ;;
    esac
    case "$1" in *[!A-Za-z0-9_./:]*|*..*|*/|*//*) bad=1 ;; esac
    if [ "$bad" = 1 ]; then
        printf '%s\n' "printf 'python suite: the filter must be tests/python, a file under it, or file::test\\n' >&2; exit 64"
        return 0
    fi
    cat <<'SH'
set -u
v="${MOJO_VERIFY_HOME:-/opt/mojo-verify}"
# The image holds python 3.13 and main's lock at the commit its recipe names. A
# tree that asks for another python or pins other packages would be judged by an
# environment it does not use.
have="$(python3 -c 'import sys; print("%d.%d" % sys.version_info[:2])')"
want="$(tr -d '[:space:]' < .python-version 2>/dev/null)"
if [ "$want" != "$have" ]; then
    echo "python suite: required tool is missing: .python-version asks for python ${want:-nothing}, and this image runs $have."
    exit 1
fi
if ! uv export --frozen --offline --no-header --no-emit-project --only-group test --only-group fixtures --only-group lint > /tmp/mojo-verify.req 2>/tmp/mojo-verify.err; then
    cat /tmp/mojo-verify.err
    echo "python suite: required tool is missing: uv could not read this tree's lock, so nothing says the image holds its packages."
    exit 1
fi
if ! cmp -s /tmp/mojo-verify.req "$v/python.requirements"; then
    echo "python suite: required tool is missing: this image holds the packages uv.lock pinned at $(cat "$v/commit" 2>/dev/null), and this tree's uv.lock pins others. Move the pin in profiles/mojo-dllm/verify.d/python.Containerfile to main's lock and rebuild."
    exit 1
fi
SH
    printf "exec pytest -q -p no:cacheprovider '%s'\n" "$1"
}

# The count is the passed figure of pytest's closing summary line. A run where
# everything skipped, or that collected nothing, counts 0 and gets no receipt.
suite_ran() {  # $1 = the clean log
    awk '/ in [0-9.]+s/ && /^[= ]*[0-9]+ [a-z]/ { line = $0 }
         END { n = split(line, f, /[ ,]+/)
               for (i = 1; i < n; i++) if (f[i + 1] == "passed") { print f[i] + 0; exit }
               print 0 }' "$1" 2>/dev/null || printf '0'
}
