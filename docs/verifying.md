# Verifying a pull request

`maintainer-merge verify` earns the receipt that `maintainer-merge merge` asks
for. It proves one thing: a test fails when the guard it names is removed. A
green board cannot show that, so verify runs the test twice, once on the pull
request as it is and once with a mutation applied, and records a receipt only if
the first run passes and the second fails.

```sh
maintainer-merge verify <pr> <head-sha> <test-filter> <sed-mutation> [suite]
```

## What it does

1. Takes a per-pull-request lock, so two verifies of one pull request cannot
   build the same workspace side by side.
2. Reads the changed paths and picks a suite from the profile's `verify.d/`:
   the one you named, or the one suite that covers every changed path, or the
   one that covers every production path. When none does, it refuses and prints
   which suite covers which path, instead of running the wrong one.
3. Fetches the pull request head, checks it is the sha you named, extracts it to
   a scratch directory, and refuses a tree with a symlink that points outside
   itself.
4. If the suite defines `suite_prefetch_command`, runs it once with a network
   (the rust suite runs `cargo fetch --locked`), so a dependency bump can find
   the crates it names. The runs that execute tests never have a network.
5. Runs `<test-filter>` in a container: `--network=none`, `--cap-drop=ALL`,
   `--read-only`, `no-new-privileges`, a `/tmp` tmpfs, and the memory, CPU,
   process and time limits in [configuration](configuration.md). It must pass,
   and `suite_ran` must count at least one test that executed.
6. Applies `<sed-mutation>` to the files matching `suite_mutate_glob`. The
   mutation must change at least one file, and one the profile calls
   production (`PROD_GLOBS`), or the receipt would say a test notices its own
   edit.
7. Runs the container again. It must fail. A container that was killed (memory,
   timeout) is reported as that, never as a guard that bites or a contributor
   whose test broke.
8. Writes a signed receipt of kind `observed` under the state directory, with the
   first failing line of the mutated run.

`verify-deps <pr> <head-sha>` is the path for a pull request that only bumps
dependencies or pins: there is no guard to mutate, so the gate classifies the
diff and checks pins and image digests instead. `verify-part` proves one suite's
share of a diff that no single suite covers, and `merge` checks that the parts
add up to every production path.

`verify-workflows <pr> <head-sha>` is the path for a change under
`.github/workflows/` that is only blank lines, whole-line comments and action
pins. It reads the changed files from the API's file list, reads each file
whole at the head, and checks each pin against its tag the way `verify-deps`
does. As with `verify-deps`, a pin moved to any valid tag of the same action
earns a receipt, a downgrade to an older verified tag included, because the issue
allows it: the verb checks that the tag resolves to the SHA and that the action
stays the same, and does not check that the version goes up. Only `.yml` and
`.yaml` files count as workflow files. Any other file under `.github/workflows/`
(a script, say) is not covered by this receipt and exits 3, in the verb and, as a
path beside a workflow receipt, in `merge`. No suite runs to write the receipt,
so `merge` takes it only for a pull request whose every changed path is a
workflow file; a doc or any other path beside the pin bump exits 3, even when a
suite covers it.

The verb reads the files with a reader written for plain workflow YAML, not with
a YAML library. For every changed file it fetches the file at the head, rebuilds
the file at the base from the head and the patch (a patch that does not fit the
head exits 1), and reads both. The two files must hold the same lines, with
three exceptions: blank lines, whole-line comments outside a block scalar, and
the `uses:` line of a step whose action stays the same and whose ref moves to a
40-hex SHA that names a tag in its comment, which GitHub must resolve to that
SHA. Every other difference leaves a line with no counterpart and refuses: a
changed value, an added, removed or moved key, a changed `${{ }}` expression, a
comment inside a `run: |` block (it is shell), a changed indentation. The
lines are compared in order, so a key that moves refuses even when its text is
the same.

The reader refuses a file it cannot read as plain, on either side, even when the
change itself is a comment. The reasons, each a row of the shared case table:

- a control character, a Unicode line break or a replacement character;
- a document marker or directive (`---`, `...`, `%`), which covers a second
  document;
- a line that is not a mapping entry or a sequence item, or that is indented
  past the key of the value before it and so may go on from that value;
- an anchor, an alias, a tag, a merge key or another YAML indicator at the start
  of a value;
- a quoted string or a flow collection that does not end on its line;
- a colon and a space inside a value;
- a key repeated in one mapping;
- a line that does not line up with the levels above it: a dedent to a column no
  open level holds, a level deeper than a line that holds a value or a block
  scalar header, a line of a block scalar between its column and the column of
  its first line, a sequence item at the column of a mapping key that has a
  value, or a mapping key at the column of a sequence item (a sequence at the
  column of the key before it, when that key has no value, is plain YAML and
  stays);
- a file with no YAML content, which includes an empty answer from GitHub.

A block scalar (`|` or `>`) is read as text: its lines are compared as they
are, and a comment line inside one counts as a changed line. The refusal names
the file, the side (base or head), the line and the reason, and exits 3. A
`uses:` pin bump that passes the comparison still goes through the tag check.

## A suite

A profile's `verify.d/<name>.sh` is sourced by the gate and defines functions.
The file name is the suite name.

| function | required | what it answers |
|---|---|---|
| `suite_covers <path>` | yes | does this suite run that path |
| `suite_image` | yes | the image to run in |
| `suite_command <filter>` | yes | the shell command to run in the container |
| `suite_mutate_glob` | yes | one glob per line, the files a mutation may touch |
| `suite_ran <log>` | yes | how many tests the clean run executed, read from its log |
| `suite_needs` | no | binaries the image must contain; `maintainer-doctor` checks them |
| `suite_named_only` | no | defined means the suite runs only when named, never by inference |
| `suite_requires <runtime>` | no | refuse a runtime the suite cannot use |
| `suite_podman_args <runtime> <tree>` | no | extra container flags, one per line |
| `suite_prefetch_command`, `suite_prefetch_guard` | no | the networked fetch, and a host-side check that runs first |
| `suite_memory`, `suite_cpus`, `suite_pids`, `suite_tmpfs` | no | this suite's own resources, above the profile and below `MAINTAINER_VERIFY_*` |

The magent profile has a suite named `characterization` that runs one case file of
`tests/characterization/` through `tests/run-characterization.sh`. The gate's
filter argument is the case file name, and it must match
`^[a-z]+-[a-z0-9-]+\.sh$` and exist. The suite defines `suite_named_only`, which
tells `pick_suite` and `coverage_map` never to infer it: it covers the same
`bin/` and `lib/` paths as the `shell` suite, so you name it:

```sh
maintainer-merge verify <pr> <sha> <case-file> '<sed>' characterization
```

Use it for a change to the orchestrator, the backends, the failure-shape
classifier, the installers, the doctor or the repo tool, which
`tests/run-tests.sh` does not pin. CI runs the characterization runner as
its own job; the pre-commit hook does not, because the cases take about 155 s.
The suite also covers the five repository checks (`scripts/check_claims.sh`,
`scripts/shellcheck-sweep.sh`, `scripts/verify-action-pins.sh`,
`evals/run-evals.sh` and `tests/containment-probe.sh`), because the
`checks-*.sh` cases run them.

The magent profile also has a `rust` suite for the Cargo workspace under `rust/`. Its
filter is one test name fragment, as `cargo test` takes it. The clean run is
`cargo test --offline --locked --workspace <filter>` with no network, in the image
`rust.Containerfile` builds: the toolchain that `rust/Cargo.toml` names as
`rust-version`, plus git, python3 and procps, which the workspace's tests start.
Mutations go to `*.rs`. The suite refuses a tree whose `rust-version` differs from
the image's toolchain with `required tool is missing`, which the gate reads as its
own environment, so a toolchain bump needs the recipe change and a rebuilt image
first.

The offline run needs the crates `rust/Cargo.lock` names, so the gate first runs
`cargo fetch --locked` in a container that has a network and compiles nothing.
Cargo's home in both containers is a scratch directory outside the tree, and the
gate mounts no `~/.cargo` from the host. Before the fetch gets its network, the
suite refuses a tree that carries a `.cargo` (file, directory or link) or a
`rust-toolchain` file, and a lockfile that names a source other than crates.io.
Cargo reads `config.toml` and the older `config` from a `.cargo` directory, and
`[source.crates-io] replace-with` there sends the download to a host the pull
request chose while `Cargo.lock` stays untouched (#79).

The suite claims what `cargo test` compiles or opens under `rust/`: sources, test
files, manifests, `Cargo.lock` and the golden and fixture files. It leaves out
`rust/README.md` (the docs suite covers it), `clippy.toml`, `rustfmt.toml`,
`rust/scripts/` and the shell and Python scripts beside the tests, because no test
runs them. It does not call `scripts/rust-gate.sh`. A receipt answers one
question: does one test pass, and then fail under one mutation. The gate's
rustfmt and clippy steps would fail a mutated run for a moved line break or a new
warning, and that failure would read as a bite. CI runs the whole gate on every
pull request, and a receipt from this suite says nothing about the steps of the
gate beyond the tests.

The suite has two limits. A mutation that stops the tree compiling fails the
mutated run as a failing test does, in this suite and in the sysknife `rust`
suite; the receipt's `observed_failure` then holds the compiler's `error[E...]`
line, and a reviewer should read it. And `rust/*` is not in the magent profile's
`PROD_GLOBS`, so a Rust-only receipt does not require the mutation to land in a
file the pull request changed, and a push to `rust/` after the receipt does not
invalidate it.

The mojo-dllm profile has three suites, each in an image built from the
recipe beside it; `maintainer-doctor` prints the build when an image is missing.

- `python` runs `pytest` on its filter: `tests/python`, a file under it, or
  `file::test`. Any other filter runs nothing and exits 64.
- `docs` runs markdownlint over CI's globs at CI's version, then
  `scripts/bench_table.py --check`. It ignores the filter. markdownlint gets
  `main`'s `.markdownlint.json` through `--config`, from the image, with no
  rule or plugin module. markdownlint-cli2 still loads any configuration it
  finds in the tree, and imports the `.cjs` and `.mjs` forms, so the run
  refuses a tree carrying a markdownlint configuration other than the root
  `.markdownlint.json` and names the file. A root copy that differs from the
  image's is refused as the environment, like a lock.
- `mojo` takes one `tests/test_<name>.mojo`. The unmutated run is CI's mojo job
  on the CPU: the format check, the `-Werror` build and every CPU test with its
  pins. The mutated run builds and runs the named test alone, so a mutation that
  only moves layout, or adds a warning to a file the test does not import,
  cannot fail it. The command tells the runs apart by the git index the gate
  seeds before the clean run.

The python and mojo images hold `main`'s `uv.lock` at the commit their recipe
names, and no suite claims `pyproject.toml`, `uv.lock` or `mojo-dllm.lock`, so a
pull request that changes one gets no receipt. A tree whose lock pins other
packages than the image holds is refused with `required tool is missing`, which
the gate reads as its own environment, so after `main` moves its lock the
recipe's commit and checksums have to follow before those trees can be proved.
No suite covers the GPU code (`src/mojo_dllm/gpu/`, `tests/gpu/`).

`suite_ran` cannot be generic: cargo prints `test result: ok. N passed`, and a
shell test prints whatever its author chose. A suite that cannot say how many
tests ran gets no receipt, because a filter that matches nothing passes.

A profile with no `verify.d/` gets no merge. Copy
`profiles/_template/verify.d/shell.sh` and change the five required functions.

## After the receipt: bringing a BEHIND branch up to date

`merge` refuses a pull request that is `BEHIND` its base, because its checks
describe a tree that is not the one being merged. When the pull request is
approved and that is the only thing missing, the agent runs
`maintainer-merge update <pr>`. The order is: verify, approve, update if BEHIND,
wait for green, merge.

`update` applies the same receipt checks `merge` does (signature, the pull
request the receipt names, its kind, coverage of the production paths, and the
tree-merge comparison that lets GitHub's own merge commit pass), so a branch
nobody verified is not updated. It asks GitHub to update the branch pinned to the
head it checked, then reads the pull request back until the head has moved and the
state is neither `BEHIND` nor `UNKNOWN`. The update starts the required checks
again; `merge` refuses until they pass. A fork whose author has not allowed
maintainer edits exits 3, and the author presses the button.

## A pull request the gate could not verify: verified again when the gate changes

A verify can stop for a reason that is the gate's and not the pull request's: the container was killed, a tool the
suite needs is missing, the dependency fetch failed, or the profile has no suite for the files. The pull request
then has no receipt, nothing in its own text says why, and nothing changes for it until its head moves. A review run
used to skip it for that reason, so a fix of the gate never reached the pull request it had held.

Each `maintainer-merge verify` that reaches a verdict now writes `verify-attempts/<pr>.json` in the state directory,
through `maintainer attempts record`. It holds the head that was verified, the class of the ending (`pass`, `env`,
`no-suite` or `fail`), the fingerprint of the gate that ran, and the time. A run that a signal ended in the middle of
a container reached no verdict and writes nothing. The fingerprint is one hash of the deployed build: the version and
commit in `VERSION`, the hash of `RUST_STAMP`, and each `verify.d/*.Containerfile` recipe. It leaves out when and from
where the build was installed, so a reinstall of the same tree repeats nothing.

`maintainer attempts retry` is the first question of a review run. It lists a pull request for verification when the
record is for the head it has now, the class is `env` or `no-suite`, and the fingerprint is not the gate's now. The
review prompts skip a pull request whose head they already reviewed, unless this command lists a `verify` line for it.
The repeat writes its own record with the new fingerprint, so a pull request that fails the same way under the same gate
is not listed again, and a `pass` or a `fail` is never listed: the first has a receipt, and the second is a verdict about
the change that only a new head can alter.

A `BEHIND` pull request is brought up to date through `maintainer-merge update` when this account's last review is of
the head it has now and is `APPROVED`. A `COMMENTED` review is not enough: on a base that requires one review, `update`
needs an approval at the head, so it would refuse and the pull request would wait for a verify it cannot get. A `COMMENTED`
pull request that is `BEHIND` is left as it is, and `retry` lists it for its verify at the head it has (`no attempt on
record`) when it has no record and no receipt; when its record says `env` or `no-suite` under the gate as it is now, `retry`
prints `#<pr>: its verify ended <class> and it is BEHIND, so its author has to merge main first` instead, because that
pull request is not updated by this account and needs `main` from its author before it can be verified; `land` updates it after the approval. A last review of
`CHANGES_REQUESTED` is a blocking item, and so is a review of an older head or none at all. `update` keeps every condition
it has (an approval at the head, a fresh receipt, the merge window, the lease). The new head has no receipt, so the record says `behind` and the next `retry`
lists that head to be verified. A refusal by the gate is printed with its reason and the pull request is left as it
was.

When a repeat ends in another class than the attempt before it, `maintainer attempts settle` posts one comment on the
pull request: which fault was fixed, in which version, and the result at the head. It carries a marker, so it is
posted once, and it is not posted when the outcome is the same. The record grants no authority: `merge` reads receipts
and reviews, never this file.

## Before the checks run: approving a fork's workflow runs

GitHub holds the workflow runs of a first-time contributor's fork pull request at
`action_required` until a maintainer approves them. A run executes the workflow code
of the head it belongs to, so an approval is the moment a stranger's code runs with
the repository's CI. `maintainer-merge approve-runs <pr> <sha>` is the one path an
unattended run has to it. The deny wall refuses the raw call
(`gh api ... actions/runs/<id>/approve`, in every flag order), and the verb makes it
from inside the script, after these checks:

- `<sha>` is 40 lower-case hex digits and is the head GitHub reports. The head is read
  before and after the changed files, so a push that lands in between refuses.
- The pull request is open and comes from a fork.
- Every changed file is read (the count equals `changed_files`, no path repeats), and
  neither `filename` nor `previous_filename` is in a `.github` directory (at the root
  or below another directory) or matches a glob of `APPROVE_RUNS_DENY_GLOBS`. Paths are compared in lower case in their raw and their
  normalised form. A rename away from a refused path counts as touching it.
- The base branch passes three reads, made at this call and before the run list, so a
  repository that fails one is refused even when no run waits. No workflow file under
  `.github/workflows` names `pull_request_target` or `workflow_run` (a text match in any
  letter case, so a comment trips it). Every workflow file has a top-level `permissions:`
  block: a line that starts with `permissions:` in column 0, so a block inside a job does
  not count. The default workflow token of the repository (`actions/permissions/workflow`)
  is `read`. The verb refuses with exit 3, and names what it could not read, when the listing cannot
  be read or names no workflow file, when a workflow entry is not a plain file, when a
  workflow file cannot be read, and when the setting is neither `read` nor `write`.
- The held runs of that head are read whole: the number read equals `total_count`.
  Only a run of that head, of event `pull_request`, from the pull request's own head
  repository is approved. The others are listed and left to the maintainer.
- The profile sets `APPROVE_RUNS=1`.

After the POSTs the verb reads the runs again and says the runs were approved only
when none of them is still at `action_required`. A refusal because of a path or the
profile exits 3 and the maintainer decides. A fact the verb could not read, a head that
moved or a count that does not add up exits 1 and approves nothing.

The verb reads paths, not contents. A pull request that changes only sources, tests or
docs still has its own code run by CI once approved, and the verb does not judge that
code. What limits it is the workflow token: the profile enables the verb only where
no workflow uses `pull_request_target` or `workflow_run`, each declares its
permissions, and the default token is read-only. The verb checks those three facts at
every call, `maintainer-doctor` reports them for every profile that sets
`APPROVE_RUNS=1`, and each `profile.env` records what was read and when.

## The merge window

One merge to the base branch makes every other approved pull request `BEHIND`. An
interactive session and a timer run that each updated and merged a different pull
request in the same minutes therefore undid each other's work (issue 315). The merge
window is one lease for the whole repository, beside the per-pull-request leases:
whoever holds it is the only actor `update` and `merge` let go on.

```sh
maintainer lease check   --window
maintainer lease take    --window [--ttl DURATION] [--for NOTE]
maintainer lease release --window
```

It is stored in `leases/window.json` with the file format, the mutex, the expiry and
the holder of a pull request lease, and `--ttl` defaults to `MERGE_WINDOW_TTL_SECONDS`
(1800). `update` asks for it after every other condition holds. `merge` asks for it
before its last two reads, the `ready-to-merge` label of a pull request of the gate
account's own and the required checks of path B, so that those reads sit next to the
merge and the wait for the window does not. Both ask before they write anything.
Held by another actor, they exit 3 and name the holder, the note
(`update #12` or `merge #12`) and when it expires. A window nobody holds, an expired one
or one the actor already holds is taken with the note `update #N` or `merge #N`. A window
that cannot be read refuses with exit 1, because a window that could not be read is neither
free nor held.

A successful `update` keeps the window, so the `merge` that follows passes it; `merge`
releases it once `gh pr merge` succeeds. A refusal, a failed `gh pr merge`, a refused PUT
or a read-back that cannot confirm the update gives back a window that call took, and
leaves one the actor held from an earlier call. At `POST=off` both verbs check the window and
print what they would take. `verify` and `show` never touch it. On a branch with a merge queue
`merge` holds the window until the pull request reads `MERGED` (see the next section).

Two limits. Two interactive sessions share the holder name `interactive` until the
lease holder carries a per-session id (issue 194, gap 2), so the window separates a timer
run from an interactive session and does not separate two terminals. And a merge made in the
GitHub web UI, or with a bare `gh pr merge`, never reaches `maintainer-merge`, so it
bypasses the window.

## A branch with a merge queue

On a base branch whose rules include a merge queue, `gh pr merge` does not merge. It adds the pull
request to the queue and exits 0, and GitHub lands the pull request when the queue's group has built
and passed (about 90 seconds on the scratch repository of lacs-project/sysknife#875). A gate that
printed `merged #N` on that exit status would report a merge that had not happened and spend the
receipt of a pull request that might never land.

`merge` therefore reads the rule types of the base branch before it takes the window:
`gh api repos/<slug>/rules/branches/<base>`. A rule of type `merge_queue` (the GitHub REST docs,
"Get rules for a branch", https://docs.github.com/en/rest/repos/rules#get-rules-for-a-branch)
means a queue. A read that fails refuses, because whether the branch has a queue is then unknown and
guessing "no" runs the wrong merge. An empty list from a read that worked means no queue, and the merge
is what it was.

Under a queue `merge` keeps every other condition. It calls
`gh pr merge --squash --match-head-commit <head>` without `--delete-branch`, because `gh` refuses that
flag on a branch with a merge queue: deleting the head branch before the group lands can close the pull
request and drop it from the queue. The repository's delete-branch-on-merge setting removes the branch
after the merge. It prints `enqueued #N` and reads the state of the pull request every
`MERGE_QUEUE_POLL_SECONDS` (20) for at most `MERGE_QUEUE_WAIT_SECONDS` (1500). Only a read that shows
`MERGED` lets it print `merged #N`, say that the pull request closed no issue, spend the receipt and give
back the window. The window stays held through the wait, so no other actor updates or merges meanwhile.

A pull request still `OPEN` at the deadline, or `CLOSED`, exits 1 and names the state it saw. The receipt
stays, and a window this call took goes back; a window held from an earlier `update` is left alone. A read
that fails counts as "not yet" and never as `MERGED`. `gh` has no field that says whether an `OPEN` pull
request is still in the queue, so one that left the queue shows as `OPEN` until the deadline.

`POST=off` prints that it would enqueue and wait, and waits for nothing.

A queue does not stop a pull request from being `BEHIND`. On lacs-project/sysknife the base also wants an
up-to-date branch, so every merge makes the next approved pull request `BEHIND`, and `update` used to refuse
there with "this branch uses a merge queue; the pull request is not BEHIND" while `merge` refused the same
pull request as `BEHIND`: nothing could move it (sysknife#914, 2026-12-10). Both now follow the state.
`update` does not read the rules at all and brings a `BEHIND` branch up to date on any base. `merge` accepts
`BEHIND` only under a queue, because the queue builds each group on the tip of the base and tests that, so
the checks of the old tree are not what lands; on a base without a queue `BEHIND` still refuses. It reads the
rules for that state, and once more for the landing, as it does for every state.
