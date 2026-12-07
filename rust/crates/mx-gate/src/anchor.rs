//! Test helpers that compare our messages with the messages of the bash gate.
//!
//! The bash gate is not read at test time. `tests/golden/messages.txt` holds what the tests need from
//! `bin/maintainer-merge`: the literals of its `die`, `say` and `refuse3` calls, the two reason tables of
//! its workflow classifier, and the printf of its usage error. A run with `MX_RECORD_GOLDEN=1` reads
//! `bin/maintainer-merge` of `MX_TREE` (default: this checkout), compares it with the file, and fails when
//! they differ; it rewrites the file only when `MX_RECORD_GOLDEN_REPLACE=1` is set too, so a changed bash
//! message cannot overwrite the frozen text unseen.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::OnceLock;

/// The call prefixes whose string literal is a message of the bash gate.
const KEYWORDS: [&str; 8] = [
    "die \"",
    "say \"",
    // `update_refuse3 "$pr" "<why>"` prints `will not update #N: <why>` and exits 3, and
    // `refuse3 "$verb" "$pr" "<why>"` prints `will not <verb> #N: <why>` and exits 3.
    "update_refuse3 \"$pr\" \"",
    "refuse3 \"$verb\" \"$pr\" \"",
    // `approve-runs` names its verb in words: `refuse3 "approve runs of" "$pr" "<why>"` and, from
    // `approve_left3`, the same with `"$1"` for the pull request.
    "refuse3 \"approve runs of\" \"$pr\" \"",
    "refuse3 \"approve runs of\" \"$1\" \"",
    // `verify-workflows` names its verb in words too.
    "refuse3 \"verify the workflows of\" \"$pr\" \"",
    // `lease_ask "<first line>" ...` is what a missing `maintainer` helper dies with, ahead of the
    // two lines `lease_ask` adds.
    "lease_ask \"",
];

const TABLE: &str = "table";
const USAGE_PRINTF: &str = "usage-printf";

/// What the tests read from the bash gate, by group.
struct Frozen {
    groups: BTreeMap<String, Vec<String>>,
}

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/messages.txt")
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out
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
            Some('0') => out.push('\0'),
            other => panic!("a bad escape {other:?} in {}", golden_path().display()),
        }
    }
    out
}

/// The frozen text of the groups, from the bash source.
fn read_source(source: &str) -> Frozen {
    let mut groups = BTreeMap::new();
    for keyword in KEYWORDS {
        groups.insert(keyword.to_string(), bash_whole_literals(source, keyword));
    }
    // The workflow classifier's reason tables: `"code": "why",` lines.
    let table = source
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('"') && line.contains("\": \"") && line.ends_with("\","))
        .map(str::to_string)
        .collect();
    groups.insert(TABLE.to_string(), table);
    let printf = source
        .lines()
        .filter(|line| line.contains("printf 'maintainer-merge: APPROVE_RUNS must be 0 or 1"))
        .map(|line| line.trim().to_string())
        .collect();
    groups.insert(USAGE_PRINTF.to_string(), printf);
    Frozen { groups }
}

fn serialize(frozen: &Frozen) -> String {
    let mut out = String::new();
    for (name, lines) in &frozen.groups {
        let _ = writeln!(out, "@@ {}", escape(name));
        for line in lines {
            let _ = writeln!(out, "{}", escape(line));
        }
    }
    out
}

fn parse(text: &str) -> Frozen {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("@@ ") {
            let name = unescape(name);
            groups.insert(name.clone(), Vec::new());
            current = Some(name);
        } else {
            let name = current.as_ref().expect("a line before any group in the golden file");
            groups.get_mut(name).expect("the group exists").push(unescape(line));
        }
    }
    Frozen { groups }
}

fn flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| value == "1")
}

fn frozen() -> &'static Frozen {
    static FROZEN: OnceLock<Frozen> = OnceLock::new();
    FROZEN.get_or_init(|| {
        let path = golden_path();
        if flag("MX_RECORD_GOLDEN") {
            let tree = std::env::var("MX_TREE").map_or_else(
                |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."),
                PathBuf::from,
            );
            let bash = tree.join("bin/maintainer-merge");
            let source = std::fs::read_to_string(&bash)
                .unwrap_or_else(|e| panic!("cannot record: {} is unreadable: {e}", bash.display()));
            let recorded = serialize(&read_source(&source));
            match std::fs::read_to_string(&path) {
                Ok(old) if old == recorded => {}
                Ok(_) if !flag("MX_RECORD_GOLDEN_REPLACE") => panic!(
                    "the messages of {} differ from {}; read the difference, then run again with MX_RECORD_GOLDEN_REPLACE=1 to replace the file",
                    bash.display(),
                    path.display()
                ),
                _ => {
                    std::fs::create_dir_all(path.parent().expect("a parent")).expect("the golden directory");
                    std::fs::write(&path, &recorded).expect("the golden file");
                }
            }
            return parse(&recorded);
        }
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!("{} is unreadable ({e}); record it with MX_RECORD_GOLDEN=1", path.display())
        });
        parse(&text)
    })
}

fn group(name: &str) -> &'static [String] {
    frozen()
        .groups
        .get(name)
        .unwrap_or_else(|| panic!("the golden file has no group {name:?}"))
        .as_slice()
}

/// Every `die "..."` literal of the bash gate, whole, with each expansion as a NUL.
pub(crate) fn die_literals() -> Vec<String> {
    group(KEYWORDS[0]).to_vec()
}

/// Does a line of the bash gate's reason tables contain `line`?
pub(crate) fn table_has(line: &str) -> bool {
    let lines = group(TABLE);
    assert!(lines.len() > 20, "the golden file holds {} table lines", lines.len());
    lines.iter().any(|held| held.contains(line))
}

/// The printf line of the bash usage error for `APPROVE_RUNS`.
pub(crate) fn usage_printf_lines() -> &'static [String] {
    group(USAGE_PRINTF)
}

/// Every `keyword "..."` literal of the bash source, whole, with each
/// expansion (`$x`, `${x}`, `$(...)`) turned into a NUL.
pub(crate) fn bash_whole_literals(source: &str, keyword: &str) -> Vec<String> {
    let bytes: Vec<char> = source.chars().collect();
    let mut lines = Vec::new();
    let mut from = 0;
    while let Some(at) = source[from..].find(keyword) {
        let start_byte = from + at;
        let prev = source[..start_byte].chars().next_back();
        from = start_byte + keyword.len();
        if prev.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let start = source[..from].chars().count();
        let mut text = String::new();
        let mut depth = 0_usize;
        let mut i = start;
        while i < bytes.len() {
            let c = bytes[i];
            if c == '\\' && depth == 0 {
                // \` \" \$ and \\ stand for the character after the backslash.
                if let Some(next) = bytes.get(i + 1) {
                    text.push(*next);
                }
                i += 2;
                continue;
            }
            if depth == 0 && c == '"' {
                break;
            }
            if c == '$' && bytes.get(i + 1) == Some(&'(') {
                if depth == 0 {
                    text.push('\0');
                }
                depth += 1;
                i += 2;
                continue;
            }
            if depth > 0 {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                i += 1;
                continue;
            }
            if c == '$' && bytes.get(i + 1) == Some(&'{') {
                while i < bytes.len() && bytes[i] != '}' {
                    i += 1;
                }
                text.push('\0');
                i += 1;
                continue;
            }
            if c == '$'
                && bytes
                    .get(i + 1)
                    .is_some_and(|n| n.is_ascii_alphanumeric() || *n == '_' || *n == '#')
            {
                i += 1;
                while bytes.get(i).is_some_and(|n| n.is_ascii_alphanumeric() || *n == '_') {
                    i += 1;
                }
                text.push('\0');
                continue;
            }
            text.push(c);
            i += 1;
        }
        lines.push(text);
    }
    lines
}

/// Does `text` match a bash line whose expansions are wildcards?
pub(crate) fn matches_bash_line(bash: &str, text: &str) -> bool {
    let pieces: Vec<&str> = bash.split('\0').collect();
    let (first, rest) = pieces.split_first().expect("split yields one piece");
    let Some(mut remaining) = text.strip_prefix(first) else { return false };
    if rest.is_empty() {
        return remaining.is_empty();
    }
    let (last, middle) = rest.split_last().expect("rest is not empty");
    for piece in middle {
        let Some(at) = remaining.find(piece) else { return false };
        remaining = &remaining[at + piece.len()..];
    }
    remaining.ends_with(last)
}

/// The `die` and `say` literals of the bash gate, split into lines, that hold at least five
/// characters of text. A line that is only an expansion matches anything, so it is left out.
pub(crate) fn strong_lines() -> Vec<String> {
    let mut lines = Vec::new();
    for keyword in KEYWORDS {
        for literal in group(keyword) {
            lines.extend(literal.split('\n').map(str::to_string));
        }
    }
    let strong: Vec<String> =
        lines.into_iter().filter(|line| line.replace('\0', "").trim().len() >= 5).collect();
    assert!(strong.len() > 100, "the golden file holds {} lines; it holds nothing", strong.len());
    strong
}

/// Every static line of every text must be a line of a `die` or `say` of the bash gate.
/// A sample value is written `\u{27e6}name\u{27e7}`; a line that holds nothing else is a value and is skipped.
pub(crate) fn check_static_lines(texts: &[String]) {
    let strong = strong_lines();
    let mut checked = 0;
    for text in texts {
        for line in text.split('\n') {
            // A message this port adds has no bash line (decision P30-21).
            if line.contains("is not owner/repo[/dir] with plain segments") {
                continue;
            }
            let whole = line;
            let line = strip_refuse3(line);
            let mut bare = String::new();
            let mut in_value = false;
            for c in line.chars() {
                match c {
                    '\u{27e6}' => in_value = true,
                    '\u{27e7}' => in_value = false,
                    _ if !in_value => bare.push(c),
                    _ => {}
                }
            }
            if bare.trim().is_empty() {
                continue;
            }
            // `will not merge #7: another actor has leased it.` is `lease_gate`'s whole line, and
            // `will not update #7: <why>` is `refuse3`'s prefix on a line that is only `<why>`.
            assert!(
                strong
                    .iter()
                    .any(|bash| matches_bash_line(bash, line) || matches_bash_line(bash, whole)),
                "no die or say line of the bash gate matches {line:?}"
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "no line was compared");
}

/// `will not update #7: <why>` is `update_refuse3`'s own format and `will not merge #7: <why>` is
/// `refuse3`'s; the bash literal is `<why>`.
pub(crate) fn strip_refuse3(line: &str) -> &str {
    line.strip_prefix("will not update #")
        .or_else(|| line.strip_prefix("will not merge #"))
        .or_else(|| line.strip_prefix("will not approve runs of #"))
        .or_else(|| line.strip_prefix("will not verify the workflows of #"))
        .and_then(|rest| rest.split_once(": "))
        .map_or(line, |(_, why)| why)
}
