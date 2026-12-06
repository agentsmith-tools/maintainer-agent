#!/usr/bin/env bash
# merge refuses a workflow receipt beside a file under .github/workflows/ that is not a .yml or .yaml file (exit 3).
mx_merge_env
mx_env PROD_GLOBS 'crates/*/src/* .github/*'
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" .github/workflows/ci.yml "name: ci"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" workflow "workflow change of blank lines, whole-line comments and action pins only"
MX_WF_FILES="$(mx_wf_files .github/workflows/ci.yml:modified:pin .github/workflows/run.sh:modified:run)"
export MX_WF_FILES
mx_workflow_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
