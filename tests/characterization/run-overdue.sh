#!/usr/bin/env bash
# Characterization: the overdue-task check every run makes for the other tasks of its profile, and
# the cadence gate's tolerance (magent#335). A task is overdue when last-<task>.json is older than
# its own timer allows: two firings of the schedule the cadence gate lets through, plus the
# service's TimeoutStartSec and the timer's RandomizedDelaySec, all read from `systemctl --user
# show` and `systemd-analyze calendar`. A timer that cannot run or cannot be read is a finding at
# once. A missing file is judged by the timer stamp, then by the state directory. A run that finds
# one raises the critical popup (once per task per day, by the mtime of
# state/overdue-<task>.notified), writes the finding to its log, and puts it on the first line of
# its report once the run is closed. The decision itself is held to tests/fixtures/overdue.tsv by
# tests/suites/03.
#
# systemctl is a stub that answers from files; systemd-analyze is the real tool, and the fixture
# clock is its base time, so the firings do not depend on the day the case runs. A host without it
# stops the file, because a case that did not run would read as a pass.
#
# The fixture profile fx has two tasks, and `fx review` judges issues while `fx issues` judges
# review. Each fixture timer fires on a regular schedule, so the limit is a plain sum:
#
#   review  every 6 h,  MIN_HOURS 6,  delay 5 min,  timeout 2 h  ->  12 h + 2 h + 5 min = 14h05m
#   issues  at 06:00 and 18:00, MIN_HOURS 36, delay 10 min, timeout 1 h  ->  48 h + 1 h + 10 min = 49h10m
#   ci      daily at 03:00, MIN_HOURS 6,  delay 5 min,  timeout 3 h  ->  48 h + 3 h + 5 min = 51h05m
#
# Ages are seconds before the fixture clock.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
. "$(dirname "${BASH_SOURCE[0]}")/lib-run.sh"
cz_init
rz_init

ANALYZE="$(PATH=/usr/local/bin:/usr/bin:/bin type -P systemd-analyze)" || {
    echo "characterization: this host has no systemd-analyze, so the overdue cases cannot run" >&2; exit 2; }

LOG="" REPORT="" MARK="" CHECKED=""
H=3600
# What `systemctl --user show` says about a timer. A case changes a T_ variable before timer_up.
T_LOAD=loaded T_ACTIVE=active T_FILE=enabled T_LAST="" T_NEXT=@1767229200 T_CAL=1 T_TIMEOUT="" T_DELAY=""
timer_defaults() { T_LOAD=loaded; T_ACTIVE=active; T_FILE=enabled; T_LAST=""; T_NEXT=@1767229200; T_CAL=1; T_TIMEOUT=""; T_DELAY=""; }
spec_of()    { case "$1" in review) echo '*-*-* 00/6:00:00' ;; issues) echo '*-*-* 06,18:00:00' ;; *) echo '*-*-* 03:00:00' ;; esac; }
delay_of()   { case "$1" in issues) echo 10min ;; *) echo 5min ;; esac; }
timeout_of() { case "$1" in review) echo 2h ;; issues) echo 1h ;; *) echo 3h ;; esac; }
timer_up() {  # $1 = task: the answers for its timer and its service
    local t="$1" unit="maintainer@fx-$1" txt
    txt="$(printf 'LoadState=%s\nActiveState=%s\nUnitFileState=%s\nLastTriggerUSec=%s\nNextElapseUSecRealtime=%s\nRandomizedDelayUSec=%s\nUnit=%s.service' \
        "$T_LOAD" "$T_ACTIVE" "$T_FILE" "$T_LAST" "$T_NEXT" "${T_DELAY:-$(delay_of "$t")}" "$unit")"
    [ "$T_CAL" = 1 ] && txt="$txt
TimersCalendar={ OnCalendar=$(spec_of "$t") ; next_elapse=Thu 2026-01-01 01:00:00 UTC }"
    printf '%s\n' "$txt" > "$CZ_CASE/sc/$unit.timer"
    printf 'TimeoutStartUSec=%s\n' "${T_TIMEOUT:-$(timeout_of "$t")}" > "$CZ_CASE/sc/$unit.service"
}
setup() {
    rz_setup
    LOG="$RZ_LOGS/$RZ_RUNID.log"
    REPORT="$RZ_STATE/runs/$RZ_RUNID.md"
    MARK="$RZ_STATE/state/overdue-issues.notified"
    CHECKED="$RZ_STATE/state/checked-review.json"
    # The state directory of an established profile: logs/ and runs/ exist, so the run does
    # not create them, and the directory keeps the mtime the case gives it.
    mkdir -p "$RZ_STATE/logs" "$RZ_STATE/runs" "$RZ_STATE/state"
    # What the agent leaves behind: a report with a heading and some lines.
    rz_backend_behave <<'BEHAVE'
printf '# report\nline one\nline two\nline three\n' > "$HOME/.local/state/fx-maint/runs/2026-01-01T00-00-review.md"
BEHAVE
    ln -sf "$ANALYZE" "$CZ_CASE/bin/systemd-analyze"
    timer_defaults
}
# A user session that answers, and the timers of the tasks the fixture profile has.
session() { : > "$CZ_CASE/sc/session"; timer_up review; timer_up issues; timer_up ci; }
age_state_dir() { touch -d "@$((RZ_EPOCH - $1))" "$RZ_STATE"; }   # seconds before the fixture clock
age_file() { touch -d "@$((RZ_EPOCH - $2))" "$1"; }
stamp_file() { mkdir -p "$RZ_HOME/.local/share/systemd/timers"; : > "$RZ_HOME/.local/share/systemd/timers/stamp-maintainer@fx-$1.timer"; age_file "$RZ_HOME/.local/share/systemd/timers/stamp-maintainer@fx-$1.timer" "$2"; }
mtime_of() { stat -c %Y "$1"; }
# How many systemctl calls hold a fixed string.
systemctl_calls() { grep -cF -- "$1" "$CZ_CASE/systemctl.calls" || true; }

LATE='issues is overdue: last success 75h36m ago, limit 49h10m (48h00m for 2 firings of maintainer@fx-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)'
LIMIT_SECS=177000      # 49h10m
# expect_popup N TEXT UNIT TASK: the Nth notify-send call is the critical overdue popup.
expect_popup() { rz_expect_notify "$1" critical "maintainer · fx $4 · OVERDUE" "$(printf '%s\nfix  systemctl --user status %s\nlog  %s' "$2" "$3" "$LOG")"; }
no_failure_marker() {
    [ "$(rz_helper_count "failed ")" = 0 ] || cz_note_fail "the helper was told of a failure: $(grep -F 'failed ' "$CZ_CASE/h/calls" | head -1)"
}

# --- the limit a timer sets ---------------------------------------------------------------

case_late() {
    setup; session
    rz_last_ran issues 272160
    rz_run fx review
    cz_expect_rc 0
    expect_popup 1 "$LATE" maintainer@fx-issues.timer issues
    rz_expect_notify_count 2
    rz_log_line "overdue: $LATE"
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> $LATE"
    cz_check "second line of the report" "$(sed -n 2p "$REPORT")" ""
    cz_check "third line of the report" "$(sed -n 3p "$REPORT")" "# report"
    cz_check "lines of the report" "$(wc -l < "$REPORT" | tr -d ' ')" 6
    no_failure_marker
    cz_expect_no_file "$RZ_STATE/state/failed-issues.json"
    cz_check "the popup mark carries the fixture clock" "$(mtime_of "$MARK")" "$RZ_EPOCH"
}
cz_case "overdue: a last success past the limit of its own timer raises the critical popup, logs it and heads the report" case_late

on_time() {  # $1 = seconds since the last success
    setup; session
    rz_last_ran issues "$1"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 1
    rz_log_lacks "overdue"
    cz_check "first line of the report" "$(head -1 "$REPORT")" "# report"
    cz_expect_no_file "$MARK"
}
case_on_time_inside() { on_time 170000; }
cz_case "overdue: a last success inside the limit is on time: no popup, no log line, no report line, no mark" case_on_time_inside
case_on_time_exact() { on_time "$LIMIT_SECS"; }
cz_case "overdue: a last success exactly at the limit is still on time" case_on_time_exact

case_one_second_over() {
    setup; session
    rz_last_ran issues $((LIMIT_SECS + 1))
    rz_run fx review
    cz_expect_rc 0
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> issues is overdue: last success 49h10m ago, limit 49h10m (48h00m for 2 firings of maintainer@fx-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)"
}
cz_case "overdue: one second past the limit is overdue" case_one_second_over

case_other_timer() {
    setup; session
    rz_last_ran review 50701       # 14h05m and a second against a limit of 14h05m
    rz_last_ran issues 150000
    rz_run fx issues
    cz_expect_rc 0
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> review is overdue: last success 14h05m ago, limit 14h05m (12h00m for 2 firings of maintainer@fx-review.timer, 2h00m TimeoutStartSec, 0h05m RandomizedDelaySec)"
    cz_check "the timer of review was read" "$(systemctl_calls 'show --timestamp=unix maintainer@fx-review.timer -p LoadState')" 1
    cz_check "the timer of the running task was not read" "$(systemctl_calls 'show --timestamp=unix maintainer@fx-issues.timer -p LoadState')" 0
}
cz_case "overdue: each task is judged by its own timer, so a run of issues judges review by review's 14h05m" case_other_timer

case_own_task_not_judged() {
    setup; session
    rz_last_ran review 2000000    # far older than its limit, but this run is its task
    rz_last_ran issues 3600
    cz_set MAINTAINER_FORCE 1
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 1
    cz_check "first line of the report" "$(head -1 "$REPORT")" "# report"
}
cz_case "overdue: the task a run is running is not judged by that run" case_own_task_not_judged

# --- a missing last-<task>.json ---------------------------------------------------------

case_missing_old_profile() {
    setup; session
    age_state_dir 272160
    rz_run fx review
    cz_expect_rc 0
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> issues is overdue: no completion on record and the state directory is 75h36m old, limit 49h10m (48h00m for 2 firings of maintainer@fx-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)"
}
cz_case "overdue: a missing last-issues.json in an old profile is overdue and the finding says it judged the state directory" case_missing_old_profile

case_missing_new_profile() {
    setup; session
    age_state_dir 300
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 1
    cz_check "first line of the report" "$(head -1 "$REPORT")" "# report"
    cz_expect_no_file "$MARK"
}
cz_case "overdue: a missing last-issues.json in a profile five minutes old is not overdue" case_missing_new_profile

case_missing_stamp() {
    setup; session
    stamp_file issues 272160
    age_state_dir 300
    rz_run fx review
    cz_expect_rc 0
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> issues is overdue: no completion on record and the timer stamp is 75h36m old, limit 49h10m (48h00m for 2 firings of maintainer@fx-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)"
}
cz_case "overdue: an old timer stamp makes a missing file overdue, and the finding says it judged the stamp" case_missing_stamp

case_stamp_beats_state_dir() {
    setup; session
    stamp_file issues 3600
    age_state_dir 272160
    rz_run fx review
    cz_expect_rc 0
    cz_check "first line of the report" "$(head -1 "$REPORT")" "# report"
    rz_expect_notify_count 1
}
cz_case "overdue: a young timer stamp outranks an old state directory" case_stamp_beats_state_dir

case_file_beats_stamp() {
    setup; session
    stamp_file issues 999999
    rz_last_ran issues 3600
    rz_run fx review
    cz_expect_rc 0
    cz_check "first line of the report" "$(head -1 "$REPORT")" "# report"
}
cz_case "overdue: a last-issues.json that exists is judged, whatever the age of the timer stamp" case_file_beats_stamp

# --- MIN_HOURS ---------------------------------------------------------------------------

case_ungated() {
    local line
    for line in 'MIN_HOURS_issues=0' 'MIN_HOURS_issues=""'; do
        setup; session
        rz_profile_add "$line"
        rz_last_ran issues 100000
        rz_run fx review
        cz_expect_rc 0
        cz_check "first line of the report with $line" "$(head -1 "$REPORT")" "> issues is overdue: last success 27h46m ago, limit 25h10m (24h00m for 2 firings of maintainer@fx-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)"
    done
}
cz_case "overdue: MIN_HOURS 0 or empty leaves the raw schedule, two 12 h gaps, so the limit is 25h10m" case_ungated

case_min_hours_word() {
    setup; session
    rz_profile_add 'MIN_HOURS_issues=six'
    rz_last_ran issues 3600
    rz_run fx review
    cz_expect_rc 0
    local finding="issues: MIN_HOURS_issues='six' is not a whole number of hours, so its cadence gate cannot be modelled and the task was not judged"
    expect_popup 1 "$finding" maintainer@fx-issues.timer issues
    rz_log_line "overdue: $finding"
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> $finding"
    cz_check "the timer of a task that was not judged was not read" "$(systemctl_calls 'maintainer@fx-issues')" 0
}
cz_case "overdue: a MIN_HOURS that is not a whole number is a finding with a popup and the timer is not read" case_min_hours_word

case_leading_zero() {
    setup; session
    rz_profile_add 'MIN_HOURS_issues=036'
    rz_last_ran issues 272160
    rz_run fx review
    cz_expect_rc 0
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> $LATE"
}
cz_case "overdue: MIN_HOURS=036 is thirty-six hours, not an octal error" case_leading_zero

# --- a timer that cannot run, or cannot be read -------------------------------------------

timer_fails() {  # $1 = the reason the finding gives
    rz_last_ran issues 100
    rz_run fx review
    cz_expect_rc 0
    local finding="issues: timer maintainer@fx-issues.timer $1"
    expect_popup 1 "$finding" maintainer@fx-issues.timer issues
    rz_log_line "overdue: $finding"
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> $finding"
    cz_check "the popup mark carries the fixture clock" "$(mtime_of "$MARK")" "$RZ_EPOCH"
}
case_not_installed() { setup; T_LOAD=not-found; session; timer_fails "is not installed (LoadState=not-found)"; }
cz_case "overdue: a timer that is not installed is a finding at once, whatever the last success says" case_not_installed
case_inactive() { setup; T_ACTIVE=inactive; session; timer_fails "is not active (ActiveState=inactive)"; }
cz_case "overdue: an inactive timer is a finding at once" case_inactive
case_disabled() { setup; T_FILE=disabled; session; timer_fails "is disabled (UnitFileState=disabled)"; }
cz_case "overdue: a disabled timer is a finding at once" case_disabled
case_no_next() { setup; T_NEXT=@0; session; timer_fails "has no next elapse (NextElapseUSecRealtime=@0)"; }
cz_case "overdue: a timer with no next elapse is a finding at once" case_no_next
case_no_calendar() { setup; T_CAL=0; session; timer_fails "has no OnCalendar line, so it has no schedule to judge"; }
cz_case "overdue: a timer with no OnCalendar line has no schedule to judge and is a finding" case_no_calendar
case_infinite_timeout() { setup; T_TIMEOUT=infinity; session; timer_fails "has a service with TimeoutStartSec=infinity, so a run has no time bound"; }
cz_case "overdue: a service with no start timeout gives the run no time bound and is a finding" case_infinite_timeout

case_show_fails() {
    setup; session
    rm -f "$CZ_CASE/sc/maintainer@fx-issues.timer"      # the stub then answers as a systemctl without a bus
    timer_fails "could not be read: systemctl exited 1: Failed to connect to bus: No medium found"
}
cz_case "overdue: a timer that systemctl cannot answer for is a finding naming the exit code and the first line it printed" case_show_fails

case_stale() {
    setup; T_LAST="@$((RZ_EPOCH - 24 * H - 601))"; session
    timer_fails "last fired 24h10m ago, limit 24h10m (2 firings of the schedule plus 0h10m RandomizedDelaySec)"
}
cz_case "overdue: a timer that last fired longer ago than its schedule allows is a finding even when the last success is fresh" case_stale

case_not_stale() {
    setup; T_LAST="@$((RZ_EPOCH - 24 * H - 600))"; session
    rz_last_ran issues 100
    rz_run fx review
    cz_expect_rc 0
    cz_check "first line of the report" "$(head -1 "$REPORT")" "# report"
}
cz_case "overdue: a timer that fired exactly at the limit is fine" case_not_stale

case_checked() {
    setup; session
    rz_last_ran issues 272160
    : > "$RZ_STATE/state/checked-issues.json"; age_file "$RZ_STATE/state/checked-issues.json" 7200
    rz_run fx review
    cz_expect_rc 0
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> $LATE; last check 2h00m ago"
}
cz_case "overdue: the finding names the last check beside the last success" case_checked

case_no_session() {
    setup
    rz_last_ran issues 272160
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 1
    cz_check "first line of the report" "$(head -1 "$REPORT")" "# report"
    cz_check "no timer was read without a user session" "$(systemctl_calls ' show ')" 0
    rz_log_lacks "overdue"
}
cz_case "overdue: without a user session nothing is judged and no timer is read" case_no_session

# --- the popup rate limit ----------------------------------------------------------------

case_rate_limit_second_run() {
    setup; session
    rz_last_ran issues 272160
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 2
    # An hour later the same task is still overdue.
    printf '%s\n' "$((RZ_EPOCH + H))" > "$CZ_CASE/now"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 3     # the digest of the second run, and no second popup
    cz_check "the mark still carries the first popup's time" "$(mtime_of "$MARK")" "$RZ_EPOCH"
    cz_check "the second run's report still names the task" "$(head -1 "$REPORT")" "> issues is overdue: last success 76h36m ago, limit 49h10m (48h00m for 2 firings of maintainer@fx-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)"
}
cz_case "rate limit: a second run an hour later puts the finding in its report and raises no second popup" case_rate_limit_second_run

case_rate_limit_log_line() {
    setup; session
    rz_last_ran issues 272160
    : > "$MARK"; touch -d "@$((RZ_EPOCH - 3600))" "$MARK"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 1
    rz_log_line "overdue: issues was reported less than a day ago, so no popup"
}
cz_case "rate limit: a mark an hour old holds the popup and the log says why" case_rate_limit_log_line

case_rate_limit_23h59() {
    setup; session
    rz_last_ran issues 272160
    : > "$MARK"; touch -d "@$((RZ_EPOCH - 86399))" "$MARK"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 1
    cz_check "the mark is not refreshed by a held popup" "$(mtime_of "$MARK")" "$((RZ_EPOCH - 86399))"
}
cz_case "rate limit: a mark 23h59m59s old still holds the popup, and holding does not refresh the mark" case_rate_limit_23h59

case_rate_limit_24h() {
    setup; session
    rz_last_ran issues 272160
    : > "$MARK"; touch -d "@$((RZ_EPOCH - 86400))" "$MARK"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 2
    expect_popup 1 "$LATE" maintainer@fx-issues.timer issues
    cz_check "the mark is refreshed by the popup" "$(mtime_of "$MARK")" "$RZ_EPOCH"
}
cz_case "rate limit: a mark exactly a day old lets the popup out and refreshes the mark" case_rate_limit_24h

case_rate_limit_future_mark() {
    setup; session
    rz_last_ran issues 272160
    : > "$MARK"; touch -d "@$((RZ_EPOCH + 3600))" "$MARK"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 2
}
cz_case "rate limit: a mark from a clock that ran ahead does not hold the popup" case_rate_limit_future_mark

case_rate_limit_per_task() {
    setup; session
    rz_profile_add 'TASKS="review issues ci"'
    rz_profile_add 'MODEL_ci="opus"'
    rz_profile_add 'MIN_HOURS_ci=6'
    rz_last_ran issues 272160
    rz_last_ran ci 190000
    : > "$MARK"; touch -d "@$((RZ_EPOCH - 3600))" "$MARK"    # issues was reported an hour ago, ci never
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 2
    local ci='ci is overdue: last success 52h46m ago, limit 51h05m (48h00m for 2 firings of maintainer@fx-ci.timer, 3h00m TimeoutStartSec, 0h05m RandomizedDelaySec)'
    rz_expect_notify 1 critical 'maintainer · fx ci · OVERDUE' "$(printf '%s\nfix  systemctl --user status maintainer@fx-ci.timer\nlog  %s' "$ci" "$LOG")"
    cz_check "ci has its own mark" "$(mtime_of "$RZ_STATE/state/overdue-ci.notified")" "$RZ_EPOCH"
    cz_check "the report names both tasks, in task order" "$(head -2 "$REPORT" | tr '\n' '|')" "> $LATE|> $ci|"
}
cz_case "rate limit: each task has its own mark, and the report names every overdue task whether or not it popped up" case_rate_limit_per_task

# --- where the check sits in a run -----------------------------------------------------------

case_before_the_network() {
    setup; session
    rz_last_ran issues 272160
    cz_gh_rz api-user "" 1
    rz_run fx review
    cz_expect_rc 75
    expect_popup 1 "$LATE" maintainer@fx-issues.timer issues
    rz_expect_notify_count 2
    rz_log_line "overdue: $LATE"
}
cz_case "overdue: a run that cannot reach GitHub still raises the popup, before it gives up with exit 75" case_before_the_network

case_preview() {
    setup; session
    rz_last_ran issues 272160
    rz_run --show-prompt fx review
    cz_expect_rc 0
    rz_expect_notify_count 0
    cz_expect_no_file "$MARK"
    cz_check "a preview asked systemd nothing" "$(wc -l < "$CZ_CASE/systemctl.calls" | tr -d ' ')" 0
}
cz_case "overdue: --show-prompt judges nothing, asks systemd nothing, notifies nobody and writes no mark" case_preview

case_refused_run_leaves_the_report() {
    setup; session
    rz_last_ran issues 272160
    printf '1' > "$CZ_CASE/h/finish.rc"
    rz_run fx review
    cz_expect_rc 1
    expect_popup 1 "$LATE" maintainer@fx-issues.timer issues
    cz_check "first line of the report" "$(head -1 "$REPORT")" "# report"
}
cz_case "overdue: a run whose report finish refuses leaves that report as the agent wrote it" case_refused_run_leaves_the_report

case_no_report_file() {
    setup; session
    rz_last_ran issues 272160
    : > "$CZ_CASE/b/behave"
    rz_run fx review
    cz_expect_rc 0
    cz_expect_no_file "$REPORT"
    rz_expect_notify_count 2
    rz_log_lacks "could not write the overdue finding"
    rz_log_lacks "the finding is on the first line"
}
cz_case "overdue: when the report is not on disk the stamp creates none and says nothing about it" case_no_report_file

case_notify_off() {
    setup; session
    rz_last_ran issues 272160
    cz_set MAINTAINER_NOTIFY off
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 0
    rz_log_line "overdue: $LATE"
    cz_check "first line of the report" "$(head -1 "$REPORT")" "> $LATE"
}
cz_case "overdue: MAINTAINER_NOTIFY=off silences the popup and leaves the log line and the report line" case_notify_off

case_alert_cmd() {
    setup; session
    rz_last_ran issues 272160
    cz_set MAINTAINER_ALERT_CMD 'printf "%s|%s|%s|%s\n" "$MAINTAINER_ALERT_TASK" "$MAINTAINER_ALERT_LOG" "$0" "$1" > "$CZ_CASE_DIR/alert.out"; echo hook-output'
    rz_run fx review
    cz_expect_rc 0
    cz_check "alert hook record" "$(cat "$CZ_CASE/alert.out")" "fx/issues|$LOG|$RZ_TREE/lib/run.sh|$LATE"
    rz_log_line "hook-output"
}
cz_case "overdue: MAINTAINER_ALERT_CMD hears the finding for the overdue task, as it hears a failure" case_alert_cmd

case_alert_cmd_fails() {
    setup; session
    rz_last_ran issues 272160
    cz_set MAINTAINER_ALERT_CMD 'exit 3'
    rz_run fx review
    cz_expect_rc 0
    rz_log_line "run.sh: MAINTAINER_ALERT_CMD failed; the finding is in this log and in the report"
}
cz_case "overdue: a failing alert hook is noted in the log and does not stop the run" case_alert_cmd_fails

case_alert_cmd_held() {
    setup; session
    rz_last_ran issues 272160
    : > "$MARK"; touch -d "@$((RZ_EPOCH - 3600))" "$MARK"
    cz_set MAINTAINER_ALERT_CMD 'echo ran > "$CZ_CASE_DIR/alert.out"'
    rz_run fx review
    cz_expect_rc 0
    cz_expect_no_file "$CZ_CASE/alert.out"
}
cz_case "overdue: a held popup does not run the alert hook either" case_alert_cmd_held

# --- the cadence gate's tolerance (a run that starts is judged by the timer's delay) ----------

# review has MIN_HOURS 6 and the fixture timer a 5 min (300 s) delay. The gate skips a run when
# the last success is under 6 h old, and now only when it is also more than 300 s short of 6 h.
case_gate_inside_delay() {
    setup; session
    rz_last_ran review $((6 * H - 240))
    rz_run fx review
    cz_expect_rc 0
    cz_expect_no_file "$CHECKED"
    [ "$(rz_helper_count "start")" -ge 1 ] || cz_note_fail "the run did not start"
    # Once for each of the two gates, before and after the lock.
    cz_check "the gate asked the timer of review for its delay and accuracy" "$(systemctl_calls 'show --timestamp=unix maintainer@fx-review.timer -p RandomizedDelayUSec -p AccuracyUSec')" 2
    cz_check "the gate asked for the delay and the accuracy and nothing else" "$(systemctl_calls 'maintainer@fx-review.timer -p RandomizedDelayUSec -p AccuracyUSec -p')" 0
}
cz_case "cadence: a last success 4 minutes short of the minimum runs, because the timer fires up to 5 minutes early" case_gate_inside_delay

case_gate_outside_delay() {
    setup; session
    rz_last_ran review $((6 * H - 301))
    rz_run fx review
    cz_expect_rc 0
    cz_expect_stdout "skipped: review last ran 5h ago, minimum is 6h (MAINTAINER_FORCE=1 overrides)"
    cz_check "starts" "$(rz_helper_count "start")" 0
}
cz_case "cadence: a last success 301 seconds short of the minimum still skips" case_gate_outside_delay

case_gate_edge() {
    setup; session
    rz_last_ran review $((6 * H - 300))
    rz_run fx review
    cz_expect_rc 0
    [ "$(rz_helper_count "start")" -ge 1 ] || cz_note_fail "the run did not start at exactly the delay"
}
cz_case "cadence: a last success exactly the delay short of the minimum runs" case_gate_edge

case_gate_unreadable_delay() {
    setup
    rz_last_ran review $((6 * H - 240))      # no sc/ files: systemctl cannot answer
    rz_run fx review
    cz_expect_rc 0
    cz_expect_stdout "skipped: review last ran 5h ago, minimum is 6h (MAINTAINER_FORCE=1 overrides)"
}
cz_case "cadence: a delay systemd cannot give leaves the gate as it was" case_gate_unreadable_delay

case_gate_garbage_delay() {
    setup; session
    T_DELAY=soon; timer_up review
    rz_last_ran review $((6 * H - 240))
    rz_run fx review
    cz_expect_rc 0
    cz_expect_stdout "skipped: review last ran 5h ago, minimum is 6h (MAINTAINER_FORCE=1 overrides)"
}
cz_case "cadence: a delay systemd prints in words we cannot read leaves the gate as it was" case_gate_garbage_delay

case_gate_not_asked() {
    setup; session
    rz_last_ran review $((6 * H))
    rz_run fx review
    cz_expect_rc 0
    cz_check "the timer was not asked for a run the hour test lets through" "$(systemctl_calls 'maintainer@fx-review.timer -p RandomizedDelayUSec')" 0
}
cz_case "cadence: a run the hour test lets through never asks the timer" case_gate_not_asked

case_gate_checked_record() {
    setup; session
    rz_last_ran review 3600
    local before; before="$(mtime_of "$RZ_STATE/state/last-review.json")"
    rz_run fx review
    cz_expect_rc 0
    cz_check "checked-review.json" "$(cat "$CHECKED")" '{"task": "review", "skipped": "cadence"}'
    cz_check "checked-review.json carries the fixture clock" "$(mtime_of "$CHECKED")" "$RZ_EPOCH"
    cz_check "last-review.json is left alone" "$(mtime_of "$RZ_STATE/state/last-review.json")" "$before"
    [ -z "$(find "$RZ_STATE/state" -name '*.tmp')" ] || cz_note_fail "a temporary file was left in state/"
}
cz_case "cadence: a skip writes checked-<task>.json with the gate's clock and leaves last-<task>.json alone" case_gate_checked_record

case_gate_no_record_when_run() {
    setup; session
    rz_last_ran review $((6 * H))
    rz_run fx review
    cz_expect_rc 0
    cz_expect_no_file "$CHECKED"
}
cz_case "cadence: a run that starts writes no checked-<task>.json" case_gate_no_record_when_run

cz_finish
