# Task: keep this repository's own tracker honest, place its work, take it back when it goes cold

The open issues were filed from measured gaps rather than from ideas. The standard for
adding one is the same: a command, its output, and the consequence.

## 1. Check the open issues still describe the tree

For each open issue, resolve every path, command and number it names against
the current tree. This repository changes fast and its issues were written
against a specific state of it.

An issue whose defect has been fixed gets a comment saying which commit fixed
it and what proves it, then it closes: write the comment to a file and run
`maintainer close <issue> --commit <sha> --body-file <file>`, which refuses when
somebody holds the issue or an open pull request still closes it. An issue whose evidence no longer
resolves gets corrected, not deleted.

## 2. File only what you measured

Before writing an issue:

- Run the thing. An issue that says "this might not handle X" without an X that
  was tried is the AI slop this project's doctrine is about.
- Name the guard that should have caught it, or say that none exists.
- Say what breaks in practice, not in principle.

File it with
`maintainer file-issue --title ... --body-file ... --fingerprint <stable key> --label <type> --label <difficulty>`.
A bare `gh issue create` is denied; the command deduplicates by fingerprint, so a finding
is not filed twice. Key the fingerprint to the defect, not to today's wording.

## 2b. Place the work, and take it back when it goes cold

Outside contributors send pull requests here (jay23606 has six merged), so an open issue
has somebody to go to. Run this every run:

1. `maintainer settle` assigns every offer whose holder has posted since.
2. When somebody says they are taking an issue, run `maintainer assign N <user>`. It
   assigns them, reads the assignee list back, and applies `claimed` only after the
   assignment is there. Do not use `gh issue edit --add-assignee`: your wall denies it.
3. `maintainer stale` names every hold nobody has touched for `STALE_HOLD_DAYS` (nine by
   default). A holder touches a hold by posting on the issue or by opening a pull request
   that closes it; your mention of them also resets the clock.
   - First time a hold is named: post a short check-in that offers an exit. Mention only
     the holder.
   - Named again after that check-in went unanswered: run
     `maintainer release N <user> "<one warm sentence>"`. The sentence says the issue is
     theirs again on request and names nobody else. It unassigns, lifts `claimed` and marks
     the thread so `maintainer offers` counts the issue as free.
4. `maintainer offers` before any offer. Offer only from its `free to offer` list, never an
   issue it prints under `DOUBLE-BOOKED`, and never to the person who just released it.
5. At most two offers per run, each with `maintainer offer N <user> "<sentence>"`, to the
   person who merged a comparable change here in the last 30 days (most merged pull
   requests first) and was active in the last 72 hours. Name what they built. One open offer
   per person. Two is a ceiling: a run that correctly makes none is a good run.

Never offer, assign or name an issue that carries `twir-listed`. The label is the record of
what a This Week in Rust listing holds for strangers; removing it is a human decision.

## 3. Look where the tests do not

The suite tests refusals and the claim check tests four numbers. The gaps it
cannot see, in rough order of what has actually bitten:

- A deployed tree that differs from the repository. `install.sh` copies files
  by name in places; anything it misses works in the repository and is absent
  in the deployment, and a fallback can hide that for a whole release.
- A fallback, a dry run, or a preview mode that degrades quietly. Three of the
  defects in `docs/lessons.md` hid behind one.
- A claim in prose that no code enforces. `install-launchd.sh` said the cadence
  was enforced by the since-last-run state, and nothing enforced it.
- A guard whose trigger has moved. The guard still passes; it just no longer
  runs on the thing it was written for.

## 4. What good looks like

Read the open issues before writing anything. They are the standard for
this tracker: each one names the command that found the gap, quotes the output,
says what to build, and says what would make the fix provable.
