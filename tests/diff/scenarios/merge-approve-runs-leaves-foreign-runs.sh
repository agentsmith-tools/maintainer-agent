#!/usr/bin/env bash
# approve-runs approves the clean run, lists a run for another head and a pull_request_target run, and exits 3.
mx_merge_env
mx_approve_defaults
MX_A_RUNS="$(mx_a_page 3 "$(mx_a_run 101 "$MX_A_HEAD" pull_request contrib/r)" "$(mx_a_run 102 2222222222222222222222222222222222222222 pull_request contrib/r)" "$(mx_a_run 103 "$MX_A_HEAD" pull_request_target contrib/r)")"; export MX_A_RUNS
MX_A_RUNS_AFTER="$(mx_a_page 2 "$(mx_a_run 102 2222222222222222222222222222222222222222 pull_request contrib/r)" "$(mx_a_run 103 "$MX_A_HEAD" pull_request_target contrib/r)")"; export MX_A_RUNS_AFTER
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
