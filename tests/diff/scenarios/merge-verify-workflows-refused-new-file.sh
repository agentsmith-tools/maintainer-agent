#!/usr/bin/env bash
# verify-workflows refuses a workflow file that is added, with exit 3.
mx_merge_env
MX_WF_FILES="$(mx_wf_files .github/workflows/new.yml:added:pin)"
export MX_WF_FILES
mx_workflow_gh "$MX_A_HEAD"
mx_run bin/maintainer-merge verify-workflows 5 "$MX_A_HEAD"
