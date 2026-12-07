#!/usr/bin/env bash
# Characterization: the Spend section of bin/maintainer-doctor (magent#358). How the backend bills,
# the three limit keys a profile must set and the figure the doctor suggests for one it leaves out,
# the runs whose spend nobody recorded, the suspect marker a run leaves, and the refusals when the
# check cannot run. The usage records are real-shaped files planted in the state directory with
# dates counted from the real clock, because the doctor reads it.
#
# The suggested figures are written out in each case from the records the case plants:
#   day    = 1.5 x the most spent inside any 24 hours, over every profile, in the last 30 days
#   month  = 1.5 x the total spent in the last 30 days, over every profile
#   run    = 2 x the dearest single run of this profile in the last 30 days
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib-dr.sh"
dr_init

# dc_usage DAYS_AGO TASK COST [STATE]: a usage record DAYS_AGO days before the real clock, in the
# state directory STATE (this profile's by default). Records sit on different days, so no 24 hours
# holds two of them.
dc_usage() {
    local dir="${4:-$CZ_STATE}/logs" stamp
    mkdir -p "$dir"
    stamp="$(date -u -d "@$(( $(date +%s) - $1 * 86400 ))" +%Y-%m-%dT%H-%M)"
    printf '{"subtype": "success", "is_error": false, "duration_ms": 869230, "duration_api_ms": 89028, "num_turns": 23, "cost_usd_estimate": %s, "session_id": "e65e37cf-c4af-4c30-a2c1-1c47dad0a983", "main_loop": {"input_tokens": 42, "output_tokens": 7995, "cache_creation_input_tokens": 62580, "cache_read_input_tokens": 1243847}, "by_model": {}, "totals": {"input_tokens": 42, "output_tokens": 7995, "cache_creation_input_tokens": 62580, "cache_read_input_tokens": 1243847, "billable_input_tokens": 1306469}}\n' "$3" > "$dir/$stamp-$2.usage.json"
}
# Six review runs of 2, 2, 2, 2, 2 and 4 dollars, four days apart. The gaps are whole days far above 24
# hours, so a minute boundary between two `date` calls cannot put two records inside one window.
dc_six() {
    dc_usage 4 review 2; dc_usage 8 review 2; dc_usage 12 review 2; dc_usage 16 review 2; dc_usage 20 review 2; dc_usage 24 review 4
}
KEY_FIX() { printf 'set %s in profiles/magent/profile.env with a `# reason:` comment' "$1"; }

case_missing_keys_with_history() {
    dr_install
    dc_six
    dr_p_unset COST_RUN_MAX_USD; dr_p_unset COST_DAY_MAX_USD; dr_p_unset COST_MONTH_MAX_USD
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "COST_RUN_MAX_USD is not set, and no default stands in for it; suggested 8.00 = 2 x 4.00, the dearest single run of this profile in the last 30 days" "$(KEY_FIX COST_RUN_MAX_USD)"
    dr_has_finding fail "COST_DAY_MAX_USD is not set, and no default stands in for it; suggested 6.00 = 1.5 x 4.00, the largest 24-hour spend across all profiles in the last 30 days" "$(KEY_FIX COST_DAY_MAX_USD)"
    dr_has_finding fail "COST_MONTH_MAX_USD is not set, and no default stands in for it; suggested 21.00 = 1.5 x 14.00, the spend across all profiles in the last 30 days" "$(KEY_FIX COST_MONTH_MAX_USD)"
}
dr_case "spend: a profile with no limit keys fails three times and suggests 8.00, 6.00 and 21.00 from six runs of 2, 2, 2, 2, 2 and 4 dollars" case_missing_keys_with_history

case_one_key_missing() {
    dr_install
    dc_six
    dr_p_unset COST_DAY_MAX_USD
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "COST_DAY_MAX_USD is not set, and no default stands in for it; suggested 6.00 = 1.5 x 4.00, the largest 24-hour spend across all profiles in the last 30 days" "$(KEY_FIX COST_DAY_MAX_USD)"
    dr_has_finding ok "COST_RUN_MAX_USD=25.00 (suggested 8.00 = 2 x 4.00, the dearest single run of this profile in the last 30 days)"
    dr_has_finding ok "COST_MONTH_MAX_USD=2000.00 (suggested 21.00 = 1.5 x 14.00, the spend across all profiles in the last 30 days)"
}
dr_case "spend: one missing key fails alone and the keys that are set print their value beside the suggestion" case_one_key_missing

case_suggestion_sums_every_profile() {
    dr_install
    dc_six
    mkdir -p "$DR_SHARE/profiles/other"
    printf 'STATE_DIR="%s"\n' "$CZ_CASE/other-state" > "$DR_SHARE/profiles/other/profile.env"
    dc_usage 2 issues 10 "$CZ_CASE/other-state"       # two days from the nearest of the six
    dr_p_unset COST_DAY_MAX_USD; dr_p_unset COST_MONTH_MAX_USD
    cz_set MAINTAINER_PROFILE magent
    dr_doctor
    # Another profile's 10 dollars is the dearest 24 hours (1.5 x 10 = 15) and joins the month (1.5 x 24 = 36),
    # and does not move the run ceiling of this profile (2 x 4).
    dr_has_finding fail "COST_DAY_MAX_USD is not set, and no default stands in for it; suggested 15.00 = 1.5 x 10.00, the largest 24-hour spend across all profiles in the last 30 days" "$(KEY_FIX COST_DAY_MAX_USD)"
    dr_has_finding fail "COST_MONTH_MAX_USD is not set, and no default stands in for it; suggested 36.00 = 1.5 x 24.00, the spend across all profiles in the last 30 days" "$(KEY_FIX COST_MONTH_MAX_USD)"
    dr_has_finding ok "COST_RUN_MAX_USD=25.00 (suggested 8.00 = 2 x 4.00, the dearest single run of this profile in the last 30 days)"
}
dr_case "spend: the suggested day and month limits sum every deployed profile, the run ceiling reads this one" case_suggestion_sums_every_profile

case_missing_key_without_history() {
    dr_install
    dr_p_unset COST_DAY_MAX_USD
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "COST_DAY_MAX_USD is not set, and no default stands in for it; no usage record exists under any profile's state directory, so nothing suggests a figure" "$(KEY_FIX COST_DAY_MAX_USD)"
}
dr_case "spend: a missing key with no usage record anywhere still fails and says nothing suggests a figure" case_missing_key_without_history

case_missing_key_few_runs() {
    dr_install
    dc_usage 4 review 2; dc_usage 8 review 2; dc_usage 12 review 2
    dr_p_unset COST_RUN_MAX_USD
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "COST_RUN_MAX_USD is not set, and no default stands in for it; 3 run(s) with a cost in the last 30 days is fewer than the 5 a suggestion needs" "$(KEY_FIX COST_RUN_MAX_USD)"
}
dr_case "spend: a profile with three runs in 30 days has its key named and no figure suggested" case_missing_key_few_runs

case_malformed_key() {
    dr_install
    dr_p COST_MONTH_MAX_USD lots
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "COST_MONTH_MAX_USD is 'lots', which is not a positive number of US dollars; no usage record exists under any profile's state directory, so nothing suggests a figure" "set COST_MONTH_MAX_USD in profiles/magent/profile.env"
}
dr_case "spend: a limit that is not a number fails" case_malformed_key

case_billing_per_token() {
    dr_install
    dr_ans claude-auth '{"loggedIn": true, "authMethod": "api_key"}' 0
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "billing: per token. cost_usd_estimate approximates the invoice, so the day and month limits are the binding ones"
}
dr_case "spend: an API key bills per token, and the doctor says the day and month limits bind" case_billing_per_token

case_billing_unreadable() {
    dr_install
    dr_ans claude-auth 'not json' 0
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "billing: cannot tell, \`claude auth status --json\` gave no readable answer" "run \`claude auth status\` and read authMethod"
}
dr_case "spend: an answer the doctor cannot read leaves the billing unknown, and it says so" case_billing_unreadable

case_billing_logged_out() {
    dr_install
    dr_ans claude-auth '{"loggedIn": false, "authMethod": "none"}' 0
    dr_doctor
    dr_has_finding warn "billing: cannot tell, claude is not logged in" "claude auth login"
}
dr_case "spend: a logged-out claude leaves the billing unknown" case_billing_logged_out

case_billing_not_installed() {
    dr_install
    dr_absent claude
    dr_doctor
    dr_has_finding warn "billing: cannot tell, claude is not on the search path" "run \`claude auth status\` and read authMethod"
}
dr_case "spend: with no claude on the path the billing is unknown, and it says so" case_billing_not_installed

case_unknown_runs() {
    dr_install
    mkdir -p "$CZ_STATE/logs"
    # Started the model two days ago and left no usage record.
    local stem; stem="$(date -u -d "@$(( $(date +%s) - 2 * 86400 ))" +%Y-%m-%dT%H-%M)-review"
    : > "$CZ_STATE/logs/$stem.commands"
    dc_usage 6 review 2
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "1 run(s) in the last 30 days started the model and left no cost figure, so their spend is unknown and the sums miss it: state/$stem" "read their logs; scripts/transcript.py writes the record"
}
dr_case "spend: a run that started the model two days ago and left no usage record is a warning that names it" case_unknown_runs

case_runs_all_recorded() {
    dr_install
    dc_six
    dr_doctor
    cz_expect_rc 0
    dr_has_finding ok "every run in the last 30 days that started the model has a usage record"
}
dr_case "spend: when every run has a usage record the doctor says so" case_runs_all_recorded

case_suspect_marker() {
    dr_install
    mkdir -p "$CZ_STATE/state"
    printf '{"task": "review", "run_id": "2026-01-01T00-00-review", "reason": "zero model calls; zero cost", "at": 1}\n' > "$CZ_STATE/state/suspect-review.json"
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "suspect run, 2026-01-01T00-00-review: zero model calls; zero cost" "read the log, then remove suspect-review.json"
}
dr_case "spend: the marker a suspect run left is a warning with the run and the reason" case_suspect_marker

case_other_backend() {
    dr_install
    dr_p BACKEND codex
    printf 'b\n' > "$DR_SHARE/backends/codex.sh"
    dr_present codex
    dr_doctor
    cz_expect_rc 0
    dr_has_finding warn "backend codex writes no usage record, so the day and month sums never see its runs and no per-run cap is passed to it" "run model tasks on the claude backend, or accept that spend is unmeasured"
    dr_expect_calls claude
}
dr_case "spend: a profile on codex is told its runs are not measured and capped, and claude is never asked how it bills" case_other_backend

# --- the check that cannot run fails ----------------------------------------------------

case_script_missing() {
    dr_install
    rm "$DR_SHARE/scripts/cost-guard.py"
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "scripts/cost-guard.py is not installed, so no model task can start" "./install.sh"
}
dr_case "spend: a deployment without cost-guard.py fails, because no model task can start there" case_script_missing

case_profile_without_state_dir() {
    dr_install
    mkdir -p "$DR_SHARE/profiles/other"; : > "$DR_SHARE/profiles/other/profile.env"
    cz_set MAINTAINER_PROFILE magent
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "the spend check could not run (exit 2): cost-guard: $DR_SHARE/profiles/other/profile.env: no STATE_DIR comes out of it, so this profile's spend cannot be counted" "no model task starts until it can; fix what it names"
}
dr_case "spend: a deployed profile with no STATE_DIR makes the check fail instead of leaving its spend out" case_profile_without_state_dir

case_crashing_script() {
    dr_install
    printf '#!/usr/bin/env python3\nraise SystemExit(5)\n' > "$DR_SHARE/scripts/cost-guard.py"
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "the spend check could not run (exit 5)" "no model task starts until it can; fix what it names"
}
dr_case "spend: a cost-guard.py that exits non-zero is a failure with its exit status" case_crashing_script

case_unknown_level() {
    dr_install
    printf '#!/usr/bin/env python3\nprint("fine\\tall good\\t")\n' > "$DR_SHARE/scripts/cost-guard.py"
    dr_doctor
    cz_expect_rc 1
    dr_has_finding fail "the spend check answered 'fine', which this doctor does not know" "reinstall with ./install.sh so scripts/cost-guard.py matches this doctor"
}
dr_case "spend: a line with a level the doctor does not know is a failure, never a pass" case_unknown_level

cz_finish
