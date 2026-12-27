//! `release-plan` over a scripted process fake, held to the table it shares with
//! the bash program: `release_plan_cases.json` (issue 339).

mod common;

use common::{Rig, Scratch, args, settings_with};
use mx_repo::plan::cmd_release_plan;
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

const TABLE: &str = include_str!("release_plan_cases.json");
const HEAD: &str = "# Changelog\n\n## [Unreleased]\n\n";
const TAIL: &str = "\n\n## [0.1.0] - 2026-01-01\n\n- first\n";

fn sha(n: usize) -> String {
    format!("{n:040x}")
}

fn role(login: &str) -> Option<&'static str> {
    match login {
        "boss" => Some("admin"),
        "keeper" => Some("maintain"),
        "writer" => Some("write"),
        "outsider" => Some("read"),
        _ => None,
    }
}

fn blame_of(commit: &str, text: &str) -> String {
    let mut out = String::new();
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let _ = write!(out, "{commit} {n} {n} 1\nfilename f\n\t{line}\n");
    }
    out
}

/// One call that answers `value`, or fails when the case says `what` is unreadable.
fn answer(rig: &Rig, case: &Value, argv: &[&str], value: &Value, what: &str) {
    if case["fail"] == what {
        rig.reply(argv, 1, "", "HTTP 502: stub failure\n");
    } else {
        rig.ok(argv, &value.to_string());
    }
}

/// The blame, pull request and permission answers of each source of a case.
fn script_provenance(rig: &Rig, case: &Value, texts: &[(String, String)]) {
    for (i, (source, author)) in case["authors"].as_object().expect("authors").iter().enumerate() {
        let commit = sha(300 + i);
        let path =
            if source == "CHANGELOG.md" { source.clone() } else { format!("changelog.d/{source}") };
        let text = texts.iter().find(|(name, _)| name == source).map_or("", |(_, t)| t.as_str());
        rig.ok(
            &["git", "blame", "--porcelain", "origin/main", "--", &path],
            &blame_of(&commit, text),
        );
        let items = author.as_str().map_or_else(Vec::new, |login| {
            vec![json!({"number": 20 + i, "merged_at": "2026-01-01T00:00:00Z",
                "base": {"ref": "main"}, "user": {"login": login}})]
        });
        answer(
            rig,
            case,
            &["gh", "api", &format!("repos/o/r/commits/{commit}/pulls")],
            &Value::Array(items),
            "pulls",
        );
        if let Some((login, name)) = author.as_str().and_then(|l| role(l).map(|r| (l, r))) {
            let path = format!("repos/o/r/collaborators/{login}/permission");
            answer(rig, case, &["gh", "api", &path], &json!({"role_name": name}), "permission");
        }
    }
}

/// Scripts the answers one case of the table describes.
fn rig(case: &Value) -> Rig {
    let rig = Rig::new();
    let fail = case["fail"].as_str().unwrap_or_default();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("a clock").as_secs();
    let mut listed = String::new();
    let mut merged = String::new();
    for tag in case["tags"].as_array().expect("tags") {
        let (name, age) = (tag[0].as_str().expect("name"), tag[1].as_u64().expect("age"));
        let _ = writeln!(listed, "{name} {}", now - age * 3600 - 1800);
        let _ = writeln!(merged, "{name}");
    }
    if let Some(side) = case["side_tag"].as_str() {
        let _ = writeln!(listed, "{side} {}", now - 60);
    }
    rig.ok(&["git", "fetch", "-q", "--tags", "origin"], "");
    let all =
        ["git", "for-each-ref", "--format=%(refname:strip=2) %(creatordate:unix)", "refs/tags"];
    match fail {
        "for-each-ref" => rig.reply(&all, 128, "", "fatal: stub failure\n"),
        "tag-warning" => rig.reply(&all, 0, &listed, "warning: ignoring broken ref x\n"),
        _ => rig.ok(&all, &listed),
    }
    rig.ok(
        &[
            "git",
            "for-each-ref",
            "--merged=origin/main",
            "--format=%(refname:strip=2)",
            "refs/tags",
        ],
        &merged,
    );
    answer(
        &rig,
        case,
        &["gh", "api", "repos/o/r/labels/security"],
        &json!({"name": "security"}),
        "label",
    );

    let changelog = match (case["raw_changelog"].as_str(), case["changelog"].as_str()) {
        (Some(raw), _) => Some(raw.to_string()),
        (None, Some("")) => Some(format!("{HEAD}{}", TAIL.trim_start_matches('\n'))),
        (None, Some(body)) => Some(format!("{HEAD}{body}{TAIL}")),
        (None, None) => None,
    };
    let blob = ["git", "cat-file", "blob", "origin/main:CHANGELOG.md"];
    match &changelog {
        Some(text) => rig.ok(&blob, text),
        None => rig.reply(&blob, 128, "", "fatal: path 'CHANGELOG.md' does not exist\n"),
    }
    let mut listing = String::new();
    let mut texts = vec![("CHANGELOG.md".to_string(), changelog.unwrap_or_default())];
    for (i, (name, text)) in case["fragments"].as_object().expect("fragments").iter().enumerate() {
        let id = sha(100 + i);
        let text = format!("{}\n", text.as_str().expect("text"));
        let _ = write!(listing, "100644 blob {id}\tchangelog.d/{name}\0");
        rig.ok(&["git", "cat-file", "blob", &id], &text);
        texts.push((name.clone(), text));
    }
    rig.ok(&["git", "ls-tree", "-z", "origin/main", "--", "changelog.d/"], &listing);

    let mut since = String::new();
    let mut marked = Vec::new();
    for (i, pull) in case["labelled"].as_array().expect("labelled").iter().enumerate() {
        let commit = sha(200 + i);
        if pull["released"] != true {
            let _ = writeln!(since, "{commit}");
        }
        marked.push(json!({"number": pull["number"], "title": pull["title"],
            "author": {"login": pull["author"]}, "mergeCommit": {"oid": commit}}));
    }
    let last =
        case["tags"].as_array().and_then(|t| t.last()).map_or("", |t| t[0].as_str().unwrap_or(""));
    rig.ok(&["git", "rev-list", &format!("{last}..origin/main")], &since);
    let listing_call = [
        "gh",
        "pr",
        "list",
        "--repo",
        "o/r",
        "--state",
        "merged",
        "--base",
        "main",
        "--label",
        "security",
        "--limit",
        "1000",
        "--json",
        "number,title,author,mergeCommit",
    ];
    answer(&rig, case, &listing_call, &Value::Array(marked), "pr-list");

    script_provenance(&rig, case, &texts);
    rig
}

fn run_case(case: &Value, words: &[String]) -> (common::Outcome, Rig) {
    let scratch = Scratch::new("plan");
    let repo = scratch.dir("repo");
    let mut tunables = vec![
        ("RELEASE_MIN_ENTRIES", "1"),
        ("RELEASE_GAP_PERCENT", "50"),
        ("GH_LIST_LIMIT", "1000"),
    ];
    for (key, value) in case["profile"].as_object().expect("profile") {
        let value = value.as_str().expect("a value");
        match tunables.iter_mut().find(|(name, _)| name == key) {
            Some(slot) => slot.1 = value,
            None => tunables.push((key.as_str(), value)),
        }
    }
    let settings = settings_with(&repo, "/state", "on", &tunables);
    let scripted = rig(case);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let got = scripted.run(&[], |ctx| {
        cmd_release_plan(ctx, &settings, &args(&words)).unwrap_or_else(|stop| stop.0)
    });
    (got, scripted)
}

/// The problems with one run of one case, empty when it is what the table says.
fn check(case: &Value, got: &common::Outcome) -> Vec<String> {
    let want = &case["expect"];
    if i64::from(got.code) != want["exit"].as_i64().expect("exit") {
        return vec![format!("exit {}: {} {}", got.code, got.out, got.err)];
    }
    let mut problems = Vec::new();
    if got.code != 0 {
        if !got.out.is_empty() || !got.err.contains(want["error"].as_str().expect("error")) {
            problems.push(format!("wrong refusal: {} {}", got.out, got.err));
        }
        return problems;
    }
    let plan: Value = serde_json::from_str(&got.out).expect("the plan is JSON");
    for key in ["decision", "next_version", "bump"] {
        if plan[key] != want[key] {
            problems
                .push(format!("{key} is {}, want {}: {}", plan[key], want[key], plan["reasons"]));
        }
    }
    if let Some(forces) = want.get("forces") {
        let got: Vec<Value> = plan["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .filter(|e| e["section"] == "Security")
            .map(|e| e["forces_release"].clone())
            .collect();
        if Value::Array(got.clone()) != *forces {
            problems.push(format!("forces_release is {got:?}, want {forces}"));
        }
    }
    problems
}

fn cases() -> Vec<Value> {
    serde_json::from_str(TABLE).expect("the table is JSON")
}

#[test]
fn every_case_of_the_table() {
    let mut failures = Vec::new();
    for case in cases() {
        let words: Vec<String> = serde_json::from_value(case["args"].clone()).expect("args");
        let (got, _) = run_case(&case, &words);
        for problem in check(&case, &got) {
            failures.push(format!("[{}] {problem}", case["name"].as_str().expect("name")));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_bump_needs_its_reason_and_an_unknown_word_is_refused_before_anything_runs() {
    let case = &cases()[2];
    for words in [
        &["--bump", "patch"][..],
        &["--reason", "x"],
        &["--bump", "huge", "--reason", "x"],
        &["--bump", "patch", "--reason", ""],
        &["now"],
    ] {
        let words: Vec<String> = words.iter().map(ToString::to_string).collect();
        let (got, rig) = run_case(case, &words);
        assert_eq!((got.code, got.out.as_str()), (64, ""), "{words:?}");
        assert!(rig.argvs().is_empty(), "{words:?}");
    }
}

#[test]
fn a_listing_as_long_as_the_limit_is_refused() {
    let mut case = cases()
        .into_iter()
        .find(|c| c["name"] == "labelled merge with no entry")
        .expect("the case");
    case["profile"]["GH_LIST_LIMIT"] = json!("1");
    let scratch = Scratch::new("plan-limit");
    let repo = scratch.dir("repo");
    let rig = rig(&case);
    rig.ok(
        &[
            "gh",
            "pr",
            "list",
            "--repo",
            "o/r",
            "--state",
            "merged",
            "--base",
            "main",
            "--label",
            "security",
            "--limit",
            "1",
            "--json",
            "number,title,author,mergeCommit",
        ],
        "[{}]",
    );
    let settings = settings_with(
        &repo,
        "/state",
        "on",
        &[("RELEASE_MIN_ENTRIES", "1"), ("RELEASE_GAP_PERCENT", "50"), ("GH_LIST_LIMIT", "1")],
    );
    let got = rig.run(&[], |ctx| cmd_release_plan(ctx, &settings, &[]).unwrap_or_else(|s| s.0));
    assert_eq!(got.code, 1);
    assert!(got.err.contains("may be cut"), "{}", got.err);
}
