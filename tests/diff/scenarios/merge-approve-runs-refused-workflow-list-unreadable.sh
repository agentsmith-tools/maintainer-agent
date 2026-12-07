#!/usr/bin/env bash
# approve-runs refuses when the workflow directory cannot be listed.
mx_merge_env
mx_approve_defaults
export MX_A_WFDIR='gh: Not Found (HTTP 404)'; export MX_A_WFDIR_RC=1
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
