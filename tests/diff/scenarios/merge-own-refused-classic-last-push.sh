#!/usr/bin/env bash
# path B on classic protection that asks somebody else to approve the last push, which --admin would skip: exit 3 before the admin flag is read.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_STATE=BLOCKED
export MX_O_PROT_JSON='{"required_pull_request_reviews":{"required_approving_review_count":1,"require_last_push_approval":true},"enforce_admins":{"enabled":false},"required_status_checks":{"strict":false,"contexts":["ci"],"checks":[{"context":"ci","app_id":15368}]}}'
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
