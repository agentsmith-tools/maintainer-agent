# Configuration

Every tunable has one default, in [`lib/defaults.env`](../lib/defaults.env), with a
comment saying what it does. Four layers decide the value, highest first:

1. **An environment variable**, `MAINTAINER_<KEY>`, for one invocation:
   `MAINTAINER_VERIFY_MEMORY=8g maintainer-merge verify ...`
2. **A suite's own declaration**, for the `VERIFY_*` resource keys only. A file in
   `profiles/<name>/verify.d/` may define `suite_memory`, `suite_cpus`,
   `suite_pids` or `suite_tmpfs`, because the suite knows what its build needs.
   The sysknife rust suite declares `suite_memory` (6g) and `suite_jobs` (4)
   side by side: each cargo job is a rustc holding about a gigabyte while it
   links, so the two move together.
3. **The key in a profile's `profile.env`**, to change it for that profile.
4. **`lib/defaults.env`.**

A profile does not need to declare any of these. `maintainer-doctor`, `run.sh`,
`maintainer-merge`, `maintainer`, `maintainer-mcp` and the backends all read the
same file, so a number is changed in one place.

| key | default | what it bounds |
|---|---|---|
| `VERIFY_MEMORY` | 2g | container memory for a verify run (fetch, clean and mutated) |
| `VERIFY_CPUS` | 2 | CPUs for the clean and mutated runs |
| `VERIFY_PIDS` | 512 | process limit inside a verify container |
| `VERIFY_TMPFS` | 256m | size of the `/tmp` tmpfs inside a verify container |
| `VERIFY_TIMEOUT` | 1800 | seconds one clean or mutated container may run |
| `PREFETCH_TIMEOUT` | 900 | seconds the networked dependency fetch may run |
| `MCP_VERIFY_SLACK` | 300 | seconds added to the MCP verify deadline, which is `2 x VERIFY_TIMEOUT + PREFETCH_TIMEOUT + slack` |
| `LOCK_WAIT` | 3600 | seconds a run waits for the shared lock. Keep it below the unit's `TimeoutStartSec` (10800): the wait spends that budget, and the test suite fails if it reaches it |
| `HOST_MAX_RUNS` | 1 | runs of all profiles that may work at once on the host. A run takes one slot file under `$XDG_RUNTIME_DIR/maintainer-host/` after the profile lock and holds it until it ends. The wait for a slot spends what is left of `LOCK_WAIT` after the profile lock and ends in exit 75. A value that is not a whole number of at least 1 refuses the run |
| `MIN_FREE_GIB` | 10 | GiB free the state directory and the podman storage (the `graphroot` of `storage.conf`, else `~/.local/share/containers/storage`, and only when `podman` is on `PATH`) each need before a run starts. Below it the run stops with exit 75 and names the mount. A `df` that fails or prints no number refuses the run, and so does a value above 999999 (exit 64) |
| `MIN_FREE_TMP_GIB` | 1 | GiB free `TMPDIR` needs before a run starts. It has a floor of its own because scratch lives there, not images and cargo targets, and `/tmp` can be a RAM tmpfs that a person's sessions share. Below it the run stops with exit 75, names the mount and logs the four largest entries under it (`largest under /tmp: ...`, from `du`, 10 seconds). Validated like `MIN_FREE_GIB` |
| `CATCHUP_SPREAD_SECONDS` | 0 | seconds over which a timer that fired late (more than `RandomizedDelaySec` plus `AccuracySec` after the time systemd set it for) spreads its start. The offset is fixed per profile and task. 0 turns it off. Together with `LOCK_WAIT` it must stay below the unit's `TimeoutStartSec` |
| `RETENTION_DAYS` | 90 | days `maintainer gc` keeps logs and drafts. Minimum 1: `gc` refuses 0 or a negative value, which would delete every log and draft. `runs/` and `index.md` are never pruned |
| `REPORT_MIN_LINES` | 3 | non-empty lines a run report needs below its heading before `finish` indexes it; `lib/preamble-core.md` asks a quiet run for exactly this many |
| `STALE_HOLD_DAYS` | 9 | days of silence after which `maintainer stale` names a hold and `maintainer claims` marks it stale |
| `FIXUP_QUIET_DAYS` | 10 | days an author must be silent after a review before `maintainer stalled` lists the pull request and `maintainer-repo fixup` may act on it |
| `FIXUP_NOTICE_DAYS` | 5 | days between the heads-up comment and the fixup push. Covers the slowest comment reply seen on sysknife (4.0 days) |
| `FIXUP_MAX_LINES` | 20 | most lines, added plus deleted, a fixup patch may change. Five times the 4 lines each past test-count edit changed |
| `GH_LIST_LIMIT` | 1000 | rows requested from a gh list that must be complete. A listing exactly this long is refused, because gh cuts silently at the limit |
| `CONTRIBUTOR_WINDOW` | 300 | merged pull requests read to find past contributors. A recency window, so filling it is not an error |
| `GH_TRIES` | 3 | attempts `run.sh` makes to reach GitHub before recording an exit-75 failure |
| `GH_BACKOFF` | 20 | seconds between those attempts |
| `RED_GRACE_HOURS` | 6 | hours `main` may stay red before `maintainer-doctor` fails |
| `DOCTOR_RUN_LIMIT` | 40 | workflow runs `maintainer-doctor` reads to decide whether `main` is red |
| `DENY_WALL_MIN_RULES` | 100 | fewest rules a rendered deny wall may hold before the doctor calls it stale |
| `LEASE_TTL_SECONDS` | 3600 | seconds a `maintainer lease take` holds a pull request when `--ttl` is not given. An unrenewed lease frees itself after this long |
| `MERGE_WINDOW_TTL_SECONDS` | 1800 | seconds the repository-wide merge window lasts once `maintainer-merge update` or `merge` takes it, and the default of `maintainer lease take --window` when `--ttl` is not given. A holder that crashes frees the window after this long |
| `DOCTOR_LEASE_HOURS` | 12 | hours since a lease was last renewed before `maintainer-doctor` warns that it was forgotten |
| `OPENCODE_MODEL` | groq/openai/gpt-oss-120b | model the opencode backend uses when the profile names a Claude model |
| `DEPS_AUTOMERGE` | minor | which green Dependabot bumps `maintainer deps` sends to `verify`: `none`, `patch` (every member semver-patch) or `minor` (patch or minor). A Docker digest bump that keeps its image and tag has no semver class and passes at `patch` and `minor`. A semver-major member always goes to a person |
| `IMAGE_RETRY_SECONDS` | 21600 | seconds `maintainer repair-images` waits before it tries the same recipe again |
| `IMAGE_BUILD_TIMEOUT` | 3600 | seconds one image build of `repair-images` may run before it is killed |
| `IMAGE_BUILD_MEMORY` | 8g | memory cap of that build, set on the `systemd-run --user --scope` it runs in. Without a user scope the build runs uncapped and says so |
| `LAND_INFLIGHT_SECONDS` | 3600 | seconds during which a started check of an approved pull request counts as still running for `maintainer land`, which updates no other pull request meanwhile. A pending check counts whatever its age |
| `DEPS_REBASE_WAIT_HOURS` | 6 | hours an unanswered `@dependabot rebase` may stand before `maintainer deps` stops waiting: the next step is one `@dependabot recreate`, and a recreate unanswered for as long again goes to a person |
| `DEPS_UNKNOWN_READS` | 3 | reads `maintainer deps` makes of a merge state GitHub answers `UNKNOWN`, before it reports it |
| `DEPS_UNKNOWN_WAIT` | 5 | seconds between those reads |
| `UPDATE_READBACK_READS` | 6 | reads `maintainer-merge update` makes of the pull request after asking GitHub to update the branch, waiting for the head to move and the merge state to leave `BEHIND` and `UNKNOWN`. It reports the update only on a read that shows it |
| `UPDATE_READBACK_WAIT` | 5 | seconds between those reads |
| `APPROVE_RUNS` | 0 | 1 lets `maintainer-merge approve-runs` approve a first-time contributor's workflow runs, which runs that contributor's workflow code on a GitHub-hosted runner; 0 makes it refuse with exit 3 and leaves every approval to the maintainer. Nothing but 0 and 1 is a value (exit 64). Set to 1 in the sysknife, magent and mojo-dllm profiles. The verb reads three facts of the base branch at every call and refuses with exit 3 when one fails or cannot be read: no workflow file names `pull_request_target` or `workflow_run` (a text match, so a comment trips it), every workflow file has a top-level `permissions:` block, and the repository's default workflow token is read-only, so an approved fork run holds no write token and no secret. Read on 2026-11-30 for sysknife (13 workflows) and on 2026-12-06 for magent (6) and mojo-dllm (4). `maintainer-doctor` reports the same three facts for every profile that sets this |
| `APPROVE_RUNS_DENY_GLOBS` | .github/**,**/build.rs,.cargo/**,**/Cargo.toml,**/Cargo.lock,**/package.json,**/package-lock.json | paths `approve-runs` refuses a pull request for, separated by commas or spaces. Matched on lower-cased paths against every `filename` and `previous_filename`; `**/` is zero or more directories and a trailing `/**` is the directory and everything below it. A `.github` directory, at the root or below another directory, is refused whatever the list says (it is the path by which a fork takes the token), and a list that names no path refuses every approval. The default list stands for sysknife. The magent and mojo-dllm profiles keep every glob of it and add what their own trees build and run around the tests (their `profile.env` carries the derivation). The test directories stay allowed in all three: a test runs any code the contributor writes, so refusing those paths would shrink the group and protect nothing |
| `MERGE_QUEUE_POLL_SECONDS` | 20 | seconds between the reads `maintainer-merge merge` makes of a pull request it put in a merge queue. `gh pr merge` only enqueues there, so `merge` reads the pull request until GitHub says it is `MERGED` |
| `MERGE_QUEUE_WAIT_SECONDS` | 1500 | seconds `merge` keeps reading before it stops and says the pull request is not merged. 1500 is `MERGE_WINDOW_TTL_SECONDS` less five minutes, because the merge window is held through the wait |
| `RELEASE_MIN_ENTRIES` | 1 | user-visible changelog entries that make a release `due` in `maintainer-repo release-plan`. See [Releases](release.md#the-release-plan) |
| `RELEASE_GAP_PERCENT` | 50 | share of the median of the last ten release gaps that the last tag must be old before a release is `due`, never under one day. Read when `RELEASE_MIN_DAYS` is unset |
| `CLASSIFY_TIMEOUT` | 60 | seconds `verify-deps` gives the dependency classifier before refusing |
| `COST_RUN_FLOOR_USD` | 3 | floor, in US dollars, of the per-run spend cap passed to the backend as `--max-budget-usd` |
| `COST_RUN_MIN_RUNS` | 5 | fewest runs of a task, in the last `COST_HISTORY_DAYS` days, that make its own cost evidence for its per-run cap. With fewer the cap is the profile's `COST_RUN_MAX_USD`. A run that cost nothing is not one of the runs |
| `COST_RUN_P95_FACTOR` | 2 | multiple of the 95th percentile of a task's cost that its per-run cap allows |
| `COST_HISTORY_DAYS` | 30 | days of usage history the per-run cap, the doctor's suggested limits and its check for runs with no usage record read |
| `COST_SUGGEST_FACTOR` | 1.5 | multiple of observed spend that `maintainer-doctor` suggests for `COST_DAY_MAX_USD` and `COST_MONTH_MAX_USD` |
| `COST_ALERT_PERCENT` | 80 | percent of a day or month limit at which a run alerts. The alert at 100 percent is the stop |
| `COST_SETTLE_HOURS` | 4 | hours a run may still be writing its usage record. A run that started the model and has no record, and is younger than this, is not yet counted as one whose spend is unknown. The unit's `TimeoutStartSec` is 3 hours |

Adding a key: put it in `lib/defaults.env` with a comment, add a row here, and read
it through `$KEY` in bash (after `maintainer_load_defaults`) or `_tunable("KEY")`
in `bin/maintainer`. Never write the number at the call site.

`maintainer-repo release-plan` also reads three profile keys that have no default:

- `RELEASE_MIN_DAYS`: whole days the last tag must be old before a release is `due`. It replaces the
  value derived from the release gaps, and a repository with fewer than five release tags needs it.
- `RELEASE_MIN_DAYS_REASON`: why. `RELEASE_MIN_DAYS` without it is refused.
- `RELEASE_BUMP_RULE`: space-separated `section=level` pairs that replace the built-in mapping, for
  example `added=patch breaking=minor`. Sections: `breaking`, `added`, `changed`, `deprecated`,
  `documented`, `fixed`, `security`. Levels: `patch`, `minor`, `major`.

One more profile key has no default and is not in that file: `FIXUP_COUNT_CMD`, a
command that prints the profile's test count, run in the scratch clone by
`maintainer-repo fixup` so that a `test-count` item is derived and never typed.
It must count statically (`grep -c`, `find | wc -l`), because it runs over a
contributor's tree: a command that builds or runs their tests runs their code.
With it unset, a `test-count` item is refused.

`SELF_REPAIR` is the other one: `on` lets the runner repair its own tracker state and verify images (`unclaim`,
`edit-body`, `repair-images`, the last also run by `land`), and anything else, the default, leaves them to a person.
It is read from the deployed `profile.env` alone, so an environment variable cannot turn it on. A file named
`NO_SELF_REPAIR` in the profile's state directory stops all of them at once. `repair-images` builds from the installed
`verify.d` recipes, never from `PROFILE_DIR`; a suite can declare `suite_smoke`, a command the new image has to pass
before the live name moves to it.

## Environment variables that are not defaults

Every name below is read by the code. A test fails when the code reads a
`MAINTAINER_*` name this page does not list.

**You set these**, for one invocation or in your shell:

| variable | what it does |
|---|---|
| `MAINTAINER_PROFILE` | which deployed profile a command acts on. Required when more than one is deployed |
| `MAINTAINER_FORCE` | `1` skips the cadence gate in `run.sh` for one run. It is unset before the agent starts |
| `MAINTAINER_POST` | `on` or `off`, overriding the profile's `POST` for one run |
| `MAINTAINER_NOTIFY` | `off` silences desktop notifications |
| `MAINTAINER_ALERT_CMD` | a shell command `run.sh` runs on every failure alert, after the failure marker and the desktop popup, for ntfy, mail or a webhook. The message arrives as `$1`; it also sees `MAINTAINER_ALERT_TASK` and `MAINTAINER_ALERT_LOG`. Its own failure is logged and never fatal |
| `MAINTAINER_UNINSTALL_YES` | `1` lets `install.sh --uninstall` proceed while timers are enabled |
| `MAINTAINER_CARGO_JOBS` | cargo's job count in the sysknife rust suite. Overrides the suite's `suite_jobs` |
| `MAINTAINER_SHELL_IMAGE` | the image the sysknife shell suite runs in. The test suite points it at a registry image |
| `MAINTAINER_RECEIPT_KEY` | path of the receipt signing key. Default: `~/.local/share/maintainer/receipt.key` |
| `MAINTAINER_IMAGE_RESOLVER` | the script `verify-deps` asks what an image tag resolves to. Default: `scripts/resolve_image_digest.py` |
| `MAINTAINER_PYPI_VERIFIER` | the script `verify-deps` asks whether every pinned pip hash is a file the release publishes. Default: `scripts/verify_pypi_release.py` |
| `MAINTAINER_PYPI_URL` | the JSON API that script asks. Default: `https://pypi.org/pypi`. The test suite points it at a `file://` tree |
| `MAINTAINER_PIP_FILES_VERIFIER` | the script `verify-deps` reads a requirements file with, whole, at the merge base and the head. Default: `scripts/verify_pip_files.py` |
| `MAINTAINER_UV_LOCK_VERIFIER` | the script `verify-deps` reads a `uv.lock` with, whole, at the merge base and the head. A bump that changes a `uv.lock` refuses when it is missing. Default: `scripts/verify_uv_lock.py` |
| `MAINTAINER_CLASSIFY_TIMEOUT` | seconds `verify-deps` gives the dependency classifier before refusing. Default: `CLASSIFY_TIMEOUT` in `lib/defaults.env` |
| `MAINTAINER_FAILURE_SHAPES` | path of the failure-classification table. Default: `lib/failure-shapes.json` |
| `MAINTAINER_SETTINGS` | the permission file the backend uses (the claude settings or the opencode config), replacing the profile's own. `run.sh` sets it itself to swap in the rehearsal wall |
| `MAINTAINER_THINKING` | thinking-token budget for the claude backend when the profile sets no `THINKING_<task>` |
| `MAINTAINER_CHILD_ENV` | read by the Rust `maintainer-doctor` (and the other Rust programs as they arrive): a space-separated list of extra variable names it passes to the programs it starts, on top of its fixed allowlist (`HOME`, `USER`, `TMPDIR`, `XDG_*`, the `gh` and `git` settings and the proxy variables). The bash programs pass the whole environment and ignore it. The wrapper that `rust/scripts/assemble-tree.sh` writes for a test tree names every variable the caller exported in it, so the suites' stubs see what they see under the bash programs |
| `MAINTAINER_DOCTOR_MISSING_LOG` | a test hook of the Rust `maintainer-doctor`: a file it appends the name of every program it could not find to, one per line, the record bash's `command_not_found_handle` gives the characterization harness |
| `MAINTAINER_CURSOR_DIR` | directory of the cursor backend's configuration |
| `MAINTAINER_BACKEND` | overrides `BACKEND` in a profile that reads it (the shipped ones do) |
| `MAINTAINER_PROSE_STYLE` | `raw` turns the prose discipline off, for debugging a prompt |
| `MAINTAINER_REPO_PATH`, `MAINTAINER_REPO_ORIGIN`, `MAINTAINER_STATE_DIR` | where a profile's review checkout lives, where it is cloned from, and where runs are recorded |
| `MAINTAINER_<KEY>` | any key in the table above |

**`run.sh` sets these** for the tools it calls, so a tool called from inside a run
acts on that run's repository and nothing else. Setting them by hand is how a
tool is pointed at the wrong project:

| variable | what it carries |
|---|---|
| `MAINTAINER_SLUG`, `MAINTAINER_REPO`, `MAINTAINER_STATE`, `MAINTAINER_ACCOUNT` | the profile's `REPO_SLUG`, `REPO_PATH`, `STATE_DIR` and `GH_ACCOUNT` |
| `MAINTAINER_TASK`, `MAINTAINER_TASKS`, `MAINTAINER_SKILL` | the task being run, the profile's task list, the skill that task loads |
| `MAINTAINER_IN_RUN` | `<profile>/<task>`. A tool that sees it refuses to start another run, and `maintainer-merge` refuses an `asserted` receipt |
| `MAINTAINER_SCRIPTS` | the directory holding `scripts/` |
| `MAINTAINER_RUN_BUDGET_USD` | the per-run spend cap `scripts/cost-guard.py` computed for this task, in US dollars. The claude backend passes it as `--max-budget-usd` and refuses to start without it |
| `MAINTAINER_VERSION`, `MAINTAINER_COMMIT` | the deployed build, stamped into the run report |
| `MAINTAINER_ALERT_TASK`, `MAINTAINER_ALERT_LOG` | which run an alert is about, and its log |
| `MAINTAINER_SCRUB_NEEDLE` | the secret the exit-time scrub removes from the run's files. It travels in the environment, never in argv |

**A profile key spelled like one:** `MAINTAINER_NAME` in `profile.env` is the
maintainer's name, written into the doctrine as `__MAINTAINER__`.

## Spend limits, which have no default

Three more profile keys have no default and are not in `lib/defaults.env`, because a spend limit
nobody chose guards nothing. A profile that leaves one out cannot start a model task: `run.sh`
refuses, and `maintainer-doctor` fails and prints a figure to start from.

| key | what it bounds |
|---|---|
| `COST_RUN_MAX_USD` | ceiling of the per-run cap. The cap is `COST_RUN_P95_FACTOR` times the 95th percentile of the task's cost over its last `COST_HISTORY_DAYS` days, never below `COST_RUN_FLOOR_USD` and never above this. A task with fewer than `COST_RUN_MIN_RUNS` such runs gets this value. `run.sh` hands the result to the backend as `--max-budget-usd` |
| `COST_DAY_MAX_USD` | what every profile on the machine may spend in the trailing 24 hours. At or over it, model tasks stop with the `budget` failure class and resume by themselves as the spend leaves the window |
| `COST_MONTH_MAX_USD` | the same for the calendar month, resuming on the first of the next |

The sums read the `*.usage.json` files that `scripts/transcript.py` writes beside each run
log, in the state directory of every profile in the tree, so one profile's limit is compared with
the whole machine's spend. Each profile on a machine carries the same two figures. The value is
Claude Code's own estimate from a bundled price table and no invoice. `scripts/cost-guard.py`
holds the arithmetic for `run.sh`, the Rust `run` and both doctors. Deterministic verbs (`maintainer`,
`maintainer-merge`, the merge window) never call it and keep working over a limit. Only the
claude backend writes usage records and takes a cap: `codex`, `cursor` and `opencode` run
without either, and the doctor warns when a profile uses one.
