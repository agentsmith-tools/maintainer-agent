#!/usr/bin/env bash
# no last-review.json and an old timer stamp: overdue, and the line says it judged the stamp, not the young state directory.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review
mkdir -p "$MX_HOME/.local/share/systemd/timers"
mx_ov_age "$MX_HOME/.local/share/systemd/timers/stamp-maintainer@p-review.timer" 60
mx_ov_age "$MX_STATE" 1
mx_run bin/maintainer-doctor --quick
