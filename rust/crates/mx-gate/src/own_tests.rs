//! The table of issue 331 (`tests/characterization/own-pr.json`), run against the Rust gate with the
//! `gh` port faked. `tests/characterization/gate-own-pr.sh` runs the same rows against
//! `bin/maintainer-merge`, so a row that passes here and fails there, or the other way round, is a
//! difference between the two gates.

use crate::testkit::{HEAD, NEW_HEAD, World};
use crate::{Bypass, GhCall, GhFailure, MergeState, Posting, UpdateFacts, WindowTake};
use mx_ports::{Fs, Script};
use serde_json::Value;

/// The table, read when the test runs rather than when it compiles: a copy of the workspace alone
/// (the process-spawn probe of `scripts/rust-gate.sh`) still builds.
fn table() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/characterization/own-pr.json");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// One answer of the table as the port gives it: `rc` 0 is the text, any other is a failed call
/// that printed the text. `{head}` and `{head8}` in it are the head of the pull request, `{verified}`
/// and `{verified8}` the head its receipt was earned at.
fn answer(v: &Value, head: &str) -> Result<String, GhFailure> {
    let text = subst(v["text"].as_str().expect("an answer has a text"), head);
    let rc = i32::try_from(v["rc"].as_i64().expect("an answer has an rc")).expect("a small rc");
    if rc == 0 { Ok(text) } else { Err(GhFailure { exit: rc, output: text }) }
}

/// A list of answers, one per call, and the last one again for every later call, as the bash stub
/// of `gate-own-pr.sh` answers (`cz_gh_seq`).
fn answers(v: &Value, head: &str) -> Script<Result<String, GhFailure>> {
    let given: Vec<_> =
        v.as_array().expect("a list of answers").iter().map(|a| answer(a, head)).collect();
    let last = given.last().expect("at least one answer").clone();
    Script::sequence(given.into_iter().chain(std::iter::repeat_n(last, 8)))
}

fn text<'v>(c: &'v Value, key: &str) -> &'v str {
    c[key].as_str().unwrap_or_else(|| panic!("{key} is a text"))
}

struct Row {
    name: String,
    case: Value,
    expect: Value,
}

fn rows() -> Vec<Row> {
    let table: Value = serde_json::from_str(&table()).expect("the table is JSON");
    let defaults = table["defaults"].as_object().expect("defaults").clone();
    table["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .map(|case| {
            let mut merged = defaults.clone();
            for (k, v) in case.as_object().expect("a case is an object") {
                merged.insert(k.clone(), v.clone());
            }
            Row {
                name: text(case, "name").to_string(),
                expect: case["expect"].clone(),
                case: Value::Object(merged),
            }
        })
        .collect()
}

fn facts(head: &str, state: MergeState, decision: &str, author: &str) -> UpdateFacts {
    UpdateFacts {
        head: head.to_string(),
        state,
        decision: decision.to_string(),
        author: author.to_string(),
        cross_repository: false,
        maintainer_can_modify: false,
    }
}

/// The world of one row, and the head the pull request is at.
fn world(c: &Value) -> (World, &'static str) {
    let mut w = World::new();
    if text(c, "post") == "off" {
        w.cfg.posting = Posting::Off;
    }
    let mut head = HEAD;
    match text(c, "receipt") {
        "head" => {}
        "none" => w.fs.remove(std::path::Path::new("/s/receipts/7.json")).unwrap(),
        moved @ ("moved-prod" | "moved-docs") => {
            head = NEW_HEAD;
            // The fake git answers the diff the gate asks over the production pathspecs: the file
            // a production change touched, or nothing for a change to the docs.
            let changed = if moved == "moved-prod" { "crates/x/src/lib.rs\n" } else { "" };
            w.git.script_rev_parse(Script::always(Ok(NEW_HEAD.into())));
            w.git.script_merge_base(Script::always(Some("base".into())));
            w.git.script_is_ancestor(Script::always(false));
            w.git.script_merge_tree(Script::always(Some("mergedtree".into())));
            w.git.script_diff_names(Script::always(Ok(changed.into())));
        }
        other => panic!("receipt {other}"),
    }
    w.gh.script_head(Script::always(Ok(head.into())));
    let state = MergeState::parse(text(c, "state"));
    let decision = text(c, "decision");
    if text(c, "verb") == "update" {
        let author = text(&c["author"], "text");
        w.gh.script_update_facts(Script::sequence([
            Ok(facts(head, state, decision, author)),
            Ok(facts(NEW_HEAD, MergeState::Clean, decision, author)),
        ]));
        w.gh.script_update_branch(Script::always(Ok(())));
    } else {
        w.gh.script_merge_state(Script::always(Ok(state.as_str().to_string())));
        w.gh.script_review_decision(Script::always(Ok(decision.to_string())));
        w.gh.script_author(Script::always(answer(&c["author"], head)));
    }
    w.gh.script_base_ref(Script::always(answer(&c["base"], head)));
    let types: &[&str] = if c["queue"].as_bool() == Some(true) {
        &["deletion", "merge_queue", "required_status_checks"]
    } else {
        &["deletion", "non_fast_forward", "pull_request", "required_status_checks"]
    };
    w.gh.script_branch_rules(Script::always(Ok(types.iter().map(|t| (*t).to_string()).collect())));
    w.gh.script_own_facts(answers(&c["own"], head));
    w.gh.script_head_branch(Script::always(answer(&c["head_ref"], head)));
    w.gh.script_branch_activity(Script::always(answer(&c["activity"], head)));
    // `reviews_seq`, where a row has it, answers the reviews call by call, as `own` does.
    let reviews = |a: &Value| answer(a, head).and_then(|t| crate::real::parse_reviews(&t));
    match c.get("reviews_seq").and_then(Value::as_array) {
        Some(seq) => {
            let given: Vec<_> = seq.iter().map(reviews).collect();
            let last = given.last().expect("at least one answer").clone();
            w.gh.script_reviews(Script::sequence(
                given.into_iter().chain(std::iter::repeat_n(last, 8)),
            ));
        }
        None => w.gh.script_reviews(Script::always(reviews(&c["reviews"]))),
    }
    w.gh.script_branch_protection(Script::always(answer(&c["protection"], head)));
    w.gh.script_all_rules(Script::always(answer(&c["rules"], head)));
    w.gh.script_repo_admin(Script::always(answer(&c["admin"], head)));
    w.gh.script_user_id(Script::always(answer(&c["user_id"], head)));
    // The rulesets of the pull_request rules that ask for a review, in the order the rules name
    // them, which is the order the gate reads them.
    let rulesets = c["rulesets"].as_object().expect("rulesets");
    let order: Vec<Result<String, GhFailure>> = answer(&c["rules"], head)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|r| {
            r["type"] == "pull_request"
                && r["parameters"]["required_approving_review_count"].as_u64() > Some(0)
        })
        .filter_map(|r| r["ruleset_id"].as_u64())
        .filter_map(|id| rulesets.get(&id.to_string()).map(|a| answer(a, head)))
        .collect();
    w.gh.script_ruleset_bypass(Script::sequence(order));
    // The changed files of the pull request, for path B's reserved-path read: its facts (`pull`,
    // or `pull_seq` where the answer differs from one call to the next) and its file list.
    w.cfg.reserved_paths = Some(text(c, "reserved").to_string());
    match c.get("pull_seq").and_then(Value::as_array) {
        Some(seq) => w.gh.script_approve_pull(answers(&Value::Array(seq.clone()), head)),
        None => w.gh.script_approve_pull(Script::always(answer(&c["pull"], head))),
    }
    w.gh.script_approve_files(Script::always(answer(&c["files"], head)));
    if text(c, "window") == "held" {
        w.helper.script_window_take(Script::always(Ok(WindowTake::Held {
            output: "the merge window held by run:other (run), \"merge #3\"; expires in 29m".into(),
        })));
    }
    w.gh.script_checks(Script::always(Ok(text(c, "checks").to_string())));
    w.gh.script_check_runs(Script::always(answer(&c["check_runs"], head)));
    w.gh.script_commit_statuses(Script::always(answer(&c["statuses"], head)));
    (w, head)
}

fn subst(line: &str, head: &str) -> String {
    line.replace("{head8}", &head[..8])
        .replace("{head}", head)
        .replace("{verified8}", &HEAD[..8])
        .replace("{verified}", HEAD)
}

/// What a row expects, against what the gate did. Every mismatch is one line.
fn check(row: &Row) -> Vec<String> {
    let (w, head) = world(&row.case);
    let verb = text(&row.case, "verb");
    let done = if verb == "update" { w.update() } else { w.merge() };
    let e = &row.expect;
    let mut bad = Vec::new();
    let rc = done.as_ref().map_or_else(|exit| exit.code, |()| 0);
    if Some(i64::from(rc)) != e["rc"].as_i64() {
        bad.push(format!("exit code {rc}, expected {}: {:?}", e["rc"], done.as_ref().err()));
    }
    if let Some(first) = e["stderr_first"].as_str() {
        let got = done.as_ref().err().map(|x| x.stderr.lines().next().unwrap_or("").to_string());
        let want = subst(first, head);
        if got.as_deref() != Some(want.as_str()) {
            bad.push(format!("first stderr line {got:?}, expected {want:?}"));
        }
    }
    let out = w.stdout();
    if e["stdout_empty"].as_bool() == Some(true) && !out.is_empty() {
        bad.push(format!("stdout is not empty: {out:?}"));
    }
    for line in e["stdout_has"].as_array().into_iter().flatten() {
        let want = subst(line.as_str().unwrap(), head);
        if !out.lines().any(|l| l == want) {
            bad.push(format!("stdout lacks the line {want:?}: {out:?}"));
        }
    }
    for t in e["stdout_lacks"].as_array().into_iter().flatten() {
        let t = subst(t.as_str().unwrap(), head);
        if out.contains(&t) {
            bad.push(format!("stdout holds {t:?}"));
        }
    }
    let calls = w.gh.calls();
    for t in e["gh_lacks"].as_array().into_iter().flatten() {
        let hit = |c: &GhCall| match t.as_str().unwrap() {
            "isDraft" => matches!(c, GhCall::OwnFacts(_)),
            "protection" => matches!(c, GhCall::BranchProtection(_)),
            "--admin" => matches!(c, GhCall::Merge { bypass: Bypass::Admin, .. }),
            "check-runs" => matches!(c, GhCall::CheckRuns(_)),
            "files" => matches!(c, GhCall::ApproveFiles(_)),
            other => panic!("gh_lacks {other} has no Rust reading"),
        };
        if calls.iter().any(hit) {
            bad.push(format!("a gh call holds {t}: {calls:?}"));
        }
    }
    if e["checks_last"].as_bool() == Some(true) {
        // The check runs and then the commit statuses of the head are the last two reads before
        // the merge, so nothing can change between them and the call.
        let at = calls.iter().position(|c| matches!(c, GhCall::Merge { .. }));
        match at.filter(|n| *n >= 2).map(|n| (&calls[n - 2], &calls[n - 1])) {
            Some((GhCall::CheckRuns(_), GhCall::CommitStatuses(_))) => {}
            other => bad.push(format!("the two calls before the merge are {other:?}")),
        }
    }
    let merges: Vec<&GhCall> = calls.iter().filter(|c| matches!(c, GhCall::Merge { .. })).collect();
    match e.get("merge") {
        Some(Value::Null) if !merges.is_empty() => bad.push(format!("merged: {merges:?}")),
        Some(Value::Array(flags)) => {
            let flag = |f: &str| flags.iter().any(|x| x.as_str() == Some(f));
            match merges.as_slice() {
                [GhCall::Merge { pr, head: at, landing, bypass }] => {
                    if pr.as_arg() != "7" || at.as_str() != head {
                        bad.push(format!("merged {pr} at {at}, expected 7 at {head}"));
                    }
                    if landing.deletes_branch() != flag("--delete-branch") {
                        bad.push(format!("landing {landing:?} against the flags {flags:?}"));
                    }
                    if (*bypass == Bypass::Admin) != flag("--admin") {
                        bad.push(format!("bypass {bypass:?} against the flags {flags:?}"));
                    }
                }
                other => bad.push(format!("expected one merge, got {other:?}")),
            }
        }
        _ => {}
    }
    if let Some(put) = e["put"].as_bool() {
        let n = calls.iter().filter(|c| matches!(c, GhCall::UpdateBranch { .. })).count();
        if n != usize::from(put) {
            bad.push(format!("{n} update-branch call(s), expected {}", usize::from(put)));
        }
    }
    bad
}

/// How many rows the table says it holds. A file cut short, or a row dropped by hand, changes the
/// number of rows and not this one.
fn declared_count() -> usize {
    let table: Value = serde_json::from_str(&table()).expect("the table is JSON");
    usize::try_from(table["count"].as_u64().expect("the table declares its count"))
        .expect("a count")
}

#[test]
fn the_table_holds_the_rows_it_declares_and_every_refusal_says_nothing_happened() {
    let rows = rows();
    assert_eq!(rows.len(), declared_count(), "the table declares another number of rows");
    let defaults_verb = "merge";
    for row in &rows {
        let e = &row.expect;
        if e["rc"].as_i64() == Some(0) {
            continue;
        }
        let verb = row.case["verb"].as_str().unwrap_or(defaults_verb);
        let says_nothing_happened = if verb == "update" {
            e["put"].as_bool() == Some(false)
        } else {
            e.get("merge").is_some_and(Value::is_null)
        };
        assert!(
            says_nothing_happened,
            "{:?} refuses and does not assert that no {} happened",
            row.name,
            if verb == "update" { "push" } else { "merge" }
        );
    }
}

#[test]
fn every_row_of_the_issue_331_table_holds_for_the_rust_gate() {
    let rows = rows();
    assert_eq!(rows.len(), declared_count(), "the table declares another number of rows");
    let mut failed = Vec::new();
    let mut ran = 0;
    for row in &rows {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(row)));
        ran += 1;
        match outcome {
            Ok(bad) if bad.is_empty() => {}
            Ok(bad) => failed.push(format!("{}\n    {}", row.name, bad.join("\n    "))),
            Err(_) => failed.push(format!("{}\n    panicked", row.name)),
        }
    }
    assert_eq!(ran, rows.len(), "a row did not run");
    assert!(
        failed.is_empty(),
        "{} of {} rows failed:\n{}",
        failed.len(),
        rows.len(),
        failed.join("\n")
    );
}
