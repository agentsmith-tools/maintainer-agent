#!/usr/bin/env bash
# path B refuses a pull request that changes a path the profile reserves, so --admin never merges what nobody reviewed there: exit 3, nothing merged.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_STATE=BLOCKED MX_O_PROT=1
export MX_O_FILES='[{"filename":"docs/a.md","status":"modified"},{"filename":"bin/maintainer-merge","status":"modified"}]' MX_O_CHANGED=2
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
