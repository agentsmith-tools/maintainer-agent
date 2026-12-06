#!/usr/bin/env bash
# path B on a ruleset whose pull_request rule names required reviewers, which --admin would skip: exit 3 before the admin flag is read.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_STATE=BLOCKED MX_O_PROT=none
export MX_O_RULES='{"type":"pull_request","ruleset_id":26109445,"parameters":{"required_approving_review_count":1,"required_reviewers":[{"reviewer":{"id":3,"type":"Team"},"minimum_approvals":1,"file_patterns":["*"]}]}}
{"type":"required_status_checks","ruleset_id":26109445,"parameters":{"required_status_checks":[{"context":"rust","integration_id":15368}]}}'
export MX_O_ACTORS='[{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"pull_request"}]'
export MX_O_RUNS='{"app_id":15368,"conclusion":"success","name":"rust","status":"completed"}'
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
