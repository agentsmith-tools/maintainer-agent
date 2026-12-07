//! Behaviour of `approve-runs`, with the `gh` port faked. These are the eight cases of maintainer-agent#316
//! that a Rust test can hold (the ninth is the rendered deny wall, which is not the gate's), and the 52
//! cases of `tests/characterization/gate-approve-runs.sh`, each under a name that says what it holds.
//!
//! The verb lets an unattended run cause a first-time contributor's workflow code to run, so every refusal
//! here is a case where `approve_run` must not be called, and each test that refuses says so by comparing
//! the whole list of `gh` calls, not only the exit.

use crate::testkit::{World, pr};
use crate::{
    Action, ApproveRefusal, Exit, GateDecision, GhCall, GhFailure, HelperCall, LeaseAnswer,
    Posting, Sha40, WhoAmI,
};
use mx_ports::Script;
use serde_json::json;

const H: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
const H2: &str = "2222222222222222222222222222222222222222";
const H8: &str = "a1b2c3d4";
const FORK: &str = "contrib/r";

fn quote(text: &str) -> String {
    text.to_string()
}

fn sha() -> Sha40 {
    Sha40::parse(H, quote).unwrap()
}

fn fail(output: &str) -> GhFailure {
    GhFailure { exit: 1, output: output.to_string() }
}

/// What `gh api repos/o/r/pulls/7` prints, reduced to the fields the verb reads.
fn pull(head: &str, state: &str, changed: usize, head_repo: &str, base_repo: &str) -> String {
    format!(
        r#"{{"number":7,"state":"{state}","merged":false,"changed_files":{changed},"head":{{"sha":"{head}","ref":"fix","repo":{{"full_name":"{head_repo}"}}}},"base":{{"ref":"main","repo":{{"full_name":"{base_repo}"}}}}}}"#
    )
}

/// A healthy workflow file (issue 333): a top-level `permissions:` block and neither `pull_request_target` nor
/// `workflow_run`.
const WF_OK: &str = "name: ci\non:\n  pull_request:\npermissions:\n  contents: read\njobs:\n  test:\n    runs-on: ubuntu-latest\n    permissions:\n      contents: read\n    steps:\n      - run: make test";

const TOKEN_READ: &str =
    r#"{"default_workflow_permissions":"read","can_approve_pull_request_reviews":false}"#;

/// What `gh api repos/o/r/contents/.github/workflows?ref=main` prints: one plain file per name; `NAME:TYPE` is an
/// entry of another type.
fn listing(entries: &[&str]) -> String {
    let rows: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            let (name, kind) = e.split_once(':').unwrap_or((e, "file"));
            json!({"name": name, "path": format!(".github/workflows/{name}"), "type": kind, "sha": "0".repeat(40)})
        })
        .collect();
    serde_json::Value::Array(rows).to_string()
}

/// What `gh api --paginate pulls/7/files` prints. A path of the form `NEW<OLD` is a rename of OLD to NEW.
fn files(paths: &[&str]) -> String {
    let entries: Vec<serde_json::Value> = paths
        .iter()
        .map(|p| match p.split_once('<') {
            Some((new, old)) => {
                json!({"filename": new, "status": "renamed", "previous_filename": old})
            }
            None => json!({"filename": p, "status": "modified"}),
        })
        .collect();
    serde_json::Value::Array(entries).to_string()
}

fn run(id: u64, head: &str, event: &str, repo: &str) -> String {
    format!(
        r#"{{"id":{id},"head_sha":"{head}","event":"{event}","status":"completed","conclusion":"action_required","head_repository":{{"full_name":"{repo}"}}}}"#
    )
}

fn page(total: usize, runs: &[String]) -> String {
    format!(r#"{{"total_count":{total},"workflow_runs":[{}]}}"#, runs.join(","))
}

fn one_held() -> String {
    page(1, &[run(101, H, "pull_request", FORK)])
}

const DEFAULT_FILES: [&str; 2] = ["crates/x/src/lib.rs", "docs/a.md"];

/// Pull request 7: a fork, open, at `H`, with these changed files and one run held for approval, which the
/// first read after the POST no longer shows. The profile allows the verb.
fn ready_with(paths: &[&str]) -> World {
    let mut w = World::new();
    w.cfg.approve_runs = Some("1".into());
    w.cfg.readback_wait = Some("0".into());
    w.gh.script_approve_pull(Script::always(Ok(pull(H, "open", paths.len(), FORK, "o/r"))));
    w.gh.script_approve_files(Script::always(Ok(files(paths))));
    w.gh.script_approve_held_runs(Script::sequence([Ok(one_held()), Ok(page(0, &[]))]));
    w.gh.script_approve_run(Script::always(Ok(())));
    // The workflow invariants of the base branch hold: two workflow files and a README that is no workflow.
    w.gh.script_workflow_list(Script::always(Ok(listing(&["ci.yml", "docs.yaml", "README.md"]))));
    w.gh.script_workflow_at_base(Script::always(Ok(WF_OK.to_string())));
    w.gh.script_workflow_token(Script::always(Ok(TOKEN_READ.to_string())));
    w
}

/// The calls of the three workflow reads of a healthy repository, in the order the verb makes them.
const INVARIANT_CALLS: [&str; 4] =
    ["workflows main", "workflow ci.yml main", "workflow docs.yaml main", "token"];

/// `calls`, with the three workflow reads put in front of the first read of the runs.
fn with_invariants(calls: &[&str]) -> Vec<String> {
    let at = calls.iter().position(|c| c.starts_with("runs")).expect("a list that reads the runs");
    let mut all: Vec<String> = calls[..at].iter().map(|c| (*c).to_string()).collect();
    all.extend(INVARIANT_CALLS.iter().map(|c| (*c).to_string()));
    all.extend(calls[at..].iter().map(|c| (*c).to_string()));
    all
}

fn ready() -> World {
    ready_with(&DEFAULT_FILES)
}

impl World {
    fn approve(&self) -> Result<(), Exit> {
        self.gate().approve_runs(&pr("7"), &sha())
    }

    fn approve_calls(&self) -> Vec<String> {
        self.gh
            .calls()
            .iter()
            .map(|c| match c {
                GhCall::ApprovePull(_) => "pull".to_string(),
                GhCall::ApproveFiles(_) => "files".to_string(),
                GhCall::WorkflowList(base) => format!("workflows {base}"),
                GhCall::WorkflowAtBase(name, base) => format!("workflow {name} {base}"),
                GhCall::WorkflowToken => "token".to_string(),
                GhCall::ApproveHeldRuns(sha) => format!("runs {}", &sha[..8]),
                GhCall::ApproveRun(id) => format!("approve {id}"),
                other => panic!("the verb made a call it should not: {other:?}"),
            })
            .collect()
    }

    fn approvals(&self) -> usize {
        self.gh.calls().iter().filter(|c| matches!(c, GhCall::ApproveRun(_))).count()
    }

    fn held_reads(&self) -> usize {
        self.gh.calls().iter().filter(|c| matches!(c, GhCall::ApproveHeldRuns(_))).count()
    }
}

fn refuses(w: &World, refusal: &ApproveRefusal) {
    assert_eq!(w.approve().unwrap_err(), Exit::from(refusal));
    assert_eq!(w.approvals(), 0, "a refusal approves nothing");
}

fn pr7() -> crate::PrNumber {
    pr("7")
}

const FIRST_LINE: &str =
    "  #7: fork contrib/r, head a1b2c3d4, changed files read: 2, none matches a refused path\n";

fn denied(what: &str, glob: &str, more: &str) -> ApproveRefusal {
    ApproveRefusal::DeniedPath {
        pr: pr7(),
        what: what.to_string(),
        glob: glob.to_string(),
        more: more.to_string(),
    }
}

// ----- the nine cases of maintainer-agent#316 (case 9 is the rendered deny wall) ----------------------

#[test]
fn issue_case_1_one_held_run_and_no_refused_path_is_one_post_for_that_run_and_a_confirmed_readback()
{
    let w = ready();
    w.approve().unwrap();
    assert_eq!(
        w.approve_calls(),
        with_invariants(&[
            "pull",
            "files",
            "pull",
            "runs a1b2c3d4",
            "approve 101",
            "runs a1b2c3d4"
        ])
    );
    assert_eq!(
        w.stdout(),
        format!(
            "{FIRST_LINE}  approved run 101 of #7 at {H8} (changed files checked: 2)\n  #7: runs approved: 1; read back, none of them is at action_required\n"
        )
    );
    assert_eq!(w.helper.calls(), vec![HelperCall::LeaseCheck(pr7())], "it takes no merge window");
    assert_eq!(w.identity.calls().len(), 1);
}

#[test]
fn issue_case_2_a_file_under_github_is_exit_3_naming_the_path_and_no_run_is_listed_or_approved() {
    let w = ready_with(&["crates/x/src/lib.rs", ".github/workflows/ci.yml", "docs/a.md"]);
    refuses(&w, &denied("changes .github/workflows/ci.yml", ".github/**", ""));
    assert_eq!(w.approve().unwrap_err().code, 3);
    assert_eq!(w.stdout(), "");
    assert_eq!(&w.approve_calls()[..2], ["pull", "files"]);
    assert!(!w.approve_calls().iter().any(|c| c.starts_with("runs")), "no run is listed");
}

#[test]
fn issue_case_2_a_rename_whose_previous_filename_is_under_github_is_the_same_exit_3() {
    let w = ready_with(&["docs/new.yml<.github/workflows/old.yml"]);
    refuses(&w, &denied("renames .github/workflows/old.yml away", ".github/**", ""));
    assert_eq!(w.approve().unwrap_err().code, 3);
}

#[test]
fn issue_case_3_a_sha_that_is_not_the_head_read_now_refuses_and_lists_nothing() {
    let w = ready();
    let other = Sha40::parse(H2, quote).unwrap();
    let exit = w.gate().approve_runs(&pr7(), &other).unwrap_err();
    assert_eq!(
        exit,
        Exit::from(&ApproveRefusal::HeadIsNotSha {
            pr: pr7(),
            head_8: H8.into(),
            sha_8: "22222222".into()
        })
    );
    assert_eq!(
        w.approve_calls(),
        ["pull"],
        "the files are not read for a head that is not the one read"
    );
}

#[test]
fn issue_case_4_a_file_list_shorter_than_changed_files_refuses_and_lists_no_run() {
    let w = ready();
    w.gh.script_approve_pull(Script::always(Ok(pull(H, "open", 3, FORK, "o/r"))));
    refuses(&w, &ApproveRefusal::FilesIncomplete { pr: pr7(), got: 2, want: 3 });
    assert_eq!(w.approve().unwrap_err().code, 1);
    assert!(!w.approve_calls().iter().any(|c| c.starts_with("runs")));
}

#[test]
fn issue_case_5_total_count_150_with_100_runs_read_refuses_and_approves_none() {
    let w = ready();
    let runs: Vec<String> = (1..=100).map(|i| run(200 + i, H, "pull_request", FORK)).collect();
    w.gh.script_approve_held_runs(Script::always(Ok(page(150, &runs))));
    refuses(
        &w,
        &ApproveRefusal::RunsIncomplete { sha_8: H8.into(), read: 100, total: "150".into() },
    );
    assert_eq!(w.stdout(), "");
}

#[test]
fn issue_case_6_a_run_for_another_head_and_a_pull_request_target_run_are_listed_and_left() {
    let w = ready();
    w.gh.script_approve_held_runs(Script::sequence([
        Ok(page(
            3,
            &[
                run(101, H, "pull_request", FORK),
                run(102, H2, "pull_request", FORK),
                run(103, H, "pull_request_target", FORK),
            ],
        )),
        Ok(page(
            2,
            &[run(102, H2, "pull_request", FORK), run(103, H, "pull_request_target", FORK)],
        )),
    ]));
    let exit = w.approve().unwrap_err();
    assert_eq!(
        w.approve_calls().iter().filter(|c| c.starts_with("approve")).collect::<Vec<_>>(),
        ["approve 101"]
    );
    assert_eq!(exit.code, 3);
    assert_eq!(
        exit.stderr,
        "maintainer-merge: will not approve runs of #7: the runs below wait for approval at a1b2c3d4 and are not this verb's to approve:\n    run 102: head is 22222222, not a1b2c3d4\n    run 103: event is pull_request_target, not pull_request\n  A maintainer decides what to do with them.\n"
    );
    assert_eq!(
        w.stdout(),
        format!(
            "{FIRST_LINE}  approved run 101 of #7 at {H8} (changed files checked: 2)\n  #7: runs approved: 1; read back, none of them is at action_required\n"
        )
    );
}

#[test]
fn issue_case_7_post_off_and_approve_runs_0_make_no_post() {
    let mut w = ready();
    w.cfg.posting = Posting::Off;
    w.approve().unwrap();
    assert_eq!(w.approvals(), 0);
    let mut w = ready();
    w.cfg.approve_runs = Some("0".into());
    refuses(&w, &ApproveRefusal::ProfileDoesNotApprove { pr: pr7() });
    assert!(w.gh.calls().is_empty());
}

#[test]
fn issue_case_8_a_readback_that_still_shows_action_required_is_not_confirmed_and_exits_1() {
    let mut w = ready();
    w.cfg.readback_reads = Some("3".into());
    w.gh.script_approve_held_runs(Script::sequence([
        Ok(one_held()),
        Ok(one_held()),
        Ok(one_held()),
        Ok(one_held()),
    ]));
    refuses_after_post(
        &w,
        &ApproveRefusal::NotConfirmed { pr: pr7(), reads: "3".into(), unconfirmed: "101".into() },
    );
}

/// Like [`refuses`], for a refusal that comes after a POST that GitHub accepted.
fn refuses_after_post(w: &World, refusal: &ApproveRefusal) {
    assert_eq!(w.approve().unwrap_err(), Exit::from(refusal));
}

// ----- the characterization cases, in the order of the file -------------------------------------------

#[test]
fn another_actors_merge_window_does_not_stop_it_and_is_left_as_it_was() {
    let w = ready();
    w.helper.script_window_check(Script::always(Ok(LeaseAnswer::Held {
        output: "holder run:other".into(),
    })));
    w.approve().unwrap();
    assert_eq!(w.approvals(), 1);
    assert_eq!(
        w.helper.calls(),
        vec![HelperCall::LeaseCheck(pr7())],
        "no window was asked for, taken or released"
    );
}

#[test]
fn several_refused_paths_name_the_first_and_count_the_rest() {
    let w = ready_with(&[".github/a.yml", "Cargo.toml", "docs/a.md", "crates/y/Cargo.lock"]);
    refuses(&w, &denied("changes .github/a.yml", ".github/**", " (refused paths in all: 3)"));
}

#[test]
fn a_path_from_github_reaches_the_terminal_escaped_so_a_newline_cannot_forge_a_second_line() {
    let w = ready_with(&[".github/x\ny.yml"]);
    let exit = w.approve().unwrap_err();
    assert_eq!(exit.code, 3);
    assert!(
        exit.stderr.starts_with("maintainer-merge: will not approve runs of #7: it changes .github/x\\x0ay.yml, which matches the refused pattern .github/**.\n"),
        "{}",
        exit.stderr
    );
    assert_eq!(exit.stderr.lines().count(), 2);
}

#[test]
fn a_path_with_bytes_outside_printable_ascii_and_a_long_path_are_printed_escaped_and_cut() {
    let long = format!(".github/{}", "\u{e9}".repeat(100));
    let w = ready_with(&[&long]);
    let exit = w.approve().unwrap_err();
    let line = exit.stderr.lines().next().unwrap();
    assert!(line.contains("\\xe9\\xe9"), "{line}");
    assert!(line.contains("...,"), "{line}");
    assert!(line.is_ascii());
}

#[test]
fn a_head_that_moved_between_the_file_read_and_the_runs_read_refuses_the_force_push_race() {
    let w = ready();
    w.gh.script_approve_pull(Script::sequence([
        Ok(pull(H, "open", 2, FORK, "o/r")),
        Ok(pull(H2, "open", 2, FORK, "o/r")),
    ]));
    refuses(
        &w,
        &ApproveRefusal::HeadMovedWhileReading {
            pr: pr7(),
            sha_8: H8.into(),
            now_8: "22222222".into(),
        },
    );
    assert!(!w.approve_calls().iter().any(|c| c.starts_with("runs")), "no run is listed");
}

#[test]
fn a_head_that_cannot_be_read_the_second_time_refuses() {
    let w = ready();
    w.gh.script_approve_pull(Script::sequence([
        Ok(pull(H, "open", 2, FORK, "o/r")),
        Err(fail("gh: HTTP 502")),
    ]));
    refuses(&w, &ApproveRefusal::HeadUnreadableAgain { pr: pr7() });
    let w = ready();
    w.gh.script_approve_pull(Script::sequence([
        Ok(pull(H, "open", 2, FORK, "o/r")),
        Ok("{}".into()),
    ]));
    refuses(&w, &ApproveRefusal::HeadUnreadableAgain { pr: pr7() });
    let w = ready();
    let no_head = pull(H, "open", 2, FORK, "o/r").replace(H, "short");
    w.gh.script_approve_pull(Script::sequence([Ok(pull(H, "open", 2, FORK, "o/r")), Ok(no_head)]));
    refuses(&w, &ApproveRefusal::HeadUnreadableAgain { pr: pr7() });
}

#[test]
fn a_second_read_of_the_head_needs_the_head_and_nothing_else_of_the_pull_request() {
    let w = ready();
    let odd = format!(
        r#"{{"state":"merged","changed_files":"x","head":{{"sha":"{H}","repo":null}},"base":{{"repo":null}}}}"#
    );
    w.gh.script_approve_pull(Script::sequence([Ok(pull(H, "open", 2, FORK, "o/r")), Ok(odd)]));
    w.approve().unwrap();
    assert_eq!(w.approvals(), 1);
}

#[test]
fn a_path_listed_twice_means_the_pages_overlapped_so_a_matching_count_is_not_believed() {
    let w = ready_with(&["docs/a.md", "docs/a.md"]);
    refuses(&w, &ApproveRefusal::DuplicateFile { pr: pr7(), name: "docs/a.md".into() });
    assert_eq!(
        w.approve_calls(),
        ["pull", "files"],
        "the head is not read again and no run is listed"
    );
}

#[test]
fn zero_changed_files_and_zero_read_is_not_a_clean_diff() {
    let w = ready();
    w.gh.script_approve_pull(Script::always(Ok(pull(H, "open", 0, FORK, "o/r"))));
    w.gh.script_approve_files(Script::always(Ok("[]".into())));
    refuses(&w, &ApproveRefusal::NoChangedFiles { pr: pr7() });
    assert_eq!(w.approve_calls(), ["pull"], "the files are not read");
}

#[test]
fn a_file_list_that_cannot_be_read_refuses() {
    let w = ready();
    w.gh.script_approve_files(Script::always(Err(fail("gh: HTTP 502"))));
    refuses(&w, &ApproveRefusal::FilesUnreadable { pr: pr7() });
    let w = ready();
    w.gh.script_approve_files(Script::always(Ok("gh: HTTP 502".into())));
    refuses(&w, &ApproveRefusal::FilesUnreadable { pr: pr7() });
}

#[test]
fn a_pull_request_from_the_repository_itself_is_refused_before_its_files_are_read() {
    let w = ready();
    w.gh.script_approve_pull(Script::always(Ok(pull(H, "open", 2, "o/r", "o/r"))));
    refuses(&w, &ApproveRefusal::NotFork { pr: pr7() });
    assert_eq!(w.approve_calls(), ["pull"]);
    let w = ready();
    w.gh.script_approve_pull(Script::always(Ok(pull(H, "open", 2, "O/R", "o/r"))));
    refuses(&w, &ApproveRefusal::NotFork { pr: pr7() });
}

#[test]
fn a_closed_pull_request_is_refused() {
    let w = ready();
    w.gh.script_approve_pull(Script::always(Ok(pull(H, "closed", 2, FORK, "o/r"))));
    refuses(&w, &ApproveRefusal::NotOpen { pr: pr7(), state: "closed".into() });
    assert_eq!(w.approve_calls(), ["pull"]);
}

#[test]
fn a_pull_request_that_cannot_be_read_refuses_naming_the_fact_it_lacks() {
    let w = ready();
    w.gh.script_approve_pull(Script::always(Err(fail("gh: HTTP 502"))));
    refuses(&w, &ApproveRefusal::FactUnreadable { k: "head".into(), pr: pr7() });
    let w = ready();
    w.gh.script_approve_pull(Script::always(Ok("not json".into())));
    refuses(&w, &ApproveRefusal::FactUnreadable { k: "head".into(), pr: pr7() });
}

#[test]
fn a_fork_whose_repository_is_gone_cannot_be_matched_to_a_run_so_it_refuses() {
    let w = ready();
    w.gh.script_approve_pull(Script::always(Ok(format!(
        r#"{{"state":"open","changed_files":2,"head":{{"sha":"{H}","repo":null}},"base":{{"repo":{{"full_name":"o/r"}}}}}}"#
    ))));
    refuses(&w, &ApproveRefusal::FactUnreadable { k: "head_repo".into(), pr: pr7() });
}

#[test]
fn a_fact_of_a_pull_request_that_has_the_wrong_shape_names_itself_in_the_order_of_the_bash() {
    for (text, key) in [
        (pull(H, "merged", 2, FORK, "o/r"), "state"),
        (pull(H, "open", 2, "a b/c", "o/r"), "head_repo"),
        (pull(H, "open", 2, FORK, "o r"), "base_repo"),
    ] {
        let w = ready();
        w.gh.script_approve_pull(Script::always(Ok(text)));
        refuses(&w, &ApproveRefusal::FactUnreadable { k: key.into(), pr: pr7() });
    }
}

#[test]
fn pages_that_add_up_to_total_count_are_read_whole_and_each_run_is_approved_once_lowest_id_first() {
    let w = ready();
    let first = format!(
        "{}{}",
        page(3, &[run(101, H, "pull_request", FORK), run(102, H, "pull_request", FORK)]),
        page(3, &[run(103, H, "pull_request", FORK)])
    );
    w.gh.script_approve_held_runs(Script::sequence([Ok(first), Ok(page(0, &[]))]));
    w.approve().unwrap();
    assert_eq!(
        w.approve_calls(),
        with_invariants(&[
            "pull",
            "files",
            "pull",
            "runs a1b2c3d4",
            "approve 101",
            "approve 102",
            "approve 103",
            "runs a1b2c3d4"
        ])
    );
    assert!(
        w.stdout()
            .ends_with("  #7: runs approved: 3; read back, none of them is at action_required\n")
    );
}

#[test]
fn a_run_list_that_cannot_be_read_refuses() {
    for answer in [
        Err(fail("gh: HTTP 502")),
        Ok("gh: HTTP 502".to_string()),
        Ok(String::new()),
        Ok("[]".to_string()),
    ] {
        let w = ready();
        w.gh.script_approve_held_runs(Script::always(answer));
        refuses(&w, &ApproveRefusal::RunsUnreadable { pr: pr7(), sha_8: H8.into() });
    }
}

#[test]
fn a_missing_page_is_unreadable_and_never_no_runs() {
    let w = ready();
    w.gh.script_approve_held_runs(Script::always(Ok(String::new())));
    let exit = w.approve().unwrap_err();
    assert_eq!(exit.code, 1);
    assert!(exit.stderr.contains("could not read the workflow runs of #7"), "{}", exit.stderr);
    assert!(!w.stdout().contains("no workflow run"), "{}", w.stdout());
}

#[test]
fn no_run_waiting_is_said_plainly_approves_nothing_and_exits_0() {
    let w = ready();
    w.gh.script_approve_held_runs(Script::always(Ok(page(0, &[]))));
    w.approve().unwrap();
    assert_eq!(
        w.stdout(),
        format!(
            "{FIRST_LINE}  #7: no workflow run at {H8} waits for approval; nothing was approved\n"
        )
    );
    assert_eq!(w.approvals(), 0);
    assert_eq!(w.held_reads(), 1);
}

#[test]
fn when_no_waiting_run_is_this_verbs_to_approve_it_approves_none_and_exits_3_naming_each() {
    let w = ready();
    w.gh.script_approve_held_runs(Script::always(Ok(page(
        2,
        &[run(103, H, "workflow_run", FORK), run(104, H, "pull_request", "other/fork")],
    ))));
    let exit = w.approve().unwrap_err();
    assert_eq!(exit.code, 3);
    assert_eq!(
        exit.stderr,
        "maintainer-merge: will not approve runs of #7: the runs below wait for approval at a1b2c3d4 and are not this verb's to approve:\n    run 103: event is workflow_run, not pull_request\n    run 104: head repository is other/fork, not contrib/r\n  A maintainer decides what to do with them.\n"
    );
    assert_eq!(w.stdout(), FIRST_LINE);
    assert_eq!(w.approvals(), 0);
}

#[test]
fn a_run_whose_own_fields_do_not_say_action_required_is_not_approved_whatever_the_query_said() {
    let w = ready();
    w.gh.script_approve_held_runs(Script::always(Ok(format!(
        r#"{{"total_count":1,"workflow_runs":[{{"id":105,"head_sha":"{H}","event":"pull_request","status":"in_progress","conclusion":null,"head_repository":{{"full_name":"{FORK}"}}}}]}}"#
    ))));
    let exit = w.approve().unwrap_err();
    assert_eq!(exit.code, 3);
    assert!(
        exit.stderr.contains(
            "    run 105: not at action_required (status in_progress, conclusion none)\n"
        ),
        "{}",
        exit.stderr
    );
    assert_eq!(w.approvals(), 0);
}

#[test]
fn a_rehearsal_prints_the_run_ids_it_would_approve_reads_everything_and_approves_none() {
    let mut w = ready();
    w.cfg.posting = Posting::Off;
    w.approve().unwrap();
    assert_eq!(
        w.stdout(),
        format!(
            "{FIRST_LINE}  POST=off: every condition holds and no run is being approved\n           it would approve run 101: gh api -X POST repos/o/r/actions/runs/101/approve\n"
        )
    );
    assert_eq!(w.approve_calls(), with_invariants(&["pull", "files", "pull", "runs a1b2c3d4"]));
}

#[test]
fn a_rehearsal_lists_the_runs_it_leaves_and_exits_3_like_a_live_call() {
    let mut w = ready();
    w.cfg.posting = Posting::Off;
    w.gh.script_approve_held_runs(Script::always(Ok(page(
        2,
        &[run(101, H, "pull_request", FORK), run(102, H2, "pull_request", FORK)],
    ))));
    let exit = w.approve().unwrap_err();
    assert_eq!(exit.code, 3);
    assert!(exit.stderr.contains("    run 102: head is 22222222, not a1b2c3d4\n"));
    assert!(w.stdout().contains("it would approve run 101"));
}

#[test]
fn a_rehearsal_refuses_what_a_live_call_would_refuse() {
    let mut w = ready_with(&[".github/x.yml"]);
    w.cfg.posting = Posting::Off;
    refuses(&w, &denied("changes .github/x.yml", ".github/**", ""));
}

#[test]
fn approve_runs_0_the_default_is_exit_3_before_github_is_asked_anything() {
    for value in ["0", ""] {
        let mut w = ready();
        w.cfg.approve_runs = Some(value.into());
        if value.is_empty() {
            let exit = w.approve().unwrap_err();
            assert_eq!(exit.code, 1);
            assert!(
                exit.stderr.contains("APPROVE_RUNS: lib/defaults.env was not loaded"),
                "{}",
                exit.stderr
            );
        } else {
            refuses(&w, &ApproveRefusal::ProfileDoesNotApprove { pr: pr7() });
        }
        assert!(
            w.gh.calls().is_empty() && w.identity.calls().is_empty() && w.helper.calls().is_empty()
        );
    }
    let mut w = ready();
    w.cfg.approve_runs = None;
    assert_eq!(w.approve().unwrap_err().code, 1);
    assert!(w.gh.calls().is_empty());
}

#[test]
fn a_profile_value_that_is_not_0_or_1_is_a_usage_error_exit_64_and_nothing_is_asked_of_github() {
    for value in ["yes", "true", "2", "on", "01", " 1", "1 ", "-1", "00"] {
        let mut w = ready();
        w.cfg.approve_runs = Some(value.into());
        let exit = w.approve().unwrap_err();
        assert_eq!(exit.code, 64, "{value:?}");
        assert!(
            exit.stderr.starts_with("maintainer-merge: APPROVE_RUNS must be 0 or 1, not "),
            "{}",
            exit.stderr
        );
        assert!(
            w.gh.calls().is_empty() && w.helper.calls().is_empty() && w.identity.calls().is_empty()
        );
    }
}

#[test]
fn a_readback_that_cannot_be_read_is_not_a_confirmation() {
    let mut w = ready();
    w.cfg.readback_reads = Some("2".into());
    w.gh.script_approve_held_runs(Script::sequence([
        Ok(one_held()),
        Err(fail("gh: HTTP 502")),
        Err(fail("gh: HTTP 502")),
    ]));
    refuses_after_post(
        &w,
        &ApproveRefusal::NotConfirmed { pr: pr7(), reads: "2".into(), unconfirmed: "101".into() },
    );
    let mut w = ready();
    w.cfg.readback_reads = Some("2".into());
    w.gh.script_approve_held_runs(Script::sequence([
        Ok(one_held()),
        Ok("gh: HTTP 502".into()),
        Ok(String::new()),
    ]));
    refuses_after_post(
        &w,
        &ApproveRefusal::NotConfirmed { pr: pr7(), reads: "2".into(), unconfirmed: "101".into() },
    );
}

#[test]
fn a_readback_whose_total_count_does_not_match_the_runs_it_holds_is_not_a_confirmation() {
    let mut w = ready();
    w.cfg.readback_reads = Some("2".into());
    w.gh.script_approve_held_runs(Script::sequence([
        Ok(one_held()),
        Ok(page(5, &[])),
        Ok(page(5, &[])),
    ]));
    refuses_after_post(
        &w,
        &ApproveRefusal::NotConfirmed { pr: pr7(), reads: "2".into(), unconfirmed: "101".into() },
    );
}

#[test]
fn a_readback_that_shows_the_run_started_on_the_third_read_is_a_confirmation() {
    let mut w = ready();
    w.cfg.readback_reads = Some("3".into());
    w.gh.script_approve_held_runs(Script::sequence([
        Ok(one_held()),
        Ok(one_held()),
        Ok(one_held()),
        Ok(page(0, &[])),
    ]));
    w.approve().unwrap();
    assert_eq!(w.held_reads(), 4);
}

#[test]
fn the_readback_is_bounded_by_the_number_of_reads_and_sleeps_between_them_but_not_before_the_first()
{
    let mut w = ready();
    w.cfg.readback_reads = Some("4".into());
    w.cfg.readback_wait = Some("2.5".into());
    w.gh.script_approve_held_runs(Script::sequence(
        std::iter::once(Ok(one_held())).chain((0..4).map(|_| Ok(one_held()))),
    ));
    let exit = w.approve().unwrap_err();
    assert_eq!(exit.code, 1);
    assert_eq!(
        w.held_reads(),
        1 + 4,
        "one read before the POST, four after, and the script ends there"
    );
    // The clock advanced by three waits of 2.5 s: the first read-back does not sleep, the other three do.
    assert_eq!(mx_ports::Clock::now_unix(&w.clock), 7, "2.5 s x 3 = 7.5 s, whole seconds");
}

#[test]
fn a_readback_that_has_no_reads_to_make_is_not_a_confirmation() {
    let mut w = ready();
    w.cfg.readback_reads = Some("0".into());
    w.gh.script_approve_held_runs(Script::sequence([Ok(one_held())]));
    refuses_after_post(
        &w,
        &ApproveRefusal::NotConfirmed { pr: pr7(), reads: "0".into(), unconfirmed: "101".into() },
    );
}

#[test]
fn a_readback_setting_that_is_not_a_number_refuses_after_the_posts_naming_the_setting() {
    let mut w = ready();
    w.cfg.readback_reads = None;
    let exit = w.approve().unwrap_err();
    assert!(
        exit.stderr.contains("UPDATE_READBACK_READS: lib/defaults.env was not loaded"),
        "{exit:?}"
    );
    let mut w = ready();
    w.cfg.readback_wait = Some("soon".into());
    let exit = w.approve().unwrap_err();
    assert!(
        exit.stderr.contains("UPDATE_READBACK_WAIT is 'soon', which is not a number"),
        "{exit:?}"
    );
}

#[test]
fn a_refused_post_stops_at_that_run_exits_1_and_does_not_try_the_next() {
    let w = ready();
    w.gh.script_approve_held_runs(Script::always(Ok(page(
        2,
        &[run(101, H, "pull_request", FORK), run(102, H, "pull_request", FORK)],
    ))));
    w.gh.script_approve_run(Script::always(Err(fail(
        "gh: Must have admin rights to Repository. (HTTP 403)",
    ))));
    refuses_after_post(
        &w,
        &ApproveRefusal::PostRefused {
            id: "101".into(),
            pr: pr7(),
            put: "gh: Must have admin rights to Repository. (HTTP 403)".into(),
        },
    );
    assert_eq!(w.stdout(), FIRST_LINE);
    assert_eq!(w.approvals(), 1);
    assert_eq!(w.approve_calls().last().unwrap(), "approve 101", "no read-back follows a refusal");
}

#[test]
fn what_gh_printed_for_a_refused_post_loses_its_control_bytes_before_it_is_shown() {
    let w = ready();
    w.gh.script_approve_run(Script::always(Err(fail(
        "line one\u{1b}[31m\nline\u{7} two\tkept\r\n\u{7f}end",
    ))));
    let exit = w.approve().unwrap_err();
    assert_eq!(
        exit.stderr,
        "maintainer-merge: GitHub refused to approve run 101 of #7, so it was not approved:\n    line one[31m\n    line two\tkept\r\n    end\n"
    );
}

#[test]
fn a_pull_request_another_actor_has_leased_is_theirs_for_now_and_nothing_is_asked_of_github() {
    let w = ready();
    w.helper
        .script_lease(Script::always(Ok(LeaseAnswer::Held { output: "held by run:other".into() })));
    assert_eq!(
        w.approve().unwrap_err(),
        Exit::from(&GateDecision::LeaseHeld {
            pr: pr7(),
            action: Action::ApproveRuns,
            output: "held by run:other".into()
        })
    );
    assert!(w.gh.calls().is_empty() && w.identity.calls().is_empty());
    let exit = w.approve().unwrap_err();
    assert!(
        exit.stderr.starts_with(
            "maintainer-merge: will not approve runs of #7: another actor has leased it.\n"
        ),
        "{}",
        exit.stderr
    );
}

#[test]
fn an_unreadable_lease_refuses_by_name() {
    let w = ready();
    w.helper.script_lease(Script::always(Ok(LeaseAnswer::Unreadable { output: "boom".into() })));
    let exit = w.approve().unwrap_err();
    assert!(
        exit.stderr.starts_with(
            "maintainer-merge: could not read the lease on #7, so I will not approve runs of it:\n"
        ),
        "{}",
        exit.stderr
    );
    assert!(w.gh.calls().is_empty());
}

#[test]
fn under_the_wrong_gh_account_nothing_is_approved() {
    let w = ready();
    w.identity.script(Script::always(WhoAmI::Login("someone-else".into())));
    assert_eq!(
        w.approve().unwrap_err(),
        Exit::from(&GateDecision::IdentityMismatch {
            who: "someone-else".into(),
            account: "testuser".into()
        })
    );
    assert!(w.gh.calls().is_empty(), "the identity is asked before GitHub is read");
}

#[test]
fn each_default_pattern_refuses_at_the_root_and_in_a_subdirectory() {
    for path in [
        "build.rs",
        "crates/x/build.rs",
        ".cargo/config.toml",
        "Cargo.toml",
        "crates/x/Cargo.toml",
        "Cargo.lock",
        "crates/x/Cargo.lock",
        "package.json",
        "packages/setup/package.json",
        "package-lock.json",
        "packages/setup/package-lock.json",
    ] {
        let w = ready_with(&[path]);
        let exit = w.approve().unwrap_err();
        assert_eq!(exit.code, 3, "{path}");
        assert_eq!(exit.stderr.matches("matches the refused pattern").count(), 1, "{path}");
        assert_eq!(w.approvals(), 0, "{path}");
    }
}

#[test]
fn scripts_test_directories_and_look_alike_names_are_not_refused() {
    let w = ready_with(&[
        "scripts/check.sh",
        "tests/e2e/a.rs",
        "crates/x/src/lib.rs",
        "docs/github/readme.md",
        "src/not.github/x",
        ".githubx/file",
    ]);
    w.approve().unwrap();
    assert_eq!(w.approvals(), 1);
}

#[test]
fn a_deny_list_that_names_nothing_refuses_instead_of_approving_everything() {
    for empty in [",", "", " ", ", ,\n\t,"] {
        let mut w = ready();
        w.cfg.approve_deny_globs = Some(empty.into());
        refuses(&w, &ApproveRefusal::DenyGlobsEmpty);
        assert!(w.gh.calls().is_empty() && w.helper.calls().is_empty(), "{empty:?}");
    }
    let mut w = ready();
    w.cfg.approve_deny_globs = None;
    assert_eq!(w.approve().unwrap_err().code, 1);
    assert!(w.gh.calls().is_empty());
}

#[test]
fn github_dir_is_refused_even_when_the_profiles_list_leaves_it_out() {
    let mut w = ready_with(&[".github/workflows/ci.yml"]);
    w.cfg.approve_deny_globs = Some("scripts/**".into());
    refuses(&w, &denied("changes .github/workflows/ci.yml", ".github/**", ""));
}

#[test]
fn a_github_directory_below_another_directory_is_refused_too_in_any_case() {
    let mut w = ready_with(&["docs/a.md", "crates/x/.GitHub/workflows/ci.yml"]);
    w.cfg.approve_deny_globs = Some("scripts/**".into());
    refuses(&w, &denied("changes crates/x/.GitHub/workflows/ci.yml", "**/.github/**", ""));
}

#[test]
fn a_list_set_in_the_profile_widens_what_is_refused_separated_by_commas_or_spaces() {
    let mut w = ready_with(&["scripts/x.sh"]);
    w.cfg.approve_deny_globs = Some("scripts/**, docs/**".into());
    refuses(&w, &denied("changes scripts/x.sh", "scripts/**", ""));
    let mut w = ready_with(&["docs/a.md"]);
    w.cfg.approve_deny_globs = Some("scripts/**\tdocs/**".into());
    refuses(&w, &denied("changes docs/a.md", "docs/**", ""));
}

#[test]
fn every_spelling_of_a_github_path_is_refused_by_the_verb_and_not_only_by_the_matcher() {
    for path in [
        ".GitHub/workflows/ci.yml",
        "./.github/workflows/ci.yml",
        "a/../.github/x",
        "crates/x/.github/y",
        ".github/",
        ".github//x",
        "//.github/x",
    ] {
        let w = ready_with(&[path]);
        let exit = w.approve().unwrap_err();
        assert_eq!(exit.code, 3, "{path}");
        assert_eq!(w.approvals(), 0, "{path}");
    }
    let w = ready_with(&["docs/github/readme.md", "a.github/workflows/z"]);
    w.approve().unwrap();
}

#[test]
fn the_order_is_profile_then_globs_then_lease_then_account_then_the_pull_request_then_the_files_then_the_head_again_then_the_workflows_then_the_runs()
 {
    let w = ready();
    w.approve().unwrap();
    assert_eq!(w.helper.calls()[0], HelperCall::LeaseCheck(pr7()));
    assert_eq!(
        w.approve_calls()[..8],
        with_invariants(&["pull", "files", "pull", "runs a1b2c3d4"]),
        "the workflow reads come after the second read of the head and before the run list"
    );
}

#[test]
fn a_run_that_is_approved_is_named_to_gh_as_its_digits_and_nothing_else() {
    let w = ready();
    w.gh.script_approve_held_runs(Script::sequence([
        Ok(page(1, &[run(18_446_744_073_709_551_615, H, "pull_request", FORK)])),
        Ok(page(0, &[])),
    ]));
    w.approve().unwrap();
    assert_eq!(
        w.gh.calls()
            .iter()
            .filter_map(|c| match c {
                GhCall::ApproveRun(id) => Some(id.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        ["18446744073709551615"]
    );
}

#[test]
fn an_approvable_run_with_an_id_of_more_than_20_digits_is_refused_by_name_and_nothing_is_approved()
{
    let w = ready();
    let text = format!(
        r#"{{"total_count":2,"workflow_runs":[{},{{"id":123456789012345678901234567890123,"head_sha":"{H}","event":"pull_request","status":"completed","conclusion":"action_required","head_repository":{{"full_name":"{FORK}"}}}}]}}"#,
        run(101, H, "pull_request", FORK)
    );
    w.gh.script_approve_held_runs(Script::always(Ok(text)));
    refuses(&w, &ApproveRefusal::RunIdNotNumber { id: "123456789012345678901234567890".into() });
    assert_eq!(w.stdout(), "", "not even the first run is approved");
}

// ----- the workflow invariants of the base branch (issue 333) -----------------------------------------
//
// Approving a fork's run is safe while an approved run holds no secret and no write token. The verb reads
// three facts of the base branch after the file list and before the run list, and refuses with exit 3 naming
// the file when one fails or cannot be read. Each test that refuses compares the whole list of calls, so a
// refusal that reached the run list shows.

fn workflow_trigger(file: &str, word: &str) -> ApproveRefusal {
    ApproveRefusal::WorkflowTrigger {
        pr: pr7(),
        file: file.to_string(),
        base: "main".to_string(),
        word: word.to_string(),
    }
}

fn no_permissions(file: &str) -> ApproveRefusal {
    ApproveRefusal::WorkflowNoPermissions {
        pr: pr7(),
        file: file.to_string(),
        base: "main".to_string(),
    }
}

fn unreadable(what: &str) -> ApproveRefusal {
    ApproveRefusal::WorkflowsUnreadable { pr: pr7(), what: what.to_string() }
}

/// The verb refused before it listed a run.
fn stopped_before_the_runs(w: &World) {
    assert_eq!(w.held_reads(), 0, "no run list was read");
    assert_eq!(w.stdout(), "");
}

/// `ready()` with `ci.yml` answering `text` and everything else healthy.
fn ready_with_ci(text: &str) -> World {
    let w = ready();
    w.gh.script_workflow_at_base(Script::sequence([Ok(text.to_string()), Ok(WF_OK.to_string())]));
    w
}

#[test]
fn a_pull_request_target_trigger_is_exit_3_naming_the_file_and_neither_the_token_nor_the_runs_are_read()
 {
    let w = ready_with_ci("on:\n  pull_request_target:\npermissions:\n  contents: read");
    refuses(&w, &workflow_trigger(".github/workflows/ci.yml", "pull_request_target"));
    assert_eq!(
        w.approve_calls(),
        ["pull", "files", "pull", "workflows main", "workflow ci.yml main"]
    );
    stopped_before_the_runs(&w);
}

#[test]
fn a_workflow_run_trigger_is_exit_3_naming_the_file() {
    let w = ready_with_ci(
        "on:\n  workflow_run:\n    workflows: [build]\npermissions:\n  contents: read",
    );
    refuses(&w, &workflow_trigger(".github/workflows/ci.yml", "workflow_run"));
    stopped_before_the_runs(&w);
}

#[test]
fn the_trigger_word_trips_the_text_match_in_a_comment_and_in_any_case() {
    for text in [
        "# once pull_request_target\non: push\npermissions:\n  contents: read",
        "on:\n  Pull_Request_Target:\npermissions:\n  contents: read",
    ] {
        let w = ready_with_ci(text);
        refuses(&w, &workflow_trigger(".github/workflows/ci.yml", "pull_request_target"));
        stopped_before_the_runs(&w);
    }
}

#[test]
fn pull_request_target_is_named_before_workflow_run_when_a_file_holds_both() {
    let w = ready_with_ci("on:\n  workflow_run:\n  pull_request_target:\npermissions: {}");
    refuses(&w, &workflow_trigger(".github/workflows/ci.yml", "pull_request_target"));
}

#[test]
fn a_workflow_whose_only_permissions_block_is_inside_a_job_has_no_top_level_block() {
    let w = ready_with_ci("on: push\njobs:\n  test:\n    permissions:\n      contents: read\n");
    refuses(&w, &no_permissions(".github/workflows/ci.yml"));
    assert_eq!(
        w.approve_calls(),
        ["pull", "files", "pull", "workflows main", "workflow ci.yml main"],
        "the token is not read after a file fails"
    );
    stopped_before_the_runs(&w);
}

#[test]
fn a_commented_out_permissions_block_and_a_key_with_no_gap_after_the_colon_are_no_block() {
    for text in ["on: push\n#permissions:\n#  contents: read\n", "on: push\npermissions:read\n"] {
        let w = ready_with_ci(text);
        refuses(&w, &no_permissions(".github/workflows/ci.yml"));
        stopped_before_the_runs(&w);
    }
}

#[test]
fn a_top_level_permissions_block_with_crlf_line_ends_or_an_empty_mapping_is_a_block() {
    for text in [
        "on: push\r\npermissions:\r\n  contents: read\r\n",
        "on: push\npermissions: {}\n",
        "permissions:",
    ] {
        let w = ready_with_ci(text);
        w.approve().unwrap();
        assert_eq!(w.approvals(), 1, "{text:?}");
    }
}

#[test]
fn a_default_token_that_is_not_read_only_is_exit_3_naming_the_setting() {
    let w = ready();
    w.gh.script_workflow_token(Script::always(Ok(
        r#"{"default_workflow_permissions":"write"}"#.into()
    )));
    refuses(&w, &ApproveRefusal::TokenNotReadOnly { pr: pr7(), repo: "o/r".into() });
    assert_eq!(
        &w.approve_calls()[3..],
        ["workflows main", "workflow ci.yml main", "workflow docs.yaml main", "token"]
    );
    stopped_before_the_runs(&w);
}

#[test]
fn a_token_answer_that_is_not_read_or_write_is_unreadable_and_never_a_pass() {
    let token = "the default workflow token of o/r (actions/permissions/workflow)";
    for answer in [
        Err(fail("gh: HTTP 403")),
        Ok("{}".to_string()),
        Ok("[]".to_string()),
        Ok("not json".to_string()),
        Ok(r#"{"default_workflow_permissions":null}"#.to_string()),
        Ok(r#"{"default_workflow_permissions":["read"]}"#.to_string()),
        Ok(r#"{"default_workflow_permissions":"Read"}"#.to_string()),
    ] {
        let w = ready();
        w.gh.script_workflow_token(Script::always(answer.clone()));
        refuses(&w, &unreadable(token));
        stopped_before_the_runs(&w);
    }
}

#[test]
fn a_directory_that_cannot_be_listed_or_is_not_a_list_is_unreadable() {
    let what = "the list of workflow files of o/r on main (.github/workflows)";
    for answer in [
        Err(fail("gh: Not Found (HTTP 404)")),
        Ok(r#"{"message":"Not Found"}"#.to_string()),
        Ok(String::new()),
    ] {
        let w = ready();
        w.gh.script_workflow_list(Script::always(answer));
        refuses(&w, &unreadable(what));
        assert_eq!(w.approve_calls(), ["pull", "files", "pull", "workflows main"]);
        stopped_before_the_runs(&w);
    }
}

#[test]
fn a_listing_with_no_yml_or_yaml_file_proves_nothing_and_refuses() {
    let w = ready();
    w.gh.script_workflow_list(Script::always(Ok(listing(&["README.md", "notes.txt"]))));
    refuses(&w, &unreadable("a workflow file in .github/workflows on main (it lists none)"));
    stopped_before_the_runs(&w);
    let w = ready();
    w.gh.script_workflow_list(Script::always(Ok("[]".to_string())));
    refuses(&w, &unreadable("a workflow file in .github/workflows on main (it lists none)"));
}

#[test]
fn a_workflow_file_that_cannot_be_read_is_exit_3_naming_it() {
    let w = ready();
    w.gh.script_workflow_at_base(Script::sequence([
        Ok(WF_OK.to_string()),
        Err(fail("gh: HTTP 502")),
    ]));
    refuses(&w, &unreadable(".github/workflows/docs.yaml on main"));
    stopped_before_the_runs(&w);
}

#[test]
fn a_workflow_entry_that_is_not_a_plain_file_or_has_an_odd_name_is_named_and_never_read() {
    let w = ready();
    w.gh.script_workflow_list(Script::always(Ok(listing(&["ci.yml", "docs.yaml:symlink"]))));
    refuses(&w, &unreadable(".github/workflows/docs.yaml on main (its type is symlink, not file)"));
    assert_eq!(w.approve_calls(), ["pull", "files", "pull", "workflows main"], "no file was read");

    let w = ready();
    w.gh.script_workflow_list(Script::always(Ok(listing(&["ci.yml", "a b\n.yml"]))));
    refuses(
        &w,
        &unreadable(".github/workflows/a b\\x0a.yml on main (its name is not a plain file name)"),
    );
    assert_eq!(w.approve_calls(), ["pull", "files", "pull", "workflows main"], "no file was read");
}

#[test]
fn workflow_files_are_read_in_name_order_and_the_first_failure_ends_the_read() {
    let w = ready();
    w.gh.script_workflow_list(Script::always(Ok(listing(&["docs.yaml", "ci.yml"]))));
    w.gh.script_workflow_at_base(Script::always(Ok("on: push\n".to_string())));
    refuses(&w, &no_permissions(".github/workflows/ci.yml"));
    assert_eq!(
        w.approve_calls(),
        ["pull", "files", "pull", "workflows main", "workflow ci.yml main"],
        "docs.yaml is never read"
    );
}

#[test]
fn only_yml_and_yaml_entries_are_workflows_in_any_case_and_the_rest_are_not_read() {
    let w = ready();
    w.gh.script_workflow_list(Script::always(Ok(listing(&[
        "README.md",
        "b.YML",
        "a.Yaml",
        "x.yml.bak",
    ]))));
    w.approve().unwrap();
    let reads: Vec<String> =
        w.approve_calls().into_iter().filter(|c| c.starts_with("workflow ")).collect();
    assert_eq!(reads, ["workflow a.Yaml main", "workflow b.YML main"]);
}

#[test]
fn the_workflows_are_read_on_the_base_branch_of_the_pull_request() {
    let w = ready();
    let release = format!(
        r#"{{"number":7,"state":"open","changed_files":2,"head":{{"sha":"{H}","repo":{{"full_name":"{FORK}"}}}},"base":{{"ref":"release/1.2","repo":{{"full_name":"o/r"}}}}}}"#
    );
    w.gh.script_approve_pull(Script::always(Ok(release)));
    w.approve().unwrap();
    assert_eq!(
        &w.approve_calls()[3..7],
        [
            "workflows release/1.2",
            "workflow ci.yml release/1.2",
            "workflow docs.yaml release/1.2",
            "token"
        ]
    );
}

#[test]
fn a_base_branch_that_is_not_a_plain_name_is_never_read_into_a_url() {
    for base in ["a b", "x;y", ""] {
        let w = ready();
        let text = format!(
            r#"{{"number":7,"state":"open","changed_files":2,"head":{{"sha":"{H}","repo":{{"full_name":"{FORK}"}}}},"base":{{"ref":"{base}","repo":{{"full_name":"o/r"}}}}}}"#
        );
        w.gh.script_approve_pull(Script::always(Ok(text)));
        assert_eq!(
            w.approve().unwrap_err(),
            Exit::from(&ApproveRefusal::FactUnreadable { k: "base_ref".into(), pr: pr7() })
        );
        assert_eq!(w.approve_calls(), ["pull"], "base {base:?}");
    }
}

#[test]
fn a_rehearsal_refuses_what_a_live_call_refuses() {
    let mut w = ready();
    w.cfg.posting = Posting::Off;
    w.gh.script_workflow_token(Script::always(Ok(
        r#"{"default_workflow_permissions":"write"}"#.into()
    )));
    refuses(&w, &ApproveRefusal::TokenNotReadOnly { pr: pr7(), repo: "o/r".into() });
    stopped_before_the_runs(&w);
}

#[test]
fn the_invariants_are_read_even_when_no_run_waits() {
    let w = ready();
    w.gh.script_approve_held_runs(Script::always(Ok(page(0, &[]))));
    w.gh.script_workflow_token(Script::always(Ok(
        r#"{"default_workflow_permissions":"write"}"#.into()
    )));
    refuses(&w, &ApproveRefusal::TokenNotReadOnly { pr: pr7(), repo: "o/r".into() });
    assert_eq!(w.held_reads(), 0);
}

#[test]
fn a_refused_path_is_named_before_the_invariants_are_read() {
    let w = ready_with(&[".github/x.yml"]);
    w.gh.script_workflow_token(Script::always(Ok(
        r#"{"default_workflow_permissions":"write"}"#.into()
    )));
    refuses(&w, &denied("changes .github/x.yml", ".github/**", ""));
    assert_eq!(w.approve_calls(), ["pull", "files"], "no workflow read");
}
