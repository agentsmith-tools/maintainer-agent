//! The Spend section (magent#358): what the doctor asks `scripts/cost-guard.py` and how it
//! turns the answer into findings. The arithmetic is the script's and is tested there; this
//! file tests that the doctor asks, reads what comes back and fails when it cannot.

mod common;

use common::*;
use mx_doctor::spend::spend;

const GUARD: &str = "/home/u/.local/share/maintainer/scripts/cost-guard.py";
const STATE: &str = "/home/u/.local/state/magent-maint";

/// The ten keys, in the order the doctor passes them, as the profile and the defaults hold them.
const KEYS: [(&str, &str); 10] = [
    ("COST_RUN_MAX_USD", "30.82"),
    ("COST_DAY_MAX_USD", "47.01"),
    ("COST_MONTH_MAX_USD", "466.27"),
    ("COST_RUN_FLOOR_USD", "3"),
    ("COST_RUN_MIN_RUNS", "5"),
    ("COST_RUN_P95_FACTOR", "2"),
    ("COST_HISTORY_DAYS", "30"),
    ("COST_SUGGEST_FACTOR", "1.5"),
    ("COST_ALERT_PERCENT", "80"),
    ("COST_SETTLE_HOURS", "4"),
];

fn rig_with(extra: &[(&str, &str)]) -> Rig {
    let mut pairs: Vec<(&str, &str)> = KEYS.to_vec();
    pairs.push(("STATE_DIR", STATE));
    pairs.extend_from_slice(extra);
    let rig = Rig::new(&pairs);
    rig.host.file(GUARD, b"# the guard\n", false, 0);
    rig
}

fn guard_argv(backend: &str) -> Vec<String> {
    let mut argv: Vec<String> = [
        "python3",
        GUARD,
        "doctor",
        "magent",
        "--backend",
        backend,
        "--state-dir",
        STATE,
        "--now",
        &NOW.to_string(),
    ]
    .iter()
    .map(|word| (*word).to_string())
    .collect();
    argv.extend(KEYS.iter().map(|(key, value)| format!("{key}={value}")));
    argv
}

fn script(rig: &Rig, backend: &str, code: i32, stdout: &str) {
    let argv = guard_argv(backend);
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    rig.proc.on(&words, code, stdout);
}

fn run(rig: &Rig) -> Vec<String> {
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    lines(&o.report)
}

#[test]
fn the_section_opens_with_its_heading_and_a_script_that_is_not_installed_fails_without_python() {
    let rig = Rig::new(&[("STATE_DIR", STATE)]);
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    let text = lines(&o.report);
    // A heading prints a blank line before it.
    assert_eq!(text[..2], ["", "Spend"], "{text:?}");
    assert!(has_fail(
        &o.report,
        "scripts/cost-guard.py is not installed, so no model task can start",
        "./install.sh"
    ));
    assert_eq!(o.report.counts(), (0, 0, 1));
    assert!(rig.proc.argvs().is_empty(), "python was started without a script to run");
}

#[test]
fn a_profile_with_no_state_directory_fails_because_its_spend_cannot_be_counted() {
    let rig = Rig::new(&[]);
    rig.host.file(GUARD, b"# the guard\n", false, 0);
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_fail(
        &o.report,
        "the profile names no STATE_DIR, so its spend cannot be counted",
        "set it in profiles/magent/profile.env"
    ));
    assert_eq!(o.report.counts(), (0, 0, 1));
    assert!(rig.proc.argvs().is_empty());
    // Set but empty is the same as unset.
    let rig = Rig::new(&[("STATE_DIR", "")]);
    rig.host.file(GUARD, b"# the guard\n", false, 0);
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert_eq!(o.report.counts(), (0, 0, 1));
}

#[test]
fn the_guard_is_asked_once_with_the_profile_the_backend_the_state_directory_the_clock_and_the_keys()
{
    let rig = rig_with(&[]);
    script(&rig, "claude", 0, "ok\tfine\t\n");
    run(&rig);
    let spec = rig.proc.specs();
    assert_eq!(spec.len(), 1);
    assert_eq!(spec[0].argv.as_slice(), guard_argv("claude").as_slice());
}

#[test]
fn the_backend_the_profile_names_is_the_one_passed() {
    let rig = rig_with(&[("BACKEND", "codex")]);
    script(&rig, "codex", 0, "ok\tfine\t\n");
    run(&rig);
    assert_eq!(rig.proc.specs()[0].argv.as_slice(), guard_argv("codex").as_slice());
}

#[test]
fn a_key_the_profile_leaves_out_goes_as_an_empty_word() {
    let mut pairs: Vec<(&str, &str)> =
        KEYS.iter().copied().filter(|(key, _)| *key != "COST_DAY_MAX_USD").collect();
    pairs.push(("STATE_DIR", STATE));
    let rig = Rig::new(&pairs);
    rig.host.file(GUARD, b"x", false, 0);
    rig.proc.allow_unscripted();
    run(&rig);
    let argv = rig.proc.specs()[0].argv.as_slice().to_vec();
    assert!(argv.contains(&"COST_DAY_MAX_USD=".to_string()), "{argv:?}");
}

#[test]
fn each_line_of_the_answer_becomes_the_finding_of_its_level() {
    let rig = rig_with(&[]);
    script(
        &rig,
        "claude",
        0,
        "ok\tbilling is per token\t\nwarn\t3 runs have no usage record\trun the tasks again\nfail\tCOST_DAY_MAX_USD is not set\tset COST_DAY_MAX_USD=47.01 in profile.env\n",
    );
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_ok(&o.report, "billing is per token"));
    assert!(has_warn(&o.report, "3 runs have no usage record", "run the tasks again"));
    assert!(has_fail(
        &o.report,
        "COST_DAY_MAX_USD is not set",
        "set COST_DAY_MAX_USD=47.01 in profile.env"
    ));
    assert_eq!(o.report.counts(), (1, 1, 1));
}

#[test]
fn the_fields_are_split_as_the_shells_read_splits_a_tab_separated_line() {
    let rig = rig_with(&[]);
    // A trailing tab adds no field, a run of tabs is one separator, and the fix keeps its own spaces and any later tab.
    script(&rig, "claude", 0, "warn\ta\t\nwarn\t\tb\tc  d\te\nfail\tf\n");
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_warn(&o.report, "a", ""));
    assert!(has_warn(&o.report, "b", "c  d\te"));
    assert!(has_fail(&o.report, "f", ""));
}

#[test]
fn a_level_the_doctor_does_not_know_and_an_empty_answer_both_fail() {
    let rig = rig_with(&[]);
    script(&rig, "claude", 0, "maybe\tx\ty\n");
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_fail(
        &o.report,
        "the spend check answered 'maybe', which this doctor does not know",
        "reinstall with ./install.sh so scripts/cost-guard.py matches this doctor"
    ));
    // Nothing printed is one empty line to the shell's read, and an empty level is unknown.
    let rig = rig_with(&[]);
    script(&rig, "claude", 0, "");
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_fail(
        &o.report,
        "the spend check answered '', which this doctor does not know",
        "reinstall with ./install.sh so scripts/cost-guard.py matches this doctor"
    ));
    assert_eq!(o.report.counts(), (0, 0, 1));
}

#[test]
fn a_guard_that_exits_non_zero_is_a_failure_that_names_its_status_and_first_line() {
    let rig = rig_with(&[]);
    script(&rig, "claude", 5, "");
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_fail(
        &o.report,
        "the spend check could not run (exit 5)",
        "no model task starts until it can; fix what it names"
    ));
    let rig = rig_with(&[]);
    let argv = guard_argv("claude");
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    rig.proc.on_err(&words, 2, "", "cost-guard: no STATE_DIR\nsecond line\n");
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_fail(
        &o.report,
        "the spend check could not run (exit 2): cost-guard: no STATE_DIR",
        "no model task starts until it can; fix what it names"
    ));
    assert_eq!(o.report.counts(), (0, 0, 1));
}

/// A Python that dies on an uncaught exception exits 1, and says so on stderr: the status the
/// guard is most likely to leave behind when it is broken, so it must read as a failure too.
#[test]
fn a_guard_that_crashes_with_status_one_is_a_failure_and_never_read_as_an_answer() {
    let rig = rig_with(&[]);
    let argv = guard_argv("claude");
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    rig.proc.on_err(&words, 1, "", "Traceback (most recent call last):\nValueError: x\n");
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_fail(
        &o.report,
        "the spend check could not run (exit 1): Traceback (most recent call last):",
        "no model task starts until it can; fix what it names"
    ));
    assert_eq!(o.report.counts(), (0, 0, 1));
}

#[test]
fn a_host_with_no_python_fails_with_the_shells_status_for_a_missing_command() {
    let rig = rig_with(&[]);
    let argv = guard_argv("claude");
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    rig.proc.missing(&words);
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_fail(
        &o.report,
        "the spend check could not run (exit 127): python3: command not found",
        "no model task starts until it can; fix what it names"
    ));
}

#[test]
fn a_guard_that_runs_out_of_time_fails_with_the_timeout_status() {
    let rig = rig_with(&[]);
    let argv = guard_argv("claude");
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    rig.proc.timed_out(&words);
    let mut o = out();
    spend(&rig.ctx(), &mut o);
    assert!(has_fail(
        &o.report,
        "the spend check could not run (exit 124)",
        "no model task starts until it can; fix what it names"
    ));
}

#[test]
fn a_run_with_nothing_wrong_prints_the_heading_then_the_findings_in_the_guards_order() {
    let text = run(&rig_with_script("ok\tfirst\t\nok\tsecond\t\n"));
    assert_eq!(text.len(), 4, "{text:?}");
    assert_eq!(text[1], "Spend");
    assert!(text[2].contains("first") && text[3].contains("second"), "{text:?}");
}

fn rig_with_script(answer: &str) -> Rig {
    let rig = rig_with(&[]);
    script(&rig, "claude", 0, answer);
    rig
}
