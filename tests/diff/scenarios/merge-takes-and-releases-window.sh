#!/usr/bin/env bash
# merge takes the merge window before gh pr merge and gives it back after the merge; the actor's own window from its update does not stop it.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_merge_gh "$MX_HEAD"
mx_window interactive "update #3"
mx_run bin/maintainer-merge merge 5
