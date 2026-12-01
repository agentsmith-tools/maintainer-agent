#!/usr/bin/env bash
# MIN_HOURS_issues=0 leaves no gate to model: issues fires every 12 h, two gaps are 24h, so 27h50m is past 25h10m.
mx_deploy_fixture
mx_overdue_setup
mx_ov_profile 'TASKS="issues"' 'MIN_HOURS_issues=0'
mx_timer issues
mx_ov_age "$MX_STATE/state/last-issues.json" 27
mx_run bin/maintainer-doctor --quick
