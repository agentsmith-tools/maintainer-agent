#!/usr/bin/env bash
# Characterization: what limits a run on its host (magent#361). A host slot taken after the
# profile lock, the cadence gate in seconds with the timer's own jitter, a floor on free disk,
# the failure that a full disk leaves, a second place for the failure record, and the spread
# that keeps a resume from starting every task in the same second.
#
# The program under test is bash today and the Rust `run` binary behind RZ_RUNNER later; both
# are held to these cases. Every guard that stands in front of the model session is tested with
# a backend that fails the case when it starts (rz_backend_trap), and each of those cases has a
# sibling that lets the run through, so a trap that never fires cannot read as a refusal.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
. "$(dirname "${BASH_SOURCE[0]}")/lib-run.sh"
cz_init
rz_init

# The backend stub fails the case when it runs: it leaves this file, which every refusal case
# asserts absent, and exits 99 so a run that goes on after it fails visibly as well.
rz_backend_trap() {
    rz_backend_behave <<'BEHAVE'
printf 'started\n' > "$CZ_CASE_DIR/backend-started"
exit 99
BEHAVE
}
rz_expect_backend_never_started() {
    [ ! -e "$CZ_CASE/backend-started" ] || cz_note_fail "the backend started and must not have"
    rz_expect_b_not_called claude
}
rz_expect_backend_started() {
    [ -e "$CZ_CASE/b/claude.argv" ] || cz_note_fail "the backend never started: the guard refuses even when it should not"
}

rz_flock_calls() { if [ -e "$CZ_CASE/flock.calls" ]; then cat "$CZ_CASE/flock.calls"; fi; }
rz_expect_flock_calls() {  # the exact flock argv log, one call per argument
    local want="$CZ_CASE/want.flock"
    if [ "$#" -eq 0 ]; then : > "$want"; else printf '%s\n' "$@" > "$want"; fi
    rz_flock_calls > "$CZ_CASE/got.flock"
    cmp -s "$want" "$CZ_CASE/got.flock" \
        || cz_note_fail "flock calls differ. expected: $(tr '\n' '|' < "$want" | cut -c1-300) got: $(tr '\n' '|' < "$CZ_CASE/got.flock" | cut -c1-300)"
}
HOSTDIR() { printf '%s/maintainer-host' "$RZ_RUNTIME"; }
# The helper's call log quotes every argument with %q, so a message with blanks is one word of it.
rz_expect_failed_recorded() {  # a fixed start of the message the run recorded
    local q; q="$(printf '%q' "$1")"
    [ "$(grep -cF -- "failed review $q" "$CZ_CASE/h/calls")" = 1 ] \
        || cz_note_fail "the helper was not asked to record '$1': $(tr '\n' '|' < "$CZ_CASE/h/calls" | cut -c1-300)"
}

# --- the host slot ---------------------------------------------------------------------------

case_slot_taken() {
    rz_setup
    rz_run fx review
    cz_expect_rc 0
    rz_expect_flock_calls "-w 3600 9" "-n 8"
    cz_check "slot file the stub saw" "$(cat "$CZ_CASE/flock.slots")" "$(HOSTDIR)/host-run.1.lock"
    rz_expect_b_env claude fd8 "$(HOSTDIR)/host-run.1.lock"
    rz_expect_b_env claude fd9 "$RZ_STATE/run.lock"
}
cz_case "host slot: a run takes slot 1 after the profile lock and the agent inherits descriptor 8" case_slot_taken

case_slot_wait_then_run() {
    rz_setup
    printf '1' > "$CZ_CASE/flock.rc.8.1"; printf '0' > "$CZ_CASE/flock.rc.8.2"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_flock_calls "-w 3600 9" "-n 8" "-w 3600 8"
    rz_log_has "waiting for a host slot"
    rz_expect_backend_started
}
cz_case "host slot: a busy slot makes the run wait for it and then run" case_slot_wait_then_run

case_slot_timeout() {
    rz_setup
    rz_backend_trap
    printf '1' > "$CZ_CASE/flock.rc.8"
    rz_run fx review
    cz_expect_rc 75
    rz_expect_flock_calls "-w 3600 9" "-n 8" "-w 3600 8"
    cz_expect_stderr_has "another run held the host slot for over 3600s (HOST_MAX_RUNS=1), so this one never started"
    rz_expect_backend_never_started
    rz_expect_failed_recorded "another run held the host slot for over 3600s"
    rz_expect_notify_count 1
}
cz_case "host slot: a slot busy for LOCK_WAIT ends in exit 75 with a transient record, and no backend" case_slot_timeout

# A number with a leading zero is a decimal one. Shell arithmetic reads it as octal, and 0900 is
# an error there, so the budget of the wait must be computed as base 10.
case_slot_leading_zero() {
    rz_setup
    rz_backend_trap
    rz_profile_add 'LOCK_WAIT=0900'
    printf '1' > "$CZ_CASE/flock.rc.8"
    rz_run fx review
    cz_expect_rc 75
    rz_expect_flock_calls "-w 0900 9" "-n 8" "-w 900 8"
    rz_expect_backend_never_started
}
cz_case "host slot: LOCK_WAIT=0900 is nine hundred seconds, not an octal error" case_slot_leading_zero

case_slot_second() {
    rz_setup
    rz_profile_add 'HOST_MAX_RUNS=2'
    printf '1' > "$CZ_CASE/flock.rc.8.1"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_flock_calls "-w 3600 9" "-n 8" "-n 8"
    cz_check "slot files tried" "$(tr '\n' ' ' < "$CZ_CASE/flock.slots")" "$(HOSTDIR)/host-run.1.lock $(HOSTDIR)/host-run.2.lock "
    rz_expect_b_env claude fd8 "$(HOSTDIR)/host-run.2.lock"
}
cz_case "host slot: with HOST_MAX_RUNS=2 a busy first slot sends the run to the second" case_slot_second

# FNV-1a over "profile/task", 32 bits, written out again here in Python so the case does not
# share code with the program. It picks the slot a run queues on and the catch-up offset.
fnv() { python3 -c 'import sys
h = 2166136261
for b in sys.argv[1].encode():
    h = ((h ^ b) * 16777619) & 0xFFFFFFFF
print(h)' "$1"; }

case_slot_all_busy() {
    rz_setup
    rz_profile_add 'HOST_MAX_RUNS=3'
    printf '1' > "$CZ_CASE/flock.rc.8.1"; printf '1' > "$CZ_CASE/flock.rc.8.2"; printf '1' > "$CZ_CASE/flock.rc.8.3"
    printf '0' > "$CZ_CASE/flock.rc.8.4"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_flock_calls "-w 3600 9" "-n 8" "-n 8" "-n 8" "-w 3600 8"
    local want=$(( $(fnv fx/review) % 3 + 1 ))
    cz_check "slot the run queued on" "$(tail -1 "$CZ_CASE/flock.slots")" "$(HOSTDIR)/host-run.$want.lock"
}
cz_case "host slot: when every slot is busy the run queues on the slot its name hashes to" case_slot_all_busy

case_slot_budget_shared() {
    rz_setup
    printf '1000' > "$CZ_CASE/flock.advance.9"
    printf '1' > "$CZ_CASE/flock.rc.8.1"; printf '0' > "$CZ_CASE/flock.rc.8.2"
    rz_run fx review
    cz_expect_rc 0
    rz_expect_flock_calls "-w 3600 9" "-n 8" "-w 2600 8"
}
cz_case "host slot: the wait for the slot spends what is left of LOCK_WAIT after the profile lock" case_slot_budget_shared

case_slot_budget_spent() {
    rz_setup
    rz_backend_trap
    printf '4000' > "$CZ_CASE/flock.advance.9"
    printf '1' > "$CZ_CASE/flock.rc.8"
    rz_run fx review
    cz_expect_rc 75
    rz_expect_flock_calls "-w 3600 9" "-n 8"
    cz_expect_stderr_has "another run held the host slot for over 3600s"
    rz_expect_backend_never_started
}
cz_case "host slot: a LOCK_WAIT already spent on the profile lock leaves no wait for the slot" case_slot_budget_spent

BAD=""
case_slot_bad_count() {
    rz_setup
    rz_backend_trap
    rz_profile_add "HOST_MAX_RUNS=$BAD"
    rz_run fx review
    cz_expect_rc 1
    cz_expect_stderr_has "HOST_MAX_RUNS='$BAD' is not a whole number of at least 1"
    rz_expect_backend_never_started
    rz_expect_flock_calls
}
for BAD in 0 x 1.5 -1 ''; do
    cz_case "host slot: HOST_MAX_RUNS='$BAD' refuses before anything locks" case_slot_bad_count
done

case_slot_preview() {
    rz_setup
    printf '1' > "$CZ_CASE/flock.rc.8"
    rz_run --show-prompt fx review
    cz_expect_rc 0
    cz_expect_no_file "$CZ_CASE/flock.calls"
    cz_expect_no_file "$(HOSTDIR)"
}
cz_case "host slot: --show-prompt takes no slot" case_slot_preview

# --- two runs at once, real flock --------------------------------------------------------------

# A second fixture profile that shares the tree, the home and the runtime directory with fx.
rz_second_profile() {
    local d="$RZ_TREE/profiles/fy"
    cp -a "$RZ_PROFILE_DIR" "$d"
    sed -i -e 's/fx-maint/fy-maint/g' -e 's/^PROFILE_NAME="fx"/PROFILE_NAME="fy"/' "$d/profile.env"
    mkdir -p "$RZ_HOME/.local/state/fy-maint/checkout/.git"
    # shellcheck disable=SC2034  # read by the condition a case hands to rz_poll
    RZ_STATE_FY="$RZ_HOME/.local/state/fy-maint"
}

# rz_spawn NAME ARGS...: rz_run in the background. Its exit code lands in $CZ_CASE/rc.NAME and
# its pid in RZ_PID_NAME, which the case waits on by pid.
rz_spawn() {
    local name="$1"; shift
    rz_pairs
    if [ -n "$RZ_RUNNER" ]; then
        # shellcheck disable=SC2086  # RZ_RUNNER is a command line of plain words
        { env -i "${RZ_PAIRS[@]}" "$RZ_TIMEOUT" 60 $RZ_RUNNER "$@" > "$CZ_CASE/stdout.$name" 2> "$CZ_CASE/stderr.$name" < /dev/null 9>&-; printf '%s' "$?" > "$CZ_CASE/rc.$name"; } 2>/dev/null &
    else
        { env -i "${RZ_PAIRS[@]}" "$RZ_TIMEOUT" 60 "$RZ_BASH" "$RZ_TREE/lib/run.sh" "$@" > "$CZ_CASE/stdout.$name" 2> "$CZ_CASE/stderr.$name" < /dev/null 9>&-; printf '%s' "$?" > "$CZ_CASE/rc.$name"; } 2>/dev/null &
    fi
    printf -v "RZ_PID_$name" '%s' "$!"
}
rz_spawn_wait() {  # NAME: waits for the process by pid and returns its exit code in CZ_RC
    local pidvar="RZ_PID_$1"
    wait "${!pidvar}" 2>/dev/null
    CZ_RC="$(cat "$CZ_CASE/rc.$1" 2>/dev/null || echo missing)"
}
# rz_wait_for FILE-PATTERN-COMMAND: polls a condition for at most 20 s. The fifth of a second is
# `read -t` on a pipe nothing writes to, since `sleep` is a stub in these cases.
rz_poll() {  # a bash condition as one string; returns 0 when it held within 20 s
    local n=0
    while [ "$n" -lt 200 ]; do
        if eval "$1"; then return 0; fi
        read -r -t 0.1 _ <> <(:) || true
        n=$((n + 1))
    done
    return 1
}

# fx holds its backend until the case creates `release`; fy finishes at once. Both log their
# start and end to `order`, one line each, so the case reads who ran when.
rz_backend_hold_fx() {
    rz_backend_behave <<'BEHAVE'
who="$(basename "$PROFILE_DIR")"
printf '%s start\n' "$who" >> "$CZ_CASE_DIR/order"
if [ "$who" = fx ]; then
    n=0
    while [ ! -e "$CZ_CASE_DIR/release" ] && [ "$n" -lt 300 ]; do
        read -r -t 0.1 _ <> <(:) || true
        n=$((n + 1))
    done
fi
printf '%s end\n' "$who" >> "$CZ_CASE_DIR/order"
BEHAVE
}

case_two_runs_one_slot() {
    rz_setup
    rz_second_profile
    cp "$RZ_REAL_FLOCK" "$CZ_CASE/bin/flock"
    rz_backend_hold_fx
    rz_profile_add 'HOST_MAX_RUNS=1'
    sed -i '$a HOST_MAX_RUNS=1' "$RZ_TREE/profiles/fy/profile.env"
    rz_spawn fx fx review
    rz_poll '[ -e "$CZ_CASE/order" ] && grep -qx "fx start" "$CZ_CASE/order"' \
        || cz_note_fail "the first run never reached its backend"
    rz_spawn fy fy review
    rz_poll 'grep -qs "waiting for a host slot" "$RZ_STATE_FY"/logs/*.log' \
        || cz_note_fail "the second run never said it was waiting for a slot"
    if grep -qx "fy start" "$CZ_CASE/order"; then cz_note_fail "the second run started its backend while the first held the only slot"; fi
    : > "$CZ_CASE/release"
    rz_spawn_wait fx; cz_check "first run exit code" "$CZ_RC" 0
    rz_spawn_wait fy; cz_check "second run exit code" "$CZ_RC" 0
    cz_check "order of the two backends" "$(tr '\n' ',' < "$CZ_CASE/order")" "fx start,fx end,fy start,fy end,"
}
cz_case "host slot, real flock: with one slot the run of another profile waits until the first run has ended" case_two_runs_one_slot

case_two_runs_two_slots() {
    rz_setup
    rz_second_profile
    cp "$RZ_REAL_FLOCK" "$CZ_CASE/bin/flock"
    rz_backend_hold_fx
    rz_profile_add 'HOST_MAX_RUNS=2'
    sed -i '$a HOST_MAX_RUNS=2' "$RZ_TREE/profiles/fy/profile.env"
    rz_spawn fx fx review
    rz_poll '[ -e "$CZ_CASE/order" ] && grep -qx "fx start" "$CZ_CASE/order"' \
        || cz_note_fail "the first run never reached its backend"
    rz_spawn fy fy review
    rz_poll 'grep -qx "fy start" "$CZ_CASE/order"' \
        || cz_note_fail "the second run did not start while the first held one of two slots"
    : > "$CZ_CASE/release"
    rz_spawn_wait fx; cz_check "first run exit code" "$CZ_RC" 0
    rz_spawn_wait fy; cz_check "second run exit code" "$CZ_RC" 0
}
cz_case "host slot, real flock: with two slots both profiles run at once" case_two_runs_two_slots

# --- the cadence gate in seconds, with the timer's jitter ----------------------------------------

# A timer whose RandomizedDelaySec is 5 min and whose AccuracySec is 1 min, as the shipped ones
# are (RandomizedDelaySec=300 and systemd's default accuracy).
timer_jitter() {  # $1 = unit, $2 = RandomizedDelayUSec text, $3 = AccuracyUSec text
    mkdir -p "$CZ_CASE/sc"
    : > "$CZ_CASE/sc/session"
    printf 'RandomizedDelayUSec=%s\nAccuracyUSec=%s\n' "$2" "$3" > "$CZ_CASE/sc/$1"
}
skip_line() { printf 'skipped: %s last ran %sh ago, minimum is %sh (MAINTAINER_FORCE=1 overrides)' "$1" "$2" "$3"; }

case_gate_runs_at_1h56() {
    rz_setup
    rz_profile_add 'MIN_HOURS_review=2'
    timer_jitter maintainer@fx-review.timer 5min 1min
    rz_last_ran review 6960
    rz_run fx review
    cz_expect_rc 0
    cz_expect_stdout_empty
    rz_expect_helper_count "start review" 1
}
cz_case "gate: a 2 h minimum runs at 1 h 56 m, inside the timer's 300 s delay and 60 s accuracy" case_gate_runs_at_1h56

case_gate_skips_at_1h40() {
    rz_setup
    rz_profile_add 'MIN_HOURS_review=2'
    timer_jitter maintainer@fx-review.timer 5min 1min
    rz_last_ran review 6000
    rz_run fx review
    cz_expect_rc 0
    cz_expect_stdout "$(skip_line review 1 2)"
    rz_expect_helper
}
cz_case "gate: a 2 h minimum skips at 1 h 40 m" case_gate_skips_at_1h40

AGE=0
case_gate_skip_at_age() {
    rz_setup
    rz_profile_add 'MIN_HOURS_review=2'
    timer_jitter maintainer@fx-review.timer 5min 1min
    rz_last_ran review "$AGE"
    rz_run fx review
    cz_expect_rc 0
    cz_expect_stdout "$(skip_line review 1 2)"
    rz_expect_helper
}
case_gate_run_at_age() {
    rz_setup
    rz_profile_add 'MIN_HOURS_review=2'
    timer_jitter maintainer@fx-review.timer 5min 1min
    rz_last_ran review "$AGE"
    rz_run fx review
    cz_expect_rc 0
    cz_expect_stdout_empty
    rz_expect_helper_count "start review" 1
}
AGE=6839; cz_case "gate: 6839 s after the last success skips, one second short of minimum minus delay minus accuracy" case_gate_skip_at_age
AGE=6840; cz_case "gate: 6840 s after the last success runs, the minimum less 300 s of delay and 60 s of accuracy" case_gate_run_at_age

case_gate_timer_unreadable() {
    rz_setup
    rz_profile_add 'MIN_HOURS_review=2'
    rz_last_ran review 6960
    rz_run fx review
    cz_expect_rc 0
    cz_expect_stdout "$(skip_line review 1 2)"
    rz_expect_helper
}
cz_case "gate: a timer that cannot be read has no jitter, so the gate holds at the full minimum" case_gate_timer_unreadable

case_gate_accuracy_only() {
    rz_setup
    rz_profile_add 'MIN_HOURS_review=2'
    mkdir -p "$CZ_CASE/sc"; : > "$CZ_CASE/sc/session"
    printf 'AccuracyUSec=1min\n' > "$CZ_CASE/sc/maintainer@fx-review.timer"
    rz_last_ran review "$AGE"
    rz_run fx review
    cz_expect_rc 0
    if [ "$WANT" = run ]; then
        cz_expect_stdout_empty
        rz_expect_helper_count "start review" 1
    else
        cz_expect_stdout "$(skip_line review 1 2)"
        rz_expect_helper
    fi
}
AGE=7140; WANT=run;  cz_case "gate: the timer's accuracy counts on its own, so 7140 s runs with no delay set" case_gate_accuracy_only
AGE=7139; WANT=skip; cz_case "gate: the timer's accuracy counts on its own, so 7139 s skips with no delay set" case_gate_accuracy_only

# --- the disk floor ---------------------------------------------------------------------------

# rz_df PATH AVAIL_KIB MOUNT: what `df -Pk -- PATH` prints.
rz_df() {
    local f
    f="$CZ_CASE/df/$(printf '%s' "$1" | tr / _)"
    mkdir -p "$CZ_CASE/df"
    printf 'Filesystem     1024-blocks      Used Available Capacity Mounted on\n/dev/fixture     976762584 976000000 %s      99%% %s\n' "$2" "$3" > "$f"
}
GIB=1048576
rz_disk_setup() {
    rz_setup
    mkdir -p "$RZ_HOME/.local/share/containers/storage"
    cz_stub_tool podman
    rz_backend_trap
}

case_disk_ample() {
    rz_setup
    mkdir -p "$RZ_HOME/.local/share/containers/storage"
    cz_stub_tool podman
    rz_run fx review
    cz_expect_rc 0
    rz_expect_backend_started
    cz_check "df reads" "$(sort "$CZ_CASE/df.calls" | tr '\n' ';')" \
        "-Pk -- $RZ_HOME/.local/share/containers/storage;-Pk -- $RZ_STATE;-Pk -- $RZ_TMP;"
}
cz_case "disk floor: with room on all three paths the run starts, and df is asked for the state directory, the podman storage and TMPDIR" case_disk_ample

case_disk_state_low() {
    rz_disk_setup
    rz_df "$RZ_STATE" $((3 * GIB)) /mnt/state
    rz_run fx review
    cz_expect_rc 75
    cz_expect_stderr_has "disk floor: only 3.0 GiB free on /mnt/state (the state directory $RZ_STATE), below MIN_FREE_GIB=10; no run started"
    rz_expect_backend_never_started
    rz_expect_failed_recorded "disk floor: only 3.0 GiB free on /mnt/state"
    rz_expect_notify_count 1
}
cz_case "disk floor: the state directory below the floor stops the run before the backend and names the mount" case_disk_state_low

case_disk_podman_low() {
    rz_disk_setup
    rz_df "$RZ_HOME/.local/share/containers/storage" $((2 * GIB)) /mnt/containers
    rz_run fx review
    cz_expect_rc 75
    cz_expect_stderr_has "disk floor: only 2.0 GiB free on /mnt/containers (the podman storage $RZ_HOME/.local/share/containers/storage), below MIN_FREE_GIB=10; no run started"
    rz_expect_backend_never_started
}
cz_case "disk floor: the podman storage below the floor stops the run" case_disk_podman_low

case_disk_tmp_low() {
    rz_disk_setup
    rz_df "$RZ_TMP" $((GIB / 2)) /tmp
    rz_run fx review
    cz_expect_rc 75
    cz_expect_stderr_has "disk floor: only 0.5 GiB free on /tmp (the temporary directory $RZ_TMP), below MIN_FREE_TMP_GIB=1; no run started"
    rz_expect_backend_never_started
    rz_expect_failed_recorded "disk floor: only 0.5 GiB free on /tmp"
}
cz_case "disk floor: TMPDIR below its own floor stops the run and names MIN_FREE_TMP_GIB" case_disk_tmp_low

# 2026-12-08 21:13 and 21:20: two review runs were refused with 4.3 and 4.4 GiB free on /tmp, a
# 16 GB RAM tmpfs, because TMPDIR was held to the 10 GiB that the state directory and the podman
# storage need. A run keeps scratch there, not images and cargo targets.
case_disk_tmp_between_the_floors() {
    rz_disk_setup
    rz_df "$RZ_TMP" $((43 * GIB / 10)) /tmp
    rz_run fx review
    cz_expect_rc 0
    rz_expect_backend_started
}
cz_case "disk floor: 4.3 GiB free on TMPDIR, above its floor and below MIN_FREE_GIB, lets the run start" case_disk_tmp_between_the_floors

case_disk_tmp_boundary() {
    rz_disk_setup
    rz_df "$RZ_TMP" "$AVAIL" /tmp
    rz_run fx review
    if [ "$WANT" = stop ]; then
        cz_expect_rc 75
        cz_expect_stderr_has "disk floor: only 1.0 GiB free on /tmp"
        rz_expect_backend_never_started
    else
        [ -e "$CZ_CASE/backend-started" ] || cz_note_fail "the run was stopped with exactly the temporary floor free"
    fi
}
AVAIL=$((GIB - 1)); WANT=stop; cz_case "disk floor: one KiB below MIN_FREE_TMP_GIB on TMPDIR stops the run" case_disk_tmp_boundary
AVAIL=$GIB;         WANT=go;   cz_case "disk floor: exactly MIN_FREE_TMP_GIB on TMPDIR lets the run start" case_disk_tmp_boundary

case_disk_tmp_floor_from_profile() {
    rz_disk_setup
    rz_profile_add "MIN_FREE_TMP_GIB=40"
    rz_df "$RZ_TMP" $((30 * GIB)) /tmp
    rz_run fx review
    cz_expect_rc 75
    cz_expect_stderr_has "disk floor: only 30.0 GiB free on /tmp (the temporary directory $RZ_TMP), below MIN_FREE_TMP_GIB=40; no run started"
    rz_expect_backend_never_started
}
cz_case "disk floor: TMPDIR's floor is the profile's MIN_FREE_TMP_GIB" case_disk_tmp_floor_from_profile

case_disk_state_keeps_its_own_floor() {
    rz_disk_setup
    rz_profile_add "MIN_FREE_TMP_GIB=1"
    rz_df "$RZ_STATE" $((3 * GIB)) /mnt/state
    rz_run fx review
    cz_expect_rc 75
    cz_expect_stderr_has "(the state directory $RZ_STATE), below MIN_FREE_GIB=10; no run started"
}
cz_case "disk floor: a small MIN_FREE_TMP_GIB does not lower the floor of the state directory" case_disk_state_keeps_its_own_floor

# What a refused run leaves in the log, so the next refusal says what filled the mount.
# du is asked once, for the mount that is short, and answers KiB per entry one level down.
case_disk_names_what_fills_the_mount() {
    rz_disk_setup
    rz_df "$RZ_TMP" $((GIB / 2)) /tmp
    rz_du "$RZ_TMP" <<EOF
13631488	$RZ_TMP
4194304	$RZ_TMP/ev-large
3145728	$RZ_TMP/claude-1000
3145728	$RZ_TMP/aaa-tie
2097152	$RZ_TMP/fourth
1024	$RZ_TMP/small
EOF
    rz_run fx review
    cz_expect_rc 75
    rz_log_has "largest under $RZ_TMP: 4.0 GiB $RZ_TMP/ev-large, 3.0 GiB $RZ_TMP/aaa-tie, 3.0 GiB $RZ_TMP/claude-1000, 2.0 GiB $RZ_TMP/fourth"
    cz_check "du calls" "$(cat "$CZ_CASE/du.calls")" "-xk --max-depth=1 -- $RZ_TMP"
}
cz_case "disk floor: a refusal logs the four largest entries of the mount, the directory itself left out, ties by name" case_disk_names_what_fills_the_mount

case_disk_names_nothing_when_du_says_nothing() {
    rz_disk_setup
    rz_df "$RZ_TMP" $((GIB / 2)) /tmp
    rz_run fx review
    cz_expect_rc 75
    rz_log_lacks "largest under"
    cz_expect_stderr_has "below MIN_FREE_TMP_GIB=1; no run started"
}
cz_case "disk floor: a du that prints nothing adds no line and does not change the refusal" case_disk_names_nothing_when_du_says_nothing

AVAIL=0
case_disk_boundary() {
    rz_disk_setup
    rz_df "$RZ_STATE" "$AVAIL" /mnt/state
    rz_run fx review
    if [ "$WANT" = stop ]; then
        cz_expect_rc 75
        cz_expect_stderr_has "disk floor: only 10.0 GiB free on /mnt/state"
        rz_expect_backend_never_started
    else
        [ -e "$CZ_CASE/backend-started" ] || cz_note_fail "the run was stopped with exactly the floor free"
    fi
}
AVAIL=$((10 * GIB - 1)); WANT=stop; cz_case "disk floor: one KiB below MIN_FREE_GIB stops the run" case_disk_boundary
AVAIL=$((10 * GIB));     WANT=go;   cz_case "disk floor: exactly MIN_FREE_GIB lets the run start, to the backend that fails the case" case_disk_boundary

case_disk_no_podman() {
    rz_setup
    rm -f "$CZ_CASE/bin/podman"
    mkdir -p "$RZ_HOME/.local/share/containers/storage"
    rz_df "$RZ_HOME/.local/share/containers/storage" $((1 * GIB)) /mnt/containers
    rz_run fx review
    cz_expect_rc 0
    rz_expect_backend_started
    if grep -qF "containers/storage" "$CZ_CASE/df.calls"; then cz_note_fail "df was asked about a podman storage on a host with no podman"; fi
}
cz_case "disk floor: a host with no podman has no podman storage to check" case_disk_no_podman

case_disk_custom_graphroot() {
    rz_disk_setup
    mkdir -p "$RZ_HOME/.config/containers" "$RZ_HOME/bigdisk/graph"
    printf '[storage]\ndriver = "overlay"\ngraphroot = "%s/bigdisk/graph"\n' "$RZ_HOME" > "$RZ_HOME/.config/containers/storage.conf"
    rz_df "$RZ_HOME/bigdisk/graph" $((4 * GIB)) /mnt/big
    rz_run fx review
    cz_expect_rc 75
    cz_expect_stderr_has "on /mnt/big (the podman storage $RZ_HOME/bigdisk/graph)"
    rz_expect_backend_never_started
}
cz_case "disk floor: the podman storage is the graphroot of the user's storage.conf when it names one" case_disk_custom_graphroot

case_disk_df_fails() {
    rz_disk_setup
    rz_df "$RZ_STATE" $((50 * GIB)) /
    printf '1' > "$CZ_CASE/df/$(printf '%s' "$RZ_STATE" | tr / _).rc"
    rz_run fx review
    cz_expect_rc 1
    cz_expect_stderr_has "disk floor: cannot read the free space of $RZ_STATE (the state directory): df failed; refusing to run"
    rz_expect_backend_never_started
}
cz_case "disk floor: a df that fails refuses the run, since a guard that cannot ask must not pass" case_disk_df_fails

case_disk_df_garbage() {
    rz_disk_setup
    printf 'Filesystem Used\nfoo bar\n' > "$CZ_CASE/df/$(printf '%s' "$RZ_TMP" | tr / _)"
    rz_run fx review
    cz_expect_rc 1
    cz_expect_stderr_has "disk floor: cannot read the free space of $RZ_TMP (the temporary directory): df printed nothing usable; refusing to run"
    rz_expect_backend_never_started
}
cz_case "disk floor: a df answer that is not a number refuses the run" case_disk_df_garbage

case_disk_bad_floor() {
    rz_disk_setup
    rz_profile_add "MIN_FREE_GIB=$BAD"
    rz_run fx review
    cz_expect_rc 1
    cz_expect_stderr_has "MIN_FREE_GIB='$BAD' is not a whole number of at least 1"
    rz_expect_backend_never_started
}
for BAD in x 0 -5 1.5 ''; do
    cz_case "disk floor: MIN_FREE_GIB='$BAD' refuses the run" case_disk_bad_floor
done

# The floor is multiplied by 1048576 to get KiB. A value too large for that product wraps to a
# negative number in shell arithmetic and the floor then passes at one KiB free, so a value above
# the cap refuses the run before any arithmetic. Exit 64: the profile is wrong, not the host.
case_disk_floor_too_big() {
    rz_disk_setup
    rz_backend_trap
    rz_df "$RZ_STATE" 1 /mnt/state
    rz_profile_add "MIN_FREE_GIB=$BIG"
    rz_run fx review
    cz_expect_rc 64
    cz_expect_stderr_has "MIN_FREE_GIB='$BIG' is above 999999, the largest floor accepted (GiB)"
    rz_expect_backend_never_started
    rz_expect_flock_calls
}
BIG=9999999999999; cz_case "disk floor: MIN_FREE_GIB=$BIG, which overflows the KiB product, refuses with 64 and not as a pass" case_disk_floor_too_big
BIG=1000000;       cz_case "disk floor: MIN_FREE_GIB=$BIG, one above the cap, refuses with 64" case_disk_floor_too_big

case_disk_bad_tmp_floor() {
    rz_disk_setup
    rz_profile_add "MIN_FREE_TMP_GIB=$BAD"
    rz_run fx review
    cz_expect_rc 1
    cz_expect_stderr_has "MIN_FREE_TMP_GIB='$BAD' is not a whole number of at least 1"
    rz_expect_backend_never_started
}
for BAD in x 0 -5 1.5 ''; do
    cz_case "disk floor: MIN_FREE_TMP_GIB='$BAD' refuses the run" case_disk_bad_tmp_floor
done

case_disk_tmp_floor_too_big() {
    rz_disk_setup
    rz_backend_trap
    rz_profile_add "MIN_FREE_TMP_GIB=$BIG"
    rz_run fx review
    cz_expect_rc 64
    cz_expect_stderr_has "MIN_FREE_TMP_GIB='$BIG' is above 999999, the largest floor accepted (GiB)"
    rz_expect_backend_never_started
}
BIG=1000000; cz_case "disk floor: MIN_FREE_TMP_GIB=$BIG, one above the cap, refuses with 64" case_disk_tmp_floor_too_big

case_disk_floor_at_cap() {
    rz_disk_setup
    rz_backend_trap
    rz_df "$RZ_STATE" 1 /mnt/state
    rz_profile_add "MIN_FREE_GIB=999999"
    rz_run fx review
    cz_expect_rc 75
    cz_expect_stderr_has "below MIN_FREE_GIB=999999; no run started"
    rz_expect_backend_never_started
}
cz_case "disk floor: MIN_FREE_GIB=999999, the cap itself, is a floor and stops a run with 1 KiB free" case_disk_floor_at_cap

case_disk_floor_from_profile() {
    rz_disk_setup
    rz_profile_add 'MIN_FREE_GIB=40'
    rz_df "$RZ_STATE" $((30 * GIB)) /mnt/state
    rz_run fx review
    cz_expect_rc 75
    cz_expect_stderr_has "disk floor: only 30.0 GiB free on /mnt/state (the state directory $RZ_STATE), below MIN_FREE_GIB=40"
    rz_expect_backend_never_started
}
cz_case "disk floor: the floor is the profile's MIN_FREE_GIB" case_disk_floor_from_profile

case_disk_before_identity() {
    rz_disk_setup
    rz_df "$RZ_STATE" $((1 * GIB)) /mnt/state
    rz_run fx review
    cz_expect_rc 75
    rz_expect_gh
    rz_expect_helper_count "start review" 0
}
cz_case "disk floor: nothing asks GitHub or refreshes the checkout once the floor has stopped the run" case_disk_before_identity

# --- a full disk in the middle of a run ----------------------------------------------------------

case_enospc_in_run() {
    rz_setup
    printf 'error: ENOSPC: no space left on device, write\n' > "$CZ_CASE/b/err"
    printf '1' > "$CZ_CASE/b/rc"
    printf '1' > "$CZ_CASE/h/finish.rc"
    rz_run fx review
    cz_expect_rc 1
    cz_expect_stderr_has "the claude backend stopped on something only you can clear (no space left on device"
    cz_expect_lacks stderr "clears itself"
    rz_expect_failed_recorded "the claude backend stopped on something only you can clear"
}
cz_case "full disk: a backend that dies of ENOSPC is a failure that needs a person, not one the next slot retries" case_enospc_in_run

# --- the failure record has a second place ------------------------------------------------------

case_second_place_written() {
    rz_setup
    cz_gh_rz api-user "someone-else" 0
    printf '1' > "$CZ_CASE/h/failed.rc"
    rz_run fx review
    cz_expect_rc 1
    cz_expect_stderr_has "run.sh: could not even record the failure marker; wrote it to $RZ_RUNTIME/maintainer-failed.log instead"
    local line; line="$(cat "$RZ_RUNTIME/maintainer-failed.log" 2>/dev/null)"
    case "$line" in
        "2026-01-01T00:00:00+00:00 fx/review gh is authenticated as 'someone-else', not fxacct; refusing to run. See "*) ;;
        *) cz_note_fail "second record is: $line" ;;
    esac
}
cz_case "failure record: a marker the helper cannot write is written to a second file under XDG_RUNTIME_DIR" case_second_place_written

case_second_place_ok_not_used() {
    rz_setup
    cz_gh_rz api-user "someone-else" 0
    rz_run fx review
    cz_expect_rc 1
    cz_expect_no_file "$RZ_RUNTIME/maintainer-failed.log"
    cz_expect_stderr_has "gh is authenticated as 'someone-else'"
}
cz_case "failure record: a marker the helper wrote leaves the second place alone" case_second_place_ok_not_used

case_second_place_fails_too() {
    rz_setup
    cz_gh_rz api-user "someone-else" 0
    printf '1' > "$CZ_CASE/h/failed.rc"
    mkdir -p "$RZ_RUNTIME/maintainer-failed.log"
    rz_run fx review
    cz_expect_rc 1
    cz_expect_stderr_has "run.sh: could not even record the failure marker, and could not write it to $RZ_RUNTIME/maintainer-failed.log either"
}
cz_case "failure record: when the second place fails as well the run says so on stderr and keeps its exit code" case_second_place_fails_too

case_second_place_transient() {
    rz_setup
    printf '1' > "$CZ_CASE/flock.rc.9"
    printf '1' > "$CZ_CASE/h/failed.rc"
    rz_run fx review
    cz_expect_rc 75
    [ -s "$RZ_RUNTIME/maintainer-failed.log" ] || cz_note_fail "the transient alert wrote no second record"
}
cz_case "failure record: a transient alert uses the second place too" case_second_place_transient

# --- the catch-up spread -----------------------------------------------------------------------

# A timer that fired `late` seconds after the time it was set for. systemd hands the service the
# set time in TRIGGER_TIMER_REALTIME_USEC.
fired_late() {
    cz_set TRIGGER_TIMER_REALTIME_USEC "$(( (RZ_EPOCH - $1) * 1000000 ))"
}
sleeps_of() { if [ -e "$CZ_CASE/sleep.calls" ]; then tr '\n' ',' < "$CZ_CASE/sleep.calls"; fi; }

case_spread_late() {
    rz_setup
    rz_profile_add 'CATCHUP_SPREAD_SECONDS=4104'
    timer_jitter maintainer@fx-review.timer 5min 1min
    fired_late 3600
    rz_run fx review
    cz_expect_rc 0
    local want=$(( $(fnv fx/review) % 4105 ))
    cz_check "sleeps" "$(sleeps_of)" "$want,"
    rz_log_has "catch-up: the timer fired 3600s late; waiting ${want}s so the tasks of a resume do not start together"
    rz_expect_backend_started
}
cz_case "catch-up: a timer that fired an hour late makes the run wait a fixed offset inside CATCHUP_SPREAD_SECONDS" case_spread_late

case_spread_leading_zero() {
    rz_setup
    rz_profile_add 'CATCHUP_SPREAD_SECONDS=04104'
    timer_jitter maintainer@fx-review.timer 5min 1min
    fired_late 3600
    rz_run fx review
    cz_expect_rc 0
    cz_check "sleeps" "$(sleeps_of)" "$(( $(fnv fx/review) % 4105 )),"
}
cz_case "catch-up: CATCHUP_SPREAD_SECONDS=04104 is 4104, not an octal error" case_spread_leading_zero

case_spread_on_time() {
    rz_setup
    rz_profile_add 'CATCHUP_SPREAD_SECONDS=4104'
    timer_jitter maintainer@fx-review.timer 5min 1min
    fired_late 50
    rz_run fx review
    cz_expect_rc 0
    cz_check "sleeps" "$(sleeps_of)" ""
}
cz_case "catch-up: a timer within its accuracy of the set time waits for nothing" case_spread_on_time

LATE=0
case_spread_threshold() {
    rz_setup
    rz_profile_add 'CATCHUP_SPREAD_SECONDS=4104'
    timer_jitter maintainer@fx-review.timer 5min 1min
    fired_late "$LATE"
    rz_run fx review
    if [ "$WANT" = waits ]; then
        cz_check "sleeps" "$(sleeps_of)" "$(( $(fnv fx/review) % 4105 )),"
    else
        cz_check "sleeps" "$(sleeps_of)" ""
    fi
}
LATE=360; WANT=none; cz_case "catch-up: 360 s late is the delay plus accuracy and does not wait" case_spread_threshold
LATE=361; WANT=waits; cz_case "catch-up: 361 s late is later than the delay plus accuracy and waits" case_spread_threshold

case_spread_manual() {
    rz_setup
    rz_profile_add 'CATCHUP_SPREAD_SECONDS=4104'
    rz_run fx review
    cz_expect_rc 0
    cz_check "sleeps" "$(sleeps_of)" ""
}
cz_case "catch-up: a run nobody's timer started has no set time and does not wait" case_spread_manual

case_spread_off() {
    rz_setup
    rz_profile_add 'CATCHUP_SPREAD_SECONDS=0'
    timer_jitter maintainer@fx-review.timer 5min 1min
    fired_late 7200
    rz_run fx review
    cz_expect_rc 0
    cz_check "sleeps" "$(sleeps_of)" ""
}
cz_case "catch-up: a spread of 0 turns it off" case_spread_off

case_spread_per_task() {
    rz_setup
    rz_profile_add 'CATCHUP_SPREAD_SECONDS=4104'
    timer_jitter maintainer@fx-issues.timer 5min 1min
    fired_late 3600
    rz_run fx issues
    local want=$(( $(fnv fx/issues) % 4105 ))
    cz_check "sleeps" "$(sleeps_of)" "$want,"
    [ "$want" != "$(( $(fnv fx/review) % 4105 ))" ] || cz_note_fail "the two fixture tasks got one offset: the case proves nothing about the name being hashed"
}
cz_case "catch-up: the offset depends on the profile and the task" case_spread_per_task

case_spread_timer_unreadable() {
    rz_setup
    rz_profile_add 'CATCHUP_SPREAD_SECONDS=4104'
    fired_late "$LATE"
    rz_run fx review
    if [ "$WANT" = waits ]; then
        cz_check "sleeps" "$(sleeps_of)" "$(( $(fnv fx/review) % 4105 )),"
    else
        cz_check "sleeps" "$(sleeps_of)" ""
    fi
}
LATE=61; WANT=waits; cz_case "catch-up: a timer that cannot be read is judged by systemd's default 60 s accuracy, 61 s late waits" case_spread_timer_unreadable
LATE=60; WANT=none; cz_case "catch-up: a timer that cannot be read is judged by systemd's default 60 s accuracy, 60 s late does not" case_spread_timer_unreadable

case_spread_gate_first() {
    rz_setup
    rz_profile_add 'CATCHUP_SPREAD_SECONDS=4104'
    timer_jitter maintainer@fx-review.timer 5min 1min
    fired_late 3600
    rz_last_ran review 3600
    rz_run fx review
    cz_expect_rc 0
    cz_expect_stdout "$(skip_line review 1 6)"
    cz_check "sleeps" "$(sleeps_of)" ""
}
cz_case "catch-up: a run the cadence gate skips does not wait first" case_spread_gate_first

case_spread_bad_value() {
    rz_setup
    rz_backend_trap
    rz_profile_add "CATCHUP_SPREAD_SECONDS=$BAD"
    timer_jitter maintainer@fx-review.timer 5min 1min
    fired_late 3600
    rz_run fx review
    cz_expect_rc 1
    cz_expect_stderr_has "CATCHUP_SPREAD_SECONDS='$BAD' is not a whole number of seconds"
    rz_expect_backend_never_started
}
for BAD in x -1 1.5; do
    cz_case "catch-up: CATCHUP_SPREAD_SECONDS=$BAD refuses the run" case_spread_bad_value
done

cz_finish
