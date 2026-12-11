#!/usr/bin/env bash
# Characterization: the timers install.sh writes from the profiles (magent#361).
#
# A profile lists its tasks in TASKS and says when each fires in ONCALENDAR_<task>: one or
# more systemd OnCalendar specs separated by semicolons. install.sh writes one timer per
# task, removes the timer of a task its profile no longer lists, refuses a task a timer
# cannot carry, and --timers enables exactly the timers it wrote. systemctl is a stub that
# logs every call; a real unit is never started.
#
# Every case builds its own profiles (mkprofile) so that the text of a timer does not move
# when a real profile's schedule changes. The expected text of a timer is written out here
# in full (timer_text) and compared byte for byte; it is not read back from install.sh.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib-inst.sh"
ci_init

UNITS() { printf '%s' "$CZ_HOME/.config/systemd/user"; }

# mkprofile NAME "TASKS" TASK=SPECS...: replaces the tree's profiles with one profile and a
# template that lists a task with no schedule (the template is never scheduled, so a run that
# schedules it is refused and the case shows it).
mkprofile() {
    local name="$1" tasks="$2"; shift 2
    local d="$CZ_TREE/profiles/$name" kv
    rm -rf "$CZ_TREE/profiles"; mkdir -p "$d" "$CZ_TREE/profiles/_template"
    {
        printf 'PROFILE_NAME="%s"\n' "$name"
        printf 'STATE_DIR="${MAINTAINER_STATE_DIR:-$HOME/.local/state/%s-maint}"\n' "$name"
        printf 'TASKS="%s"\n' "$tasks"
        for kv in "$@"; do printf 'ONCALENDAR_%s="%s"\n' "${kv%%=*}" "${kv#*=}"; done
    } > "$d/profile.env"
    printf 'TASKS="review"\n' > "$CZ_TREE/profiles/_template/profile.env"
}

# addprofile NAME "TASKS" TASK=SPECS...: one more profile beside the others.
addprofile() {
    local name="$1" tasks="$2"; shift 2
    local d="$CZ_TREE/profiles/$name" kv
    mkdir -p "$d"
    {
        printf 'STATE_DIR="${MAINTAINER_STATE_DIR:-$HOME/.local/state/%s-maint}"\n' "$name"
        printf 'TASKS="%s"\n' "$tasks"
        for kv in "$@"; do printf 'ONCALENDAR_%s="%s"\n' "${kv%%=*}" "${kv#*=}"; done
    } > "$d/profile.env"
}

# timer_text PROFILE TASK SPEC...: the whole text of one timer, with a final newline.
timer_text() {
    local p="$1" t="$2" spec; shift 2
    cat <<EOF
[Unit]
Description=maintainer: $p $t (timer)

[Timer]
# Written by install.sh from ONCALENDAR_$t in profiles/$p/profile.env. Change it there:
# this file is rewritten on every install and removed when the profile stops listing the task.
#
# More than one OnCalendar line is a retry slot. A run that cannot reach GitHub exits 75 having
# done nothing, and systemd does not retry a Type=oneshot unit, so the next slot is the retry.
# min_gate in run.sh skips a slot whose task ran less than MIN_HOURS_$t ago, so a spare slot
# costs one "skipped:" line on a good day and runs for real after a failure.
EOF
    for spec in "$@"; do printf 'OnCalendar=%s\n' "$spec"; done
    cat <<EOF
Persistent=true
RandomizedDelaySec=300
Unit=maintainer@$p-$t.service

[Install]
WantedBy=timers.target
EOF
}

# expect_timer PROFILE TASK SPEC...: the file under the units directory is exactly timer_text.
expect_timer() {
    local want; want="$(timer_text "$@"; printf x)"
    ci_expect_bytes "$(UNITS)/maintainer@$1-$2.timer" "${want%x}"
}

timers_in_units() { ( cd "$(UNITS)" 2>/dev/null && LC_ALL=C ls maintainer@*.timer 2>/dev/null | tr '\n' ' ' ); }

# --- what is written -----------------------------------------------------------------------------

case_three_tasks() {
    mkprofile trio "alpha beta gamma" "alpha=*-*-* 08:00:00" "beta=*-*-* 09:00:00;*-*-* 15:00:00" "gamma=Mon *-*-* 07:30:00"
    ci_install
    cz_expect_rc 0
    cz_expect_stderr_empty
    expect_timer trio alpha "*-*-* 08:00:00"
    expect_timer trio beta "*-*-* 09:00:00" "*-*-* 15:00:00"
    expect_timer trio gamma "Mon *-*-* 07:30:00"
    cz_check "timer files" "$(timers_in_units)" "maintainer@trio-alpha.timer maintainer@trio-beta.timer maintainer@trio-gamma.timer "
    cz_check "owner bits of a timer" "$(stat -c %a "$(UNITS)/maintainer@trio-alpha.timer")" "644"
}
ci_case "timers: a profile with three tasks gets three timers, byte for byte, one OnCalendar line per spec" case_three_tasks

case_specs_trimmed() {
    mkprofile sk "ci" "ci=  *-*-* 06:00:00 ;;	*-*-* 12:00:00	;   *-*-* 18:00:00;"
    ci_install
    cz_expect_rc 0
    expect_timer sk ci "*-*-* 06:00:00" "*-*-* 12:00:00" "*-*-* 18:00:00"
}
ci_case "timers: specs split at semicolons, blanks and tabs around each one are trimmed and empty pieces are dropped" case_specs_trimmed

# The specs carry asterisks. A file in the working directory whose name fits the pattern must not
# replace the spec in the rendered timer.
case_specs_not_globbed() {
    mkprofile sk "ci" "ci=*-*-* 06:00:00"
    : > "$CZ_HOME/a-b-c 06:00:00"
    ci_install
    cz_expect_rc 0
    expect_timer sk ci "*-*-* 06:00:00"
}
ci_case "timers: a file in the working directory that matches a spec as a pattern does not change the timer" case_specs_not_globbed

# A value of only separators names no slot, so it is a missing schedule: exit 64 before anything
# is written, as for an unset value.
case_only_separators() {
    mkprofile sk "ci" "ci=; ;"
    ci_install
    cz_expect_rc 64
    cz_expect_stderr_has "lists the task 'ci' but sets no ONCALENDAR_ci"
    cz_check "timer files" "$(timers_in_units)" ""
}
ci_case "timers: a value of only semicolons and blanks is refused as a missing schedule" case_only_separators

case_hyphenated_profile() {
    mkprofile my-repo "review issues" "review=*-*-* 09:00:00" "issues=*-*-* 10:00:00"
    ci_install --timers
    cz_expect_rc 0
    expect_timer my-repo review "*-*-* 09:00:00"
    cz_check "timer files" "$(timers_in_units)" "maintainer@my-repo-issues.timer maintainer@my-repo-review.timer "
    grep -qxF 'Unit=maintainer@my-repo-review.service' "$(UNITS)/maintainer@my-repo-review.timer" || cz_note_fail "the unit line does not name my-repo-review"
    ci_expect_calls systemctl.calls "--user daemon-reload" "--user enable --now maintainer@my-repo-review.timer" "--user enable --now maintainer@my-repo-issues.timer"
}
ci_case "timers: a hyphenated profile name gives maintainer@my-repo-<task> and a unit that names it (run-instance.sh splits at the last hyphen)" case_hyphenated_profile

case_template_not_scheduled() {
    mkprofile sk "ci" "ci=*-*-* 06:00:00"
    ci_install --timers
    cz_expect_rc 0
    cz_check "timer files" "$(timers_in_units)" "maintainer@sk-ci.timer "
}
ci_case "timers: profiles/_template is never scheduled, though it lists a task and sets no schedule" case_template_not_scheduled

case_rewritten_every_install() {
    mkprofile sk "ci" "ci=*-*-* 06:00:00"
    ci_install
    printf 'edited by hand\n' > "$(UNITS)/maintainer@sk-ci.timer"
    ci_install
    cz_expect_rc 0
    expect_timer sk ci "*-*-* 06:00:00"
    sed -i 's/^ONCALENDAR_ci=.*/ONCALENDAR_ci="*-*-* 07:00:00"/' "$CZ_TREE/profiles/sk/profile.env"
    ci_install
    expect_timer sk ci "*-*-* 07:00:00"
}
ci_case "timers: every install rewrites each timer from its profile, a hand edit and a changed schedule included" case_rewritten_every_install

# --- the timer of a task that is no longer listed --------------------------------------------------

case_stale_removed_and_disabled() {
    mkprofile sk "review" "review=*-*-* 09:00:00"
    mkdir -p "$(UNITS)"; printf '[Timer]\n' > "$(UNITS)/maintainer@sk-old.timer"
    ci_install
    cz_expect_rc 0
    cz_expect_no_file "$(UNITS)/maintainer@sk-old.timer"
    expect_timer sk review "*-*-* 09:00:00"
    cz_expect_stdout_has "  removed maintainer@sk-old.timer (profile sk no longer lists task old)"
    ci_expect_calls systemctl.calls "--user show-environment" "--user disable --now maintainer@sk-old.timer"
}
ci_case "stale: the timer of a task the profile stopped listing is disabled through systemctl and removed, and the line says so" case_stale_removed_and_disabled

case_stale_no_session() {
    mkprofile sk "review" "review=*-*-* 09:00:00"
    mkdir -p "$(UNITS)"; printf '[Timer]\n' > "$(UNITS)/maintainer@sk-old.timer"
    : > "$CZ_CASE/systemctl.noenv"
    ci_install
    cz_expect_rc 0
    cz_expect_no_file "$(UNITS)/maintainer@sk-old.timer"
    cz_expect_stdout_has "  removed maintainer@sk-old.timer (profile sk no longer lists task old)"
    cz_expect_lacks stdout "could not disable"
    ci_expect_calls systemctl.calls "--user show-environment"
}
ci_case "stale: with no user session the file is removed and disable is never called" case_stale_no_session

case_stale_no_systemctl() {
    mkprofile sk "review" "review=*-*-* 09:00:00"
    mkdir -p "$(UNITS)"; printf '[Timer]\n' > "$(UNITS)/maintainer@sk-old.timer"
    ci_drop_tool systemctl
    ci_install
    cz_expect_rc 0
    cz_expect_no_file "$(UNITS)/maintainer@sk-old.timer"
    cz_expect_stdout_has "  removed maintainer@sk-old.timer (profile sk no longer lists task old)"
}
ci_case "stale: without systemctl on the path the file is removed all the same" case_stale_no_systemctl

case_stale_disable_fails() {
    mkprofile sk "review" "review=*-*-* 09:00:00"
    mkdir -p "$(UNITS)"; printf '[Timer]\n' > "$(UNITS)/maintainer@sk-old.timer"
    : > "$CZ_CASE/systemctl.fail.disable"
    ci_install
    cz_expect_rc 0
    cz_expect_no_file "$(UNITS)/maintainer@sk-old.timer"
    cz_expect_stdout_has "  could not disable maintainer@sk-old.timer; removing its file anyway"
    cz_expect_stdout_has "  removed maintainer@sk-old.timer (profile sk no longer lists task old)"
    cz_expect_stderr_empty
}
ci_case "stale: a refused disable is said, its own message is not shown, and the file is removed anyway" case_stale_disable_fails

case_stale_dry_run() {
    mkprofile sk "review" "review=*-*-* 09:00:00"
    mkdir -p "$(UNITS)"; printf '[Timer]\n' > "$(UNITS)/maintainer@sk-old.timer"
    ci_snap "$CZ_HOME" > "$CZ_CASE/home.before"
    ci_install --dry-run
    cz_expect_rc 0
    ci_snap "$CZ_HOME" > "$CZ_CASE/home.after"
    ci_expect_same_snap "home" "$CZ_CASE/home.before" "$CZ_CASE/home.after"
    cz_expect_stdout_has "  would: write $(UNITS)/maintainer@sk-review.timer from ONCALENDAR_review of profile sk"
    cz_expect_stdout_has "  would: systemctl --user disable --now maintainer@sk-old.timer"
    cz_expect_stdout_has "  would: rm -f $(UNITS)/maintainer@sk-old.timer"
    cz_expect_stdout_has "  removed maintainer@sk-old.timer (profile sk no longer lists task old)"
    ci_expect_calls systemctl.calls
}
ci_case "stale: a dry run says what it would write, disable and remove, changes nothing and never calls systemctl" case_stale_dry_run

case_foreign_timer_left_alone() {
    mkprofile sk "review" "review=*-*-* 09:00:00"
    mkdir -p "$(UNITS)"
    printf '[Timer]\n' > "$(UNITS)/maintainer@elsewhere-review.timer"
    printf '[Timer]\n' > "$(UNITS)/maintainer@solo.timer"
    ci_install --timers
    cz_expect_rc 0
    cz_expect_file "$(UNITS)/maintainer@elsewhere-review.timer"
    cz_expect_file "$(UNITS)/maintainer@solo.timer"
    cz_expect_lacks stdout "elsewhere"
    ci_expect_calls systemctl.calls "--user daemon-reload" "--user enable --now maintainer@sk-review.timer"
}
ci_case "stale: a timer of a profile this checkout does not hold is left alone, disable and enable included" case_foreign_timer_left_alone

case_template_timer_left_alone() {
    mkprofile sk "review" "review=*-*-* 09:00:00"
    mkdir -p "$(UNITS)"; printf '[Timer]\n' > "$(UNITS)/maintainer@_template-review.timer"
    ci_install
    cz_expect_rc 0
    cz_expect_file "$(UNITS)/maintainer@_template-review.timer"
    ci_expect_calls systemctl.calls
}
ci_case "stale: a timer named after _template is not this checkout's, though profiles/_template/profile.env exists" case_template_timer_left_alone

# The hyphen rule is the same on both sides: the profile is everything before the last hyphen.
case_stale_hyphenated() {
    mkprofile my-repo "review" "review=*-*-* 09:00:00"
    addprofile my "x" "x=*-*-* 10:00:00"
    mkdir -p "$(UNITS)"; printf '[Timer]\n' > "$(UNITS)/maintainer@my-repo-old.timer"
    ci_install
    cz_expect_rc 0
    cz_expect_no_file "$(UNITS)/maintainer@my-repo-old.timer"
    cz_expect_stdout_has "  removed maintainer@my-repo-old.timer (profile my-repo no longer lists task old)"
    cz_check "timer files" "$(timers_in_units)" "maintainer@my-repo-review.timer maintainer@my-x.timer "
}
ci_case "stale: a hyphenated profile is split at the last hyphen, so my-repo-old belongs to my-repo and not to my" case_stale_hyphenated

case_task_dropped_between_installs() {
    ci_fixture_profiles
    ci_install --timers
    cz_expect_rc 0
    cz_check "after the first install" "$(timers_in_units)" "maintainer@magent-issues.timer maintainer@magent-review.timer maintainer@sysknife-audit.timer maintainer@sysknife-ci.timer maintainer@sysknife-issues.timer maintainer@sysknife-review.timer "
    ci_reset_logs
    sed -i 's/^TASKS=.*/TASKS="review issues ci"/' "$CZ_TREE/profiles/sysknife/profile.env"
    ci_install --timers
    cz_expect_rc 0
    cz_check "after the second install" "$(timers_in_units)" "maintainer@magent-issues.timer maintainer@magent-review.timer maintainer@sysknife-ci.timer maintainer@sysknife-issues.timer maintainer@sysknife-review.timer "
    cz_expect_stdout_has "  removed maintainer@sysknife-audit.timer (profile sysknife no longer lists task audit)"
    ci_expect_calls systemctl.calls "--user show-environment" "--user disable --now maintainer@sysknife-audit.timer" "--user daemon-reload" \
        "--user enable --now maintainer@magent-review.timer" "--user enable --now maintainer@magent-issues.timer" \
        "--user enable --now maintainer@sysknife-review.timer" "--user enable --now maintainer@sysknife-issues.timer" "--user enable --now maintainer@sysknife-ci.timer"
}
ci_case "stale: a task dropped from TASKS between two installs loses its timer on the second, before the reload and the enables" case_task_dropped_between_installs

# --- refusals, all before anything is written -------------------------------------------------------

# A refusal must leave the machine as it was: the case snapshots HOME and the tree first.
expect_refused() {  # $1 = the stderr, $2.. = the install flags
    local want="$1"; shift
    ci_snap "$CZ_HOME" > "$CZ_CASE/home.before"; ci_snap "$CZ_TREE" > "$CZ_CASE/tree.before"
    ci_install "$@"
    cz_expect_rc 64
    cz_expect_stdout_empty
    cz_expect_stderr "$want"
    ci_snap "$CZ_HOME" > "$CZ_CASE/home.after"; ci_snap "$CZ_TREE" > "$CZ_CASE/tree.after"
    ci_expect_same_snap "home" "$CZ_CASE/home.before" "$CZ_CASE/home.after"
    ci_expect_same_snap "tree" "$CZ_CASE/tree.before" "$CZ_CASE/tree.after"
    ci_expect_calls systemctl.calls
}

BAD_NAME_MSG=(
"install.sh: profile sk lists the task 'ci-fast', which is not a name a timer can carry."
"            A task name may hold letters, digits and underscores only: run.sh reads"
"            MODEL_<task>, and run-instance.sh splits the unit <profile>-<task> on the"
"            last hyphen. Rename the task in profiles/sk/profile.env.")

case_hyphen_task_refused() {
    mkprofile sk "review ci-fast" "review=*-*-* 09:00:00" "ci-fast=*-*-* 10:00:00"
    expect_refused "$(printf '%s\n' "${BAD_NAME_MSG[@]}")"
}
ci_case "refusal: a task with a hyphen exits 64, names the profile and the task, and writes nothing" case_hyphen_task_refused

case_hyphen_task_refused_flags() {
    mkprofile sk "review ci-fast" "review=*-*-* 09:00:00"
    expect_refused "$(printf '%s\n' "${BAD_NAME_MSG[@]}")" --dry-run --timers
}
ci_case "refusal: the same task is refused with --dry-run --timers" case_hyphen_task_refused_flags

case_dotted_task_refused() {
    mkprofile sk "re.view" "review=*-*-* 09:00:00"
    expect_refused "install.sh: profile sk lists the task 're.view', which is not a name a timer can carry.
            A task name may hold letters, digits and underscores only: run.sh reads
            MODEL_<task>, and run-instance.sh splits the unit <profile>-<task> on the
            last hyphen. Rename the task in profiles/sk/profile.env."
}
ci_case "refusal: any character outside letters, digits and underscore refuses the task, a dot included" case_dotted_task_refused

case_underscore_digit_task_accepted() {
    mkprofile sk "ci_2 9lives" "ci_2=*-*-* 09:00:00" "9lives=*-*-* 10:00:00"
    ci_install
    cz_expect_rc 0
    cz_check "timer files" "$(timers_in_units)" "maintainer@sk-9lives.timer maintainer@sk-ci_2.timer "
}
ci_case "refusal: underscores and a leading digit are valid in a task name" case_underscore_digit_task_accepted

case_no_schedule_refused() {
    mkprofile sk "review ci" "review=*-*-* 09:00:00"
    expect_refused "install.sh: profile sk lists the task 'ci' but sets no ONCALENDAR_ci.
            Name when it fires in profiles/sk/profile.env, for example
            ONCALENDAR_ci=\"*-*-* 09:17:00\", or take the task out of TASKS."
}
ci_case "refusal: a task with no ONCALENDAR_<task> exits 64, names the profile and the task, and writes nothing" case_no_schedule_refused

case_empty_schedule_refused() {
    mkprofile sk "ci" "ci="
    expect_refused "install.sh: profile sk lists the task 'ci' but sets no ONCALENDAR_ci.
            Name when it fires in profiles/sk/profile.env, for example
            ONCALENDAR_ci=\"*-*-* 09:17:00\", or take the task out of TASKS." --dry-run
}
ci_case "refusal: an empty ONCALENDAR_<task> is no schedule, and a dry run refuses it too" case_empty_schedule_refused

# The first row that fails decides, in the order of the profiles and then of TASKS.
case_first_failure_decides() {
    mkprofile aaa "x y" "x=*-*-* 09:00:00"
    addprofile bbb "z-z" "z-z=*-*-* 09:00:00"
    ci_install
    cz_expect_rc 64
    cz_expect_stderr_first "install.sh: profile aaa lists the task 'y' but sets no ONCALENDAR_y."
    cz_check "stderr lines" "$(wc -l < "$CZ_CASE/stderr" | tr -d ' ')" "3"
}
ci_case "refusal: the first failing row decides, profiles in glob order and tasks in TASKS order" case_first_failure_decides

case_other_profile_refuses_install() {
    mkprofile good "review" "review=*-*-* 09:00:00"
    addprofile bad "review"
    ci_snap "$CZ_HOME" > "$CZ_CASE/home.before"
    ci_install
    cz_expect_rc 64
    cz_expect_stderr_first "install.sh: profile bad lists the task 'review' but sets no ONCALENDAR_review."
    cz_expect_no_file "$CZ_SHARE"
    cz_expect_no_file "$(UNITS)/maintainer@good-review.timer"
}
ci_case "refusal: one profile with a bad task stops the install of every profile" case_other_profile_refuses_install

case_refused_before_busy() {
    mkprofile sk "ci" "ci="
    mkdir -p "$CZ_HOME/.local/state/sk-maint"; : > "$CZ_HOME/.local/state/sk-maint/run.lock"
    echo 1 > "$CZ_CASE/flock.rc"
    ci_install
    cz_expect_rc 64
    ci_expect_calls flock.calls
}
ci_case "refusal: a task that cannot be scheduled is refused before the lock is asked, so a held lock does not turn 64 into 69" case_refused_before_busy

case_busy_when_schedules_fine() {
    mkprofile sk "ci" "ci=*-*-* 09:00:00"
    mkdir -p "$CZ_HOME/.local/state/sk-maint"; : > "$CZ_HOME/.local/state/sk-maint/run.lock"
    echo 1 > "$CZ_CASE/flock.rc"
    ci_install
    cz_expect_rc 69
    ci_expect_calls flock.calls "-n $CZ_HOME/.local/state/sk-maint/run.lock true"
    cz_expect_no_file "$CZ_SHARE"
}
ci_case "refusal: with every task schedulable the held lock still refuses with 69 (the control for the case above)" case_busy_when_schedules_fine

case_refused_without_flock() {
    mkprofile sk "ci" "ci="
    ci_drop_tool flock
    ci_install
    cz_expect_rc 1
    cz_expect_stderr "install.sh: flock is required to install and protect active runs; install flock and ensure it is on PATH."
}
ci_case "refusal: a missing flock is refused first, with 1, before the tasks are read" case_refused_without_flock

case_refused_on_other_platforms() {
    mkprofile sk "ci-fast" "ci-fast=*-*-* 09:00:00"
    ci_uname Darwin
    ci_install
    cz_expect_rc 64
    cz_expect_stderr_first "install.sh: profile sk lists the task 'ci-fast', which is not a name a timer can carry."
    cz_expect_no_file "$CZ_SHARE"
}
ci_case "refusal: the check runs before the platform is looked at, so Darwin is refused too" case_refused_on_other_platforms

case_uninstall_ignores_tasks() {
    mkprofile sk "ci-fast" "ci-fast=*-*-* 09:00:00"
    cz_set MAINTAINER_UNINSTALL_YES 1
    ci_install --uninstall
    cz_expect_rc 0
    cz_expect_stdout_has "  removing the maintainer agent"
}
ci_case "refusal: --uninstall does not read the tasks and is never refused for them" case_uninstall_ignores_tasks

# --- --timers ------------------------------------------------------------------------------------------

case_timers_enables_exactly_the_written_set() {
    mkprofile sk "review ci" "review=*-*-* 09:00:00" "ci=*-*-* 10:00:00"
    mkdir -p "$(UNITS)"; printf '[Timer]\n' > "$(UNITS)/maintainer@sk-old.timer"
    printf '[Timer]\n' > "$(UNITS)/maintainer@elsewhere-x.timer"
    ci_install --timers
    cz_expect_rc 0
    ci_expect_calls systemctl.calls "--user show-environment" "--user disable --now maintainer@sk-old.timer" "--user daemon-reload" \
        "--user enable --now maintainer@sk-review.timer" "--user enable --now maintainer@sk-ci.timer"
    ci_expect_calls systemctl.stamps "maintainer@sk-review.timer stamp=yes" "maintainer@sk-ci.timer stamp=yes"
    local t
    for t in sk-review sk-ci; do
        [ -f "$CZ_HOME/.local/share/systemd/timers/stamp-maintainer@$t.timer" ] || cz_note_fail "no stamp for $t"
        cz_expect_stdout_has "  enabled maintainer@$t.timer"
    done
    cz_expect_no_file "$CZ_HOME/.local/share/systemd/timers/stamp-maintainer@sk-old.timer"
    cz_expect_no_file "$CZ_HOME/.local/share/systemd/timers/stamp-maintainer@elsewhere-x.timer"
}
ci_case "timers: --timers enables the timers it wrote, each after its stamp, and no other timer in the units directory" case_timers_enables_exactly_the_written_set

case_timers_none_to_schedule() {
    mkprofile sk ""
    ci_install --timers
    cz_expect_rc 1
    cz_expect_stderr "install.sh: --timers found no task to schedule in any profile under $CZ_TREE/profiles"
    ci_expect_calls systemctl.calls "--user daemon-reload"
    cz_expect_lacks stdout "  done"
}
ci_case "timers: a checkout whose profiles list no task exits 1 after the reload, with the profiles directory named" case_timers_none_to_schedule

case_plain_install_writes_but_does_not_enable() {
    mkprofile sk "review" "review=*-*-* 09:00:00"
    ci_install
    cz_expect_rc 0
    expect_timer sk review "*-*-* 09:00:00"
    cz_expect_stdout_has "  timers not touched (pass --timers to enable them)"
    cz_expect_no_file "$CZ_HOME/.local/share/systemd"
    ci_expect_calls systemctl.calls
}
ci_case "timers: without --timers the files are written and nothing is enabled or stamped" case_plain_install_writes_but_does_not_enable

case_timer_write_fails() {
    mkprofile sk "review" "review=*-*-* 09:00:00"
    mkdir -p "$(UNITS)"
    ln -s "$CZ_CASE/no-such-dir/target" "$(UNITS)/maintainer@sk-review.timer"
    ci_install
    cz_expect_rc 1
    cz_expect_stderr_has "$CZ_TREE/install.sh:"
    cz_expect_stderr_has "$(UNITS)/maintainer@sk-review.timer: No such file or directory"
    cz_expect_lacks stdout "  done"
}
ci_case "timers: a timer that cannot be written (a dangling link in its place) stops the install with 1" case_timer_write_fails

cz_finish
