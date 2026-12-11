#!/usr/bin/env bash
# Helpers for differential scenarios. record.sh sources this file, then the scenario.
#
# The scenario process runs under `env -i` with PATH set to a directory of
# symlinks to real tools (MX_REALBIN) and nothing else, so a tool nobody stubbed
# and nobody allowed is "command not found" in both trees instead of whatever the
# host happens to have. Variables set by record.sh: MX_TREE MX_WORK MX_RAW MX_HOME
# MX_STUBS MX_REALBIN MX_TMP MX_CWD MX_TIMEOUT. Everything else is built here.
set -euo pipefail
# Directory and file modes are part of the recorded state; the host umask must not leak in.
umask 022

MX_STATE="$MX_WORK/state"
MX_REPO="$MX_WORK/repo"
MX_KEY="$MX_WORK/receipt.key"
MX_RAN=0
MX_ENVV=()
MX_PATH_EXTRA=""
# The tools the programs reach for by name. Each gets a logging stub by default.
MX_STUB_TOOLS="gh claude codex opencode podman systemctl crontab launchctl loginctl notify-send flock tar"

mx_die() { printf 'diff harness: %s\n' "$1" >&2; exit 2; }

# Fixed identity and dates for every git call the scenario or the program makes.
export GIT_AUTHOR_NAME=mx GIT_AUTHOR_EMAIL=mx@example.invalid
export GIT_COMMITTER_NAME=mx GIT_COMMITTER_EMAIL=mx@example.invalid
export GIT_AUTHOR_DATE="2026-01-01T00:00:00+0000" GIT_COMMITTER_DATE="2026-01-01T00:00:00+0000"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0
export TZ=UTC LC_ALL=C LANG=C PYTHONDONTWRITEBYTECODE=1 PYTHONHASHSEED=0

# mx_stub NAME [BODY]: a stub on the program's PATH. Every call writes, before
# BODY runs, one line to each of four logs (BODY is an argument or stdin, run as bash):
#   calls.log           NAME and argv, in call order across ALL stubs
#   argv.NAME.log       argv of this stub only
#   env.NAME.log        the environment variables that change what a tool does
#   stdin.NAME.log      what the program piped into the stub (empty when nothing)
# The stub reads its stdin to log it and hands BODY the same bytes again, so a
# program that feeds a stub through a pipe or a here-document is compared too.
mx_stub() {
    local name="$1" body
    if [ $# -ge 2 ]; then body="$2"; else body="$(cat)"; fi
    {
        printf '#!/usr/bin/env bash\n'
        printf '_mx_dir=%q\n_mx_name=%q\n' "$MX_RAW" "$name"
        cat <<'HDR'
_mx_argv="$(printf ' %q' "$@")"
printf 'argv:%s\n' "$_mx_argv" >> "$_mx_dir/argv.$_mx_name.log"
printf '%s:%s\n' "$_mx_name" "$_mx_argv" >> "$_mx_dir/calls.log"
_mx_in=""
if [ ! -t 0 ]; then _mx_in="$(cat; printf x)"; _mx_in="${_mx_in%x}"; exec 0< <(printf '%s' "$_mx_in"); fi
printf 'stdin: %q\n' "$_mx_in" >> "$_mx_dir/stdin.$_mx_name.log"
# A credential is logged as set or unset, never by value. GH_TOKEN counts as set
# when it holds anything; MAINTAINER_* names that look like a secret do too.
_mx_e=""
for _mx_v in GH_HOST GH_CONFIG_DIR HOME LC_ALL LANG TZ; do
    if [ -n "${!_mx_v+x}" ]; then _mx_e+=" $_mx_v=${!_mx_v@Q}"; else _mx_e+=" $_mx_v=<unset>"; fi
done
for _mx_v in GH_TOKEN GITHUB_TOKEN; do
    if [ -n "${!_mx_v:-}" ]; then _mx_e+=" $_mx_v=<set>"; else _mx_e+=" $_mx_v=<unset>"; fi
done
for _mx_v in $(compgen -v MAINTAINER_ | LC_ALL=C sort); do
    case "${_mx_v^^}" in
        *KEY*|*TOKEN*|*SECRET*|*PASS*|*PAT|*PAT_*|*CRED*|*AUTH*) _mx_e+=" $_mx_v=<set>" ;;
        *) _mx_e+=" $_mx_v=${!_mx_v@Q}" ;;
    esac
done
printf 'env:%s\n' "$_mx_e" >> "$_mx_dir/env.$_mx_name.log"
unset _mx_dir _mx_name _mx_argv _mx_in _mx_e _mx_v
HDR
        printf '%s\n' "$body"
    } > "$MX_STUBS/$name"
    chmod +x "$MX_STUBS/$name"
}

# Every tool in MX_STUB_TOOLS answers with exit 0 and no output until a scenario
# says otherwise. tar passes through to the real tar so an extraction still works.
mx_default_stubs() {
    local t
    for t in $MX_STUB_TOOLS; do
        case "$t" in
            tar) mx_stub tar "exec \"$MX_REALBIN/tar\" \"\$@\"" ;;
            *)   mx_stub "$t" 'exit 0' ;;
        esac
    done
}

# mx_env NAME VALUE: one environment variable for the program under test. A later
# call for the same NAME replaces the earlier one.
mx_env() {
    local kept=() e
    for e in ${MX_ENVV[@]+"${MX_ENVV[@]}"}; do
        case "$e" in "$1="*) ;; *) kept+=("$e") ;; esac
    done
    MX_ENVV=(${kept[@]+"${kept[@]}"} "$1=$2")
}
# mx_env_bytes NAME ESCAPED: a variable whose value is not UTF-8. `env` may refuse such an
# argument (coreutils in Rust does), so the value reaches the program through a bash that
# exports it just before it execs the program; ESCAPED is the text printf %b turns into the
# bytes, for example 'o\xff'. The same bash stands in front of both trees.
MX_BYTES=()
mx_env_bytes() { MX_BYTES+=("$1=$2"); }
# mx_path_add DIR: directory searched after the stubs and before the real tools.
mx_path_add() { MX_PATH_EXTRA="$MX_PATH_EXTRA:$1"; }

# --- the overdue check of maintainer-doctor (magent#335) ---------------------------------------
# The doctor reads each task's timer with `systemctl --user show` and its schedule with
# `systemd-analyze calendar`. systemctl is a stub that answers `show` from files under
# $MX_WORK/sc, one per unit; systemd-analyze is the real tool, so the schedule is what systemd
# prints and not a model of it. A host without it stops the recording: a scenario that did not
# run its check would read as a match.

# mx_overdue_setup: the real systemd-analyze on the path and the systemctl stub, with a user session.
mx_overdue_setup() {
    local real
    real="$(PATH=/usr/local/bin:/usr/bin:/bin type -P systemd-analyze)" \
        || mx_die "this host has no systemd-analyze, so the overdue scenarios cannot run"
    mkdir -p "$MX_WORK/analyze" "$MX_WORK/sc"
    ln -sf "$real" "$MX_WORK/analyze/systemd-analyze"
    mx_path_add "$MX_WORK/analyze"
    mx_stub systemctl "$(cat <<STUB
case "\$*" in
    '--user show --timestamp=unix '*)
        if [ -e "$MX_WORK/sc/\$4" ]; then
            # @AGO:N in a file is the time N seconds before this call, so a scenario can say "fired 49h ago".
            awk -v now="\$(date +%s)" '{ if (match(\$0, /@AGO:[0-9]+/)) { n = substr(\$0, RSTART + 5, RLENGTH - 5); sub(/@AGO:[0-9]+/, "@" (now - n)) } print }' "$MX_WORK/sc/\$4"
            exit 0
        fi
        echo 'Failed to connect to bus: No medium found' >&2; exit 1 ;;
    '--user show-environment') [ ! -e "$MX_WORK/sc/no-session" ] || exit 1 ;;
esac
exit 0
STUB
)"
}

# mx_timer TASK [KEY=VALUE...]: the answers of `systemctl --user show` for the timer
# maintainer@p-TASK.timer and its service. KEY is load, active, file, last, next, delay,
# timeout or calendar (empty for no OnCalendar line); last=@AGO:N is N seconds before the call. review fires daily at 03:00, issues at
# 06:00 and 18:00, every other task every 6 hours.
mx_timer() {
    local task="$1" load=loaded active=active file=enabled last="" next=@1900000000 delay timeout spec kv unit
    shift
    case "$task" in
        review) spec='*-*-* 03:00:00'; delay=5min; timeout=3h ;;
        issues) spec='*-*-* 06,18:00:00'; delay=10min; timeout=1h ;;
        *)      spec='*-*-* 00/6:00:00'; delay=5min; timeout=2h ;;
    esac
    for kv in "$@"; do
        case "${kv%%=*}" in
            load) load="${kv#*=}" ;; active) active="${kv#*=}" ;; file) file="${kv#*=}" ;;
            last) last="${kv#*=}" ;; next) next="${kv#*=}" ;; delay) delay="${kv#*=}" ;;
            timeout) timeout="${kv#*=}" ;; calendar) spec="${kv#*=}" ;;
            *) mx_die "mx_timer: unknown key ${kv%%=*}" ;;
        esac
    done
    unit="maintainer@p-$task"
    {
        printf 'LoadState=%s\nActiveState=%s\nUnitFileState=%s\nLastTriggerUSec=%s\nNextElapseUSecRealtime=%s\nRandomizedDelayUSec=%s\nUnit=%s.service\n' \
            "$load" "$active" "$file" "$last" "$next" "$delay" "$unit"
        [ -z "$spec" ] || printf 'TimersCalendar={ OnCalendar=%s ; next_elapse=Mon 2030-01-01 00:00:00 UTC }\n' "$spec"
    } > "$MX_WORK/sc/$unit.timer"
    printf 'TimeoutStartUSec=%s\n' "$timeout" > "$MX_WORK/sc/$unit.service"
}

# mx_ov_profile LINE...: lines appended to the deployed profile.
mx_ov_profile() { printf "%s\n" "$@" >> "$MX_HOME/.local/share/maintainer/profiles/p/profile.env"; }
# mx_ov_age FILE HOURS: the file's mtime, HOURS hours and 20 minutes ago (created with {} when missing).
mx_ov_age() { mkdir -p "$(dirname "$1")"; [ -e "$1" ] || printf "{}\n" > "$1"; touch -d "@$(( $(date +%s) - $2 * 3600 - 1200 ))" "$1"; }

# The environment maintainer-merge and maintainer-repo read when run.sh is not
# the caller: the five names the loader wants, a fixed signing key, and PROD_GLOBS.
mx_merge_env() {
    mkdir -p "$MX_STATE"
    mx_write_key
    mx_env MAINTAINER_STATE "$MX_STATE"
    mx_env MAINTAINER_ACCOUNT testuser
    mx_env MAINTAINER_SLUG o/r
    mx_env MAINTAINER_REPO "$MX_REPO"
    mx_env MAINTAINER_PROFILE magent
    mx_env MAINTAINER_RECEIPT_KEY "$MX_KEY"
    mx_env PROD_GLOBS 'crates/*/src/*'
}

mx_write_key() {
    printf '%s' "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff" > "$MX_KEY"
    chmod 600 "$MX_KEY"
}

# mx_receipt PR HEAD KIND PROOF: a signed receipt written the way the gate writes
# one (json.dump indent=2, HMAC-SHA256 over those bytes), with a fixed timestamp.
mx_receipt() {
    mkdir -p "$MX_STATE/receipts"
    python3 -I - "$MX_STATE/receipts/$1.json" "$1" "$2" "$3" "$4" "$MX_KEY" <<'PYEOF'
import hashlib, hmac, json, sys
out, pr, head, kind, proof, key_path = sys.argv[1:7]
d = {"pr": int(pr), "head": head, "kind": kind, "proof": proof,
     "recorded_at": "2026-01-01T00:00:00+00:00", "recorded_by": "mxuser"}
payload = json.dumps(d, indent=2).encode()
key = open(key_path).read().strip().encode()
d["signature"] = hmac.new(key, payload, hashlib.sha256).hexdigest()
json.dump(d, open(out, "w"), indent=2)
PYEOF
}

# mx_receipt_parts PR HEAD PARTIAL SUITE...: a signed observed receipt proved in parts, as cmd_verify
# writes one: a `proofs` entry per SUITE (an empty name stays, so a receipt that names no suite can be
# built), a flat `suite` that joins them, and `partial` true or false. The timestamp is fixed.
mx_receipt_parts() {
    mkdir -p "$MX_STATE/receipts"
    python3 -I - "$MX_STATE/receipts/$1.json" "$1" "$2" "$3" "$MX_KEY" "${@:4}" <<'PYEOF'
import hashlib, hmac, json, sys
out, pr, head, partial, key_path = sys.argv[1:6]
proofs = [{"suite": s, "units_run": "3", "filter": "guard", "mutation": "s/a/b/",
           "proof": "`guard` passes clean and fails under `s/a/b/` (rc=101)",
           "observed_failure": "assertion failed"} for s in sys.argv[6:]]
single = len(proofs) == 1
d = {"pr": int(pr), "head": head, "kind": "observed", "partial": partial == "true",
     "suite": " ".join(p["suite"] for p in proofs),
     "units_run": proofs[0]["units_run"] if single
                  else ", ".join(f'{p["suite"]}:{p["units_run"]}' for p in proofs),
     "proof": " AND ".join(p["proof"] for p in proofs),
     "mutation": "s/a/b/", "filter": "guard", "observed_failure": "assertion failed",
     "proofs": proofs, "recorded_at": "2026-01-01T00:00:00+00:00", "recorded_by": "mxuser"}
payload = json.dumps(d, indent=2).encode()
key = open(key_path).read().strip().encode()
d["signature"] = hmac.new(key, payload, hashlib.sha256).hexdigest()
json.dump(d, open(out, "w"), indent=2)
PYEOF
}

# mx_commit DIR MESSAGE [FILE CONTENT]...: commit with a date one second after the
# last commit this scenario made, so the history is the same on every run.
MX_CLOCK=0
mx_commit() {
    local dir="$1" msg="$2"; shift 2
    while [ $# -ge 2 ]; do
        mkdir -p "$dir/$(dirname "$1")"
        printf '%s\n' "$2" > "$dir/$1"
        git -C "$dir" add -- "$1"
        shift 2
    done
    MX_CLOCK=$((MX_CLOCK + 1))
    local stamp; stamp="$(printf '2026-01-01T00:00:%02d+0000' "$MX_CLOCK")"
    GIT_AUTHOR_DATE="$stamp" GIT_COMMITTER_DATE="$stamp" \
        git -C "$dir" commit -q --allow-empty -m "$msg"
}

# mx_git_repo [DIR]: an empty repository on main.
mx_git_repo() {
    local dir="${1:-$MX_REPO}"
    git init -q -b main "$dir"
}

# mx_queue_arms: the case arms of a gh stub for the merge queue check (#317): the base branch, the
# rule types of that branch, and the state of a pull request once it is enqueued. Variables:
#   MX_RULES     the rule types the base branch has, separated by spaces. The default has rules and no
#                merge queue; "merge_queue" in it makes a queue. An empty MX_RULES is a branch with no rules.
#   MX_RULES_RC  the exit status of the rules read; anything but 0 prints "gh: HTTP 502" on stderr.
#   MX_STATES    the states a pull request reads as, one per read, the last for every read after it
#                (default MERGED).
# Put the arms ahead of the stub's other `pr view` and `api --paginate` arms: the base branch call is a
# `pr view`, and the rules call is an `api --paginate`.
mx_queue_arms() {
    local a="$MX_WORK/gh-answers" rules="${MX_RULES-deletion non_fast_forward pull_request required_status_checks}"
    mkdir -p "$a"
    printf '%s\n' "${rules// /$'\n'}" > "$a/rules.txt"
    local states="${MX_STATES:-MERGED}"
    printf '%s\n' "${states// /$'\n'}" > "$a/states.txt"
    # The reads of issue 331 every route makes: main has no classic protection (HTTP 404) and no
    # rule that asks for anything, unless MX_PROTECTION (the protection JSON) or MX_RULES_ALL (one
    # rule per line) says otherwise.
    printf '%s' "${MX_RULES_ALL:-}" > "$a/rules-all.txt"
    if [ -n "${MX_PROTECTION:-}" ]; then
        printf '%s\n' "$MX_PROTECTION" > "$a/protection.txt"
    else
        rm -f "$a/protection.txt"
    fi
    cat <<ARMS
  *baseRefName*) echo main ;;
  *'/branches/main/protection')
      if [ -e "$a/protection.txt" ]; then cat "$a/protection.txt"
      else printf '%s' '{"message":"Branch not protected","status":"404"}'; echo 'gh: Branch not protected (HTTP 404)' >&2; exit 1
      fi ;;
  *'rules/branches/'*' --jq .[]') cat "$a/rules-all.txt" ;;
  *'rules/branches/'*) [ "${MX_RULES_RC:-0}" = 0 ] || { echo 'gh: HTTP 502' >&2; exit ${MX_RULES_RC:-0}; }; cat "$a/rules.txt" ;;
  *'--json state --jq'*) n=\$(( \$(cat "$a/state.n" 2>/dev/null || echo 0) + 1 )); echo \$n > "$a/state.n"
      c=\$(wc -l < "$a/states.txt"); [ \$n -gt \$c ] && n=\$c; sed -n "\${n}p" "$a/states.txt" ;;
ARMS
}

# mx_update_gh PR STATE DECISION AUTHOR [REVIEW_STATE [REVIEW_USER [REVIEW_HEAD]]]
# [CROSS [MODIFY]]: a gh stub that answers the three questions `maintainer-merge
# update` asks, as the account testuser: the pull request facts, the reviews, and
# who is logged in. MX_UPDATE_HEAD is the 40-hex head it reports. Variables, not
# positional arguments, keep a scenario readable:
#   MX_U_REVIEW="APPROVED testuser $MX_UPDATE_HEAD"   MX_U_CROSS=false  MX_U_MODIFY=false
MX_UPDATE_HEAD="1111111111111111111111111111111111111111"
mx_update_gh() {
    local pr="$1" state="$2" decision="$3" author="$4"
    local cross="${MX_U_CROSS:-false}" modify="${MX_U_MODIFY:-false}"
    local rv_state rv_user rv_head
    read -r rv_state rv_user rv_head <<<"${MX_U_REVIEW:-APPROVED testuser $MX_UPDATE_HEAD}"
    local dec_json='null'; [ "$decision" = "-" ] || dec_json="\"$decision\""
    mkdir -p "$MX_WORK/gh-answers"
    printf '{"headRefOid":"%s","mergeStateStatus":"%s","reviewDecision":%s,"author":{"login":"%s"},"isCrossRepository":%s,"maintainerCanModify":%s}\n' \
        "$MX_UPDATE_HEAD" "$state" "$dec_json" "$author" "$cross" "$modify" > "$MX_WORK/gh-answers/pr-view.json"
    if [ "$rv_state" = "-" ]; then : > "$MX_WORK/gh-answers/reviews.jsonl"
    else
        printf '{"user":{"login":"%s"},"state":"%s","commit_id":"%s"}\n' "$rv_user" "$rv_state" "$rv_head" \
            > "$MX_WORK/gh-answers/reviews.jsonl"
    fi
    # MX_U_PUT_RC is the exit status of the update-branch call; MX_U_AFTER names a second answer
    # for `pr view` that every read after the first one gets, which is how a head moves.
    local after=""
    if [ -n "${MX_U_AFTER:-}" ]; then
        printf '%s\n' "$MX_U_AFTER" > "$MX_WORK/gh-answers/pr-view.after.json"
        after="n=\$(( \$(cat \"$MX_WORK/gh-answers/n\" 2>/dev/null || echo 0) + 1 )); echo \$n > \"$MX_WORK/gh-answers/n\"
      [ \$n -gt 1 ] && f=\"$MX_WORK/gh-answers/pr-view.after.json\""
    fi
    mx_stub gh "case \"\$*\" in
  *'auth switch'*) exit 0 ;;
  *'api user'*) echo testuser ;;
$(mx_queue_arms)
  *update-branch*) [ \"${MX_U_PUT_RC:-0}\" = 0 ] || echo 'gh: Server Error (HTTP 500)'; exit ${MX_U_PUT_RC:-0} ;;
  *'api --paginate'*) cat \"$MX_WORK/gh-answers/reviews.jsonl\" ;;
  *'pr view $pr'*) f=\"$MX_WORK/gh-answers/pr-view.json\"
      $after
      cat \"\$f\" ;;
esac"
}

# The helpers of the `approve-runs` scenarios. A scenario sets what GitHub answers, then calls
# mx_approve_gh, which writes the answers and stubs gh as testuser. The answers are what GitHub prints with
# no --jq, reduced to the fields the verb reads.
MX_A_HEAD="a1b2c3d4e5f60718293a4b5c6d7e8f9012345678"
# mx_a_pull HEAD STATE CHANGED_FILES HEAD_REPO BASE_REPO: the pull request, as `gh api repos/o/r/pulls/5` prints it.
mx_a_pull() {
    printf '{"number":5,"state":"%s","changed_files":%s,"head":{"sha":"%s","repo":{"full_name":"%s"}},"base":{"ref":"main","repo":{"full_name":"%s"}}}' "$2" "$3" "$1" "$4" "$5"
}
# mx_a_files PATH...: the changed files; NEW<OLD names a rename of OLD to NEW. Built by python, so a scenario may spell a path any way it likes.
mx_a_files() {
    python3 -I -c '
import json, sys
out = []
for a in sys.argv[1:]:
    if "<" in a:
        new, old = a.split("<", 1)
        out.append({"filename": new, "status": "renamed", "previous_filename": old})
    else:
        out.append({"filename": a, "status": "modified"})
print(json.dumps(out))' "$@"
}
# mx_a_run ID HEAD EVENT HEAD_REPO: one run held for approval.
mx_a_run() {
    printf '{"id":%s,"head_sha":"%s","event":"%s","status":"completed","conclusion":"action_required","head_repository":{"full_name":"%s"}}' "$1" "$2" "$3" "$4"
}
# mx_a_page TOTAL RUN...: one page of the run list.
mx_a_page() { local t="$1" r; shift; r="$(IFS=,; printf '%s' "$*")"; printf '{"total_count":%s,"workflow_runs":[%s]}' "$t" "$r"; }
# mx_approve_defaults: a fork pull request at MX_A_HEAD with two harmless files and one held run, and the
# profile switch on. A scenario overrides MX_A_PULL, MX_A_FILES, MX_A_RUNS (the first read of the run list),
# MX_A_RUNS_AFTER (every read after it) or MX_A_POST_RC before it calls mx_approve_gh. The base branch is
# healthy (issue 333): MX_A_WFDIR is its workflow listing, MX_A_WF_CI and MX_A_WF_DOCS the two workflow files
# it lists, MX_A_TOKEN its default workflow token setting, and MX_A_WFDIR_RC, MX_A_TOKEN_RC the exit codes of
# those two reads.
mx_approve_defaults() {
    MX_A_WFDIR='[{"name":"ci.yml","type":"file"},{"name":"docs.yaml","type":"file"},{"name":"README.md","type":"file"}]'
    MX_A_WF_CI=$'name: ci\non:\n  pull_request:\npermissions:\n  contents: read\njobs: {}'
    MX_A_WF_DOCS="$MX_A_WF_CI"
    MX_A_TOKEN='{"default_workflow_permissions":"read","can_approve_pull_request_reviews":false}'
    MX_A_WFDIR_RC=0; MX_A_TOKEN_RC=0
    MX_A_PULL="$(mx_a_pull "$MX_A_HEAD" open 2 contrib/r o/r)"
    MX_A_FILES="$(mx_a_files crates/x/src/lib.rs docs/a.md)"
    MX_A_RUNS="$(mx_a_page 1 "$(mx_a_run 101 "$MX_A_HEAD" pull_request contrib/r)")"
    MX_A_RUNS_AFTER="$(mx_a_page 0)"
    MX_A_POST_RC=0
    mx_env MAINTAINER_APPROVE_RUNS 1
    mx_env MAINTAINER_UPDATE_READBACK_WAIT 0
    mx_env MAINTAINER_UPDATE_READBACK_READS 2
}
mx_approve_gh() {
    mkdir -p "$MX_WORK/gh-answers"
    printf '%s\n' "$MX_A_PULL" > "$MX_WORK/gh-answers/pull.json"
    printf '%s\n' "$MX_A_FILES" > "$MX_WORK/gh-answers/files.json"
    printf '%s\n' "$MX_A_RUNS" > "$MX_WORK/gh-answers/runs.json"
    printf '%s\n' "$MX_A_RUNS_AFTER" > "$MX_WORK/gh-answers/runs.after.json"
    printf '%s\n' "$MX_A_WFDIR" > "$MX_WORK/gh-answers/wfdir.json"
    printf '%s\n' "$MX_A_WF_CI" > "$MX_WORK/gh-answers/wf.ci.yml"
    printf '%s\n' "$MX_A_WF_DOCS" > "$MX_WORK/gh-answers/wf.docs.yaml"
    printf '%s\n' "$MX_A_TOKEN" > "$MX_WORK/gh-answers/token.json"
    mx_stub gh <<STUB
a="$MX_WORK/gh-answers"
case "\$*" in
  *'auth switch'*) exit 0 ;;
  *'api user'*) echo testuser ;;
  *'-X POST'*'/approve')
      if [ "$MX_A_POST_RC" = 0 ]; then echo '{}'; else echo 'gh: Must have admin rights to Repository. (HTTP 403)'; exit $MX_A_POST_RC; fi ;;
  *'actions/runs?'*)
      n=\$(( \$(cat "\$a/n" 2>/dev/null || echo 0) + 1 )); echo \$n > "\$a/n"
      f="\$a/runs.json"; [ \$n -gt 1 ] && f="\$a/runs.after.json"
      cat "\$f" ;;
  *'/files?'*) cat "\$a/files.json" ;;
  *'api repos/o/r/pulls/'*) cat "\$a/pull.json" ;;
  *'contents/.github/workflows?ref='*) cat "\$a/wfdir.json"; exit $MX_A_WFDIR_RC ;;
  *'contents/.github/workflows/'*'?ref='*) all="\$*"; n="\${all##*/workflows/}"; cat "\$a/wf.\${n%%\?ref=*}" ;;
  *'actions/permissions/workflow') cat "\$a/token.json"; exit $MX_A_TOKEN_RC ;;
esac
STUB
}

# mx_wf_files PATH:STATUS:BODY ...: the file list GitHub answers for a pull request. BODY is the patch of
# the file: pin (a one-pin bump of actions/checkout in .github/workflows/ci.yml), run (a changed run: line),
# comment (a comment added in a file with a flow list, a quoted cron and a block), blockcomment (a comment
# added inside a run: block), dupkey (a comment added to a file that repeats a key), nesting (a comment added
# to a file with a line that dedents to a column no level holds) or none (no patch).
# MX_WF_TAG is the tab-separated answer for the tag (ref, type, sha) and MX_WF_TAG_RC its exit code;
# MX_WF_OBJECT the answer for a tag object. mx_wf_head BODY is the file as it stands at the head.
MX_WF_OLD="1111111111111111111111111111111111111111"
MX_WF_NEW="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
mx_wf_files() {  # PATH:STATUS:BODY ...; BODY is pin, run, comment, blockcomment, dupkey, nesting or none
    python3 -I -c '
import json, sys
old, new = sys.argv[1], sys.argv[2]
bodies = {
    "pin": "@@ -8,3 +8,3 @@ jobs:\n   build:\n     steps:\n-      - uses: actions/checkout@%s # v4.1.0\n+      - uses: actions/checkout@%s # v4.2.2\n" % (old, new),
    "run": "@@ -10,2 +10,2 @@ jobs:\n     steps:\n-      - run: make\n+      - run: make all\n",
    "comment": "@@ -1,3 +1,4 @@\n name: ci\n+# runs on pushes to main\n on:\n   push:\n",
    "blockcomment": "@@ -10,3 +10,4 @@\n       - run: |\n           make a\n+          # note\n           make b\n",
    "dupkey": "@@ -1,3 +1,4 @@\n name: ci\n+# runs on pushes to main\n on: push\n jobs:\n",
    "nesting": "@@ -1,3 +1,4 @@\n name: ci\n+# runs on pushes to main\n on: push\n jobs:\n",
}
out = []
for a in sys.argv[3:]:
    path, status, body = a.split(":", 2)
    entry = {"filename": path, "status": status}
    if body != "none":
        entry["patch"] = bodies[body]
    out.append(entry)
print(json.dumps(out))' "$MX_WF_OLD" "$MX_WF_NEW" "$@"
}
mx_wf_head() {  # BODY: the file at the head that the patch of that body leaves
    case "$1" in
        pin) printf 'name: ci\non: push\npermissions:\n  contents: read\nconcurrency: ci\n# build\njobs:\n  build:\n    steps:\n      - uses: actions/checkout@%s # v4.2.2\n' "$MX_WF_NEW" ;;
        run) printf 'name: ci\non: push\npermissions:\n  contents: read\nconcurrency: ci\n# build\njobs:\n  build:\n    runs-on: x\n    steps:\n      - run: make all\n' ;;
        comment) printf 'name: ci\n# runs on pushes to main\non:\n  push:\n    branches: [main]\n  schedule:\n    - cron: "41 6 * * 2"\njobs:\n  build:\n    steps:\n      - run: echo "ok"\n' ;;
        blockcomment) printf 'name: ci\non: push\npermissions:\n  contents: read\nconcurrency: ci\n# build\njobs:\n  build:\n    steps:\n      - run: |\n          make a\n          # note\n          make b\n' ;;
        dupkey) printf 'name: ci\n# runs on pushes to main\non: push\njobs:\n  build:\n    steps:\n      - run: make\nname: other\n' ;;
        nesting) printf 'name: ci\n# runs on pushes to main\non: push\njobs:\n    build:\n      steps:\n  x: 1\n' ;;
        *) return 1 ;;
    esac
}
# mx_workflow_gh HEAD: a gh stub for `verify-workflows` and for `merge` on a receipt: pull request 5 at
# HEAD with as many changed files as MX_WF_FILES lists, the file list, the tag and tag object answers,
# and every question `merge` asks (as mx_merge_gh answers them).
mx_workflow_gh() {
    local a="$MX_WORK/gh-answers" n
    mkdir -p "$a"
    n="$(python3 -I -c 'import json, sys; print(len(json.loads(sys.argv[1])))' "$MX_WF_FILES")"
    printf '%s\n' "$(mx_a_pull "$1" open "$n" contrib/r o/r)" > "$a/pull.json"
    printf '%s\n' "$MX_WF_FILES" > "$a/files.json"
    printf '%s\n' "${MX_WF_TAG:-}" > "$a/tag.txt"
    printf '%s\n' "${MX_WF_OBJECT:-}" > "$a/object.txt"
    printf '%s' "${MX_WF_HEAD:-}" > "$a/head.txt"
    mx_stub gh "a=\"$a\"
case \"\$*\" in
  *'auth switch'*) exit 0 ;;
  *'api user'*) echo testuser ;;
$(mx_queue_arms)
  *'/contents/'*) cat \"\$a/head.txt\" ;;
  *'git/ref/tags/'*) cat \"\$a/tag.txt\"; exit ${MX_WF_TAG_RC:-0} ;;
  *'git/tags/'*) cat \"\$a/object.txt\" ;;
  *'/files?'*) cat \"\$a/files.json\" ;;
  *'api repos/o/r/pulls/'*) cat \"\$a/pull.json\" ;;
  *headRefOid*) echo $1 ;;
  *mergeStateStatus*) echo CLEAN ;;
  *reviewDecision*) echo APPROVED ;;
  *closingIssuesReferences*) ;;
  *'pr checks'*) printf '%s\\n' '[{\"name\":\"ci\",\"bucket\":\"pass\"}]' ;;
  *'pr merge'*) echo 'stub gh: pr merge ran' ;;
esac"
}

# mx_merge_gh HEAD: a gh stub that answers every question `maintainer-merge merge` asks so that the
# merge goes ahead: testuser, the head HEAD, CLEAN, APPROVED, alice's pull request with testuser's
# approval at HEAD, no closing issue, one passing check, and a base branch whose rules have no merge
# queue (MX_RULES, MX_RULES_RC and MX_STATES change that). MX_DECISION is reviewDecision,
# MX_MERGE_STATE the mergeStateStatus (CLEAN) and MX_APPROVED_AT the commit testuser's approval is for.
mx_merge_gh() {
    mkdir -p "$MX_WORK/gh-answers"
    printf '{"user":{"login":"testuser"},"state":"APPROVED","commit_id":"%s"}\n' "${MX_APPROVED_AT:-$1}" \
        > "$MX_WORK/gh-answers/merge-reviews.jsonl"
    mx_stub gh "case \"\$*\" in
  *'auth switch'*) exit 0 ;;
  *'api user'*) echo testuser ;;
$(mx_queue_arms)
  *'--json author --jq .author.login') echo alice ;;
  *'/reviews --jq .[]') cat \"$MX_WORK/gh-answers/merge-reviews.jsonl\" ;;
  *headRefOid*) echo $1 ;;
  *mergeStateStatus*) echo ${MX_MERGE_STATE-CLEAN} ;;
  *reviewDecision*) echo ${MX_DECISION-APPROVED} ;;
  *closingIssuesReferences*) ;;
  *'pr checks'*) printf '%s\\n' '[{\"name\":\"ci\",\"bucket\":\"pass\"}]' ;;
  *'pr merge'*) echo 'stub gh: pr merge ran' ;;
esac"
}

# mx_own_gh HEAD: a gh stub for a pull request the gate account testuser opened itself (issue 331),
# answering every question `merge` and `update` ask on paths A and B. Each answer is a variable,
# with the value that makes the pull request merge on path A:
#   MX_O_DECISION ''   MX_O_STATE CLEAN   MX_O_AUTHOR testuser   MX_O_FACTS (not a draft, labelled)
#   MX_O_REVIEWS ''    MX_O_PROT 0 (a count, or `none` for "Branch not protected", HTTP 404), with
#   MX_O_ENFORCE false and one required check, ci, that GitHub Actions (app 15368) reports
#   MX_O_PROT_JSON     (the whole protection, in place of MX_O_PROT)
#   MX_O_RULES ''      (every rule on the branch, one per line)   MX_O_ACTORS '[]' (the bypass_actors
#   of every ruleset)  MX_O_ADMIN true   MX_O_RUNS (ci passed)   MX_O_STATUSES ''
#   MX_O_HEAD_REF (a branch feat/x of this repository)   MX_O_ACTIVITY (one push, by testuser, to the head)
#   MX_O_FILES (the changed files of the pull request: one file, crates/x/src/lib.rs)   MX_O_CHANGED 1
#   (changed_files)   MX_O_PULL_HEAD (the head GitHub reports for it, the head by default) and
#   MX_O_PULL_HEAD2 (the head on the second read)   MX_O_RESERVED (the RESERVED_PATHS of the profile:
#   bin/maintainer-merge lib/profile.sh .github/**; set it empty for a profile that reserves nothing)
# `update` reads the facts of MX_O_STATE once, then a new head that is CLEAN.
MX_O_FACTS_DEFAULT='{"isDraft":false,"labels":[{"name":"ready-to-merge"}]}'
MX_O_RUNS_DEFAULT='{"app_id":15368,"conclusion":"success","name":"ci","status":"completed"}'
MX_O_FILES_DEFAULT='[{"filename":"crates/x/src/lib.rs","status":"modified"}]'
mx_own_gh() {
    local a="$MX_WORK/own-answers" head="$1" prot="${MX_O_PROT:-0}"
    mkdir -p "$a"
    printf '%s\n' "$head" > "$a/head"
    printf '%s\n' "${MX_O_STATE:-CLEAN}" > "$a/state"
    printf '%s\n' "${MX_O_DECISION:-}" > "$a/decision"
    printf '%s\n' "${MX_O_AUTHOR:-testuser}" > "$a/author"
    printf '%s\n' "${MX_O_FACTS:-$MX_O_FACTS_DEFAULT}" > "$a/facts"
    printf '%s' "${MX_O_REVIEWS:-}" > "$a/reviews"
    if [ -n "${MX_O_PROT_JSON:-}" ]; then
        printf '%s\n' "$MX_O_PROT_JSON" > "$a/prot"
    elif [ "$prot" = none ]; then
        printf 'none\n' > "$a/prot"
    else
        printf '{"required_pull_request_reviews":{"required_approving_review_count":%s},"enforce_admins":{"enabled":%s},"required_status_checks":{"strict":false,"contexts":["ci"],"checks":[{"context":"ci","app_id":15368}]}}\n' \
            "$prot" "${MX_O_ENFORCE:-false}" > "$a/prot"
    fi
    printf '%s' "${MX_O_RULES:-}" > "$a/rules"
    printf '%s\n' "${MX_O_ACTORS:-[]}" > "$a/actors"
    printf '%s\n' "${MX_O_ADMIN:-true}" > "$a/admin"
    printf '%s' "${MX_O_RUNS-$MX_O_RUNS_DEFAULT}" > "$a/runs"
    printf '%s' "${MX_O_STATUSES:-}" > "$a/statuses"
    printf '%s\n' "${MX_O_FILES-$MX_O_FILES_DEFAULT}" > "$a/files"
    printf '{"head":{"sha":"%s","repo":{"full_name":"o/r"}},"base":{"repo":{"full_name":"o/r"}},"state":"open","changed_files":%s}\n' \
        "${MX_O_PULL_HEAD:-$head}" "${MX_O_CHANGED:-1}" > "$a/pull"
    printf '{"head":{"sha":"%s","repo":{"full_name":"o/r"}},"base":{"repo":{"full_name":"o/r"}},"state":"open","changed_files":%s}\n' \
        "${MX_O_PULL_HEAD2:-${MX_O_PULL_HEAD:-$head}}" "${MX_O_CHANGED:-1}" > "$a/pull.after"
    mx_env RESERVED_PATHS "${MX_O_RESERVED-bin/maintainer-merge lib/profile.sh .github/**}"
    printf '%s\n' "${MX_O_HEAD_REF:-{\"headRefName\":\"feat/x\",\"isCrossRepository\":false\}}" > "$a/head_ref"
    printf '%s\n' "${MX_O_ACTIVITY:-{\"type\":\"push\",\"actor\":\"testuser\",\"after\":\"$head\"\}}" > "$a/activity"
    printf '{"headRefOid":"%s","mergeStateStatus":"%s","reviewDecision":"%s","author":{"login":"%s"},"isCrossRepository":false,"maintainerCanModify":false}\n' \
        "$head" "${MX_O_STATE:-CLEAN}" "${MX_O_DECISION:-}" "${MX_O_AUTHOR:-testuser}" > "$a/update.json"
    printf '{"headRefOid":"fedcba9876543210fedcba9876543210fedcba98","mergeStateStatus":"CLEAN","reviewDecision":"%s","author":{"login":"%s"},"isCrossRepository":false,"maintainerCanModify":false}\n' \
        "${MX_O_DECISION:-}" "${MX_O_AUTHOR:-testuser}" > "$a/update.after.json"
    # The arms are read whole, never expanded, and the stub reads its answers from $A when it runs.
    local first last
    IFS= read -r -d '' first <<'ARMS' || true
  *'auth switch'*) exit 0 ;;
  'api user --jq .login') echo testuser ;;
  'api user --jq .id') echo 4242 ;;
  *'--json isDraft,labels') cat "$A/facts" ;;
  *'/reviews --jq .[]') cat "$A/reviews" ;;
  *'/branches/main/protection')
      if [ "$(cat "$A/prot")" = none ]; then
          printf '%s' '{"message":"Branch not protected","status":"404"}'
          echo 'gh: Branch not protected (HTTP 404)' >&2; exit 1
      fi
      cat "$A/prot" ;;
  *'rules/branches/'*' --jq .[]') cat "$A/rules" ;;
  *'/rulesets/'*' --jq .bypass_actors') cat "$A/actors" ;;
  'api repos/o/r --jq .permissions.admin') cat "$A/admin" ;;
  *'/check-runs?per_page=100 '*) cat "$A/runs" ;;
  *'/status?per_page=100 '*) cat "$A/statuses" ;;
  *'--json headRefName,isCrossRepository') cat "$A/head_ref" ;;
  *'/activity?ref='*) cat "$A/activity" ;;
  *'/pulls/'*'/files?per_page=100'*) cat "$A/files" ;;
  'api repos/o/r/pulls/'[0-9]*)
      n=$(( $(cat "$A/pull.n" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$A/pull.n"
      if [ "$n" -gt 1 ]; then cat "$A/pull.after"; else cat "$A/pull"; fi ;;
  *'--json headRefOid,mergeStateStatus,'*)
      n=$(( $(cat "$A/update.n" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$A/update.n"
      if [ "$n" -gt 1 ]; then cat "$A/update.after.json"; else cat "$A/update.json"; fi ;;
  *update-branch*) exit 0 ;;
ARMS
    IFS= read -r -d '' last <<'ARMS' || true
  *headRefOid*) cat "$A/head" ;;
  *mergeStateStatus*) cat "$A/state" ;;
  *reviewDecision*) cat "$A/decision" ;;
  *'--json author --jq .author.login') cat "$A/author" ;;
  *closingIssuesReferences*) ;;
  *'pr checks'*) printf '%s\n' '[{"name":"ci","bucket":"pass"}]' ;;
  *'pr merge'*) echo 'stub gh: pr merge ran' ;;
ARMS
    mx_stub gh "A=$(printf '%q' "$a")
case \"\$*\" in
$first$(mx_queue_arms)
$last
esac"
}

# mx_window HOLDER NOTE [RENEWED]: a live merge window held by HOLDER ("interactive" or "run:<task>").
# It expires in 2100 unless RENEWED, an epoch second, says when it was last renewed.
mx_window() {
    local kind=run; [ "$1" = interactive ] && kind=interactive
    local renewed="${3:-4102444800}"
    mkdir -p "$MX_STATE/leases"
    printf '{"acquired": %s, "holder": "%s", "kind": "%s", "note": "%s", "renewed": %s, "ttl_seconds": 1800}\n' \
        "$renewed" "$1" "$kind" "$2" "$renewed" > "$MX_STATE/leases/window.json"
}

# mx_pr_origin PR: a bare origin that holds the pull request's head at refs/pull/PR/head.
mx_pr_origin() {
    git init -q --bare -b main "$MX_WORK/origin.git"
    git -C "$MX_REPO" remote add origin "$MX_WORK/origin.git"
    git -C "$MX_REPO" push -q origin "main:refs/pull/$1/head" main
}

# mx_release_fixture: the repository maintainer-repo release-check reads. MX_REPO
# has a bare origin, one commit tagged v0.1.0 with an empty Unreleased section,
# and the profile globs the check counts. A scenario adds its own commits, then
# calls mx_release_push.
mx_release_fixture() {
    mx_merge_env
    mx_env PROD_GLOBS 'bin/* lib/*'
    mx_env SHIPPED_GLOBS 'bin/*'
    mx_git_repo "$MX_REPO"
    git init -q --bare -b main "$MX_WORK/origin.git"
    git -C "$MX_REPO" remote add origin "$MX_WORK/origin.git"
    mx_commit "$MX_REPO" "release 0.1.0" CHANGELOG.md "# Changelog

## [Unreleased]

## [0.1.0] - 2026-01-01
### Added
- first release"
    git -C "$MX_REPO" tag v0.1.0
}
mx_release_push() { git -C "$MX_REPO" push -q origin main v0.1.0; }

# mx_deploy_fixture: a HOME that looks like a finished ./install.sh for a profile
# named p, plus a clean checkout, state directory and logging stubs that answer
# like a healthy machine. maintainer-doctor reads exactly this layout.
mx_deploy_fixture() {
    local share="$MX_HOME/.local/share/maintainer" src="$MX_WORK/source" commit f
    mkdir -p "$share/profiles/p" "$share/backends" "$MX_HOME/.local/bin" \
             "$MX_HOME/.config/systemd/user" "$MX_STATE/runs" "$MX_STATE/receipts"
    mx_git_repo "$src"
    mx_commit "$src" "install source" README.md installed
    commit="$(git -C "$src" rev-parse --short HEAD)"
    printf 'version=v0.0.0\ncommit=%s\ninstalled_at=2026-01-01T00:00:00Z\ninstalled_from=%s\n' \
        "$commit" "$src" > "$share/VERSION"
    for f in run.sh run-instance.sh; do
        printf '#!/usr/bin/env bash\nexit 0\n' > "$share/$f"
        chmod +x "$share/$f"
    done
    printf '# claude backend\n' > "$share/backends/claude.sh"
    printf 'REPO_SLUG="o/r"\nGH_ACCOUNT="testuser"\nPOST=off\nREPO_PATH="%s"\nSTATE_DIR="%s"\n' \
        "$MX_REPO" "$MX_STATE" > "$share/profiles/p/profile.env"
    printf '{}\n' > "$share/profiles/p/deny.json"
    python3 -I - "$share/profiles/p" <<'PYEOF2'
import json, os, sys
d = sys.argv[1]
rules = ["Bash(rule%d:*)" % i for i in range(120)] + ["Read(~/.ssh/**)"]
json.dump({"permissions": {"deny": rules}}, open(os.path.join(d, "settings.json"), "w"))
json.dump({"permissions": {"deny": rules}}, open(os.path.join(d, "settings-rehearsal.json"), "w"))
PYEOF2
    ln -s "$MX_TREE/bin/maintainer" "$MX_HOME/.local/bin/maintainer"
    ln -s "$MX_TREE/bin/maintainer-merge" "$MX_HOME/.local/bin/maintainer-merge"
    : > "$MX_HOME/.config/systemd/user/podman-userns-warmup.service"
    mx_git_repo "$MX_REPO"
    mx_commit "$MX_REPO" "init" README.md checkout
    mx_path_add "$MX_HOME/.local/bin"
    mx_env MAINTAINER_PROFILE p
    mx_stub gh <<'STUB'
case "$*" in
  *'api user'*) echo testuser ;;
  *'auth token'*) echo ghp_0123456789abcdefghij ;;
  *'run list'*) echo '[{"workflowName":"ci","status":"completed","conclusion":"success","createdAt":"2026-01-01T00:00:00Z","url":"u"}]' ;;
esac
STUB
    mx_stub claude <<'STUB'
case "$*" in *--version*) echo '2.1.0 (Claude Code)' ;; esac
STUB
    mx_stub systemctl <<'STUB'
case "$*" in
  *list-timers*) echo 'Tue 2026-11-10 09:00:00 UTC 20h left - - maintainer@p-review.timer maintainer@p-review.service' ;;
  *list-unit-files*) echo 'maintainer@p-review.timer enabled enabled' ;;
esac
STUB
    mx_stub loginctl 'echo yes'
}

# mx_run PROGRAM [ARG...]: run PROGRAM (a path inside the tree, such as
# bin/maintainer-merge) once, from an empty working directory, with only the
# environment this scenario built. Exactly one call per scenario.
mx_run() {
    [ "$MX_RAN" = 0 ] || mx_die "a scenario runs exactly one program invocation"
    MX_RAN=1
    local prog="$1"; shift
    [ -x "$MX_TREE/$prog" ] || mx_die "$MX_TREE/$prog is not an executable file"
    local base=(
        "PATH=$MX_STUBS$MX_PATH_EXTRA:$MX_REALBIN" "HOME=$MX_HOME" "TMPDIR=$MX_TMP"
        "TZ=UTC" "LC_ALL=C" "LANG=C" "USER=mxuser" "LOGNAME=mxuser"
        "PYTHONDONTWRITEBYTECODE=1" "PYTHONHASHSEED=0"
        "GIT_AUTHOR_NAME=$GIT_AUTHOR_NAME" "GIT_AUTHOR_EMAIL=$GIT_AUTHOR_EMAIL"
        "GIT_COMMITTER_NAME=$GIT_COMMITTER_NAME" "GIT_COMMITTER_EMAIL=$GIT_COMMITTER_EMAIL"
        "GIT_AUTHOR_DATE=$GIT_AUTHOR_DATE" "GIT_COMMITTER_DATE=$GIT_COMMITTER_DATE"
        "GIT_CONFIG_GLOBAL=/dev/null" "GIT_CONFIG_NOSYSTEM=1" "GIT_TERMINAL_PROMPT=0"
    )
    mkdir -p "$MX_CWD" "$MX_TMP"
    local rc=0 t0=$SECONDS
    local with_bytes=() script='' pair
    for pair in ${MX_BYTES[@]+"${MX_BYTES[@]}"}; do
        script+="export ${pair%%=*}=\"\$(printf '%b' '${pair#*=}')\"; "
    done
    if [ -n "$script" ]; then with_bytes=("$MX_REALBIN/bash" -c "${script}exec \"\$@\"" bash); fi
    ( cd "$MX_CWD" && exec timeout -k 5 "$MX_TIMEOUT" \
          env -i "${base[@]}" ${MX_ENVV[@]+"${MX_ENVV[@]}"} ${with_bytes[@]+"${with_bytes[@]}"} "$MX_TREE/$prog" "$@" \
    ) >"$MX_RAW/stdout" 2>"$MX_RAW/stderr" </dev/null || rc=$?
    if [ "$rc" = 124 ] && [ $((SECONDS - t0)) -ge "$MX_TIMEOUT" ]; then
        mx_die "$prog timed out after ${MX_TIMEOUT}s; this is a hang, not a result"
    fi
    printf '%s\n' "$rc" > "$MX_RAW/rc"
}

mx_default_stubs
