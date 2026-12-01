#!/usr/bin/env bash
# a setting of the wait that is not a whole number of seconds refuses before anything is enqueued.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_env MAINTAINER_MERGE_QUEUE_WAIT_SECONDS soon
export MX_RULES="merge_queue"
mx_merge_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
