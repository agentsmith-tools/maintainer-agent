#!/usr/bin/env bash
# Part of the offline suite: the magent rust verify suite (profiles/magent/verify.d/rust.sh), what it claims, the image it
# runs in, the fetch that precedes the offline run and what maintainer-doctor says about the image.
# tests/run-tests.sh sources this file in one shell, after its own preamble and after the parts before it,
# so every helper and variable it reads comes from there. It is sourced, never run on its own, and carries
# a shebang so the shell sweeps pick it up.
#
# Issue #400. profiles/magent/verify.d held three suites (characterization, docs, shell) and none claimed
# rust/, so a pull request that changed only Rust code could not earn a receipt: `maintainer-merge verify`
# refused with "no single suite covers every changed path" and the pull request waited for a person. Nothing
# here runs a container. The image is built on the host that runs the gate, and these cases hold the
# declarations, the commands the suite prints and what maintainer-doctor says about the image, against stubs.

# The parts share one shell. These names are set by the driver or by an earlier part;
# declare only tells the linter they are read here, and assigns and changes nothing.
declare root
declare stub_dir

mr_vd="$root/profiles/magent/verify.d"
mr_scratch="$stub_dir/magent-rust-suite"; rm -rf "$mr_scratch"; mkdir -p "$mr_scratch"

echo "== a pull request that changes only Rust under rust/ has a suite that covers it =="
mr_pick() {  # $1 = a suite name or "", then the changed paths -> the suite pick_suite chooses, or its refusal
    PROFILE_DIR="$root/profiles/magent" MAINTAINER_PROFILE='' \
        bash -c '. "'"$root"'/bin/maintainer-merge"; pick_suite "$@"' _ "$@" 2>&1
}
# #396 changed these four files, none of them a CODEOWNERS path. Before the suite existed the gate answered
# "no single suite ... covers every changed path" for all four, and the pull request waited for a person.
mr_out="$(mr_pick "" rust/crates/mx-install/src/plan.rs)"; mr_rc=$?
check "a diff that touches only rust/crates/mx-install/src/plan.rs picks the rust suite" "$mr_out" rust
check "and that pick is not a refusal" "$mr_rc" 0
mr_out="$(mr_pick "" rust/crates/mx-install/src/plan.rs rust/crates/mx-install/src/probe.rs \
    rust/crates/mx-install/tests/install_flow.rs rust/crates/mx-install/tests/plan.rs)"; mr_rc=$?
check "the four files of #396 pick the rust suite" "$mr_out" rust
check "and that pick is not a refusal either" "$mr_rc" 0

mr_s="$mr_vd/rust.sh"
mr_call() {  # $1 = a suite function, then its arguments -> what it prints; the suite is sourced in a subshell
    local fn="$1"; shift
    # shellcheck disable=SC1090
    ( . "$mr_s" >/dev/null 2>&1; "$fn" "$@" )
}

echo "== the rust suite answers every question the gate asks of a suite =="
[ -f "$mr_s" ] && ok "the magent profile has a rust suite" || bad "profiles/magent/verify.d/rust.sh is missing"
for fn in suite_covers suite_image suite_needs suite_mutate_glob suite_command suite_ran \
          suite_prefetch_command suite_prefetch_guard suite_podman_args; do
    # shellcheck disable=SC1090
    ( . "$mr_s" >/dev/null 2>&1; declare -F "$fn" >/dev/null ) \
        && ok "the magent rust suite defines $fn" \
        || bad "the magent rust suite does not define $fn"
done

echo "== the rust suite claims what its clean run exercises, and nothing else =="
mr_covers() {  # $1 = path -> 0 covered, 1 not covered, 2 no suite_covers to ask
    # A suite that is missing must not read as one that disclaims the path.
    # shellcheck disable=SC1090
    ( . "$mr_s" >/dev/null 2>&1 && declare -F suite_covers >/dev/null || exit 2
      suite_covers "$1" || exit 1 )
}
mr_claim() {  # $1... = paths the suite must cover
    local p
    for p in "$@"; do
        mr_covers "$p" && ok "the rust suite covers $p" || bad "the rust suite does not cover $p"
    done
}
mr_disclaim() {  # $1... = paths the suite must not cover
    local p rc
    for p in "$@"; do
        mr_covers "$p"; rc=$?
        case "$rc" in
            0) bad "the rust suite claims $p, which its clean run never exercises" ;;
            1) ok "the rust suite does not claim $p" ;;
            *) bad "the rust suite has no suite_covers, so it cannot disclaim $p" ;;
        esac
    done
}
# The sources, the test files, the manifests, the lockfile and the files the tests open.
mr_claim rust/crates/mx-install/src/plan.rs rust/crates/mx-install/src/probe.rs \
    rust/crates/mx-install/tests/install_flow.rs rust/crates/mx-install/tests/plan.rs \
    rust/crates/mx-gate/src/deps/flow_tests.rs rust/crates/mx-backends/tests/common/mod.rs \
    rust/Cargo.toml rust/Cargo.lock rust/crates/mx-core/Cargo.toml \
    rust/crates/mx-sandbox/tests/golden/cmd_verify.txt rust/crates/mx-gate/tests/golden/messages.txt
# What `cargo test` never opens: prose, lint and format settings, the tree assembler and the scripts
# that compare the Rust programs with the bash ones. And everything outside rust/.
mr_disclaim rust/README.md rust/clippy.toml rust/rustfmt.toml rust/.gitignore \
    rust/scripts/assemble-tree.sh rust/scripts/check-compile-fail-codes.sh \
    rust/crates/mx-install/tests/differential.sh rust/crates/mx-backends/tests/differential/driver.sh \
    rust/crates/mx-checks/tests/mutants.py rust/crates/mx-receipt/tests/interop.sh \
    bin/maintainer-merge lib/run.sh scripts/rust-gate.sh tests/run-tests.sh README.md docs/verifying.md \
    .github/workflows/ci.yml profiles/magent/verify.d/rust.sh install.sh Cargo.toml crates/x/src/lib.rs

# Held against this repository's own tracked files, so a new kind of file under rust/ lands on one side
# or the other by a decision and never by accident.
mr_files="$(git -C "$root" ls-files rust 2>/dev/null)"
mr_sorted="$(
    # shellcheck disable=SC1090
    . "$mr_s" >/dev/null 2>&1
    while IFS= read -r f; do
        [ -n "$f" ] || continue
        if suite_covers "$f"; then printf 'C %s\n' "$f"; else printf 'N %s\n' "$f"; fi
    done <<<"$mr_files"
)"
mr_nc="$(grep -c '^C ' <<<"$mr_sorted")"; mr_nn="$(grep -c '^N ' <<<"$mr_sorted")"
[ "${mr_nc:-0}" -ge 100 ] && [ "${mr_nn:-0}" -ge 1 ] \
    && ok "the rust suite sorts every tracked file under rust/ ($mr_nc claimed, $mr_nn not)" \
    || bad "the sort of rust/ found $mr_nc claimed and $mr_nn unclaimed files, which is not a tree it can be held against"
mr_lost="$(grep '^N ' <<<"$mr_sorted" | grep -E '\.rs$|/Cargo\.(toml|lock)$|/(golden|fixtures|common)/' || true)"
[ -z "$mr_lost" ] \
    && ok "and no source, manifest, lockfile, golden or fixture file is left unclaimed" \
    || bad "the rust suite leaves files the clean run compiles or opens unclaimed: $(tr '\n' ' ' <<<"$mr_lost" | cut -c1-200)"

echo "== a mutation can land on every Rust source the suite claims =="
# apply_mutation runs `find -name <glob>`, so a glob matches a basename. A claimed source no glob reaches
# passes the coverage check and then mutates nothing, and the class is unverifiable.
mr_globs="$(mr_call suite_mutate_glob)"
check "the rust suite mutates *.rs and nothing else" "$mr_globs" '*.rs'
mr_reach_n=0; mr_reach_miss=""
while IFS= read -r mr_line; do
    case "$mr_line" in 'C '*.rs) ;; *) continue ;; esac
    mr_f="${mr_line#C }"; mr_base="${mr_f##*/}"; mr_hit=0; mr_reach_n=$((mr_reach_n+1))
    while IFS= read -r mr_g; do
        [ -n "$mr_g" ] || continue
        # shellcheck disable=SC2254  # a mutate glob is a glob
        case "$mr_base" in $mr_g) mr_hit=1 ;; esac
    done <<<"$mr_globs"
    [ "$mr_hit" = 1 ] || mr_reach_miss="$mr_reach_miss $mr_f"
done <<<"$mr_sorted"
[ "$mr_reach_n" -ge 100 ] && [ -z "$mr_reach_miss" ] \
    && ok "a mutation reaches all $mr_reach_n claimed .rs files" \
    || bad "the rust suite claims $mr_reach_n .rs files and cannot mutate:${mr_reach_miss:- (too few to be a check)}"

echo "== the rust suite runs in a built image whose recipe pins the toolchain CI uses =="
check "the rust suite runs in its own built image" "$(mr_call suite_image)" "localhost/magent-verify-rust:1"
mr_cf="$mr_vd/rust.Containerfile"
[ -f "$mr_cf" ] && ok "the image has its recipe beside the suite" || bad "profiles/magent/verify.d/rust.Containerfile is missing"
# CI installs the version rust/Cargo.toml names as rust-version. The image must hold exactly that one, and the
# suite refuses a tree that names another, so a bump of the one without the other is a failure here first.
mr_want="$(sed -n 's/^rust-version *= *"\(.*\)"$/\1/p' "$root/rust/Cargo.toml" | head -n 1)"
mr_from="$(grep '^FROM ' "$mr_cf" 2>/dev/null)"
[ -n "$mr_want" ] \
    && ok "rust/Cargo.toml names a rust-version ($mr_want)" \
    || bad "rust/Cargo.toml names no rust-version, so there is no toolchain to hold the recipe to"
[ "$(grep -c '^FROM ' "$mr_cf" 2>/dev/null)" = 1 ] && [[ "$mr_from" =~ ^FROM\ docker\.io/library/rust:${mr_want//./\\.}-slim-[a-z]+$ ]] \
    && ok "the recipe has one FROM, and it is the toolchain rust/Cargo.toml names" \
    || bad "the recipe's FROM is '$mr_from', not docker.io/library/rust:$mr_want-slim-<debian>"
# What suite_needs names that the base image does not carry has to be installed by the recipe, or the
# doctor passes on the day the image is built from a registry layer that happens to hold it.
for mr_pkg in git python3 procps systemd; do
    grep -E '^ *&& apt-get install ' "$mr_cf" 2>/dev/null | grep -qw -- "$mr_pkg" \
        && ok "the recipe installs $mr_pkg, which the workspace's tests need and the slim base lacks" \
        || bad "the recipe does not install $mr_pkg"
done

echo "== the filter becomes one cargo test command, or a command that runs nothing =="
mr_cmd() { mr_call suite_command "$1"; }
for mr_f in a_rollback_refuses_an_existing plan::tests::roundtrip install_flow.rs mx-install a.b tests/plan; do
    mr_c="$(mr_cmd "$mr_f")"
    grep -qxF "cd rust && cargo test --offline --locked --workspace '$mr_f'" <<<"$mr_c" \
        && ok "the filter '$mr_f' runs cargo test offline and locked over the whole workspace" \
        || bad "the command for '$mr_f' is: $(tr '\n' ' ' <<<"$mr_c" | cut -c1-200)"
done
mr_bad_filters=('' '-x' '--include-ignored' 'a --skip b' 'a b' "a'b" 'a;id' 'a$(id)' 'a`id`' 'a|b' 'a&b' 'a>b' 'a"b'
                $'a\nb' $'a\rb' 'a\b' 'a*' '--' '-')
mr_leak=""
for mr_f in "${mr_bad_filters[@]}"; do
    mr_c="$(mr_cmd "$mr_f")"
    { grep -q 'exit 64' <<<"$mr_c" && ! grep -q 'cargo' <<<"$mr_c"; } || mr_leak="$mr_leak [$(printf '%q' "$mr_f")]"
done
[ -z "$mr_leak" ] \
    && ok "${#mr_bad_filters[@]} filters that are not one name fragment each become a command that exits 64 and runs no cargo" \
    || bad "the rust suite turned these filters into a runnable command:$mr_leak"
# The command runs the named test and not the CI gate: scripts/rust-gate.sh would put rustfmt and clippy in
# front of the tests, and a mutation that adds a warning or moves a line would then fail the mutated run and
# read as the guard biting.
mr_c="$(mr_cmd a_test)"
{ ! grep -q 'rust-gate' <<<"$mr_c" && [ "$(grep -c 'cargo test' <<<"$mr_c")" = 1 ] && ! grep -qE 'cargo (fmt|clippy)' <<<"$mr_c"; } \
    && ok "the command runs one cargo test and never scripts/rust-gate.sh, rustfmt or clippy" \
    || bad "the command reaches more than the named test: $(tr '\n' ' ' <<<"$mr_c" | cut -c1-200)"

echo "== the suite refuses a tree whose rust-version is not the image's toolchain, as the image's fault =="
# The refusal says `required tool is missing`, one of the shapes maintainer-merge classes as its own
# environment, so the contributor is not reported as failing a test their change never touched.
mr_fx="$mr_scratch/fx"; mr_bin="$mr_scratch/bin"; mr_calls="$mr_scratch/cargo.calls"
mkdir -p "$mr_fx/rust" "$mr_bin"
printf '#!/bin/sh\necho "rustc ${MR_HAVE:-1.97.1} (8bab26f4f 2026-07-14)"\n' > "$mr_bin/rustc"
printf '#!/bin/sh\necho "cargo $*" >> "%s"\necho "test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"\n' "$mr_calls" > "$mr_bin/cargo"
chmod +x "$mr_bin/rustc" "$mr_bin/cargo"
mr_run() {  # $1 = the toolchain the image holds, $2 = a filter -> output, with the exit code in mr_rc
    local c; c="$(mr_cmd "$2")"
    : > "$mr_calls"
    mr_out="$(cd "$mr_fx" && PATH="$mr_bin:$PATH" MR_HAVE="$1" sh -c "$c" 2>&1)"; mr_rc=$?
}
printf '[workspace.package]\nedition = "2024"\nrust-version = "1.97.1"\nlicense = "MIT"\n' > "$mr_fx/rust/Cargo.toml"
mr_run 1.97.1 guard_test
[ "$mr_rc" = 0 ] && grep -qxF 'cargo test --offline --locked --workspace guard_test' "$mr_calls" \
    && ok "a tree that names the image's toolchain runs cargo test with the filter" \
    || bad "a matching tree did not run (rc=$mr_rc): $(tr '\n' ' ' <<<"$mr_out" | cut -c1-200)"
mr_run 1.98.0 guard_test
[ "$mr_rc" != 0 ] && [ ! -s "$mr_calls" ] && grep -q 'required tool is missing' <<<"$mr_out" \
    && ok "a tree that names another toolchain is refused before cargo runs, as the image's fault" \
    || bad "a toolchain the image does not hold was not refused (rc=$mr_rc, cargo called $(wc -l < "$mr_calls") time(s)): $(tr '\n' ' ' <<<"$mr_out" | cut -c1-200)"
grep -q 'rust-version 1.97.1' <<<"$mr_out" && grep -q 'rustc 1.98.0' <<<"$mr_out" \
    && ok "and the refusal names both versions" \
    || bad "the refusal does not name the two versions: $(tr '\n' ' ' <<<"$mr_out" | cut -c1-200)"
printf '[workspace.package]\nedition = "2024"\n' > "$mr_fx/rust/Cargo.toml"
mr_run 1.97.1 guard_test
[ "$mr_rc" != 0 ] && [ ! -s "$mr_calls" ] && grep -q 'required tool is missing' <<<"$mr_out" \
    && ok "a tree that names no rust-version is refused, because two empty answers must not read as a match" \
    || bad "a tree with no rust-version ran (rc=$mr_rc): $(tr '\n' ' ' <<<"$mr_out" | cut -c1-200)"
# A rustc that prints no version, and a tree that names none: two empty answers are not a match.
printf '#!/bin/sh\nexit 0\n' > "$mr_bin/rustc-silent"; chmod +x "$mr_bin/rustc-silent"
cp "$mr_bin/rustc" "$mr_bin/rustc.real"; cp "$mr_bin/rustc-silent" "$mr_bin/rustc"
mr_run 1.97.1 guard_test
[ "$mr_rc" != 0 ] && [ ! -s "$mr_calls" ] \
    && ok "a toolchain that reports no version, beside a tree that names none, is refused and not read as equal" \
    || bad "two empty versions were read as a match (rc=$mr_rc): $(tr '\n' ' ' <<<"$mr_out" | cut -c1-200)"
cp "$mr_bin/rustc.real" "$mr_bin/rustc"

echo "== the count of what ran is the tests that passed, and a log with none counts 0 =="
mr_ran() {  # $1 = log text -> the count
    printf '%s' "$1" > "$mr_scratch/ran.log"
    mr_call suite_ran "$mr_scratch/ran.log"
}
mr_two=$'running 3 tests\n...\ntest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out; finished in 0.00s\n\nrunning 2 tests\n..\ntest result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s\n'
check "rust: the passed counts of every test binary add up" "$(mr_ran "$mr_two")" 5
check "rust: a run where every binary filtered everything out counts 0" \
    "$(mr_ran $'running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 40 filtered out; finished in 0.00s\n')" 0
check "rust: a failing binary counts only what passed" \
    "$(mr_ran $'test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n')" 1
check "rust: a pytest-shaped summary is not a cargo result" "$(mr_ran $'12 passed in 0.50s\n')" 0
check "rust: a log that never reached a result line counts 0" "$(mr_ran $'error: could not compile `mx-core`\n')" 0
check "rust: an empty log counts 0" "$(mr_ran '')" 0

echo "== the fetch before the offline run compiles nothing, and refuses a tree that could redirect it =="
# The offline run has no network, so the crates the lockfile names come from a fetch that has one. That
# fetch must reach crates.io and nothing else: Cargo.lock lists the sources a fetch can reach, and cargo
# reads .cargo/config.toml from the working directory upward, where `[source.crates-io] replace-with`
# sends every download to a host the pull request chose without moving one `source =` line (#79).
mr_pf="$(mr_call suite_prefetch_command)"
check "the fetch is cargo fetch --locked in rust/, with the offline switch off for that command only" \
    "$mr_pf" 'cd rust && CARGO_NET_OFFLINE=false cargo fetch --locked'
grep -qE 'cargo +(test|build|run|check|install)' <<<"$mr_pf" \
    && bad "the fetch compiles or runs something while the container has a network: $mr_pf" \
    || ok "the fetch compiles and runs nothing, so no build script of the pull request runs with a network"
mr_lock_ok='[[package]]
name = "uuid"
version = "1.26.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
'
mr_tree() {  # $1 = name -> a clean fixture tree under the scratch
    local t="$mr_scratch/tree-$1"; rm -rf "$t"; mkdir -p "$t/rust/crates/x/src"
    printf '%s' "$mr_lock_ok" > "$t/rust/Cargo.lock"
    printf 'pub fn x() {}\n' > "$t/rust/crates/x/src/lib.rs"
    printf '%s' "$t"
}
mr_guard() {  # $1 = tree -> the guard's words, with its exit code in mr_grc
    mr_gout="$(mr_call suite_prefetch_guard "$1" 2>&1)"; mr_grc=$?
}
mr_t="$(mr_tree clean)"; mr_guard "$mr_t"
[ "$mr_grc" = 0 ] && [ -z "$mr_gout" ] \
    && ok "a tree with a crates.io-only lockfile and no cargo configuration is allowed to fetch" \
    || bad "the guard refused an ordinary tree (rc=$mr_grc): $mr_gout"
# The attacker's config of #79, exactly: the lockfile is untouched and the registry is replaced.
mr_attacker='[source.crates-io]
replace-with = "attacker"

[source.attacker]
registry = "sparse+http://127.0.0.1:1/index/"
'
mr_cases=(
    "rust/.cargo/config.toml|where cargo is run from"
    ".cargo/config.toml|above where cargo is run from"
    ".cargo/config|the older name of the file"
    "rust/crates/x/.cargo/config.toml|inside a member crate"
)
for mr_case in "${mr_cases[@]}"; do
    mr_rel="${mr_case%%|*}"; mr_why="${mr_case#*|}"
    mr_t="$(mr_tree cfg)"; mkdir -p "$mr_t/${mr_rel%/*}"; printf '%s' "$mr_attacker" > "$mr_t/$mr_rel"
    mr_guard "$mr_t"
    [ "$mr_grc" != 0 ] && grep -qF "${mr_rel%/*}" <<<"$mr_gout" \
        && ok "a $mr_rel ($mr_why) refuses the fetch, and the refusal names it" \
        || bad "a $mr_rel was allowed to fetch or went unnamed (rc=$mr_grc): $mr_gout"
done
# A link stands in for the directory, and cargo follows it.
mr_t="$(mr_tree link)"; mkdir -p "$mr_t/elsewhere"; printf '%s' "$mr_attacker" > "$mr_t/elsewhere/config.toml"
ln -s ../elsewhere "$mr_t/rust/.cargo"
mr_guard "$mr_t"
[ "$mr_grc" != 0 ] && grep -qF 'rust/.cargo' <<<"$mr_gout" \
    && ok "a .cargo that is a link to a directory in the tree refuses the fetch" \
    || bad "a linked .cargo was allowed to fetch (rc=$mr_grc): $mr_gout"
for mr_tc in rust-toolchain rust-toolchain.toml; do
    mr_t="$(mr_tree tc)"; printf '[toolchain]\nchannel = "nightly"\n' > "$mr_t/rust/$mr_tc"
    mr_guard "$mr_t"
    [ "$mr_grc" != 0 ] && grep -qF "rust/$mr_tc" <<<"$mr_gout" \
        && ok "a rust/$mr_tc refuses the fetch, because rustup would act on it while the network is up" \
        || bad "a rust/$mr_tc was allowed to fetch (rc=$mr_grc): $mr_gout"
done
# The sources the lockfile can name.
mr_t="$(mr_tree git)"
printf '%s\n[[package]]\nname = "sneaky"\nversion = "0.1.0"\nsource = "git+https://example.invalid/sneaky.git#deadbeef"\n' "$mr_lock_ok" > "$mr_t/rust/Cargo.lock"
mr_guard "$mr_t"
[ "$mr_grc" != 0 ] && grep -qF 'example.invalid' <<<"$mr_gout" \
    && ok "a git source in the lockfile refuses the fetch, and the refusal quotes it" \
    || bad "a lockfile pointing the fetch at a git host was allowed (rc=$mr_grc): $mr_gout"
mr_t="$(mr_tree reg)"
printf '%s\n[[package]]\nname = "other"\nversion = "0.1.0"\nsource = "registry+https://registry.example.invalid/index"\n' "$mr_lock_ok" > "$mr_t/rust/Cargo.lock"
mr_guard "$mr_t"
[ "$mr_grc" != 0 ] && grep -qF 'registry.example.invalid' <<<"$mr_gout" \
    && ok "an alternate registry in the lockfile refuses the fetch, and the refusal quotes it" \
    || bad "a lockfile naming another registry was allowed (rc=$mr_grc): $mr_gout"
# Could not ask is not an answer.
mr_t="$(mr_tree nolock)"; rm -f "$mr_t/rust/Cargo.lock"
mr_guard "$mr_t"
[ "$mr_grc" != 0 ] && grep -qF 'Cargo.lock' <<<"$mr_gout" \
    && ok "no lockfile refuses the fetch rather than fetching whatever resolves" \
    || bad "a tree with no rust/Cargo.lock was allowed to fetch (rc=$mr_grc): $mr_gout"
mr_t="$(mr_tree rootlock)"; mv "$mr_t/rust/Cargo.lock" "$mr_t/Cargo.lock"
mr_guard "$mr_t"
[ "$mr_grc" != 0 ] \
    && ok "a lockfile at the repository root is not the one the fetch reads, so it does not stand in for rust/Cargo.lock" \
    || bad "a root Cargo.lock was accepted in place of rust/Cargo.lock"
# A find that cannot read the tree has not looked, and an empty answer from it is not a clean tree.
mr_badfind="$mr_scratch/badfind"; mkdir -p "$mr_badfind"
printf '#!/bin/sh\necho "find: ./rust: Permission denied" >&2\nexit 1\n' > "$mr_badfind/find"; chmod +x "$mr_badfind/find"
mr_t="$(mr_tree blind)"
mr_gout="$(PATH="$mr_badfind:$PATH" mr_call suite_prefetch_guard "$mr_t" 2>&1)"; mr_grc=$?
[ "$mr_grc" != 0 ] && grep -q 'could not search' <<<"$mr_gout" \
    && ok "a find that fails refuses the fetch instead of reading as no configuration" \
    || bad "a failed find let the fetch go ahead (rc=$mr_grc): $mr_gout"

echo "== the container arguments keep the host's cargo home out of reach and the run offline =="
mr_sc="$mr_scratch/handed-over"; rm -rf "$mr_sc"; mkdir -p "$mr_sc"
mr_args="$(mr_call suite_podman_args podman "$mr_sc")"
mr_flat="$(tr '\n' ' ' <<<"$mr_args")"
grep -qxF -- "$mr_sc/cargo-home:/cargo:z" <<<"$mr_args" && [ -d "$mr_sc/cargo-home" ] \
    && ok "cargo's home is a directory of the scratch the gate handed over, mounted at /cargo" \
    || bad "cargo's home is not under the scratch: $mr_flat"
mr_stray=""; mr_mounts=0
mapfile -t mr_argv <<<"$mr_args"
for ((mr_i = 0; mr_i < ${#mr_argv[@]}; mr_i++)); do
    [ "${mr_argv[mr_i]}" = -v ] || continue
    mr_mounts=$((mr_mounts + 1)); mr_src="${mr_argv[mr_i+1]%%:*}"
    case "$mr_src" in "$mr_sc"/*) ;; *) mr_stray="$mr_stray $mr_src" ;; esac
done
[ "$mr_mounts" -ge 1 ] && [ -z "$mr_stray" ] \
    && ok "every host path the suite mounts is inside that scratch ($mr_mounts of them), so nothing of ~/.cargo reaches the pull request's tests" \
    || bad "the suite mounts $mr_mounts host path(s), outside its scratch:${mr_stray:- (none, so the check saw nothing)}"
case "$mr_flat" in *"$HOME/.cargo"*) bad "the host's ~/.cargo is named in the container arguments: $mr_flat" ;; *) ok "and the arguments never name the host's ~/.cargo" ;; esac
for mr_kv in CARGO_HOME=/cargo CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/repo/.container-target HOME=/tmp; do
    grep -qxF "$mr_kv" <<<"$mr_args" \
        && ok "the container gets $mr_kv" \
        || bad "the container is not given $mr_kv: $mr_flat"
done
mr_jobs="$(mr_call suite_jobs)"
grep -qxF "CARGO_BUILD_JOBS=$mr_jobs" <<<"$mr_args" \
    && ok "cargo's job count is bounded at the suite's own figure ($mr_jobs)" \
    || bad "CARGO_BUILD_JOBS is not the suite's $mr_jobs: $mr_flat"
mr_args2="$(MAINTAINER_CARGO_JOBS=2 mr_call suite_podman_args podman "$mr_sc")"
grep -qxF "CARGO_BUILD_JOBS=2" <<<"$mr_args2" \
    && ok "and MAINTAINER_CARGO_JOBS overrides it for one run" \
    || bad "MAINTAINER_CARGO_JOBS was ignored: $(tr '\n' ' ' <<<"$mr_args2")"
# A rustc holds about a gigabyte while it links: memory (in GB) has to cover the jobs, as for the sysknife suite.
mr_mem="$(mr_call suite_memory)"
case "$mr_mem" in
    *g) [ "${mr_mem%g}" -ge "$mr_jobs" ] \
            && ok "the suite's memory ($mr_mem) covers its $mr_jobs cargo jobs, one gigabyte each" \
            || bad "the suite declares $mr_mem for $mr_jobs cargo jobs, which is the OOM the sysknife suite was raised to fix" ;;
    *) bad "suite_memory is '$mr_mem', not a whole number of gigabytes" ;;
esac

echo "== maintainer-merge verify earns a receipt for a Rust-only pull request, and refuses one the fetch could not trust =="
# The whole verify runs here with the real rust suite, against a repository built in this shell: file
# list, suite choice, the guard, the fetch container, the clean run, the mutation, the mutated run and the
# receipt. The runtime stub logs every call and runs the command it was given inside the tree mounted at
# /repo, with a stub cargo and rustc in front, so there is no image to pull and nothing is compiled.
mr_mg="$root/bin/maintainer-merge"
mr_v="$mr_scratch/verify"; rm -rf "$mr_v"; mkdir -p "$mr_v/profile/verify.d" "$mr_v/repo" "$mr_v/bin"
cp "$mr_s" "$mr_v/profile/verify.d/rust.sh"
mr_vstub() { printf '#!/usr/bin/env bash\n%s\n' "$2" > "$mr_v/bin/$1"; chmod +x "$mr_v/bin/$1"; }
mr_vstub podman 'printf "CALL %s\n" "$*" >> "'"$mr_v"'/podman.log"
work=""; prev=""; cmd=""
for a in "$@"; do
  case "$prev" in -v) case "$a" in *:/repo:z) work="${a%:/repo:z}" ;; esac ;; esac
  prev="$a"; cmd="$a"
done
cd "$work" || exit 125
exec sh -c "$cmd"'
mr_vstub rustc 'echo "rustc 1.97.1 (8bab26f4f 2026-07-14)"'
# `cargo test` passes while the source still says GUARD_ON and fails once the mutation has rewritten it.
mr_vstub cargo 'printf "cargo %s\n" "$*" >> "'"$mr_v"'/cargo.log"
case "$1" in
  fetch) exit 0 ;;
  test) if grep -q GUARD_ON crates/x/src/lib.rs; then
            echo "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s"; exit 0
        fi
        echo "test guard_test ... FAILED"
        echo "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s"; exit 101 ;;
esac
exit 9'
mr_vstub gh "case \"\$*\" in
  *'auth switch'*) exit 0;;
  *'api user'*) echo testuser;;
  *files*) printf '%s\n' rust/crates/x/src/lib.rs;;
esac"
mr_r="$mr_v/repo"
git -C "$mr_r" init -q -b main; git -C "$mr_r" config user.email t@t; git -C "$mr_r" config user.name t
git -C "$mr_r" remote add origin "$mr_r"
mkdir -p "$mr_r/rust/crates/x/src"
printf '[workspace]\nmembers = ["crates/*"]\n\n[workspace.package]\nrust-version = "1.97.1"\n' > "$mr_r/rust/Cargo.toml"
printf '%s' "$mr_lock_ok" > "$mr_r/rust/Cargo.lock"
printf 'pub const GUARD_ON: bool = true;\n' > "$mr_r/rust/crates/x/src/lib.rs"
git -C "$mr_r" add -A; git -C "$mr_r" commit -qm clean
mr_head_ok="$(git -C "$mr_r" rev-parse HEAD)"; git -C "$mr_r" update-ref refs/pull/61/head "$mr_head_ok"
mkdir -p "$mr_r/rust/.cargo"; printf '%s' "$mr_attacker" > "$mr_r/rust/.cargo/config.toml"
git -C "$mr_r" add -A; git -C "$mr_r" commit -qm 'carries a cargo config'
mr_head_cfg="$(git -C "$mr_r" rev-parse HEAD)"; git -C "$mr_r" update-ref refs/pull/62/head "$mr_head_cfg"
git -C "$mr_r" rm -rq rust/.cargo
sed -i 's/1\.97\.1/1.98.0/' "$mr_r/rust/Cargo.toml"
git -C "$mr_r" add -A; git -C "$mr_r" commit -qm 'names another toolchain'
mr_head_ver="$(git -C "$mr_r" rev-parse HEAD)"; git -C "$mr_r" update-ref refs/pull/63/head "$mr_head_ver"
mr_verify() {  # $1 = pr, $2 = head, $3 = state suffix
    rm -f "$mr_v/podman.log" "$mr_v/cargo.log"
    PATH="$mr_v/bin:$stub_dir:$PATH" MAINTAINER_STATE="$mr_v/state$3" MAINTAINER_ACCOUNT=testuser \
        MAINTAINER_SLUG=o/r MAINTAINER_REPO="$mr_r" PROFILE_DIR="$mr_v/profile" \
        PROD_GLOBS='bin/* lib/* lib/backends/* scripts/* profiles/*/*.json profiles/*/*.env .github/* install.sh new-profile.sh' \
        bash "$mr_mg" verify "$1" "$2" guard_test 's/GUARD_ON/GUARD_OFF/' 2>&1
}
if command -v podman >/dev/null 2>&1 || command -v docker >/dev/null 2>&1; then
mr_out="$(mr_verify 61 "$mr_head_ok" a)"
grep -qF "suite: rust (localhost/magent-verify-rust:1 under " <<<"$mr_out" \
    && ok "a diff that touches only rust/crates/x/src/lib.rs is given the rust suite" \
    || bad "the rust suite was not chosen: $(tr '\n' ' ' <<<"$mr_out" | cut -c1-200)"
grep -q "receipt recorded for #61 at ${mr_head_ok:0:8} (observed: clean pass, mutated fail)" <<<"$mr_out" \
    && ok "and the test that fails under the mutation earns an observed receipt" \
    || bad "a Rust-only pull request earned no receipt: $(tr '\n' ' ' <<<"$mr_out" | cut -c1-240)"
grep -q '"suite": "rust"' "$mr_v/statea/receipts/61.json" 2>/dev/null && grep -q '"units_run": "2"' "$mr_v/statea/receipts/61.json" \
    && ok "the receipt names the suite and counts the 2 tests the clean run executed" \
    || bad "the receipt does not name the rust suite and its count: $(tr '\n' ' ' < "$mr_v/statea/receipts/61.json" 2>/dev/null | cut -c1-200)"
mr_nruns="$(grep -c '^CALL ' "$mr_v/podman.log" 2>/dev/null)"
mr_net="$(grep '^CALL ' "$mr_v/podman.log" 2>/dev/null | grep -c -- '--network=none')"
check "the gate starts three containers: the fetch, the clean run and the mutated run" "${mr_nruns:-0}" 3
check "and the two test runs have no network" "${mr_net:-0}" 2
{ ! grep -m1 '^CALL ' "$mr_v/podman.log" | grep -q -- '--network=none'; } \
    && ok "while the first one, the fetch, is the container that has one" \
    || bad "the fetch container was started without a network, so it could not download: $(grep -m1 '^CALL ' "$mr_v/podman.log" | cut -c1-200)"
check "the fetch is the first cargo call and runs nothing but a fetch" "$(sed -n 1p "$mr_v/cargo.log")" 'cargo fetch --locked'
check "and both test runs are offline, locked and workspace-wide with the filter" \
    "$(grep -c '^cargo test --offline --locked --workspace guard_test$' "$mr_v/cargo.log")" 2
mr_out="$(mr_verify 62 "$mr_head_cfg" b)"; mr_rc=$?
if grep -q 'the dependency fetch was refused before it got a network' <<<"$mr_out" && grep -qF 'rust/.cargo' <<<"$mr_out" \
   && [ ! -s "$mr_v/podman.log" ] && [ ! -e "$mr_v/stateb/receipts/62.json" ]; then
    ok "a pull request that adds rust/.cargo/config.toml is refused before any container starts, and gets no receipt"
else
    bad "a tree that redirects the fetch was not refused up front (podman calls: $(grep -c '^CALL ' "$mr_v/podman.log" 2>/dev/null)): $(tr '\n' ' ' <<<"$mr_out" | cut -c1-240)"
fi
mr_out="$(mr_verify 63 "$mr_head_ver" c)"
if grep -q 'failed on my suite environment, not the pull request' <<<"$mr_out" \
   && grep -q 'required tool is missing' <<<"$mr_out" && [ ! -e "$mr_v/statec/receipts/63.json" ] \
   && ! grep -q 'cargo test' "$mr_v/cargo.log" 2>/dev/null; then
    ok "a tree whose rust-version is not the image's is refused as the gate's environment, not the contributor's test"
else
    bad "a toolchain mismatch was blamed on the pull request or ran cargo test: $(tr '\n' ' ' <<<"$mr_out" | cut -c1-240)"
fi
else
    noenv "a Rust-only pull request is given the rust suite (needs podman or docker)"
    noenv "and the test that fails under the mutation earns an observed receipt (needs podman or docker)"
    noenv "the receipt names the suite and counts the tests (needs podman or docker)"
    noenv "the gate starts three containers (needs podman or docker)"
    noenv "and the two test runs have no network (needs podman or docker)"
    noenv "while the fetch container has one (needs podman or docker)"
    noenv "the fetch runs nothing but a fetch (needs podman or docker)"
    noenv "and both test runs are offline, locked and workspace-wide (needs podman or docker)"
    noenv "a tree that redirects the fetch is refused before any container starts (needs podman or docker)"
    noenv "a toolchain mismatch is refused as the gate's environment (needs podman or docker)"
fi

echo "== maintainer-doctor names the build for a missing rust image, compares its recipe and checks its tools =="
# The doctor reads every verify.d/*.sh of the profile and ties a localhost/ image to <suite>.Containerfile by
# the sha256 the build stamps on the image. The rust suite needs nothing of its own in the doctor for that,
# which is the point: these cases hold that it does, for this suite, in each state an image can be in.
mr_dh="$mr_scratch/doctorhome"; mr_dp="$mr_dh/.local/share/maintainer/profiles/magent"
mkdir -p "$mr_dp/verify.d"
: > "$mr_dp/profile.env"
cp "$mr_vd"/rust.sh "$mr_vd"/rust.Containerfile "$mr_dp/verify.d/"
mr_img="$(mr_call suite_image)"
mr_hash="$(sha256sum "$mr_vd/rust.Containerfile" 2>/dev/null | cut -d' ' -f1)"
mr_doctor() {  # $1 = the podman stub body
    make_stub podman "$1"
    PATH="$stub_dir:$PATH" HOME="$mr_dh" MAINTAINER_PROFILE=magent bash "$root/bin/maintainer-doctor" 2>&1
}
mr_dout="$(mr_doctor 'case "$*" in *"image exists"*) exit 1 ;; *) exit 0 ;; esac')"
if grep -qF "verify suite 'rust': $mr_img is not on this host" <<<"$mr_dout" \
   && grep -qF "podman build --label maintainer.recipe=$mr_hash -t $mr_img -f $mr_dp/verify.d/rust.Containerfile" <<<"$mr_dout"; then
    ok "doctor reports the missing rust image and prints the build that makes it, stamped with the recipe's sha256"
else
    bad "doctor did not name the rust image and its build: $(grep -F "'rust'" <<<"$mr_dout" | tr '\n' ' ' | cut -c1-240)"
fi
mr_dout="$(mr_doctor "case \"\$*\" in
    *'image exists'*) exit 0 ;;
    *'image inspect'*) printf '%s\\n' 0000000000000000000000000000000000000000000000000000000000000000; exit 0 ;;
    *) exit 0 ;;
esac")"
grep -qE "FAIL.*verify suite 'rust': $mr_img was built from a different rust\.Containerfile" <<<"$mr_dout" \
    && ok "doctor fails an image built from a recipe other than the one in the tree" \
    || bad "an image from another recipe reads as current: $(grep -F "'rust'" <<<"$mr_dout" | tr '\n' ' ' | cut -c1-240)"
mr_dout="$(mr_doctor "case \"\$*\" in
    *'image exists'*) exit 0 ;;
    *'image inspect'*) printf '%s\\n' '<no value>'; exit 0 ;;
    *) exit 0 ;;
esac")"
grep -qF "verify suite 'rust': $mr_img carries no recipe fingerprint" <<<"$mr_dout" \
    && ok "doctor warns about an image that carries no recipe fingerprint" \
    || bad "an unstamped image reads as current: $(grep -F "'rust'" <<<"$mr_dout" | tr '\n' ' ' | cut -c1-240)"
mr_stub_tools="case \"\$*\" in
    *'image exists'*) exit 0 ;;
    *'image inspect'*) printf '%s\\n' '$mr_hash'; exit 0 ;;
    *'$mr_img'*) printf '%s' \"\${MR_MISSING:-}\"; exit 0 ;;
    *) exit 0 ;;
esac"
mr_dout="$(MR_MISSING='cargo ' mr_doctor "$mr_stub_tools")"
grep -qE "FAIL.*verify suite 'rust' runs in $mr_img, which has no: cargo" <<<"$mr_dout" \
    && ok "doctor fails the rust suite when its image has no cargo" \
    || bad "an image without cargo reads as healthy: $(grep -F "'rust'" <<<"$mr_dout" | tr '\n' ' ' | cut -c1-240)"
mr_dout="$(MR_MISSING='' mr_doctor "$mr_stub_tools")"
mr_need="$(mr_call suite_needs)"
grep -qF "verify suite 'rust': $mr_img provides $mr_need" <<<"$mr_dout" \
    && ok "and passes it when the image is current and has everything ($mr_need)" \
    || bad "a current, complete image was not reported provisioned: $(grep -F "'rust'" <<<"$mr_dout" | tr '\n' ' ' | cut -c1-240)"
for mr_t in bash cargo rustc git python3 flock systemctl /usr/bin/kill; do
    case " $mr_need " in
        *" $mr_t "*) ok "the doctor is asked to find $mr_t in the rust image" ;;
        *) bad "suite_needs does not name $mr_t, which the workspace's tests or the suite's own command run" ;;
    esac
done
rm -f "$stub_dir/podman"
