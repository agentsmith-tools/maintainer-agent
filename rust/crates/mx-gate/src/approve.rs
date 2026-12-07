//! `maintainer-merge approve-runs <pr> <sha>`: what the verb reads from GitHub, how it reads it, and every
//! refusal it ends in (bash `cmd_approve_runs` and the three programs `APPROVE_PY_FACTS`,
//! `APPROVE_PY_FILES` and `APPROVE_PY_RUNS`, bash lines 2452 to 2829).
//!
//! The verb is a trust boundary: approving a fork's workflow run executes the contributor's workflow code
//! before anyone has read it. So nothing GitHub sends is trusted until it has the shape this module checks,
//! and a read that cannot be completed is a refusal, never an empty answer. The pure reads live here; the
//! order of the calls is [`crate::Gate::approve_runs`].
//!
//! # Where a value from GitHub goes
//!
//! - A pull request number is a [`crate::PrNumber`]: digits only, before it reaches a path or an argument.
//! - A head sha reaches a URL only as a [`Sha40`] (40 lower-case hex digits).
//! - A run id reaches `gh` only as an [`ApprovableRun`], which only [`read_runs`] can make, from an id that
//!   matches `^[1-9][0-9]{0,19}$`, as one argument of its own.
//! - A path, a glob or a repository name reaches a printed line only through [`esc`]: anything outside
//!   printable ASCII is `\xNN`, `\uNNNN` or `\UNNNNNNNN`, and the text is cut at a length.

#![allow(
    clippy::doc_markdown,
    reason = "each variant quotes the bash die line it replaces, with its $variables"
)]

use crate::PrNumber;
use crate::approve_workflows::BaseRef;
use mx_suite::text::indent4;
use serde_json::Value;
use thiserror::Error;

// ----- the refusals ------------------------------------------------------------------------------

/// Every refusal of `maintainer-merge approve-runs`: its `die` lines (exit 1), its `refuse3` lines (exit 3,
/// "the maintainer decides") and the one usage error (exit 64). Each prints the bash text, byte for byte.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApproveRefusal {
    /// bash `die "the head sha must be 40 lower-case hex digits, not $(printf '%q' "${sha:0:64}")"`. The
    /// text is the sha as `printf %q` quotes its first 64 characters.
    #[error("the head sha must be 40 lower-case hex digits, not {quoted}")]
    ShaNotFullHex { quoted: String },
    /// bash `die "APPROVE_RUNS_DENY_GLOBS names no path, ..."`.
    #[error(
        "APPROVE_RUNS_DENY_GLOBS names no path, so no change would be refused; I will not approve any run. Leave the default, or list the paths to refuse."
    )]
    DenyGlobsEmpty,
    /// bash `die "could not read '$k' of #$pr from GitHub, so I will not approve its runs"`.
    #[error("could not read '{k}' of #{pr} from GitHub, so I will not approve its runs")]
    FactUnreadable { k: String, pr: PrNumber },
    /// bash `die "the head of #$pr is ${head:0:8}, not ${sha:0:8}. It moved after you read it, ..."`.
    #[error(
        "the head of #{pr} is {head_8}, not {sha_8}. It moved after you read it, or you read another pull request. Nothing was approved; read it again."
    )]
    HeadIsNotSha { pr: PrNumber, head_8: String, sha_8: String },
    /// bash `die "#$pr is $state, not open, so there is no run of it to approve"`.
    #[error("#{pr} is {state}, not open, so there is no run of it to approve")]
    NotOpen { pr: PrNumber, state: String },
    /// bash `die "#$pr comes from this repository, not from a fork, so this verb has no run of it to approve"`.
    #[error(
        "#{pr} comes from this repository, not from a fork, so this verb has no run of it to approve"
    )]
    NotFork { pr: PrNumber },
    /// bash `die "GitHub reports no changed file for #$pr (changed_files is 0), ..."`.
    #[error(
        "GitHub reports no changed file for #{pr} (changed_files is 0), which is not a diff to read; it may not be computed yet. Nothing was approved."
    )]
    NoChangedFiles { pr: PrNumber },
    /// bash `die "the changed files of #$pr name $(...) twice, so the pages overlapped ..."`. `name` is
    /// already escaped.
    #[error(
        "the changed files of #{pr} name {name} twice, so the pages overlapped and a file may be missing. Nothing was approved."
    )]
    DuplicateFile { pr: PrNumber, name: String },
    /// bash `die "the changed files of #$pr came back incomplete (read $got, GitHub counts $want; ..."`.
    #[error(
        "the changed files of #{pr} came back incomplete (read {got}, GitHub counts {want}; it lists at most 3000), so I cannot say what it touches. Nothing was approved."
    )]
    FilesIncomplete { pr: PrNumber, got: usize, want: u64 },
    /// bash `die "could not read the changed files of #$pr, so I cannot say what it touches. ..."`.
    #[error(
        "could not read the changed files of #{pr}, so I cannot say what it touches. Nothing was approved."
    )]
    FilesUnreadable { pr: PrNumber },
    /// bash `die "could not read the head of #$pr again after its files, ..."`.
    #[error(
        "could not read the head of #{pr} again after its files, so I cannot say it did not move. Nothing was approved."
    )]
    HeadUnreadableAgain { pr: PrNumber },
    /// bash `die "the head of #$pr moved while its files were being read (it was ${sha:0:8}, it is ${head_again:0:8}). ..."`.
    #[error(
        "the head of #{pr} moved while its files were being read (it was {sha_8}, it is {now_8}). Nothing was approved; read it again."
    )]
    HeadMovedWhileReading { pr: PrNumber, sha_8: String, now_8: String },
    /// bash `die "the runs at action_required for ${sha:0:8} came back incomplete (read $read, GitHub counts $total), ..."`.
    #[error(
        "the runs at action_required for {sha_8} came back incomplete (read {read}, GitHub counts {total}), so I cannot say which wait for approval. Nothing was approved."
    )]
    RunsIncomplete { sha_8: String, read: usize, total: String },
    /// bash `die "could not read the workflow runs of #$pr at ${sha:0:8}, so I cannot say which wait for approval. ..."`.
    #[error(
        "could not read the workflow runs of #{pr} at {sha_8}, so I cannot say which wait for approval. Nothing was approved."
    )]
    RunsUnreadable { pr: PrNumber, sha_8: String },
    /// bash `die "a run id from GitHub read as '${id:0:30}', which is not a number; refusing to name it. ..."`.
    #[error(
        "a run id from GitHub read as '{id}', which is not a number; refusing to name it. Nothing was approved."
    )]
    RunIdNotNumber { id: String },
    /// bash `die "GitHub refused to approve run $id of #$pr, so it was not approved:\n<what gh printed>"`. `put`
    /// is what `gh` printed with the control bytes of `tr -d '\000-\010\013\014\016-\037\177'` removed.
    #[error(
        "GitHub refused to approve run {id} of #{pr}, so it was not approved:\n{}",
        indent_put(put)
    )]
    PostRefused { id: String, pr: PrNumber, put: String },
    /// bash `die "GitHub accepted the approval of #$pr, but $reads reads did not show runs past action_required ..."`.
    #[error(
        "GitHub accepted the approval of #{pr}, but {reads} reads did not show runs past action_required ({unconfirmed}): not confirmed.\n  Do not assume CI started. Read the runs again before acting on it."
    )]
    NotConfirmed { pr: PrNumber, reads: String, unconfirmed: String },
    /// bash `refuse3 "approve runs of" "$pr" "this profile does not approve workflow runs (APPROVE_RUNS=0); the maintainer does"`.
    #[error(
        "will not approve runs of #{pr}: this profile does not approve workflow runs (APPROVE_RUNS=0); the maintainer does"
    )]
    ProfileDoesNotApprove { pr: PrNumber },
    /// bash `refuse3 "approve runs of" "$pr" "it $what, which matches the refused pattern $dg$more.\n  A maintainer reads ..."`.
    /// `what` is `changes <path>` or `renames <path> away`, `glob` and `more` as the bash builds them.
    #[error(
        "will not approve runs of #{pr}: it {what}, which matches the refused pattern {glob}{more}.\n  A maintainer reads that diff before any of its workflow code runs."
    )]
    DeniedPath { pr: PrNumber, what: String, glob: String, more: String },
    /// bash `approve_left3`: `refuse3 "approve runs of" "$1" "the runs below wait for approval at ${2:0:8} and are not ..."`.
    /// `listed` is the lines `    run N: why`, joined by newlines.
    #[error(
        "will not approve runs of #{pr}: the runs below wait for approval at {head_8} and are not this verb's to approve:\n{listed}\n  A maintainer decides what to do with them."
    )]
    RunsLeftToTheMaintainer { pr: PrNumber, head_8: String, listed: String },
    /// bash `refuse3 "approve runs of" "$pr" "$file on $base names $word, so an approved fork run could hold ..."`
    /// (issue 333). `file` is `.github/workflows/<name>`, `word` is `pull_request_target` or `workflow_run`.
    #[error(
        "will not approve runs of #{pr}: {file} on {base} names {word}, so an approved fork run could hold a secret or a write token.\n  A maintainer reads that workflow before any run is approved."
    )]
    WorkflowTrigger { pr: PrNumber, file: String, base: String, word: String },
    /// bash `refuse3 "approve runs of" "$pr" "$file on $base has no top-level permissions: block, ..."` (issue 333).
    #[error(
        "will not approve runs of #{pr}: {file} on {base} has no top-level permissions: block, so its token takes the repository default.\n  A maintainer reads that workflow before any run is approved."
    )]
    WorkflowNoPermissions { pr: PrNumber, file: String, base: String },
    /// bash `refuse3 "approve runs of" "$pr" "the default workflow token of $REPO_SLUG is write, not read ..."` (issue 333).
    #[error(
        "will not approve runs of #{pr}: the default workflow token of {repo} is write, not read (actions/permissions/workflow), so an approved fork run could hold a write token.\n  A maintainer reads that setting before any run is approved."
    )]
    TokenNotReadOnly { pr: PrNumber, repo: String },
    /// bash `refuse3 "approve runs of" "$pr" "could not read $what, so I cannot say what an approved fork run could hold. ..."`
    /// (issue 333). `what` names the file, the listing or the setting that could not be read.
    #[error(
        "will not approve runs of #{pr}: could not read {what}, so I cannot say what an approved fork run could hold. Nothing was approved."
    )]
    WorkflowsUnreadable { pr: PrNumber, what: String },
    /// bash `printf 'maintainer-merge: APPROVE_RUNS must be 0 or 1, not %q\n' ...; exit 64`.
    #[error("APPROVE_RUNS must be 0 or 1, not {quoted}")]
    ProfileValue { quoted: String },
}

impl ApproveRefusal {
    /// The process exit code: 3 for `refuse3` ("the maintainer decides"), 64 for a profile value the verb
    /// does not take, 1 for every `die`. No `_` arm: a new variant fails to compile until it says its code.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::ProfileDoesNotApprove { .. }
            | Self::DeniedPath { .. }
            | Self::RunsLeftToTheMaintainer { .. }
            | Self::WorkflowTrigger { .. }
            | Self::WorkflowNoPermissions { .. }
            | Self::TokenNotReadOnly { .. }
            | Self::WorkflowsUnreadable { .. } => 3,
            Self::ProfileValue { .. } => 64,
            Self::ShaNotFullHex { .. }
            | Self::DenyGlobsEmpty
            | Self::FactUnreadable { .. }
            | Self::HeadIsNotSha { .. }
            | Self::NotOpen { .. }
            | Self::NotFork { .. }
            | Self::NoChangedFiles { .. }
            | Self::DuplicateFile { .. }
            | Self::FilesIncomplete { .. }
            | Self::FilesUnreadable { .. }
            | Self::HeadUnreadableAgain { .. }
            | Self::HeadMovedWhileReading { .. }
            | Self::RunsIncomplete { .. }
            | Self::RunsUnreadable { .. }
            | Self::RunIdNotNumber { .. }
            | Self::PostRefused { .. }
            | Self::NotConfirmed { .. } => 1,
        }
    }
}

/// `printf '%s\n' "$post" | tr ... | sed 's/^/    /'` inside `$(...)`: every line indented by four spaces, and an
/// empty text is one empty line, so four spaces.
fn indent_put(put: &str) -> String {
    if put.is_empty() { "    ".to_string() } else { indent4(put) }
}

// ----- the values ----------------------------------------------------------------------------------

/// The head the agent read: exactly 40 lower-case hex digits. Anything shorter, longer, in capitals or with
/// another character is refused before GitHub is asked anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sha40(String);

impl Sha40 {
    /// bash `[[ "$sha" =~ ^[0-9a-f]{40}$ ]]`. A refusal carries the argument as `printf %q` quotes it, which
    /// the caller supplies (`quote`), because the quoting rules live with the command line.
    pub fn parse(text: &str, quote: impl Fn(&str) -> String) -> Result<Self, ApproveRefusal> {
        let full = text.len() == 40
            && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if full {
            return Ok(Self(text.to_string()));
        }
        Err(ApproveRefusal::ShaNotFullHex {
            quoted: quote(&text.chars().take(64).collect::<String>()),
        })
    }

    /// The 40 digits.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The first 8, as the messages name a head.
    #[must_use]
    pub fn short(&self) -> &str {
        &self.0[..8]
    }
}

/// A workflow run id: `^[1-9][0-9]{0,19}$`, the check the bash makes before it names a run to `gh`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunId(String);

impl RunId {
    /// bash `[[ "$id" =~ ^[1-9][0-9]{0,19}$ ]]`.
    fn parse(text: &str) -> Option<Self> {
        let digits = (1..=20).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
        (digits && !text.starts_with('0')).then(|| Self(text.to_string()))
    }

    /// The id as digits, for `gh` and for the messages.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A held run this verb may approve: its head is the pull request's, its event is `pull_request` and its head
/// repository is the pull request's. [`read_runs`] is the only way to make one, so
/// [`crate::GhPort::approve_run`] cannot be asked to approve a run that was not classified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovableRun {
    id: RunId,
}

impl ApprovableRun {
    /// The run id.
    #[must_use]
    pub fn id(&self) -> &RunId {
        &self.id
    }
}

// ----- the pure reads ----------------------------------------------------------------------------

/// `esc` of the bash prelude: printable ASCII stays (a backslash does not), a character below U+0100 is `\xNN`,
/// below U+10000 `\uNNNN`, the rest `\UNNNNNNNN`, and a text longer than `n` characters is cut and ends in `...`.
#[must_use]
pub fn esc(text: &str, n: usize) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for c in text.chars() {
        let o = u32::from(c);
        if (0x20..0x7f).contains(&o) && c != '\\' {
            out.push(c);
        } else if o < 0x100 {
            write!(out, "\\x{o:02x}").ok();
        } else if o < 0x1_0000 {
            write!(out, "\\u{o:04x}").ok();
        } else {
            write!(out, "\\U{o:08x}").ok();
        }
    }
    if out.len() <= n {
        out
    } else {
        // the escaped text is ASCII, so a byte is a character
        format!("{}...", &out[..n])
    }
}

/// The text is not JSON documents and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotDocuments;

/// `documents` of the bash prelude: every JSON document of `text`, one after another. `gh --paginate` prints one
/// array, or one object per page, and joins them with nothing between (`][`, `}{`). A text that is not
/// documents only is `Err`; an empty text is no documents.
pub fn documents(text: &str) -> Result<Vec<Value>, NotDocuments> {
    serde_json::Deserializer::from_str(text)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| NotDocuments)
}

/// Python's `posixpath.normpath(path)`: `//` and `/./` collapse, `a/..` cancels, a leading `..` of a relative
/// path stays, an absolute path cannot climb above `/`, and exactly two leading slashes are kept.
#[must_use]
pub fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    // POSIX keeps exactly two leading slashes and collapses one or three or more to one.
    let initial = if path.starts_with("//") && !path.starts_with("///") {
        2
    } else {
        usize::from(path.starts_with('/'))
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part != ".." || (initial == 0 && parts.is_empty()) || parts.last() == Some(&"..") {
            parts.push(part);
        } else if !parts.is_empty() {
            parts.pop();
        }
    }
    let joined = format!("{}{}", "/".repeat(initial), parts.join("/"));
    if joined.is_empty() { ".".to_string() } else { joined }
}

/// One refused-path pattern, compiled the way `rx()` of the bash compiles it: the whole lower-cased path must
/// match; `*` stays inside one directory; `**/` is zero or more directories; a trailing `/**` is the directory
/// and everything below it; `?` is one character that is not a slash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenyGlob {
    source: String,
    tokens: Vec<Token>,
}

/// One element of a compiled pattern, with the regular expression the bash `rx()` gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    /// One character, compared as written (`re.escape`).
    Literal(char),
    /// `?`: `[^/]`.
    One,
    /// `*`: `[^/]*`.
    Star,
    /// `**` not followed by a slash: `.*`.
    Any,
    /// `**/`: `(?:.*/)?`, zero or more directories.
    Dirs,
    /// a `/**` that ends the pattern: `(?:/.*)?`, the directory and everything below it.
    Tail,
}

impl DenyGlob {
    /// Compiles a pattern. Every text is a pattern; there is nothing to refuse.
    #[must_use]
    pub fn new(pattern: &str) -> Self {
        let chars: Vec<char> = pattern.to_lowercase().chars().collect();
        let mut tokens = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let rest = &chars[i..];
            if rest.starts_with(&['*', '*', '/']) {
                tokens.push(Token::Dirs);
                i += 3;
            } else if rest == ['/', '*', '*'] {
                tokens.push(Token::Tail);
                i += 3;
            } else if rest.starts_with(&['*', '*']) {
                tokens.push(Token::Any);
                i += 2;
            } else if chars[i] == '*' {
                tokens.push(Token::Star);
                i += 1;
            } else if chars[i] == '?' {
                tokens.push(Token::One);
                i += 1;
            } else {
                tokens.push(Token::Literal(chars[i]));
                i += 1;
            }
        }
        Self { source: pattern.to_string(), tokens }
    }

    /// The pattern as it was written, which is what a refusal names.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Does the pattern match the whole of `lowered`? The caller lowers the path.
    #[must_use]
    pub fn matches(&self, lowered: &str) -> bool {
        let text: Vec<char> = lowered.chars().collect();
        let n = text.len();
        // `at[p]` is true when the tokens so far can end exactly before position `p`.
        let mut at = vec![false; n + 1];
        at[0] = true;
        for token in &self.tokens {
            let mut next = vec![false; n + 1];
            for p in (0..=n).filter(|p| at[*p]) {
                match *token {
                    Token::Literal(c) => {
                        if p < n && text[p] == c {
                            next[p + 1] = true;
                        }
                    }
                    Token::One => {
                        if p < n && text[p] != '/' {
                            next[p + 1] = true;
                        }
                    }
                    Token::Star => {
                        next[p] = true;
                        let mut q = p;
                        while q < n && text[q] != '/' {
                            q += 1;
                            next[q] = true;
                        }
                    }
                    Token::Any => next[p..].fill(true),
                    Token::Dirs => {
                        next[p] = true;
                        for q in p..n {
                            if text[q] == '/' {
                                next[q + 1] = true;
                            }
                        }
                    }
                    Token::Tail => {
                        next[p] = true;
                        if p < n && text[p] == '/' {
                            next[p + 1..].fill(true);
                        }
                    }
                }
            }
            at = next;
        }
        at[n]
    }

    /// Does the pattern match the path as written or in its normalised spelling, compared in lower case?
    #[must_use]
    pub fn matches_path(&self, path: &str) -> bool {
        let low = path.to_lowercase();
        let normal = normpath(&low).trim_start_matches('/').to_string();
        self.matches(&low) || self.matches(&normal)
    }
}

/// Splits the profile's list the way the bash does (`tr -s ',[:space:]' '\n'`, then drops empty lines): commas
/// and ASCII white space separate patterns.
#[must_use]
pub fn split_globs(value: &str) -> Vec<String> {
    value
        .split([',', ' ', '\t', '\n', '\r', '\u{b}', '\u{c}'])
        .filter(|glob| !glob.is_empty())
        .map(str::to_string)
        .collect()
}

/// The five facts of a pull request that the verb needs (`APPROVE_PY_FACTS`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullFacts {
    pub head: String,
    pub state: String,
    pub changed: u64,
    pub head_repo: String,
    pub base_repo: String,
    pub base_ref: BaseRef,
}

/// The facts of `pulls/N`, or the name of the first fact that is absent or not of the shape GitHub gives:
/// `head`, `state`, `changed`, `head_repo`, `base_repo`, `base_ref`, in that order.
pub fn pull_facts(text: &str) -> Result<PullFacts, &'static str> {
    let Some(rows) = pull_rows(text) else { return Err("head") };
    let [head, state, changed, head_repo, base_repo, base_ref] = rows;
    Ok(PullFacts {
        head: head.ok_or("head")?,
        state: state.ok_or("state")?,
        changed: changed.ok_or("changed")?.parse().map_err(|_| "changed")?,
        head_repo: head_repo.ok_or("head_repo")?,
        base_repo: base_repo.ok_or("base_repo")?,
        base_ref: base_ref.as_deref().and_then(BaseRef::parse).ok_or("base_ref")?,
    })
}

/// The head of `pulls/N` alone, as the second read of the verb needs it. The bash program prints each fact
/// that has the right shape on its own, so a pull request whose `state` is odd still has a `head`; only a
/// document that cannot be walked at all (an exception in the python) has none.
#[must_use]
pub fn pull_head(text: &str) -> Option<String> {
    let [head, ..] = pull_rows(text)?;
    head
}

/// The head and the number of changed files of `pulls/N`, the two facts the reserved-path read of
/// issue 331 needs, each with the shape `APPROVE_PY_FACTS` demands. `None` when either is missing.
#[must_use]
pub fn pull_head_and_changed(text: &str) -> Option<(String, u64)> {
    let [head, _, changed, _, _, _] = pull_rows(text)?;
    Some((head?, changed?.parse().ok()?))
}

/// The six rows of `APPROVE_PY_FACTS`, each `Some` only when it has the shape GitHub gives, or `None` when the
/// python could not walk the document at all (nothing is printed then). Order: head, state, changed_files,
/// head repository, base repository, base branch.
pub(crate) fn pull_rows(text: &str) -> Option<[Option<String>; 6]> {
    let document: Value = serde_json::from_str(text).ok()?;
    let object = document.as_object()?;
    let head = object.get("head")?.as_object()?;
    let head_repo = py_object(head.get("repo")).ok()?.and_then(|r| r.get("full_name"));
    let base = py_object(object.get("base")).ok()?;
    let base_repo =
        py_object(base.and_then(|b| b.get("repo"))).ok()?.and_then(|r| r.get("full_name"));
    let base_ref = base.and_then(|b| b.get("ref"));
    let text_of = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    let repo_name = |v: Option<&Value>| text_of(v).filter(|name| is_repo_name(name));
    let changed = match object.get("changed_files") {
        Some(Value::Number(n)) => count_text(n),
        Some(Value::String(t)) if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) => {
            Some(t.clone())
        }
        _ => None,
    };
    Some([
        text_of(head.get("sha")).filter(|sha| Sha40::parse(sha, str::to_string).is_ok()),
        text_of(object.get("state")).filter(|state| matches!(state.as_str(), "open" | "closed")),
        changed,
        repo_name(head_repo),
        repo_name(base_repo),
        text_of(base_ref).filter(|name| BaseRef::parse(name).is_some()),
    ])
}

/// `[A-Za-z0-9._-]+/[A-Za-z0-9._-]+`, the whole text.
fn is_repo_name(name: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    name.split_once('/').is_some_and(|(owner, repo)| part(owner) && part(repo))
}

/// Python's truthiness of a JSON value.
fn py_truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(t) => !t.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        Value::Bool(true) => true,
    }
}

/// `(value or {})` followed by `.get(...)`: `Ok(None)` for an absent or falsy value, `Ok(Some(object))` for an
/// object, and `Err` where python raises (a truthy value that is not an object has no `.get`).
fn py_object(
    value: Option<&Value>,
) -> Result<Option<&serde_json::Map<String, Value>>, NotAnObject> {
    match value {
        None => Ok(None),
        Some(v) if !py_truthy(v) => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map)),
        Some(_) => Err(NotAnObject),
    }
}

/// A value that python would call `.get` on, and that has no `.get`.
#[derive(Debug, Clone, Copy)]
struct NotAnObject;

/// `count(v)` of the bash prelude: a JSON integer that is not negative, as its digits. `-0` is the integer 0.
fn count_text(number: &serde_json::Number) -> Option<String> {
    let text = number.to_string();
    let (negative, digits) = text.strip_prefix('-').map_or((false, text.as_str()), |d| (true, d));
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if negative {
        return digits.bytes().all(|b| b == b'0').then(|| "0".to_string());
    }
    Some(digits.to_string())
}

/// Python's `str(value)` for the values a workflow run field can hold, and for the rest the JSON text. Only
/// shown through [`esc`], so a difference for an odd type is a difference in what an attacker sees, not in
/// what the verb does.
fn py_str(value: &Value) -> String {
    match value {
        Value::String(t) => t.clone(),
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        other => other.to_string(),
    }
}

/// What the file list holds, against the refused paths (`APPROVE_PY_FILES`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesRead {
    /// Every file read, none refused: how many.
    Clean { files: usize },
    /// A path matches a refused pattern. `renames` is true for a `previous_filename`. `path` and `glob` are
    /// escaped; `all` counts every refused path.
    Denied { renames: bool, path: String, glob: String, all: usize },
    /// A filename is listed twice (escaped).
    Duplicate { name: String },
    /// The list has `got` files and GitHub counts `want`.
    Incomplete { got: usize, want: u64 },
    /// The list is not a list of file entries.
    Unreadable,
}

/// Reads the files of a pull request: `text` is what `gh api --paginate pulls/N/files` printed, `want` is
/// `changed_files`, `globs` are the refused patterns in order. A refused path outranks a duplicate, and a
/// duplicate outranks a short list, as in the bash.
#[must_use]
pub fn check_files(text: &str, want: u64, globs: &[DenyGlob]) -> FilesRead {
    let Ok(pages) = documents(text) else { return FilesRead::Unreadable };
    let mut items = Vec::new();
    for page in pages {
        match page {
            Value::Array(list) => items.extend(list),
            other => items.push(other),
        }
    }
    // Every entry is read before any path is judged: one that is not a file entry is an unreadable list.
    let mut rows: Vec<(bool, &str)> = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    for item in &items {
        let Some(entry) = item.as_object() else { return FilesRead::Unreadable };
        let Some(Value::String(filename)) = entry.get("filename") else {
            return FilesRead::Unreadable;
        };
        if filename.is_empty() {
            return FilesRead::Unreadable;
        }
        let previous = match entry.get("previous_filename") {
            None | Some(Value::Null) => None,
            Some(Value::String(prev)) => Some(prev.as_str()),
            Some(_) => return FilesRead::Unreadable,
        };
        names.push(filename);
        rows.push((false, filename));
        if let Some(prev) = previous.filter(|p| !p.is_empty()) {
            rows.push((true, prev));
        }
    }
    let refused: Vec<(bool, &str, &DenyGlob)> = rows
        .iter()
        .filter_map(|(renames, path)| {
            globs.iter().find(|g| g.matches_path(path)).map(|g| (*renames, *path, g))
        })
        .collect();
    if let Some((renames, path, glob)) = refused.first() {
        return FilesRead::Denied {
            renames: *renames,
            path: esc(path, 120),
            glob: esc(glob.source(), 120),
            all: refused.len(),
        };
    }
    let mut seen = std::collections::HashSet::new();
    for name in &names {
        if !seen.insert(*name) {
            return FilesRead::Duplicate { name: esc(name, 120) };
        }
    }
    if names.len() as u64 != want {
        return FilesRead::Incomplete { got: names.len(), want };
    }
    FilesRead::Clean { files: names.len() }
}

/// The held runs for one head (`APPROVE_PY_RUNS`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunsRead {
    /// The pages add up to `total_count`. `approvable` are the runs to approve, lowest id first; `left` the
    /// held runs that are not this verb's (`run N: why`, escaped); `held` the id of every run that waits;
    /// `bad_id` the lowest id of a run this verb would approve that is not `^[1-9][0-9]{0,19}$`, which is then
    /// not in `approvable` and must stop the verb before it names any run to `gh`.
    Read {
        approvable: Vec<ApprovableRun>,
        left: Vec<String>,
        held: Vec<String>,
        bad_id: Option<String>,
    },
    /// The runs read are not the runs GitHub counts.
    Incomplete { read: usize, total: String },
    /// Not pages of runs, or no page at all: never "no runs".
    Unreadable,
}

/// Reads the runs at `action_required` for `sha`: only a run of that head, of event `pull_request`, from
/// `repo` (the head repository of the pull request, compared in lower case) is approvable.
#[must_use]
pub fn read_runs(text: &str, sha: &Sha40, repo: &str) -> RunsRead {
    let Ok(pages) = documents(text) else { return RunsRead::Unreadable };
    let mut total: Option<String> = None;
    // keyed by (digits, id) so that the order is numeric: a longer number is larger
    let mut runs: std::collections::BTreeMap<(usize, String), &serde_json::Map<String, Value>> =
        std::collections::BTreeMap::new();
    for page in &pages {
        let Some(page) = page.as_object() else { return RunsRead::Unreadable };
        let Some(Value::Array(list)) = page.get("workflow_runs") else {
            return RunsRead::Unreadable;
        };
        let Some(Value::Number(count)) = page.get("total_count") else {
            return RunsRead::Unreadable;
        };
        let Some(count) = count_text(count) else { return RunsRead::Unreadable };
        if total.as_ref().is_some_and(|t| *t != count) {
            return RunsRead::Unreadable;
        }
        total = Some(count);
        for entry in list {
            let Some(run) = entry.as_object() else { return RunsRead::Unreadable };
            let Some(Value::Number(id)) = run.get("id") else { return RunsRead::Unreadable };
            let Some(id) = count_text(id).filter(|digits| digits.bytes().any(|b| b != b'0')) else {
                return RunsRead::Unreadable;
            };
            runs.entry((id.len(), id)).or_insert(run);
        }
    }
    let Some(total) = total else { return RunsRead::Unreadable };
    if runs.len().to_string() != total {
        return RunsRead::Incomplete { read: runs.len(), total };
    }
    let (mut approvable, mut left, mut held, mut bad_id) =
        (Vec::new(), Vec::new(), Vec::new(), None);
    for ((_, id), run) in &runs {
        let status = run.get("status");
        let conclusion = run.get("conclusion");
        let waits = |v: Option<&Value>| v.and_then(Value::as_str) == Some("action_required");
        let is_held = waits(status) || waits(conclusion);
        if is_held {
            held.push(id.clone());
        }
        let Ok(head_repository) = py_object(run.get("head_repository")) else {
            return RunsRead::Unreadable;
        };
        let head_repo =
            head_repository.and_then(|r| r.get("full_name")).and_then(Value::as_str).unwrap_or("");
        let shown = |v: Option<&Value>, fallback: &str| match v {
            Some(value) if py_truthy(value) => py_str(value),
            _ => fallback.to_string(),
        };
        let why = if !is_held {
            format!(
                "not at action_required (status {}, conclusion {})",
                esc(&shown(status, "none"), 30),
                esc(&shown(conclusion, "none"), 30)
            )
        } else if run.get("head_sha").and_then(Value::as_str) != Some(sha.as_str()) {
            let prefix: String = shown(run.get("head_sha"), "unknown").chars().take(8).collect();
            format!("head is {}, not {}", esc(&prefix, 120), sha.short())
        } else if run.get("event").and_then(Value::as_str) != Some("pull_request") {
            format!("event is {}, not pull_request", esc(&shown(run.get("event"), "unknown"), 40))
        } else if head_repo.to_lowercase() != repo.to_lowercase() {
            let named = if head_repo.is_empty() { "unknown" } else { head_repo };
            format!("head repository is {}, not {}", esc(named, 80), esc(repo, 80))
        } else {
            match RunId::parse(id) {
                Some(id) => approvable.push(ApprovableRun { id }),
                None => {
                    bad_id.get_or_insert_with(|| id.clone());
                }
            }
            continue;
        };
        left.push(format!("run {id}: {why}"));
    }
    RunsRead::Read { approvable, left, held, bad_id }
}

// ----- the table of the typed refusals ----------------------------------------------------------

#[cfg(test)]
pub(crate) fn samples() -> Vec<(ApproveRefusal, String)> {
    let pr = || PrNumber::parse("7").unwrap();
    let v = |name: &str| format!("\u{27e6}{name}\u{27e7}");
    vec![
        (ApproveRefusal::ShaNotFullHex { quoted: v("quoted") }, "the head sha must be 40 lower-case hex digits, not \u{27e6}quoted\u{27e7}".to_string()),
        (ApproveRefusal::DenyGlobsEmpty, "APPROVE_RUNS_DENY_GLOBS names no path, so no change would be refused; I will not approve any run. Leave the default, or list the paths to refuse.".to_string()),
        (ApproveRefusal::FactUnreadable { k: v("k"), pr: pr() }, "could not read '\u{27e6}k\u{27e7}' of #7 from GitHub, so I will not approve its runs".to_string()),
        (ApproveRefusal::HeadIsNotSha { pr: pr(), head_8: v("head_8"), sha_8: v("sha_8") }, "the head of #7 is \u{27e6}head_8\u{27e7}, not \u{27e6}sha_8\u{27e7}. It moved after you read it, or you read another pull request. Nothing was approved; read it again.".to_string()),
        (ApproveRefusal::NotOpen { pr: pr(), state: v("state") }, "#7 is \u{27e6}state\u{27e7}, not open, so there is no run of it to approve".to_string()),
        (ApproveRefusal::NotFork { pr: pr() }, "#7 comes from this repository, not from a fork, so this verb has no run of it to approve".to_string()),
        (ApproveRefusal::NoChangedFiles { pr: pr() }, "GitHub reports no changed file for #7 (changed_files is 0), which is not a diff to read; it may not be computed yet. Nothing was approved.".to_string()),
        (ApproveRefusal::DuplicateFile { pr: pr(), name: v("name") }, "the changed files of #7 name \u{27e6}name\u{27e7} twice, so the pages overlapped and a file may be missing. Nothing was approved.".to_string()),
        (ApproveRefusal::FilesIncomplete { pr: pr(), got: 2, want: 3 }, "the changed files of #7 came back incomplete (read 2, GitHub counts 3; it lists at most 3000), so I cannot say what it touches. Nothing was approved.".to_string()),
        (ApproveRefusal::FilesUnreadable { pr: pr() }, "could not read the changed files of #7, so I cannot say what it touches. Nothing was approved.".to_string()),
        (ApproveRefusal::HeadUnreadableAgain { pr: pr() }, "could not read the head of #7 again after its files, so I cannot say it did not move. Nothing was approved.".to_string()),
        (ApproveRefusal::HeadMovedWhileReading { pr: pr(), sha_8: v("sha_8"), now_8: v("now_8") }, "the head of #7 moved while its files were being read (it was \u{27e6}sha_8\u{27e7}, it is \u{27e6}now_8\u{27e7}). Nothing was approved; read it again.".to_string()),
        (ApproveRefusal::RunsIncomplete { sha_8: v("sha_8"), read: 100, total: "150".to_string() }, "the runs at action_required for \u{27e6}sha_8\u{27e7} came back incomplete (read 100, GitHub counts 150), so I cannot say which wait for approval. Nothing was approved.".to_string()),
        (ApproveRefusal::RunsUnreadable { pr: pr(), sha_8: v("sha_8") }, "could not read the workflow runs of #7 at \u{27e6}sha_8\u{27e7}, so I cannot say which wait for approval. Nothing was approved.".to_string()),
        (ApproveRefusal::RunIdNotNumber { id: v("id") }, "a run id from GitHub read as '\u{27e6}id\u{27e7}', which is not a number; refusing to name it. Nothing was approved.".to_string()),
        (ApproveRefusal::PostRefused { id: v("id"), pr: pr(), put: v("put") }, "GitHub refused to approve run \u{27e6}id\u{27e7} of #7, so it was not approved:\n    \u{27e6}put\u{27e7}".to_string()),
        (ApproveRefusal::NotConfirmed { pr: pr(), reads: v("reads"), unconfirmed: v("unconfirmed") }, "GitHub accepted the approval of #7, but \u{27e6}reads\u{27e7} reads did not show runs past action_required (\u{27e6}unconfirmed\u{27e7}): not confirmed.\n  Do not assume CI started. Read the runs again before acting on it.".to_string()),
        (ApproveRefusal::ProfileDoesNotApprove { pr: pr() }, "will not approve runs of #7: this profile does not approve workflow runs (APPROVE_RUNS=0); the maintainer does".to_string()),
        (ApproveRefusal::DeniedPath { pr: pr(), what: v("what"), glob: v("glob"), more: v("more") }, "will not approve runs of #7: it \u{27e6}what\u{27e7}, which matches the refused pattern \u{27e6}glob\u{27e7}\u{27e6}more\u{27e7}.\n  A maintainer reads that diff before any of its workflow code runs.".to_string()),
        (ApproveRefusal::RunsLeftToTheMaintainer { pr: pr(), head_8: v("head_8"), listed: v("listed") }, "will not approve runs of #7: the runs below wait for approval at \u{27e6}head_8\u{27e7} and are not this verb's to approve:\n\u{27e6}listed\u{27e7}\n  A maintainer decides what to do with them.".to_string()),
        (ApproveRefusal::WorkflowTrigger { pr: pr(), file: v("file"), base: v("base"), word: v("word") }, "will not approve runs of #7: \u{27e6}file\u{27e7} on \u{27e6}base\u{27e7} names \u{27e6}word\u{27e7}, so an approved fork run could hold a secret or a write token.\n  A maintainer reads that workflow before any run is approved.".to_string()),
        (ApproveRefusal::WorkflowNoPermissions { pr: pr(), file: v("file"), base: v("base") }, "will not approve runs of #7: \u{27e6}file\u{27e7} on \u{27e6}base\u{27e7} has no top-level permissions: block, so its token takes the repository default.\n  A maintainer reads that workflow before any run is approved.".to_string()),
        (ApproveRefusal::TokenNotReadOnly { pr: pr(), repo: v("repo") }, "will not approve runs of #7: the default workflow token of \u{27e6}repo\u{27e7} is write, not read (actions/permissions/workflow), so an approved fork run could hold a write token.\n  A maintainer reads that setting before any run is approved.".to_string()),
        (ApproveRefusal::WorkflowsUnreadable { pr: pr(), what: v("what") }, "will not approve runs of #7: could not read \u{27e6}what\u{27e7}, so I cannot say what an approved fork run could hold. Nothing was approved.".to_string()),
        (ApproveRefusal::ProfileValue { quoted: v("quoted") }, "APPROVE_RUNS must be 0 or 1, not \u{27e6}quoted\u{27e7}".to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    // ----- the typed refusals -----------------------------------------------------------------

    /// The position of a variant in `samples()`; no `_` arm, so a new variant fails to compile here
    /// until it has an index and a row.
    fn rank(value: &ApproveRefusal) -> usize {
        match value {
            ApproveRefusal::ShaNotFullHex { .. } => 0,
            ApproveRefusal::DenyGlobsEmpty => 1,
            ApproveRefusal::FactUnreadable { .. } => 2,
            ApproveRefusal::HeadIsNotSha { .. } => 3,
            ApproveRefusal::NotOpen { .. } => 4,
            ApproveRefusal::NotFork { .. } => 5,
            ApproveRefusal::NoChangedFiles { .. } => 6,
            ApproveRefusal::DuplicateFile { .. } => 7,
            ApproveRefusal::FilesIncomplete { .. } => 8,
            ApproveRefusal::FilesUnreadable { .. } => 9,
            ApproveRefusal::HeadUnreadableAgain { .. } => 10,
            ApproveRefusal::HeadMovedWhileReading { .. } => 11,
            ApproveRefusal::RunsIncomplete { .. } => 12,
            ApproveRefusal::RunsUnreadable { .. } => 13,
            ApproveRefusal::RunIdNotNumber { .. } => 14,
            ApproveRefusal::PostRefused { .. } => 15,
            ApproveRefusal::NotConfirmed { .. } => 16,
            ApproveRefusal::ProfileDoesNotApprove { .. } => 17,
            ApproveRefusal::DeniedPath { .. } => 18,
            ApproveRefusal::RunsLeftToTheMaintainer { .. } => 19,
            ApproveRefusal::WorkflowTrigger { .. } => 20,
            ApproveRefusal::WorkflowNoPermissions { .. } => 21,
            ApproveRefusal::TokenNotReadOnly { .. } => 22,
            ApproveRefusal::WorkflowsUnreadable { .. } => 23,
            ApproveRefusal::ProfileValue { .. } => 24,
        }
    }

    #[test]
    fn every_variant_has_exactly_one_sample() {
        let table = samples();
        assert_eq!(table.len(), 25, "one row per variant");
        for (at, (value, _)) in table.iter().enumerate() {
            assert_eq!(rank(value), at, "row {at} is out of order: {value:?}");
        }
    }

    #[test]
    fn every_variant_prints_the_text_of_its_bash_line() {
        for (value, bash) in samples() {
            assert_eq!(value.to_string(), bash, "{value:?}");
        }
    }

    #[test]
    fn every_static_line_is_a_line_of_a_die_or_refuse3_in_the_bash_gate() {
        // The usage error is a `printf`, not a `die`: it has its own check below.
        let texts: Vec<String> = samples()
            .into_iter()
            .filter(|(value, _)| !matches!(value, ApproveRefusal::ProfileValue { .. }))
            .map(|(_, text)| text)
            .collect();
        crate::anchor::check_static_lines(&texts);
    }

    #[test]
    fn the_usage_error_is_the_printf_of_the_bash_gate() {
        let source = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../bin/maintainer-merge"
        ))
        .unwrap();
        assert!(
            source.contains("printf 'maintainer-merge: APPROVE_RUNS must be 0 or 1, not %q\\n' \"$APPROVE_RUNS\" >&2; exit 64"),
            "the bash line moved or changed"
        );
        let refusal = ApproveRefusal::ProfileValue { quoted: "yes".into() };
        assert_eq!(refusal.to_string(), "APPROVE_RUNS must be 0 or 1, not yes");
    }

    #[test]
    fn only_the_seven_refuse3_lines_exit_3_the_profile_value_exits_64_and_every_die_exits_1() {
        let mut seen = BTreeSet::new();
        for (value, _) in samples() {
            let want = match value {
                ApproveRefusal::ProfileDoesNotApprove { .. }
                | ApproveRefusal::DeniedPath { .. }
                | ApproveRefusal::RunsLeftToTheMaintainer { .. }
                | ApproveRefusal::WorkflowTrigger { .. }
                | ApproveRefusal::WorkflowNoPermissions { .. }
                | ApproveRefusal::TokenNotReadOnly { .. }
                | ApproveRefusal::WorkflowsUnreadable { .. } => 3,
                ApproveRefusal::ProfileValue { .. } => 64,
                _ => 1,
            };
            assert_eq!(value.exit_code(), want, "{value:?}");
            seen.insert(value.exit_code());
        }
        assert_eq!(seen, BTreeSet::from([1, 3, 64]));
    }

    // ----- Sha40 -------------------------------------------------------------------------------

    fn quote(text: &str) -> String {
        format!("<{text}>")
    }

    #[test]
    fn a_head_is_exactly_forty_lower_case_hex_digits() {
        let good = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
        let sha = Sha40::parse(good, quote).unwrap();
        assert_eq!((sha.as_str(), sha.short()), (good, "a1b2c3d4"));
        let upper = good.to_uppercase();
        for bad in [
            &good[..39],
            &format!("{good}1"),
            upper.as_str(),
            &format!("{}g", &good[..39]),
            "abc1234",
            "",
            " a1b2c3d4e5f60718293a4b5c6d7e8f9012345678",
            "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678\n",
            "\u{ff41}1b2c3d4e5f60718293a4b5c6d7e8f9012345678",
        ] {
            assert_eq!(
                Sha40::parse(bad, quote),
                Err(ApproveRefusal::ShaNotFullHex {
                    quoted: quote(&bad.chars().take(64).collect::<String>())
                }),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_refused_head_is_quoted_from_its_first_64_characters() {
        let long = "x".repeat(100);
        let Err(ApproveRefusal::ShaNotFullHex { quoted }) = Sha40::parse(&long, quote) else {
            panic!()
        };
        assert_eq!(quoted, format!("<{}>", "x".repeat(64)));
    }

    // ----- esc ---------------------------------------------------------------------------------

    #[derive(serde::Deserialize)]
    struct EscCase {
        #[serde(rename = "in")]
        input: String,
        n: usize,
        out: String,
    }

    #[derive(serde::Deserialize)]
    struct First {
        path: String,
        exit: i32,
        out: String,
    }

    #[derive(serde::Deserialize)]
    struct Fixture {
        globs: Vec<String>,
        paths: Vec<String>,
        denied: std::collections::BTreeMap<String, Vec<usize>>,
        firsts: Vec<First>,
        esc: Vec<EscCase>,
        normpath: std::collections::BTreeMap<String, String>,
    }

    /// The answers of the bash programs, generated by `tests/approve_fixtures.py` from
    /// `bin/maintainer-merge` itself.
    fn fixture() -> Fixture {
        serde_json::from_str(include_str!("../tests/fixtures/approve_globs.json")).unwrap()
    }

    #[test]
    fn esc_prints_what_the_python_escaper_prints() {
        let fx = fixture();
        assert!(fx.esc.len() >= 30, "the esc table has {} rows", fx.esc.len());
        for case in &fx.esc {
            assert_eq!(esc(&case.input, case.n), case.out, "{:?} cut at {}", case.input, case.n);
        }
    }

    #[test]
    fn esc_shows_a_newline_and_a_backslash_as_text_and_cuts_long_text() {
        assert_eq!(esc(".github/x\ny.yml", 120), ".github/x\\x0ay.yml");
        assert_eq!(esc("a\\b", 120), "a\\x5cb");
        assert_eq!(esc(&"x".repeat(121), 120), format!("{}...", "x".repeat(120)));
        assert_eq!(esc(&"x".repeat(120), 120), "x".repeat(120));
    }

    // ----- normpath and the glob matcher -------------------------------------------------------

    #[test]
    fn normpath_is_posixpath_normpath() {
        let fx = fixture();
        assert!(fx.normpath.len() > 300);
        for (path, want) in &fx.normpath {
            assert_eq!(normpath(path), *want, "{path:?}");
        }
    }

    #[test]
    fn every_glob_decides_every_path_as_the_bash_program_does() {
        let fx = fixture();
        let mut compared = 0;
        let mut denied = 0;
        for glob in &fx.globs {
            let want: BTreeSet<usize> = fx.denied[glob].iter().copied().collect();
            let rx = DenyGlob::new(glob);
            for (i, path) in fx.paths.iter().enumerate() {
                let got = rx.matches_path(path);
                assert_eq!(got, want.contains(&i), "glob {glob:?} path {path:?}");
                compared += 1;
                denied += usize::from(got);
            }
        }
        assert!(compared > 10_000, "compared {compared} pairs");
        assert!(
            denied > 300,
            "only {denied} pairs are refusals, so the table barely tests a match"
        );
    }

    #[test]
    fn the_refusal_the_bash_prints_for_one_file_is_the_one_check_files_returns() {
        let fx = fixture();
        let g = globs(&[".github/**", "**/.github/**", "**/Cargo.toml"]);
        assert_eq!(fx.firsts.len(), 60);
        let mut refused = 0;
        for first in &fx.firsts {
            let got = check_files(&files(&[&first.path]), 1, &g);
            if first.exit == 3 {
                let FilesRead::Denied { renames, path, glob, all } = got else {
                    panic!("{:?}", first.path)
                };
                let printed = format!(
                    "denied_kind={}\ndenied_path={path}\ndenied_glob={glob}\ndenied_all={all}\n",
                    if renames { "renames" } else { "changes" }
                );
                assert_eq!(printed, first.out, "{:?}", first.path);
                refused += 1;
            } else {
                assert_eq!(
                    (got, first.out.as_str()),
                    (FilesRead::Clean { files: 1 }, "files=1\n"),
                    "{:?}",
                    first.path
                );
            }
        }
        assert!(refused > 5, "only {refused} of 60 are refusals");
    }

    #[test]
    fn the_refused_spellings_of_a_github_directory_all_match_and_look_alikes_do_not() {
        let floor = [DenyGlob::new(".github/**"), DenyGlob::new("**/.github/**")];
        let refused = |path: &str| floor.iter().any(|g| g.matches_path(path));
        for path in [
            ".github/workflows/ci.yml",
            ".GitHub/workflows/ci.yml",
            "./.github/workflows/ci.yml",
            "a/../.github/x",
            "crates/x/.github/y",
            "crates/x/.GitHub/workflows/ci.yml",
            ".github/",
            ".github",
            ".github//x",
            "//.github/x",
            "/.github/x",
            "a//.github/x",
            "x/.github/",
            ".//.github/x",
        ] {
            assert!(refused(path), "{path:?} must be refused");
        }
        for path in [
            "docs/github/readme.md",
            "src/not.github/x",
            ".githubx/file",
            "x.github/y",
            "a.github/workflows/z",
            "foo/.githubx",
            "docs/a.md",
        ] {
            assert!(!refused(path), "{path:?} only contains .github as a substring");
        }
    }

    #[test]
    fn a_glob_is_matched_in_lower_case_on_both_sides() {
        assert!(DenyGlob::new("**/Cargo.TOML").matches_path("CRATES/X/cargo.toml"));
        assert!(DenyGlob::new(".GitHub/**").matches_path(".github/x"));
    }

    #[test]
    fn star_stays_in_a_directory_and_double_star_does_not() {
        let star = DenyGlob::new("docs/*/x");
        assert!(star.matches_path("docs/a/x"));
        assert!(!star.matches_path("docs/a/b/x"));
        assert!(DenyGlob::new("docs/**/x").matches_path("docs/a/b/x"));
        assert!(DenyGlob::new("docs/**/x").matches_path("docs/x"));
        assert!(DenyGlob::new("**/Cargo.toml").matches_path("Cargo.toml"));
        assert!(DenyGlob::new("a?c").matches_path("abc"));
        assert!(!DenyGlob::new("a?c").matches_path("a/c"));
        assert!(DenyGlob::new("scripts/**").matches_path("scripts"));
        assert!(!DenyGlob::new("scripts/**").matches_path("scripts2/x"));
    }

    #[test]
    fn the_profile_list_splits_on_commas_and_white_space_and_an_empty_list_names_nothing() {
        assert_eq!(
            split_globs("a/**, b c\td\ne,,f\r\ng\u{b}h\u{c}i"),
            ["a/**", "b", "c", "d", "e", "f", "g", "h", "i"]
        );
        assert!(split_globs(",").is_empty());
        assert!(split_globs(" \n\t,, ").is_empty());
        assert!(split_globs("").is_empty());
        assert_eq!(split_globs("\u{a0}x"), ["\u{a0}x"], "tr splits on ASCII white space only");
    }

    // ----- documents ---------------------------------------------------------------------------

    #[test]
    fn documents_reads_one_after_another_with_nothing_between_them() {
        let docs = |text: &str| documents(text).unwrap();
        assert_eq!(docs("").len(), 0);
        assert_eq!(docs(" \n\t ").len(), 0);
        assert_eq!(docs("[1,2][3]"), vec![serde_json::json!([1, 2]), serde_json::json!([3])]);
        assert_eq!(docs("{\"a\":1}{\"b\":2}").len(), 2);
        assert_eq!(docs("[1]\n[2]\n").len(), 2);
        assert_eq!(docs("  [ ] {} [ ]").len(), 3);
        assert_eq!(docs("{\"a\":[1]}[{\"b\":2}]{}").len(), 3);
    }

    #[test]
    fn documents_refuses_text_that_is_not_documents_only() {
        for bad in ["[1", "[1]x", "x", "[1]][", "{\"a\":1", "[1,]", "{'a':1}", "[1] [2] 3 x"] {
            assert!(documents(bad).is_err(), "{bad:?}");
        }
    }

    // ----- pull_facts --------------------------------------------------------------------------

    const SHA: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";

    fn pull(state: &str, changed: &str, head_repo: &str, base_repo: &str) -> String {
        format!(
            r#"{{"number":7,"state":"{state}","merged":false,"changed_files":{changed},"head":{{"sha":"{SHA}","ref":"fix","repo":{head_repo}}},"base":{{"ref":"main","repo":{base_repo}}}}}"#
        )
    }

    fn repo(name: &str) -> String {
        format!(r#"{{"full_name":"{name}"}}"#)
    }

    #[test]
    fn the_facts_of_a_pull_request_are_read_from_one_document() {
        let facts = pull_facts(&pull("open", "2", &repo("contrib/r"), &repo("o/r"))).unwrap();
        assert_eq!(
            facts,
            PullFacts {
                head: SHA.into(),
                state: "open".into(),
                changed: 2,
                head_repo: "contrib/r".into(),
                base_repo: "o/r".into(),
                base_ref: BaseRef::parse("main").unwrap(),
            }
        );
        assert_eq!(
            pull_facts(&pull("closed", "0", &repo("a/b"), &repo("o/r"))).unwrap().state,
            "closed"
        );
    }

    #[test]
    fn the_first_fact_that_cannot_be_read_is_named_in_the_order_head_state_changed_head_repo_base_repo()
     {
        let ok = |s: &str, c: &str, h: &str, b: &str| pull_facts(&pull(s, c, h, b)).map(|_| ());
        assert_eq!(ok("merged", "2", &repo("a/b"), &repo("o/r")), Err("state"));
        assert_eq!(
            ok("open", "\"2\"", &repo("a/b"), &repo("o/r")),
            Ok(()),
            "python accepts digits in a string"
        );
        assert_eq!(ok("open", "\"x\"", &repo("a/b"), &repo("o/r")), Err("changed"));
        assert_eq!(ok("open", "-1", &repo("a/b"), &repo("o/r")), Err("changed"));
        assert_eq!(ok("open", "1.5", &repo("a/b"), &repo("o/r")), Err("changed"));
        assert_eq!(ok("open", "true", &repo("a/b"), &repo("o/r")), Err("changed"));
        assert_eq!(ok("open", "2", "null", &repo("o/r")), Err("head_repo"));
        assert_eq!(ok("open", "2", &repo("a b/c"), &repo("o/r")), Err("head_repo"));
        assert_eq!(ok("open", "2", &repo("a/b/c"), &repo("o/r")), Err("head_repo"));
        assert_eq!(ok("open", "2", &repo("a/b\\n"), &repo("o/r")), Err("head_repo"));
        assert_eq!(ok("open", "2", &repo("a/b"), "null"), Err("base_repo"));
        assert_eq!(
            ok("bogus", "-1", "null", "null"),
            Err("state"),
            "state comes before changed and the repositories"
        );
    }

    #[test]
    fn the_base_branch_is_the_last_fact_and_must_be_a_plain_name() {
        let with_base = |base: &str| {
            format!(
                r#"{{"state":"open","changed_files":2,"head":{{"sha":"{SHA}","repo":{{"full_name":"a/b"}}}},"base":{base}}}"#
            )
        };
        let good = with_base(r#"{"ref":"release/1.2-x_y","repo":{"full_name":"o/r"}}"#);
        assert_eq!(pull_facts(&good).unwrap().base_ref.as_str(), "release/1.2-x_y");
        for bad in [
            r#"{"ref":"a b","repo":{"full_name":"o/r"}}"#,
            r#"{"ref":"x;y","repo":{"full_name":"o/r"}}"#,
            r#"{"ref":"","repo":{"full_name":"o/r"}}"#,
            r#"{"ref":7,"repo":{"full_name":"o/r"}}"#,
            r#"{"ref":null,"repo":{"full_name":"o/r"}}"#,
            r#"{"repo":{"full_name":"o/r"}}"#,
        ] {
            assert_eq!(pull_facts(&with_base(bad)).map(|_| ()), Err("base_ref"), "{bad}");
        }
        // base_repo is asked first, so a pull request with neither names base_repo
        assert_eq!(pull_facts(&with_base(r#"{"ref":"a b"}"#)).map(|_| ()), Err("base_repo"));
    }

    #[test]
    fn a_pull_request_that_is_not_a_document_of_the_right_shape_names_head() {
        for bad in [
            "",
            "gh: HTTP 502",
            "[]",
            "7",
            "null",
            "{}",
            r#"{"head":"x"}"#,
            r#"{"head":[]}"#,
            r#"{"head":{"repo":"x"},"state":"open"}"#,
            "{\"head\":{\"sha\":\"a\"}}{\"x\":1}",
        ] {
            assert_eq!(pull_facts(bad).map(|_| ()), Err("head"), "{bad:?}");
        }
        let short = format!(r#"{{"head":{{"sha":"{}"}}}}"#, &SHA[..39]);
        assert_eq!(pull_facts(&short).map(|_| ()), Err("head"));
        let upper = format!(r#"{{"head":{{"sha":"{}"}}}}"#, SHA.to_uppercase());
        assert_eq!(pull_facts(&upper).map(|_| ()), Err("head"));
    }

    #[test]
    fn the_head_alone_survives_other_facts_that_have_the_wrong_shape() {
        assert_eq!(pull_head(&pull("merged", "-1", "null", "null")), Some(SHA.to_string()));
        assert_eq!(
            pull_head(&pull("open", "2", &repo("a/b"), &repo("o/r"))),
            Some(SHA.to_string())
        );
        // an exception in the python (a repository that is a string) leaves nothing printed
        assert_eq!(pull_head(&pull("open", "2", "\"a/b\"", &repo("o/r"))), None);
        assert_eq!(pull_head(&pull("open", "2", &repo("a/b"), "\"o/r\"")), None);
        for bad in ["", "[]", "{}", r#"{"head":{"sha":"short"}}"#, r#"{"head":"x"}"#] {
            assert_eq!(pull_head(bad), None, "{bad:?}");
        }
    }

    // ----- check_files -------------------------------------------------------------------------

    fn globs(list: &[&str]) -> Vec<DenyGlob> {
        list.iter().map(|g| DenyGlob::new(g)).collect()
    }

    fn default_globs() -> Vec<DenyGlob> {
        globs(&[
            ".github/**",
            "**/.github/**",
            ".github/**",
            "**/build.rs",
            ".cargo/**",
            "**/Cargo.toml",
            "**/Cargo.lock",
            "**/package.json",
            "**/package-lock.json",
        ])
    }

    fn files(names: &[&str]) -> String {
        serde_json::Value::Array(
            names
                .iter()
                .map(|n| serde_json::json!({"filename": n, "status": "modified"}))
                .collect(),
        )
        .to_string()
    }

    #[test]
    fn a_clean_complete_list_reads_clean() {
        assert_eq!(
            check_files(&files(&["crates/x/src/lib.rs", "docs/a.md"]), 2, &default_globs()),
            FilesRead::Clean { files: 2 }
        );
    }

    #[test]
    fn a_refused_filename_names_the_first_and_counts_all() {
        let got = check_files(
            &files(&["a.rs", ".github/workflows/ci.yml", "Cargo.toml", "b/Cargo.lock"]),
            4,
            &default_globs(),
        );
        assert_eq!(
            got,
            FilesRead::Denied {
                renames: false,
                path: ".github/workflows/ci.yml".into(),
                glob: ".github/**".into(),
                all: 3
            }
        );
    }

    #[test]
    fn a_rename_away_from_a_refused_path_is_refused_as_a_rename() {
        let text = r#"[{"filename":"docs/new.yml","status":"renamed","previous_filename":".github/workflows/old.yml"}]"#;
        assert_eq!(
            check_files(text, 1, &default_globs()),
            FilesRead::Denied {
                renames: true,
                path: ".github/workflows/old.yml".into(),
                glob: ".github/**".into(),
                all: 1
            }
        );
        let null_prev = r#"[{"filename":"docs/new.yml","previous_filename":null}]"#;
        assert_eq!(check_files(null_prev, 1, &default_globs()), FilesRead::Clean { files: 1 });
        let empty_prev = r#"[{"filename":"docs/new.yml","previous_filename":""}]"#;
        assert_eq!(check_files(empty_prev, 1, &default_globs()), FilesRead::Clean { files: 1 });
    }

    #[test]
    fn the_refused_path_and_glob_are_printed_escaped() {
        let got = check_files(&files(&[".github/x\ny.yml"]), 1, &default_globs());
        assert_eq!(
            got,
            FilesRead::Denied {
                renames: false,
                path: ".github/x\\x0ay.yml".into(),
                glob: ".github/**".into(),
                all: 1
            }
        );
        let weird = check_files(&files(&["a/\u{e9}/\u{1f600}"]), 1, &globs(&["a/**"]));
        assert_eq!(
            weird,
            FilesRead::Denied {
                renames: false,
                path: "a/\\xe9/\\U0001f600".into(),
                glob: "a/**".into(),
                all: 1
            }
        );
    }

    #[test]
    fn an_order_of_checks_refused_path_then_duplicate_then_count() {
        let g = default_globs();
        // refused beats duplicate and a short list
        assert!(matches!(
            check_files(&files(&["a", "a", ".github/x"]), 9, &g),
            FilesRead::Denied { .. }
        ));
        // duplicate beats a short list
        assert_eq!(
            check_files(&files(&["a", "a"]), 9, &g),
            FilesRead::Duplicate { name: "a".into() }
        );
        assert_eq!(
            check_files(&files(&["a", "b"]), 3, &g),
            FilesRead::Incomplete { got: 2, want: 3 }
        );
        assert_eq!(
            check_files(&files(&["a", "b", "c"]), 2, &g),
            FilesRead::Incomplete { got: 3, want: 2 }
        );
        assert_eq!(
            check_files(&files(&["A", "a"]), 2, &g),
            FilesRead::Clean { files: 2 },
            "a duplicate is compared as written"
        );
    }

    #[test]
    fn a_duplicate_name_is_printed_escaped() {
        assert_eq!(
            check_files(&files(&["a\nb", "a\nb"]), 2, &default_globs()),
            FilesRead::Duplicate { name: "a\\x0ab".into() }
        );
    }

    #[test]
    fn the_pages_of_a_paginated_list_are_joined_whatever_their_shape() {
        let g = default_globs();
        assert_eq!(
            check_files(&format!("{}{}", files(&["a", "b"]), files(&["c"])), 3, &g),
            FilesRead::Clean { files: 3 }
        );
        let objects = r#"{"filename":"a"}{"filename":"b"}"#;
        assert_eq!(check_files(objects, 2, &g), FilesRead::Clean { files: 2 });
        assert_eq!(check_files("[]", 0, &g), FilesRead::Clean { files: 0 });
        assert_eq!(
            check_files("", 0, &g),
            FilesRead::Clean { files: 0 },
            "no page and no file is a count of 0"
        );
    }

    #[test]
    fn a_list_that_is_not_file_entries_is_unreadable() {
        let g = default_globs();
        for bad in [
            "gh: HTTP 502",
            "[1]",
            r#"["a"]"#,
            "[[]]",
            r#"[{"status":"modified"}]"#,
            r#"[{"filename":""}]"#,
            r#"[{"filename":3}]"#,
            r#"[{"filename":null}]"#,
            r#"[{"filename":"a","previous_filename":3}]"#,
            r#"[{"filename":"a","previous_filename":["b"]}]"#,
            r#"[{"filename":"a"},{"nope":1}]"#,
            r#"[{"filename":"a"}] trailing"#,
            "7",
        ] {
            assert_eq!(check_files(bad, 1, &g), FilesRead::Unreadable, "{bad:?}");
        }
    }

    #[test]
    fn a_page_that_cannot_be_read_hides_a_refused_path_on_an_earlier_one_from_nobody() {
        // The bash reads every page before it judges any path: one bad entry is an unreadable list even
        // when an earlier entry would have been refused.
        let text = r#"[{"filename":".github/x"},{"filename":7}]"#;
        assert_eq!(check_files(text, 2, &default_globs()), FilesRead::Unreadable);
    }

    // ----- read_runs ---------------------------------------------------------------------------

    fn sha() -> Sha40 {
        Sha40::parse(SHA, quote).unwrap()
    }

    const OTHER: &str = "2222222222222222222222222222222222222222";

    fn run(id: &str, head: &str, event: &str, repo: &str) -> String {
        format!(
            r#"{{"id":{id},"head_sha":"{head}","event":"{event}","status":"completed","conclusion":"action_required","head_repository":{{"full_name":"{repo}"}}}}"#
        )
    }

    fn page(total: &str, runs: &[String]) -> String {
        format!(r#"{{"total_count":{total},"workflow_runs":[{}]}}"#, runs.join(","))
    }

    fn ids(read: &RunsRead) -> Vec<String> {
        match read {
            RunsRead::Read { approvable, .. } => {
                approvable.iter().map(|r| r.id().as_str().to_string()).collect()
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_held_run_of_this_head_event_and_repository_is_approvable_and_listed_as_held() {
        let text = page("1", &[run("101", SHA, "pull_request", "contrib/r")]);
        let read = read_runs(&text, &sha(), "contrib/r");
        assert_eq!(ids(&read), ["101"]);
        let RunsRead::Read { left, held, .. } = read else { panic!() };
        assert!(left.is_empty());
        assert_eq!(held, ["101"]);
    }

    #[test]
    fn a_run_of_another_head_event_or_repository_is_listed_with_its_reason_and_left() {
        let text = page(
            "5",
            &[
                run("102", OTHER, "pull_request", "contrib/r"),
                run("103", SHA, "pull_request_target", "contrib/r"),
                run("104", SHA, "pull_request", "other/fork"),
                run("105", SHA, "pull_request", "Contrib/R"),
                run("106", SHA, "workflow_run", "contrib/r"),
            ],
        );
        let RunsRead::Read { approvable, left, held, .. } = read_runs(&text, &sha(), "contrib/r")
        else {
            panic!()
        };
        assert_eq!(
            approvable.iter().map(|r| r.id().as_str()).collect::<Vec<_>>(),
            ["105"],
            "the repository is compared in lower case"
        );
        assert_eq!(
            left,
            [
                "run 102: head is 22222222, not a1b2c3d4",
                "run 103: event is pull_request_target, not pull_request",
                "run 104: head repository is other/fork, not contrib/r",
                "run 106: event is workflow_run, not pull_request",
            ]
        );
        assert_eq!(held, ["102", "103", "104", "105", "106"]);
    }

    #[test]
    fn a_run_that_does_not_say_action_required_is_left_whatever_the_query_filter_said() {
        let text = r#"{"total_count":2,"workflow_runs":[
            {"id":105,"head_sha":"a1b2c3d4e5f60718293a4b5c6d7e8f9012345678","event":"pull_request","status":"in_progress","conclusion":null,"head_repository":{"full_name":"contrib/r"}},
            {"id":106,"head_sha":"a1b2c3d4e5f60718293a4b5c6d7e8f9012345678","event":"pull_request","status":"action_required","conclusion":null,"head_repository":{"full_name":"contrib/r"}}]}"#;
        let RunsRead::Read { approvable, left, held, .. } = read_runs(text, &sha(), "contrib/r")
        else {
            panic!()
        };
        assert_eq!(left, ["run 105: not at action_required (status in_progress, conclusion none)"]);
        assert_eq!(approvable.len(), 1, "status action_required is held too");
        assert_eq!(held, ["106"]);
    }

    #[test]
    fn the_runs_are_taken_lowest_id_first_and_a_run_on_two_pages_counts_once() {
        let a = run("103", SHA, "pull_request", "contrib/r");
        let b = run("101", SHA, "pull_request", "contrib/r");
        let c = run("102", SHA, "pull_request", "contrib/r");
        let text = format!("{}{}", page("3", &[a.clone(), b]), page("3", &[a, c]));
        assert_eq!(ids(&read_runs(&text, &sha(), "contrib/r")), ["101", "102", "103"]);
    }

    #[test]
    fn a_total_count_that_is_not_the_runs_read_is_incomplete_and_names_both_numbers() {
        let runs: Vec<String> = (1..=100)
            .map(|i| run(&(200 + i).to_string(), SHA, "pull_request", "contrib/r"))
            .collect();
        assert_eq!(
            read_runs(&page("150", &runs), &sha(), "contrib/r"),
            RunsRead::Incomplete { read: 100, total: "150".into() }
        );
        assert_eq!(
            read_runs(&page("5", &[]), &sha(), "contrib/r"),
            RunsRead::Incomplete { read: 0, total: "5".into() }
        );
        assert_eq!(
            read_runs(
                &page("0", &[run("1", SHA, "pull_request", "contrib/r")]),
                &sha(),
                "contrib/r"
            ),
            RunsRead::Incomplete { read: 1, total: "0".into() }
        );
    }

    #[test]
    fn no_runs_with_a_total_of_zero_is_no_runs_and_no_page_at_all_is_unreadable() {
        let RunsRead::Read { approvable, left, held, bad_id } =
            read_runs(&page("0", &[]), &sha(), "contrib/r")
        else {
            panic!()
        };
        assert_eq!(bad_id, None);
        assert!(approvable.is_empty() && left.is_empty() && held.is_empty());
        for bad in ["", "   ", "gh: HTTP 502", "[]", "{}", "null"] {
            assert_eq!(read_runs(bad, &sha(), "contrib/r"), RunsRead::Unreadable, "{bad:?}");
        }
    }

    #[test]
    fn pages_that_disagree_about_total_count_or_that_are_not_pages_are_unreadable() {
        let r = run("1", SHA, "pull_request", "contrib/r");
        let s = run("2", SHA, "pull_request", "contrib/r");
        assert_eq!(
            read_runs(
                &format!("{}{}", page("1", std::slice::from_ref(&r)), page("2", &[s])),
                &sha(),
                "contrib/r"
            ),
            RunsRead::Unreadable
        );
        for bad in [
            r#"{"total_count":"1","workflow_runs":[]}"#,
            r#"{"total_count":-1,"workflow_runs":[]}"#,
            r#"{"total_count":1.5,"workflow_runs":[]}"#,
            r#"{"total_count":true,"workflow_runs":[]}"#,
            r#"{"total_count":0}"#,
            r#"{"total_count":0,"workflow_runs":{}}"#,
            r#"{"workflow_runs":[]}"#,
            r#"[{"total_count":0,"workflow_runs":[]}]"#,
        ] {
            assert_eq!(read_runs(bad, &sha(), "contrib/r"), RunsRead::Unreadable, "{bad:?}");
        }
        assert_eq!(
            read_runs(&format!("{}x", page("1", &[r])), &sha(), "contrib/r"),
            RunsRead::Unreadable
        );
    }

    #[test]
    fn a_run_id_must_be_a_positive_integer() {
        for bad in ["0", "-3", "1.5", "5.0", "true", "\"101\"", "null", "1e2"] {
            let text = page("1", &[run(bad, SHA, "pull_request", "contrib/r")]);
            assert_eq!(read_runs(&text, &sha(), "contrib/r"), RunsRead::Unreadable, "id {bad}");
        }
        let missing = r#"{"total_count":1,"workflow_runs":[{"head_sha":"x"}]}"#;
        assert_eq!(read_runs(missing, &sha(), "contrib/r"), RunsRead::Unreadable);
        let not_object = r#"{"total_count":1,"workflow_runs":[7]}"#;
        assert_eq!(read_runs(not_object, &sha(), "contrib/r"), RunsRead::Unreadable);
    }

    #[test]
    fn a_run_id_larger_than_64_bits_is_read_as_the_number_it_is_and_never_named_to_gh_when_longer_than_20_digits()
     {
        let twenty = "18446744073709551615";
        let text = page("1", &[run(twenty, SHA, "pull_request", "contrib/r")]);
        assert_eq!(ids(&read_runs(&text, &sha(), "contrib/r")), [twenty]);
        let twenty_one = "123456789012345678901";
        let text = page("1", &[run(twenty_one, SHA, "pull_request", "contrib/r")]);
        let RunsRead::Read { approvable, bad_id, held, .. } = read_runs(&text, &sha(), "contrib/r")
        else {
            panic!()
        };
        assert!(approvable.is_empty(), "21 digits is not an id this verb names");
        assert_eq!((bad_id.as_deref(), held), (Some(twenty_one), vec![twenty_one.to_string()]));
    }

    #[test]
    fn a_head_repository_that_is_not_an_object_makes_the_whole_read_unreadable() {
        // `(r.get("head_repository") or {}).get("full_name")` raises for a truthy non-object, and the
        // bash program then exits 1 for the whole list.
        for bad in ["\"x/y\"", "[1]", "7", "true"] {
            let text = format!(
                r#"{{"total_count":1,"workflow_runs":[{{"id":5,"head_sha":"{SHA}","event":"pull_request","status":"completed","conclusion":"action_required","head_repository":{bad}}}]}}"#
            );
            assert_eq!(read_runs(&text, &sha(), "contrib/r"), RunsRead::Unreadable, "{bad}");
        }
        for ok in ["null", "false", "0", "\"\"", "[]", "{}"] {
            let text = format!(
                r#"{{"total_count":1,"workflow_runs":[{{"id":5,"head_sha":"{SHA}","event":"pull_request","status":"completed","conclusion":"action_required","head_repository":{ok}}}]}}"#
            );
            let RunsRead::Read { approvable, left, .. } = read_runs(&text, &sha(), "contrib/r")
            else {
                panic!("{ok}")
            };
            assert!(approvable.is_empty(), "{ok}");
            assert_eq!(left, ["run 5: head repository is unknown, not contrib/r"], "{ok}");
        }
    }

    #[test]
    fn the_reasons_are_escaped_and_cut() {
        let long = "e".repeat(60);
        let text = page("1", &[run("5", SHA, &format!("pull\\nrequest{long}"), "contrib/r")]);
        let RunsRead::Read { left, .. } = read_runs(&text, &sha(), "contrib/r") else { panic!() };
        assert_eq!(
            left,
            [format!("run 5: event is pull\\x0arequest{}..., not pull_request", "e".repeat(25))]
        );
        let text = format!(
            r#"{{"total_count":1,"workflow_runs":[{{"id":6,"head_sha":"{SHA}","event":"pull_request","status":"na\nme","conclusion":null}}]}}"#
        );
        let RunsRead::Read { left, .. } = read_runs(&text, &sha(), "contrib/r") else { panic!() };
        assert_eq!(left, ["run 6: not at action_required (status na\\x0ame, conclusion none)"]);
    }

    #[test]
    fn the_first_head_sha_that_differs_is_cut_to_eight_and_a_missing_one_is_unknown() {
        let text = format!(
            r#"{{"total_count":2,"workflow_runs":[{{"id":5,"head_sha":null,"event":"pull_request","status":"completed","conclusion":"action_required","head_repository":{{"full_name":"contrib/r"}}}},{{"id":6,"head_sha":"{SHA}x","event":"pull_request","status":"completed","conclusion":"action_required","head_repository":{{"full_name":"contrib/r"}}}}]}}"#
        );
        let RunsRead::Read { left, .. } = read_runs(&text, &sha(), "contrib/r") else { panic!() };
        assert_eq!(
            left,
            ["run 5: head is unknown, not a1b2c3d4", "run 6: head is a1b2c3d4, not a1b2c3d4"]
        );
    }
}
