#!/usr/bin/env bash
# merge with POST=off still refuses, exit 3, while another actor holds the merge window.
mx_merge_env
mx_env MAINTAINER_POST off
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_merge_gh "$MX_HEAD"
mx_window run:other "update #3"
mx_run bin/maintainer-merge merge 5
