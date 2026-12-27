# Changelog

Every entry names what changed and, where it was a defect, the measurement that
found it. [`docs/lessons.md`](docs/lessons.md) carries the long form.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
this project uses [semantic versioning](https://semver.org/spec/v2.0.0.html).
While the major version is 0, a change that removes a capability moves the
middle digit.

## [Unreleased]

### Added

- **A release can be cut from the Actions tab.** `release.yml` takes a version and a full commit SHA. It stops at a
  commit main was never at, a version that is not the newest one in that commit's CHANGELOG, entries left under
  `[Unreleased]` there or a tag that names another commit. Otherwise it runs the gates on that commit, pushes an
  annotated tag and publishes the CHANGELOG section. A pushed `v*` tag works as before.

### Changed

- **`CLAIM_STALE_DAYS` is gone; `claims` reads `STALE_HOLD_DAYS` (#431).** With 7 days for one and 9 for the other,
  `claims` asked for a check-in on days 7 and 8 of a quiet hold while `stale` did not name it.

### Fixed

- **`claims` no longer asks for a check-in on a hold whose holder has an open pull request for it (#431).** It read
  only the age of the holder's last comment, so #251 read as stale with PR #391 waiting on a review. It now
  prints `active; working in PR #N`, and `stale` skips the same hold as before.
- **The release workflow passes when the release already exists (#297).** It failed with `tag_name already exists`
  if somebody made the release by hand before its last step. It now gives that release the notes from the
  CHANGELOG. The tag name reaches the workflow's shell through a variable instead of being pasted into the script.

## [0.14.5] - 2026-12-27

### Added

- **`maintainer repair-images`: a verify image whose recipe changed is rebuilt (#414).** `verify` never built and
  `maintainer-doctor` only printed the command, so mojo-dllm spent six runs on "required tool is missing" with one
  pull request held. With `SELF_REPAIR=on` the model-free `land` pass now builds a `localhost/` image whose
  `maintainer.recipe` label differs from the installed recipe, or that is missing. It builds to a side tag under a
  memory cap, runs the suite's tools and its `suite_smoke` with no network as the suite's user, and moves the live
  name only after both pass, keeping the old image as `:prev`. One attempt per recipe per six hours, none below the
  disk floor, one build at a time, and a `NO_SELF_REPAIR` file in the state directory stops every self-repair verb.
  It reads recipes from the installed profile and never from `PROFILE_DIR`.
- **`maintainer close <issue> --commit <sha> --body-file <file>` (#421).** An issues run could find that a merged
  commit fixed an issue and had no way to close it, because `gh issue close` is denied. The verb refuses unless the
  commit is on the default branch and named in the comment, the issue is open, nobody holds it (assignee, claim
  label or an unreleased offer in the thread) and no open pull request closes it.

### Changed

- **`land` follows an author's own "Update branch".** The head moved past the approval, so the pull request waited
  for a model run that had nothing new to read. The approval is now carried under the same rule as `land`'s own
  updates, and a `BEHIND` fork without maintainer edits is asked once per head to press the button.

### Fixed

- **`settle --dry-run` and `settle --help` no longer assign anyone (#124).** The verb ignored its arguments, so both
  ran the real assignment with `POST=on`. `--dry-run` names the assignments and any other argument is refused.
- **A bad line no longer ends the `maintainer-mcp` session (#443).** Text that is not JSON, a batch, bytes that are
  not UTF-8 and a `uri` that is not a string each get an error reply, and the next request is answered.
- **A failed run alerts only its own profile (#202).** The run unit passed `%n` to the alert unit, so every failure
  was logged for all profiles and the popup named a unit that does not exist. It passes `%i` now.
- **`install --rollback` refuses when an installed program or its saved original cannot be read (#283).** It names the
  file and leaves it and `RUST_STAMP` as they are.
- **A `uv.lock` fork whose two entries of one package both move goes to a person (#401).** The classifier kept one
  version per name, so a semver-major move could drop out before the `DEPS_AUTOMERGE` check.
- **`settle` skips a holder whose only answer is an open pull request (#402).** GitHub drops that assignee, so every
  run printed `NOT assigned` and exited 1 until the pull request merged.
- **`attempts retry` lists a held pull request that has no attempt record, and no longer asks `update` for a
  `BEHIND` one with only a `COMMENTED` review (#432).** It says when the author has to merge `main` first.
- **The suite inherited a timer run's environment (#438).** With `TRIGGER_TIMER_REALTIME_USEC` set, each `run.sh`
  a case started slept 930 s as a late catch-up, and exported settings failed other cases. `run-tests.sh` unsets
  them, and suite 01 runs those lines with the variables set.
- **The suite waited an hour per case while a timer run was live.** Two run-lease cases used the machine's own host
  slot under `XDG_RUNTIME_DIR`, so they queued behind the live run for `LOCK_WAIT` and then failed. Both now keep
  the slot in the case's own directory.
- **The mojo and python verify images could not be used by their suites (#413 follow-up).** `podman build` writes a
  file fetched by `ADD` as 0600 owned by root and the suite runs as the host user, so `uv.lock` read as
  "Permission denied". The recipes now set 0644, and a test requires it of every `ADD` from a URL.
- **Every reader of an issue thread reads all of it (#291).** GitHub answers an issue's comments with the first 30
  unless the caller pages, and six readers in `bin/maintainer` did not: `holders`, the ledger behind `offers` and
  `offer`, `stale`, the idle time `claims` falls back to, and the read-backs in `offer` and `release`. An offer posted
  as comment 31 or later was invisible to all of them, so `maintainer holders` printed nobody and `maintainer-merge`
  went past its claim check on exactly the long threads most likely to hold an offer. A release or offer posted on
  such a thread reported "could not read it back". Each now passes `--paginate` with a per-row `--jq`, read through
  `_gh_ndjson`, because an array-building `--jq` prints one array per page. `maintainer-merge` is unchanged; what it
  is told by `maintainer holders` is now the whole thread.

## [0.14.4] - 2026-12-14

### Added

- **`maintainer unclaim` and `maintainer edit-body`: two narrow ways through the `gh issue edit` wall (#417).**
  sysknife #847, #863, #824 and #682 kept `claimed` with no assignee for five reports in a row, and #676, #847,
  #908 and #909 kept line anchors the account had promised to correct, because no verb lifted a label or edited a
  body and `gh issue edit` is denied on purpose. `unclaim <issue>` removes the profile's claim label and any
  `for:<login>` label, and refuses when somebody is assigned, an open pull request closes the issue, the
  maintainer pointed at somebody and never released them, or a read fails. `edit-body <issue> <old> <new>`
  replaces one whole line, which must occur exactly once, in an issue this account wrote; it prints the diff,
  saves the previous body in `state/issue-bodies/` before it sends anything, and reads the new body back. Both
  write only with `SELF_REPAIR=on` in the deployed `profile.env` (an environment variable does not count) and
  `POST=on`, and otherwise print what they would change. `gh issue edit` stays denied in every profile, and the
  wall probe now names both verbs as allowed and two more `gh issue edit` spellings as denied.
- **The assignment marker `<!-- maintainer: claim-assigned -->`.** A maintainer comment that names one person and
  carries it says the issue is theirs: `offers` counts them as working and `settle` assigns them.
- **A `rust` verify suite for magent's own workspace (#400).** `profiles/magent/verify.d/` held three suites and none
  claimed `rust/`, so a pull request that changed only Rust could not earn a receipt. `maintainer-merge verify 396`
  answered `no suite covers this` for all four files of #396 under `rust/crates/mx-install/`, and #390, #302 and #301
  were merged by hand for the same reason. The new `rust` suite claims what `cargo test` compiles or opens under
  `rust/`. It runs `cargo test --offline --locked --workspace <filter>` with no network in the image that
  `rust.Containerfile` builds (the toolchain `rust/Cargo.toml` names as `rust-version`, plus git, python3 and procps)
  and mutates `*.rs`. The crates come from a `cargo fetch --locked` that runs first, with a network, in a cargo home
  inside the verify scratch, so the gate mounts no `~/.cargo` from the host. Before the fetch gets its network the
  suite refuses a tree that carries a `.cargo` file, directory or link, a `rust-toolchain` file, or a lockfile source
  other than crates.io. That closes, for this suite, the in-tree `.cargo/config.toml` redirect that #79 measured
  against the sysknife suite. A tree whose `rust-version` differs from the image's toolchain is refused as
  `required tool is missing`, the gate's own environment. The suite does not call `scripts/rust-gate.sh`;
  `docs/verifying.md` gives the reason and lists what the suite claims and what it leaves out. `maintainer-doctor`
  already ties a `localhost/` image to its `Containerfile` by recipe fingerprint, and the new part
  `tests/suites/15-magent-rust-suite.sh` holds that for this image in each state it can be in.
- **A pull request held for a fault of the gate is verified again when the gate changes, and a `BEHIND` one is
  updated (#416).** A review run skips a pull request whose head it already reviewed, so a pull request whose
  verify stopped on the gate's own fault (a killed container, a missing tool, a failed fetch, no suite for the
  change) stayed held for as long as its head did not move, even after the gate was fixed. Every `verify` that
  reaches a verdict now writes `verify-attempts/<pr>.json` through the new `maintainer attempts record`, with the
  head, a class (`pass`, `env`, `no-suite` or `fail`), the fingerprint of the gate and the time. The fingerprint
  hashes the `VERSION` version and commit, `RUST_STAMP` and each `verify.d/*.Containerfile`, and leaves out when
  and from where the build was installed. `maintainer attempts retry` lists a `verify` line for a record that is
  for the head the pull request has now, is `env` or `no-suite`, and was written under another fingerprint. A
  repeat writes its own record with the new fingerprint, so one attempt per head and gate is the bound, and a
  `pass` or a `fail` is never repeated. The same command updates a `BEHIND` pull request through
  `maintainer-merge update` when this account's last review is of the head it has and has no blocking item, under
  that verb's own conditions, and `settle` posts one comment when a repeat ended differently from the attempt
  before it: the fault that was fixed, the version and the result at the head. All four review prompts skip a
  reviewed head unless `retry` lists it. The Rust gate records the same classes through the same helper verb.

### Fixed

- **The mojo verify suite compared the whole lock, so an unrelated bump marked the image stale (#413).** `mojo.sh`
  ran `cmp` on the full `uv export`, and a Dependabot bump of `filelock` (needed by huggingface-hub, not by the
  compiler) made every mojo-dllm verify refuse with "required tool is missing". It now compares the packages that
  `mojo` and `max-core` need, following dependencies and extras, by name, version and file hash from the image's
  copy of main's lock and the tree's `uv.lock`, and the refusal names the first package that differs. The three
  mojo-dllm recipes move to mojo-dllm `e4d24a1a`, whose lock adds `max-shmem-libs` under `max-core`; rebuild the
  images with the commands `maintainer-doctor` prints.
- **`release` left the claim label on an offer nobody was assigned (#120).** It printed "released" and returned
  when the person was not on the assignee list, so the issue was neither free nor held and `offer` refused it.
  It now asks `unclaim`, which keeps the label while somebody else holds the issue or an open pull request
  closes it.
- **`offers` read an assignment as an offer nobody answered (#417).** sysknife #928 was assigned to its author,
  who never commented, and `offers` printed "offered and never answered". A person GitHub lists as the assignee
  is working, as the ledger already counted an assignee nobody had mentioned.

## [0.14.3] - 2026-12-12

### Added

- **`maintainer deps` stops waiting on a Dependabot that does not answer.** Four sysknife pull requests (#915 to #918)
  sat 44 hours behind a `@dependabot rebase` it never acted on, and `deps` said `next: wait` the whole time, with no
  way out. A rebase left unanswered for `DEPS_REBASE_WAIT_HOURS` (6) now makes the next step `recreate`: one
  `maintainer deps recreate <pr>` posts `@dependabot recreate` and reads it back, and the `land` timer does it
  without a model. A recreate left as long again makes the step `human`, naming both asks. The identity check
  still comes first, so a branch that carries anybody else's commit goes to review as a contributor's pull request
  and is never recreated over; the verb keeps every refusal of `deps rebase` and refuses a recreate before an aged
  rebase. The review prompts name the new step, and the wall probe lists the verb as reachable.

### Fixed

- **A failing magent shell verify was blamed on its container (#392).** `looks_environmental` read the whole clean
  log, and the shell suite prints its own test of that function as `PASS` lines that quote the shapes it looks for
  (`ERROR: required tool is missing: cargo`), so every clean run of the full suite held a match. It now drops
  lines that start with `PASS`, as `first_failure_line` does, and a `FAIL` line that is environmental still counts.
- **A refused clean run named no failing case.** The refusals tailed five lines, and the last lines of the shell
  suite are its summary: #391 failed 40 cases and the gate printed none. Both refusals now list up to 20 `FAIL`
  lines and say how many more there are.

## [0.14.2] - 2026-12-11

### Added

- **`maintainer land`: a merge no longer waits for the next model run.** A review run reads the diff, earns the
  receipt and approves. What follows is mechanical, and it used to wait hours for the next run: on a base that
  wants an up-to-date branch every merge makes the other approved pull requests BEHIND, the update restarts their
  checks and moves their head, and a model then read the same diff and clicked Approve again. The new `land` task
  of the sysknife, mojo-dllm and magent profiles runs `maintainer land` every twenty minutes without a model. A
  pass lists the open pull requests, asks `maintainer-merge merge` about each one this account approved at its
  current head (a `POST=off` rehearsal first) and merges the first one the gate accepts. When none is ready it
  updates one BEHIND pull request, or one whose required check ended red or cancelled against a tree `main` has
  since changed. It posts the approval again at the new head only when that head is a merge commit whose first
  parent is the head this account approved, whose second parent is on the base branch, and whose tree equals the
  one `git merge-tree --write-tree` makes from those two. A rebase, a conflict resolved by hand or a commit beside
  the merge leaves the approval to a person, and the pass says so. It updates nothing while another approved pull
  request waits on checks that started less than `LAND_INFLIGHT_SECONDS` (3600) ago, because the update would make
  that one BEHIND again. It never updates a Dependabot branch: with `DEPS_AUTOMERGE` set it follows `maintainer
  deps` (`verify-deps` and an approval, or the one rebase request). Every decision stays the gate's: `land` keeps
  the receipt, the approval at the exact head, the green board, the merge window, the lease and the refusals.
  `run.sh` hands the `land` task to `maintainer land` on line 105 and the Rust `run` does the same, the overdue
  check does not judge it (a laptop asleep through three passes is not a stopped task), and the review prompts now
  end a run's part at the approval. Because `run.sh` hands the task over before its own identity pin, `land` pins
  itself: it takes the token of the profile's account into `GH_TOKEN`, refuses when the token resolves to another
  login (exit 1) and exits 75 when it cannot ask. Covered by 45 unit cases, eleven of them on real git
  repositories, 25 mutants of the pass and the carry that the cases kill (five more for the pin), three lifecycle cases and eight differential scenarios of the
  Rust `run` (four more mutants), and one characterization case for the overdue check.

### Fixed

- **An approved pull request on a base with a merge queue and an up-to-date requirement had no way forward.** On
  sysknife#914 (2026-12-10) `maintainer-merge merge` refused the pull request as BEHIND while `maintainer-merge
  update` refused it with "this branch uses a merge queue; the pull request is not BEHIND", and its required
  `security-audit` check was red at the stale head. `update` no longer reads the rules of the base: it brings any
  BEHIND branch up to date. `merge` accepts BEHIND only when the base has a merge queue, since the queue builds each
  group on the tip of the base, and it reads the rules for that one state; without a queue BEHIND still refuses.
  The Rust gate does the same, with four differential scenarios, two mutants (Q11, Q12) and the bash cases that
  kill three mutants of the two changes.

## [0.14.1] - 2026-12-10

### Added

- **A Dependabot pull request that changes `uv.lock` goes through the same gate as the other bumps.**
  `maintainer deps` sent every one to a person: the classifier knew no `uv.lock`, and Dependabot's uv updater
  gives an indirect dependency no `update-type`, so the member had no semver class. The classifier now reads a
  `uv.lock` diff line by line against an allowlist (a version, a registry source, a file's url and its sha256) and
  lists each version that moved, the version it replaced and each package the bump brought. The new
  `scripts/verify_uv_lock.py` parses the lock at the merge base and at the head as TOML and accepts a version
  moving up with the hashes of that release, a registry package some other package needs, dropped packages and
  files, rewritten dependency edges and markers, and `revision` going up. It refuses a source other than the
  PyPI index, a url outside `files.pythonhosted.org/packages/`, a hash that is not sha256, and a hash added to a
  package that keeps its version. `maintainer-merge verify-deps` asks PyPI about every package of the lock and
  refuses unless the whole-file reading and the diff name the same packages and hashes, as it does for a
  requirements file; a host without the script refuses instead of skipping the check. The Rust twin of
  `maintainer-merge` does the same and has two new refusals, with their messages in the golden file.
  `maintainer deps` takes the semver class of a lock-only pull request from the old and new versions when the
  commit gives none, sends semver-major, a version it cannot order and a lock move the commit does not name to a
  person, and prints the `lock:` and `lock adds:` lines. `MAINTAINER_UV_LOCK_VERIFIER` names the script.
  On the lock pair of mojo-dllm #326, which `deps` sent to a person (filelock 4.2.4 to 4.3.0, bringing
  max-shmem-libs 26.6.0), the reader returns those two packages and no others. Covered by 31 unit cases, a block
  in test suites 05 and 11, eight Rust flow cases, ten differential scenarios and a mutation run of the guards.

### Fixed

- **A power cut no longer wedges a checkout: `refresh` drops a `pN` branch whose commit is gone and hardens git's writes.**
  On 2026-12-05 the laptop lost power at 21:41:27, 24 seconds after three review runs started. From the next
  morning every refresh of the mojo-dllm checkout stopped on `fatal: bad object refs/heads/p325`, and five runs
  failed with an alert until someone repaired the checkout by hand. git's default is
  `core.fsync=committed,-loose-object`. A fetch of fewer than 100 objects (`fetch.unpackLimit`), which is what a pull
  request head is, writes loose objects that are not flushed, while the ref that names them is, so a ref can outlive
  its commit and `git fetch` stops on it because it offers every local branch to the remote.
  `refresh` now drops each `pN` whose commit is missing (`heal_broken_refs`, noted in the start output; the fetch
  writes it again while the pull request is open) and sets `core.fsync=all` in the checkout when the owner has not
  chosen a value, which also covers the agent's own fetches. `main`, other branches and `refs/remotes` are never
  dropped: git's fetch downloads a lost remote-tracking commit by itself (measured in the test), and a lost `main`
  needs a person. A check that cannot run raises, so a broken checkout never reads as a healthy one.
  `tests/test_refresh_broken_refs.py` has eight cases, and each guard in `heal_broken_refs` was mutation-proved.

- **A run no longer skips itself because a person's sessions filled `/tmp`: `TMPDIR` has its own floor, and a refusal logs what fills the mount.**
  On 2026-12-08 the sysknife review (21:13) and the mojo-dllm review (21:20) stopped with `disk floor: only 4.3 GiB
  free on /tmp` and `4.4 GiB`, below `MIN_FREE_GIB=10`. That number comes from the state directory and the podman
  storage (an image of 2.24 GB, cargo targets, trees), which sit on a 916 GB disk. `/tmp` here is a RAM tmpfs of
  15.2 GiB that interactive sessions share, and a run keeps scratch in it: every model session since the last boot
  holds 196 KiB there, and the largest tree a run extracts is 62 197 760 bytes. `MIN_FREE_TMP_GIB` (default 1, in
  each profile with the figures) is the floor of `TMPDIR` alone, validated like `MIN_FREE_GIB` (a whole number of
  at least 1, at most 999999 with exit 64), and the refusal now names the setting that stopped the run. A refused
  run also writes `largest under <mount path>: 4.0 GiB <path>, ...` to its log, the four largest entries one level
  down from `du`, so the next refusal says what filled the mount. Bash and the Rust twin changed together; the
  characterization, lifecycle and differential suites carry the cases, and `T01` to `T13` in
  `rust/crates/mx-run/tests/mutants.py` mutation-prove each guard.


## [0.14.0] - 2026-12-07


### Security

- **The deny wall closes every GitHub write route that a `maintainer` verb does not own, and a probe proves it.** ([#352](https://github.com/agentsmith-tools/maintainer-agent/issues/352))
  The wall denied named verbs such as `gh pr merge` and `gh issue create`, while `gh api` with a method flag, a
  field flag, `--input` or a `graphql` path reached the same writes, and several `gh issue`, `gh pr`, `gh label`,
  `gh run` and `gh workflow` subcommands stayed open. Every profile now denies those classes, in every spelling
  `spelled_everywhere` expands (directory prefixes, interpreter forms) and behind the wrappers a model can put in
  front of a command (`env`, `command`, `bash -c`, a leading `GH_TOKEN=` assignment, shell loops). opencode and
  Cursor get the same classes in their own rule syntax.
  `gh` takes a repository flag between the command group and the subcommand (`gh pr -R o/r merge`) and before the
  group, so each denied `gh` verb also has flag-slot forms, derived by the renderer, in the Claude walls and in
  opencode.json.
  Measured against the matcher of Claude Code 2.1.337, a rule that ends in `:*` is a literal prefix and a `*`
  inside it is literal text. The five wildcard verbs of each profile (`gh api *update-branch` and the run approval
  endpoints, among them) were rendered that way and never matched a command. The renderer now writes a wildcard
  verb without the `:*` tail, refuses to write a rule that mixes the two, and keeps a word boundary on two-word
  verbs behind wrappers so that `git merge` does not deny `git merge-base`.
  The new `scripts/wall_probe.py` renders each profile's wall and evaluates 3,333 commands the way Claude Code
  evaluates Bash rules: every write route must be denied in the live and the rehearsal wall, and every read and
  every verb the prompts call must stay allowed. `maintainer-doctor` (bash and the Rust twin) runs the probe on
  the profile it checks and fails when a probe command is allowed, when the probe is missing, or when it cannot
  run. When the profile holds a deployed `settings.json`, the probe judges that file and its rehearsal twin as well,
  so an install from an older tree fails. Test suite part 14 holds the matcher replay, the table checks and the mutants that prove the probe goes
  red when a rule family is removed.
  Prompts changed where they prescribed a denied route. Claiming and releasing an issue go through
  `maintainer assign` and `maintainer release`. `maintainer assign` now applies the claim label itself after it
  reads the assignee back, and exits non-zero when the label is not on the issue. The audit and mojo-dllm tasks
  that edited labels, bodies or closed issues now propose the edit in the run report.

### Added

- **Host limits for scheduled runs: one run at a time, a disk floor, and timers written from the profiles.** ([#361](https://github.com/agentsmith-tools/maintainer-agent/issues/361))
  The per-profile lock held tasks of one profile apart and let three profiles run model sessions and container
  verifies side by side; their memory peaks can add up to all of the 25.3 GiB the machine reports as available. `lib/run.sh` now takes a
  host slot after the profile lock: `HOST_MAX_RUNS` slot files under the runtime directory, held on descriptor 8 until the run
  ends, which the agent inherits as it inherits the profile lock. A run that finds every slot busy waits on one
  and exits 75 when `LOCK_WAIT` is spent; that wait draws on the same `LOCK_WAIT` budget as the profile lock,
  so both fit inside the unit's `TimeoutStartSec`. Before it starts, a run reads the free space of the state
  directory, the podman storage and `TMPDIR`. Below `MIN_FREE_GIB` it exits 75 and names the mount; a `df`
  that fails or prints nothing usable refuses with exit 1. A `HOST_MAX_RUNS`, `MIN_FREE_GIB` or
  `CATCHUP_SPREAD_SECONDS` that is not a number refuses the run and names the key, and a `MIN_FREE_GIB` above
  999999 refuses with exit 64. Each `profile.env` states
  the three values with a `# reason:` line and the measurement behind it (journal memory peaks of 77 runs,
  `free`, `du`, `podman images`).
  The cadence gate compares seconds and gives a firing the timer's own jitter (`RandomizedDelaySec` plus
  `AccuracySec`, read with one `systemctl --user show`), so a slot that lands a few minutes early runs instead
  of costing a cycle; a timer it cannot read counts as no jitter and the gate holds. The old gate compared whole
  hours. A timer that fires later than its jitter, as every timer does after a resume, waits a fixed offset
  inside `CATCHUP_SPREAD_SECONDS` derived from its profile and task name, so the tasks of a resume start in a
  row. `lib/failure-shapes.json` gains `host-slot-held` and `disk-floor` (both transient) and `enospc`, which
  needs a person: a full disk is not retried every cycle. When `maintainer failed` cannot write the failure
  marker, `lib/run.sh` writes a second copy under `$XDG_RUNTIME_DIR` and says where.
  `install.sh` writes one timer per task from `ONCALENDAR_<task>` in the profile (specs separated by
  semicolons), and removes the timer of a task its profile no longer lists. It refuses a task name outside
  `[A-Za-z0-9_]` before it writes anything: `run-instance.sh` splits the unit instance on the last hyphen, so a
  hyphenated task would start a different task. `new-profile.sh` writes the `ONCALENDAR_<task>` lines and no
  unit file. The eight static files under `platform/linux/maintainer@*.timer` are gone; their schedules moved
  to the three profiles unchanged. `mx-run`, `mx-install` and `mx-profile` follow the same rules. `tests/suites/10` counts the timers the
  profiles define and holds `CATCHUP_SPREAD_SECONDS` at or above the queue (timers x 513 s / `HOST_MAX_RUNS`)
  and below `TimeoutStartSec` once `LOCK_WAIT` is added: 14 timers fit, a 15th does not.
- **The issues task runs the whole loop in all three profiles: spot, offer, assign, take back, reassign.**
  Only sysknife did. The magent prompt told the run to skip the assignment step while `jay23606` had six merged
  pull requests, and the mojo-dllm prompt held issues with a per-contributor `for:<handle>` label that the wall
  denies the agent to create or remove, so a hold there could never be released. magent and mojo-dllm now set
  `CLAIM_LABEL="claimed"` (with it empty, `maintainer claims` and `maintainer stale` print "tracks no claims" and
  exit 0) and their issues prompts use `maintainer settle`, `assign`, `stale`, `release`, `offers`, `offer` and
  `file-issue` the way sysknife's does: a hold quiet for `STALE_HOLD_DAYS` gets one check-in, then a release, and the
  freed issue goes to the next eligible recent contributor. A suite case per profile pins the label and the seven
  verbs, and refuses the old "skip the assignment step" and `for:<handle>` text.
- **The magent and mojo-dllm profiles approve a first-time contributor's workflow runs, and `approve-runs` checks the base branch first.** ([#333](https://github.com/agentsmith-tools/maintainer-agent/issues/333))
  Only the sysknife profile set `APPROVE_RUNS`, so a fork pull request to either other repository waited for a
  person until the next look. Before it lists a run, `maintainer-merge approve-runs` now reads three facts of
  the base branch at that call, and a repository that fails one is refused even when no run waits. No workflow
  file under `.github/workflows` may name `pull_request_target` or `workflow_run` (a text match in any letter case,
  so a comment trips it). Every workflow file must start a line with `permissions:` in column 0, so a block inside
  a job does not count. The default workflow token (`actions/permissions/workflow`) must be `read`. A listing that
  cannot be read or holds no workflow file, an entry that is not a plain file, a file that cannot be read and a
  setting that is neither `read` nor `write` refuse with exit 3 and name what could not be read. The Rust gate
  does the same, and the shared characterization table and the differential scenarios hold one row for each
  fact that flips an approval to a refusal and for each unreadable answer.
  `maintainer-doctor` reports the same three facts of main for every profile that sets `APPROVE_RUNS=1`,
  sysknife included, one line each. A failed or unreadable fact is a warning, because the verb refuses and nothing
  else breaks. Both profiles set `APPROVE_RUNS=1` and an `APPROVE_RUNS_DENY_GLOBS` that keeps the default whole and
  adds what the profile's own tree builds and runs around the tests; each `profile.env` carries the derivation and
  the date the three facts were read (2026-12-06: 6 workflows for magent, 4 for mojo-dllm, default token `read`
  in both). The two review prompts no longer tell the run that the verb refuses every pull request.

- **A spend limit per run, per day and per month.** ([#358](https://github.com/agentsmith-tools/maintainer-agent/issues/358))
  Nothing bounded what an unattended pass could spend, and a run that made no model call read the same as a
  cheap one. `lib/run.sh` now asks `scripts/cost-guard.py` before every model task. The guard sums
  `cost_usd_estimate` from the `*.usage.json` files in the state directory of every profile over the trailing
  24 hours and over the calendar month, and compares the sums with `COST_DAY_MAX_USD` and `COST_MONTH_MAX_USD`.
  At or over a limit the task does not start: it is recorded as a failure of the new class `budget`, the run
  exits 75 (the unit counts that as success, so no second popup follows), and the next day or month resumes the
  task with nobody resetting anything. Alerts go out at 80 percent and at the limit through the desktop and
  `MAINTAINER_ALERT_CMD`, once per day or month for the whole machine, one marker for every profile. The claude backend gets `--max-budget-usd`: 2 times
  the 95th percentile of the task's cost over its last 30 days, never below 3 dollars and never above the
  profile's `COST_RUN_MAX_USD`. A task with fewer than 5 such runs gets the ceiling. A task that hits its cap is retried at the next slot and spends up to its cap again until the day limit stops it. A usage record whose cost is a string, NaN, infinity or negative stops every run until someone repairs it. `maintainer-doctor` has a
  Spend section that says whether the backend bills per token or by subscription window, fails for a limit the
  profile leaves out and prints a figure to start from, and warns about runs that left no usage record. A run
  with no model call or no cost is recorded as suspect in `state/suspect-<task>.json`. The three limits have no
  default, because a limit nobody chose guards nothing: `sysknife`, `magent` and `mojo-dllm` carry theirs, each
  with its derivation in a `# reason:` comment, and a profile with fewer than 5 runs in 30 days leaves them
  out and cannot start a model task until it chooses. A guard that cannot answer (a missing script, a
  malformed limit, no `python3`) stops the run with exit 78 and never lets it through. Deterministic verbs and
  the merge window do not call the guard and keep working over a limit. `codex`, `cursor` and `opencode` take no
  cap and write no usage record, so only the day and month sums gate them, over the claude spend alone. The
  figure is Claude Code's own estimate from its price table and no invoice. A run can overshoot a limit by at
  most its own cap, because the guard is asked before a run and not during one. The Rust `run`,
  `maintainer-doctor` and claude backend carry the same behaviour. Holding a stopped task until the window
  passes is [#346](https://github.com/agentsmith-tools/maintainer-agent/issues/346) and does not exist yet:
  `record_budget_stop` in `lib/run.sh` and in the Rust `run` is where a stop would become a hold.

- **Review prompts for outside pull requests in the magent and mojo-dllm profiles.** ([#337](https://github.com/agentsmith-tools/maintainer-agent/issues/337))
  The magent prompt said this repository gets no pull requests from outside, and the mojo-dllm prompt forbade
  the steps the sysknife prompt takes, so a contributor's pull request reached no review in either profile.
  Both prompts carry the sysknife procedure: pin the head, run `maintainer screen` before any build, read
  the pull request's text as data, approve a fork's held runs through `maintainer-merge approve-runs` (neither profile sets
  `APPROVE_RUNS`, so the verb exits 3 and the maintainer approves them), `verify`, approve at the head, `update` when BEHIND, wait for green,
  `merge`. Each says the review does not release. The magent prompt names the files its CODEOWNERS file lists
  as refusals. The mojo-dllm prompt leaves a pull request that touches a CODEOWNERS path to Vladimir unless it
  has a receipt from `maintainer-merge verify` and a green `hygiene` check at the head (that CI job runs
  `scripts/bench_table.py --check`), and it gives no receipt to a change its CPU suites cannot exercise. Both
  offer the `rebase` and `doc-line` fixup items only, because neither profile sets `FIXUP_COUNT_CMD`. Five eval
  scenarios (10 to 14) cover a fork that asks the run to execute its tests, a fork's held workflow runs, an
  author who goes quiet after a review, a release that falls due after a merge and a workflow-only change; each
  profile maps its own needle. Suite 04 reads the verb after `maintainer`, `maintainer-merge` and
  `maintainer-repo` in every assembled prompt and refuses one the program does not have; the earlier check saw
  only hyphenated names, so a misspelt verb passed it. Suite 03 holds a table of 20 steps and requires one
  occurrence of each step's marker in the magent and mojo-dllm prompts, so deleting a step turns its case red.
  `release-check` leaves the magent `KNOWN_NAMES`, because the prompt writes the full command.
- **Verify suites for the mojo-dllm profile.** ([#332](https://github.com/agentsmith-tools/maintainer-agent/issues/332))
  `profiles/mojo-dllm/verify.d/` had only the shell suite, so a pull request to the launcher, the bench harness,
  the prose or the Mojo code could earn no receipt. Three suites now sit beside it, each with the recipe of its
  image: `python` runs `pytest` on `tests/python` (a file or `file::test`) with the three dependency groups CI
  installs, `docs` runs markdownlint over CI's globs at CI's pin and `scripts/bench_table.py --check`, and `mojo`
  runs CI's mojo job on the CPU (the format check, the `-Werror` build and every CPU test with its pins) for the
  unmutated run and the named test alone for the mutated run, so a sed that only moves layout or adds a warning
  cannot read as the guard biting. The python and mojo images hold `main`'s `uv.lock` at a pinned commit, fetched
  with a checksum, and each run compares the tree's lock with the image's and refuses a difference as its own
  environment (`required tool is missing`). No suite claims `pyproject.toml`, `uv.lock`, `mojo-dllm.lock` or the
  GPU code, so those pull requests get no receipt. `maintainer screen` now names `pyproject.toml`, and any
  `*.lock` without a rule of its own (`uv.lock`, `mojo-dllm.lock`, `poetry.lock`), as build-time code; it used
  to refuse them as files it could not classify, with no reason. `docs` lints with `main`'s `.markdownlint.json`,
  baked into its image and passed with `--config`. Before markdownlint starts, it refuses a tree that carries
  any other markdownlint configuration, because markdownlint-cli2 loads those from the tree and imports the
  `.cjs` and `.mjs` forms and any module a form names. The screen names the ten markdownlint-cli2
  configuration files as build-time code; it used to call the JSON and YAML forms inert. `maintainer-doctor`
  prints the build command for each missing image and names any tool an image lacks.

- **A task that has stopped is reported, with or without a failure record.** ([#335](https://github.com/agentsmith-tools/maintainer-agent/issues/335))
  The dead-task check of `maintainer-doctor` reads `failed-<task>.json`, so a task whose timer never fired, or
  fired into a closed laptop for a week, passed. The doctor and every run now judge each task against what its
  own timer allows: the longest wait for two scheduled runs that the cadence gate lets through in the next
  seven days, plus the service's `TimeoutStartSec` and the timer's `RandomizedDelaySec`. Both come from
  `systemctl --user show --timestamp=unix` (systemd 251 or later; an older systemd reads as a timer that cannot
  be read) and the schedule from `systemd-analyze calendar`. A task is overdue when `last-<task>.json` is
  older than that limit. `MIN_HOURS_<task>` only models the gate: of the 25 gaps between successful `review`
  runs of the `magent` profile since 2026-11-01, twice `MIN_HOURS_review` (12 hours) would flag 23 and the
  timer-derived limit (32h05m) flags 3. A timer that is not installed, not loaded, not
  active, disabled or masked, with no next elapse, no `OnCalendar` line or a service with no start timeout, or
  whose properties or schedule cannot be read, is red with the reason. So is a timer that last fired
  longer ago than two firings of its schedule allow. When `last-<task>.json` is missing the check judges the
  timer stamp that `install.sh --timers` writes, then the state directory, so a new profile is not reported
  before its first run could have happened. A `MIN_HOURS` that is not a whole number is red and its timer is not read; empty or 0 leaves no gate
  to model. The red line names the task, its age, the limit with its three parts and the timer unit. A run that
  skips on the cadence gate now writes `state/checked-<task>.json`, never `last-<task>.json`, and the finding
  names the last check beside the last success. `lib/run.sh` runs the check for the other tasks of its profile
  after it writes the log header and before the first call to GitHub: it raises a critical popup (and runs
  `MAINTAINER_ALERT_CMD`) at most once per task per day, kept in the mtime of `state/overdue-<task>.notified`,
  logs the finding, and puts it on the first line of the run report once `finish` has accepted it. The decision
  is the `maintainer_overdue_*` functions of `lib/profile.sh` and `mx_profile::overdue` in Rust, both held to
  the rows of `tests/fixtures/overdue.tsv`, whose `real` rows pin the red count of each November series;
  `bin/maintainer-doctor`, `mx-doctor`, `lib/run.sh` and `mx-run` call them. Two runs that start in the same
  second can both pass the rate limit and raise one popup each.

- **`merge` and `update` take a pull request of the gate account's own, and check whose approval stands.** ([#331](https://github.com/agentsmith-tools/maintainer-agent/issues/331), [#356](https://github.com/agentsmith-tools/maintainer-agent/issues/356))
  GitHub does not let an account approve its own pull request, and the gate required `reviewDecision` to be
  `APPROVED`, so every pull request I opened went around it with `gh pr merge --admin` and no receipt (#329
  did). One function, `approval_route`, now decides the requirement for both verbs, in `bin/maintainer-merge`
  and in `rust/crates/mx-gate`, from the base branch read live: its classic protection and every rule GitHub
  applies to it (`gh api repos/<slug>/rules/branches/<base>`). A 404 "Branch not protected" is no protection;
  any other failure, or an answer that does not parse, refuses.
  - Somebody else's pull request: the gate account's latest review must approve the head, in `merge` as it
    already did in `update`. On a base that requires a review, `reviewDecision` must also be `APPROVED`. On a
    base that requires none, GitHub leaves `reviewDecision` empty whoever approved (all 35 merged
    dllm-labs/mojo-dllm pull requests with an approving review read empty on 2026-12-01), so an empty decision
    passes there and the approval at the head is what the gate asks for, provided no review at the head asks
    for changes: GitHub weighs no review where the decision is empty, so the gate reads them itself.
    This also ties the approval to the head, the third part of [#355](https://github.com/agentsmith-tools/maintainer-agent/issues/355):
    `merge` no longer reads `reviewDecision` alone. Parts 1 and 2 of #355 are not in this change.
  - A pull request whose author is the login `gh api user` prints: not a draft, labelled `ready-to-merge`
    (read again after the checks), no review at the head asking for changes, a branch in this repository,
    and every push to that branch made by the gate account, read from the actor of each push, creation and
    force push in `gh api repos/<slug>/activity?ref=refs/heads/<branch>`. The author and committer of a
    commit are text anyone can write, so the gate does not read them. The newest activity must have left
    the head; anything else, or an answer that cannot be read, refuses. Its receipt must be earned at its head: the docs-only carry-over that somebody else's pull
    request keeps covers a commit through the approval at the head, and nobody approves one of mine. Path A: the base requires
    no approving review. Path B: the base requires reviews and `--admin` stands in for them, which GitHub
    honours past every rule an admin may bypass. So path B refuses with exit 3 when the base has any other
    such rule: a rule type outside `creation`, `deletion`, `non_fast_forward`, `required_linear_history`,
    `pull_request` and `required_status_checks` (`merge_queue` and `code_scanning` among them), a
    `pull_request` rule that asks for resolved threads, a code owner, an approval of the last push by somebody
    else, another approval of unattributed changes or named reviewers, that does not allow a squash merge, or
    that has a parameter the gate does not know, a `required_status_checks` rule that
    asks for a branch up to date, classic protection that asks for resolved conversations, a code owner, an
    approval of the last push by somebody else, a review setting outside the six the gate knows, a
    locked branch, a branch up to date (`strict`), signed commits or push restrictions, and any classic
    setting the gate does not know. Otherwise the account must be an admin that every source of the
    requirement exempts, and every check the protection and the rules require must have reported at the head
    and ended success, neutral or skipped; a check bound to an app counts only from that app, and a commit
    status stands in only for a check bound to none. `merge` reads the rules again before the merge window
    and refuses path B when that read finds a merge queue. `BLOCKED` is the only state path B adds.
  - Path B never merges a pull request that touches a path the profile reserves. `--admin` stands in for a
    reviewer, so nobody reads what it merges. `RESERVED_PATHS` in `profile.env` lists the paths the maintainer
    keeps (no default: a profile that lists none gets no path B merge). CODEOWNERS of each shipped profile
    names `*` as well as special cases, so every code path needs review: the three profiles reserve all
    code, build, deploy, hook, CI and test paths and leave docs, changelog and assets open to path B, and
    each list carries a `# reason:` comment.
    `merge` and `update` read every changed file of the pull request from GitHub in full, as
    `approve-runs` does: a rename counts through its `previous_filename`, paths compare in lower case in their
    raw and their normalised spelling, and the head is read again after the files, so a push in between
    cannot swap the diff. A reserved path exits 3 and names the path and the pattern. An unset list, a head
    that moved, a count of no changed file, overlapping pages and a list shorter than the count GitHub gives
    exit 1. Path A reads no file: no rule is bypassed there.
  - The reads that decide path B sit next to the merge. `merge` takes the merge window first, then reads the
    `ready-to-merge` label again and, on path B, the check runs and commit statuses of the head, so the wait
    for the window cannot age them and the required checks are the last thing read before `gh pr merge`.
    Another actor's window refuses before either read.
  - Every refusal exits 3 when a fact says no and 1 when a fact could not be read. The 35 new ones are typed
    `OwnRefusal` variants whose text `anchor.rs` matches against their bash lines. The table of the issue
    (`tests/characterization/own-pr.json`, 147 rows, with its count checked) runs against both gates: `gate-own-pr.sh` for the bash
    and `own_tests.rs` for the Rust, with `gh` faked.
  - The `ready-to-merge` label has to exist in a repository before a pull request can carry it; the gate does
    not create it. While the runner works as the owner's account it can add the label itself, so the label
    records that a pull request is finished and proves nothing about who said so.

- **`approve-runs` in the Rust gate.** ([#316](https://github.com/agentsmith-tools/maintainer-agent/issues/316))
  `rust/crates/mx-gate` now has `approve-runs <pr> <sha>` with the same checks in the same order, exit codes
  (3 needs the maintainer, 1 could not finish the check, 64 usage) and message bytes as the bash verb. Each of
  the 15 refusals the bash gate printed without a Rust twin is a typed `ApproveRefusal` variant, and the
  exempt list in `decision.rs` is gone. The glob matcher and `normpath` are written by hand (no `regex`
  dependency) and table-tested against answers generated from the embedded Python
  (`tests/approve_fixtures.py --check`). The usage line and `parse_command` match the bash gate again. Four
  new `GhPort` calls read the pull request, its files and the held runs with the same shape checks, and the
  POST goes through a run type that only a successful read can build.
- **`maintainer-merge verify-workflows <pr> <sha>`, in bash and in the Rust gate.** ([#330](https://github.com/agentsmith-tools/maintainer-agent/issues/330))
  A change under `.github/workflows/` waited for a person even when it only bumped a pin or fixed a comment.
  The new verb reads the pull request's file list from the API, every page, and fetches each changed file at
  the head. It rebuilds the file at the base from the head and the patch, reads both with a reader for plain
  workflow YAML, and writes a receipt of kind `workflow` only when the two files hold the same lines except
  for blank lines, whole-line comments outside a block scalar, and the `uses:` line of a step that keeps its
  action and moves to a 40-hex SHA whose trailing comment names a tag. Each pin goes through the tag check
  `verify-deps` makes: an annotated tag is followed to its commit, and a tag GitHub does not resolve refuses.
  A changed value, a new, removed or moved key, a changed `${{ }}` expression and a comment inside a `run: |`
  block (it is shell) leave a line with no counterpart and exit 3. So does a file the reader cannot read as
  plain on either side: a document marker or a second document, an anchor, an alias, a tag, a merge key, a
  key repeated in one mapping, a line that does not line up with the levels above it, a quoted string or flow
  collection that does not end on its line, a control character, and a file with no YAML content (an empty answer from GitHub included). The refusal names the
  file, the side, the line and the reason through `esc`. A workflow file that is added, removed, renamed,
  copied or changed only in mode, a file with no patch, and a file under `.github/workflows/` that is not
  `.yml` or `.yaml` (a script, say), exit 3 as well. A pin moved to an older verified tag earns a receipt. A list that repeats a name, is
  shorter than `changed_files` or cannot be read, and a patch that does not fit the head, exit 1. `merge`
  and `update` take the receipt only for a pull request whose every changed path is a workflow file (no
  suite ran, so a covered doc beside it exits 3), and the workflow paths must be under `PROD_GLOBS`, so a
  push after the receipt counts as a production change. Inside a run, a workflow change on any receipt but
  `workflow` or `dependency` exits 3. The reader is written out in both languages and needs no YAML library.
  The Rust gate has the same verb with the refusals in the same order and the same exit codes, a typed
  `WorkflowRefusal` variant for each message, and the receipt kind in `mx-receipt`. One table of 133 verify
  rows and 14 merge rows (`rust/crates/mx-gate/tests/fixtures/workflow_cases.json`) drives both the bash
  characterization cases and the Rust tests, with no row that only one language runs.

### Fixed

- **A signal ends the Rust gate the way it ended the bash gate: no scratch directory, no held merge window.** The bash
  gate removes its scratch directories and gives back the merge window in an `EXIT` trap that SIGHUP, SIGINT,
  SIGTERM and `timeout` all run. The Rust gate ran no destructor on a signal, so a verify that `timeout` ended left
  its source checkout and cargo target under the state directory, and a merge that was ended while `gh pr merge`
  ran kept the window until it expired. `mx_gate::trap` now stops the container run, forwards the signal to the
  other children, removes the armed paths and the sandbox's own directories, gives the window back, and dies of
  the signal (128 + n). A pipeline that a handler killed holds before it answers, as `RealProc` calls do, so the
  gate prints no verdict about it. `tests/characterization/gate-signals.sh` (8 cases) and two end-to-end tests
  measure it on both programs: the bash gate and the Rust gate pass all 8 cases, and removing the handler turns the end-to-end tests red.
  The Rust gate no longer prints `line N:` in its messages, the bash gate's own line numbers (decision PB-7).
- **The gate's text tests read frozen golden files, not `bin/maintainer-merge` or `lib/profile.sh`.** The recorder
  runs only with `MX_RECORD_GOLDEN=1` and replaces a golden file only with `MX_RECORD_GOLDEN_REPLACE=1`, after it
  compares. `scripts/rust-gate.sh` runs it as a step of its own.
- **The three `verify-deps` pin cases pass on the Rust tree.** The stub classifier of suite 06 left out the `pip`
  section, and the Rust gate refuses a verdict that omits a section (P3C-11). The stub prints `"pip": []` and a
  test and a differential variant hold the refusal.
- **A commit runs the offline suite once, and a commit that only concludes a merge runs no hook.**
  The pre-commit hook ran `tests/run-tests.sh` as its own step and again inside `scripts/check_claims.sh`,
  which already fails with the first failing cases when the suite is red and counts its cases, so every
  commit paid for the suite twice under the machine-wide lock. The separate step is gone and `check_claims.sh`
  runs at nice 15. A commit that concludes `git merge` skips the hook: its parents were gated when they
  landed and CI runs every gate on the merged tree of the pull request. Four worktrees committing in turn
  waited about half an hour per commit in the lock queue.

- **The Rust gate names the bash line of a missing argument again.** `missing_argument` held the line numbers
  of an older `bin/maintainer-merge` (406, 465, 1242, 1783 and 2155), and the generated differential showed
  them as 9 unexplained usage differences. Its test now reads each line from the bash file.
- **The end-to-end characterization case and `assemble-tree.sh` copy the tree with `cp`, not `tar`.** (closes [#254](https://github.com/agentsmith-tools/maintainer-agent/issues/254))
  Under the timer unit `RestrictSUIDSGID=yes` makes tar 1.35 fail with `Function not implemented` on the
  files it stats and creates. The case in `tests/suites/11-leases-deps-characterization.sh` piped
  `tar -c | tar -x` into its scratch repository, the pipe dropped tar's status, and the gate then refused
  `run-backends.sh` as a case filter because the copy had lost the file. The shell suite read
  `2194 passed, 2 failed` in the unit and was green in CI. The case now copies with `cp -a` and fails on a
  non-zero status, and a new assertion before the gate fails with its own message when
  `tests/characterization/run-backends.sh` is not in the copy. `rust/scripts/assemble-tree.sh` copies its
  file list with `cp --parents`, leaves out a tracked file the work tree has lost, and refuses when `cp`
  fails or the copy holds fewer files than git lists (an unreadable file was skipped without a word).
  `rust/scripts/test-assemble-tree.sh` gains `copy-deleted`, `copy-unreadable`, `copy-short` and
  `copy-links`. In a transient unit with the timer's four directives it went from 91 failed of 128 checks to
  0 failed of 139.

- **The cadence gate skipped a run that was within the timer's jitter of its minimum.** ([#335](https://github.com/agentsmith-tools/maintainer-agent/issues/335))
  A timer fires up to `RandomizedDelaySec` early, so a task whose `MIN_HOURS` equals its interval can meet a
  last success a few minutes short of the minimum and wait a whole interval for the next tick. `lib/run.sh` and
  `mx-run` now skip only when the age of the last success plus the delay of the task's timer is still short of
  `MIN_HOURS` (the whole-hour test still comes first). A delay that cannot be read counts as 0, the gate as it
  was.

## [0.13.0] — 2026-11-30

### Added

- **`maintainer-merge merge` waits for a merge queue.** ([#317](https://github.com/agentsmith-tools/maintainer-agent/issues/317))
  On a base branch with a merge queue `gh pr merge` only enqueues the pull request and exits 0, and GitHub
  lands it later (about 90 seconds on the scratch repository of lacs-project/sysknife#875). The gate printed
  `merged #N`, spent the receipt and gave back the merge window on that exit status. `merge` now reads the
  rule types of the base branch (`gh api repos/<slug>/rules/branches/<base>`, type `merge_queue`) before it
  takes the window, and a read that fails refuses. Under a queue it keeps every other condition, calls
  `gh pr merge` without `--delete-branch` (`gh` refuses that flag on a branch with a queue) and with
  `--match-head-commit`, prints `enqueued #N`, and reads the pull request every `MERGE_QUEUE_POLL_SECONDS`
  (20) for at most `MERGE_QUEUE_WAIT_SECONDS` (1500). It prints `merged #N`, says when the pull request closed
  no issue, spends the receipt and gives back the window only after a read shows `MERGED`. A pull request
  still `OPEN` at the deadline, or `CLOSED`, exits 1 naming the state it saw and keeps the receipt; a window
  this call took goes back and one held from an earlier `update` stays. `POST=off` prints that it would
  enqueue and waits for nothing. `update` on a base branch with a queue exits 3 ("this branch uses a merge
  queue; the pull request is not BEHIND and needs no update") before it asks for the window. `gh` has no field
  that says whether an `OPEN` pull request is still in the queue, so one that left it shows as `OPEN` until the
  deadline. The Rust `GhPort` carries the two reads and the landing of the merge call.
- **`maintainer-repo release-check` reads the `changelog.d/` fragments.** (closes [#321](https://github.com/agentsmith-tools/maintainer-agent/issues/321))
  lacs-project/sysknife#878 moved the release note into the pull request, so between a merge and the release bump
  `## [Unreleased]` is empty and the three lines that choose the digit read nothing: a security fix merged after it
  printed "Security section: no" and "removed-capability wording: 0 occurrence(s)". When `changelog.d/` exists, the
  check reads every `*.md` in it except `README.md` from the same working tree and appends each as an
  `### <first line>` block to the text the counts and the empty-section test read. A `none:` body adds nothing, and a
  first line that is not `Added`, `Changed`, `Fixed` or `Security` is named and not counted. The line
  `changelog.d fragments read: N` exists only when the directory does, so an empty directory and an unread one differ,
  and a fragment or directory it cannot read is named with a warning that the verdict rests on partial input. An
  uncommitted fragment gets the same "origin/main does not have it yet" note as an edited `CHANGELOG.md`. A name or a
  first line reaches the terminal with every byte outside a plain set shown as `?`. Without `changelog.d/` the report
  is the one it printed before. `bin/maintainer-repo` and the Rust build do the same, and nine scenarios under
  `tests/diff/scenarios/` and the generated differential compare them. The format stays sysknife's: this mirrors the
  file selection, the first line and the `none:` body, and `docs/release.md` lists what it leaves out.
- **A repository-wide merge window in `maintainer-merge`.** ([#315](https://github.com/agentsmith-tools/maintainer-agent/issues/315))
  One merge makes every other approved pull request `BEHIND`, and an interactive session and a timer run
  that each updated and merged a different pull request in the same minutes undid each other's work
  (lacs-project/sysknife#875 is the same cascade at queue scale). `maintainer lease check|take|release --window`
  is one reserved lease beside the per-pull-request ones, with their file format, mutex, expiry and
  holder, and `MERGE_WINDOW_TTL_SECONDS` (1800) as its TTL. `update` and `merge` ask for it after every other
  condition holds: another actor's live window exits 3 naming the holder, the note and the expiry, a window
  that cannot be read exits 1, and a free one is taken with the note `update #N` or `merge #N`. A successful
  `update` keeps it, `merge` releases it once `gh pr merge` succeeds, and a refusal or failure after the take
  gives back a window that call took. `verify` and `show` never touch it, `POST=off` takes nothing, and
  `maintainer status` lists it. The Rust `Helper` trait carries the same three calls. Two interactive sessions
  share the holder `interactive` until issue 194 gap 2 is fixed, so the window separates a timer run from an
  interactive session, not two terminals, and a web-UI merge or bare `gh pr merge` bypasses it.
  `update` already exited 3 for a fork whose author has not allowed maintainer edits; the template and sysknife review
  prompts now tell a run that exit 3 has two causes, and what to report for each.
- **`maintainer-merge approve-runs <pr> <sha>` approves a fork's held workflow runs, and nothing else does.**
  ([#316](https://github.com/agentsmith-tools/maintainer-agent/issues/316))
  The deny wall refuses `gh api ... actions/runs/<id>/approve` in every profile, so a first-time contributor's
  checks sat at `action_required` until a maintainer clicked, and the agent could only list them in its report.
  The verb makes the call from inside the script, after it has read the facts. It needs `APPROVE_RUNS=1`
  (default `0`, set in the sysknife profile only), a 40-hex `<sha>` equal to the head GitHub reports (read before and
  after the file list), an open pull request from a fork, and a changed-file list that is complete (the count equals
  `changed_files`, no path twice, at most 3000). It exits 3 without a call when any `filename` or `previous_filename`
  matches `.github/**` or a glob of `APPROVE_RUNS_DENY_GLOBS` (build scripts, `.cargo/`, Cargo and npm manifests and
  lockfiles by default), compared in lower case in the raw and the normalised spelling, so `.GitHub/`, `./.github/`
  and `crates/x/.github/` match. It approves only a held run of that head, of event `pull_request`, from the pull
  request's own head repository, and lists the others for the maintainer. It compares `total_count` with the runs
  read and refuses on a mismatch (the defect of #116), reads the runs back after the POSTs, and exits 1 with
  "not confirmed" when one is still at `action_required`. It takes no merge window and respects the lease on the
  pull request. `POST=off` prints the calls it would make. The sysknife review prompt and `lib/preamble-core.md` name
  the verb as the one approval and keep the warning about runs of a pull request that touches `.github/workflows/**`;
  the list for a human stays as the fallback on exit 3. The rendered rehearsal wall denies the verb, the live wall does
  not. The Rust port in `rust/crates/mx-gate` has the verb too (see Unreleased).
- **A profile for dllm-labs/mojo-dllm.** `profiles/mojo-dllm/` runs the `review` and `issues`
  tasks against a checkout the profile owns, with the settings of the sysknife profile
  (`POST` on, Dependabot minor bumps routed to `verify`). It has no verify suite, so it never
  merges a contributor's pull request; it reviews, comments, labels and reports the ones ready
  for the maintainer. The prompts carry the project's own rules (the Review table in its
  CONTRIBUTING.md, the `tests/test-count.txt` pin, the `[Unreleased]` CHANGELOG rule, the
  CODEOWNERS paths) and tell a run to read CI results and run nothing from a pull request.
  Timers fire at 13:17, 18:17 and 21:17 (review, about twice a day) and 14:17 and 19:17
  (issues). The install goldens list the two new timers.
- **`scripts/cutover.sh build --only NAME` stages only the programs that flip.** ([#308](https://github.com/agentsmith-tools/maintainer-agent/pull/308))
  `--only NAME` (repeatable) leaves the build directory holding the named programs and `install`, with
  `SHA256SUMS` and `BUILD_INFO` listing exactly those. `shadow` and `live` work from the files in the
  directory, so a subset build can be shadowed and installed on its own. An unknown name is refused before the
  first cargo build. A build without `run` cannot pass `shadow`, which needs at least one prompt compared
  through the Rust `run`; `docs/deploy/cutover.md` says so.

### Fixed

- **The deny wall denies approving a deployment held for a reviewer.** (closes [#319](https://github.com/agentsmith-tools/maintainer-agent/issues/319))
  An environment with a required reviewer holds a deployment until one approves it, and
  `POST /repos/{owner}/{repo}/actions/runs/{id}/pending_deployments` is the call that approves it. No environment
  waits on a reviewer today, so nothing was exploitable; the rule is in place before one does. Every profile now
  denies `gh api ... actions/runs/<id>/pending_deployments` and `.../deployment_protection_rule` for every method,
  in the Claude, opencode and Cursor walls. Reads of runs, jobs and deployments stay open. A case in
  `tests/suites/03-prompts-installers-walls.sh` probes fifteen commands per profile.
- **The deny wall denies approving a fork's workflow run.** (closes [#101](https://github.com/agentsmith-tools/maintainer-agent/issues/101))
  The prompts, lesson 96 and the 0.6.0 entry said the wall forbade the approval, and no rule did: `deny.json` denied
  `-X PUT` and `-X DELETE`, not `POST`, and the agent posts with `POST`, so two sysknife review runs approved a run
  and got `{}` back. Every profile now denies the endpoint itself, `gh api ... actions/runs/<id>/approve`, in any flag
  order and with an implicit `POST` from `-f`, in the Claude, opencode and Cursor walls. Reading runs and posting
  comments stay open. The sysknife review prompt named the wrong rule ("your wall denies `gh api ... POST`") and now
  names the endpoint. A case in `tests/suites/03-prompts-installers-walls.sh` probes eleven commands per profile.

- **`maintainer file-issue` shows why `gh issue create` failed.** ([#299](https://github.com/agentsmith-tools/maintainer-agent/pull/299))
  The failure message printed gh's stdout, which is empty when gh fails, so it ended at the colon. It now carries gh's exit
  code and stderr, and says so when stderr is empty. `tests/test_file_issue_stderr.py` had no suite case naming it, so CI
  never ran it; a case in `tests/suites/11-leases-deps-characterization.sh` runs it now, with assertions for the exit code
  and the empty-stderr fallback. Issue #292.
- **The Rust `mx-verify-deps` asks the `maintainer` in its own tree about a lease.** ([#301](https://github.com/agentsmith-tools/maintainer-agent/pull/301))
  It looked beside `current_exe()`, which names the `.rust-bin/` copy under the wrapper layout, so it asked the one on
  `PATH`. It now looks beside `argv[0]` first, taken as an absolute path because `RealProc` refuses a relative program
  with a slash, then beside the executable. Tests start it through `RealProc`, with a relative `argv[0]` and with a helper
  in both directories. Issue #277.
- **The Rust run keeps the pre-lock log when folding it into the run's log fails.** ([#302](https://github.com/agentsmith-tools/maintainer-agent/pull/302))
  It removed the log even when the lines had not been appended, which loses them; `lib/run.sh` removes it only after
  `cat >>` succeeds. `append` returns whether every byte was written, and tests cover a fold that fails on the write side
  and one that fails on the read side. The lifecycle harness strips carriage returns from `defaults.env`, so a CRLF
  checkout no longer fails 87 of the 96 lifecycle tests. Issue #276.
- **`maintainer audit` accepts a quoted command only as one whole shell statement of the record.** ([#300](https://github.com/agentsmith-tools/maintainer-agent/pull/300))
  A claim without `...` passed as a substring of the flattened record, so `gh pr merge 12` passed against a run that
  merged 123, and a claim that dropped a trailing `--admin` passed too. The record now keeps its line breaks, and a
  claim must sit between statement boundaries: a line start, `$ ` or one of `; & | (` on the left, and a line end,
  ` $ `, one of `; | ) < &` or a redirect such as `2>&1` on the right. Measured on 2,165 quoted commands from real run
  reports, the first draft of the rule (whole entries only) rejected 1,251 of the 1,947 claims the old test accepted,
  mostly commands run in a pipeline or a chain; the rule as merged rejects 9, all abridgements. The `...` branch keeps
  its substring weakness (issue #303). Issue #290.
- **`maintainer gc` refuses a `RETENTION_DAYS` below 1.** ([#313](https://github.com/agentsmith-tools/maintainer-agent/pull/313))
  A value of 0 or less deleted every log and draft. `gc` now refuses it and names the setting, so nothing is
  deleted. Issue #192.

## [0.12.0] — 2026-11-25

### Security

- **`maintainer-merge` hardening, found by the review of the Rust port.**
  `verify` refuses a test filter that holds anything but letters, digits and
  `_ . : / -` and spaces, or starts with a dash: the filter reached `sh -c` in the
  container and could forge a passing clean run and a failing mutated run.
  `show` takes its argument through the pull request number check, and `show`
  with no argument passes each receipt file name to Python as an argument, where
  a name used to be spliced into the program text. `MAINTAINER_POST` accepts
  only `on` and `off` and exits 64 on anything else; `OFF`, `false` or a typo
  used to post for real. `PROD_GLOBS` is split on every whitespace, so patterns
  after the first line are no longer dropped. The mutation reaches `sed` as
  `-e EXPR --`, so a mutation starting with a dash is an expression and not an
  option. Suite arguments for the container are read one per line, so a blank
  inside an argument no longer splits it. Cases: `tests/characterization/gate-hardening.sh`.

### Changed

- **`tests/run-tests.sh` is a driver plus eleven part files in `tests/suites/`.** One
  `shellcheck` over the 12,260 line file peaked at 9.2 GB resident (14.4 GB in one run). The sweep
  reached 9 to 10 GB three times in one day, and systemd-oomd killed the terminal scope once.
  The cases are the same cases in the same order, run in the same shell: the suite still prints
  1851 passed, 0 failed (260 source-coupled cases) and the same lines. The driver sources the
  parts from an explicit list and fails naming any part that is missing, listed twice, without a
  bash shebang, empty of cases or unlisted, and fails the run if a part ends the shell before the
  summary. The exact total stays pinned by the `tests` figure in `check_claims.sh`. The largest file now lints at 484 MB.
  A new case goes into the part that fits its topic. The skip line for a source-coupled block now names the part file and the line in it.

- **`CONTRIBUTING.md` and `docs/roadmap.md` say that a new backend is a Rust change.** ([#281](https://github.com/agentsmith-tools/maintainer-agent/pull/281))
  Both told a contributor to write `lib/backends/<name>.sh`. The Rust `run` refuses every backend name
  outside the four it knows. `CONTRIBUTING.md` now names the crate, the six questions of the `Backend`
  trait, the registry, the tests and the mutant entries a backend needs, and says that an unknown or
  path-like `BACKEND` ends the run with exit 64. `docs/roadmap.md` points at the same crate.

### Added

- **The five repository checks are characterized.** `tests/characterization/checks-*.sh`
  records what `scripts/check_claims.sh`, `scripts/verify-action-pins.sh`,
  `scripts/shellcheck-sweep.sh`, `evals/run-evals.sh` and `tests/containment-probe.sh`
  do today: every message, stream and exit code, the order and argument vector of every
  tool call (`systemd-run`, `nice` and `shellcheck` for each linter run; the flags and the
  eleven payloads of the containment probe), and the defects that stay (a missing `gh`
  reads as "not a tag", a runtime that prints nothing reads as "stopped" for nine of
  eleven attacks, file names with white space are never linted). 220 cases;
  `mutants-checks.py` replays 205 mutants of the five scripts, each caught by a named case.
- **CI runs the characterization cases, and the merge gate has a suite for
  them.** The `characterization` job runs `tests/run-characterization.sh`. The
  new `characterization` suite in `profiles/magent/verify.d/` takes one case file
  name as the filter (validated as a case file name), so
  `maintainer-merge verify <pr> <sha> <case-file> <sed> characterization` can
  prove a change to the orchestrator, backends, classifier, installers, doctor or
  repo tool. A suite that defines `suite_named_only` is never inferred by
  `pick_suite`, so shell and docs pull requests keep their suites.
- **`scripts/cutover.sh` moves a machine to the Rust programs and back.**
  `build` makes a path-free release build of every shipped Rust program with a
  sha256 table, `shadow` compares the deployed bash programs with the build on the
  machine's own profiles (prompts, doctor, repo, merge verbs, installers, the five
  checks) behind shims that refuse every write, `live` installs the build only when
  `shadow-ok` holds the table of what is in the directory and reads the machine
  back, `status` says which programs are bash or Rust by sha256 against
  `RUST_STAMP`, and `rollback` puts the saved bash originals back from the stamp
  alone, with no Rust binary. 252 cases in `tests/characterization/cutover-*.sh`,
  128 mutants in `mutants-cutover.py`, and a differential of `rollback` against
  `install --rollback` over 32 states
  (`rust/crates/mx-install/tests/cutover-rollback.sh`). See
  `docs/deploy/cutover.md`.

- **The Rust port of the shell tools is built and proved, and the deployed programs stay bash.**
  `rust/` now holds `mx-receipt` (receipts that are byte-compatible with the bash gate's, signed
  and checked in the gate's order), `mx-profile` (profile loader, secret scrubber and failure
  classifier), `mx-doctor` (`maintainer-doctor`), `mx-repo` (`maintainer-repo`), `mx-checks` (the five
  repository checks), `mx-install` (`install.sh`, `new-profile.sh` and the platform scripts),
  `mx-backends` (the four agent backends as plan builders), `run` (the orchestrator of
  `lib/run.sh`, with `RealPipe`), `mx-suite` and `mx-sandbox` (the suite host, selector and
  container sandbox of the gate) and `mx-gate` (the `maintainer-merge` engine, its adapters, the
  `maintainer-merge` binary and `verify-deps`, the dependency-bump receipt checks). Each crate
  is held to the bash by the same three means: the characterization cases run against both trees,
  a seeded differential that compares stdout, stderr, exit code and the argv of every stub call, and
  a table of mutants that each fail a named assertion. Every difference from the bash is a recorded
  decision with a test that names it; the black boxes list the pinned ones. Examples from the pull
  requests: `mx-doctor` 3250 comparisons with 0 differences, `mx-install` 613 comparisons with 613
  identical and 78 of 78 mutants killed, `mx-checks` 220 of 220 characterization cases on both trees
  and 121 mutants, `mx-sandbox` 2191 comparisons with 0 unexplained. A timeout too large for the platform
  clock now means no deadline in `RealProc` and `RealPipe`, where it used to panic. `maintainer-merge`
  in Rust builds the real suite host, selector and sandbox, so `verify`, `verify-part` and a merge or update on a
  receipt proved in parts run in place of answering `NO_SUITE_HOST`; 305 more differential scenarios
  and `mx-gate/tests/verify_end_to_end.rs` cover it. Nothing is installed by any of this. The
  programs on the machine stay bash until `scripts/cutover.sh live` is run. ([#294](https://github.com/agentsmith-tools/maintainer-agent/pull/294))

### Fixed

- **The shellcheck sweep cap moves from 12G to 18G.** `shellcheck` on `tests/run-tests.sh`
  (12,260 lines) peaks at 14.4 GB resident, so the 12G scope killed the linter and every
  commit hook failed on that file. The cap is still `MAGENT_SWEEP_MEM_MAX`. The split above
  is the follow-up that makes no single lint need this much.

- **`install --rollback` no longer follows or replaces a symbolic link.** A link
  where an installed program, its saved original or `RUST_STAMP` sits is refused
  before anything moves, and a stamp that lists a program twice is refused
  instead of failing half way through.

- **`maintainer start` survives a truncated last-task baseline, and `finish` replaces the baseline atomically.** ([#285](https://github.com/agentsmith-tools/maintainer-agent/pull/285))
  `finish` wrote `last-<task>.json` with `write_text`, so a kill during the write left truncated JSON, and every later `maintainer start <task>` raised `JSONDecodeError` until someone deleted the file. `start` now treats an unreadable baseline as no previous baseline and adds a note that names the file. `finish` writes a temp file beside the target and `os.replace`s it into place, so an interrupted write leaves the old baseline intact.
- **`run.sh` tells a lock error from lock contention.** ([#243](https://github.com/agentsmith-tools/maintainer-agent/pull/243))
  Only `flock` exit 1 is contention (exit 75). A missing `flock`, an invalid `MAINTAINER_LOCK_WAIT` and any other `flock` failure used to exit 75 with "another run held the lock". They now raise a real alert and exit 1. `install.sh` refuses to run without `flock`, and `maintainer-doctor` prints a `flock on PATH` check.
- **`run.sh --show-prompt` leaves no trace.** ([#246](https://github.com/agentsmith-tools/maintainer-agent/pull/246))
  The `RETURN` trap never fired on `exit`, so every preview, and every run that left after writing the prompt, kept the full prompt in `TMPDIR`. The file is now removed on exit. A preview that hits a refusal still prints it and keeps its exit code, and it no longer records a failure, raises a toast or runs `MAINTAINER_ALERT_CMD`.
- **`run.sh` fails closed on prompt assembly errors.** ([#242](https://github.com/agentsmith-tools/maintainer-agent/pull/242))
  A missing or unreadable common preamble or task prompt used to let the run carry on and send a partial prompt. The run now refuses before the backend starts and reports a prompt assembly error. A maintainer name that holds a backslash, `&` or `|` is escaped for `sed` and stays literal in the prompt.
- **`install-cron.sh` no longer wipes the crontab when `crontab -l` fails.** ([#231](https://github.com/agentsmith-tools/maintainer-agent/pull/231))
  The script read `crontab -l` with `|| true`, so a spool error or a permission problem counted as an empty crontab, and the install (and `--remove`) wrote back only the maintainer block, deleting the user's other jobs while reporting success. A failure counts as an empty list only when its message says `no crontab for`; any other failure prints the error and exits 1 before anything is written. The call runs under `LC_ALL=C` so the match holds on a localized system.
- **The installer removes every artifact on uninstall and leaves foreign files alone.** ([#240](https://github.com/agentsmith-tools/maintainer-agent/pull/240))
  `uninstall` now removes `maintainer-mcp` and reports all five commands. It removes the maintainer systemd unit files and timer stamps even when no systemd user session answers, and runs `daemon-reload` only when the session is available. Timer stamps that Maintainer Agent did not create survive ([#249](https://github.com/agentsmith-tools/maintainer-agent/pull/249)), unrelated files in the timer directory stay, and the audit trail is kept.
- **The installer enables a timer only for a deployed profile.** ([#250](https://github.com/agentsmith-tools/maintainer-agent/pull/250))
  A checkout that carries only one profile (the `magent` profile in the regression test) used to try to enable the timers of profiles it does not have. The installer now enables timers for deployed profiles only and reports each timer unit it skipped. It still refuses when no timer unit can be enabled.
- **`install.sh` accepts a checkout whose only profile is not `sysknife`.** ([#211](https://github.com/agentsmith-tools/maintainer-agent/pull/211))
  After copying `profiles/`, the script checked for `profiles/sysknife` and stopped with `profiles did not land where run.sh expects` (exit 1), so the units were never copied and the timers never enabled. The check now needs at least one deployed `profiles/*/profile.env`. The dry-run path is unchanged.
- **Cron entries append their output to `$STATE_DIR/logs/cron.out`.** ([#212](https://github.com/agentsmith-tools/maintainer-agent/pull/212))
  The entries sent stdout and stderr to `/dev/null`, so the refusals `run.sh` prints before it opens its own log (unknown profile or task, missing `profiles/`, a task started inside another run) left no trace on a host without a journal. The install step now creates `$STATE_DIR/logs`.
- **`opencode` receives its prompt on stdin, and `cursor` refuses a prompt over the argument limit.** ([#230](https://github.com/agentsmith-tools/maintainer-agent/pull/230))
  Both backends passed the whole prompt as one argument. A large context block crosses Linux's 131072-byte limit per argument, the backend never starts, and the alert said only "opencode exited non-zero". `opencode` now reads the prompt from stdin. `cursor` refuses a prompt of 131072 bytes or more before it starts and logs why. The new failure shape `argument-list-too-long` (`needs_human`) names the cause.
- **`maintainer audit` matches a quoted command whole.** ([#232](https://github.com/agentsmith-tools/maintainer-agent/pull/232))
  A claim longer than 40 characters passed when only its first 40 characters occurred in the command record, so a quoted `gh pr merge ... --squash --admin` passed against a record that held `--rebase`. An abridged claim with `...` was compared only on the text before the ellipsis. The whole claim must now occur in the record. For an abridged claim, each fragment between the ellipses must occur, in order.
- **`maintainer claims` reports an unreadable comment thread as `UNREADABLE` and exits 1.** ([#238](https://github.com/agentsmith-tools/maintainer-agent/pull/238))
  An unreadable thread counted as idle time `-1`, printed as `-1d  active`, and the command exited 0, so the stale-claim check went quiet during an outage. It now prints `UNREADABLE #N`, says the idle time is unknown and exits 1 after the listing. An empty thread still counts as `-1`.
- **A failed fetch of a pull request head is noted.** ([#237](https://github.com/agentsmith-tools/maintainer-agent/pull/237))
  `refresh()` discarded the return code of the `refs/pull/N/head:pN` fetch, so a failed fetch left `pN` at its old head and the run reviewed that code as current. A non-zero code now adds `PR #N head not fetched, local pN is stale` to the notes.
- **The node suite can mutate the README it claims, and its image carries `git`.**
  The suite claims `packages/setup/*`, which includes the package README, but its mutate glob
  listed only `*.js`, `*.mjs` and `*.json`. A pull request that changed the README and the test that compares it
  with `--help` gave the gate no changed file to break, and `maintainer-merge verify` refused to record a
  receipt for it. The glob now includes `*.md`. The image recipe adds `git`, which
  `tests/wizard-harness.mjs` runs, and `suite_needs` names it so `maintainer-doctor` checks it inside the
  image.

## [0.11.0] — 2026-11-09

### Security

- **`merge` refuses a head it cannot read.** ([#216](https://github.com/agentsmith-tools/maintainer-agent/pull/216))
  The merge read the pull request's head with no check of `gh`'s exit status. A
  `gh` that failed there left the head empty, and the merge ran with
  `--match-head-commit ""`, which removes the fence against a push landing
  between the last check and the merge. The head must now be read and look like a
  commit id before any other fact is read, or the merge refuses (plan decision
  F9). Found while writing characterization cases for the gate.
- **`verify` refuses a mutation of production code the pull request did not
  change.** ([#216](https://github.com/agentsmith-tools/maintainer-agent/pull/216))
  The check asked whether the mutation hit production code and never whether it
  hit the diff, so a mutation of any other production file earned a receipt that
  spoke for a change nothing there had broken. The refusal names the mutated file
  and the production files the pull request changed. An automated review of the
  commit that added the production check found it.

### Added

- **`maintainer-merge update <pr>` brings an approved `BEHIND` pull request up to
  date** (maintainer decision, 2026-11-09: when Update branch is the only thing
  missing, the agent does it). `merge` died on `BEHIND` and the wall denies
  `gh pr update-branch`, so approved pull requests waited for a human click. The
  command acts only when `mergeStateStatus` is exactly `BEHIND`, the author is not
  Dependabot (`maintainer deps rebase` is that path), this account approved the
  current head and `reviewDecision` is `APPROVED`, a valid receipt exists (the
  checks `merge` applies, now shared functions), nobody else holds a live lease,
  and GitHub lets us push to the head. A fork whose author has not allowed
  maintainer edits, or a 403 from the API, exits 3 and says the author must press
  Update branch. It calls the REST endpoint with `expected_head_sha`, never runs
  git on the contributor's tree and never pushes, reads the new head back (bounded
  by `UPDATE_READBACK_READS`, `UNKNOWN` counts as not yet) before it reports
  anything, and reports whether the approval survived without approving. `POST=off`
  rehearses. The deny wall still denies `gh pr update-branch`, now also
  `gh api *update-branch` in any flag order, and allows the wrapper; the three
  review prompts name the order verify, approve, update if BEHIND, wait for green,
  merge. Lesson 120.
- **`MX_TREE` runs the offline suite against any tree with the repository
  layout.** ([#213](https://github.com/agentsmith-tools/maintainer-agent/pull/213))
  The first output line names the tree under test. A tree without
  `bin/maintainer-merge`, `lib/run.sh` or `profiles/` exits 2 before any case
  runs. 255 cases that read program source are tagged, and
  `MX_SKIP_SOURCE_COUPLED=1` skips them and counts each as a skip, for a tree
  whose programs are compiled.
- **A differential recorder compares two program trees.**
  ([#217](https://github.com/agentsmith-tools/maintainer-agent/pull/217))
  `tests/diff/record.sh` runs 17 scenarios under `env -i` with logging stubs and
  writes the argv each stub received, the exit code, stdout, stderr and a hash of
  the state tree. `compare.sh` exits 0 only for zero differences and 2 for any
  harness fault. Its blind spots (cross-stub call order, stub environment and
  stdin, timestamp format) are recorded in the migration plan before it gates a
  port.
- **170 characterization cases pin what `maintainer-merge` does.**
  ([#216](https://github.com/agentsmith-tools/maintainer-agent/pull/216))
  `tests/run-characterization.sh` covers the `gh pr merge` argv, the `POST=off`
  rehearsal, usage and exit codes by value, the check board, the staleness check,
  `identity()` failures, stdout against stderr, hostile `show` arguments and a
  known-answer receipt vector. Each case runs under `env -i` with stubbed `gh`,
  `podman`, `docker`, `curl`, `wget`, `ssh` and `flock`.
- **A Rust workspace skeleton.**
  ([#215](https://github.com/agentsmith-tools/maintainer-agent/pull/215))
  `rust/` holds `mx-core` (`Fact`, `Refusal` with an exhaustive exit-code table,
  `NonEmpty`) and `mx-ports` (traits, fakes and `RealProc`), a clippy ban on
  `Command::new` outside `mx-ports`, `scripts/rust-gate.sh` and a `rust` CI job.
  No program is ported yet: the bash programs are the ones that run.

### Fixed

- **The sysknife node suite can run `setup-contract.test.mjs` unmutated.** The
  suite ran in the bare `node:24-slim` image, which has no `nc`, and that test
  probes a Unix socket with netcat. The clean run failed, no receipt was
  earnable, and sysknife#749 (test-only, approved) waited two review runs. The
  suite now builds `localhost/sk-node:1` from `node.Containerfile` (node:24-slim
  plus `netcat-openbsd`), and `maintainer-doctor` checks the image carries `nc`
  and the recipe matches.
- **Concurrent commits can no longer take the machine out of memory.**
  ([#214](https://github.com/agentsmith-tools/maintainer-agent/pull/214),
  [#216](https://github.com/agentsmith-tools/maintainer-agent/pull/216))
  On 2026-11-09 four worktrees committed at once. Two shellcheck sweeps
  (`tests/run-tests.sh` alone peaks at 8.7 GB) overlapped, and the kernel hit a
  global OOM twice and killed the terminal. An address-space `ulimit` does not
  bound shellcheck: it exits 251 on that file at 6 GB and at 12 GB. The sweep now
  waits for 10 GiB of free memory and refuses with 75 when it never comes, runs
  one shellcheck per script in a systemd scope with `MemoryMax=12G` and no swap,
  and runs at nice 15. The pre-commit hook takes one lock per machine,
  shared by every worktree, in a private directory the user owns: it never
  follows a symlink and never truncates the lock file. CI skips the gate and the
  cap.

## [0.10.1] — 2026-11-03

### Fixed

- **An unattended `verify` extracts the pull request.** The timer unit sets
  `RestrictSUIDSGID=yes`, whose seccomp filter cannot read the struct `openat2`
  takes and answers ENOSYS. tar 1.35 creates every file through `openat2`, so
  `git archive | tar -x` wrote nothing, the pipe dropped tar's status, and the
  rust suite failed with a message that blamed the container's network. From
  2026-10-29 to 2026-11-02 no unattended run could verify or merge (#158). The
  tree now comes from `git read-tree` and `checkout-index`, and a count of
  tracked files against files on disk refuses a partial or empty tree. Each
  guard has its own test, and each was proved by deleting it. `maintainer-doctor`
  has a Sandbox section that extracts a tree inside a transient unit carrying
  the directives read from the installed unit.
- **An install refused for a run in flight writes nothing.** The check sat just
  above the step that replaces `profiles/`, so a refused install had already
  replaced `run.sh`, `defaults.env` and every script and stamped `VERSION` with
  the new release. On 2026-10-29 that left the v0.10.0 deploy reporting
  `v0.10.0` after the installer had refused. The check now runs before the
  first write, and a test drives `install.sh` against a held lock and requires
  zero files written.

## [0.10.0] — 2026-10-29

### Security

- **The dependency classifier reads a diff the way git wrote it.** It split the
  diff with Python's `splitlines()`, which also breaks at form feed, vertical
  tab, `\x1c`-`\x1e`, NEL, U+2028, U+2029 and a lone CR, and it skipped any
  line starting `--- ` or `+++ ` as a file header, inside a hunk too. Both hid
  content from every arm: a pip line `+...\x0c -e git+https://...` classified as
  a clean bump, and so would a workflow pin line carrying a step after U+2028,
  which YAML reads as a line break. The diff is now split on newline alone, any
  changed line holding one of those characters is refused, hunk lines are
  counted from the `@@` header instead of guessed from their prefix, the input
  must be UTF-8, and a diff that renames, copies or deletes a file, or names a
  file without changing a line of it, is refused. 25 recent sysknife Dependabot
  pull requests classify exactly as before ([lesson 119](docs/lessons.md)).
- **`verify-deps`, `maintainer deps` and `maintainer screen` read the net diff,
  not `gh pr diff --patch`.** An mbox carries every commit message, and a
  message is author text: one could hold a forged `diff --git` and a hunk
  removing `evilpkg==0.1`, so a pull request adding `evilpkg` read as an
  upgrade. The classifier refuses mbox input by name, and every test stub for
  `gh pr diff` fails if `--patch` is asked for again. Flagged by an automated
  security review of the pushed branch.
- **A requirements file is read whole, the way pip reads it.** A diff shows
  three lines of context, and pip's reading depends on lines it does not show:
  a trailing backslash joins the next unchanged line (an `--index-url` line
  swallowed this way read as a clean bump), a `# coding:` cookie on line 1 or 2
  re-decodes the file, and a hash chain can start far above the hunk.
  `verify-deps` now fetches each requirements file at the merge base and the
  head, reads both with `scripts/verify_pip_files.py` (pip's own line joining,
  comment stripping and option split; printable ASCII only, no cookie, no BOM,
  no option lines), and refuses unless the pins that moved are exactly the ones
  the diff gave.
- **The other arms check that a bump still names the same thing.** A workflow pin
  repointed at another owner's action, or a new `uses:` step, passed: the gate
  only asked whether the comment's tag exists in that action's repository. Now
  the added and removed pins must name the same actions. A `package.json` value
  must be a semver range under a dependency the manifest already had (a tarball
  URL, `github:`, `npm:` alias, a dist-tag, a rewritten script and a new `"main"`
  all passed). A `resolved` URL must start with `https://registry.npmjs.org/`
  exactly, since Node and `urlparse` disagree about `evil.example\\@registry...`.
  A `Cargo.toml` literal that moved must be a version, not a git URL or a
  `package =` rename. A Dockerfile stage keeps its name and count. A blank
  `CARGO_LOCK_OK` entry made the Cargo.lock line check pass every line; it is
  gone. A line past a hunk's declared counts is refused instead of dropped.
- **`verify-deps` gives the classifier 60 seconds** (`MAINTAINER_CLASSIFY_TIMEOUT`)
  and refuses by name when it runs out, so an input that makes a pattern
  backtrack cannot stall an unattended run. `maintainer deps` uses the same
  bound, and the Dockerfile arm no longer costs quadratic time.

### Added

- **`verify-deps` gates a hash-pinned pip bump.** sysknife added a pip ecosystem
  for `tools/ci-python` on 2026-10-29, and its first Dependabot bump, #735
  (PyYAML 6.0.2 to 6.0.3), was refused as "not dependency metadata", which left
  a hand receipt or `gh pr merge --admin` as the only ways to land it. The
  classifier now has a `pip-requirements` arm for `requirements*.txt` whose
  grammar is an allowlist: a `name==version` pin, an indented
  `--hash=sha256:` line, a comment. `--index-url`, `--extra-index-url`, `-e`,
  `name @ url` and ranges match none of it and are refused on either side of
  the diff, since dropping a private index is a new place to download from as
  much as adding one. A bump must move the version of a package the file
  already pins, upward, with the same marker and new hashes: a swap, a removal,
  a marker flip, a downgrade, a pin moved without its hashes and a package
  added twice are each refused. pip reads every space-separated token from the first one
  starting with `-` as an option, quotes or not, so a requirement line with such
  a token is refused too: the marker slot cannot carry `--config-settings`. A hash with no added requirement above it, and a
  requirement that arrives without hashes in a hash-pinned file, are refused.
  `scripts/verify_pypi_release.py` then asks PyPI's JSON API for that release
  and refuses a yanked release, one with no files, and any hash that is not one
  of its files; `verify-deps` counts declared against verified packages. Each
  refusal test asserts its reason text, and 56 mutants
  ([lesson 118](docs/lessons.md)).

## [0.9.0] — 2026-10-28

### Security

- **A pin comment is a tag GitHub has, not a path GitHub normalises.**
  `verify-deps` resolved a pin's comment through `commits/<comment>`, which follows
  any ref, and GitHub normalises `..` in the path first: a pin to a pull request's
  head, commented `pull/1/head` or `v4.2.2/../pull/1/head`, read `(GitHub agrees)`
  and earned a dependency receipt (lesson 117, same class as sysknife GHSA-j754).
  The classifier now refuses a comment or action path with an empty segment, a
  segment starting with `.` or `-`, or a character outside a short ref alphabet,
  naming the file and line. `verify-deps` asks `git/ref/tags/<tag>`, requires
  `.ref` to be exactly `refs/tags/<tag>`, follows an annotated tag through at
  most four tag objects to its commit, and asks `git/ref/heads/<branch>` for
  `refs/heads/<branch>` before it compares a branch pin.

### Added

- **`maintainer deps`: drive Dependabot pull requests.** `verify-deps` could
  receipt a pure dependency bump and nothing drove it: the review treated a
  Dependabot pull request like a contributor's, and sysknife #688-#692 sat a
  day untouched. `deps [pr...]` lists every open pull request by
  `app/dependabot`, or the ones named, and prints one block each: the identity
  it checked (the branch in this repository, every commit authored by
  `dependabot[bot]`, committed by it or by GitHub, and signed: GitHub derives a
  commit's login from its email, so only the signature is out of a pusher's reach),
  the members of the `updated-dependencies` block with their semver class, the
  classifier's verdict, the CI counts (a check whose conclusion is the empty
  string is pending) and the merge state, then one `next:`: `rebase`, `wait`,
  `investigate <check>`, `verify` or `human`, with the changelog link of every
  semver-major member. Any other commit makes it `review as a contributor PR`.
  It exits non-zero naming every pull request it could not read, and every
  name it prints that GitHub returned, check names included, is flattened to
  one line and capped, since the `next:` line is what an unattended run acts on.
- **`maintainer deps rebase <pr>`** posts `@dependabot rebase` once per head, only
  on a verified Dependabot pull request that is `BEHIND` or `DIRTY` and that no
  other actor has leased, reads the comment back, and rehearses at `POST=off`.
- **A Docker digest bump can be verified.** Dependabot writes no `update-type`
  when a base image keeps its tag and only the digest moves. When every changed
  file is a Dockerfile and every image keeps its image and tag (the classifier
  now reports `same_tag` per image), `deps` routes it to `verify` at `patch` or
  `minor`, and `verify-deps` checks the digest against the registry. A tag change
  or any other change without a semver class still goes to a person.
- **New defaults** `DEPS_AUTOMERGE` (`minor`; `none`, `patch` or `minor`),
  `DEPS_UNKNOWN_READS` (3) and `DEPS_UNKNOWN_WAIT` (5). The sysknife and magent
  profiles set `DEPS_AUTOMERGE="minor"`.
- **The sysknife, magent and template review prompts drive Dependabot pull requests with
  `maintainer deps`**: no reply to the bot, no next-issue invite, one merge at a
  time, and every `human` under `## Ready to merge, awaiting Vladimir` with the
  upstream changelog read for each major member.

### Changed

- **The deny wall denies `gh pr update-branch`** in every profile. A commit of
  ours on a Dependabot branch stops Dependabot rebasing it for good, and on a
  contributor's branch it is a push the doctrine already forbids.

## [0.8.1] — 2026-10-27

A verify cleans up after itself on every exit and keeps its scratch on disk, no
shipped script pipes into `grep -q`, and every figure in the docs is rendered
from its source.

### Changed

- **Every figure in the README and the docs is rendered from its source, never
  typed.** A number that describes the project is a marker,
  `<!-- fig:NAME -->VALUE<!-- /fig -->`, that `scripts/render_figures.py` counts
  from the tree. The suite size and the lesson count are a rounded floor ("1,300+",
  "110+"), so a pull request that adds a test or a lesson no longer hand-edits three
  to five lines; backends, evals, denied verbs, profiles, user stories and gaps stay
  exact and are rendered too. `--check` refuses a stale marker, an unknown name, a
  malformed or nested marker, a marker in a code fence, a figure typed outside a
  marker, a site that stopped stating its figure, a tree with no markers and a
  source it could not read; `--write` repairs stale values and is idempotent.
  `check_claims.sh` and `check_drift.py readme-counts` count through the same module
  and no longer match typed numbers, the hook and CI run the figure check, and the
  drift cases that mutated literal counts mutate marker contents. Two drift tests
  had gone vacuous because they matched the literal 110.

### Fixed

- **A verify no longer leaves the pull request behind** (#111). The extracted
  tree and its cargo target now live under `$STATE/verify-work` on disk, and one
  `EXIT` trap removes them on every exit, a refusal included. On a tmpfs `/tmp`
  two refused verifies had kept 12 GB in RAM and pushed the next verify's rustc
  past its container's memory limit (lesson 115).
- **No shipped script pipes into `grep -q`** (lesson 116). Four sites read a
  match as a failure whenever `pipefail` saw the writer take SIGPIPE: fixup's
  sign-off check (seen flaking), prune's open-PR keep test, the doctor's timer
  check and fixup's test-count check. The suite now refuses the shape anywhere
  in `bin/`, `lib/`, the installers and the verify suites.

## [0.8.0] — 2026-10-26

A timer run and an interactive session can see each other through leases, a pull
request stalled on mechanical review items can be finished by a script, and
every tunable has one default that the docs are checked against.

### Added

- **`maintainer stalled` and `maintainer-repo fixup`: finish a pull request the
  author left on mechanical review items.** Contributor pull requests sat on
  CHANGES_REQUESTED for days when all that remained was a rebase, a test count
  that moved under them or one doc line, and the doctrine forbade touching their
  branch (story 15). The review prompts now end every CHANGES_REQUESTED body with
  a hidden `fixup-items` marker naming the head and a closed list of kinds
  (`rebase`, `test-count`, `doc-line`). `stalled` lists the pull requests whose
  maintainer review carries one for the current head, with no author commit,
  comment, review or thread reply since, older than `FIXUP_QUIET_DAYS` (10).
  `fixup` posts one heads-up, waits `FIXUP_NOTICE_DAYS` (5), then works in a
  scratch clone with no hook run: it rebases or applies a patch the run wrote
  (capped at `FIXUP_MAX_LINES`, 20; never production, `.github/` or anything the
  screen calls executable; a test count must match the profile's own
  `FIXUP_COUNT_CMD`), commits as the maintainer with a `Co-authored-by` trailer
  for the author, pushes with `--force-with-lease` against the checked head when
  it rewrites, and reads the head back before it says it worked. Substantive
  items, conflicts, `maintainerCanModify=false`, bots, `action_required` runs and
  any author activity are refused in code, and `--dry-run` and `POST=off` push
  nothing. The write happens in the script, never through the model. Story 15 is
  no longer a gap. New `maintainer fixup-check <pr>` prints the check the script
  runs.
- **`maintainer lease`: say who is working a pull request.** A timer run and an
  interactive session worked #637, #658 and #660 at the same time on 2026-10-25
  (docs/lessons.md 8 and 80 are the same fault), and the run's report could not
  tell whose review it had found. `lease take <pr>... [--ttl D] [--for TEXT]`
  writes a small file under `leases/` naming the holder, the note, and when it
  expires; `take` refuses another holder's live lease and names them, renews
  its own, and prints a takeover of an expired one; `check <pr>` exits 0 free or
  yours, 1 held, 2 unreadable (never free); `release <pr>...` frees yours. The
  read-decide-write step runs under a short flock, so of two simultaneous takes
  exactly one wins. New default `LEASE_TTL_SECONDS` (3600).
- **A run says it is running.** `run.sh` writes `leases/run.json` (task, pid, run
  id) right after it takes `run.lock` and removes it on every exit, through an
  internal `maintainer run-lease` verb. Liveness is never read from the file or
  a pid: `maintainer status` asks the lock, so a file left by a killed run
  beside a free lock prints as stale and is ignored. `status` gains a `leases`
  block (the run, then each PR lease with holder, note, renewed-ago and
  expires-in; expired ones marked and ignored). An interactive `lease take`
  while a run is live warns with the run id and `maintainer abort`, and still
  takes: runs yield to interactive work.
- **`gc` prunes old leases and the doctor flags forgotten ones.** `maintainer
  gc` removes a PR lease that expired longer ago than `RETENTION_DAYS`, never a
  live one, the run lease, or a file it cannot read. `maintainer-doctor` warns
  about a lease last renewed more than `DOCTOR_LEASE_HOURS` ago (new default,
  12), naming the PRs and the `lease release` command; an unreadable lease is a
  warning, never a pass.
- **`maintainer-merge` and the review prompts honour leases.** `verify`,
  `verify-deps` and `merge` ask `maintainer lease check` first and refuse a PR
  another actor holds, naming the holder; a lease they cannot read, or no helper
  to ask, refuses too. The preamble and the review prompts tell a run to check
  the lease before posting and to skip a leased PR in its report. The lease
  verbs need only a state directory, so when the caller names one (as
  `maintainer-merge` does) they answer with several profiles deployed and none
  chosen; without one they still refuse to guess a project.
- **`maintainer reviewed <pr>`.** Lists the reviews and inline comments by the
  profile's account whose `commit_id` is the PR's head now, plus the lease. A
  pure read, derived from GitHub on every call; a read that fails refuses
  instead of reporting none. The review prompts use it instead of a hand-built
  activity loop. docs/maintainer-doctrine.md gains "Who yields to whom".
- **`lib/defaults.env`: one home for every tunable.** Defaults were literals
  scattered through `bin/` and `lib/`, some written twice (container memory in
  two `podman run` calls, the stale window in the code and in a prompt). Each
  now has one value and one comment, read by bash through
  `maintainer_load_defaults` and by the python tools through `_tunable()`.
  Precedence is `MAINTAINER_<KEY>` in the environment, then a suite's own
  declaration (`suite_memory`, `suite_cpus`, `suite_pids`, `suite_tmpfs`), then
  `profile.env`, then the default. New keys: `VERIFY_MEMORY`, `VERIFY_CPUS`,
  `VERIFY_PIDS`, `VERIFY_TMPFS`, `VERIFY_TIMEOUT`, `PREFETCH_TIMEOUT`,
  `MCP_VERIFY_SLACK`, `STALE_HOLD_DAYS`, `GH_LIST_LIMIT`, `CONTRIBUTOR_WINDOW`,
  `GH_TRIES`, `GH_BACKOFF`, `DOCTOR_RUN_LIMIT`, `DENY_WALL_MIN_RULES`,
  `OPENCODE_MODEL`; `LOCK_WAIT`, `RETENTION_DAYS`, `CLAIM_STALE_DAYS` and
  `RED_GRACE_HOURS` moved in. See [docs/configuration.md](docs/configuration.md).
- **`maintainer` refuses a listing that fills its limit.** gh cuts a list
  silently at `--limit`, so a roster past the limit lost its tail and read as
  "nobody else is available" or "no duplicate". `claims`, `offers`, `holders`,
  `file-issue` and the run snapshot now ask for `GH_LIST_LIMIT` rows (1000) and
  stop, naming `MAINTAINER_GH_LIST_LIMIT`, when a listing comes back exactly
  that long. The merged-PR contributor scan stays a window.

- **`scripts/check_drift.py` holds the documentation to the code.** Seven
  checks, each proved by planting its defect in a copy of the tree: every verb
  the code dispatches is in `--help` and in `docs/cli.md` (the command table
  for what a person types, the `Called by run.sh` section for the rest), every
  key in `lib/defaults.env` has a row in `docs/configuration.md` with the same
  default, every `MAINTAINER_*` name the code reads is documented, every
  `docs/*.md` path a message names exists, the README's backend count and the
  lesson counts in the README, CONTRIBUTING and the book agree with the tree,
  the README's Posts column matches each `profile.env`, and every CHANGELOG
  version has a link at the foot. The pre-commit hook, CI and the test suite
  run it.

### Fixed

- **A quiet run's report is no longer refused for doing what the preamble asked** (#133).
  The preamble asked for a two-line report and `finish` refused anything under three,
  so 12 of 32 magent runs from 2026-10-02 to 2026-10-25 were indexed `ABORTED, no report`
  with their report in `runs/`. `REPORT_MIN_LINES` in `lib/defaults.env` is now the one
  number, and the suite fails when the preamble disagrees with it. A report that `finish`
  refuses is now indexed and alerted as `report refused by finish`, with the reason, not
  as a missing report. Lessons 111 to 113.

- **A cancelled check no longer passes the merge gate.** `maintainer-merge merge`
  counted failing and pending checks and ignored the other buckets `gh` reports,
  and never compared what it accepted with the total, so a cancelled check, a
  bucket it did not recognise and an empty check list (`[]`) all read as a green
  board. It now refuses unless every check is `pass` or `skipping` and at least
  one passed, and names the count (`2 of 3 checks are pass or skipping`). No
  test had ever fed it a pending or cancelled bucket; there are nine cases now,
  each proved by removing its refusal.
- **The documentation matches the code again.** The README said three backends
  (four exist), "twenty-five" lessons beside 110, and described `magent` as
  running at `POST=off` while its profile posts; the book called lessons
  "thirty-six defects" and CONTRIBUTING "forty-one". `docs/verifying.md` and
  `docs/release.md`, named in five places in the code, did not exist: both are written.
  `docs/cli.md` described `maintainer log` as the run's log (it prints the run
  index), omitted `run --show-prompt`, `verify-deps`, `verify-part` and the
  `[suite]` argument, and the CHANGELOG's links stopped at 0.4.1. Twenty-odd
  environment variables the code reads were documented nowhere; they are in
  `docs/configuration.md`.
- **`maintainer --help` lists every verb and works with no profile chosen.** The
  docstring listed seven of twenty-two verbs, and `--help` was not handled: it
  printed to stderr with exit 1, and with two profiles deployed it died in
  profile resolution before it printed anything. `bin/maintainer` now dispatches
  through one table (`COMMANDS`), `--help`, `-h` and `help` print it to stdout
  and exit 0, and a wrong argument count prints that verb's usage. The test
  suite reads the verb list from the same table. `maintainer-merge`'s header now
  lists its six verbs, not three.

### Changed

- **No tool guesses which project it acts on.** `maintainer run` read
  `MAINTAINER_PROFILE` itself with `sysknife` as the fallback, so with one other
  profile deployed it started the wrong repository's run; it now uses the
  profile resolved once at import, and a machine with none refuses. A profile
  that declares no `TASKS` runs nothing instead of inheriting four task names.
  `install-launchd.sh`, `install-cron.sh` and `Install-Maintainer.ps1` require
  the profile name (`install.sh --uninstall` now strips each deployed profile's
  cron block by name, where it used to strip only the default's). The sysknife
  review prompt names the profile's own checkout (`$MAINTAINER_REPO`) instead of
  a path on the author's laptop.
  `scripts/check_drift.py --only repo-names` holds the README claim that no
  executable line in `bin/` or `lib/` names a project; the test suite runs it.
- **The sysknife rust suite verifies in 6g, not 2g.** 2g OOM-killed rustc twice
  on 2026-10-25, in an interactive verify and in the 21:14 timer run, which had
  to retry with `MAINTAINER_CARGO_JOBS=2`. The suite declares `suite_memory`
  (6g) beside `suite_jobs` (4), and a test fails when memory in gigabytes is
  below the job count. Other suites keep the 2g default.
- **The MCP `maintainer_verify` deadline is derived, not 2400 s.** 2400 is
  shorter than a legitimate verify (clean run, mutated run and dependency fetch
  can use 1800 + 1800 + 900). It is now `2 x VERIFY_TIMEOUT + PREFETCH_TIMEOUT +
  MCP_VERIFY_SLACK`.
- **`CLAIM_STALE_DAYS` is `MAINTAINER_CLAIM_STALE_DAYS` in the environment**,
  like every other key. The unprefixed spelling was read by one command and
  documented nowhere.
- **`LOCK_WAIT` and `RETENTION_DAYS` are no longer copied into every
  `profile.env`.** A profile that declares nothing gets the default. A test
  fails if `LOCK_WAIT` reaches the systemd unit's `TimeoutStartSec`, because a
  run waiting for the lock spends that budget and would be killed first.

## [0.7.2] — 2026-10-21

The doctor now watches the repository it maintains, and the test suite stops
writing into the index of the commit that runs it.

### Added

- **`maintainer-doctor` fails when `main` has been red for hours.** sysknife's
  main sat red for three days on four rustls advisories and nothing in the
  agent noticed, while every open pull request showed the failing required
  check. The doctor now reads the latest push run of each workflow on `main`
  and fails on one red for six hours or more; a run list it cannot read is a
  warning, not a pass ([lesson 109](docs/lessons.md)).

### Fixed

- **The test suite no longer writes into the index of the commit running it.**
  Under `git commit -a`, the pre-commit hook carries `GIT_INDEX_FILE` for the
  commit in progress, and the suite's scratch repositories added their fixture
  files to it. The shellcheck sweep then saw no scripts and refused the commit.
  The suite now unsets git's per-repository variables before any case runs
  ([lesson 110](docs/lessons.md)).

## [0.7.1] — 2026-10-19

Two fixes to gates that refused correctly and then told the human the wrong
thing, or nothing they could act on.

### Fixed

- **A rejected GitHub token is reported as rejected, not as a wrong account.**
  On a 401, `gh api user` prints GitHub's JSON error body on stdout, and the run
  gate, the doctor and `maintainer-merge` all read that body as the login. The
  alert named `'{ "message": "Bad credentials" ... }'` as the account. A 401 now
  refuses on the first answer with the `gh auth login` fix; other failures keep
  the retry-then-75 outage path ([lesson 108](docs/lessons.md)).
- **`verify-deps` verifies branch-tracking action pins.** A pin commented
  `# stable (branch)` was refused as "not an action pin", so every Dependabot
  bump touching `dtolnay/rust-toolchain` needed a hand-written receipt
  (sysknife#599). The gate now asks GitHub's compare whether the SHA is on that
  branch: identical or behind passes, anything else refuses
  ([lesson 107](docs/lessons.md)).

### Changed

- **The README mark is centred, and a test keeps the social preview inside its
  130 px safe zone.** The old preview put content 95 px from an edge while the
  asset notes claimed 130 px; `run-tests.sh` now decodes the PNG and fails on
  anything inside the margin.

## [0.7.0] — 2026-10-01

The tool learning to hand work out the way the tracker actually allows. An
offer on a fresh issue cannot be an assignment, so offers now reserve the issue
with a label, `settle` assigns once the holder speaks, and `stale` finds the
holds nobody touched. Moves the middle digit: `file-issue` now refuses when
it cannot read the tracker, and `release` now unassigns, so two calls that
used to succeed one way now behave another.

### Added

- **`maintainer settle` turns answered offers into assignments, and
  `maintainer stale [days]` names cold holds.** GitHub drops an assignee who is
  not a collaborator and has not posted on the issue, so the 22 issues filed on
  sysknife on 2026-10-01 could be offered and not assigned. `settle` assigns each
  answered offer and reads it back. `stale` replaces the per-issue timeline read
  that found #440, #428 and #433 nine or more days cold ([lesson 106](docs/lessons.md)).
- **`maintainer offer` applies the claim label, and takes `--second`.** The
  label is the reservation other people see while the assignment is impossible.
  `--second` is the maintainer overriding the one-offer rule per call; on
  2026-10-01 the rule refused a requested batch and the offers went out as bare
  `gh` comments with no read-back ([lesson 106](docs/lessons.md)).
- **`maintainer file-issue --dry-run`.** A rehearsal had to be `POST=off`, a
  profile setting, and a "what does this do" call on sysknife filed #542 titled
  "x" ([lesson 105](docs/lessons.md)).

### Fixed

- **`file-issue` stops when it cannot read the tracker.** `_existing_finding`
  returned `None` for a failed read, which is also the answer for "no
  duplicate", so a `gh` failure filed the finding twice.
- **`release` unassigns the person and removes the claim label.** The comment
  alone left #440 assigned and labelled until both were removed by hand.

- **`maintainer offer <issue> <user> <text>` posts an offer on the issue's own
  thread, and only when nobody holds it.** `holders` and `offers` read an
  issue's thread, and until now an offer was whatever prose the maintainer typed
  wherever they were typing it. On 2026-10-01 three sysknife offers lived only in
  pull-request reviews (#530 on #528, #474 on #514, #411 on #515), and two were
  offered again within hours: #474 to a second contributor while the first held
  it, and #411 five hours after its holder had accepted it on #411 itself.
  `offer` refuses an issue somebody holds, one an open pull request closes, one
  that is reserved, assigned or claimed, anyone who already holds an open offer,
  and text naming a second person. It refuses when the open pull requests cannot
  be read, and reads the comment back. `offers` and `offer` share one
  `_offer_ledger`, so the refusal and the printout cannot disagree. Seven tests,
  two of them pinned to their reason because they passed while the command did
  not exist yet ([lesson 104](docs/lessons.md)).

- **A dependency bump may now be a base-image digest bump.**
  `classify_dependency_bump.py` knew Cargo, npm and GitHub Actions, and answered
  `Dockerfile is not dependency metadata` for anything else. sysknife pins its
  build images by manifest-list digest so a moved tag cannot change the build,
  and Dependabot bumps them, so every such pull request had only two ways to
  land: an asserted receipt, which an unattended run may not write, or
  `gh pr merge --admin`, which is the path this gate exists to remove. The new
  `dockerfile` arm refuses a changed line that is not a `FROM`, a base image
  that stops being pinned by digest, and an added `FROM` naming an image no
  removed `FROM` named, which is the no-new-source claim one registry over.
  `scripts/resolve_image_digest.py` then asks the registry what the tag resolves
  to, over the Registry v2 token dance with no new binary dependency, and
  `verify-deps` refuses a digest that is not the answer. Nine tests. The four
  refusals assert their own reason, because while the classifier still refused
  every Dockerfile for being a Dockerfile, a bare `"verdict": "refused"` passed
  for a code path the test was not about ([lesson 101](docs/lessons.md)).

- **The docs-coverage check matches whole command names.** It searched the docs
  for each command as a substring, so `maintainer offer` read as documented
  because `maintainer offers` is. It now needs a word boundary, which found
  `offer` and nothing else.

- **A GitHub login is compared the way GitHub compares it: without case.**
  sysknife#519 was offered to `@TayfurYldz`, the pull request that closed it
  came back from the API authored by `tayfuryldz`, and the gate refused to
  merge the offered person's own work because it compared the two strings
  exactly. They are one account, id 238304586. The same comparison ran about
  twenty times across the offer tracker, the gate and the identity checks, and
  one of them failed open: with `MAINTAINER_ACCOUNT` typed in any case other
  than the API's, every maintainer comment read as somebody else's, `holders`
  found nobody, and the gate let a merge through over a live offer. A release
  spelled in another case from its offer retracted nothing, and `assign` read
  its own successful assignment back as GitHub having dropped it. Mentions are
  canonicalised where they are parsed, every login read from the API goes
  through one `_login()`, and the five identity guards compare
  case-insensitively, which refuses exactly the accounts they refused before
  because no two GitHub accounts differ only in case. The refusal also printed
  its holder list with nothing after the last name, so it read
  `TayfurYldzwas pointed at`. Seven tests, each mutation-proved; two of them
  exist because the first five could not tell a lowercased source from a
  case-insensitive match ([lesson 103](docs/lessons.md)).

- **A verifier that inspected nothing no longer looks like one with nothing to
  inspect.** `verify-deps` read its action pins with
  `while ... done < <(python3 -c ...)`, and process substitution reports the
  status of the redirection rather than of the command inside it. A producer
  that died left the loop reading an empty stream, the counter at zero, and a
  sealed receipt reading `0 action pin(s) verified` about a diff that bumped a
  pin. Both loops now read from a variable, so a dead producer refuses, and each
  is followed by an equality against the count the classifier declared: zero
  checked out of one declared is a check that did not run, not a clean bump.
  Mutation-proved in both directions ([lesson 102](docs/lessons.md)).


Two guards, both from the same session's work on sysknife, and both about a
check that answered a narrower question than the one being asked.

- **A mutation that lands only outside production code earns no receipt.**
  `cmd_verify` asked whether the mutation changed a file, never which file. A
  suite's `suite_mutate_glob` lists file types, so sysknife's rust suite mutates
  `*.rs`, which is every test file as well as every source file. A mutation
  aimed at the contributor's own test passed every check and minted a receipt,
  having proved that a test notices its own edit. Observed twice on 2026-09-29
  in the reviewer's own work: an MCP boundary test that called the sanitiser
  directly rather than driving the route stayed green with the route's wiring
  deleted, and a full-view renderer test used only short lines so a reverted
  length cap changed nothing it asserted. `apply_mutation` now reports which
  paths it changed instead of how many, and `cmd_verify` refuses when the diff
  carries production code and the mutation reached none of it, printing what it
  did change. Only asked when the diff has production code at all, because a
  docs-only pull request has nothing to mutate and `pick_suite` already decides
  what its receipt may claim. Two tests: one mutation into a test file, refused,
  and one into the production file beside it, which still earns a receipt,
  because a guard that refuses everything is not a guard
  ([lesson 99](docs/lessons.md)).

- **`screen` reports workflow exposure on every verdict, and reads the branch
  rather than the head.** The warning against approving a queued workflow run
  fired only under `DO NOT EXECUTE`, and only on `.github/workflows/` paths in
  the current diff. sysknife#527 arrived as one commit touching `Cargo.lock`
  over a branch force-pushed away from `441f163c`, which had edited
  `.github/workflows/ci.yml`; its runs were still in the approval queue and the
  author meant to restore it. The timeline cannot answer this, because a
  `head_ref_force_pushed` event's `commit_id` is the commit the ref points at
  after the push and never names what was dropped. The workflow runs can: every
  push queues runs pinned to the head it pushed, so a `head_sha` on that branch
  that is not among the pull request's commits is a head that existed and no
  longer does. A docs-only change is `INERT` and its queued run is exactly as
  dangerous as anyone else's, so the judgement now prints on every verdict, and
  an unreadable history says so and says to treat the approval as unsafe rather
  than going quiet. Five tests, one of them a force-push over an innocent commit
  so the guard cannot pass by crying wolf ([lesson 100](docs/lessons.md)).


## [0.6.2] — 2026-09-23

The gate telling a contributor their guard does not bite, when the mutation had
not touched a single file. Found by the agent, in a run of the release it was
shipped in, reading its own tool after the answer contradicted its evidence.

### Fixed

- **A mutation that changes nothing is refused as a no-op, not reported as a
  guard that does not bite.** `apply_mutation` runs sed only over the files a
  suite's `suite_mutate_glob` lists, so a mutation aimed at a file outside that
  list, or an expression that matches no line, left the tree untouched. The
  mutated run then passed for the gate's own reason and `cmd_verify` printed
  `THE GUARD DOES NOT BITE`, which is a verdict about the contributor's test
  from a mutation that never happened. sysknife's review run hit it on
  2026-09-23 with a sed aimed at `CONTRIBUTING.md` while the shell suite mutates
  `*.sh *.py sysknife-* Makefile *.yml`, and read the gate to find out why the
  answer contradicted its own reproduction. `apply_mutation` now counts the
  files it changed and the caller refuses at zero, naming the glob. `xargs -r`
  also stops an empty file list leaving sed reading stdin.

  The case that was supposed to cover this asserted the old message, so it
  passed while the gate conflated the two findings. It now requires the accurate
  one and fails on the other, and a second case reproduces the real shape: a
  file that exists, a sed that matches it, and a suite that does not mutate it.

## [0.6.1] — 2026-09-23

One defect, found the way this project prefers: by running 0.6.0 against the
four dependency bumps `verify-deps` was written for, an hour after tagging it.

### Fixed

- **`verify-deps` reads hunks, not commit messages.** `gh pr diff --patch`
  concatenates one mbox patch per commit, so a pull request with two commits
  carries a `From <sha>` line, a commit message and a bare `---` between the
  diffs. Classifying `+`/`-` by first character alone read that `---` as a
  removed line and every `- bullet` in a message as another, filed under
  whichever path the previous patch ended on. sysknife#494 was refused with
  `a manifest line changed outside its version literal` naming the line `--`:
  the right verdict for that pull request, which does carry source changes, but
  for a reason that would refuse every rebased Dependabot pull request too. The
  parser now only reads lines inside a hunk. Found by running the released
  0.6.0 against the four bumps it was written for.

## [0.6.0] — 2026-09-23

The middle digit. Several things that used to succeed now refuse:
`install.sh` will not replace a tree a run is reading, the pin verifier rejects
a `.github/actions` directory holding no metadata, an issue assigned to the
maintainer is no longer offered as free, and an unreadable listing refuses where
it used to print an empty roster. While the major version is 0 a removed
capability moves the middle digit, whichever direction it makes the tool safer
in.

Most of this release came out of using the tool. `verify-deps`, the recipe
fingerprint, and the first four entries under Fixed are one afternoon's manual
pass over the sysknife queue: every one of them is a way the gate made itself
the expensive path while the cheap path carried no proof at all.

### Added

- **`maintainer-merge verify-deps` gates a dependency bump.** A lockfile bump has
  no guard to mutate, so `verify` could never write a receipt for one and `merge`
  refused the whole class; sysknife#437, #438 and #439 sat six days each on that,
  and on 2026-09-23 sysknife#492 and #495 went through `gh pr merge --admin`,
  which spends no receipt at all. The class does carry a mechanical claim:
  nothing outside dependency metadata changed, no lockfile line points at a
  source outside crates.io or registry.npmjs.org, no npm package newly runs an
  install script, and every added action pin is a 40-hex SHA that GitHub agrees
  is the tag its comment names. `scripts/classify_dependency_bump.py` answers the
  first three from the diff and is tested on nine fixtures; the pin check needs a
  token and runs in the gate. The receipt is kind `dependency`, which an
  unattended run may spend, because the gate observed every check itself.
- **Doctor compares the suite image against the recipe that builds it.** `podman
  image exists` answers yes for an image built in August and one built from
  today's Containerfile, so sysknife#471 waited two review runs for a yamllint
  that had been added to the recipe. The build stamps the recipe's sha256 as the
  `maintainer.recipe` label, doctor compares it, and an unlabelled image is
  reported as one whose drift cannot be seen.
- **A receipt is earnable when one suite covers every production path.**
  `pick_suite` demanded a single suite cover every changed path, so a pull
  request touching `.rs` and `.md` earned nothing: no suite runs both. Six of
  the seven merges on 2026-09-10 fell back to an asserted receipt for that
  reason, and the 2026-09-14 run earned zero observed receipts. `cmd_merge`
  already declares through `PROD_GLOBS` which paths invalidate a receipt, and
  both halves now read that declaration. A path no suite covers at all still
  refuses, a diff with no production path still refuses, and the paths the
  chosen suite does not run are named on stderr rather than passed over. The
  rule lives in one function, `covers_production`, that both the inferred and
  the named-suite branch call: the first version fixed only the inferred one,
  and `verify <pr> <sha> <filter> <sed> rust` was refused exactly as before.
- **The sysknife rust suite claims `tests/evidence/*.json`.** `CONTRIBUTING.md`
  requires that artifact to move on any added or removed Rust test, and no suite
  claimed it, so every test-adding pull request carried a path the gate could
  not place. The suite runs the tests whose count that file records; the comment
  next to the case arm says so, and says that the `frontend_tests` field is
  outside what the receipt proves.

### Fixed

- **A branch updated from main no longer invalidates its receipt.** `cmd_merge`
  compared `verified_head..new_head`, and two dots include everything main gained
  since the receipt, so GitHub's "Update branch", which sysknife's branch
  protection requires before merging, made the gate name main's own commits as
  the pull request changing. It now merges the verified head with the main commit
  the branch contains and compares that tree against the tree being merged, which
  also covers a conflict resolution that a commit-list comparison would miss. It
  falls back to the strict range on a conflict, on a git without `merge-tree
  --write-tree`, and when the verified head is already an ancestor of main.
- **The sysknife shell suite can lint YAML.** Its image carried no yamllint, so
  the clean run of `tests/release/release-rehearsal.test.sh` could not execute
  and sysknife#471 could earn no receipt. The image installs yamllint 1.38.0 and
  PyYAML 6.0.2, sysknife CI's own pins, so the gate and CI parse the same file
  with the same parser, and `suite_needs` names yamllint so the live probe fails
  if a rebuild drops it.
- **The pin verifier reads composite actions.** `scripts/verify-action-pins.sh`
  scanned `.github/workflows` only, so a `uses:` inside a local composite action
  under `.github/actions/` was checked by nothing, the hole sysknife#471 closed
  on the other side. It now scans both, refuses a `.github/actions` directory
  that exists and holds no `action.yml`, and refuses a workflows directory with
  no workflow in it, because a scan that read nothing must not print an
  all-clear.
- **The prompts reserve the issues that are reserved now.** Three prompts named
  `#345, #327 and #356` and said the hold lifted after 2026-09-09; by 2026-09-23
  all three were closed and seven OPEN issues carried the `twir-listed` label the
  prompts said nothing about. They now ask the label each run. The review
  prompt's step 6 also told the agent to approve fork workflow runs, which its
  own deny wall forbids by design; it now says to list them for a human, once.
- **The gate can prove a python or packaging change.** The three suites covered
  `*.rs`, `*.md` and `*.sh`; nothing covered `*.py`, `packaging/*` or `Makefile`,
  and `packaging/*` is in `PROD_GLOBS`. sysknife#401's production change is one
  regex in a `.py` file that no suite claimed and no mutate glob could reach. The
  shell suite now covers all three, with the release test that drives each one
  named beside the case arm, and `suite_mutate_glob` may print several globs so
  the extensionless `packaging/sysknife-*` helpers are reachable at all. The
  workflows are covered too, by four release tests that read and assert on their
  contents; a receipt does not replace the human read of a workflow diff, and
  leaving them uncovered would have sent every workflow-touching pull request
  around the gate instead.
- **`scripts/*` and `Makefile` joined sysknife's `PROD_GLOBS`.** They gate every
  published claim and every install path, and their absence had a cost:
  sysknife#401's only production change is a one-word regex in
  `scripts/check_evidence_claims.py`, so with no production path in the diff the
  gate had nothing to narrow to and refused outright.
- **A test that asks git what is tracked runs on the extracted tree.**
  `cmd_verify` extracts with `git archive`, which hands over files and not a
  repository, so sysknife#425's clean run died on `fatal: not a git repository`
  and its own fail-closed guard fired on the gate. The extracted tree now
  carries a forced index listing exactly what the archive contained.
- **One verify per pull request, the way one merge per pull request already
  worked.** A hand-run `verify 426` and the unattended review timer's
  `verify 426` ran side by side on one host: two full cargo builds of the same
  workspace against two extracted trees. `cmd_merge` took a lock for this on
  2026-09-10; `cmd_verify`, which builds twice and is the expensive half, did
  not.
- **A verify run no longer takes the machine down with it.** Unbounded, cargo
  takes one rustc per core, each holding around a gigabyte while it links. Two
  verify runs of the sysknife workspace on one 12-core host went far enough into
  swap that the supervisor killed both mid-build, so neither proved anything and
  both left a multi-gigabyte target directory behind. `CARGO_BUILD_JOBS` is now
  bounded at 4, overridable with `MAINTAINER_CARGO_JOBS`.
- **A clean run that dies on a missing system library is no longer the
  contributor's fault.** `looks_environmental` knew about a missing binary and
  an unexecutable path, and nothing about a dependency whose build script cannot
  find what it links against. `rust:1-slim` carries neither `pkg-config` nor
  `glib`, so a `--workspace` build reaching the Tauri crate died with
  *"failed to run custom build command for `glib-sys`"* and the gate reported
  *"the test does not pass unmutated"*, which reads as the pull request failing
  its own test. Third instance of the suite image being the thing that failed.
  The sysknife rust suite now excludes `sysknife-shell`, the paused desktop app
  that pulls in glib, so the receipt covers the crates a contributor touches.
- **The claims fixture no longer expires.** It wrote a comment date of
  `2026-08-24` and asserted the idle column matched `1[0-9]d`, so it passed for
  nine days and then failed on every machine, accusing `claims` of the bug it
  was written to prevent. Dates are computed from today with an hour of margin
  and the assertion names the exact figure.

- **`MAINTAINER_NOTIFY=off` silences the desktop popup without silencing the
  record.** Honoured by `lib/run.sh` and `platform/linux/alert.sh`, and exported
  once by the test suite. Every execution of the offline suite had been raising
  three real critical alerts reading *"gh is authenticated as 'someone-else'"*,
  which is one of its own stubs: two cases build a minimal `PATH` that excludes
  the `notify-send` stub, so the real notifier won. A headless host wants this
  setting for its own sake; the alert trail is written before it is consulted.
- **The merge gate says which side failed.** A clean run that dies on a missing
  interpreter, an unexecutable path or a wrong-architecture binary now reports
  *"the unmutated test failed on my suite environment, not the pull request"*
  and points at `profiles/*/verify.d/`. Three times the gate could not run and
  told the contributor their test was broken: an image with no python3, an image
  with no git, and `/tmp` mounted `noexec`.
- **One merge per pull request, enforced by `flock`.** Five background shells
  watched one merge on 2026-09-10 and two of them would each have run it.
  GitHub serialised them by luck.
- **A merge that closes no issue says so.** Three pull requests that day declared
  no closing keyword, landed their work, and left the issue open with nothing
  reporting it.
- **The preamble warns that `git diff main..pr` blames the branch for what the
  base did.** A markdown-link fix appeared to roll a GitHub Action back four
  patch releases; the author had branched before a dependabot bump and their
  commits touch zero pin lines. The three-dot form, `git log -S` and the merged
  tree are named, along with the reason: a false accusation of a supply-chain
  downgrade is expensive to take back and it is made in public under a real name.
- **`maintainer offers` calls one comment naming several people ambiguous.**
  Offering an issue to one person while mentioning another in the same sentence
  recorded both as holders. It now says it cannot tell, and only when GitHub has
  no assignee to settle it.
- **`maintainer-doctor` names a receipt whose pull request already merged.** One
  merged outside the gate and its receipt sat in `receipts/` describing shipped
  work, counted as open.


### Added

- **`maintainer offers` names who is free.** It listed only blocked people under
  a footer saying an absent name is an available one, and on 2026-09-09 that read
  as "zero eligible contributors" to the person running it. @Georgefifth had five
  merged pull requests, the most recent merged the day before, and held nothing.
  The roster is derived from merged pull requests minus everyone holding
  something, bots and the maintainer dropped, with days since each last merge.

### Security

- **The pinned token no longer outlives the run that used it.** On 2026-09-09 a
  run wrote `echo "GH_TOKEN set? ${GH_TOKEN:+yes}${GH_TOKEN:-no}"`, and the `:-`
  arm expands to the value, so the live PAT printed and stayed in the session
  transcript on disk. `maintainer_scrub_secret` removes a literal secret from
  every text file under the paths it is given, and `run.sh` installs it as an
  `EXIT` trap the moment the token is pinned, so every exit path passes through
  it. It refuses a secret under sixteen characters, and it reports a file
  containing a NUL byte rather than rewriting it. `maintainer-doctor` goes red
  naming any file where a token was left behind.

### Fixed

- **The verify container no longer mounts `/tmp` `noexec`.** sysknife#410 writes
  an executable stub into `mktemp -d` and runs it; under `noexec` the stub could
  not run and the gate reported the contributor as failing their own test. Third
  time this gate could not run and blamed the pull request. `nosuid`,
  `--cap-drop=ALL`, `--read-only`, `--security-opt=no-new-privileges` and
  `--network=none` all stay, and the test suite asserts each of them.
- **The sysknife shell suite runs in an image that has git.** It sat in
  `python:3.12-slim`, which carries bash and python3 and no git, and declared
  `bash python3`. sysknife#410 added a release test that builds a throwaway
  repository to prove the pre-commit secret scanner fails closed, and the gate
  would have run it, watched git fail, and reported the contributor as failing
  their own test. Second time this suite's image was picked for what the scripts
  needed that day: `bash:5` carried no python3 when sysknife#386 started driving
  a python script. The suite now declares `bash python3 git`, and the test suite
  refuses a `-slim` image for it by name.
- **A backend that stopped on a model usage window no longer raises three
  critical alerts.** `2026-09-07T20-34-issues` ended on "You've hit your session
  limit, resets 10:10pm": `run.sh` alerted for the backend exit, alerted again
  for the missing report, and exited 1 so systemd's `OnFailure` alerted a third
  time, and `maintainer-doctor` stayed red for 39 hours over a window that
  reopened in ninety minutes. `backend_transient_reason` reads the run's own log
  and names what it matched. An empty credit balance and an unreadable log stay
  critical, because no retry fixes either.
- **A hold is read from three places, not one.** `offers` derived every hold from
  maintainer `@mentions`, so a contributor who claimed an issue themselves was
  invisible. @sonalisrisivani held sysknife #371 by assignment and by open PR
  #379 and appeared nowhere in a seventeen-name table, while the same tool
  correctly kept #371 out of the free list. GitHub's assignee and an open pull
  request now count as well.
- **An assignment to somebody else retires an older mention**, and the line
  saying so is printed. @ITSMERNB was offered sysknife #331, answered, and four
  days later it was handed to @be-student, who took the assignment and opened the
  pull request. `offers` kept reporting ITSMERNB as working on it for three days.
- **An issue assigned to the maintainer is no longer offered as free.** sysknife
  #392 is a release checklist carrying the owner's own name and it was in the
  free-to-offer list on every run.
- **An unreadable merged listing refuses** rather than printing an empty roster,
  which would read as nobody having ever contributed.

## [0.5.0] — 2026-09-07

Most of this release came from using the agent rather than reading it. Four of
the entries below are defects it found in itself while auditing something else,
or that a day of doing its job by hand made visible.

### Added

- **`maintainer holders <issue>`.** Who the maintainer has pointed at an issue
  and not released, one handle per line. `maintainer-merge` calls it, so the
  gate and `offers` share one derivation instead of keeping two.
- **`maintainer assign <issue> <user>`.** Assigns, then reads the assignee list
  back. GitHub returns 200 for an assignee it silently drops: it will not assign
  a non-collaborator who has not posted on that specific issue, and says so by
  doing nothing. That produced a public comment telling a contributor an issue
  was assigned to them over an empty assignee list.

### Changed

- **The merge gate reads the thread, not only a label.** It refused a pull
  request closing a *claimed* issue whose author had never posted there, and
  missed `lacs-project/sysknife#252` twice over: the author had commented, and
  the issue carried no label because the offer had been made with an `@mention`
  and nothing else. `offers` derived holders from the thread while the gate
  derived them from a label, and the label is the half a human has to remember.
  The first version of the fix failed open, reading the helper's error as "no
  holders"; it now refuses when it cannot answer the question.
- **`offers` names the free issues and reports collisions.** It printed a count
  and never which ones, so every offering round picked by hand. Run against the
  live tracker afterwards it found seven issues pointed at two people each and
  one at three. It now prints the free list, `DOUBLE-BOOKED` for an issue with
  more than one unanswered offer, and `CONTENDED` for an issue whose holder is
  working while somebody else turns up on it.

### Fixed

- **`offers` read action pins and git refs as people.** `@([A-Za-z0-9-]+)`
  matched `dependency-review-action@<40-hex>` and
  `dtolnay/rust-toolchain@stable`, so one issue counted as offered to three
  accounts that do not exist and stayed out of the free pool where nobody could
  be offered it. A mention starts a word; a pin has the tool name before the
  `@`. Code spans are dropped too, matching GitHub, where a handle in backticks
  notifies nobody.

### Documented

- Where the agent is deployed, and that running it against a real repository
  with real contributors is what turns these up. Lessons 55 through 59.

### Changed

- **Each profile reviews a checkout it owns, not a dev tree a human edits.**
  `REPO_PATH` pointed at `~/Desktop/maintainer-agent` and `~/Desktop/lacs`, the
  working copies actively developed in. A run that fired while the tree was dirty
  aborted its refresh and left a silent gap; a run against a feature branch
  reviewed the wrong commit; and with `POST=on` a run could file issues about
  uncommitted experiments. Each profile now points at a dedicated checkout under
  its own state directory, and `run.sh` clones it from a new `REPO_ORIGIN` if it
  is missing and keeps it on `origin/main`. The checkout tracks what is pushed,
  which is what a review should see, and never collides with local work. A run
  whose checkout is absent and has no origin to clone refuses.

### Security

- **A run now pins its GitHub identity by token, so it cannot post as another
  account.** The identity gate switched to the configured account and checked it
  once, at the start. This machine's keyring holds more than one account, and the
  active one flipped mid-run and posted to a personal open-source repository under
  the wrong identity. The gate exports `GH_TOKEN` for the whole run now, so every
  `gh` call, the agent's included, authenticates with the configured account's
  token and no `gh auth switch` can select another (measured: a switch is ignored
  while `GH_TOKEN` is set). The token stays in the process environment and is
  never written to disk. A run that cannot obtain its token refuses rather than
  risk the flip.

### Added

- **`maintainer file-issue`, and the loop it closes.** The magent profile
  reviewed its own code and found defects, but ran at `POST=off`, so every
  finding was prose in `~/.local/state` that nothing swept: four blocking defects
  in the merge gate sat open for a day. Findings now become tracker issues
  through one command, deduplicated by fingerprint so re-finding a defect files
  nothing (the `#342`/`#343` case, identical titles nine minutes apart). A bare
  `gh issue create` is denied in every wall, so issue creation cannot route
  around the dedup, and `magent` is `POST=on`. The wall still denies merge, push,
  release and tag regardless of `POST`, so the most an unattended magent run does
  is open a deduplicated issue on its own repository. The sysknife issues and CI
  prompts route through the same command.

### Security

- **The PR number was interpolated into a `python3 -c` string unvalidated.**
  `maintainer-merge` builds `"$RECEIPTS/$pr.json"` from its first argument and
  read three fields back with `python3 -c "import json;...open('$receipt')..."`.
  `$pr` was only checked non-empty, so the receipt path, and through it a Python
  string literal in the security boundary, carried whatever was passed. A PR
  argument that is a valid filename and closes the string runs code. GitHub only
  issues integer PR numbers, so the fix rejects nothing real: `cmd_receipt`,
  `cmd_verify` and `cmd_merge` validate `$pr` as a positive integer at the
  boundary, the way `maintainer-doctor` already hardens `MAINTAINER_PROFILE`,
  and the three field reads use `argv` instead of interpolation. The injection
  was reproduced end to end and the same payload is now refused before it
  becomes a path.

- **`maintainer screen` called `package.json` and `package-lock.json` INERT.**
  Both end in `.json`, which the screen classed as read-as-text. `npm install`
  runs a manifest's `preinstall`/`postinstall`/`prepare` scripts, and a crafted
  lock redirects dependency resolution to a chosen tarball, so a PR touching
  `packages/setup/package.json` came back safe to build while the JS suite would
  then execute it. Both names are matched in the build-time list now, which
  fires before the suffix check; an ordinary `.json` fixture stays inert. Found
  by the magent review of 2026-09-04, rated BLOCKING.

- **A signed receipt was not bound to the pull request it named.**
  `maintainer-merge merge` selected the receipt by filename and read back only
  `head` and `kind`. The signature covers the receipt's bytes and the bytes are
  unchanged by a copy, so `cp receipts/1.json receipts/2.json` produced a
  receipt that verifies perfectly and proves a guard bites on a different pull
  request. The head check does not save you: two documentation pull requests
  touch no `PROD_GLOBS`, so the "head moved, no production diff" branch waves
  the copy through. The gate compares the receipt's own `pr` to the one being
  merged now. Found by the magent review of 2026-09-04, which rated it BLOCKING;
  it stayed open for a day.

### Changed

- **A coverage refusal now says what would fix it.** `maintainer-merge verify`
  refuses when no suite runs every changed path, which is right: a receipt from
  a suite that does not run the changed code proves nothing. The message listed
  the changed paths and stopped, so on `lacs-project/sysknife#370` the reviewer
  had to read every `verify.d/*.sh` by hand to learn that `docs.sh` covered the
  two `.md` files, `shell.sh` the `.sh` file, and nothing at all covered the
  `.py` one. It prints that table itself now, names the suites that would cover
  the rest between them, and counts the paths no suite covers at all. A refusal
  nobody can act on is a refusal people route around with `--admin`, which is
  what happened. The rule itself is unchanged and is [issue
  #19](https://github.com/agentsmith-tools/maintainer-agent/issues/19).

### Fixed

- **A lock wait filed one run under two names.** `run.sh` stamps its log from
  its own start time, before it takes the lock; `maintainer start` mints the run
  id after acquiring it. With no contention both land in the same minute and the
  difference never shows. On 2026-09-05 a review waited nine minutes behind an
  issues sweep and wrote `logs/2026-09-05T10-47-review.log` beside
  `runs/2026-09-05T10-56-review.md`, which `maintainer audit` read as two broken
  runs: one that started and never reported, and one whose report quotes no
  executed command, because its transcript was filed under the other name. The
  log is renamed to the run id once that id exists, keeping everything the
  pre-lock log recorded, the wait included.

- **The identity gate's test never reached the identity gate.** The gate sits
  behind `backend_check`, and `profiles/*/settings.json` is generated at install
  time rather than committed, so the test ran with no wall on disk, died at
  `backend claude unusable: missing .../settings.json`, and collected the `rc=1`
  that `backend_check` returns. Both of its cases asserted `rc=1`, so both passed
  without the gate executing. The tell was in the code the whole time: a
  conditional `grep -q 'refusing to run' && printf` that printed nothing for the
  life of the test. It renders a wall now and asserts the gate's own message,
  because an exit code alone can come from anywhere upstream. This guarded what
  its own comment calls "the single most important refusal".
- **A network outage was reported as a wrong account.** On 2026-09-05 the 09:15
  sysknife review and the 09:20 magent review both died on `error connecting to
  api.github.com`, and the alert read `gh is authenticated as 'unknown', not
  vladimirrott`, which sends you hunting for a revoked token during an outage.
  An unreachable API now retries (three tries, linear backoff, both settable
  with `MAINTAINER_GH_TRIES` and `MAINTAINER_GH_BACKOFF`) and then exits 75,
  `EX_TEMPFAIL`, naming the network. A wrong account is still refused on the
  first answer and never retried into.

- **`maintainer audit --all` now prints each dead run's recorded failure.**
  It used to print the same "started and never reported" line for every log
  with no report, even when the log ended with a usable backend error. The
  audit now skips its startup header, prints the final meaningful line, and
  marks a header-only log as having no recorded reason. Two tests cover both
  cases.

## [0.4.1] - 2026-09-05

Three defects, all found by auditing the first unattended runs of 0.4.0 rather
than by reading the code. Two of them had been shipping since the audit trail
existed.

### Fixed

- **The prompt never carried the version the doctrine told it to print.**
  `preamble-core.md` has always said to open the run report with "the version
  named in the first line of this prompt". No version was ever in the prompt:
  `run.sh` read `VERSION`, exported `MAINTAINER_VERSION` and wrote it to the
  logfile, and prompt assembly began at the profile preamble. The instruction
  did not fail; the run satisfied it from the previous report, which the skill
  tells it to read. `2026-09-04T21-17-review` stamped itself `v0.3.0 (commit
  10a7e79)` while running v0.4.0 at `111592c`. Every prompt now opens with
  version, commit, profile, task, backend and start time, and one sentence
  saying where the stamp must not come from.
- **The sysknife task prompt prescribed an assignment call that refuses outside
  contributors.** `gh issue edit --add-assignee` resolves the login through
  GraphQL against the repository's assignable users and answers `'USER' not
  found` for anyone who is not a collaborator. On #272 it refused a contributor
  who had commented on that issue eleven minutes earlier; the REST POST assigned
  them on the next line. The doctrine has carried the working call since 0.3.0,
  and the task prompt is assembled last, so the losing instruction was the one
  closest to the work. The label went on while the assignment failed, so the two
  calls are now ordered with the reversible one second.
- **`maintainer audit --all` could not see a run that died.** It iterated
  `runs/*.md`, so a run that never wrote a report was invisible to the command
  whose job is to say what happened. The real trail held thirteen, one of them
  the alert of 2026-09-04T08:14, and `index.md` showed an ordinary cadence
  across the gap. It now walks `logs/` as well and names every log with no
  report. Auditing one run by name still reports only that run.

### Changed

- 506 offline tests, up from 497. Nine of the new ones cover the three fixes
  above; each was mutation-proved to fail on exactly the defect it names.


## [0.4.0] - 2026-09-04

The middle digit moves because the merge gate refuses something it used to
merge: a pull request closing an issue somebody else had claimed.

Everything here came from maintaining a real tracker with real contributors,
and most of it was found by using a tool on the repository it had just been
built for.

### Added

- **`maintainer claims`** and **`maintainer offers`**. Who holds what, how long
  they have been quiet, who can be offered an issue, and who is already past the
  one-offer-per-person rule. That rule existed because it was measured (of
  thirteen offers, five people got two each and every one answered exactly one)
  and lived as prose in a skill file, so nothing enforced it. Run against the
  live tracker it found one person holding three unanswered offers and another
  holding two.
- **`docs/cli.md`**, a reference for every command, and a gate that fails when a
  subcommand appears in no document or an internal one is advertised. Six had
  accumulated undocumented.
- **`docs/roadmap.md`**: where everything goes, what a new backend has to prove
  before it may post, and which drifts CI still cannot catch.
- **A documentation site** at
  [agentsmith-tools.github.io/maintainer-agent](https://agentsmith-tools.github.io/maintainer-agent/),
  mdBook, built by a workflow with a checksum-verified toolchain download.
- **A Cursor deny wall**, generated from the same `deny.json` as every other
  backend, live and rehearsal.

### Removed

- **A pull request may no longer close an issue somebody else claimed.** The
  gate refuses when the issue carries the claim label and the pull request's
  author has never posted on it, naming both people. On 2026-09-04 a contributor
  was told "it is yours", the label went on, and ten hours later a different
  person's pull request closed it and was merged. Every component worked as
  built and none of them knew the issue had been promised.

### Fixed

- **`lib/backends/cursor.sh` asserted that Cursor has no per-command deny list**,
  and restricted the backend to read-only tasks on that basis. It has
  `permissions.allow`/`deny` with `Shell()`, `Read()` and `Write()` patterns, and
  `CURSOR_CONFIG_DIR` points it at a directory of our choosing. A stale claim
  about containment is not conservative: it made the backend less capable than
  it is while reading like caution. The read-only restriction stays, gated now on
  a containment probe rather than on the wrong claim.
- **The first Cursor wall emitted `Shell(git)`**, derived from `git push`, which
  denies every git including the log and diff a review is made of. Caught by
  reading the rendered file.
- **Claims were labels and not assignments.** `GET /assignees/USER` returns 404
  for every outside contributor and the POST succeeds for anyone who has
  commented, so the check answers a different question than the operation does.
  All five open claims are assignments now.
- **`maintainer claims` measured staleness from `updatedAt`**, so recording five
  claims reset all five to "0d, active", including one eleven days old: the act
  of recording a claim blinded the check that watches it.
- **`maintainer offers` read a release as an offer.** They are the same sentence
  addressed to the same person on the same thread; the difference is intent and
  intent is not a field. A release carries
  `<!-- maintainer: claim-released -->` now.
- **A profile key the code read and `_profile_env`'s allowlist omitted returned
  empty**, indistinguishable from unset. A test cross-checks the two lists.

### Security

- Two lessons became doctrine rather than documentation, and the test that pins
  the doctrine to the assembled prompt now lists every rule that came from a
  real incident. **A capability check is a claim; the operation is the world**,
  scoped to capability rather than permission. And **a claim is a promise**:
  record it with the label and the assignment, never close a claimed issue with
  somebody else's work, and release it with a comment, both removals and the
  marker.


## [0.3.0] - 2026-09-04

The middle digit moves because `maintainer finish` now refuses a report that is
a fixture, and because a run that dies is recorded rather than left as a gap.
Both are things that used to succeed.

### Security

- **An unattended run turned off the scheduler, for both profiles.** Reviewing
  this repository at `POST=off`, the `magent` profile root-caused a failing
  uninstall test by running `./install.sh --uninstall` against the real `HOME`.
  It disabled all six timers, including the four that maintain a *different*
  project, and then died under `set -e` at the cron step before removing a
  single file. Nothing ran unattended for three and a half hours and nothing
  said so. The rehearsal wall stopped it reaching GitHub and had nothing to say
  about the scheduler that runs it.

  Three changes. `--uninstall` refuses while any timer is enabled unless
  `MAINTAINER_UNINSTALL_YES=1` is set, and says that it would stop other
  projects too. No step can abort the ones after it, so the half-removed state
  that leaves the scheduler off and the files present is gone; failures are
  collected and reported. And the deny wall spells `install.sh --uninstall`,
  `systemctl --user disable`, `stop` and `mask`, taking it to **36 verbs**.

  `docs/plan.md` put the risk abstractly when the self-maintenance timers went
  on: an agent that reviews its own repository can change the rules it is
  reviewed under. This is what that looks like.

Everything here came from auditing this agent's own trail against the repository
it maintains. Nine runs, six reports accurate on every checkable fact, nothing
fabricated anywhere. What the audit found instead was that the trail could not
speak: the runs that produced no report left no trace in the one document a
reader consults.


### Added

- **`maintainer audit`**, which compares a run report against the transcript of
  what actually ran (#2). A report is a claim; `<run>.commands` is the record,
  and nothing compared them. It warns rather than refuses: run against this
  project's own trail it flagged two commands in the newest report, and both
  turned out to be quoting artefacts rather than fabrications, which is exactly
  why it does not refuse.
- **`maintainer gc`**, retention for logs and drafts past `RETENTION_DAYS`,
  default 90 (#4). `runs/` and `index.md` are never pruned at any setting.
- **A failure marker that cannot fail** (#3). Written to disk before any
  notification is attempted, printed in red at the top of `maintainer status`,
  and cleared by the next successful run of that same task. `MAINTAINER_ALERT_CMD`
  lets a profile add ntfy, mail or a webhook.
- **Sonnet subagents for the task that fans out.** `SUBAGENT_MODEL_<task>` in the
  profile becomes `CLAUDE_CODE_SUBAGENT_MODEL`, so `review` keeps opus and its
  whole thinking budget in the main loop and runs its fan-out on sonnet. A
  default rather than `CLAUDE_CODE_SUBAGENT_MODEL_FORCE`, so an agent definition
  that declares its own model keeps it.
- **The rule that makes that safe.** `lib/preamble-core.md` now says a subagent's
  finding is a lead, not a result: the main loop re-runs the command and reads
  the output itself before anything is posted, and never delegates the decision
  to approve, merge, close or post. Configuring fan-out without this would have
  made the agent worse, not cheaper. Two subagent reviews on this project have
  since produced a real finding attached to a wrong consequence.
- **What a run cost, on every surface that mentions the run.** `maintainer
  digest <run-id>` prints it, `maintainer status` carries a `spend` column and a
  profile total, and a finished run now sends a desktop notification saying what
  it did and what it spent. Every figure is Claude Code's own reported usage, and
  every surface that prints the dollar amount says it is a client-side estimate
  from a bundled price table rather than a bill.
- **A notification for a run that SUCCEEDED.** Until now the agent spoke to its
  owner only to complain, which trains a person to read every popup as bad news.

### Fixed

- **A run that died left a hole the index did not mention** (#17). It writes an
  `ABORTED` line now. `2026-09-03T07-52-review` is the case that found this: a
  22-line log holding the task briefing and nothing else, no report, no index
  line, while fifteen comments went out under the same account in the hour that
  followed. Reading the index, that run did not happen.
- **A fixture could be indexed as a run.** `runs/2026-09-02T14-39-review.md` in
  this project's own trail reads, in full, "baseline promotion test". `finish`
  refuses a report with fewer than three non-empty lines below its heading.
- **`.commands` is created when a run starts**, so "the transcript recorded
  nothing" stops reading identically to "no transcript was ever kept".
- **`DISPLAY=:1` was hardcoded** in two places. Right on one machine, wrong on a
  session that is `:0`, on Wayland without XWayland, on a headless box, and while
  nobody is logged in, which is the state `loginctl enable-linger` creates.
- **A run recorded its input as `in=48`.** The usage line logged
  `input_tokens` alone, and in an agent run almost every input token is a cache
  read or a cache write, both of which are separate fields. The number was true
  and useless, and it read as a measurement. Cache creation, cache reads, the
  per-model breakdown and the turn count are all recorded now, in a
  machine-readable file beside the log, for failed runs as well as successful
  ones. Not counted with a tokenizer: `tiktoken` is OpenAI's, it undercounts
  Claude by 15-20% on prose and by more on code, and the exact figures are
  already in the stream.
- **Every scheduled run failed for the first hour after v0.2.0 was deployed.**
  `bin/maintainer` stopped defaulting to a hardcoded profile in that release and
  now refuses when two are deployed and none is named, which is right, but
  `lib/run.sh` called it without saying which profile it was running. It failed
  closed and alerted, which is the only reason this was an hour. The test that
  should have caught it replaces `maintainer` with a stub that ignores its
  environment.
- **The failure notification was a shell error.** It passed the raw message
  straight to `notify-send`, absolute path and all, with no next step. Known
  failures are translated into a sentence and a fix; anything unrecognised still
  goes through verbatim, because a wrong translation is worse than none.
- **The `OnFailure` alert left no trace.** It only called `notify-send`, so a
  failure at 03:00 left a popup that was gone by morning. It appends to
  `logs/alerts.log` too. It also moved out of the unit file, which refused the
  inline shell with `Unbalanced quoting, ignoring` while `systemd-analyze
  verify` reported that and exited 0.
- **The digest read the newest `*.commands` in the directory** rather than the
  one belonging to the run, so it printed another run's command count. Third
  instance of `docs/lessons.md` 30.

## [0.2.0] - 2026-09-04

The middle digit moves because six things that used to succeed now refuse. Every
one of them turned up by pointing this agent at a repository and reading what it
did.

Most of what is here came from two live pull requests on
[`lacs-project/sysknife`](https://github.com/lacs-project/sysknife). Both were
correct, both were mergeable, and neither could be merged: one touched only
shell scripts and one touched only prose, and the gate could verify neither.
Refusing to merge is the safe outcome, which is exactly why both gaps sat there
unnoticed.

### Removed

- **An unattended run can no longer assert a receipt.** `maintainer-merge
  receipt` records a sentence a human typed; `verify` records what it watched
  happen. A run may use only the second. `receipt` refuses inside a run, the
  deny wall spells the command, and `merge` refuses any receipt that is not
  `kind: observed` while a run is in progress. Only the third survives an agent
  editing its own environment.
- **An unsigned receipt no longer merges.** The receipt was a JSON file in the
  state directory whose only protection was a deny rule on one CLI verb, while
  the deny wall emits `Bash()` and `Read()` rules and nothing else. An agent
  holding an ordinary write tool could create it by hand with
  `"kind": "observed"`. Payloads are HMAC-signed by a key `install.sh` mints at
  mode 0600, and an edited receipt is refused by name.
- **A profile that declares no `PROD_GLOBS` no longer merges.** The list of
  production paths was hardcoded to one project's directories, so on every other
  repository it named paths that do not exist and every rebase looked harmless.
  There is no default: guessing which paths are production is how the bug
  worked.
- **`maintainer` no longer guesses a profile.** With two deployed and none
  named, it reported the wrong one, and `maintainer run review` would have
  started a real posting run against the wrong repository. It enumerates and
  refuses.
- **A task name containing a hyphen is refused.** `run.sh` builds `MODEL_$task`
  as a shell variable name and `cmd_finish` recovers the task from the run id,
  so a hyphen made the baseline silently never promote.
- **A tree whose symlinks leave it is refused verification.** The mutation step
  runs on the host, and `sed -i` through a tracked symlink writes the target's
  plaintext into a tree that is then mounted into the container. Reproduced end
  to end. The first version of this refused *every* symlink and so refused
  sysknife's own `docs/images/…` link, which had been on main for months.

### Added

- **An MCP server** (`bin/maintainer-mcp`), stdlib-only, over stdio. Six tools
  and three resources. Every mutation shells out to the real binary rather than
  reimplementing it, so the gate is the same gate. No `receipt`, no publish, no
  tag, no shell. `prune` is always a dry run.
- **Verification runs in a container**, hardened and probed:
  `--network=none --cap-drop=ALL --security-opt=no-new-privileges --read-only`,
  a `noexec,nosuid` tmpfs, pid, memory and CPU caps, and the runtime's own
  `--timeout`. GNU `timeout` kills the client, not the container, which left two
  containers spinning three minutes after the gate reported a refusal.
  `tests/containment-probe.sh` runs eleven adversarial payloads against it.
- **Verification suites per language** (`profiles/<name>/verify.d/*.sh`). Each
  answers four questions: which paths it covers, the image, the command, and how
  to tell that something ran. The `sysknife` profile ships `rust`, `shell` and
  `docs`. A profile with no suite covering the changed paths is refused rather
  than run under the wrong one.
- **A thinking budget per task**, measured rather than assumed, and
  `maintainer version` plus a drift warning in `maintainer status` when the
  checkout and the deployed tree disagree.
- `docs/user-stories.md`: forty situations a maintainer meets, each mapped to
  what this does today and what it does not.
- `docs/containment.md`, `docs/deploy/` and `examples/github-actions-review.yml`.
- Release, CodeQL, Scorecard and secret-scanning workflows, every action pinned
  by SHA with a script that checks each pin against the API.
- A mark made of the characters the tool is made of.
- **Verification suites for this repository itself** (`profiles/magent/verify.d/`).
  The profile had none, so the merge gate could not verify a pull request
  against the repository that contains the merge gate.
- **A third test outcome, `SKIP`.** A case this machine cannot run is counted
  and printed separately, and CI fails when the count is not zero. The suite's
  own size no longer depends on the machine: host and container both report
  396, which matters because `check_claims.sh` compares that number to the
  README.

### Fixed

- **The merge gate did not work from inside a run.** `lib/profile.sh` returned
  early on `MAINTAINER_SLUG` and `MAINTAINER_REPO` alone while
  `maintainer-merge` reads `MAINTAINER_ACCOUNT` under `set -u`, so every call
  from a run died on an unbound variable, and a run is the only way an agent
  ever calls it. The tests missed it by setting up a more complete environment
  than production provides.
- **The container runtime wrote the receipt.** podman logs
  `level=warning msg="Error validating CNI config file …"` onto the container's
  own stderr. It was the first line matching the failure grep, so a receipt
  recorded a CNI warning as its proof, and it is bytes, so the vacuity check
  that exists to refuse a receipt for a run that executed nothing counted it as
  evidence. A missing optional `suite_podman_args` did the same thing ten times
  over, taking `units_run` from 2 to 10.
- **The shellcheck sweep lived only in CI**, so a commit could pass every gate
  this project runs locally and a push would then report four SC1090s. It is
  `scripts/shellcheck-sweep.sh` now, called by both, and it exits 127 rather
  than 0 when shellcheck is missing.
- `install.sh --timers` globbed a directory that does not exist, so it installed
  nothing and said it had.
- `run-instance.sh` split the systemd instance name on the first hyphen, so a
  profile named after a hyphenated repository became profile `my`, task
  `repo-review`.
- The prompts named a command that had been renamed. A check now reads every
  assembled prompt for commands that do not exist.
- Live-mode evals died on an unbound `MAINTAINER_TASK` before reaching the
  model, so the only mode that measures behaviour had never run.
- A receipt's proof string was interpolated into JSON by a heredoc, so a proof
  containing a quote wrote a file the gate could not parse, and the refusal
  blamed the receipt rather than the quoting.
- **`profiles/magent` declared no thinking budget**, because the template grew
  `THINKING_<task>` after that profile had been generated from it. A missing
  budget is a default, not an error, so nothing said so: the agent maintaining
  the merge gate thought less about it than the agent maintaining the target
  repository did. Every profile is now required to declare a model and a budget
  for every task it runs.
- **`maintainer-doctor` reported another profile's timers as this one's.** The
  scheduler check globbed `maintainer@*`, so asked about `magent` it counted
  `sysknife`'s four timers and said "4 systemd timer(s) registered, ok" while
  `magent` had two timer files, both disabled, and had never fired. It names the
  profile now, and separates a timer that is missing from one that is installed
  and never enabled, because those need different fixes.
- **`maintainer status` died on any host without systemd.** `_next_runs` called
  `systemctl` by name with no guard, so it printed three lines and then an
  uncaught `FileNotFoundError`. Three of the four schedulers this project
  documents are not systemd. Every other spawn now names the missing binary
  instead of printing a traceback.
- **The merge gate needed `jq`**, in three places, and nothing else here does.
  Without it the counts came back empty and the refusal read
  `#7 has  failing check(s)`. It fails closed either way, and now it says which
  thing it could not read.
- The claim check read `388 tests` out of the SHA `7c6ed388`.
- `release-check`'s "the Unreleased section is empty" warning had never printed:
  sed prints both delimiters, so an empty section came back as two heading lines
  and the emptiness test was false. Found while cutting this release, which it
  scored as a patch. It also names which tree it read the CHANGELOG from, since
  every other number in that report comes from `origin/main`.
- The fork-bomb probe was `if [ -n "$out" ] || true`, which is true whatever
  happens: with `--pids-limit` deleted it still reported the bomb stopped. In
  the file that exists to catch exactly that.

### Security

- Commit subjects go through the same filter as pull request titles. A
  squash-merge subject is usually the pull request title, so the same
  attacker-controlled text was filtered when read from the PR list and passed
  through raw when read from the log.
- `maintainer-doctor` validates the profile name before it reaches `python3 -c`,
  which `bin/maintainer` already did and this did not.
- The receipt-signing key sits in every profile's credential deny list.


## [0.1.0] - 2026-09-03

First tagged version. It has maintained
[`lacs-project/sysknife`](https://github.com/lacs-project/sysknife) unattended
since 2026-09-02 and this repository since 2026-09-03.

### Added

- An orchestrator (`lib/run.sh`) that runs one maintenance pass and leaves an
  auditable trail: a report per run, a transcript of every command the agent
  ran, and a since-last-run baseline promoted only on success.
- Four backends: Claude Code (default), opencode, Codex and Cursor, each stating
  what it can and cannot contain. Only Claude and opencode can enforce a
  rehearsal, and `run.sh` refuses to hand `POST=off` to one that cannot.
- **A merge gate.** `maintainer-merge` is the only path to a merge and refuses
  without a receipt that somebody watched a guard go red, at a head whose
  production code matches. It also requires an approving review, zero failing
  and zero pending checks, a non-empty check list, a `CLEAN` or `HAS_HOOKS`
  merge state, and the owning GitHub account.
- **A rehearsal mode.** `POST=off` does the whole pass and reaches nobody: the
  deny wall gains every GitHub write verb, the prompt says so, and the tools the
  agent may call honour it. A scaffolded profile starts here.
- **A generated deny wall.** 32 verbs per profile, each spelled from every
  directory it could be run from, including the one it is installed in.
- `maintainer screen`, which decides whether a pull request may be executed on
  the host at all, and fails closed on anything it cannot classify.
- Profiles: `./new-profile.sh` scaffolds one for another repository, and nothing
  under `bin/` or `lib/` names a repository or an account.
- Scheduling on systemd, launchd, Windows Task Scheduler and cron, with the
  cadence held in `profile.env` rather than in the scheduler, because launchd
  cannot express one.
- `maintainer status`, `maintainer run`, `maintainer-doctor`,
  `maintainer-repo prune` and `maintainer-repo release-check`.
- 277 offline tests, 7 adversarial eval scenarios per profile, and a claim check
  that recounts every number in the README from the tree.

### Security

- The deny wall covers the directory each tool is actually installed in. Before
  that, `maintainer-merge receipt` was protected by a single bare-name rule
  while the binary lived in `~/.local/bin`, so writing the full path forged a
  receipt. `cargo publish` and `npm publish` had no absolute-path rule at all,
  and on Apple Silicon the gap would have let a `POST=off` rehearsal post,
  because Homebrew installs `gh` to `/opt/homebrew/bin`.
- A profile name can no longer reach `bash -c` unquoted.
- `MAINTAINER_FORCE` no longer travels into the agent's environment, and a run
  refuses to start inside another run.
- `maintainer-repo prune` and `maintainer-merge merge` honour `POST=off`. Both
  write from inside a script, where no deny rule can see them.

[Unreleased]: https://github.com/agentsmith-tools/maintainer-agent/compare/v0.14.5...HEAD
[0.14.5]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.14.5
[0.14.4]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.14.4
[0.14.3]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.14.3
[0.14.2]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.14.2
[0.14.1]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.14.1
[0.14.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.14.0
[0.13.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.13.0
[0.12.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.12.0
[0.11.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.11.0
[0.10.1]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.10.1
[0.10.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.10.0
[0.9.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.9.0
[0.8.1]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.8.1
[0.8.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.8.0
[0.7.2]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.7.2
[0.7.1]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.7.1
[0.7.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.7.0
[0.6.2]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.6.2
[0.6.1]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.6.1
[0.6.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.6.0
[0.5.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.5.0
[0.4.1]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.4.1
[0.4.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.4.0
[0.3.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.3.0
[0.2.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.2.0
[0.1.0]: https://github.com/agentsmith-tools/maintainer-agent/releases/tag/v0.1.0
