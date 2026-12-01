#!/usr/bin/env bash
# no last-review.json in a profile an hour old: not a FAIL.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review
mx_ov_age "$MX_STATE" 1
mx_run bin/maintainer-doctor --quick
