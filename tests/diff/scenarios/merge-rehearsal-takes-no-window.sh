#!/usr/bin/env bash
# merge with POST=off and a free window prints the window it would take, takes nothing and merges nothing.
mx_merge_env
mx_env MAINTAINER_POST off
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_merge_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
