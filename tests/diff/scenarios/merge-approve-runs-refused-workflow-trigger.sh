#!/usr/bin/env bash
# approve-runs refuses a base branch whose workflow names pull_request_target.
mx_merge_env
mx_approve_defaults
export MX_A_WF_DOCS=$'name: docs\non:\n  pull_request_target:\npermissions:\n  contents: read'
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
