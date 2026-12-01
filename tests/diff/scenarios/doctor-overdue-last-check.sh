#!/usr/bin/env bash
# review is overdue and a run checked it 2h20m ago and did not start: the finding names the last check beside the last success.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="review"' 'MIN_HOURS_review=20'
mx_timer review
mx_ov_age "$MX_STATE/state/last-review.json" 52
mx_ov_age "$MX_STATE/state/checked-review.json" 2
mx_run bin/maintainer-doctor --quick
