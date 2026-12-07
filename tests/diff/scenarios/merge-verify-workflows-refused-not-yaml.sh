#!/usr/bin/env bash
# verify-workflows refuses a file under .github/workflows/ that is not a .yml or .yaml file, with exit 3.
mx_merge_env
MX_WF_FILES="$(mx_wf_files .github/workflows/run.sh:modified:comment)"
MX_WF_HEAD="$(mx_wf_head comment)"
export MX_WF_FILES MX_WF_HEAD
mx_workflow_gh "$MX_A_HEAD"
mx_run bin/maintainer-merge verify-workflows 5 "$MX_A_HEAD"
