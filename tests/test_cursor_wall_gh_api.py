#!/usr/bin/env python3
"""The Cursor wall keeps the gh api rules the Claude wall has (#385).

scripts/render-settings.py dropped every wildcard verb from Cursor's list, so the
magent profile's Cursor wall denied no `gh api` call at all. The run-approval and
update-branch routes were among them. This renders the magent profile and checks
that the Cursor file still carries the gh api rules for the write routes.
"""
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def render(tmp_path: Path) -> dict:
    pdir = tmp_path / "magent"
    pdir.mkdir()
    (pdir / "deny.json").write_text((ROOT / "profiles" / "magent" / "deny.json").read_text())
    subprocess.run([sys.executable, "-I", str(ROOT / "scripts" / "render-settings.py"),
                    str(pdir), str(tmp_path / "fakehome")], check=True, capture_output=True)
    return json.loads((pdir / "cursor" / "cli-config.json").read_text())


SHIPPED = [
    "Shell(gh api --method DELETE:*)",
    "Shell(gh api --method PUT:*)",
    "Shell(gh api -X DELETE:*)",
    "Shell(gh api -X PUT:*)",
    "Shell(gh api *actions/runs/*/approve:*)",
    "Shell(gh api *update-branch:*)",
]


def test_cursor_wall_keeps_gh_api_rules(tmp_path):
    deny = render(tmp_path)["permissions"]["deny"]
    gh_api = [r for r in deny if "gh api" in r]
    assert gh_api, "cursor wall has 0 gh api rules"
    missing = [r for r in SHIPPED if r not in deny]
    assert not missing, f"cursor wall lacks rules shipped before #376: {missing}"
