#!/usr/bin/env bash
# Install the maintainer agent for the current user.
#
#   ./install.sh              deploy files, do not touch timers
#   ./install.sh --timers     deploy and enable the timers
#   ./install.sh --dry-run    print what would change
#   ./install.sh --uninstall  remove everything except the audit trail
#
# Idempotent. Deploys into ~/.local so nothing needs root.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
share="$HOME/.local/share/maintainer"
bin="$HOME/.local/bin"
units="$HOME/.config/systemd/user"
dry=0; timers=0; uninstall=0; force=0
for a in "$@"; do
    case "$a" in
        --dry-run)   dry=1 ;;
        --timers)    timers=1 ;;
        --uninstall) uninstall=1 ;;
        --force)     force=1 ;;
        *) echo "install.sh: unknown flag $a" >&2; exit 64 ;;
    esac
done

say() { printf '  %s\n' "$*"; }
run() { if [ "$dry" = 1 ]; then say "would: $*"; else "$@"; fi; }

# --- uninstall -------------------------------------------------------------
# People try what they can remove. The audit trail is deliberately NOT deleted:
# it is the record of what the agent published in someone's name, and a tool
# that erases that on its way out is a tool nobody should have trusted.
if [ "$uninstall" = 1 ]; then
    # A live deployment is not removed without being asked twice.
    #
    # On 2026-09-04 an unattended run of the `magent` profile, reviewing this
    # repository at POST=off, ran `./install.sh --uninstall` against the real
    # HOME while root-causing a failing uninstall test. It disabled all six
    # timers -- including the four that maintain a DIFFERENT project -- and then
    # died before removing anything. Nothing ran unattended for three and a half
    # hours and nothing said so. The rehearsal wall stopped it reaching GitHub
    # and had nothing to say about the scheduler that runs it.
    #
    # docs/plan.md put it abstractly: an agent that reviews its own repository
    # can change the rules it is reviewed under. This is the concrete form.
    if [ "$dry" = 0 ] && [ "${MAINTAINER_UNINSTALL_YES:-}" != 1 ]; then
        _live=0
        if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
            _live="$(systemctl --user list-timers 'maintainer@*' --no-pager 2>/dev/null \
                     | grep -c 'maintainer@' || true)"
        fi
        if [ "${_live:-0}" -gt 0 ]; then
            echo "install.sh: $_live maintainer timer(s) are enabled on this machine." >&2
            echo "            Removing them stops every profile, including any that" >&2
            echo "            maintains a repository other than this one." >&2
            echo "" >&2
            echo "            Re-run with MAINTAINER_UNINSTALL_YES=1 to go ahead, or" >&2
            echo "            --dry-run to see what would be removed." >&2
            exit 3
        fi
    fi
    say "removing the maintainer agent"
    # Nothing below may abort the rest. Every step records its own failure and
    # the script reports them at the end, because the previous version put the
    # cron removal at the end of an `&&` list, so a `crontab` that exists but
    # cannot write killed the script under `set -e` AFTER the timers were off
    # and BEFORE a single file was removed. Half-uninstalled and silent is worse
    # than either finished state.
    _failed=""
    step() { if "$@"; then :; else _failed="$_failed
  $*"; fi; }
    _systemctl_user=0
    if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
        _systemctl_user=1
        for t in "$units"/maintainer@*.timer; do
            [ -e "$t" ] || continue
            step run systemctl --user disable --now "$(basename "$t")"
        done
    fi
    # systemctl enable creates links here. Removing unit files alone leaves
    # dangling links when there is no user bus to disable them, and a later
    # install makes those timers active again. Remove only our namespaced links.
    for l in "$units"/timers.target.wants/maintainer@*.timer; do
        [ -L "$l" ] || continue
        step run rm -f "$l"
    done
    # Removing installed files does not require a live systemd user session.
    # SSH sessions often lack XDG_RUNTIME_DIR, but the units still need to go.
    for u in "$units"/maintainer*.service "$units"/maintainer@*.timer "$units"/podman-userns-warmup.service; do
        [ -e "$u" ] || continue
        step run rm -f "$u"
    done
    # --timers creates one stamp per profile. Remove only our stamps; this
    # directory can contain state owned by other software.
    for s in "$HOME"/.local/share/systemd/timers/stamp-maintainer@*.timer; do
        [ -e "$s" ] || continue
        step run rm -f "$s"
    done
    if [ "$_systemctl_user" = 1 ]; then
        run systemctl --user daemon-reload
    fi
    if [ "$(uname -s)" = Darwin ]; then
        for pl in "$HOME"/Library/LaunchAgents/dev.maintainer.*.plist; do
            [ -e "$pl" ] || continue
            run launchctl unload "$pl"
            run rm -f "$pl"
        done
    fi
    # One removal per deployed profile: the installer takes no default, and the
    # blocks it strips are keyed by profile name.
    if command -v crontab >/dev/null 2>&1 && [ -x "$root/platform/posix/install-cron.sh" ]; then
        for pe in "$share"/profiles/*/profile.env; do
            [ -e "$pe" ] || continue
            step run env MAINTAINER_PROFILE="$(basename "$(dirname "$pe")")" \
                "$root/platform/posix/install-cron.sh" --remove
        done
    fi
    for f in maintainer maintainer-merge maintainer-doctor maintainer-repo maintainer-mcp; do
        [ -e "$bin/$f" ] && run rm -f "$bin/$f"
    done
    step run rm -rf "$share"
    say ""
    if [ -n "$_failed" ]; then
        say "SOME STEPS FAILED. This deployment is part-removed, and that is the"
        say "state to fix rather than to leave:"
        printf '%s\n' "$_failed" >&2
        say ""
    fi
    say "removed: $share, the five commands in $bin, and every scheduler entry."
    say "kept:    the audit trail. Delete it yourself if you want it gone:"
    for pe in "$root"/profiles/*/profile.env; do
        [ -e "$pe" ] || continue
        say "         $(grep -m1 '^STATE_DIR=' "$pe" | sed 's/.*="//; s/"$//; s|\$HOME|'"$HOME"'|')"
    done
    exit 0
fi

if ! command -v flock >/dev/null 2>&1; then
    echo "install.sh: flock is required to install and protect active runs; install flock and ensure it is on PATH." >&2
    exit 1
fi

# --- timers come from the profiles (magent#361) ---------------------------------------------
#
# A profile lists its tasks (TASKS) and, for each one, when it fires: ONCALENDAR_<task> holds one
# or more systemd OnCalendar specs separated by semicolons. This script writes one timer per task
# from those lines and removes the timer of a task its profile no longer lists, so a profile's
# schedule and its units cannot disagree. Timer files used to be written by hand per profile and
# task, and a profile name was baked into the repository.
#
# A task name has to be a shell identifier (run.sh reads MODEL_<task>, SKILL_<task> and
# MIN_HOURS_<task>) and run-instance.sh splits the unit instance <profile>-<task> on the LAST
# hyphen, so a task with a hyphen starts a unit that runs a different task. Refused here, before
# anything is written, instead of failing on the first timer tick.
#
# Prints "profile<TAB>task<TAB>specs" for every task of every profile in the checkout.
timer_rows() {
    local env profile out
    for env in "$root"/profiles/*/profile.env; do
        [ -f "$env" ] || continue
        profile="$(basename "$(dirname "$env")")"
        [ "$profile" = _template ] && continue
        # shellcheck disable=SC1090
        out="$( . "$env" >/dev/null 2>&1; for t in ${TASKS:-}; do
                    case "$t" in *[!A-Za-z0-9_]*) printf '%s\t!\n' "$t"; continue ;; esac
                    v="ONCALENDAR_$t"; printf '%s\t%s\n' "$t" "${!v:-}"
                done )"
        [ -n "$out" ] && while IFS= read -r line; do printf '%s\t%s\n' "$profile" "$line"; done <<<"$out"
    done
    return 0
}
timers_wanted="$(timer_rows)"
while IFS=$'\t' read -r _p _t _specs; do
    [ -n "$_p" ] || continue
    if [ "$_specs" = '!' ]; then
        echo "install.sh: profile $_p lists the task '$_t', which is not a name a timer can carry." >&2
        echo "            A task name may hold letters, digits and underscores only: run.sh reads" >&2
        echo "            MODEL_<task>, and run-instance.sh splits the unit <profile>-<task> on the" >&2
        echo "            last hyphen. Rename the task in profiles/$_p/profile.env." >&2
        exit 64
    fi
    # A value of only semicolons and blanks names no slot, so it counts as unset. read -a splits
    # without expanding patterns, which a bare `for spec in $specs` would do in the working directory.
    IFS=';' read -ra _parts <<<"$_specs"
    _n=0
    for _s in "${_parts[@]}"; do
        if [ -n "${_s//[[:space:]]/}" ]; then _n=$((_n + 1)); fi
    done
    if [ "$_n" = 0 ]; then
        echo "install.sh: profile $_p lists the task '$_t' but sets no ONCALENDAR_$_t." >&2
        echo "            Name when it fires in profiles/$_p/profile.env, for example" >&2
        echo "            ONCALENDAR_$_t=\"*-*-* 09:17:00\", or take the task out of TASKS." >&2
        exit 64
    fi
done <<<"$timers_wanted"

# Writes the text of one timer. $1 = profile, $2 = task, $3 = the specs, semicolon separated.
render_timer() {
    local profile="$1" task="$2" specs="$3" spec
    printf '[Unit]\nDescription=maintainer: %s %s (timer)\n\n[Timer]\n' "$profile" "$task"
    printf '# Written by install.sh from ONCALENDAR_%s in profiles/%s/profile.env. Change it there:\n' "$task" "$profile"
    printf '# this file is rewritten on every install and removed when the profile stops listing the task.\n'
    printf '#\n# More than one OnCalendar line is a retry slot. A run that cannot reach GitHub exits 75 having\n'
    printf '# done nothing, and systemd does not retry a Type=oneshot unit, so the next slot is the retry.\n'
    printf '# min_gate in run.sh skips a slot whose task ran less than MIN_HOURS_%s ago, so a spare slot\n' "$task"
    printf '# costs one "skipped:" line on a good day and runs for real after a failure.\n'
    local -a parts
    IFS=';' read -ra parts <<<"$specs"
    for spec in "${parts[@]}"; do
        spec="${spec#"${spec%%[![:space:]]*}"}"; spec="${spec%"${spec##*[![:space:]]}"}"
        if [ -n "$spec" ]; then printf 'OnCalendar=%s\n' "$spec"; fi
    done
    printf 'Persistent=true\nRandomizedDelaySec=300\nUnit=maintainer@%s-%s.service\n\n[Install]\nWantedBy=timers.target\n' "$profile" "$task"
}

# Stamp the deployed tree with what it came from. Three versions are in play and
# they disagree in normal use: the checkout, the deployed tree, and the profile.
# The deployed tree is the one that actually runs, so it carries the stamp, and
# everything reads this file rather than asking git. Printing the checkout's
# version would be the wrong one and the most flattering.
stamp_version() {
    printf 'version=%s\ncommit=%s\ninstalled_at=%s\ninstalled_from=%s\n' \
        "$(git -C "$root" describe --tags --always --dirty 2>/dev/null || echo unknown)" \
        "$(git -C "$root" rev-parse --short HEAD 2>/dev/null || echo unknown)" \
        "$(date -Is)" "$root"
}

# Refuse while a run is reading the tree this is about to replace.
#
# Everything below replaces files under $share: run.sh, defaults.env, the
# scripts, VERSION, and then profiles, deleted and recopied. A run in flight reads
# those files from start to finish, so this check comes before the first write;
# it used to sit just above the profiles, and a refused install left the rest
# already replaced and VERSION naming a release it never finished installing.
# On 2026-09-21 a sysknife review run held its lock for over two hours while
# this was one command away from being run over it. Nothing here looked.
# Deleting a live run's profile mid-pass fails in a way nobody can explain
# afterwards, because the evidence goes with the directory.
#
# Ask the lock rather than guessing from a process list: a pattern match finds
# the shell doing the matching, and MISTAKES rule 1 is seven instances of that.
if [ "$dry" = 0 ] && [ "$force" = 0 ]; then
    _busy=""
    for _env in "$root"/profiles/*/profile.env; do
        [ -f "$_env" ] || continue
        # shellcheck disable=SC1090
        _sd="$( . "$_env" >/dev/null 2>&1; printf '%s' "${STATE_DIR:-}" )"
        [ -n "$_sd" ] && [ -e "$_sd/run.lock" ] || continue
        flock -n "$_sd/run.lock" true 2>/dev/null && continue
        _busy="$_busy $(basename "$(dirname "$_env")")"
    done
    if [ -n "$_busy" ]; then
        echo "install.sh: a run is in flight for:$_busy" >&2
        echo "            This replaces $share/profiles, which that run reads for" >&2
        echo "            the whole of its pass." >&2
        echo "" >&2
        echo "            Wait for it (maintainer status), or --force if you are sure." >&2
        exit 69
    fi
fi
say "deploying from $root"
run mkdir -p "$share" "$bin" "$units"
run cp "$root/lib/run.sh" "$share/run.sh"
run cp "$root/lib/prose-style.md" "$share/prose-style.md"
run cp "$root/lib/preamble-core.md" "$share/preamble-core.md"
run cp "$root/lib/profile.sh" "$share/profile.sh"
run cp "$root/lib/failure-shapes.json" "$share/failure-shapes.json"
run cp "$root/lib/defaults.env" "$share/defaults.env"
if [ "$dry" = 1 ]; then say "would stamp $share/VERSION"; else stamp_version > "$share/VERSION"; fi
# The key that makes a verification receipt unforgeable. Before this, a receipt
# was a JSON file in the state directory and the only thing protecting it was a
# deny rule on `maintainer-merge receipt`: the deny wall emits Bash() and Read()
# rules and nothing else, so an agent with an ordinary file-write tool could
# write the receipt directly and skip verification entirely. Minted once, never
# rotated automatically, and never printed.
if [ "$dry" = 1 ]; then
    say "would mint $share/receipt.key if absent"
elif [ ! -f "$share/receipt.key" ]; then
    ( umask 077; head -c 32 /dev/urandom | od -An -tx1 | tr -d " \n" > "$share/receipt.key" )
    chmod 600 "$share/receipt.key"
    say "minted a receipt-signing key"
fi
run mkdir -p "$share/scripts"
# Every script, not a list. render-settings.py was deployed and transcript.py
# was not, and the backend's fallback made the missing one invisible: runs kept
# working and silently stopped recording what the agent executed.
for f in "$root"/scripts/*.py; do
    run cp "$f" "$share/scripts/$(basename "$f")"
done
# `cp -r src dst` copies src INTO dst when dst already exists, so a second
# install nests profiles/profiles and backends/backends. That happened, and the
# render step below then wrote into the nested copy while the live deny wall
# stayed stale at its previous size. Remove the destination first so a re-install
# is a replacement rather than an accumulation.
run rm -rf "$share/backends" "$share/profiles"
run cp -r "$root/lib/backends" "$share/backends"
run cp -r "$root/profiles" "$share/profiles"
# Generate the deny walls from each profile's deny.json. Two walls come out of
# one input: the live one, and the rehearsal one that also blocks every GitHub
# write verb. A hand-kept second copy would drift, and a drifted rehearsal wall
# is a promise it cannot keep.
#
# _template is scaffolding for `./new-profile.sh`, not a runnable profile, so it
# is not deployed.
run rm -rf "$share/profiles/_template"
for spec in "$share"/profiles/*/deny.json; do
    [ -e "$spec" ] || continue
    pd="$(dirname "$spec")"
    if [ "$dry" = 1 ]; then
        say "would generate $(basename "$pd")/settings.json and settings-rehearsal.json"
    else
        python3 "$root/scripts/render-settings.py" "$pd" "$HOME" \
            || { echo "install.sh: generating the deny wall failed" >&2; exit 1; }
    fi
done
run cp "$root/bin/maintainer" "$bin/maintainer"
run cp "$root/bin/maintainer-merge" "$bin/maintainer-merge"
run cp "$root/bin/maintainer-doctor" "$bin/maintainer-doctor"
run cp "$root/bin/maintainer-repo" "$bin/maintainer-repo"
run cp "$root/bin/maintainer-mcp" "$bin/maintainer-mcp"
run chmod +x "$share/run.sh" "$bin/maintainer" "$bin/maintainer-merge" "$bin/maintainer-doctor" "$bin/maintainer-repo" "$bin/maintainer-mcp"

# run.sh resolves the profile relative to its own parent, so the deployed tree
# must mirror the repository layout: $share/{run.sh,profiles,backends}.
# Any profile will do: a fork carries its own, not sysknife's.
if [ "$dry" = 0 ] && ! ls "$share"/profiles/*/profile.env >/dev/null 2>&1; then
    echo "install.sh: profiles did not land where run.sh expects" >&2
    exit 1
fi

# --- platform dispatch -----------------------------------------------------
# The core is bash everywhere. Only scheduling is per-platform, so only that is
# forked. Two implementations of the gate would drift, and the gate is the
# product.
case "$(uname -s)" in
  Linux)
    for u in "$root"/platform/linux/*.service; do
        [ -e "$u" ] || continue
        run cp "$u" "$units/$(basename "$u")"
    done
    # The timers: one per task of every profile, then the timers of tasks no profile lists.
    timer_names="|"
    while IFS=$'\t' read -r _p _t _specs; do
        [ -n "$_p" ] || continue
        _name="maintainer@$_p-$_t.timer"
        timer_names="$timer_names$_name|"
        if [ "$dry" = 1 ]; then
            say "would: write $units/$_name from ONCALENDAR_$_t of profile $_p"
        else
            render_timer "$_p" "$_t" "$_specs" > "$units/$_name"
        fi
    done <<<"$timers_wanted"
    for t in "$units"/maintainer@*.timer; do
        [ -e "$t" ] || continue
        _name="$(basename "$t")"
        _inst="${_name#maintainer@}"; _inst="${_inst%.timer}"
        # A timer of a profile this checkout does not hold is somebody else's.
        [ -f "$root/profiles/${_inst%-*}/profile.env" ] && [ "${_inst%-*}" != _template ] || continue
        case "$timer_names" in *"|$_name|"*) continue ;; esac
        if [ "$dry" = 0 ] && command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
            systemctl --user disable --now "$_name" >/dev/null 2>&1 || say "could not disable $_name; removing its file anyway"
        else
            [ "$dry" = 1 ] && say "would: systemctl --user disable --now $_name"
        fi
        run rm -f "$t"
        say "removed $_name (profile ${_inst%-*} no longer lists task ${_inst##*-})"
    done
    run cp "$root/platform/linux/run-instance.sh" "$share/run-instance.sh"
    run chmod +x "$share/run-instance.sh"
    # The OnFailure alert. Deployed beside run-instance.sh for the same reason:
    # the unit file calls a script so it needs no shell quoting of its own.
    run cp "$root/platform/linux/alert.sh" "$share/alert.sh"
    run chmod +x "$share/alert.sh"
    say "platform: Linux (systemd user units)"
    ;;
  Darwin)
    say "platform: macOS (launchd)"
    say "run platform/macos/install-launchd.sh to register the agents"
    say "note: launchd has no Persistent=true; a missed run does not catch up"
    timers=0
    ;;
  MINGW*|MSYS*|CYGWIN*)
    say "platform: Windows"
    say "files deployed; register the tasks from PowerShell:"
    say "  platform\\windows\\Install-Maintainer.ps1"
    timers=0
    ;;
  *)
    say "platform: $(uname -s) is unrecognised; files deployed, scheduling is yours to wire"
    timers=0
    ;;
esac

if [ "$timers" = 1 ]; then
    run systemctl --user daemon-reload
    # The timers are the ones written above, one per task of every profile. An earlier version
    # globbed $root/systemd, which does not exist: with nullglob off the loop ran once on the
    # literal pattern and `systemctl enable '*.timer'` aborted the install having enabled
    # nothing. Count what was enabled and refuse to report success over an empty set.
    enabled=0
    while IFS=$'\t' read -r _p _t _specs; do
        [ -n "$_p" ] || continue
        name="maintainer@$_p-$_t.timer"
        # Write a stamp first. A fresh Persistent=true timer treats "never run"
        # as a missed slot and fires a catch-up run the instant it is enabled,
        # which lands a job on top of whatever a human is doing right now.
        run mkdir -p "$HOME/.local/share/systemd/timers"
        run touch "$HOME/.local/share/systemd/timers/stamp-$name"
        run systemctl --user enable --now "$name"
        say "enabled $name"
        enabled=$((enabled+1))
    done <<<"$timers_wanted"
    if [ "$enabled" = 0 ]; then
        echo "install.sh: --timers found no task to schedule in any profile under $root/profiles" >&2
        exit 1
    fi
else
    say "timers not touched (pass --timers to enable them)"
fi
say "done"
say ""
say "next: maintainer-doctor        # checks the install by running it, not by listing files"
if [ "$timers" = 0 ]; then
    case "$(uname -s)" in
      Linux)  say "      ./install.sh --timers     # enable the systemd timers" ;;
      Darwin) say "      platform/macos/install-launchd.sh <profile>" ;;
      *)      say "      MAINTAINER_PROFILE=<profile> platform/posix/install-cron.sh   # works anywhere with crontab" ;;
    esac
fi
