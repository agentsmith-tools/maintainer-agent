#!/usr/bin/env python3
"""transcript.py must not record a Bash call the wall refused as a command that ran.

Run: python3 -B tests/test_transcript.py
The tree under test is MX_TREE when it is set, and this checkout otherwise.
"""
import importlib.machinery
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = (Path(os.environ["MX_TREE"]).resolve() if os.environ.get("MX_TREE")
        else Path(__file__).resolve().parent.parent)
SCRIPT = ROOT / "scripts" / "transcript.py"


def assistant(*blocks):
    return {"type": "assistant", "message": {"content": list(blocks)}}


def tool_use(tool_id, name, args):
    return {"type": "tool_use", "id": tool_id, "name": name, "input": args}


def tool_result(tool_id, content="", is_error=False):
    return {"type": "tool_result", "tool_use_id": tool_id,
            "content": content, "is_error": is_error}


def user_result(tool_id, content="", is_error=False):
    return {"type": "user", "message": {"content": [
        tool_result(tool_id, content, is_error)]}}


def run_events(events):
    with tempfile.TemporaryDirectory() as temp:
        log = Path(temp) / "run.log"
        commands = Path(temp) / "run.commands"
        text = "\n".join(json.dumps(event) for event in events) + "\n"
        proc = subprocess.run(
            [sys.executable, str(SCRIPT), str(log), str(commands)],
            input=text, text=True, capture_output=True)
        if proc.returncode != 0:
            raise AssertionError(proc.stderr)
        return commands.read_text()


def load_maintainer():
    sys.argv = ["maintainer", "--help"]
    path = str(ROOT / "bin" / "maintainer")
    loader = importlib.machinery.SourceFileLoader("maintainer_transcript_under_test", path)
    spec = importlib.util.spec_from_loader("maintainer_transcript_under_test", loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


class TranscriptDeniedCalls(unittest.TestCase):
    def test_refused_call_is_marked_as_denied(self):
        record = run_events([
            assistant(tool_use("t1", "Bash", {"command": "gh pr merge 5 --squash"})),
            user_result("t1", "Permission to run this command was denied", is_error=True),
        ])
        self.assertEqual("# DENIED $ gh pr merge 5 --squash\n", record)

    def test_multi_line_command_indents_continuations(self):
        record = run_events([
            assistant(tool_use("t1", "Bash",
                               {"command": "echo a\n$ git push origin main"})),
        ])
        self.assertEqual("$ echo a\n  $ git push origin main\n", record)

    def test_refused_multi_line_command_marks_every_line(self):
        record = run_events([
            assistant(tool_use("t1", "Bash",
                               {"command": "echo a\n$ git push origin main"})),
            user_result("t1", "Permission denied", is_error=True),
        ])
        self.assertEqual(
            "# DENIED $ echo a\n# DENIED   $ git push origin main\n", record)

    def test_a_commands_own_permission_error_is_not_the_wall(self):
        record = run_events([
            assistant(tool_use("t1", "Bash", {"command": "ls /root"})),
            user_result("t1", "ls: /root: Permission denied", is_error=True),
        ])
        self.assertEqual("$ ls /root\n", record)

    def test_a_result_without_is_error_is_not_denied(self):
        record = run_events([
            assistant(tool_use("t1", "Bash", {"command": "cat secret"})),
            user_result("t1", "Permission denied", is_error=False),
        ])
        self.assertEqual("$ cat secret\n", record)

    def test_parallel_results_keep_invocation_order(self):
        record = run_events([
            assistant(tool_use("a", "Bash", {"command": "echo first"}),
                      tool_use("b", "Bash", {"command": "echo second"})),
            user_result("b", "", is_error=False),
            user_result("a", "Permission denied", is_error=True),
        ])
        self.assertEqual("# DENIED $ echo first\n$ echo second\n", record)

    def test_a_call_without_an_id_is_still_recorded(self):
        record = run_events([
            assistant(tool_use(None, "Bash", {"command": "ls"})),
        ])
        self.assertEqual("$ ls\n", record)

    def test_a_call_without_a_result_is_kept_but_not_denied(self):
        record = run_events([
            assistant(tool_use("t1", "Bash", {"command": "make test"})),
        ])
        self.assertEqual("$ make test\n", record)

    def test_top_level_tool_result_is_joined(self):
        record = run_events([
            assistant(tool_use("t1", "Bash", {"command": "gh pr merge 5"})),
            tool_result("t1", "Error: Permission denied", is_error=True),
        ])
        self.assertEqual("# DENIED $ gh pr merge 5\n", record)

    def test_audit_does_not_match_a_denied_line(self):
        module = load_maintainer()
        self.assertFalse(module._claim_in(
            "gh pr merge 5 --squash", "# DENIED $ gh pr merge 5 --squash\n"))
        self.assertTrue(module._claim_in(
            "gh pr merge 5 --squash", "$ gh pr merge 5 --squash\n"))

    def test_audit_does_not_match_an_indented_continuation(self):
        module = load_maintainer()
        record = "$ echo a\n  $ git push origin main\n"
        self.assertFalse(module._claim_in("git push origin main", record))
        self.assertTrue(module._claim_in("echo a", record))


if __name__ == "__main__":
    unittest.main(verbosity=2)
