#!/usr/bin/env bash
# approve-runs refuses a run list whose total_count is larger than the runs that came back.
mx_merge_env
mx_approve_defaults
MX_A_RUNS="$(mx_a_page 4 "$(mx_a_run 101 "$MX_A_HEAD" pull_request contrib/r)" "$(mx_a_run 102 "$MX_A_HEAD" pull_request contrib/r)")"; export MX_A_RUNS
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
