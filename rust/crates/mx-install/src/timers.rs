//! The timers of a checkout, one per task of every profile (magent#361).
//!
//! A profile lists its tasks in `TASKS` and, for each one, when it fires in
//! `ONCALENDAR_<task>`: one or more systemd `OnCalendar` specs separated by semicolons.
//! `install.sh` writes a timer per task from those lines and removes the timer of a task
//! the profile no longer lists, so a profile's schedule and its units cannot disagree.
//!
//! The bash sources each `profile.env` in a subshell that has `set -u` and `pipefail` and
//! prints one `task TAB specs` line per task; this module runs the same script through the
//! `Proc` port ([`ROWS_SCRIPT`]) and reads the lines the way `read -r` with a tab for `IFS`
//! reads them ([`parse_rows`]). A task name that is not a shell identifier comes back with
//! the specs `!`, which the bash (and so this port) reads as a refusal.

use crate::refusal::Refusal;
use crate::util::{cat, os};
use std::ffi::{OsStr, OsString};

/// What the subshell of `timer_rows` in `install.sh` does for one profile: source the file,
/// then print `task TAB specs` for every word of `TASKS` (or `task TAB !` when the word is
/// not made of letters, digits and underscores). `$1` is the path of the file.
pub const ROWS_SCRIPT: &str = "set -u; set -o pipefail; . \"$1\" >/dev/null 2>&1; \
for t in ${TASKS:-}; do \
case \"$t\" in *[!A-Za-z0-9_]*) printf '%s\\t!\\n' \"$t\"; continue ;; esac; \
v=\"ONCALENDAR_$t\"; printf '%s\\t%s\\n' \"$t\" \"${!v:-}\"; \
done";

/// What the specs of a task read as when its name is not a name a timer can carry.
pub const BAD_NAME_MARK: &[u8] = b"!";

/// One task of one profile and the specs its profile gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimerRow {
    pub profile: OsString,
    pub task: Vec<u8>,
    /// `ONCALENDAR_<task>` as the profile sets it: empty when it sets nothing, and `!` for
    /// a task name that cannot be a timer's.
    pub specs: Vec<u8>,
}

impl TimerRow {
    /// `maintainer@<profile>-<task>.timer`.
    #[must_use]
    pub fn unit_name(&self) -> Vec<u8> {
        cat(&[b"maintainer@", crate::util::raw(&self.profile), b"-", &self.task, b".timer"])
    }
}

/// `IFS=$'\t' read -r _p _t _specs` over one line: tabs are blanks of `IFS`, so runs of
/// them separate the fields, leading ones go, and the last variable takes the rest of the
/// line without the tabs at its end.
fn read_three(line: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    fn skip_tabs(text: &[u8]) -> &[u8] {
        let start = text.iter().position(|b| *b != b'\t').unwrap_or(text.len());
        &text[start..]
    }
    fn field(text: &[u8]) -> (&[u8], &[u8]) {
        let end = text.iter().position(|b| *b == b'\t').unwrap_or(text.len());
        (&text[..end], &text[end..])
    }
    let rest = skip_tabs(line);
    let (first, rest) = field(rest);
    let rest = skip_tabs(rest);
    let (second, rest) = field(rest);
    let rest = skip_tabs(rest);
    let end = rest.iter().rposition(|b| *b != b'\t').map_or(0, |at| at + 1);
    (first.to_vec(), second.to_vec(), rest[..end].to_vec())
}

/// The rows of one profile, from what its subshell printed. The bash puts the profile in
/// front of every line (so a line a spec broke in two is two rows) and reads each with
/// `read -r`; a row with no profile is skipped.
#[must_use]
pub fn parse_rows(profile: &OsStr, printed: &[u8]) -> Vec<TimerRow> {
    // `$(...)` drops the newlines at the end, and an empty answer has no lines at all.
    let mut end = printed.len();
    while end > 0 && printed[end - 1] == b'\n' {
        end -= 1;
    }
    let printed = &printed[..end];
    if printed.is_empty() {
        return Vec::new();
    }
    let mut rows = Vec::new();
    for line in printed.split(|b| *b == b'\n') {
        let full = cat(&[crate::util::raw(profile), b"\t", line]);
        let (row_profile, task, specs) = read_three(&full);
        if row_profile.is_empty() {
            continue;
        }
        rows.push(TimerRow { profile: os(&row_profile), task, specs });
    }
    rows
}

/// The first row that stops the install, in the order of the rows: a task name that cannot
/// be a timer's, or a task with no schedule. Exit 64 in both cases, before anything is
/// written.
#[must_use]
pub fn first_refusal(rows: &[TimerRow]) -> Option<Refusal> {
    for row in rows {
        if row.specs == BAD_NAME_MARK {
            return Some(Refusal::TimerTaskName {
                profile: row.profile.clone(),
                task: os(&row.task),
            });
        }
        if split_specs(&row.specs).is_empty() {
            return Some(Refusal::TimerNoSchedule {
                profile: row.profile.clone(),
                task: os(&row.task),
            });
        }
    }
    None
}

/// Blanks as the shell's `[:space:]` class names them.
fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// The specs of one task, as `render_timer` splits them: at each semicolon, with the blanks
/// at both ends of every piece removed and empty pieces dropped.
#[must_use]
pub fn split_specs(specs: &[u8]) -> Vec<&[u8]> {
    specs
        .split(|b| *b == b';')
        .map(|piece| {
            let start = piece.iter().position(|b| !is_blank(*b)).unwrap_or(piece.len());
            let end = piece.iter().rposition(|b| !is_blank(*b)).map_or(start, |at| at + 1);
            &piece[start..end]
        })
        .filter(|piece| !piece.is_empty())
        .collect()
}

/// The text of one timer: a header that says where it came from, one `OnCalendar` line per
/// spec, and the fixed `Persistent`, `RandomizedDelaySec`, `Unit` and `[Install]` lines.
#[must_use]
pub fn render(profile: &OsStr, task: &[u8], specs: &[u8]) -> Vec<u8> {
    let p = crate::util::raw(profile);
    let mut out = cat(&[
        b"[Unit]\nDescription=maintainer: ",
        p,
        b" ",
        task,
        b" (timer)\n\n[Timer]\n",
        b"# Written by install.sh from ONCALENDAR_",
        task,
        b" in profiles/",
        p,
        b"/profile.env. Change it there:\n",
        b"# this file is rewritten on every install and removed when the profile stops listing the task.\n",
        b"#\n# More than one OnCalendar line is a retry slot. A run that cannot reach GitHub exits 75 having\n",
        b"# done nothing, and systemd does not retry a Type=oneshot unit, so the next slot is the retry.\n",
        b"# min_gate in run.sh skips a slot whose task ran less than MIN_HOURS_",
        task,
        b" ago, so a spare slot\n",
        b"# costs one \"skipped:\" line on a good day and runs for real after a failure.\n",
    ]);
    for spec in split_specs(specs) {
        out.extend_from_slice(&cat(&[b"OnCalendar=", spec, b"\n"]));
    }
    out.extend_from_slice(&cat(&[
        b"Persistent=true\nRandomizedDelaySec=300\nUnit=maintainer@",
        p,
        b"-",
        task,
        b".service\n\n[Install]\nWantedBy=timers.target\n",
    ]));
    out
}

/// A timer file that sits in the units directory, and what its name says about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingTimer {
    pub path: std::path::PathBuf,
    /// `maintainer@<profile>-<task>.timer`.
    pub name: OsString,
    /// The text before the last hyphen of the instance (all of it when there is none).
    pub profile: OsString,
    /// The text after the last hyphen of the instance (all of it when there is none).
    pub task: OsString,
    /// The checkout holds `profiles/<profile>/profile.env` and the profile is not `_template`:
    /// the timer is one this checkout is responsible for.
    pub ours: bool,
}

/// `${name#maintainer@}`, `${..%.timer}`, then the two halves around the last hyphen.
#[must_use]
pub fn split_instance(name: &OsStr) -> (OsString, OsString) {
    let text = crate::util::raw(name);
    let text = text.strip_prefix(b"maintainer@").unwrap_or(text);
    let text = text.strip_suffix(b".timer").unwrap_or(text);
    match text.iter().rposition(|b| *b == b'-') {
        Some(at) => (os(&text[..at]), os(&text[at + 1..])),
        None => (os(text), os(text)),
    }
}

/// The timers of the units directory that a checkout owns and no longer lists: the ones
/// whose profile it holds and whose name is not among the rows. A timer of a profile the
/// checkout does not hold belongs to somebody else and stays.
#[must_use]
pub fn stale<'a>(rows: &[TimerRow], existing: &'a [ExistingTimer]) -> Vec<&'a ExistingTimer> {
    let wanted: Vec<Vec<u8>> = rows.iter().map(TimerRow::unit_name).collect();
    existing
        .iter()
        .filter(|timer| {
            timer.ours && !wanted.iter().any(|name| name == crate::util::raw(&timer.name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_the_profile_the_task_and_the_specs_with_the_tabs_of_ifs_removed() {
        let rows =
            parse_rows(OsStr::new("sk"), b"review\t*-*-* 11:17:00;*-*-* 16:17:00\nissues\t\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].task, b"review");
        assert_eq!(rows[0].specs, b"*-*-* 11:17:00;*-*-* 16:17:00");
        assert_eq!(rows[1].task, b"issues");
        assert_eq!(rows[1].specs, b"", "an empty value is no schedule");
    }

    #[test]
    fn a_tab_inside_the_specs_stays_and_a_tab_at_the_end_goes() {
        let rows = parse_rows(OsStr::new("sk"), b"t\ta\tb\t\t\n");
        assert_eq!(rows[0].specs, b"a\tb");
    }

    #[test]
    fn a_newline_inside_the_specs_makes_a_second_row_named_by_its_second_half() {
        let rows = parse_rows(OsStr::new("sk"), b"t\ta\nb\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].task, b"b");
        assert_eq!(rows[1].specs, b"");
    }

    #[test]
    fn no_output_gives_no_rows_and_the_trailing_newlines_are_dropped() {
        assert!(parse_rows(OsStr::new("sk"), b"").is_empty());
        assert!(parse_rows(OsStr::new("sk"), b"\n\n").is_empty());
    }

    #[test]
    fn a_bad_task_name_is_refused_before_a_missing_schedule_of_a_later_row() {
        let rows = parse_rows(OsStr::new("sk"), b"a\t\nb-c\t!\n");
        assert_eq!(
            first_refusal(&rows),
            Some(Refusal::TimerNoSchedule { profile: "sk".into(), task: "a".into() }),
            "the first row that fails decides"
        );
        let rows = parse_rows(OsStr::new("sk"), b"b-c\t!\na\t\n");
        assert_eq!(
            first_refusal(&rows),
            Some(Refusal::TimerTaskName { profile: "sk".into(), task: "b-c".into() })
        );
        assert_eq!(first_refusal(&parse_rows(OsStr::new("sk"), b"a\t*-*-* 09:00:00\n")), None);
    }

    #[test]
    fn a_schedule_of_only_semicolons_and_blanks_is_a_missing_schedule() {
        for specs in [&b";"[..], b" ; ;", b"\t;\t"] {
            let mut printed = b"ci\t".to_vec();
            printed.extend_from_slice(specs);
            printed.push(b'\n');
            assert!(
                matches!(
                    first_refusal(&parse_rows(OsStr::new("sk"), &printed)),
                    Some(Refusal::TimerNoSchedule { .. })
                ),
                "specs {specs:?} were not refused"
            );
        }
    }

    #[test]
    fn the_specs_are_split_at_semicolons_trimmed_and_empty_pieces_dropped() {
        assert_eq!(
            split_specs(b" *-*-* 09:17:00 ;;\t*-*-* 10:17:00\n; "),
            vec![&b"*-*-* 09:17:00"[..], b"*-*-* 10:17:00"]
        );
        assert!(split_specs(b";").is_empty());
    }

    #[test]
    fn the_rendered_timer_has_one_on_calendar_line_per_spec_and_names_its_service() {
        let text = String::from_utf8(render(OsStr::new("my-repo"), b"review", b"a b;c d")).unwrap();
        assert!(
            text.starts_with("[Unit]\nDescription=maintainer: my-repo review (timer)\n\n[Timer]\n")
        );
        assert!(text.contains("OnCalendar=a b\nOnCalendar=c d\nPersistent=true\n"));
        assert!(text.ends_with(
            "Unit=maintainer@my-repo-review.service\n\n[Install]\nWantedBy=timers.target\n"
        ));
    }

    #[test]
    fn an_instance_is_split_at_its_last_hyphen_and_a_name_without_one_is_both_halves() {
        let (profile, task) = split_instance(OsStr::new("maintainer@my-repo-review.timer"));
        assert_eq!((profile, task), (OsString::from("my-repo"), OsString::from("review")));
        let (profile, task) = split_instance(OsStr::new("maintainer@solo.timer"));
        assert_eq!((profile, task), (OsString::from("solo"), OsString::from("solo")));
    }

    #[test]
    fn only_a_timer_the_checkout_owns_and_no_longer_lists_is_stale() {
        let rows = parse_rows(OsStr::new("sk"), b"review\tx\n");
        let timer = |name: &str, ours: bool| {
            let (profile, task) = split_instance(OsStr::new(name));
            ExistingTimer { path: name.into(), name: name.into(), profile, task, ours }
        };
        let existing = vec![
            timer("maintainer@sk-review.timer", true),
            timer("maintainer@sk-old.timer", true),
            timer("maintainer@else-old.timer", false),
        ];
        let names: Vec<_> = stale(&rows, &existing).iter().map(|t| t.name.clone()).collect();
        assert_eq!(names, vec![OsString::from("maintainer@sk-old.timer")]);
    }
}
