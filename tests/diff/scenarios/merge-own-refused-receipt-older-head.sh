#!/usr/bin/env bash
# a pull request the gate account opened, on a receipt earned before a later docs-only commit: exit 3, since nobody approved the later commit (issue 331).
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
MX_VERIFIED="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_commit "$MX_REPO" "docs" docs/later.md "later"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_VERIFIED" observed "guard mutated, went red"
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
