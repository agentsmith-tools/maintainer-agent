#!/usr/bin/env python3
"""Generate a profile's deny walls from its deny.json.

    render-settings.py <profile-dir> <home>

Writes, beside deny.json:
    settings.json             the live wall
    settings-rehearsal.json   the live wall plus every verb that writes to GitHub
    opencode-rehearsal.json   the same, for the opencode backend (if configured)

Generated rather than hand-written for one measured reason. The wall was once
40 hand-listed rules, and `/usr/bin/touch /tmp/mt-y` succeeded against a rule
denying `touch /tmp/mt-y`, because the matcher keys on the command as written.
Every absolute spelling had to be added by hand, one line at a time, and the
next verb someone adds would have the same hole. Here a verb is written once
and comes out spelled four ways.

The bound is stated honestly and does not move: enumeration cannot be complete,
so this stops a cooperative agent from reaching a destructive verb by accident
or by being talked into it. It does not contain a hostile one.

A verb that holds a `*` is a wildcard verb and is written as a wildcard rule,
`Bash(gh api -X*)`, never as `Bash(gh api -X*:*)`. Claude Code reads a rule that
ends in `:*` as a literal prefix, so a `*` before the `:*` is an ordinary
character and the rule denies nothing anybody types. This generator wrote 310
such rules per profile until tests/suites/14-wall-write-routes.sh measured them
against the matcher in Claude Code. A wildcard verb that does not end in `*` gets
one, so arguments after it still match, and the generator refuses to write a rule
that mixes the two forms. scripts/wall_probe.py holds the matcher and the probes.

Two things that look like typos and are not:

  * `Read(~/x)` is the documented home-relative form and is measured to deny.
    A single leading slash anchors to the SETTINGS directory, not the
    filesystem root, so `Read(/home/you/.ssh/**)` would deny nothing at all.
  * The same credential path is denied to `cat` three ways (`~/`, `$HOME/`,
    and expanded). One string per spelling is the whole point.
"""
from __future__ import annotations

import json
import os
import re
import shutil
import sys
from pathlib import Path

# Directories a verb can be spelled from.
#
# This was three FHS paths until a run against this repository probed the wall
# against where the binaries actually live. On that machine `cargo` was in
# ~/.cargo/bin, `npm` under ~/.local/lib/nodejs/.../bin, and `maintainer-merge`
# in ~/.local/bin. None had an absolute-path rule, so the single rule protecting
# the merge gate's receipt was bypassable by writing the full path, and the two
# publishing verbs had no absolute form at all.
#
# /opt/homebrew/bin earns its place on Apple Silicon: Homebrew puts `gh` there,
# and without it a POST=off rehearsal on a Mac would not block posting.
#
# "./" is here because the matcher keys on the command as written, and a verb
# invoked from the directory it sits in is written that way. It cost a real
# bypass: `install.sh --uninstall` is denied because a run once used it to turn
# off every timer on this machine, `install.sh` lives at a repository root and
# is never on PATH, so `./install.sh --uninstall` is the only spelling anybody
# types, and not one of the 31 rendered rules for that verb matched it.
STATIC_DIRS = ("", "./", "/bin/", "/usr/bin/", "/usr/local/bin/", "/usr/local/sbin/",
               "/opt/homebrew/bin/", "/snap/bin/")
# A script can also be run by naming its interpreter, which is a spelling no
# amount of directory enumeration reaches. Applied only to verbs whose first
# word ends in .sh: `bash curl` is not a thing anybody types, and a wall padded
# with rules that can never fire is a wall nobody reads.
INTERPRETERS = ("bash ", "sh ")
# A denied verb can also be reached behind a program that runs its argument, behind an
# inline assignment (`GH_TOKEN=x gh ...`), or inside a string a shell is told to run
# (`bash -c 'gh ...'`). Newer Claude Code versions strip some of these before matching a
# deny rule and older ones do not, and none looks inside a `bash -c` string, so every
# verb is also written behind each of them. A verb of one word is written behind a
# wrapper only where a word boundary can be kept; the shell forms are for verbs of two
# words or more, because `bash *c *nc*` would deny `bash -c "make async"`.
WRAPPERS = ("env", "command", "builtin", "exec", "sudo", "nice", "nohup", "time", "timeout",
            "stdbuf", "setsid", "xargs",
            # Shell keywords: `for n in 1 2; do gh ...; done` splits at the `;`, and the piece
            # that holds the verb starts with `do`.
            "do", "then", "else", "elif", "if", "while", "until")
SHELLS = ("bash", "sh", "dash", "zsh", "ksh")
# Under the home directory, spelled the three ways a shell accepts.
HOME_DIRS = (".local/bin/", "bin/", ".cargo/bin/", "go/bin/",
             ".npm-global/bin/", ".local/share/npm/bin/")
# Commands that read a file's bytes. Not exhaustive, and not claimed to be.
READERS = ("cat", "head", "tail")
# Every verb that can reach a human and that the live wall leaves to a maintainer verb
# or a prompt. Rehearsal denies these on top of the wall. The write routes no verb owns
# (edits, closes, labels, dispatches, merges, raw API writes) are in every wall already.
POSTING = (
    "gh pr review", "gh pr comment", "gh issue comment",
    "maintainer-merge merge", "maintainer-merge verify", "maintainer-merge update",
    "maintainer-merge approve-runs",
)


def prefixes(home: str, verbs) -> list[str]:
    """Every prefix a verb might be written with on THIS machine.

    The static list, plus the directory each verb's binary actually resolves to,
    both as PATH found it and as the symlink points. Enumeration is still
    incomplete and the README says so; missing the directory a tool is installed
    in is not an edge case, it is the main case.
    """
    home = home.rstrip("/")
    out = set(STATIC_DIRS)
    for d in HOME_DIRS:
        out.update((f"{home}/{d}", f"~/{d}", f"$HOME/{d}"))
    for verb in verbs:
        real = shutil.which(verb.split()[0])
        if not real:
            continue
        for d in {os.path.dirname(real) + "/", os.path.dirname(os.path.realpath(real)) + "/"}:
            out.add(d)
            if d.startswith(home + "/"):
                rest = d[len(home) + 1:]
                out.update((f"~/{rest}", f"$HOME/{rest}"))
    return sorted(out)


def spellings(verb: str, pref: list[str]) -> list[str]:
    """Every way of writing this verb that a shell would accept.

    Each prefix, and for a script each prefix again behind an interpreter.
    Enumeration stays incomplete and the module docstring says so; the two
    spellings recorded in an incident report are not the ones to leave out.
    """
    out = [f"{p}{verb}" for p in pref]
    if verb.split()[0].endswith(".sh"):
        out += [f"{i}{p}{verb}" for i in INTERPRETERS for p in pref]
    return out


def is_wildcard(verb: str) -> bool:
    return "*" in verb


def terminated(verb: str) -> str:
    """A wildcard verb always ends in `*`, so the arguments after it still match."""
    return verb if verb.endswith("*") else verb + "*"


# Cursor's form of a wildcard verb: the verb without its trailing `*`, so `gh api -X*`
# becomes `gh api -X` and `gh api *update-branch*` becomes `gh api *update-branch`.
# Only the trailing `*` is stripped. A `*` inside the verb is kept as written, so
# `gh api -f*=*` becomes `Shell(gh api -f*=:*)`. Cursor's matcher has not been measured for
# that, and whether it reads the stem as a literal prefix is unknown. Nothing counts `-f*=`,
# `-F*=`, `-if*=`, `-iF*=`, `--field*=` or `--raw-field*=` as coverage until it is measured.
METHOD_FLAGS = ("gh api --method", "gh api -X")


def cursor_stem(verb: str) -> str:
    return verb[:-1] if verb.endswith("*") else verb


def rule_for(written: str, wildcard: bool) -> str:
    """`Bash(...)` for one spelling: a wildcard rule for a wildcard verb, a `:*` prefix otherwise."""
    return f"Bash({terminated(written)})" if wildcard else f"Bash({written}:*)"


def wrapped(verb: str) -> set[str]:
    """The verb behind a wrapper program, an inline assignment and a shell -c string.

    A verb of two words or more is written twice behind a wrapper, with and without arguments,
    so `git merge` does not deny `env git merge-base`. The shell and eval forms keep a bare
    trailing `*`, because the verb there ends at a quote as often as at a blank.
    """
    wildcard = is_wildcard(verb)
    out: set[str] = set()
    if wildcard or " " in verb.strip():
        loose = terminated(verb) if wildcard else verb + "*"
        tails = (loose,) if wildcard else (verb, verb + " *")
        for tail in tails:
            out.update(f"Bash({w} *{tail})" for w in WRAPPERS)
            out.add(f"Bash(*=* {tail})")
        for sh in SHELLS:
            out.add(f"Bash({sh} *c *{loose})")
            out.add(f"Bash(*/{sh} *c *{loose})")
        out.add(f"Bash(eval *{loose})")
    else:
        for w in WRAPPERS:
            out.update((f"Bash({w} {verb}:*)", f"Bash({w} * {verb})", f"Bash({w} * {verb} *)"))
        out.update((f"Bash(*=* {verb})", f"Bash(*=* {verb} *)"))
    return out


def slot_forms(words: list[str]) -> list[list[str]]:
    """The word lists of one `gh` command written with a flag where gh accepts one.

    gh takes `-R o/r`, `--repo o/r`, `--repo=o/r` and `-Ro/r` between the command group and the
    subcommand and before the group, so `gh pr -R o/r merge 1` runs `gh pr merge 1`. Each form puts
    a `-*` slot there. The slot between group and subcommand applies to a plain subcommand word
    only; `gh api` takes its flags after the endpoint, which its own wildcard verbs already cover.
    """
    if len(words) < 2 or words[0] != "gh":
        return []
    out = [["gh", "-*"] + words[1:]]
    if len(words) == 3 and words[1] != "api" and re.fullmatch(r"[a-z][a-z-]*", words[2]):
        out.append(["gh", words[1], "-*", words[2]])
        out.append(["gh", "-*", words[1], "-*", words[2]])
    return out


def slot_verbs(verbs) -> list[str]:
    """Every flag-slot form of every `gh` verb, without the verbs already in `verbs`."""
    have = set(verbs)
    found = {" ".join(form) for verb in verbs for form in slot_forms(verb.split(" "))}
    return sorted(found - have)


def slot_patterns(pattern: str) -> list[str]:
    """The same forms for an opencode pattern written `*gh GROUP SUBCOMMAND...*`."""
    found = re.fullmatch(r"\*(gh .*?)\*?", pattern)
    if not found or " -* " in pattern:
        return []
    return ["*" + " ".join(form) + "*" for form in slot_forms(found.group(1).split(" "))]


def expand(verbs, home: str) -> set[str]:
    """Every rule one list of verbs becomes: each spelling, and each verb behind a wrapper."""
    verbs = list(verbs) + slot_verbs(verbs)
    pref = prefixes(home, verbs)
    rules: set[str] = set()
    for verb in verbs:
        wildcard = is_wildcard(verb)
        for written in spellings(verb, pref):
            rules.add(rule_for(written, wildcard))
        rules |= wrapped(verb)
    return rules


def wall(spec: dict, home: str) -> list[str]:
    rules: set[str] = set()
    # One list. There used to be a `spelled_everywhere` set and a `bare` set,
    # with no written rule for which verb went where, and the bare ones got a
    # single spelling. `gh repo delete`, `gh repo edit`, `gh secret` and
    # `gh pr create` were all bare, and the preamble promises the agent cannot
    # delete anything, change repository settings, or open a pull request
    # elsewhere. Those promises rested on rules that `/usr/bin/gh repo delete`
    # walks straight past. `bare` is still read for older profiles.
    verbs = list(spec.get("spelled_everywhere", [])) + list(spec.get("bare", []))
    rules |= expand(verbs, home)
    pref = prefixes(home, verbs)
    for verb in spec.get("bare_exact", []):
        for written in spellings(verb, pref):
            rules.add(f"Bash({written})")
    for path in spec.get("credential_paths", []):
        rules.add(f"Read({path})")
        tail = path[2:]                      # strip the leading "~/"
        for reader in READERS:
            for form in (f"~/{tail}", f"$HOME/{tail}", f"{home}/{tail}"):
                rules.add(f"Bash({reader} {form})")
    return sorted(rules)


def mixed_rules(rules) -> list[str]:
    """Rules that end in `:*` with a `*` before it: a literal prefix that denies nothing."""
    out = []
    for rule in rules:
        found = re.fullmatch(r"Bash\((.+):\*\)", rule)
        if found and "*" in found.group(1):
            out.append(rule)
    return sorted(out)


def main() -> None:
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    pdir, home = Path(sys.argv[1]), sys.argv[2].rstrip("/")
    spec_file = pdir / "deny.json"
    if not spec_file.exists():
        raise SystemExit(f"render-settings: no deny.json in {pdir}")
    spec = json.loads(spec_file.read_text())

    live = wall(spec, home)
    # The gate's own tool must be unreachable by every spelling, or the receipt
    # it protects is a formality. maintainer-merge lives in ~/.local/bin.
    if "maintainer-merge receipt" in json.dumps(spec):
        # `which` returns None on a first install, before the tool is on PATH,
        # so keying the check on it made the guard inert exactly when the wall
        # is first written. Check the directory install.sh deploys into, which
        # is known regardless, and the resolved one when there is one.
        wanted = {f"Bash({home.rstrip('/')}/.local/bin/maintainer-merge receipt:*)"}
        found = shutil.which("maintainer-merge")
        if found:
            wanted.add(f"Bash({os.path.dirname(found)}/maintainer-merge receipt:*)")
        missing = sorted(w for w in wanted if w not in live)
        if missing:
            raise SystemExit("render-settings: the receipt can be forged by writing "
                             "the full path; missing " + ", ".join(missing))
    if not any(r.startswith("Read(~/") for r in live):
        raise SystemExit("render-settings: no credential path is denied; refusing to "
                         "write a wall that protects nothing")
    if home in json.dumps(spec):
        raise SystemExit("render-settings: deny.json contains a literal home path; "
                         "use ~/ so nothing personal is committed")

    def write(name: str, deny: list[str]) -> None:
        (pdir / name).write_text(json.dumps(
            {"permissions": {"deny": deny}, "enableAllProjectMcpServers": False},
            indent=1, sort_keys=True) + "\n")

    post_pref = prefixes(home, POSTING)
    rehearsal = sorted(set(live) | expand(POSTING, home))
    if len(rehearsal) <= len(live):
        raise SystemExit("render-settings: the rehearsal wall added nothing")
    mixed = mixed_rules(rehearsal)
    if mixed:
        raise SystemExit("render-settings: a rule that ends in :* reads its * literally and denies "
                         f"nothing ({len(mixed)} rules, first {mixed[0]}); write a wildcard verb "
                         "without the :* suffix")
    write("settings.json", live)
    write("settings-rehearsal.json", rehearsal)

    oc = pdir / "opencode.json"
    if oc.exists():
        cfg = json.loads(oc.read_text())
        bash = cfg.setdefault("permission", {}).setdefault("bash", {})
        # Appended last on purpose: opencode evaluates last-match-wins, so a
        # deny added at the end sits on top of any broad allow above it.
        for verb in list(POSTING) + slot_verbs(POSTING):
            for p in post_pref:
                bash[f"{p}{verb}*"] = "deny"
        (pdir / "opencode-rehearsal.json").write_text(json.dumps(cfg, indent=1) + "\n")

    # Cursor takes the same shape under a different name, and CURSOR_CONFIG_DIR
    # points it at a directory of our choosing, which is what makes a
    # per-profile wall possible at all.
    #
    # lib/backends/cursor.sh used to say Cursor has "no per-command deny list",
    # so the backend was restricted to read-only tasks on that premise. The
    # documented configuration has carried `permissions.allow` and
    # `permissions.deny` with Shell(), Read() and Write() patterns for some
    # time. The claim was stale, and a stale claim about containment makes a
    # tool less capable than it is while reading like caution.
    cur = pdir / "cursor"
    cur.mkdir(exist_ok=True)
    def cursor_cfg(verbs):
        return {
            "version": 1,
            "permissions": {
                "allow": [],
                # Shell(<verb>) matches the base command; the args form is
                # Shell(cmd:*). Both are emitted, for the same reason the Claude
                # wall spells every install directory: one spelling is not a wall.
                # The bare form only for a single-word verb. `Shell(git)` denies
                # EVERY git, including the `git log` and `git diff` a review is
                # made of, so deriving it from "git push" would ship a wall that
                # blocks the work rather than the damage. Caught by reading the
                # rendered file rather than by trusting the generator.
                "deny": sorted(
                    {f"Shell({v})" for v in verbs if " " not in v and not is_wildcard(v)}
                    | {f"Shell({v}:*)" for v in verbs if not is_wildcard(v)}
                    # A wildcard verb is written the way the pre-#376 Cursor wall wrote it:
                    # the verb without its trailing `*`, then `:*`. For a verb whose `*`
                    # stands for a method flag, the literal methods are written too, as
                    # that wall had them (`gh api -X DELETE:*` and so on).
                    | {f"Shell({cursor_stem(v)}:*)" for v in verbs if is_wildcard(v)}
                    | {f"Shell({cursor_stem(v)} {m}:*)" for v in verbs if is_wildcard(v)
                       and cursor_stem(v) in METHOD_FLAGS for m in ("DELETE", "PUT")}
                    | {f"Read({c})" for c in spec.get("credential_paths", [])}
                    | {f"Write({c})" for c in spec.get("credential_paths", [])}),
            },
        }
    # Cursor's matcher has not been measured for a `*` inside a command. Wildcard verbs stay
    # in its list rather than being dropped: the wall that shipped before #376 carried them,
    # and dropping them left Cursor with no `gh api` rule at all (#385).
    verbs = list(spec.get("spelled_everywhere", [])) + list(spec.get("bare_exact", []))
    (cur / "cli-config.json").write_text(json.dumps(cursor_cfg(verbs), indent=1) + "\n")
    (pdir / "cursor-rehearsal").mkdir(exist_ok=True)
    (pdir / "cursor-rehearsal" / "cli-config.json").write_text(
        json.dumps(cursor_cfg(verbs + list(POSTING)), indent=1) + "\n")

    print(f"  {pdir.name}: {len(live)} deny rules, {len(rehearsal)} in rehearsal")


if __name__ == "__main__":
    main()
