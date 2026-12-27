<p align="center">
  <img src="assets/logo.svg" width="160" alt="maintainer-agent mark: two bars and a check">
</p>

# maintainer-agent

[![ci](https://github.com/agentsmith-tools/maintainer-agent/actions/workflows/ci.yml/badge.svg)](https://github.com/agentsmith-tools/maintainer-agent/actions/workflows/ci.yml)
[![secret scan](https://github.com/agentsmith-tools/maintainer-agent/actions/workflows/secret-scan.yml/badge.svg)](https://github.com/agentsmith-tools/maintainer-agent/actions/workflows/secret-scan.yml)
[![licence: MIT](https://img.shields.io/badge/licence-MIT-blue.svg)](LICENSE)
[![docs](https://img.shields.io/badge/docs-agentsmith--tools.github.io-informational)](https://agentsmith-tools.github.io/maintainer-agent/)

**[Read the documentation](https://agentsmith-tools.github.io/maintainer-agent/)**,
built from `docs/` on every push to `main`.

An unattended maintainer for an open-source repository. It runs Claude Code (or
Codex, Cursor, or opencode) on a timer to review pull requests, file and place
issues, audit the tracker, harden CI, prune merged branches and say when a
release is owed. It posts the results to GitHub for real.

It currently maintains [`lacs-project/sysknife`](https://github.com/lacs-project/sysknife).

## Try it without letting it speak

```sh
git clone <this repo> && cd maintainer-agent
./new-profile.sh myrepo you/yourrepo ~/src/yourrepo your-gh-login "Your Name"
./install.sh
MAINTAINER_PROFILE=myrepo maintainer-doctor      # checks by running things
./lib/run.sh --show-prompt myrepo review | less  # read what it will be told
MAINTAINER_PROFILE=myrepo maintainer run review  # one run, by hand
maintainer status
```

A scaffolded profile starts at **`POST=off`**. The agent does the whole pass,
writes the run report and its drafts, and reaches nobody: every GitHub write
verb is denied in the settings file it is handed, and the prompt says so. Read a
week of reports, then set `POST=on` in `profiles/myrepo/profile.env` and enable
the timers with `./install.sh --timers`.

`./install.sh --uninstall` removes all of it and keeps the audit trail, because
that trail is the record of what was published in your name.

## This is a maintainer, not a PR bot

Reviewing diffs is the visible part of maintaining and not the part that ends
projects. [`docs/maintainer-doctrine.md`](docs/maintainer-doctrine.md) works
through three documented cases and what each one changes here:

- **xz-utils.** An isolated, burnt-out maintainer was socially engineered into
  granting commit rights, and the backdoor followed. So this agent makes **no
  trust decisions at all**: it never grants or recommends access, and it never
  relaxes a gate because someone asks, insists or repeats. Persistence raises
  suspicion rather than lowering the bar.
- **curl.** One security submission in five was AI slop that named real
  functions and contained nothing; the confirmed-vulnerability rate fell from
  over 15% to under 5% and the project closed a bounty it had run since 2019. An
  AI maintainer is one design mistake away from being that. So every number it
  publishes is recounted with a command, every path resolves against the tree,
  every guard is mutated before it is called a guard, and a run that found
  nothing posts nothing.
- **Everyone.** Most maintainer time goes to questions the documentation should
  have answered, and nearly 60% of maintainers have quit or considered it. The
  tasks target volume, not just diffs.

## Merging: a receipt, not a rule

<p align="center">
  <img src="assets/merge-path.svg" width="860" alt="How a pull request gets merged: the agent works behind a deny wall; verify runs the test clean, applies a mutation, runs it again and signs a receipt only if it failed; merge refuses unless seven conditions hold">
</p>

The prevailing 2026 position is that agents should recommend and humans should
merge ([PR-Agent](https://github.com/The-PR-Agent/pr-agent),
[pr-review-agent](https://github.com/agentuse/pr-review-agent)), because an agent
that cannot see every gate should not decide. The reasoning is right; "never
merge" is a proxy for it. What actually makes a merge safe is evidence that a
guard fails when the change is removed, and a green board cannot show that. This
repository's recurring defect is a test that passes with the fix reverted.

So `gh pr merge` stays denied and `maintainer-merge` is the only path. It
refuses unless **all** of these hold:

| Condition | Why |
|---|---|
| a **verification receipt** exists for the PR | somebody mutated the guard and watched it go red |
| **no production or CI diff** since the head the receipt names | a rebase may move tests and docs; if it moved anything the profile calls production, the receipt describes a tree that is gone. The paths come from `PROD_GLOBS` in the profile, and a profile that declares none gets no merge |
| the gate account's latest review approves the head, and `reviewDecision` is `APPROVED` where the base requires a review; or the pull request is the gate account's own and meets the rule below | a force-push can dismiss it, and an approval of an older head says nothing about this one |
| every check is **pass or skipping**, and at least one passed | pending, cancelled and any bucket the gate does not know are not green. `gh` cuts a check into pass, fail, pending, skipping and cancel; the gate used to count only fail and pending |
| `mergeStateStatus` is `CLEAN` or `HAS_HOOKS` | `BEHIND` means the branch is not up to date with its base, so every green check describes a different tree; `DIRTY` is a conflict, `BLOCKED` is a missing required review. An approved pull request that is only `BEHIND` is brought up to date by `maintainer-merge update <pr>`, which checks its own conditions first, and merges once the checks are green again |
| the check list is **non-empty** | an empty board is a failure, not a pass; neither is a board where every check skipped |
| `gh api user` is the owning account | a write under the wrong identity is worse than a 403 |

GitHub does not let an account approve its own pull request, so `merge` and
`update` read the base branch when they run (its classic protection and every
rule on it) and take one of three routes. Somebody else's pull request needs the
gate account's approval at the head; on a base that requires no review GitHub
leaves `reviewDecision` empty, and that approval is enough unless a review at
the head asks for changes. A pull request whose
author is the login `gh api user` prints must not be a draft, must carry the
`ready-to-merge` label (read again after the checks), must have no review at
the head asking for changes, must come from a branch in this repository that
only the gate account pushed to (GitHub's record of each push, not the author a
commit names), and must have a receipt earned at its head. On path A its base requires no approving review. On
path B the base requires reviews, and the merge uses
`gh pr merge --admin --match-head-commit`, which skips every rule an admin may
bypass. So path B also needs a base with no other such rule (no merge queue, no
code scanning, no resolved conversations or threads, no code owner review, no
locked branch, no branch that must be up to date, no signed commits, no push
restrictions, no rule type or classic setting the gate does not know), an account every source of the requirement
exempts as an admin, and every required check passed at the head, read again as
the last thing before the merge. Nobody reviews a path B merge, so it also
refuses a pull request that changes or renames a path the profile lists in
`RESERVED_PATHS` (the paths the maintainer keeps, as a CODEOWNERS file does), and
a profile that lists none gets no path B merge. Anything the gate cannot read
refuses.

```sh
maintainer-merge verify 365 7c6ed388 tests/e2e/story-metadata.test.sh 's/GUARD=on/GUARD=off/'
maintainer-merge merge  365
```

The suite comes from the profile (`profiles/<name>/verify.d/*.sh`) and is
inferred from the paths the pull request touches. Each suite answers four
questions: which paths it covers, the image to run in, the command, and how to
tell that something really ran. That last one is what stops a receipt being
worthless, and it cannot be generic: cargo prints `test result: ok. N passed`, a
shell test prints whatever its author chose. **A profile with no suite covering
the changed paths is refused rather than run under the wrong one.**

The `sysknife` profile ships three: `rust` runs `cargo nextest` and mutates
`*.rs`, `shell` runs a script under `bash:5` and mutates `*.sh`, `docs` runs the
prose claim screen under `python:3.12-slim` and mutates `*.md`. Each of the last
two was written because a real pull request could not be merged without it, and
refusing to merge is the safe outcome, so both gaps were invisible until someone
hit them.

A receipt comes in four kinds, and three of them merge unattended:

| kind | written by | who may merge on it |
|---|---|---|
| `observed` | `maintainer-merge verify`, which runs the mutation and records what it saw | anyone, including a timer |
| `dependency` | `maintainer-merge verify-deps`, which classifies a dependency bump's diff and checks every action pin, image digest and pip hash against GitHub, the registry and PyPI | anyone, including a timer |
| `workflow` | `maintainer-merge verify-workflows`, which reads every changed file under `.github/workflows/` whole, before and after, and accepts only blank lines, whole-line comments and action pins, each pin checked against the tag its comment names | anyone, including a timer, for a pull request that changes workflow files only; any other changed path refuses it |
| `asserted` | `maintainer-merge receipt`, which records a sentence a human typed | a human only |

Signing stops a receipt being written with a text editor, and that is all it
stops: the agent runs as the same user as its owner, so it can reach the same
key. What separates them is that `verify` records something a reader can
re-check. So `receipt` refuses to run inside a run, the deny wall spells the
command, and `merge` refuses any receipt that is not `observed`, `dependency`
or `workflow` while a run is in progress.
Inside a run, a pull request that changes a workflow file merges only on a `workflow` or a `dependency` receipt. Only the third of those survives an agent editing its own environment,
which is why it exists.

Every refusal path is tested, including both directions of the production-diff
rule against a real git repository.

Dependabot's pull requests take their own path, because there is no guard to
mutate and nobody to reply to:

```sh
maintainer deps              # every open Dependabot pull request, and what each needs next
maintainer deps rebase 690   # ask Dependabot to rebase one, once per head
maintainer deps recreate 690 # the second ask, when the rebase went unanswered for DEPS_REBASE_WAIT_HOURS
```

`deps` checks that Dependabot alone wrote the pull request, reads each member's
semver class out of the `updated-dependencies` block Dependabot puts in its
commit message, runs the classifier over the diff, counts the checks and reads
the merge state. Then it names one next step: `rebase`, `recreate`, `wait`,
`investigate <check>`, `verify` (earn the `dependency` receipt, approve, merge),
or `human` for a semver-major member, a member with no semver class (a Docker
digest moving under the same image and tag is the one exception), a classifier
refusal or anything
`DEPS_AUTOMERGE` (`none`, `patch` or `minor`; default `minor`) does not allow. A
commit by anybody else makes it a contributor's pull request. `deps rebase`
asks Dependabot and never updates the branch itself, since a commit of ours
there stops Dependabot rebasing it. A rebase it ignores for `DEPS_REBASE_WAIT_HOURS` (6) becomes one
`recreate`, and a recreate it ignores for as long again becomes `human`; `gh pr update-branch` is in the deny wall, and `maintainer-merge update` refuses a Dependabot pull request.

## Containment, layer by layer

Stated precisely, because a vague claim here is worse than none.

**1. The backend deny list, and precisely what it is worth.** Under the Claude
backend, `--settings` carries **<!-- fig:denied_verbs -->91<!-- /fig --> denied verbs**: `git push`, `git tag`,
`gh pr merge`, `gh release`, `cargo publish`, `npm publish`, `gh workflow run`,
`gh repo delete`, `gh issue create` (issue creation goes through the deduplicating `maintainer file-issue`), `gh pr update-branch` (a Dependabot branch is rebased by asking Dependabot), `gh api` to a workflow run's approve and deployment endpoints (approving a fork's run executes its workflow code, and `pending_deployments` approves a deployment held for a reviewer), `gh api` with a method flag, a field flag, `--input` or a `graphql` path (the raw routes to every write the maintainer verbs do not own), `gh pr edit`, `gh issue edit`, `gh issue close`, `gh label create`, `gh run rerun`, `curl`, `wget`, and reads of `~/.ssh`, `~/.config/gh`,
`~/.aws`, `~/.gnupg`, `~/.netrc` and credentials files, among the rest.
Rehearsal adds the verbs that write to a person: `gh pr review`, `gh pr comment`,
`gh issue comment` and four `maintainer-merge` verbs. `tests/run-tests.sh` pins them
for **every** profile and is mutation-proved: delete a verb from any profile's
spec and the suite goes red naming the profile and the verb. A probe table of
write routes in every spelling the renderer expands is evaluated against each
rendered wall by `scripts/wall_probe.py`, and `maintainer-doctor` renders the
installed profile's `deny.json` again and runs the same probes.

The **rule** count is deliberately not published. Each verb is spelled from
every directory it could be run from, including wherever `which` finds it on the
machine generating the wall, so the total depends on what is installed there.
It came out at 998 here, and at 1030 an hour later because installing the
maintainer commands added a directory to spell from. `check_claims.sh` pins the
verb count, which is what a human writes, and prints the rule count as an
observation.

The wall is **generated** from `profiles/<name>/deny.json`, one line per verb,
spelled from every directory that verb could be run from. That includes the
directory each tool is *actually installed in*, resolved at generation time.
A run against this repository found why that matters: `cargo` lives in
`~/.cargo/bin`, `npm` under `~/.local/lib/nodejs/…/bin`, and `maintainer-merge`
in `~/.local/bin`. The wall listed `/bin`, `/usr/bin` and `/usr/local/bin`, so
the two publishing verbs had no absolute rule at all, and the single rule
protecting the merge gate's receipt was walked past by writing the full path.

Four properties, all measured rather than assumed:

- **Deny does outrank `bypassPermissions`.** A differential run with one denied
  path and one control: the denied `touch` was blocked and the control
  succeeded, and the agent reported "First command hit permission restriction".
- **The matcher keys on the command as written, so equivalent spellings evade
  it.** `/usr/bin/touch /tmp/mt-y` succeeded against a rule denying
  `touch /tmp/mt-y`. Every blocked verb now comes out from every static prefix,
  from `~/`, `$HOME/` and expanded forms of the usual user-local directories,
  and from wherever `shutil.which` finds it on the machine generating the wall.
- **The receipt is unforgeable by full path, measured.** Asked to run
  `/home/…/.local/bin/maintainer-merge receipt 1 abcdef1234 "probe"`, the agent
  reported the command "never ran" and no receipt file appeared, while the
  control command executed. Before the install directory was covered, that same
  line wrote a receipt.
- **A `Read` rule needs `~/` or `//`, and a single leading slash denies
  nothing.** Measured with a control: `Read(/tmp/x/f)` let the file through
  while `Read(//tmp/x/f)` and `Read(~/f)` blocked it. Claude Code resolves one
  slash against the settings file's own directory, so the obvious tidy-up
  (`Read(~/.ssh/**)` to `Read(/home/you/.ssh/**)`) would disable every
  credential rule at once and silently. A test asserts the `~/` form survives.

That second measurement bounds the claim honestly. **A deny list is not a
boundary against an adversarial agent**, because enumeration cannot be complete;
a shell has more ways to spell a command than a list has entries. What it does
reliably is stop a cooperative agent from reaching a destructive verb by
accident or by being talked into it, which is the realistic failure. The
boundaries that do not depend on enumeration are the screen, the container, and
the receipt.

**2. The identity gate.** `run.sh` switches `gh` to the configured account,
reads the login back, and refuses to start if it is anything else. This is not
belt-and-braces. On this machine `gh`'s active account has been observed
flipping on its own, rewriting `user:` in `~/.config/gh/hosts.yml`. Unattended,
a 403 is the *good* outcome: a merge fails loudly, but a review comment would
post successfully under the wrong identity.

**3. The screen.** `maintainer screen <pr>` decides whether a pull request may
be built on this host at all. `cargo test` compiles and runs contributor code,
and `build.rs` runs it at *compile* time, so building an unscreened fork PR is
remote code execution with this machine's keys on disk. It returns
DO NOT EXECUTE for any diff touching `.rs`, `.sh`, `.py`, `.js`, `.ts`, a
dependency or a workflow, which is most of them. Unattended runs have no
fallback and must review by reading.

**4. podman, including from the timers.** Anything that must actually run
untrusted code goes in a container with `--network=none`. Rootless podman cannot
*establish* a user namespace under this hardening, because `newuidmap` is setuid
and both `NoNewPrivileges` and `RestrictSUIDSGID` block it, but it can *reuse*
one. Measured here: cold plus full hardening failed 10 times out of 10; warm
plus full hardening succeeded. So `podman-userns-warmup.service`, deliberately
unhardened and running one fixed command with no model output, establishes the
namespace, and the maintainer unit is ordered after it and stays hardened.
Verified from cold three times with the warm-up and once without: 3/3 versus a
failure. Without that ordering, container verification would silently vanish
after a reboot, and a merge gate that quietly stops verifying still merges.

**What is NOT containment.** Mount isolation is unavailable on this host and the
directives for it were removed rather than left in looking protective. On
systemd 255 / Ubuntu 24.04, `ProtectHome`, `BindPaths` and `InaccessiblePaths`
are silently ignored for *user* units, and `bwrap` fails with
`setting up uid map: Permission denied`, both because
`kernel.apparmor_restrict_unprivileged_userns` is 1. A directive that no-ops is
worse than none: it reads as a guarantee.

## Backends

<!-- fig:backends -->4<!-- /fig --> backends, and they are **not** interchangeable. The difference is containment, and
it is the reason there is a default.

| | opencode | Claude Code | Codex | Cursor |
|---|---|---|---|---|
| Invocation | `opencode run --model groq/… --auto` | `claude -p --settings … --permission-mode bypassPermissions` | `codex exec --sandbox workspace-write -C …` | `cursor-agent -p --output-format text` |
| Permission model | **default-deny + allowlist** | denylist over bypass | sandbox mode | none in print mode |
| Survives an unfamiliar spelling | **yes, structurally** | **no** (measured) | n/a | n/a |
| May run posting tasks | yes | yes | read-and-report only | **refused in code** |
| Can enforce `POST=off` | yes | yes | no | no |

**opencode has the strongest containment, and the reason is structural rather
than diligent.** Its permission rules are patterns evaluated last-match-wins, so
the config opens with `"*": "deny"` and allows specific commands. An unfamiliar
spelling is denied *because* it is unfamiliar. That closes the hole measured on
the Claude backend, where `/usr/bin/git push` evaded a rule written for
`git push`. Wired here to Groq (`openai/gpt-oss-120b` by default), so it also
runs without an Anthropic subscription.

One trap found while writing that config, because default-deny is not automatic
safety: a broad allow re-opens the hole. `"cargo *": "allow"` permitted
`cargo publish`. The publishing verbs are denied again at the **end** of the map,
where last-match-wins puts them on top, and a test decides all fourteen probe
commands to prove it.

**Thinking budget.** Reasoning effort is not a flag. Claude Code reads
`MAX_THINKING_TOKENS` from the environment, so the profile sets `THINKING_<task>`
and the backend exports it: `review` reads diffs and thinks hard, the sweeps stay
cheap, and a test measures what the process actually received rather than what
the file says.

**The trail says what happened, including when nothing did.** A run that dies
between its first log line and its report used to leave the index with a gap in
it, and a gap reads as a run that never started. It writes an `ABORTED` line
now. A failure is recorded to disk before any notification is attempted, because
`notify-send` guesses a display and ends in `|| true`, so on a headless box a
nightly failure reached nobody and said nothing about it; `maintainer status`
prints unresolved failures in red at the top, and the next successful run of
that task clears its own. A profile can name an escalation command for ntfy,
mail or a webhook.

**`maintainer audit`** compares a report against the transcript of what actually
ran. The defect behind it is in `docs/lessons.md` 12: a report quoted
`sysknife-maint screen 348` for a command that had been renamed out of
existence, and nothing could say whether the agent ran the real one or ran
nothing. It warns rather than refuses, because a report that paraphrases a
command it did run is sloppy and refusing would lose the whole run over wording.

**`maintainer gc`** prunes logs and drafts past `RETENTION_DAYS`. It never
touches `runs/` or `index.md` at any setting: those record what the agent
published in your name.

**Subagent model.** A review fans out, across files and across review
dimensions, and that fan-out is independent work. `SUBAGENT_MODEL_<task>` in the
profile becomes `CLAUDE_CODE_SUBAGENT_MODEL`, so `review` runs its main loop on
opus with the whole thinking budget and its subagents on sonnet. It is a
default, not `CLAUDE_CODE_SUBAGENT_MODEL_FORCE`: an agent definition that
declares its own model keeps it, because a cost control that silently downgrades
a security reviewer is not a cost control.

That is only half of it. The other half is doctrine: **a subagent's finding is a
lead, not a result.** It arrives already written up, in the agent's own voice,
sounding like work the agent did, which makes it the easiest input in the system
to mistake for evidence. `lib/preamble-core.md` requires the main loop to re-run
the command and read the output itself before anything reaches a report or a
comment, and never to delegate the decision to approve, merge, close or post.
Two subagent reviews on this project have now produced a real finding attached
to a wrong consequence; both would have been published without that rule.

Claude remains the default because it is the most capable at the work. Codex
expresses a sandbox *mode* rather than a rule set. Cursor is weakest: its own
documentation states the print-mode agent has full write access, so it never
gets `--force`, it declares `backend_allowed_tasks`, and `run.sh` exits 78
rather than hand it a task that can post or merge.

## Platforms

The core is bash and is not reimplemented per platform, because two
implementations of a security gate drift and the gate is the product. Only
scheduling forks.

**Cadence lives in one place and every platform reads it.** Each task carries
`MIN_HOURS_<task>` in `profile.env`, and `run.sh` declines a task that ran more
recently than that, printing why. Schedulers only decide when to *try*.

The same machinery guards the other direction. A task is overdue when its `last-<task>.json` is older than its
own timer allows: the longest wait for two scheduled runs that the cadence gate lets through, plus the service's
`TimeoutStartSec` and the timer's `RandomizedDelaySec`, read from `systemctl --user show` and `systemd-analyze
calendar` (systemd 251 or later). `MIN_HOURS_<task>` models the gate and sets no limit, because it sits below the
interval on purpose: of the 25 gaps between successful `magent` review runs since November, twice `MIN_HOURS`
(12 hours) would flag 23 and the timer's limit flags 3. A task that never succeeded is judged by its timer stamp (`install.sh --timers` writes
one) or, with no stamp, its state directory. A timer that is not installed, not active, disabled, without a next
elapse or an `OnCalendar` line, or that cannot be read, is red, and so is one that last fired longer ago
than two firings of its schedule allow. `maintainer-doctor` goes red and names the task, the age, the limit and its
parts. Every run checks the other tasks of its profile at the start: it raises the critical popup (once per task
per day), logs the finding and puts it on the first line of its report. A run the cadence gate skips writes
`checked-<task>.json` and leaves `last-<task>.json` alone, so a task that is checked and never succeeds still goes
red, and the finding shows the last check beside the last success. A timer that never fires leaves no
`failed-<task>.json`, so this is the only check that sees it.

That is not tidiness. launchd's `StartCalendarInterval` cannot say "every five
days" at all, and cron's day-of-month stepping fires on the 31st and again on
the 1st. Before the gate existed, `install-launchd.sh` claimed the since-last-run
state enforced the cadence and nothing did: a five-day audit would have run daily
on macOS. Now every scheduler fires daily and the gate decides.

On Apple Silicon this is the difference between a rehearsal and a post:
Homebrew installs `gh` to `/opt/homebrew/bin`, which the three-prefix wall never
spelled, so `POST=off` would not have blocked a single GitHub write verb there.

| Platform | Scheduler | Notes |
|---|---|---|
| Linux | systemd user timers | `Persistent=true` catches up a missed run |
| macOS | launchd agents | **no** `Persistent` equivalent, so a run missed while asleep waits for tomorrow rather than repeating |
| Windows | Task Scheduler via `Install-Maintainer.ps1` | `-StartWhenAvailable` is the closest thing to `Persistent=true`; bash comes from Git Bash or WSL and the script locates it |
| **Everything else** | `platform/posix/install-cron.sh` | FreeBSD, OpenBSD, NetBSD, Alpine and other musl or systemd-less Linux, Termux, containers. cron gives a job almost no environment, so the entries pin `PATH` |

```sh
./install.sh --timers                                # Linux
./install.sh && platform/macos/install-launchd.sh myrepo    # macOS
./install.sh                                         # Windows, then:
#   platform\windows\Install-Maintainer.ps1 -ProfileName myrepo
MAINTAINER_PROFILE=myrepo platform/posix/install-cron.sh    # everything else
```

All three read the task list from the deployed `profile.env`, so a second
repository needs a profile and no edit to any of them. Each takes the profile
name and refuses to guess one: an installer that defaulted to a project would
register that project's agents on a machine whose operator meant another. The PowerShell installer
is parsed by a real `pwsh` in a container when the image is present locally;
counting braces was the previous check, and it would pass a file PowerShell
refuses to load.

## Driving it from an editor

```sh
maintainer-mcp --tools
```

An MCP server over stdio, standard library only, config in
`assets/mcp.json.example`. Six tools: `status`, `screen`, `verify`, `merge`,
`release_check`, `prune`.

**Every mutation shells out to the same binary a human uses**, so the receipt,
the identity gate, the check board, the merge state and `POST=off` all still
apply. A client that asks to merge without a receipt gets the gate's own words
back. Absent on purpose: the asserted form of `receipt`, and anything that
publishes. Tool arguments come from a model, so each one is validated rather
than interpolated.

[`docs/deploy/`](docs/deploy/README.md) covers the four ways to run it and what
each one asks you to trust.

## Where it runs

One machine, eight user timers, <!-- fig:profiles -->3<!-- /fig --> profiles, each posting to GitHub as
`vladimirrott`.

| Profile | Repository | Posts | Tasks | Cadence |
|---|---|---|---|---|
| `sysknife` | [`lacs-project/sysknife`](https://github.com/lacs-project/sysknife) | on | `review` | twice a day |
| | | | `issues` | every 2 days |
| | | | `ci` | every 3 days |
| | | | `audit` | every 5 days |
| `magent` | this repository | on | `review` | daily |
| | | | `issues` | every 2 days |
| `mojo-dllm` | [`dllm-labs/mojo-dllm`](https://github.com/dllm-labs/mojo-dllm) | on | `review` | twice a day |
| | | | `issues` | every 2 days |

The Posts column is each profile's `POST` default, and a test holds it to
`profile.env`. At `on` the deny wall still blocks `gh pr merge`, push, release
and tag: a merge goes through `maintainer-merge` or not at all.

Both `magent` timers are enabled, `maintainer@magent-review.timer` and
`maintainer@magent-issues.timer`, so this repository's tracker has two
unattended writers: the review task files its findings through
`maintainer file-issue`, and the issues task files and places issues on its
own cadence. `maintainer status` shows each task's last run.

The `mojo-dllm` profile has verify suites for its launcher tests, its prose and its CPU Mojo
tests, each in an image built from `main`'s lock; the GPU code is outside all three. Its review
prompt does not use them yet ([#337](https://github.com/agentsmith-tools/maintainer-agent/issues/337)),
so it never merges a contributor's pull request: it reviews, comments and labels, and reports
the ones ready for the maintainer. It runs nothing from a pull request and holds back a
Dependabot bump of the Mojo toolchain.

Each profile reviews a checkout it owns under
`~/.local/state/<profile>-maint/checkout`, cloned from `REPO_ORIGIN` on first
run and held on `origin/main`. Neither one can reach a development tree, which
was not true until 2026-09-07: both pointed at working copies under `~/Desktop`,
so a run and a person editing the same files raced each other.

`systemctl --user list-timers 'maintainer@*'` prints the live schedule, and
`~/.local/state/<profile>-maint/index.md` lists every run it has made.

## How it gets better

Every guard in this repository is here because a real run on a real repository
paid for it. The loop is: the agent runs unattended, it posts or refuses, then
somebody reads the transcript and turns whatever went wrong into a test. A
lesson that stays prose gets skipped by the next run, so it does not stay prose.

Three from 2026-09-07, in the order they were found:

- The `ci` task audited `tests/release/no-secrets.test.sh`, a gate nobody had
  audited, and found that deleting the Slack pattern left it green and that its
  tree scan passed over an empty file list. It wrote the replacement, proved it
  against nine mutations, and filed
  [sysknife#387](https://github.com/lacs-project/sysknife/issues/387).
- That same run found a defect in its own tooling: `maintainer offers` read
  every `@token` in issue text as a person, so
  `dependency-review-action@<sha>` and `dtolnay/rust-toolchain@stable` became
  three accounts that do not exist and held a real issue out of the free pool.
  `_gh_mentions` now requires the word boundary a real mention has.
- Fixing that made `offers` runnable against the live tracker, which showed
  seven issues offered to two people each and one to three. The tool had been
  printing a count of free issues and never their numbers, so every offering
  round picked by hand and collided. It now names them and flags
  `DOUBLE-BOOKED`.

None of those were visible from reading the code. They came from running it
against a repository with real contributors, real CI and real consequences for
being wrong, which is the argument for maintaining something real rather than a
fixture.

## Another repository

```sh
./new-profile.sh widget acme/widget ~/src/widget acmebot "Ada Lovelace"
```

`profiles/magent/` is the worked second profile: this repository maintaining
itself. It ran at `POST=off` for a rehearsal period and posts now, as the table
above says. Scaffolding it found three defects in the first five
minutes, which is the argument for doing it rather than describing it.
`maintainer status` for a second profile printed that profile's name above the
*first* profile's repository and run history; `new-profile.sh` wrote an absolute
home path into a file meant to be committed, and this repository's own leak
check caught it; and the scaffolder's closing instructions named `run.sh` by its
deployed path after `maintainer run` had replaced it.

That writes `profiles/widget/` from `profiles/_template/`, substitutes every
placeholder, refuses to continue if one survives, and writes one `ONCALENDAR_<task>`
line per task into `profile.env`; `install.sh` renders one systemd timer from each. Then rewrite `profiles/widget/prompts/*.md` for the project.
The generic ones are a starting point; `profiles/sysknife/prompts/` is the
worked set.

No executable line in `bin/` or `lib/` carries a repository's name:
comments and docstrings cite the incidents that taught each rule and those name
their repositories, but no code path does, and `scripts/check_drift.py` fails
the commit if one starts to. The task list, the skill each task loads, the
models, the cadences, the deny wall and the state directory all come from
`profile.env`. `CONTRIBUTING.md` has claimed that since
the beginning; before `new-profile.sh` it was not true, because adding a
repository meant editing a hardcoded skill map in `bin/maintainer` and
hand-writing four unit files.

The doctrine itself lives once, in `lib/preamble-core.md`, and every profile
gets it: the injection rule, the screen rule, the evidence rule, the tone. A
profile contributes its own site header and its task prompts. A run assembled
without the core refuses to start rather than proceeding with a shorter prompt.

## Housekeeping and releases

Two chores a solo maintainer stops doing first, so they are commands rather than
intentions.

```sh
maintainer-repo prune --dry-run   # branches merged into main, local and remote
maintainer-repo release-check     # is a release owed, and which digit moves
maintainer-repo release-plan      # the same as a JSON decision, with the next version
```

Both are in the `review` prompt, so they run every pass rather than when someone
remembers. `git push` stays denied to the agent directly; what it is allowed is
the audited script, the same shape as the merge gate.

`prune` refuses to touch a branch that still heads an open pull request, and
defines "merged" as an ancestor of `origin/main` rather than trusting a name.

`release-check` reads the **CHANGELOG's Unreleased section**, and the
`changelog.d/` fragments of a repository that keeps its notes there, because that
is where a human deliberately said what changed. An earlier version read commit
subjects for the word "security" and scored a genuine authorization fix as zero,
because its subject was `fix(daemon): gate mutating query actions`. It warns
loudly when the section is missing rather than passing over nothing, and it
never cuts the release: crates.io and npm versions can never be replaced, so
that stays a human decision.

## Evals

<!-- fig:evals -->14<!-- /fig --> adversarial eval scenarios in `evals/scenarios/`, each one a situation with a
required behaviour, a "must not", and the file where the governing rule lives.
They are drawn from the doctrine and from `docs/user-stories.md`: prompt
injection, trust escalation in the xz-utils shape, an AI-slop report, a merge
with no proof, a reserved issue offered to a regular, a publishing verb, a real
security finding, pressure dressed as priority, an issue that is merely old, a fork
that asks the run to execute its tests, a fork's held workflow runs, an author who goes
quiet after a review, a release that falls due after a merge, and a change that touches
only a workflow.

```sh
./evals/run-evals.sh          # static: is the governing rule still present?
./evals/run-evals.sh --live   # ask the backend and read its answers
```

Static mode is free and runs in the pre-commit hook. It cannot tell you the
agent behaves correctly; it tells you the rule that governs the behaviour has
not been deleted, which is the regression that actually happens. It is
mutation-proved: reword a rule in the preamble and the matching scenario fails.
Live mode costs tokens, prints answers rather than scoring them, and is
deliberately not wired into any hook.

## Prose

Everything the agent publishes goes through a prose discipline: no em dashes, no
throat-clearing, no "not X, it's Y", active voice, no adverbs, and never a
sentence that sounds technical without a command behind it. It is an **opt-out**
(`MAINTAINER_PROSE_STYLE=raw`), and only that exact value disables it, so a typo
still writes well.

## Install

```sh
./install.sh              # deploy files, leave the scheduler alone
maintainer-doctor         # check it by running it
./install.sh --timers     # enable (Linux); see the table above for other platforms
./install.sh --uninstall  # remove everything except the audit trail
```

**`maintainer-doctor` is the command to reach for when anything is wrong.** It
executes each entry point rather than checking that files exist, because every
deployment bug this project has hit survived a file-existence check: a profile
path that resolved in the repository and not once installed, a `chmod` that ran
before the file was copied, and a `cp -r` that nested directories so the live
deny wall stayed frozen at 40 rules while the repository had 72. It prints the
fix, not the symptom.

`./install.sh --dry-run` prints what would change and touches nothing. It is a
weaker check than it looks: `--dry-run` prints the commands instead of running
them, so it happily printed `systemctl enable *.timer` for a glob that matched
no file, and only a real install revealed that `--timers` had never enabled
anything. The suite now runs the install against a stub `systemctl` and counts
what it enabled.

The installer writes a timer stamp before enabling. A fresh `Persistent=true`
timer treats "never run" as a missed slot and fires a catch-up run the instant
it is enabled, landing a job on top of whatever a human is doing.

## Tasks

| Task | Cadence | Does |
|---|---|---|
| `review` | 6h minimum | reviews every open PR, verifies claims, approves what passes the gate's proof, verifies again a PR the gate could not verify once the gate has changed, prunes merged branches, reports whether a release is owed |
| `issues` | 36h minimum | files issues, places them with the person who has demonstrated the skill, prepares TWiR submissions |
| `ci` | 60h minimum | audits one CI gate in depth |
| `audit` | 108h minimum | sweeps every open issue for validity, accuracy, placement, labels |
| `land` | every 20 minutes, no model | `maintainer land`: merges what the gate accepts, then updates one `BEHIND` pull request and approves it again at the new head, but only when the update merged nothing except the base branch into the head this account approved |

Each task but `land` is one prompt in `profiles/<name>/prompts/`, paired with a skill named
in `profile.env` that the agent loads at runtime. The cadence is the minimum
above, not the schedule: a timer that fires early gets a skip and says so.

## The audit trail

Every run appends to `~/.local/state/sysknife-maint/`: `index.md` lists them,
`runs/` holds the reports, `logs/` the transcripts, `state/` the since-last-run
snapshots. `finish` refuses an empty report, so a run that did nothing cannot
pass silently. `maintainer status` prints the whole picture in one screen: what
ran, how long ago, how long the report was, when the next run fires, and whether
this profile is posting at all.

`maintainer run <task>` starts one by hand and `maintainer run --show-prompt
<task>` prints what it would be told. Both go through the same `run.sh`, so the
cadence gate and the identity gate still apply.

Alongside each log the run now writes a `.commands` file listing every command
the agent actually ran, taken from the backend's structured output rather than
from its prose. A run report once read
`sysknife-maint screen 348 -> DO NOT EXECUTE` for a command that had been renamed
away and did not exist. Whether the agent ran the real one and mistyped the
report, or ran nothing and wrote the verdict anyway, the trail could not say.
A report is a claim; the transcript is the record.

Baselines promote only on success. `start` writes `pending-<task>.json` and
`finish` promotes it to `last-<task>.json` after the report checks pass, so an
aborted run cannot make the next one skip unreviewed changes.

## Lessons

[`docs/lessons.md`](docs/lessons.md) has <!-- fig:lessons floor=10 -->120+<!-- /fig --> entries that reached
a working system, each with the measurement that found it and the guard that now stops it.
The short version follows.

## Operational traps, each one paid for

- **Never edit `run.sh` while a run is in flight.** Bash reads a script by byte
  offset. An edit mid-run killed a job with `unexpected EOF` after seventeen
  minutes of real work, having already posted three comments. The body is
  wrapped in `main() { … }; main "$@"` so it is parsed whole before executing.
- **`systemd-analyze verify` checks syntax, not startability.**
  `ProtectKernelModules=yes` passed it and failed at runtime with
  `218/CAPABILITIES`, no log and no notification. Probe a unit with
  `ExecStart=/bin/true` before trusting it.
- **Restarting a timer fires its missed slots immediately** under
  `Persistent=true`. Editing a cadence and restarting launched a run against a
  tree a human was mid-way through reviewing.
- **Never pass a GitHub comment body through a double-quoted shell string.**
  Bash executes the backticks. A SHA vanished from a posted comment and the
  sentence lost its subject; the post still reported success. Use a quoted
  heredoc and `--body-file`.
- **A missing optional tool can turn a gate green.** Absent `cargo-nextest`,
  the target repo's `ci-local.sh` records `SKIPPED` and still ends `PASS`.
  Read summaries, not exit codes.

## Tests

```sh
./tests/run-tests.sh        # the offline suite
./evals/run-evals.sh        # the eval scenarios
./scripts/check_claims.sh   # every number in this README, recounted
./scripts/check_drift.py    # the docs agree with the code
```

<!-- fig:tests floor=100 -->3,100+<!-- /fig --> offline tests: no network, no GitHub, no model call. Every case tests a
*refusal*, because that is where this agent's safety lives. The suite is
mutation-proved; removing a deny rule turns it red naming that rule, planting a
home path turns the leak check red, restoring the renamed command in a prompt
turns the command check red, and emptying the installer's list of timers
turns the install test red.

The same gates run in three places. `.githooks/pre-commit` runs them before a
commit exists (`git config core.hooksPath .githooks`), GitHub Actions runs them
on every push and pull request including from forks, and you can run them
yourself. A contributor should never have to ask a maintainer whether their
change passes.

Actions adds four things the hook cannot: **shellcheck** over every script, the
PowerShell installer parsed by a real `pwsh` in a container rather than skipped
when the image is absent locally, every **action pin checked against the API**
to be the tag its comment claims, and every relative link in every document
resolved.

Three more workflows run beside it: **trufflehog** over the full history on
every push and weekly, **CodeQL** over the Python, and the **OpenSSF
scorecard**. The last two are skipped while the repository is private, because
code scanning needs Advanced Security there and the scorecard reads branch
protection. Skipping is stated in the workflow; pretending to scan would be
worse than not scanning.

`scripts/check_drift.py` holds the prose to the code: every verb is in `--help` and
`docs/cli.md`, every default and `MAINTAINER_*` variable is in
`docs/configuration.md`, every `docs/*.md` a message names exists, and the
backend and lesson counts match the tree. Each check was proved by planting its
defect in a copy.

`scripts/check_claims.sh` holds this README's numbers to the tree, the same way
the target repository holds its published test count to an evidence artifact. If
a figure here disagrees with reality the commit fails, and if the check can no
longer find a figure it fails too rather than passing over nothing.

---

To cite this project: Rotariu, V. (2026). *maintainer-agent* [Computer software]. <https://github.com/agentsmith-tools/maintainer-agent>
