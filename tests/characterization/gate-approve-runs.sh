#!/usr/bin/env bash
# Characterization: the exit codes, streams and exact gh argv of `maintainer-merge approve-runs <pr> <sha>`.
#
# The verb lets an unattended run cause a first-time contributor's workflow code to run, so every
# refusal here is a case where no approval may be made, and every case that approves shows the argv
# of the one call that did. GitHub's answers are written as GitHub prints them (no --jq), reduced to
# the fields the verb reads. Exit 3 is "the maintainer decides"; exit 1 is "the check could not be
# completed"; exit 64 is a profile that names a value this verb does not take.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
cz_init

H="a1b2c3d4e5f60718293a4b5c6d7e8f9012345678"      # the head the agent read, and the head GitHub reports
H2="2222222222222222222222222222222222222222"     # a head that is not the one the agent read
FORK="contrib/r"                                   # the head repository of a fork pull request
H8="${H:0:8}"

# json_list ARGS...: a JSON array of strings, built by python so no path needs quoting here.
json_list() { python3 -I -c 'import json, sys; print(json.dumps(sys.argv[1:]))' "$@"; }

# ar_pr HEAD STATE CHANGED HEAD_REPO BASE_REPO [BASE_REF]: what `gh api repos/o/r/pulls/7` prints.
ar_pr() {
    printf '{"number":7,"state":"%s","merged":false,"changed_files":%s,"head":{"sha":"%s","ref":"fix","repo":{"full_name":"%s"}},"base":{"ref":"%s","repo":{"full_name":"%s"}}}' \
        "$2" "$3" "$1" "$4" "${6-main}" "$5"
}

# ar_files PATH...: what `gh api --paginate repos/o/r/pulls/7/files?per_page=100` prints. A path of
# the form NEW<OLD is a rename of OLD to NEW. Built by python, so a case may name any spelling.
ar_files() {
    python3 -I -c '
import json, sys
out = []
for a in sys.argv[1:]:
    if "<" in a:
        new, old = a.split("<", 1)
        out.append({"filename": new, "status": "renamed", "previous_filename": old})
    else:
        out.append({"filename": a, "status": "modified"})
print(json.dumps(out))' "$@"
}

# ar_run ID HEAD EVENT HEAD_REPO: one workflow run held for approval, as GitHub prints it.
ar_run() {
    printf '{"id":%s,"head_sha":"%s","event":"%s","status":"completed","conclusion":"action_required","head_repository":{"full_name":"%s"}}' "$1" "$2" "$3" "$4"
}

# ar_page TOTAL RUN...: one page of the runs list.
ar_page() {
    local total="$1" runs; shift
    runs="$(IFS=,; printf '%s' "$*")"
    printf '{"total_count":%s,"workflow_runs":[%s]}' "$total" "$runs"
}

# The workflow invariants of issue 333, which the verb reads of the base branch before it lists a run. A healthy
# repository has workflow files that each declare a top-level `permissions:` block and name neither
# `pull_request_target` nor `workflow_run`, and a read-only default workflow token.
WF_OK=$'name: ci\non:\n  pull_request:\npermissions:\n  contents: read\njobs:\n  test:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: read\n    steps:\n      - run: make test'
# ar_listing NAME[:TYPE]...: what `gh api repos/o/r/contents/.github/workflows?ref=main` prints. TYPE is file unless given.
ar_listing() {
    python3 -I -c '
import hashlib, json, sys
out = []
for a in sys.argv[1:]:
    name, _, kind = a.partition(":")
    out.append({"name": name, "path": ".github/workflows/" + name, "type": kind or "file",
                "sha": hashlib.sha1(name.encode()).hexdigest()})
print(json.dumps(out))' "$@"
}
AR_TOKEN_READ='{"default_workflow_permissions":"read","can_approve_pull_request_reviews":false}'
# ar_workflows_ready: ci.yml and docs.yaml, healthy, and a read-only token. README.md is listed and has no answer
# of its own, so a program that reads a file that is no workflow makes a call nobody planned and fails the case.
ar_workflows_ready() {
    cz_gh api-wfdir "$(ar_listing ci.yml docs.yaml README.md)"
    cz_gh api-wf.ci.yml "$WF_OK"
    cz_gh api-wf.docs.yaml "$WF_OK"
    cz_gh api-wftoken "$AR_TOKEN_READ"
}

# ar_ready [PATH...]: pull request 7, a fork, open, at H, with the given changed files (default two
# harmless ones), and one run held for approval. The profile allows the verb.
ar_ready() {
    local -a files=("$@"); [ "${#files[@]}" -gt 0 ] || files=(crates/x/src/lib.rs docs/a.md)
    cz_gh auth-switch ""
    cz_gh api-user "testuser"
    cz_gh api-pull "$(ar_pr "$H" open "${#files[@]}" "$FORK" o/r)"
    cz_gh api-files "$(ar_files "${files[@]}")"
    cz_gh api-runs "$(ar_page 1 "$(ar_run 101 "$H" pull_request "$FORK")")"
    cz_gh api-approve "{}"
    ar_workflows_ready
    cz_set MAINTAINER_APPROVE_RUNS 1
    cz_set MAINTAINER_UPDATE_READBACK_WAIT 0
}
# After the POST the run is no longer held, so the read-back lists nothing.
ar_ready_readback_clears() { cz_gh_seq api-runs 1 "$(ar_page 1 "$(ar_run 101 "$H" pull_request "$FORK")")"; cz_gh_seq api-runs 2 "$(ar_page 0)"; }

# The argv of each call, as the stub logs it.
A_SWITCH="$(cz_argv auth switch --hostname github.com --user testuser)"
A_USER="$(cz_argv api user --jq .login)"
A_PULL="$(cz_argv api repos/o/r/pulls/7)"
A_FILES="$(cz_argv api --paginate 'repos/o/r/pulls/7/files?per_page=100')"
A_RUNS="$(cz_argv api --paginate "repos/o/r/actions/runs?head_sha=$H&status=action_required&per_page=100")"
a_post() { cz_argv api -X POST "repos/o/r/actions/runs/$1/approve"; }
# The three reads of the workflow invariants: the listing, each workflow file whole in name order, the token setting.
a_wfdir() { cz_argv api "repos/o/r/contents/.github/workflows?ref=${1:-main}"; }
a_wf() { cz_argv api -H 'Accept: application/vnd.github.raw+json' "repos/o/r/contents/.github/workflows/$1?ref=${2:-main}"; }
A_TOKEN="$(cz_argv api repos/o/r/actions/permissions/workflow)"
A_INV=("$(a_wfdir)" "$(a_wf ci.yml)" "$(a_wf docs.yaml)" "$A_TOKEN")

expect_no_approval() { cz_expect_gh_count "/approve" 0; }

# --- 1. the one case that approves --------------------------------------------------------------

case_approves_one_run() {
    ar_ready; ar_ready_readback_clears
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_stdout \
        "  #7: fork $FORK, head $H8, changed files read: 2, none matches a refused path" \
        "  approved run 101 of #7 at $H8 (changed files checked: 2)" \
        "  #7: runs approved: 1; read back, none of them is at action_required"
    cz_expect_stderr_empty
    cz_expect_gh_log "$A_SWITCH" "$A_USER" "$A_PULL" "$A_FILES" "$A_PULL" "${A_INV[@]}" "$A_RUNS" "$(a_post 101)" "$A_RUNS"
    cz_expect_no_file "$CZ_STATE/leases/window.json"
}
cz_case "approve-runs: one held run, no refused path: one POST for that run id, the read-back shows it started, exit 0, no window taken" case_approves_one_run

# A held merge window is the update and merge verbs' business: this verb takes none and asks for none.
case_ignores_the_window() {
    ar_ready; ar_ready_readback_clears
    cz_window run:other "merge #3"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_gh_count "/approve" 1
    cz_check "the holder's window is untouched" "$(cz_window_field "$CZ_STATE/leases/window.json" holder)" run:other
}
cz_case "approve-runs: another actor's merge window does not stop it and is left as it was" case_ignores_the_window

# --- 2. a refused path ----------------------------------------------------------------------------

DENIED_TAIL="  A maintainer reads that diff before any of its workflow code runs."

case_refuses_github_dir() {
    ar_ready crates/x/src/lib.rs .github/workflows/ci.yml docs/a.md
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stdout_empty
    cz_expect_stderr \
        "maintainer-merge: will not approve runs of #7: it changes .github/workflows/ci.yml, which matches the refused pattern .github/**." \
        "$DENIED_TAIL"
    expect_no_approval
    cz_expect_gh_count "head_sha=" 0
}
cz_case "approve-runs: a file under .github/ is exit 3 naming the path and the pattern; no run is listed and none approved" case_refuses_github_dir

case_refuses_rename_from_github() {
    ar_ready docs/new.yml'<'.github/workflows/old.yml
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stdout_empty
    cz_expect_stderr \
        "maintainer-merge: will not approve runs of #7: it renames .github/workflows/old.yml away, which matches the refused pattern .github/**." \
        "$DENIED_TAIL"
    expect_no_approval
}
cz_case "approve-runs: a rename whose previous_filename is under .github/ is the same exit 3" case_refuses_rename_from_github

case_names_every_denied_path_count() {
    ar_ready .github/a.yml Cargo.toml docs/a.md crates/y/Cargo.lock
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: it changes .github/a.yml, which matches the refused pattern .github/** (refused paths in all: 3)."
    expect_no_approval
}
cz_case "approve-runs: several refused paths name the first and count the rest" case_names_every_denied_path_count

case_path_is_printed_escaped() {
    ar_ready $'.github/x\ny.yml'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first 'maintainer-merge: will not approve runs of #7: it changes .github/x\x0ay.yml, which matches the refused pattern .github/**.'
    cz_check "stderr lines" "$(wc -l < "$CZ_CASE/stderr" | tr -d ' ')" 2
}
cz_case "approve-runs: a path from GitHub reaches the terminal escaped, so a newline in it cannot forge a second line" case_path_is_printed_escaped

# --- 3. the head the agent read -----------------------------------------------------------------

case_refuses_other_head() {
    ar_ready
    cz_mm approve-runs 7 "$H2"
    cz_expect_rc 1
    cz_expect_stdout_empty
    cz_expect_stderr_first "maintainer-merge: the head of #7 is ${H8}, not 22222222. It moved after you read it, or you read another pull request. Nothing was approved; read it again."
    expect_no_approval
    cz_expect_gh_count "pulls/7/files" 0
}
cz_case "approve-runs: a sha that is not the head read now refuses; nothing is listed or approved" case_refuses_other_head

for bad_sha in "${H:0:39}" "${H}1" "${H^^}" "${H:0:39}g" "abc1234" ""; do   # H holds letters, so ${H^^} differs from H
    case_bad_sha() {
        ar_ready
        cz_mm approve-runs 7 "$bad_sha"
        cz_expect_rc 1
        cz_expect_stdout_empty
        cz_expect_gh_log
    }
    cz_case "approve-runs: the sha '${bad_sha:0:12}' (${#bad_sha} characters) is refused before GitHub is asked anything" case_bad_sha
done

case_bad_sha_text() {
    ar_ready
    cz_mm approve-runs 7 "abc1234"
    cz_expect_stderr "maintainer-merge: the head sha must be 40 lower-case hex digits, not abc1234"
}
cz_case "approve-runs: the refusal of a short sha says what a sha is" case_bad_sha_text

case_bad_pr() {
    ar_ready
    cz_mm approve-runs "7;x" "$H"
    cz_expect_rc 1
    cz_expect_stderr "maintainer-merge: pull request must be a positive integer, not '7;x'"
    cz_expect_gh_log
}
cz_case "approve-runs: a pull request that is not an integer is refused before GitHub is asked anything" case_bad_pr

# --- 4. the file list must be whole --------------------------------------------------------------

case_refuses_short_file_list() {
    ar_ready
    cz_gh api-pull "$(ar_pr "$H" open 3 "$FORK" o/r)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stdout_empty
    cz_expect_stderr "maintainer-merge: the changed files of #7 came back incomplete (read 2, GitHub counts 3; it lists at most 3000), so I cannot say what it touches. Nothing was approved."
    expect_no_approval
    cz_expect_gh_count "head_sha=" 0
}
cz_case "approve-runs: a file list shorter than changed_files refuses and lists no run" case_refuses_short_file_list

case_refuses_duplicate_in_file_list() {
    ar_ready
    cz_gh api-files "$(ar_files docs/a.md docs/a.md)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: the changed files of #7 name docs/a.md twice, so the pages overlapped and a file may be missing. Nothing was approved."
    expect_no_approval
}
cz_case "approve-runs: a path listed twice means the pages overlapped, so a count that matches is not believed" case_refuses_duplicate_in_file_list

case_refuses_zero_changed_files() {
    ar_ready
    cz_gh api-pull "$(ar_pr "$H" open 0 "$FORK" o/r)"
    cz_gh api-files "[]"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr "maintainer-merge: GitHub reports no changed file for #7 (changed_files is 0), which is not a diff to read; it may not be computed yet. Nothing was approved."
    expect_no_approval
}
cz_case "approve-runs: 0 changed files and 0 read is not a clean diff; it refuses" case_refuses_zero_changed_files

case_refuses_unreadable_files() {
    ar_ready
    cz_gh api-files "gh: HTTP 502" 1
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr "maintainer-merge: could not read the changed files of #7, so I cannot say what it touches. Nothing was approved."
    expect_no_approval
}
cz_case "approve-runs: a file list that cannot be read refuses" case_refuses_unreadable_files

case_refuses_head_moved_while_reading() {
    ar_ready
    cz_gh_seq api-pull 1 "$(ar_pr "$H" open 2 "$FORK" o/r)"
    cz_gh_seq api-pull 2 "$(ar_pr "$H2" open 2 "$FORK" o/r)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr "maintainer-merge: the head of #7 moved while its files were being read (it was ${H8}, it is 22222222). Nothing was approved; read it again."
    expect_no_approval
    cz_expect_gh_count "head_sha=" 0
}
cz_case "approve-runs: a head that moved between the file read and the runs read refuses (the force-push race)" case_refuses_head_moved_while_reading

# --- the pull request itself --------------------------------------------------------------------

case_refuses_same_repository() {
    ar_ready
    cz_gh api-pull "$(ar_pr "$H" open 2 o/r o/r)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr "maintainer-merge: #7 comes from this repository, not from a fork, so this verb has no run of it to approve"
    expect_no_approval
    cz_expect_gh_count "pulls/7/files" 0
}
cz_case "approve-runs: a pull request from the repository itself is refused" case_refuses_same_repository

case_refuses_closed() {
    ar_ready
    cz_gh api-pull "$(ar_pr "$H" closed 2 "$FORK" o/r)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr "maintainer-merge: #7 is closed, not open, so there is no run of it to approve"
    expect_no_approval
}
cz_case "approve-runs: a closed pull request is refused" case_refuses_closed

case_refuses_unreadable_pull() {
    ar_ready
    cz_gh api-pull "gh: HTTP 502" 1
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: could not read 'head' of #7 from GitHub, so I will not approve its runs"
    expect_no_approval
}
cz_case "approve-runs: a pull request that cannot be read refuses, naming the fact it lacks" case_refuses_unreadable_pull

case_refuses_deleted_fork() {
    ar_ready
    cz_gh api-pull '{"state":"open","changed_files":2,"head":{"sha":"'"$H"'","repo":null},"base":{"repo":{"full_name":"o/r"}}}'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: could not read 'head_repo' of #7 from GitHub, so I will not approve its runs"
    expect_no_approval
}
cz_case "approve-runs: a fork whose repository is gone cannot be matched to a run, so it refuses" case_refuses_deleted_fork

# --- 5. the run list must be whole (the shape of maintainer-agent #116) -------------------------

case_refuses_total_count_mismatch() {
    ar_ready
    local runs=() i
    for i in $(seq 1 100); do runs+=("$(ar_run $((200 + i)) "$H" pull_request "$FORK")"); done
    cz_gh api-runs "$(ar_page 150 "${runs[@]}")"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stdout_empty
    cz_expect_stderr "maintainer-merge: the runs at action_required for ${H8} came back incomplete (read 100, GitHub counts 150), so I cannot say which wait for approval. Nothing was approved."
    expect_no_approval
}
cz_case "approve-runs: total_count 150 with 100 runs read refuses and approves none of the 100" case_refuses_total_count_mismatch

case_accepts_complete_pages() {
    ar_ready
    cz_gh_seq api-runs 1 "$(ar_page 3 "$(ar_run 101 "$H" pull_request "$FORK")" "$(ar_run 102 "$H" pull_request "$FORK")")$(ar_page 3 "$(ar_run 103 "$H" pull_request "$FORK")")"
    cz_gh_seq api-runs 2 "$(ar_page 0)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_gh_log "$A_SWITCH" "$A_USER" "$A_PULL" "$A_FILES" "$A_PULL" "${A_INV[@]}" "$A_RUNS" "$(a_post 101)" "$(a_post 102)" "$(a_post 103)" "$A_RUNS"
}
cz_case "approve-runs: pages that add up to total_count are read whole, and each run is approved once, lowest id first" case_accepts_complete_pages

case_refuses_unreadable_runs() {
    ar_ready
    cz_gh api-runs "gh: HTTP 502" 1
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr "maintainer-merge: could not read the workflow runs of #7 at ${H8}, so I cannot say which wait for approval. Nothing was approved."
    expect_no_approval
}
cz_case "approve-runs: a run list that cannot be read refuses" case_refuses_unreadable_runs

case_nothing_waits() {
    ar_ready
    cz_gh api-runs "$(ar_page 0)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_stdout \
        "  #7: fork $FORK, head $H8, changed files read: 2, none matches a refused path" \
        "  #7: no workflow run at $H8 waits for approval; nothing was approved"
    cz_expect_stderr_empty
    expect_no_approval
    cz_expect_gh_count "head_sha=" 1
}
cz_case "approve-runs: no run waiting is said plainly, approves nothing and exits 0" case_nothing_waits

# --- 6. runs that are not ours to approve --------------------------------------------------------

case_lists_runs_it_leaves() {
    ar_ready
    cz_gh_seq api-runs 1 "$(ar_page 3 \
        "$(ar_run 101 "$H" pull_request "$FORK")" \
        "$(ar_run 102 "$H2" pull_request "$FORK")" \
        "$(ar_run 103 "$H" pull_request_target "$FORK")")"
    cz_gh_seq api-runs 2 "$(ar_page 2 "$(ar_run 102 "$H2" pull_request "$FORK")" "$(ar_run 103 "$H" pull_request_target "$FORK")")"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_gh_count "/approve" 1
    cz_expect_gh_line "$(a_post 101)"
    cz_expect_stdout \
        "  #7: fork $FORK, head $H8, changed files read: 2, none matches a refused path" \
        "  approved run 101 of #7 at $H8 (changed files checked: 2)" \
        "  #7: runs approved: 1; read back, none of them is at action_required"
    cz_expect_stderr \
        "maintainer-merge: will not approve runs of #7: the runs below wait for approval at $H8 and are not this verb's to approve:" \
        "    run 102: head is 22222222, not $H8" \
        "    run 103: event is pull_request_target, not pull_request" \
        "  A maintainer decides what to do with them."
}
cz_case "approve-runs: a run for another head and a pull_request_target run are listed and left; the clean run is approved and the exit is 3" case_lists_runs_it_leaves

case_leaves_everything_when_none_is_ours() {
    ar_ready
    cz_gh api-runs "$(ar_page 2 "$(ar_run 103 "$H" workflow_run "$FORK")" "$(ar_run 104 "$H" pull_request other/fork)")"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stdout "  #7: fork $FORK, head $H8, changed files read: 2, none matches a refused path"
    cz_expect_stderr \
        "maintainer-merge: will not approve runs of #7: the runs below wait for approval at $H8 and are not this verb's to approve:" \
        "    run 103: event is workflow_run, not pull_request" \
        "    run 104: head repository is other/fork, not $FORK" \
        "  A maintainer decides what to do with them."
    expect_no_approval
}
cz_case "approve-runs: when no waiting run is this verb's to approve it approves none and exits 3, naming each" case_leaves_everything_when_none_is_ours

case_leaves_a_run_that_is_not_held() {
    ar_ready
    cz_gh api-runs '{"total_count":1,"workflow_runs":[{"id":105,"head_sha":"'"$H"'","event":"pull_request","status":"in_progress","conclusion":null,"head_repository":{"full_name":"'"$FORK"'"}}]}'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_has "    run 105: not at action_required (status in_progress, conclusion none)"
    expect_no_approval
}
cz_case "approve-runs: a run whose own fields do not say action_required is not approved, whatever the query filter said" case_leaves_a_run_that_is_not_held

# --- 7. POST=off and APPROVE_RUNS=0 ---------------------------------------------------------------

case_post_off() {
    ar_ready
    cz_set MAINTAINER_POST off
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_stdout \
        "  #7: fork $FORK, head $H8, changed files read: 2, none matches a refused path" \
        "  POST=off: every condition holds and no run is being approved" \
        "           it would approve run 101: gh api -X POST repos/o/r/actions/runs/101/approve"
    cz_expect_stderr_empty
    expect_no_approval
    cz_expect_gh_log "$A_SWITCH" "$A_USER" "$A_PULL" "$A_FILES" "$A_PULL" "${A_INV[@]}" "$A_RUNS"
}
cz_case "approve-runs: POST=off prints the run ids it would approve, reads everything, approves none" case_post_off

case_post_off_still_refuses() {
    ar_ready .github/x.yml
    cz_set MAINTAINER_POST off
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: it changes .github/x.yml, which matches the refused pattern .github/**."
}
cz_case "approve-runs: a rehearsal refuses what a live call would refuse" case_post_off_still_refuses

case_profile_does_not_approve() {
    ar_ready
    cz_unset MAINTAINER_APPROVE_RUNS
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stdout_empty
    cz_expect_stderr "maintainer-merge: will not approve runs of #7: this profile does not approve workflow runs (APPROVE_RUNS=0); the maintainer does"
    cz_expect_gh_log
}
cz_case "approve-runs: APPROVE_RUNS=0, the default, is exit 3 before GitHub is asked anything" case_profile_does_not_approve

case_profile_switch_explicit_zero() {
    ar_ready
    cz_set MAINTAINER_APPROVE_RUNS 0
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_gh_log
}
cz_case "approve-runs: APPROVE_RUNS=0 set outright is the same refusal" case_profile_switch_explicit_zero

for v in yes true 2 on; do
    case_profile_switch_value() {
        ar_ready
        cz_set MAINTAINER_APPROVE_RUNS "$v"
        cz_mm approve-runs 7 "$H"
        cz_expect_rc 64
        cz_expect_stdout_empty
        cz_expect_stderr "maintainer-merge: APPROVE_RUNS must be 0 or 1, not $v"
        cz_expect_gh_log
    }
    cz_case "approve-runs: APPROVE_RUNS=$v is not a value; a usage error, exit 64, and nothing is asked of GitHub" case_profile_switch_value
done

# --- 8. the read-back ------------------------------------------------------------------------------

case_not_confirmed() {
    ar_ready
    cz_set MAINTAINER_UPDATE_READBACK_READS 3
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stdout \
        "  #7: fork $FORK, head $H8, changed files read: 2, none matches a refused path" \
        "  approved run 101 of #7 at $H8 (changed files checked: 2)"
    cz_expect_stderr \
        "maintainer-merge: GitHub accepted the approval of #7, but 3 reads did not show runs past action_required (101): not confirmed." \
        "  Do not assume CI started. Read the runs again before acting on it."
    cz_expect_gh_count "/approve" 1
    cz_expect_gh_count "head_sha=" 4
}
cz_case "approve-runs: a read-back that still shows the run at action_required is exit 1, not confirmed, after the bounded reads" case_not_confirmed

case_not_confirmed_when_readback_unreadable() {
    ar_ready
    cz_gh_seq api-runs 1 "$(ar_page 1 "$(ar_run 101 "$H" pull_request "$FORK")")"
    cz_gh_seq api-runs 2 "gh: HTTP 502"
    cz_set MAINTAINER_UPDATE_READBACK_READS 2
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: GitHub accepted the approval of #7, but 2 reads did not show runs past action_required (101): not confirmed."
}
cz_case "approve-runs: a read-back that cannot be read is not a confirmation" case_not_confirmed_when_readback_unreadable

case_readback_short_count_is_not_confirmation() {
    ar_ready
    cz_gh_seq api-runs 1 "$(ar_page 1 "$(ar_run 101 "$H" pull_request "$FORK")")"
    cz_gh_seq api-runs 2 "$(ar_page 5)"
    cz_set MAINTAINER_UPDATE_READBACK_READS 2
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: GitHub accepted the approval of #7, but 2 reads did not show runs past action_required (101): not confirmed."
}
cz_case "approve-runs: a read-back whose total_count does not match the runs it holds is not a confirmation" case_readback_short_count_is_not_confirmation

case_confirmed_on_a_later_read() {
    ar_ready
    cz_gh_seq api-runs 1 "$(ar_page 1 "$(ar_run 101 "$H" pull_request "$FORK")")"
    cz_gh_seq api-runs 2 "$(ar_page 1 "$(ar_run 101 "$H" pull_request "$FORK")")"
    cz_gh_seq api-runs 3 "$(ar_page 0)"
    cz_set MAINTAINER_UPDATE_READBACK_READS 3
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_gh_count "head_sha=" 3
}
cz_case "approve-runs: a read-back that shows the run started on the second try is a confirmation" case_confirmed_on_a_later_read

# --- a refused approval, and who may ask -----------------------------------------------------------

case_post_refused() {
    ar_ready
    cz_gh_seq api-runs 1 "$(ar_page 2 "$(ar_run 101 "$H" pull_request "$FORK")" "$(ar_run 102 "$H" pull_request "$FORK")")"
    cz_gh api-approve "gh: Must have admin rights to Repository. (HTTP 403)" 1
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stdout "  #7: fork $FORK, head $H8, changed files read: 2, none matches a refused path"
    cz_expect_stderr \
        "maintainer-merge: GitHub refused to approve run 101 of #7, so it was not approved:" \
        "    gh: Must have admin rights to Repository. (HTTP 403)"
    cz_expect_gh_count "/approve" 1
}
cz_case "approve-runs: a refused POST stops at that run, exit 1, and does not try the next" case_post_refused

case_lease_held() {
    ar_ready
    cz_lease 7 run:other
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: another actor has leased it."
    cz_expect_gh_log
}
cz_case "approve-runs: a pull request another actor has leased is theirs for now; nothing is asked of GitHub" case_lease_held

case_wrong_account() {
    ar_ready
    cz_gh api-user "someone-else"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: gh is authenticated as 'someone-else', not testuser"
    expect_no_approval
}
cz_case "approve-runs: under the wrong gh account nothing is approved" case_wrong_account

# --- the deny globs --------------------------------------------------------------------------------

case_default_globs_each_refuse() {
    local p
    for p in build.rs crates/x/build.rs .cargo/config.toml Cargo.toml crates/x/Cargo.toml Cargo.lock crates/x/Cargo.lock package.json packages/setup/package.json package-lock.json packages/setup/package-lock.json; do
        ar_ready "$p"
        cz_mm approve-runs 7 "$H"
        cz_check "exit for $p" "$CZ_RC" 3
        cz_check "refused pattern for $p" "$(grep -c 'matches the refused pattern' "$CZ_CASE/stderr")" 1
        expect_no_approval
    done
}
cz_case "approve-runs: each default pattern refuses at the root and in a subdirectory" case_default_globs_each_refuse

case_scripts_and_tests_stay_allowed() {
    ar_ready scripts/check.sh tests/e2e/a.rs crates/x/src/lib.rs docs/github/readme.md src/not.github/x .githubx/file
    ar_ready_readback_clears
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_gh_count "/approve" 1
}
cz_case "approve-runs: scripts/, test directories and look-alike names are not refused" case_scripts_and_tests_stay_allowed

case_empty_deny_list() {
    ar_ready
    cz_set MAINTAINER_APPROVE_RUNS_DENY_GLOBS ","
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 1
    cz_expect_stderr "maintainer-merge: APPROVE_RUNS_DENY_GLOBS names no path, so no change would be refused; I will not approve any run. Leave the default, or list the paths to refuse."
    cz_expect_gh_log
}
cz_case "approve-runs: a deny list that names nothing refuses instead of approving everything" case_empty_deny_list

case_github_dir_is_a_floor() {
    ar_ready .github/workflows/ci.yml
    cz_set MAINTAINER_APPROVE_RUNS_DENY_GLOBS "scripts/**"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: it changes .github/workflows/ci.yml, which matches the refused pattern .github/**."
    expect_no_approval
}
cz_case "approve-runs: .github/** is refused even when the profile's list leaves it out" case_github_dir_is_a_floor

case_nested_github_dir_is_a_floor() {
    ar_ready docs/a.md crates/x/.GitHub/workflows/ci.yml
    cz_set MAINTAINER_APPROVE_RUNS_DENY_GLOBS "scripts/**"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: it changes crates/x/.GitHub/workflows/ci.yml, which matches the refused pattern **/.github/**."
    expect_no_approval
}
cz_case "approve-runs: a .github directory below another directory is refused too, in any case" case_nested_github_dir_is_a_floor

case_profile_list_is_used() {
    ar_ready scripts/x.sh
    cz_set MAINTAINER_APPROVE_RUNS_DENY_GLOBS "scripts/**, docs/**"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: it changes scripts/x.sh, which matches the refused pattern scripts/**."
}
cz_case "approve-runs: a list set in the profile widens what is refused, separated by commas or spaces" case_profile_list_is_used

# --- 9. the workflow invariants of the base branch (issue 333) ---------------------------------------------
#
# Approving a fork's run is safe while an approved run holds no secret and no write token. That holds when no workflow
# is triggered by `pull_request_target` or `workflow_run`, every workflow file declares a top-level `permissions:` block,
# and the repository's default workflow token is read-only. The verb reads all three of the base branch at call time, after
# the file list and before the run list, and refuses with exit 3 naming the file when one fails or cannot be read. One row
# per invariant that flips the verb from approving to refusing, then the unreadable answers. AR_INV_RAN counts the rows
# that ran: a row that stops running is a failure and not a smaller number of passes.
AR_INV_RAN=0
INV_TAIL="  A maintainer reads that workflow before any run is approved."
INV_TOKEN_TAIL="  A maintainer reads that setting before any run is approved."
inv_started() { AR_INV_RAN=$((AR_INV_RAN + 1)); }
# The verb stopped before it listed a run: nothing was approved and no run list was read.
expect_inv_stopped() { cz_expect_stdout_empty; expect_no_approval; cz_expect_gh_count "head_sha=" 0; }
inv_unreadable() { printf 'maintainer-merge: will not approve runs of #7: could not read %s, so I cannot say what an approved fork run could hold. Nothing was approved.' "$1"; }

case_inv_pull_request_target() {
    inv_started; ar_ready
    cz_gh api-wf.docs.yaml $'name: docs\non:\n  pull_request_target:\npermissions:\n  contents: read'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr \
        "maintainer-merge: will not approve runs of #7: .github/workflows/docs.yaml on main names pull_request_target, so an approved fork run could hold a secret or a write token." \
        "$INV_TAIL"
    expect_inv_stopped
    cz_expect_gh_count "permissions/workflow" 0
}
cz_case "approve-runs: a workflow with a pull_request_target trigger is exit 3 naming the file; no token or run is read and none approved" case_inv_pull_request_target

case_inv_workflow_run() {
    inv_started; ar_ready
    cz_gh api-wf.ci.yml $'name: ci\non:\n  workflow_run:\n    workflows: [build]\npermissions:\n  contents: read'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr \
        "maintainer-merge: will not approve runs of #7: .github/workflows/ci.yml on main names workflow_run, so an approved fork run could hold a secret or a write token." \
        "$INV_TAIL"
    expect_inv_stopped
}
cz_case "approve-runs: a workflow with a workflow_run trigger is exit 3 naming the file" case_inv_workflow_run

case_inv_trigger_in_a_comment() {
    inv_started; ar_ready
    cz_gh api-wf.ci.yml $'name: ci\n# this once ran on pull_request_target\non:\n  pull_request:\npermissions:\n  contents: read'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: .github/workflows/ci.yml on main names pull_request_target, so an approved fork run could hold a secret or a write token."
    expect_inv_stopped
}
cz_case "approve-runs: the trigger word in a comment trips the text match, the safe direction" case_inv_trigger_in_a_comment

case_inv_trigger_in_capitals() {
    inv_started; ar_ready
    cz_gh api-wf.ci.yml $'name: ci\non:\n  Pull_Request_Target:\npermissions:\n  contents: read'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: .github/workflows/ci.yml on main names pull_request_target, so an approved fork run could hold a secret or a write token."
    expect_inv_stopped
}
cz_case "approve-runs: the trigger word is matched in any case" case_inv_trigger_in_capitals

case_inv_permissions_only_in_a_job() {
    inv_started; ar_ready
    cz_gh api-wf.ci.yml $'name: ci\non:\n  pull_request:\njobs:\n  test:\n    permissions:\n      contents: read\n    runs-on: ubuntu-latest'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr \
        "maintainer-merge: will not approve runs of #7: .github/workflows/ci.yml on main has no top-level permissions: block, so its token takes the repository default." \
        "$INV_TAIL"
    expect_inv_stopped
    cz_expect_gh_count "permissions/workflow" 0
}
cz_case "approve-runs: a workflow whose only permissions: block is inside a job has no top-level block, exit 3 naming the file" case_inv_permissions_only_in_a_job

case_inv_permissions_in_a_comment() {
    inv_started; ar_ready
    cz_gh api-wf.docs.yaml $'name: docs\non:\n  pull_request:\n#permissions:\n#  contents: read\njobs:\n  docs:\n    runs-on: ubuntu-latest'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: .github/workflows/docs.yaml on main has no top-level permissions: block, so its token takes the repository default."
    expect_inv_stopped
}
cz_case "approve-runs: a commented-out permissions: block is no block" case_inv_permissions_in_a_comment

case_inv_permissions_word_without_a_value_gap() {
    inv_started; ar_ready
    cz_gh api-wf.docs.yaml $'name: docs\non:\n  pull_request:\npermissions:read\njobs:\n  docs:\n    runs-on: ubuntu-latest'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: .github/workflows/docs.yaml on main has no top-level permissions: block, so its token takes the repository default."
    expect_inv_stopped
}
cz_case "approve-runs: a line that starts with permissions: and no space after the colon is not the key" case_inv_permissions_word_without_a_value_gap

case_inv_permissions_with_crlf_lines() {
    inv_started; ar_ready; ar_ready_readback_clears
    cz_gh api-wf.docs.yaml $'name: docs\r\non:\r\n  pull_request:\r\npermissions:\r\n  contents: read\r\njobs:\r\n  docs:\r\n    runs-on: ubuntu-latest'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_gh_count "/approve" 1
}
cz_case "approve-runs: a workflow file with CRLF line ends and a permissions: block is accepted" case_inv_permissions_with_crlf_lines

case_inv_permissions_empty_mapping() {
    inv_started; ar_ready; ar_ready_readback_clears
    cz_gh api-wf.docs.yaml $'name: docs\non:\n  pull_request:\npermissions: {}\njobs:\n  docs:\n    runs-on: ubuntu-latest'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_gh_count "/approve" 1
}
cz_case "approve-runs: permissions: {} on the top level is a block, the strictest one, and is accepted" case_inv_permissions_empty_mapping

case_inv_token_is_write() {
    inv_started; ar_ready
    cz_gh api-wftoken '{"default_workflow_permissions":"write","can_approve_pull_request_reviews":false}'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr \
        "maintainer-merge: will not approve runs of #7: the default workflow token of o/r is write, not read (actions/permissions/workflow), so an approved fork run could hold a write token." \
        "$INV_TOKEN_TAIL"
    expect_inv_stopped
}
cz_case "approve-runs: a default workflow token that is not read-only is exit 3 naming the setting" case_inv_token_is_write

case_inv_token_unreadable() {
    inv_started; ar_ready
    cz_gh api-wftoken "gh: Resource not accessible by integration (HTTP 403)" 1
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr "$(inv_unreadable 'the default workflow token of o/r (actions/permissions/workflow)')"
    expect_inv_stopped
}
cz_case "approve-runs: a default token setting that cannot be read is exit 3, not a pass" case_inv_token_unreadable

for body in '{}' '[]' 'not json' '{"default_workflow_permissions":null}' '{"default_workflow_permissions":["read"]}' '{"default_workflow_permissions":"Read"}'; do
    case_inv_token_odd_answer() {
        inv_started; ar_ready
        cz_gh api-wftoken "$body"
        cz_mm approve-runs 7 "$H"
        cz_expect_rc 3
        cz_expect_stderr "$(inv_unreadable 'the default workflow token of o/r (actions/permissions/workflow)')"
        expect_inv_stopped
    }
    cz_case "approve-runs: the token answer '$body' is not the value read, so it refuses as unreadable" case_inv_token_odd_answer
done

case_inv_listing_unreadable() {
    inv_started; ar_ready
    cz_gh api-wfdir "gh: Not Found (HTTP 404)" 1
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr "$(inv_unreadable 'the list of workflow files of o/r on main (.github/workflows)')"
    expect_inv_stopped
    cz_expect_gh_count "permissions/workflow" 0
}
cz_case "approve-runs: a workflow directory that cannot be listed is exit 3" case_inv_listing_unreadable

case_inv_listing_not_a_list() {
    inv_started; ar_ready
    cz_gh api-wfdir '{"message":"Not Found"}'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr "$(inv_unreadable 'the list of workflow files of o/r on main (.github/workflows)')"
    expect_inv_stopped
}
cz_case "approve-runs: an answer that is not a list of directory entries is unreadable" case_inv_listing_not_a_list

case_inv_listing_holds_no_workflow() {
    inv_started; ar_ready
    cz_gh api-wfdir "$(ar_listing README.md notes.txt)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr "$(inv_unreadable 'a workflow file in .github/workflows on main (it lists none)')"
    expect_inv_stopped
    cz_expect_gh_count "permissions/workflow" 0
}
cz_case "approve-runs: a listing with no .yml or .yaml file proves nothing and refuses" case_inv_listing_holds_no_workflow

case_inv_file_unreadable() {
    inv_started; ar_ready
    cz_gh api-wf.docs.yaml "gh: HTTP 502" 1
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr "$(inv_unreadable '.github/workflows/docs.yaml on main')"
    expect_inv_stopped
}
cz_case "approve-runs: a workflow file that cannot be read is exit 3 naming it" case_inv_file_unreadable

case_inv_file_is_a_symlink() {
    inv_started; ar_ready
    cz_gh api-wfdir "$(ar_listing ci.yml docs.yaml:symlink)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr "$(inv_unreadable '.github/workflows/docs.yaml on main (its type is symlink, not file)')"
    expect_inv_stopped
}
cz_case "approve-runs: a workflow entry that is not a plain file is exit 3 naming it" case_inv_file_is_a_symlink

case_inv_file_name_is_odd() {
    inv_started; ar_ready
    cz_gh api-wfdir "$(ar_listing ci.yml $'a b\n.yml')"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr "$(inv_unreadable '.github/workflows/a b\x0a.yml on main (its name is not a plain file name)')"
    cz_check "stderr lines" "$(wc -l < "$CZ_CASE/stderr" | tr -d ' ')" 1
    expect_inv_stopped
}
cz_case "approve-runs: a workflow name with a space or a newline is never put in a URL, and is printed escaped" case_inv_file_name_is_odd

case_inv_first_file_in_name_order_is_named() {
    inv_started; ar_ready
    cz_gh api-wfdir "$(ar_listing docs.yaml ci.yml)"
    cz_gh api-wf.ci.yml $'name: ci\non:\n  pull_request:\njobs: {}'
    cz_gh api-wf.docs.yaml $'name: docs\non:\n  pull_request_target:\njobs: {}'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: .github/workflows/ci.yml on main has no top-level permissions: block, so its token takes the repository default."
    cz_expect_gh_count "docs.yaml" 0
    expect_inv_stopped
}
cz_case "approve-runs: workflow files are read in name order whatever order GitHub lists them, and the first failure is the one named" case_inv_first_file_in_name_order_is_named

case_inv_reads_the_base_branch_of_the_pull_request() {
    inv_started; ar_ready; ar_ready_readback_clears
    cz_gh api-pull "$(ar_pr "$H" open 2 "$FORK" o/r release/1.2)"
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 0
    cz_expect_gh_log "$A_SWITCH" "$A_USER" "$A_PULL" "$A_FILES" "$A_PULL" \
        "$(a_wfdir release/1.2)" "$(a_wf ci.yml release/1.2)" "$(a_wf docs.yaml release/1.2)" "$A_TOKEN" \
        "$A_RUNS" "$(a_post 101)" "$A_RUNS"
}
cz_case "approve-runs: the workflows are read on the base branch of the pull request, not on a fixed name" case_inv_reads_the_base_branch_of_the_pull_request

for bad_base in 'a b' 'x;y' ''; do
    case_inv_base_branch_not_plain() {
        inv_started; ar_ready
        cz_gh api-pull "$(ar_pr "$H" open 2 "$FORK" o/r "$bad_base")"
        cz_mm approve-runs 7 "$H"
        cz_expect_rc 1
        cz_expect_stderr_first "maintainer-merge: could not read 'base_ref' of #7 from GitHub, so I will not approve its runs"
        expect_inv_stopped
        cz_expect_gh_count "contents" 0
    }
    cz_case "approve-runs: the base branch name '$bad_base' is not read into a URL; the verb refuses naming base_ref" case_inv_base_branch_not_plain
done

case_inv_a_rehearsal_refuses_too() {
    inv_started; ar_ready
    cz_set MAINTAINER_POST off
    cz_gh api-wftoken '{"default_workflow_permissions":"write"}'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: the default workflow token of o/r is write, not read (actions/permissions/workflow), so an approved fork run could hold a write token."
    expect_inv_stopped
}
cz_case "approve-runs: POST=off refuses what a live call refuses, so a rehearsal never reports a run it would approve on a broken repository" case_inv_a_rehearsal_refuses_too

case_inv_checked_when_nothing_is_held() {
    inv_started; ar_ready
    cz_gh api-runs "$(ar_page 0)"
    cz_gh api-wftoken '{"default_workflow_permissions":"write"}'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: the default workflow token of o/r is write, not read (actions/permissions/workflow), so an approved fork run could hold a write token."
    expect_inv_stopped
}
cz_case "approve-runs: the invariants are read before the run list, so a repository that fails one is refused even when no run waits" case_inv_checked_when_nothing_is_held

case_inv_come_after_the_file_list() {
    inv_started; ar_ready .github/x.yml
    cz_gh api-wftoken '{"default_workflow_permissions":"write"}'
    cz_mm approve-runs 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not approve runs of #7: it changes .github/x.yml, which matches the refused pattern .github/**."
    cz_expect_gh_count "contents" 0
    cz_expect_gh_count "permissions/workflow" 0
    expect_inv_stopped
}
cz_case "approve-runs: a refused path is named before the invariants are read, so the first reason a maintainer sees is the pull request's" case_inv_come_after_the_file_list

# One case that counts the rows above, so a row that stopped running, or a loop that ran no iteration, fails here.
case_inv_every_row_ran() { cz_check "the workflow-invariant rows that ran" "$AR_INV_RAN" 31; }
cz_case "approve-runs: all 31 rows of the workflow invariants ran" case_inv_every_row_ran

cz_finish
