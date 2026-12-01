#!/usr/bin/env bash
# approve-runs with no run held for approval says so, approves nothing and exits 0.
mx_merge_env
mx_approve_defaults
MX_A_RUNS="$(mx_a_page 0)"; export MX_A_RUNS
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
