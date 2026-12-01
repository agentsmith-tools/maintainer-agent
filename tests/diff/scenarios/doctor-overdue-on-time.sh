#!/usr/bin/env bash
# both tasks completed inside the limit their timers set: one all-clear line counting two tasks.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review issues"' 'MIN_HOURS_review=20' 'MIN_HOURS_issues=36'
mx_timer review
mx_timer issues
mx_ov_age "$MX_STATE/state/last-review.json" 50
mx_ov_age "$MX_STATE/state/last-issues.json" 48
mx_run bin/maintainer-doctor --quick
