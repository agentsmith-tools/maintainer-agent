#!/usr/bin/env bash
# no systemd user session: nothing is judged, and the finding is a warning.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review
: > "$MX_WORK/sc/no-session"
mx_ov_age "$MX_STATE/state/last-review.json" 500
mx_run bin/maintainer-doctor --quick
