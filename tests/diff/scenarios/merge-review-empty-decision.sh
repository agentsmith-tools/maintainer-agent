#!/usr/bin/env bash
# alice's pull request on a base that requires no review: reviewDecision is empty, testuser approved the head, so it merges with no --admin.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_DECISION=''
mx_merge_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
