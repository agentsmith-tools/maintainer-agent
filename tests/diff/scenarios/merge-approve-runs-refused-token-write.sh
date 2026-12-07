#!/usr/bin/env bash
# approve-runs refuses a repository whose default workflow token is not read-only.
mx_merge_env
mx_approve_defaults
export MX_A_TOKEN='{"default_workflow_permissions":"write"}'
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
