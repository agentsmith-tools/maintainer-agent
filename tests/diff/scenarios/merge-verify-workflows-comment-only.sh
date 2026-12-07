#!/usr/bin/env bash
# verify-workflows writes a workflow receipt for a comment added to a file with a flow list and a quoted cron.
mx_merge_env
MX_WF_FILES="$(mx_wf_files .github/workflows/ci.yml:modified:comment)"
MX_WF_HEAD="$(mx_wf_head comment)"
export MX_WF_FILES MX_WF_HEAD
mx_workflow_gh "$MX_A_HEAD"
mx_run bin/maintainer-merge verify-workflows 5 "$MX_A_HEAD"
