#!/usr/bin/env bash
# path B through a ruleset that lets the admin role bypass and requires the check rust: the check run of rust at the head passed, so --admin merges.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_STATE=BLOCKED MX_O_PROT=none
export MX_O_RULES='{"type":"deletion","ruleset_id":26109445}
{"type":"pull_request","ruleset_id":26109445,"parameters":{"required_approving_review_count":1,"required_review_thread_resolution":false,"require_code_owner_review":false}}
{"type":"required_status_checks","ruleset_id":26109445,"parameters":{"required_status_checks":[{"context":"rust","integration_id":15368}]}}'
export MX_O_ACTORS='[{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"pull_request"}]'
export MX_O_RUNS='{"app_id":15368,"conclusion":"success","name":"rust","status":"completed"}'
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
