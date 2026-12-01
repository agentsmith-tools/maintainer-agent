#!/usr/bin/env python3
"""The expected answers of the Rust approve-runs glob matcher, generated from the bash verb.

  python3 approve_fixtures.py            write fixtures/approve_globs.json
  python3 approve_fixtures.py --check    regenerate in memory and fail when the file differs

The programs are not copied: they are cut out of bin/maintainer-merge (APPROVE_PY_PRELUDE,
APPROVE_PY_FILES) and run, so a change to the bash matcher changes what this script generates
and the Rust table test goes red until the fixture is regenerated and the Rust matcher agrees.
Each (glob, path) answer comes from running the embedded program on one file with `want=1`:
exit 3 is "denied", exit 0 is "allowed". The `normpath` and `esc` tables come from the same
prelude and from the standard library.
"""

import io
import json
import posixpath
import random
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent.parent
BASH = ROOT / "bin" / "maintainer-merge"
OUT = HERE / "fixtures" / "approve_globs.json"


def program(name):
    text = BASH.read_text()
    found = re.findall(r"^" + name + r"='\n(.*?\n)'$", text, re.S | re.M)
    if len(found) != 1:
        sys.exit("approve_fixtures: %s occurs %d times in bin/maintainer-merge, want 1" % (name, len(found)))
    return found[0]


PRELUDE = program("APPROVE_PY_PRELUDE")
FILES = program("APPROVE_PY_FILES")

GLOBS = [
    ".github/**", "**/.github/**", "**/build.rs", ".cargo/**", "**/Cargo.toml", "**/Cargo.lock",
    "**/package.json", "**/package-lock.json", "scripts/**", "docs/**", "*.rs", "a?c", "docs/*/x",
    "**", "**/", "/**", "a/**/b", "src/**/*.rs", "?", "*", "a*b**c", "**/**", "ab/**", "a/b",
    "Cargo.toml", ".GitHub/**", "x.*", "a**", "**b", "a/**b", "a/*/**",
]

PATHS = [
    ".github/workflows/ci.yml", ".GitHub/workflows/ci.yml", "./.github/workflows/ci.yml",
    "a/../.github/x", "crates/x/.github/y", "crates/x/.GitHub/workflows/ci.yml", ".github/",
    ".github", ".github//x", "//.github/x", "/.github/x", "a//.github/x", "x/.github", "x/.github/",
    "docs/a.md", "docs/github/readme.md", "src/not.github/x", ".githubx/file", "x.github/y",
    "a.github/workflows/z", "foo/.githubx", ".cargo/config.toml", "Cargo.toml", "crates/x/Cargo.toml",
    "CARGO.TOML", "crates/x/cargo.LOCK", "package.json", "packages/setup/package.json",
    "package-lock.json", "build.rs", "crates/x/build.rs", "xbuild.rs", "scripts/check.sh",
    "tests/e2e/a.rs", "a/b", "a/b/", "a//b", "./a/b", "a/./b", "a/c/../b", "../a/b", "../.github/x",
    "../../.github/x", "a/../../.github/x", "/a/b", "a/b/c", "abc", "a.c", "a/c", "a", "ab/x", "ab",
    "a/x/b", "a/b/b", "src/lib.rs", "src/a/b/lib.rs", "lib.rs", "x.y", "x.", "aXc", "a\nc", "a?c",
    "a*c", "docs/z/x", "docs/z/y/x", "İ", "İ", "Ä/x", "ä/x", "docs/Ä",
    "café/Cargo.toml", ".github/x", ".github​/x", "a b/c", "a\\b", ".github\\x",
    "퟿/x", "\U0001f600/Cargo.toml", ".", "..", "./", "../", "a/..", "a/../", "a/../b", ".//.github/x",
]


def random_paths(n, seed):
    rnd = random.Random(seed)
    pieces = ["a", "b", "c", ".github", ".GitHub", ".", "..", "/", "//", "x.rs", "Cargo.toml", "ab", "A"]
    out = []
    for _ in range(n):
        out.append("".join(rnd.choice(pieces) for _ in range(rnd.randint(1, 6))))
    return out


def run(globs, path, want=1):
    """The embedded program, executed in this process: argv, stdin and exit status are its own."""
    items = json.dumps([{"filename": path, "status": "modified"}])
    old = sys.argv, sys.stdin, sys.stdout
    sys.argv = ["-c", str(want)] + globs
    sys.stdin = io.StringIO(items)
    sys.stdout = io.StringIO()
    rc = 0
    try:
        exec(compile(PRELUDE + FILES, "approve-files", "exec"), {"__name__": "approve"})
    except SystemExit as e:
        rc = e.code or 0
    finally:
        out = sys.stdout.getvalue()
        sys.argv, sys.stdin, sys.stdout = old
    return rc, out


def esc_of(s, n):
    scope = {}
    exec(compile(PRELUDE, "approve-prelude", "exec"), scope)
    return scope["esc"](s, n)


def build():
    paths = sorted(set(PATHS + random_paths(400, 316)))
    # a path the verb cannot hold in a file entry at all (empty) is not a case
    paths = [p for p in paths if p]
    denied = {}
    for g in GLOBS:
        hits = []
        for i, path in enumerate(paths):
            rc, out = run([g], path)
            if rc not in (0, 3):
                sys.exit("approve_fixtures: exit %d for glob %r path %r: %s" % (rc, g, path, out))
            if rc == 3:
                hits.append(i)
        denied[g] = hits
    # what the first refused path of a three-file list prints, for the escaper and the choice of glob
    firsts = []
    for path in paths[:60]:
        rc, out = run([".github/**", "**/.github/**", "**/Cargo.toml"], path)
        firsts.append({"path": path, "exit": rc, "out": out})
    esc_inputs = ["abc", "a\nb", "a\\b", "\x7f", "é", "Ā", "\U0001f600", "x" * 200, "\t", "~", " "]
    esc = []
    for s in esc_inputs:
        for n in (120, 30, 5):
            esc.append({"in": s, "n": n, "out": esc_of(s, n)})
    normpath = {p: posixpath.normpath(p) for p in paths}
    return {
        "globs": GLOBS, "paths": paths, "denied": denied, "firsts": firsts, "esc": esc, "normpath": normpath,
    }


def main():
    text = json.dumps(build(), indent=0, sort_keys=False, ensure_ascii=True) + "\n"
    if "--check" in sys.argv[1:]:
        have = OUT.read_text() if OUT.exists() else ""
        if have != text:
            print("approve_fixtures: %s is stale; run approve_fixtures.py to regenerate it" % OUT)
            return 1
        print("approve_fixtures: %s matches bin/maintainer-merge (%d globs, %d paths)" % (OUT.name, len(GLOBS), len(json.loads(text)["paths"])))
        return 0
    OUT.parent.mkdir(exist_ok=True)
    OUT.write_text(text)
    print("approve_fixtures: wrote %s" % OUT)
    return 0


if __name__ == "__main__":
    sys.exit(main())
