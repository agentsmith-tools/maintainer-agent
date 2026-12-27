#!/usr/bin/env python3
"""The decisions of .github/workflows/release.yml, kept where a test can run them.

    release.py plan                 check the request and print mode, tag and commit
    release.py notes TAG COMMIT     print the CHANGELOG section for TAG, as CHANGELOG.md reads at COMMIT
    release.py tag TAG COMMIT       create the annotated tag and push it
    release.py publish TAG FILE     create the GitHub release, or replace the notes of the one that exists

`plan` reads the request from the environment (EVENT, REF, REF_NAME, VERSION, SHA, TAG), because three of
those are text a person typed and none may reach a shell as code. A refusal is one `::error::` line on
stderr and exit 1. Nothing here forces a ref, so a tag that exists is never moved.
"""
from __future__ import annotations

import os
import re
import subprocess
import sys

_VERSION = re.compile(r"v?((?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*))")
_SHA = re.compile(r"[0-9a-f]{40}")
_TAGGER = ("-c", "user.name=github-actions[bot]",
           "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com")


class Refused(Exception):
    pass


def _run(*argv: str, check: bool = True) -> subprocess.CompletedProcess:
    p = subprocess.run(argv, capture_output=True, text=True)
    if check and p.returncode:
        raise Refused(f"`{' '.join(argv[:3])}` failed: {p.stderr.strip()}")
    return p


def _sections(commit: str) -> list[tuple[str, str]]:
    """The `## [name]` sections of CHANGELOG.md at `commit`, newest first as the file has them."""
    text = _run("git", "show", f"{commit}:CHANGELOG.md").stdout
    return re.findall(r"^## \[([^\]]*)\][^\n]*\n(.*?)(?=^## \[|\Z)", text, re.S | re.M)


def notes(tag: str, commit: str) -> str:
    version = tag.removeprefix("v")
    body = next((b for name, b in _sections(commit) if name == version), "").strip()
    if not body:
        raise Refused(f"CHANGELOG.md has no notes for {version!r}; refusing to invent release notes")
    return body


def _on_origin(tag: str) -> tuple[str, bool] | None:
    """The commit `tag` names on origin and whether it is annotated, or None when origin has no such tag."""
    ref, peeled = f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"
    out = _run("git", "ls-remote", "origin", ref, peeled).stdout
    refs = {name: sha for sha, name in (line.split("\t") for line in out.splitlines())}
    if ref not in refs:
        return None
    return refs.get(peeled, refs[ref]), peeled in refs


def _moved(tag: str, there: str, wanted: str) -> Refused:
    return Refused(f"the tag {tag} already names {there}, not {wanted}; a tag is never moved")


def _existing(mode: str, tag: str) -> dict[str, str]:
    # show-ref takes the exact name only, so `v1.0.0~1` is not read as a revision.
    if _run("git", "show-ref", "--verify", "--quiet", f"refs/tags/{tag}", check=False).returncode:
        raise Refused(f"there is no tag {tag!r}")
    return {"mode": mode, "tag": tag,
            "commit": _run("git", "rev-parse", f"refs/tags/{tag}^{{commit}}").stdout.strip()}


def plan(env) -> dict[str, str]:
    if env.get("EVENT") == "push":
        return _existing("push", env.get("REF_NAME", ""))
    version, sha, tag = (env.get(k, "").strip() for k in ("VERSION", "SHA", "TAG"))
    if tag:
        if version or sha:
            raise Refused("give `tag` alone, or `version` and `sha`")
        return _existing("tag", tag)
    if not (version and sha):
        raise Refused("give `version` and `sha` for a new release, or `tag` to publish one again")
    if env.get("REF") != "refs/heads/main":
        raise Refused("a new release is cut from main: choose main under `Use workflow from`")

    m = _VERSION.fullmatch(version)
    if not m:
        raise Refused(f"`version` is {version!r}, not X.Y.Z")
    version, tag, sha = m[1], f"v{m[1]}", sha.lower()
    if not _SHA.fullmatch(sha):
        raise Refused(f"`sha` is {sha!r}, not a full 40-character commit SHA")
    if _run("git", "cat-file", "-t", sha, check=False).stdout.strip() != "commit":
        raise Refused(f"{sha} is not a commit in this repository")
    # First parent: the commits main itself has been at, not the ones a merge brought along.
    if sha not in _run("git", "rev-list", "--first-parent", "refs/remotes/origin/main").stdout.split():
        raise Refused(f"{sha} is not on main")

    sections = _sections(sha)
    newest = next((name for name, _ in sections if name != "Unreleased"), "none")
    if newest != version:
        raise Refused(f"the newest version in CHANGELOG.md at {sha} is {newest!r}, not {version!r}")
    if any(body.strip() for name, body in sections if name == "Unreleased"):
        raise Refused(f"CHANGELOG.md at {sha} has entries under [Unreleased], so the tag would hold changes "
                      "its notes do not name")
    notes(tag, sha)

    there = _on_origin(tag)
    if there and there[0] != sha:
        raise _moved(tag, there[0], sha)
    return {"mode": "new", "tag": tag, "commit": sha}


def make_tag(tag: str, commit: str) -> None:
    there = _on_origin(tag)
    if there:
        if there[0] != commit:
            raise _moved(tag, there[0], commit)
        kind = "annotated" if there[1] else "lightweight, made by hand, and left as it is"
        print(f"{tag} already names {commit} ({kind})")
        return
    _run("git", *_TAGGER, "tag", "-a", "--no-sign", "-m", tag, tag, commit)
    pushed = _run("git", "push", "origin", f"refs/tags/{tag}", check=False)
    if pushed.returncode:
        raise Refused(
            f"origin refused the tag {tag}:\n{pushed.stderr.strip()}\n"
            "If that names a workflow file: GitHub does not let the workflow token tag a commit whose workflow "
            f"files are out of date. Create the release by hand with {commit} as its target, then run this "
            "again with the same version and sha. It keeps that tag and writes the CHANGELOG notes.")
    print(f"pushed the annotated tag {tag} at {commit}")


def _draft_state(tag: str) -> str | None:
    """'true' or 'false' for the release of `tag`, None when there is no release."""
    p = _run("gh", "release", "view", tag, "--json", "isDraft", "--jq", ".isDraft", check=False)
    return p.stdout.strip() if p.returncode == 0 else None


def publish(tag: str, notes_file: str) -> None:
    draft = _draft_state(tag)
    if draft is None:
        made = _run("gh", "release", "create", tag, "--title", tag, "--notes-file", notes_file,
                    "--verify-tag", check=False)
        if made.returncode == 0:
            print(made.stdout.strip())
            return
        # A release made while this run was on its way here: `tag_name already exists` (#297).
        draft = _draft_state(tag)
        if draft is None:
            raise Refused(f"`gh release create` failed: {made.stderr.strip()}")
    _run("gh", "release", "edit", tag, "--notes-file", notes_file, *(["--draft=false"] if draft == "true" else []))
    print(f"a release for {tag} already existed; replaced its notes with the CHANGELOG section")


def main(argv: list[str]) -> int:
    command, rest = (argv[0], argv[1:]) if argv else ("", [])
    try:
        if command == "plan" and not rest:
            chosen = plan(os.environ)
            print(f"release: {chosen['mode']} {chosen['tag']} at {chosen['commit']}", file=sys.stderr)
            print("\n".join(f"{k}={v}" for k, v in chosen.items()))
        elif command == "notes" and len(rest) == 2:
            print(notes(*rest))
        elif command == "tag" and len(rest) == 2:
            make_tag(*rest)
        elif command == "publish" and len(rest) == 2:
            publish(*rest)
        else:
            print(__doc__, file=sys.stderr)
            return 2
    except Refused as e:
        # One annotation: a newline would end the command and start a line the runner reads on its own.
        said = str(e).replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
        print(f"::error::release: {said}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
