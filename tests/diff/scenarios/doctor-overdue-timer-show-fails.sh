#!/usr/bin/env bash
# systemctl cannot answer for the timer (no bus): a FAIL naming the exit code and the first line it printed.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_ov_age "$MX_STATE/state/last-review.json" 1
mx_run bin/maintainer-doctor --quick
