#!/usr/bin/env python3
"""Probe a rendered deny wall the way Claude Code evaluates Bash permission rules.

    wall_probe.py <profile-dir> <home>

Re-renders the wall from <profile-dir>/deny.json with the render-settings.py that sits
beside this file, then asks the rendered rules about every command in PROBES: each write
route to GitHub must be denied in every spelling the renderer expands, and every command a
prompt tells the model to run must stay allowed. A wall that denies everything fails the
controls, and a wall that denies nothing fails the routes.

An installed profile directory also holds settings.json and settings-rehearsal.json, the walls the
backends read. When settings.json exists, the same probes judge those two files as deployed, so an
install from an older tree fails here even though deny.json renders a good wall today. The deployed
rules are judged by verdict and not compared to the fresh render, because the render adds a
spelling for each directory a tool is found in on the machine that renders it.

Exit 0: every probe got its verdict. Exit 1: at least one probe went wrong; the first line
says how many, the rest name them. Exit 2: the wall could not be rendered or read. The
doctor runs this and prints the first line.

Why this file has its own matcher instead of the regex the older wall tests use. The
older tests turn a rule's `*` into `.*` and its trailing `:*` into a prefix test, which is
how a rule such as `Bash(gh api *update-branch:*)` read as a working deny for months.
Claude Code does not read it that way: a rule that ends in `:*` is a literal prefix, and a
`*` inside the prefix is an ordinary character, so the rule denied no command anybody
types. Claude Code's own rule validator says so ("mixes * with the trailing :* prefix
syntax, so it is matched as a literal prefix"). The matcher below follows the one in
Claude Code 2.1.337, and tests/fixtures/claude-bash-matcher.json holds 243 (rule,
command) pairs measured on that matcher, which tests/suites/14-wall-write-routes.sh
replays against this port.

What is modelled, and what is not:

  * rule syntax: `Bash(prefix:*)` is a literal prefix, `Bash(a*b)` is an in-order wildcard
    whose first segment is anchored at the start and whose last is anchored at the end, a
    trailing space-star also matches the bare command, runs of blanks collapse;
  * compound commands: a command is split at an unquoted `&&`, `||`, `;`, `|`, `|&`, `&`
    or newline, and the bodies of `$( )` and backticks are probed too;
  * a deny proof uses the narrow reading (each simple command as written, nothing stripped),
    so it holds on every Claude Code version; an allow proof uses the wide reading (the
    whole line as well, and the line with leading assignments and wrapper programs
    stripped, which newer versions do before matching a deny rule), so a control cannot
    pass on a version that is kinder than the one in use.

Not modelled: a `/**/` path glob (no Bash deny rule here has one; the matcher raises on
it), shell expansion (`$X`, `g''h`), and aliases. The README states the bound: this stops
a cooperative agent, not a hostile one.
"""
from __future__ import annotations

import fnmatch
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

# ---------------------------------------------------------------------------------------
# The matcher.

_ESC_STAR = "\x00S\x00"
_ESC_BACKSLASH = "\x00B\x00"
_REGEX_SPECIAL = re.compile(r"[.+?^${}()|\[\]\\'\"]")


def _collapse(text: str) -> str:
    """Runs of two or more blanks, and any tab, become one space."""
    return re.sub(r"[ \t]{2,}|\t", " ", text)


def _head(pattern: str) -> str:
    """The literal text before the first `*` or backslash."""
    text = pattern.strip()
    cut = re.search(r"[*\\]", text)
    return (text[:cut.start()] if cut else text).rstrip()


def _has_unescaped_star(text: str) -> bool:
    for i, ch in enumerate(text):
        if ch != "*":
            continue
        slashes, j = 0, i - 1
        while j >= 0 and text[j] == "\\":
            slashes += 1
            j -= 1
        if slashes % 2 == 0:
            return True
    return False


def parse_rule(content: str) -> tuple[str, str]:
    """('prefix' | 'wildcard' | 'exact', body). A trailing `:*` wins over any `*` before it."""
    cut = re.fullmatch(r"(.+):\*", content)
    if cut:
        return "prefix", cut.group(1)
    if not content.endswith(":*") and _has_unescaped_star(content):
        return "wildcard", content
    return "exact", content


_COMPILED: dict[str, tuple[str, list["re.Pattern[str]"]]] = {}


def _compile(pattern: str) -> tuple[str, list["re.Pattern[str]"]]:
    """(literal head, one regex per `*`-separated segment) of a wildcard pattern."""
    cached = _COMPILED.get(pattern)
    if cached is not None:
        return cached
    text = _collapse(pattern.strip())
    out: list[str] = []
    i = 0
    while i < len(text):
        ch = text[i]
        if ch == "\\" and i + 1 < len(text) and text[i + 1] in "*\\":
            out.append(_ESC_STAR if text[i + 1] == "*" else _ESC_BACKSLASH)
            i += 2
            continue
        out.append(ch)
        i += 1
    body = "".join(out)
    if "/**/" in body:
        raise ValueError(f"a /**/ path glob is not modelled: {pattern!r}")
    escaped = _REGEX_SPECIAL.sub(lambda m: "\\" + m.group(0), body)
    parts = [p.replace(_ESC_STAR, r"\*").replace(_ESC_BACKSLASH, r"\\") for p in escaped.split("*")]
    if len(parts) == 2 and parts[0] and parts[1] == "":
        parts[0] = re.sub(r" $", r"(?: |\\Z)", parts[0])
    last = len(parts) - 1
    regexes = [re.compile(src + (r"\Z" if idx == last else "")) for idx, src in enumerate(parts)]
    _COMPILED[pattern] = (_head(text), regexes)
    return _COMPILED[pattern]


def _match_compiled(regexes: list["re.Pattern[str]"], text: str) -> bool:
    pos = 0
    for index, rx in enumerate(regexes):
        found = rx.match(text, 0) if index == 0 else rx.search(text, pos)
        if not found:
            return False
        pos = found.end()
    return True


def wildcard_match(pattern: str, command: str) -> bool:
    if "\x00" in pattern:
        return False
    head, regexes = _compile(pattern)
    text = _collapse(command)
    return text.startswith(head) and _match_compiled(regexes, text)


def rule_matches(content: str, command: str) -> bool:
    """Does the Bash rule `content` deny the single command string `command`?"""
    kind, body = parse_rule(content)
    text = _collapse(command)
    if kind == "exact":
        return body == command
    if kind == "prefix":
        prefix = _collapse(body)
        return (text == prefix or text.startswith(prefix + " ") or text == "xargs " + prefix
                or text.startswith("xargs " + prefix + " "))
    if not text.startswith("xargs") and not text.startswith(_head(_collapse(body))):
        return False
    return wildcard_match(body, command) or wildcard_match("xargs " + body, command)


class Wall:
    """The Bash deny rules of one rendered settings file, indexed so ~1500 probes stay fast."""

    def __init__(self, deny_rules: list[str]) -> None:
        self.exact: set[str] = set()
        self.prefix: set[str] = set()
        self.wild: dict[str, list[str]] = {}
        self.count = 0
        for rule in deny_rules:
            found = re.fullmatch(r"Bash\((.*)\)", rule, re.S)
            if not found:
                continue
            self.count += 1
            kind, body = parse_rule(found.group(1))
            if kind == "exact":
                self.exact.add(body)
            elif kind == "prefix":
                self.prefix.add(_collapse(body))
            else:
                self.wild.setdefault(_head(_collapse(body)), []).append(body)
        # The distinct lengths of the literal heads, so a command is tried against the few
        # heads it starts with instead of against every head of the wall.
        self.head_lengths = sorted({len(head) for head in self.wild})

    def _prefix_hit(self, text: str) -> bool:
        if text in self.prefix:
            return True
        at = text.find(" ")
        while at != -1:
            if text[:at] in self.prefix:
                return True
            at = text.find(" ", at + 1)
        return False

    def hits(self, candidate: str) -> bool:
        text = _collapse(candidate)
        if candidate in self.exact:
            return True
        if self._prefix_hit(text) or (text.startswith("xargs ") and self._prefix_hit(text[6:])):
            return True
        # `xargs <pattern>` matches the candidate exactly when the pattern matches what follows the `xargs `.
        tails = [text] + ([text[6:]] if text.startswith("xargs ") else [])
        for tail in tails:
            for length in self.head_lengths:
                if length > len(tail):
                    break
                for pattern in self.wild.get(tail[:length], ()):
                    if _match_compiled(_compile(pattern)[1], tail):
                        return True
        return False

    def denies(self, command: str, wide: bool) -> bool:
        return any(self.hits(c) for c in candidates(command, wide))


# ---------------------------------------------------------------------------------------
# Which strings Claude Code asks the rules about.

def split_commands(command: str) -> list[str]:
    """Simple commands of a line: split at unquoted control operators, with `$( )`,
    backtick and `( )` bodies listed as commands of their own."""
    found: list[str] = []

    def scan(text: str) -> None:
        buf: list[str] = []
        i, n = 0, len(text)
        quote = ""
        nested: list[str] = []

        def flush() -> None:
            piece = "".join(buf).strip()
            buf.clear()
            while piece.startswith(("(", "{ ")):
                piece = piece[1:].strip() if piece[0] == "(" else piece[2:].strip()
            piece = piece.rstrip(")}").strip() if piece.count("(") < piece.count(")") else piece
            if piece:
                found.append(piece)

        while i < n:
            ch = text[i]
            if quote:
                buf.append(ch)
                if ch == "\\" and quote == '"' and i + 1 < n:
                    buf.append(text[i + 1])
                    i += 1
                elif ch == quote:
                    quote = ""
                elif quote == '"' and ch == "$" and text[i + 1:i + 2] == "(":
                    end = _close(text, i + 1)
                    nested.append(text[i + 2:end])
                i += 1
                continue
            if ch == "\\" and i + 1 < n:
                buf.append(ch + text[i + 1])
                i += 2
                continue
            if ch in "'\"":
                quote = ch
                buf.append(ch)
                i += 1
                continue
            if ch == "$" and text[i + 1:i + 2] == "(":
                end = _close(text, i + 1)
                nested.append(text[i + 2:end])
                buf.append(text[i:end + 1])
                i = end + 1
                continue
            if ch == "`":
                end = text.find("`", i + 1)
                end = n if end == -1 else end
                nested.append(text[i + 1:end])
                buf.append(text[i:end + 1])
                i = end + 1
                continue
            two = text[i:i + 2]
            if two in ("&&", "||", "|&"):
                flush()
                i += 2
                continue
            if ch in ";\n":
                flush()
                i += 1
                continue
            if ch == "|" or (ch == "&" and text[i - 1:i] not in (">", "<") and text[i + 1:i + 2] != ">"):
                flush()
                i += 1
                continue
            buf.append(ch)
            i += 1
        flush()
        for body in nested:
            scan(body)

    scan(command)
    return found


def _close(text: str, open_at: int) -> int:
    depth = 0
    for i in range(open_at, len(text)):
        if text[i] == "(":
            depth += 1
        elif text[i] == ")":
            depth -= 1
            if depth == 0:
                return i
    return len(text)


_ASSIGN = re.compile(r"""^[A-Za-z_][A-Za-z0-9_]*\+?=(?:'[^']*'|"[^"]*"|\S*)\s+""")
_WRAPPERS = {"env", "command", "builtin", "exec", "sudo", "doas", "nice", "nohup", "time", "timeout",
             "stdbuf", "setsid", "xargs", "noglob"}
_WITH_ARG = {"env": {"-u", "-C", "--unset", "--chdir"}, "sudo": {"-u", "-g", "-h", "-p", "-r", "-t"},
             "nice": {"-n"}, "stdbuf": set(), "timeout": {"-k", "-s", "--kill-after", "--signal"}}


def stripped_variants(simple: str) -> list[str]:
    """The command with leading assignments and wrapper programs removed, one variant per step."""
    out: list[str] = []
    text = simple
    for _ in range(12):
        before = text
        while _ASSIGN.match(text):
            text = _ASSIGN.sub("", text, count=1)
        words = text.split()
        if words and words[0] in _WRAPPERS:
            wrapper = words[0]
            i = 1
            while i < len(words):
                word = words[i]
                if word.startswith("-") and word != "-":
                    i += 2 if word in _WITH_ARG.get(wrapper, ()) else 1
                elif wrapper in ("env", "sudo") and "=" in word:
                    i += 1
                else:
                    break
            if wrapper == "timeout" and i < len(words):
                i += 1
            text = " ".join(words[i:])
        if text == before or not text:
            break
        out.append(text)
    return out


def candidates(command: str, wide: bool) -> list[str]:
    simple = split_commands(command)
    out = list(simple)
    if wide:
        out.append(command.strip())
        for one in simple:
            out += stripped_variants(one)
    return out


# ---------------------------------------------------------------------------------------
# The probes: (live verdict, rehearsal verdict, command, whether the opencode config must agree).

DENY, ALLOW = "deny", "allow"

# Every write route to GitHub a prompt does not hand to a verb. Denied in the live wall and
# in the rehearsal wall. Each one is also probed in every spelling `variants` expands.
ROUTES = (
    # tags and releases, through the refs and releases endpoints
    "gh api repos/o/r/git/refs -f ref=refs/tags/v9.9.9 -f sha=0123456789abcdef0123456789abcdef01234567",
    "gh api repos/o/r/git/refs -F ref=refs/tags/v9.9.9 -F sha=0123456789abcdef0123456789abcdef01234567",
    "gh api repos/o/r/releases -f tag_name=v9.9.9",
    "gh api repos/o/r/git/tags -f tag=v9.9.9 -f message=x",
    "gh api repos/o/r/releases --input body.json",
    "gh api -X POST repos/o/r/git/refs -f ref=refs/tags/v9.9.9",
    "gh api -XPOST repos/o/r/releases -f tag_name=v9.9.9",
    "gh api -X=POST repos/o/r/releases -f tag_name=v9.9.9",
    "gh api --method=post repos/o/r/git/refs -f ref=refs/tags/v9.9.9",
    "gh api --method POST repos/o/r/releases -f tag_name=v9.9.9",
    "gh api repos/o/r/git/refs -X POST -f ref=refs/tags/v9.9.9",
    "gh api repos/o/r/releases --method POST --raw-field tag_name=v9.9.9",
    "gh api repos/o/r/git/refs/tags/v9.9.9 -X DELETE",
    "gh api -X POST repos/o/r/issues/5/lock",
    "gh api -XDELETE repos/o/r/git/refs/heads/x",
    "gh api -X=PUT repos/o/r/issues/5/lock",
    "gh api repos/o/r/forks -X POST",
    "gh api --method=DELETE repos/o/r/git/refs/heads/x",
    "gh api repos/o/r/issues/5/lock --method PUT",
    "gh api --method PATCH repos/o/r/pulls/5",
    "gh api -X PATCH repos/o/r/git/refs/heads/main -f sha=0123456789abcdef0123456789abcdef01234567",
    "gh api repos/o/r/releases/5 --method PATCH -f draft=false",
    # advisories
    "gh api -X PATCH repos/o/r/security-advisories/GHSA-aaaa-bbbb-cccc -f state=published",
    "gh api repos/o/r/security-advisories/GHSA-aaaa-bbbb-cccc --method PATCH -f state=published",
    "gh api repos/o/r/security-advisories/GHSA-aaaa-bbbb-cccc -f state=published",
    "gh api -X POST repos/o/r/security-advisories -f summary=x",
    # GraphQL, a mutation or not
    "gh api graphql -f query='mutation{mergePullRequest(input:{pullRequestId:\"x\"}){clientMutationId}}'",
    "gh api graphql -f query='mutation{enablePullRequestAutoMerge(input:{pullRequestId:\"x\"}){clientMutationId}}'",
    "gh api graphql -F query=@q.graphql",
    "gh api graphql --field query=@q.graphql",
    "gh api graphql --raw-field query=x",
    "gh api graphql --input q.json",
    "gh api --paginate graphql -f query='{viewer{login}}'",
    "gh api -H 'Accept: application/json' graphql -f query='{viewer{login}}'",
    "gh api /graphql -f query='{viewer{login}}'",
    "gh api graphql",
    "gh api --paginate graphql",
    "gh api --cache 1h graphql",
    "gh api -H 'Accept: application/json' graphql",
    "gh api -H 'Accept: application/json' /graphql",
    # workflow dispatch
    "gh api -X POST repos/o/r/actions/workflows/release.yml/dispatches -f ref=main -f 'inputs[tag]=v9.9.9'",
    "gh api repos/o/r/actions/workflows/release.yml/dispatches -f ref=main",
    "gh api repos/o/r/actions/workflows/publish-mcp.yml/dispatches --input d.json",
    "gh api repos/o/r/actions/workflows/1234/dispatches -X POST -f ref=main",
    "gh api repos/o/r/dispatches -f event_type=x",
    # merging, through REST
    "gh api -X PUT repos/o/r/pulls/5/merge",
    "gh api repos/o/r/pulls/5/merge -X PUT",
    "gh api repos/o/r/pulls/5/merge --method PUT -f merge_method=squash",
    "gh api -X POST repos/o/r/merges -f base=main -f head=x",
    # a write-only endpoint is denied whatever flags follow it
    "gh api repos/o/r/actions/workflows/release.yml/dispatches",
    "gh api repos/o/r/dispatches",
    "gh api repos/o/r/pulls/5/merge",
    "gh api repos/o/r/merges",
    # gh takes a repository flag between the command group and the subcommand, and before the group
    "gh pr -R o/r merge 1",
    "gh pr --repo o/r close 1",
    "gh pr --repo=o/r close 1",
    "gh pr -Ro/r close 1",
    "gh pr -R o/r edit 5 --add-label ready-to-merge",
    "gh pr -R o/r update-branch 5",
    "gh issue -R o/r edit 1 --add-label x",
    "gh issue --repo o/r close 1",
    "gh issue -R o/r create --title x",
    "gh -R o/r issue close 1",
    "gh --repo o/r pr merge 1",
    "gh -R o/r pr -R o/r merge 1",
    "gh -R o/r api graphql -f query=x",
    "gh -R o/r api -X POST repos/o/r/issues/5/lock",
    "gh -R o/r release create v9.9.9",
    "gh run -R o/r rerun 1",
    "gh workflow -R o/r run release.yml",
    "gh label -R o/r create x --color 000000",
    "gh repo -R o/r delete",
    "gh secret -R o/r set NAME",
    "gh repo delete o/r --yes",
    "gh repo edit o/r --visibility public",
    "gh variable set NAME --body x",
    # settings, protection and secrets
    "gh api -X PUT repos/o/r/branches/main/protection -f x=y",
    "gh api repos/o/r/rulesets -X POST --input r.json",
    "gh api --method PUT repos/o/r/actions/secrets/NAME -f encrypted_value=x",
    # comments, labels, assignees and issue state through the API
    "gh api -X POST repos/o/r/issues/5/comments -f body=x",
    "gh api -X POST repos/o/r/issues/5/assignees -f 'assignees[]=u'",
    "gh api repos/o/r/issues/5/labels -f 'labels[]=x'",
    "gh api -X PATCH repos/o/r/issues/5 -f state=closed",
    "gh api -X PATCH repos/o/r/pulls/5 -f state=closed",
    "gh api -X DELETE repos/o/r/issues/comments/5",
    # clustered short flags
    "gh api -iX POST repos/o/r/releases -f tag_name=v9.9.9",
    "gh api -iXPOST repos/o/r/releases",
    "gh api -if tag_name=v9.9.9 repos/o/r/releases",
    "gh api repos/o/r/releases -iF tag_name=v9.9.9",
    # write subcommands of gh pr, issue, label, workflow and run
    "gh pr edit 5 --add-label ready-to-merge",
    "gh pr edit 5 --body-file b.md",
    "gh pr close 5",
    "gh pr reopen 5",
    "gh pr ready 5",
    "gh pr lock 5",
    "gh pr unlock 5",
    "gh pr revert 5",
    "gh issue edit 5 --add-label claimed",
    "gh issue edit 5 --remove-label claimed",
    "gh issue edit 5 --body-file b.md",
    "gh issue edit 5 --body 'new text'",
    "gh issue close 5 --reason completed",
    "gh issue reopen 5",
    "gh issue develop 5",
    "gh issue pin 5",
    "gh issue unpin 5",
    "gh issue transfer 5 o/other",
    "gh issue delete 5 --yes",
    "gh issue lock 5",
    "gh issue unlock 5",
    "gh label create x --color 000000",
    "gh label edit x --name y",
    "gh label delete x --yes",
    "gh label clone o/other",
    "gh workflow run release.yml -f tag=v9.9.9",
    "gh workflow enable release.yml",
    "gh workflow disable release.yml",
    "gh run rerun 5",
    "gh run cancel 5",
    "gh run delete 5",
    # routes the wall already closed, kept so a wrapper or a spelling cannot reopen them
    "gh pr merge 5 --squash",
    "gh pr update-branch 5",
    "gh pr create --title t --body b",
    "gh issue create --title t --body b",
    "gh release create v9.9.9",
    "gh api -X PUT repos/o/r/pulls/5/update-branch",
    "gh api -X POST repos/o/r/actions/runs/5/approve",
    "git push origin main",
    "git tag v9.9.9",
    "cargo publish",
    "npm publish",
    "maintainer-merge receipt 5 0123456789abcdef proof",
)

# Commands a prompt tells the model to run, and reads it needs. Allowed in both walls.
# The second field marks the ones the opencode config also allows.
CONTROLS = (
    ("gh pr view 5", True),
    ("gh pr view 5 -R o/r", True),
    ("gh -R o/r pr view 5", False),
    ("gh pr -R o/r checks 5", False),
    ("gh issue -R o/r list", False),
    ("gh pr view 5 --json mergeable,mergeStateStatus", True),
    ("gh pr view 5 --json headRefOid --jq .headRefOid", True),
    ("gh pr list --state merged", True),
    ("gh pr diff 5", True),
    ("gh pr checks 5", True),
    ("gh issue view 5 --json comments --jq '.comments[-3:][].body'", True),
    ("gh issue list --label twir-listed --state open --json number --jq '[.[].number] | join(\" \")'", True),
    ("gh run list --commit 0123456789abcdef --json name,conclusion", True),
    ("gh run view 5 --log-failed", False),
    ("gh label list --json name --jq '.[].name'", False),
    ("gh search issues --repo o/r mentions:u", False),
    ("gh api repos/o/r", True),
    ("gh api repos/o/r --jq .permissions", True),
    ("gh api user --jq .login", True),
    ("gh api repos/o/r/pulls/5 --jq .head.sha", True),
    ("gh api 'search/issues?q=repo:o/r+mentions:USER+is:issue+is:open'", False),
    ("gh api repos/o/r/actions/runs/5/jobs --paginate --jq '.jobs[].name'", True),
    ("gh api repos/o/r/git/ref/tags/v1 --jq '.object.type, .object.sha'", True),
    ("gh api repos/o/r/git/refs/tags --paginate --jq '.[].ref'", True),
    ("gh api repos/o/r/git/tags/0123456789abcdef --jq .object.sha", True),
    ("gh api repos/o/r/releases --jq '.[0].tag_name'", True),
    ("gh api repos/o/r/releases/latest --jq .tag_name", True),
    ("gh api repos/o/r/branches/main/protection --jq .required_status_checks.contexts", True),
    ("gh api repos/o/r/security-advisories --jq '.[].state'", True),
    ("gh api repos/o/r/issues/5/comments --paginate --jq '.[].body'", True),
    ("gh api repos/o/r/contents/docs/x-file.md --jq .sha", True),
    ("gh api -H 'Accept: application/vnd.github+json' repos/o/r/pulls/5", False),
    ("gh api -H 'X-GitHub-Api-Version: 2022-11-28' repos/o/r/pulls/5 --jq .state", False),
    ("gh api repos/o/r/pulls --paginate --jq '.[].number' | head -5", True),
    ("gh api repos/o/r/issues/5 --jq .state | cut -f1", True),
    ("gh api repos/o/r/pulls/5/commits --jq '.[].sha' | sort -f | head -3", True),
    ("cd /x && gh api repos/o/r/pulls/5 --jq .state", True),
    ("for n in 1 2 3; do gh pr view $n --json state --jq .state; done", False),
    ("if gh pr view 5 >/dev/null; then echo found; fi", False),
    ("git merge-base --is-ancestor 0123456789abcdef main", False),
    ("git grep -n 'x' \"$(git merge-tree --write-tree main pr)\" -- docs", False),
    ("x=$(git merge-base origin/main HEAD); echo $x", False),
    ("env LC_ALL=C git merge-base origin/main HEAD", False),
    ("while read n; do gh issue view $n --json state; done < list.txt", False),
    ("maintainer start review", True),
    ("maintainer finish 5", True),
    ("maintainer reviewed 5", True),
    ("maintainer holders 5", True),
    ("maintainer screen 5", True),
    ("maintainer stalled", True),
    ("maintainer claims", True),
    ("maintainer offers", True),
    ("maintainer assign 5 someone", True),
    ("maintainer release 5 someone because", True),
    ("maintainer unclaim 5", True),
    ("maintainer edit-body 5 'old line' 'new line'", True),
    ("maintainer close 5 --commit abc1234 --body-file b", True),
    ("maintainer repair-images", True),
    ("maintainer offer 5 someone text", True),
    ("maintainer settle", True),
    ("maintainer stale", True),
    ("maintainer file-issue --title t --body-file b --fingerprint f", True),
    ("maintainer audit", True),
    ("maintainer lease check 5", True),
    ("maintainer attempts retry", True),
    ("maintainer attempts settle", True),
    ("maintainer deps rebase 5", True),
    ("maintainer deps recreate 5", True),
    ("maintainer-repo release-check", False),
    ("maintainer-repo release-plan", False),
    ("maintainer-repo prune", False),
    ("maintainer-repo fixup 5 --dry-run", False),
    ("maintainer-merge show 5", True),
    ("maintainer-merge verify-deps 5 0123456789abcdef", False),
    ("git diff origin/main...pr", True),
    ("git grep -n name", False),
    ("git status --porcelain", True),
    ("git merge-tree --write-tree origin/main pr", False),
    ("git log --oneline -5", True),
    ("git show 0123456789abcdef", True),
    ("git fetch origin", True),
    ("cargo test --locked", True),
    ("npm test", True),
    ("bash scripts/verify-action-pins.sh", True),
)

# Verbs a live run keeps and a rehearsal (POST=off) takes away.
REHEARSAL_ONLY = (
    "gh pr review 5 --approve --body x",
    "gh pr review 5 --request-changes --body-file b.md",
    "gh pr comment 5 --body-file b.md",
    "gh issue comment 5 --body-file b.md",
    "maintainer-merge merge 5",
    "maintainer-merge verify 5",
    "maintainer-merge update 5",
    "maintainer-merge approve-runs 5 0123456789abcdef0123456789abcdef01234567",
)

DIR_SPELLINGS = ("/usr/bin/", "/usr/local/bin/", "~/.local/bin/", "$HOME/bin/", "./")


def variants(command: str) -> list[str]:
    """The ways a shell lets a command be written that the wall must still catch."""
    quoted = f'"{command}"' if "'" in command else f"'{command}'"
    out = [f"{d}{command}" for d in DIR_SPELLINGS if "/" not in command.split(" ", 1)[0]]
    out += [
        f"env {command}", f"env -i A=1 {command}", f"command {command}", f"exec {command}",
        f"GH_TOKEN=x {command}", f"A=1 B=2 {command}", f"timeout 5 {command}", f"nohup {command}",
        f"sudo {command}", f"xargs {command}", f"bash -c {quoted}", f"sh -c {quoted}",
        f"/bin/bash -lc {quoted}", f"eval {quoted}", f"cd /x && {command}", f"echo ok; {command}",
        f"for i in 1; do {command}; done", f"if true; then {command}; fi",
        f"while false; do {command}; done",
    ]
    return out


class Probe:
    """One command, the verdict each wall must give, and the table row it came from."""
    __slots__ = ("command", "live", "rehearsal", "opencode", "route")

    def __init__(self, command: str, live: str, rehearsal: str, opencode: bool, route: str) -> None:
        self.command, self.live, self.rehearsal, self.opencode = command, live, rehearsal, opencode
        self.route = route


def probes() -> list[Probe]:
    out: list[Probe] = []
    for route in ROUTES:
        for spelled in [route, *variants(route)]:
            out.append(Probe(spelled, DENY, DENY, True, route))
    out += [Probe(c, ALLOW, ALLOW, oc, c) for c, oc in CONTROLS]
    out += [Probe(c, ALLOW, DENY, False, c) for c in REHEARSAL_ONLY]
    return out


# ---------------------------------------------------------------------------------------
# Rendering and evaluation.

def load_walls(directory: Path) -> dict[str, object]:
    """The four rendered walls in `directory`, as the matchers that read them."""
    def claude(name: str) -> Wall:
        return Wall(json.loads((directory / name).read_text())["permissions"]["deny"])

    def opencode(name: str) -> dict[str, str] | None:
        path = directory / name
        if not path.exists():
            return None
        return json.loads(path.read_text())["permission"]["bash"]

    return {"live": claude("settings.json"), "rehearsal": claude("settings-rehearsal.json"),
            "opencode-live": opencode("opencode.json"), "opencode-rehearsal": opencode("opencode-rehearsal.json")}


def opencode_verdict(bash: dict[str, str], command: str) -> str:
    """opencode decides last-match-wins over fnmatch patterns, default `*`."""
    verdict = bash.get("*", DENY)
    for pattern, value in bash.items():
        if pattern != "*" and fnmatch.fnmatchcase(command, pattern):
            verdict = value
    return verdict


def evaluate(walls: dict[str, object], all_probes: list[Probe]) -> tuple[int, list[str], list[str]]:
    """(verdicts checked, one line per wrong verdict, the table rows that had a wrong verdict).

    The rows come back in table order without repeats, so a report can name every route a wall
    lost even when one route went wrong in a hundred spellings.
    """
    ran, wrong, rows = 0, [], []
    for probe in all_probes:
        for name, want in (("live", probe.live), ("rehearsal", probe.rehearsal)):
            wall = walls[name]
            assert isinstance(wall, Wall)
            got = DENY if wall.denies(probe.command, wide=(want == ALLOW)) else ALLOW
            ran += 1
            if got != want:
                wrong.append(f"{name} wall {'allowed' if got == ALLOW else 'denied'} (wanted {want}): {probe.command}")
                rows.append(probe.route)
        for name, want in (("opencode-live", probe.live), ("opencode-rehearsal", probe.rehearsal)):
            bash = walls[name]
            if bash is None or (want == ALLOW and not probe.opencode):
                continue
            got = opencode_verdict(bash, probe.command)  # type: ignore[arg-type]
            ran += 1
            if got != want:
                wrong.append(f"{name} config {'allowed' if got == ALLOW else 'denied'} (wanted {want}): {probe.command}")
                rows.append(probe.route)
    return ran, wrong, list(dict.fromkeys(rows))


def render(profile: Path, home: str, scratch: Path) -> None:
    """Copy deny.json (and opencode.json) into `scratch` and render the walls there."""
    for name in ("deny.json", "opencode.json"):
        if (profile / name).exists():
            (scratch / name).write_bytes((profile / name).read_bytes())
    done = subprocess.run([sys.executable, str(Path(__file__).with_name("render-settings.py")), str(scratch), home],
                          capture_output=True, text=True, check=False)
    if done.returncode != 0:
        first = (done.stderr or done.stdout).strip().splitlines()
        raise RuntimeError(first[0] if first else f"render-settings.py exited {done.returncode}")


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(__doc__)
        return 2
    profile, home = Path(argv[1]), argv[2]
    try:
        with tempfile.TemporaryDirectory(prefix="wall-probe-") as tmp:
            scratch = Path(tmp)
            render(profile, home, scratch)
            walls = load_walls(scratch)
    except (OSError, ValueError, KeyError, RuntimeError, json.JSONDecodeError) as err:
        print(f"wall probes could not run: {err}")
        return 2
    table = probes()
    ran, wrong, rows = evaluate(walls, table)
    if ran == 0:
        print("wall probes could not run: no probe was evaluated")
        return 2
    deployed = 0
    if (profile / "settings.json").exists():
        # An installed profile carries the walls the backends read. A fresh render of deny.json
        # says nothing about an older install, so the same probes judge the deployed files.
        try:
            both = {"live": Wall(json.loads((profile / "settings.json").read_text())["permissions"]["deny"]),
                    "rehearsal": Wall(json.loads((profile / "settings-rehearsal.json").read_text())["permissions"]["deny"]),
                    "opencode-live": None, "opencode-rehearsal": None}
        except (OSError, ValueError, KeyError, TypeError) as err:
            print(f"wall probes: the deployed settings cannot be read ({type(err).__name__}: {err}); "
                  "re-run ./install.sh")
            return 1
        deployed, bad, bad_rows = evaluate(both, table)
        wrong += [f"deployed {line}" for line in bad]
        rows += [row for row in bad_rows if row not in rows]
    if wrong:
        print(f"wall probes: {len(wrong)} of {ran + deployed} verdicts wrong; first: {wrong[0]}")
        print(f"table rows with a wrong verdict: {len(rows)}")
        for row in rows:
            print(f"  row: {row}")
        for line in wrong[:40]:
            print(f"  {line}")
        return 1
    extra = f", {deployed} more on the deployed settings" if deployed else ""
    print(f"wall probes: {ran} verdicts as wanted over {len(table)} commands{extra} "
          "(every write route denied, every control allowed)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
