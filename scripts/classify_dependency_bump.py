#!/usr/bin/env python3
"""Decide whether a unified diff is nothing but a dependency bump.

Why this exists. `maintainer-merge verify` proves a guard bites by mutating it
and watching a test go red. A lockfile bump has no guard, so no mutation can be
written, no receipt can be earned, and `merge` refuses the whole class. On
2026-09-23 that pushed sysknife#492 and #495 through `gh pr merge --admin`,
which is the exact path the gate exists to remove.

A dependency bump does carry a provable claim; it is just a different one:

  1. nothing outside dependency metadata changed,
  2. no new place to download from appeared, and
  3. every GitHub Action pin is still a SHA, and names the tag it claims (and
     every base image digest, and every pip hash, is what its registry
     publishes under that tag or version).

This script answers 1 and 2 from the diff alone, and hands the caller the pins,
images and pip packages for 3, which needs the network.

It prints JSON and exits 0 for a dependency bump, 1 for a refusal. A refusal
names the file and the line, because "refused" with no line is indistinguishable
from a parser that read nothing.

Read on stdin:  git diff / gh pr diff --patch output.
"""

import json
import os
import re
import sys
import typing
from collections import Counter
from urllib.parse import urlparse

CRATES_IO = 'source = "registry+https://github.com/rust-lang/crates.io-index"'
NPM_REGISTRY = "registry.npmjs.org"

# `uses: owner/repo@<40 hex>  # <tag>`, the only shape a pin bump may have.
# An action pinned to a floating tag is the defect this repository's own
# verify-action-pins.sh exists to catch, so a diff that introduces one is not a
# routine bump whatever Dependabot titled it.
#
# `# stable (branch)` marks a pin that tracks a branch on purpose. Its comment
# names a branch, not a tag, so the caller proves the SHA is reachable from
# that branch instead of asking what a tag points at.
PIN = re.compile(
    r"^\s*(?:-\s*)?uses:\s*(?P<action>[^@\s]+)@(?P<sha>[0-9a-f]{40})\s*#\s*(?P<tag>\S+)"
    r"(?P<branch>\s+\(branch\))?\s*$"
)

# What a tag or branch in a pin comment may look like, and what an action path
# may look like. Both are interpolated into a GitHub API path by the caller, and
# GitHub normalises that path before it resolves anything: `v4.2.2/../pull/1/head`
# reaches a pull request's head, which anyone can push, and passed as the tag.
# Same class as sysknife GHSA-j754. A segment is plain characters and never
# empty (so no leading, trailing or doubled `/`). Its first character may not be
# `.` or `-`, which is what keeps `.` and `..` out: there is no second check for
# them, because a second copy of a rule is the copy that drifts. Narrower than
# git's own rules on purpose: a real tag this refuses goes to a person, and a
# path this accepts goes to the network.
REF_SEGMENT = re.compile(r"[A-Za-z0-9_+][A-Za-z0-9._+-]*")
ACTION_SEGMENT = re.compile(r"[A-Za-z0-9_][A-Za-z0-9._-]*")


def _plain_path(text, segment):
    """True when every `/`-separated part of `text` is a plain segment."""
    return all(segment.fullmatch(p) for p in text.split("/"))

# Lines a Cargo.lock bump is made of. Anything else in that file is somebody
# editing the lockfile by hand, which is not this class.
CARGO_LOCK_OK = (
    "[[package]]",
    "name = ",
    "version = ",
    "source = ",
    "checksum = ",
    "dependencies = [",
    "]",
)

# npm keys that make installing a package run code, or move where it comes from.
# Each one is a real remote-code-execution surface in a lockfile, so a bump that
# introduces one stops here and goes to a person.
NPM_RESOLVED = re.compile(r"https://registry\.npmjs\.org/[A-Za-z0-9@._~/-]+\.tgz")
NPM_DEP = re.compile(r'"(?P<name>(?:@[a-z0-9._~-]+/)?[a-z0-9._~-]+)":\s*"(?P<value>[^"]*)",?')
# A semver range and nothing else: operators, numbers, x/* wildcards, `||`, and
# letters only inside a prerelease after `-`. A script such as `curl x | sh` is
# also a quoted string under a key the manifest already had.
_NPM_PART = r"(?:[\^~]|[<>]=?|=)?\s*(?:\d+|[xX*])(?:\.(?:\d+|[xX*])){0,2}(?:-[0-9A-Za-z.-]+)?"
NPM_RANGE = re.compile(_NPM_PART + r"(?:\s+(?:\|\|\s+)?" + _NPM_PART + r")*")
CARGO_VERSION = re.compile(r"[\^~=<>*]*\s*\d+(\.\d+){0,2}(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?")
NPM_DANGEROUS = ("hasInstallScript", "scripts", "preinstall", "postinstall", "gypfile")

# `FROM <registry>/<repo>:<tag>@sha256:<64 hex> [AS <stage>]`, the only shape a
# base image may have here. A tag alone is mutable, so the digest is the control
# and a bump that drops it has given up the property the pin existed for,
# whatever Dependabot titled the pull request. `--platform=` and friends are
# allowed through because they change nothing about where the bytes come from.
FROM_PIN = re.compile(
    r"^\s*FROM\s+(?:--[^\s]+\s+)*"
    r"(?P<image>[^\s:@]+):(?P<tag>[^\s@/]+)"
    r"@(?P<digest>sha256:[0-9a-f]{64})"
    r"(?:\s+AS\s+(?P<stage>\S+))?\s*$",
    re.IGNORECASE,
)

# A requirements file as pip-compile and Dependabot write it: `name==version`,
# then one `--hash=sha256:` line per published file, every line but the last
# ending in a backslash. That grammar is the whole allowlist. pip also reads
# `--index-url`, `--extra-index-url`, `-f`, `-e`, `-r`, `-c` and `name @ url`
# from this file, and each of those is a place to download from, so none of
# them gets a pattern: a line that matches nothing here goes to a person.
# Extras are left out as well, because `name[x]` installs packages the line
# does not name. An environment marker may follow the pin, in a character set
# with no `@`, `/` or `:`, so it cannot carry a URL.
PIP_PIN = re.compile(r"(?P<name>[A-Za-z0-9][A-Za-z0-9._-]*)==(?P<version>[A-Za-z0-9][A-Za-z0-9.+!_-]*)")
PIP_MARKER = re.compile(r"[A-Za-z0-9_.<>=!'\" ()~-]+")
PIP_HASH = re.compile(r"[ \t]+--hash=sha256:(?P<digest>[0-9a-f]{64})")
PIP_INERT = re.compile(r"[ \t]*(?:#.*)?")
# Longer than any real requirement line. A bound, so no line costs much to read.
PIP_LINE_MAX = 1000


def pip_line(text):
    """What one requirements line is, or None when it is outside the allowlist.

    ("req", name, version, marker, continues) | ("hash", digest, continues) |
    ("inert",). Every match is a fullmatch over one character class at a time,
    so the cost is linear in the line: the regex this replaced backtracked on a
    marker of spaces, and 1500 of them ran past 30 seconds.

    pip joins a line onto the next only when the backslash is its last
    character, so a backslash followed by a space continues nothing.
    """
    if len(text) > PIP_LINE_MAX:
        return None
    if PIP_INERT.fullmatch(text):
        return ("inert",)
    continues = text.endswith("\\")
    body = text[:-1].rstrip(" ") if continues else text
    digest = PIP_HASH.fullmatch(body)
    if digest:
        return ("hash", digest["digest"], continues)
    pin, sep, marker = body.partition(";")
    match = PIP_PIN.fullmatch(pin.rstrip(" "))
    if not match:
        return None
    marker = marker.strip(" ")
    if sep and not PIP_MARKER.fullmatch(marker):
        return None
    return ("req", match["name"], match["version"], marker, continues)


def pip_version_key(version):
    """A sortable key for a plain dotted release, or None."""
    parts = version.split(".")
    return tuple(int(p) for p in parts) if all(p.isdigit() for p in parts) else None


# uv.lock, as uv writes it and Dependabot's uv ecosystem rewrites it. The grammar
# is the whole allowlist for a changed line, removed or added: a package's name,
# version and PyPI source, its dependency edges, and one table per file it
# publishes, every URL under files.pythonhosted.org and every hash sha256. A
# source other than the PyPI index, a URL anywhere else and a key this does not
# list each fail to match, so none of them has a pattern. What a diff cannot say
# (which package a hash belongs to, whether the whole file still parses the same
# way) is read from the files themselves by scripts/verify_uv_lock.py.
UV_NAME = r"[a-z0-9]+(?:-[a-z0-9]+)*"
UV_VERSION = r"[A-Za-z0-9][A-Za-z0-9.+!_-]*"
UV_FILE = (r'\{ url = "https://files\.pythonhosted\.org/packages/[A-Za-z0-9._+-]+(?:/[A-Za-z0-9._+-]+)*", '
           r'hash = "sha256:(?P<hash>[0-9a-f]{64})", size = \d+(?:, upload-time = "[0-9TZ:.+-]+")? \}')
UV_EDGE = (r'\{ name = "' + UV_NAME + r'"(?:, extra = \["[A-Za-z0-9._-]+"(?:, "[A-Za-z0-9._-]+")*\])?'
           r'(?:, marker = "[^"\\]*")? \},?')
UV_SHAPES = (
    re.compile(r"revision = \d+"),
    re.compile(r"default-groups = \[\]"),
    re.compile(r"(?:dependencies|wheels|resolution-markers) = \["),
    re.compile(r"\]"),
    re.compile(r"\[\[package\]\]"),
    re.compile(r'source = \{ registry = "https://pypi\.org/simple" \}'),
    re.compile(UV_EDGE),
    re.compile(r'"[^"\\]*",?'),
)
UV_NAME_LINE = re.compile(r'name = "(?P<name>' + UV_NAME + r')"')
UV_VERSION_LINE = re.compile(r'version = "(?P<version>' + UV_VERSION + r')"')
UV_SDIST_LINE = re.compile(r"sdist = " + UV_FILE)
UV_WHEEL_LINE = re.compile(UV_FILE + r",")


def classify_path(path):
    base = os.path.basename(path)
    if base == "uv.lock":
        return "uv-lock"
    if base == "Cargo.lock":
        return "cargo-lock"
    if base == "Cargo.toml":
        return "cargo-manifest"
    if base == "package-lock.json":
        return "npm-lock"
    if base == "package.json":
        return "npm-manifest"
    if path.startswith(".github/workflows/") and path.endswith((".yml", ".yaml")):
        return "workflow"
    if path.startswith(".github/actions/") and base in ("action.yml", "action.yaml"):
        return "workflow"
    if base == "Dockerfile" or base.startswith("Dockerfile.") or base.endswith(".Dockerfile"):
        return "dockerfile"
    if base.startswith("requirements") and base.endswith(".txt"):
        return "pip-requirements"
    return None


# Characters Python's str.splitlines() and pip break a line at and git does not.
# A changed line holding one carries a second line the diff never shows as one:
# pip reads it, YAML reads U+0085 and U+2028 as breaks too, and this parser,
# splitting on newline alone, would have classified only the first half.
LINE_BREAKS = "\r\x0b\x0c\x1c\x1d\x1e\x85\u2028\u2029"
HUNK = re.compile(r"^@@ -\d+(?:,(?P<old>\d+))? \+\d+(?:,(?P<new>\d+))? @@")
# A sentinel between hunks. Context lines are dropped, so without it two added
# lines from different hunks look adjacent.
HUNK_START = ("@", "")
# The first line of each patch in `git format-patch` / `gh pr diff --patch`.
MBOX_FROM = re.compile(r"^From [0-9a-f]{40} ")


def parse(diff):
    """{path: [(sign, text), ...]} for every changed line, in order."""
    return parse_hunks(diff)[0]


def parse_hunks(diff):
    """({path: changed lines}, {path: every hunk line, context included}).

    The first is what every arm reads. The second keeps the context lines for the
    arm that has to know which package a changed line sits under: a diff names a
    package once, in a line that is usually not the one that changed.

    Only inside a hunk, and only from a net diff. This used to read
    `gh pr diff --patch`, one mbox patch per commit, and skip the commit
    messages between them (sysknife#494 was refused when a `---` separator read
    as a removed line). A commit message is text the author writes, though, and
    one can hold a whole forged `diff --git` and hunk: a fake `-evilpkg==0.1`
    turns a new package into an upgrade. No rule for where a message ends is
    safe, since a message may itself hold a `---` line, so mbox input is
    refused and the callers ask for the net diff.

    Inside a hunk the header's line counts decide what a line is, never its
    prefix. A removed file line `-- x` prints as `--- x`, and skipping it as a
    file header hid a removed `--index-url` from the pip arm. The diff is split
    on newline alone, because that is what git wrote it with.
    """
    files, full, path, old, new, header = {}, {}, None, 0, 0, False
    for line in diff.split("\n"):
        if old > 0 or new > 0:
            if line.startswith("\\"):
                continue  # `\ No newline at end of file`
            if line[:1] in (" ", "+", "-"):
                if any(ch in line for ch in LINE_BREAKS):
                    refuse("a changed line holds a line break git does not split on, so it "
                           "carries a line the diff does not show", path, line[1:].strip()[:200])
                if line[:1] != "+":
                    old -= 1
                if line[:1] != "-":
                    new -= 1
                full[path].append((line[:1], line[1:]))
                if line[:1] != " ":
                    files[path].append((line[:1], line[1:]))
                continue
            # A truncated hunk, or the next patch: whatever this is, the hunk ended.
            old = new = 0
        if not header and line[:1] in (" ", "+", "-"):
            # Past the line counts of the last hunk and not in a file header.
            # git never writes a diff line here; a hunk whose header undercounts
            # (or a blank context line written as empty) would otherwise lose
            # every line after it without a word.
            refuse("a line sits outside any hunk, so the diff's line counts do not cover it",
                   path, line[:200])
        if line.startswith("diff --git "):
            # `diff --git a/x b/x`; a rename or copy names two paths, and moving
            # a file into a lockfile's place is not a version bump.
            sides = line[len("diff --git "):].split(" b/", 1)
            path = sides[1] if len(sides) == 2 else None
            if path is None or sides[0] != "a/" + path:
                refuse("the diff renames or copies a file, which is not a version bump", path)
            files.setdefault(path, [])
            full.setdefault(path, [])
            header = True
            continue
        # A header line of the current file. Guarded on a path because a commit
        # message sits outside any file and may say "deleted file" in prose.
        if path is not None and line.startswith("deleted file"):
            refuse("the diff deletes a file, which is not a version bump", path)
        if MBOX_FROM.match(line):
            refuse("the diff is an mbox (`gh pr diff --patch`). Its commit messages are "
                   "author text and can forge a `diff --git` and a hunk, so only the net "
                   "diff is classified")
        match = HUNK.match(line)
        if match and path is not None:
            old = int(match["old"] if match["old"] is not None else 1)
            new = int(match["new"] if match["new"] is not None else 1)
            files[path].append(HUNK_START)
            full[path].append(HUNK_START)
            header = False
    return files, full


def skeleton(text):
    """The line with every quoted literal blanked.

    Two Cargo.toml lines whose skeletons match differ only inside quotes, which
    is what a version bump is. Adding a feature to an array changes a comma,
    outside the quotes, so it does not match and does not pass as a bump.
    """
    return re.sub(r'"[^"]*"', '""', text).strip()


def refuse(reason, path=None, line=None) -> typing.NoReturn:
    out = {"verdict": "refused", "reason": reason}
    if path:
        out["path"] = path
    if line is not None:
        out["line"] = line
    json.dump(out, sys.stdout, indent=2)
    print()
    raise SystemExit(1)


def main():
    # Bytes, decoded strictly: text-mode stdin decodes with the locale, and
    # under the C locale that is surrogateescape, which lets bytes through that
    # no requirements file or lockfile holds.
    try:
        diff = sys.stdin.buffer.read().decode("utf-8")
    except UnicodeDecodeError as err:
        refuse(f"the diff is not UTF-8 ({err.reason} at byte {err.start}), so it was not read")
    files, full = parse_hunks(diff)
    if not files:
        # An empty diff and a diff this parser failed to read look the same from
        # here, and one of them must not be called a dependency bump.
        refuse("the diff named no changed file, so nothing was classified")

    pins, images, packages, kinds, changed_lines = [], [], [], {}, 0
    bumps, brought = [], []
    for path, marked in sorted(files.items()):
        kind = classify_path(path)
        if kind is None:
            refuse(f"{path} is not dependency metadata, so this is not a pure bump", path)
        kinds[path] = kind
        # Only the pip arm reads hunk boundaries; every other arm gets lines.
        lines = [entry for entry in marked if entry != HUNK_START]
        if not lines:
            # A mode change, or a header with no hunk: nothing moved a version.
            refuse(f"the diff names {path} but changes no line of it", path)
        changed_lines += len(lines)

        if kind == "cargo-lock":
            for sign, text in lines:
                body = text.strip()
                if sign == "+" and body.startswith("source = ") and body != CRATES_IO:
                    refuse("a lockfile line points at a source that is not crates.io",
                           path, body)
                # A blank line is the separator between packages. It used to be
                # "" in CARGO_LOCK_OK, and every string starts with "", so this
                # check passed any line at all.
                if body and not body.startswith(CARGO_LOCK_OK) and not body.startswith('"'):
                    refuse("a Cargo.lock line is not package metadata", path, body)

        elif kind == "cargo-manifest":
            added = Counter(skeleton(t) for s, t in lines if s == "+")
            removed = Counter(skeleton(t) for s, t in lines if s == "-")
            if added != removed:
                only = (added - removed) or (removed - added)
                refuse("a manifest line changed outside its version literal",
                       path, next(iter(only)))
            # Same skeleton is not enough: a git URL, a `package =` rename and a
            # path are quoted literals too. Pair the lines skeleton by skeleton
            # and require every literal that moved to read as a version.
            olds, news = {}, {}
            for sign, text in lines:
                (news if sign == "+" else olds).setdefault(skeleton(text), []).append(text)
            for key, new_lines in news.items():
                for before, after in zip(olds.get(key, []), new_lines):
                    for a, b in zip(re.findall(r'"([^"]*)"', before), re.findall(r'"([^"]*)"', after)):
                        if a != b and not CARGO_VERSION.fullmatch(b):
                            refuse("a manifest literal that changed is not a version", path,
                                   f"{a!r} -> {b!r}")

        elif kind in ("npm-lock", "npm-manifest"):
            if kind == "npm-manifest":
                # A manifest bump moves a range: the same dependency names on
                # both sides, each value a semver range. A tarball URL, a
                # `github:` spec, an `npm:` alias and a new `"main"` are all
                # quoted strings in the same place, and none is a range.
                names = {"+": Counter(), "-": Counter()}
                for sign, text in lines:
                    match = NPM_DEP.fullmatch(text.strip())
                    if not match or not NPM_RANGE.fullmatch(match["value"]):
                        refuse("a package.json line is not a dependency set to a version range",
                               path, text.strip()[:200])
                    names[sign][match["name"]] += 1
                if names["+"] != names["-"]:
                    refuse("a package.json line is not a version range bump of a dependency "
                           "the manifest already had", path)
            for sign, text in lines:
                if sign != "+":
                    continue
                body = text.strip()
                for key in NPM_DANGEROUS:
                    if f'"{key}"' in body:
                        refuse(f"the bump adds {key}, so installing it would run code",
                               path, body)
                if body.startswith('"resolved"'):
                    url = body.split('"')[3] if body.count('"') >= 4 else ""
                    # The exact prefix, not urlparse: Node's URL parser reads
                    # `https://evil.example\\@registry.npmjs.org/` as evil.example,
                    # and urlparse reads it as registry.npmjs.org.
                    if not NPM_RESOLVED.fullmatch(url) or urlparse(url).hostname != NPM_REGISTRY:
                        refuse(f"a tarball comes from somewhere other than {NPM_REGISTRY}",
                               path, body)
                if body.startswith('"integrity"'):
                    value = body.split('"')[3] if body.count('"') >= 4 else ""
                    if not value.startswith(("sha512-", "sha1-")):
                        refuse("an integrity field is not a sha512/sha1 digest", path, body)

        elif kind == "dockerfile":
            # Paired by image name rather than line by line: the claim is that
            # the same repository moved to a new digest, so every added FROM has
            # to name an image some removed FROM already named. A bump that
            # repoints the build at another registry is a new place to download
            # from, which is the one thing this whole class may not do.
            added, removed = [], []
            for sign, text in lines:
                if not text.strip().upper().startswith("FROM"):
                    refuse("a Dockerfile line changed that is not a base image pin",
                           path, text.strip())
                match = FROM_PIN.match(text)
                if not match:
                    refuse("a base image is not pinned by digest", path, text.strip())
                (added if sign == "+" else removed).append(match)
            was = {m["image"] for m in removed}
            for match in added:
                if match["image"] not in was:
                    refuse("the base image comes from a different image than the one "
                           "it replaces", path, match.string.strip())
            # Each stage keeps its name and its count: a renamed stage changes
            # which one a later `COPY --from=` reads, and an added FROM is a new
            # stage, which no digest bump writes.
            def stage(m):
                return (m["image"], (m["stage"] or "").lower())
            if Counter(stage(m) for m in added) != Counter(stage(m) for m in removed):
                refuse("a base image stage was renamed, added or dropped, which is not a "
                       "digest bump", path)
            # same_tag: the image kept its tag and only the digest moved.
            # A Dependabot digest bump carries no semver class, and this
            # is the shape `maintainer deps` lets through without one. A set,
            # so a long Dockerfile diff costs linear time.
            old_tags = {(m["image"], m["tag"]) for m in removed}
            for match in added:
                images.append({"image": match["image"], "tag": match["tag"],
                               "digest": match["digest"],
                               "same_tag": (match["image"], match["tag"]) in old_tags})

        elif kind == "pip-requirements":
            # Each added hash belongs to the requirement above it in the same
            # hunk. A hash with no requirement above it changed under a pin the
            # diff does not show, so the version it belongs to is unknown here
            # and nothing could check it against the release it claims to be.
            current, hashed, added, removed = None, False, [], []
            for sign, text in marked:
                if (sign, text) == HUNK_START:
                    current = None
                    continue
                line = pip_line(text)
                if line is None:
                    refuse("a requirements line is not a pinned requirement, a hash or a comment",
                           path, text.strip()[:200])
                # pip splits a requirement line on single spaces and reads
                # everything from the first token starting with `-` as options
                # (req_file.break_args_options), inside quotes or not. The
                # marker's character set holds `-`, `=` and quotes, so
                # `--config-settings=...` would otherwise ride in as a marker.
                if line[0] == "req" and any(tok.startswith("-") for tok in text.split(" ")):
                    refuse("a requirement line carries a pip option after its pin",
                           path, text.strip()[:200])
                hashed = hashed or line[0] == "hash"
                if sign == "-":
                    if line[0] == "req":
                        removed.append(line)
                    continue
                if line[0] == "req":
                    package = {"name": line[1], "version": line[2], "marker": line[3],
                               "continues": line[4], "hashes": []}
                    added.append(package)
                    current = package if line[4] else None
                elif line[0] == "hash":
                    if current is None:
                        refuse("a hash changed without the requirement it belongs to",
                               path, text.strip())
                    current["hashes"].append(line[1])
                    if not line[2]:
                        current = None
                else:
                    current = None

            # A bump moves the version of a package the file already pins, and
            # nothing else: the same names on both sides, the same markers, a
            # higher version. A swap, a removal, a marker flip or a downgrade
            # all keep the grammar and none of them is a bump.
            def norm(name):
                return re.sub(r"[-_.]+", "-", name).lower()
            was, now = {}, {}
            for _, name, version, marker, _ in removed:
                was[norm(name)] = (version, marker)
            # Twice on the added side would let the second pin replace the
            # first here, and the first one's hashes would go unchecked.
            for package in added:
                if norm(package["name"]) in now:
                    refuse(f"the diff adds {package['name']} twice", path, package["name"])
                now[norm(package["name"])] = package
            if set(was) != set(now):
                refuse("the bump adds or removes a package, which is not a version bump",
                       path, ", ".join(sorted(set(was) ^ set(now))))
            if not now:
                refuse(f"no requirement in {path} moved a version", path)
            for key, package in now.items():
                old_version, old_marker = was[key]
                name, version = package["name"], package["version"]
                if package["marker"] != old_marker:
                    refuse(f"the bump changes {name}'s marker, which is not a version bump",
                           path, f"{old_marker!r} -> {package['marker']!r}")
                old_key, new_key = pip_version_key(old_version), pip_version_key(version)
                if old_key is None or new_key is None:
                    refuse(f"cannot order {name} {old_version} and {version}, so this is not "
                           "shown to be an upgrade", path, f"{old_version} -> {version}")
                if new_key <= old_key:
                    refuse(f"{name} moves to a lower version or stays put, which is not an upgrade",
                           path, f"{old_version} -> {version}")
                # Once either side of the diff shows a hash, the file is
                # hash-pinned, and a requirement that arrives without one has
                # given up the check --require-hashes makes.
                if hashed and not package["hashes"]:
                    refuse(f"the bump drops hash pinning for {name}", path, f"{name}=={version}")
                # A pin that continues onto hash lines the diff leaves alone
                # keeps the old release's hashes under the new version.
                if package["continues"] and not package["hashes"]:
                    refuse(f"{name}'s pin moved and no hash moved with it", path,
                           f"{name}=={version}")
                packages.append({"path": path, "name": name, "version": version,
                                 "hashes": package["hashes"]})

        elif kind == "uv-lock":
            # Every changed line is in the grammar, and every added hash belongs to
            # the package whose `name` and `version` lines precede it on the new side
            # of the same hunk. A hash with no package above it in its hunk changed
            # under a package the diff does not show, so nothing could say which
            # release it belongs to.
            was, now, hashes_of = {}, {}, {}
            seen = {" ": None, "-": None, "+": None}  # the package a line of each side is under
            side = {"old": None, "new": None}
            for sign, text in full[path]:
                if (sign, text) == HUNK_START:
                    side["old"] = side["new"] = None
                    continue
                body = text.strip()
                # A blank line is the separator between packages, so an empty body is a line
                # of the grammar. It never starts a package, so it attributes nothing.
                if body and sign != " " and not any(shape.fullmatch(body) for shape in UV_SHAPES) \
                        and not (UV_NAME_LINE.fullmatch(body) or UV_VERSION_LINE.fullmatch(body)
                                 or UV_SDIST_LINE.fullmatch(body) or UV_WHEEL_LINE.fullmatch(body)):
                    refuse("a uv.lock line is outside what a version bump rewrites: a name, a "
                           "version, the PyPI index as source, a dependency edge, or a file "
                           "under files.pythonhosted.org with a sha256", path, body[:200])
                for key, on in (("old", sign != "+"), ("new", sign != "-")):
                    if not on:
                        continue
                    if body == "[[package]]":
                        side[key] = None
                    named = UV_NAME_LINE.fullmatch(body)
                    if named:
                        side[key] = {"name": named["name"], "version": None}
                    versioned = UV_VERSION_LINE.fullmatch(body)
                    if versioned and side[key] is not None:
                        side[key]["version"] = versioned["version"]
                        if sign != " ":
                            # `was` and `now` hold one version per name. A resolution fork
                            # carries two entries of one name, and a second, different
                            # version would overwrite the first, so only the last move
                            # would reach the semver check. Refuse that for a person.
                            table = was if key == "old" else now
                            held = table.get(side[key]["name"])
                            if held is not None and held != versioned["version"]:
                                refuse(f"{side[key]['name']} has two versions on one side of the "
                                       "lock (a resolution fork), so each move cannot be "
                                       "checked against the semver policy", path,
                                       f"{side[key]['name']} {held} and {versioned['version']}")
                            table[side[key]["name"]] = versioned["version"]
                if sign == "+":
                    file_line = UV_SDIST_LINE.fullmatch(body) or UV_WHEEL_LINE.fullmatch(body)
                    if file_line:
                        owner = side["new"]
                        if owner is None or owner["version"] is None:
                            refuse("an added hash has no package above it in its hunk, so the "
                                   "release it belongs to is not shown", path, body[:200])
                        hashes_of.setdefault((owner["name"], owner["version"]), []).append(
                            file_line["hash"])
            for (name, version), digests in sorted(hashes_of.items()):
                packages.append({"path": path, "name": name, "version": version, "hashes": digests})
            for name, version in sorted(now.items()):
                if name in was and was[name] != version:
                    bumps.append({"path": path, "name": name, "old": was[name], "new": version})
                elif name not in was:
                    brought.append({"path": path, "name": name, "version": version})

        elif kind == "workflow":
            for sign, text in lines:
                match = PIN.match(text)
                if not match:
                    refuse("a workflow line changed that is not an action pin", path,
                           text.strip())
                if sign == "+":
                    action = match["action"]
                    if len(action.split("/")) < 2 or not _plain_path(action, ACTION_SEGMENT):
                        refuse("an action path is not plain owner/repo[/dir] segments, and the gate "
                               "would put it in a GitHub API path", path, text.strip())
                    if not _plain_path(match["tag"], REF_SEGMENT):
                        refuse("a pin comment is not a plain tag or branch name: GitHub normalises "
                               "`..`, `/` and escapes in the API path the gate would ask, so it could "
                               "resolve to a ref that is not a tag", path, text.strip())
                    pins.append({"action": match["action"], "sha": match["sha"],
                                 "tag": match["tag"], "branch": bool(match["branch"])})
            # A pin bump moves an action to a new commit. The same actions on
            # both sides, as many times: a pin repointed at another owner's
            # action, or a new `uses:` step, passed before, and verify-deps only
            # asks whether the tag in the comment exists in that action's repo.
            # After every line passed its own checks, so their reasons win.
            moved = {"+": Counter(), "-": Counter()}
            for sign, text in lines:
                match = PIN.match(text)
                if match:
                    moved[sign][match["action"].lower()] += 1
            if moved["+"] != moved["-"]:
                refuse("a pin names an action that is not the action it replaces", path,
                       ", ".join(sorted(set(moved["+"]) ^ set(moved["-"]))) or "a step was added or removed")

    json.dump({
        "verdict": "dependency-bump",
        "files": kinds,
        "changed_lines": changed_lines,
        # The caller verifies these against GitHub: a comment naming a tag the
        # SHA is not on is the whole reason to pin by SHA in the first place.
        "pins": pins,
        # And these against the registry, for the same reason: a digest that is
        # not the one its tag resolves to is a pin whose comment is false.
        "images": images,
        # And these against PyPI: a hash that is not one of the files the
        # release publishes pins bytes the version number does not name.
        "pip": packages,
        # A uv.lock version that moved, with the one it replaced, and a package it
        # brought. `maintainer deps` reads the semver class from the first, which
        # Dependabot leaves out of the commit message for an indirect dependency.
        "bumps": bumps,
        "added": brought,
    }, sys.stdout, indent=2)
    print()


if __name__ == "__main__":
    main()
