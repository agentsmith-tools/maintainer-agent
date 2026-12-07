#!/usr/bin/env bash
# path B through a ruleset that names the gate account by its id among other actors: gh api user --jq .id is read once and matched.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_PROT=none
export MX_O_RULES='{"type":"pull_request","ruleset_id":9,"parameters":{"required_approving_review_count":2}}
{"type":"required_status_checks","ruleset_id":9,"parameters":{"required_status_checks":[{"context":"ci","integration_id":15368}]}}'
export MX_O_ACTORS='[{"actor_id":17,"actor_type":"Team","bypass_mode":"always"},{"actor_id":4242,"actor_type":"User","bypass_mode":"always"}]'
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
