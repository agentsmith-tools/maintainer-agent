#!/usr/bin/env bash
# the same age, 50h20m, is on time for review (51h05m) and late for issues (49h10m): one FAIL for issues, nothing for review.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review issues"' 'MIN_HOURS_review=20' 'MIN_HOURS_issues=36'
mx_timer review
mx_timer issues
mx_ov_age "$MX_STATE/state/last-review.json" 50
mx_ov_age "$MX_STATE/state/last-issues.json" 50
mx_run bin/maintainer-doctor --quick
