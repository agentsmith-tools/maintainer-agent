#!/usr/bin/env bash
# merge refuses with exit 1 when the merge window file cannot be read, and merges nothing.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_merge_gh "$MX_HEAD"
mkdir -p "$MX_STATE/leases"
printf 'not a lease\n' > "$MX_STATE/leases/window.json"
mx_run bin/maintainer-merge merge 5
