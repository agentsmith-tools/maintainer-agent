//! The gate itself: `receipt`, `merge`, `update` and `show`, written against the ports of this
//! crate, in the order of `bin/maintainer-merge` (`cmd_receipt` 395, `cmd_merge` 1747,
//! `cmd_update` 2119, `cmd_show` 1656). No process, no file and no clock is reached except
//! through a port, so every refusal is reachable from a unit test with a fake.
//!
//! A merge is only reachable through the typestate: `Pr<Unverified>` becomes `Pr<Receipted>`
//! through [`Pr::replay`] (a signed receipt for that pull request), becomes `Pr<Mergeable>`
//! through [`Pr::cleared`] (every witness of one pull request and one head), and
//! [`Merger::merge`] takes nothing else.

use crate::own::{
    BaseRules, Classic, HeadBranch, Pushers, Rules, Unparsed, Verdict, changes_requested_at, judge,
};
use crate::{
    Account, Action, Approved, Bypass, Bypassers, CheckBoard, ClaimsClear, Command, CommitId,
    Conditions, Confirmed, DenyGlob, DiffFailure, Exit, FilesRead, Fresh, GateDecision, GateGit,
    GhFailure, GhPort, HeadArg, Helper, HoldersFailure, IdentityPort, IssueNumber, Landing,
    LeaseFree, LockError, LockKind, LockPort, MergeState, Merger, OwnRefusal, Posting, Pr,
    ProductionDiff, Progress, QueueSettings, Readiness, Receipted, Route, Say, StateClear,
    UpdateRefusal, WindowOpen, check_files, pull_head, pull_head_and_changed, split_globs,
};
use mx_core::{Fact, NonEmpty};
use mx_ports::{Clock, Fs};
use mx_receipt::{
    Key, Kind, ListEntry, Receipt, ReceiptError, Signed, Stamp, Stored, receipt_path,
};
use mx_suite::{ProdGlobs, SuiteHost, SuiteSelector};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The refusal of `receipt` in an unattended run (bash 404).
pub const UNATTENDED_ASSERT: &str = "an unattended run may not assert a receipt.\n  Only `maintainer-merge verify` earns one, because only it observes the\n  mutation. If this pull request cannot be mutation-proven, say so in the report\n  and leave the merge to a human.";

/// What `verify` and the check of a partial receipt say while this build has no suite host.
pub const NO_SUITE_HOST: &str = "this build of the Rust gate has no suite host or sandbox yet, so it cannot verify a pull request or check which suites a partial receipt covers. Nothing was changed.";

/// Directories the gate makes and removes (`mkdir -p`, the EXIT trap's `rm -rf`).
pub trait Dirs {
    /// `mkdir -p`.
    fn make_dir(&self, path: &Path) -> Result<(), String>;
    /// `rm -rf`, status ignored.
    fn remove_tree(&self, path: &Path);
}

/// What `recorded_at` and `recorded_by` of a new receipt say.
pub trait StampSource {
    /// The moment and the user, as `datetime.now().astimezone().isoformat()` and
    /// `getpass.getuser()` write them.
    fn stamp(&self) -> Stamp;
}

/// `container_runtime`: podman if it is on the search path, docker otherwise.
pub trait RuntimeProbe {
    /// `None` when neither is installed.
    fn runtime(&self) -> Option<mx_suite::Runtime>;
}

/// The profile values and the environment the gate reads, resolved once by the caller.
#[derive(Debug, Clone)]
pub struct GateConfig {
    /// `MAINTAINER_SLUG`.
    pub slug: String,
    /// `MAINTAINER_REPO`.
    pub repo: PathBuf,
    /// `MAINTAINER_STATE`.
    pub state: PathBuf,
    /// `MAINTAINER_ACCOUNT`.
    pub account: Account,
    /// `MAINTAINER_POST`: only the exact word `off` rehearses (decision P30-6).
    pub posting: Posting,
    /// `PROD_GLOBS`, or `None` when the profile declares none.
    pub prod_globs: Option<ProdGlobs>,
    /// `CLAIM_LABEL`, empty when the project uses none.
    pub claim_label: String,
    /// `MAINTAINER_RECEIPT_KEY`.
    pub receipt_key: PathBuf,
    /// `MAINTAINER_IN_RUN` is set and non-empty.
    pub in_run: bool,
    /// Makes the temporary refs of this run its own, so two runs never share one.
    pub run_id: u32,
    /// True when the ports hold a suite host and a sandbox. False refuses `verify`, `verify-part`
    /// and a partial receipt with `NO_SUITE_HOST`; the program always sets it, a test turns it off.
    pub has_suite_host: bool,
    /// `UPDATE_READBACK_READS`.
    pub readback_reads: Option<String>,
    /// `UPDATE_READBACK_WAIT`.
    pub readback_wait: Option<String>,
    /// `MERGE_QUEUE_POLL_SECONDS`: seconds between the reads of a pull request in a merge queue.
    pub queue_poll: Option<String>,
    /// `MERGE_QUEUE_WAIT_SECONDS`: seconds `merge` waits for a queued pull request to read MERGED.
    pub queue_wait: Option<String>,
    /// `APPROVE_RUNS`: `1` lets `approve-runs` approve a fork's held runs, `0` refuses (exit 3), and
    /// nothing else is a value (exit 64). `None` is a profile that did not load `lib/defaults.env`.
    pub approve_runs: Option<String>,
    /// `APPROVE_RUNS_DENY_GLOBS`: the paths `approve-runs` refuses, separated by commas or white space.
    pub approve_deny_globs: Option<String>,
    /// `RESERVED_PATHS`: the paths the maintainer keeps, which path B never merges with `--admin`,
    /// separated by commas or white space. `None` and a list that names nothing both refuse.
    pub reserved_paths: Option<String>,
}

impl GateConfig {
    /// `$STATE/receipts`.
    #[must_use]
    pub fn receipts(&self) -> PathBuf {
        self.state.join("receipts")
    }

    /// `$STATE/verify-work`.
    #[must_use]
    pub fn verify_work(&self) -> PathBuf {
        self.state.join("verify-work")
    }
}

/// Every port the gate reads and writes through.
pub struct Ports<'a> {
    /// The GitHub reads and writes.
    pub gh: &'a dyn GhPort,
    /// The repository checkout.
    pub git: &'a dyn GateGit,
    /// `maintainer lease check` and `maintainer holders`.
    pub helper: &'a dyn Helper,
    /// `gh auth switch` and `gh api user`.
    pub identity: &'a dyn IdentityPort,
    /// The per-pull-request locks.
    pub locks: &'a dyn LockPort,
    /// Receipts and the key.
    pub fs: &'a dyn Fs,
    /// `mkdir -p` and the scratch cleanup.
    pub dirs: &'a dyn Dirs,
    /// The progress lines of standard output.
    pub say: &'a dyn Say,
    /// The sleep between read-backs of `update` and between the reads of a queued pull request.
    pub clock: &'a dyn Clock,
    /// `recorded_at` and `recorded_by`.
    pub stamps: &'a dyn StampSource,
    /// `suites_cover_production` and `pick_suite`.
    pub selector: &'a dyn SuiteSelector,
    /// Loading a suite.
    pub suites: &'a dyn SuiteHost,
    /// Extraction, mutation and the container.
    pub sandbox: &'a dyn mx_sandbox::Sandbox,
    /// Puts the gate's executable into the tree before each container run.
    pub stage: &'a dyn crate::GateStage,
    /// The container runtime on this machine.
    pub runtime: &'a dyn RuntimeProbe,
    /// The verify limits and timeouts of the profile (`VERIFY_TIMEOUT` and friends).
    pub verify: &'a crate::verify_run::VerifySettings,
}

/// The gate: a configuration and the ports it uses.
pub struct Gate<'a> {
    pub(crate) cfg: &'a GateConfig,
    pub(crate) p: Ports<'a>,
}

/// What a refusal ends with: a die line and an exit code.
pub(crate) type R<T> = Result<T, Exit>;

pub(crate) fn die(message: &str) -> Exit {
    Exit::die(1, message)
}

fn lists(names: &[String], who: &str) -> bool {
    names.iter().any(|name| name.eq_ignore_ascii_case(who))
}

fn first_8(text: &str) -> String {
    text.chars().take(8).collect()
}

/// The merge window this call took, and gives back when it is dropped: bash `WINDOW_TOOK` and the
/// EXIT trap that reads it. Every refusal after the take is a `?` or a `return Err`, and a drop is
/// the one place that runs on all of them.
///
/// A window the actor already held, from an earlier `update`, is not this call's to give back, so
/// the guard of such a call does nothing when it drops. [`WindowGuard::keep`] ends a guard that
/// took a window and must leave it (an `update` that landed), and [`WindowGuard::give_back`] gives
/// the window back whoever took it (a `merge` that landed).
struct WindowGuard<'a> {
    helper: &'a dyn Helper,
    say: &'a dyn Say,
    took: bool,
    /// The same fact for a signal, which runs no destructor (see [`crate::trap`]). It is settled after
    /// the release call returns, so a signal that arrives during the call still gives the window back.
    held: Option<crate::trap::WindowHeld>,
}

impl WindowGuard<'_> {
    /// `update` landed: the actor keeps the window, and `merge` is what gives it back.
    fn keep(mut self) {
        self.took = false;
        self.settle();
    }

    /// bash `window_release` after the merge: the window has done its job.
    fn give_back(mut self) {
        self.took = false;
        self.release();
        self.settle();
    }

    fn settle(&mut self) {
        if let Some(held) = self.held.as_mut() {
            held.settle();
        }
    }

    /// `maintainer lease release --window`. A failure is said and carried on from: the pull request
    /// it was for has been dealt with, and the window expires on its own.
    fn release(&self) {
        if let Err(failed) = self.helper.window_release() {
            self.say.say(&Progress::WindowNotGivenBack { output: failed.output });
        }
    }
}

impl Drop for WindowGuard<'_> {
    fn drop(&mut self) {
        if self.took {
            self.release();
        }
        self.settle();
    }
}

/// What a successful command leaves on standard output besides its progress lines.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Printed {
    /// Raw bytes for standard output (`show`).
    pub stdout: Vec<u8>,
    /// Text for standard error that is not a refusal (the notes of `pick_suite`).
    pub stderr: String,
}

impl<'a> Gate<'a> {
    /// A gate over `cfg` and `ports`.
    #[must_use]
    pub fn new(cfg: &'a GateConfig, ports: Ports<'a>) -> Self {
        Self { cfg, p: ports }
    }

    /// Runs a parsed command. `Ok` is exit status 0.
    pub fn run(&self, command: Command) -> R<Printed> {
        match command {
            Command::Receipt { pr, sha, proof } => {
                self.receipt(&pr, &sha, &proof).map(|()| Printed::default())
            }
            Command::Verify { part, pr, sha, filter, mutation, suite } => {
                self.verify(part, &pr, &sha, &filter, &mutation, suite.as_ref())
            }
            Command::Merge { pr } => self.merge(&pr).map(|()| Printed::default()),
            Command::Update { pr } => self.update(&pr).map(|()| Printed::default()),
            Command::ApproveRuns { pr, sha } => {
                self.approve_runs(&pr, &sha).map(|()| Printed::default())
            }
            Command::Show { pr } => self.show(pr.as_ref()),
            Command::VerifyDeps { .. } => {
                Err(die("verify-deps runs through crate::deps::run, wired in app::run"))
            }
            Command::VerifyWorkflows { .. } => Err(die(
                "verify-workflows runs through Gate::verify_workflows with a net, wired in app::run",
            )),
        }
    }

    // ----- shared checks ---------------------------------------------------------------

    /// `lease_gate`.
    pub(crate) fn lease_gate(&self, pr: &crate::PrNumber, action: Action) -> R<LeaseFree> {
        LeaseFree::from_answer(pr, action, self.p.helper.lease_check(pr))
            .map_err(|d| Exit::from(&d))
    }

    /// bash `window_gate`: the merge window. `update` asks for it once every condition holds;
    /// `merge` asks before its last two reads. At `POST=off` it only checks, so a rehearsal
    /// refuses what a live call would refuse and takes nothing.
    /// Live it takes the window in one call, with the note `update #N` or `merge #N`.
    fn window_gate(&self, pr: &crate::PrNumber, action: Action) -> R<WindowGuard<'a>> {
        let open = if self.cfg.posting == Posting::Off {
            WindowOpen::from_check(pr, action, self.p.helper.window_check())
        } else {
            WindowOpen::from_take(pr, action, self.p.helper.window_take(&format!("{action} #{pr}")))
        }
        .map_err(|d| Exit::from(&d))?;
        let took = open.took();
        let held = took.then(crate::trap::WindowHeld::new);
        Ok(WindowGuard { helper: self.p.helper, say: self.p.say, took, held })
    }

    /// bash `queue_detect`: how the base branch of `pr` takes a merge. It fails closed. A base
    /// branch or a list of rules that could not be read is neither "queue" nor "no queue", and
    /// calling it "no queue" would run the `gh pr merge` of a branch that needs one, so it
    /// refuses. An empty list from a read that worked is a branch with no rules: no queue.
    fn landing(&self, pr: &crate::PrNumber, action: Action) -> R<Landing> {
        let base =
            self.p.gh.base_ref(pr).ok().filter(|base| !base.is_empty()).ok_or_else(|| {
                Exit::from(&GateDecision::QueueBaseUnreadable { pr: pr.clone(), action })
            })?;
        let types = self.p.gh.branch_rule_types(&base).map_err(|failure| {
            Exit::from(&GateDecision::QueueRulesUnreadable {
                pr: pr.clone(),
                base: base.clone(),
                action,
                output: failure.output,
            })
        })?;
        Ok(Landing::from_rules(&types))
    }

    /// bash `queue_settings`: the two settings of the wait, read before anything is enqueued.
    fn queue_settings(&self, pr: &crate::PrNumber) -> R<QueueSettings> {
        QueueSettings::parse(self.cfg.queue_poll.as_deref(), self.cfg.queue_wait.as_deref())
            .map_err(|bad| {
                if let Some(minimum) = bad.minimum {
                    Exit::from(&GateDecision::QueueSettingBelowMinimum {
                        pr: pr.clone(),
                        name: bad.name.to_string(),
                        value: bad.value,
                        minimum,
                    })
                } else {
                    Exit::from(&GateDecision::QueueSettingInvalid {
                        pr: pr.clone(),
                        name: bad.name.to_string(),
                        value: bad.value,
                    })
                }
            })
    }

    /// bash `queue_wait`: reads `pr` every poll interval until it says MERGED, for at most the
    /// wait by the clock. `Ok` only for MERGED. CLOSED ends it at once, and a read that failed, an
    /// empty one and any other state are "not yet", never MERGED. Whatever ends it, the caller
    /// returns with the receipt kept, and the window guard gives back a window this call took.
    fn queue_wait(&self, pr: &crate::PrNumber, settings: &QueueSettings) -> R<()> {
        let started = self.p.clock.now_unix();
        loop {
            let state = self.p.gh.pr_state(pr).unwrap_or_default();
            match state.as_str() {
                "MERGED" => return Ok(()),
                "CLOSED" => {
                    return Err(Exit::from(&GateDecision::QueueClosed { pr: pr.clone() }));
                }
                _ => {}
            }
            if self.p.clock.now_unix().saturating_sub(started) >= settings.wait_seconds() {
                return Err(Exit::from(&GateDecision::QueueNotMerged {
                    pr: pr.clone(),
                    seen: if state.is_empty() { "unread".to_string() } else { state },
                    wait: settings.wait_text().to_string(),
                }));
            }
            self.p.clock.sleep(Duration::from_secs(settings.poll_seconds()));
        }
    }

    /// `require_prod_globs`.
    pub(crate) fn prod_globs(&self) -> R<&ProdGlobs> {
        self.cfg.prod_globs.as_ref().ok_or_else(|| Exit::from(&GateDecision::NoProdGlobs))
    }

    /// `identity`.
    pub(crate) fn identity(&self, pr: &crate::PrNumber) -> R<Confirmed> {
        let who = self.p.identity.who_am_i(&self.cfg.account);
        Confirmed::check(pr, who, &self.cfg.account).map_err(|d| Exit::from(&d))
    }

    /// The receipt key, or the refusal `receipt_sign` dies with.
    pub(crate) fn key(&self) -> Result<Key, Exit> {
        match self.p.fs.read(&self.cfg.receipt_key) {
            Fact::Known(bytes) => Key::from_file_bytes(&bytes).map_err(|e| die(&e.to_string())),
            Fact::Absent | Fact::Unreadable(_) => {
                Err(Exit::from(&GateDecision::NoReceiptKey { path: self.cfg.receipt_key.clone() }))
            }
        }
    }

    fn mkdir_receipts(&self) {
        // `mkdir -p "$RECEIPTS"`: the bash ignores a failure here, and the open that follows
        // reports it.
        drop(self.p.dirs.make_dir(&self.cfg.receipts()));
    }

    /// `receipt_check`: is there a signed receipt for the pull request, earned for it, of a
    /// kind this caller may spend?
    pub(crate) fn receipt_check(&self, pr: &crate::PrNumber) -> R<Pr<Receipted>> {
        let path = receipt_path(&self.cfg.receipts(), pr.as_arg());
        let Fact::Known(bytes) = self.p.fs.read(&path) else {
            return Err(Exit::from(&GateDecision::NoReceipt { pr: pr.clone() }));
        };
        let stored = Stored::parse(&bytes)
            .map_err(|_| Exit::from(&GateDecision::ReceiptNotJson { pr: pr.clone() }))?;
        if stored.field_text("signature", "").is_empty() {
            return Err(Exit::from(&GateDecision::ReceiptUnsigned { pr: pr.clone() }));
        }
        let key = match self.key() {
            Ok(key) => key,
            Err(mut exit) => {
                // `receipt_sign` dies inside a command substitution, so its line is printed
                // and the caller then reports the receipt as unreadable (decision P3B-1).
                let tail = Exit::from(&GateDecision::ReceiptNotJson { pr: pr.clone() });
                exit.stderr.push_str(&tail.stderr);
                return Err(exit);
            }
        };
        let receipt = stored.check(&key, pr.as_arg(), self.cfg.in_run).map_err(|error| {
            let decision = match error {
                ReceiptError::Unsigned => GateDecision::ReceiptUnsigned { pr: pr.clone() },
                ReceiptError::SignatureMismatch => {
                    GateDecision::ReceiptSignatureMismatch { pr: pr.clone() }
                }
                ReceiptError::WrongPullRequest { found, .. } => {
                    GateDecision::ReceiptForOtherPr { path: path.clone(), found, pr: pr.clone() }
                }
                ReceiptError::KindNotSpendable { kind } => {
                    GateDecision::ReceiptNotObserved { pr: pr.clone(), kind }
                }
                // A signed receipt of a shape the gate cannot read (decision P3B-2): the bash
                // would read each field on its own and carry on.
                _ => GateDecision::ReceiptNotJson { pr: pr.clone() },
            };
            Exit::from(&decision)
        })?;
        match receipt.body().kind {
            Kind::Observed => {}
            Kind::Dependency => self.p.say.say(&Progress::DependencyReceiptNotice),
            Kind::Workflow => self.p.say.say(&Progress::WorkflowReceiptNotice),
            Kind::Asserted | Kind::Other(_) => self.p.say.say(&Progress::AssertedReceiptNotice),
        }
        Pr::open(pr.clone()).replay(receipt, &path).map_err(|d| Exit::from(&d))
    }

    /// `receipt_covers`: does what the receipt was earned by reach every production path?
    pub(crate) fn receipt_covers(&self, pr: &crate::PrNumber, receipt: &Receipt<Signed>) -> R<()> {
        // Only a receipt proved in parts is asked (the bash reads `partial`, default false).
        if !receipt.is_partial() {
            return Ok(());
        }
        if !self.cfg.has_suite_host {
            return Err(die(NO_SUITE_HOST));
        }
        let globs = self.prod_globs()?;
        let files =
            self.p.gh.changed_files(pr).map_err(|_| {
                Exit::from(&GateDecision::ChangedFilesUnreadable { pr: pr.clone() })
            })?;
        let changed = NonEmpty::from_vec(files)
            .map_err(|_| Exit::from(&GateDecision::ChangedFilesEmpty { pr: pr.clone() }))?;
        let suites = receipt.suites();
        self.p.selector.suites_cover_production(globs, &suites, &changed).map_err(|failure| {
            let mut exit = Exit::from(&GateDecision::ReceiptDoesNotCover {
                pr: pr.clone(),
                suites,
                verified_head: receipt.head().to_string(),
            });
            exit.stderr.insert_str(0, &failure.stderr_lines());
            exit
        })
    }

    /// `receipt_fresh`: has production code moved between the verified head and `head`?
    pub(crate) fn receipt_fresh(
        &self,
        pr: &crate::PrNumber,
        head: &CommitId,
        verified_head: &str,
    ) -> R<Fresh> {
        let globs = self.prod_globs()?;
        let repo = self.cfg.repo.as_path();
        let branch = format!("mm-{pr}-{}", self.cfg.run_id);
        self.p
            .git
            .fetch_ref(repo, &format!("refs/pull/{pr}/head:{branch}"))
            .map_err(|_| Exit::from(&GateDecision::CannotFetch { pr: pr.clone() }))?;
        // The ref may have moved since `head` was read (a push, or another fetch). The freshness
        // check must be about the commit the merge is pinned to, so the ref is resolved to an
        // object id and everything below names that commit, never the ref (decision P3B-11).
        let fetched = self.p.git.rev_parse(repo, &branch);
        if fetched.as_deref().map(str::trim) != Ok(head.as_str()) {
            self.p.git.delete_branch(repo, &branch);
            let found = fetched.unwrap_or_else(|e| format!("unreadable ({e})"));
            return Err(die(&format!(
                "the head of #{pr} moved while I was reading it: GitHub said {head}, the fetch holds {found}.\n  Nothing was checked against a commit I did not read. Run it again."
            )));
        }
        let (how, diff): (Option<&'static str>, Result<String, DiffFailure>) =
            if head.as_str() == verified_head {
                (None, Ok(String::new()))
            } else {
                self.p.git.fetch_main(repo);
                let base = self.p.git.merge_base(repo, head.as_str(), "origin/main");
                let merged = base
                    .as_deref()
                    .filter(|base| !self.p.git.is_ancestor(repo, verified_head, base))
                    .and_then(|base| self.p.git.merge_tree(repo, base, verified_head));
                match merged {
                    Some(tree) => (
                        Some("the tree is the clean merge of the verified head with main"),
                        self.p.git.diff_names(repo, &tree, head.as_str(), globs.pathspecs()),
                    ),
                    None => (
                        Some("no production diff"),
                        self.p.git.diff_names(
                            repo,
                            &format!("{verified_head}..{head}"),
                            "",
                            globs.pathspecs(),
                        ),
                    ),
                }
            };
        let outcome = ProductionDiff::from_git(pr, verified_head, diff)
            .and_then(|diff| Fresh::from_diff(&diff, head));
        self.p.git.delete_branch(repo, &branch);
        let fresh = outcome.map_err(|d| Exit::from(&d))?;
        if let Some(how) = how {
            self.p.say.say(&Progress::HeadMoved {
                verified_head: verified_head.to_string(),
                head_8: head.short().to_string(),
                how: how.to_string(),
            });
        }
        Ok(fresh)
    }

    // ----- receipt ------------------------------------------------------------------------

    /// `cmd_receipt`: records an asserted receipt.
    pub fn receipt(&self, pr: &crate::PrNumber, sha: &HeadArg, proof: &str) -> R<()> {
        if self.cfg.in_run {
            return Err(die(UNATTENDED_ASSERT));
        }
        self.mkdir_receipts();
        let receipt =
            Receipt::asserted(pr.value(), sha.as_str(), proof, &self.p.stamps.stamp(), false)
                .map_err(|e| die(&e.to_string()))?;
        let key = self.key()?;
        let signed = receipt.sign(&key);
        mx_receipt::write(self.p.fs, &receipt_path(&self.cfg.receipts(), pr.as_arg()), &signed)
            .map_err(|_| {
                die(&format!("could not record the receipt (is '{pr}' a pull request number?)"))
            })?;
        self.p.say.say(&Progress::AssertedReceiptRecorded {
            pr: pr.clone(),
            sha: sha.as_str().to_string(),
        });
        Ok(())
    }

    // ----- show -----------------------------------------------------------------------------

    /// `cmd_show`. The number was validated by [`crate::PrNumber`] (F2).
    pub fn show(&self, pr: Option<&crate::PrNumber>) -> R<Printed> {
        self.mkdir_receipts();
        let dir = self.cfg.receipts();
        if let Some(pr) = pr {
            let bytes = crate::show_receipt(self.p.fs, &dir, pr).map_err(|_| {
                Exit::from(&crate::VerifyRefusal::NoReceiptToShow { arg1: pr.as_arg().to_string() })
            })?;
            return Ok(Printed { stdout: bytes, stderr: String::new() });
        }
        let entries = mx_receipt::show_list(self.p.fs, &dir)
            .map_err(|e| die(&format!("cannot list {}: {e}", dir.display())))?;
        if entries.is_empty() {
            self.p.say.say(&Progress::NoReceiptsRecorded);
            return Ok(Printed::default());
        }
        let mut out = String::new();
        for entry in entries {
            match entry {
                ListEntry::Line(line) => out.push_str(&line),
                // The bash prints `  <pr>: ` and python's traceback goes to stderr (P3B-3).
                ListEntry::Unreadable { file, .. } => {
                    out.push_str("  ");
                    out.push_str(file.strip_suffix(".json").unwrap_or(&file));
                    out.push_str(": ");
                }
            }
            out.push('\n');
        }
        Ok(Printed { stdout: out.into_bytes(), stderr: String::new() })
    }

    // ----- a pull request of the gate account's own (issue 331) --------------------------------

    /// bash `own_ready`: not a draft, and labelled [`crate::OWN_PR_LABEL`]. `approval_route` asks
    /// it, and `merge` asks it again just before the merge window, so a label taken off while the
    /// checks were read stops the merge.
    fn own_ready(&self, pr: &crate::PrNumber, action: Action) -> R<()> {
        let refusal = match self.p.gh.own_facts(pr).ok().as_deref().and_then(Readiness::parse) {
            Some(Readiness::Ready) => return Ok(()),
            Some(Readiness::Draft) => OwnRefusal::Draft { action, pr: pr.clone() },
            Some(Readiness::Unlabelled) => OwnRefusal::Unlabelled { action, pr: pr.clone() },
            None => OwnRefusal::ReadinessUnreadable { action, pr: pr.clone() },
        };
        Err(Exit::from(&refusal))
    }

    /// bash `base_requirement`: what the base branch of `pr` requires, read live, by its classic
    /// protection and by every rule GitHub applies to it.
    fn base_requirement(&self, pr: &crate::PrNumber, action: Action) -> R<BaseRules> {
        let refuse = |r: OwnRefusal| Exit::from(&r);
        let base = self
            .p
            .gh
            .base_ref(pr)
            .ok()
            .filter(|base| !base.is_empty())
            .ok_or_else(|| refuse(OwnRefusal::BaseUnreadable { action, pr: pr.clone() }))?;
        let classic = Classic::read(self.p.gh.branch_protection(&base)).map_err(|output| {
            refuse(OwnRefusal::ProtectionUnreadable {
                action,
                pr: pr.clone(),
                base: base.clone(),
                output,
            })
        })?;
        let rules = match self.p.gh.all_rules(&base) {
            Ok(text) => Rules::parse(&text).ok_or(text),
            Err(failure) => Err(failure.output),
        }
        .map_err(|output| {
            refuse(OwnRefusal::RulesUnreadable {
                action,
                pr: pr.clone(),
                base: base.clone(),
                output,
            })
        })?;
        Ok(BaseRules { base, classic, rules })
    }

    /// bash `reserved_clear`: path B merges with `--admin`, so nobody reviews what it merges. The
    /// paths the profile reserves (`RESERVED_PATHS`) are never merged that way: a pull request that
    /// changes or renames one waits for the maintainer. The changed files are read in full from
    /// GitHub, as `approve-runs` reads them, and the head they describe must be the head being
    /// merged. A profile that names no path refuses.
    fn reserved_clear(
        &self,
        pr: &crate::PrNumber,
        action: Action,
        head: &CommitId,
        base: &str,
        required: u64,
    ) -> R<()> {
        let refuse = |r: OwnRefusal| Exit::from(&r);
        let globs: Vec<DenyGlob> = self
            .cfg
            .reserved_paths
            .as_deref()
            .map(split_globs)
            .unwrap_or_default()
            .iter()
            .map(|glob| DenyGlob::new(glob))
            .collect();
        if globs.is_empty() {
            return Err(refuse(OwnRefusal::ReservedUnset {
                action,
                pr: pr.clone(),
                required,
                base: base.to_string(),
            }));
        }
        let unreadable = || refuse(OwnRefusal::ReservedFactsUnreadable { action, pr: pr.clone() });
        let moved = |seen: &str| {
            refuse(OwnRefusal::ReservedHeadMoved {
                action,
                pr: pr.clone(),
                head_8: first_8(head.as_str()),
                seen_8: first_8(seen),
            })
        };
        let (seen, changed) = self
            .p
            .gh
            .approve_pull(pr)
            .ok()
            .and_then(|text| pull_head_and_changed(&text))
            .ok_or_else(unreadable)?;
        if seen != head.as_str() {
            return Err(moved(&seen));
        }
        let files_unreadable =
            || refuse(OwnRefusal::ReservedFilesUnreadable { action, pr: pr.clone() });
        // GitHub also says 0 while it has not computed the diff yet: that is no diff to read.
        if changed == 0 {
            return Err(files_unreadable());
        }
        let read = match self.p.gh.approve_files(pr) {
            Ok(text) => check_files(&text, changed, &globs),
            Err(_) => FilesRead::Unreadable,
        };
        match read {
            FilesRead::Clean { .. } => {}
            FilesRead::Denied { renames, path, glob, all } => {
                return Err(refuse(OwnRefusal::ReservedPath {
                    action,
                    pr: pr.clone(),
                    what: if renames {
                        format!("renames {path} away")
                    } else {
                        format!("changes {path}")
                    },
                    glob,
                    more: if all > 1 {
                        format!(" (reserved paths in all: {all})")
                    } else {
                        String::new()
                    },
                }));
            }
            FilesRead::Duplicate { name } => {
                return Err(refuse(OwnRefusal::ReservedFilesRepeated {
                    action,
                    pr: pr.clone(),
                    name,
                }));
            }
            FilesRead::Incomplete { got, want } => {
                return Err(refuse(OwnRefusal::ReservedFilesIncomplete {
                    action,
                    pr: pr.clone(),
                    got,
                    want,
                }));
            }
            FilesRead::Unreadable => return Err(files_unreadable()),
        }
        // A push that landed while the files were read would make them describe another head.
        let again = self
            .p
            .gh
            .approve_pull(pr)
            .ok()
            .and_then(|text| pull_head(&text))
            .ok_or_else(unreadable)?;
        if again != head.as_str() {
            return Err(moved(&again));
        }
        Ok(())
    }

    /// bash `approval_route`: how the approval requirement of `pr` at `head` is met. `Ok(None)` is
    /// "no route applies" (a decision of `CHANGES_REQUESTED`, `REVIEW_REQUIRED` on somebody else's
    /// pull request, or an empty one where the base requires a review), and the caller refuses in
    /// the words it always used. `author` is the login the caller read already (`update`); `merge`
    /// passes `None` and it is read here. The gate account is the login `gh api user` printed.
    #[allow(clippy::too_many_lines, reason = "one function per bash function, in its order")]
    fn approval_route(
        &self,
        pr: &crate::PrNumber,
        action: Action,
        decision: &str,
        head: &CommitId,
        author: Option<&str>,
        identity: &Confirmed,
    ) -> R<Option<Approved>> {
        if !matches!(decision, "APPROVED" | "" | "REVIEW_REQUIRED") {
            return Ok(None);
        }
        let author = match author {
            Some(login) => login.to_string(),
            None => self.p.gh.author(pr).unwrap_or_default(),
        };
        let refuse = |r: OwnRefusal| Exit::from(&r);
        let pr_ = || pr.clone();
        let head_8 = head.short().to_string();
        let account = self.cfg.account.as_str().to_string();

        // Somebody else's, or an author that could not be read: the review route. Only the gate
        // account's approval at the head lets it through, and GitHub never lets an account approve
        // its own pull request, so an author read wrong cannot carry one of its own through here.
        // The login compared is the one `gh api user` gave, in any case, as GitHub compares logins.
        if author.is_empty() || author.to_lowercase() != identity.login().to_lowercase() {
            if decision == "REVIEW_REQUIRED" {
                return Ok(None);
            }
            // A base that requires a review has GitHub's own answer, APPROVED. On one that
            // requires none, reviewDecision stays empty whoever approved, so an empty one is read
            // against the base. APPROVED needs the approval at the head below whatever the base
            // requires, and reads nothing more.
            if decision != "APPROVED" && self.base_requirement(pr, action)?.required() > 0 {
                return Ok(None);
            }
            match self.approved_by_me(pr, head.as_str()) {
                Ok(true) => {}
                Ok(false) => {
                    return Err(Exit::from(&UpdateRefusal::NoStandingApproval {
                        account,
                        pr: pr_(),
                        head_8,
                    }));
                }
                Err(_) => {
                    return Err(Exit::from(&UpdateRefusal::ReviewsUnreadable {
                        pr: pr_(),
                        account,
                        head_8,
                    }));
                }
            }
            // Where reviewDecision is empty, GitHub has not weighed the reviews, so a change
            // request at the head would otherwise go unseen. APPROVED is GitHub's answer that
            // none stands.
            if decision.is_empty() {
                match self
                    .p
                    .gh
                    .reviews(pr)
                    .map(|reviews| changes_requested_at(&reviews, head.as_str()))
                {
                    Ok(0) => {}
                    Ok(_) => {
                        return Err(refuse(OwnRefusal::ReviewChangesRequested {
                            action,
                            pr: pr_(),
                            head_8,
                        }));
                    }
                    Err(_) => {
                        return Err(refuse(OwnRefusal::ReviewsUnreadable {
                            action,
                            pr: pr_(),
                            head_8,
                        }));
                    }
                }
            }
            return Ok(Some(Approved::routed(pr, Route::Review)));
        }

        self.own_ready(pr, action)?;

        // A review at the head that asks for changes is somebody saying no.
        match self.p.gh.reviews(pr).map(|reviews| changes_requested_at(&reviews, head.as_str())) {
            Ok(0) => {}
            Ok(_) => {
                return Err(refuse(OwnRefusal::ChangesRequested { action, pr: pr_(), head_8 }));
            }
            Err(_) => {
                return Err(refuse(OwnRefusal::ReviewsUnreadable { action, pr: pr_(), head_8 }));
            }
        }

        // Every push to its branch must be the gate account's. The author and committer of a commit
        // are text anyone can write; the actor GitHub lists for a push is the account it
        // authenticated. A branch in a fork has no activity here, so it is nobody's to vouch for.
        let branch = match self.p.gh.head_branch(pr).ok().as_deref().and_then(HeadBranch::parse) {
            Some(HeadBranch::Here(branch)) => branch,
            Some(HeadBranch::Elsewhere) => {
                return Err(refuse(OwnRefusal::BranchElsewhere { action, pr: pr_() }));
            }
            None => return Err(refuse(OwnRefusal::HeadBranchUnreadable { action, pr: pr_() })),
        };
        let pushers = self
            .p
            .gh
            .branch_activity(&branch)
            .ok()
            .and_then(|text| Pushers::parse(&text, identity.login(), head.as_str()));
        match pushers {
            Some(Pushers::Own) => {}
            Some(Pushers::Foreign { actor, kind, after_8 }) => {
                return Err(refuse(OwnRefusal::ForeignPush {
                    action,
                    pr: pr_(),
                    actor,
                    kind,
                    after_8,
                    account,
                }));
            }
            None => {
                return Err(refuse(OwnRefusal::PushesUnreadable { action, pr: pr_(), head_8 }));
            }
        }

        let rules = self.base_requirement(pr, action)?;
        let required = rules.required();
        if required == 0 {
            return Ok(Some(Approved::routed(pr, Route::NoneRequired { base: rules.base })));
        }

        // Path B. --admin skips every rule an admin may bypass, not only the review count, so a
        // base with one of those besides the count needs the maintainer. The required checks are
        // the exception: `merge` compares them with the head itself.
        if let Some(skip) = rules.skip() {
            return Err(refuse(OwnRefusal::SkippedRule {
                action,
                pr: pr_(),
                name: skip.name,
                found_in: skip.found_in,
                base: rules.base,
            }));
        }
        self.reserved_clear(pr, action, head, &rules.base, required)?;
        // The account must be an admin, and each source that asks for reviews must exempt it: one
        // source's exemption does not lift another's.
        let slug = self.cfg.slug.clone();
        let base = rules.base.clone();
        let classic = rules.classic.count;
        match self.p.gh.repo_admin().as_deref() {
            Ok("true") => {}
            Ok("false") => {
                return Err(refuse(OwnRefusal::NotAdmin {
                    action,
                    pr: pr_(),
                    base,
                    required,
                    classic,
                    rules: rules.rules_count(),
                    account,
                    slug,
                }));
            }
            _ => {
                return Err(refuse(OwnRefusal::AdminUnreadable {
                    action,
                    pr: pr_(),
                    account,
                    slug,
                    required,
                    base,
                }));
            }
        }
        if classic > 0 {
            match rules.classic.enforce {
                Some(false) => {}
                Some(true) => {
                    return Err(refuse(OwnRefusal::AdminsEnforced {
                        action,
                        pr: pr_(),
                        base,
                        classic,
                    }));
                }
                None => {
                    return Err(refuse(OwnRefusal::EnforceUnreadable {
                        action,
                        pr: pr_(),
                        base,
                        classic,
                    }));
                }
            }
        }
        let mut user_id: Option<String> = None;
        for &(id, n) in rules.rules.pairs.iter().filter(|(_, n)| *n > 0) {
            let bypassers = match self.p.gh.ruleset_bypass(id) {
                Ok(text) => Bypassers::parse(&text).ok_or(text),
                Err(failure) => Err(failure.output),
            }
            .map_err(|output| {
                refuse(OwnRefusal::RulesetUnreadable {
                    action,
                    pr: pr_(),
                    id,
                    slug: slug.clone(),
                    account: account.clone(),
                    output,
                })
            })?;
            if let Bypassers::Users(users) = &bypassers {
                if !users.is_empty() {
                    if user_id.is_none() {
                        let read =
                            self.p.gh.user_id().ok().filter(|id| {
                                !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
                            });
                        user_id = Some(read.ok_or_else(|| {
                            refuse(OwnRefusal::UserIdUnreadable {
                                action,
                                pr: pr_(),
                                account: account.clone(),
                                id,
                            })
                        })?);
                    }
                    if users.iter().any(|user| Some(user) == user_id.as_ref()) {
                        continue;
                    }
                }
            } else {
                continue;
            }
            return Err(refuse(OwnRefusal::RulesetNoBypass {
                action,
                pr: pr_(),
                id,
                required: n,
                base,
                account,
            }));
        }
        let checks = rules.checks();
        Ok(Some(Approved::routed(pr, Route::AdminBypass { base, required, checks })))
    }

    /// bash `required_at_head`: path B merges with --admin, which skips the required checks along
    /// with the review, so each check the base requires is compared with what reported at `head`.
    fn required_at_head(&self, pr: &crate::PrNumber, head: &CommitId, route: &Route) -> R<()> {
        let Route::AdminBypass { base, checks, .. } = route else { return Ok(()) };
        let refuse = |r: OwnRefusal| Exit::from(&r);
        let pr_ = || pr.clone();
        let head_8 = || head.short().to_string();
        if checks.is_empty() {
            return Err(refuse(OwnRefusal::NoRequiredCheck {
                pr: pr_(),
                base: base.clone(),
                head_8: head_8(),
            }));
        }
        let runs = self.p.gh.check_runs(head).map_err(|failure| {
            refuse(OwnRefusal::CheckRunsUnreadable {
                pr: pr_(),
                head_8: head_8(),
                output: failure.output,
            })
        })?;
        let statuses = self.p.gh.commit_statuses(head).map_err(|failure| {
            refuse(OwnRefusal::StatusesUnreadable {
                pr: pr_(),
                head_8: head_8(),
                output: failure.output,
            })
        })?;
        match judge(checks, &runs, &statuses) {
            Ok(Verdict::Passed) => Ok(()),
            Ok(Verdict::Missing(name)) => {
                Err(refuse(OwnRefusal::RequiredMissing { pr: pr_(), name, head_8: head_8() }))
            }
            Ok(Verdict::Running(name)) => {
                Err(refuse(OwnRefusal::RequiredRunning { pr: pr_(), name, head_8: head_8() }))
            }
            Ok(Verdict::Failed(name, how)) => {
                Err(refuse(OwnRefusal::RequiredFailed { pr: pr_(), name, how, head_8: head_8() }))
            }
            Err(Unparsed::CheckRuns) => Err(refuse(OwnRefusal::CheckRunsUnreadable {
                pr: pr_(),
                head_8: head_8(),
                output: runs,
            })),
            Err(Unparsed::Statuses) => Err(refuse(OwnRefusal::StatusesUnreadable {
                pr: pr_(),
                head_8: head_8(),
                output: statuses,
            })),
        }
    }

    // ----- merge ------------------------------------------------------------------------------

    /// The claim checks of `cmd_merge`: a pull request may not close an issue somebody else holds.
    fn claims(&self, pr: &crate::PrNumber) -> R<(ClaimsClear, bool)> {
        let closes = self.p.gh.closing_issues(pr).map_err(|f| {
            Exit::from(&GateDecision::ClosesUnreadable { pr: pr.clone(), output: f.output })
        })?;
        let mut author = String::new();
        if !closes.is_empty() {
            author = match self.p.gh.author(pr) {
                Ok(name) if !name.is_empty() => name,
                Ok(_) => {
                    return Err(Exit::from(&GateDecision::AuthorUnreadable {
                        pr: pr.clone(),
                        output: String::new(),
                    }));
                }
                Err(f) => {
                    return Err(Exit::from(&GateDecision::AuthorUnreadable {
                        pr: pr.clone(),
                        output: f.output,
                    }));
                }
            };
        }
        for issue in &closes {
            let holders = self.p.helper.holders(*issue).map_err(|failure| {
                Exit::from(&match failure {
                    HoldersFailure::HelperMissing => {
                        GateDecision::HoldersHelperMissing { pr: pr.clone(), issue: *issue }
                    }
                    HoldersFailure::Failed { output } => {
                        GateDecision::HoldersUnreadable { pr: pr.clone(), issue: *issue, output }
                    }
                })
            })?;
            if holders.is_empty() || lists(&holders, &author) {
                continue;
            }
            return Err(Exit::from(&GateDecision::IssuePointedAtOthers {
                pr: pr.clone(),
                issue: *issue,
                holders,
                author,
            }));
        }
        if !self.cfg.claim_label.is_empty() {
            for issue in &closes {
                self.label_claim(pr, *issue, &author)?;
            }
        }
        Ok((ClaimsClear::new(pr.clone()), closes.is_empty()))
    }

    fn label_claim(&self, pr: &crate::PrNumber, issue: IssueNumber, author: &str) -> R<()> {
        let label = &self.cfg.claim_label;
        let labelled = self.p.gh.issue_has_label(issue, label).map_err(|f| {
            Exit::from(&GateDecision::LabelsUnreadable {
                pr: pr.clone(),
                issue,
                claim_label: label.clone(),
                output: f.output,
            })
        })?;
        if !labelled {
            return Ok(());
        }
        let assignees = self.p.gh.issue_assignees(issue).map_err(|f| {
            Exit::from(&GateDecision::AssigneesUnreadable {
                pr: pr.clone(),
                issue,
                output: f.output,
            })
        })?;
        if !assignees.is_empty() {
            if lists(&assignees, author) {
                return Ok(());
            }
            return Err(Exit::from(&GateDecision::ClaimedAssignedToOthers {
                pr: pr.clone(),
                issue,
                claim_label: label.clone(),
                assignees,
                author: author.to_string(),
            }));
        }
        let commenters = self.p.gh.issue_commenters(issue).map_err(|f| {
            Exit::from(&GateDecision::CommentersUnreadable {
                pr: pr.clone(),
                issue,
                output: f.output,
            })
        })?;
        let account = self.cfg.account.as_str();
        let others: Vec<String> = commenters
            .into_iter()
            .filter(|name| {
                !name.eq_ignore_ascii_case(account) && !name.eq_ignore_ascii_case(author)
            })
            .collect();
        if others.is_empty() {
            return Ok(());
        }
        Err(Exit::from(&GateDecision::ClaimedWithSecondVoice {
            pr: pr.clone(),
            issue,
            claim_label: label.clone(),
            others,
            author: author.to_string(),
        }))
    }

    /// `cmd_merge`.
    #[allow(clippy::too_many_lines, reason = "one function per bash command, in its order")]
    pub fn merge(&self, pr: &crate::PrNumber) -> R<()> {
        let lease = self.lease_gate(pr, Action::Merge)?;
        self.prod_globs()?;
        let identity = self.identity(pr)?;

        self.mkdir_receipts();
        let lock_file = LockKind::Merge.file(&self.cfg.receipts(), pr);
        let _lock = self.p.locks.try_lock(&lock_file).map_err(|error| {
            Exit::from(&match error {
                LockError::Unopenable => GateDecision::MergeLockUnopenable { pr: pr.clone() },
                LockError::Held => {
                    GateDecision::MergeLockHeld { pr: pr.clone(), lock: lock_file.clone() }
                }
            })
        })?;

        let receipted = self.receipt_check(pr)?;
        self.receipt_covers(pr, receipted.receipt())?;
        self.receipt_workflows(pr, &receipted.receipt().body().kind, Action::Merge)?;
        let verified_head = receipted.receipt().head().to_string();

        let head_text = self
            .p
            .gh
            .head(pr)
            .map_err(|_| Exit::from(&GateDecision::HeadUnreadable { pr: pr.clone() }))?;
        let head = CommitId::parse(&head_text).map_err(|_| {
            Exit::from(&GateDecision::HeadNotACommit { pr: pr.clone(), head: head_text.clone() })
        })?;
        // A failed read of the next two is an empty string in the bash, and each refuses by name.
        let state = self.p.gh.merge_state(pr).unwrap_or_default();
        let review = self.p.gh.review_decision(pr).unwrap_or_default();

        // Approved by the gate account at the head, or a pull request of its own on path A or B.
        let approved = self
            .approval_route(pr, Action::Merge, &review, &head, None, &identity)?
            .ok_or_else(|| {
                Exit::from(&GateDecision::NotApproved { pr: pr.clone(), review: review.clone() })
            })?;
        let route = approved.route().clone();
        own_receipt_at_head(&route, pr, Action::Merge, &head, &verified_head)?;
        let (claims, closes_nothing) = self.claims(pr)?;
        // On path B, BLOCKED is the missing review the admin bypass stands in for.
        // BEHIND is the one other state that can clear: under a merge queue the queue builds the
        // merge group on the tip of the base, so a branch behind it is the normal case. The rules
        // are read here (and once more below, as in bash) only for that state.
        let state_clear = match MergeState::parse(&state).clear_for(&approved) {
            Ok(clear) => clear,
            Err(GateDecision::Behind { pr: behind }) => {
                if self.landing(pr, Action::Merge)? != Landing::Queue {
                    return Err(Exit::from(&GateDecision::Behind { pr: behind }));
                }
                StateClear::behind_in_queue(behind)
            }
            Err(refused) => return Err(Exit::from(&refused)),
        };

        let checks = self.p.gh.checks(pr).unwrap_or_default();
        let board = CheckBoard::from_gh_json(pr, &checks)
            .and_then(|board| board.green(pr))
            .map_err(|d| Exit::from(&d))?;

        let fresh = self.receipt_fresh(pr, &head, &verified_head)?;

        // Does the base branch use a merge queue? Asked before the window, so a read that fails
        // refuses without holding it.
        let landing = self.landing(pr, Action::Merge)?;
        // Path B found no merge queue among the rules a moment ago. If this read finds one, the
        // rules changed in between, and --admin would merge past the queue.
        if let (Route::AdminBypass { base, .. }, Landing::Queue) = (&route, landing) {
            return Err(Exit::from(&OwnRefusal::SkippedRule {
                action: Action::Merge,
                pr: pr.clone(),
                name: "merge_queue".to_string(),
                found_in: "rules",
                base: base.clone(),
            }));
        }
        let queue = match landing {
            Landing::Queue => Some(self.queue_settings(pr)?),
            Landing::Direct => None,
        };
        // The one repository-wide lease. It is taken before the two reads below, so that they, and
        // not the wait for the lease, are what sits next to the merge.
        let window = self.window_gate(pr, Action::Merge)?;
        // The opt-in, read again: a label taken off since the first read stops the merge.
        if route.is_own() {
            self.own_ready(pr, Action::Merge)?;
        }
        // Path B merges with --admin, which GitHub honours past every rule an admin may bypass,
        // the required checks among them. So the checks the base requires are the last thing read
        // before the merge (see `required_at_head`).
        self.required_at_head(pr, &head, &route)?;
        let (pass_n, skip_n) = (board.pass().to_string(), board.skip().to_string());
        self.p.say.say(&match &route {
            Route::Review => Progress::AllConditionsHold { pr: pr.clone(), pass_n, skip_n },
            Route::NoneRequired { base } => {
                Progress::OwnConditionsHoldA { pr: pr.clone(), base: base.clone(), pass_n, skip_n }
            }
            Route::AdminBypass { base, required, .. } => Progress::OwnConditionsHoldB {
                pr: pr.clone(),
                base: base.clone(),
                required: *required,
                account: self.cfg.account.as_str().to_string(),
                pass_n,
                skip_n,
            },
        });
        let conditions =
            Conditions::new(lease, identity, approved, claims, state_clear, board, fresh, head)
                .map_err(|d| Exit::from(&d))?;
        let mergeable = receipted.cleared(conditions).map_err(|d| Exit::from(&d))?;

        let Some(merger) = Merger::new(self.cfg.posting, self.p.gh) else {
            self.p.say.say(&Progress::RehearsalMergeNotMade);
            self.p.say.say(&Progress::RehearsalMergeWindow { pr: pr.clone() });
            if route.bypass() == Bypass::Admin {
                self.p.say.say(&Progress::RehearsalAdmin);
            } else if let Some(queue) = &queue {
                self.p.say.say(&Progress::RehearsalMergeQueue {
                    pr: pr.clone(),
                    wait: queue.wait_text().to_string(),
                });
            }
            self.p.say.say(&Progress::RehearsalMergeHint);
            return Ok(());
        };
        if route.bypass() == Bypass::Admin {
            self.p.say.say(&Progress::MergingWithAdmin { pr: pr.clone() });
        }
        merger.merge(mergeable, landing).map_err(|d| Exit::from(&d))?;
        if let Some(queue) = &queue {
            // The call above only enqueued the pull request. Read it back until it is MERGED.
            self.p.say.say(&Progress::Enqueued { pr: pr.clone() });
            self.queue_wait(pr, queue)?;
        }
        self.p.say.say(&Progress::Merged { pr: pr.clone() });
        // The base branch has moved, so the window has done its job. Without a queue `gh pr merge`
        // succeeding is the confirmation; with one, the read above is, and the window is held
        // until then.
        window.give_back();
        if closes_nothing {
            self.p.say.say(&Progress::ClosesNothing { pr: pr.clone() });
            self.p.say.say(&Progress::ClosesNothingHint);
        }
        drop(self.p.fs.remove(&receipt_path(&self.cfg.receipts(), pr.as_arg())));
        Ok(())
    }

    // ----- update -------------------------------------------------------------------------------

    /// Did this account's latest standing verdict approve exactly `head`?
    fn approved_by_me(&self, pr: &crate::PrNumber, head: &str) -> Result<bool, GhFailure> {
        let reviews = self.p.gh.reviews(pr)?;
        let me = self.cfg.account.as_str();
        let mut verdict: Option<(&str, Option<&str>)> = None;
        for review in &reviews {
            if !review.user.eq_ignore_ascii_case(me) {
                continue;
            }
            if matches!(review.state.as_str(), "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED") {
                verdict = Some((review.state.as_str(), review.commit_id.as_deref()));
            }
        }
        Ok(verdict == Some(("APPROVED", Some(head))))
    }

    pub(crate) fn readback_number(name: &str, value: Option<&String>) -> R<f64> {
        let unset = || die(&format!("{name}: lib/defaults.env was not loaded"));
        let text = value.filter(|v| !v.is_empty()).ok_or_else(unset)?;
        text.parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .ok_or_else(|| die(&format!("{name} is '{text}', which is not a number")))
    }

    /// `cmd_update`.
    #[allow(clippy::too_many_lines, reason = "one function per bash command, in its order")]
    pub fn update(&self, pr: &crate::PrNumber) -> R<()> {
        self.lease_gate(pr, Action::Update)?;
        self.prod_globs()?;
        let identity = self.identity(pr)?;

        let refuse = |r: UpdateRefusal| Exit::from(&r);
        // The bash helper prints `key=value` lines until the first bad value, so the refusal
        // names the first key it could not read; an adapter names it in `output`.
        let facts = self.p.gh.update_facts(pr).map_err(|failure| {
            let k = match failure.output.as_str() {
                key @ ("head" | "state" | "decision" | "author") => key.to_string(),
                _ => "head".to_string(),
            };
            refuse(UpdateRefusal::FactUnreadable { k, pr: pr.clone() })
        })?;
        let head = CommitId::parse_full(&facts.head).map_err(|_| {
            refuse(UpdateRefusal::HeadNotFull { pr: pr.clone(), head: facts.head.clone() })
        })?;

        match &facts.state {
            MergeState::Behind => {}
            MergeState::Clean | MergeState::HasHooks => {
                self.p.say.say(&Progress::NothingToUpdate {
                    pr: pr.clone(),
                    state: facts.state.as_str().to_string(),
                });
                return Ok(());
            }
            MergeState::Dirty => return Err(refuse(UpdateRefusal::Conflicts { pr: pr.clone() })),
            other => {
                return Err(refuse(UpdateRefusal::StateNotBehind {
                    pr: pr.clone(),
                    state: other.as_str().to_string(),
                }));
            }
        }
        if matches!(
            facts.author.to_lowercase().as_str(),
            "app/dependabot" | "dependabot" | "dependabot[bot]" | "app/dependabot[bot]"
        ) {
            return Err(refuse(UpdateRefusal::Dependabots { pr: pr.clone() }));
        }
        // Approved, by the rule `merge` applies (`approval_route`): this account approved this head,
        // and the overall decision is APPROVED, or empty on a base that requires no review. A pull
        // request of this account's own cannot be approved by it, so it takes path A or B.
        let approved = self
            .approval_route(
                pr,
                Action::Update,
                &facts.decision,
                &head,
                Some(&facts.author),
                &identity,
            )?
            .ok_or_else(|| {
                refuse(UpdateRefusal::NotApprovedForUpdate {
                    pr: pr.clone(),
                    decision: facts.decision.clone(),
                })
            })?;
        let route = approved.route().clone();
        let account = self.cfg.account.as_str().to_string();

        let receipted = self.receipt_check(pr)?;
        self.receipt_covers(pr, receipted.receipt())?;
        self.receipt_workflows(pr, &receipted.receipt().body().kind, Action::Update)?;
        let receipt_head = receipted.receipt().head().to_string();
        own_receipt_at_head(&route, pr, Action::Update, &head, &receipt_head)?;
        self.receipt_fresh(pr, &head, &receipt_head)?;

        if facts.cross_repository && !facts.maintainer_can_modify {
            return Err(refuse(UpdateRefusal::NeedsAuthorNoEdits { pr: pr.clone() }));
        }
        // The last of the conditions: the one repository-wide lease.
        let window = self.window_gate(pr, Action::Update)?;
        self.p.say.say(&match &route {
            Route::Review => Progress::UpdateConditionsHold {
                pr: pr.clone(),
                account,
                head_8: head.short().to_string(),
            },
            Route::NoneRequired { base } => {
                Progress::OwnUpdateConditionsHoldA { pr: pr.clone(), base: base.clone() }
            }
            Route::AdminBypass { base, required, .. } => Progress::OwnUpdateConditionsHoldB {
                pr: pr.clone(),
                base: base.clone(),
                required: *required,
                account,
            },
        });
        if self.cfg.posting == Posting::Off {
            self.p.say.say(&Progress::RehearsalUpdateNotMade);
            self.p.say.say(&Progress::RehearsalUpdateWindow { pr: pr.clone() });
            self.p.say.say(&Progress::RehearsalUpdateWouldRun {
                repo_slug: self.cfg.slug.clone(),
                pr: pr.clone(),
                head: head.to_string(),
            });
            return Ok(());
        }

        if let Err(failure) = self.p.gh.update_branch(pr, &head) {
            let put = failure.output;
            return Err(refuse(if put.contains("expected head sha") {
                UpdateRefusal::HeadMoved { pr: pr.clone(), put }
            } else if put.contains("(HTTP 403)") || put.contains("permission to update") {
                UpdateRefusal::NeedsAuthorNoPush { pr: pr.clone(), put }
            } else {
                UpdateRefusal::GithubRefused { pr: pr.clone(), put }
            }));
        }

        // The 202 means "accepted", not "moved": read it back.
        let reads_text = self.cfg.readback_reads.clone();
        let reads_f = Self::readback_number("UPDATE_READBACK_READS", reads_text.as_ref())?;
        let wait = Self::readback_number("UPDATE_READBACK_WAIT", self.cfg.readback_wait.as_ref())?;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "validated finite and non-negative"
        )]
        let reads = reads_f.floor() as u64;
        let mut nhead = String::new();
        let mut nstate = String::new();
        let mut ndecision = String::new();
        let mut confirmed = false;
        for i in 1..=reads {
            if i != 1 {
                self.p.clock.sleep(Duration::from_secs_f64(wait));
            }
            let Ok(now) = self.p.gh.update_facts(pr) else {
                nhead.clear();
                continue;
            };
            nhead.clone_from(&now.head);
            nstate = now.state.as_str().to_string();
            ndecision.clone_from(&now.decision);
            if nhead.is_empty() || nhead == head.as_str() {
                continue;
            }
            if matches!(nstate.as_str(), "BEHIND" | "UNKNOWN" | "") {
                continue;
            }
            confirmed = true;
            break;
        }
        if !confirmed {
            return Err(refuse(UpdateRefusal::NotConfirmed {
                pr: pr.clone(),
                reads: reads_text.unwrap_or_default(),
                nhead_8: first_8(&nhead),
                nstate: if nstate.is_empty() { "unread".to_string() } else { nstate },
            }));
        }
        window.keep();
        self.p.say.say(&Progress::Updated {
            pr: pr.clone(),
            nhead_8: first_8(&nhead),
            head_8: head.short().to_string(),
            nstate,
        });
        self.p.say.say(&Progress::ChecksMustRerun { pr: pr.clone() });
        if route.is_own() {
            self.p.say.say(&Progress::OwnNothingDismissed { pr: pr.clone() });
        } else if ndecision == "APPROVED" {
            self.p.say.say(&Progress::ApprovalKept);
        } else {
            self.p.say.say(&Progress::ApprovalDismissed {
                ndecision: if ndecision.is_empty() { "empty".to_string() } else { ndecision },
            });
            self.p.say.say(&Progress::RepostReview1 { nhead_8: first_8(&nhead) });
            self.p.say.say(&Progress::RepostReview2 {
                receipt_head_8: first_8(&receipt_head),
                nhead_8: first_8(&nhead),
            });
            self.p.say.say(&Progress::RepostReview3);
        }
        self.p.say.say(&Progress::WindowKept);
        Ok(())
    }
}

/// bash `own_receipt_at_head`: a pull request of the gate account's own takes only a receipt earned at
/// its head. The receipt of somebody else's survives a later commit that touches no production file,
/// because the approval at the head covers that commit. Nobody approves one of the gate account's
/// own, so nothing covers a commit added after the receipt.
fn own_receipt_at_head(
    route: &Route,
    pr: &crate::PrNumber,
    action: Action,
    head: &CommitId,
    verified_head: &str,
) -> R<()> {
    if !route.is_own() || head.as_str() == verified_head {
        return Ok(());
    }
    Err(Exit::from(&OwnRefusal::ReceiptNotAtHead {
        action,
        pr: pr.clone(),
        verified_8: verified_head.chars().take(8).collect(),
        head_8: head.short().to_string(),
    }))
}
