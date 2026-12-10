#!/usr/bin/env python3
"""Compare two whole uv.lock files the way uv reads them.

Why this exists. A diff of uv.lock shows three lines of context, and the lock
says which package a hash belongs to only in lines the diff leaves out. The
classifier attributes added hashes by the `name` line above them in the same
hunk, which is a reading of the diff. This script is the other reading: it
parses the file at the merge base and at the head as TOML, and verify-deps needs
both to say the same thing before it writes a receipt.

    verify_uv_lock.py <base file> <head file>

Prints JSON: every package whose version moved or that is new, with the hashes of
its release and the version it replaced (null for a new package). Exits 1 with a
reason on stderr when either file holds anything outside the allowlist or the
change is anything but versions moving up.

What a bump may do, and nothing else:

  - change `revision` upwards and `resolution-markers`, the two settings uv
    rewrites when its own version moves;
  - move a registry package to a higher version, with the hashes of the files
    that version publishes;
  - add a registry package some other package in the lock depends on;
  - drop packages, drop files from a package, and rewrite dependency edges and
    their markers, none of which adds anything to download.

Everything that can name a place to download from is checked: a `source` must be
the PyPI index (or the same local source the base had), a `url` must sit under
https://files.pythonhosted.org/packages/ with plain characters, a `hash` must be
sha256, and a package that keeps its version may not gain a hash. Whether each
hash really is a file of the release is the next check, `verify_pypi_release.py`.
"""

import json
import re
import sys
import typing

try:
    import tomllib
except ImportError:  # Python before 3.11
    tomllib = None

INDEX = "https://pypi.org/simple"
HOST = "https://files.pythonhosted.org/packages/"
SHA256 = re.compile(r"sha256:([0-9a-f]{64})")
# uv writes names normalised: lower case, `-` for any run of separators.
NAME = re.compile(r"[a-z0-9]+(?:-[a-z0-9]+)*")
VERSION = re.compile(r"[A-Za-z0-9][A-Za-z0-9.+!_-]*")
# What may follow the host in a URL: path segments of plain characters. A `..`
# is refused on its own below, because every segment of it is made of `.`.
URL_TAIL = re.compile(r"[A-Za-z0-9._+-]+(?:/[A-Za-z0-9._+-]+)*")
MAX_BYTES = 8 * 1024 * 1024
# Keys that name where something comes from. They may sit in a package's
# `source` and nowhere else.
SOURCE_KEYS = ("registry", "git", "path", "directory", "editable", "virtual", "url")


def die(reason) -> typing.NoReturn:
    print(f"verify_uv_lock: {reason}", file=sys.stderr)
    raise SystemExit(1)


def load(path, label):
    if tomllib is None:
        die("this check needs Python 3.11 or newer (tomllib), so no lock was read")
    with open(path, "rb") as handle:
        raw = handle.read(MAX_BYTES + 1)
    if len(raw) > MAX_BYTES:
        die(f"the {label} file is longer than {MAX_BYTES} bytes, so it was not read")
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as err:
        die(f"the {label} file is not UTF-8 ({err.reason} at byte {err.start})")
    try:
        return tomllib.loads(text)
    except tomllib.TOMLDecodeError as err:
        die(f"the {label} file is not valid TOML: {err}")


def version_key(version):
    """A sortable key for a plain dotted release, or None."""
    parts = version.split(".")
    return tuple(int(p) for p in parts) if all(p.isdigit() for p in parts) else None


def check_hash(value, where):
    match = SHA256.fullmatch(value) if isinstance(value, str) else None
    if not match:
        die(f"{where} has a hash that is not sha256:<64 hex digits>: {str(value)[:80]!r}")
    return match.group(1)


def check_url(value, where):
    if not (isinstance(value, str) and value.startswith(HOST) and URL_TAIL.fullmatch(value[len(HOST):])
            and ".." not in value.split("/")):
        die(f"{where} has a url that is not a plain path under {HOST}: {str(value)[:120]!r}")


def release_hashes(entry, where):
    """Every sha256 the package's sdist and wheels name, URLs and hashes checked."""
    found = []
    files = []
    if "sdist" in entry:
        files.append(entry["sdist"])
    files += entry.get("wheels", [])
    for item in files:
        if not isinstance(item, dict):
            die(f"{where} lists a file that is not a table")
        check_url(item.get("url"), where)
        found.append(check_hash(item.get("hash"), where))
    return found


def walk_for_sources(node, where, in_source=False, top=True):
    """No download-naming key outside a package's `source`, anywhere in the entry.

    `metadata` is skipped: it holds the project's own requirements (a `git` or
    `directory` requirement is written there), and only a local package has one,
    which main() requires to be unchanged from the base.
    """
    if isinstance(node, dict):
        for key, value in node.items():
            if top and key == "metadata":
                continue
            if key in SOURCE_KEYS and not in_source and key != "url":
                die(f"{where} has `{key}` outside its source")
            walk_for_sources(value, where, in_source or key == "source", top=False)
    elif isinstance(node, list):
        for item in node:
            walk_for_sources(item, where, in_source, top=False)


def edge_names(entry):
    """Every package name an entry says it depends on, in any group."""
    names = set()

    def take(items):
        for item in items:
            if isinstance(item, dict) and isinstance(item.get("name"), str):
                names.add(item["name"])
    take(entry.get("dependencies", []))
    for group in ("optional-dependencies", "dev-dependencies"):
        for items in (entry.get(group) or {}).values():
            take(items)
    meta = entry.get("metadata") or {}
    take(meta.get("requires-dist", []))
    for items in (meta.get("requires-dev") or {}).values():
        take(items)
    return names


def packages_of(doc, label):
    packages = doc.get("package")
    if not isinstance(packages, list) or not packages:
        die(f"the {label} file lists no package")
    by_name = {}
    for entry in packages:
        if not isinstance(entry, dict):
            die(f"the {label} file has a package that is not a table")
        name, version = entry.get("name"), entry.get("version")
        if not (isinstance(name, str) and NAME.fullmatch(name)):
            die(f"the {label} file has a package whose name is not a plain normalised name: {str(name)[:60]!r}")
        if not (isinstance(version, str) and VERSION.fullmatch(version)):
            die(f"{name} in the {label} file has a version that is not plain: {str(version)[:60]!r}")
        source = entry.get("source")
        if not isinstance(source, dict):
            die(f"{name} in the {label} file has no source table")
        walk_for_sources(entry, f"{name} {version}")
        by_name.setdefault(name, []).append(entry)
    return by_name


def main():
    if len(sys.argv) != 3:
        die("usage: verify_uv_lock.py <base file> <head file>")
    base_doc, head_doc = load(sys.argv[1], "base"), load(sys.argv[2], "head")

    for key in sorted((set(base_doc) | set(head_doc)) - {"package", "revision", "resolution-markers"}):
        if base_doc.get(key) != head_doc.get(key):
            die(f"the top-level setting `{key}` changed, which is not a version bump")
    old_rev, new_rev = base_doc.get("revision"), head_doc.get("revision")
    if not (isinstance(old_rev, int) and isinstance(new_rev, int)) or new_rev < old_rev:
        die(f"the lock `revision` goes from {old_rev!r} to {new_rev!r}; it may only stay or go up")
    markers = head_doc.get("resolution-markers", [])
    if not (isinstance(markers, list) and all(isinstance(m, str) for m in markers)):
        die("`resolution-markers` is not a list of strings")

    base, head = packages_of(base_doc, "base"), packages_of(head_doc, "head")
    reachable = set()
    for entries in head.values():
        for entry in entries:
            reachable |= edge_names(entry)

    changed = []
    for name in sorted(head):
        new_entries = sorted(head[name], key=lambda e: (version_key(e["version"]) or (), e["version"]))
        old_entries = sorted(base.get(name, []), key=lambda e: (version_key(e["version"]) or (), e["version"]))
        if old_entries and len(old_entries) != len(new_entries):
            die(f"{name} has {len(old_entries)} entries in the base and {len(new_entries)} in the head, "
                "which is not a version bump")
        for i, entry in enumerate(new_entries):
            version, source = entry["version"], entry["source"]
            where = f"{name} {version}"
            old = old_entries[i] if old_entries else None
            registry = source == {"registry": INDEX}
            if not registry and (old is None or old["source"] != source or old["version"] != version):
                die(f"{where} comes from a source that is not the PyPI index ({json.dumps(source)[:100]}) "
                    "and was not already the same local source")
            if not registry:
                # A local package (the project itself). Its metadata is the project's own
                # pyproject, so anything but the dependency edges moving is somebody editing it.
                for key in ("version", "source", "metadata", "sdist", "wheels"):
                    if old.get(key) != entry.get(key):
                        die(f"{where}: the local package {name} changed its {key}, which is not a version bump")
                continue
            hashes = release_hashes(entry, where)
            if old is None or old["version"] != version:
                if old is not None:
                    a, b = version_key(old["version"]), version_key(version)
                    if a is None or b is None:
                        die(f"cannot order {name} {old['version']} and {version}, so this is not shown to be an upgrade")
                    if b <= a:
                        die(f"{name} moves to a lower version or stays put ({old['version']} -> {version}), "
                            "which is not an upgrade")
                elif name not in reachable:
                    die(f"{where} is new and no package in the lock depends on it")
                if not hashes:
                    die(f"{where} has no sdist or wheel hash, so nothing pins the release")
                changed.append({"name": name, "version": version, "old": old["version"] if old else None,
                                "hashes": sorted(set(hashes))})
            else:
                gained = set(hashes) - set(release_hashes(old, where))
                if gained:
                    die(f"{where} keeps its version and gains {len(gained)} hash(es), which is not a bump")
    if not changed:
        die("no package moved a version or arrived, so there is no bump to verify")
    json.dump({"changed": changed}, sys.stdout, indent=2)
    print()


if __name__ == "__main__":
    main()
