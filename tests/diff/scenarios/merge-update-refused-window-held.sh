#!/usr/bin/env bash
# update refuses with exit 3 while another actor holds the merge window, and names the holder, its note and the expiry.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" README.md "base"
mx_pr_origin 5
MX_UPDATE_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_update_gh 5 BEHIND APPROVED alice
mx_receipt 5 "$MX_UPDATE_HEAD" observed "guard mutated, went red"
mx_window run:other "merge #3"
mx_run bin/maintainer-merge update 5
