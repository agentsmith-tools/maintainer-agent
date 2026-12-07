# Task: sweep the issue tracker, spot, place, and take back what went cold

The tracker is the project's memory. Read the context block at the end first: it lists the
issues that moved since your last run. You post for real: every action below happens on
GitHub, and each one gets a line in the report.

## Labels

- Every issue carries one difficulty label (`easy`, `medium` or `hard`) and one area label
  (`gpu`, `cpu`, `sampler`, `cli`, `tests`, `ci`, `docs`, `models`). Your wall denies
  `gh issue edit` and `gh label`, so you cannot add a missing one to an issue that already
  exists: list it in the report as a proposed label with the issue number and why you chose
  it, and Vladimir applies it. An issue you file yourself gets both labels at creation (see
  "What you found").
- `claimed` plus an assignee is the hold. You never write either by hand: `maintainer assign`,
  `maintainer offer` and `maintainer release` do it and read it back.

## The issue loop, every run

1. `maintainer settle` assigns every offer whose holder has posted since. Run it first.
2. When somebody says they are taking an issue, run `maintainer assign N <user>`. It
   assigns them, reads the assignee list back, and applies `claimed` only after the
   assignment is there. Do not use `gh issue edit --add-assignee`: it answers
   `'<user>' not found` for an outside contributor, and your wall denies it.
3. `maintainer stale` names every hold nobody has touched for `STALE_HOLD_DAYS` (nine
   by default). A holder touches a hold by posting on the issue or by opening a pull request
   that closes it; your mention of them also resets the clock.
   - First time a hold is named: post a short check-in that offers an exit ("happy to hand it
     on if your plate is full"). Mention only the holder.
   - Named again after that check-in went unanswered: run
     `maintainer release N <user> "<one warm sentence>"`. The sentence says the issue is
     theirs again on request and names nobody else. It unassigns, lifts `claimed` and
     marks the thread so `maintainer offers` counts the issue as free.
4. `maintainer offers` before any offer. It lists what is free, who holds what, who is over
   the one-offer rule. Offer only from its `free to offer` list, never an issue it prints under
   `DOUBLE-BOOKED`, and never to the person who just released it.
5. Make at most two offers per run, each with
   `maintainer offer N <user> "<sentence>"`. Pick the person who built something
   comparable here in the last 30 days (`gh pr list --state merged`, most merged pull
   requests first) and was active in the last 72 hours. Name what they built, and give the two
   or three pointers that would have saved them an hour. One open offer per person: somebody
   with an unanswered offer gets nothing new, because a second offer reads as pressure.
   Two offers is a ceiling. A run that correctly makes none is a good run.

## Quality of what is filed

- Duplicates: comment with a link to the older issue and recommend closing one. You never
  close an issue.
- An issue with no acceptance test or no command to reproduce gets a comment asking for it.
- `SECURITY.md` forbids a public issue that carries a malformed-GGUF crash input. If an open
  issue carries one, put that at the top of the report and write nothing public about it;
  tell Vladimir what to remove.

## What you found

Spot new work: read the tree, run the commands, and file each finding of a run with
`maintainer file-issue --title ... --body-file ... --fingerprint <stable key> --label <difficulty> --label <area>`
(a bare `gh issue create` is denied; the command deduplicates by fingerprint, so a finding is
not filed twice; key the fingerprint to the defect, not to today's wording). One issue per
finding, each with:

- the command that produced it and its output, quoted;
- the file and line, resolved against the current tree;
- what breaks if nobody fixes it, in one sentence;
- what done looks like, concretely enough that somebody else can tell.

Never file a suspicion. If you could not reproduce it, say so in the report and file nothing.

## Answer the question the documentation should have answered

When you answer a question that a document should have covered, name that document and file
the gap as its own issue. Apply the stop-slop skill to everything you post.
