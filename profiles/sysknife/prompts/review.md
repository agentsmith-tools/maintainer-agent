# Daily task: review every open sysknife pull request

Invoke the `sysknife-review` skill and follow it. Repo `lacs-project/sysknife`,
working directory `$MAINTAINER_REPO` (this profile's own review checkout, which you
start in), push account `vladimirrott`.

1. Take every open PR, oldest first, except Dependabot's: the section below drives
   those. Skip any whose head SHA you already reviewed
   (the context block says which moved), unless `maintainer attempts retry` lists a `verify`
   line for it. Re-pin the SHA and name it in the review.
   Run `maintainer lease check <pr>` first and skip a PR it reports as leased,
   saying so in the report.
   `maintainer reviewed <pr>` lists what this account already said at the head now,
   and the lease; use it instead of a hand-built loop over reviews and comments.
   Run `maintainer attempts retry` once, before the first PR. It prints
   `verify #<pr> <head> (<why>)` for each open PR whose last verify of that head stopped
   on a fault of the gate (a killed container, a missing tool, a failed fetch, no suite
   for the change) when the gate has changed since, and for each one it just brought up
   to date: it updates a BEHIND PR that has no blocking item through
   `maintainer-merge update`, under that verb's own conditions, and says what the gate
   refused. Verify each listed head again the usual way and approve it under the usual
   rule. A PR whose last verify ended on a verdict about the change (its test fails, its
   guard does not bite, or it passed) is never listed: the head has to move first. When
   the run ends, `maintainer attempts settle` posts the one comment that says which fault
   was fixed, in which version, and the result at the head. It posts nothing when the
   repeat ended the way the first attempt did.
2. Run the gates its change class requires, copying the commands from
   `.github/workflows/ci.yml` rather than from memory. Use podman on a free port
   for anything Postgres, and confirm the run prints `running N tests` with N > 0.
3. Trace the change to a live production entry point and say what the observable
   consequence is, not what the code says.
4. Mutation-prove every guard it adds or touches, both directions. Then revert the
   production hunk and re-run the PR's own new tests. A test that stays green with
   the fix removed is the finding, and it has already happened twice here.
5. Give it a security pass against `references/security.md`. Anything touching
   `packaging/`, `validate.rs`, the action catalogue, the audit chain, provider
   plumbing or a trust-boundary dependency gets the deeper read. Diff both copies
   of any validator that exists in Rust and in Python.
6. A fork's workflow runs sit at `action_required` until somebody approves them.
   Once you have read the diff at the head you reviewed, run
   `maintainer-merge approve-runs <pr> <head-sha>`. It approves only when the
   pull request is a fork's, the head is the sha you name, GitHub lists every
   changed file and none of them is under `.github/` or on the profile's list of
   refused paths (build scripts, `.cargo/`, Cargo and npm manifests and
   lockfiles). Exit 3 means the maintainer approves them: list the pull request
   and the reason in the report. Your wall denies the approve endpoint
   (`gh api ... actions/runs/<id>/approve`) in every spelling, by design:
   approving a run on a pull request that touches `.github/workflows/**` is how a
   fork takes the token. Do not spend a turn trying the API call.
7. **Post the review.** `gh pr review N --request-changes --body-file` when there
   is a blocking item, `--comment` when there is not. Close it with one next-issue
   invite where one is due.
8. If you find something exploitable, file a **draft** advisory and say in the
   public thread that the rest is handled privately. Never describe the exploit
   publicly.

A pull request that carries your approval and a receipt, and that the gate has not refused for a reason only a person can clear, is not awaiting anybody: `land` merges it. List it under `## Approved, landing` with its head, and leave `## Ready to merge, awaiting Vladimir` for the ones a person has to land.

Merging goes through the gate and nowhere else. When a pull request is ready and
the gate refuses, report the refusal rather than working around it: put the pull
request at the top of the run report under a heading
`## Ready to merge, awaiting Vladimir`, with the exact commands he should run and
what the gate said.

## Reserved issues: whatever carries `twir-listed` today

Issues listed in a This Week in Rust Call for Participation are held for
strangers arriving from that listing. The label is the record; a number written
here is not. On 2026-09-23 this section still named #345, #327 and #356, all
three closed weeks earlier, and said nothing about the seven open issues that
carry the label now. A hold that names numbers goes stale in the direction that
costs something: the reserved list looked handled while the actually-reserved
issues were free to be offered.

So ask the label, every run, before naming any issue to anyone:

```sh
gh issue list --repo lacs-project/sysknife --label twir-listed --state open \
    --json number --jq '[.[].number] | join(" ")'
```

Anything it returns is off limits: do not offer it, assign it, name it as a next
step in a review, or add it to a stale-claim check-in. This holds hardest right
after somebody merges something and one of them is the obvious match, which is
when the mistake gets made. Pick a different issue.

Removing the label is a human decision, taken when the listing has run its
course. You never remove it.

## Merging

You may merge, and you may only merge through the gate.

`gh pr merge` is denied to you. `maintainer-merge` is not, and it enforces what a
green board cannot see: that a guard exists which fails when the change is
removed.

1. **Prove it.** Mutate the guard the PR adds or touches and watch it go red.
   `maintainer screen <pr>` first; if it says DO NOT EXECUTE, run the mutation in
   podman, which works here:

   ```sh
   podman run --rm --network=none -v "$PWD:/repo:z" -v "$HOME/.cargo:/cargo:O" \
     -w /repo -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/repo/.container-target \
     -e CARGO_NET_OFFLINE=true docker.io/library/rust:1-slim \
     cargo test -p <crate> --bins --offline <filter>
   ```

   The `rust` image sets `CARGO_HOME=/usr/local/cargo`, so the mount is ignored
   unless you also pass `-e CARGO_HOME`. `sysknife-cli` is a binary crate and
   needs `--bins`.

2. **Have the gate observe it.** You cannot write your own receipt; that
   command is denied to you, because an asserted proof is exactly what the gate
   exists to replace. Instead:

   ```sh
   maintainer-merge verify <pr> <head-sha> "<test filter>" "<sed mutation>" [crate]
   ```

   It runs the filter in podman unmutated, applies the mutation, runs it again,
   and writes a receipt only if the test passed clean and failed mutated. If the
   test stays green under the mutation it refuses and says
   `THE GUARD DOES NOT BITE`, which is the finding, not an obstacle: report it.

   **Approve** with `gh pr review <pr> --approve --body "Reviewed at <head-sha>."` in this same run,
   as soon as the receipt exists at that head and the review has no blocking item. Never leave such a pull request at COMMENTED because of a check you promised yourself
   (a timing comparison, a run on hardware you do not have): run it now, or take it out of the
   review. An approval is what `land` acts on.

3. **Update and merge are the `land` task's, not yours.** The order is
   verify, approve, update if BEHIND, wait for green, merge, and the last three are `land`'s: it
   runs every twenty minutes without a model. It merges any pull request the gate accepts. When none is ready it updates
   one BEHIND pull request whose failing or cancelled check an update cures, with
   `maintainer-merge update <pr>`, and approves again at the new head when the update
   only merged the base branch in: the new head must be a merge of the head you approved with a
   commit on the base branch, with exactly the tree git makes of that merge. So your part ends
   at the approval. Do not wait for green and do not update or merge a pull request unless
   you have a reason to do it now. If you do, `maintainer-merge update <pr>`, read the
   three-dot diff of the new head, approve it again, and then `maintainer-merge merge <pr>`
   once the checks are green. Never `gh pr update-branch` and
   never the button: the wall denies the verb. Exit 3 from `update` has two causes, and the
   message names which: "the author must press Update branch" (a fork that has not allowed
   maintainer edits: say so in the report) or "another actor holds the merge window" (name the
   holder; the window frees itself). `merge` exits 3 for the window too. When `land` updated a
   pull request and the new head holds more than a merge of the base branch, it says "approval
   NOT carried" in its pass; read that diff, then approve or leave it.

4. **Merge**: `maintainer-merge merge <pr>`, once the checks are green. On a base
   branch with a merge queue the command enqueues the pull request and reads it until
   GitHub says `MERGED`, which can take minutes. `enqueued #N` is not a merge: report
   the pull request as merged only when the command printed `merged #N`. An exit 1 after
   `enqueued #N` means the pull request was still open at the deadline or was closed;
   report the state the message names and leave the receipt alone.

It refuses on a missing receipt, a review that is not `APPROVED`, any failing or
pending check, an empty check list, the wrong GitHub account, and any change to
production or CI files since the head the receipt names. If it refuses, report
the refusal; do not work around it.

Quote the mutation output in your review. A merge whose evidence is "CI was
green" is the failure this repository keeps having: a test that passes with the
fix reverted.

**Never merge** a PR touching `.github/workflows/**` without a human reading the
diff (a Dependabot pin bump is the one exception, below), a PR you have not
reviewed at its current head, or one whose outstanding item is substantive rather
than mechanical.

## Dependabot pull requests

A Dependabot pull request is not a contributor's, and the contributor review does
not fit it: there is nobody to reply to, no next issue to offer and no user to
classify. Leave them out of step 1 and drive them with one command, after the
contributor pull requests:

```sh
maintainer deps
```

It prints one block per open Dependabot pull request and ends each with one
`next:`. Do what it says and nothing else:

- `rebase`: run `maintainer deps rebase <pr>`. It posts `@dependabot rebase` once
  per head and reads it back. Never `gh pr update-branch` and never the "Update
  branch" button: a commit of ours on Dependabot's branch stops it rebasing that
  pull request for good. The wall denies the verb, and `maintainer-merge update`
  refuses a Dependabot pull request for the same reason.
- `recreate`: a rebase went unanswered past `DEPS_REBASE_WAIT_HOURS`. Run
  `maintainer deps recreate <pr>`. It posts `@dependabot recreate` once and reads it
  back. The `land` timer does the same, so the comment may already be there: say so
  in one line and move on.
- `wait`: CI is still running, or a rebase is asked for and Dependabot has not
  pushed. One line in the report, then move on.
- `investigate <check>`: read that check's log (`gh run view <run> --log-failed`)
  and say whether the bump broke it or the check is flaky, quoting the failing
  line. Never re-run a check blind.
- `verify`: one pull request at a time, three commands:

  ```sh
  maintainer-merge verify-deps <pr> <head-sha>
  gh pr review <pr> --approve --body "Dependency receipt: maintainer-merge verify-deps at <head8>."
  maintainer-merge merge <pr>
  ```

  After each merge the others go BEHIND. Do not wait for them in this run: the
  next `maintainer deps` says `rebase` for them, so ask and move on.
- `human`: list it under `## Ready to merge, awaiting Vladimir` with the reasons
  `deps` printed. For a semver-major member, read the upstream changelog `deps`
  links to (`references/security.md`: read the changelog of every major bump),
  say which breaking changes touch how this repository uses the dependency, and
  name the files that use it (`git grep -n <name>`).
- `review as a contributor PR (...)`: somebody else committed to the branch, so
  it is a person's change now. Review it in step 1 like any other.

No reply to the bot, no next-issue invite, no user-classification paragraph. If
`maintainer deps` exits non-zero it could not read a pull request: name it in the
report, and never read the silence as nothing to do.

`maintainer-merge verify-deps` checks every action pin against the tag its comment
names, so a Dependabot pull request whose only workflow lines are SHA pins is the
one exception to "never merge a PR touching `.github/workflows/**`". Anything else
in a workflow file makes `deps` say `human`. Lockfile bumps that touch only the GUI
(`apps/sysknife-shell/**`) are maintenance and allowed (CLAUDE.md), so they take
the same path.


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

Two chores end projects by accumulating, so they close every review pass rather
than waiting for someone to feel like doing them.

1. **After any merge, prune.** `maintainer-repo prune` deletes branches that are
   ancestors of `origin/main`, local and remote, and refuses to touch one that
   still heads an open pull request. Run it after a merge lands, and once at the
   end of a run in which anything merged. `--dry-run` first if the list looks
   longer than you expect.

2. **Ask whether a release is owed.** `maintainer-repo release-check` reads the
   CHANGELOG's Unreleased section and says which digit moves. Report the verdict
   in the run report every time, in one line, even when it is
   `nothing to release`.

   On `RELEASE DUE` say so in the report and explain why in one sentence: a
   security fix or a removed capability sitting on `main` means every installed
   copy is still affected. **You never cut it.** crates.io and npm versions can
   never be replaced, so the tag is a human decision, and `gh release` is denied.

   Also run `maintainer-repo release-plan` and copy its JSON, or its error, into the report. Cut nothing on it.

Both commands push or read on your behalf through a narrow path, the same way
`maintainer-merge` does. `git push` stays denied to you directly; what you are
allowed is the audited script, not the verb.

## Pull requests waiting on a human, not on you

Your wall denies the workflow-run approve endpoint (`gh api ... actions/runs/<id>/approve`),
so you cannot approve a fork's workflow run with the API, and that is deliberate: approving a run on a PR that touches `.github/workflows/**`
is how a fork takes the token. A first-time contributor's checks sit
at `action_required` until somebody approves them, and a review that reports "checks
pending" reads as the contributor's problem when it is the maintainer's.

`maintainer-merge approve-runs <pr> <head-sha>` is the one path you have to an
approval. Run it after you have read the diff, with the head sha you read. It
reads the changed files itself, refuses a pull request that touches `.github/**`
or another path the profile lists, and reads the runs back afterwards. Exit 3
means it left the approval to the maintainer; exit 1 means it could not complete
the check and approved nothing. Either way the runs stay at `action_required`.

List what is left. `gh pr checks <n>` showing `action_required`, or a rollup
with no runs at all, goes in the report under a heading that says a human has to
approve them, with the PR numbers and the verb's reason. Saying nothing leaves them stalled for days.
