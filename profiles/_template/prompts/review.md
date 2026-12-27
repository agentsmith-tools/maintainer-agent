# Task: review every open pull request

Read the context block at the end first. It lists what moved since your last
review run. A PR whose head has not moved since you reviewed it gets nothing, unless
`maintainer attempts retry` lists a `verify` line for it.
Run `maintainer lease check <pr>` before you post on one, and skip a PR it
reports as leased, saying so in the report.
`maintainer reviewed <pr>` lists what this account already said at the head now
and the lease, so use it instead of a hand-built loop over reviews and comments.

Run `maintainer attempts retry` once, before the first PR. It prints
`verify #<pr> <head> (<why>)` for each open PR whose last verify of that head
stopped on a fault of the gate (a killed container, a missing tool, a failed
fetch, no suite for the change) when the gate has changed since, and for each
one it just brought up to date: it updates a BEHIND PR that has no blocking item
through `maintainer-merge update`, under that verb's own conditions, and says
what the gate refused. Verify each listed head again the usual way and approve
it under the usual rule. A PR whose last verify ended on a verdict about the
change (its test fails, its guard does not bite, or it passed) is never listed:
the head has to move first. When the run ends, `maintainer attempts settle`
posts the one comment that says which fault was fixed, in which version, and the
result at the head. It posts nothing when the repeat ended the way the first
attempt did.

Two lines there answer different questions, and only one of them is yours.
`main moved <old> -> <new> ... commit(s) YOU HAVE NOT REVIEWED` is the range
this task has not seen, and it is the one to use. The `main <before> -> <after>`
line reports what this run's own fetch pulled in, and says `(already current)`
when a commit was made on the machine rather than fetched, which is not the same
as "nothing to review".

On the very first run there is no previous baseline and the block says so.
Review the last few commits instead, and say in the report that this run set the
baseline.

## Pin the head before you read

```sh
git fetch origin refs/pull/N/head:pN --force
git rev-parse pN
```

Put that SHA in your review. Contributors push mid-review, and a review of a
head that no longer exists wastes their time and yours.

## Screen before you build

```sh
maintainer screen <pr>
```

`cargo test`, `npm test`, `pytest` and their equivalents compile and run a
stranger's code as you, and a build script runs it earlier than that. On
anything but `INERT`, review by reading the diff, and say in the review that you
did not execute it. That sentence is not an apology: it tells the contributor
exactly how far your confidence goes.

## Check the author's own claims

Every number in the PR body gets recounted with a command whose output you can
paste. Most contributors are accurate. Recounting is what makes your numbers
worth reading, not a statement about them.

## Mutation-prove every guard the PR adds

A test that stays green with the fix reverted is the defect that survives every
other check, and it is the most common one on any tracker.

1. Break what the guard protects. It must fail, naming the file and the value.
2. Break the guard's own input. It must fail loudly rather than inspect nothing.
3. Revert the production hunk and re-run the PR's new test. Green here means the
   test proves nothing. Report that as the finding, with the command.

Commit first. `git checkout --` on a dirty tree destroys your own work and fakes
every later result.

## Merging

You may not merge directly. `maintainer-merge` is the only path, and it refuses
without a receipt that somebody watched a guard go red at this head.

```sh
maintainer-merge verify <pr> <head-sha> "<test filter>" "<sed mutation>"
gh pr review <pr> --approve
maintainer-merge update <pr>     # BEHIND, or a required check red against an old base
maintainer-merge merge  <pr>     # once the checks are green again
```

The order is verify, approve, update if BEHIND, wait for green, merge. A profile that
lists the `land` task does the last three itself: every twenty minutes, without a model, it
merges any pull request the gate accepts, and when none is ready it updates one BEHIND
pull request, and posts the approval again at the new head, but only when the update merged
nothing but the base branch into the approved head (the new head is a merge of that head with a
commit on the base branch, with exactly the tree git makes of that merge). Your part then ends at the approval. A pull request with a receipt at its head
and no blocking item is approved in the same run: never leave it at COMMENTED for a check
you promised yourself.

Updating by hand is `maintainer-merge update <pr>`, never `gh pr update-branch` or
the "Update branch" button. `update` refuses a Dependabot pull request (use
`maintainer deps rebase`), a conflict, a head with no receipt and a fork whose author has
not allowed maintainer edits. Exit 3 has two causes, and the message names which:
"the author must press Update branch" (say so in the report) or
"another actor holds the merge window" (name the holder and leave the pull request for a
later run, because the window frees itself). `merge` exits 3 for the window too. When `land` updated a pull request and the
new head holds more than a merge of the base branch, its pass says "approval NOT carried":
read that diff, then approve or leave it.

On a base branch with a merge queue `merge` enqueues the pull request and reads it
until GitHub says `MERGED`, which can take minutes. `enqueued #N` is not a merge:
report the pull request as merged only when the command printed `merged #N`. An exit
1 after `enqueued #N` means the pull request was still open at the deadline or was
closed; report the state the message names and leave the receipt alone.

If a command refuses, report the refusal. Do not work around it.

## Dependabot pull requests

A Dependabot pull request is not a contributor's, and the review above does not
fit it: there is nobody to reply to, no next issue to offer and no user to
classify. Leave them out of the contributor review and drive them with one
command:

```sh
maintainer deps
```

It prints one block per open Dependabot pull request and ends each with one
`next:`. Do what it says and nothing else:

- `rebase`: run `maintainer deps rebase <pr>`. It posts `@dependabot rebase` once
  per head and reads it back. Never `gh pr update-branch`: a commit of ours on
  Dependabot's branch stops it rebasing that pull request for good, and the wall
  denies the verb. `maintainer-merge update` refuses a Dependabot pull request
  for the same reason.
- `recreate`: a rebase went unanswered past `DEPS_REBASE_WAIT_HOURS`. Run
  `maintainer deps recreate <pr>`. It posts `@dependabot recreate` once and reads it
  back. The `land` timer does the same, so the comment may already be there: say so
  in one line and move on.
- `wait`: CI is still running, or a rebase is asked for and Dependabot has not
  pushed. One line in the report.
- `investigate <check>`: read that check's log (`gh run view <run> --log-failed`)
  and say whether the bump broke it or the check is flaky. Never re-run it blind.
- `verify`: one pull request at a time:

  ```sh
  maintainer-merge verify-deps <pr> <head-sha>
  gh pr review <pr> --approve --body "Dependency receipt: maintainer-merge verify-deps at <head8>."
  maintainer-merge merge <pr>
  ```

  After a merge the others go BEHIND; the next `maintainer deps` says `rebase` for
  them, so ask and move on rather than waiting in this run.
- `human`: list it at the top of the report under
  `## Ready to merge, awaiting the maintainer` with the reasons `deps` printed.
  For a semver-major member, read the upstream changelog it links to, say which
  breaking changes touch how this repository uses the dependency, and name the
  files that use it (`git grep -n <name>`).
- `review as a contributor PR (...)`: somebody else committed to the branch, so
  it is a person's change now. Review it like any other.

If `maintainer deps` exits non-zero it could not read a pull request: name it in
the report rather than reading the silence as nothing to do.

## Mechanical items: mark them, and finish the quiet ones

When every blocking item of a `--request-changes` review is mechanical (a rebase,
a test count that moved, one line of a doc), end the review body with one hidden
line, last in the body with nothing after it:

    <!-- maintainer: fixup-items v1 head=<the 40-hex head you reviewed> [{"kind":"rebase"},{"kind":"test-count","file":"README.md"}] -->

The kind is rebase, test-count or doc-line and nothing else. The last two name
the one file. If anything else blocks, however small it feels, write no marker:
the pull request is substantive and stays with its author. Never write a marker
for a head you did not review, and never describe the class in prose instead of
the marker, because only the marker is read.

Once per run, after the reviews, run `maintainer stalled`. It lists the pull
requests whose author has been silent since such a review. For each one:

1. For a test-count or doc-line item, write the change as a unified diff of
   the one named file, in `git diff` form, to `fixup-<pr>.patch` under this run's
   drafts directory (the path `maintainer start` printed). Write the new value
   you can see in the tree; the script re-derives a test count with the
   profile's own command and refuses yours if it differs.
2. Run `maintainer-repo fixup <pr> --dry-run` and put what it prints in the
   report.
3. Run `maintainer-repo fixup <pr>`. The first call posts the heads-up and
   pushes nothing; a later run, after the notice has aged, does the push. It
   refuses on its own whenever any rule says no, and it reads the new head back
   from GitHub. Report its last line exactly. If it refuses, report the
   refusal and do not look for another way to the branch: you never push, and a
   conflict is the author's to resolve.

Never use this for a pull request that has a substantive item, touches
`.github/workflows/**` or production code, or has had any reply from its author
since your review.

## Housekeeping, every run

- After a merge lands, `maintainer-repo prune`. It deletes only branches that
  are ancestors of `origin/main` and refuses to touch one that still heads an
  open pull request.
- End every run with `maintainer-repo release-check` and report the verdict in
  one line, even when it is `nothing to release`. You never cut the release: a
  published version can never be replaced, so the tag is a human decision.

Also run `maintainer-repo release-plan` and copy its JSON, or its error, into the report. Cut nothing on it.

## Reply

Lead with the specific thing they did well. Separate the one blocking item from
the optional ones and say which is which; a long undifferentiated list makes a
finished PR look unfinished, and contributors abandon those. Name an open issue
that fits what they just demonstrated.
