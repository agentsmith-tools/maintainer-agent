#!/usr/bin/env bash
# alice's pull request, APPROVED, with testuser's approval on an older commit: no standing approval at the head, exit 1, nothing merged.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_APPROVED_AT=1111111111111111111111111111111111111111
mx_merge_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
