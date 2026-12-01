#!/usr/bin/env bash
# review's last success is 52h20m old, past the 51h05m its own timer allows: a FAIL naming the task, the age, the limit and its parts.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review
mx_ov_age "$MX_STATE/state/last-review.json" 52
mx_run bin/maintainer-doctor --quick
