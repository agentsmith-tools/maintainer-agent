#!/usr/bin/env bash
# Characterization: the spend guard that lib/run.sh calls before every model task (magent#358).
# What it stops, what it lets through, what it says and to whom, and what it does when it cannot
# decide. The usage records are real-shaped files (rz_usage) in the state directory of each
# profile, and the sum they must give is written out in each case from the records the case
# plants, not read back from the program.
#
# The claude stub of a stop case is cz_stub_tool: a stub that fails the case when it is invoked
# at all. A guard that lets a run through reaches it, and the case reads red.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
. "$(dirname "${BASH_SOURCE[0]}")/lib-run.sh"
cz_init
rz_init

LOGP() { rz_logfile; }   # the one log of the run, whatever the fixture clock says
STOP_TITLE='maintainer · fx review · SPEND LIMIT'
CRIT_TITLE='maintainer · fx review · FAILED'
STOP_FIX='wait for the window to pass, or raise the limit in profile.env (maintainer-doctor says to what)'
setup() { rz_setup; }

# The day and the month spend of a case at 2026-01-01T00:00Z. 12 hours and 6 hours before it: both
# inside the trailing 24 hours, both in the previous month.
plant_day() {  # $1 = cost of the review, $2 = cost of the issues run
    rz_usage 2025-12-31T12-00 review "$1"
    rz_usage 2025-12-31T18-00 issues "$2"
}

# A stop as run.sh reports it: exit 75, nothing on stdout, the message on stderr and in the log, the
# failure recorded with the helper, no refresh, no identity check, one critical popup, and the backend
# never started (the case's claude is a stub that fails the case if it runs).
# $1 = the message after "spend limit reached: "
expect_stop() {
    local msg="spend limit reached: $1" log; log="$(LOGP)"
    cz_expect_rc 75
    cz_expect_stdout_empty
    cz_expect_stderr "$msg"
    rz_log_line "$msg"
    rz_expect_helper "$(cz_argv failed review "$msg" "$log")"
    rz_expect_gh
    rz_expect_b_not_called claude
    rz_expect_notify_count 1
    rz_expect_notify 1 critical "$STOP_TITLE" "$(printf '%s\nfix  %s\nlog  %s' "$msg" "$STOP_FIX" "$log")"
}

# A refusal as run.sh gives one: exit 78, the message in the log and on stderr, the marker, a critical
# popup, and no backend.
# $1 = the reason, before ". No model task starts without a decision. See LOG"
expect_refusal() {
    local msg log; log="$(LOGP)"
    msg="cost guard: $1. No model task starts without a decision. See $log"
    cz_expect_rc 78
    cz_expect_stdout_empty
    cz_expect_stderr "$msg"
    rz_log_line "$msg"
    rz_expect_helper "$(cz_argv failed review "$msg" "$log")"
    rz_expect_gh
    rz_expect_b_not_called claude
    rz_expect_notify_count 1
    rz_expect_notify 1 critical "$CRIT_TITLE" "$(printf '%s\nfix  maintainer-doctor\nlog  %s' "$msg" "$log")"
}

# --- a stop -------------------------------------------------------------------------------

case_stop_day() {
    setup; cz_stub_tool claude
    plant_day 60 50
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_run fx review
    expect_stop "the last 24 hours cost 110.00 USD across all profiles, at or over COST_DAY_MAX_USD 100.00"
    cz_check "the 100 percent marker of the day" "$(cat "$RZ_STATE/state/cost-alert-day-100")" "2026-01-01"
}
cz_case "stop: 60 + 50 = 110 dollars in the last 24 hours at a day limit of 100 stops the run before the identity check and before claude" case_stop_day

case_stop_at_the_limit() {
    setup; cz_stub_tool claude
    plant_day 60 40
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_run fx review
    expect_stop "the last 24 hours cost 100.00 USD across all profiles, at or over COST_DAY_MAX_USD 100.00"
}
cz_case "stop: a spend equal to the limit stops (at or over)" case_stop_at_the_limit

case_stop_month() {
    setup; cz_stub_tool claude
    rz_clock "$((RZ_EPOCH + 15 * 86400))"                    # 2026-01-16T00:00Z
    rz_usage 2026-01-05T10-00 review 150
    rz_usage 2026-01-10T10-00 issues 100
    rz_usage 2025-12-20T10-00 review 900                      # last month: not counted
    rz_profile_add 'COST_MONTH_MAX_USD=200'
    rz_run fx review
    expect_stop "2026-01 cost 250.00 USD across all profiles, at or over COST_MONTH_MAX_USD 200.00"
}
cz_case "stop: 150 + 100 = 250 dollars in January at a month limit of 200 stops the run, and December's 900 is not in it" case_stop_month

case_stop_both() {
    setup; cz_stub_tool claude
    plant_day 60 50
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_profile_add 'COST_MONTH_MAX_USD=100'
    rz_run fx review
    # 2026-01 holds nothing yet: the records are December's. Only the day limit is reached.
    expect_stop "the last 24 hours cost 110.00 USD across all profiles, at or over COST_DAY_MAX_USD 100.00"
}
cz_case "stop: the month is the calendar month of the clock, so last month's records do not reach the month limit" case_stop_both

case_stop_sums_every_profile() {
    setup; cz_stub_tool claude
    local other; other="$(rz_other_profile other)"
    rz_usage 2025-12-31T12-00 review 20                       # this profile: 20
    rz_usage 2025-12-31T14-00 review 90 "$other"              # another profile: 90
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_run fx review
    expect_stop "the last 24 hours cost 110.00 USD across all profiles, at or over COST_DAY_MAX_USD 100.00"
}
cz_case "stop: 20 dollars of this profile and 90 of another make 110, over a limit of 100 that neither reaches alone" case_stop_sums_every_profile

case_stop_twice_one_popup() {
    setup; cz_stub_tool claude
    plant_day 60 50
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_run fx review
    rz_run fx review
    local msg="spend limit reached: the last 24 hours cost 110.00 USD across all profiles, at or over COST_DAY_MAX_USD 100.00"
    cz_expect_rc 75
    rz_expect_helper_count "failed review" 2
    rz_expect_notify_count 1
    rz_expect_b_not_called claude
    cz_check "log lines naming the limit" "$(grep -cxF -- "$msg" "$(rz_logfile)")" 2
}
cz_case "stop: the second stop of the day records its failure again and raises no second popup" case_stop_twice_one_popup

case_stop_alert_hook() {
    setup; cz_stub_tool claude
    plant_day 60 50
    rz_profile_add 'COST_DAY_MAX_USD=100'
    cz_set MAINTAINER_ALERT_CMD 'printf "%s|%s|%s\n" "$MAINTAINER_ALERT_TASK" "$MAINTAINER_ALERT_LOG" "$1" > "$CZ_CASE_DIR/alert.out"'
    rz_run fx review
    local msg="spend limit reached: the last 24 hours cost 110.00 USD across all profiles, at or over COST_DAY_MAX_USD 100.00"
    cz_expect_rc 75
    cz_check "alert hook record" "$(cat "$CZ_CASE/alert.out")" "fx/review|$(LOGP)|$msg"
}
cz_case "stop: MAINTAINER_ALERT_CMD hears the stop with the task, the log and the message" case_stop_alert_hook

# --- a run that is let through ------------------------------------------------------------

case_below_limits() {
    setup
    plant_day 10 10
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_run fx review
    cz_expect_rc 0
    rz_expect_b_argv claude "-p --settings $RZ_PROFILE_DIR/settings.json --permission-mode bypassPermissions --model opus --add-dir $RZ_STATE --max-budget-usd 25.00 --output-format stream-json --verbose"
    rz_expect_notify_count 1                                # the digest, and no alert
    cz_expect_no_file "$RZ_STATE/state/cost-alert-day-80"
}
cz_case "limits: 20 dollars of a day limit of 100 runs the task with no alert" case_below_limits

case_alert_at_80() {
    setup
    plant_day 45 40
    rz_profile_add 'COST_DAY_MAX_USD=100'
    cz_set MAINTAINER_ALERT_CMD 'printf "%s|%s\n" "$MAINTAINER_ALERT_TASK" "$1" > "$CZ_CASE_DIR/alert.out"'
    rz_run fx review
    local text="the last 24 hours cost 85.00 USD across all profiles, 85 percent of COST_DAY_MAX_USD (100.00)"
    cz_expect_rc 0
    rz_expect_notify_count 2
    rz_expect_notify 1 normal 'maintainer · fx review · spend at 80 percent' "$(printf '%s\nlog  %s' "$text" "$RZ_LOGS/$RZ_RUNID.log")"
    cz_check "alert hook record" "$(cat "$CZ_CASE/alert.out")" "fx/review|$text"
    rz_log_has "$text"
    rz_expect_b_env claude MAINTAINER_RUN_BUDGET_USD 25.00
}
cz_case "limits: 85 of 100 dollars runs the task and alerts once at 80 percent, to the desktop and to the hook" case_alert_at_80

case_alert_at_80_once() {
    setup
    plant_day 45 40
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_run fx review
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify_count 3                                # one alert, two digests
}
cz_case "limits: the 80 percent alert is raised once for the day, however many runs follow" case_alert_at_80_once

case_alert_percent_is_a_tunable() {
    setup
    plant_day 30 25
    rz_profile_add 'COST_DAY_MAX_USD=100'
    cz_set MAINTAINER_COST_ALERT_PERCENT 50
    rz_run fx review
    cz_expect_rc 0
    rz_expect_notify 1 normal 'maintainer · fx review · spend at 50 percent' "$(printf 'the last 24 hours cost 55.00 USD across all profiles, 55 percent of COST_DAY_MAX_USD (100.00)\nlog  %s' "$RZ_LOGS/$RZ_RUNID.log")"
}
cz_case "limits: MAINTAINER_COST_ALERT_PERCENT moves the alert threshold" case_alert_percent_is_a_tunable

case_resumes_next_day() {
    setup
    plant_day 60 50                                          # at 12:00 and 18:00 of 31 December
    rz_profile_add 'COST_DAY_MAX_USD=100'
    cz_stub_tool claude
    rz_run fx review
    cz_expect_rc 75
    # 13 hours later only the 18:00 record (50 dollars, 19 hours old) is inside 24 hours.
    cp "$RZ_STUBS/backend" "$CZ_CASE/bin/claude"
    rz_clock "$((RZ_EPOCH + 13 * 3600))"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_b_argv claude "-p --settings $RZ_PROFILE_DIR/settings.json --permission-mode bypassPermissions --model opus --add-dir $RZ_STATE --max-budget-usd 25.00 --output-format stream-json --verbose"
}
cz_case "limits: the same records stop a run at midnight and let one through 13 hours later, with no one resetting anything" case_resumes_next_day

case_resumes_next_month() {
    setup
    rz_clock "$((RZ_EPOCH + 29 * 86400))"                    # 2026-01-30T00:00Z
    rz_usage 2026-01-10T10-00 review 250
    rz_profile_add 'COST_MONTH_MAX_USD=200'
    cz_stub_tool claude
    rz_run fx review
    cz_expect_rc 75
    cp "$RZ_STUBS/backend" "$CZ_CASE/bin/claude"
    rz_clock "$((RZ_EPOCH + 31 * 86400))"                    # 2026-02-01T00:00Z
    rz_run fx review
    cz_expect_rc 0
    rz_expect_b_argv claude "-p --settings $RZ_PROFILE_DIR/settings.json --permission-mode bypassPermissions --model opus --add-dir $RZ_STATE --max-budget-usd 25.00 --output-format stream-json --verbose"
}
cz_case "limits: January's 250 dollars stop a run on 30 January and none on 1 February" case_resumes_next_month

case_preview_is_untouched() {
    setup; cz_stub_tool claude
    plant_day 60 50
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_run --show-prompt fx review
    cz_expect_rc 0
    cz_expect_stderr_empty
    rz_want_prompt "$CZ_CASE/want.prompt" review claude on "$RZ_PREVIEW_CONTEXT"
    cz_expect_file_equals "$CZ_CASE/stdout" "$CZ_CASE/want.prompt" "the preview"
    rz_expect_helper
    rz_expect_notify_count 0
    cz_expect_no_file "$RZ_STATE/state/cost-alert-day-100"
}
cz_case "limits: --show-prompt over a limit prints the prompt, calls nothing and records nothing" case_preview_is_untouched

case_other_backends_are_checked() {
    setup
    plant_day 60 50
    rz_profile_add 'COST_DAY_MAX_USD=100'
    cz_stub_tool codex
    cz_set MAINTAINER_BACKEND codex
    rz_run fx review
    cz_expect_rc 75
    rz_expect_b_not_called codex
}
cz_case "limits: a profile on another backend is stopped by the machine's spend too" case_other_backends_are_checked

case_other_backends_get_the_value() {
    setup
    cz_set MAINTAINER_BACKEND codex
    rz_run fx review
    cz_expect_rc 0
    rz_expect_b_env codex MAINTAINER_RUN_BUDGET_USD 25.00
}
cz_case "limits: the cap is in the environment of every backend, and only claude has a flag to take it" case_other_backends_get_the_value

# --- a guard that cannot decide refuses --------------------------------------------------

case_refuses_missing_key() {
    setup; cz_stub_tool claude
    rz_profile_add 'COST_DAY_MAX_USD='
    rz_run fx review
    expect_refusal "COST_DAY_MAX_USD is not set in profile.env, and no default stands in for it; maintainer-doctor prints a value to start from (exit 2)"
}
cz_case "refuse: no COST_DAY_MAX_USD in the profile stops the run, and no default stands in" case_refuses_missing_key

case_refuses_missing_month_key() {
    setup; cz_stub_tool claude
    rz_profile_add 'COST_MONTH_MAX_USD='
    rz_run fx review
    expect_refusal "COST_MONTH_MAX_USD is not set in profile.env, and no default stands in for it; maintainer-doctor prints a value to start from (exit 2)"
}
cz_case "refuse: no COST_MONTH_MAX_USD in the profile stops the run" case_refuses_missing_month_key

case_refuses_missing_run_key() {
    setup; cz_stub_tool claude
    rz_profile_add 'COST_RUN_MAX_USD='
    rz_run fx review
    expect_refusal "COST_RUN_MAX_USD is not set in profile.env, and no default stands in for it; maintainer-doctor prints a value to start from (exit 2)"
}
cz_case "refuse: no COST_RUN_MAX_USD in the profile stops the run" case_refuses_missing_run_key

case_refuses_malformed_key() {
    setup; cz_stub_tool claude
    rz_profile_add 'COST_DAY_MAX_USD=lots'
    rz_run fx review
    expect_refusal "COST_DAY_MAX_USD is 'lots', which is not a positive number of US dollars (exit 2)"
}
cz_case "refuse: a limit that is not a number stops the run" case_refuses_malformed_key

case_refuses_without_the_script() {
    setup; cz_stub_tool claude
    rm "$RZ_TREE/scripts/cost-guard.py"
    rz_run fx review
    expect_refusal "$RZ_TREE/scripts/cost-guard.py is missing"
}
cz_case "refuse: a tree with no cost-guard.py cannot start a model task" case_refuses_without_the_script

case_refuses_without_a_verdict() {
    setup; cz_stub_tool claude
    printf '#!/usr/bin/env python3\nraise SystemExit(0)\n' > "$RZ_TREE/scripts/cost-guard.py"
    rz_run fx review
    expect_refusal "its answer holds no verdict"
}
cz_case "refuse: a guard that exits 0 and says nothing is not an all clear" case_refuses_without_a_verdict

case_refuses_without_a_cap() {
    setup; cz_stub_tool claude
    printf '#!/usr/bin/env python3\nprint("verdict=ok")\n' > "$RZ_TREE/scripts/cost-guard.py"
    rz_run fx review
    expect_refusal "its answer holds no cap"
}
cz_case "refuse: a guard that says ok and gives no cap leaves the run without one, so it does not start" case_refuses_without_a_cap

case_refuses_a_crash() {
    setup; cz_stub_tool claude
    printf '#!/usr/bin/env python3\nraise SystemExit(7)\n' > "$RZ_TREE/scripts/cost-guard.py"
    rz_run fx review
    expect_refusal "it gave no reason (exit 7)"
}
cz_case "refuse: a guard that crashes is a refusal, whatever its exit status" case_refuses_a_crash

case_refuses_without_python() {
    setup; cz_stub_tool claude
    local t2="$CZ_CASE/tools2" t
    mkdir -p "$t2"
    for t in "$RZ_TOOLS"/*; do [ "$(basename "$t")" = python3 ] || ln -s "$(readlink "$t")" "$t2/$(basename "$t")"; done
    cz_set PATH "$CZ_CASE/bin:$t2"
    rz_run fx review
    cz_expect_rc 78
    rz_expect_b_not_called claude
    rz_expect_helper_count "failed review" 1
}
cz_case "refuse: a host with no python3 cannot start a model task" case_refuses_without_python

# --- deterministic verbs keep working over a limit ----------------------------------------

case_deterministic_verbs() {
    setup
    # Records dated from the real clock, because the helper does not read the fixture one.
    local at; at="$("$RZ_REAL_DATE" -u -d '1 hour ago' +%Y-%m-%dT%H-%M)"
    rz_usage "$at" review 500
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_profile_add 'COST_MONTH_MAX_USD=100'
    cp -a "$MX_TREE/bin" "$RZ_TREE/bin"
    cz_set MAINTAINER_STATE "$RZ_STATE"; cz_set MAINTAINER_SLUG o/r; cz_set MAINTAINER_REPO /tmp
    cz_set MAINTAINER_ACCOUNT t; cz_set MAINTAINER_PROFILE fx
    rz_drive 'python3 -B "$RZ_TREE/bin/maintainer" lease take --window; echo "rc=$?"; python3 -B "$RZ_TREE/bin/maintainer" lease release --window; echo "rc=$?"; python3 -B "$RZ_TREE/bin/maintainer" status >/dev/null; echo "rc=$?"'
    cz_expect_stdout "the merge window leased to interactive for 30m" "rc=0" "the merge window released" "rc=0" "rc=0"
}
cz_case "verbs: with 500 dollars spent against limits of 100 the merge window and status still work" case_deterministic_verbs

case_deterministic_verbs_are_over_the_limit() {
    setup; cz_stub_tool claude
    local at; at="$("$RZ_REAL_DATE" -u -d '1 hour ago' +%Y-%m-%dT%H-%M)"
    rz_usage "$at" review 500
    rz_profile_add 'COST_DAY_MAX_USD=100'
    rz_clock "$("$RZ_REAL_DATE" -u +%s)"
    rz_run fx review
    cz_expect_rc 75
    rz_expect_b_not_called claude
}
cz_case "verbs: the records of the case above do stop a model task, so the case above ran over the limit" case_deterministic_verbs_are_over_the_limit

# --- suspect runs -------------------------------------------------------------------------

case_suspect_zero_cost() {
    setup
    printf '%s\n%s\n' \
        '{"type":"assistant","message":{"content":[{"type":"text","text":"agent says hello"}]}}' \
        '{"type":"result","subtype":"success","is_error":false,"num_turns":0,"total_cost_usd":0,"duration_ms":10,"duration_api_ms":0,"session_id":"s","usage":{},"modelUsage":{}}' \
        > "$CZ_CASE/b/out"
    rz_run fx review
    cz_expect_rc 0
    rz_log_line "suspect: $RZ_RUNID: zero model calls; zero cost"
    cz_check "the suspect marker" "$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["task"], d["run_id"], d["reason"])' "$RZ_STATE/state/suspect-review.json")" "review $RZ_RUNID zero model calls; zero cost"
}
cz_case "suspect: a run that made no model call and cost nothing is recorded, in the log and in state/suspect-<task>.json" case_suspect_zero_cost

case_suspect_no_usage_record() {
    setup
    rz_run fx review
    cz_expect_rc 0
    rz_log_line "suspect: $RZ_RUNID: no usage record"
    [ -f "$RZ_STATE/state/suspect-review.json" ] || cz_note_fail "no suspect marker for a run with a command record and no usage record"
}
cz_case "suspect: a run that started the model and left no usage record is recorded" case_suspect_no_usage_record

case_suspect_clean_run() {
    setup
    printf '%s\n%s\n' \
        '{"type":"assistant","message":{"content":[{"type":"text","text":"agent says hello"}]}}' \
        '{"type":"result","subtype":"success","is_error":false,"num_turns":9,"total_cost_usd":1.25,"duration_ms":10,"duration_api_ms":8,"session_id":"s","usage":{"input_tokens":1,"output_tokens":1},"modelUsage":{}}' \
        > "$CZ_CASE/b/out"
    mkdir -p "$RZ_STATE/state"
    printf '{"task":"review","run_id":"old","reason":"zero cost","at":1}\n' > "$RZ_STATE/state/suspect-review.json"
    rz_run fx review
    cz_expect_rc 0
    rz_log_lacks "suspect:"
    cz_expect_no_file "$RZ_STATE/state/suspect-review.json"
}
cz_case "suspect: a run with calls and a cost clears the mark an earlier run left" case_suspect_clean_run

case_suspect_other_backend() {
    setup
    cz_set MAINTAINER_BACKEND codex
    rz_run fx review
    cz_expect_rc 0
    rz_log_lacks "suspect:"
    cz_expect_no_file "$RZ_STATE/state/suspect-review.json"
}
cz_case "suspect: a backend that writes no usage record is not suspect for it" case_suspect_other_backend

cz_finish
