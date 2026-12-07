#!/usr/bin/env bash
# verify-workflows refuses when GitHub cannot be asked for the tag, with exit 1 and what gh printed.
mx_merge_env
MX_WF_FILES="$(mx_wf_files .github/workflows/ci.yml:modified:pin)"
MX_WF_TAG="gh: Not Found (HTTP 404)"
MX_WF_TAG_RC=1
export MX_WF_FILES MX_WF_TAG MX_WF_TAG_RC
MX_WF_HEAD="$(mx_wf_head pin)"
export MX_WF_HEAD
mx_workflow_gh "$MX_A_HEAD"
mx_run bin/maintainer-merge verify-workflows 5 "$MX_A_HEAD"
