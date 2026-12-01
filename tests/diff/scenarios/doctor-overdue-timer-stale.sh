#!/usr/bin/env bash
# the timer last fired 49h20m ago, past the 48h05m a daily schedule allows: a FAIL even though the last success is fresh.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review "last=@AGO:$(( 49 * 3600 + 1200 ))"
mx_ov_age "$MX_STATE/state/last-review.json" 1
mx_run bin/maintainer-doctor --quick
