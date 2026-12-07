//! The three facts `approve-runs` reads of the base branch before it lists a run (issue 333).
//!
//! Approving a fork's workflow run is safe while an approved run holds no secret and no write token. That
//! holds when
//!
//! 1. no workflow file names `pull_request_target` or `workflow_run` (a text match, so a comment trips it,
//!    which is the safe direction),
//! 2. every workflow file declares a top-level `permissions:` block, and
//! 3. the repository's default workflow token is read-only.
//!
//! This module holds the pure reads: what GitHub printed in, a decision out. The Rust twin has no YAML crate to
//! lean on, and the text match needs none: a line that starts with `permissions:` in column 0 is a top-level
//! key, because every line inside a block or a flow scalar of a mapping at column 0 is indented. A file that
//! hides its block behind a quoted key, a byte order mark or a bare carriage return fails the match and so is
//! refused, which is the safe direction too. The order of the calls is [`crate::Gate::approve_runs`].
//!
//! # Where a value from GitHub goes
//!
//! - A base branch name reaches a URL only as a [`BaseRef`]: `[A-Za-z0-9._/-]+`, the whole text.
//! - A workflow file name reaches a URL only as a [`WorkflowName`], which only [`read_workflow_list`] can make:
//!   `[A-Za-z0-9._-]+` ending in `.yml` or `.yaml`.
//! - A name or a type that is printed goes through [`esc`].

use crate::approve::esc;
use serde_json::Value;

/// A base branch name as it may reach a URL: `[A-Za-z0-9._/-]+`, the whole text. Anything else (a space, a
/// semicolon, an empty name) is refused before GitHub is asked anything about the branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseRef(String);

impl BaseRef {
    /// `Some` when the text is a plain branch name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let plain = !text.is_empty()
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'));
        plain.then(|| Self(text.to_string()))
    }

    /// The branch name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A workflow file name: `[A-Za-z0-9._-]+` ending in `.yml` or `.yaml`, in any case. [`read_workflow_list`] is
/// the only way to make one, so [`crate::GhPort::workflow_at_base`] cannot be asked for a path that was not
/// listed as a plain file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowName(String);

impl WorkflowName {
    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What the listing of `.github/workflows` holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowList {
    /// Every `.yml` and `.yaml` entry, each a plain file, in name order. Never empty.
    Names(Vec<WorkflowName>),
    /// The text is not a list of entries that each have a text `name` and a text `type`.
    Unreadable,
    /// The directory lists no `.yml` or `.yaml` entry, so there is nothing for the checks to hold on.
    NoneListed,
    /// The first entry, in name order, that is named like a workflow and cannot be read as one: `shown` is its
    /// escaped name and `why` the words that go in brackets after it.
    Entry { shown: String, why: String },
}

/// Is the name one GitHub would take for a workflow file? `.yml` and `.yaml` in any case. A file named only
/// `.yml` counts: the bash program matches `\.ya?ml\Z`, and `Path::extension` reads no extension there.
#[allow(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "the name is lowered first, and Path::extension reads no extension in the name `.yml`"
)]
fn is_workflow_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".yml") || lower.ends_with(".yaml")
}

/// `[A-Za-z0-9._-]+`, the whole name.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Reads `gh api repos/R/contents/.github/workflows?ref=B`. Entries are taken in name order (then type order),
/// whatever order GitHub listed them in; an entry whose name does not end in `.yml` or `.yaml` is no workflow
/// and is left alone.
#[must_use]
pub fn read_workflow_list(text: &str) -> WorkflowList {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return WorkflowList::Unreadable;
    };
    let mut rows: Vec<(&str, &str)> = Vec::new();
    for item in &items {
        let Some(entry) = item.as_object() else { return WorkflowList::Unreadable };
        let (Some(Value::String(name)), Some(Value::String(kind))) =
            (entry.get("name"), entry.get("type"))
        else {
            return WorkflowList::Unreadable;
        };
        rows.push((name, kind));
    }
    rows.sort_unstable();
    let mut names = Vec::new();
    for (name, kind) in rows {
        if !is_workflow_name(name) {
            continue;
        }
        if !is_plain_name(name) {
            return WorkflowList::Entry {
                shown: esc(name, 120),
                why: "its name is not a plain file name".to_string(),
            };
        }
        if kind != "file" {
            return WorkflowList::Entry {
                shown: esc(name, 120),
                why: format!("its type is {}, not file", esc(kind, 30)),
            };
        }
        names.push(WorkflowName(name.to_string()));
    }
    if names.is_empty() { WorkflowList::NoneListed } else { WorkflowList::Names(names) }
}

/// Why a workflow file fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowFault {
    /// The file names this trigger, `pull_request_target` or `workflow_run`.
    Trigger(&'static str),
    /// No line of the file starts with `permissions:` in column 0.
    NoPermissions,
}

/// The triggers a fork's run must never be approved beside, in the order they are looked for.
const TRIGGERS: [&str; 2] = ["pull_request_target", "workflow_run"];

/// Checks one workflow file as GitHub sent it. The trigger match comes first and looks at every byte: a
/// comment, a string and a key all trip it, in any case of ASCII letters.
#[must_use]
pub fn check_workflow(text: &str) -> Option<WorkflowFault> {
    let lower = text.to_ascii_lowercase();
    if let Some(word) = TRIGGERS.iter().copied().find(|word| lower.contains(*word)) {
        return Some(WorkflowFault::Trigger(word));
    }
    // A top-level key is a line that starts in column 0. The key ends at the colon, and a value, a line end
    // (a bare `\n`, a `\r\n`) or the end of the file follows it: `permissions:read` is one word.
    let has_block = text.split('\n').any(|line| {
        line.strip_prefix("permissions:")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '\r']))
    });
    if has_block { None } else { Some(WorkflowFault::NoPermissions) }
}

/// What `gh api repos/R/actions/permissions/workflow` says about the default token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenRead {
    /// `default_workflow_permissions` is `read`.
    ReadOnly,
    /// `default_workflow_permissions` is `write`.
    Write,
    /// Anything else: not JSON, not an object, no such field, or a value that is neither `read` nor `write`.
    Unreadable,
}

/// Reads the answer. Only the two values GitHub documents are values.
#[must_use]
pub fn read_token(text: &str) -> TokenRead {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(text) else {
        return TokenRead::Unreadable;
    };
    match fields.get("default_workflow_permissions").and_then(Value::as_str) {
        Some("read") => TokenRead::ReadOnly,
        Some("write") => TokenRead::Write,
        _ => TokenRead::Unreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listing(entries: &[(&str, &str)]) -> String {
        Value::Array(entries.iter().map(|(n, t)| json!({"name": n, "type": t})).collect())
            .to_string()
    }

    fn names(list: &WorkflowList) -> Vec<&str> {
        match list {
            WorkflowList::Names(found) => found.iter().map(WorkflowName::as_str).collect(),
            other => panic!("not a list of names: {other:?}"),
        }
    }

    #[test]
    fn a_base_branch_is_a_plain_name_and_nothing_else() {
        for good in ["main", "release/1.2", "a_b-c.d", "x"] {
            assert_eq!(BaseRef::parse(good).unwrap().as_str(), good);
        }
        for bad in ["", "a b", "x;y", "a\nb", "é", "a?b", "a#b", "a&b", "a%2f"] {
            assert_eq!(BaseRef::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_listing_yields_every_yml_and_yaml_file_in_name_order_in_any_case() {
        let text = listing(&[
            ("z.yml", "file"),
            ("README.md", "file"),
            ("b.YAML", "file"),
            ("a.Yml", "file"),
            ("x.yml.bak", "file"),
            ("sub", "dir"),
        ]);
        assert_eq!(names(&read_workflow_list(&text)), ["a.Yml", "b.YAML", "z.yml"]);
    }

    #[test]
    fn a_file_named_only_dot_yml_is_a_workflow_name() {
        assert_eq!(names(&read_workflow_list(&listing(&[(".yml", "file")]))), [".yml"]);
    }

    #[test]
    fn a_listing_that_is_not_entries_with_a_text_name_and_type_is_unreadable() {
        for bad in [
            "",
            "not json",
            "{}",
            r#"{"message":"Not Found"}"#,
            "null",
            "[1]",
            r#"[{"name":"a.yml"}]"#,
            r#"[{"type":"file"}]"#,
            r#"[{"name":7,"type":"file"}]"#,
            r#"[{"name":"a.yml","type":null}]"#,
        ] {
            assert_eq!(read_workflow_list(bad), WorkflowList::Unreadable, "{bad:?}");
        }
    }

    #[test]
    fn a_listing_with_no_workflow_entry_lists_none_and_an_empty_listing_too() {
        assert_eq!(read_workflow_list("[]"), WorkflowList::NoneListed);
        let text = listing(&[("README.md", "file"), ("a.yml", "dir")]);
        assert!(matches!(read_workflow_list(&text), WorkflowList::Entry { .. }));
        assert_eq!(
            read_workflow_list(&listing(&[("README.md", "file"), ("notes", "file")])),
            WorkflowList::NoneListed
        );
    }

    #[test]
    fn a_workflow_entry_that_is_not_a_file_or_has_an_odd_name_is_named_escaped() {
        let symlink = listing(&[("ci.yml", "file"), ("docs.yaml", "symlink")]);
        assert_eq!(
            read_workflow_list(&symlink),
            WorkflowList::Entry {
                shown: "docs.yaml".into(),
                why: "its type is symlink, not file".into()
            }
        );
        let odd = listing(&[("a b\n.yml", "file")]);
        assert_eq!(
            read_workflow_list(&odd),
            WorkflowList::Entry {
                shown: "a b\\x0a.yml".into(),
                why: "its name is not a plain file name".into()
            }
        );
        // an entry that is no workflow is never judged, whatever its name holds
        let ignored = listing(&[("a b\n.md", "symlink"), ("ok.yml", "file")]);
        assert_eq!(names(&read_workflow_list(&ignored)), ["ok.yml"]);
    }

    #[test]
    fn the_first_bad_entry_in_name_order_is_the_one_named() {
        let text = listing(&[("z.yml", "symlink"), ("a b.yml", "file")]);
        match read_workflow_list(&text) {
            WorkflowList::Entry { shown, .. } => assert_eq!(shown, "a b.yml"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_trigger_word_anywhere_in_the_text_is_a_fault_and_pull_request_target_comes_first() {
        let with_permissions = |body: &str| format!("{body}\npermissions:\n  contents: read\n");
        assert_eq!(
            check_workflow(&with_permissions("on:\n  pull_request_target:")),
            Some(WorkflowFault::Trigger("pull_request_target"))
        );
        assert_eq!(
            check_workflow(&with_permissions("# workflow_run was here")),
            Some(WorkflowFault::Trigger("workflow_run"))
        );
        assert_eq!(
            check_workflow(&with_permissions("workflow_run\nPULL_REQUEST_TARGET")),
            Some(WorkflowFault::Trigger("pull_request_target"))
        );
        assert_eq!(check_workflow(&with_permissions("on:\n  pull_request:")), None);
        assert_eq!(check_workflow(&with_permissions("on: pull_request_targe")), None);
    }

    #[test]
    fn a_top_level_permissions_key_is_a_line_that_starts_with_it_followed_by_a_gap_or_the_end() {
        for ok in [
            "permissions:\n  contents: read",
            "name: x\npermissions:\n",
            "name: x\r\npermissions:\r\n  contents: read\r\n",
            "permissions: {}",
            "permissions: read-all",
            "permissions:\t{}",
            "permissions:",
            "permissions: # none",
        ] {
            assert_eq!(check_workflow(ok), None, "{ok:?}");
        }
        for bad in [
            "",
            "name: x",
            "  permissions:\n    contents: read",
            "jobs:\n  a:\n    permissions:\n      contents: read",
            "#permissions:\n",
            "# permissions:\n",
            "permissions:read\n",
            "permissionsx: {}\n",
            "Permissions:\n",
            "\"permissions\":\n",
            "x: permissions:\n",
            "\u{feff}permissions:\n",
            "a\rpermissions:\n",
        ] {
            assert_eq!(check_workflow(bad), Some(WorkflowFault::NoPermissions), "{bad:?}");
        }
    }

    #[test]
    fn the_token_is_read_or_write_and_everything_else_is_unreadable() {
        let setting = |v: &str| format!(r#"{{"default_workflow_permissions":{v}}}"#);
        assert_eq!(read_token(&setting(r#""read""#)), TokenRead::ReadOnly);
        assert_eq!(read_token(&setting(r#""write""#)), TokenRead::Write);
        for bad in [
            setting(r#""Read""#),
            setting(r#""""#),
            setting("null"),
            setting("true"),
            setting(r#"["read"]"#),
            "{}".to_string(),
            "[]".to_string(),
            r#""read""#.to_string(),
            "not json".to_string(),
            String::new(),
        ] {
            assert_eq!(read_token(&bad), TokenRead::Unreadable, "{bad:?}");
        }
        let full =
            r#"{"default_workflow_permissions":"read","can_approve_pull_request_reviews":false}"#;
        assert_eq!(read_token(full), TokenRead::ReadOnly);
    }
}
