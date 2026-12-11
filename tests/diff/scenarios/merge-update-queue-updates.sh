#!/usr/bin/env bash
# update on a base branch with a merge queue puts the update like on any other base: the queue rules are never read for it.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" README.md "base"
mx_pr_origin 5
MX_UPDATE_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_env MAINTAINER_UPDATE_READBACK_WAIT 0
export MX_RULES="merge_queue"
export MX_U_AFTER='{"headRefOid":"fedcba9876543210fedcba9876543210fedcba98","mergeStateStatus":"CLEAN","reviewDecision":"APPROVED","author":{"login":"alice"},"isCrossRepository":false,"maintainerCanModify":false}'
mx_update_gh 5 BEHIND APPROVED alice
mx_receipt 5 "$MX_UPDATE_HEAD" observed "guard mutated, went red"
mx_run bin/maintainer-merge update 5
