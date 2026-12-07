#!/usr/bin/env bash
# approve-runs refuses a workflow entry that is a symlink.
mx_merge_env
mx_approve_defaults
export MX_A_WFDIR='[{"name":"ci.yml","type":"file"},{"name":"docs.yaml","type":"symlink"}]'
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
