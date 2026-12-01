#!/usr/bin/env bash
# the timer cannot run (timeout=infinity): a FAIL at once, whatever the last success says.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review "timeout=infinity"
mx_ov_age "$MX_STATE/state/last-review.json" 1
mx_run bin/maintainer-doctor --quick
