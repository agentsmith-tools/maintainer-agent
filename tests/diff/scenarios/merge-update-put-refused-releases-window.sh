#!/usr/bin/env bash
# update gives the merge window back when GitHub refuses the PUT: a failed update holds nobody up.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" README.md "base"
mx_pr_origin 5
MX_UPDATE_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
export MX_U_PUT_RC=1
mx_update_gh 5 BEHIND APPROVED alice
mx_receipt 5 "$MX_UPDATE_HEAD" observed "guard mutated, went red"
mx_run bin/maintainer-merge update 5
