#!/usr/bin/env bash
# Characterization: what `maintainer-merge merge` does on its way to `gh pr
# merge`. Covers the success path (argv, output, exit code, call order), the
# POST=off rehearsal, how the board of checks is read when `gh pr checks`
# exits non-zero, and the identity gate.
#
# Every case records the bash program as it behaves today. None of them changes
# it. A case whose comment says "pins current behaviour" records something a
# later port may be meant to change.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
cz_init

APPROVED_7='  #7: approved, 1 checks pass, 0 skipped, 0 fail, 0 pending, 0 cancelled, receipt valid'

# --- 1. the success path -----------------------------------------------------

# The argv of `gh pr merge` was pinned only by a grep of the source. Here the
# program runs and the stub records what it was called with.
case_merge_argv() {
    cz_merge_ready 7
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_count "pr merge" 1
    cz_expect_gh_line "$(cz_argv pr merge 7 --repo o/r --squash --delete-branch --match-head-commit "$CZ_C0")"
}
cz_case "merge success: gh pr merge argv carries --squash, --delete-branch and --match-head-commit <head>" case_merge_argv

case_merge_stdout() {
    cz_merge_ready 7
    cz_mm merge 7
    cz_expect_rc 0
    # gh's own stdout from `pr merge` passes straight through, between the
    # gate's "approved" line and its "merged" line.
    cz_expect_stdout \
        "$APPROVED_7" \
        "stub gh: pr merge ran" \
        "  merged #7" \
        "  #7 closes no issue, so nothing was closed by this merge." \
        "    If it resolves one, close it by hand and say which commit did it."
    cz_expect_stderr_empty
}
cz_case "merge success: exit 0, five stdout lines, empty stderr" case_merge_stdout

case_merge_consumes_receipt() {
    cz_merge_ready 7
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_no_file "$CZ_RECEIPTS/7.json"
    cz_expect_file "$CZ_RECEIPTS/.merge-7.lock"
    cz_check "flock calls" "$(cat "$CZ_CASE/flock.calls")" "-n 200"
    cz_check "temporary branch mm-7 removed" "$(cz_git branch --list 'mm-*')" ""
}
cz_case "merge success: the receipt is deleted, the merge lock is taken with flock -n 200, mm-7 is removed" case_merge_consumes_receipt

case_merge_call_order() {
    cz_merge_ready 7
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_log \
        "$(cz_argv auth switch --hostname github.com --user testuser)" \
        "$(cz_argv api user --jq .login)" \
        "$(cz_argv pr view 7 --repo o/r --json headRefOid --jq .headRefOid)" \
        "$(cz_argv pr view 7 --repo o/r --json mergeStateStatus --jq .mergeStateStatus)" \
        "$(cz_argv pr view 7 --repo o/r --json reviewDecision --jq .reviewDecision)" \
        "$(cz_argv pr view 7 --repo o/r --json author --jq .author.login)" \
        "$(cz_argv api --paginate repos/o/r/pulls/7/reviews --jq '.[]')" \
        "$(cz_argv pr view 7 --repo o/r --json closingIssuesReferences --jq '.closingIssuesReferences[].number')" \
        "$(cz_argv pr checks 7 --repo o/r --json name,bucket)" \
        "$(cz_argv pr view 7 --repo o/r --json baseRefName --jq .baseRefName)" \
        "$(cz_argv api --paginate repos/o/r/rules/branches/main --jq '.[].type')" \
        "$(cz_argv pr merge 7 --repo o/r --squash --delete-branch --match-head-commit "$CZ_C0")"
}
cz_case "merge success: the complete gh call sequence, in order" case_merge_call_order

case_merge_failure() {
    cz_merge_ready 7
    cz_gh pr-merge "gh: merge conflict" 1
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stdout "$APPROVED_7" "gh: merge conflict"
    cz_expect_stderr "maintainer-merge: merge failed"
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge: when gh pr merge fails the exit code is 1, the message is on stderr and the receipt stays" case_merge_failure

# The pin is the head read from GitHub at the moment of the merge, not the head
# the receipt was earned at.
case_merge_pins_current_head() {
    cz_repo_basic
    cz_write docs/a.md "changed after the receipt"; cz_commit docs-only C1
    cz_pr_ref 7 "$C1"
    cz_gh_baseline "$C1"
    cz_receipt 7 "$CZ_C0" observed
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_line "$(cz_argv pr merge 7 --repo o/r --squash --delete-branch --match-head-commit "$C1")"
}
cz_case "merge success: --match-head-commit names the head GitHub reports, not the receipt's head" case_merge_pins_current_head

# F9, FIXED here. This case first pinned the old behaviour: the head was read with
# no check of gh's exit status, a gh that failed there left it empty, and the
# merge went ahead with an empty --match-head-commit argument, so the one fence
# that stops a late push from being merged unchecked was gone. The merge now
# refuses before it reads any other fact. The Rust gate must refuse the same way.
case_merge_head_read_fails() {
    cz_merge_ready 7
    cz_gh pr-view.headRefOid "" 1
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: could not read the head commit of #7; refusing to merge without a head to pin it to"
}
cz_case "merge: a failed read of the head refuses, and gh pr merge is never called (F9, fixed)" case_merge_head_read_fails

case_merge_head_read_empty() {
    cz_merge_ready 7
    cz_gh pr-view.headRefOid "" 0
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: the head commit of #7 came back as '', which is not a commit id; refusing to merge without a head to pin it to"
}
cz_case "merge: an empty head from a successful read refuses (F9, fixed)" case_merge_head_read_empty

case_merge_head_read_garbage() {
    cz_merge_ready 7
    cz_gh pr-view.headRefOid "NOT-A-COMMIT" 0
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: the head commit of #7 came back as 'NOT-A-COMMIT', which is not a commit id; refusing to merge without a head to pin it to"
}
cz_case "merge: a head that is not a commit id refuses (F9, fixed)" case_merge_head_read_garbage

# --- 2. POST=off ---------------------------------------------------------------

case_post_off() {
    cz_merge_ready 7
    cz_set MAINTAINER_POST off
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_count "pr merge" 0
    cz_expect_stdout \
        "$APPROVED_7" \
        "  POST=off: every condition holds and the merge is NOT being made" \
        "           it would take the merge window first (note: merge #7) and release it after the merge" \
        "           re-run with posting on to land it"
    cz_expect_stderr_empty
    cz_expect_file "$CZ_RECEIPTS/7.json"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "POST=off: no gh pr merge, three rehearsal lines on stdout (the window it would take among them), exit 0, receipt kept, no window taken" case_post_off

# Pins current behaviour. identity() runs before any rehearsal check, so a
# rehearsal still switches the global gh account.
case_post_off_identity() {
    cz_merge_ready 7
    cz_set MAINTAINER_POST off
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_line "$(cz_argv auth switch --hostname github.com --user testuser)"
    cz_expect_gh_line "$(cz_argv api user --jq .login)"
}
cz_case "POST=off: the gh account is still switched and confirmed (pins current behaviour)" case_post_off_identity

case_post_off_refusal_first() {
    cz_merge_ready 7
    cz_gh pr-view.author alice
    cz_set MAINTAINER_POST off
    cz_gh pr-view.reviewDecision REVIEW_REQUIRED
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: #7 reviewDecision is 'REVIEW_REQUIRED', not APPROVED"
}
cz_case "POST=off: a failed condition still refuses with exit 1 on stderr" case_post_off_refusal_first

# Only "on" and "off" are values of MAINTAINER_POST (plan decision PB-3). Any
# other value, a different case included, is refused with exit 64 before the
# program does anything. tests/characterization/gate-hardening.sh holds the table.
case_post_not_off() {
    cz_merge_ready 7
    cz_set MAINTAINER_POST "$POST_VALUE"
    cz_mm merge 7
    cz_expect_rc 64
    cz_expect_stdout_empty
    cz_expect_stderr "maintainer-merge: MAINTAINER_POST must be on or off, not $POST_VALUE"
    cz_expect_gh_count "pr merge" 0
}
for POST_VALUE in OFF Off false 0 no; do
    cz_case "POST=$POST_VALUE is refused, not read as permission to merge (PB-3)" case_post_not_off
done

# --- 5. the board of checks, when gh pr checks exits non-zero ------------------

# gh pr checks exits 1 on a failure and 8 while checks are pending. The program
# does not read the exit status of that call. It reads the buckets from stdout.
case_checks() {
    cz_merge_ready 7
    cz_gh pr-checks "$CK_JSON" "$CK_GHRC"
    cz_mm merge 7
    cz_expect_rc "$CK_WANT_RC"
    if [ "$CK_WANT_RC" = 0 ]; then
        cz_expect_gh_count "pr merge" 1
        cz_expect_stdout_has "$CK_WANT_SAY"
        cz_expect_stderr_empty
    else
        cz_expect_stdout_empty
        cz_expect_stderr "maintainer-merge: $CK_WANT_ERR"
        cz_expect_gh_count "pr merge" 0
    fi
}
checks_case() {  # $1 name, $2 json, $3 gh exit status, $4 expected rc, $5 stderr line or "", $6 stdout fragment
    CK_JSON="$2"; CK_GHRC="$3"; CK_WANT_RC="$4"; CK_WANT_ERR="$5"; CK_WANT_SAY="${6:-}"
    cz_case "$1" case_checks
}
P='{"name":"a","bucket":"pass"}'
S='{"name":"b","bucket":"skipping"}'
F='{"name":"c","bucket":"fail"}'
D='{"name":"d","bucket":"pending"}'
C='{"name":"e","bucket":"cancel"}'

checks_case "checks: one pass, gh exits 0: merges" "[$P]" 0 0 "" "1 checks pass, 0 skipped, 0 fail, 0 pending, 0 cancelled"
# Pins current behaviour. gh exits 1, the buckets say pass, the program merges.
checks_case "checks: all pass but gh exits 1: the exit status is ignored and it merges (pins current behaviour)" "[$P]" 1 0 "" "1 checks pass"
checks_case "checks: pass and skipping, gh exits 0: merges and counts both" "[$P,$S]" 0 0 "" "1 checks pass, 1 skipped"
checks_case "checks: one fail, gh exits 1: refuses with exit 1" "[$P,$F]" 1 1 "#7 has 1 failing check(s)"
# gh exits 0 with a failing bucket: the program believes the bucket, not the status.
checks_case "checks: one fail but gh exits 0: still refuses" "[$P,$F]" 0 1 "#7 has 1 failing check(s)"
checks_case "checks: one pending, gh exits 8: refuses with exit 1" "[$P,$D]" 8 1 "#7 has 1 pending check(s)"
checks_case "checks: one cancelled, gh exits 1: refuses with exit 1" "[$P,$C]" 1 1 "#7 has 1 cancelled check(s); a cancelled check never reported a verdict. Re-run it."
checks_case "checks: every check skipped: refuses, nothing ran" "[$S,$S]" 0 1 "#7: all 2 checks were skipped, so nothing ran"
checks_case "checks: an empty list: refuses" "[]" 0 1 "#7 has an empty check list; an empty board is a failure, not a pass"
checks_case "checks: gh prints nothing and exits 1: refuses as no checks at all" "" 1 1 "#7 reported no checks at all; refusing"
checks_case "checks: a bucket the gate does not know: refuses" "[$P,{\"name\":\"f\",\"bucket\":\"weird\"}]" 0 1 "#7: 1 of 2 checks are pass or skipping; the rest are in a bucket this gate does not accept"
# The order of the refusals when several buckets are bad.
checks_case "checks: fail and pending together: the failure is reported first" "[$F,$D]" 1 1 "#7 has 1 failing check(s)"
checks_case "checks: pending and cancelled together: the pending count is reported first" "[$D,$C]" 8 1 "#7 has 1 pending check(s)"
checks_case "checks: fail and cancelled together: the failure is reported first" "[$F,$C]" 1 1 "#7 has 1 failing check(s)"

# Pins current behaviour. The python that counts the buckets runs inside a
# command substitution whose own status is never read, so unreadable JSON
# surfaces as five empty counts and the "not a number" refusal, not as the
# "could not read the check list" refusal written for it.
case_checks_not_json() {
    cz_merge_ready 7
    cz_gh pr-checks "this is not json" 0
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stdout_empty
    cz_expect_stderr_has "maintainer-merge: the check counts for #7 came back as ''/''/''/''/''/'', which is not a number. Refusing."
    cz_expect_lacks stderr "could not read the check list"
    cz_expect_gh_count "pr merge" 0
}
cz_case "checks: output that is not JSON refuses with the 'not a number' message (pins current behaviour)" case_checks_not_json

# --- 7. identity() -------------------------------------------------------------

LOGIN_HINT="if the token was rejected, run gh auth login -h github.com as testuser"

case_identity_api_fails() {
    cz_merge_ready 7
    cz_gh api-user '{"message":"Bad credentials"}' 1
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: gh could not confirm an account (gh exited 1); $LOGIN_HINT"
    cz_expect_gh_log \
        "$(cz_argv auth switch --hostname github.com --user testuser)" \
        "$(cz_argv api user --jq .login)"
}
cz_case "identity: gh api user fails: exit 1, message on stderr, nothing else is asked" case_identity_api_fails

case_identity_api_exit_code() {
    cz_merge_ready 7
    cz_gh api-user "" 4
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: gh could not confirm an account (gh exited 4); $LOGIN_HINT"
}
cz_case "identity: the message carries gh's own exit code" case_identity_api_exit_code

case_identity_other_login() {
    cz_merge_ready 7
    cz_gh api-user someone-else
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: gh is authenticated as 'someone-else', not testuser"
}
cz_case "identity: another login: exit 1, message on stderr" case_identity_other_login

case_identity_empty_login() {
    cz_merge_ready 7
    cz_gh api-user "" 0
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: gh is authenticated as 'unknown', not testuser"
}
cz_case "identity: gh succeeds with no login: the message says 'unknown'" case_identity_empty_login

case_identity_case_insensitive() {
    cz_merge_ready 7
    cz_gh api-user TestUser
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_count "pr merge" 1
}
cz_case "identity: a login that differs only in case is the same account" case_identity_case_insensitive

case_identity_account_case() {
    cz_merge_ready 7
    cz_set MAINTAINER_ACCOUNT TestUser
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_line "$(cz_argv auth switch --hostname github.com --user TestUser)"
}
cz_case "identity: the profile account is passed to gh auth switch as written, and compared without case" case_identity_account_case

# Pins current behaviour. The status of `gh auth switch` is discarded. Only the
# login that `gh api user` reports decides.
case_identity_switch_fails() {
    cz_merge_ready 7
    cz_gh auth-switch "" 1
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_count "pr merge" 1
}
cz_case "identity: a failing gh auth switch is ignored when gh api user names the right login (pins current behaviour)" case_identity_switch_fails

case_identity_before_receipt() {
    cz_repo_basic
    cz_gh_baseline "$CZ_C0"
    cz_gh api-user someone-else
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: gh is authenticated as 'someone-else', not testuser"
}
cz_case "identity: is checked before the receipt is read (no receipt exists, the identity message wins)" case_identity_before_receipt

# --- 8. the merge window (issue 315) -------------------------------------------

# `merge` asks for the repository-wide window after every other condition holds. Another
# actor's live window is exit 3 ("wait, not a retry": the first exit 3 of `merge`, which exits
# 1 for every other refusal), a window that cannot be read is exit 1, the window is held while
# gh pr merge runs, and it is given back after the merge. tests/characterization/gate-update.sh
# holds the same cases for update.

WINDOW_EXPIRY='^  the merge window held by run:other \(run\), "update #3"; expires in [0-9.]+[smhd]$'
WINDOW_HINT='  Wait for it to expire, or have them `maintainer lease release --window`.'

case_window_held() {
    cz_merge_ready 7
    cz_window run:other "update #3"
    cz_mm merge 7
    cz_expect_refusal 3 "maintainer-merge: will not merge #7: another actor holds the merge window."
    cz_expect_matches stderr "$WINDOW_EXPIRY"
    cz_expect_stderr_has "$WINDOW_HINT"
    cz_check "stderr lines" "$(wc -l < "$CZ_CASE/stderr" | tr -d ' ')" 3
    cz_expect_file "$CZ_RECEIPTS/7.json"
    cz_check "the holder's window is untouched" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" run:other
}
cz_case "merge window: another actor's live window is exit 3 on stderr, naming holder, note and expiry, and nothing is merged" case_window_held

case_window_held_dependency() {
    cz_repo_basic
    cz_pr_ref 7 "$CZ_C0"
    cz_gh_baseline "$CZ_C0"
    cz_receipt 7 "$CZ_C0" dependency
    cz_window run:other "update #3"
    cz_mm merge 7
    cz_expect_rc 3
    cz_expect_stdout_has "  the receipt is a DEPENDENCY receipt: nothing but dependency metadata"
    cz_expect_stderr_first "maintainer-merge: will not merge #7: another actor holds the merge window."
    cz_expect_gh_count "pr merge" 0
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge window: a dependency receipt (a Dependabot bump) waits for the same window" case_window_held_dependency

case_window_unreadable() {
    cz_merge_ready 7
    mkdir -p "$CZ_STATE/leases"; printf 'not a lease\n' > "$CZ_STATE/leases/window.json"
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: could not read the merge window, so I will not merge #7:"
    cz_expect_stderr_has "cannot be read as a lease, so the merge window is neither free nor held."
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge window: a window that cannot be read is exit 1, never free, and nothing is merged" case_window_unreadable

case_window_expired() {
    cz_merge_ready 7
    cz_window run:other "update #3" 1000
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_count "pr merge" 1
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge window: an expired window is nobody's, and the merge takes it over and gives it back" case_window_expired

case_window_taken_and_released() {
    cz_merge_ready 7
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_stdout \
        "$APPROVED_7" \
        "stub gh: pr merge ran" \
        "  merged #7" \
        "  #7 closes no issue, so nothing was closed by this merge." \
        "    If it resolves one, close it by hand and say which commit did it."
    cz_check "the window at the moment of the merge: holder" "$(cz_window_field "$CZ_CASE/gh/window-at-merge.json" holder)" interactive
    cz_check "the window at the moment of the merge: note" "$(cz_window_field "$CZ_CASE/gh/window-at-merge.json" note)" "merge #7"
    cz_check "the window at the moment of the merge: ttl" "$(cz_window_field "$CZ_CASE/gh/window-at-merge.json" ttl_seconds)" 1800
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge window: it is held, for MERGE_WINDOW_TTL_SECONDS, when gh pr merge runs, and given back after the merge" case_window_taken_and_released

case_window_ours() {
    cz_merge_ready 7
    cz_window interactive "update #3"
    cz_mm merge 7
    cz_expect_rc 0
    cz_check "the actor's own window from its update: note at the merge" "$(cz_window_field "$CZ_CASE/gh/window-at-merge.json" note)" "merge #7"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge window: the actor that took the window in its update merges, and releases it" case_window_ours

case_window_merge_fails() {
    cz_merge_ready 7
    cz_gh pr-merge "gh: merge conflict" 1
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stderr "maintainer-merge: merge failed"
    cz_check "the window was held at the moment of the merge" "$(cz_window_field "$CZ_CASE/gh/window-at-merge.json" note)" "merge #7"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge window: a refused gh pr merge gives back the window this call took" case_window_merge_fails

case_window_release_fails() {
    cz_merge_ready 7
    mkdir -p "$CZ_CASE/gh"
    printf '{"acquired": 1, "holder": "run:other", "kind": "run", "note": "update #3", "renewed": 4102444800, "ttl_seconds": 1800}\n' \
        > "$CZ_CASE/gh/steal-window"
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_stderr_empty
    cz_expect_stdout_has "  merged #7"
    cz_expect_stdout_has "  could not give back the merge window; it expires on its own:"
    cz_expect_stdout_has "    refused: the merge window held by run:other (run), \"update #3\"; expires in"
    cz_check "the other actor's window is untouched" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" run:other
    cz_expect_no_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge window: a window that cannot be given back after the merge is said, and the merge stands" case_window_release_fails

case_window_merge_fails_already_ours() {
    cz_merge_ready 7
    cz_window interactive "update #3"
    cz_gh pr-merge "gh: merge conflict" 1
    cz_mm merge 7
    cz_expect_rc 1
    cz_check "a window the actor already held stays" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" interactive
}
cz_case "merge window: a refused gh pr merge does not give back a window the actor held from its update" case_window_merge_fails_already_ours

case_window_post_off_held() {
    cz_merge_ready 7
    cz_window run:other "update #3"
    cz_set MAINTAINER_POST off
    cz_mm merge 7
    cz_expect_refusal 3 "maintainer-merge: will not merge #7: another actor holds the merge window."
}
cz_case "merge window: POST=off refuses what a live merge would refuse, exit 3" case_window_post_off_held

# A rehearsal on a window the actor already holds leaves it as it was. A take would renew it and
# overwrite its note, and a free window that a rehearsal takes and gives back leaves no file to see.
case_window_post_off_ours() {
    cz_merge_ready 7
    cz_window interactive "update #3"
    cz_set MAINTAINER_POST off
    cz_mm merge 7
    cz_expect_rc 0
    cz_check "the actor's own window after a rehearsal: note" "$(cz_window_field "$CZ_STATE/leases/window.json" note)" "update #3"
    cz_check "the actor's own window after a rehearsal: renewed" "$(cz_window_field "$CZ_STATE/leases/window.json" renewed)" 4102444800
}
cz_case "merge window: a POST=off merge leaves the window the actor already holds as it was" case_window_post_off_ours

# Order: the window is asked after every other condition, so a pull request refused for
# another reason says that, and takes no window.
case_window_after_conditions() {
    cz_merge_ready 7
    cz_gh pr-view.author alice
    cz_window run:other "update #3"
    cz_gh pr-view.reviewDecision REVIEW_REQUIRED
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: #7 reviewDecision is 'REVIEW_REQUIRED', not APPROVED"
}
cz_case "merge window: an unapproved pull request is refused for that, whoever holds the window" case_window_after_conditions

case_window_not_taken_by_refusal() {
    cz_merge_ready 7
    cz_gh pr-checks '[{"name":"rust","bucket":"pending"}]' 8
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: #7 has 1 pending check(s)"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge window: a pull request refused for another reason takes no window" case_window_not_taken_by_refusal

# --- 8. a merge queue on the base branch (#317) -----------------------------------------------
#
# `gh pr merge` on a branch whose rules include a merge queue only ENQUEUES the pull request and
# exits 0; the pull request stays OPEN until the queue's group has built and landed it. The gate
# used to print `merged #N` and delete the receipt at that moment. Now it reads the pull request
# back until it is MERGED. The rule type is `merge_queue` (GitHub REST docs, "Get rules for a
# branch"). The wait runs on cz_fake_clock: every `date +%s` moves the clock on, and `sleep` is a
# log line, so a loop with no deadline is killed by the sleep stub instead of hanging the suite.

STATE_READ='--json state --jq .state'
RULES_CALL="$(cz_argv api --paginate repos/o/r/rules/branches/main --jq '.[].type')"

# The line the stub gh appends at each read of the state: the window and the receipt must both be
# there until a read says MERGED, and `merged #N` must not have been said before it.
state_reads() { cat "$CZ_CASE/gh/state-reads" 2>/dev/null; }
read_line() { printf 'window=%s receipt=%s merged_said=%s enqueued_said=%s\n' "$1" "$2" "$3" "$4"; }

case_queue_enqueue_then_merged() {
    cz_queue_ready 7
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_stdout \
        "$APPROVED_7" \
        "stub gh: pr merge ran" \
        "  enqueued #7" \
        "  merged #7" \
        "  #7 closes no issue, so nothing was closed by this merge." \
        "    If it resolves one, close it by hand and say which commit did it."
    cz_expect_stderr_empty
    cz_expect_gh_log \
        "$(cz_argv auth switch --hostname github.com --user testuser)" \
        "$(cz_argv api user --jq .login)" \
        "$(cz_argv pr view 7 --repo o/r --json headRefOid --jq .headRefOid)" \
        "$(cz_argv pr view 7 --repo o/r --json mergeStateStatus --jq .mergeStateStatus)" \
        "$(cz_argv pr view 7 --repo o/r --json reviewDecision --jq .reviewDecision)" \
        "$(cz_argv pr view 7 --repo o/r --json author --jq .author.login)" \
        "$(cz_argv api --paginate repos/o/r/pulls/7/reviews --jq '.[]')" \
        "$(cz_argv pr view 7 --repo o/r --json closingIssuesReferences --jq '.closingIssuesReferences[].number')" \
        "$(cz_argv pr checks 7 --repo o/r --json name,bucket)" \
        "$(cz_argv pr view 7 --repo o/r --json baseRefName --jq .baseRefName)" \
        "$RULES_CALL" \
        "$(cz_argv pr merge 7 --repo o/r --squash --match-head-commit "$CZ_C0")" \
        "$(cz_argv pr view 7 --repo o/r --json state --jq .state)" \
        "$(cz_argv pr view 7 --repo o/r --json state --jq .state)" \
        "$(cz_argv pr view 7 --repo o/r --json state --jq .state)"
    # Nothing was said about the merge before the third read, and the window and the receipt are
    # still there at every one of the three: they go after the pull request reads MERGED.
    cz_check "state at each of the three reads" "$(state_reads)" \
        "$(read_line present present 0 1; read_line present present 0 1; read_line present present 0 1)"
    cz_check "the sleeps between the reads, in seconds (MERGE_QUEUE_POLL_SECONDS)" "$(cat "$CZ_CASE/sleep.calls")" "$(printf '20\n20')"
    cz_expect_no_file "$CZ_RECEIPTS/7.json"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge queue: enqueued, then OPEN twice and MERGED: prints enqueued and then merged, and the receipt and window go only after the last read" case_queue_enqueue_then_merged

case_queue_no_delete_branch() {
    cz_queue_ready 7
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_count "pr merge" 1
    cz_expect_gh_line "$(cz_argv pr merge 7 --repo o/r --squash --match-head-commit "$CZ_C0")"
    cz_expect_gh_count "--delete-branch" 0
}
cz_case "merge queue: gh pr merge is called without --delete-branch (the repository setting removes the branch) and still with --match-head-commit" case_queue_no_delete_branch

case_queue_window_ours() {
    cz_queue_ready 7
    cz_window interactive "update #3"
    cz_mm merge 7
    cz_expect_rc 0
    cz_check "the window was the actor's from its update, noted merge #7 at the enqueue" "$(cz_window_field "$CZ_CASE/gh/window-at-merge.json" note)" "merge #7"
    cz_check "state at each of the three reads" "$(state_reads)" \
        "$(read_line present present 0 1; read_line present present 0 1; read_line present present 0 1)"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge queue: a window taken by the actor's update is kept through the wait and given back after MERGED" case_queue_window_ours

case_queue_window_held_by_other() {
    cz_queue_ready 7
    cz_window run:other "update #3"
    cz_mm merge 7
    cz_expect_refusal 3 "maintainer-merge: will not merge #7: another actor holds the merge window."
    cz_expect_gh_count "$STATE_READ" 0
    cz_check "the holder's window is untouched" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" run:other
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge queue: another actor's window still refuses the merge with exit 3, and nothing is enqueued" case_queue_window_held_by_other

case_queue_deadline() {
    cz_queue_ready 7
    cz_gh_seq pr-view.state 3 OPEN
    cz_fake_clock 100
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stdout \
        "$APPROVED_7" \
        "stub gh: pr merge ran" \
        "  enqueued #7"
    cz_expect_stderr \
        "maintainer-merge: #7 was enqueued and is not merged: its state reads 'OPEN' after waiting up to 1500 seconds." \
        "  The group may still be running, or the entry left the queue. The receipt is kept; read the pull request before acting on it."
    cz_expect_gh_count "pr merge" 1
    # The clock reads 100 s later at every reading and the first reading starts the wait, so the
    # deadline (1500 s, exactly) is reached at the fifteenth read: fifteen reads, fourteen sleeps.
    cz_expect_gh_count "$STATE_READ" 15
    cz_check "sleeps before the deadline" "$(cz_sleeps)" 14
    cz_expect_file "$CZ_RECEIPTS/7.json"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge queue: a pull request still OPEN at the deadline exits 1, names the state and the wait, keeps the receipt, and gives back the window this call took" case_queue_deadline

case_queue_deadline_window_ours() {
    cz_queue_ready 7
    cz_gh_seq pr-view.state 3 OPEN
    cz_fake_clock 100
    cz_window interactive "update #3"
    cz_mm merge 7
    cz_expect_rc 1
    cz_check "a window the actor held from its update is not this call's to give back" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" interactive
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge queue: a timeout leaves a window the actor held from an earlier update" case_queue_deadline_window_ours

case_queue_deadline_tunables() {
    cz_queue_ready 7
    cz_gh_seq pr-view.state 3 OPEN
    cz_fake_clock 100
    cz_set MAINTAINER_MERGE_QUEUE_WAIT_SECONDS 300
    cz_set MAINTAINER_MERGE_QUEUE_POLL_SECONDS 7
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: #7 was enqueued and is not merged: its state reads 'OPEN' after waiting up to 300 seconds."
    cz_expect_gh_count "$STATE_READ" 3
    cz_check "the sleeps use MERGE_QUEUE_POLL_SECONDS" "$(cat "$CZ_CASE/sleep.calls")" "$(printf '7\n7')"
}
cz_case "merge queue: MERGE_QUEUE_WAIT_SECONDS bounds the wait and MERGE_QUEUE_POLL_SECONDS spaces the reads" case_queue_deadline_tunables

case_queue_left_closed() {
    cz_queue_ready 7
    cz_gh pr-view.state OPEN
    cz_gh_seq pr-view.state 2 CLOSED
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stdout "$APPROVED_7" "stub gh: pr merge ran" "  enqueued #7"
    cz_expect_stderr "maintainer-merge: #7 was enqueued and then closed without being merged. Nothing was merged; the receipt is kept."
    cz_expect_gh_count "$STATE_READ" 2
    cz_expect_file "$CZ_RECEIPTS/7.json"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge queue: a pull request that is CLOSED is not merged: exit 1 at once, the receipt stays and the window this call took is given back" case_queue_left_closed

case_queue_state_unreadable() {
    cz_queue_ready 7
    cz_gh pr-view.state "" 1
    cz_fake_clock 100
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: #7 was enqueued and is not merged: its state reads 'unread' after waiting up to 1500 seconds."
    cz_expect_lacks stdout "merged #7"
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge queue: a state that cannot be read is not MERGED: it waits to the deadline and says 'unread'" case_queue_state_unreadable

case_queue_enqueue_fails() {
    cz_queue_ready 7
    cz_gh pr-merge "gh: merge conflict" 1
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stdout "$APPROVED_7" "gh: merge conflict"
    cz_expect_stderr "maintainer-merge: merge failed"
    cz_expect_gh_count "$STATE_READ" 0
    cz_expect_file "$CZ_RECEIPTS/7.json"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge queue: an enqueue that gh refuses says merge failed, reads nothing back, keeps the receipt and gives back the window" case_queue_enqueue_fails

case_queue_rules_unreadable() {
    cz_queue_ready 7
    cz_gh api-rules "gh: HTTP 502" 1
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: could not read the rules of main, so I cannot tell whether #7 uses a merge queue and will not merge it:"
    cz_expect_stderr_has "  gh: HTTP 502"
    cz_expect_gh_count "$STATE_READ" 0
    cz_expect_file "$CZ_RECEIPTS/7.json"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge queue: a rules read that fails refuses the merge (fail closed): no gh pr merge, no window, receipt kept" case_queue_rules_unreadable

case_queue_rules_unreadable_is_not_no_queue() {
    # Same fixture, but the rules cannot be read and the pull request is otherwise ready to merge
    # at once: the merge that a "no queue" answer would make must not happen.
    cz_merge_ready 7
    cz_gh api-rules "" 1
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_gh_count "pr merge" 0
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge queue: an unreadable rules call with no output is a refusal, not 'no queue'" case_queue_rules_unreadable_is_not_no_queue

case_queue_base_unreadable() {
    cz_queue_ready 7
    cz_gh pr-view.baseRefName "" 1
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: could not read the base branch of #7, so I cannot tell whether it uses a merge queue and will not merge it"
    cz_expect_gh_count "rules/branches" 0
}
cz_case "merge queue: a base branch that cannot be read refuses the merge, and no rules are asked for" case_queue_base_unreadable

case_queue_base_empty() {
    cz_queue_ready 7
    cz_gh pr-view.baseRefName "" 0
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: could not read the base branch of #7, so I cannot tell whether it uses a merge queue and will not merge it"
}
cz_case "merge queue: an empty base branch from a successful read refuses too" case_queue_base_empty

case_queue_base_slash_is_encoded() {
    cz_queue_ready 7
    cz_gh pr-view.baseRefName "release/1.0"
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_line "$(cz_argv api --paginate repos/o/r/rules/branches/release%2F1.0 --jq '.[].type')"
}
cz_case "merge queue: a base branch with a slash is percent-encoded in the rules path" case_queue_base_slash_is_encoded

# A pull request BEHIND its base on a base with a merge queue (lacs-project/sysknife#914). The queue
# builds each group on top of the base and runs the required checks there, so the gate enqueues it;
# without a queue the green checks describe another tree and the refusal stands.
case_queue_behind_is_enqueued() {
    cz_queue_ready 7
    cz_gh pr-view.mergeStateStatus BEHIND
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_stdout \
        "$APPROVED_7" \
        "stub gh: pr merge ran" \
        "  enqueued #7" \
        "  merged #7" \
        "  #7 closes no issue, so nothing was closed by this merge." \
        "    If it resolves one, close it by hand and say which commit did it."
    cz_expect_stderr_empty
    cz_expect_gh_line "$(cz_argv pr merge 7 --repo o/r --squash --match-head-commit "$CZ_C0")"
    cz_expect_gh_count "$RULES_CALL" 2
}
cz_case "merge queue: a BEHIND pull request is enqueued, not refused, and the rules are read once for the state and once for the merge" case_queue_behind_is_enqueued

case_queue_behind_rules_unreadable() {
    cz_queue_ready 7
    cz_gh pr-view.mergeStateStatus BEHIND
    cz_gh api-rules "gh: HTTP 502" 1
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: could not read the rules of main, so I cannot tell whether #7 uses a merge queue and will not merge it:"
    cz_expect_gh_count "pr merge" 0
}
cz_case "merge queue: a BEHIND pull request whose rules cannot be read is refused, not assumed to have a queue" case_queue_behind_rules_unreadable

case_queue_behind_checks_still_count() {
    cz_queue_ready 7
    cz_gh pr-view.mergeStateStatus BEHIND
    cz_gh pr-checks '[{"name":"security-audit","bucket":"fail"},{"name":"rust","bucket":"pass"}]'
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: #7 has 1 failing check(s)"
    cz_expect_gh_count "pr merge" 0
}
cz_case "merge queue: a BEHIND pull request with a failing required check is still refused" case_queue_behind_checks_still_count

case_queue_other_rules_only() {
    cz_merge_ready 7
    cz_gh api-rules "$(printf 'deletion\nnon_fast_forward\npull_request\nrequired_status_checks\ncode_scanning')"
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_stdout \
        "$APPROVED_7" \
        "stub gh: pr merge ran" \
        "  merged #7" \
        "  #7 closes no issue, so nothing was closed by this merge." \
        "    If it resolves one, close it by hand and say which commit did it."
    cz_expect_stderr_empty
    cz_expect_gh_line "$(cz_argv pr merge 7 --repo o/r --squash --delete-branch --match-head-commit "$CZ_C0")"
    cz_expect_gh_count "$STATE_READ" 0
    cz_expect_no_file "$CZ_RECEIPTS/7.json"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "no merge queue: rules without merge_queue leave the merge exactly as before: same argv with --delete-branch, same output, no read-back" case_queue_other_rules_only

case_queue_empty_rules() {
    cz_merge_ready 7
    cz_gh api-rules ""
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_stdout \
        "$APPROVED_7" \
        "stub gh: pr merge ran" \
        "  merged #7" \
        "  #7 closes no issue, so nothing was closed by this merge." \
        "    If it resolves one, close it by hand and say which commit did it."
    cz_expect_gh_line "$(cz_argv pr merge 7 --repo o/r --squash --delete-branch --match-head-commit "$CZ_C0")"
    cz_expect_gh_count "$STATE_READ" 0
}
cz_case "no merge queue: an empty rule list from a read that succeeded means no queue" case_queue_empty_rules

case_queue_type_is_matched_whole() {
    cz_merge_ready 7
    cz_gh api-rules "$(printf 'merge_queue_extra\nnot_merge_queue\nmerge_queues')"
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_gh_line "$(cz_argv pr merge 7 --repo o/r --squash --delete-branch --match-head-commit "$CZ_C0")"
}
cz_case "no merge queue: a rule type that only contains merge_queue is not the queue" case_queue_type_is_matched_whole

case_queue_post_off() {
    cz_queue_ready 7
    cz_set MAINTAINER_POST off
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_stdout \
        "$APPROVED_7" \
        "  POST=off: every condition holds and the merge is NOT being made" \
        "           it would take the merge window first (note: merge #7) and release it after the merge" \
        "           the base branch uses a merge queue: it would enqueue #7 and wait up to 1500 seconds for it to read MERGED" \
        "           re-run with posting on to land it"
    cz_expect_stderr_empty
    cz_expect_gh_count "pr merge" 0
    cz_expect_gh_count "$STATE_READ" 0
    cz_check "sleeps" "$(cz_sleeps)" 0
    cz_expect_no_file "$CZ_STATE/leases/window.json"
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge queue: POST=off prints that it would enqueue, and waits for nothing" case_queue_post_off

case_queue_post_off_rules_unreadable() {
    cz_queue_ready 7
    cz_set MAINTAINER_POST off
    cz_gh api-rules "gh: HTTP 502" 1
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: could not read the rules of main, so I cannot tell whether #7 uses a merge queue and will not merge it:"
}
cz_case "merge queue: a POST=off rehearsal refuses what a live merge would refuse: unreadable rules" case_queue_post_off_rules_unreadable

case_queue_setting_not_a_number() {
    cz_queue_ready 7
    cz_set MAINTAINER_MERGE_QUEUE_WAIT_SECONDS soon
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: MERGE_QUEUE_WAIT_SECONDS is 'soon', not a whole number of seconds, so I will not enqueue #7"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
    cz_expect_file "$CZ_RECEIPTS/7.json"
}
cz_case "merge queue: a MERGE_QUEUE_WAIT_SECONDS that is not a number refuses before anything is enqueued" case_queue_setting_not_a_number

case_queue_poll_not_a_number() {
    cz_queue_ready 7
    cz_set MAINTAINER_MERGE_QUEUE_POLL_SECONDS '1.5'
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: MERGE_QUEUE_POLL_SECONDS is '1.5', not a whole number of seconds, so I will not enqueue #7"
}
cz_case "merge queue: a MERGE_QUEUE_POLL_SECONDS that is not a whole number refuses too" case_queue_poll_not_a_number

case_queue_poll_zero() {
    cz_queue_ready 7
    cz_set MAINTAINER_MERGE_QUEUE_POLL_SECONDS 0
    cz_mm merge 7
    cz_expect_refusal 1 "maintainer-merge: MERGE_QUEUE_POLL_SECONDS must be at least 1, got 0, so I will not enqueue #7"
    cz_expect_gh_count "pr merge" 0
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "merge queue: a MERGE_QUEUE_POLL_SECONDS of 0 refuses before gh pr merge runs" case_queue_poll_zero

cz_finish
