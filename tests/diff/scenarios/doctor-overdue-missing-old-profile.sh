#!/usr/bin/env bash
# no last-review.json in a profile older than the limit: a FAIL that says it judged the state directory.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review
mx_ov_age "$MX_STATE" 60
mx_run bin/maintainer-doctor --quick
