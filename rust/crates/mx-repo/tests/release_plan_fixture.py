"""Builds one case of release_plan_cases.json as real git repositories and the answers a gh stub
gives. tests/test_release_plan.py and differential_scenarios.py use it (#339)."""

import json
import subprocess
import time
from pathlib import Path

CASES = json.loads((Path(__file__).with_name("release_plan_cases.json")).read_text())
# role_name of each login; a bot is never asked about.
ROLES = {"boss": "admin", "keeper": "maintain", "writer": "write", "outsider": "read"}
HEAD = "# Changelog\n\n## [Unreleased]\n\n"
TAIL = "\n\n## [0.1.0] - 2026-01-01\n\n- first\n"


def api_key(path):
    return "api-" + path.replace("/", "_")


def profile_env(case):
    """The profile.env of one case: its release keys, over lib/defaults.env."""
    return "".join("%s='%s'\n" % pair for pair in sorted(case["profile"].items()))


def build(case, repo, origin, home, realgit="git"):
    """Makes `repo` with its bare `origin`. Returns [(stub key, stdout, exit code, stderr)]."""
    now = int(time.time())
    repo, origin = Path(repo), Path(origin)

    def git(*args, stamp=now - 60):
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
               "GIT_AUTHOR_NAME": "f", "GIT_AUTHOR_EMAIL": "f@example.invalid",
               "GIT_COMMITTER_NAME": "f", "GIT_COMMITTER_EMAIL": "f@example.invalid",
               "GIT_AUTHOR_DATE": "%d +0000" % stamp, "GIT_COMMITTER_DATE": "%d +0000" % stamp}
        done = subprocess.run([realgit, "-C", str(repo)] + list(args), env=env, capture_output=True, text=True)
        if done.returncode != 0:
            raise RuntimeError("git %s: %s" % (args, done.stderr))
        return done.stdout.strip()

    def commit(message, stamp=now - 60):
        git("add", "-A")
        git("commit", "-q", "--allow-empty", "-m", message, stamp=stamp)
        return git("rev-parse", "HEAD")

    repo.mkdir(parents=True, exist_ok=True)
    subprocess.run([realgit, "init", "-q", "--bare", "-b", "main", str(origin)], check=True)
    git("init", "-q", "-b", "main")
    git("remote", "add", "origin", str(origin))
    changelog = repo / "CHANGELOG.md"
    changelog.write_text(HEAD + TAIL.lstrip("\n"))
    (repo / "seed").write_text("seed\n")
    commit("seed", now - 4000 * 3600)
    for name, age in case["tags"]:
        stamp = now - age * 3600 - 1800
        commit("release " + name, stamp)
        git("tag", name, stamp=stamp)
    if case.get("side_tag"):
        git("checkout", "-q", "-b", "side")
        commit("side")
        git("tag", case["side_tag"])
        git("checkout", "-q", "main")
    answers, shas = [], {}

    def record(source):
        sha = commit("change " + source)
        shas[source] = sha

    if "raw_changelog" in case:
        changelog.write_text(case["raw_changelog"])
        record("CHANGELOG.md")
    elif case["changelog"] is None:
        changelog.unlink()
        record("CHANGELOG.md")
    elif case["changelog"]:
        changelog.write_text(HEAD + case["changelog"] + TAIL)
        record("CHANGELOG.md")
    for name, text in case["fragments"].items():
        (repo / "changelog.d").mkdir(exist_ok=True)
        (repo / "changelog.d" / name).write_text(text + "\n")
        record(name)
    merged = []
    for pull in case["labelled"]:
        if pull.get("released"):
            sha = git("rev-list", "--max-parents=0", "HEAD")  # older than every tag
        else:
            sha = commit("merge #%d" % pull["number"])
        merged.append({"number": pull["number"], "title": pull["title"], "author": {"login": pull["author"]},
                       "mergeCommit": {"oid": sha}})
    git("push", "-q", "origin", "main", "--tags")
    fail = case.get("fail")

    def answer(key, value, what):
        if fail == what:
            answers.append((key, "", 1, "HTTP 502: stub failure\n"))
        else:
            answers.append((key, json.dumps(value) + "\n", 0, ""))

    answer(api_key("repos/o/r/labels/security"), {"name": "security"}, "label")
    answer("pr-list", merged, "pr-list")
    for number, (source, author) in enumerate(case["authors"].items(), 20):
        path = "repos/o/r/commits/%s/pulls" % shas[source]
        items = [] if author is None else [{"number": number, "merged_at": "2026-01-01T00:00:00Z",
                                            "base": {"ref": "main"}, "user": {"login": author}}]
        answer(api_key(path), items, "pulls")
        if author in ROLES:
            answer(api_key("repos/o/r/collaborators/%s/permission" % author), {"role_name": ROLES[author]}, "permission")
    return answers


def check(case, code, stdout, stderr):
    """The problems with one run of one case, empty when it is what the table says."""
    want = case["expect"]
    if code != want["exit"]:
        return ["exit %d, want %d: %s%s" % (code, want["exit"], stdout[-300:], stderr[-300:])]
    if want["exit"] != 0:
        problems = []
        if stdout:
            problems.append("a refusal printed on stdout: %r" % stdout[:200])
        if want["error"] not in stderr:
            problems.append("stderr does not say %r: %r" % (want["error"], stderr[-300:]))
        return problems
    try:
        got = json.loads(stdout)
    except ValueError:
        return ["not JSON: %r %r" % (stdout[:200], stderr[-300:])]
    problems = ["%s is %r, want %r: %s" % (key, got.get(key), want[key], got.get("reasons"))
                for key in ("decision", "next_version", "bump") if got.get(key) != want[key]]
    if "forces" in want:
        forces = [e["forces_release"] for e in got["entries"] if e["section"] == "Security"]
        if forces != want["forces"]:
            problems.append("forces_release is %r, want %r" % (forces, want["forces"]))
    return problems
