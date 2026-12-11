#!/usr/bin/env bash
# Run one unattended maintenance pass and leave an auditable trail.
#
# Usage: run.sh <profile> <task>
#
# Refuses to start as the wrong GitHub account, refuses to start on a failed
# refresh, refuses to finish without a report, and notifies the desktop on any
# failure so a broken timer cannot fail quietly for a week.
set -uo pipefail

# Wrapped in a function on purpose: bash reads a script incrementally by byte
# offset, so editing this file while a run is in flight corrupts the running
# copy. That happened on 2026-09-02 and killed a finished run with
# "unexpected EOF" after 17 minutes of real work, having already posted three
# comments. A function is parsed whole before it executes, so an edit can no
# longer reach a live run.
main() {

# Resolve the tree we were installed into. In the repository this file is
# lib/run.sh, so profiles live one level up; installed, it sits beside them.
# Checking both is what makes `./install.sh` and a git checkout behave the same.
# Getting this wrong is silent: the unit exits 64 and the timer logs nothing.
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if   [ -d "$here/profiles" ];    then local_root="$here"
elif [ -d "$here/../profiles" ]; then local_root="$(cd "$here/.." && pwd)"
else echo "run.sh: cannot find a profiles/ directory beside or above $here" >&2; exit 64
fi
# Backends move with the same ambiguity: lib/backends in the repository,
# backends/ beside run.sh once installed.
if   [ -d "$local_root/backends" ];     then BACKEND_DIR="$local_root/backends"
elif [ -d "$local_root/lib/backends" ]; then BACKEND_DIR="$local_root/lib/backends"
else echo "run.sh: cannot find a backends/ directory under $local_root" >&2; exit 64
fi
# profile.sh holds the shared helpers, and nothing here loaded them. The EXIT
# trap below calls maintainer_scrub_secret, so for the whole life of that trap
# the call resolved to nothing: bash wrote "maintainer_scrub_secret: command
# not found" into the log, the `|| true` beside it turned that into success, and
# the pinned token was never removed from anything the run left behind. The
# suite only grepped run.sh for the name, which is present either way.
# Installed, profile.sh sits beside this file; in the repository it is lib/.
if   [ -f "$local_root/lib/profile.sh" ]; then PROFILE_LIB="$local_root/lib/profile.sh"
elif [ -f "$local_root/profile.sh" ];     then PROFILE_LIB="$local_root/profile.sh"
else echo "run.sh: cannot find profile.sh beside or under $local_root" >&2; exit 64
fi
# shellcheck disable=SC1090
. "$PROFILE_LIB"
# Refuse at the start rather than discover it on the way out. An exit-path guard
# that cannot run is worth less than no guard, because the log reads as though
# it cleaned up.
declare -F maintainer_scrub_secret >/dev/null \
    || { echo "run.sh: $PROFILE_LIB defines no maintainer_scrub_secret, so the exit scrub would be a no-op" >&2; exit 64; }
# --show-prompt assembles the prompt and prints it, touching nothing. It is the
# answer to "what exactly does this thing tell an agent to do in my name", and
# it must stay the SAME assembly the run uses, not a copy: a preview that
# reassembles the prompt its own way is a preview of a different agent.
show=0
if [ "${1:-}" = "--show-prompt" ]; then show=1; shift; fi
profile="${1:?usage: run.sh [--show-prompt] <profile> <task>}"
task="${2:?usage: run.sh [--show-prompt] <profile> <task>}"

# A run must not start inside another run.
#
# The agent inherits this process's environment, so `run.sh` is reachable from
# inside a pass: nothing stopped one profile's rehearsal from launching a full
# run of another. That it stayed a rehearsal was luck, because MAINTAINER_POST
# happened to be inherited too. Refuse instead of relying on that.
#
# A preview is exempt: reading the prompt from inside a run is harmless.
if [ -n "${MAINTAINER_IN_RUN:-}" ] && [ "$show" = 0 ]; then
    echo "run.sh: already inside the run '$MAINTAINER_IN_RUN'; refusing to start" \
         "'$profile/$task' from within it" >&2
    exit 78
fi

PROFILE_DIR="$local_root/profiles/$profile"
[ -f "$PROFILE_DIR/profile.env" ] || { echo "run.sh: no profile '$profile'" >&2; exit 64; }
# Defaults first, so a profile that declares nothing still has a value for every
# tunable, then the profile, then MAINTAINER_<KEY> from the environment.
maintainer_load_defaults || exit 64
# shellcheck disable=SC1091
. "$PROFILE_DIR/profile.env"
maintainer_apply_overrides
export PROFILE_DIR REPO_PATH
# ACCOUNT and PROD_GLOBS travel too: maintainer-merge reads both, and a tool
# called from inside a run must not have to re-derive what the run already knows.
export MAINTAINER_REPO="$REPO_PATH" MAINTAINER_SLUG="$REPO_SLUG" MAINTAINER_STATE="$STATE_DIR"
export MAINTAINER_ACCOUNT="$GH_ACCOUNT" PROD_GLOBS="${PROD_GLOBS:-}"
export CLAIM_LABEL="${CLAIM_LABEL:-}"
# And the profile name itself. bin/maintainer stopped defaulting to a hardcoded
# profile in v0.2.0 and now enumerates the deployed ones and refuses when two
# are present, which is right. But run.sh calls `maintainer start` without
# saying which profile it is running, so from 07:38 on the day v0.2.0 was
# deployed EVERY scheduled run died with "2 profiles are deployed; set
# MAINTAINER_PROFILE". It failed closed and alerted, which is the only reason
# this is a story about an hour rather than about a week.
#
# The test that should have caught it replaces `maintainer` with a stub that
# ignores its environment, so it measured run.sh talking to a helper that cannot
# fail this way.
export MAINTAINER_PROFILE="$profile"
# scripts/ sits under local_root in both layouts: repo/scripts, and $share/scripts
# once installed. local_root already accounts for the difference.
[ -d "$local_root/scripts" ] && export MAINTAINER_SCRIPTS="$local_root/scripts"

case " $TASKS " in *" $task "*) ;; *) echo "run.sh: unknown task '$task'" >&2; exit 64 ;; esac; [ "$task" != land ] || [ "$show" = 1 ] || exec "$HELPER" land
model_var="MODEL_$task"; model="${!model_var:?no model configured for $task}"
# The helper takes its task list and skill label from the profile rather than
# from a dict in its own source, so a second repository needs no code change.
skill_var="SKILL_$task"
export MAINTAINER_TASKS="$TASKS" MAINTAINER_SKILL="${!skill_var:-}"
# The backend reads THINKING_<task> out of the profile.
export MAINTAINER_TASK="$task"

# The scheduler is not the only thing that decides cadence, because not every
# scheduler can express one. systemd says "every 5 days" and means it; launchd's
# StartCalendarInterval cannot say it at all, so the macOS agents fire daily,
# and cron's day-of-month stepping runs on the 31st and again on the 1st. Until
# this gate existed, the macOS installer claimed the since-last-run state
# enforced the cadence. Nothing did: `audit` would have run five times a week.
#
# The baseline is promoted by `finish` only on success, so a run that failed
# does not lock out its own retry.
# $1, when given, says where this call happened, so a run superseded while it
# queued does not read like a run the scheduler suppressed.
min_gate() {
    [ "${forced:-0}" = 1 ] && return 0
    # Two statements, not one. `local a=X b=${!a}` expands every word before the
    # builtin assigns any of them, so the indirect reference sees an unset name
    # and bash reports "invalid indirect expansion". The gate then fell through
    # and every task ran regardless of its interval.
    local var min
    var="MIN_HOURS_$task"
    min="${!var:-0}"
    [ "$min" = 0 ] && return 0
    local f="$STATE_DIR/state/last-$task.json"
    [ -f "$f" ] || return 0
    local last now age tol min_s m
    last="$(stat -c %Y "$f" 2>/dev/null || stat -f %m "$f" 2>/dev/null || echo 0)"
    now="$(date +%s)"
    # A minimum that is not a number complains here, with `[`'s own message, and the gate falls
    # open (plan decision D11). Past this line `min` is an integer as `[` reads one.
    [ "$min" -ge 0 ] || return 0
    m="${min//[[:space:]]/}"; m="${m#+}"
    min_s=$(( 10#$m * 3600 ))
    age=$(( now - last ))
    # Seconds, never whole hours (magent#361). A 2 hour timer read age 1 at 1 h 56 m and skipped, so
    # its cadence was 4 hours. The timer fires up to RandomizedDelaySec late and up to AccuracySec
    # beyond that, so a skip has to survive the minimum less both (magent#335). Without the
    # tolerance the test is the plain one and the timer is not asked; a timer that cannot be read
    # has a tolerance of 0, the gate as it always was.
    [ "$age" -ge "$min_s" ] && return 0
    tol="$(maintainer_gate_tolerance "$profile" "$task")"
    [ $(( age + tol )) -lt "$min_s" ] || return 0
    record_check "$now" "cadence"
    printf 'skipped: %s last ran %dh ago, minimum is %dh%s (MAINTAINER_FORCE=1 overrides)\n' \
        "$task" "$(( age / 3600 ))" "$min" "${1:+, $1}"
    exit 0
}

# state/last-<task>.json is the last SUCCESS and state/checked-<task>.json is the last CHECK: a
# run that looked at the task and decided not to start, here or when a later gate finds nothing
# changed (magent#334), writes only the second. The doctor and the overdue check of every run
# read last-<task>.json alone, so a task that is checked and never succeeds still goes red; the
# finding shows the check beside the success. A write that fails costs the line in the finding.
record_check() {  # $1 = epoch seconds, $2 = why the run did not start
    local f="$STATE_DIR/state/checked-$task.json"
    mkdir -p "$STATE_DIR/state" 2>/dev/null || return 0
    printf '{"task": "%s", "skipped": "%s"}\n' "$task" "$2" > "$f.$$.tmp" 2>/dev/null \
        && touch -d "@$1" "$f.$$.tmp" 2>/dev/null && mv -f "$f.$$.tmp" "$f" 2>/dev/null \
        || rm -f "$f.$$.tmp" 2>/dev/null
    return 0
}
# Read once into a shell variable, because the gate is consulted a second time
# after the lock and MAINTAINER_FORCE is unset before then.
forced=0
[ "${MAINTAINER_FORCE:-0}" = 1 ] && forced=1
[ "$show" = 1 ] || min_gate
# The override is consumed here and must not travel any further. It reached the
# agent's environment, so every `run.sh` the agent invoked skipped its cadence
# gate: a repro that should have printed "skipped" started a real pass instead.
unset MAINTAINER_FORCE
# And mark this process, so anything started from inside it can tell.
export MAINTAINER_IN_RUN="$profile/$task"

stamp="$(date +%Y-%m-%dT%H-%M)"
if [ "$show" = 1 ]; then
    # A preview leaves no trace. Without this the suite's --show-prompt calls
    # opened a log file per task in the live state directory, and 22 empty logs
    # landed in the real audit trail during a single test run.
    log=/dev/null
else
    logs="$STATE_DIR/logs"; mkdir -p "$logs"
    log="$logs/$stamp-$task.log"
fi
# ~/.cargo/bin too: rustup puts the toolchain there and a systemd user unit
# does not read the shell profile that adds it. An unattended ci run on
# 2026-09-07 hit `cargo: command not found` (rc=127) on its first command and
# prefixed PATH by hand for every Rust gate after it.
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"

# One notification shape, for the failure and the success alike.
#
# The old one passed the raw error string straight to notify-send, so what
# reached the desktop was
#
#   maintainer: sysknife/review failed
#   backend claude unusable: missing /home/<user>/<a long absolute path>/settings.json
#
# which is a shell message, not a message to a person. It said what broke in the
# vocabulary of the thing that broke, gave no next step, and spent two thirds of
# its width on an absolute path. And there was no notification at all for a run
# that SUCCEEDED, so the only time this agent spoke to its owner was to complain.
notify() {  # $1 = urgency, $2 = title, $3.. = body lines
    # A headless host has nobody to tell, and the test suite must never reach a
    # real desktop. On 2026-09-10 every execution of tests/run-tests.sh fired a
    # critical popup reading "gh is authenticated as 'someone-else'", which is a
    # stub in that suite: two cases build a minimal PATH that excludes the
    # notify-send stub, so /usr/bin/notify-send won. Fixing those two sites
    # would leave the next minimal-PATH case free to do it again.
    [ "${MAINTAINER_NOTIFY:-on}" = off ] && return 0
    local urgency="$1" title="$2"; shift 2
    local body; body="$(printf '%s\n' "$@")"
    DISPLAY="$(session_display)" DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$(id -u)/bus" \
        notify-send -u "$urgency" -a maintainer "$title" "$body" 2>/dev/null || true
}

# Turn what broke into what to do about it. Anything unmatched falls through
# verbatim, because a wrong translation is worse than an untranslated string.
humanise() {  # $1 = raw message -> "sentence\nfix: command"
    case "$1" in
        *"unusable: missing"*settings*|*"unusable: missing"*opencode*)
            printf 'Claude Code has no settings file for this profile.\nfix  ./install.sh' ;;
        *"not on PATH"*)
            printf '%s\nfix  install it, then: maintainer-doctor' "$1" ;;
        *"refresh failed"*)
            printf 'The checkout could not be refreshed, so no agent ran.\nfix  maintainer-doctor' ;;
        *"held the lock"*)
            printf 'Another run held the shared tree for over %ss.\nfix  maintainer status, then wait or kill it' "$LOCK_WAIT" ;;
        *"authenticated as"*)
            printf '%s\nfix  gh auth switch --user %s' "$1" "$GH_ACCOUNT" ;;
        *"produced no report"*)
            printf 'The run ended without writing a report, so it is not auditable.\nfix  read the log below' ;;
        *"OAuth session expired"*|*"Failed to authenticate"*|*"failed to authenticate"*)
            printf 'The backend login has expired, so every slot fails until you renew it.\nfix  claude /login' ;;
        *"credit balance is too low"*)
            printf 'The backend account is out of credit. No retry pays an invoice.\nfix  top up the account, then: maintainer-doctor' ;;
        *"only you can clear"*)
            printf '%s\nfix  claude /login, then: maintainer-doctor' "$1" ;;
        *"cannot enforce POST=off"*)
            printf '%s\nfix  set BACKEND=claude or BACKEND=opencode in profile.env' "$1" ;;
        *"no rehearsal wall"*)
            printf 'POST=off, but no rehearsal deny wall is deployed for this profile.\nfix  ./install.sh' ;;
        *"spend limit reached"*)
            printf '%s\nfix  wait for the window to pass, or raise the limit in profile.env (maintainer-doctor says to what)' "$1" ;;
        "cost guard:"*)
            printf '%s\nfix  maintainer-doctor' "$1" ;;
        *) printf '%s' "$1" ;;
    esac
}

# The display, asked for rather than assumed.
#
# This hardcoded DISPLAY=:1, which is right on one machine and wrong on a
# session that is :0, on Wayland with no XWayland, on a headless box, and while
# nobody is logged in, which is exactly the state `loginctl enable-linger`
# creates. Combined with the trailing `|| true` on notify-send, a nightly
# failure could reach nobody and say nothing about it.
session_display() {
    local d
    # USER is unset under `podman run`, and `set -u` would kill the run here,
    # on the path that only runs when something has already gone wrong.
    local who; who="${USER:-$(id -un 2>/dev/null)}"
    d="$(loginctl show-session "$(loginctl show-user "$who" -p Display --value 2>/dev/null)" \
         -p Display --value 2>/dev/null)"
    printf '%s' "${d:-${DISPLAY:-:0}}"
}

# A failure that retries itself, reported without interrupting anybody.
#
# 2026-09-08 produced six unit failures and up to twelve critical desktop
# popups, because each one alerts twice: this file calls `alert`, then exits
# non-zero and systemd's OnFailure fires platform/linux/alert.sh for a second.
# All six were `gh could not reach GitHub` or a lock wait expiring. Both are
# already in failed-<task>.json, already reported by maintainer-doctor, and
# already retried by the catch-up slot every timer carries.
#
# The record is unchanged. Only the urgency drops, because a critical popup six
# times a day for a condition that heals itself teaches you to dismiss the one
# that matters.
# Writes the marker `maintainer status` and maintainer-doctor read. The marker lives in the state
# directory, which is the disk that fills (magent#361): a full disk then costs the record as well
# as the run, and nothing was left but this process's stderr. A write the helper cannot make goes to
# a second file under the runtime directory, a tmpfs, and stderr names where it went.
record_failure() {  # $1 = the message
    local second
    "$HELPER" failed "$task" "$1" "$log" >/dev/null 2>&1 && return 0
    second="${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}/maintainer-failed.log"
    if printf '%s %s/%s %s\n' "$(date -Is)" "$profile" "$task" "$1" >>"$second" 2>/dev/null; then
        printf 'run.sh: could not even record the failure marker; wrote it to %s instead\n' "$second" >&2
    else
        printf 'run.sh: could not even record the failure marker, and could not write it to %s either\n' "$second" >&2
    fi
}

alert_transient() {
    printf '%s\n' "$1" | tee -a "$log" >&2
    record_failure "$1"
    notify low "maintainer · $profile $task · will retry" \
        "$(humanise "$1")" "log  $log"
}

alert() {
    printf '%s\n' "$1" | tee -a "$log" >&2
    # A preview reports the refusal and stops there. Recording it would mark the
    # task failed in `maintainer status` until the next real success, and toast
    # and page someone over a command that only prints.
    [ "$show" = 1 ] && return 0
    # 1. Disk first. No display, no bus, no network, no way for this to be
    #    swallowed. `maintainer status` prints it in red at the top until a
    #    successful run of the same task clears it.
    record_failure "$1"
    # 2. Desktop, best effort.
    notify critical "maintainer · $profile $task · FAILED" \
        "$(humanise "$1")" "log  $log"
    # 3. Whatever the site uses. ntfy, mail, a webhook: the profile names it,
    #    because a notification channel is site-specific and this file is not.
    #    Failure here is reported and never fatal; an alert path that can abort
    #    a run is worse than no alert path.
    if [ -n "${MAINTAINER_ALERT_CMD:-}" ]; then
        if ! MAINTAINER_ALERT_TASK="$profile/$task" MAINTAINER_ALERT_LOG="$log" \
             sh -c "$MAINTAINER_ALERT_CMD" "$0" "$1" >>"$log" 2>&1; then
            printf 'run.sh: MAINTAINER_ALERT_CMD failed; the marker and the log still stand\n' \
                >>"$log"
        fi
    fi
}

# Tasks of this profile that have stopped (magent#335).
#
# `alert` speaks when a run fails. A task whose timer never fired, or fired into a
# closed laptop for a week, fails nothing and so says nothing: its last success
# gets older. Every run therefore judges the OTHER tasks of its profile with the
# decision maintainer-doctor uses (lib/profile.sh maintainer_overdue_scan: the last success
# against the limit the task's own timer sets, and a timer that cannot run or be read),
# tells the desktop, and leaves the finding on the first line of its own report. It runs
# before anything that needs the network, because a run that cannot reach GitHub exits 75
# and an overdue task is most often overdue for that very reason.
overdue_lines=""

# A popup for a task goes out at most once a day. The mark is the mtime of
# state/overdue-<task>.notified, stamped with the clock the decision used. There is no lock:
# two runs that start in the same second can both pass the check and raise one popup each.
overdue_claim() {  # $1 = task; succeeds when this run may raise the popup, and records that it did
    local mark="$STATE_DIR/state/overdue-$1.notified" now last
    now="$(date +%s)"
    if [ -f "$mark" ]; then last=$((now - $(maintainer_overdue_mtime "$mark"))); else last=missing; fi
    [ "$(maintainer_overdue_notify_due "$last")" = send ] || return 1
    # A mark that cannot be written costs a popup per run, which beats a swallowed one.
    mkdir -p "$STATE_DIR/state" 2>/dev/null
    touch -d "@$now" "$mark" 2>/dev/null \
        || printf 'run.sh: could not record the overdue popup for %s in %s\n' "$1" "$mark" >>"$log"
    return 0
}

overdue_alert() {  # $1 = task, $2 = the finding, $3 = its timer unit
    notify critical "maintainer · $profile $1 · OVERDUE" "$2" "fix  systemctl --user status $3" "log  $log"
    if [ -n "${MAINTAINER_ALERT_CMD:-}" ]; then
        if ! MAINTAINER_ALERT_TASK="$profile/$1" MAINTAINER_ALERT_LOG="$log" \
             sh -c "$MAINTAINER_ALERT_CMD" "$0" "$2" >>"$log" 2>&1; then
            printf 'run.sh: MAINTAINER_ALERT_CMD failed; the finding is in this log and in the report\n' >>"$log"
        fi
    fi
}

overdue_check() {
    local rows row t verdict unit text
    # Without a systemd user session there are no timers to read, and maintainer-doctor says so.
    [ -n "${TASKS:-}" ] && maintainer_overdue_session || return 0
    if ! rows="$(maintainer_overdue_scan "$STATE_DIR" "$profile" "$(date +%s)" "$task")"; then
        printf 'run.sh: the overdue check could not read the profile, so no other task was judged\n' >>"$log"
        return 0
    fi
    while IFS= read -r row; do
        [ -n "$row" ] || continue
        IFS=$'\t' read -r t verdict _ _ _ unit _ <<<"$row"
        case "$verdict" in
            overdue|stale|timer|minbad)
                text="$(maintainer_overdue_text "$row")"
                overdue_lines="$overdue_lines$text"$'\n'
                printf 'overdue: %s\n' "$text" >>"$log"
                if overdue_claim "$t"; then
                    overdue_alert "$t" "$text" "$unit"
                else
                    printf 'overdue: %s was reported less than a day ago, so no popup\n' "$t" >>"$log"
                fi ;;
        esac
    done <<<"$rows"
}

# The finding goes on the first line of the report once the run has closed it. Before
# `finish` it would hide the placeholder from the check that refuses a report nobody
# wrote, and would count the heading as body. The index line `finish` writes counts the
# report as it was then, one line per finding short of the file.
overdue_stamp_report() {  # $1 = the report
    local tmp="$1.overdue.$$"
    [ -n "$overdue_lines" ] && [ -f "$1" ] || return 0
    if { sed 's/^/> /' <<<"${overdue_lines%$'\n'}"; printf '\n'; cat "$1"; } >"$tmp" && mv -f "$tmp" "$1"; then
        printf 'overdue: the finding is on the first line of %s\n' "$1" >>"$log"
    else
        rm -f "$tmp"
        printf 'run.sh: could not write the overdue finding into %s\n' "$1" >>"$log"
    fi
}

# What the machine allows a run, as opposed to what the repository allows (magent#361).
#
# The per-profile lock holds tasks of one profile apart and lets profiles run model sessions and
# podman verifies side by side. Their memory adds up, and an out-of-memory kill lands in
# `killed-silently`, a failure that needs a person. The figures behind the four values are in
# the profile.env files.
#
# Four limits, all declared in profile.env with the reason beside the number:
#   HOST_MAX_RUNS           how many runs of ALL profiles may work at once
#   MIN_FREE_GIB            the free space a run needs on the state directory and the podman
#                           storage before it starts
#   MIN_FREE_TMP_GIB        the free space a run needs on TMPDIR, which holds scratch and not
#                           images, and can be a RAM tmpfs that a person's sessions share
#   CATCHUP_SPREAD_SECONDS  how far a timer that fired late (after a resume) spreads its start
# A value that is not a number refuses the run. There is no silent fallback: a limit that is
# quietly off is the failure this exists to end.
host_limits_check() {
    case "$HOST_MAX_RUNS" in ''|*[!0-9]*|0|0[0-9]*)
        alert "HOST_MAX_RUNS='$HOST_MAX_RUNS' is not a whole number of at least 1; set it in profile.env"; exit 1 ;; esac
    case "$MIN_FREE_GIB" in ''|*[!0-9]*|0|0[0-9]*)
        alert "MIN_FREE_GIB='$MIN_FREE_GIB' is not a whole number of at least 1; set it in profile.env"; exit 1 ;; esac
    [ "${#MIN_FREE_GIB}" -le 6 ] || { alert "MIN_FREE_GIB='$MIN_FREE_GIB' is above 999999, the largest floor accepted (GiB); set it in profile.env"; exit 64; }
    case "$MIN_FREE_TMP_GIB" in ''|*[!0-9]*|0|0[0-9]*)
        alert "MIN_FREE_TMP_GIB='$MIN_FREE_TMP_GIB' is not a whole number of at least 1; set it in profile.env"; exit 1 ;; esac
    [ "${#MIN_FREE_TMP_GIB}" -le 6 ] || { alert "MIN_FREE_TMP_GIB='$MIN_FREE_TMP_GIB' is above 999999, the largest floor accepted (GiB); set it in profile.env"; exit 64; }
    case "$CATCHUP_SPREAD_SECONDS" in ''|*[!0-9]*)
        alert "CATCHUP_SPREAD_SECONDS='$CATCHUP_SPREAD_SECONDS' is not a whole number of seconds; set it in profile.env"; exit 1 ;; esac
}

# FNV-1a over the bytes of $1, 32 bits, as a decimal. It spreads names without a clock or a random
# number, so a unit lands on the same offset on every resume and the offsets can be tested.
host_hash() {
    local s="$1" h=2166136261 i c
    for (( i = 0; i < ${#s}; i++ )); do
        printf -v c '%d' "'${s:i:1}"
        h=$(( ((h ^ c) * 16777619) & 4294967295 ))
    done
    printf '%s' "$h"
}

# A timer that fires after a resume fires at the moment the laptop wakes, whatever time it was set
# for, so every timer that came due in the night starts together. systemd hands the unit the time
# it was set for in TRIGGER_TIMER_REALTIME_USEC. A start later than that by more than the timer's
# own jitter (RandomizedDelaySec plus AccuracySec, or systemd's default accuracy of 60 s when the
# timer cannot be read) is a catch-up, and waits a fixed offset inside CATCHUP_SPREAD_SECONDS that
# its profile and task name decide. A run no timer started, or one on time, does not wait.
catchup_wait() {
    local trig late jitter delay accuracy offset
    [ "$CATCHUP_SPREAD_SECONDS" -gt 0 ] || return 0
    trig="${TRIGGER_TIMER_REALTIME_USEC:-}"
    case "$trig" in ''|*[!0-9]*) return 0 ;; esac
    late=$(( $(date +%s) - trig / 1000000 ))
    jitter="$(maintainer_timer_jitter "$profile" "$task")"
    delay="${jitter%% *}"; accuracy="${jitter##* }"
    [ "$accuracy" = - ] && accuracy=60
    [ "$late" -gt $(( delay + accuracy )) ] || return 0
    offset=$(( $(host_hash "$profile/$task") % (10#$CATCHUP_SPREAD_SECONDS + 1) ))
    [ "$offset" -gt 0 ] || return 0
    printf 'catch-up: the timer fired %ss late; waiting %ss so the tasks of a resume do not start together\n' \
        "$late" "$offset" >>"$log"
    sleep "$offset"
}

# One slot file per slot, under the runtime directory so a reboot clears them and a full disk
# cannot stop them being opened. Descriptor 8 holds the slot, and the agent inherits it as it
# inherits the profile lock on 9, so a slot stays taken while anything the run started is alive.
# Each slot is tried without waiting, in order. When every one is busy the run queues on one, the
# one its name hashes to, and the kernel wakes the waiters of a file in the order they came. The
# wait spends what is left of LOCK_WAIT after the profile lock, because the two waits share the
# unit's start budget (platform/linux/maintainer@.service) and sequential waits of LOCK_WAIT each
# would outlast it.
take_host_slot() {
    local dir slot first left
    dir="${XDG_RUNTIME_DIR:-$HOME/.local/state}/maintainer-host"
    if ! mkdir -p "$dir" 2>/dev/null; then
        alert "cannot create $dir for the host slots; refusing to run"
        exit 1
    fi
    for (( slot = 1; slot <= HOST_MAX_RUNS; slot++ )); do
        if ! exec 8>"$dir/host-run.$slot.lock"; then
            alert "cannot open $dir/host-run.$slot.lock for the host slot; refusing to run"
            exit 1
        fi
        flock -n 8 && return 0
    done
    first=$(( $(host_hash "$profile/$task") % HOST_MAX_RUNS + 1 ))
    left=$(( lock_deadline - $(date +%s) ))
    printf 'host slots busy (HOST_MAX_RUNS=%s): waiting for a host slot, up to %ss\n' \
        "$HOST_MAX_RUNS" "$(( left > 0 ? left : 0 ))" >>"$log"
    if [ "$left" -gt 0 ] && exec 8>"$dir/host-run.$first.lock" && flock -w "$left" 8; then
        return 0
    fi
    alert_transient "another run held the host slot for over ${LOCK_WAIT}s (HOST_MAX_RUNS=$HOST_MAX_RUNS), so this one never started"
    exit 75
}

# Where podman keeps images and layers: the graphroot of the user's storage.conf when it names one,
# else the rootless default. Asked of the files, not of `podman info`, which would start podman.
podman_storage_dir() {
    local conf root
    conf="${CONTAINERS_STORAGE_CONF:-${XDG_CONFIG_HOME:-$HOME/.config}/containers/storage.conf}"
    root="$(sed -n 's/^[[:space:]]*graphroot[[:space:]]*=[[:space:]]*"\(.*\)"[[:space:]]*$/\1/p' "$conf" 2>/dev/null | head -1)"
    printf '%s' "${root:-${XDG_DATA_HOME:-$HOME/.local/share}/containers/storage}"
}

# The four largest entries one level under $1, as `<size> GiB <path>` joined by commas, the
# directory itself left out and equal sizes in name order. Printed to the log by a refusal so the
# next one says what filled the mount. du is given 10 seconds and every error is dropped: a
# diagnosis that cannot be made adds nothing and never changes the refusal.
disk_hogs() {
    timeout 10 du -xk --max-depth=1 -- "$1" 2>/dev/null | LC_ALL=C sort -t $'\t' -k1,1nr -k2,2 \
        | awk -F '\t' -v dir="$1" '$2 != dir && n < 4 { printf "%s%.1f GiB %s", (n++ ? ", " : ""), $1 / 1048576, $2 } END { if (n) printf "\n" }'
}

# $1 = what the path is, $2 = the path, $3 = the floor in GiB, $4 = the name of the setting that
# holds it. df is asked about the nearest directory that exists, since a storage nobody has used
# yet has no mount of its own to ask about. A df that fails, or whose answer is not a number,
# refuses the run: a guard that cannot ask must not pass.
disk_floor_one() {
    local role="$1" path="$2" floor="$3" setting="$4" probe row avail mount hogs
    probe="$path"
    while [ ! -e "$probe" ] && [ "$probe" != / ] && [ "$probe" != . ]; do probe="$(dirname "$probe")"; done
    if ! row="$(df -Pk -- "$probe" 2>/dev/null)"; then
        alert "disk floor: cannot read the free space of $path ($role): df failed; refusing to run"
        exit 1
    fi
    row="$(printf '%s\n' "$row" | awk 'NR == 2 { a = $4; $1 = $2 = $3 = $4 = $5 = ""; sub(/^ +/, ""); printf "%s\t%s", a, $0 }')"
    avail="${row%%$'\t'*}"; mount="${row#*$'\t'}"
    case "$avail" in ''|*[!0-9]*)
        alert "disk floor: cannot read the free space of $path ($role): df printed nothing usable; refusing to run"
        exit 1 ;; esac
    [ "$avail" -ge $(( floor * 1048576 )) ] && return 0
    hogs="$(disk_hogs "$probe")"
    [ -n "$hogs" ] && printf 'largest under %s: %s\n' "$probe" "$hogs" >>"$log"
    # A full disk heals only when somebody frees it, but the refusal costs a run nothing and the
    # next slot looks again, so it is the transient kind with the mount named.
    alert_transient "disk floor: only $(awk -v k="$avail" 'BEGIN { printf "%.1f", k / 1048576 }') GiB free on $mount ($role $path), below $setting=$floor; no run started"
    exit 75
}

disk_floor() {
    disk_floor_one "the state directory" "$STATE_DIR" "$MIN_FREE_GIB" MIN_FREE_GIB
    if command -v podman >/dev/null 2>&1; then
        disk_floor_one "the podman storage" "$(podman_storage_dir)" "$MIN_FREE_GIB" MIN_FREE_GIB
    fi
    disk_floor_one "the temporary directory" "${TMPDIR:-/tmp}" "$MIN_FREE_TMP_GIB" MIN_FREE_TMP_GIB
}

# Rehearsal: the agent does the whole run and reaches nobody.
#
# A first run that posts is the reason people do not try an unattended
# maintainer at all. With POST=off the backend gets a deny wall that also blocks
# every verb that writes to GitHub, and the prompt says so, so the agent stops
# rather than retrying around a refusal it does not expect. Both, because the
# prompt alone is a request and the wall alone produces a confused run.
POST="${POST:-on}"
# Exported, because the wall governs what the AGENT types and not what the
# tools it may call then do. `maintainer-repo prune` pushes branch deletions
# from inside a script, which no Bash deny rule can see, so a rehearsal would
# have deleted remote branches while reporting that it reached nobody.
export MAINTAINER_POST="$POST"
# The backend is sourced BEFORE the rehearsal wall is chosen, because it is the
# thing that knows where its own wall is and which variable it reads to find it.
# shellcheck disable=SC1090
. "$BACKEND_DIR/$BACKEND.sh" || { alert "no backend '$BACKEND'"; exit 64; }

# A backend with no per-command control cannot honour POST=off. Saying so is the
# only honest option: a rehearsal that silently posts is worse than no rehearsal.
if [ "$show" = 0 ] && [ "$POST" = off ] && ! declare -F backend_rehearsal >/dev/null; then
    alert "backend '$BACKEND' cannot enforce POST=off (no per-command deny list); use claude or opencode"
    exit 78
fi

if [ "$POST" = off ]; then
    # Asked, not guessed. This used to test for two filenames,
    # settings-rehearsal.json and opencode-rehearsal.json, and pick the first
    # that existed. The cursor backend reads CURSOR_CONFIG_DIR through
    # MAINTAINER_CURSOR_DIR, which nothing in the tree ever set, so a POST=off
    # run there was handed profiles/<p>/cursor, the LIVE wall, while
    # cursor-rehearsal sat rendered and unread beside it. An enumeration that
    # has to be updated for every backend is an enumeration that goes stale
    # silently, and this one did.
    if declare -F backend_rehearsal_wall >/dev/null && backend_rehearsal_wall; then
        :
    elif [ "$show" = 1 ]; then
        echo "run.sh: (preview) no rehearsal wall is rendered in this tree; a real" >&2
        echo "        run would refuse here. ./install.sh renders it." >&2
    else
        echo "run.sh: POST=off but backend '$BACKEND' has no rehearsal wall rendered for '$profile'" >&2
        echo "        re-run ./install.sh, which renders it beside the live wall" >&2
        exit 78
    fi
fi

# The deployed tree stamps itself at install time. A run report that does not
# say which build produced it is a report you cannot act on six weeks later.
MAINTAINER_VERSION="$(sed -n 's/^version=//p' "$local_root/VERSION" 2>/dev/null || true)"
MAINTAINER_VERSION="${MAINTAINER_VERSION:-unstamped}"
MAINTAINER_COMMIT="$(sed -n 's/^commit=//p' "$local_root/VERSION" 2>/dev/null || true)"
MAINTAINER_COMMIT="${MAINTAINER_COMMIT:-unknown}"
export MAINTAINER_VERSION MAINTAINER_COMMIT
{
    echo "=== run.sh $profile/$task $(date -Is) ==="
    echo "maintainer=$MAINTAINER_VERSION backend=$(backend_name) model=$model log=$log"
} >>"$log"
[ "$show" = 1 ] || overdue_check

if [ "$show" = 0 ] && ! msg="$(backend_check)"; then
    alert "backend $BACKEND unusable: $msg"
    exit 1
fi

# A backend may declare the only tasks it is fit for. Cursor does, because its
# non-interactive mode has full write access and no per-command deny list, so it
# must never be handed a task that can post, publish or merge. Enforced here
# rather than trusted to a comment in the backend file.
if declare -F backend_allowed_tasks >/dev/null; then
    allowed="$(backend_allowed_tasks)"
    case " $allowed " in
        *" $task "*) ;;
        *) alert "backend '$BACKEND' may only run: $allowed (refused '$task')"; exit 78 ;;
    esac
fi

[ "$show" = 1 ] || host_limits_check

# The prompt temp file, created in step 2. Removed on the way out by whichever
# EXIT handler this process has: scrub_pinned_token for a run, the one set at
# step 2 for a preview. A RETURN trap never fires on `exit`, so every preview
# and every run that left after step 2 used to leave the full prompt in TMPDIR.
prompt_file=""
remove_prompt_file() {
    [ -n "$prompt_file" ] && rm -f "$prompt_file"
    return 0
}

if [ "$show" = 0 ]; then

# Every task shares one working tree and `maintainer start` checks out main.
# Two at once would fight over HEAD and over target/, and the loser would review
# a tree it did not create. Wait rather than fail: a skipped run is a silent gap
# in the audit trail.
if ! command -v flock >/dev/null 2>&1; then
    alert "flock is required to run; install flock and ensure it is on PATH"
    exit 1
fi
catchup_wait
# The profile lock and the host slot after it spend one LOCK_WAIT between them. A LOCK_WAIT that is
# not a number is refused by flock below, before this is read.
lock_deadline=0
case "$LOCK_WAIT" in ''|*[!0-9]*) ;; *) lock_deadline=$(( $(date +%s) + 10#$LOCK_WAIT )) ;; esac
exec 9>"$STATE_DIR/run.lock"
if flock -w "$LOCK_WAIT" 9; then
    :
else
    flock_rc=$?
    if [ "$flock_rc" = 1 ]; then
        # 75, not 1. Another run of this profile is still working; this one is
        # superseded rather than broken, and the next catch-up slot picks it up.
        alert_transient "another run held the lock for over ${LOCK_WAIT}s, so this one never started"
        exit 75
    elif [ "$flock_rc" = 64 ]; then
        alert "flock rejected MAINTAINER_LOCK_WAIT=${LOCK_WAIT}; set it to a valid non-negative number"
        exit 1
    else
        alert "flock failed to acquire the run lock (exit $flock_rc); check flock and the run.lock file"
        exit 1
    fi
fi

# And read the cadence gate again, now that we hold the lock.
#
# The gate above ran before the wait. On 2026-09-07 `install.sh --timers` fired a
# Persistent=true catch-up for `issues` at 20:09; a second run launched at 20:23
# passed the gate against a stamp two days old, blocked here for eleven minutes,
# took the lock one second after the first run promoted that stamp, and began a
# full duplicate pass. It stopped only because the backend hit a session limit.
# Every run that queues decides its cadence on a stamp the run ahead of it is
# about to replace, and giving each timer a catch-up slot makes queueing more
# likely rather than less.
min_gate "after waiting for the lock"

# The spend guard (magent#358), before the lease and before any call to GitHub: a stop needs
# no network, and a run that is stopped must not touch the tracker.
#
# scripts/cost-guard.py sums the cost estimate of every run of every profile in this tree
# over the trailing 24 hours and the calendar month, and answers key=value lines. Over a limit
# the model task does not start. It is recorded as a failure of the task and the run exits 75,
# which the unit counts as success, so a window that heals itself raises no second popup. The
# next day or month resumes it with nobody resetting anything. The deterministic verbs
# (maintainer, maintainer-merge, the merge window) never come through here.
#
# The guard that cannot answer refuses. A missing script, a missing or malformed limit in
# profile.env, a crash and an answer with no verdict all stop the run, never pass it: an
# empty answer read as "no objection" is how a spend limit guards nothing.
cost_guard="$local_root/scripts/cost-guard.py"
cost_out=""
cost_field() { sed -n "s/^$1=//p" <<<"$cost_out" | head -1; }
cost_refuse() {  # $1 = why the guard could not decide
    alert "cost guard: $1. No model task starts without a decision. See $log"
    exit 78
}
# An alert the guard says is due, once per day or month: the desktop, then whatever the site uses.
cost_alert() {  # $1 = urgency, $2 = what the title says, $3 = the text
    notify "$1" "maintainer · $profile $task · $2" "$(humanise "$3")" "log  $log"
    if [ -n "${MAINTAINER_ALERT_CMD:-}" ]; then
        if ! MAINTAINER_ALERT_TASK="$profile/$task" MAINTAINER_ALERT_LOG="$log" \
             sh -c "$MAINTAINER_ALERT_CMD" "$0" "$3" >>"$log" 2>&1; then
            printf 'run.sh: MAINTAINER_ALERT_CMD failed; the finding is in this log\n' >>"$log"
        fi
    fi
}
cost_raise() {  # $1 = the stop message, when the run is stopped (already in the log)
    local level text; level="$(cost_field alert)"
    if [ "$level" = 100 ]; then
        cost_alert critical "SPEND LIMIT" "$1"
    elif [ -n "$level" ] && [ "$level" != none ]; then
        text="$(cost_field alert_text)"
        printf '%s\n' "$text" >>"$log"
        cost_alert normal "spend at $level percent" "$text"
    fi
}
# The seam for a hold (magent#346). A stop is recorded the way any failed task is, so
# `maintainer status` shows it and the next success clears it. When a held run exists, this
# function is where the stop becomes one.
record_budget_stop() {  # $1 = the stop message
    printf '%s\n' "$1" | tee -a "$log" >&2
    "$HELPER" failed "$task" "$1" "$log" >/dev/null 2>&1 || \
        printf 'run.sh: could not even record the failure marker\n' >&2
}
[ -f "$cost_guard" ] || cost_refuse "$cost_guard is missing"
# A shell names itself and a line number when it cannot find a command, which no other build says.
command -v python3 >/dev/null 2>&1 || cost_refuse "python3: command not found (exit 127)"
cost_rc=0
cost_out="$(python3 "$cost_guard" check "$profile" "$task" --state-dir "$STATE_DIR" --now "$(date +%s)" \
    COST_RUN_MAX_USD="${COST_RUN_MAX_USD:-}" COST_DAY_MAX_USD="${COST_DAY_MAX_USD:-}" \
    COST_MONTH_MAX_USD="${COST_MONTH_MAX_USD:-}" COST_RUN_FLOOR_USD="${COST_RUN_FLOOR_USD:-}" \
    COST_RUN_MIN_RUNS="${COST_RUN_MIN_RUNS:-}" COST_RUN_P95_FACTOR="${COST_RUN_P95_FACTOR:-}" \
    COST_HISTORY_DAYS="${COST_HISTORY_DAYS:-}" COST_SUGGEST_FACTOR="${COST_SUGGEST_FACTOR:-}" \
    COST_ALERT_PERCENT="${COST_ALERT_PERCENT:-}" COST_SETTLE_HOURS="${COST_SETTLE_HOURS:-}" 2>&1)" || cost_rc=$?
if [ "$cost_rc" != 0 ] && [ "$cost_rc" != 3 ]; then
    cost_why="$(head -1 <<<"$cost_out")"; cost_why="${cost_why#cost-guard: }"
    cost_refuse "${cost_why:-it gave no reason} (exit $cost_rc)"
fi
case "$cost_rc:$(cost_field verdict)" in
    0:ok|3:stop) ;;
    *) cost_refuse "its answer holds no verdict" ;;
esac
if [ "$cost_rc" = 3 ]; then
    cost_msg="$(cost_field message)"
    [ -n "$cost_msg" ] || cost_refuse "its answer stops the run and gives no reason"
    record_budget_stop "$cost_msg"
    cost_raise "$cost_msg"
    exit 75
fi
cost_cap="$(cost_field cap_usd)"
[[ "$cost_cap" =~ ^[0-9]+(\.[0-9]+)?$ ]] || cost_refuse "its answer holds no cap"
printf 'cost guard: ok, this run may spend %s USD (basis %s), the last 24 hours cost %s of %s USD, the month %s of %s USD\n' \
    "$cost_cap" "$(cost_field cap_basis)" "$(cost_field day_usd)" "$(cost_field day_max_usd)" \
    "$(cost_field month_usd)" "$(cost_field month_max_usd)" >>"$log"
cost_raise ""
export MAINTAINER_RUN_BUDGET_USD="$cost_cap"

# Say which run holds the lock. A file beside the lock names the task and pid, so
# an interactive session can ask `maintainer status` instead of running `ps`.
# It only labels: whether the run is live is decided by asking run.lock, and a
# file left by a killed run beside a free lock is ignored. Failing to write it
# is logged and never stops the run.
clear_run_lease() {
    "$HELPER" run-lease --clear >>"$log" 2>&1 || true
}
"$HELPER" run-lease "$task" "$$" >>"$log" 2>&1 \
    || echo "run-lease: could not write leases/run.json; the run goes on without it" >>"$log"
trap clear_run_lease EXIT

# The host slot, after the profile lock and the lease, so `maintainer status` already names the run
# that waits for one. Then the disk floor, read now and not before the wait: a run that queued for
# an hour decides on the disk of the moment it would start spending.
take_host_slot
disk_floor

# 0. Pin the GitHub identity and refuse to run without it.
#
# `gh`'s active account has been observed flipping back to a different account
# on its own, rewriting the `user:` key in ~/.config/gh/hosts.yml. Unattended
# that is worse than a 403: a merge would fail loudly, but reviews and issue
# comments would post successfully under the wrong identity.
gh auth switch --hostname github.com --user "$GH_ACCOUNT" >>"$log" 2>&1 || true
# Two different emergencies, and this used to report both as the second one.
# On 2026-09-05 the 09:15 sysknife review and the 09:20 magent review both died
# on `error connecting to api.github.com`, and the alert that woke the human
# read "gh is authenticated as 'unknown', not vladimirrott", which sends you
# hunting for a revoked token in the middle of a network outage.
#
# An outage is transient, so it is retried. A wrong account is not, so it is
# refused on the first answer and never retried into: retrying that would be
# waiting for a different identity to show up, which is the one thing this gate
# exists to prevent.
gh_tries="$GH_TRIES"
gh_backoff="$GH_BACKOFF"
#
# A rejected token is a third case. `gh api user` then prints GitHub's JSON
# error body on stdout and exits 1, so stdout alone read as a login and the
# alert named '{ "message": "Bad credentials", ... }' as the account. Only a
# zero exit makes stdout a login. A 401 needs a re-login, so it is refused on
# the first answer like a wrong account.
gh_login=""
attempt=1
while :; do
    gh_err="$(mktemp)"
    gh_rc=0
    gh_login="$(gh api user --jq .login 2>"$gh_err")" || gh_rc=$?
    cat "$gh_err" >>"$log"
    if [ "$gh_rc" -ne 0 ]; then
        if grep -q 'HTTP 401' "$gh_err"; then
            rm -f "$gh_err"
            printf '%s\n' "$gh_login" >>"$log"
            alert "GitHub rejected the stored token for $GH_ACCOUNT (HTTP 401), so nothing ran. Log in again with: gh auth login -h github.com (as $GH_ACCOUNT). See $log"
            exit 1
        fi
        gh_login=""
    fi
    rm -f "$gh_err"
    [ -n "$gh_login" ] && break
    [ "$attempt" -ge "$gh_tries" ] && break
    printf 'gh api user gave no answer (try %s of %s); retrying\n' "$attempt" "$gh_tries" >>"$log"
    [ "$gh_backoff" -gt 0 ] && sleep "$((attempt * gh_backoff))"
    attempt=$((attempt + 1))
done
if [ -z "$gh_login" ]; then
    # 75 is EX_TEMPFAIL: nothing is wrong with the credentials, the run could
    # not ask. The next timer tick is the fix, so this must not read as a
    # refusal in the journal.
    alert_transient "gh could not reach GitHub in $gh_tries tries, so the identity was never verified and nothing ran. Check the network, not the token. See $log"
    exit 75
fi
# Case-insensitive, as GitHub logins are. See maintainer-merge.
if [ "${gh_login,,}" != "${GH_ACCOUNT,,}" ]; then
    alert "gh is authenticated as '$gh_login', not $GH_ACCOUNT; refusing to run. See $log"
    exit 1
fi
printf 'gh identity: %s\n' "$gh_login" >>"$log"

# Pin the run to THIS account's token, not just to the active-account switch
# above. The keyring on this machine holds more than one account, and the active
# one has flipped on its own mid-run and posted to a personal repository under
# the wrong identity. The switch and the check above run once, at the start; a
# flip after them still posts as somebody else.
#
# With GH_TOKEN exported for the whole run, every gh call, the agent's included,
# authenticates with this token and no `gh auth switch` can select another
# account (measured: a switch to a different user is ignored while GH_TOKEN is
# set). The token stays in this process's environment, and an EXIT trap below
# removes it from anything this run left behind, because "never written to disk"
# is a claim about the agent's behaviour rather than a property of the design:
# on 2026-09-09 a run printed it with `${GH_TOKEN:-no}` and the value landed in
# a session transcript. A run that cannot pin its identity refuses rather than
# risk the flip.
pinned_token="$(gh auth token --user "$GH_ACCOUNT" 2>>"$log" || true)"
if [ -z "$pinned_token" ]; then
    alert "could not pin a token for $GH_ACCOUNT, so this run's identity is not guaranteed for the whole pass; refusing rather than risk posting as another account. See $log"
    exit 1
fi
export GH_TOKEN="$pinned_token"
unset GITHUB_TOKEN

# Every exit path from here on, including the transient exit 75 and the refusals
# below, passes through this. No deny rule can enumerate the commands that print
# an environment variable, so the token is cleaned up on the way out instead.
#
# The Claude CLI files a session under a directory named after the working
# directory with every `/` and `.` turned into `-`, so that is where a printed
# token lands. Anything binary is reported and left alone: rotating beats
# corrupting a disk image.
scrub_pinned_token() {
    local rc=$?
    local sess where
    sess="$HOME/.claude/projects/$(printf '%s' "$REPO_PATH" | tr '/.' '--')"
    where="$STATE_DIR"
    [ -d "$sess" ] && where="$where $sess"
    # shellcheck disable=SC2086
    maintainer_scrub_secret "$GH_TOKEN" $where >>"$log" 2>&1 || true
    clear_run_lease
    remove_prompt_file
    return "$rc"
}
trap scrub_pinned_token EXIT
# `|| true` here turned "the token could not be resolved" into "the token
# resolved to nothing", and the empty string then passed the `-n` test below and
# fell through to a log line announcing the identity as pinned. The log recorded
# a verification that had not happened, which is worse than not checking: it
# reads as evidence afterwards.
pinned_rc=0
pinned_login="$(gh api user --jq .login 2>>"$log")" || pinned_rc=$?
if [ "$pinned_rc" -ne 0 ] || [ -z "$pinned_login" ]; then
    # 75, not 1: nothing is wrong with the credentials, the run could not ask.
    alert_transient "the pinned token could not be resolved to an account (gh exited $pinned_rc), so this run's identity was never confirmed and nothing ran. See $log"
    exit 75
fi
if [ "${pinned_login,,}" != "${GH_ACCOUNT,,}" ]; then
    alert "the pinned token resolves to '$pinned_login', not $GH_ACCOUNT; refusing to run. See $log"
    exit 1
fi
printf 'gh identity pinned by token for the whole run: %s\n' "$GH_ACCOUNT" >>"$log"

# 0b. Provision a dedicated review checkout, isolated from any dev tree.
#
# A review bot must own the tree it reviews. When REPO_PATH was a working copy a
# human also edits, two things broke: a run fired while the tree was dirty and
# `refresh` aborted, leaving a silent gap; and a run reviewed whatever branch the
# tree happened to be on rather than main. With POST=on and issue-filing, a run
# against a half-edited tree could file issues about uncommitted experiments.
#
# So REPO_PATH points at a checkout this profile owns, and if it is missing this
# clones it from REPO_ORIGIN. The clone tracks origin/main and nothing else
# touches it, so `refresh` always finds a clean tree on main.
if [ ! -d "$REPO_PATH/.git" ]; then
    if [ -n "${REPO_ORIGIN:-}" ]; then
        printf 'provisioning review checkout: %s -> %s\n' "$REPO_ORIGIN" "$REPO_PATH" >>"$log"
        if ! git clone --quiet "$REPO_ORIGIN" "$REPO_PATH" >>"$log" 2>&1; then
            alert "could not clone $REPO_ORIGIN into $REPO_PATH; no review checkout, nothing ran. See $log"
            exit 1
        fi
    else
        alert "$REPO_PATH is not a git checkout and the profile sets no REPO_ORIGIN to clone from; refusing to run. See $log"
        exit 1
    fi
fi

# 1. Refresh the checkout and compute what moved since the last run of this task.
if ! context="$("$HELPER" start "$task" 2>&1)"; then
    printf '%s\n' "$context" >>"$log"
    alert "refresh failed, no agent run started. See $log"
    exit 1
fi
printf '%s\n' "$context" >>"$log"

run_id="$(printf '%s\n' "$context" | sed -n 's/^=== [a-z-]* \(.*\) ===$/\1/p' | head -1)"
if [ -z "$run_id" ]; then
    alert "could not parse a run id from '$HELPER start'. See $log"
    exit 1
fi

# The log was named from this script's start time, minutes before the lock was
# taken; the run id is minted by `maintainer start`, after it. With no
# contention both land in the same minute and the difference is invisible. On
# 2026-09-05 a review waited nine minutes behind an issues sweep and wrote
# logs/...10-47-review.log beside runs/...10-56-review.md, which `maintainer
# audit` read as two broken runs: one that started and never reported, and one
# whose report quotes no executed command, because its transcript was filed
# under the other name. Reconciled here, keeping everything the pre-lock log
# already recorded (the wait itself is in there).
log_by_id="$logs/$run_id.log"
if [ "$log" != "$log_by_id" ]; then
    if [ -e "$log_by_id" ]; then
        # Never clobber an existing run's transcript; fold into it instead.
        cat "$log" >>"$log_by_id" && rm -f "$log"
    else
        mv "$log" "$log_by_id"
    fi
    log="$log_by_id"
    printf 'log renamed to match run id %s\n' "$run_id" >>"$log"
fi
# The run id exists now; add it to the lease.
"$HELPER" run-lease "$task" "$$" "$run_id" >>"$log" 2>&1 \
    || echo "run-lease: could not add the run id to leases/run.json" >>"$log"

else
    context="(preview only: no refresh ran, so nothing here reflects the tracker)"
    run_id="preview"
fi

# 2. preamble + task prompt + freshly computed context, in that order. Written
#    to a file rather than piped from a variable so the backend can choose
#    stdin or an argument without the caller caring.
prompt_file="$(mktemp)"
# A run already has scrub_pinned_token on EXIT and must keep it, so only a
# preview, which never installs that trap, gets its own.
[ "$show" = 1 ] && trap remove_prompt_file EXIT

# lib/ files sit under lib/ in the repository and beside run.sh once installed.
libfile() {
    if   [ -f "$local_root/lib/$1" ]; then printf '%s' "$local_root/lib/$1"
    elif [ -f "$local_root/$1" ];     then printf '%s' "$local_root/$1"
    else return 1; fi
}
# The core preamble carries the injection rule, the screen rule and the evidence
# rule. A run without it is an unattended agent with no doctrine, so this fails
# closed rather than continuing with a shorter prompt.
core="$(libfile preamble-core.md)" || {
    alert "preamble-core.md is missing; refusing to run without the doctrine"
    exit 1
}
prose="$(libfile prose-style.md || true)"

# Fail before constructing even a partial prompt. In particular, the doctrine
# and task are required inputs: a write-capable backend must never see a prompt
# that silently lost either one after `cat` failed.
common_preamble="$PROFILE_DIR/prompts/common-preamble.md"
task_prompt="$PROFILE_DIR/prompts/$task.md"
for required_prompt in "$common_preamble" "$core" "$task_prompt"; do
    if [ ! -r "$required_prompt" ]; then
        alert "required prompt input is missing or unreadable: $required_prompt; refusing to run"
        exit 1
    fi
done

# `&` expands to the matched text in a sed replacement, and the delimiter and
# backslash also have meaning there. Escape the maintainer's literal name so
# punctuation in a configured name cannot corrupt the shared doctrine.
maintainer_name="${MAINTAINER_NAME:-the maintainer}"
maintainer_name="${maintainer_name//\\/\\\\}"
maintainer_name="${maintainer_name//&/\\&}"
maintainer_name="${maintainer_name//|/\\|}"

(
    # 0. Provenance, first, because the doctrine tells the agent to open its
    #    report with the build that wrote it and this is the only place that
    #    build appears. Without these lines the instruction pointed at nothing,
    #    and 2026-09-04T21-17-review stamped itself v0.3.0/10a7e79 while running
    #    v0.4.0/111592c: the only version anywhere in reach was the one in the
    #    previous report, so it copied that. A wrong stamp sends an audit to
    #    code that never ran, which is worse than no stamp at all.
    printf 'Provenance for this run: maintainer %s (commit %s), profile %s, task %s, backend %s, started %s.\n' \
        "$MAINTAINER_VERSION" "$MAINTAINER_COMMIT" "$profile" "$task" "$(backend_name)" "$(date -Is)"
    printf 'Open your run report with that version and that commit, copied from this line. Do not copy them from an earlier report; an earlier report was written by an earlier build.\n\n'
    # 1. Who this profile is, and what it is authorised to do.
    cat "$common_preamble" || exit 1
    printf '\n\n'
    # 2. The doctrine, shared by every profile so it cannot drift between repos.
    sed -e "s|__MAINTAINER__|$maintainer_name|g" \
        -e "s|__SLUG__|$REPO_SLUG|g" "$core" || exit 1
    printf '\n\n'
    # 3. Prose discipline. Opt-OUT, not opt-in: anything other than an explicit
    #    "raw" gets it, so a missing or misspelled value still writes well.
    if [ "${PROSE_STYLE:-stop-slop}" != "raw" ] && [ -n "$prose" ]; then
        cat "$prose" || exit 1
        printf '\n\n'
    fi
    # 4. Rehearsal, last before the task so it overrides anything above it.
    if [ "$POST" = off ]; then
        cat <<'REHEARSAL'
## This run is a REHEARSAL. Post nothing.

Do the whole pass: read, verify, recount, form the conclusions you would
publish. Then write them into the run report and the drafts directory instead
of into GitHub. Every posting command is blocked by the settings file, so a
refusal here is the rehearsal working. Do not look for another way to send it.

In the report, list what you WOULD have posted and where, so the maintainer can
read it and decide whether to turn posting on.
REHEARSAL
        printf '\n\n'
    else
        # The other direction, which used to be silent. A prompt that says
        # nothing about posting leaves whatever a profile's own preamble happens
        # to claim as the only statement on it, and on 2026-09-07 that claim was
        # a stale POST=off in front of a run that posted five issues. The state
        # is the environment's to declare, so it is declared here, from the
        # value actually in force.
        cat <<POSTING
## This run POSTS. Say it once, in public, under a real name.

Writes go to $REPO_SLUG as $GH_ACCOUNT, immediately and for real. There is no
rehearsal in front of you: a comment is delivered as you send it, an edit keeps
its history, and a notification cannot be recalled. \`MAINTAINER_POST\` is
\`$POST\` in your environment, and that variable is the answer, not any
sentence you read in a prompt.

Verify before you write, and read back what you wrote.
POSTING
        printf '\n\n'
    fi
    # 5. The task, then what changed since this task last ran.
    cat "$task_prompt" || exit 1
    printf '\n\n## Context for this run, computed just now\n\n```\n%s\n```\n' "$context"
) > "$prompt_file" || {
    alert "prompt assembly failed; refusing to start the backend"
    exit 1
}

if [ "$show" = 1 ]; then
    cat "$prompt_file"
    remove_prompt_file
    exit 0
fi

# 3. Hand it to the backend. Wall-clock is bounded by systemd, not here.
cd "$REPO_PATH" || { alert "cannot cd to $REPO_PATH"; exit 1; }
backend_why=""
backend_human=""
backend_alerted=0
if ! backend_run "$prompt_file" "$model" "$log" "$STATE_DIR"; then
    # A model usage window that resets on a clock, or an overloaded upstream, is
    # the same class as an unreachable GitHub: recorded, reported by doctor,
    # retried by the next slot, and worth nobody's attention at `critical`.
    backend_why="$(backend_transient_reason "$log")" || backend_why=""
    backend_human="$(backend_needs_human_reason "$log")" || backend_human=""
    if [ -n "$backend_why" ]; then
        alert_transient "the $BACKEND backend stopped on something that clears itself ($backend_why); the next slot retries this task"
    elif [ -n "$backend_human" ]; then
        # Between the two: no retry clears it, and one command does. Saying
        # which one is the difference between a toast worth reading and the
        # client's own error string on the desktop.
        alert "the $BACKEND backend stopped on something only you can clear ($backend_human), and every slot after this one fails the same way until it is. See $log"
    else
        alert "$BACKEND exited non-zero for $run_id. See $log"
    fi
    backend_alerted=1
    # Fall through either way: a partial report is better than none, and a run
    # that still wrote one finishes normally.
fi

# 3b. Judge what the run spent. A run that made no model call, cost nothing, or left no usage
#     record is recorded as suspect (state/suspect-<task>.json, which maintainer-doctor reads),
#     because a run that measured nothing measured nothing about its own spend. A check that
#     cannot run is noted and never stops the close.
if suspect_out="$(python3 "$cost_guard" suspect "$profile" "$task" "$run_id" --state-dir "$STATE_DIR" --now "$(date +%s)" 2>&1)"; then
    [ -z "$suspect_out" ] || printf '%s\n' "$suspect_out" >>"$log"
else
    printf 'run.sh: the suspect check failed: %s\n' "$suspect_out" >>"$log"
fi

# 4. Close the run. `finish` refuses an empty report, which is the point.
finish_out="$("$HELPER" finish "$run_id" 2>&1)"; finish_rc=$?
printf '%s\n' "$finish_out" >>"$log"
if [ "$finish_rc" -ne 0 ]; then
    # Write the absence into the index BEFORE alerting, so the record exists
    # whatever happens to the alert. A gap in the index is indistinguishable
    # from a run that never started, and this run demonstrably started: it has
    # a log, and it may already have posted.
    # Say WHY in the index, not only that it happened. "the run wrote no usable
    # report" is the symptom, and the index is the document a reader trusts: a
    # line recording an abort without its cause is the same gap one level in.
    # Thirty-one aborted runs carried that sentence and nothing else.
    abort_why="$(maintainer_classify_failure "$log" 2>/dev/null \
        | awk -F'\t' '{printf "%s%s: %s", $1, ($2==""?"":"/"$2), $3}')"
    # A report that exists but that finish turned down is a different event
    # from no report at all: the reader should open runs/, not the log. Three
    # runs on 2026-10-25 were indexed "no report" with the report in place (#133).
    refused="$(grep -m1 -o 'fixture rather than a report' <<<"$finish_out")"
    if [ -n "$refused" ]; then
        "$HELPER" abort "$run_id" "report refused by finish: $refused (see runs/$run_id.md)" >>"$log" 2>&1 || true
    else
        "$HELPER" abort "$run_id" "no report; ${abort_why:-cause not determined}" >>"$log" 2>&1 || true
    fi
    if [ -n "$backend_why" ]; then
        # The backend never got far enough to write anything, and the reason
        # heals on its own. Exit 75 so SuccessExitStatus absorbs it and
        # OnFailure does not raise the third popup for one condition.
        alert_transient "$run_id wrote no report: the $BACKEND backend stopped on $backend_why"
        exit 75
    fi
    if [ "$backend_alerted" = 1 ]; then
        # The backend already said why, at critical, naming the cause. "Produced
        # no report" is that same event described a second time: the backend
        # died, so of course it wrote nothing. Two criticals for one cause is
        # how the one that matters gets dismissed; three aborted runs between 17
        # and 21 September fired three each.
        #
        # The marker is deliberately NOT rewritten here. `alert` already stored
        # the cause, and overwriting it with "produced no report" is what left
        # failed-review.json saying a run was not auditable without saying why.
        printf '%s\n' "$run_id produced no report, and the $BACKEND failure above is why. See $log" \
            | tee -a "$log" >&2
        exit 1
    fi
    if [ -n "$refused" ]; then
        alert "$run_id wrote a report that finish refused ($refused). Read runs/$run_id.md and $log"
    else
        alert "$run_id produced no report; the run is not auditable. See $log"
    fi
    exit 1
fi

overdue_stamp_report "$STATE_DIR/runs/$run_id.md"

# 5. Say what happened, to a person. An unattended agent that only ever speaks
#    when it fails trains its owner to read every notification as bad news, and
#    leaves the ordinary question -- did it run, what did it cost -- answerable
#    only by opening a log. The digest is built from what the run MEASURED: its
#    own line count, its own command record, and the usage the model reported.
digest="$("$HELPER" digest "$run_id" --compact 2>/dev/null)" || digest=""
if [ -n "$digest" ]; then
    printf '\n=== digest ===\n%s\n' "$digest" >>"$log"
    notify normal "maintainer · $profile $task" "$digest"
fi

echo "=== done $(date -Is) ===" >>"$log"

}

main "$@"
