#!/usr/bin/env bash
# POST=off under a merge queue says it would enqueue and wait, and enqueues nothing.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_env MAINTAINER_POST off
export MX_RULES="merge_queue"
mx_merge_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
