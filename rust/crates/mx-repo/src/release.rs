//! `maintainer-repo release-check`: is a release due, and which digit moves.
//!
//! The report reads the commit range `LAST_TAG..origin/main` with `git`, counts
//! files under the profile's `PROD_GLOBS` and `SHIPPED_GLOBS`, and reads the
//! `CHANGELOG.md` of the *working tree*, which is the file a human is about to
//! tag. The text of every line is the bash's.
//!
//! The CHANGELOG logic is pure ([`unreleased_section`], [`ChangelogFacts`],
//! [`verdict`]) and is tested without a process. It does what the bash's
//! `sed | grep` pipeline does: the Unreleased section runs from a line that
//! starts `## [Unreleased]` to the next line that starts `## [` and a digit,
//! every `## [` line is dropped, and counts are of lines.
//!
//! `changelog.d/` is read from the same working tree ([`read_fragments`]). A fragment is a release
//! note a pull request carries in its own file (lacs-project/sysknife#878): its first line names
//! the section and the rest is the entry. Until a release folds them into `CHANGELOG.md` the
//! Unreleased section is empty, and the three counts would read nothing for a release that holds
//! a security fix. The bash appends each fragment that counts to the Unreleased text as an
//! `### <section>` heading and its body; this does the same per line, without holding the text.
//!
//! Kept as the bash has it, each pinned by a test:
//!
//! - A `Security` entry with no production file says a release is optional and
//!   still names the middle digit: the digit rule does not read the production
//!   count.
//! - The wording count is of *lines*, so two phrases on one line count once.
//! - A failed tag fetch is not checked: git's error goes to standard error and
//!   the report is built from the refs on disk.
//! - A failed `git rev-list --count` leaves the count empty and the report goes
//!   on, printing `commits since: ` with nothing after it.
//! - The wording match is ASCII case-insensitive. `grep -i` under a UTF-8
//!   locale also folds a few non-ASCII letters (the Kelvin sign for `k`, the
//!   long s for `s`); this port does not (decision P1H-9). A CHANGELOG with a
//!   NUL byte makes `grep -v` print `Binary file ... matches` where this port
//!   reads the lines (decision P1H-9).

use crate::ctx::{Call, Ctx, R};
use crate::shellish::{cmd_subst, indent4, lines, read_words};
use crate::{Settings, enter_repo};
use std::io::BufRead;

/// The longest line the scan keeps. A longer line is cut to this length: the
/// patterns the scan looks for sit at the start of a line or are short phrases
/// (decision P1H-15), and a CHANGELOG is read with a buffer of this size, not whole.
pub const MAX_LINE: usize = 1 << 20;

/// The directory a pull request leaves its release note in, relative to the repository.
pub const FRAGMENT_DIR: &str = "changelog.d";

/// The most bytes of a first line, or of a name, that the report shows.
pub const MAX_NAME_SHOWN: usize = 40;

/// What a fragment adds to the three counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FragmentCounts {
    /// Lines that start `### Security`: the heading the first line becomes, and any in the body.
    pub security: usize,
    /// Lines that start `### Added`.
    pub added: usize,
    /// Lines that hold removed-capability wording.
    pub breaking: usize,
}

/// How one fragment reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FragmentRead {
    /// The first line is one of the four sections and the body is an entry.
    Counted(FragmentCounts),
    /// The body is `none:` and a reason, which writes nothing.
    NoEntry,
    /// The first line is none of the four sections: the line as it was read, NUL bytes and
    /// trailing white space dropped.
    UnknownSection(Vec<u8>),
}

/// What the report reads out of `changelog.d/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fragments {
    /// Fragments opened and read to the end, whatever they turned out to say.
    pub read: usize,
    /// Fragments that counted.
    pub counted: usize,
    /// Their sum.
    pub counts: FragmentCounts,
    /// One line for each fragment named instead of counted, in name order.
    pub notes: Vec<String>,
    /// Fragments (or the directory) that could not be read.
    pub bad: usize,
}

/// `[:space:]` in the C locale.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// The three counts of one line: the same tests the Unreleased section's lines go through.
fn tally(counts: &mut FragmentCounts, text: &[u8]) {
    if text.starts_with(b"### Security") {
        counts.security += 1;
    }
    if text.starts_with(b"### Added") {
        counts.added += 1;
    }
    if has_removed_wording(text) {
        counts.breaking += 1;
    }
}

/// Reads one fragment as the bash does with `$(<file)`, a `${first%...}` and two `case`s: NUL
/// bytes are gone before anything is read; the first line, trailing white space dropped, is
/// exactly one of `Added`, `Changed`, `Fixed` or `Security` or the fragment is named and not
/// counted; a body that starts, after any white space, with `none:` adds nothing; otherwise the
/// first line is a heading of its section and every line of the body is read for the counts.
///
/// # Errors
///
/// The reader failed. The fragment is then unread, never empty.
pub fn read_fragment(mut reader: impl BufRead) -> std::io::Result<FragmentRead> {
    let mut line = Vec::new();
    read_line_bounded(&mut reader, &mut line)?;
    line.retain(|byte| *byte != 0);
    while line.last().is_some_and(|&byte| is_space(byte)) {
        line.pop();
    }
    let mut counts = FragmentCounts::default();
    match line.as_slice() {
        b"Security" => counts.security = 1,
        b"Added" => counts.added = 1,
        b"Changed" | b"Fixed" => {}
        _ => return Ok(FragmentRead::UnknownSection(line)),
    }
    let mut started = false;
    while read_line_bounded(&mut reader, &mut line)? {
        line.retain(|byte| *byte != 0);
        if !started {
            // Blank lines before the body say nothing; the first line with text decides `none:`.
            if let Some(lead) = line.iter().position(|&byte| !is_space(byte)) {
                if line[lead..].starts_with(b"none:") {
                    return Ok(FragmentRead::NoEntry);
                }
                started = true;
            }
        }
        if started {
            tally(&mut counts, &line);
        }
    }
    Ok(FragmentRead::Counted(counts))
}

/// A name or a first line is text a contributor wrote. Only letters, digits, space and
/// `._/+@=,:#()-` reach the terminal; every other byte shows as `?`, so a newline cannot
/// start a line of the report and an escape cannot reach the terminal.
fn plain(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| {
            let kept = byte.is_ascii_alphanumeric()
                || matches!(byte, b' ' | b'.' | b'_' | b'/' | b'+' | b'@' | b'=' | b',' | b':')
                || matches!(byte, b'#' | b'(' | b')' | b'-');
            if kept { char::from(*byte) } else { '?' }
        })
        .collect()
}

/// Reads `changelog.d/` of the working tree. `None` is no such directory (a regular file of that
/// name is not one), so a repository without fragments prints what it printed before.
///
/// The files are every `*.md` except exactly `README.md`, dot files included, in byte order:
/// the selection `scripts/release_versions.py` makes with `glob("*.md")`. Anything that cannot be
/// read is named and counted in [`Fragments::bad`], never skipped: a Security fragment that was
/// missed would read as a release with no security fix.
#[must_use]
pub fn read_fragments(dir: &std::path::Path) -> Option<Fragments> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    if !std::fs::metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return None;
    }
    let mut got = Fragments::default();
    let mut names: Vec<Vec<u8>> = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries {
                match entry {
                    Ok(entry) => names.push(entry.file_name().into_vec()),
                    Err(_) => got.bad += 1,
                }
            }
        }
        Err(_) => got.bad += 1,
    }
    if got.bad > 0 {
        got.notes.push(format!("could not list: {FRAGMENT_DIR}"));
    }
    names.retain(|name| name.ends_with(b".md") && name.as_slice() != b"README.md");
    names.sort();
    for name in names {
        let shown = plain(&name);
        let path = dir.join(std::ffi::OsStr::from_bytes(&name));
        let read = if path.is_file() {
            std::fs::File::open(&path).and_then(|file| read_fragment(std::io::BufReader::new(file)))
        } else {
            Err(std::io::Error::other("not a file"))
        };
        match read {
            Err(_) => {
                got.bad += 1;
                got.notes.push(format!("could not read: {FRAGMENT_DIR}/{shown}"));
            }
            Ok(FragmentRead::NoEntry) => got.read += 1,
            Ok(FragmentRead::Counted(counts)) => {
                got.read += 1;
                got.counted += 1;
                got.counts.security += counts.security;
                got.counts.added += counts.added;
                got.counts.breaking += counts.breaking;
            }
            Ok(FragmentRead::UnknownSection(first)) => {
                got.read += 1;
                let mut first = plain(&first);
                if first.len() > MAX_NAME_SHOWN {
                    first.truncate(MAX_NAME_SHOWN);
                    first.push_str("...");
                }
                got.notes.push(format!(
                    "not counted: {FRAGMENT_DIR}/{shown}, first line '{first}' is not Added, Changed, Fixed or Security"
                ));
            }
        }
    }
    Some(got)
}

/// The section's facts with the fragments added: the fragment text follows the Unreleased
/// section, so each count is the sum and the text is empty only when both are.
#[must_use]
pub fn with_fragments(mut facts: ChangelogFacts, fragments: &Fragments) -> ChangelogFacts {
    facts.security += fragments.counts.security;
    facts.added += fragments.counts.added;
    facts.breaking += fragments.counts.breaking;
    facts.empty = facts.empty && fragments.counted == 0;
    facts
}

/// What the report reads out of the CHANGELOG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangelogFacts {
    /// Lines of the Unreleased section that start `### Security`.
    pub security: usize,
    /// Lines that start `### Added`.
    pub added: usize,
    /// Lines that hold removed-capability wording.
    pub breaking: usize,
    /// The section holds only white space, or there is no CHANGELOG.
    pub empty: bool,
    /// The first line that starts `## [` and a digit, read from the whole file.
    pub newest_heading: Option<String>,
}

/// The scan the bash's `sed -n '/^## \[Unreleased\]/,/^## \[[0-9]/p' | grep -v '^## \['` and
/// the greps after it make, one line at a time: the Unreleased section runs from
/// a line that starts `## [Unreleased]` to the next line that starts `## [` and
/// a digit, and can open again later.
struct Scan {
    inside: bool,
    security: usize,
    added: usize,
    breaking: usize,
    empty: bool,
    newest_heading: Option<String>,
    kept: Option<Vec<u8>>,
}

impl Scan {
    fn new(collect: bool) -> Self {
        Self {
            inside: false,
            security: 0,
            added: 0,
            breaking: 0,
            empty: true,
            newest_heading: None,
            kept: collect.then(Vec::new),
        }
    }

    /// One line without its newline.
    fn feed(&mut self, line: &[u8]) {
        if self.newest_heading.is_none() && is_version_heading(line) {
            self.newest_heading = Some(String::from_utf8_lossy(&cmd_subst(line)).into_owned());
        }
        let in_section = if self.inside {
            if is_version_heading(line) {
                self.inside = false;
            }
            true
        } else if line.starts_with(b"## [Unreleased]") {
            self.inside = true;
            true
        } else {
            false
        };
        if !in_section || line.starts_with(b"## [") {
            return;
        }
        // `$(...)` drops NUL bytes from the whole section.
        let text: Vec<u8> = line.iter().copied().filter(|byte| *byte != 0).collect();
        if text.starts_with(b"### Security") {
            self.security += 1;
        }
        if text.starts_with(b"### Added") {
            self.added += 1;
        }
        if has_removed_wording(&text) {
            self.breaking += 1;
        }
        if !text.iter().all(|&byte| is_space(byte)) {
            self.empty = false;
        }
        if let Some(kept) = &mut self.kept {
            kept.extend_from_slice(&text);
            kept.push(b'\n');
        }
    }

    fn facts(self) -> ChangelogFacts {
        ChangelogFacts {
            security: self.security,
            added: self.added,
            breaking: self.breaking,
            empty: self.empty,
            newest_heading: self.newest_heading,
        }
    }
}

/// Reads one line into `buf` (without the newline), keeping at most [`MAX_LINE`]
/// bytes and discarding the rest of a longer one. `Ok(false)` at end of input.
fn read_line_bounded(reader: &mut impl BufRead, buf: &mut Vec<u8>) -> std::io::Result<bool> {
    buf.clear();
    let mut seen_any = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(seen_any);
        }
        seen_any = true;
        let (take, done) = match chunk.iter().position(|byte| *byte == b'\n') {
            Some(at) => (at, true),
            None => (chunk.len(), false),
        };
        let room = MAX_LINE.saturating_sub(buf.len());
        buf.extend_from_slice(&chunk[..take.min(room)]);
        reader.consume(take + usize::from(done));
        if done {
            return Ok(true);
        }
    }
}

/// Reads the facts from a CHANGELOG stream with a bounded buffer. A read error
/// ends the scan with what was counted so far, as `sed` prints what it read
/// before its error.
pub fn changelog_facts_from(mut reader: impl BufRead) -> ChangelogFacts {
    let mut scan = Scan::new(false);
    let mut line = Vec::new();
    while let Ok(true) = read_line_bounded(&mut reader, &mut line) {
        scan.feed(&line);
    }
    scan.facts()
}

/// The Unreleased section of a CHANGELOG, as the bash leaves it after `$(...)`.
#[must_use]
pub fn unreleased_section(changelog: &[u8]) -> Vec<u8> {
    let mut scan = Scan::new(true);
    for line in lines(changelog) {
        scan.feed(line);
    }
    cmd_subst(&scan.kept.unwrap_or_default())
}

/// `^## \[[0-9]`.
fn is_version_heading(line: &[u8]) -> bool {
    line.strip_prefix(b"## [").is_some_and(|rest| rest.first().is_some_and(u8::is_ascii_digit))
}

/// Reads the facts from a CHANGELOG held in memory. `None` is a file that could
/// not be read: the bash sends `sed`'s and `grep`'s errors to /dev/null and goes
/// on as if the section were empty.
#[must_use]
pub fn changelog_facts(changelog: Option<&[u8]>) -> ChangelogFacts {
    changelog_facts_from(std::io::Cursor::new(changelog.unwrap_or(b"")))
}

/// `grep -iE 'no longer|used to (succeed|work)|refuses'` on one line.
fn has_removed_wording(line: &[u8]) -> bool {
    let lower = line.to_ascii_lowercase();
    [&b"no longer"[..], b"used to succeed", b"used to work", b"refuses"]
        .iter()
        .any(|phrase| lower.windows(phrase.len()).any(|window| window == *phrase))
}

/// The two verdict lines of the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// No production file changed.
    DocsOnly,
    /// A Security entry or removed-capability wording is unreleased.
    ReleaseDue,
    /// Production code changed.
    Worthwhile,
}

/// The verdict: the production count first, then a Security entry or removed
/// wording, else worthwhile.
#[must_use]
pub fn verdict(prod: usize, security: usize, breaking: usize) -> Verdict {
    if prod == 0 {
        Verdict::DocsOnly
    } else if security > 0 || breaking > 0 {
        Verdict::ReleaseDue
    } else {
        Verdict::Worthwhile
    }
}

/// Which digit moves: the middle one when a Security entry or removed wording
/// is present, whatever the production count says.
#[must_use]
pub fn digit_is_middle(security: usize, breaking: usize) -> bool {
    breaking > 0 || security > 0
}

fn yes_no(count: usize) -> &'static str {
    if count > 0 { "yes" } else { "no" }
}

/// The lines after the empty line that follows the counts.
#[must_use]
pub fn closing_lines(prod: usize, facts: &ChangelogFacts) -> Vec<String> {
    let mut out = Vec::new();
    match verdict(prod, facts.security, facts.breaking) {
        Verdict::DocsOnly => {
            out.push("verdict: docs and tests only. A release is optional.".into());
        }
        Verdict::ReleaseDue => {
            out.push("verdict: RELEASE DUE. A fix that removes a capability, or a security".into());
            out.push(
                "         fix, is sitting unreleased, so every installed copy is still".into(),
            );
            out.push("         affected.".into());
        }
        Verdict::Worthwhile => {
            out.push("verdict: release worthwhile; production code changed.".into());
        }
    }
    if digit_is_middle(facts.security, facts.breaking) {
        out.push("digit:   middle. Something that used to succeed now refuses, which".into());
        out.push("         docs/release.md counts as a break in the 0.y series.".into());
    } else {
        out.push("digit:   last. Compatible additions and fixes.".into());
    }
    out.push(String::new());
    out.push("Cutting one is a human decision: crates.io and npm versions can never be".into());
    out.push("replaced.".into());
    out
}

/// `git diff --name-only RANGE -- GLOBS | wc -l`, with git's error let through.
#[allow(
    clippy::naive_bytecount,
    reason = "a path listing is short, and a new dependency for it is not worth it"
)]
fn count_paths(ctx: &mut Ctx<'_>, range: &str, globs: &[String], line: u32) -> Option<usize> {
    let mut argv: Vec<String> =
        ["git", "diff", "--name-only", range, "--"].map(String::from).to_vec();
    argv.extend(globs.iter().cloned());
    let done = ctx.exec(&Call::new(argv).cwd(ctx.cwd.as_deref()));
    ctx.show_err(&done);
    // Without `wc` the count is the empty string (decision P1H-16).
    if ctx.missing_tool("wc", line) {
        return None;
    }
    Some(done.stdout.iter().filter(|byte| **byte == b'\n').count())
}

/// `$(git ARGS)` with git's standard error let through: the stdout without trailing newlines.
fn capture(ctx: &mut Ctx<'_>, args: &[&str]) -> (bool, String) {
    let done = ctx.git(args);
    ctx.show_err(&done);
    (done.ok(), String::from_utf8_lossy(&cmd_subst(&done.stdout)).into_owned())
}

/// Which tree the CHANGELOG comes from, and whether the counts and the file can disagree. The
/// fragments are read from the same tree, so an uncommitted one is as much "not on origin/main
/// yet" as an edited CHANGELOG: `git status` is asked about `changelog.d` too when it exists.
fn changelog_source(ctx: &mut Ctx<'_>, fragment_dir: bool) {
    let (_, branch) = capture(ctx, &["rev-parse", "--abbrev-ref", "HEAD"]);
    ctx.say(&format!("CHANGELOG read from:        the working tree ({branch})"));
    let mut paths = vec!["status", "--porcelain", "CHANGELOG.md"];
    if fragment_dir {
        paths.push(FRAGMENT_DIR);
    }
    let (_, status) = capture(ctx, &paths);
    if !status.is_empty() {
        ctx.say("                           uncommitted, so origin/main does not have it yet");
        return;
    }
    let ancestor = ctx.git(&["merge-base", "--is-ancestor", "HEAD", "origin/main"]);
    ctx.show_out(&ancestor);
    if !ancestor.ok() {
        ctx.say("                           HEAD is not on origin/main; the counts above are");
        return;
    }
    // Being an ancestor is exactly the stale case.
    let behind = ctx.git(&["rev-list", "--count", "HEAD..origin/main"]);
    let text = if behind.ok() {
        String::from_utf8_lossy(&cmd_subst(&behind.stdout)).into_owned()
    } else {
        String::from_utf8_lossy(&cmd_subst(&[behind.stdout.as_slice(), b"0"].concat())).into_owned()
    };
    let text = if text.is_empty() { "0".to_string() } else { text };
    if crate::shellish::bash_integer(&text).is_some_and(|count| count > 0) {
        ctx.say(&format!(
            "                           HEAD is {text} commit(s) BEHIND origin/main, so this"
        ));
        ctx.say("                           is NOT the CHANGELOG you are about to tag. Pull, then");
        ctx.say("                           run this again; the digit below may be wrong.");
    }
}

/// `changelog.d fragments read: N`, then one line for each fragment named instead of counted.
/// The line exists only when the directory does, so an empty directory and an unread one differ.
fn print_fragment_lines(ctx: &mut Ctx<'_>, fragments: Option<&Fragments>) {
    let Some(fragments) = fragments else { return };
    ctx.say(&format!("changelog.d fragments read: {}", fragments.read));
    for note in &fragments.notes {
        ctx.say(&format!("                           {note}"));
    }
}

/// The warning for input that could not be read, in the place of the empty-section one.
fn print_partial_warning(ctx: &mut Ctx<'_>, fragments: Option<&Fragments>) {
    if fragments.is_none_or(|got| got.bad == 0) {
        return;
    }
    ctx.say("WARNING: changelog.d could not be read in full, so the three lines above read");
    ctx.say("         partial input and this verdict rests on partial input. Whatever is named");
    ctx.say("         above as 'could not read' or 'could not list' is missing from them. Fix");
    ctx.say("         it, then run this again.");
}

/// The counts, the warnings and the verdict.
fn print_report(
    ctx: &mut Ctx<'_>,
    tag: &str,
    prod: usize,
    shipped: Option<usize>,
    facts: &ChangelogFacts,
    fragments: Option<&Fragments>,
) {
    ctx.say(&format!("production files touched:  {prod}"));
    if let Some(count) = shipped {
        ctx.say(&format!("shipped surface touched:    {count}"));
        if count == 0 {
            ctx.say(&format!(
                "                           nothing that installs has changed since {tag}, so a"
            ));
            ctx.say(
                "                           release would publish byte-identical artifacts and",
            );
            ctx.say(
                "                           any break named below is in CI, not in the product.",
            );
        }
    }
    print_fragment_lines(ctx, fragments);
    ctx.say(&format!("CHANGELOG Security section: {}", yes_no(facts.security)));
    ctx.say(&format!("CHANGELOG Added section:    {}", yes_no(facts.added)));
    ctx.say(&format!("removed-capability wording: {} occurrence(s)", facts.breaking));
    if facts.empty {
        ctx.say("WARNING: the Unreleased section is empty, so the three lines above read");
        ctx.say("         nothing and this verdict rests on file counts alone.");
        if let Some(top) = &facts.newest_heading {
            let heading = top.strip_prefix("## ").unwrap_or(top);
            ctx.say(&format!(
                "         The newest version heading is '{heading}'. If you have already"
            ));
            ctx.say("         promoted Unreleased into it, read that section instead.");
        }
    }
    print_partial_warning(ctx, fragments);
    ctx.put_out(b"\n");
    for line in closing_lines(prod, facts) {
        ctx.say(&line);
    }
}

/// `[ "$v" -gt 0 ]`: an empty value is the shell's "integer expected" error and reads false.
fn gt_zero(ctx: &mut Ctx<'_>, value: Option<usize>, line: u32) -> bool {
    if let Some(count) = value {
        return count > 0;
    }
    let name = ctx.script_name();
    ctx.put_err(format!("{name}: line {line}: [: : integer expected\n").as_bytes());
    false
}

fn count_text(value: Option<usize>) -> String {
    value.map_or_else(String::new, |count| count.to_string())
}

/// The report on a host that lacks `wc`, `sed`, `grep` or `tr`, line by line as the bash
/// makes it (decision P1H-16). The first three are where the bash reads the CHANGELOG, so
/// a missing `sed` or `grep` leaves the Unreleased text empty, a missing `grep` leaves each
/// count empty, a missing `tr` makes the section read as empty, and an empty count is the
/// shell's "integer expected" error wherever it is compared. A missing `wc` leaves the
/// production count empty, which is not `0`, and drops the shipped-surface lines.
#[allow(clippy::too_many_lines, reason = "one function per bash line would hide the order")]
fn print_report_without_tools(
    ctx: &mut Ctx<'_>,
    tag: &str,
    prod: Option<usize>,
    shipped: Option<usize>,
    facts: &ChangelogFacts,
    fragments: Option<&Fragments>,
) {
    let sed_ok = ctx.has_tool("sed");
    let grep_ok = ctx.has_tool("grep");
    let section_ok = sed_ok && grep_ok;
    // The fragments are read by the shell itself, with no tool, so they are in the text the
    // counts read whatever is missing, and a missing `sed` or `grep` only empties the section.
    let from_fragments = fragments.map(|got| got.counts).unwrap_or_default();
    // `sed ... 2>/dev/null | grep -v`: the message of a missing `sed` goes to /dev/null.
    ctx.missing_tool_if(!grep_ok, "grep", 153);
    let count = |ctx: &mut Ctx<'_>, line: u32, found: usize, extra: usize| -> Option<usize> {
        if ctx.missing_tool("grep", line) {
            None
        } else {
            Some(if section_ok { found } else { 0 } + extra)
        }
    };
    let security = count(ctx, 154, facts.security, from_fragments.security);
    let added = count(ctx, 155, facts.added, from_fragments.added);
    let breaking = count(ctx, 158, facts.breaking, from_fragments.breaking);
    ctx.say(&format!("production files touched:  {}", count_text(prod)));
    if let Some(count) = shipped {
        ctx.say(&format!("shipped surface touched:    {count}"));
        if count == 0 {
            ctx.say(&format!(
                "                           nothing that installs has changed since {tag}, so a"
            ));
            ctx.say(
                "                           release would publish byte-identical artifacts and",
            );
            ctx.say(
                "                           any break named below is in CI, not in the product.",
            );
        }
    }
    print_fragment_lines(ctx, fragments);
    let yes_security = gt_zero(ctx, security, 168);
    ctx.say(&format!("CHANGELOG Security section: {}", if yes_security { "yes" } else { "no" }));
    let yes_added = gt_zero(ctx, added, 169);
    ctx.say(&format!("CHANGELOG Added section:    {}", if yes_added { "yes" } else { "no" }));
    ctx.say(&format!("removed-capability wording: {} occurrence(s)", count_text(breaking)));
    let tr_missing = ctx.missing_tool("tr", 171);
    let section_empty = tr_missing
        || ((!section_ok || facts.empty) && fragments.is_none_or(|got| got.counted == 0));
    if section_empty {
        ctx.say("WARNING: the Unreleased section is empty, so the three lines above read");
        ctx.say("         nothing and this verdict rests on file counts alone.");
        if grep_ok && let Some(top) = &facts.newest_heading {
            let heading = top.strip_prefix("## ").unwrap_or(top);
            ctx.say(&format!(
                "         The newest version heading is '{heading}'. If you have already"
            ));
            ctx.say("         promoted Unreleased into it, read that section instead.");
        }
    }
    print_partial_warning(ctx, fragments);
    ctx.put_out(b"\n");
    // `[ "$prod" = 0 ]` is a string test; the two `-gt` tests are the shell's.
    let docs_only = prod == Some(0);
    let due = !docs_only && (gt_zero(ctx, security, 182) || gt_zero(ctx, breaking, 182));
    if docs_only {
        ctx.say("verdict: docs and tests only. A release is optional.");
    } else if due {
        ctx.say("verdict: RELEASE DUE. A fix that removes a capability, or a security");
        ctx.say("         fix, is sitting unreleased, so every installed copy is still");
        ctx.say("         affected.");
    } else {
        ctx.say("verdict: release worthwhile; production code changed.");
    }
    if gt_zero(ctx, breaking, 189) || gt_zero(ctx, security, 189) {
        ctx.say("digit:   middle. Something that used to succeed now refuses, which");
        ctx.say("         docs/release.md counts as a break in the 0.y series.");
    } else {
        ctx.say("digit:   last. Compatible additions and fixes.");
    }
    ctx.say("");
    ctx.say("Cutting one is a human decision: crates.io and npm versions can never be");
    ctx.say("replaced.");
}

/// `maintainer-repo release-check`.
pub fn cmd_release_check(ctx: &mut Ctx<'_>, settings: &Settings) -> R<i32> {
    enter_repo(ctx, settings, 74)?;
    let fetch = ctx.git(&["fetch", "-q", "--tags", "origin"]);
    ctx.show_both(&fetch);
    let described = ctx.git(&["describe", "--tags", "--abbrev=0", "origin/main"]);
    if !described.ok() {
        return Err(ctx.die("no tags"));
    }
    let tag = String::from_utf8_lossy(&cmd_subst(&described.stdout)).into_owned();
    let range = format!("{tag}..origin/main");
    let (_, n) = capture(ctx, &["rev-list", "--count", &range]);
    ctx.say(&format!("last tag: {tag}"));
    ctx.say(&format!("commits since: {n}"));
    if n == "0" {
        ctx.say("verdict: nothing to release");
        return Ok(0);
    }

    ctx.put_out(b"\n");
    let log = ctx.git(&["log", "--oneline", &range]);
    ctx.show_err(&log);
    // Without `sed` the log is run and nothing is printed (decision P1H-16).
    if !ctx.missing_tool("sed", 83) {
        ctx.put_out(&indent4(&log.stdout));
    }
    ctx.put_out(b"\n");

    let prod_globs = read_words(&settings.tunable(&ctx.vars, "PROD_GLOBS").unwrap_or_default());
    let prod = if prod_globs.is_empty() {
        ctx.say("WARNING: this profile declares no PROD_GLOBS, so the production-file");
        ctx.say("         count below is meaningless. Set it in profile.env.");
        Some(0)
    } else {
        count_paths(ctx, &range, &prod_globs, 101)
    };
    let shipped_globs =
        read_words(&settings.tunable(&ctx.vars, "SHIPPED_GLOBS").unwrap_or_default());
    let shipped = if shipped_globs.is_empty() {
        ctx.say("WARNING: this profile declares no SHIPPED_GLOBS, so nothing below can say");
        ctx.say("         whether the change reaches an installed copy. Set it in");
        ctx.say("         profile.env. Unset is not the same as untouched.");
        None
    } else {
        count_paths(ctx, &range, &shipped_globs, 119)
    };

    let fragments = read_fragments(&settings.repo_path.join(FRAGMENT_DIR));
    changelog_source(ctx, fragments.is_some());
    // Streamed, as `sed` and `grep` read it: memory does not grow with the file. A file that
    // cannot be opened reads as an empty one (the bash sends the errors to /dev/null).
    let facts = match std::fs::File::open(settings.repo_path.join("CHANGELOG.md")) {
        Ok(file) => changelog_facts_from(std::io::BufReader::new(file)),
        Err(_) => changelog_facts(None),
    };
    if ["sed", "grep", "tr"].iter().all(|tool| ctx.has_tool(tool)) && prod.is_some() {
        let facts = match &fragments {
            Some(got) => with_fragments(facts, got),
            None => facts,
        };
        print_report(ctx, &tag, prod.unwrap_or(0), shipped, &facts, fragments.as_ref());
    } else {
        print_report_without_tools(ctx, &tag, prod, shipped, &facts, fragments.as_ref());
    }
    Ok(0)
}
