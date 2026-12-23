#!/usr/bin/env bash
# The Rust gate. Ten steps, in this order, stopping at the first failure:
#   1. cargo fmt --all --check
#   2. cargo clippy --workspace --all-targets --locked -- -D warnings
#   3. cargo test --workspace --locked, and a floor on how many tests ran
#   4. a probe that proves the "only mx-ports starts a process" rule still bites
#   5. no crate but mx-ports may mention the disallowed_methods lint (an
#      #[allow] elsewhere would switch the ban off), and every crate inherits
#      the workspace lints
#   6. the receipt interop run: the bash gate and mx-receipt write receipts and
#      each verifies the other's (rust/crates/mx-receipt/tests/interop.sh)
#   7. the compile_fail examples fail with the code in their tag
#   8. the frozen messages of the bash gate (rust/crates/mx-gate/tests/golden/messages.txt and
#      rust/crates/mx-sandbox/tests/golden/cmd_verify.txt) still equal what bin/maintainer-merge says
#      (it leaves with the bash gate)
#   9. the tests on a copy of the tree without the 20 bash programs the Rust
#      programs replace: no test may read one of them
#  10. the real-machine cutover: build, live install, status and rollback, requiring RESULT: PASS
# Each step prints one `[rust-gate]` line. Exit 0 with `no rust workspace` only
# when rust/Cargo.toml does not exist: a missing tool or a missing file inside an
# existing workspace is a failure, never a skip.
set -uo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ws="$root/rust"

# A run that executed this few tests did not run the suite. 15 or fewer fails.
MIN_TESTS=15

say() { printf '[rust-gate] %s\n' "$*"; }

# Print what the failing step said, then name the step, then stop.
fail() {
    local step="$1" detail="${2:-}"
    [ -z "$detail" ] || printf '%s\n' "$detail" >&2
    say "FAILED: $step"
    exit 1
}

probe=""
unanchored=""
cleanup() {
    [ -z "$probe" ] || rm -rf "$probe"
    [ -z "$unanchored" ] || rm -rf "$unanchored" "$unanchored.target"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [ ! -f "$ws/Cargo.toml" ]; then
    say "no rust workspace"
    exit 0
fi
command -v cargo >/dev/null 2>&1 || fail "cargo is not installed, so nothing was checked"
cd "$ws" || fail "cannot enter $ws"
export CARGO_TERM_COLOR=never

# 1. format
out="$(cargo fmt --all --check 2>&1)"; rc=$?
[ "$rc" = 0 ] || fail "fmt (cargo fmt --all --check exited $rc)" "$out"
say "fmt: ok"

# 2. clippy, every target, warnings are errors
out="$(cargo clippy --workspace --all-targets --locked -- -D warnings 2>&1)"; rc=$?
[ "$rc" = 0 ] || fail "clippy (exited $rc)" "$out"
say "clippy: ok"

# Sums cargo's "test result:" lines from the text on stdin: `results passed failed ignored`.
tally() {
    awk '
        /^test result: / {
            results++
            for (i = 2; i <= NF; i++) {
                if ($i == "passed;")  passed  += $(i - 1)
                if ($i == "failed;")  failed  += $(i - 1)
                if ($i == "ignored;") ignored += $(i - 1)
            }
        }
        END { printf "%d %d %d %d", results, passed, failed, ignored }
    '
}

# 3. tests. The count comes from cargo's own "test result:" lines, summed.
out="$(cargo test --workspace --locked 2>&1)"; rc=$?
[ "$rc" = 0 ] || fail "test (cargo test exited $rc)" "$out"
if ! counts="$(tally <<<"$out")"; then
    fail "test (could not read the result lines)" "$out"
fi
read -r results passed failed ignored <<<"$counts"
[ "${results:-0}" -gt 0 ] || fail "test (cargo printed no 'test result:' line, so nothing ran)" "$out"
[ "${failed:-1}" = 0 ] || fail "test ($failed failed)" "$out"
[ "${ignored:-1}" = 0 ] || fail "test ($ignored ignored; an ignored test reads as green)" "$out"
[ "${passed:-0}" -gt "$MIN_TESTS" ] \
    || fail "test (only ${passed:-0} tests ran; more than $MIN_TESTS must)" "$out"
say "test: ok ($passed passed, $failed failed, $ignored ignored, in $results test binaries)"

# 4. the disallowed-call probe. Copy the workspace, add a crate that calls
# Command::new, and demand that clippy refuses it. A control run on the clean
# copy comes first, so a refusal can only come from the added crate.
for f in Cargo.toml Cargo.lock clippy.toml; do
    [ -f "$ws/$f" ] || fail "probe (rust/$f is missing, so the process-spawn rule is not in force)"
done
probe="$(mktemp -d "${TMPDIR:-/tmp}/rust-gate-probe.XXXXXX")" || fail "probe (cannot make a scratch directory)"
cp "$ws/Cargo.toml" "$ws/Cargo.lock" "$ws/clippy.toml" "$probe/" || fail "probe (cannot copy the workspace files)"
cp -R "$ws/crates" "$probe/crates" || fail "probe (cannot copy the crates)"
# Keep the workspace target directory for the final live cutover too.
# Step 9 uses a separate target only for the copied, unanchored test tree.
workspace_target_dir="${CARGO_TARGET_DIR:-$ws/target}"
export CARGO_TARGET_DIR="$workspace_target_dir"

out="$(cd "$probe" && cargo clippy --workspace --all-targets --locked --offline -- -D warnings 2>&1)"; rc=$?
[ "$rc" = 0 ] || fail "probe (the clean copy does not pass clippy, so the probe proves nothing; exited $rc)" "$out"

mkdir -p "$probe/crates/mx-probe-violation/src" || fail "probe (cannot add the probe crate)"
cat > "$probe/crates/mx-probe-violation/Cargo.toml" <<'TOML'
[package]
name = "mx-probe-violation"
version = "0.0.0"
edition.workspace = true
rust-version.workspace = true
publish = false

[lints]
workspace = true
TOML
cat > "$probe/crates/mx-probe-violation/src/lib.rs" <<'RS'
//! Starts a process outside mx-ports. The workspace lints must refuse this.
pub fn spawn() {
    let _ = std::process::Command::new("true");
}
RS
out="$(cd "$probe" && cargo clippy --workspace --all-targets --offline -- -D warnings 2>&1)"; rc=$?
[ "$rc" != 0 ] || fail "probe (clippy ACCEPTED Command::new outside mx-ports, so the rule is off)" "$out"
want="disallowed method \`std::process::Command::new\`"
grep -qF "$want" <<<"$out" \
    || fail "probe (clippy failed, but not on the disallowed-method rule)" "$out"
say "probe: ok (Command::new outside mx-ports is refused by clippy)"

# 5. the ban only holds if no other crate can silence it. The workspace lint is
# `deny`, and an `#[allow(clippy::disallowed_methods)]` (or a per-crate lint
# table) in any crate but mx-ports would override it, so the name may not
# appear there at all. grep exits 0 on a hit, 1 on none, 2 on an error.
hits="$(grep -rnE 'disallowed[_-]methods' "$ws/crates" --include='*.rs' --include='*.toml' --exclude-dir=mx-ports 2>&1)"; rc=$?
[ "$rc" = 1 ] || fail "allow-scan (disallowed_methods named outside mx-ports, or grep failed; grep exited $rc)" "$hits"
for manifest in "$ws"/crates/*/Cargo.toml; do
    grep -qx '\[lints\]' "$manifest" || fail "allow-scan ($manifest has no [lints] table)"
    grep -qx 'workspace = true' "$manifest" || fail "allow-scan ($manifest does not inherit the workspace lints)"
done
say "allow-scan: ok (disallowed_methods is named only in mx-ports, and every crate inherits the workspace lints)"

# 6. interop. The script builds its own helper, runs the bash gate and the Rust
# crate against each other's receipts in a scratch directory, and prints
# `interop: N checks, F failed`. A run that printed no such line, or that ran no
# checks, did not run.
interop="$ws/crates/mx-receipt/tests/interop.sh"
[ -f "$interop" ] || fail "interop ($interop is missing, so nothing was cross-checked)"
out="$(bash "$interop" 2>&1)"; rc=$?
[ "$rc" = 0 ] || fail "interop (exited $rc)" "$out"
summary="$(sed -n 's/^interop: \([0-9][0-9]*\) checks, \([0-9][0-9]*\) failed$/\1 \2/p' <<<"$out")"
read -r interop_n interop_f <<<"$summary"
[ "${interop_n:-0}" -gt 0 ] || fail "interop (no summary line, so no check ran)" "$out"
[ "${interop_f:-1}" = 0 ] || fail "interop ($interop_f failed)" "$out"
say "interop: ok ($interop_n checks, $interop_f failed; bash and rust verify each other's receipts)"

# 7. the compile_fail examples of the gate crates fail with the code in their tag.
# rustdoc on stable accepts any tag for any compile error, so a typo would keep an
# example green while it tested nothing.
cf="$ws/scripts/check-compile-fail-codes.sh"
[ -f "$cf" ] || fail "compile-fail codes ($cf is missing, so no example was checked)"
out="$(bash "$cf" 2>&1)"; rc=$?
[ "$rc" = 0 ] || fail "compile-fail codes (exited $rc)" "$out"
summary="$(sed -n 's/^compile-fail: \([0-9][0-9]*\) examples, \([0-9][0-9]*\) failed$/\1 \2/p' <<<"$out")"
read -r cf_n cf_f <<<"$summary"
[ "${cf_n:-0}" -gt 0 ] || fail "compile-fail codes (no summary line, so no example was checked)" "$out"
[ "${cf_f:-1}" = 0 ] || fail "compile-fail codes ($cf_f failed)" "$out"
say "compile-fail codes: ok ($cf_n examples, each fails with the code in its tag)"

# 8. the gate's tests read frozen messages, and nothing else of the bash gate. While the bash gate
# stands, the frozen text must equal it: a run with MX_RECORD_GOLDEN=1 reads bin/maintainer-merge,
# compares it with the golden files and fails when they differ (it never rewrites them without
# MX_RECORD_GOLDEN_REPLACE=1). An ambient MX_RECORD_GOLDEN_REPLACE=1 would make the run rewrite a stale
# golden file and pass, so the step unsets it. The step leaves with the bash gate, in the change that deletes it.
out="$(cd "$ws" && env -u MX_RECORD_GOLDEN_REPLACE MX_RECORD_GOLDEN=1 cargo test --locked --offline -p mx-gate --lib -p mx-sandbox --test bash_text 2>&1)"; rc=$?
if ! counts="$(tally <<<"$out")"; then fail "golden (could not read the result lines)" "$out"; fi
read -r results passed failed ignored <<<"$counts"
[ "$rc" = 0 ] && [ "${failed:-1}" = 0 ] \
    || fail "golden (the frozen messages differ from bin/maintainer-merge, or a test failed: cargo exited $rc, $failed failed)" "$out"
[ "${results:-0}" -gt 0 ] && [ "${passed:-0}" -gt "$MIN_TESTS" ] \
    || fail "golden (only ${passed:-0} tests ran in $results binaries; more than $MIN_TESTS must)" "$out"
say "golden: ok ($passed passed, $failed failed; the frozen messages equal bin/maintainer-merge)"

# 9. no test may read one of the 20 bash programs the Rust programs replace. A test that
# does passes here, where the files stand, and goes red the day they are deleted. Copy the
# tree (every file git lists, as rust/scripts/assemble-tree.sh does), delete the 20, and run
# the whole workspace's tests on the copy. The list is the one in the plan of 2026-12-06 (class a).
# It leaves with the files, in the change that deletes them.
anchored=(
    bin/maintainer-doctor bin/maintainer-merge bin/maintainer-repo evals/run-evals.sh install.sh
    lib/backends/claude.sh lib/backends/codex.sh lib/backends/cursor.sh lib/backends/opencode.sh
    lib/profile.sh lib/run.sh new-profile.sh platform/linux/alert.sh platform/linux/run-instance.sh
    platform/macos/install-launchd.sh platform/posix/install-cron.sh scripts/check_claims.sh
    scripts/shellcheck-sweep.sh scripts/verify-action-pins.sh tests/containment-probe.sh
)
[ "${#anchored[@]}" = 20 ] || fail "unanchored (the list names ${#anchored[@]} files, not 20)"
unanchored="$(mktemp -d "${TMPDIR:-/tmp}/rust-gate-unanchored.XXXXXX")" || fail "unanchored (cannot make a scratch directory)"
listing="$unanchored.list"
git -C "$root" ls-files -z --cached --others --exclude-standard > "$listing"; rc=$?
[ "$rc" = 0 ] || { rm -f "$listing"; fail "unanchored (git ls-files exited $rc)"; }
present="$unanchored.present"
while IFS= read -r -d '' rel; do
    if [ -f "$root/$rel" ]; then printf '%s\0' "$rel"; fi
done < "$listing" > "$present"
rm -f "$listing"
[ -s "$present" ] || { rm -f "$present"; fail "unanchored (no file to copy, so there is no tree to test)"; }
( cd "$root" && xargs -0 -a "$present" cp -a --parents -t "$unanchored" ); rc=$?
rm -f "$present"
[ "$rc" = 0 ] || fail "unanchored (copying the tree exited $rc)"
# The copy builds in a target directory of its own. A test binary holds the path of the tree it
# was built from in env!("CARGO_MANIFEST_DIR"). Built into the shared directory, the copy's binaries
# would replace the real tree's (and point at a directory this script deletes), and the real tree's
# would be reused here (and read the files that are not deleted, so every test would pass).
# The touch makes every source newer than any build, so nothing is reused from elsewhere.
find "$unanchored" -type f -exec touch {} + || fail "unanchored (cannot touch the copied files)"
export CARGO_TARGET_DIR="$unanchored.target"
for rel in "${anchored[@]}"; do
    [ -f "$unanchored/$rel" ] || fail "unanchored ($rel is not in the copy, so the list of files to delete is stale)"
    rm -f -- "$unanchored/$rel" || fail "unanchored (cannot delete $rel)"
    [ ! -e "$unanchored/$rel" ] || fail "unanchored ($rel is still in the copy)"
done
# Checked again where cargo starts, apart from the loop above: a copy that still holds one of the 20
# files would make every test that reads it pass.
for rel in "${anchored[@]}"; do
    [ ! -e "$unanchored/$rel" ] || fail "unanchored ($rel is present in the copy where cargo test starts)"
done
out="$(cd "$unanchored/rust" && cargo test --workspace --locked --offline --no-fail-fast 2>&1)"; rc=$?
if ! counts="$(tally <<<"$out")"; then fail "unanchored (could not read the result lines)" "$out"; fi
read -r results passed failed ignored <<<"$counts"
[ "${results:-0}" -gt 0 ] || fail "unanchored (cargo printed no 'test result:' line, so nothing ran)" "$out"
[ "${failed:-1}" = 0 ] && [ "$rc" = 0 ] \
    || fail "unanchored (cargo exited $rc, $failed failed: a test reads a file of the 20 that are deleted in this copy)" "$out"
[ "${ignored:-1}" = 0 ] || fail "unanchored ($ignored ignored; an ignored test reads as green)" "$out"
[ "${passed:-0}" -gt "$MIN_TESTS" ] || fail "unanchored (only ${passed:-0} tests ran; more than $MIN_TESTS must)" "$out"
say "unanchored: ok ($passed passed, $failed failed, $ignored ignored, in $results test binaries, with 20 bash programs deleted)"

# 10. the real-machine cutover. The workspace has already been built and tested above. Reuse
# its selected target directory, not the temporary target directory for the unanchored-test copy.
# The live test must report its explicit PASS marker as well as a non-vacuous check summary.
cutover_live="$ws/crates/mx-install/tests/cutover-live.sh"
[ -f "$cutover_live" ] || fail "cutover-live ($cutover_live is missing, so the real cutover was not checked)"
out="$(env -u MX_TREE CARGO_TARGET_DIR="$workspace_target_dir" bash "$cutover_live" 2>&1)"; rc=$?
[ "$rc" = 0 ] || fail "cutover-live (exited $rc)" "$out"
summary="$(sed -n 's/^cutover-live: \([0-9][0-9]*\) checks, \([0-9][0-9]*\) failed$/\1 \2/p' <<<"$out")"
read -r live_checks live_failed <<<"$summary"
[ "${live_checks:-0}" -gt 10 ] && [ "${live_failed:-1}" = 0 ] \
    || fail "cutover-live (no valid summary with more than 10 checks and zero failures)" "$out"
grep -qx 'RESULT: PASS' <<<"$out" \
    || fail "cutover-live (the explicit RESULT: PASS line is missing)" "$out"
say "cutover-live: ok ($live_checks checks; real build, live install, status and rollback)"
