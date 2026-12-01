#!/usr/bin/env bash
# merge into a branch with a merge queue enqueues without --delete-branch, reads the state until MERGED, and only then says merged, spends the receipt and gives the window back.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_env MAINTAINER_MERGE_QUEUE_POLL_SECONDS 0
export MX_RULES="deletion merge_queue pull_request"
export MX_STATES="OPEN OPEN MERGED"
mx_merge_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
