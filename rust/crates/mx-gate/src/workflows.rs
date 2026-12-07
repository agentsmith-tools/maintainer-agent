//! `maintainer-merge verify-workflows`: the types and the pure reads of `cmd_verify_workflows` and
//! `receipt_workflows` (issue 330).
//!
//! The verb writes a receipt of kind `workflow` only when every added or removed line of every changed
//! file under `.github/workflows/` is blank, a whole-line comment, or a `uses:` line that replaces a
//! `uses:` line of the same action at the same indentation and pins a 40-hex SHA whose tag comment GitHub
//! confirms. A changed line that holds `${{` is refused wherever it is. The lines are read as the bash
//! `WORKFLOW_PY_CHECK` reads them, with no regex crate, and each function here says the python it stands
//! for. Each workflow file is then read whole (`workflows_whole`), where this gate is stricter than the
//! bash: it has no YAML parser.

#![allow(
    clippy::doc_markdown,
    reason = "each variant quotes the bash line it replaces, with its $variables"
)]

use crate::approve::{documents, esc, normpath};
use crate::{Action, PrNumber};
use serde_json::Value;
use thiserror::Error;

/// Every refusal of `verify-workflows` and of the workflow step of `merge` and `update`, with the text of
/// its bash line. `refuse3` lines exit 3 ("the maintainer decides"), `die` lines exit 1.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WorkflowRefusal {
    /// bash `die "could not read '$k' of #$pr from GitHub, so I will not verify its workflows"`.
    #[error("could not read '{k}' of #{pr} from GitHub, so I will not verify its workflows")]
    FactUnreadable { k: String, pr: PrNumber },
    /// bash `die "the head of #$pr is ${head:0:8}, not ${sha:0:8}. ..."`.
    #[error(
        "the head of #{pr} is {head_8}, not {sha_8}. It moved after you read it, or you read another pull request. No receipt was written; read it again."
    )]
    HeadIsNotSha { pr: PrNumber, head_8: String, sha_8: String },
    /// bash `die "GitHub reports no changed file for #$pr (changed_files is 0), ..."`.
    #[error(
        "GitHub reports no changed file for #{pr} (changed_files is 0), which is not a diff to read; it may not be computed yet. No receipt was written."
    )]
    NoChangedFiles { pr: PrNumber },
    /// bash `die "the changed files of #$pr name $dup twice, ... No receipt was written."`. Escaped.
    #[error(
        "the changed files of #{pr} name {name} twice, so the pages overlapped and a file may be missing. No receipt was written."
    )]
    DuplicateFile { pr: PrNumber, name: String },
    /// bash `die "the changed files of #$pr came back incomplete (read $got, GitHub counts $want; ..."`.
    #[error(
        "the changed files of #{pr} came back incomplete (read {got}, GitHub counts {want}; it lists at most 3000), so I cannot say what it touches. No receipt was written."
    )]
    FilesIncomplete { pr: PrNumber, got: usize, want: u64 },
    /// bash `die "#$pr changes no file under .github/workflows/, so this verb has nothing to check. ..."`.
    #[error(
        "#{pr} changes no file under .github/workflows/, so this verb has nothing to check. No receipt was written."
    )]
    NoWorkflowFile { pr: PrNumber },
    /// bash `die "the patch GitHub sent for $wp does not read as a unified diff, ..."`. `path` is escaped.
    #[error(
        "the patch GitHub sent for {path} does not read as a unified diff, so I cannot say which lines it changes. No receipt was written."
    )]
    BadPatch { path: String },
    /// bash `die "could not read the changed files of #$pr, so I cannot say what it touches. ..."`.
    #[error(
        "could not read the changed files of #{pr}, so I cannot say what it touches. No receipt was written."
    )]
    FilesUnreadable { pr: PrNumber },
    /// bash `die "the workflow check declared $npins action pin(s) and $checked were verified. ..."`.
    #[error(
        "the workflow check declared {declared} action pin(s) and {checked} were verified. No receipt was written: the check did not run."
    )]
    PinsNotAllChecked { declared: usize, checked: usize },
    /// bash `die "could not read the head of #$pr again after its files, ..."`.
    #[error(
        "could not read the head of #{pr} again after its files, so I cannot say it did not move. No receipt was written."
    )]
    HeadUnreadableAgain { pr: PrNumber },
    /// bash `die "the head of #$pr moved while its files were being read (it was ${sha:0:8}, it is ${head_again:0:8}). ..."`.
    #[error(
        "the head of #{pr} moved while its files were being read (it was {sha_8}, it is {now_8}). No receipt was written; read it again."
    )]
    HeadMovedWhileReading { pr: PrNumber, sha_8: String, now_8: String },
    /// bash `die "could not record the workflow receipt"`.
    #[error("could not record the workflow receipt")]
    CannotRecord,
    /// bash `die "could not read $shown at ${sha:0:8} from GitHub, so I cannot compare it with its base. ..."`.
    #[error(
        "could not read {path} at {sha_8} from GitHub, so I cannot compare it with its base. No receipt was written."
    )]
    HeadFileUnreadable { path: String, sha_8: String },
    /// bash `die "the patch GitHub sent for $wp does not match the file at the head, ..."`.
    #[error(
        "the patch GitHub sent for {path} does not match the file at the head, so I cannot rebuild the file before it. No receipt was written."
    )]
    PatchNotHead { path: String },
    /// bash `refuse3 "verify the workflows of" "$pr" "$wp: $place $why. ..."` after the whole-file read.
    /// `place` is `line N at the head` (or `base`), or `the file at the head` when the file holds nothing.
    #[error(
        "will not verify the workflows of #{pr}: {path}: {place} {why}; I read each file whole before a change counts.\n  A maintainer reads this one."
    )]
    Whole { pr: PrNumber, path: String, place: String, why: String },
    /// bash `refuse3 "verify the workflows of" "$pr" "$wp is $status, not modified. ..."`. `path` and
    /// `status` are escaped; `path` names the previous name when it differs (`NEW (from OLD)`).
    #[error(
        "will not verify the workflows of #{pr}: {path} is {status}, not modified.\n  A workflow file that is added, removed, renamed or copied, or whose mode changed, goes to a maintainer."
    )]
    FileStatus { pr: PrNumber, path: String, status: String },
    /// bash `refuse3 "verify the workflows of" "$pr" "$wp is not a .yml or .yaml file. ..."`.
    #[error(
        "will not verify the workflows of #{pr}: {path} is not a .yml or .yaml file.\n  A workflow receipt covers only those files. A maintainer reads this one."
    )]
    NotYaml { pr: PrNumber, path: String },
    /// bash `refuse3 "verify the workflows of" "$pr" "GitHub sent no patch for $wp ..."`.
    #[error(
        "will not verify the workflows of #{pr}: GitHub sent no patch for {path} (a binary file, or a diff too large to show),\n  so its lines cannot be read. A maintainer reads it."
    )]
    NoPatch { pr: PrNumber, path: String },
    /// bash `refuse3 "verify the workflows of" "$pr" "$wp changes no line GitHub shows, ..."`.
    #[error(
        "will not verify the workflows of #{pr}: {path} changes no line GitHub shows, so what changed is its mode or nothing.\n  A maintainer reads it."
    )]
    NoLine { pr: PrNumber, path: String },
    /// bash `refuse3 "verify the workflows of" "$pr" "$wp: the $side line $num $why: ..."`. `text` is the
    /// sign and the line, escaped and cut at 120.
    #[error(
        "will not verify the workflows of #{pr}: {path}: the {side} line {num} {why}:\n    {text}\n  A workflow change passes only as blank lines, whole-line comments and uses: lines\n  pinned to a tagged commit. A maintainer reads this one."
    )]
    Line { pr: PrNumber, path: String, side: String, num: u64, why: String, text: String },
    /// bash `receipt_workflows`: `die "the changed files of #$pr name $dup twice, ... Refusing."`.
    #[error(
        "the changed files of #{pr} name {name} twice, so the pages overlapped and a file may be missing. Refusing."
    )]
    MergeDuplicateFile { pr: PrNumber, name: String },
    /// bash `receipt_workflows`: `die "the changed files of #$pr came back incomplete (...) ... Refusing."`.
    #[error(
        "the changed files of #{pr} came back incomplete (read {got}, GitHub counts {want}; it lists at most 3000), so I cannot tell which are workflow files. Refusing."
    )]
    MergeFilesIncomplete { pr: PrNumber, got: usize, want: u64 },
    /// bash `receipt_workflows`: `die "#$pr changes ${odd[0]}, a path that is not plain printable ASCII, ..."`.
    #[error(
        "#{pr} changes {path}, a path that is not plain printable ASCII, so I will not name it to a suite. Refusing."
    )]
    OddPath { pr: PrNumber, path: String },
    /// bash `receipt_workflows`: `die "the receipt for #$pr is a workflow receipt, and #$pr changes no file ..."`.
    #[error(
        "the receipt for #{pr} is a workflow receipt, and #{pr} changes no file under .github/workflows/. It proves nothing about this diff."
    )]
    ReceiptProvesNoWorkflow { pr: PrNumber },
    /// bash `receipt_workflows`: `die "PROD_GLOBS does not name $p, so a push after the workflow receipt ..."`.
    #[error(
        "PROD_GLOBS does not name {path}, so a push after the workflow receipt could change it\n  unseen. Add .github/* to PROD_GLOBS in the profile."
    )]
    WorkflowNotProduction { path: String },
    /// bash `receipt_workflows`: `refuse3 "$verb" "$pr" "it changes ${wf[0]}, a workflow file, and its receipt is '$kind', ..."`.
    #[error(
        "will not {action} #{pr}: it changes {path}, a workflow file, and its receipt is '{kind}', not 'workflow'.\n  An unattended run merges a workflow change only on a receipt `maintainer-merge verify-workflows` wrote at this head."
    )]
    WorkflowWithoutReceipt { action: Action, pr: PrNumber, path: String, kind: String },
    /// bash `receipt_workflows`: `refuse3 "$verb" "$pr" "${other[0]} is not a workflow file, ..."`.
    #[error(
        "will not {action} #{pr}: {path} is not a workflow file, and a workflow receipt proves only the workflow files.\n  No suite ran on it. Prove the pull request with `maintainer-merge verify`, or leave the merge to a maintainer."
    )]
    OtherBesideWorkflow { action: Action, pr: PrNumber, path: String },
}

impl WorkflowRefusal {
    /// 3 for a `refuse3` line, 1 for every `die`. No `_` arm: a new variant fails to compile until it says
    /// its code.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::FileStatus { .. }
            | Self::NotYaml { .. }
            | Self::NoPatch { .. }
            | Self::NoLine { .. }
            | Self::Line { .. }
            | Self::Whole { .. }
            | Self::WorkflowWithoutReceipt { .. }
            | Self::OtherBesideWorkflow { .. } => 3,
            Self::FactUnreadable { .. }
            | Self::HeadIsNotSha { .. }
            | Self::NoChangedFiles { .. }
            | Self::DuplicateFile { .. }
            | Self::FilesIncomplete { .. }
            | Self::NoWorkflowFile { .. }
            | Self::BadPatch { .. }
            | Self::FilesUnreadable { .. }
            | Self::PinsNotAllChecked { .. }
            | Self::HeadUnreadableAgain { .. }
            | Self::HeadMovedWhileReading { .. }
            | Self::CannotRecord
            | Self::HeadFileUnreadable { .. }
            | Self::PatchNotHead { .. }
            | Self::MergeDuplicateFile { .. }
            | Self::MergeFilesIncomplete { .. }
            | Self::OddPath { .. }
            | Self::ReceiptProvesNoWorkflow { .. }
            | Self::WorkflowNotProduction { .. } => 1,
        }
    }
}

impl From<&WorkflowRefusal> for crate::Exit {
    fn from(refusal: &WorkflowRefusal) -> Self {
        Self::die(refusal.exit_code(), &refusal.to_string())
    }
}

// ----- the line rules ------------------------------------------------------------------------------

/// Why a changed line is not one of the three shapes: the `WHY` table of `WORKFLOW_PY_CHECK`, same codes,
/// same words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineFault {
    /// R1: a character outside U+0020..U+007E, a tab and a carriage return included.
    NotPrintable,
    /// R2: not blank, not a whole-line comment, not a `uses:` line.
    NotAShape,
    /// R3: the reference after `@` is not 40 lower-case hex digits.
    NotASha,
    /// R4: no comment, or an empty one, after the SHA.
    NoTag,
    /// R5: the comment is more than one word, or not plain tag segments.
    NotOneTag,
    /// R6: the action is not two or more plain `owner/repo[/dir]` segments.
    NotAnAction,
    /// R7A: an added `uses:` line with no removed line of the same action at the same indentation.
    AddedUnpaired,
    /// R7R: a removed `uses:` line with no added line of the same action at the same indentation.
    RemovedUnpaired,
    /// R9: the line holds `${{`.
    Expression,
}

impl LineFault {
    /// Every rule, in the order of the bash table.
    pub const ALL: [Self; 9] = [
        Self::NotPrintable,
        Self::NotAShape,
        Self::NotASha,
        Self::NoTag,
        Self::NotOneTag,
        Self::NotAnAction,
        Self::AddedUnpaired,
        Self::RemovedUnpaired,
        Self::Expression,
    ];

    /// The key of the bash `WHY` table.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::NotPrintable => "R1",
            Self::NotAShape => "R2",
            Self::NotASha => "R3",
            Self::NoTag => "R4",
            Self::NotOneTag => "R5",
            Self::NotAnAction => "R6",
            Self::AddedUnpaired => "R7A",
            Self::RemovedUnpaired => "R7R",
            Self::Expression => "R9",
        }
    }

    /// The words of the refusal, after `the added line N`.
    #[must_use]
    pub fn why(self) -> &'static str {
        match self {
            Self::NotPrintable => "holds a character outside printable ASCII",
            Self::NotAShape => "is not blank, a whole-line comment or a uses: line",
            Self::NotASha => "does not pin a 40-hex commit SHA",
            Self::NoTag => "has no tag comment after its SHA",
            Self::NotOneTag => "does not name one plain tag in its comment",
            Self::NotAnAction => "names an action that is not plain owner/repo[/dir] segments",
            Self::AddedUnpaired => {
                "does not replace a uses: line of the same action at the same indentation"
            }
            Self::RemovedUnpaired => {
                "is not replaced by a uses: line of the same action at the same indentation"
            }
            Self::Expression => "holds ${{, the start of a GitHub expression",
        }
    }
}

/// `ACTION_SEG`: `[A-Za-z0-9_][A-Za-z0-9._-]*`.
fn action_segment(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// `REF_SEG`: `[A-Za-z0-9_+][A-Za-z0-9._+-]*`.
fn ref_segment(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+'))
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// `plain(text, seg)`: every `/`-separated part matches the segment rule.
fn plain(text: &str, segment: fn(&str) -> bool) -> bool {
    text.split('/').all(segment)
}

/// `SHA`: exactly 40 lower-case hex digits.
fn is_sha(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A `uses:` line, parsed: `indent`, `dash` and `action` are what a removed line and the added line that
/// replaces it must share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Uses {
    indent: String,
    dash: String,
    action: String,
    reference: String,
    comment: Option<String>,
}

impl Uses {
    fn key(&self) -> (&str, &str, &str) {
        (&self.indent, &self.dash, &self.action)
    }

    /// The line cut to its action: what two `uses:` lines that differ only in the pin and its comment share.
    pub(crate) fn stem(&self) -> String {
        format!("{}{}uses: {}", self.indent, self.dash, self.action)
    }
}

/// `uses(text)`: spaces, an optional `-` and at least one space, `uses:`, at least one space, one token up
/// to the next space, then nothing or a `#` comment. `None` for any other line.
pub(crate) fn uses(text: &str) -> Option<Uses> {
    let rest = text.trim_start_matches(' ');
    let indent = text[..text.len() - rest.len()].to_string();
    let (dash, rest) = match rest.strip_prefix('-') {
        Some(after) => {
            let gap = after.len() - after.trim_start_matches(' ').len();
            if gap == 0 {
                return None;
            }
            (rest[..=gap].to_string(), &after[gap..])
        }
        None => (String::new(), rest),
    };
    let rest = rest.strip_prefix("uses:")?;
    let value = rest.trim_start_matches(' ');
    if value.len() == rest.len() || value.is_empty() {
        return None;
    }
    let (token, after) = value.split_once(' ').map_or((value, ""), |(t, a)| (t, a));
    let after = after.trim_start_matches(' ');
    let comment = if after.is_empty() {
        None
    } else {
        Some(after.strip_prefix('#')?.trim_matches(' ').to_string())
    };
    let (action, reference) = token.split_once('@').unwrap_or((token, ""));
    Some(Uses {
        indent,
        dash,
        action: action.to_string(),
        reference: reference.to_string(),
        comment,
    })
}

/// `blank_or_comment(text)`: only spaces, or `#` after the spaces.
pub(crate) fn blank_or_comment(text: &str) -> bool {
    text.trim_matches(' ').is_empty() || text.trim_start_matches(' ').starts_with('#')
}

/// `DOC`: a YAML document marker, `---` or `...` alone or before a space or a tab, or a `%` directive.
pub(crate) fn document_marker(text: &str) -> bool {
    text.starts_with('%')
        || ["---", "..."].iter().any(|marker| {
            text.strip_prefix(marker)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
        })
}

/// `fault(sign, text)`: the rule a changed line breaks on its own, or `None`.
fn fault(added: bool, text: &str) -> Option<LineFault> {
    if text.chars().any(|c| !(' '..='~').contains(&c)) {
        return Some(LineFault::NotPrintable);
    }
    if text.contains("${{") {
        return Some(LineFault::Expression);
    }
    if blank_or_comment(text) {
        return None;
    }
    let Some(line) = uses(text) else { return Some(LineFault::NotAShape) };
    if added {
        if line.action.split('/').count() < 2 || !plain(&line.action, action_segment) {
            return Some(LineFault::NotAnAction);
        }
        if !is_sha(&line.reference) {
            return Some(LineFault::NotASha);
        }
        let Some(comment) = line.comment.filter(|c| !c.is_empty()) else {
            return Some(LineFault::NoTag);
        };
        if comment.contains(' ') || !plain(&comment, ref_segment) {
            return Some(LineFault::NotOneTag);
        }
    }
    None
}

/// One changed line: `added` is the `+` side, `num` its line number on that side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed {
    pub(crate) added: bool,
    pub(crate) num: u64,
    pub(crate) text: String,
}

/// A patch that is not a unified diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BadPatch;

/// `HUNK`: `@@ -N[,N] +N[,N] @@` and anything after, each number 1 to 9 digits. The start and length of
/// each side, a missing length being 1.
pub(crate) fn hunk(line: &str) -> Option<(u64, u64, u64, u64)> {
    fn number(text: &str) -> Option<(u64, &str)> {
        let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if !(1..=9).contains(&digits) {
            return None;
        }
        Some((text[..digits].parse().ok()?, &text[digits..]))
    }
    fn side(text: &str) -> Option<(u64, u64, &str)> {
        let (start, rest) = number(text)?;
        match rest.strip_prefix(',') {
            Some(after) => {
                let (count, rest) = number(after)?;
                Some((start, count, rest))
            }
            None => Some((start, 1, rest)),
        }
    }
    let rest = line.strip_prefix("@@ -")?;
    let (old, old_count, rest) = side(rest)?;
    let rest = rest.strip_prefix(" +")?;
    let (new, new_count, rest) = side(rest)?;
    rest.starts_with(" @@").then_some((old, old_count, new, new_count))
}

/// `changes(patch)`: the changed lines as blocks, each a run of `-` and `+` lines with no context line
/// between them. A hunk whose counts do not add up, a line that is not context, removal, addition or
/// `\ No newline`, or text outside a hunk is [`BadPatch`].
fn changes(patch: &str) -> Result<Vec<Vec<Changed>>, BadPatch> {
    let mut lines: Vec<&str> = patch.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let (mut blocks, mut block, mut i) = (Vec::new(), Vec::new(), 0);
    while i < lines.len() {
        let (mut old, mut old_count, mut new, mut new_count) = hunk(lines[i]).ok_or(BadPatch)?;
        i += 1;
        while old_count > 0 || new_count > 0 {
            let line = *lines.get(i).ok_or(BadPatch)?;
            i += 1;
            if line.starts_with('\\') {
                continue;
            }
            let text = line.get(1..).unwrap_or("");
            match line.chars().next() {
                Some(' ') => {
                    if !block.is_empty() {
                        blocks.push(std::mem::take(&mut block));
                    }
                    if old_count == 0 || new_count == 0 {
                        return Err(BadPatch);
                    }
                    (old, new, old_count, new_count) =
                        (old + 1, new + 1, old_count - 1, new_count - 1);
                }
                Some('-') => {
                    if old_count == 0 {
                        return Err(BadPatch);
                    }
                    block.push(Changed { added: false, num: old, text: text.to_string() });
                    (old, old_count) = (old + 1, old_count - 1);
                }
                Some('+') => {
                    if new_count == 0 {
                        return Err(BadPatch);
                    }
                    block.push(Changed { added: true, num: new, text: text.to_string() });
                    (new, new_count) = (new + 1, new_count - 1);
                }
                _ => return Err(BadPatch),
            }
        }
        while lines.get(i).is_some_and(|line| line.starts_with('\\')) {
            i += 1;
        }
        if !block.is_empty() {
            blocks.push(std::mem::take(&mut block));
        }
    }
    Ok(blocks)
}

/// `judge(blocks)`: the first changed line that breaks a rule. Each line on its own first, then the
/// `uses:` lines of each block in pairs, in order: the same action at the same indentation.
fn judge(blocks: &[Vec<Changed>]) -> Option<(&Changed, LineFault)> {
    for block in blocks {
        for line in block {
            if let Some(rule) = fault(line.added, &line.text) {
                return Some((line, rule));
            }
        }
        let side = |added: bool| -> Vec<(&Changed, Uses)> {
            block
                .iter()
                .filter(|line| line.added == added)
                .filter_map(|line| uses(&line.text).map(|parsed| (line, parsed)))
                .collect()
        };
        let (removed, added) = (side(false), side(true));
        for k in 0..removed.len().max(added.len()) {
            if let (Some(r), Some(a)) = (removed.get(k), added.get(k))
                && r.1.key() == a.1.key()
            {
                continue;
            }
            return Some(match added.get(k) {
                Some((line, _)) => (*line, LineFault::AddedUnpaired),
                None => (removed[k].0, LineFault::RemovedUnpaired),
            });
        }
    }
    None
}

/// `is_wf(path)`: the path as written or normalised, in lower case, is under `.github/workflows/`.
fn is_workflow_path(path: &str) -> bool {
    const WF: &str = ".github/workflows/";
    let low = path.to_lowercase();
    low.starts_with(WF) || normpath(&low).trim_start_matches('/').starts_with(WF)
}

/// `is_yaml(path)`: the name ends in `.yml` or `.yaml`, in any case. Only those files are workflows.
fn is_yaml(path: &str) -> bool {
    let bytes = path.as_bytes();
    [".yml".as_bytes(), ".yaml".as_bytes()].iter().any(|ext| {
        bytes.len() >= ext.len() && bytes[bytes.len() - ext.len()..].eq_ignore_ascii_case(ext)
    })
}

/// One file entry of the list, as `rows_of` reads it.
struct Row<'a> {
    filename: &'a str,
    previous: Option<&'a str>,
    status: &'a str,
    patch: Option<&'a str>,
}

/// `rows_of(text)`: every entry of every page. No page at all, an entry that is not an object, a filename
/// that is missing, empty or not text, a status that is not text, a previous name or a patch that is
/// neither absent nor text: the list is unreadable, never "no files".
fn rows_of(pages: &[Value]) -> Option<Vec<Row<'_>>> {
    if pages.is_empty() {
        return None;
    }
    let mut rows = Vec::new();
    for page in pages {
        let items: Vec<&Value> = match page {
            Value::Array(list) => list.iter().collect(),
            other => vec![other],
        };
        for item in items {
            let entry = item.as_object()?;
            let Some(Value::String(filename)) = entry.get("filename") else { return None };
            if filename.is_empty() {
                return None;
            }
            let text_or_none = |name: &str| match entry.get(name) {
                None | Some(Value::Null) => Some(None),
                Some(Value::String(text)) => Some(Some(text.as_str())),
                Some(_) => None,
            };
            let previous = text_or_none("previous_filename")?.filter(|p| !p.is_empty());
            let Some(Value::String(status)) = entry.get("status") else { return None };
            let patch = text_or_none("patch")?;
            rows.push(Row { filename, previous, status, patch });
        }
    }
    Some(rows)
}

/// `shape(rows, want)`: a name listed twice, then a list that is not `want` long.
fn shape(rows: &[Row<'_>], want: u64) -> Result<(), ShapeFault> {
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        if !seen.insert(row.filename) {
            return Err(ShapeFault::Duplicate { name: esc(row.filename, 120) });
        }
    }
    if rows.len() as u64 != want {
        return Err(ShapeFault::Incomplete { got: rows.len(), want });
    }
    Ok(())
}

enum ShapeFault {
    Duplicate { name: String },
    Incomplete { got: usize, want: u64 },
}

/// An action pin the diff adds: `action@sha # tag`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub action: String,
    pub sha: String,
    pub tag: String,
}

/// A workflow file to read whole: its name quoted for a URL, its name as printed, its patch and its
/// changed lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WholeFile {
    pub quoted: String,
    pub shown: String,
    pub patch: String,
    pub(crate) changed: Vec<Changed>,
}

/// What `WORKFLOW_PY_CHECK` says about a file list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowsRead {
    /// Every changed workflow line is one of the three shapes. `paths` are the workflow files, escaped;
    /// `whole` is each of them, in order, to read whole.
    Clean {
        files: usize,
        workflow_files: usize,
        lines: usize,
        paths: Vec<String>,
        pins: Vec<Pin>,
        whole: Vec<WholeFile>,
    },
    /// A file under `.github/workflows/` that is not `.yml` or `.yaml` (escaped).
    NotYaml { path: String },
    /// A workflow file that is not `modified`, or whose name changed. Both escaped.
    Status { path: String, status: String },
    /// A workflow file GitHub sent no patch for.
    NoPatch { path: String },
    /// A workflow file whose patch changes no line.
    NoLine { path: String },
    /// A changed line that is none of the shapes: its side, number, escaped text and rule.
    Line { path: String, added: bool, num: u64, text: String, fault: LineFault },
    /// A name listed twice (escaped).
    Duplicate { name: String },
    /// The list has `got` files and GitHub counts `want`.
    Incomplete { got: usize, want: u64 },
    /// No file under `.github/workflows/`.
    NoWorkflowFile,
    /// A patch that is not a unified diff.
    BadPatch { path: String },
    /// Not a list of file entries.
    Unreadable,
}

/// `WORKFLOW_PY_CHECK`: `text` is what `gh api --paginate pulls/N/files` printed, `want` is
/// `changed_files`. The workflow files are judged in the order GitHub lists them, before the shape of the
/// list, as in the bash.
#[must_use]
pub fn check_workflow_files(text: &str, want: u64) -> WorkflowsRead {
    let Ok(pages) = documents(text) else { return WorkflowsRead::Unreadable };
    let Some(rows) = rows_of(&pages) else { return WorkflowsRead::Unreadable };
    let (mut workflow_files, mut lines, mut paths, mut pins) = (0, 0, Vec::new(), Vec::new());
    let mut whole = Vec::new();
    for row in &rows {
        if !is_workflow_path(row.filename) && !row.previous.is_some_and(is_workflow_path) {
            continue;
        }
        workflow_files += 1;
        let renamed = row.previous.filter(|p| *p != row.filename);
        let path = match renamed {
            Some(previous) => format!("{} (from {})", esc(row.filename, 120), esc(previous, 120)),
            None => esc(row.filename, 120),
        };
        if !is_yaml(row.filename) || renamed.is_some_and(|p| !is_yaml(p)) {
            return WorkflowsRead::NotYaml { path };
        }
        if row.status != "modified" || renamed.is_some() {
            return WorkflowsRead::Status { path, status: esc(row.status, 30) };
        }
        let Some(diff) = row.patch else { return WorkflowsRead::NoPatch { path } };
        let Ok(blocks) = changes(diff) else { return WorkflowsRead::BadPatch { path } };
        if let Some((line, fault)) = judge(&blocks) {
            let sign = if line.added { '+' } else { '-' };
            return WorkflowsRead::Line {
                path,
                added: line.added,
                num: line.num,
                text: esc(&format!("{sign}{}", line.text), 120),
                fault,
            };
        }
        let changed: usize = blocks.iter().map(Vec::len).sum();
        if changed == 0 {
            return WorkflowsRead::NoLine { path };
        }
        lines += changed;
        whole.push(WholeFile {
            quoted: crate::workflows_whole::quote_path(row.filename),
            shown: path.clone(),
            patch: diff.to_string(),
            changed: blocks.iter().flatten().cloned().collect(),
        });
        paths.push(path);
        for line in blocks.iter().flatten().filter(|line| line.added) {
            if let Some(parsed) = uses(&line.text) {
                pins.push(Pin {
                    action: parsed.action,
                    sha: parsed.reference,
                    tag: parsed.comment.unwrap_or_default(),
                });
            }
        }
    }
    match shape(&rows, want) {
        Err(ShapeFault::Duplicate { name }) => return WorkflowsRead::Duplicate { name },
        Err(ShapeFault::Incomplete { got, want }) => {
            return WorkflowsRead::Incomplete { got, want };
        }
        Ok(()) => {}
    }
    if workflow_files == 0 {
        return WorkflowsRead::NoWorkflowFile;
    }
    WorkflowsRead::Clean { files: rows.len(), workflow_files, lines, paths, pins, whole }
}

/// What `WORKFLOW_PY_PATHS` says about a file list, for `merge` and `update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathsRead {
    /// `workflow`: a file under `.github/workflows/` by its name or its previous name, escaped. `other`:
    /// the names of every other file, each plain printable ASCII. `odd`: every name that is not, escaped.
    Read { workflow: Vec<String>, other: Vec<String>, odd: Vec<String> },
    /// A name listed twice (escaped).
    Duplicate { name: String },
    /// The list has `got` files and GitHub counts `want`.
    Incomplete { got: usize, want: u64 },
    /// Not a list of file entries.
    Unreadable,
}

/// `esc(n, len(n)) == n`: printable ASCII and no backslash.
fn plain_text(text: &str) -> bool {
    text.chars().all(|c| (' '..='~').contains(&c) && c != '\\')
}

/// `WORKFLOW_PY_PATHS`.
#[must_use]
pub fn read_paths(text: &str, want: u64) -> PathsRead {
    let Ok(pages) = documents(text) else { return PathsRead::Unreadable };
    let Some(rows) = rows_of(&pages) else { return PathsRead::Unreadable };
    match shape(&rows, want) {
        Err(ShapeFault::Duplicate { name }) => return PathsRead::Duplicate { name },
        Err(ShapeFault::Incomplete { got, want }) => return PathsRead::Incomplete { got, want },
        Ok(()) => {}
    }
    let (mut workflow, mut other, mut odd) = (Vec::new(), Vec::new(), Vec::new());
    for row in &rows {
        let mut names = vec![row.filename];
        if let Some(previous) = row.previous.filter(|p| *p != row.filename) {
            names.push(previous);
        }
        let first_workflow = names.iter().find(|name| is_workflow_path(name));
        if let Some(name) = first_workflow {
            workflow.push(esc(name, 120));
        }
        for name in &names {
            if !plain_text(name) {
                odd.push(esc(name, 120));
            } else if first_workflow.is_none() || (is_workflow_path(name) && !is_yaml(name)) {
                other.push((*name).to_string());
            }
        }
    }
    PathsRead::Read { workflow, other, odd }
}

// ----- the table of the typed refusals ----------------------------------------------------------

#[cfg(test)]
pub(crate) fn samples() -> Vec<(WorkflowRefusal, String)> {
    let pr = || PrNumber::parse("7").unwrap();
    let v = |name: &str| format!("\u{27e6}{name}\u{27e7}");
    vec![
        (WorkflowRefusal::FactUnreadable { k: v("k"), pr: pr() }, "could not read '\u{27e6}k\u{27e7}' of #7 from GitHub, so I will not verify its workflows".to_string()),
        (WorkflowRefusal::HeadIsNotSha { pr: pr(), head_8: v("head_8"), sha_8: v("sha_8") }, "the head of #7 is \u{27e6}head_8\u{27e7}, not \u{27e6}sha_8\u{27e7}. It moved after you read it, or you read another pull request. No receipt was written; read it again.".to_string()),
        (WorkflowRefusal::NoChangedFiles { pr: pr() }, "GitHub reports no changed file for #7 (changed_files is 0), which is not a diff to read; it may not be computed yet. No receipt was written.".to_string()),
        (WorkflowRefusal::DuplicateFile { pr: pr(), name: v("name") }, "the changed files of #7 name \u{27e6}name\u{27e7} twice, so the pages overlapped and a file may be missing. No receipt was written.".to_string()),
        (WorkflowRefusal::FilesIncomplete { pr: pr(), got: 1, want: 3 }, "the changed files of #7 came back incomplete (read 1, GitHub counts 3; it lists at most 3000), so I cannot say what it touches. No receipt was written.".to_string()),
        (WorkflowRefusal::NoWorkflowFile { pr: pr() }, "#7 changes no file under .github/workflows/, so this verb has nothing to check. No receipt was written.".to_string()),
        (WorkflowRefusal::BadPatch { path: v("path") }, "the patch GitHub sent for \u{27e6}path\u{27e7} does not read as a unified diff, so I cannot say which lines it changes. No receipt was written.".to_string()),
        (WorkflowRefusal::FilesUnreadable { pr: pr() }, "could not read the changed files of #7, so I cannot say what it touches. No receipt was written.".to_string()),
        (WorkflowRefusal::PinsNotAllChecked { declared: 2, checked: 1 }, "the workflow check declared 2 action pin(s) and 1 were verified. No receipt was written: the check did not run.".to_string()),
        (WorkflowRefusal::HeadUnreadableAgain { pr: pr() }, "could not read the head of #7 again after its files, so I cannot say it did not move. No receipt was written.".to_string()),
        (WorkflowRefusal::HeadMovedWhileReading { pr: pr(), sha_8: v("sha_8"), now_8: v("now_8") }, "the head of #7 moved while its files were being read (it was \u{27e6}sha_8\u{27e7}, it is \u{27e6}now_8\u{27e7}). No receipt was written; read it again.".to_string()),
        (WorkflowRefusal::CannotRecord, "could not record the workflow receipt".to_string()),
        (WorkflowRefusal::HeadFileUnreadable { path: v("path"), sha_8: v("sha_8") }, "could not read \u{27e6}path\u{27e7} at \u{27e6}sha_8\u{27e7} from GitHub, so I cannot compare it with its base. No receipt was written.".to_string()),
        (WorkflowRefusal::PatchNotHead { path: v("path") }, "the patch GitHub sent for \u{27e6}path\u{27e7} does not match the file at the head, so I cannot rebuild the file before it. No receipt was written.".to_string()),
        (WorkflowRefusal::Whole { pr: pr(), path: v("path"), place: v("place"), why: v("why") }, "will not verify the workflows of #7: \u{27e6}path\u{27e7}: \u{27e6}place\u{27e7} \u{27e6}why\u{27e7}; I read each file whole before a change counts.\n  A maintainer reads this one.".to_string()),
        (WorkflowRefusal::FileStatus { pr: pr(), path: v("path"), status: v("status") }, "will not verify the workflows of #7: \u{27e6}path\u{27e7} is \u{27e6}status\u{27e7}, not modified.\n  A workflow file that is added, removed, renamed or copied, or whose mode changed, goes to a maintainer.".to_string()),
        (WorkflowRefusal::NotYaml { pr: pr(), path: v("path") }, "will not verify the workflows of #7: \u{27e6}path\u{27e7} is not a .yml or .yaml file.\n  A workflow receipt covers only those files. A maintainer reads this one.".to_string()),
        (WorkflowRefusal::NoPatch { pr: pr(), path: v("path") }, "will not verify the workflows of #7: GitHub sent no patch for \u{27e6}path\u{27e7} (a binary file, or a diff too large to show),\n  so its lines cannot be read. A maintainer reads it.".to_string()),
        (WorkflowRefusal::NoLine { pr: pr(), path: v("path") }, "will not verify the workflows of #7: \u{27e6}path\u{27e7} changes no line GitHub shows, so what changed is its mode or nothing.\n  A maintainer reads it.".to_string()),
        (WorkflowRefusal::Line { pr: pr(), path: v("path"), side: v("side"), num: 4, why: v("why"), text: v("text") }, "will not verify the workflows of #7: \u{27e6}path\u{27e7}: the \u{27e6}side\u{27e7} line 4 \u{27e6}why\u{27e7}:\n    \u{27e6}text\u{27e7}\n  A workflow change passes only as blank lines, whole-line comments and uses: lines\n  pinned to a tagged commit. A maintainer reads this one.".to_string()),
        (WorkflowRefusal::MergeDuplicateFile { pr: pr(), name: v("name") }, "the changed files of #7 name \u{27e6}name\u{27e7} twice, so the pages overlapped and a file may be missing. Refusing.".to_string()),
        (WorkflowRefusal::MergeFilesIncomplete { pr: pr(), got: 1, want: 2 }, "the changed files of #7 came back incomplete (read 1, GitHub counts 2; it lists at most 3000), so I cannot tell which are workflow files. Refusing.".to_string()),
        (WorkflowRefusal::OddPath { pr: pr(), path: v("path") }, "#7 changes \u{27e6}path\u{27e7}, a path that is not plain printable ASCII, so I will not name it to a suite. Refusing.".to_string()),
        (WorkflowRefusal::ReceiptProvesNoWorkflow { pr: pr() }, "the receipt for #7 is a workflow receipt, and #7 changes no file under .github/workflows/. It proves nothing about this diff.".to_string()),
        (WorkflowRefusal::WorkflowNotProduction { path: v("path") }, "PROD_GLOBS does not name \u{27e6}path\u{27e7}, so a push after the workflow receipt could change it\n  unseen. Add .github/* to PROD_GLOBS in the profile.".to_string()),
        (WorkflowRefusal::WorkflowWithoutReceipt { action: Action::Merge, pr: pr(), path: v("path"), kind: v("kind") }, "will not merge #7: it changes \u{27e6}path\u{27e7}, a workflow file, and its receipt is '\u{27e6}kind\u{27e7}', not 'workflow'.\n  An unattended run merges a workflow change only on a receipt `maintainer-merge verify-workflows` wrote at this head.".to_string()),
        (WorkflowRefusal::OtherBesideWorkflow { action: Action::Update, pr: pr(), path: v("path") }, "will not update #7: \u{27e6}path\u{27e7} is not a workflow file, and a workflow receipt proves only the workflow files.\n  No suite ran on it. Prove the pull request with `maintainer-merge verify`, or leave the merge to a maintainer.".to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uses_line_is_split_as_the_python_splits_it() {
        let u = uses("      - uses: actions/checkout@abc # v4").unwrap();
        assert_eq!(
            (u.indent.as_str(), u.dash.as_str(), u.action.as_str(), u.reference.as_str()),
            ("      ", "- ", "actions/checkout", "abc")
        );
        assert_eq!(u.comment.as_deref(), Some("v4"));
        assert_eq!(uses("    uses:   a/b@c   #   t  ").unwrap().comment.as_deref(), Some("t"));
        assert_eq!(uses("  -  uses: a/b").unwrap().dash, "-  ");
        assert_eq!(uses("uses: a/b #").unwrap().comment.as_deref(), Some(""));
        for not in
            ["-uses: a/b", "uses:a/b", "uses: ", "uses:", "uses: a/b x", "name: x", "- run: x"]
        {
            assert_eq!(uses(not), None, "{not:?}");
        }
    }

    #[test]
    fn a_hunk_header_takes_one_to_nine_digits_and_defaults_a_count_to_one() {
        assert_eq!(hunk("@@ -1 +2 @@"), Some((1, 1, 2, 1)));
        assert_eq!(hunk("@@ -1,0 +2,3 @@ jobs:"), Some((1, 0, 2, 3)));
        for bad in [
            "@@ -1 +2@@",
            "@@ -1234567890 +1 @@",
            "@@ -a +1 @@",
            "@@ -1, +1 @@",
            " @@ -1 +1 @@",
            "@@ -1 +1",
        ] {
            assert_eq!(hunk(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_hunk_whose_counts_run_out_or_overflow_is_not_a_diff() {
        assert_eq!(changes("@@ -1,2 +1,2 @@\n a\n-b\n"), Err(BadPatch));
        assert_eq!(changes("@@ -1 +1 @@\n-a\n-b\n+c"), Err(BadPatch));
        assert_eq!(changes("@@ -1 +1 @@\n-a\n+b\ntrailing"), Err(BadPatch));
        assert_eq!(
            changes("@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n"),
            Ok(vec![vec![
                Changed { added: false, num: 1, text: "a".into() },
                Changed { added: true, num: 1, text: "b".into() },
            ]])
        );
        assert_eq!(changes(""), Ok(vec![]));
    }

    #[test]
    fn a_document_marker_is_read_as_the_python_reads_it() {
        for yes in ["---", "--- |", "...", "%YAML 1.2", "---\tx"] {
            assert!(document_marker(yes), "{yes:?}");
        }
        for no in ["----", "--", " ---", "...x"] {
            assert!(!document_marker(no), "{no:?}");
        }
    }

    #[test]
    fn a_workflow_path_is_judged_lower_cased_and_normalised() {
        for yes in [
            ".github/workflows/ci.yml",
            ".GitHub/Workflows/x",
            "./.github/workflows/x",
            "a/../.github/workflows/x",
        ] {
            assert!(is_workflow_path(yes), "{yes}");
        }
        for no in [".github/ci.yml", "x/.github/workflows/y", ".github/workflowsx/y"] {
            assert!(!is_workflow_path(no), "{no}");
        }
    }
}
