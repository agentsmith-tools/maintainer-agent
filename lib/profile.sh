#!/usr/bin/env bash
# Resolve which repository and account a tool is acting on. Sourced, never run.
#
# Every tool here used to carry personal defaults: REPO_SLUG fell back to one
# person's repository, ACCOUNT to their GitHub login, REPO_PATH to a directory
# on their laptop. Harmless while this had one user, wrong the moment it has
# two: a stranger running `maintainer-repo prune` with no profile in the
# environment would have queried somebody else's repository.
#
# Order: what run.sh exported, then the deployed profile, then refuse. There is
# no fallback that names a person.
# Where lib/defaults.env lives: beside this file in a checkout, in the share
# directory once installed. There is no built-in fallback, so a tool that cannot
# find it stops instead of running on numbers nobody chose.
maintainer_defaults_path() {
    local here; here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    local c
    for c in "$here/defaults.env" "$HOME/.local/share/maintainer/defaults.env"; do
        [ -f "$c" ] && { printf '%s' "$c"; return 0; }
    done
    return 1
}

# Source the defaults, then let a profile.env override them (the caller sources
# that), then apply MAINTAINER_<KEY> from the environment. Call this twice, with
# the profile in between: maintainer_load_defaults, . profile.env,
# maintainer_apply_overrides.
maintainer_load_defaults() {
    local f; f="$(maintainer_defaults_path)" || {
        printf 'maintainer: lib/defaults.env not found, so no tunable has a value. Run ./install.sh.\n' >&2
        return 1; }
    # shellcheck disable=SC1090
    . "$f"
}

maintainer_apply_overrides() {
    local f k ev; f="$(maintainer_defaults_path)" || return 1
    while IFS= read -r k; do
        ev="MAINTAINER_$k"
        [ -n "${!ev:-}" ] && printf -v "$k" '%s' "${!ev}"
    done < <(sed -n 's/^\([A-Z][A-Z0-9_]*\)=.*/\1/p' "$f")
    return 0
}

maintainer_load_profile() {
    maintainer_load_defaults || return 1
    # run.sh exports these, and they win: a tool called from inside a run acts
    # on that run's repository and nothing else.
    #
    # Every variable a tool reads has to be here, not just the two that name the
    # repository. This returned early on SLUG and REPO alone while
    # maintainer-merge reads MAINTAINER_ACCOUNT under `set -u`, so the merge
    # gate died with "MAINTAINER_ACCOUNT: unbound variable" on every call from
    # inside a run, which is the only way an agent ever calls it. The audited
    # merge path did not work when exercised. The tests missed it because they
    # set up a MORE complete environment than production provides.
    if [ -n "${MAINTAINER_SLUG:-}" ] && [ -n "${MAINTAINER_REPO:-}" ] \
       && [ -n "${MAINTAINER_ACCOUNT:-}" ] && [ -n "${MAINTAINER_STATE:-}" ]; then
        # The tunables are not exported by run.sh, only the five names above, so
        # read the profile the run came from. It is the file run.sh sourced.
        # shellcheck disable=SC1091
        [ -f "${PROFILE_DIR:-/nonexistent}/profile.env" ] && . "$PROFILE_DIR/profile.env"
        maintainer_apply_overrides
        return 0
    fi

    local share="$HOME/.local/share/maintainer/profiles"
    local name="${MAINTAINER_PROFILE:-}"
    if [ -z "$name" ]; then
        # One deployed profile needs no naming. Several do, because guessing
        # which repository to act on is exactly the mistake this replaces.
        local found=() d
        for d in "$share"/*/profile.env; do
            [ -e "$d" ] || continue
            found+=("$(basename "$(dirname "$d")")")
        done
        case "${#found[@]}" in
            0) printf 'maintainer: no profile is deployed. Run ./install.sh, or set\n' >&2
               printf '            MAINTAINER_PROFILE, MAINTAINER_SLUG and MAINTAINER_REPO.\n' >&2
               return 1 ;;
            1) name="${found[0]}" ;;
            *) printf 'maintainer: %d profiles are deployed (%s).\n' "${#found[@]}" "${found[*]}" >&2
               printf '            Set MAINTAINER_PROFILE to say which one you mean.\n' >&2
               return 1 ;;
        esac
    fi

    local env_file="$share/$name/profile.env"
    if [ ! -f "$env_file" ]; then
        printf 'maintainer: no deployed profile named %s (looked in %s)\n' "$name" "$share" >&2
        return 1
    fi
    # shellcheck disable=SC1090
    . "$env_file"
    maintainer_apply_overrides
    MAINTAINER_SLUG="${MAINTAINER_SLUG:-$REPO_SLUG}"
    MAINTAINER_REPO="${MAINTAINER_REPO:-$REPO_PATH}"
    MAINTAINER_STATE="${MAINTAINER_STATE:-$STATE_DIR}"
    MAINTAINER_ACCOUNT="${MAINTAINER_ACCOUNT:-$GH_ACCOUNT}"
    MAINTAINER_POST="${MAINTAINER_POST:-$POST}"
    export MAINTAINER_SLUG MAINTAINER_REPO MAINTAINER_STATE MAINTAINER_ACCOUNT MAINTAINER_POST
}

# Find lib/profile.sh from a tool in bin/, whether running from a checkout or
# from the deployed tree.
# Remove a literal secret from every text file under the given paths.
#
# run.sh exports the pinned token for the whole run on purpose: it is what makes
# every gh call in the run, the agent's included, act as one account. The token
# being REACHABLE is the design. The token OUTLIVING the run is the defect, and
# on 2026-09-09 it did, twice. The magent issues run wrote
#
#     echo "GH_TOKEN set? ${GH_TOKEN:+yes}${GH_TOKEN:-no}"
#
# and the `:-` arm expands to the value when the variable is set, so the live
# PAT printed into the session transcript and stayed on disk. Its own report
# caught it. No deny rule can enumerate the commands that print an environment
# variable, so the guard is on the way out rather than on the way in.
#
# The secret travels in the environment, never in argv, because argv is readable
# from /proc by anything running as this user.
maintainer_scrub_secret() {
    local secret="${1:-}"
    shift 2>/dev/null || true
    # A short or empty needle matches nearly everywhere, and a scrubber that
    # accepts one rewrites every file it walks. That is a worse day than the
    # leak it was meant to clean up, so refuse rather than guess.
    [ "${#secret}" -ge 16 ] || return 1
    [ "$#" -gt 0 ] || return 1
    MAINTAINER_SCRUB_NEEDLE="$secret" python3 - "$@" <<'SCRUBPY'
import os, sys
needle = os.environ.get("MAINTAINER_SCRUB_NEEDLE", "")
if len(needle) < 16:
    sys.exit(1)
raw = needle.encode()
mask = b"REDACTED_BY_MAINTAINER_ROTATE_THIS_SECRET"
changed = []
def scrub(path):
    try:
        data = open(path, "rb").read()
    except OSError:
        return
    if raw not in data:
        return
    # A NUL byte means a disk image or an object file, and a byte-length change
    # there corrupts the container. Report it and leave it alone: the fix for
    # those is rotating the secret, not editing the file.
    if b"\x00" in data:
        changed.append(f"{path}  BINARY, not modified: rotate the secret")
        return
    try:
        open(path, "wb").write(data.replace(raw, mask))
    except OSError:
        return
    changed.append(path)
for target in sys.argv[1:]:
    if os.path.isfile(target):
        scrub(target)
        continue
    for root, dirs, files in os.walk(target):
        dirs[:] = [d for d in dirs if d not in (".git", "node_modules", "target", "ctargets")]
        for name in files:
            scrub(os.path.join(root, name))
for c in changed:
    print(f"scrubbed the pinned token from {c}")
sys.exit(0 if changed else 0)
SCRUBPY
}

# Which backend failures fix themselves, which need a person, and which the
# agent has never seen before.
#
# 2026-09-07T20-34-issues stopped on "You've hit your session limit, resets
# 10:10pm". run.sh alerted at critical for the backend exit, alerted again
# because the run wrote no report, and exited 1 so systemd's OnFailure alerted
# a third time. Three popups and a red in maintainer-doctor for 39 hours, for a
# window that reopened by itself ninety minutes later.
#
# The shapes used to be an alternation written inside this function, which made
# adding a cause a code change and made it impossible for anything to enumerate
# what the agent can recognise. They live in lib/failure-shapes.json now, and
# MAINTAINER_FAILURE_SHAPES overrides the path.
#
# Three outcomes, and the third is the one worth having:
#
#   transient      the next slot fixes it; report at low urgency
#   needs_human    no retry clears it; report at critical, with the fix
#   unclassified   nothing matched; say so, and carry the evidence line
#
# An empty credit balance is deliberately NOT transient: no retry pays an
# invoice, and a classifier that calls everything transient silences the alerts
# it exists to raise. An unreadable log is not transient either, for the same
# reason a guard that cannot ask must not answer.
maintainer_failure_shapes_path() {
    if [ -n "${MAINTAINER_FAILURE_SHAPES:-}" ]; then
        printf '%s' "$MAINTAINER_FAILURE_SHAPES"; return 0
    fi
    local here; here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    local c
    for c in "$here/failure-shapes.json" "$HOME/.local/share/maintainer/failure-shapes.json"; do
        [ -f "$c" ] && { printf '%s' "$c"; return 0; }
    done
    return 1
}

# Prints "<class>\t<id>\t<matched text>" and returns 0 when a shape matched.
# Prints "unclassified\t\t<last error-ish line>" and returns 1 when none did,
# because a failure nobody can name still has to be reportable as that.
# Returns 2 without classifying anything when it could not read the table or
# the log, which is not the same answer as "nothing matched".
maintainer_classify_failure() {  # $1 = the run log
    local log="${1:-}" table shapes id cls pat hit
    [ -n "$log" ] && [ -r "$log" ] || { printf 'unreadable\t\t%s' "no readable log at '${log}'"; return 2; }
    table="$(maintainer_failure_shapes_path)" || {
        printf 'unreadable\t\tno failure-shapes table on this host'; return 2; }
    shapes="$(python3 - "$table" <<'PYEOF' 2>/dev/null
import json, sys
try:
    d = json.load(open(sys.argv[1]))
except Exception:
    sys.exit(3)
for sh in d.get("shapes", []):
    print("\t".join((sh["id"], sh["class"], sh["pattern"])))
PYEOF
    )" || { printf 'unreadable\t\tfailure-shapes table at %s could not be parsed' "$table"; return 2; }
    [ -n "$shapes" ] || { printf 'unreadable\t\tfailure-shapes table at %s lists no shapes' "$table"; return 2; }
    while IFS="$(printf '\t')" read -r id cls pat; do
        [ -n "$id" ] || continue
        hit="$(grep -aoiE -- "$pat" "$log" 2>/dev/null | tail -1)"
        [ -n "$hit" ] || continue
        printf '%s\t%s\t%s' "$cls" "$id" "$hit"
        return 0
    done <<< "$shapes"
    # Nothing matched. Hand back the most error-shaped line in the log so the
    # run is still explainable by reading one line rather than a transcript.
    hit="$(grep -aiE 'error|fail|panic|refus|denied|cannot|could not' "$log" 2>/dev/null | tail -1)"
    [ -n "$hit" ] || hit="$(tail -1 "$log" 2>/dev/null)"
    printf 'unclassified\t\t%s' "${hit:-the log says nothing}"
    return 1
}

# The two questions run.sh asks, both answered from the one table above.
# Kept as named predicates because a call site reading `backend_transient_reason`
# says what it wants; a call site parsing a tab-separated triple does not.
backend_transient_reason() {  # $1 = the run log
    local out; out="$(maintainer_classify_failure "${1:-}")" || return 1
    case "$out" in transient*) printf '%s' "$(printf '%s' "$out" | cut -f3)" ;; *) return 1 ;; esac
}

backend_needs_human_reason() {  # $1 = the run log
    local out; out="$(maintainer_classify_failure "${1:-}")" || return 1
    case "$out" in needs_human*) printf '%s' "$(printf '%s' "$out" | cut -f3)" ;; *) return 1 ;; esac
}

# --- tasks that have stopped (magent#335) ------------------------------------------
#
# The dead-task check of maintainer-doctor reads failed-<task>.json, so a task that
# never started leaves nothing to read. The timers run on one laptop whose network is down
# overnight: a week with the lid closed, or a timer somebody disabled, looked healthy.
#
# A task is overdue when its last success (last-<task>.json) is older than the longest
# the task's own timer can go between two successes, plus the time a run may take
# (TimeoutStartSec of the service) and the jitter of the timer (RandomizedDelaySec). The
# timer sets the interval, not MIN_HOURS_<task>: MIN_HOURS is a gate that stays below the
# nominal interval on purpose (a 12 hour review has MIN_HOURS 6) and the timers leave 14 to 19
# hour gaps overnight, so a multiple of MIN_HOURS alarmed on 23 of 25 real review gaps.
#
# The expected wait after a success is measured on the schedule. From each firing in the next
# 7 days, count the later firings the cadence gate would let through (min_gate skips a run
# younger than MIN_HOURS_<task> less RandomizedDelaySec); the K-th of them is the latest
# the next success is due, so K=2 tolerates one missed slot and alarms on two. The longest of
# those spans is the limit. A task with no MIN_HOURS has no gate, and the span is the longest
# sum of K consecutive gaps between firings.
#
# Every read that fails is a finding and never a pass: a timer that is not installed, not
# active, disabled, without a next elapse or without an OnCalendar line, and any property or
# duration that cannot be read, all make the task red with the reason.
#
# maintainer_overdue_* below are pure except _plan and _scan, and tests/fixtures/overdue.tsv is
# the table every implementation is held to (rust/crates/mx-profile/src/overdue.rs reads the
# same rows).

# Missed firings tolerated before the alarm, plus one.
maintainer_overdue_k=2

# maintainer_overdue_secs TEXT: a systemd timespan ("3h", "5min", "1d 2h 3min 4.5s") as whole
# seconds, rounded up. Fails (prints nothing) for infinity and for text it does not know.
maintainer_overdue_secs() {
    LC_ALL=C awk -v s="$1" 'BEGIN {
        n = split(s, tok, " ")
        if (n == 0) exit 1
        total = 0
        for (i = 1; i <= n; i++) {
            t = tok[i]
            if (t == "0" && n == 1) { print 0; exit 0 }
            if (!match(t, /^[0-9]+(\.[0-9]+)?/)) exit 1
            num = substr(t, 1, RLENGTH); unit = substr(t, RLENGTH + 1)
            if (unit == "us" || unit == "\302\265s") m = 1
            else if (unit == "ms") m = 1000
            else if (unit == "s") m = 1000000
            else if (unit == "min") m = 60000000
            else if (unit == "h") m = 3600000000
            else if (unit == "d") m = 86400000000
            else if (unit == "w") m = 604800000000
            else if (unit == "month") m = 2629800000000
            else if (unit == "y") m = 31557600000000
            else exit 1
            total += num * m
        }
        printf "%d\n", int((total + 999999) / 1000000)
    }'
}

# maintainer_overdue_min_secs TEXT: MIN_HOURS_<task> as seconds. Empty is 0 (no gate). Prints
# - when the text is not a whole number of hours of nine digits at most.
maintainer_overdue_min_secs() {
    case "$1" in
        '') printf '0\n' ;;
        *[!0-9]*) printf -- '-\n' ;;
        *) if [ "${#1}" -gt 9 ]; then printf -- '-\n'; else printf '%d\n' $((10#$1 * 3600)); fi ;;
    esac
}

# maintainer_overdue_prop TEXT KEY: the value of the first KEY=value line of `systemctl show`
# output. Fails when there is no such line; an empty value is an empty answer.
maintainer_overdue_prop() {
    local line
    while IFS= read -r line; do
        case "$line" in "$2="*) printf '%s\n' "${line#*=}"; return 0 ;; esac
    done <<<"$1"
    return 1
}

# maintainer_overdue_calendars TEXT: the OnCalendar specs of the TimersCalendar lines of
# `systemctl show`, one per line.
maintainer_overdue_calendars() {
    local line spec
    while IFS= read -r line; do
        case "$line" in
            'TimersCalendar={ OnCalendar='*' ; next_elapse='*' }')
                spec="${line#'TimersCalendar={ OnCalendar='}"
                printf '%s\n' "${spec%% ; next_elapse=*}" ;;
        esac
    done <<<"$1"
}

# maintainer_overdue_firings TEXT: epoch seconds, one per line, of the firings
# `systemd-analyze calendar` printed. Only the lines in UTC are read: the "(in UTC)" line of
# each firing, or the firing itself when the host runs in UTC. Prints nothing when there are none.
maintainer_overdue_firings() {
    printf '%s\n' "$1" | LC_ALL=C awk '
        /^ *(Next elapse|\(in UTC\)|Iter\. #[0-9]+|Iteration #[0-9]+): [A-Z][a-z][a-z] [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] [0-9][0-9]:[0-9][0-9]:[0-9][0-9] UTC$/ {
            n = split($0, p, " ")
            split(p[n - 2], d, "-"); split(p[n - 1], t, ":")
            y = d[1] + 0; m = d[2] + 0; dd = d[3] + 0
            if (m <= 2) y -= 1
            era = int(y / 400); yoe = y - era * 400
            doy = int((153 * (m + (m > 2 ? -3 : 9)) + 2) / 5) + dd - 1
            doe = yoe * 365 + int(yoe / 4) - int(yoe / 100) + doy
            days = era * 146097 + doe - 719468
            printf "%d\n", days * 86400 + t[1] * 3600 + t[2] * 60 + t[3]
        }'
}

# maintainer_overdue_span FIRINGS NOW MIN_S TOL K
#   FIRINGS  epoch seconds, one per line, ascending
# For each firing in the 7 days after NOW, the K-th later firing at least MIN_S - TOL seconds
# after it (the K-th the cadence gate lets through). Prints the longest such span in seconds,
# or - when no firing has K of them after it.
maintainer_overdue_span() {
    printf '%s\n' "$1" | LC_ALL=C awk -v now="$2" -v min="$3" -v tol="$4" -v k="$5" '
        /^[0-9]+$/ { f[++n] = $1 + 0 }
        END {
            best = -1
            for (i = 1; i <= n; i++) {
                if (f[i] > now + 604800) break
                c = 0
                for (j = i + 1; j <= n; j++) {
                    if (f[j] - f[i] >= min - tol) {
                        c++
                        if (c == k) { s = f[j] - f[i]; if (s > best) best = s; break }
                    }
                }
            }
            if (best < 0) print "-"; else print best
        }'
}

# maintainer_overdue_hm SECONDS: 97500 -> 27h05m (minutes truncated).
maintainer_overdue_hm() {
    printf '%dh%02dm' $(($1 / 3600)) $(($1 % 3600 / 60))
}

# maintainer_overdue_decide LAST BASIS_KIND BASIS TRIGGER SPAN RAWSPAN TIMEOUT DELAY
#   LAST        seconds since last-<task>.json was written, or the word missing
#   BASIS_KIND  stamp, state or none: what stands in for a missing file
#   BASIS       seconds since that file or directory was written, or -
#   TRIGGER     seconds since the timer last fired, or the word never
#   SPAN        the span the gate-aware schedule gives, RAWSPAN the one with no gate,
#   TIMEOUT     TimeoutStartSec, DELAY RandomizedDelaySec, all in seconds
# Prints VERDICT, AGE, LIMIT and VIA separated by tabs. VERDICT is overdue (AGE past
# LIMIT = SPAN + TIMEOUT + DELAY), stale (the timer itself last fired more than
# RAWSPAN + DELAY ago, with AGE and LIMIT for the trigger), nobasis (a missing file and
# nothing to judge it by) or ok. VIA is last, stamp, state or trigger. A limit that cannot
# be computed is the verdict timer, never ok.
maintainer_overdue_decide() {
    local last="${1:-missing}" kind="${2:-none}" basis="${3:--}" trig="${4:-never}"
    local span="${5:--}" raw="${6:--}" timeout="${7:--}" delay="${8:--}" age via limit
    case "$span$raw$timeout$delay" in
        ''|*[!0-9]*) printf 'timer\t-\t-\tthe limit could not be computed\n'; return 0 ;;
    esac
    limit=$((span + timeout + delay))
    age=; via=
    if [ "$last" != missing ]; then
        age="$last"; via=last
    elif [ "$kind" = stamp ] || [ "$kind" = state ]; then
        age="$basis"; via="$kind"
    fi
    case "$age" in
        '') ;;
        *[!0-9-]*|?*-*|-) age=; via= ;;
        *) [ "$age" -lt 0 ] && age=0   # a file written by a clock that ran ahead is not old
           if [ "$age" -gt "$limit" ]; then printf 'overdue\t%d\t%d\t%s\n' "$age" "$limit" "$via"; return 0; fi ;;
    esac
    case "$trig" in
        never|'') ;;
        *[!0-9-]*|?*-*|-) ;;
        *) if [ "$trig" -gt $((raw + delay)) ]; then
               printf 'stale\t%d\t%d\ttrigger\n' "$trig" $((raw + delay)); return 0
           fi ;;
    esac
    if [ -z "$age" ]; then printf 'nobasis\t-\t%d\t-\n' "$limit"; return 0; fi
    printf 'ok\t%d\t%d\t%s\n' "$age" "$limit" "$via"
}

# maintainer_overdue_notify_due LAST_NOTIFIED
#   LAST_NOTIFIED  seconds since the file that records the last popup for a task was
#                  written, or the word missing
# Prints send, or hold when a popup for the task went out less than a day ago. A value that
# is not a number, and so a mark from a clock that ran ahead, counts as never sent: a popup
# too many is better than one swallowed.
maintainer_overdue_notify_due() {
    case "${1:-missing}" in
        ''|*[!0-9]*) printf 'send\n' ;;
        *) if [ "$1" -ge 86400 ]; then printf 'send\n'; else printf 'hold\n'; fi ;;
    esac
}

# maintainer_overdue_mtime PATH: the mtime in epoch seconds, 0 when it cannot be read.
maintainer_overdue_mtime() {
    stat -c %Y "$1" 2>/dev/null || stat -f %m "$1" 2>/dev/null || echo 0
}

# maintainer_overdue_session: succeeds when `systemctl --user` can be asked. Without a user
# session there are no timers to read, and the Scheduler section of the doctor says so.
maintainer_overdue_session() {
    command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1
}

# maintainer_timer_jitter PROFILE TASK: "DELAY ACCURACY", whole seconds, read from the task's timer
# in one `systemctl show`. DELAY is RandomizedDelaySec, 0 when the timer or the property cannot be
# read. ACCURACY is AccuracySec, or - when it cannot be read, so a caller says what an unreadable
# accuracy means to it: the cadence gate counts it as 0 and the catch-up spread as systemd's own
# default of 60.
maintainer_timer_jitter() {
    local out d a
    command -v systemctl >/dev/null 2>&1 || { printf '0 -\n'; return 0; }
    out="$(systemctl --user show --timestamp=unix "maintainer@$1-$2.timer" -p RandomizedDelayUSec -p AccuracyUSec 2>/dev/null)" || { printf '0 -\n'; return 0; }
    d="$(maintainer_overdue_prop "$out" RandomizedDelayUSec)" && d="$(maintainer_overdue_secs "$d")" || d=0
    a="$(maintainer_overdue_prop "$out" AccuracyUSec)" && a="$(maintainer_overdue_secs "$a")" || a=-
    printf '%s %s\n' "${d:-0}" "${a:--}"
}

# maintainer_gate_tolerance PROFILE TASK: the seconds a timer may fire early or late of the time
# it was set for, RandomizedDelaySec plus AccuracySec, which lib/run.sh adds to the age of the last
# success before the cadence gate skips a run (magent#335, #361). 0 when the timer cannot be read:
# the gate then skips exactly as it always did.
maintainer_gate_tolerance() {
    local j d a
    j="$(maintainer_timer_jitter "$1" "$2")"
    d="${j%% *}"; a="${j##* }"
    [ "$a" = - ] && a=0
    printf '%s\n' "$((d + a))"
}

# maintainer_overdue_epoch TEXT: @1796145601 as 1796145601, from `systemctl show --timestamp=unix`.
# Fails for anything else.
maintainer_overdue_epoch() {
    case "$1" in
        ''|@|[!@]*|@*[!0-9]*) return 1 ;;
        *) printf '%s\n' "${1#@}" ;;
    esac
}

# maintainer_overdue_problem UNIT REASON: the line maintainer_overdue_plan prints when the
# timer cannot be judged.
maintainer_overdue_problem() { printf 'timer\t%s\t%s\n' "$1" "$2"; }

# maintainer_overdue_plan PROFILE TASK NOW MIN_S
# Reads the timer maintainer@PROFILE-TASK.timer and its service. One line, tab separated:
#   ok TIMER SPAN RAWSPAN TIMEOUT DELAY TRIGGER    the limits (seconds) and the age of the last firing
#   timer TIMER REASON                              the timer cannot judge anything: REASON says why
maintainer_overdue_plan() {
    local profile="$1" task="$2" now="$3" min_s="$4" unit show svc out v
    local load active file next delay service timeout last_trig fired specs spec firings all span raw tol props rc
    unit="maintainer@$profile-$task.timer"
    props="-p LoadState -p ActiveState -p UnitFileState -p LastTriggerUSec -p NextElapseUSecRealtime -p RandomizedDelayUSec -p Unit -p TimersCalendar"
    # shellcheck disable=SC2086  # the property list is words
    show="$(systemctl --user show --timestamp=unix "$unit" $props 2>&1)"; rc=$?
    if [ "$rc" != 0 ]; then
        maintainer_overdue_problem "$unit" "could not be read: systemctl exited $rc: ${show%%$'\n'*}"; return 0
    fi
    load="$(maintainer_overdue_prop "$show" LoadState)" || { maintainer_overdue_problem "$unit" "could not be read: no LoadState"; return 0; }
    if [ "$load" = not-found ]; then maintainer_overdue_problem "$unit" "is not installed (LoadState=not-found)"; return 0; fi
    if [ "$load" != loaded ]; then maintainer_overdue_problem "$unit" "is not loaded (LoadState=$load)"; return 0; fi
    active="$(maintainer_overdue_prop "$show" ActiveState)" || { maintainer_overdue_problem "$unit" "could not be read: no ActiveState"; return 0; }
    if [ "$active" != active ]; then maintainer_overdue_problem "$unit" "is not active (ActiveState=$active)"; return 0; fi
    file="$(maintainer_overdue_prop "$show" UnitFileState)" || { maintainer_overdue_problem "$unit" "could not be read: no UnitFileState"; return 0; }
    case "$file" in
        disabled|masked|masked-runtime|bad|invalid) maintainer_overdue_problem "$unit" "is disabled (UnitFileState=$file)"; return 0 ;;
        '') maintainer_overdue_problem "$unit" "could not be read: UnitFileState is empty"; return 0 ;;
    esac
    next="$(maintainer_overdue_prop "$show" NextElapseUSecRealtime)" || { maintainer_overdue_problem "$unit" "could not be read: no NextElapseUSecRealtime"; return 0; }
    if [ "$next" = @0 ] || [ -z "$next" ]; then
        maintainer_overdue_problem "$unit" "has no next elapse (NextElapseUSecRealtime=${next:-empty})"; return 0
    fi
    maintainer_overdue_epoch "$next" >/dev/null || { maintainer_overdue_problem "$unit" "could not be read: NextElapseUSecRealtime=$next"; return 0; }
    v="$(maintainer_overdue_prop "$show" RandomizedDelayUSec)" || { maintainer_overdue_problem "$unit" "could not be read: no RandomizedDelayUSec"; return 0; }
    delay="$(maintainer_overdue_secs "$v")" || { maintainer_overdue_problem "$unit" "could not be read: RandomizedDelayUSec=$v"; return 0; }
    last_trig="$(maintainer_overdue_prop "$show" LastTriggerUSec)" || { maintainer_overdue_problem "$unit" "could not be read: no LastTriggerUSec"; return 0; }
    if [ -z "$last_trig" ]; then
        last_trig=never
    else
        fired="$(maintainer_overdue_epoch "$last_trig")" || { maintainer_overdue_problem "$unit" "could not be read: LastTriggerUSec=$last_trig"; return 0; }
        last_trig=$((now - fired)); [ "$last_trig" -lt 0 ] && last_trig=0
    fi
    service="$(maintainer_overdue_prop "$show" Unit)"
    [ -n "$service" ] || { maintainer_overdue_problem "$unit" "could not be read: no Unit"; return 0; }
    svc="$(systemctl --user show --timestamp=unix "$service" -p TimeoutStartUSec 2>&1)"; rc=$?
    if [ "$rc" != 0 ]; then
        maintainer_overdue_problem "$unit" "could not be read: $service: systemctl exited $rc: ${svc%%$'\n'*}"; return 0
    fi
    v="$(maintainer_overdue_prop "$svc" TimeoutStartUSec)" || { maintainer_overdue_problem "$unit" "could not be read: $service: no TimeoutStartUSec"; return 0; }
    if [ "$v" = infinity ]; then maintainer_overdue_problem "$unit" "has a service with TimeoutStartSec=infinity, so a run has no time bound"; return 0; fi
    timeout="$(maintainer_overdue_secs "$v")" || { maintainer_overdue_problem "$unit" "could not be read: $service: TimeoutStartUSec=$v"; return 0; }
    specs="$(maintainer_overdue_calendars "$show")"
    if [ -z "$specs" ]; then maintainer_overdue_problem "$unit" "has no OnCalendar line, so it has no schedule to judge"; return 0; fi
    all=
    while IFS= read -r spec; do
        out="$(systemd-analyze calendar --iterations=400 --base-time="@$now" "$spec" 2>&1)"; rc=$?
        if [ "$rc" != 0 ]; then
            maintainer_overdue_problem "$unit" "could not be read: OnCalendar=$spec: systemd-analyze exited $rc: ${out%%$'\n'*}"; return 0
        fi
        firings="$(maintainer_overdue_firings "$out")"
        if [ -z "$firings" ]; then maintainer_overdue_problem "$unit" "could not be read: OnCalendar=$spec: no firing in the output of systemd-analyze"; return 0; fi
        all="$all$firings"$'\n'
    done <<<"$specs"
    all="$(printf '%s' "$all" | LC_ALL=C sort -n -u)"
    tol="$delay"
    span="$(maintainer_overdue_span "$all" "$now" "$min_s" "$tol" "$maintainer_overdue_k")"
    raw="$(maintainer_overdue_span "$all" "$now" 0 0 "$maintainer_overdue_k")"
    case "$span$raw" in
        *-*) maintainer_overdue_problem "$unit" "has fewer firings than the $maintainer_overdue_k the limit needs in the next 7 days, so it has no schedule to judge"; return 0 ;;
    esac
    printf 'ok\t%s\t%s\t%s\t%s\t%s\t%s\n' "$unit" "$span" "$raw" "$timeout" "$delay" "$last_trig"
}

# maintainer_overdue_scan STATE_DIR PROFILE NOW [SKIP_TASK]
# Judges every task in $TASKS except SKIP_TASK: $MIN_HOURS_<task>, the timer, the files under
# STATE_DIR/state and the timer stamp under $HOME. NOW is the epoch second. One line per task,
# eleven tab separated fields: task, verdict, age, limit, via, timer unit, span, timeout,
# delay, age of checked-<task>.json (or -), and a note. The verdicts are ok, overdue, stale,
# nobasis and timer (note: the reason); minbad (note: the MIN_HOURS text) means the gate cannot
# be modelled. All ages are seconds.
maintainer_overdue_scan() {
    local st="$1" profile="$2" now="$3" skip="${4:-}" t var min min_s lastf stampf checkf last kind basis check plan unit
    local dec verdict age limit via f1 f3 f4 f5 f6 f7
    for t in ${TASKS:-}; do
        [ "$t" = "$skip" ] && continue
        # `land` is a model-free pass every twenty minutes. Its limit would be the span of that gap
        # plus TimeoutStartSec, and a laptop that slept through three of them is not a task that
        # stopped. A pass that fails raises the OnFailure alert of its own unit instead.
        [ "$t" = land ] && continue
        # A task name is a shell identifier wherever MIN_HOURS_<task> is read; one that is not
        # cannot name a variable, so it has no timer of ours either.
        case "$t" in *[!A-Za-z0-9_]*) continue ;; esac
        # Two statements: `local a=X b=${!a}` expands before it assigns.
        var="MIN_HOURS_$t"
        min="${!var:-}"
        unit="maintainer@$profile-$t.timer"
        min_s="$(maintainer_overdue_min_secs "$min")"
        if [ "$min_s" = - ]; then
            printf '%s\tminbad\t-\t-\t-\t%s\t-\t-\t-\t-\t%s\n' "$t" "$unit" "$min"; continue
        fi
        lastf="$st/state/last-$t.json"
        checkf="$st/state/checked-$t.json"
        stampf="$HOME/.local/share/systemd/timers/stamp-maintainer@$profile-$t.timer"
        kind=none; basis=-; check=-
        if [ -f "$lastf" ]; then
            last=$((now - $(maintainer_overdue_mtime "$lastf")))
        else
            last=missing
            if [ -e "$stampf" ]; then
                kind=stamp; basis=$((now - $(maintainer_overdue_mtime "$stampf")))
            elif [ -d "$st" ]; then
                kind=state; basis=$((now - $(maintainer_overdue_mtime "$st")))
            fi
        fi
        [ -f "$checkf" ] && check=$((now - $(maintainer_overdue_mtime "$checkf")))
        plan="$(maintainer_overdue_plan "$profile" "$t" "$now" "$min_s")"
        IFS=$'\t' read -r f1 _ f3 f4 f5 f6 f7 <<<"$plan"
        if [ "$f1" != ok ]; then
            printf '%s\ttimer\t-\t-\t-\t%s\t-\t-\t-\t%s\t%s\n' "$t" "$unit" "$check" "$f3"; continue
        fi
        # f2 timer, f3 span, f4 raw span, f5 timeout, f6 delay, f7 age of the last firing
        dec="$(maintainer_overdue_decide "$last" "$kind" "$basis" "$f7" "$f3" "$f4" "$f5" "$f6")"
        IFS=$'\t' read -r verdict age limit via <<<"$dec"
        printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t-\n' "$t" "$verdict" "$age" "$limit" "$via" "$unit" "$f3" "$f5" "$f6" "$check"
    done
}

# maintainer_overdue_text ROW: one finding as one line. ROW is a line of maintainer_overdue_scan.
maintainer_overdue_text() {
    local t v age limit via unit span timeout delay check note what tail
    IFS=$'\t' read -r t v age limit via unit span timeout delay check note <<<"$1"
    tail=
    [ "$check" != - ] && tail="; last check $(maintainer_overdue_hm "$check") ago"
    case "$v" in
        overdue)
            if [ "$via" = last ]; then
                what="last success $(maintainer_overdue_hm "$age") ago"
            else
                what="the state directory"; [ "$via" = stamp ] && what="the timer stamp"
                what="no completion on record and $what is $(maintainer_overdue_hm "$age") old"
            fi
            printf '%s is overdue: %s, limit %s (%s for %d firings of %s, %s TimeoutStartSec, %s RandomizedDelaySec)%s' \
                "$t" "$what" "$(maintainer_overdue_hm "$limit")" "$(maintainer_overdue_hm "$span")" \
                "$maintainer_overdue_k" "$unit" "$(maintainer_overdue_hm "$timeout")" "$(maintainer_overdue_hm "$delay")" "$tail" ;;
        stale)
            printf '%s: timer %s last fired %s ago, limit %s (%d firings of the schedule plus %s RandomizedDelaySec)%s' \
                "$t" "$unit" "$(maintainer_overdue_hm "$age")" "$(maintainer_overdue_hm "$limit")" \
                "$maintainer_overdue_k" "$(maintainer_overdue_hm "$delay")" "$tail" ;;
        timer) printf '%s: timer %s %s%s' "$t" "$unit" "$note" "$tail" ;;
        minbad) printf "%s: MIN_HOURS_%s='%s' is not a whole number of hours, so its cadence gate cannot be modelled and the task was not judged" "$t" "$t" "$note" ;;
        nobasis) printf '%s has no completion on record and nothing to say how long it has waited' "$t" ;;
    esac
}

maintainer_lib() {
    local here; here="$(cd "$(dirname "${BASH_SOURCE[1]}")" && pwd)"
    for c in "$here/../lib/profile.sh" "$HOME/.local/share/maintainer/profile.sh"; do
        [ -f "$c" ] && { printf '%s' "$c"; return 0; }
    done
    return 1
}
