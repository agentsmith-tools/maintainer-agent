#!/usr/bin/env bash
# somebody else's pull request on a base that requires no review: reviewDecision is empty, testuser approved the head and bob asked for changes at it, so exit 3 (issue 331).
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
export MX_O_AUTHOR=alice
export MX_O_REVIEWS="{\"user\":{\"login\":\"testuser\"},\"state\":\"APPROVED\",\"commit_id\":\"$MX_HEAD\"}
{\"user\":{\"login\":\"bob\"},\"state\":\"CHANGES_REQUESTED\",\"commit_id\":\"$MX_HEAD\"}"
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
