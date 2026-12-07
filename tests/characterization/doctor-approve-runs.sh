#!/usr/bin/env bash
# Characterization: bin/maintainer-doctor, the workflow facts of a profile that sets APPROVE_RUNS=1
# (issue 333). `maintainer-merge approve-runs` approves a first-time contributor's workflow runs only while
# three facts of the base branch hold: no workflow file names `pull_request_target` or `workflow_run`, every
# workflow file has a top-level `permissions:` block, and the default workflow token is read-only. The verb
# reads them at each call and refuses when one fails. The doctor reads the same three facts of main once and
# reports each on its own line, so a repository that changed under the profile shows before a pull request waits.
#
# A fact that fails or cannot be read is a warning: the verb refuses, nothing breaks. An ok line appears only for
# a fact that was read in every file it covers. A profile without APPROVE_RUNS=1 makes no call.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib-dr.sh"
dr_init

WF_OK=$'name: ci\non:\n  pull_request:\npermissions:\n  contents: read\njobs:\n  test:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: read\n    steps:\n      - run: make test'
AW_TOKEN_READ='{"default_workflow_permissions":"read","can_approve_pull_request_reviews":false}'

# aw_listing NAME[:TYPE]...: what `gh api repos/o/r/contents/.github/workflows?ref=main` prints.
aw_listing() {
    python3 -I -c '
import json, sys
out = []
for a in sys.argv[1:]:
    name, _, kind = a.partition(":")
    out.append({"name": name, "path": ".github/workflows/" + name, "type": kind or "file"})
print(json.dumps(out))' "$@"
}

# aw_ready: a profile that sets APPROVE_RUNS=1, two healthy workflows (README.md is listed and has no answer of
# its own, so a program that reads a file that is no workflow makes a call nobody planned and fails the case),
# and a read-only token.
aw_ready() {
    dr_install
    dr_p APPROVE_RUNS 1
    cz_gh wf-dir "$(aw_listing ci.yml docs.yaml README.md)"
    cz_gh wf.ci.yml "$WF_OK"
    cz_gh wf.docs.yaml "$WF_OK"
    cz_gh wf-token "$AW_TOKEN_READ"
}

AW_OK_TRIGGER="approve-runs: no workflow file on main of o/r names pull_request_target or workflow_run (2 read)"
AW_OK_PERMISSIONS="approve-runs: every workflow file on main of o/r has a top-level permissions: block (2 read)"
AW_OK_TOKEN="approve-runs: the default workflow token of o/r is read-only"
AW_FIX_TRIGGER="remove that trigger from the workflow; the verb stays refused while one workflow names it"
AW_FIX_PERMISSIONS="add a top-level permissions: block to that workflow"
AW_FIX_TOKEN="set the default workflow permissions of o/r to read (Settings, Actions, General)"
AW_FIX_LIST="gh api repos/o/r/contents/.github/workflows?ref=main"
AW_FIX_TOKEN_READ="gh api repos/o/r/actions/permissions/workflow"
aw_trigger_msg() { printf 'approve-runs: .github/workflows/%s on main names %s, so the verb refuses every pull request' "$1" "$2"; }
aw_perm_msg() { printf 'approve-runs: .github/workflows/%s on main has no top-level permissions: block, so the verb refuses every pull request' "$1"; }
aw_unread_msg() { printf 'approve-runs: could not read %s, so whether the verb can approve a run is unknown' "$1"; }
AW_TOKEN_UNREAD="$(aw_unread_msg 'the default workflow token of o/r (actions/permissions/workflow)')"

# aw_expected LINE...: the healthy report with LINE... (already formatted) after the line about main's runs.
aw_expected() {
    local line marker; marker="$(dr_line_ok "no workflow on main has been red for 6h or more")"
    dr_exp_healthy | head -n -2 | while IFS= read -r line; do
        printf '%s\n' "$line"
        [ "$line" = "$marker" ] && printf '%s\n' "$@"
    done
}

# --- the three facts hold ------------------------------------------------------

case_all_hold() {
    aw_ready
    dr_doctor
    cz_expect_rc 0
    cz_expect_stdout "$(aw_expected "$(dr_exp_ok "$AW_OK_TRIGGER")" "$(dr_exp_ok "$AW_OK_PERMISSIONS")" "$(dr_exp_ok "$AW_OK_TOKEN")"; dr_exp_sum 41 0 0)"
    cz_expect_stderr_empty
}
dr_case "approve-runs facts: three ok lines after the runs line when every workflow and the token pass" case_all_hold

case_all_hold_gh_calls() {
    aw_ready
    dr_doctor
    cz_expect_rc 0
    cz_expect_gh_log \
        "$(cz_argv api user --jq .login)" \
        "$(cz_argv run list --repo o/r --branch main --event push --limit 40 --json workflowName,status,conclusion,createdAt,url)" \
        "$(cz_argv api 'repos/o/r/contents/.github/workflows?ref=main')" \
        "$(cz_argv api -H 'Accept: application/vnd.github.raw+json' 'repos/o/r/contents/.github/workflows/ci.yml?ref=main')" \
        "$(cz_argv api -H 'Accept: application/vnd.github.raw+json' 'repos/o/r/contents/.github/workflows/docs.yaml?ref=main')" \
        "$(cz_argv api repos/o/r/actions/permissions/workflow)" \
        "$(cz_argv auth token --user testuser)"
}
dr_case "approve-runs facts: the gh calls are the listing of main, each yml and yaml file whole, then the token setting" case_all_hold_gh_calls

case_listing_order() {
    aw_ready
    cz_gh wf-dir "$(aw_listing docs.yaml README.md ci.yml)"
    dr_doctor
    cz_expect_rc 0
    cz_expect_gh_log \
        "$(cz_argv api user --jq .login)" \
        "$(cz_argv run list --repo o/r --branch main --event push --limit 40 --json workflowName,status,conclusion,createdAt,url)" \
        "$(cz_argv api 'repos/o/r/contents/.github/workflows?ref=main')" \
        "$(cz_argv api -H 'Accept: application/vnd.github.raw+json' 'repos/o/r/contents/.github/workflows/ci.yml?ref=main')" \
        "$(cz_argv api -H 'Accept: application/vnd.github.raw+json' 'repos/o/r/contents/.github/workflows/docs.yaml?ref=main')" \
        "$(cz_argv api repos/o/r/actions/permissions/workflow)" \
        "$(cz_argv auth token --user testuser)"
}
dr_case "approve-runs facts: the files are read in name order whatever order GitHub lists them" case_listing_order

case_off_by_default() {
    dr_install
    dr_p APPROVE_RUNS 0
    dr_doctor
    cz_expect_rc 0
    cz_expect_stdout "$(dr_exp_healthy)"
    cz_expect_gh_count "workflows" 0
    cz_expect_gh_count "permissions" 0
}
dr_case "approve-runs facts: APPROVE_RUNS=0 prints nothing about them and never asks gh" case_off_by_default

case_no_slug() {
    aw_ready
    dr_p_unset REPO_SLUG
    dr_doctor
    cz_expect_rc 0
    dr_lacks "approve-runs"
    cz_expect_gh_count "workflows" 0
    cz_expect_gh_count "permissions" 0
}
dr_case "approve-runs facts: a profile with no REPO_SLUG skips them and never asks gh" case_no_slug

case_no_gh() {
    aw_ready
    dr_absent gh
    dr_expect_missing gh
    dr_p REQUIRED_COMMANDS "git"
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "gh not installed" "install the GitHub CLI"
    dr_lacks "approve-runs"
}
dr_case "approve-runs facts: without gh on PATH they are skipped, and the missing gh is the report's one finding about it" case_no_gh

# --- a workflow names a trigger ------------------------------------------------

case_trigger_target() {
    aw_ready
    cz_gh wf.docs.yaml $'name: x\non:\n  pull_request_target:\npermissions: {}'
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "$(aw_trigger_msg docs.yaml pull_request_target)" "$AW_FIX_TRIGGER"
    dr_has_finding ok "$AW_OK_TOKEN"
    dr_lacks "no workflow file on main"
    dr_lacks "has a top-level permissions: block"
    dr_summary 39 1 0
}
dr_case "approve-runs facts: pull_request_target in a workflow is a warning naming the file, and the permissions fact is not claimed" case_trigger_target

case_trigger_run() {
    aw_ready
    cz_gh wf.ci.yml $'name: x\non: push\n# runs after workflow_run of another\npermissions: {}'
    dr_doctor
    dr_has_finding warn "$(aw_trigger_msg ci.yml workflow_run)" "$AW_FIX_TRIGGER"
    dr_lacks "no workflow file on main"
}
dr_case "approve-runs facts: workflow_run anywhere in a workflow, a comment too, is a warning" case_trigger_run

case_trigger_case() {
    aw_ready
    cz_gh wf.ci.yml $'name: x\non:\n  Pull_Request_Target:\npermissions: {}'
    dr_doctor
    dr_has_finding warn "$(aw_trigger_msg ci.yml pull_request_target)" "$AW_FIX_TRIGGER"
}
dr_case "approve-runs facts: a trigger spelt in another letter case is a warning" case_trigger_case

case_two_faults() {
    aw_ready
    cz_gh wf.ci.yml $'on:\n  workflow_run:\npermissions: {}'
    cz_gh wf.docs.yaml $'name: x\non: push'
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "$(aw_trigger_msg ci.yml workflow_run)" "$AW_FIX_TRIGGER"
    dr_has_finding warn "$(aw_perm_msg docs.yaml)" "$AW_FIX_PERMISSIONS"
    dr_has_finding ok "$AW_OK_TOKEN"
    dr_summary 39 2 0
}
dr_case "approve-runs facts: every faulty workflow gets its own warning, not only the first" case_two_faults

# --- a workflow has no permissions block ----------------------------------------

case_no_permissions() {
    aw_ready
    cz_gh wf.ci.yml $'name: ci\non: push\njobs:\n  a:\n    runs-on: x'
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "$(aw_perm_msg ci.yml)" "$AW_FIX_PERMISSIONS"
    dr_has_finding ok "$AW_OK_TRIGGER"
    dr_has_finding ok "$AW_OK_TOKEN"
    dr_lacks "has a top-level permissions: block"
    dr_summary 40 1 0
}
dr_case "approve-runs facts: a workflow with no permissions block is a warning and the trigger fact is still ok" case_no_permissions

case_permissions_nested() {
    aw_ready
    cz_gh wf.docs.yaml $'name: x\non: push\njobs:\n  a:\n    permissions:\n      contents: read\n    runs-on: x'
    dr_doctor
    dr_has_finding warn "$(aw_perm_msg docs.yaml)" "$AW_FIX_PERMISSIONS"
}
dr_case "approve-runs facts: a permissions block inside a job is no top-level block" case_permissions_nested

case_permissions_no_space() {
    aw_ready
    cz_gh wf.docs.yaml $'name: x\non: push\npermissions:read-all\njobs: {}'
    dr_doctor
    dr_has_finding warn "$(aw_perm_msg docs.yaml)" "$AW_FIX_PERMISSIONS"
    dr_lacks "has a top-level permissions: block"
}
dr_case "approve-runs facts: a line that starts with permissions: and no space after the colon is not the key" case_permissions_no_space

case_empty_workflow() {
    aw_ready
    cz_gh wf.ci.yml ""
    dr_doctor
    dr_has_finding warn "$(aw_perm_msg ci.yml)" "$AW_FIX_PERMISSIONS"
    dr_lacks "has a top-level permissions: block"
}
dr_case "approve-runs facts: an empty workflow file has no permissions block and is a warning" case_empty_workflow

# --- the default token ----------------------------------------------------------

case_token_write() {
    aw_ready
    cz_gh wf-token '{"default_workflow_permissions":"write","can_approve_pull_request_reviews":true}'
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "approve-runs: the default workflow token of o/r is write, so the verb refuses every pull request" "$AW_FIX_TOKEN"
    dr_has_finding ok "$AW_OK_TRIGGER"
    dr_has_finding ok "$AW_OK_PERMISSIONS"
    dr_lacks "is read-only"
    dr_summary 40 1 0
}
dr_case "approve-runs facts: a write default token is a warning and the workflow facts are still reported" case_token_write

case_token_rc() {
    aw_ready
    cz_gh wf-token "" 1
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "$AW_TOKEN_UNREAD" "$AW_FIX_TOKEN_READ"
    dr_lacks "is read-only"
}
dr_case "approve-runs facts: a failing token read is a warning that the setting is unknown" case_token_rc

case_token_garbage() {
    aw_ready
    cz_gh wf-token 'not json'
    dr_doctor
    dr_has_finding warn "$AW_TOKEN_UNREAD" "$AW_FIX_TOKEN_READ"
    dr_lacks "is read-only"
}
dr_case "approve-runs facts: a token answer that is not JSON is unknown" case_token_garbage

case_token_other_value() {
    aw_ready
    cz_gh wf-token '{"default_workflow_permissions":"Read"}'
    dr_doctor
    dr_has_finding warn "$AW_TOKEN_UNREAD" "$AW_FIX_TOKEN_READ"
    dr_lacks "is read-only"
}
dr_case "approve-runs facts: a token value other than read or write, in any other letter case, is unknown" case_token_other_value

case_token_missing_field() {
    aw_ready
    cz_gh wf-token '{"message":"Not Found"}'
    dr_doctor
    dr_has_finding warn "$AW_TOKEN_UNREAD" "$AW_FIX_TOKEN_READ"
    dr_lacks "is read-only"
}
dr_case "approve-runs facts: a token answer without the setting is unknown" case_token_missing_field

# --- the listing of workflow files ----------------------------------------------

AW_LIST_WHAT="the list of workflow files of o/r on main (.github/workflows)"

case_list_rc() {
    aw_ready
    cz_gh wf-dir "" 1
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "$(aw_unread_msg "$AW_LIST_WHAT")" "$AW_FIX_LIST"
    dr_has_finding ok "$AW_OK_TOKEN"
    dr_lacks "no workflow file on main"
    dr_lacks "has a top-level permissions: block"
    cz_expect_gh_count "workflows/" 0
}
dr_case "approve-runs facts: a failing listing is a warning, no file is read, and the token is still reported" case_list_rc

case_list_garbage() {
    aw_ready
    cz_gh wf-dir 'not json'
    dr_doctor
    dr_has_finding warn "$(aw_unread_msg "$AW_LIST_WHAT")" "$AW_FIX_LIST"
    dr_lacks "no workflow file on main"
}
dr_case "approve-runs facts: a listing that is not JSON is unknown" case_list_garbage

case_list_object() {
    aw_ready
    cz_gh wf-dir '{"message":"Not Found"}'
    dr_doctor
    dr_has_finding warn "$(aw_unread_msg "$AW_LIST_WHAT")" "$AW_FIX_LIST"
    dr_lacks "no workflow file on main"
}
dr_case "approve-runs facts: a listing that is an object is unknown" case_list_object

case_list_none() {
    aw_ready
    cz_gh wf-dir "$(aw_listing README.md notes)"
    dr_doctor
    dr_has_finding warn "$(aw_unread_msg 'a workflow file in .github/workflows on main of o/r (it lists none)')" "$AW_FIX_LIST"
    dr_lacks "no workflow file on main"
    dr_lacks "has a top-level permissions: block"
}
dr_case "approve-runs facts: a repository with no workflow file is unknown, never ok" case_list_none

case_list_empty() {
    aw_ready
    cz_gh wf-dir "[]"
    dr_doctor
    dr_has_finding warn "$(aw_unread_msg 'a workflow file in .github/workflows on main of o/r (it lists none)')" "$AW_FIX_LIST"
    dr_lacks "no workflow file on main"
}
dr_case "approve-runs facts: an empty listing is unknown, never ok" case_list_empty

case_list_symlink() {
    aw_ready
    cz_gh wf-dir "$(aw_listing ci.yml docs.yaml:symlink)"
    dr_doctor
    dr_has_finding warn "$(aw_unread_msg '.github/workflows/docs.yaml on main (its type is symlink, not file)')" "$AW_FIX_LIST"
    dr_lacks "no workflow file on main"
    cz_expect_gh_count "workflows/" 0
}
dr_case "approve-runs facts: a workflow entry that is not a plain file is unknown, named, and no file is read" case_list_symlink

case_list_odd_name() {
    aw_ready
    cz_gh wf-dir "$(aw_listing $'x\ny.yml')"
    dr_doctor
    dr_has_finding warn "$(aw_unread_msg '.github/workflows/x\x0ay.yml on main (its name is not a plain file name)')" "$AW_FIX_LIST"
    cz_expect_gh_count "workflows/" 0
}
dr_case "approve-runs facts: an odd workflow name is unknown and printed escaped" case_list_odd_name

case_list_ignores_non_workflows() {
    aw_ready
    cz_gh wf-dir "$(aw_listing ci.yml 'weird name.md:symlink' docs.yaml README.md:dir)"
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "$AW_OK_TRIGGER"
    dr_has_finding ok "$AW_OK_PERMISSIONS"
}
dr_case "approve-runs facts: an entry that is no yml or yaml file is not judged, whatever it is" case_list_ignores_non_workflows

# --- a workflow file cannot be read ---------------------------------------------

case_file_unreadable() {
    aw_ready
    cz_gh wf.ci.yml "" 1
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "$(aw_unread_msg '.github/workflows/ci.yml on main')" "gh api repos/o/r/contents/.github/workflows/ci.yml?ref=main"
    dr_has_finding ok "$AW_OK_TOKEN"
    dr_lacks "no workflow file on main"
    dr_lacks "has a top-level permissions: block"
    cz_expect_gh_count "workflows/docs.yaml" 1
    dr_summary 39 1 0
}
dr_case "approve-runs facts: a file that cannot be read is a warning, the other files are still read, and no ok line is claimed" case_file_unreadable

cz_finish
