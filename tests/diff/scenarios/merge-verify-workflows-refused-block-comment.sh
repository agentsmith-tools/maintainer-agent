#!/usr/bin/env bash
# verify-workflows refuses a comment line inside a run: block, which changes the script, with exit 3.
mx_merge_env
MX_WF_FILES="$(mx_wf_files .github/workflows/ci.yml:modified:blockcomment)"
MX_WF_HEAD="$(mx_wf_head blockcomment)"
export MX_WF_FILES MX_WF_HEAD
mx_workflow_gh "$MX_A_HEAD"
mx_run bin/maintainer-merge verify-workflows 5 "$MX_A_HEAD"
