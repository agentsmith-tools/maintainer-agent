#!/usr/bin/env bash
# MIN_HOURS_review=six: the cadence gate cannot be modelled, so the task is a FAIL with a fix and its timer is never read.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=six'
mx_timer review
mx_ov_age "$MX_STATE/state/last-review.json" 500
mx_run bin/maintainer-doctor --quick
