#!/usr/bin/env bash
# approve-runs exits 1 when the read-back still shows the run at action_required.
mx_merge_env
mx_approve_defaults
MX_A_RUNS_AFTER="$MX_A_RUNS"; export MX_A_RUNS_AFTER
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
