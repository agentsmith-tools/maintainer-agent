//! The two refusals of the sandbox that the bash prints in `cmd_verify`, compared with the
//! text of the bash gate, so a change to the Rust side turns a test red.
//!
//! The bash gate is not read at test time. `tests/golden/cmd_verify.txt` holds the two literals,
//! one per line (a newline is written `\n`, a backslash `\\`). A run with `MX_RECORD_GOLDEN=1`
//! reads `bin/maintainer-merge` of `MX_TREE` (default: this checkout), compares the literals with
//! the file and fails when they differ; it rewrites the file only when `MX_RECORD_GOLDEN_REPLACE=1`
//! is set as well.

use mx_sandbox::SandboxError;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const STARTS: [&str; 2] = ["die \"the mutation changed nothing", "say \"note: "];

fn golden_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/cmd_verify.txt")
}

fn flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| value == "1")
}

/// The literal between `start` and the next `"` that ends a bash string.
fn literal(source: &str, start: &str) -> String {
    let from = source.find(start).unwrap_or_else(|| panic!("no {start:?} in bin/maintainer-merge"));
    let body = &source[from + start.len()..];
    body[..body.find("\"\n").unwrap()].to_string()
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n")
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            other => panic!("a bad escape {other:?} in {}", golden_path().display()),
        }
    }
    out
}

/// The two literals, in the order of `STARTS`.
fn literals() -> &'static [String] {
    static LITERALS: OnceLock<Vec<String>> = OnceLock::new();
    LITERALS.get_or_init(|| {
        let path = golden_path();
        if flag("MX_RECORD_GOLDEN") {
            let tree = std::env::var("MX_TREE").map_or_else(
                |_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."),
                PathBuf::from,
            );
            let bash = tree.join("bin/maintainer-merge");
            let source = std::fs::read_to_string(&bash)
                .unwrap_or_else(|e| panic!("cannot record: {} is unreadable: {e}", bash.display()));
            let found: Vec<String> = STARTS.iter().map(|start| literal(&source, start)).collect();
            let mut text = String::new();
            for literal in &found {
                text.push_str(&escape(literal));
                text.push('\n');
            }
            match std::fs::read_to_string(&path) {
                Ok(old) if old == text => {}
                Ok(_) if !flag("MX_RECORD_GOLDEN_REPLACE") => panic!(
                    "the messages of {} differ from {}; read the difference, then run again with MX_RECORD_GOLDEN_REPLACE=1 to replace the file",
                    bash.display(),
                    path.display()
                ),
                _ => {
                    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    std::fs::write(&path, &text).unwrap();
                }
            }
            return found;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!("{} is unreadable ({e}); record it with MX_RECORD_GOLDEN=1", path.display())
        });
        let found: Vec<String> = text.lines().map(unescape).collect();
        assert_eq!(found.len(), STARTS.len(), "the golden file holds {} literals", found.len());
        found
    })
}

#[test]
fn an_unchanged_tree_refuses_with_the_die_text_of_cmd_verify_byte_for_byte() {
    let text = literals()[0].clone();
    let want = format!("the mutation changed nothing{text}")
        .replace("$(suite_mutate_glob | tr '\\n' ' ')", "*.sh *.py")
        .replace("$pr", "7");
    let got =
        SandboxError::NothingChanged { globs: vec!["*.sh".into(), "*.py".into()] }.message("7");
    assert_eq!(got, want);
}

#[test]
fn a_tree_git_cannot_index_prints_the_note_of_cmd_verify_byte_for_byte() {
    let text = literals()[1].clone();
    // `say` adds two spaces before the first line.
    assert_eq!(SandboxError::IndexNotSeeded.to_string(), format!("note: {text}"));
}

#[test]
fn every_other_error_prints_the_same_with_or_without_a_pull_request() {
    let e = SandboxError::ReadTree { rev: "v-7".into() };
    assert_eq!(e.message("7"), e.to_string());
}
