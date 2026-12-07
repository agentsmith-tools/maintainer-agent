#!/usr/bin/env bash
# verify-workflows refuses a file with a line that dedents to a column no level holds, even when the change is a comment, with exit 3.
mx_merge_env
MX_WF_FILES="$(mx_wf_files .github/workflows/ci.yml:modified:nesting)"
MX_WF_HEAD="$(mx_wf_head nesting)"
export MX_WF_FILES MX_WF_HEAD
mx_workflow_gh "$MX_A_HEAD"
mx_run bin/maintainer-merge verify-workflows 5 "$MX_A_HEAD"
