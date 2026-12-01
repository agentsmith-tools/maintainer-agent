#!/usr/bin/env bash
# Characterization: the exit codes and streams of `maintainer-merge update`.
# The existing suite drives update through every refusal. These cases pin the
# parts it leaves open: the exit code 3 ("this needs the author, not a retry"),
# which stream carries each message, and the exact argv of the PUT.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
cz_init

# update_ready STATE CROSS MODIFY AUTHOR: pull request 7 at the fixture head,
# with a receipt for that head, this account's approval at that head, and the
# JSON `gh pr view` returns for the facts update reads.
update_ready() {
    cz_repo_basic
    cz_pr_ref 7 "$CZ_C0"
    cz_gh_baseline "$CZ_C0"
    cz_receipt 7 "$CZ_C0" observed
    cz_gh pr-view.headRefOid "$(printf '{"headRefOid":"%s","mergeStateStatus":"%s","reviewDecision":"APPROVED","author":{"login":"%s"},"isCrossRepository":%s,"maintainerCanModify":%s}' \
        "$CZ_C0" "$1" "$4" "$2" "$3")"
    cz_gh api-reviews "$(printf '{"user":{"login":"testuser"},"state":"APPROVED","commit_id":"%s"}' "$CZ_C0")"
}

ready_line() { printf '  #7: BEHIND, approved by testuser at %s, receipt valid, no other lease' "${CZ_C0:0:8}"; }

case_update_clean() {
    update_ready CLEAN false false contrib
    cz_mm update 7
    cz_expect_rc 0
    cz_expect_stdout "  #7 is CLEAN: nothing to update"
    cz_expect_stderr_empty
    cz_expect_gh_count "update-branch" 0
}
cz_case "update: a CLEAN pull request is nothing to update: exit 0, one stdout line, no PUT" case_update_clean

case_update_dirty() {
    update_ready DIRTY false false contrib
    cz_mm update 7
    cz_expect_rc 1
    cz_expect_stdout_empty
    cz_expect_stderr_first "maintainer-merge: #7 has conflicts (mergeStateStatus DIRTY). Conflicts are never resolved by this agent; the author resolves them."
    cz_expect_gh_count "update-branch" 0
}
cz_case "update: conflicts exit 1 on stderr, never 3" case_update_dirty

# Exit 3 is its own answer: the author has to press the button.
case_update_fork_no_edits() {
    update_ready BEHIND true false contrib
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stdout_empty
    cz_expect_stderr "maintainer-merge: will not update #7: the author must press Update branch; they have not allowed maintainer edits"
    cz_expect_gh_count "update-branch" 0
}
cz_case "update: a fork that does not allow maintainer edits exits 3 with the message on stderr" case_update_fork_no_edits

case_update_post_off() {
    update_ready BEHIND false false contrib
    cz_set MAINTAINER_POST off
    cz_mm update 7
    cz_expect_rc 0
    cz_expect_stdout \
        "$(ready_line)" \
        "  POST=off: every condition holds and the branch is NOT being updated" \
        "           it would take the merge window first (note: update #7) and keep it for the merge" \
        "           it would run: gh api -X PUT repos/o/r/pulls/7/update-branch -f expected_head_sha=$CZ_C0"
    cz_expect_stderr_empty
    cz_expect_gh_count "update-branch" 0
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "update: POST=off prints the window and the PUT it would take and run on stdout, exits 0, makes no PUT and takes no window" case_update_post_off

case_update_put_argv() {
    update_ready BEHIND false false contrib
    cz_gh api-put "gh: Resource not accessible by integration (HTTP 403)" 1
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stdout "$(ready_line)"
    cz_expect_stderr_first "maintainer-merge: will not update #7: the author must press Update branch; GitHub did not let this account push to the head repository:"
    cz_expect_stderr_has "    gh: Resource not accessible by integration (HTTP 403)"
    cz_expect_gh_line "$(cz_argv api -X PUT repos/o/r/pulls/7/update-branch -f "expected_head_sha=$CZ_C0")"
    cz_expect_gh_line "$(cz_argv api --paginate repos/o/r/pulls/7/reviews --jq '.[]')"
}
cz_case "update: a 403 on the PUT exits 3; the PUT argv names expected_head_sha; the ready line is on stdout" case_update_put_argv

case_update_put_other_failure() {
    update_ready BEHIND false false contrib
    cz_gh api-put "gh: Server Error (HTTP 500)" 1
    cz_mm update 7
    cz_expect_rc 1
    cz_expect_stdout "$(ready_line)"
    cz_expect_stderr_first "maintainer-merge: GitHub refused the update of #7, so nothing was updated:"
}
cz_case "update: any other PUT failure exits 1, not 3" case_update_put_other_failure

# --- the merge window (issue 315) ------------------------------------------------------
# One repository-wide lease beside the per-pull-request ones. `update` asks for it once its
# other conditions hold and before the PUT: held by another actor is exit 3 (wait, not a
# retry), a window that cannot be read is exit 1, and an update that fails gives back the
# window this call took. A successful update keeps it, so the same actor's merge passes.

WINDOW_EXPIRY='^  the merge window held by run:other \(run\), "merge #3"; expires in [0-9.]+[smhd]$'
WINDOW_HINT='  Wait for it to expire, or have them `maintainer lease release --window`.'

case_update_window_held() {
    update_ready BEHIND false false contrib
    cz_window run:other "merge #3"
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stdout_empty
    cz_expect_stderr_first "maintainer-merge: will not update #7: another actor holds the merge window."
    cz_expect_matches stderr "$WINDOW_EXPIRY"
    cz_expect_stderr_has "$WINDOW_HINT"
    cz_check "stderr lines" "$(wc -l < "$CZ_CASE/stderr" | tr -d ' ')" 3
    cz_expect_gh_count "update-branch" 0
    cz_check "the holder's window is untouched" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" run:other
}
cz_case "update window: another actor's live window is exit 3 on stderr, naming holder, note and expiry, and no PUT is made" case_update_window_held

case_update_window_unreadable() {
    update_ready BEHIND false false contrib
    mkdir -p "$CZ_STATE/leases"; printf 'not a lease\n' > "$CZ_STATE/leases/window.json"
    cz_mm update 7
    cz_expect_rc 1
    cz_expect_stdout_empty
    cz_expect_stderr_first "maintainer-merge: could not read the merge window, so I will not update #7:"
    cz_expect_stderr_has "cannot be read as a lease, so the merge window is neither free nor held."
    cz_expect_gh_count "update-branch" 0
}
cz_case "update window: a window that cannot be read is exit 1, never free, and no PUT is made" case_update_window_unreadable

case_update_window_expired() {
    update_ready BEHIND false false contrib
    cz_window run:other "merge #3" 1000
    cz_gh api-put "stub gh: accepted"
    cz_gh_seq pr-view.headRefOid 1 "$(printf '{"headRefOid":"%s","mergeStateStatus":"BEHIND","reviewDecision":"APPROVED","author":{"login":"contrib"},"isCrossRepository":false,"maintainerCanModify":false}' "$CZ_C0")"
    cz_gh_seq pr-view.headRefOid 2 "$(printf '{"headRefOid":"%s","mergeStateStatus":"BLOCKED","reviewDecision":"APPROVED","author":{"login":"contrib"},"isCrossRepository":false,"maintainerCanModify":false}' "${CZ_C0:0:39}f")"
    cz_set MAINTAINER_UPDATE_READBACK_WAIT 0
    cz_mm update 7
    cz_expect_rc 0
    cz_check "the expired window was taken over" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" interactive
}
cz_case "update window: an expired window is nobody's, and update takes it over" case_update_window_expired

# The window is taken before the PUT and kept after a successful update. A stub that answers
# the read-back with a new head shows both: the copy of the window taken at the PUT, and the
# file left behind.
case_update_window_taken_and_kept() {
    update_ready BEHIND false false contrib
    cz_gh api-put "stub gh: accepted"
    local new="${CZ_C0:0:39}f"
    cz_gh_seq pr-view.headRefOid 1 "$(printf '{"headRefOid":"%s","mergeStateStatus":"BEHIND","reviewDecision":"APPROVED","author":{"login":"contrib"},"isCrossRepository":false,"maintainerCanModify":false}' "$CZ_C0")"
    cz_gh_seq pr-view.headRefOid 2 "$(printf '{"headRefOid":"%s","mergeStateStatus":"BLOCKED","reviewDecision":"APPROVED","author":{"login":"contrib"},"isCrossRepository":false,"maintainerCanModify":false}' "$new")"
    cz_set MAINTAINER_UPDATE_READBACK_WAIT 0
    cz_mm update 7
    cz_expect_rc 0
    cz_expect_stdout \
        "$(ready_line)" \
        "  #7 updated: new head ${new:0:8} (was ${CZ_C0:0:8}), mergeStateStatus BLOCKED" \
        "  the required checks must re-run on the new head, and \`maintainer-merge merge 7\` refuses until they are green" \
        "  reviewDecision is still APPROVED after the update" \
        "  the merge window stays with you; \`maintainer-merge merge\` gives it back, and it expires on its own"
    cz_expect_stderr_empty
    cz_check "the window at the moment of the PUT: holder" "$(cz_window_field "$CZ_CASE/gh/window-at-put.json" holder)" interactive
    cz_check "the window at the moment of the PUT: note" "$(cz_window_field "$CZ_CASE/gh/window-at-put.json" note)" "update #7"
    cz_check "the window after the update: note" "$(cz_window_field "$CZ_STATE/leases/window.json" note)" "update #7"
    cz_check "the window after the update: ttl" "$(cz_window_field "$CZ_STATE/leases/window.json" ttl_seconds)" 1800
}
cz_case "update window: a free window is taken before the PUT for MERGE_WINDOW_TTL_SECONDS, and a successful update keeps it" case_update_window_taken_and_kept

case_update_window_put_fails() {
    update_ready BEHIND false false contrib
    cz_gh api-put "gh: Server Error (HTTP 500)" 1
    cz_mm update 7
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: GitHub refused the update of #7, so nothing was updated:"
    cz_check "the window was held at the moment of the PUT" "$(cz_window_field "$CZ_CASE/gh/window-at-put.json" note)" "update #7"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "update window: a refused PUT gives back the window this call took" case_update_window_put_fails

case_update_window_put_403() {
    update_ready BEHIND false false contrib
    cz_gh api-put "gh: Resource not accessible by integration (HTTP 403)" 1
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not update #7: the author must press Update branch; GitHub did not let this account push to the head repository:"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "update window: the exit 3 for the author gives back the window as well" case_update_window_put_403

case_update_window_put_fails_already_ours() {
    update_ready BEHIND false false contrib
    cz_window interactive "update #3"
    cz_gh api-put "gh: Server Error (HTTP 500)" 1
    cz_mm update 7
    cz_expect_rc 1
    cz_check "a window the actor already held stays" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" interactive
}
cz_case "update window: a refused PUT does not give back a window the actor held from an earlier update" case_update_window_put_fails_already_ours

case_update_window_not_confirmed() {
    update_ready BEHIND false false contrib
    cz_gh api-put "stub gh: accepted"
    cz_set MAINTAINER_UPDATE_READBACK_READS 2
    cz_set MAINTAINER_UPDATE_READBACK_WAIT 0
    cz_mm update 7
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: GitHub accepted the update of #7, but 2 reads did not show it done (head ${CZ_C0:0:8}, state BEHIND): not confirmed."
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "update window: an update the read-back cannot confirm gives back the window" case_update_window_not_confirmed

case_update_window_post_off_held() {
    update_ready BEHIND false false contrib
    cz_window run:other "merge #3"
    cz_set MAINTAINER_POST off
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stdout_empty
    cz_expect_stderr_first "maintainer-merge: will not update #7: another actor holds the merge window."
}
cz_case "update window: POST=off refuses what a live update would refuse, exit 3" case_update_window_post_off_held

# A rehearsal on a window the actor already holds leaves it as it was: a take would renew it and
# overwrite its note, and a free window that a rehearsal takes and gives back leaves no file to see.
case_update_window_post_off_ours() {
    update_ready BEHIND false false contrib
    cz_window interactive "update #3"
    cz_set MAINTAINER_POST off
    cz_mm update 7
    cz_expect_rc 0
    cz_check "the actor's own window after a rehearsal: note" "$(cz_window_field "$CZ_STATE/leases/window.json" note)" "update #3"
    cz_check "the actor's own window after a rehearsal: renewed" "$(cz_window_field "$CZ_STATE/leases/window.json" renewed)" 4102444800
}
cz_case "update window: a POST=off update leaves the window the actor already holds as it was" case_update_window_post_off_ours

# Order: the window is asked after every other condition, so a pull request that is refused for
# another reason says that, and takes no window.
case_update_window_after_conditions() {
    update_ready BEHIND true false contrib
    cz_window run:other "merge #3"
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stderr "maintainer-merge: will not update #7: the author must press Update branch; they have not allowed maintainer edits"
}
cz_case "update window: the author's refusal comes before the window, so it is what the held window hides" case_update_window_after_conditions

case_update_window_not_taken_by_refusal() {
    update_ready DIRTY false false contrib
    cz_mm update 7
    cz_expect_rc 1
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "update window: a pull request refused for another reason takes no window" case_update_window_not_taken_by_refusal

case_update_window_nothing_to_update() {
    update_ready CLEAN false false contrib
    cz_mm update 7
    cz_expect_rc 0
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "update window: a pull request with nothing to update takes no window" case_update_window_nothing_to_update

# --- a merge queue on the base branch (#317) -------------------------------------------------------
#
# A pull request on a branch that uses a merge queue is never BEHIND: the queue builds each group on
# top of the base, so there is nothing for Update branch to do. `update` says so with exit 3, the
# code that means "this needs a wait or somebody else, not a retry", and takes no merge window:
# the refusal comes before the window is asked for, so nothing is held after it.

QUEUE_REFUSAL="maintainer-merge: will not update #7: this branch uses a merge queue; the pull request is not BEHIND and needs no update"

case_update_queue_clean() {
    update_ready CLEAN false false contrib
    cz_gh api-rules "$(printf 'deletion\nmerge_queue')"
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stdout_empty
    cz_expect_stderr "$QUEUE_REFUSAL"
    cz_expect_gh_count "update-branch" 0
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "update queue: a pull request on a branch with a merge queue exits 3 with the queue message, makes no PUT and takes no window" case_update_queue_clean

case_update_queue_behind() {
    update_ready BEHIND false false contrib
    cz_gh api-rules "$(printf 'deletion\nmerge_queue')"
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stdout_empty
    cz_expect_stderr "$QUEUE_REFUSAL"
    cz_expect_gh_count "update-branch" 0
    cz_expect_gh_count "api-reviews" 0
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "update queue: the refusal does not depend on the merge state, and no approval or receipt is read for it" case_update_queue_behind

case_update_queue_asks_the_branch() {
    update_ready CLEAN false false contrib
    cz_gh api-rules "$(printf 'deletion\nmerge_queue')"
    cz_mm update 7
    cz_expect_gh_line "$(cz_argv pr view 7 --repo o/r --json baseRefName --jq .baseRefName)"
    cz_expect_gh_line "$(cz_argv api --paginate repos/o/r/rules/branches/main --jq '.[].type')"
}
cz_case "update queue: the rules asked for are those of the base branch of the pull request" case_update_queue_asks_the_branch

case_update_queue_window_held_by_other() {
    update_ready BEHIND false false contrib
    cz_gh api-rules "merge_queue"
    cz_window run:other "merge #3"
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stderr "$QUEUE_REFUSAL"
    cz_check "the holder's window is untouched" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" run:other
}
cz_case "update queue: the queue refusal comes before the window, so it is what another actor's held window hides" case_update_queue_window_held_by_other

case_update_queue_window_ours() {
    update_ready CLEAN false false contrib
    cz_gh api-rules "merge_queue"
    cz_window interactive "update #3"
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stderr "$QUEUE_REFUSAL"
    cz_check "the actor's own window is neither taken again nor given back" "$(cz_window_field "$CZ_STATE/leases/window.json" note)" "update #3"
    cz_check "and it was not renewed" "$(cz_window_field "$CZ_STATE/leases/window.json" renewed)" 4102444800
}
cz_case "update queue: the refusal leaves a window the actor already holds exactly as it was" case_update_queue_window_ours

case_update_queue_post_off() {
    update_ready CLEAN false false contrib
    cz_gh api-rules "merge_queue"
    cz_set MAINTAINER_POST off
    cz_mm update 7
    cz_expect_rc 3
    cz_expect_stderr "$QUEUE_REFUSAL"
}
cz_case "update queue: a POST=off rehearsal refuses the same way" case_update_queue_post_off

case_update_queue_rules_unreadable() {
    update_ready BEHIND false false contrib
    cz_gh api-rules "gh: HTTP 502" 1
    cz_mm update 7
    cz_expect_rc 1
    cz_expect_stdout_empty
    cz_expect_stderr_first "maintainer-merge: could not read the rules of main, so I cannot tell whether #7 uses a merge queue and will not update it:"
    cz_expect_stderr_has "  gh: HTTP 502"
    cz_expect_gh_count "update-branch" 0
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "update queue: a rules read that fails refuses the update with exit 1 (fail closed) and takes no window" case_update_queue_rules_unreadable

case_update_no_queue_unchanged() {
    update_ready CLEAN false false contrib
    cz_gh api-rules "$(printf 'deletion\nnon_fast_forward\nrequired_status_checks')"
    cz_mm update 7
    cz_expect_rc 0
    cz_expect_stdout "  #7 is CLEAN: nothing to update"
    cz_expect_stderr_empty
}
cz_case "update no queue: rules without merge_queue leave an update exactly as before" case_update_no_queue_unchanged

cz_finish
