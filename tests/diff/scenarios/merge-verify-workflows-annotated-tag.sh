#!/usr/bin/env bash
# verify-workflows reads an annotated tag through its tag object to the commit.
mx_merge_env
MX_WF_FILES="$(mx_wf_files .github/workflows/ci.yml:modified:pin)"
MX_WF_TAG="$(printf 'refs/tags/v4.2.2\ttag\tcccccccccccccccccccccccccccccccccccccccc')"
MX_WF_OBJECT="$(printf 'commit\t%s' "$MX_WF_NEW")"
export MX_WF_FILES MX_WF_TAG MX_WF_OBJECT
MX_WF_HEAD="$(mx_wf_head pin)"
export MX_WF_HEAD
mx_workflow_gh "$MX_A_HEAD"
mx_run bin/maintainer-merge verify-workflows 5 "$MX_A_HEAD"
