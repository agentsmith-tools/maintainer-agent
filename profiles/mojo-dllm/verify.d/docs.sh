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
        # .markdownlint.json is not claimed: the run lints with main's copy and
        # refuses a tree whose copy differs, so a change to it cannot be proved.
        #
        # bench_table.py --check renders these into the tables of the README and
        # of the benchmarks and correctness pages, and compares. Its globs are
        # not recursive, and bench/eval holds the run files too, which it never
        # opens. Every evidence file on main starts with its date, and the claim
        # and the mutate glob both ask for a leading digit, so a mutation aimed
        # at *.json never reaches .markdownlint.json and trips that refusal,
        # which would read as the guard biting.
        bench/results/[0-9]*.json|bench/parity/[0-9]*.json|bench/quality/[0-9]*.json|bench/eval/[0-9]*-vs-*.json)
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

# grep reads CI's pin out of the tree before anything runs; find and sha256sum
# look for markdownlint configuration in it.
suite_needs() { printf 'bash node markdownlint-cli2 python3 grep sed find sha256sum'; }

suite_mutate_glob() { printf '%s\n' '*.md' '[0-9]*.json' '*.py'; }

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
#
# markdownlint-cli2 reads a configuration file from every directory it lints.
# It imports the .cjs and .mjs forms, and any customRules, markdownItPlugins or
# outputFormatters module a form names, so a configuration in the tree is code
# the contributor wrote. --config hands it main's rules, baked into the image
# from a pinned commit, but it still reads the tree's files beside that:
# measured with this image, a .markdownlint-cli2.cjs at the root and one in
# docs/ each ran under --config, and a root .markdownlint.json still turned a
# rule off. So the run refuses, before markdownlint starts, a tree holding any
# file named like a markdownlint configuration other than the root
# .markdownlint.json, and refuses that one unless it is main's copy byte for
# byte. The first refusal names the file and is the tree's fault; the second
# means the image fell behind main's rules, and says so in the environment's
# shape.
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
if ! found="$(find . -name '*.markdownlint*' ! -path ./.markdownlint.json -print)"; then
    echo "docs suite: could not list the tree to look for markdownlint configuration, so it will not run markdownlint on it."
    exit 1
fi
if [ -n "$found" ]; then
    echo "docs suite: refused: the tree carries markdownlint configuration that main does not:"
    printf '%s\n' "$found" | sed 's|^\./|  |'
    echo "markdownlint-cli2 would load it beside the rules in this image, and a .cjs or .mjs configuration, or a module one names, is code. This suite lints with main's configuration only."
    exit 1
fi
if ! want="$(sha256sum < "$v/markdownlint.json")"; then
    echo "docs suite: required tool is missing: $v/markdownlint.json, main's markdownlint rules, is not in this image. Rebuild it from profiles/mojo-dllm/verify.d/docs.Containerfile."
    exit 1
fi
if [ "$(sha256sum < .markdownlint.json)" != "$want" ]; then
    echo "docs suite: required tool is missing: this image lints with main's .markdownlint.json from the commit in profiles/mojo-dllm/verify.d/docs.Containerfile, and the tree's .markdownlint.json is not that file. Move MOJO_DLLM_COMMIT and the checksum to main's newer copy and rebuild."
    exit 1
fi
markdownlint-cli2 --config "$v/.markdownlint-cli2.jsonc" "*.md" "docs/**/*.md" "assets/*.md" ".github/*.md" "#node_modules" || exit 1
exec python3 scripts/bench_table.py --check
SH
}

# markdownlint-cli2 prints `Linting: N files`, measured in the image. None read
# means the globs matched nothing, which is a vacuous pass, and gets no receipt.
suite_ran() {  # $1 = the clean log
    local n; n="$(sed -n 's/^Linting: \([0-9][0-9]*\) files\{0,1\}$/\1/p' "$1" 2>/dev/null | tail -1)"
    printf '%s' "${n:-0}"
}
