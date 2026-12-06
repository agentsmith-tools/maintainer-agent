#!/usr/bin/env bash
# merge of a pull request the gate account opened, on a base that requires no approving review (issue 331, path A): no approval, a plain merge.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
