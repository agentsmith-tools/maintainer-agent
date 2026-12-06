#!/usr/bin/env bash
# path B found no merge queue among the rules, and the read of the rule types just before the merge finds one: exit 3, nothing merged.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_STATE=BLOCKED MX_O_PROT=1
export MX_RULES="merge_queue"
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
