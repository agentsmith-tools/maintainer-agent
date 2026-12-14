#!/usr/bin/env bash
# Characterization: a gate that is killed leaves nothing behind. A `verify` that a signal ends leaves no
# scratch directory under the state directory, and a `merge` that a signal ends gives back the merge
# window it took. The bash gate does both from its EXIT trap, which bash runs when SIGHUP, SIGINT or
# SIGTERM kills the script and when `timeout` ends the process group (decision PB-8). The Rust gate has
# no EXIT trap, so it runs the same cleanup from a signal handler.
#
# Each case starts the gate in a process group of its own (a session of its own, so a terminal-less
# launcher can signal the group), waits until the gate is blocked inside the stub that stands for the
# slow step (a container run for `verify`, `gh pr merge` for `merge`), sends the signal, waits for the
# gate to end and then reads the state directory. The stub holds for HOLD seconds at most, so a gate that
# never ends fails the case and does not hang the suite.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
cz_init

HOLD=25

# A launcher that gives the gate a session of its own and reports how it ended: the shell status of a
# death by signal N is 128 + N. Arguments: pid file, status file, then the gate command.
cat > "$CZ_ROOT/launch.py" <<'PY'
import signal, subprocess, sys
pidfile, rcfile, *argv = sys.argv[1:]
# A background job of a shell ignores SIGINT, and a caller under nohup ignores SIGHUP; the gate would
# inherit both and keep ignoring them, as bash does: restore the default of the three signals.
child = subprocess.Popen(argv, start_new_session=True, stdin=subprocess.DEVNULL,
                         preexec_fn=lambda: [signal.signal(n, signal.SIG_DFL) for n in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM)],
                         stdout=open(pidfile + ".out", "w"), stderr=open(pidfile + ".err", "w"))
open(pidfile, "w").write(str(child.pid))
code = child.wait()
open(rcfile, "w").write(str(128 - code if code < 0 else code))
PY

# cz_hang TOOL MATCH: the tool is the stub it was, except that a call whose arguments hold MATCH records
# the call and then blocks for HOLD seconds, so the case can signal the gate while it is inside it.
cz_hang() {
    mv "$CZ_CASE/bin/$1" "$CZ_CASE/bin/$1.real" 2>/dev/null || cp /dev/null "$CZ_CASE/bin/$1.real"
    cat > "$CZ_CASE/bin/$1" <<STUB
#!/usr/bin/env bash
case " \$* " in
    *" $2 "*)
        printf '%s\n' "\$*" >> "\${CZ_CASE_DIR:?}/hung"
        exec sleep $HOLD ;;
esac
exec "\$0.real" "\$@"
STUB
    chmod +x "$CZ_CASE/bin/$1"
    bash -n "$CZ_CASE/bin/$1" || { echo "characterization: the hang stub does not parse" >&2; exit 2; }
}

# cz_start_gate SECONDS_LIMIT ARGS...: starts the gate under the launcher and leaves the process of the
# gate in CZ_GATE_PID. A limit above 0 puts `timeout` in front of it, as the units of a timer do.
cz_start_gate() {
    local limit="$1"; shift
    local pairs=() k front=()
    for k in "${!CZ_E[@]}"; do pairs+=("$k=${CZ_E[$k]}"); done
    [ "$limit" = 0 ] || front=(timeout "$limit")
    rm -f "$CZ_CASE/gate.pid" "$CZ_CASE/gate.rc"
    env -i "${pairs[@]}" python3 "$CZ_ROOT/launch.py" "$CZ_CASE/gate.pid" "$CZ_CASE/gate.rc" \
        "${front[@]}" bash "$CZ_MM" "$@" > /dev/null 2>&1 < /dev/null &
    CZ_LAUNCHER=$!
    for _ in $(seq 1 100); do [ -s "$CZ_CASE/gate.pid" ] && break; sleep 0.1; done
    CZ_GATE_PID="$(cat "$CZ_CASE/gate.pid" 2>/dev/null)"
    [ -n "$CZ_GATE_PID" ] || cz_note_fail "the launcher never started the gate"
}

# cz_wait_hung: waits until the stub has recorded that the gate is inside it.
cz_wait_hung() {
    for _ in $(seq 1 200); do [ -s "$CZ_CASE/hung" ] && return 0; sleep 0.1; done
    cz_note_fail "the gate never reached the slow step: $(head -c 300 "$CZ_CASE/gate.pid.err" 2>/dev/null | tr '\n' '|')"
    return 1
}

# cz_wait_gate_end: waits for the launcher to report how the gate ended (HOLD + 15 seconds at most).
cz_wait_gate_end() {
    for _ in $(seq 1 $(( (HOLD + 15) * 10 ))); do [ -s "$CZ_CASE/gate.rc" ] && break; sleep 0.1; done
    CZ_GATE_RC="$(cat "$CZ_CASE/gate.rc" 2>/dev/null)"
    [ -n "$CZ_GATE_RC" ] || cz_note_fail "the gate was still running $((HOLD + 15)) seconds after the signal"
    kill -KILL -- "-$CZ_GATE_PID" 2>/dev/null
    wait "$CZ_LAUNCHER" 2>/dev/null
}

# The status the gate ended with, when the case names one.
cz_expect_status() { [ -z "$STATUS" ] || cz_check "how the gate ended" "$CZ_GATE_RC" "$STATUS"; }

cz_scratch_left() { find "$CZ_STATE/verify-work" -mindepth 1 2>/dev/null | wc -l | tr -d ' '; }
cz_attempts_left() { find "$CZ_STATE/verify-attempts" -mindepth 1 2>/dev/null | wc -l | tr -d ' '; }

# --- merge: the window the gate took goes back --------------------------------------------

case_merge_signalled() {
    cz_merge_ready 7
    cz_hang gh "pr merge"
    cz_start_gate 0 merge 7
    cz_wait_hung || return 0
    [ -e "$CZ_STATE/leases/window.json" ] || cz_note_fail "the gate holds no merge window while it merges, so the case proves nothing"
    kill -"$SIGNAL" "$CZ_GATE_PID"
    cz_wait_gate_end
    cz_check "the merge window after the gate ended" "$([ -e "$CZ_STATE/leases/window.json" ] && echo held || echo free)" "free"
    cz_expect_status
}
# The status is checked for SIGTERM and SIGHUP (128 + n on both gates). A SIGINT that names the bash gate
# alone does not end it: bash keeps going after its foreground child ends, as measured on 2026-12-06 (the
# merge went through, exit 0), and runs the EXIT trap when the script ends. The Rust gate ends by the
# signal (130). Both leave the window free, which is the property of this file, so SIGINT has no status.
for SIGNAL in TERM:143 INT: HUP:129; do
    STATUS="${SIGNAL#*:}"; SIGNAL="${SIGNAL%%:*}"
    cz_case "merge: SIG$SIGNAL sent to the gate leaves no merge window held${STATUS:+ and ends the gate with $STATUS}" case_merge_signalled
done

case_merge_timeout() {
    cz_merge_ready 7
    cz_hang gh "pr merge"
    cz_start_gate 3 merge 7
    cz_wait_hung || return 0
    cz_wait_gate_end
    cz_check "the merge window after timeout ended the gate" "$([ -e "$CZ_STATE/leases/window.json" ] && echo held || echo free)" "free"
    cz_check "how timeout ended" "$CZ_GATE_RC" "124"
}
cz_case "merge: a gate that timeout ends gives the merge window back" case_merge_timeout

# --- verify: the scratch directory goes -----------------------------------------------------

# A pull request that changes one documentation file, a suite that covers it, and a container runtime
# that blocks on its first run.
cz_verify_setup() {
    cz_repo_basic
    cz_pr_ref 7 "$CZ_C0"
    cz_gh auth-switch ""
    cz_gh api-user testuser
    cz_gh pr-view.headRefOid "$CZ_C0"
    cz_gh pr-view.files "docs/a.md"
    cz_set MAINTAINER_PROFILE magent
    printf '%s\n' '#!/usr/bin/env bash' 'case "${1:-}" in image) exit 0 ;; esac' 'exit 0' > "$CZ_CASE/bin/podman"
    chmod +x "$CZ_CASE/bin/podman"
    cz_hang podman "run"
}

case_verify_signalled() {
    cz_verify_setup
    cz_start_gate 0 verify 7 "$CZ_C0" check_claims 's/hello/other/' docs
    cz_wait_hung || return 0
    [ "$(cz_scratch_left)" -gt 0 ] || cz_note_fail "no scratch directory exists while the container runs, so the case proves nothing"
    kill -"$SIGNAL" "$CZ_GATE_PID"
    cz_wait_gate_end
    cz_check "scratch entries under verify-work after the gate ended" "$(cz_scratch_left)" "0"
    # No verdict was reached, so no attempt is recorded: a record written by a killed run would end the
    # retry of a pull request held for a gate fault. A SIGINT that names the bash gate alone does not end
    # it (see the merge cases): it goes on to a verdict, which is then a record to keep, so only a gate
    # the signal ended is held to this.
    [ -z "$STATUS" ] || cz_check "attempt records after the gate ended" "$(cz_attempts_left)" "0"
    cz_expect_status
}
for SIGNAL in TERM:143 INT: HUP:129; do
    STATUS="${SIGNAL#*:}"; SIGNAL="${SIGNAL%%:*}"
    cz_case "verify: SIG$SIGNAL sent to the gate leaves no scratch directory${STATUS:+ and ends the gate with $STATUS}" case_verify_signalled
done

case_verify_timeout() {
    cz_verify_setup
    cz_start_gate 3 verify 7 "$CZ_C0" check_claims 's/hello/other/' docs
    cz_wait_hung || return 0
    cz_wait_gate_end
    cz_check "scratch entries under verify-work after timeout ended the gate" "$(cz_scratch_left)" "0"
    cz_check "attempt records after timeout ended the gate" "$(cz_attempts_left)" "0"
    cz_check "how timeout ended" "$CZ_GATE_RC" "124"
}
cz_case "verify: a gate that timeout ends removes the scratch directory and records no attempt" case_verify_timeout

cz_finish
