#!/usr/bin/env bash
# a pull request the gate account opened whose head commit names testuser as author and committer, but mallory pushed it: exit 3 before the base is read (issue 331).
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_ACTIVITY="{\"type\":\"push\",\"actor\":\"mallory\",\"after\":\"$MX_HEAD\"}
{\"type\":\"branch_creation\",\"actor\":\"testuser\",\"after\":\"1111111111111111111111111111111111111111\"}"
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
