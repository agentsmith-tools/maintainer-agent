#!/usr/bin/env bash
# the head of the pull request moves while path B reads its changed files, so the list may describe another commit: exit 1, nothing merged.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_STATE=BLOCKED MX_O_PROT=1 MX_O_PULL_HEAD2=3333333333333333333333333333333333333333
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
