#!/usr/bin/env bash
# an empty rule list from a read that worked is a branch with no rules, so no queue: the merge keeps --delete-branch and reads no state.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_RULES=""
mx_merge_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
