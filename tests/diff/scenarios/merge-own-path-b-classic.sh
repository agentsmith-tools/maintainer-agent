#!/usr/bin/env bash
# merge of a pull request of the gate account's own whose base requires 1 review by classic protection that exempts admins (path B): BLOCKED passes, the required check ci is compared with the check runs at the head, and gh pr merge carries --admin.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_STATE=BLOCKED MX_O_DECISION=REVIEW_REQUIRED MX_O_PROT=1
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
