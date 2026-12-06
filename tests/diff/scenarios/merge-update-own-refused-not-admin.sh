#!/usr/bin/env bash
# update of a pull request of the gate account's own whose base requires a review, by an account that is not an admin: exit 3, no PUT.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_env MAINTAINER_UPDATE_READBACK_WAIT 0
export MX_O_STATE=BEHIND
export MX_O_PROT=1 MX_O_ADMIN=false
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge update 5
