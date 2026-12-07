//! `verify-workflows` reads each workflow file whole (issue 330): the file at the head comes from GitHub,
//! the file before the change is rebuilt from it and the patch, and a change counts only when the two files
//! say the same thing but for the blank lines and comments outside block scalars and the pins it moves.
//!
//! The bash gate (`y_scan`, `judge_whole` in `WORKFLOW_PY_CHECK`) and this module say the same thing line
//! by line. Neither uses a YAML library. Both read a plain shape and refuse every file they cannot place:
//! every line outside a block scalar is blank, a comment, or one mapping entry or sequence item whose value
//! is a plain scalar, a quoted scalar, a flow collection or a block scalar header, on that line. A file
//! with an anchor, an alias, a tag or a merge key, a key twice in a mapping, a second document, a value
//! that goes on over lines, a control character or a Unicode line break, or no content at all, is not in
//! that shape. A blank or comment line outside a block scalar is no part of any value, so the two files
//! agree when the lines that say something (everything but those) are the same, line for line, with the
//! same block scalars around them, and the changed `uses:` of a step is cut to its action.

use crate::workflows::{Changed, blank_or_comment, document_marker, uses};
use std::collections::BTreeSet;

/// `urllib.parse.quote(path, safe="/")`: every byte but `A-Za-z0-9_.-~/` as `%XX`, upper-case hex.
#[must_use]
pub(crate) fn quote_path(path: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"_.-~/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    out
}

/// `rebuild(patch, head)`: the file before the patch, rebuilt from the file at the head, or `None` when a
/// line the patch shows on the head side is not the line the head holds there, or the hunks do not line up
/// with the line numbers they state. A `\ No newline at end of file` after a removed or context line means
/// the file before ended without one.
#[must_use]
pub(crate) fn rebuild(patch: &str, head: &str) -> Option<String> {
    let mut lines: Vec<&str> = head.split('\n').collect();
    let eol = lines.last() == Some(&"");
    if eol {
        lines.pop();
    }
    let mut patch_lines: Vec<&str> = patch.split('\n').collect();
    if patch_lines.last() == Some(&"") {
        patch_lines.pop();
    }
    let (mut base, mut pos, mut i): (Vec<&str>, usize, usize) = (Vec::new(), 0, 0);
    let (mut old_marked, mut new_marked) = (false, false);
    while i < patch_lines.len() {
        let (old, old_count, new, new_count) = crate::workflows::hunk(patch_lines[i])?;
        let first = usize::try_from(if new_count > 0 { new - 1 } else { new }).ok()?;
        if first < pos || first > lines.len() {
            return None;
        }
        base.extend_from_slice(&lines[pos..first]);
        pos = first;
        let want_before = usize::try_from(if old_count > 0 { old - 1 } else { old }).ok()?;
        if base.len() != want_before {
            return None;
        }
        i += 1;
        let mut last: Option<char> = None;
        while i < patch_lines.len() && !patch_lines[i].starts_with("@@") {
            let line = patch_lines[i];
            i += 1;
            let text = line.get(1..).unwrap_or("");
            match line.chars().next() {
                Some('\\') => {
                    let after = last?;
                    old_marked = old_marked || after != '+';
                    new_marked = new_marked || after != '-';
                }
                Some(c @ ('+' | '-' | ' ')) => {
                    if c != '-' {
                        if lines.get(pos) != Some(&text) {
                            return None;
                        }
                        pos += 1;
                    }
                    if c != '+' {
                        base.push(text);
                    }
                    last = Some(c);
                }
                _ => return None,
            }
        }
    }
    base.extend_from_slice(&lines[pos..]);
    if new_marked && eol {
        return None;
    }
    let base_eol = if old_marked || new_marked { !old_marked } else { eol };
    let mut text = base.join("\n");
    if base_eol && !base.is_empty() {
        text.push('\n');
    }
    Some(text)
}

/// Why a file is not in the plain shape, or why a line of one has no counterpart in the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Control,
    Marker,
    Continues,
    NotEntry,
    Quote,
    Flow,
    Indicator,
    ColonInValue,
    Duplicate,
    Empty,
    Nesting,
    Differs,
}

#[cfg(test)]
impl Why {
    /// Every rule, in the order of the bash `YWHY` table.
    pub const ALL: [Self; 12] = [
        Self::Control,
        Self::Marker,
        Self::Continues,
        Self::NotEntry,
        Self::Quote,
        Self::Flow,
        Self::Indicator,
        Self::ColonInValue,
        Self::Duplicate,
        Self::Empty,
        Self::Nesting,
        Self::Differs,
    ];

    /// The key of the rule in the bash `YWHY` table.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Control => "Control",
            Self::Marker => "Marker",
            Self::Continues => "Continues",
            Self::NotEntry => "NotEntry",
            Self::Quote => "Quote",
            Self::Flow => "Flow",
            Self::Indicator => "Indicator",
            Self::ColonInValue => "ColonInValue",
            Self::Duplicate => "Duplicate",
            Self::Empty => "Empty",
            Self::Nesting => "Nesting",
            Self::Differs => "Differs",
        }
    }
}

impl Why {
    /// The words of the refusal, after the place. Each is a line of the bash `YWHY` table.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::Control => {
                "holds a control character, a Unicode line break or a replacement character"
            }
            Self::Marker => "is a YAML document marker or directive",
            Self::Continues => {
                "is indented past the key of the value before it, so it may go on from that value"
            }
            Self::NotEntry => "is not a plain mapping entry or sequence item",
            Self::Quote => "holds a quoted string that does not end on its line",
            Self::Flow => "holds a flow collection that does not close on its line",
            Self::Indicator => {
                "starts a value with an anchor, an alias, a tag or another YAML indicator"
            }
            Self::ColonInValue => "holds a colon and a space inside a value",
            Self::Duplicate => "repeats a key of its mapping",
            Self::Empty => "holds no YAML content: it is empty, or only blank lines and comments",
            Self::Nesting => "does not line up with the levels above it",
            Self::Differs => {
                "has no counterpart in the other file: only blank lines, comments outside a block scalar and the uses: of a step may change"
            }
        }
    }
}

/// A file or a line the plain rule does not take: on which side (`head` is the file at the head), at which
/// line (0 for the file as a whole), and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WholeFault {
    pub head: bool,
    pub num: u64,
    pub why: Why,
}

/// What a key or a dash opened, for the path of an entry: a key, or a sequence item.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Label {
    Key(String),
    Item,
}

/// One line of a file in the plain shape: whether a block scalar holds it, and for an entry the keys and
/// items above it with their columns.
#[derive(Debug, Clone, Default)]
struct Line {
    in_block: bool,
    path: Vec<(usize, Label)>,
}

/// What follows a key or a dash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Empty,
    Block,
    Scalar,
}

/// `[|>][-+0-9]*`: the value is a block scalar header.
fn block_header(value: &str) -> bool {
    value
        .strip_prefix(['|', '>'])
        .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '+')))
}

/// What may follow a quoted scalar or a flow collection on its line: spaces, or a comment after a space.
fn tail_ok(rest: &str) -> bool {
    rest.trim_matches(' ').is_empty()
        || (rest.starts_with(' ') && rest.trim_start_matches(' ').starts_with('#'))
}

/// The index of the quote that closes the one at `text[start]`, or `None`. The delimiters are ASCII, so a
/// byte scan never stops inside a character.
fn quote_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = start + 1;
    if bytes[start] == b'"' {
        while at < bytes.len() {
            match bytes[at] {
                b'\\' => at += 2,
                b'"' => return Some(at),
                _ => at += 1,
            }
        }
        return None;
    }
    while at < bytes.len() {
        if bytes[at] == b'\'' {
            if bytes.get(at + 1) == Some(&b'\'') {
                at += 2;
                continue;
            }
            return Some(at);
        }
        at += 1;
    }
    None
}

/// A quoted scalar that ends on its line.
fn quoted(text: &str) -> Result<(), Why> {
    match quote_end(text, 0) {
        Some(end) if tail_ok(&text[end + 1..]) => Ok(()),
        _ => Err(Why::Quote),
    }
}

/// A flow collection that opens and closes on its line: brackets balanced outside quoted items, a quote
/// only where an item starts, no anchor, alias or tag, no comment before the close.
fn flow(text: &str) -> Result<(), Why> {
    let bytes = text.as_bytes();
    let (mut depth, mut at, mut prev) = (0_i32, 0, b' ');
    while at < bytes.len() {
        let c = bytes[at];
        if c == b'"' || c == b'\'' {
            let end = if b"[{,:".contains(&prev) { quote_end(text, at) } else { None };
            at = end.ok_or(Why::Quote)? + 1;
            prev = b'x';
            continue;
        }
        match c {
            b'[' | b'{' => {
                depth += 1;
                prev = c;
            }
            b']' | b'}' => {
                depth -= 1;
                prev = c;
                if depth == 0 {
                    return if tail_ok(&text[at + 1..]) { Ok(()) } else { Err(Why::Flow) };
                }
            }
            b'#' if bytes[at - 1] == b' ' => return Err(Why::Flow),
            b'&' | b'*' | b'!' => return Err(Why::Indicator),
            b' ' => {}
            _ => prev = c,
        }
        at += 1;
    }
    Err(Why::Flow)
}

/// A plain scalar on one line: no indicator first, no `: ` inside, no colon last.
fn plain_scalar(value: &str) -> Result<(), Why> {
    let first = value.chars().next().unwrap_or(' ');
    if "[]{}#&*!|>%@`,".contains(first)
        || ["-", "?", ":"].contains(&value)
        || ["- ", "? ", ": "].iter().any(|p| value.starts_with(p))
    {
        return Err(Why::Indicator);
    }
    if value.contains(": ") || value.ends_with(':') {
        return Err(Why::ColonInValue);
    }
    Ok(())
}

/// What follows a key or a dash: nothing, a block scalar header, or a value that ends on its line.
fn value_kind(after: &str) -> Result<Kind, Why> {
    let text = after.trim_start_matches(' ');
    if text.is_empty() || text.starts_with('#') {
        return Ok(Kind::Empty);
    }
    if text.starts_with(['"', '\'']) {
        return quoted(text).map(|()| Kind::Scalar);
    }
    if text.starts_with(['[', '{']) {
        return flow(text).map(|()| Kind::Scalar);
    }
    let value = text.split(" #").next().unwrap_or("").trim_matches(' ');
    if block_header(value) {
        return Ok(Kind::Block);
    }
    plain_scalar(value).map(|()| Kind::Scalar)
}

/// `KEY:` or `KEY: VALUE`, the key being `[A-Za-z0-9_][A-Za-z0-9_.-]*`: the key and the text after the
/// colon.
fn key_of(body: &str) -> Option<(&str, &str)> {
    let end = body
        .char_indices()
        .find(|&(k, c)| {
            !(c.is_ascii_alphanumeric() || c == '_' || (k > 0 && matches!(c, '.' | '-')))
        })
        .map_or(body.len(), |(k, _)| k);
    if end == 0 {
        return None;
    }
    let after = body[end..].strip_prefix(':')?;
    (after.is_empty() || after.starts_with(' ')).then_some((&body[..end], after))
}

/// Whether a line holds a character the reader will not place: a control character (`U+0000` to `U+001F`,
/// `U+007F` to `U+009F`), a Unicode line break, a byte order mark or a replacement character.
fn has_control(line: &str) -> bool {
    line.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffd}'))
}

/// What a level of the nesting holds: a mapping or a sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Map,
    Seq,
}

/// Opens or continues a level at `col`. `cols` holds the open levels. `pend` is the column of a key or dash
/// whose value was empty on the line before. A line returns only to a column that is open (the first line
/// of a block scalar opens its column while the block lasts), a child is deeper than the key or dash that
/// holds it and follows it with no value, and a sequence shares the column of a mapping only right after
/// that key with no value.
fn open_level(
    cols: &mut Vec<(usize, Level)>,
    col: usize,
    typ: Level,
    pend: Option<usize>,
) -> Result<(), Why> {
    let mut popped = false;
    while cols.last().is_some_and(|(c, _)| *c > col) {
        cols.pop();
        popped = true;
    }
    if let Some(&(c, top)) = cols.last()
        && c == col
    {
        if top == typ {
            return Ok(());
        }
        if typ == Level::Map {
            cols.pop();
            if cols.last() == Some(&(col, Level::Map)) {
                return Ok(());
            }
        } else if pend == Some(col) {
            cols.push((col, Level::Seq));
            return Ok(());
        }
        return Err(Why::Nesting);
    }
    if popped || (!cols.is_empty() && pend.is_none()) {
        return Err(Why::Nesting);
    }
    cols.push((col, typ));
    Ok(())
}

/// A line of a block scalar sits at or past the column of its first line, once that is known.
fn bind_block(bind: &mut Option<usize>, indent: usize) -> Result<(), Why> {
    match *bind {
        None => *bind = Some(indent),
        Some(first) if indent < first => return Err(Why::Nesting),
        Some(_) => {}
    }
    Ok(())
}

/// The column a key or dash holds open for its child: set when its value was empty on the line.
fn pending(kind: Kind, body: &str, dash: Option<usize>, owner: usize) -> Option<usize> {
    match kind {
        Kind::Empty if body.is_empty() || body.starts_with('#') => Some(dash.unwrap_or(owner)),
        Kind::Empty => Some(owner),
        _ => None,
    }
}

/// The lines of a file in the plain shape, or the first line that breaks it (line 0: the file holds
/// nothing). A first line of `---` alone is the start of the one document.
fn read(text: &str) -> Result<Vec<Line>, (u64, Why)> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let mut out = Vec::with_capacity(lines.len());
    let (mut block, mut holder): (Option<usize>, Option<usize>) = (None, None);
    let mut stack: Vec<(usize, Label)> = Vec::new();
    let mut maps: Vec<(usize, BTreeSet<String>)> = Vec::new();
    let mut cols: Vec<(usize, Level)> = Vec::new();
    let (mut pend, mut bind): (Option<usize>, Option<usize>) = (None, None);
    let (mut content, mut started) = (0_u32, false);
    for (i, line) in lines.iter().enumerate() {
        let num = i as u64 + 1;
        if has_control(line) {
            return Err((num, Why::Control));
        }
        let rest = line.trim_start_matches(' ');
        let indent = line.len() - rest.len();
        if let Some(open) = block {
            if rest.is_empty() || indent > open {
                if !rest.is_empty() {
                    bind_block(&mut bind, indent).map_err(|why| (num, why))?;
                }
                out.push(Line { in_block: true, path: Vec::new() });
                continue;
            }
            block = None;
        }
        if rest.is_empty() || rest.starts_with('#') {
            out.push(Line::default());
            continue;
        }
        if document_marker(line) {
            if content == 0 && !started && line.trim_end_matches(' ') == "---" {
                started = true;
                out.push(Line::default());
                continue;
            }
            return Err((num, Why::Marker));
        }
        if holder.is_some_and(|key| indent > key) {
            return Err((num, Why::Continues));
        }
        holder = None;
        content += 1;
        let (mut col, mut body, mut dash, mut cur) = (indent, rest, None, pend);
        while body == "-" || body.starts_with("- ") {
            while stack.last().is_some_and(|(c, l)| *c > col || (*c == col && *l == Label::Item)) {
                stack.pop();
            }
            while maps.last().is_some_and(|(c, _)| *c > col) {
                maps.pop();
            }
            open_level(&mut cols, col, Level::Seq, cur).map_err(|why| (num, why))?;
            cur = Some(col);
            stack.push((col, Label::Item));
            dash = Some(col);
            let after = &body[1..];
            let trimmed = after.trim_start_matches(' ');
            col += 1 + after.len() - trimmed.len();
            body = trimmed;
        }
        let (kind, owner) = if body.is_empty() || body.starts_with('#') {
            (Kind::Empty, col)
        } else if let Some((key, after)) = key_of(body) {
            while stack.last().is_some_and(|(c, _)| *c >= col) {
                stack.pop();
            }
            while maps.last().is_some_and(|(c, _)| *c > col) {
                maps.pop();
            }
            match maps.last_mut() {
                Some((c, keys)) if *c == col => {
                    if !keys.insert(key.to_string()) {
                        return Err((num, Why::Duplicate));
                    }
                }
                _ => maps.push((col, BTreeSet::from([key.to_string()]))),
            }
            open_level(&mut cols, col, Level::Map, cur).map_err(|why| (num, why))?;
            stack.push((col, Label::Key(key.to_string())));
            (value_kind(after).map_err(|why| (num, why))?, col)
        } else if let Some(d) = dash {
            (value_kind(body).map_err(|why| (num, why))?, d)
        } else {
            return Err((num, Why::NotEntry));
        };
        pend = pending(kind, body, dash, owner);
        match kind {
            Kind::Block => (block, bind) = (Some(owner), None),
            Kind::Scalar => holder = Some(owner),
            Kind::Empty => {}
        }
        out.push(Line { in_block: false, path: stack.clone() });
    }
    if content == 0 {
        return Err((0, Why::Empty));
    }
    Ok(out)
}

/// `jobs.<job>.steps[i].uses`: a top-level `jobs`, a job, its `steps`, an item, and `uses`.
fn a_step_uses(path: &[(usize, Label)]) -> bool {
    matches!(
        path,
        [(0, Label::Key(jobs)), (_, Label::Key(_)), (_, Label::Key(steps)), (_, Label::Item), (_, Label::Key(u))]
            if jobs == "jobs" && steps == "steps" && u == "uses"
    )
}

/// A line that says something: its number, its text (a changed `uses:` of a step cut to its action), and
/// whether the patch changed it.
#[derive(Debug)]
struct Kept {
    num: u64,
    shown: String,
    changed: bool,
}

/// Every line but a blank or comment outside a block scalar.
fn kept(text: &str, read: &[Line], changed: &BTreeSet<u64>) -> Vec<Kept> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let mut out = Vec::new();
    for (i, (line, scanned)) in lines.iter().zip(read).enumerate() {
        if !scanned.in_block && blank_or_comment(line) {
            continue;
        }
        let num = i as u64 + 1;
        let changed = changed.contains(&num);
        let shown = match uses(line) {
            Some(parsed) if changed && !scanned.in_block && a_step_uses(&scanned.path) => {
                parsed.stem()
            }
            _ => (*line).to_string(),
        };
        out.push(Kept { num, shown, changed });
    }
    out
}

/// Whether the change from `base` to `head`, whose changed lines are `changed`, is one the plain rule
/// takes: both files in the plain shape, and the lines that say something the same in both.
pub(crate) fn judge_whole(base: &str, head: &str, changed: &[Changed]) -> Result<(), WholeFault> {
    let fault = |head: bool| move |(num, why): (u64, Why)| WholeFault { head, num, why };
    let before = read(base).map_err(fault(false))?;
    let after = read(head).map_err(fault(true))?;
    let nums = |added: bool| -> BTreeSet<u64> {
        changed.iter().filter(|c| c.added == added).map(|c| c.num).collect()
    };
    let (kb, kh) = (kept(base, &before, &nums(false)), kept(head, &after, &nums(true)));
    for i in 0..kb.len().max(kh.len()) {
        let (b, h) = (kb.get(i), kh.get(i));
        if let (Some(b), Some(h)) = (b, h)
            && b.shown == h.shown
        {
            continue;
        }
        let (head, num) = match (b, h) {
            (Some(b), Some(h)) if b.changed && !h.changed => (false, b.num),
            (_, Some(h)) => (true, h.num),
            (Some(b), None) => (false, b.num),
            (None, None) => unreachable!("the loop runs only while one side has a line"),
        };
        return Err(WholeFault { head, num, why: Why::Differs });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(added: bool, num: u64, text: &str) -> Changed {
        Changed { added, num, text: text.to_string() }
    }

    #[test]
    fn a_path_is_quoted_as_urllib_quotes_it() {
        assert_eq!(quote_path(".github/workflows/ci.yml"), ".github/workflows/ci.yml");
        assert_eq!(
            quote_path(".github/workflows/a b?#%.yml"),
            ".github/workflows/a%20b%3F%23%25.yml"
        );
        assert_eq!(quote_path("x/\u{e9}"), "x/%C3%A9");
    }

    #[test]
    fn the_base_is_rebuilt_from_the_head_and_the_patch() {
        let head = "a\nb\nc\nd\n";
        assert_eq!(rebuild("@@ -1,3 +1,4 @@\n a\n+b\n c\n d", head).as_deref(), Some("a\nc\nd\n"));
        assert_eq!(rebuild("@@ -2,2 +2,2 @@\n-x\n+b\n c", head).as_deref(), Some("a\nx\nc\nd\n"));
        assert_eq!(rebuild("@@ -2,2 +2,2 @@\n-x\n+B\n c", head), None, "the head holds b, not B");
        assert_eq!(
            rebuild("@@ -3,2 +2,2 @@\n-x\n+b\n c", head),
            None,
            "the old start does not line up"
        );
        assert_eq!(
            rebuild("@@ -4 +4 @@\n-d\n\\ No newline at end of file\n+d", head).as_deref(),
            Some("a\nb\nc\nd")
        );
        assert_eq!(rebuild("@@ -4 +4 @@\n-d\n+d\n\\ No newline at end of file", head), None);
        assert_eq!(rebuild("@@ -0,0 +1 @@\n+a", "a\n").as_deref(), Some(""));
        assert_eq!(
            rebuild("@@ -1,0 +1 @@\n+a", "a\n"),
            None,
            "an insertion at the top starts at 0"
        );
    }

    #[test]
    fn a_plain_file_is_read_with_the_path_of_each_entry() {
        let text = "name: ci\non: push\njobs:\n  t:\n    steps:\n      - uses: a/b@c # v1\n      - name: x\n        uses: a/b@c\n    env:\n      - uses: a/b@c\n";
        let lines = read(text).unwrap();
        assert!(a_step_uses(&lines[5].path));
        assert!(a_step_uses(&lines[7].path));
        assert!(!a_step_uses(&lines[9].path), "a list under env, not steps");
        let compact = read("jobs:\n  t:\n    steps:\n    - uses: a/b@c\n").unwrap();
        assert!(a_step_uses(&compact.get(3).unwrap().path), "a list at the column of its key");
    }

    #[test]
    fn a_file_outside_the_plain_shape_names_its_first_line() {
        for (text, num, why) in [
            ("name: \"ci\n", 1, Why::Quote),
            ("name: 'ci\n", 1, Why::Quote),
            ("a: \"x\" y\n", 1, Why::Quote),
            ("a: \"x\"#y\n", 1, Why::Quote),
            ("a: x\n  b: y\n", 2, Why::Continues),
            ("a: |\n  x\nb: [1]\nc: [\n", 4, Why::Flow),
            ("a: [x] y\n", 1, Why::Flow),
            ("a: [x, # c\n", 1, Why::Flow),
            ("a: [it's]\n", 1, Why::Quote),
            ("a: [*x]\n", 1, Why::Indicator),
            ("a: [!x]\n", 1, Why::Indicator),
            ("a: &x 1\n", 1, Why::Indicator),
            ("a: *x\n", 1, Why::Indicator),
            ("a: !!str 1\n", 1, Why::Indicator),
            ("a: b: c\n", 1, Why::ColonInValue),
            ("a: b:\n", 1, Why::ColonInValue),
            ("---\na: 1\n---\nb: 2\n", 3, Why::Marker),
            ("a: 1\n---\n", 2, Why::Marker),
            ("a: 1\n...\n", 2, Why::Marker),
            ("%YAML 1.2\na: 1\n", 1, Why::Marker),
            ("--- a\nb: 1\n", 1, Why::Marker),
            ("a: 1\nfoo\n", 2, Why::NotEntry),
            ("a: 1\n<<: x\n", 2, Why::NotEntry),
            ("a: 1\na: 2\n", 2, Why::Duplicate),
            ("a:\n  b: 1\n  b: 2\n", 3, Why::Duplicate),
            ("- a: 1\n  a: 2\n", 2, Why::Duplicate),
            ("a: \u{2028}\n", 1, Why::Control),
            ("a: \u{85}\n", 1, Why::Control),
            ("a: 1\tb\n", 1, Why::Control),
            ("a: 1\r\n", 1, Why::Control),
            ("a: \u{feff}\n", 1, Why::Control),
            ("a: \u{fffd}\n", 1, Why::Control),
            ("- a\n  b\n", 2, Why::Continues),
            ("a:\n    b:\n      c: 1\n  d: 1\n", 4, Why::Nesting),
            ("a: |\n    x\n  y\n", 3, Why::Nesting),
            ("a: |\n# c\n  b: 1\n", 3, Why::Nesting),
            ("a: 1\n- x\n", 2, Why::Nesting),
            ("- x\na: 1\n", 2, Why::Nesting),
            ("# only a comment\n\n", 0, Why::Empty),
            ("", 0, Why::Empty),
            ("---\n# nothing\n", 0, Why::Empty),
        ] {
            assert_eq!(read(text).err(), Some((num, why)), "{text:?}");
        }
    }

    #[test]
    fn what_real_files_hold_is_in_the_plain_shape() {
        for text in [
            "---\nname: ci\n",
            "a: \"it's\"  # c\nb: 'it''s'\nc: [a, 'b', \"c\", {d: e}]\nd: [${{ x }}]\n",
            "a: echo \"x\" # c\nb: ${{ github.ref }}\nc: -1\nd: http://x\ne: a#b\n",
            "a: \u{2014} dash\n# \u{e9}\n",
            "a: x\nb: x\njobs:\n  t:\n    name: x\n    steps:\n      - name: x\n      - name: y\n",
            "a: |\n  x: \"y\n  [z\n  ---\n",
            "a: >-\n  x\n\nb: 1\n",
            "a:\n- x\n- y\nb:\n  - z\n",
        ] {
            assert!(read(text).is_ok(), "{text:?}: {:?}", read(text).err());
        }
        let block = read("a: |\n  x: \"y\n  [z\nb: 1\n").unwrap();
        assert!(block[1].in_block && block[2].in_block);
        assert!(!block[3].in_block, "a line at the column of the key ends the block");
    }

    #[test]
    fn a_changed_line_counts_only_where_the_plain_rule_places_it() {
        let file = "jobs:\n  t:\n    steps:\n      - uses: a/b@c # v1\n";
        let head = "jobs:\n  t:\n    steps:\n      - uses: a/b@d # v2\n";
        let pin = [
            changed(false, 4, "      - uses: a/b@c # v1"),
            changed(true, 4, "      - uses: a/b@d # v2"),
        ];
        assert_eq!(judge_whole(file, head, &pin), Ok(()));
        let comment = "# x\njobs:\n  t:\n    steps:\n      - uses: a/b@c # v1\n";
        assert_eq!(judge_whole(file, comment, &[changed(true, 1, "# x")]), Ok(()));
        let blocky =
            "jobs:\n  t:\n    steps:\n      - run: |\n          make\n          uses: a/b@c # v1\n";
        let moved = blocky.replace("a/b@c # v1", "a/b@d # v2");
        assert_eq!(
            judge_whole(
                blocky,
                &moved,
                &[
                    changed(false, 6, "          uses: a/b@c # v1"),
                    changed(true, 6, "          uses: a/b@d # v2")
                ]
            ),
            Err(WholeFault { head: true, num: 6, why: Why::Differs }),
            "a uses: line inside a block is text"
        );
        let with = "jobs:\n  t:\n    steps:\n      - uses: o/a@c # v1\n        with:\n          uses: a/b@c # v1\n";
        let with_head = with.replace("a/b@c", "a/b@d");
        assert_eq!(
            judge_whole(
                with,
                &with_head,
                &[
                    changed(false, 6, "          uses: a/b@c # v1"),
                    changed(true, 6, "          uses: a/b@d # v1")
                ]
            ),
            Err(WholeFault { head: true, num: 6, why: Why::Differs }),
            "a uses: under with: is not the uses: of a step"
        );
    }

    #[test]
    fn the_side_of_a_difference_is_the_side_that_changed() {
        let base = "a: |\n  x\n\n  y\nb: 1\n";
        let no_blank = "a: |\n  x\n  y\nb: 1\n";
        assert_eq!(
            judge_whole(base, no_blank, &[changed(false, 3, "")]),
            Err(WholeFault { head: false, num: 3, why: Why::Differs })
        );
        assert_eq!(
            judge_whole(no_blank, base, &[changed(true, 3, "")]),
            Err(WholeFault { head: true, num: 3, why: Why::Differs })
        );
    }

    #[test]
    fn a_blank_or_comment_line_outside_a_block_may_change_and_inside_one_may_not() {
        let base = "a: x\nb: |\n  y\n  z\nc: 1\n";
        for (head, line) in [
            ("# n\na: x\nb: |\n  y\n  z\nc: 1\n", changed(true, 1, "# n")),
            ("a: x\n\nb: |\n  y\n  z\nc: 1\n", changed(true, 2, "")),
            ("a: x\nb: |\n  y\n  z\n# n\nc: 1\n", changed(true, 5, "# n")),
        ] {
            assert_eq!(judge_whole(base, head, &[line]), Ok(()), "{head:?}");
        }
        for (head, line) in [
            ("a: x\nb: |\n\n  y\n  z\nc: 1\n", changed(true, 3, "")),
            ("a: x\nb: |\n  y\n  # n\n  z\nc: 1\n", changed(true, 4, "  # n")),
            ("a: x\nb: |\n  y\n  z\n\nc: 1\n", changed(true, 5, "")),
        ] {
            assert_eq!(
                judge_whole(base, head, &[line]).map_err(|f| f.why),
                Err(Why::Differs),
                "{head:?}"
            );
        }
    }

    #[test]
    fn a_comment_that_ends_a_block_early_is_a_difference_even_when_it_is_the_only_change() {
        let base = "a: |\n  # kept\n  # text\nb: 1\n";
        let head = "a: |\n# note\n  # kept\n  # text\nb: 1\n";
        assert_eq!(
            judge_whole(base, head, &[changed(true, 2, "# note")]),
            Err(WholeFault { head: true, num: 5, why: Why::Differs }),
            "neither side's line at the mismatch changed, so the head is named"
        );
    }

    #[test]
    fn a_pair_of_files_that_say_the_same_may_still_differ_in_their_changed_lines() {
        let file = "jobs:\n  t:\n    steps:\n      - uses: a/b@c # v1\n";
        let both = [
            changed(false, 4, "      - uses: a/b@c # v1"),
            changed(true, 4, "      - uses: a/b@c # v1"),
        ];
        assert_eq!(judge_whole(file, file, &both), Ok(()));
        let one_side = [changed(true, 4, "      - uses: a/b@c # v1")];
        assert_eq!(
            judge_whole(file, file, &one_side).map_err(|f| f.why),
            Err(Why::Differs),
            "a changed uses: line is cut to its action on its own side only"
        );
        let different_action = "jobs:\n  t:\n    steps:\n      - uses: x/y@c # v1\n";
        assert_eq!(
            judge_whole(
                file,
                different_action,
                &[
                    changed(false, 4, "      - uses: a/b@c # v1"),
                    changed(true, 4, "      - uses: x/y@c # v1")
                ]
            ),
            Err(WholeFault { head: true, num: 4, why: Why::Differs }),
            "the action is part of what is compared"
        );
    }

    #[test]
    fn a_file_the_reader_cannot_place_is_refused_on_the_side_it_breaks() {
        let good = "a: 1\n";
        let bad = "a: \"x\n";
        assert_eq!(
            judge_whole(good, bad, &[]),
            Err(WholeFault { head: true, num: 1, why: Why::Quote })
        );
        assert_eq!(
            judge_whole(bad, good, &[]),
            Err(WholeFault { head: false, num: 1, why: Why::Quote })
        );
        assert_eq!(
            judge_whole("# a\n", "# b\n", &[]),
            Err(WholeFault { head: false, num: 0, why: Why::Empty })
        );
    }
}
