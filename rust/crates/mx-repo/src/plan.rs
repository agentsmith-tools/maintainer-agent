//! `maintainer-repo release-plan`: whether to release, and which version (issue 339).
//!
//! One JSON document on standard output: `decision` (`none`, `due` or
//! `mandatory`), `next_version`, `bump`, `bump_source`, `last_tag`, `reasons`
//! and `entries`. Every read is of `origin/main`, the tags and GitHub, never of
//! the working tree. A read that fails is exit 1 with its cause, never a `none`.
//! It writes nothing.
//!
//! The bash twin is `cmd_release_plan` in `bin/maintainer-repo`; both make the
//! same calls in the same order and print the same bytes, and both are held to
//! `tests/release_plan_cases.json`.

use crate::ctx::{Call, Ctx, R, Stop};
use crate::{Settings, enter_repo};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;

/// The usage line of the verb, on standard error with exit code 64.
pub const PLAN_USAGE: &str =
    "usage: maintainer-repo release-plan [--bump patch|minor|major --reason TEXT]";

const LEVELS: [&str; 3] = ["patch", "minor", "major"];
const RULE_KEYS: [&str; 7] =
    ["breaking", "added", "changed", "deprecated", "documented", "fixed", "security"];

type Version = (u64, u64, u64);

#[derive(Debug)]
struct Entry {
    source: String,
    section: &'static str,
    text: String,
    breaking: bool,
    /// The lines of `source` that hold the entry and its heading.
    lines: Vec<usize>,
    /// For a `Security` entry: the pull request, its author, and whether it forces a release.
    trace: Option<(Option<u64>, Option<String>, bool)>,
}

impl Entry {
    fn json(&self) -> Value {
        let mut value = json!({
            "source": self.source, "section": self.section, "text": self.text,
            "breaking": self.breaking,
        });
        if let (Some((pr, author, forces)), Some(map)) = (&self.trace, value.as_object_mut()) {
            map.insert("pr".into(), json!(pr));
            map.insert("author".into(), json!(author));
            map.insert("forces_release".into(), json!(forces));
        }
        value
    }

    fn forces(&self) -> bool {
        matches!(self.trace, Some((_, _, true)))
    }
}

fn die(ctx: &mut Ctx<'_>, message: &str) -> Stop {
    ctx.die(&format!("release-plan: {message}"))
}

/// Text somebody else wrote: no control character, at most `cap` characters.
fn clean_to(text: &str, cap: usize) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(cap).collect()
}

fn clean(text: &str) -> String {
    clean_to(text, 200)
}

fn blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r')
}

/// Runs a child and gives its standard output. `quiet` also fails on a warning:
/// git skips a broken ref with one and exit 0.
fn run(ctx: &mut Ctx<'_>, argv: &[&str], what: &str, quiet: bool) -> R<Vec<u8>> {
    let done = ctx.exec(&Call::new(argv.iter().copied()));
    if !done.started {
        let program = argv.first().copied().unwrap_or_default();
        return Err(die(ctx, &format!("{what}: could not run {program}")));
    }
    if done.rc != 0 || (quiet && !done.stderr.is_empty()) {
        let err = String::from_utf8_lossy(&done.stderr);
        let first = err.split('\n').next().unwrap_or_default();
        return Err(die(ctx, &format!("{what}: {}", clean(first))));
    }
    Ok(done.stdout)
}

fn text_of(ctx: &mut Ctx<'_>, bytes: Vec<u8>, what: &str) -> R<String> {
    String::from_utf8(bytes).map_err(|_| die(ctx, &format!("{what} is not UTF-8 text")))
}

fn gh_json(ctx: &mut Ctx<'_>, args: &[&str], what: &str) -> R<Value> {
    let command: Vec<&str> = std::iter::once("gh").chain(args.iter().copied()).collect();
    let out = run(ctx, &command, what, false)?;
    serde_json::from_slice(&out).map_err(|_| die(ctx, &format!("{what}: the answer is not JSON")))
}

fn shape(ctx: &mut Ctx<'_>, what: &str) -> Stop {
    die(ctx, &format!("{what}: the answer has the wrong shape"))
}

fn number(ctx: &mut Ctx<'_>, text: &str, name: &str, low: u64, high: u64) -> R<u64> {
    let digits = (1..=6).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    match text.parse::<u64>() {
        Ok(value) if digits && (low..=high).contains(&value) => Ok(value),
        _ => Err(die(
            ctx,
            &format!(
                "{name} must be a whole number from {low} to {high}, not '{}'",
                clean_to(text, 40)
            ),
        )),
    }
}

/// `MAJOR.MINOR.PATCH`, with or without a leading `v`; no leading zero, no suffix.
fn version(name: &str) -> Option<Version> {
    let mut parts = name.strip_prefix('v').unwrap_or(name).split('.').map(|part| {
        let digits = (1..=9).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
        let zero_led = part.len() > 1 && part.starts_with('0');
        if digits && !zero_led { part.parse::<u64>().ok() } else { None }
    });
    let got = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(got)
}

fn shown((major, minor, patch): Version) -> String {
    format!("{major}.{minor}.{patch}")
}

fn section_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "Added" => "Added",
        "Changed" => "Changed",
        "Deprecated" => "Deprecated",
        "Removed" => "Removed",
        "Fixed" => "Fixed",
        "Security" => "Security",
        "Documented" | "Documentation" => "Documented",
        _ => return None,
    })
}

fn entry(source: &str, section: &'static str, lines: Vec<usize>, text: &str, body: &str) -> Entry {
    let breaking = matches!(section, "Removed" | "Breaking")
        || ["BREAKING", "**Breaking", "**Potentially breaking"].iter().any(|m| body.contains(m));
    Entry {
        source: source.to_string(),
        section,
        text: clean(text.trim_matches(blank)),
        breaking,
        lines,
        trace: None,
    }
}

fn bulleted(line: &str) -> bool {
    line.starts_with("- ") || line.starts_with("* ")
}

fn unbulleted(line: &str) -> &str {
    line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).unwrap_or(line)
}

/// A link reference definition, `[name]: url`.
fn link_reference(line: &str) -> bool {
    line.strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .is_some_and(|(_, after)| after.starts_with(": "))
}

/// The entries under `## [Unreleased]`, or why the format cannot be read.
fn changelog_entries(text: &str) -> Result<Vec<Entry>, String> {
    let lines: Vec<&str> = text.split('\n').map(|line| line.trim_end_matches('\r')).collect();
    let starts: Vec<usize> =
        (0..lines.len()).filter(|&i| lines[i].starts_with("## [Unreleased]")).collect();
    let [start] = starts.as_slice() else {
        return Err(format!(
            "CHANGELOG.md has {} `## [Unreleased]` headings and needs one, so its format cannot be read",
            starts.len()
        ));
    };
    // (section, line numbers, body lines)
    let mut found: Vec<(&'static str, Vec<usize>, Vec<&str>)> = Vec::new();
    let mut section: Option<&'static str> = None;
    let mut heading = 0;
    let mut open = false;
    for (i, line) in lines.iter().enumerate().skip(start + 1) {
        if line.starts_with("## ") {
            break;
        }
        if let Some(rest) = line.strip_prefix("### ") {
            let title = rest.trim_matches(|c| c == ' ' || c == '\t');
            let name = title.split(" (").next().unwrap_or_default();
            section = match section_of(name) {
                Some(known) => Some(known),
                None if title.to_lowercase().contains("breaking") => Some("Breaking"),
                None => {
                    return Err(format!(
                        "CHANGELOG.md line {}: '{}' is not a section this verb knows",
                        i + 1,
                        clean_to(title, 40)
                    ));
                }
            };
            heading = i + 1;
            open = false;
            continue;
        }
        let bare = line.trim_matches(|c| c == ' ' || c == '\t');
        if bare.is_empty()
            || (bare.starts_with("<!--") && bare.ends_with("-->"))
            || link_reference(line)
        {
            continue;
        }
        let held = section.filter(|_| !line.starts_with('#'));
        let Some(current) = held else {
            return Err(format!(
                "CHANGELOG.md line {}: text under [Unreleased] that no `###` section holds",
                i + 1
            ));
        };
        match found.last_mut() {
            Some((_, numbers, body)) if open && !bulleted(line) => {
                numbers.push(i + 1);
                body.push(bare);
            }
            _ => {
                found.push((current, vec![heading, i + 1], vec![bare]));
                open = true;
            }
        }
    }
    Ok(found
        .into_iter()
        .map(|(section, numbers, body)| {
            let first = unbulleted(body.first().copied().unwrap_or_default());
            entry("CHANGELOG.md", section, numbers, first, &body.join("\n"))
        })
        .collect())
}

fn fragment_entries(ctx: &mut Ctx<'_>) -> R<Vec<Entry>> {
    let listing = run(
        ctx,
        &["git", "ls-tree", "-z", "origin/main", "--", "changelog.d/"],
        "cannot list changelog.d",
        false,
    )?;
    let mut out = Vec::new();
    for record in listing.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let tab = record.iter().position(|b| *b == b'\t').unwrap_or(record.len());
        let (meta, raw) = record.split_at(tab);
        let path =
            text_of(ctx, raw.get(1..).unwrap_or_default().to_vec(), "a name in changelog.d")?;
        let name = path.get("changelog.d/".len()..).unwrap_or_default();
        if !name.as_bytes().ends_with(b".md") || name == "README.md" {
            continue;
        }
        let meta = String::from_utf8_lossy(meta).into_owned();
        let fields: Vec<&str> = meta.split(' ').collect();
        let ["100644" | "100755", "blob", blob] = fields.as_slice() else {
            return Err(die(ctx, &format!("{} is not a regular file", clean(&path))));
        };
        let what = format!("cannot read {}", clean(&path));
        let bytes = run(ctx, &["git", "cat-file", "blob", blob], &what, false)?;
        let body = text_of(ctx, bytes, &clean(&path))?;
        let mut lines: Vec<&str> = body.split('\n').map(|l| l.trim_end_matches('\r')).collect();
        if lines.last() == Some(&"") {
            lines.pop();
        }
        let first = lines.first().map_or("", |l| l.trim_end_matches([' ', '\t']));
        let Some(section @ ("Added" | "Changed" | "Fixed" | "Security")) = section_of(first) else {
            let message = format!(
                "{}: the first line is not Added, Changed, Fixed or Security",
                clean(&path)
            );
            return Err(die(ctx, &message));
        };
        let rest: Vec<&str> =
            lines.iter().skip(1).map(|l| l.trim_matches(blank)).filter(|l| !l.is_empty()).collect();
        let Some(&head) = rest.first() else {
            return Err(die(ctx, &format!("{} has no entry", clean(&path))));
        };
        if let Some(why) = head.strip_prefix("none:") {
            if why.trim_matches([' ', '\t']).is_empty() {
                return Err(die(ctx, &format!("{}: `none:` needs a reason", clean(&path))));
            }
            continue;
        }
        let numbers = (1..=lines.len()).collect();
        out.push(entry(&path, section, numbers, unbulleted(head), &rest.join("\n")));
    }
    Ok(out)
}

/// The commit of each line of `git blame --porcelain`.
fn blame_lines(out: &[u8]) -> BTreeMap<usize, String> {
    let mut found = BTreeMap::new();
    for line in out.split(|b| *b == b'\n') {
        let words: Vec<&[u8]> = line.split(|b| *b == b' ').collect();
        if !(3..=4).contains(&words.len()) {
            continue;
        }
        let sha = words[0];
        let hex = matches!(sha.len(), 40 | 64)
            && sha.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let digits = words[1..].iter().all(|w| !w.is_empty() && w.iter().all(u8::is_ascii_digit));
        if let (true, true, Ok(Ok(n))) =
            (hex, digits, std::str::from_utf8(words[2]).map(str::parse::<usize>))
        {
            found.insert(n, String::from_utf8_lossy(sha).into_owned());
        }
    }
    found
}

/// What GitHub said, kept so that nothing is asked twice.
#[derive(Default)]
struct Trail {
    blames: BTreeMap<String, BTreeMap<usize, String>>,
    pulls: BTreeMap<String, Option<(u64, String)>>,
    roles: BTreeMap<String, bool>,
}

impl Trail {
    fn pull_of(&mut self, ctx: &mut Ctx<'_>, slug: &str, sha: &str) -> R<Option<(u64, String)>> {
        if let Some(known) = self.pulls.get(sha) {
            return Ok(known.clone());
        }
        let what =
            format!("cannot read the pull request of commit {}", sha.get(..12).unwrap_or(sha));
        let got = gh_json(ctx, &["api", &format!("repos/{slug}/commits/{sha}/pulls")], &what)?;
        let Some(items) = got.as_array() else { return Err(shape(ctx, &what)) };
        let mut found = None;
        for item in items {
            let (Some(at), Some(base)) =
                (item.get("merged_at"), item.get("base").and_then(|b| b.get("ref")))
            else {
                return Err(shape(ctx, &what));
            };
            if at.is_null() || base.as_str() != Some("main") {
                continue;
            }
            let (Some(n), Some(login)) = (
                item.get("number").and_then(Value::as_u64),
                item.get("user").and_then(|u| u.get("login")).and_then(Value::as_str),
            ) else {
                return Err(shape(ctx, &what));
            };
            found = Some((n, login.to_string()));
            break;
        }
        self.pulls.insert(sha.to_string(), found.clone());
        Ok(found)
    }

    /// An owner or a maintainer: `admin` or `maintain` on the repository, and never a bot.
    fn maintains(&mut self, ctx: &mut Ctx<'_>, slug: &str, login: &str) -> R<bool> {
        if let Some(known) = self.roles.get(login) {
            return Ok(*known);
        }
        let answer = if login.ends_with("[bot]") {
            false
        } else {
            let what = format!("cannot read the permission of {}", clean_to(login, 40));
            if login.is_empty() || !login.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return Err(die(ctx, &format!("{what}: not a login")));
            }
            let path = format!("repos/{slug}/collaborators/{login}/permission");
            let got = gh_json(ctx, &["api", &path], &what)?;
            if !got.is_object() {
                return Err(shape(ctx, &what));
            }
            let Some(role) = got.get("role_name").and_then(Value::as_str) else {
                return Err(die(ctx, &format!("{what}: the answer has no role_name")));
            };
            matches!(role, "admin" | "maintain")
        };
        self.roles.insert(login.to_string(), answer);
        Ok(answer)
    }

    /// A `Security` entry forces a release only when every line of it, and its heading,
    /// arrived through a merged pull request that the owner or a maintainer authored.
    fn trace(
        &mut self,
        ctx: &mut Ctx<'_>,
        slug: &str,
        item: &mut Entry,
        reasons: &mut Vec<String>,
    ) -> R<()> {
        if !self.blames.contains_key(&item.source) {
            let what = format!("cannot blame {}", clean(&item.source));
            let argv = ["git", "blame", "--porcelain", "origin/main", "--", &item.source];
            let out = run(ctx, &argv, &what, false)?;
            self.blames.insert(item.source.clone(), blame_lines(&out));
        }
        let lines = self.blames.get(&item.source).cloned().unwrap_or_default();
        let source = clean(&item.source);
        let mut seen: Vec<&String> = Vec::new();
        for n in &item.lines {
            let Some(sha) = lines.get(n) else {
                return Err(die(ctx, &format!("cannot blame line {n} of {source}")));
            };
            if !seen.contains(&sha) {
                seen.push(sha);
            }
        }
        let mut first: Option<(u64, String)> = None;
        for sha in seen {
            let Some((pr, login)) = self.pull_of(ctx, slug, sha)? else {
                item.trace = Some((None, None, false));
                reasons.push(format!(
                    "Security entry in {source} does not make the release mandatory: commit {} has no merged pull request",
                    sha.get(..12).unwrap_or(sha)
                ));
                return Ok(());
            };
            let author = clean_to(&login, 40);
            if !self.maintains(ctx, slug, &login)? {
                reasons.push(format!(
                    "Security entry in {source} does not make the release mandatory: #{pr} by {author}, not an owner or maintainer"
                ));
                item.trace = Some((Some(pr), Some(author), false));
                return Ok(());
            }
            first.get_or_insert((pr, author));
        }
        let Some((pr, author)) = first else {
            return Err(die(ctx, &format!("cannot blame {source}")));
        };
        reasons.push(format!("mandatory: Security entry in {source} from #{pr} by {author}"));
        item.trace = Some((Some(pr), Some(author), true));
        Ok(())
    }
}

struct Tags {
    /// Every release-shaped tag and its date.
    dates: BTreeMap<String, u64>,
    highest: (Version, String),
    /// The release tags on `origin/main`, one name per version.
    released: BTreeMap<Version, String>,
}

fn read_tags(ctx: &mut Ctx<'_>) -> R<Tags> {
    let listed = run(
        ctx,
        &["git", "for-each-ref", "--format=%(refname:strip=2) %(creatordate:unix)", "refs/tags"],
        "cannot list the tags",
        true,
    )?;
    let listed = text_of(ctx, listed, "the tag list")?;
    let merged = run(
        ctx,
        &[
            "git",
            "for-each-ref",
            "--merged=origin/main",
            "--format=%(refname:strip=2)",
            "refs/tags",
        ],
        "cannot list the tags of origin/main",
        true,
    )?;
    let merged = text_of(ctx, merged, "the tag list")?;
    let mut dates = BTreeMap::new();
    let mut highest: Option<(Version, String)> = None;
    for line in listed.split('\n') {
        let (name, stamp) = line.split_once(' ').unwrap_or((line, ""));
        let Some(v) = version(name) else { continue };
        let digits = (1..=12).contains(&stamp.len()) && stamp.bytes().all(|b| b.is_ascii_digit());
        let Some(stamp) = stamp.parse::<u64>().ok().filter(|_| digits) else {
            return Err(die(ctx, &format!("the tag {name} has no date")));
        };
        dates.insert(name.to_string(), stamp);
        if highest.as_ref().is_none_or(|(top, at)| (v, name) > (*top, at.as_str())) {
            highest = Some((v, name.to_string()));
        }
    }
    let mut names: Vec<&str> = merged.split('\n').collect();
    names.sort_unstable();
    let mut released = BTreeMap::new();
    for name in names {
        if let (true, Some(v)) = (dates.contains_key(name), version(name)) {
            released.insert(v, name.to_string());
        }
    }
    match highest {
        Some(highest) if !released.is_empty() => Ok(Tags { dates, highest, released }),
        _ => Err(die(ctx, "no release tag on origin/main")),
    }
}

/// A CHANGELOG that already names a version above every tag is a release half made.
fn release_in_progress(changelog: &str, highest: Version) -> Option<String> {
    for line in changelog.split('\n') {
        let Some(rest) = line.strip_prefix("## [") else { continue };
        if !rest.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let Some((named, _)) = rest.split_once(']') else { continue };
        return match version(named) {
            None => Some(format!(
                "CHANGELOG.md names '{}', which is not a version",
                clean_to(named, 40)
            )),
            Some(v) if v > highest => Some(format!(
                "CHANGELOG.md has a section for {} and there is no such tag: a release is in progress",
                shown(v)
            )),
            Some(_) => None,
        };
    }
    None
}

/// The merged pull requests labelled `security` whose merge commit is new since `last`.
fn labelled_merges(
    ctx: &mut Ctx<'_>,
    slug: &str,
    cap: u64,
    since: &BTreeSet<&str>,
) -> R<Vec<(u64, String, String)>> {
    let what = "cannot list the merged `security` pull requests";
    let cap_text = cap.to_string();
    let found = gh_json(
        ctx,
        &[
            "pr",
            "list",
            "--repo",
            slug,
            "--state",
            "merged",
            "--base",
            "main",
            "--label",
            "security",
            "--limit",
            &cap_text,
            "--json",
            "number,title,author,mergeCommit",
        ],
        what,
    )?;
    let Some(items) = found.as_array() else { return Err(shape(ctx, what)) };
    if items.len() as u64 >= cap {
        return Err(die(
            ctx,
            &format!("{what}: the listing is as long as GH_LIST_LIMIT, so it may be cut"),
        ));
    }
    let mut labelled = Vec::new();
    for item in items {
        let at = |outer: &str, inner: &str| {
            item.get(outer).and_then(|v| v.get(inner)).and_then(Value::as_str)
        };
        let (Some(n), Some(title), Some(author), Some(sha)) = (
            item.get("number").and_then(Value::as_u64),
            item.get("title").and_then(Value::as_str),
            at("author", "login"),
            at("mergeCommit", "oid"),
        ) else {
            return Err(shape(ctx, what));
        };
        if since.contains(sha) {
            labelled.push((n, clean(title), clean_to(author, 40)));
        }
    }
    labelled.sort_by_key(|item| item.0);
    Ok(labelled)
}

struct Policy {
    least: u64,
    share: u64,
    cap: u64,
    min_days: String,
    days_reason: String,
    rule: BTreeMap<&'static str, usize>,
}

fn read_policy(ctx: &mut Ctx<'_>, settings: &Settings) -> R<Policy> {
    let get = |ctx: &Ctx<'_>, name: &str| settings.tunable(&ctx.vars, name).unwrap_or_default();
    let text = get(ctx, "RELEASE_MIN_ENTRIES");
    let least = number(ctx, &text, "RELEASE_MIN_ENTRIES", 1, 100_000)?;
    let text = get(ctx, "RELEASE_GAP_PERCENT");
    let share = number(ctx, &text, "RELEASE_GAP_PERCENT", 1, 1000)?;
    let text = get(ctx, "GH_LIST_LIMIT");
    let cap = number(ctx, &text, "GH_LIST_LIMIT", 1, 100_000)?;
    let mut rule = BTreeMap::new();
    for word in get(ctx, "RELEASE_BUMP_RULE").split_whitespace() {
        let (key, level) = word.split_once('=').unwrap_or((word, ""));
        let key = RULE_KEYS.iter().find(|k| **k == key);
        let level = LEVELS.iter().position(|l| *l == level);
        let (Some(key), Some(level)) = (key, level) else {
            return Err(die(
                ctx,
                &format!(
                    "RELEASE_BUMP_RULE holds '{}', not <section>=patch|minor|major",
                    clean_to(word, 40)
                ),
            ));
        };
        rule.insert(*key, level);
    }
    let min_days = get(ctx, "RELEASE_MIN_DAYS");
    let days_reason = get(ctx, "RELEASE_MIN_DAYS_REASON");
    Ok(Policy { least, share, cap, min_days, days_reason, rule })
}

/// The age the last tag must have, in seconds, and where the number came from.
fn minimum_age(ctx: &mut Ctx<'_>, policy: &Policy, tags: &Tags) -> R<(u64, String)> {
    if !policy.min_days.is_empty() {
        let days = number(ctx, &policy.min_days, "RELEASE_MIN_DAYS", 1, 3650)?;
        if policy.days_reason.trim_matches([' ', '\t']).is_empty() {
            return Err(die(ctx, "RELEASE_MIN_DAYS needs RELEASE_MIN_DAYS_REASON in profile.env"));
        }
        return Ok((days * 86400, "RELEASE_MIN_DAYS".to_string()));
    }
    if tags.released.len() < 5 {
        return Err(die(
            ctx,
            &format!(
                "{} release tags on origin/main, fewer than five: set RELEASE_MIN_DAYS and RELEASE_MIN_DAYS_REASON in profile.env",
                tags.released.len()
            ),
        ));
    }
    let mut stamps: Vec<u64> =
        tags.released.values().filter_map(|name| tags.dates.get(name).copied()).collect();
    stamps.sort_unstable();
    let gaps: Vec<u64> = stamps.windows(2).map(|w| w[1] - w[0]).collect();
    // The last ten gaps in time order, then sorted for the median.
    let mut gaps = gaps[gaps.len().saturating_sub(10)..].to_vec();
    gaps.sort_unstable();
    let middle = gaps.len() / 2;
    let median = if gaps.len() % 2 == 1 {
        gaps[middle]
    } else {
        u64::midpoint(gaps[middle - 1], gaps[middle])
    };
    let basis = format!("{} percent of the median release gap, at least one day", policy.share);
    Ok(((median * policy.share / 100).max(86400), basis))
}

/// The level of the bump as an index of [`LEVELS`], and the lowest a model may propose.
fn rule_level(policy: &Policy, major: u64, entries: &[Entry]) -> (usize, usize) {
    let mut rule: BTreeMap<&str, usize> = RULE_KEYS.iter().map(|key| (*key, 0)).collect();
    rule.insert("added", 1);
    if major == 0 {
        rule.insert("changed", 1);
        rule.insert("breaking", 1);
    } else {
        rule.insert("breaking", 2);
    }
    rule.extend(policy.rule.iter().map(|(key, level)| (*key, *level)));
    let (mut level, mut floor) = (0, 0);
    for item in entries {
        if let Some(wanted) = rule.get(item.section.to_lowercase().as_str()) {
            level = level.max(*wanted);
        }
        if item.breaking {
            floor = floor.max(rule.get("breaking").copied().unwrap_or(2));
        }
    }
    (level.max(floor), floor)
}

/// `due` or `none` for a release that nothing makes mandatory.
fn cadence(
    ctx: &mut Ctx<'_>,
    policy: &Policy,
    tags: &Tags,
    last: &str,
    entries: usize,
    reasons: &mut Vec<String>,
) -> R<&'static str> {
    if (entries as u64) < policy.least {
        reasons.push(format!(
            "{entries} user-visible entries since {last}, and a release needs {}",
            policy.least
        ));
        return Ok("none");
    }
    let (minimum, basis) = minimum_age(ctx, policy, tags)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let age = now.saturating_sub(tags.dates.get(last).copied().unwrap_or(now));
    reasons.push(format!(
        "{entries} user-visible entries; {last} is {} hours old and the minimum is {} hours ({basis})",
        age / 3600,
        minimum / 3600
    ));
    Ok(if age >= minimum { "due" } else { "none" })
}

/// The bump, the tag it gives and who chose the level (`rule` or `model`).
fn next_release(
    ctx: &mut Ctx<'_>,
    policy: &Policy,
    tags: &Tags,
    entries: &[Entry],
    proposed: Option<usize>,
    why: &str,
    reasons: &mut Vec<String>,
) -> R<(&'static str, String, &'static str)> {
    let ((major, minor, patch), name) = (tags.highest.0, tags.highest.1.as_str());
    let (mut level, floor) = rule_level(policy, major, entries);
    let mut source = "rule";
    if let Some(wanted) = proposed {
        if wanted < floor {
            return Err(die(
                ctx,
                &format!(
                    "an entry marked breaking needs at least a {} bump, and --bump says {}",
                    LEVELS[floor], LEVELS[wanted]
                ),
            ));
        }
        level = wanted;
        source = "model";
        reasons.push(format!("bump from --bump: {}", clean_to(why, 500)));
    }
    if major == 0 && LEVELS[level] == "major" {
        return Err(die(ctx, "a major bump in a 0.x repository is held for a maintainer"));
    }
    let after = [(major, minor, patch + 1), (major, minor + 1, 0), (major + 1, 0, 0)][level];
    let tag = format!("{}{}", if name.starts_with('v') { "v" } else { "" }, shown(after));
    if tags.dates.contains_key(&tag) {
        return Err(die(ctx, &format!("the tag {tag} already exists")));
    }
    Ok((LEVELS[level], tag, source))
}

/// `[--bump LEVEL --reason TEXT]`: a level the model proposes needs its written reason.
fn arguments(rest: &[OsString]) -> Option<(Option<usize>, String)> {
    let mut words = rest.iter();
    let (mut bump, mut reason) = (None, String::new());
    while let Some(word) = words.next() {
        let value = words.next()?.to_str().filter(|v| !v.is_empty())?;
        match word.to_str()? {
            "--bump" => bump = Some(value.to_string()),
            "--reason" => reason = value.to_string(),
            _ => return None,
        }
    }
    let level = match bump {
        None => None,
        Some(word) => Some(LEVELS.iter().position(|l| *l == word)?),
    };
    (level.is_some() != reason.is_empty()).then_some((level, reason))
}

/// `maintainer-repo release-plan`.
///
/// # Errors
///
/// The program ends: 64 for a wrong command line, 1 for anything it cannot read or must hold.
pub fn cmd_release_plan(ctx: &mut Ctx<'_>, settings: &Settings, rest: &[OsString]) -> R<i32> {
    let Some((proposed, why)) = arguments(rest) else {
        ctx.put_err(format!("{PLAN_USAGE}\n").as_bytes());
        return Err(Stop(64));
    };
    enter_repo(ctx, settings, CD_LINE)?;
    let policy = read_policy(ctx, settings)?;
    let slug = settings.slug.as_str();

    run(ctx, &["git", "fetch", "-q", "--tags", "origin"], "cannot fetch origin", false)?;
    let tags = read_tags(ctx)?;
    let last = tags.released.values().next_back().cloned().unwrap_or_default();

    let label = format!(
        "cannot read the `security` label of {slug} (create it with `gh label create security` if it is missing)"
    );
    run(ctx, &["gh", "api", &format!("repos/{slug}/labels/security")], &label, false)?;
    let changelog = run(
        ctx,
        &["git", "cat-file", "blob", "origin/main:CHANGELOG.md"],
        "cannot read CHANGELOG.md on origin/main",
        false,
    )?;
    let changelog = text_of(ctx, changelog, "CHANGELOG.md")?;
    if let Some(problem) = release_in_progress(&changelog, tags.highest.0) {
        return Err(die(ctx, &problem));
    }
    let mut entries = changelog_entries(&changelog).map_err(|problem| die(ctx, &problem))?;
    entries.extend(fragment_entries(ctx)?);

    let range = format!("{last}..origin/main");
    let what = format!("cannot list the commits since {last}");
    let since = run(ctx, &["git", "rev-list", &range], &what, false)?;
    let since = text_of(ctx, since, "the commit list")?;
    let since: BTreeSet<&str> = since.split_whitespace().collect();
    let labelled = labelled_merges(ctx, slug, policy.cap, &since)?;

    let mut reasons = Vec::new();
    let mut trail = Trail::default();
    for item in entries.iter_mut().filter(|item| item.section == "Security") {
        trail.trace(ctx, slug, item, &mut reasons)?;
    }
    for (pr, _, _) in &labelled {
        reasons
            .push(format!("mandatory: #{pr} carries the `security` label and merged since {last}"));
    }
    let mandatory = !labelled.is_empty() || entries.iter().any(Entry::forces);
    let decision = if mandatory {
        "mandatory"
    } else {
        cadence(ctx, &policy, &tags, &last, entries.len(), &mut reasons)?
    };

    let (mut bump, mut source, mut next_version) = (None, None, None);
    if decision != "none" {
        let (level, tag, from) =
            next_release(ctx, &policy, &tags, &entries, proposed, &why, &mut reasons)?;
        (bump, next_version, source) = (Some(level), Some(tag), Some(from));
    } else if proposed.is_some() {
        reasons.push("--bump ignored: there is nothing to release".to_string());
    }

    let mut listed: Vec<Value> = entries.iter().map(Entry::json).collect();
    listed.extend(labelled.iter().map(|(pr, title, author)| {
        json!({
            "source": "pull request", "section": "security label", "text": title,
            "breaking": false, "pr": pr, "author": author, "forces_release": true,
        })
    }));
    let document = json!({
        "decision": decision, "next_version": next_version, "bump": bump, "bump_source": source,
        "last_tag": last, "reasons": reasons, "entries": listed,
    });
    let text =
        serde_json::to_string_pretty(&document).map_err(|_| die(ctx, "cannot write the plan"))?;
    ctx.put_out(format!("{text}\n").as_bytes());
    Ok(0)
}

/// The line of the `cd` in `cmd_release_plan`, for the diagnostic bash prints.
const CD_LINE: u32 = 471;
