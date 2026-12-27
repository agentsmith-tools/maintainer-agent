#!/usr/bin/env python3
"""`maintainer-repo release-plan` against the table it shares with the Rust port (#339).

  MX_TREE=<tree> python3 tests/test_release_plan.py
"""

import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = Path(os.environ.get("MX_TREE") or HERE.parent)
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE.parent / "rust" / "crates" / "mx-repo" / "tests"))

from release_plan_fixture import CASES, build, check, profile_env  # noqa: E402

GH = r"""#!/usr/bin/env bash
case "$1 $2" in
    "api repos/"*) key="api-$(printf '%s' "$2" | tr '/' '_')" ;;
    "pr list") key=pr-list ;;
    *) echo "stub gh: unplanned call: $*" >&2; exit 99 ;;
esac
d="$PLAN_ANSWERS/$key"
[ -e "$d.rc" ] || { echo "stub gh: no answer for $*" >&2; exit 99; }
cat "$d.out"; cat "$d.err" >&2; exit "$(cat "$d.rc")"
"""
GIT = r"""#!/usr/bin/env bash
if [ -n "${PLAN_GIT_FAIL:-}" ] && [ "${1:-}" = "$PLAN_GIT_FAIL" ]; then echo "fatal: stub failure" >&2; exit 128; fi
# git skips a broken ref with this warning and exit 0.
if [ -n "${PLAN_GIT_WARN:-}" ] && [ "${1:-}" = "$PLAN_GIT_WARN" ]; then echo "warning: ignoring broken ref refs/tags/v9.0.0" >&2; fi
exec @GIT@ "$@"
"""


def run_case(case, argv=None):
    with tempfile.TemporaryDirectory() as scratch:
        work = Path(scratch)
        for sub in ("home", "stubs", "ans", "state"):
            (work / sub).mkdir()
        for name, text in (("gh", GH), ("git", GIT)):
            (work / "stubs" / name).write_text(text.replace("@GIT@", shutil.which("git")))
            (work / "stubs" / name).chmod(0o755)
        for key, out, code, err in build(case, work / "repo", work / "origin.git", work / "home"):
            for suffix, text in (("out", out), ("rc", str(code)), ("err", err)):
                (work / "ans" / ("%s.%s" % (key, suffix))).write_text(text)
        env = {"PATH": "%s:/usr/local/bin:/usr/bin:/bin" % (work / "stubs"), "HOME": str(work / "home"), "LC_ALL": "C",
               "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null", "PLAN_ANSWERS": str(work / "ans"),
               "MAINTAINER_SLUG": "o/r", "MAINTAINER_REPO": str(work / "repo"), "MAINTAINER_ACCOUNT": "boss",
               "MAINTAINER_STATE": str(work / "state")}
        if case.get("fail") == "for-each-ref":
            env["PLAN_GIT_FAIL"] = "for-each-ref"
        if case.get("fail") == "tag-warning":
            env["PLAN_GIT_WARN"] = "for-each-ref"
        (work / "profile").mkdir()
        (work / "profile" / "profile.env").write_text(profile_env(case))
        env["PROFILE_DIR"] = str(work / "profile")
        done = subprocess.run(["bash", str(ROOT / "bin" / "maintainer-repo"), "release-plan"] + (argv or case["args"]),
                              env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
        return done.returncode, done.stdout, done.stderr


class Table(unittest.TestCase):
    def test_every_case_of_the_table(self):
        for case in CASES:
            with self.subTest(case["name"]):
                self.assertEqual(check(case, *run_case(case)), [])

    def test_a_bump_needs_its_reason_and_an_unknown_word_is_refused(self):
        for argv in (["--bump", "patch"], ["--reason", "x"], ["--bump", "huge", "--reason", "x"], ["now"]):
            with self.subTest(argv):
                code, out, err = run_case(CASES[2], argv)
                self.assertEqual((code, out), (64, ""), err)
                self.assertIn("usage: maintainer-repo release-plan", err)


if __name__ == "__main__":
    unittest.main(verbosity=1)
