#!/usr/bin/env bash
# update on a free window takes it before the PUT and, once the read-back shows the head moved, keeps it for the merge.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" README.md "base"
mx_pr_origin 5
MX_UPDATE_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_env MAINTAINER_UPDATE_READBACK_WAIT 0
export MX_U_AFTER='{"headRefOid":"fedcba9876543210fedcba9876543210fedcba98","mergeStateStatus":"BLOCKED","reviewDecision":"APPROVED","author":{"login":"alice"},"isCrossRepository":false,"maintainerCanModify":false}'
mx_update_gh 5 BEHIND APPROVED alice
mx_receipt 5 "$MX_UPDATE_HEAD" observed "guard mutated, went red"
mx_run bin/maintainer-merge update 5
