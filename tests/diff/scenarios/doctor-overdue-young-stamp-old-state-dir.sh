#!/usr/bin/env bash
# no last-review.json, a young timer stamp and an old state directory: the stamp outranks the directory, so not overdue.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review
mkdir -p "$MX_HOME/.local/share/systemd/timers"
mx_ov_age "$MX_HOME/.local/share/systemd/timers/stamp-maintainer@p-review.timer" 1
mx_ov_age "$MX_STATE" 60
mx_run bin/maintainer-doctor --quick
