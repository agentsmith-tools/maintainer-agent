#!/usr/bin/env bash
# a task with a failure record and no success on record, in an old profile: the failure line first, then the overdue line.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review
mkdir -p "$MX_STATE/state"
printf '{"reason": "network down"}\n' > "$MX_STATE/state/failed-review.json"
mx_ov_age "$MX_STATE/state/failed-review.json" 9
mx_ov_age "$MX_STATE" 60
mx_run bin/maintainer-doctor --quick
