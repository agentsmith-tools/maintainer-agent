#!/usr/bin/env bash
# approve-runs refuses a base branch whose workflow names workflow_run.
mx_merge_env
mx_approve_defaults
export MX_A_WF_CI=$'name: ci\non:\n  workflow_run:\n    workflows: [build]\npermissions:\n  contents: read'
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
