//! Behaviour of `verify-workflows` and of `merge` with the receipt it writes (issue 330), with the `gh`
//! port and the network faked. The table is `tests/fixtures/workflow_cases.json`, which
//! `tests/characterization/gate-verify-workflows.sh` also reads against the bash gate, so the two
//! implementations answer the same rows with the same exit code and the same first line.

use crate::StampSource;
use crate::deps::{ActionRepo, GitObject, Net, NetFailure, TagRef};
use crate::testkit::{HEAD, World, dependency, key, observed, pr};
use crate::{
    Action, CommitId, Exit, GateDecision, GhCall, GhFailure, HelperCall, LeaseAnswer, Sha40,
    WorkflowRefusal,
};
use mx_ports::{Fs, Script};
use mx_receipt::{Receipt, WorkflowFacts};
use mx_suite::{CoverageRow, ProdGlobs, SuiteError, SuiteName};
use serde::Deserialize;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

// ----- the table ------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct Table {
    head: String,
    line_tail: Vec<String>,
    verify: Vec<VerifyRow>,
    merge: Vec<MergeRow>,
}

#[derive(Deserialize, Clone)]
struct TagRow {
    repo: String,
    tag: String,
    #[serde(rename = "ref", default)]
    found: String,
    #[serde(rename = "type", default)]
    object_type: String,
    #[serde(default)]
    sha: String,
    fail: Option<String>,
}

#[derive(Deserialize, Clone)]
struct ObjectRow {
    repo: String,
    sha: String,
    #[serde(rename = "type")]
    object_type: String,
    obj: String,
}

#[derive(Deserialize)]
struct Expect {
    rc: i32,
    #[serde(default)]
    receipt: bool,
    first: Option<String>,
    last: Option<String>,
}

#[derive(Deserialize)]
struct VerifyRow {
    id: String,
    title: String,
    #[serde(default)]
    files: Vec<serde_json::Value>,
    changed_files: Option<u64>,
    #[serde(default)]
    tags: Vec<TagRow>,
    #[serde(default)]
    tag_objects: Vec<ObjectRow>,
    pull_head: Option<String>,
    pull_head_again: Option<String>,
    #[serde(default)]
    files_fail: bool,
    files_raw: Option<String>,
    /// gh printed the whole list and still exited with this code. The adapter turns any non-zero exit
    /// into a failed read, so the port answers as for `files_fail`.
    #[serde(default)]
    files_exit: i32,
    expect: Expect,
}

#[derive(Deserialize)]
struct MergeRow {
    id: String,
    title: String,
    in_run: bool,
    kind: String,
    files: Vec<String>,
    #[serde(default)]
    covers: BTreeMap<String, Option<String>>,
    prod_globs: Option<String>,
    #[serde(default)]
    files_fail: bool,
    changed_files: Option<u64>,
    expect: Expect,
}

fn table() -> Table {
    serde_json::from_str(include_str!("../tests/fixtures/workflow_cases.json")).unwrap()
}

// ----- the fakes ------------------------------------------------------------------------------------

/// The tags and tag objects of a row, asked for by repository and name. A call the row did not plan
/// panics, as the characterization stub fails a case on an unplanned call.
struct TableNet {
    tags: Vec<TagRow>,
    objects: Vec<ObjectRow>,
    calls: RefCell<Vec<String>>,
}

impl TableNet {
    fn new(tags: &[TagRow], objects: &[ObjectRow]) -> Self {
        Self { tags: tags.to_vec(), objects: objects.to_vec(), calls: RefCell::new(Vec::new()) }
    }

    fn none() -> Self {
        Self::new(&[], &[])
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl Net for TableNet {
    fn branch_ref(&self, _: &ActionRepo, branch: &str) -> Result<String, NetFailure> {
        panic!("verify-workflows asked for a branch: {branch}")
    }

    fn compare_status(&self, _: &ActionRepo, base: &str, _: &str) -> Result<String, NetFailure> {
        panic!("verify-workflows compared against {base}")
    }

    fn tag_ref(&self, repo: &ActionRepo, tag: &str) -> Result<TagRef, NetFailure> {
        self.calls.borrow_mut().push(format!("tag {repo} {tag}"));
        let row = self
            .tags
            .iter()
            .find(|t| t.repo == repo.slug() && t.tag == tag)
            .unwrap_or_else(|| panic!("unplanned tag {repo} {tag}"));
        if let Some(output) = &row.fail {
            return Err(NetFailure { output: output.clone() });
        }
        Ok(TagRef {
            name: row.found.clone(),
            object_type: row.object_type.clone(),
            object_sha: row.sha.clone(),
        })
    }

    fn tag_object(&self, repo: &ActionRepo, sha: &str) -> Result<GitObject, NetFailure> {
        self.calls.borrow_mut().push(format!("object {repo} {sha}"));
        let row = self
            .objects
            .iter()
            .find(|o| o.repo == repo.slug() && o.sha == sha)
            .unwrap_or_else(|| panic!("unplanned tag object {repo} {sha}"));
        Ok(GitObject { object_type: row.object_type.clone(), sha: row.obj.clone() })
    }

    fn image_digest(&self, image: &str, _: &str) -> Result<String, NetFailure> {
        panic!("verify-workflows asked a registry about {image}")
    }

    fn pypi_release(&self, name: &str, _: &str, _: &[String]) -> Result<String, NetFailure> {
        panic!("verify-workflows asked PyPI about {name}")
    }

    fn merge_base(&self, slug: &str, _: &str, _: &CommitId) -> Result<String, NetFailure> {
        panic!("verify-workflows asked for a merge base of {slug}")
    }

    fn file_at(
        &self,
        slug: &str,
        _: &crate::deps::PlainPath,
        _: &CommitId,
    ) -> Result<Vec<u8>, NetFailure> {
        panic!("verify-workflows read a file of {slug}")
    }
}

/// What `gh api repos/o/r/pulls/7` prints, reduced to what the verbs read.
fn pull(head: &str, changed: u64) -> String {
    serde_json::json!({
        "number": 7, "state": "open", "changed_files": changed,
        "head": {"sha": head, "repo": {"full_name": "contrib/r"}},
        "base": {"repo": {"full_name": "o/r"}},
    })
    .to_string()
}

fn gh_failed() -> GhFailure {
    GhFailure { exit: 1, output: "gh: HTTP 502".into() }
}

const H: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";

fn sha() -> Sha40 {
    Sha40::parse(H, str::to_string).unwrap()
}

/// A world with no receipt for #7, GitHub answering as the row says.
fn verify_world(row: &VerifyRow, head: &str) -> World {
    let w = World::new();
    w.fs.remove(Path::new("/s/receipts/7.json")).unwrap();
    let changed = row.changed_files.unwrap_or(row.files.len() as u64);
    let first = row.pull_head.clone().unwrap_or_else(|| head.to_string());
    let again = row.pull_head_again.clone().unwrap_or_else(|| first.clone());
    w.gh.script_approve_pull(Script::sequence([
        Ok(pull(&first, changed)),
        Ok(pull(&again, changed)),
    ]));
    let files = if row.files_fail || row.files_exit != 0 {
        Err(gh_failed())
    } else if let Some(raw) = &row.files_raw {
        Ok(raw.clone())
    } else {
        Ok(serde_json::Value::Array(row.files.clone()).to_string())
    };
    w.gh.script_approve_files(Script::always(files));
    // Each workflow file whole at the head, in the order of the list, as the characterization stub
    // answers `contents/PATH?ref=SHA`.
    let heads: Vec<Result<String, GhFailure>> = row
        .files
        .iter()
        .filter_map(|f| {
            let content = f.get("content")?.as_str()?.to_string();
            let rc = f.get("content_rc").and_then(serde_json::Value::as_i64).unwrap_or(0);
            Some(if rc == 0 { Ok(content) } else { Err(gh_failed()) })
        })
        .collect();
    if !heads.is_empty() {
        w.gh.script_workflow_file(Script::sequence(heads));
    }
    w
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

fn last_line(text: &str) -> String {
    text.lines().last().unwrap_or("").to_string()
}

impl World {
    fn verify_workflows(&self, net: &dyn Net) -> Result<(), Exit> {
        self.gate().verify_workflows(&pr("7"), &sha(), net)
    }

    fn workflow_calls(&self) -> Vec<String> {
        self.gh
            .calls()
            .iter()
            .map(|c| match c {
                GhCall::ApprovePull(_) => "pull".to_string(),
                GhCall::ApproveFiles(_) => "files".to_string(),
                other => format!("{other:?}"),
            })
            .collect()
    }
}

// ----- the table, through the verb --------------------------------------------------------------

#[test]
fn every_verify_row_of_the_table_ends_as_the_bash_gate_ends_it() {
    let table = table();
    assert_eq!(table.head, H);
    assert!(table.verify.len() >= 100, "the table has {} verify rows", table.verify.len());
    let (mut failures, mut ran) = (Vec::new(), 0);
    for row in &table.verify {
        ran += 1;
        let w = verify_world(row, &table.head);
        let net = TableNet::new(&row.tags, &row.tag_objects);
        let done = w.verify_workflows(&net);
        let (rc, stderr) = match &done {
            Ok(()) => (0, String::new()),
            Err(exit) => (exit.code, exit.stderr.clone()),
        };
        let expect = &row.expect;
        let mut wrong = Vec::new();
        if rc != expect.rc {
            wrong.push(format!("exit {rc}, wanted {}", expect.rc));
        }
        if let Some(first) = &expect.first
            && first_line(&stderr) != first
        {
            wrong.push(format!("first line {:?}, wanted {first:?}", first_line(&stderr)));
        }
        if let Some(last) = &expect.last
            && last_line(&w.stdout()) != *last
        {
            wrong.push(format!("last line {:?}, wanted {last:?}", last_line(&w.stdout())));
        }
        let written = w.receipt_on_disk(7);
        if written.is_some() != expect.receipt {
            wrong.push(format!("receipt written: {}", written.is_some()));
        }
        if let Some(bytes) = written {
            let stored = mx_receipt::Stored::parse(&bytes).unwrap();
            let receipt = stored.check(&key(), "7", true).unwrap();
            if receipt.body().kind != mx_receipt::Kind::Workflow || receipt.head() != H {
                wrong.push(format!(
                    "the receipt is {:?} at {}",
                    receipt.body().kind,
                    receipt.head()
                ));
            }
        }
        if !wrong.is_empty() {
            failures.push(format!("{} ({}): {}", row.id, row.title, wrong.join("; ")));
        }
    }
    assert_eq!(ran, table.verify.len(), "every verify row ran");
    assert!(failures.is_empty(), "rows that end otherwise:\n{}", failures.join("\n"));
}

#[test]
fn a_line_refusal_names_the_line_through_esc_and_ends_with_the_two_lines_of_the_table() {
    let table = table();
    let row = table.verify.iter().find(|r| r.id == "F1").unwrap();
    let w = verify_world(row, &table.head);
    let exit = w.verify_workflows(&TableNet::none()).unwrap_err();
    let lines: Vec<&str> = exit.stderr.lines().collect();
    assert_eq!(lines.len(), 4, "{exit:?}");
    assert_eq!(lines[1], "    +  pull_request_target:");
    assert_eq!(lines[2..], table.line_tail.iter().map(String::as_str).collect::<Vec<_>>()[..]);
    assert_eq!(w.workflow_calls(), ["pull", "files"], "a refusal reads nothing after the files");
}

#[test]
fn a_changed_line_with_a_control_byte_is_shown_escaped() {
    let mut row = table().verify.into_iter().find(|r| r.id == "A1").unwrap();
    row.files[0]["patch"] =
        serde_json::Value::String("@@ -1,1 +1,2 @@\n name: ci\n+# \u{1b}[2Jcleared \\ x".into());
    let w = verify_world(&row, H);
    let exit = w.verify_workflows(&TableNet::none()).unwrap_err();
    assert_eq!(exit.code, 3);
    assert_eq!(exit.stderr.lines().nth(1), Some("    +# \\x1b[2Jcleared \\x5c x"));
}

#[test]
fn a_pin_bump_says_what_it_read_and_asks_github_for_the_tag_once() {
    let table = table();
    let row = table.verify.iter().find(|r| r.id == "A3").unwrap();
    let w = verify_world(row, &table.head);
    let net = TableNet::new(&row.tags, &row.tag_objects);
    w.verify_workflows(&net).unwrap();
    assert_eq!(
        w.stdout(),
        "  #7: head a1b2c3d4, changed files read: 1, workflow files: 1, changed workflow lines: 2, pins to check: 1\n  pin: actions/checkout v4.2.2 = aaaaaaaaaaaa (GitHub agrees)\n  workflow receipt recorded for #7 at a1b2c3d4 (2 changed line(s) in 1 workflow file(s), 1 pin(s) verified against their tags)\n"
    );
    assert_eq!(net.calls(), ["tag actions/checkout v4.2.2"]);
    assert_eq!(
        w.workflow_calls(),
        ["pull", "files", &format!("WorkflowFile(\".github/workflows/ci.yml\", \"{H}\")"), "pull"]
    );
    let bytes = w.receipt_on_disk(7).unwrap();
    let receipt = mx_receipt::Stored::parse(&bytes).unwrap().check(&key(), "7", true).unwrap();
    assert_eq!(
        receipt.body().proof,
        "workflow change of blank lines, whole-line comments and action pins only: 2 changed line(s) in .github/workflows/ci.yml; 1 action pin(s) verified against their tags"
    );
    assert_eq!(receipt.body().pins_verified, Some(1));
}

#[test]
fn an_annotated_tag_is_read_through_its_tag_object() {
    let table = table();
    let row = table.verify.iter().find(|r| r.id == "A5").unwrap();
    let w = verify_world(row, &table.head);
    let net = TableNet::new(&row.tags, &row.tag_objects);
    w.verify_workflows(&net).unwrap();
    assert_eq!(
        net.calls(),
        ["tag actions/checkout v4.2.2", &format!("object actions/checkout {}", "c".repeat(40))]
    );
}

#[test]
fn a_leased_pull_request_is_refused_before_github_is_asked() {
    let table = table();
    let row = table.verify.iter().find(|r| r.id == "A3").unwrap();
    let w = verify_world(row, &table.head);
    w.helper.script_lease(Script::always(Ok(LeaseAnswer::Held { output: "held by x".into() })));
    let exit = w.verify_workflows(&TableNet::none()).unwrap_err();
    assert_eq!(
        exit,
        Exit::from(&GateDecision::LeaseHeld {
            pr: pr("7"),
            action: Action::Verify,
            output: "held by x".into()
        })
    );
    assert!(w.gh.calls().is_empty());
    assert_eq!(w.helper.calls(), [HelperCall::LeaseCheck(pr("7"))]);
}

// ----- the table, through merge -----------------------------------------------------------------

fn workflow_receipt(head: &str) -> Receipt<mx_receipt::Signed> {
    let facts = WorkflowFacts {
        files: ".github/workflows/ci.yml".into(),
        changed_lines: 2,
        pins_verified: 1,
    };
    Receipt::workflow(7, head, &facts, &crate::testkit::FixedStamp.stamp()).sign(&key())
}

fn merge_world(row: &MergeRow) -> World {
    let mut w = World::new();
    w.cfg.in_run = row.in_run;
    w.cfg.prod_globs = Some(
        ProdGlobs::from_profile_value(
            row.prod_globs.as_deref().unwrap_or("crates/*/src/* .github/*"),
        )
        .unwrap(),
    );
    match row.kind.as_str() {
        "workflow" => w.receipt(&workflow_receipt(HEAD)),
        "observed" => w.receipt(&observed(7, HEAD, "rust", false)),
        "dependency" => w.receipt(&dependency(7, HEAD)),
        other => panic!("no receipt kind {other} in the table"),
    }
    let changed = row.changed_files.unwrap_or(row.files.len() as u64);
    w.gh.script_approve_pull(Script::always(Ok(pull(HEAD, changed))));
    let listing: Vec<serde_json::Value> = row
        .files
        .iter()
        .map(|p| serde_json::json!({"filename": p, "status": "modified", "patch": "@@ -1 +1 @@\n-a\n+b"}))
        .collect();
    w.gh.script_approve_files(Script::always(if row.files_fail {
        Err(gh_failed())
    } else {
        Ok(serde_json::Value::Array(listing).to_string())
    }));
    let rows: Vec<CoverageRow> = row
        .covers
        .iter()
        .map(|(path, suite)| CoverageRow {
            path: path.clone(),
            suite: suite.as_deref().map(|s| SuiteName::parse(s).unwrap()),
        })
        .collect();
    w.selector.script_map(Script::always(Ok(rows)));
    w
}

#[test]
fn every_merge_row_of_the_table_ends_as_the_bash_gate_ends_it() {
    let table = table();
    assert!(table.merge.len() >= 10, "the table has {} merge rows", table.merge.len());
    let mut failures = Vec::new();
    for row in &table.merge {
        let w = merge_world(row);
        let done = w.merge();
        let (rc, stderr) = match &done {
            Ok(()) => (0, String::new()),
            Err(exit) => (exit.code, exit.stderr.clone()),
        };
        let mut wrong = Vec::new();
        if rc != row.expect.rc {
            wrong.push(format!("exit {rc}, wanted {}: {stderr}", row.expect.rc));
        }
        if let Some(first) = &row.expect.first
            && first_line(&stderr) != first
        {
            wrong.push(format!("first line {:?}, wanted {first:?}", first_line(&stderr)));
        }
        let merged = w.gh.calls().iter().filter(|c| matches!(c, GhCall::Merge { .. })).count();
        if merged != usize::from(rc == 0) {
            wrong.push(format!("gh pr merge ran {merged} time(s)"));
        }
        if !wrong.is_empty() {
            failures.push(format!("{} ({}): {}", row.id, row.title, wrong.join("; ")));
        }
    }
    assert!(failures.is_empty(), "rows that end otherwise:\n{}", failures.join("\n"));
}

#[test]
fn a_workflow_receipt_says_what_it_is_when_it_is_spent() {
    let row = table().merge.into_iter().find(|r| r.id == "M1").unwrap();
    let w = merge_world(&row);
    w.merge().unwrap();
    assert!(w.stdout().starts_with(
        "  the receipt is a WORKFLOW receipt: every changed workflow line is blank, a comment\n     or an action pin checked against its tag\n"
    ));
}

#[test]
fn a_workflow_receipt_refuses_any_other_path_without_asking_the_suites() {
    // The coverage map is a static answer, not a run: a suite that covers the doc changes nothing.
    let row = table().merge.into_iter().find(|r| r.id == "M2").unwrap();
    let w = merge_world(&row);
    w.selector.script_map(Script::always(Err(SuiteError::NoSuiteDir)));
    let exit = w.merge().unwrap_err();
    assert_eq!(
        exit.stderr,
        "maintainer-merge: will not merge #7: docs/a.md is not a workflow file, and a workflow receipt proves only the workflow files.\n  No suite ran on it. Prove the pull request with `maintainer-merge verify`, or leave the merge to a maintainer.\n"
    );
    assert_eq!(exit.code, 3);
}

#[test]
fn an_observed_receipt_outside_a_run_never_reads_the_file_list() {
    let w = World::new();
    w.merge().unwrap();
    assert_eq!(w.calls_of("Approve"), 0);
}

#[test]
fn update_asks_the_same_question_of_a_workflow_receipt() {
    let row = table().merge.into_iter().find(|r| r.id == "M5").unwrap();
    let w = merge_world(&row);
    w.gh.script_update_facts(Script::always(Ok(crate::UpdateFacts {
        head: HEAD.into(),
        state: crate::MergeState::Behind,
        decision: "APPROVED".into(),
        author: "contrib".into(),
        cross_repository: false,
        maintainer_can_modify: true,
    })));
    w.gh.script_reviews(Script::always(Ok(vec![crate::Review {
        user: "testuser".into(),
        state: "APPROVED".into(),
        commit_id: Some(HEAD.into()),
    }])));
    let exit = w.update().unwrap_err();
    assert_eq!(exit.code, 3);
    assert_eq!(
        first_line(&exit.stderr),
        "maintainer-merge: will not update #7: it changes .github/workflows/ci.yml, a workflow file, and its receipt is 'observed', not 'workflow'."
    );
}

// ----- the typed refusals -----------------------------------------------------------------------

#[test]
fn every_refusal_prints_the_text_of_its_bash_line() {
    for (value, bash) in crate::workflows::samples() {
        assert_eq!(value.to_string(), bash, "{value:?}");
    }
}

#[test]
fn every_static_line_is_a_line_of_a_die_or_refuse3_in_the_bash_gate() {
    let texts: Vec<String> =
        crate::workflows::samples().into_iter().map(|(_, text)| text).collect();
    crate::anchor::check_static_lines(&texts);
}

#[test]
fn only_the_refusals_a_maintainer_reads_exit_3_and_every_die_exits_1() {
    for (value, _) in crate::workflows::samples() {
        let three = matches!(
            value,
            WorkflowRefusal::FileStatus { .. }
                | WorkflowRefusal::NotYaml { .. }
                | WorkflowRefusal::NoPatch { .. }
                | WorkflowRefusal::NoLine { .. }
                | WorkflowRefusal::Line { .. }
                | WorkflowRefusal::Whole { .. }
                | WorkflowRefusal::WorkflowWithoutReceipt { .. }
                | WorkflowRefusal::OtherBesideWorkflow { .. }
        );
        assert_eq!(value.exit_code(), if three { 3 } else { 1 }, "{value:?}");
    }
}

#[test]
fn every_line_rule_is_worded_as_the_bash_classifier_words_it() {
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../bin/maintainer-merge"
    ))
    .unwrap();
    for fault in crate::workflows::LineFault::ALL {
        let line = format!("\"{}\": \"{}\",", fault.code(), fault.why());
        assert!(source.contains(&line), "the bash WHY table lacks {line}");
    }
}

#[test]
fn every_whole_file_rule_is_worded_as_the_bash_reader_words_it() {
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../bin/maintainer-merge"
    ))
    .unwrap();
    assert_eq!(crate::workflows_whole::Why::ALL.len(), 12);
    for why in crate::workflows_whole::Why::ALL {
        let line = format!("\"{}\": \"{}\",", why.code(), why.words());
        assert!(source.contains(&line), "the bash YWHY table lacks {line}");
    }
}
