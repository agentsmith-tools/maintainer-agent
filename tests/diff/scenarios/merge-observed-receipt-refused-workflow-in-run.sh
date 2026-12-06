#!/usr/bin/env bash
# merge, in an unattended run, refuses an observed receipt for a pull request that changes a workflow file (exit 3).
mx_merge_env
mx_env PROD_GLOBS 'crates/*/src/* .github/*'
mx_env MAINTAINER_IN_RUN review
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
MX_WF_FILES="$(mx_wf_files .github/workflows/ci.yml:modified:pin crates/x/src/lib.rs:modified:run)"
export MX_WF_FILES
mx_workflow_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
