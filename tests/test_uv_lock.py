#!/usr/bin/env python3
"""A Dependabot bump of a uv.lock: the whole-file check and the diff classifier.

Dependabot's uv ecosystem rewrites `uv.lock`. Before this arm existed the
classifier refused the file ("uv.lock is not dependency metadata"), so every such
pull request waited for a person: mojo-dllm#326 sat for days. The class has a
provable claim like the other lockfiles: every package is hashed, every hash is a
file PyPI publishes for that version, and nothing in the file points anywhere but
files.pythonhosted.org.

Two programs carry the claim, and these tests drive both on the same fixtures:

  scripts/verify_uv_lock.py <base> <head>
      reads the two whole files with a TOML parser and lists every package whose
      version moved or that is new, with the hashes of its release;
  scripts/classify_dependency_bump.py
      reads the net diff, refuses any changed line outside a short grammar, and
      attributes every added hash to the package whose `name` line precedes it
      in the same hunk (the diff drops the lines that would say otherwise).

Run: python3 -B tests/test_uv_lock.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and
this checkout otherwise.
"""
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = (Path(os.environ["MX_TREE"]).resolve() if os.environ.get("MX_TREE")
        else Path(__file__).resolve().parent.parent)
VERIFY = ROOT / "scripts" / "verify_uv_lock.py"
CLASSIFY = ROOT / "scripts" / "classify_dependency_bump.py"
GIT_ID = ["-c", "user.name=test", "-c", "user.email=test@example.invalid"]
HOST = "https://files.pythonhosted.org/packages"
INDEX = "https://pypi.org/simple"


def sha(*parts) -> str:
    return hashlib.sha256("|".join(parts).encode()).hexdigest()


def release_files(name, version, wheels=("py3-none-any",), sdist=True):
    """(url, hash) of every file a release publishes, in the order uv writes them."""
    out = []
    stem = name.replace("-", "_")
    if sdist:
        out.append(("sdist", f"{HOST}/aa/bb/{sha(name, version, 'dir')[:60]}/{name}-{version}.tar.gz",
                    sha(name, version, "sdist")))
    for tag in wheels:
        out.append(("wheel", f"{HOST}/cc/dd/{sha(name, version, tag, 'dir')[:60]}/{stem}-{version}-{tag}.whl",
                    sha(name, version, tag)))
    return out


def render(packages, revision=3, requires_python=">=3.12", markers=("platform_machine == 'x86_64'",)):
    """A uv.lock. Each package is a dict: name, version, source, deps, files, extra."""
    lines = ["version = 1", f"revision = {revision}", f'requires-python = "{requires_python}"',
             "resolution-markers = ["]
    lines += [f'    "{m}",' for m in markers] + ["]", ""]
    for p in packages:
        source = p.get("source", f'{{ registry = "{INDEX}" }}')
        lines += ["[[package]]", f'name = "{p["name"]}"', f'version = "{p["version"]}"', f"source = {source}"]
        if p.get("default_groups") is not None:
            lines.append("default-groups = []")
        if p.get("deps"):
            lines.append("dependencies = [")
            lines += [f"    {d}," for d in p["deps"]]
            lines.append("]")
        wheels = []
        for kind, url, digest in p.get("files", []):
            entry = f'{{ url = "{url}", hash = "sha256:{digest}", size = 10, upload-time = "2026-01-01T00:00:00Z" }}'
            if kind == "sdist":
                lines.append(f"sdist = {entry}")
            else:
                wheels.append(entry)
        if wheels:
            lines.append("wheels = [")
            lines += [f"    {w}," for w in wheels]
            lines.append("]")
        lines += p.get("extra", [])
        lines.append("")
    return "\n".join(lines)


def dep(name, marker=None):
    return f'{{ name = "{name}", marker = "{marker}" }}' if marker else f'{{ name = "{name}" }}'


X86 = "platform_machine == 'x86_64' and sys_platform == 'linux'"
ROOT_META = ['', '[package.metadata]', 'requires-dist = [', '    { name = "filelock", specifier = ">=4" },', ']']


def root_pkg(deps, **kw):
    return {"name": "proj", "version": "0.1.0", "source": '{ virtual = "." }', "deps": deps,
            "extra": ROOT_META, **kw}


def base_packages():
    return [
        {"name": "anyio", "version": "4.1.0", "deps": [dep("idna", X86)],
         "files": release_files("anyio", "4.1.0", ("py3-none-any", "py3-none-manylinux_2_17_armv7l"))},
        {"name": "filelock", "version": "4.2.4", "files": release_files("filelock", "4.2.4")},
        {"name": "idna", "version": "3.7", "files": release_files("idna", "3.7")},
        root_pkg([dep("anyio", X86), dep("filelock", X86)]),
    ]


def head_packages():
    """The bump Dependabot's newer uv writes: filelock moves and brings a new package, a wheel
    is pruned, markers drop out of dependency entries, the root gains default-groups."""
    return [
        {"name": "anyio", "version": "4.1.0", "deps": [dep("idna")],
         "files": release_files("anyio", "4.1.0", ("py3-none-any",))},
        {"name": "filelock", "version": "4.3.0", "deps": [dep("newdep")],
         "files": release_files("filelock", "4.3.0")},
        {"name": "idna", "version": "3.7", "files": release_files("idna", "3.7")},
        {"name": "newdep", "version": "1.0", "files": release_files("newdep", "1.0", sdist=False)},
        root_pkg([dep("anyio"), dep("filelock")], default_groups=[]),
    ]


def net_diff(work: Path, base: str, head: str, name="uv.lock") -> str:
    """The net diff git writes for base -> head, as the gate reads it."""
    repo = work / "repo"
    repo.mkdir(exist_ok=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_SYSTEM="/dev/null")

    def git(*a):
        return subprocess.run(["git", *GIT_ID, *a], cwd=repo, env=env, check=True,
                              capture_output=True, text=True).stdout
    if not (repo / ".git").exists():
        git("init", "-q", "-b", "main")
    (repo / name).write_text(base)
    git("add", ".")
    git("commit", "-q", "--allow-empty", "-m", "base")
    (repo / name).write_text(head)
    return git("diff", "HEAD")


def write_fixtures(dest: Path) -> None:
    """The files the shell suites build their cases from, written under `dest`:

    uv-base.lock, uv-head.lock, uv.patch       filelock 4.2.4 -> 4.3.0, a new package, a pruned wheel
    uv-major.patch                             the same with filelock 4.2.4 -> 5.0.0
    uv-two.patch                               filelock and anyio both move (the commit names one)
    uv-under.patch                             typing-extensions 4.0.0 -> 4.1.0 alone (the commit says typing_extensions)
    uv-head-extra-hash.lock                    the head with a hash the diff does not show
    uv-head-git-source.lock                    the head with filelock taken from a git source
    """
    dest.mkdir(parents=True, exist_ok=True)
    base, head = render(base_packages()), render(head_packages(), revision=5)
    work = Path(tempfile.mkdtemp(prefix="uvfix-", dir=dest))
    try:
        (dest / "uv-base.lock").write_text(base)
        (dest / "uv-head.lock").write_text(head)
        (dest / "uv.patch").write_text(net_diff(work, base, head))
        major = head_packages()
        major[1]["version"], major[1]["files"] = "5.0.0", release_files("filelock", "5.0.0")
        (dest / "uv-major.patch").write_text(net_diff(work, base, render(major, revision=5)))
        two = head_packages()
        two[0]["version"], two[0]["files"] = "4.2.0", release_files("anyio", "4.2.0", ("py3-none-any",))
        (dest / "uv-two.patch").write_text(net_diff(work, base, render(two, revision=5)))
        te_base = [{"name": "typing-extensions", "version": "4.0.0", "files": release_files("typing-extensions", "4.0.0")}]
        te_head = [{"name": "typing-extensions", "version": "4.1.0", "files": release_files("typing-extensions", "4.1.0")}]
        (dest / "uv-under.patch").write_text(net_diff(work, render(te_base), render(te_head, revision=5)))
        extra = head_packages()
        extra[1]["files"] = release_files("filelock", "4.3.0", ("py3-none-any", "py3-none-win_amd64"))
        (dest / "uv-head-extra-hash.lock").write_text(render(extra, revision=5))
        git = head_packages()
        git[1]["source"] = '{ git = "https://example.invalid/filelock?rev=abc" }'
        (dest / "uv-head-git-source.lock").write_text(render(git, revision=5))
    finally:
        import shutil
        shutil.rmtree(work, ignore_errors=True)


class Case(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.addCleanup(self.tmp.cleanup)

    def verify(self, base: str, head: str):
        (self.dir / "base").write_text(base)
        (self.dir / "head").write_text(head)
        p = subprocess.run([sys.executable, "-I", str(VERIFY), str(self.dir / "base"), str(self.dir / "head")],
                           capture_output=True, text=True, timeout=30)
        return p.returncode, p.stdout, p.stderr

    def refused(self, base, head, text):
        rc, out, err = self.verify(base, head)
        self.assertEqual(rc, 1, f"want a refusal, got rc={rc}: {out[:200]}")
        self.assertIn(text, err)

    def diff(self, base: str, head: str, name="uv.lock"):
        return net_diff(self.dir, base, head, name)

    def classify(self, patch: str):
        p = subprocess.run([sys.executable, "-I", str(CLASSIFY)], input=patch, capture_output=True,
                           text=True, timeout=30)
        return p.returncode, json.loads(p.stdout)


class WholeFile(Case):
    """verify_uv_lock.py: the file at the merge base and at the head, read whole."""

    def test_the_bump_lists_what_moved_and_what_is_new_and_nothing_else(self):
        rc, out, err = self.verify(render(base_packages()), render(head_packages(), revision=5))
        self.assertEqual(rc, 0, err)
        doc = json.loads(out)
        moved = {(c["name"], c["version"]) for c in doc["changed"]}
        self.assertEqual(moved, {("filelock", "4.3.0"), ("newdep", "1.0")})
        filelock = next(c for c in doc["changed"] if c["name"] == "filelock")
        self.assertEqual(filelock["old"], "4.2.4")
        self.assertEqual(filelock["hashes"], sorted(h for _, _, h in release_files("filelock", "4.3.0")))
        newdep = next(c for c in doc["changed"] if c["name"] == "newdep")
        self.assertIsNone(newdep["old"])

    def test_a_removed_package_and_a_pruned_wheel_are_fine(self):
        head = [p for p in head_packages() if p["name"] != "idna"]
        head[0]["deps"] = []
        rc, out, err = self.verify(render(base_packages()), render(head, revision=5))
        self.assertEqual(rc, 0, err)

    def test_a_hash_that_appears_under_an_unchanged_version_is_refused(self):
        head = head_packages()
        head[0]["files"] = release_files("anyio", "4.1.0", ("py3-none-any", "py3-none-win_amd64"))
        self.refused(render(base_packages()), render(head), "anyio 4.1.0")

    def test_a_url_outside_pythonhosted_is_refused(self):
        head = head_packages()
        head[1]["files"][1] = ("wheel", "https://evil.example/packages/x/filelock-4.3.0-py3-none-any.whl",
                               head[1]["files"][1][2])
        self.refused(render(base_packages()), render(head), "files.pythonhosted.org")

    def test_a_dot_dot_in_a_url_is_refused(self):
        head = head_packages()
        url = head[1]["files"][1][1].replace("/cc/dd/", "/../../")
        head[1]["files"][1] = ("wheel", url, head[1]["files"][1][2])
        self.refused(render(base_packages()), render(head), "files.pythonhosted.org")

    def test_a_git_source_is_refused(self):
        head = head_packages()
        head[1]["source"] = '{ git = "https://example.invalid/filelock?rev=abc" }'
        self.refused(render(base_packages()), render(head), "source")

    def test_another_registry_is_refused(self):
        head = head_packages()
        head[1]["source"] = '{ registry = "https://example.invalid/simple" }'
        self.refused(render(base_packages()), render(head), "source")

    def test_a_downgrade_is_refused(self):
        head = head_packages()
        head[1]["version"] = "4.2.3"
        head[1]["files"] = release_files("filelock", "4.2.3")
        self.refused(render(base_packages()), render(head), "lower version")

    def test_a_changed_local_package_is_refused(self):
        head = head_packages()
        head[4]["extra"] = [x.replace(">=4", ">=5") for x in ROOT_META]
        self.refused(render(base_packages()), render(head), "proj")

    def test_a_local_package_that_changes_its_source_is_refused(self):
        head = head_packages()
        head[4]["source"] = '{ editable = "." }'
        self.refused(render(base_packages()), render(head), "proj")

    def test_a_download_key_outside_the_source_is_refused(self):
        head = head_packages()
        head[1]["extra"] = ['path = "../elsewhere/filelock-4.3.0-py3-none-any.whl"']
        self.refused(render(base_packages()), render(head), "outside its source")

    def test_a_new_package_nobody_depends_on_is_refused(self):
        head = head_packages()
        head[1]["deps"] = []
        self.refused(render(base_packages()), render(head), "newdep")

    def test_a_top_level_setting_that_moved_is_refused(self):
        self.refused(render(base_packages()), render(head_packages(), requires_python=">=3.9"), "requires-python")

    def test_a_malformed_hash_is_refused(self):
        head = head_packages()
        kind, url, _ = head[1]["files"][0]
        head[1]["files"][0] = (kind, url, "abc")
        self.refused(render(base_packages()), render(head), "sha256")

    def test_a_bumped_package_with_no_hash_is_refused(self):
        head = head_packages()
        head[1]["files"] = []
        self.refused(render(base_packages()), render(head), "filelock")

    def test_a_file_that_is_not_toml_is_refused(self):
        self.refused(render(base_packages()), "this is [not toml", "TOML")

    def test_a_file_that_is_not_utf8_is_refused(self):
        (self.dir / "base").write_text(render(base_packages()))
        (self.dir / "head").write_bytes(render(head_packages()).encode() + b"\xff")
        p = subprocess.run([sys.executable, "-I", str(VERIFY), str(self.dir / "base"), str(self.dir / "head")],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(p.returncode, 1)
        self.assertIn("UTF-8", p.stderr)

    def test_identical_files_move_nothing_and_are_refused(self):
        self.refused(render(base_packages()), render(base_packages()), "no package")

    def test_a_format_revision_that_goes_down_is_refused(self):
        self.refused(render(base_packages(), revision=5), render(head_packages(), revision=3), "revision")


class DiffArm(Case):
    """classify_dependency_bump.py on the net diff git writes."""

    def bump_patch(self):
        return self.diff(render(base_packages()), render(head_packages(), revision=5))

    def test_the_bump_is_a_dependency_bump_with_the_added_hashes_attributed_by_name(self):
        rc, doc = self.classify(self.bump_patch())
        self.assertEqual(rc, 0, doc)
        self.assertEqual(doc["files"], {"uv.lock": "uv-lock"})
        pip = {(p["name"], p["version"]): sorted(p["hashes"]) for p in doc["pip"]}
        self.assertEqual(pip, {
            ("filelock", "4.3.0"): sorted(h for _, _, h in release_files("filelock", "4.3.0")),
            ("newdep", "1.0"): sorted(h for _, _, h in release_files("newdep", "1.0", sdist=False)),
        })
        self.assertTrue(all(p["path"] == "uv.lock" for p in doc["pip"]))

    def test_a_version_that_moved_is_reported_with_the_one_it_replaced(self):
        rc, doc = self.classify(self.bump_patch())
        self.assertEqual(doc["bumps"], [{"path": "uv.lock", "name": "filelock", "old": "4.2.4", "new": "4.3.0"}])

    def test_a_new_package_is_reported_as_added(self):
        rc, doc = self.classify(self.bump_patch())
        self.assertEqual(doc["added"], [{"path": "uv.lock", "name": "newdep", "version": "1.0"}])

    def test_two_entries_of_one_package_that_both_move_are_refused_not_reduced_to_one(self):
        # A resolution fork: numpy has one entry per marker set, and both move. The
        # classifier must not report only the last move, or a semver-major one is lost.
        def fork(versions):
            return [{"name": "numpy", "version": v, "files": release_files("numpy", v)} for v in versions] \
                + base_packages()
        base = render(fork(["1.26.0", "2.1.0"]))
        head = render(fork(["2.0.0", "2.1.1"]), revision=5)
        rc, doc = self.classify(self.diff(base, head))
        self.assertEqual(rc, 1, doc)
        self.assertEqual(doc["verdict"], "refused")
        self.assertIn("numpy", doc["reason"])

    def test_a_wheel_on_a_foreign_host_is_refused_naming_the_line(self):
        head = head_packages()
        kind, url, digest = head[1]["files"][1]
        head[1]["files"][1] = (kind, url.replace("files.pythonhosted.org", "evil.example"), digest)
        rc, doc = self.classify(self.diff(render(base_packages()), render(head, revision=5)))
        self.assertEqual(rc, 1)
        self.assertIn("evil.example", doc["line"])

    def test_a_git_source_line_is_refused(self):
        head = head_packages()
        head[1]["source"] = '{ git = "https://example.invalid/filelock?rev=abc" }'
        rc, doc = self.classify(self.diff(render(base_packages()), render(head, revision=5)))
        self.assertEqual(rc, 1)
        self.assertIn("git", doc["line"])

    def test_a_line_outside_the_grammar_is_refused(self):
        head = head_packages()
        head[1]["extra"] = ['index = "https://example.invalid/simple"']
        rc, doc = self.classify(self.diff(render(base_packages()), render(head, revision=5)))
        self.assertEqual(rc, 1)
        self.assertIn("index", doc["line"])

    def test_an_added_hash_with_no_package_in_its_hunk_is_refused(self):
        # Eleven wheels, and only the ninth changes: the hunk starts below the name line.
        tags = tuple(f"cp3{i}-cp3{i}-manylinux_2_17_x86_64" for i in range(10, 21))
        base = [{"name": "bigpkg", "version": "1.0", "files": release_files("bigpkg", "1.0", tags)}]
        head_files = release_files("bigpkg", "1.0", tags)
        kind, url, _ = head_files[9]
        head_files[9] = (kind, url, sha("swapped"))
        head = [{"name": "bigpkg", "version": "1.0", "files": head_files}]
        rc, doc = self.classify(self.diff(render(base), render(head)))
        self.assertEqual(rc, 1)
        self.assertIn("package", doc["reason"])

    def test_a_hash_swapped_under_the_same_version_is_still_reported_to_verify(self):
        base = [{"name": "tiny", "version": "1.0", "files": release_files("tiny", "1.0")}]
        files = release_files("tiny", "1.0")
        files[0] = (files[0][0], files[0][1], sha("swapped"))
        head = [{"name": "tiny", "version": "1.0", "files": files}]
        rc, doc = self.classify(self.diff(render(base), render(head)))
        self.assertEqual(rc, 0, doc)
        self.assertEqual([(p["name"], p["version"]) for p in doc["pip"]], [("tiny", "1.0")])
        self.assertEqual(doc["bumps"], [])

    def test_a_pruned_wheel_alone_adds_no_package_to_verify(self):
        base = render(base_packages())
        head_pkgs = base_packages()
        head_pkgs[0]["files"] = head_pkgs[0]["files"][:2]
        rc, doc = self.classify(self.diff(base, render(head_pkgs)))
        self.assertEqual(rc, 0, doc)
        self.assertEqual(doc["pip"], [])

    def test_the_lock_next_to_another_file_is_not_a_pure_bump(self):
        patch = self.bump_patch() + (
            "diff --git a/pyproject.toml b/pyproject.toml\n--- a/pyproject.toml\n+++ b/pyproject.toml\n"
            "@@ -1,1 +1,1 @@\n-a = 1\n+a = 2\n")
        rc, doc = self.classify(patch)
        self.assertEqual(rc, 1)
        self.assertIn("pyproject.toml", doc["path"])

    def test_other_kinds_report_no_uv_fields_beyond_empty_lists(self):
        patch = ("diff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1,3 +1,3 @@\n"
                 ' name = "x"\n-version = "1.0.0"\n+version = "1.0.1"\n source = '
                 '"registry+https://github.com/rust-lang/crates.io-index"\n')
        rc, doc = self.classify(patch)
        self.assertEqual(rc, 0, doc)
        self.assertEqual((doc["bumps"], doc["added"]), ([], []))


class OtherKinds(Case):
    """The new report keys must not break the arms that never fill them."""

    def test_a_dockerfile_bump_still_serialises_with_empty_uv_lists(self):
        patch = ("diff --git a/Dockerfile b/Dockerfile\n--- a/Dockerfile\n+++ b/Dockerfile\n@@ -1,1 +1,1 @@\n"
                 "-FROM docker.io/library/rust:1-bookworm@sha256:" + "a" * 64 + " AS builder\n"
                 "+FROM docker.io/library/rust:1-bookworm@sha256:" + "b" * 64 + " AS builder\n")
        rc, doc = self.classify(patch)
        self.assertEqual(rc, 0, doc)
        self.assertEqual((doc["bumps"], doc["added"], len(doc["images"])), ([], [], 1))


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--write-fixtures":
        write_fixtures(Path(sys.argv[2]))
    else:
        unittest.main()
