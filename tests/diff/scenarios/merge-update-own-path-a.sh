#!/usr/bin/env bash
# update of a BEHIND pull request the gate account opened, on a base that requires no review (path A): the PUT runs, and the read-back says no approval was dismissed.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_env MAINTAINER_UPDATE_READBACK_WAIT 0
export MX_O_STATE=BEHIND
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge update 5
