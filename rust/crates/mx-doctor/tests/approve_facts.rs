//! The workflow facts of a profile that sets `APPROVE_RUNS=1` (issue 333), in the Repository section.
//!
//! `maintainer-merge approve-runs` approves a first-time contributor's workflow runs only while three facts of
//! the base branch hold: no workflow file names `pull_request_target` or `workflow_run`, every workflow file
//! has a top-level `permissions:` block, and the default workflow token is read-only. The doctor reads the
//! same three facts of main once and reports each. A fact that fails or cannot be read is a warning, because
//! the verb refuses and nothing breaks. An ok line appears only for a fact read in every file it covers.

mod common;

use common::*;
use mx_doctor::github;

const RAW: &str = "Accept: application/vnd.github.raw+json";
const WF_OK: &str = "name: ci\non:\n  pull_request:\npermissions:\n  contents: read\njobs:\n  a:\n    permissions:\n      contents: read\n";
const TOKEN_READ: &str =
    r#"{"default_workflow_permissions":"read","can_approve_pull_request_reviews":false}"#;
const LISTING: &str = "repos/o/r/contents/.github/workflows?ref=main";
const TOKEN: &str = "repos/o/r/actions/permissions/workflow";

const OK_TRIGGER: &str = "approve-runs: no workflow file on main of o/r names pull_request_target or workflow_run (2 read)";
const OK_PERMISSIONS: &str =
    "approve-runs: every workflow file on main of o/r has a top-level permissions: block (2 read)";
const OK_TOKEN: &str = "approve-runs: the default workflow token of o/r is read-only";
const FIX_TRIGGER: &str =
    "remove that trigger from the workflow; the verb stays refused while one workflow names it";
const FIX_PERMISSIONS: &str = "add a top-level permissions: block to that workflow";
const FIX_TOKEN: &str =
    "set the default workflow permissions of o/r to read (Settings, Actions, General)";

fn trigger_msg(file: &str, word: &str) -> String {
    format!(
        "approve-runs: .github/workflows/{file} on main names {word}, so the verb refuses every pull request"
    )
}

fn permissions_msg(file: &str) -> String {
    format!(
        "approve-runs: .github/workflows/{file} on main has no top-level permissions: block, so the verb refuses every pull request"
    )
}

fn unread_msg(what: &str) -> String {
    format!("approve-runs: could not read {what}, so whether the verb can approve a run is unknown")
}

fn token_unread() -> String {
    unread_msg("the default workflow token of o/r (actions/permissions/workflow)")
}

fn path(file: &str) -> String {
    format!("repos/o/r/contents/.github/workflows/{file}?ref=main")
}

/// A listing as GitHub prints it: `name` or `name:type`.
fn listing(entries: &[&str]) -> String {
    let rows: Vec<serde_json::Value> = entries
        .iter()
        .map(|entry| {
            let (name, kind) = entry.split_once(':').unwrap_or((entry, "file"));
            serde_json::json!({"name": name, "path": format!(".github/workflows/{name}"), "type": kind})
        })
        .collect();
    serde_json::Value::Array(rows).to_string()
}

/// A profile that sets `APPROVE_RUNS=1` and a repository of two healthy workflows and a read-only token.
/// `README.md` is listed and has no answer, so a read of it would panic the fake.
fn ready() -> Rig {
    let rig = Rig::new(&[("REPO_SLUG", "o/r"), ("REPO_PATH", ""), ("APPROVE_RUNS", "1")]);
    rig.proc.have("gh", "/bin/gh");
    // main's runs cannot be read: one more warning, which no test here looks at
    rig.proc.on(
        &[
            "gh",
            "run",
            "list",
            "--repo",
            "o/r",
            "--branch",
            "main",
            "--event",
            "push",
            "--limit",
            "40",
            "--json",
            "workflowName,status,conclusion,createdAt,url",
        ],
        1,
        "",
    );
    rig.proc.on(&["gh", "api", LISTING], 0, &listing(&["ci.yml", "docs.yaml", "README.md"]));
    workflow(&rig, "ci.yml", 0, WF_OK);
    workflow(&rig, "docs.yaml", 0, WF_OK);
    rig.proc.on(&["gh", "api", TOKEN], 0, TOKEN_READ);
    rig
}

fn workflow(rig: &Rig, file: &str, code: i32, body: &str) {
    rig.proc.on(&["gh", "api", "-H", RAW, &path(file)], code, body);
}

fn run(rig: &Rig) -> mx_doctor::ctx::Out<'static> {
    let mut o = out();
    github::repository(&rig.ctx(), &mut o).unwrap();
    o
}

fn lacks(o: &mx_doctor::ctx::Out<'_>, fragment: &str) -> bool {
    !dump(&o.report).contains(fragment)
}

// --- the three facts hold -------------------------------------------------------------------

#[test]
fn three_ok_lines_follow_when_every_workflow_and_the_token_pass() {
    let rig = ready();
    let o = run(&rig);
    assert!(has_ok(&o.report, OK_TRIGGER), "{}", dump(&o.report));
    assert!(has_ok(&o.report, OK_PERMISSIONS), "{}", dump(&o.report));
    assert!(has_ok(&o.report, OK_TOKEN), "{}", dump(&o.report));
}

#[test]
fn gh_is_asked_for_the_listing_of_main_each_workflow_in_name_order_and_then_the_token() {
    let rig = ready();
    rig.proc.on(
        &["gh", "api", LISTING],
        0,
        &listing(&["z.yml", "docs.yaml", "README.md", "A.YML"]),
    );
    workflow(&rig, "A.YML", 0, WF_OK);
    workflow(&rig, "docs.yaml", 0, WF_OK);
    workflow(&rig, "z.yml", 0, WF_OK);
    let _ = run(&rig);
    let calls: Vec<String> =
        rig.proc.tool_calls().into_iter().filter(|call| call.starts_with("gh api")).collect();
    assert_eq!(
        calls,
        [
            format!("gh api {LISTING}"),
            format!("gh api -H {RAW} {}", path("A.YML")),
            format!("gh api -H {RAW} {}", path("docs.yaml")),
            format!("gh api -H {RAW} {}", path("z.yml")),
            format!("gh api {TOKEN}"),
        ]
    );
}

#[test]
fn a_profile_that_does_not_set_approve_runs_prints_nothing_and_asks_gh_nothing() {
    for value in [None, Some("0"), Some(""), Some("2"), Some("true")] {
        let mut pairs = vec![("REPO_SLUG", "o/r"), ("REPO_PATH", "")];
        if let Some(value) = value {
            pairs.push(("APPROVE_RUNS", value));
        }
        let rig = Rig::new(&pairs);
        rig.proc.have("gh", "/bin/gh");
        rig.proc.allow_unscripted();
        let o = run(&rig);
        assert!(lacks(&o, "approve-runs"), "{value:?}: {}", dump(&o.report));
        let calls = rig.proc.tool_calls().join("\n");
        assert!(!calls.contains("contents"), "{value:?}: {calls}");
        assert!(!calls.contains("permissions"), "{value:?}: {calls}");
    }
}

#[test]
fn a_profile_with_no_slug_skips_the_facts_without_asking_gh() {
    let rig = Rig::new(&[("REPO_PATH", ""), ("APPROVE_RUNS", "1")]);
    rig.proc.have("gh", "/bin/gh");
    let o = run(&rig);
    assert!(lacks(&o, "approve-runs"));
    assert!(rig.proc.tool_calls().is_empty(), "{:?}", rig.proc.tool_calls());
}

#[test]
fn a_host_without_gh_skips_the_facts() {
    let rig = Rig::new(&[("REPO_SLUG", "o/r"), ("REPO_PATH", ""), ("APPROVE_RUNS", "1")]);
    rig.proc.lack("gh");
    let o = run(&rig);
    assert!(lacks(&o, "approve-runs"));
    assert!(rig.proc.tool_calls().is_empty());
}

// --- a workflow names a trigger ---------------------------------------------------------------

#[test]
fn pull_request_target_is_a_warning_naming_the_file_and_the_permissions_fact_is_not_claimed() {
    let rig = ready();
    workflow(&rig, "docs.yaml", 0, "name: x\non:\n  pull_request_target:\npermissions: {}\n");
    let o = run(&rig);
    assert!(
        has_warn(&o.report, &trigger_msg("docs.yaml", "pull_request_target"), FIX_TRIGGER),
        "{}",
        dump(&o.report)
    );
    assert!(has_ok(&o.report, OK_TOKEN));
    assert!(lacks(&o, "no workflow file on main"));
    assert!(lacks(&o, "has a top-level permissions: block"));
}

#[test]
fn workflow_run_anywhere_in_a_workflow_a_comment_too_is_a_warning() {
    let rig = ready();
    workflow(
        &rig,
        "ci.yml",
        0,
        "name: x\non: push\n# runs after workflow_run of another\npermissions: {}\n",
    );
    let o = run(&rig);
    assert!(
        has_warn(&o.report, &trigger_msg("ci.yml", "workflow_run"), FIX_TRIGGER),
        "{}",
        dump(&o.report)
    );
    assert!(lacks(&o, "no workflow file on main"));
}

#[test]
fn a_trigger_spelt_in_another_letter_case_is_a_warning() {
    let rig = ready();
    workflow(&rig, "ci.yml", 0, "on:\n  Pull_Request_Target:\npermissions: {}\n");
    let o = run(&rig);
    assert!(has_warn(&o.report, &trigger_msg("ci.yml", "pull_request_target"), FIX_TRIGGER));
}

#[test]
fn pull_request_target_is_named_before_workflow_run_when_a_file_holds_both() {
    let rig = ready();
    workflow(&rig, "ci.yml", 0, "workflow_run\npull_request_target\npermissions: {}\n");
    let o = run(&rig);
    assert!(has_warn(&o.report, &trigger_msg("ci.yml", "pull_request_target"), FIX_TRIGGER));
}

#[test]
fn every_faulty_workflow_gets_its_own_warning_not_only_the_first() {
    let rig = ready();
    workflow(&rig, "ci.yml", 0, "on:\n  workflow_run:\npermissions: {}\n");
    workflow(&rig, "docs.yaml", 0, "name: x\non: push\n");
    let o = run(&rig);
    assert!(has_warn(&o.report, &trigger_msg("ci.yml", "workflow_run"), FIX_TRIGGER));
    assert!(has_warn(&o.report, &permissions_msg("docs.yaml"), FIX_PERMISSIONS));
    assert!(has_ok(&o.report, OK_TOKEN));
}

// --- a workflow has no permissions block -----------------------------------------------------------

#[test]
fn a_workflow_with_no_permissions_block_is_a_warning_and_the_trigger_fact_is_still_ok() {
    let rig = ready();
    workflow(&rig, "ci.yml", 0, "name: ci\non: push\njobs:\n  a:\n    runs-on: x\n");
    let o = run(&rig);
    assert!(
        has_warn(&o.report, &permissions_msg("ci.yml"), FIX_PERMISSIONS),
        "{}",
        dump(&o.report)
    );
    assert!(has_ok(&o.report, OK_TRIGGER));
    assert!(has_ok(&o.report, OK_TOKEN));
    assert!(lacks(&o, "has a top-level permissions: block"));
}

#[test]
fn a_permissions_block_inside_a_job_is_no_top_level_block() {
    let rig = ready();
    workflow(
        &rig,
        "docs.yaml",
        0,
        "on: push\njobs:\n  a:\n    permissions:\n      contents: read\n",
    );
    let o = run(&rig);
    assert!(has_warn(&o.report, &permissions_msg("docs.yaml"), FIX_PERMISSIONS));
}

#[test]
fn an_empty_workflow_file_has_no_permissions_block() {
    let rig = ready();
    workflow(&rig, "ci.yml", 0, "");
    let o = run(&rig);
    assert!(has_warn(&o.report, &permissions_msg("ci.yml"), FIX_PERMISSIONS));
    assert!(lacks(&o, "has a top-level permissions: block"));
}

// --- the default token ------------------------------------------------------------------------------

#[test]
fn a_write_default_token_is_a_warning_and_the_workflow_facts_are_still_reported() {
    let rig = ready();
    rig.proc.on(&["gh", "api", TOKEN], 0, r#"{"default_workflow_permissions":"write"}"#);
    let o = run(&rig);
    assert!(
        has_warn(
            &o.report,
            "approve-runs: the default workflow token of o/r is write, so the verb refuses every pull request",
            FIX_TOKEN
        ),
        "{}",
        dump(&o.report)
    );
    assert!(has_ok(&o.report, OK_TRIGGER));
    assert!(has_ok(&o.report, OK_PERMISSIONS));
    assert!(lacks(&o, "is read-only"));
}

#[test]
fn a_token_answer_that_is_not_read_or_write_is_unknown() {
    let fix = format!("gh api {TOKEN}");
    for (code, body) in [
        (1, ""),
        (0, "not json"),
        (0, ""),
        (0, r#"{"default_workflow_permissions":"Read"}"#),
        (0, r#"{"default_workflow_permissions":null}"#),
        (0, r#"{"message":"Not Found"}"#),
        (0, "[]"),
    ] {
        let rig = ready();
        rig.proc.on(&["gh", "api", TOKEN], code, body);
        let o = run(&rig);
        assert!(has_warn(&o.report, &token_unread(), &fix), "{code} {body:?}: {}", dump(&o.report));
        assert!(lacks(&o, "is read-only"), "{code} {body:?}");
    }
}

// --- the listing of workflow files ---------------------------------------------------------------------

const LIST_WHAT: &str = "the list of workflow files of o/r on main (.github/workflows)";
const NONE_WHAT: &str = "a workflow file in .github/workflows on main of o/r (it lists none)";

fn assert_listing_unknown(rig: &Rig, what: &str) {
    let o = run(rig);
    let fix = format!("gh api {LISTING}");
    assert!(has_warn(&o.report, &unread_msg(what), &fix), "{}", dump(&o.report));
    assert!(has_ok(&o.report, OK_TOKEN), "the token is read whatever the listing says");
    assert!(lacks(&o, "no workflow file on main"));
    assert!(lacks(&o, "has a top-level permissions: block"));
    let files: Vec<String> =
        rig.proc.tool_calls().into_iter().filter(|call| call.contains("workflows/")).collect();
    assert!(files.is_empty(), "no workflow is read: {files:?}");
}

#[test]
fn a_listing_that_cannot_be_read_is_a_warning_and_no_file_is_read() {
    for (code, body) in
        [(1, ""), (0, "not json"), (0, r#"{"message":"Not Found"}"#), (0, "null"), (0, "[1]")]
    {
        let rig = ready();
        rig.proc.on(&["gh", "api", LISTING], code, body);
        assert_listing_unknown(&rig, LIST_WHAT);
    }
}

#[test]
fn a_repository_with_no_workflow_file_is_unknown_never_ok() {
    for entries in [&[][..], &["README.md", "notes"][..]] {
        let rig = ready();
        rig.proc.on(&["gh", "api", LISTING], 0, &listing(entries));
        assert_listing_unknown(&rig, NONE_WHAT);
    }
}

#[test]
fn a_workflow_entry_that_is_not_a_plain_file_is_named_and_no_file_is_read() {
    let rig = ready();
    rig.proc.on(&["gh", "api", LISTING], 0, &listing(&["ci.yml", "docs.yaml:symlink"]));
    assert_listing_unknown(
        &rig,
        ".github/workflows/docs.yaml on main (its type is symlink, not file)",
    );
}

#[test]
fn an_odd_workflow_name_is_named_escaped_and_no_file_is_read() {
    let rig = ready();
    rig.proc.on(&["gh", "api", LISTING], 0, &listing(&["x\ny.yml"]));
    assert_listing_unknown(
        &rig,
        ".github/workflows/x\\x0ay.yml on main (its name is not a plain file name)",
    );
}

#[test]
fn an_entry_that_is_no_yml_or_yaml_file_is_not_judged() {
    let rig = ready();
    rig.proc.on(
        &["gh", "api", LISTING],
        0,
        &listing(&["ci.yml", "weird name.md:symlink", "docs.yaml", "README.md:dir"]),
    );
    let o = run(&rig);
    assert!(has_ok(&o.report, OK_TRIGGER), "{}", dump(&o.report));
    assert!(has_ok(&o.report, OK_PERMISSIONS));
}

#[test]
fn without_python_the_listing_and_the_token_are_unknown_as_in_the_bash_program() {
    let rig = ready();
    rig.proc.lack("python3");
    let o = run(&rig);
    let list_fix = format!("gh api {LISTING}");
    let token_fix = format!("gh api {TOKEN}");
    assert!(has_warn(&o.report, &unread_msg(LIST_WHAT), &list_fix), "{}", dump(&o.report));
    assert!(has_warn(&o.report, &token_unread(), &token_fix));
    assert!(lacks(&o, "no workflow file on main"));
    assert!(lacks(&o, "is read-only"));
}

// --- a workflow file cannot be read ---------------------------------------------------------------------

#[test]
fn a_file_that_cannot_be_read_is_a_warning_the_other_files_are_read_and_no_ok_line_is_claimed() {
    let rig = ready();
    workflow(&rig, "ci.yml", 1, "");
    let o = run(&rig);
    let fix = format!("gh api {}", path("ci.yml"));
    assert!(
        has_warn(&o.report, &unread_msg(".github/workflows/ci.yml on main"), &fix),
        "{}",
        dump(&o.report)
    );
    assert!(has_ok(&o.report, OK_TOKEN));
    assert!(lacks(&o, "no workflow file on main"));
    assert!(lacks(&o, "has a top-level permissions: block"));
    let docs = rig.proc.tool_calls().into_iter().filter(|call| call.contains("docs.yaml")).count();
    assert_eq!(docs, 1, "docs.yaml is still read");
}
