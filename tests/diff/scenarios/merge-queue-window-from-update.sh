#!/usr/bin/env bash
# merge into a queue with a window the actor took by its update keeps that window through the wait and gives it back after MERGED.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_env MAINTAINER_MERGE_QUEUE_POLL_SECONDS 0
export MX_RULES="merge_queue"
export MX_STATES="OPEN MERGED"
mx_merge_gh "$MX_HEAD"
mx_window interactive "update #3"
mx_run bin/maintainer-merge merge 5
