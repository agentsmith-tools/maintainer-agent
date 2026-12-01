# shellcheck shell=bash
# Mojo suite for dllm-labs/mojo-dllm: CI's mojo job on the CPU. The format check,
# the -Werror build of the binary and scripts/run-tests.sh, which builds and runs
# every tests/test_*.mojo and holds each file's count to tests/test-counts.txt.
#
# The filter names one of those test files, and the two runs differ on purpose.
# The unmutated run is the whole of CI's three steps. The mutated run is the named
# test alone, built and run. A sed that only moves layout fails `mojo format`, and
# one that adds an unused name to a file the test never imports fails the -Werror
# build; under the unmutated command either would fail the mutated run and read
# as the guard biting. maintainer-merge seeds a git index over the extracted tree
# before the clean run, so the tree differs from its index exactly when the
# mutation has been applied, and that is how the command tells the two apart.
#
# What this cannot see: the GPU. The build compiles the kernels for sm_80 and no
# CPU test executes them, so src/mojo_dllm/gpu/ and tests/gpu/ are not claimed. A
# pull request that changes them gets no receipt on this laptop, and the refusal
# says no suite covers the path. CI's other mojo steps (check_build_id.sh,
# check_no_gpu.sh, check_visual.sh, check_env.sh, the GPU suite's build) are not
# run here either.

suite_covers() {  # $1 = a path from the pull request
    case "$1" in
        # GPU kernels and the GPU model: compiled by the build, executed by no
        # CPU test.
        src/mojo_dllm/gpu/*) return 1 ;;
        # Everything else under src/ is compiled into a test. tests/test_cli.mojo
        # and tests/test_visual.mojo import src/main.mojo itself.
        src/*) return 0 ;;
        # The test files run-tests.sh globs (tests/test_*.mojo, not tests/gpu/),
        # the pins it compares, and the fixtures the tests open.
        tests/test_*.mojo)
            case "${1#tests/}" in */*) return 1 ;; esac
            return 0 ;;
        tests/test-count.txt|tests/test-counts.txt|tests/fixtures/*) return 0 ;;
    esac
    return 1
}

# The toolchain is installed from main's uv.lock at the commit mojo.Containerfile
# names, never from the pull request's lock, and the command below refuses a tree
# whose lock pins anything else. Built from mojo.Containerfile beside this file;
# maintainer-doctor prints the build when the image is missing.
suite_image() { printf 'localhost/mojo-verify:1'; }

# mojo builds and formats; it links through the system C compiler, so cc too. uv
# compares the tree's lock with the image's; git asks which run this is and gives
# check_format.sh its file list.
suite_needs() { printf 'bash git mojo uv cc'; }

suite_mutate_glob() { printf '%s\n' '*.mojo'; }

# Measured over one whole unmutated run of main at 4 CPUs, with a python suite
# running in another container beside it: format 13 s, build 79 s, the 675 CPU
# tests 730 s, a peak of 1.06 GB (the container's memory.peak) and 79 MB left
# in /tmp. The default 2g would hold that peak with little room for a larger
# test file. The 822 s are under half the 1800 s timeout at 4 CPUs, and the
# default 2 was not measured. The compiler's cache is under /tmp and the build
# directory is in the tree.
suite_memory() { printf '3g'; }
suite_cpus() { printf '4'; }
suite_tmpfs() { printf '1g'; }

suite_podman_args() {  # $1 = the container runtime
    printf '%s\n' -e HOME=/tmp -e XDG_CACHE_HOME=/tmp/.cache
    case "${1:-podman}" in
        *podman*) printf '%s\n' --userns=keep-id ;;
        *)        printf '%s\n' --user "$(id -u):$(id -g)" ;;
    esac
}

# $1 = the filter: one tests/test_<name>.mojo. Anything else becomes a command
# that prints the rule and exits 64, so the clean run fails and says why; the
# name reaches the command only after it has been shown to hold [a-z0-9_].
suite_command() {  # $1 = the test file
    case "$1" in
        tests/test_*.mojo) ;;
        *) printf '%s\n' "printf 'mojo suite: the filter must name one tests/test_<name>.mojo file\\n' >&2; exit 64"; return 0 ;;
    esac
    local name="${1#tests/}"; name="${name%.mojo}"
    case "$name" in
        test_*[!a-z0-9_]*|test_)
            printf '%s\n' "printf 'mojo suite: the filter must name one tests/test_<name>.mojo file\\n' >&2; exit 64"; return 0 ;;
    esac
    printf "f='tests/%s.mojo'; n='%s'\n" "$name" "$name"
    cat <<'SH'
set -u
v="${MOJO_VERIFY_HOME:-/opt/mojo-verify}"
# The image holds main's lock at the commit its recipe names. A tree that pins
# anything else would be judged by a toolchain it does not use.
if ! uv export --frozen --offline --no-header --no-emit-project > /tmp/mojo-verify.req 2>/tmp/mojo-verify.err; then
    cat /tmp/mojo-verify.err
    echo "mojo suite: required tool is missing: uv could not read this tree's lock, so nothing says the image holds its toolchain."
    exit 1
fi
if ! cmp -s /tmp/mojo-verify.req "$v/mojo.requirements"; then
    echo "mojo suite: required tool is missing: this image holds the toolchain uv.lock pinned at $(cat "$v/commit" 2>/dev/null), and this tree's uv.lock pins another. Move the pin in profiles/mojo-dllm/verify.d/mojo.Containerfile to main's lock and rebuild."
    exit 1
fi
if [ ! -f "$f" ]; then
    echo "mojo suite: $f is not in this tree, so there is no test to prove."
    exit 1
fi
git diff --quiet 2>/dev/null
d=$?
case "$d" in
    0)
        echo "mojo suite: the tree matches its index, so this is the unmutated run: format check, -Werror build, every CPU test."
        bash scripts/check_format.sh || exit 1
        bash scripts/build.sh || exit 1
        exec bash scripts/run-tests.sh ;;
    1)
        echo "mojo suite: the tree differs from its index, so this is the mutated run: $f alone, so that only a test can fail it."
        bash scripts/build.sh "$f" "build/tests/$n" || exit 1
        out="$("build/tests/$n" 2>&1)"
        rc=$?
        printf '%s\n' "$out"
        [ "$rc" -eq 0 ] || exit "$rc"
        failed="$(printf '%s\n' "$out" | grep -E '^Summary' | tail -1 | sed -n 's/.* \([0-9][0-9]*\) failed .*/\1/p')"
        [ "${failed:-1}" = 0 ] || exit 1
        exit 0 ;;
    *)
        echo "mojo suite: git could not compare the tree with its index (exit $d), so this run cannot tell whether the mutation is applied."
        exit 1 ;;
esac
SH
}

# scripts/run-tests.sh ends a passing run with `OK: N tests passed (pinned N)`.
# A log without that line ran nothing this suite can count.
suite_ran() {  # $1 = the clean log
    local n; n="$(sed -n 's/^OK: \([0-9][0-9]*\) tests passed.*/\1/p' "$1" 2>/dev/null | tail -1)"
    printf '%s' "${n:-0}"
}
