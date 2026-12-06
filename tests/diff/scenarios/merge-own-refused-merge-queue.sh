#!/usr/bin/env bash
# path B on a branch whose rules hold a merge queue: --admin would merge past the queue, so exit 3 and the maintainer merges it.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_STATE=BLOCKED MX_O_PROT=none
export MX_O_RULES='{"type":"pull_request","ruleset_id":26109445,"parameters":{"required_approving_review_count":1}}
{"type":"merge_queue","ruleset_id":26109445,"parameters":{"grouping_strategy":"ALLGREEN"}}'
export MX_O_ACTORS='[{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"pull_request"}]'
export MX_RULES="deletion merge_queue pull_request"
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
