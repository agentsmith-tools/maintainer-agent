# shellcheck shell=bash
# This project's own suite, in a container.
#
# The magent profile had no verify.d at all, so the merge gate could not verify
# a single pull request against the repository that contains the merge gate. It
# was found by trying: "no suite in .../verify.d covers every changed path".

suite_covers() {
    case "$1" in
        *.sh|bin/*|lib/*|tests/*|evals/*|scripts/*|.githooks/*|profiles/*) return 0 ;;
    esac
    return 1
}

# python:3.12, not -slim: the suite builds real git fixtures to test the
# production-diff rule, and the slim image has no git. Measured, not assumed --
# the first attempt used -slim and eight cases failed on missing binaries.
suite_image() { printf 'docker.io/library/python:3.12'; }

# The suite runs run.sh, which refuses to start below MIN_FREE_GIB (10) free on /tmp. The
# container's /tmp is this tmpfs, so the default 256m failed 38 cases on the floor alone
# (issue #393). 16g leaves room for the floor and the fixtures above it.
suite_tmpfs() { printf '16g'; }

# What that image has to contain. maintainer-doctor runs the image and checks
# each of these resolves, because nothing else ties the image to what the suite
# runs inside it. sysknife's shell suite sat in bash:5 with no python3; when
# sysknife#386 made a test drive a python script the clean run began failing,
# no receipt was earnable, and the merge gate reported it as the pull request
# failing its own test rather than as itself being broken.
#
# run-tests.sh is bash, drives python for the JSON walls, and builds real
# git repositories for the prune and release-check cases.
suite_needs() { printf 'bash python3 git'; }

# apply_mutation runs `find -name "<glob>"`, so each of these matches a
# BASENAME rather than a path. This was '*.sh' alone while suite_covers claimed
# bin/, lib/, scripts/ and profiles/, and every command in this repository lives
# in bin/ with no extension: a pull request touching one passed the coverage
# check and then mutated nothing, so no receipt was reachable for the whole
# class. The list below is checked against suite_covers by the offline suite,
# over this repository's own tracked files.
suite_mutate_glob() { printf '%s\n' '*.sh' '*.py' 'maintainer*' '*.json' '*.env' '*.md'; }

# Copied out of the read-only mount first. The suite writes fixtures next to
# itself, and /repo is mounted ro.
suite_command() { printf 'cp -r /repo /tmp/w && cd /tmp/w && ./tests/run-tests.sh\n'; }

# The suite prints its own count. A skip is not a pass here either: a run that
# skipped everything would report "0 passed" and get no receipt.
suite_ran() {  # $1 = the clean log
    local n; n="$(sed -n 's/^ *\([0-9]\+\) passed.*/\1/p' "$1" | tail -1)"
    printf '%s' "${n:-0}"
}

# The suite copies itself to /tmp/w and drives run.sh, which stops below MIN_FREE_GIB (10)
# free on the state directory. The default 256m tmpfs sat under that floor, so 38 cases
# failed in every clean run and no pull request earned a receipt (#393). tmpfs is a cap, not
# a reservation: the suite's real peak is a few hundred MB. Suite 05 checks this stays above
# the floor in lib/defaults.env.
suite_tmpfs() { printf '16g'; }
