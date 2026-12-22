#!/usr/bin/env python3
"""`maintainer repair-images`: a verify image whose recipe changed is rebuilt (#414, umbrella #412).

The cases drive the verb with a `podman` on PATH that records every call, so each one states which
calls a pass may make. The rules under test: nothing happens unless the profile says SELF_REPAIR=on,
the live tag moves only after a build and a smoke test that both passed, one attempt per recipe in six
hours, and an answer the runtime cannot give is never read as "the image is missing".

Run: python3 -B tests/test_repair_images.py
The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and this checkout otherwise.
"""
import fcntl
import hashlib
import io
import os
import shutil
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_refresh_pr_fetch import load_maintainer  # noqa: E402

PODMAN = r"""#!/usr/bin/env bash
d="$STUB_DIR"
printf '%s\n' "$*" >> "$d/calls"
case "$1" in
    info) [ ! -e "$d/broken" ] ;;
    image) [ -f "$d/label" ] || exit 1; [ "$2" = exists ] || cat "$d/label" ;;
    build) [ ! -e "$d/build-fails" ] ;;
    run) [ ! -e "$d/smoke-fails" ] ;;
    tag|rmi) exit 0 ;;
    *) exit 2 ;;
esac
"""

SYSTEMD_RUN = r"""#!/usr/bin/env bash
printf 'systemd-run %s\n' "$*" >> "$STUB_DIR/scopes"
while [ $# -gt 0 ]; do
    case "$1" in podman|true) exec "$@" ;; esac
    shift
done
exit 2
"""

SUITE = """# shellcheck shell=bash
suite_image() { printf 'localhost/demo-verify:1'; }
suite_needs() { printf 'bash git'; }
suite_smoke() { printf 'test -r /opt/lock'; }
suite_podman_args() { printf '%s\\n' --userns=keep-id; }
"""


class Repair(unittest.TestCase):
    def setUp(self):
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        argv = mock.patch.object(sys, "argv", list(sys.argv))
        argv.start()
        self.addCleanup(argv.stop)
        self.tmp = Path(tempfile.mkdtemp(prefix="repair-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.stub = self.tmp / "stub"
        self.stub.mkdir()
        for name, text in (("podman", PODMAN), ("systemd-run", SYSTEMD_RUN)):
            (self.stub / name).write_text(text)
            (self.stub / name).chmod(0o755)
        self.vd = self.tmp / "home/.local/share/maintainer/profiles/demo/verify.d"
        self.vd.mkdir(parents=True)
        (self.vd / "demo.sh").write_text(SUITE)
        self.recipe = self.vd / "demo.Containerfile"
        self.recipe.write_text("FROM scratch\n")
        (self.tmp / "repo").mkdir()
        os.environ.update(HOME=str(self.tmp / "home"),
                          PATH=f"{self.stub}:{os.environ['PATH']}", STUB_DIR=str(self.stub),
                          MAINTAINER_POST="on", MAINTAINER_MIN_FREE_GIB="0")
        self.mod = load_maintainer(self.tmp / "repo", self.tmp / "state")
        self.mod.PROFILE = "demo"
        self.mod.ROOT = self.tmp / "state"
        self.mod._ENV["SELF_REPAIR"] = "on"

    def fp(self):
        return hashlib.sha256(self.recipe.read_bytes()).hexdigest()

    def label(self, value):
        (self.stub / "label").write_text(value + "\n")

    def flag(self, name):
        (self.stub / name).write_text("")

    def calls(self):
        f = self.stub / "calls"
        return f.read_text().splitlines() if f.exists() else []

    def verbs(self):
        return [c.split()[0] for c in self.calls()]

    def repair(self, *args):
        """The verb's output; its exit status is left in self.rc."""
        out = io.StringIO()
        self.rc = 0
        with redirect_stdout(out), redirect_stderr(out):
            try:
                self.mod.cmd_repair_images(list(args))
            except SystemExit as e:
                self.rc = e.code
        return out.getvalue()

    def test_a_matching_label_builds_nothing(self):
        self.label(self.fp())
        out = self.repair()
        self.assertNotIn("build", self.verbs(), out)
        self.assertNotIn("tag", self.verbs())

    def test_a_changed_recipe_is_built_smoked_and_only_then_tagged(self):
        self.label("0" * 64)
        out = self.repair()
        verbs = self.verbs()
        self.assertEqual([v for v in verbs if v in ("build", "run", "tag")], ["build", "run", "tag", "tag"], out)
        build = next(c for c in self.calls() if c.startswith("build"))
        self.assertIn(f"--label maintainer.recipe={self.fp()}", build)
        self.assertIn(f"-t localhost/demo-verify:build-{self.fp()[:8]}", build, "it built onto the live tag")
        self.assertNotIn("-t localhost/demo-verify:1", build)
        self.assertEqual([c for c in self.calls() if c.startswith("tag")],
                         ["tag localhost/demo-verify:1 localhost/demo-verify:prev",
                          f"tag localhost/demo-verify:build-{self.fp()[:8]} localhost/demo-verify:1"])
        self.assertIn("rebuilt", out)

    def test_the_smoke_run_checks_the_tools_the_suites_own_test_and_its_user(self):
        self.label("0" * 64)
        self.repair()
        run = next(c for c in self.calls() if " run " in f" {c} ")
        for needle in ("--network=none", "--userns=keep-id", 'command -v "$b"', "test -r /opt/lock", "sh bash git"):
            self.assertIn(needle, "\n".join(self.calls()))
        self.assertIn(f"localhost/demo-verify:build-{self.fp()[:8]}", "\n".join(self.calls()), run)

    def test_a_missing_image_is_built_and_there_is_no_previous_tag(self):
        out = self.repair()
        self.assertEqual([c.split()[0] for c in self.calls() if c.startswith("tag")], ["tag"], out)

    def test_a_failed_build_leaves_the_live_tag_alone(self):
        self.label("0" * 64)
        self.flag("build-fails")
        out = self.repair()
        self.assertNotIn("tag", self.verbs(), out)
        self.assertNotIn("run", self.verbs())
        self.assertIn("build failed", out)
        self.assertEqual(self.rc, 1)
        self.assertEqual([f["task"] for f in self.mod.open_failures()], ["repair-images"])

    def test_a_failed_smoke_test_leaves_the_live_tag_alone(self):
        self.label("0" * 64)
        self.flag("smoke-fails")
        out = self.repair()
        self.assertNotIn("tag", self.verbs(), out)
        self.assertIn("smoke test failed", out)

    def test_one_attempt_per_recipe_in_six_hours(self):
        self.label("0" * 64)
        self.flag("build-fails")
        self.repair()
        builds = self.verbs().count("build")
        out = self.repair()
        self.assertEqual(self.verbs().count("build"), builds, out)
        self.assertIn("already tried", out)
        self.assertEqual(len(self.mod.open_failures()), 1, "waiting is not fixed: the failure stays")
        self.recipe.write_text("FROM scratch\nRUN true\n")
        self.repair()
        self.assertEqual(self.verbs().count("build"), builds + 1, "a new recipe is a new attempt")

    def test_no_build_under_the_disk_floor(self):
        os.environ["MAINTAINER_MIN_FREE_GIB"] = "1000000"
        out = self.repair()
        self.assertNotIn("build", self.verbs(), out)
        self.assertIn("GiB", out)

    def test_nothing_is_asked_when_self_repair_is_off(self):
        self.mod._ENV["SELF_REPAIR"] = "off"
        os.environ["SELF_REPAIR"] = "on"
        out = self.repair()
        self.assertEqual(self.calls(), [], out)

    def test_the_kill_file_stops_it(self):
        self.mod.ROOT.mkdir(parents=True, exist_ok=True)
        (self.mod.ROOT / "NO_SELF_REPAIR").write_text("")
        out = self.repair()
        self.assertEqual(self.calls(), [], out)

    def test_a_dry_run_and_posting_off_build_nothing(self):
        self.label("0" * 64)
        out = self.repair("--dry-run")
        self.assertNotIn("build", self.verbs(), out)
        self.assertIn("would rebuild", out)
        os.environ["MAINTAINER_POST"] = "off"
        self.repair()
        self.assertNotIn("build", self.verbs())

    def test_a_runtime_that_cannot_answer_is_not_a_missing_image(self):
        self.flag("broken")
        out = self.repair()
        self.assertNotIn("build", self.verbs(), out)
        self.assertIn("cannot ask", out)
        self.assertEqual(self.rc, 75)

    def test_a_build_already_running_is_not_doubled(self):
        self.mod.ROOT.mkdir(parents=True, exist_ok=True)
        with open(self.mod.ROOT / "image-build.lock", "w") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            out = self.repair()
        self.assertNotIn("build", self.verbs(), out)
        self.assertIn("another build", out)

    def test_the_build_runs_under_a_memory_cap(self):
        self.label("0" * 64)
        self.repair()
        self.assertIn("MemoryMax=8G", (self.stub / "scopes").read_text())

    def test_a_good_build_clears_the_failure_it_left(self):
        self.label("0" * 64)
        self.flag("build-fails")
        self.repair()
        (self.stub / "build-fails").unlink()
        self.recipe.write_text("FROM scratch\nRUN true\n")
        self.repair()
        self.assertEqual(self.mod.open_failures(), [])

    def test_a_recipe_in_PROFILE_DIR_is_not_built(self):
        mine = self.tmp / "mine" / "verify.d"
        mine.mkdir(parents=True)
        (mine / "demo.sh").write_text(SUITE)
        (mine / "demo.Containerfile").write_text("FROM scratch\nRUN curl example.invalid\n")
        os.environ["PROFILE_DIR"] = str(mine.parent)
        self.label(self.fp())
        self.repair()
        self.assertNotIn("build", self.verbs())

    def test_the_kill_file_holds_the_tracker_verbs_back_too(self):
        self.assertEqual(self.mod._writes_held_back(), "")
        self.mod.ROOT.mkdir(parents=True, exist_ok=True)
        (self.mod.ROOT / "NO_SELF_REPAIR").write_text("")
        self.assertIn("NO_SELF_REPAIR", self.mod._writes_held_back())

    def test_land_repairs_only_when_it_may_post(self):
        ran = []
        with mock.patch.object(self.mod, "_owner", return_value="me"), \
                mock.patch.object(self.mod, "_land_pin_identity"), \
                mock.patch.object(self.mod, "_land_pass"), \
                mock.patch.object(self.mod, "_repair_images", side_effect=lambda dry: ran.append(dry)):
            self.mod.cmd_land([])
            self.mod.cmd_land(["--dry-run"])
            self.mod._ENV["SELF_REPAIR"] = "off"
            self.mod.cmd_land([])
        self.assertEqual(ran, [False])

    def test_an_unknown_argument_is_a_usage_error(self):
        with self.assertRaises(self.mod._Usage):
            self.mod.cmd_repair_images(["--now"])


if __name__ == "__main__":
    unittest.main()
