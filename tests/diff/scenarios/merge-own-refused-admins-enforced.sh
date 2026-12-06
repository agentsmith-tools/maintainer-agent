#!/usr/bin/env bash
# classic protection that asks for a review and enforces it on admins refuses a pull request of the gate account's own with exit 3.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_PROT=1 MX_O_ENFORCE=true
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
