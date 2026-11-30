#!/usr/bin/env bash
# update refuses with exit 1 when the merge window file cannot be read: the question was not answered.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" README.md "base"
mx_pr_origin 5
MX_UPDATE_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_update_gh 5 BEHIND APPROVED alice
mx_receipt 5 "$MX_UPDATE_HEAD" observed "guard mutated, went red"
mkdir -p "$MX_STATE/leases"
printf 'not a lease\n' > "$MX_STATE/leases/window.json"
mx_run bin/maintainer-merge update 5
