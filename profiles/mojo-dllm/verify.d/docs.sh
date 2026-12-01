# shellcheck shell=bash
# Docs suite for dllm-labs/mojo-dllm: markdownlint over the globs CI lints, at the
# version CI installs, and scripts/bench_table.py --check, which holds every
# benchmark table in the prose to the evidence files it is rendered from.
#
# Until this existed the profile had one suite, shell.sh, and a pull request that
# changed only prose could earn no receipt (issue #332). A mutation to a covered
# .md has to turn markdownlint or the table check red; one that does neither gets
# THE GUARD DOES NOT BITE, which is the honest answer for prose no check reads.

suite_covers() {  # $1 = a path from the pull request
    local rest
    case "$1" in
        # CI: markdownlint-cli2 "*.md" "docs/**/*.md" "assets/*.md" ".github/*.md".
        # docs/ at any depth; the other three one level only, so bench/MOE.md and
        # .github/ISSUE_TEMPLATE/*.md, which CI never lints, are not claimed.
        docs/*.md) return 0 ;;
        *.md)
            case "$1" in
                assets/*)  rest="${1#assets/}" ;;
                .github/*) rest="${1#.github/}" ;;
                *)         rest="$1" ;;
            esac
            case "$rest" in */*) return 1 ;; esac
            return 0 ;;
        # markdownlint reads its rules from here.
        .markdownlint.json) return 0 ;;
        # bench_table.py --check renders these into the tables of the README and
        # of the benchmarks and correctness pages, and compares. Its globs are
        # not recursive, and bench/eval holds the run files too, which it never
        # opens.
        bench/results/*.json|bench/parity/*.json|bench/quality/*.json|bench/eval/*-vs-*.json)
            rest="${1#bench/*/}"
            case "$rest" in */*) return 1 ;; esac
            return 0 ;;
        scripts/bench_table.py|bench/parity_schema.py) return 0 ;;
    esac
    return 1
}

# node 22 is what CI's setup-node installs, trixie carries python 3.13 for
# bench_table.py (CI runs it under .python-version, 3.13), and the recipe
# installs markdownlint-cli2 at CI's pin. Built from docs.Containerfile beside
# this file; maintainer-doctor prints the build when the image is missing.
suite_image() { printf 'localhost/mojo-verify-docs:1'; }

# grep reads CI's pin out of the tree before anything runs.
suite_needs() { printf 'bash node markdownlint-cli2 python3 grep'; }

suite_mutate_glob() { printf '%s\n' '*.md' '*.json' '*.py'; }

# Same posture as the other suites: not uid 0. Under rootless podman uid 0 is
# the host user already, and --userns=keep-id keeps the extracted tree readable.
suite_podman_args() {  # $1 = the container runtime
    printf '%s\n' -e HOME=/tmp -e PYTHONDONTWRITEBYTECODE=1
    case "${1:-podman}" in
        *podman*) printf '%s\n' --userns=keep-id ;;
        *)        printf '%s\n' --user "$(id -u):$(id -g)" ;;
    esac
}

# The filter is not used: both checks read the whole tree, as in CI.
#
# Before either check, the tree's own CI has to install the markdownlint this
# image carries and lint the globs this command lints. A recipe that fell behind
# CI would otherwise judge the prose by rules CI no longer applies. The refusal
# says `required tool is missing`, a shape maintainer-merge reads as its own
# environment, so the contributor is not reported as failing a test.
suite_command() {
    cat <<'SH'
set -u
v="${MOJO_VERIFY_HOME:-/opt/mojo-verify}"
ver="$(cat "$v/markdownlint-cli2" 2>/dev/null)"
ci=.github/workflows/ci.yml
pin="$(grep -oE 'markdownlint-cli2@[0-9][0-9.]*' "$ci" 2>/dev/null | head -1)"
globs='markdownlint-cli2 "*.md" "docs/**/*.md" "assets/*.md" ".github/*.md" "#node_modules"'
if [ -z "$ver" ] || [ "$pin" != "markdownlint-cli2@$ver" ]; then
    echo "docs suite: required tool is missing: this image carries markdownlint-cli2 ${ver:-of no recorded version}, and $ci installs ${pin:-none}. Move the pin in profiles/mojo-dllm/verify.d/docs.Containerfile and rebuild."
    exit 1
fi
if ! grep -qF "run: $globs" "$ci"; then
    echo "docs suite: required tool is missing: $ci no longer runs $globs, so this suite would lint other files than CI does. Change profiles/mojo-dllm/verify.d/docs.sh to match."
    exit 1
fi
markdownlint-cli2 "*.md" "docs/**/*.md" "assets/*.md" ".github/*.md" "#node_modules" || exit 1
exec python3 scripts/bench_table.py --check
SH
}

# markdownlint-cli2 prints `Linting: N files`, measured in the image. None read
# means the globs matched nothing, which is a vacuous pass, and gets no receipt.
suite_ran() {  # $1 = the clean log
    local n; n="$(sed -n 's/^Linting: \([0-9][0-9]*\) files\{0,1\}$/\1/p' "$1" 2>/dev/null | tail -1)"
    printf '%s' "${n:-0}"
}
