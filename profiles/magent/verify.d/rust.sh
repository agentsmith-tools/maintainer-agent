# shellcheck shell=bash
# Rust suite for the magent profile: the Cargo workspace under rust/, run the way CI runs its tests
# (`cargo test --workspace --locked`), in a container with no network.
#
# Why it exists. profiles/magent/verify.d held three suites and none claimed rust/, so a pull request
# that changed only Rust code could not earn a receipt: `maintainer-merge verify` answered "no single
# suite covers every changed path" and the pull request waited for a person, even when it touched no
# CODEOWNERS path (#400; #396 changed four files under rust/crates/mx-install/ and #390, #302 and #301
# were merged by hand for the same reason). profiles/sysknife/verify.d/rust.sh is the model.
#
# What a receipt from this suite proves: the named test passes on the tree, and fails when the sed
# expression has rewritten the Rust source. It does not run scripts/rust-gate.sh and says nothing about
# what that script checks beyond the tests: rustfmt, clippy with -D warnings, the process-spawn probe,
# the interop run, the compile-fail examples and the tree copy without the bash programs. CI runs all
# of them on every pull request. This suite stays inside the receipt's question, one test and one
# mutation: a mutation that adds a clippy warning or moves a line break must not read as a bite, and
# every step of that script but the test run would make it.
#
# Known limit, shared with the sysknife suite: the mutated run is red when the mutated tree does not
# compile as well as when a test fails, and the gate counts either as a bite. The receipt records the
# first failing line of the mutated run in `observed_failure`, so a reviewer sees an `error[E...]`
# there and not an assertion.

# What the clean run exercises, and the files it does not.
#
# Not claimed, because `cargo test` never reads them:
#   - the prose and the lint and format settings: README.md belongs to the docs suite, and clippy.toml
#     and rustfmt.toml are read by clippy and rustfmt, which the receipt's question leaves out;
#   - rust/scripts/*: the tree assembler and the compile-fail check are run by CI and by
#     scripts/rust-gate.sh, not by a test;
#   - the scripts beside the tests (differential.sh, blackbox.sh, signals.sh, interop.sh, the python
#     drivers and mutation tables): they compare the Rust programs with the bash ones and are run by
#     hand and by CI, never by `cargo test`.
# Everything else under rust/ is compiled into a test or opened by one: the sources, the test files, the
# crate manifests, Cargo.lock and the golden and fixture files the tests read.
suite_covers() {  # $1 = a path from the pull request
    case "$1" in
        rust/README.md|rust/.gitignore|rust/clippy.toml|rust/rustfmt.toml) return 1 ;;
        rust/scripts/*) return 1 ;;
        rust/crates/*/tests/*.sh|rust/crates/*/tests/*.py) return 1 ;;
        rust/*) return 0 ;;
    esac
    return 1
}

# Built here, never pulled: a Rust toolchain at the version rust/Cargo.toml names, plus the programs the
# workspace's tests need (rust.Containerfile says which and why). maintainer-doctor prints the build when
# the image is missing and compares the recipe's fingerprint with the one stamped on the image.
suite_image() { printf 'localhost/magent-verify-rust:1'; }

# What that image has to contain. maintainer-doctor runs the image and checks each of these resolves,
# because nothing else ties the image to what the suite runs inside it. The tests build real git
# repositories, drive python3 helpers, take flock and run bash, and mx-ports signals a process group by
# running /bin/kill or /usr/bin/kill, and mx-run asks the timer for its delay only when systemctl is on
# PATH. The kill path is what the probe has to find: `kill` is also a builtin of the image's shell, so
# `command -v kill` answers yes in an image with no kill program.
suite_needs() { printf 'bash cargo rustc git python3 flock systemctl /usr/bin/kill'; }

# Files the sed mutation is applied to inside the extracted tree.
suite_mutate_glob() { printf '*.rs'; }

# Measured on 2026-12-14, one clean run of the whole workspace in this image with the gate's own flags
# (two CPUs, the default 256m /tmp, no network, read-only root): 3001 tests passed in 206 s, and the
# container's memory.peak read 3.84 GB. That figure counts page cache from the target directory, which
# the kernel reclaims, so it is an upper bound on what rustc held. 6g keeps four jobs (about a gigabyte
# each while linking) clear of the cap and of reclaim stalls. The default /tmp was enough.
suite_memory() { printf '6g'; }
suite_jobs() { printf '4'; }

# Extra container arguments, one per line. $2 is the scratch directory the gate hands over, outside the
# extracted tree: cargo's home lives there, so what the fetch downloads is what the offline run reads,
# and the host's ~/.cargo is never mounted, so a registry token or a config file on this machine is not
# readable by the pull request's tests. The scratch dies with the verify.
#
# CARGO_BUILD_JOBS is bounded on purpose, for the reason profiles/sysknife/verify.d/rust.sh gives: one
# rustc per core on a laptop takes the machine into swap. MAINTAINER_CARGO_JOBS overrides it for one run.
suite_podman_args() {  # $1 = the container runtime, $2 = the scratch directory
    local scratch="${2:-}"
    if [ -n "$scratch" ]; then
        mkdir -p "$scratch/cargo-home"
        printf '%s\n' -v "$scratch/cargo-home:/cargo:z"
    fi
    printf '%s\n' -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/repo/.container-target \
        -e CARGO_NET_OFFLINE=true -e HOME=/tmp \
        -e "CARGO_BUILD_JOBS=${MAINTAINER_CARGO_JOBS:-$(suite_jobs)}"
}

# The offline run needs every crate the lockfile names, and the container it runs in has no network.
# `cargo fetch` downloads them into cargo's home first and compiles nothing, so no build script of the
# pull request runs while the container has a network. --locked refuses to resolve anything the
# committed lockfile does not already pin. CARGO_NET_OFFLINE is overridden here and only here; the run
# that executes the tests still has --network=none.
suite_prefetch_command() { printf 'cd rust && CARGO_NET_OFFLINE=false cargo fetch --locked\n'; }

# Runs on the host, before the fetch container is given a network.
#
# The property to hold is that the fetch can reach crates.io and nothing else, and two things in the
# tree decide that. Cargo.lock lists every source a fetch can reach: a pull request that adds a git
# dependency or an alternate registry would point a networked container at a host of its choosing. And
# cargo reads `.cargo/config.toml` (and the older `.cargo/config`) from the working directory upward:
# `[source.crates-io] replace-with` sends every download elsewhere without moving one `source =` line
# of the lockfile, and `--locked` pins the resolution, not the host it is downloaded from (#79 measured
# this against the sysknife suite). So the guard refuses any `.cargo` anywhere in the tree, file,
# directory or link, which costs nothing here: this repository has none. A `rust-toolchain` file gets
# the same refusal, because rustup in the image would act on it while the network is up.
suite_prefetch_guard() {  # $1 = the extracted tree
    local tree="$1" lock="$1/rust/Cargo.lock" found rc srcs offenders="" line
    # Captured first, then inspected: a find that could not read the tree has not looked, and its empty
    # answer is not a clean tree.
    found="$(find "$tree" \( -name .cargo -o -name rust-toolchain -o -name rust-toolchain.toml \) -print 2>&1)"; rc=$?
    if [ "$rc" != 0 ]; then
        printf 'could not search the extracted tree for cargo configuration (find exited %s), so nothing says the fetch is not redirected:\n%s\n' "$rc" "$found"
        return 1
    fi
    if [ -n "$found" ]; then
        printf 'the tree carries cargo configuration that changes what the fetch contacts, and the fetch has network:\n'
        while IFS= read -r line; do printf '  %s\n' "${line#"$tree"/}"; done <<<"$found"
        return 1
    fi
    if [ ! -f "$lock" ]; then
        printf 'no rust/Cargo.lock in the extracted tree, so nothing pins what a fetch would download\n'
        return 1
    fi
    srcs="$(grep -h '^source = ' "$lock" 2>/dev/null | sort -u)"
    while IFS= read -r line; do
        [ -n "$line" ] || continue
        case "$line" in
            'source = "registry+https://github.com/rust-lang/crates.io-index"') ;;
            *) offenders="$offenders  $line"$'\n' ;;
        esac
    done <<<"$srcs"
    if [ -n "$offenders" ]; then
        printf 'the lockfile names a source that is not crates.io, and the fetch has network:\n%s' "$offenders"
        return 1
    fi
    return 0
}

# $1 = the filter the caller passed: one name fragment, as `cargo test` takes it. The gate has already
# held it to letters, digits and _ . : / - and spaces, and a command is spliced from it, so this holds
# it to one word as well, because a second word that starts with a dash would reach the test harness
# as an option (--include-ignored, --skip). Anything else becomes a command that prints the rule and
# exits 64, so the clean run fails and the gate shows the rule in the log tail.
suite_command() {
    case "$1" in
        ''|-*|*[!A-Za-z0-9_.:/-]*)
            printf '%s\n' "printf 'rust suite: the filter must be one test name fragment of letters, digits and _ . : / -, not starting with a dash\\n' >&2; exit 64"
            return 0 ;;
    esac
    cat <<'SH'
set -u
want="$(sed -n 's/^rust-version *= *"\(.*\)"$/\1/p' rust/Cargo.toml | head -n 1)"
have="$(rustc --version | awk '{print $2}')"
# CI installs exactly the version rust/Cargo.toml names. A tree that names another is judged by a
# toolchain it does not use, and the refusal says `required tool is missing`, which the gate reads as its
# own environment, so the contributor is not reported as failing their own test.
if [ -z "$want" ] || [ "$want" != "$have" ]; then
    echo "rust suite: required tool is missing: this image holds rustc ${have:-?} and rust/Cargo.toml names rust-version ${want:-nothing}. Move the version in profiles/magent/verify.d/rust.Containerfile to main's rust-version and rebuild."
    exit 1
fi
SH
    printf "cd rust && cargo test --offline --locked --workspace '%s'\n" "$1"
}

# Print how many tests executed. Anything less than 1 refuses the receipt: a filter that matches
# nothing passes, and `0 passed` is not evidence.
suite_ran() {  # $1 = the clean log
    awk '/^test result:/ { for (i=1;i<=NF;i++) if ($i=="passed;") s+=$(i-1) } END { print s+0 }' "$1"
}
