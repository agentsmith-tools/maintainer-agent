#!/usr/bin/env bash
# Characterization: bin/maintainer-doctor reports a task that has stopped, with or without a failure
# record (magent#335). The Audit trail section judges every task of TASKS against what its own
# timer allows: two firings of the schedule the cadence gate lets through, plus the service's
# TimeoutStartSec and the timer's RandomizedDelaySec, all read from `systemctl --user show` and
# `systemd-analyze calendar`. A timer that cannot run or cannot be read is a FAIL at once. A missing
# last-<task>.json is judged by the timer stamp that install.sh --timers writes, then by the age
# of the state directory. The decision is held to tests/fixtures/overdue.tsv by tests/suites/03;
# these cases hold the line the doctor prints, in the bash and in the Rust build.
#
# systemctl is a stub that answers from files (sc-show.<unit>). systemd-analyze is the real tool:
# the schedules are regular, so the gaps do not depend on the day the case runs. A host without it
# stops the file, because a case that did not run would read as a pass.
#
# Ages are read from file times and from the clock, so each case places its fixtures a known whole
# number of hours, plus a 20 minute margin, in the past (epoch_ago). Profile magent has the tasks
#
#   review  daily at 03:00, MIN_HOURS 20, delay 5 min,  timeout 3 h  ->  48 h + 3 h + 5 min = 51h05m
#   issues  at 06:00 and 18:00, MIN_HOURS 36, delay 10 min, timeout 1 h  ->  48 h + 1 h + 10 min = 49h10m
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib-dr.sh"
dr_init

ANALYZE="$(PATH=/usr/local/bin:/usr/bin:/bin type -P systemd-analyze)" || {
    echo "characterization: this host has no systemd-analyze, so the overdue cases cannot run" >&2; exit 2; }

epoch_ago() { printf '%s' "$(( $(date +%s) - $1 * 3600 - 1200 ))"; }   # HOURS hours and 20 minutes ago
task_last() {  # $1 = task, $2 = hours ago
    mkdir -p "$CZ_STATE/state"
    printf '{}\n' > "$CZ_STATE/state/last-$1.json"
    touch -d "@$(epoch_ago "$2")" "$CZ_STATE/state/last-$1.json"
}
task_checked() {  # $1 = task, $2 = hours ago
    mkdir -p "$CZ_STATE/state"
    printf '{}\n' > "$CZ_STATE/state/checked-$1.json"
    touch -d "@$(epoch_ago "$2")" "$CZ_STATE/state/checked-$1.json"
}
task_failed() {  # $1 = task, $2 = hours ago
    mkdir -p "$CZ_STATE/state"
    printf '{"reason": "network down"}\n' > "$CZ_STATE/state/failed-$1.json"
    touch -d "@$(epoch_ago "$2")" "$CZ_STATE/state/failed-$1.json"
}
state_dir_age() { touch -d "@$(epoch_ago "$1")" "$CZ_STATE"; }
timer_stamp() {  # $1 = task, $2 = hours ago
    mkdir -p "$DR_HOME/.local/share/systemd/timers"
    : > "$DR_HOME/.local/share/systemd/timers/stamp-maintainer@magent-$1.timer"
    touch -d "@$(epoch_ago "$2")" "$DR_HOME/.local/share/systemd/timers/stamp-maintainer@magent-$1.timer"
}
RUN_FIX() { printf '%s/run.sh magent %s' "$DR_SHARE" "$1"; }
OV_FIX() { printf 'systemctl --user status maintainer@magent-%s.timer, then %s' "$1" "$(RUN_FIX "$1")"; }
TIMERS_FIX() { printf 'systemctl --user status maintainer@magent-%s.timer, then ./install.sh --timers' "$1"; }
OK_LINE='task(s) completed within the limit their timers set'
REVIEW_LIMIT='limit 51h05m (48h00m for 2 firings of maintainer@magent-review.timer, 3h00m TimeoutStartSec, 0h05m RandomizedDelaySec)'
ISSUES_LIMIT='limit 49h10m (48h00m for 2 firings of maintainer@magent-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)'

# What `systemctl --user show` says about a timer. A case changes a T_ variable before timer_up.
T_LOAD=loaded T_ACTIVE=active T_FILE=enabled T_LAST="" T_NEXT=@1900000000 T_CAL=1 T_TIMEOUT="" T_DELAY="" T_SPEC="" T_NOUNIT=0
timer_defaults() { T_LOAD=loaded; T_ACTIVE=active; T_FILE=enabled; T_LAST=""; T_NEXT=@1900000000; T_CAL=1; T_TIMEOUT=""; T_DELAY=""; T_SPEC=""; T_NOUNIT=0; }
spec_of()    { case "$1" in review) echo '*-*-* 03:00:00' ;; issues) echo '*-*-* 06,18:00:00' ;; *) echo '*-*-* 00/6:00:00' ;; esac; }
delay_of()   { case "$1" in issues) echo 10min ;; *) echo 5min ;; esac; }
timeout_of() { case "$1" in review) echo 3h ;; issues) echo 1h ;; *) echo 2h ;; esac; }
timer_up() {  # $1 = task: the answers for its timer and its service
    local t="$1" unit="maintainer@magent-$1" txt
    txt="$(printf 'LoadState=%s\nActiveState=%s\nUnitFileState=%s\nLastTriggerUSec=%s\nNextElapseUSecRealtime=%s\nRandomizedDelayUSec=%s\nUnit=%s.service' \
        "$T_LOAD" "$T_ACTIVE" "$T_FILE" "$T_LAST" "$T_NEXT" "${T_DELAY:-$(delay_of "$t")}" "$unit")"
    [ "$T_NOUNIT" = 1 ] && txt="$(printf '%s\n' "$txt" | grep -v '^Unit=')"
    [ "$T_CAL" = 1 ] || [ "$T_CAL" = 2 ] && txt="$txt
TimersCalendar={ OnCalendar=${T_SPEC:-$(spec_of "$t")} ; next_elapse=Mon 2030-01-01 00:00:00 UTC }"
    [ "$T_CAL" = 2 ] && txt="$txt
TimersCalendar={ OnCalendar=${T_SPEC:-$(spec_of "$t")} ; next_elapse=Mon 2030-01-01 00:00:00 UTC }"
    dr_ans "sc-show.$unit.timer" "$txt"
    dr_ans "sc-show.$unit.service" "TimeoutStartUSec=${T_TIMEOUT:-$(timeout_of "$t")}"
}
# Every case starts here: a healthy deployment, the real systemd-analyze on the path, a user session.
ov_base() {
    dr_install
    ln -sf "$ANALYZE" "$CZ_CASE/bin/systemd-analyze"
    timer_defaults
}
two_tasks() { ov_base; dr_p TASKS "review issues"; dr_p MIN_HOURS_review 20; dr_p MIN_HOURS_issues 36; timer_up review; timer_up issues; }
one_task() {  # $1 = task, $2 = MIN_HOURS
    ov_base; dr_p TASKS "$1"; dr_p "MIN_HOURS_$1" "$2"; timer_up "$1"
}
shows() { grep -c -- ' show ' "$CZ_CASE/calls/systemctl" || true; }   # how many `systemctl --user show` calls were made

# --- the limit a timer sets ---------------------------------------------------------------------

case_ov_on_time() {
    two_tasks
    task_last review 50
    task_last issues 48
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "2 $OK_LINE"
    dr_lacks "is overdue"
}
dr_case "overdue: a last success inside the limit of its own timer is on time, and the doctor says it judged two tasks" case_ov_on_time

case_ov_overdue() {
    two_tasks
    task_last review 52
    task_last issues 3
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "review is overdue: last success 52h20m ago, $REVIEW_LIMIT" "$(OV_FIX review)"
    dr_lacks "$OK_LINE"
}
dr_case "overdue: a last success past the limit is a FAIL naming the task, the age, the limit and its parts, and no all-clear line" case_ov_overdue

case_ov_own_timer() {
    two_tasks
    task_last review 50
    task_last issues 50
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "issues is overdue: last success 50h20m ago, $ISSUES_LIMIT" "$(OV_FIX issues)"
    dr_lacks "review is overdue"
    dr_expect_call_line systemctl "--user show --timestamp=unix maintainer@magent-review.timer -p LoadState -p ActiveState -p UnitFileState -p LastTriggerUSec -p NextElapseUSecRealtime -p RandomizedDelayUSec -p Unit -p TimersCalendar"
    dr_expect_call_line systemctl "--user show --timestamp=unix maintainer@magent-issues.service -p TimeoutStartUSec"
}
dr_case "overdue: each task is judged by its own timer, so 50h20m is late for issues and on time for review" case_ov_own_timer

# `land` is a model-free pass every twenty minutes: no last success of it is ever too old, so the
# doctor does not judge it, does not ask systemd about its timer, and counts the other tasks only.
case_ov_land_is_not_judged() {
    two_tasks
    dr_p TASKS "review issues land"
    task_last review 50
    task_last issues 48
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "2 $OK_LINE"
    dr_lacks "land"
    cz_check "systemd was never asked about the land timer" "$(grep -c 'maintainer@magent-land' "$CZ_CASE/calls/systemctl" || true)" 0
}
dr_case "overdue: the land task is not judged, however old its last pass, and its timer is never read" case_ov_land_is_not_judged

# --- the cadence gate in the limit ---------------------------------------------------------------

case_ov_gate_model() {
    local min limit
    one_task issues 36
    task_last issues 100
    for min in 36 0 ""; do
        dr_p MIN_HOURS_issues "$min"
        dr_doctor
        case "$min" in 36) limit="limit 49h10m (48h00m for" ;; *) limit="limit 25h10m (24h00m for" ;; esac
        cz_expect_has stdout "issues is overdue: last success 100h20m ago, $limit 2 firings of maintainer@magent-issues.timer"
    done
}
dr_case "overdue: MIN_HOURS_issues 36 lengthens the limit to 49h10m, and 0 or empty leaves the raw schedule's 25h10m" case_ov_gate_model

case_ov_delay_in_the_gate_model() {
    # review fires daily, so MIN_HOURS 25 is an hour more than the gap. The gate lets a run through
    # when the age plus the timer's delay reaches the minimum: 5 minutes of delay do not bridge the
    # hour, 1 hour does.
    local delay limit
    one_task review 25
    task_last review 200
    for delay in 5min 1h; do
        T_DELAY="$delay"; timer_up review
        dr_doctor
        case "$delay" in
            5min) limit="limit 75h05m (72h00m for 2 firings of maintainer@magent-review.timer, 3h00m TimeoutStartSec, 0h05m RandomizedDelaySec)" ;;
            *)    limit="limit 52h00m (48h00m for 2 firings of maintainer@magent-review.timer, 3h00m TimeoutStartSec, 1h00m RandomizedDelaySec)" ;;
        esac
        cz_expect_has stdout "review is overdue: last success 200h20m ago, $limit"
    done
}
dr_case "overdue: the delay of the timer joins the gate model, so MIN_HOURS 25 gives 75h05m with 5 minutes of delay and 52h00m with an hour" case_ov_delay_in_the_gate_model

case_ov_duplicate_calendar_lines() {
    # The same OnCalendar line twice is one schedule: review still fires daily, so two gaps are 48h.
    one_task review 0
    T_CAL=2; timer_up review
    task_last review 100
    dr_doctor
    cz_expect_has stdout "review is overdue: last success 100h20m ago, $REVIEW_LIMIT"
}
dr_case "overdue: two identical OnCalendar lines are one schedule, so the limit stays 51h05m" case_ov_duplicate_calendar_lines

case_ov_unreadable_properties() {
    one_task review 20
    local what
    for what in file next last delay timeout unit; do
        timer_defaults
        case "$what" in
            file)    T_FILE="" ;;
            next)    T_NEXT=@ ;;
            last)    T_LAST=yesterday ;;
            delay)   T_DELAY=soon ;;
            timeout) T_TIMEOUT=soon ;;
            unit)    T_NOUNIT=1 ;;
        esac
        timer_up review
        task_last review 1
        dr_doctor
        case "$what" in
            file)    cz_expect_has stdout "review: timer maintainer@magent-review.timer could not be read: UnitFileState is empty" ;;
            next)    cz_expect_has stdout "review: timer maintainer@magent-review.timer could not be read: NextElapseUSecRealtime=@" ;;
            last)    cz_expect_has stdout "review: timer maintainer@magent-review.timer could not be read: LastTriggerUSec=yesterday" ;;
            delay)   cz_expect_has stdout "review: timer maintainer@magent-review.timer could not be read: RandomizedDelayUSec=soon" ;;
            timeout) cz_expect_has stdout "review: timer maintainer@magent-review.timer could not be read: maintainer@magent-review.service: TimeoutStartUSec=soon" ;;
            unit)    cz_expect_has stdout "review: timer maintainer@magent-review.timer could not be read: no Unit" ;;
        esac
        cz_expect_rc 1
    done
}
dr_case "overdue: a property systemd prints in a form we cannot read is a FAIL naming the property and its text" case_ov_unreadable_properties

case_ov_bad_schedules() {
    one_task review 20
    local spec
    for spec in "not a spec" "2000-01-01 00:00:00" "2099-01-01 00:00:00"; do
        T_SPEC="$spec"; timer_up review
        task_last review 1
        dr_doctor
        cz_expect_rc 1
        case "$spec" in
            "not a spec") cz_expect_has stdout "could not be read: OnCalendar=not a spec: systemd-analyze exited 1" ;;
            2000*)        cz_expect_has stdout "could not be read: OnCalendar=2000-01-01 00:00:00: no firing in the output of systemd-analyze" ;;
            *)            cz_expect_has stdout "has fewer firings than the 2 the limit needs in the next 7 days, so it has no schedule to judge" ;;
        esac
    done
}
dr_case "overdue: a schedule systemd-analyze rejects, one with no firing and one with fewer than two in the window are each a FAIL" case_ov_bad_schedules

case_ov_no_judgeable_task() {
    ov_base; dr_p TASKS "a-b"
    dr_doctor
    cz_expect_rc 0
    dr_lacks "$OK_LINE"
    dr_lacks "overdue"
}
dr_case "overdue: a TASKS entry that is not an identifier is not judged and no all-clear line claims it was" case_ov_no_judgeable_task

case_ov_leading_zero() {
    one_task issues 036
    task_last issues 74
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "issues is overdue: last success 74h20m ago, $ISSUES_LIMIT" "$(OV_FIX issues)"
}
dr_case "overdue: MIN_HOURS=036 is thirty-six hours and not an octal error" case_ov_leading_zero

case_ov_min_hours_word() {
    one_task review six
    task_last review 500
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "review: MIN_HOURS_review='six' is not a whole number of hours, so its cadence gate cannot be modelled and the task was not judged" "set MIN_HOURS_review in profiles/magent/profile.env to a whole number of hours, or 0 for no gate"
    [ "$(shows)" = 0 ] || cz_note_fail "the timer of a task that was not judged was read: $(cat "$CZ_CASE/calls/systemctl" | tr '\n' '|')"
}
dr_case "overdue: a MIN_HOURS that is not a whole number is a FAIL with a fix and the timer is not read" case_ov_min_hours_word

# --- a missing last-<task>.json -----------------------------------------------------------------

case_ov_missing_old() {
    one_task review 20
    state_dir_age 60
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "review is overdue: no completion on record and the state directory is 60h20m old, $REVIEW_LIMIT" "$(OV_FIX review)"
}
dr_case "overdue: a missing last-review.json in an old profile is a FAIL that says it judged the state directory" case_ov_missing_old

case_ov_missing_new() {
    one_task review 20
    state_dir_age 1
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "1 $OK_LINE"
}
dr_case "overdue: a missing last-review.json in a profile an hour old is not a FAIL" case_ov_missing_new

case_ov_missing_stamp() {
    one_task review 20
    timer_stamp review 60
    state_dir_age 1
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "review is overdue: no completion on record and the timer stamp is 60h20m old, $REVIEW_LIMIT" "$(OV_FIX review)"
}
dr_case "overdue: an old timer stamp makes a missing file a FAIL and the line says it judged the stamp" case_ov_missing_stamp

case_ov_stamp_beats_dir() {
    one_task review 20
    timer_stamp review 1
    state_dir_age 60
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "1 $OK_LINE"
}
dr_case "overdue: a young timer stamp outranks an old state directory" case_ov_stamp_beats_dir

case_ov_file_beats_stamp() {
    one_task review 20
    timer_stamp review 99
    state_dir_age 99
    task_last review 1
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "1 $OK_LINE"
}
dr_case "overdue: a last-review.json that exists is judged whatever the age of the stamp and the directory" case_ov_file_beats_stamp

# --- the last check ------------------------------------------------------------------------------

case_ov_checked() {
    one_task review 20
    task_last review 52
    task_checked review 2
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "review is overdue: last success 52h20m ago, $REVIEW_LIMIT; last check 2h20m ago" "$(OV_FIX review)"
}
dr_case "overdue: the finding names the last check beside the last success" case_ov_checked

case_ov_checked_not_success() {
    one_task review 20
    task_last review 3
    task_checked review 1
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "1 $OK_LINE"
}
dr_case "overdue: a check beside a success that is on time changes nothing" case_ov_checked_not_success

# --- a timer that cannot run, or cannot be read --------------------------------------------------

ov_timer_fails() {  # $1 = the reason the finding gives
    task_last review 1
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "review: timer maintainer@magent-review.timer $1" "$(TIMERS_FIX review)"
    dr_lacks "$OK_LINE"
}
case_ov_not_installed() { one_task review 20; T_LOAD=not-found; timer_up review; ov_timer_fails "is not installed (LoadState=not-found)"; }
dr_case "overdue: a timer that is not installed is a FAIL at once, whatever the last success says" case_ov_not_installed
case_ov_not_loaded() { one_task review 20; T_LOAD=error; timer_up review; ov_timer_fails "is not loaded (LoadState=error)"; }
dr_case "overdue: a timer that is not loaded is a FAIL at once" case_ov_not_loaded
case_ov_inactive() { one_task review 20; T_ACTIVE=inactive; timer_up review; ov_timer_fails "is not active (ActiveState=inactive)"; }
dr_case "overdue: an inactive timer is a FAIL at once" case_ov_inactive
case_ov_disabled() { one_task review 20; T_FILE=disabled; timer_up review; ov_timer_fails "is disabled (UnitFileState=disabled)"; }
dr_case "overdue: a disabled timer is a FAIL at once" case_ov_disabled
case_ov_masked() { one_task review 20; T_FILE=masked; timer_up review; ov_timer_fails "is disabled (UnitFileState=masked)"; }
dr_case "overdue: a masked timer is a FAIL at once" case_ov_masked
case_ov_no_next() { one_task review 20; T_NEXT=@0; timer_up review; ov_timer_fails "has no next elapse (NextElapseUSecRealtime=@0)"; }
dr_case "overdue: a timer with no next elapse is a FAIL at once" case_ov_no_next
case_ov_no_calendar() { one_task review 20; T_CAL=0; timer_up review; ov_timer_fails "has no OnCalendar line, so it has no schedule to judge"; }
dr_case "overdue: a timer with no OnCalendar line has no schedule to judge and is a FAIL" case_ov_no_calendar
case_ov_infinite_timeout() { one_task review 20; T_TIMEOUT=infinity; timer_up review; ov_timer_fails "has a service with TimeoutStartSec=infinity, so a run has no time bound"; }
dr_case "overdue: a service with no start timeout gives the run no time bound and is a FAIL" case_ov_infinite_timeout

case_ov_show_fails() {
    one_task review 20
    dr_ans "sc-show.maintainer@magent-review.timer" "Failed to connect to bus: No medium found" 1
    ov_timer_fails "could not be read: systemctl exited 1: Failed to connect to bus: No medium found"
}
dr_case "overdue: a timer that systemctl cannot answer for is a FAIL naming the exit code and the first line it printed" case_ov_show_fails

case_ov_service_show_fails() {
    one_task review 20
    dr_ans "sc-show.maintainer@magent-review.service" "Failed to connect to bus" 1
    ov_timer_fails "could not be read: maintainer@magent-review.service: systemctl exited 1: Failed to connect to bus"
}
dr_case "overdue: a service systemctl cannot answer for is a FAIL naming the service" case_ov_service_show_fails

case_ov_calendar_fails() {
    one_task review 20
    T_CAL=1; timer_up review
    dr_ans "sc-show.maintainer@magent-review.timer" "$(printf 'LoadState=loaded\nActiveState=active\nUnitFileState=enabled\nLastTriggerUSec=\nNextElapseUSecRealtime=@1900000000\nRandomizedDelayUSec=5min\nUnit=maintainer@magent-review.service\nTimersCalendar={ OnCalendar=not a calendar ; next_elapse=Mon 2030-01-01 00:00:00 UTC }')"
    task_last review 1
    dr_doctor
    cz_expect_rc 1
    cz_expect_has stdout "review: timer maintainer@magent-review.timer could not be read: OnCalendar=not a calendar: systemd-analyze exited 1: "
    dr_lacks "$OK_LINE"
}
dr_case "overdue: a schedule systemd-analyze cannot expand is a FAIL naming the exit code" case_ov_calendar_fails

case_ov_stale() {
    one_task review 20
    T_LAST="@$(( $(date +%s) - 49 * 3600 ))"; timer_up review
    task_last review 1
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "review: timer maintainer@magent-review.timer last fired 49h00m ago, limit 48h05m (2 firings of the schedule plus 0h05m RandomizedDelaySec)" "$(OV_FIX review)"
}
dr_case "overdue: a timer that last fired longer ago than its schedule allows is a FAIL even when the last success is fresh" case_ov_stale

case_ov_not_stale() {
    one_task review 20
    T_LAST="@$(( $(date +%s) - 47 * 3600 ))"; timer_up review
    task_last review 1
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "1 $OK_LINE"
}
dr_case "overdue: a timer that fired 47h ago on a 48h05m limit is fine" case_ov_not_stale

# --- without a session, without TASKS ------------------------------------------------------------

case_ov_no_session() {
    one_task review 20
    dr_ans sc-env "" 1
    task_last review 500
    dr_doctor
    dr_has_finding warn "no systemd user session, so no task was checked for being overdue" "the Scheduler section above says how to get one"
    [ "$(shows)" = 0 ] || cz_note_fail "a timer was read without a user session"
    dr_lacks "is overdue"
}
dr_case "overdue: without a user session no task is checked and the finding is a warning" case_ov_no_session

case_ov_no_systemctl() {
    one_task review 20
    dr_absent systemctl
    task_last review 500
    dr_doctor
    dr_has_finding warn "no systemd user session, so no task was checked for being overdue" "the Scheduler section above says how to get one"
    dr_lacks "is overdue"
}
dr_case "overdue: a host with no systemctl gets the same warning and no timer is read" case_ov_no_systemctl

case_ov_no_tasks() {
    ov_base
    task_last review 500
    dr_doctor
    cz_expect_rc 0
    dr_lacks "is overdue"
    dr_lacks "$OK_LINE"
    dr_lacks "no systemd user session"
    [ "$(shows)" = 0 ] || cz_note_fail "a timer was read for a profile with no tasks"
}
dr_case "overdue: a profile that declares no TASKS gets no overdue line at all" case_ov_no_tasks

# --- beside the failure records -----------------------------------------------------------------

case_ov_with_failure_record() {
    two_tasks
    task_failed review 9
    task_last issues 80
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "review has never completed; its only record is a failure 9h ago: network down" "$(RUN_FIX review)"
    dr_has_finding fail "issues is overdue: last success 80h20m ago, $ISSUES_LIMIT" "$(OV_FIX issues)"
    local a b
    a="$(grep -n "review has never" "$CZ_CASE/stdout" | cut -d: -f1)"; b="$(grep -n "issues is overdue" "$CZ_CASE/stdout" | cut -d: -f1)"
    [ "${a:-0}" -lt "${b:-0}" ] || cz_note_fail "the failure records do not come before the overdue lines (failure line $a, overdue line $b)"
}
dr_case "overdue: the failure records print first and the overdue lines after them" case_ov_with_failure_record

case_ov_failure_and_overdue_same_task() {
    one_task review 20
    task_failed review 9
    state_dir_age 60
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "review has never completed; its only record is a failure 9h ago: network down" "$(RUN_FIX review)"
    dr_has_finding fail "review is overdue: no completion on record and the state directory is 60h20m old, $REVIEW_LIMIT" "$(OV_FIX review)"
}
dr_case "overdue: a task with a failure record and no success is reported by both checks, one line each" case_ov_failure_and_overdue_same_task

cz_finish
