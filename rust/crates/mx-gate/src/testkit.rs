//! The world every behaviour test of the gate runs in: fakes for each port, a receipt key, and a
//! ready pull request #7 at a known head that merges, so a test changes one fact and names what
//! the gate then does.

use crate::{
    Account, ApprovableRun, BaseRef, Bypass, CommitId, Dirs, Exit, FakeGateGit, FakeGateStage,
    FakeGh, FakeHelper, FakeIdentity, FakeLockPort, FakeSay, Gate, GateConfig, GhFailure, GhPort,
    HelperCall, Landing, LeaseAnswer, Ports, Posting, PrNumber, Review, RuntimeProbe, Sha40,
    SpendToken, StampSource, UpdateFacts, VerifySettings, WhoAmI, WindowTake, WorkflowName,
};
use mx_ports::{EffectLog, FakeClock, FakeFs, Script};
use mx_receipt::{DependencyFacts, FoldBase, Key, Part, Receipt, Signed, Stamp};
use mx_sandbox::FakeSandbox;
use mx_suite::{FakeSelector, FakeSuiteHost, ProdGlobs, Runtime};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
pub const NEW_HEAD: &str = "fedcba9876543210fedcba9876543210fedcba98";
/// `APPROVE_RUNS_DENY_GLOBS` of lib/defaults.env.
pub const DEFAULT_DENY_GLOBS: &str = ".github/**,**/build.rs,.cargo/**,**/Cargo.toml,**/Cargo.lock,**/package.json,**/package-lock.json";
pub const KEY_TEXT: &[u8] = b"test-key-material\n";

pub fn pr(n: &str) -> PrNumber {
    PrNumber::parse(n).unwrap()
}

pub struct FixedStamp;

impl StampSource for FixedStamp {
    fn stamp(&self) -> Stamp {
        Stamp::new("2026-11-22T10:00:00.000000+00:00", "tester")
    }
}

pub struct FixedRuntime(pub Option<Runtime>);

impl RuntimeProbe for FixedRuntime {
    fn runtime(&self) -> Option<Runtime> {
        self.0
    }
}

#[derive(Default)]
pub struct FakeDirs {
    pub made: Mutex<Vec<PathBuf>>,
    pub removed: Mutex<Vec<PathBuf>>,
    pub fail_on: Mutex<Vec<PathBuf>>,
}

impl Dirs for FakeDirs {
    fn make_dir(&self, path: &Path) -> Result<(), String> {
        self.made.lock().unwrap().push(path.to_path_buf());
        if self.fail_on.lock().unwrap().iter().any(|p| p == path) {
            return Err("read-only file system".to_string());
        }
        Ok(())
    }

    fn remove_tree(&self, path: &Path) {
        self.removed.lock().unwrap().push(path.to_path_buf());
    }
}

pub struct World {
    pub cfg: GateConfig,
    pub gh: FakeGh,
    pub git: FakeGateGit,
    pub helper: FakeHelper,
    pub identity: FakeIdentity,
    pub locks: FakeLockPort,
    pub fs: FakeFs,
    pub dirs: FakeDirs,
    pub say: FakeSay,
    pub clock: FakeClock,
    pub selector: FakeSelector,
    pub suites: FakeSuiteHost,
    pub sandbox: FakeSandbox,
    pub stage: FakeGateStage,
    pub runtime: FixedRuntime,
    pub verify: VerifySettings,
}

pub fn key() -> Key {
    Key::from_file_bytes(KEY_TEXT).unwrap()
}

pub fn part(suite: &str) -> Part {
    Part {
        suite: suite.into(),
        units_run: "3".into(),
        filter: "guard".into(),
        mutation: "s/a/b/".into(),
        mutated_rc: 101,
        observed_failure: "assertion failed".into(),
    }
}

pub fn observed(pr: u64, head: &str, suite: &str, partial: bool) -> Receipt<Signed> {
    Receipt::observed(
        pr,
        head,
        FoldBase::Fresh { note: None },
        &part(suite),
        partial.then_some("1"),
        &FixedStamp.stamp(),
    )
    .sign(&key())
}

pub fn asserted(pr: u64, head: &str) -> Receipt<Signed> {
    Receipt::asserted(pr, head, "a human said so", &FixedStamp.stamp(), false).unwrap().sign(&key())
}

pub fn dependency(pr: u64, head: &str) -> Receipt<Signed> {
    let facts = DependencyFacts {
        files: "Cargo.lock".into(),
        changed_lines: 2,
        pins_verified: 0,
        images_verified: 0,
        pip_verified: 0,
    };
    Receipt::dependency(pr, head, &facts, &FixedStamp.stamp()).sign(&key())
}

impl World {
    pub fn new() -> Self {
        let log = EffectLog::new();
        let world = Self {
            cfg: GateConfig {
                slug: "o/r".into(),
                repo: "/repo".into(),
                state: "/s".into(),
                account: Account::new("testuser").unwrap(),
                posting: Posting::On,
                prod_globs: Some(ProdGlobs::from_profile_value("bin/* lib/*").unwrap()),
                claim_label: String::new(),
                receipt_key: "/k/receipt.key".into(),
                in_run: false,
                run_id: 1,
                has_suite_host: true,
                readback_reads: Some("3".into()),
                readback_wait: Some("0".into()),
                queue_poll: Some("20".into()),
                queue_wait: Some("1500".into()),
                approve_runs: Some("0".into()),
                approve_deny_globs: Some(DEFAULT_DENY_GLOBS.into()),
                reserved_paths: None,
            },
            gh: FakeGh::new(),
            git: FakeGateGit::new(),
            helper: FakeHelper::new(),
            identity: FakeIdentity::always(WhoAmI::Login("testuser".into())),
            locks: FakeLockPort::new(),
            fs: FakeFs::new(&log),
            clock: FakeClock::at(0, &log),
            dirs: FakeDirs::default(),
            say: FakeSay::new(),
            selector: FakeSelector::new(),
            suites: FakeSuiteHost::new("/verify.d", Vec::new()),
            sandbox: FakeSandbox::new(),
            stage: FakeGateStage::new(),
            runtime: FixedRuntime(Some(Runtime::Podman)),
            verify: VerifySettings {
                verify_timeout: "600".into(),
                prefetch_timeout: "300".into(),
                env: std::collections::BTreeMap::new(),
                profile: [
                    ("VERIFY_MEMORY", "6g"),
                    ("VERIFY_CPUS", "2"),
                    ("VERIFY_PIDS", "512"),
                    ("VERIFY_TMPFS", "1g"),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            },
        };
        world.fs.put("/k/receipt.key", KEY_TEXT, 0);
        world.helper.script_lease(Script::always(Ok(LeaseAnswer::Free)));
        world.helper.script_window_check(Script::always(Ok(LeaseAnswer::Free)));
        world.helper.script_window_take(Script::always(Ok(WindowTake::Took)));
        world.helper.script_window_release(Script::always(Ok(())));
        world.helper.script_holders(Script::always(Ok(Vec::new())));
        world.helper.script_attempt_record(Script::always(Ok(())));
        world.gh.script_head(Script::always(Ok(HEAD.into())));
        world.gh.script_merge_state(Script::always(Ok("CLEAN".into())));
        world.gh.script_review_decision(Script::always(Ok("APPROVED".into())));
        // alice opened #7 and testuser approved it at HEAD; main has no classic protection and no
        // rule that asks for a review. A test of the review route changes one of these.
        world.gh.script_author(Script::always(Ok("alice".into())));
        world.gh.script_reviews(Script::always(Ok(vec![Review {
            user: "testuser".into(),
            state: "APPROVED".into(),
            commit_id: Some(HEAD.into()),
        }])));
        world.gh.script_branch_protection(Script::always(Err(GhFailure {
            exit: 1,
            output: r#"{"message":"Branch not protected","status":"404"}gh: Branch not protected (HTTP 404)"#.into(),
        })));
        world.gh.script_all_rules(Script::always(Ok(String::new())));
        world.gh.script_closing_issues(Script::always(Ok(Vec::new())));
        world.gh.script_checks(Script::always(Ok(r#"[{"name":"ci","bucket":"pass"}]"#.into())));
        world.gh.script_merge(Script::always(Ok(())));
        // The base branch has rules and none of them is a merge queue; a test that wants a queue
        // scripts `branch_rules` and `pr_state` itself. `pr_state` stays unscripted here, so a gate
        // that reads the state of a pull request it did not enqueue panics.
        world.gh.script_base_ref(Script::always(Ok("main".into())));
        world.gh.script_branch_rules(Script::always(Ok(vec![
            "deletion".to_string(),
            "non_fast_forward".to_string(),
            "pull_request".to_string(),
            "required_status_checks".to_string(),
        ])));
        world.git.script_fetch_ref(Script::always(Ok(())));
        world.git.script_rev_parse(Script::always(Ok(HEAD.into())));
        world.receipt(&observed(7, HEAD, "rust", false));
        world
    }

    /// The latest verdict of the gate account on #7 approves `head`.
    pub fn approve_at(&self, head: &str) {
        self.gh.script_reviews(Script::always(Ok(vec![Review {
            user: "testuser".into(),
            state: "APPROVED".into(),
            commit_id: Some(head.into()),
        }])));
    }

    /// The base branch requires `n` approving reviews by its classic protection.
    pub fn require_reviews(&self, n: u64) {
        self.gh.script_branch_protection(Script::always(Ok(format!(
            r#"{{"required_pull_request_reviews":{{"required_approving_review_count":{n}}},"enforce_admins":{{"enabled":false}}}}"#
        ))));
    }

    pub fn receipt(&self, receipt: &Receipt<Signed>) {
        let n = receipt.body().pr;
        self.fs.put(format!("/s/receipts/{n}.json"), receipt.to_bytes(), 0);
    }

    pub fn gate(&self) -> Gate<'_> {
        Gate::new(&self.cfg, self.ports())
    }

    pub fn ports(&self) -> Ports<'_> {
        {
            Ports {
                gh: &self.gh,
                git: &self.git,
                helper: &self.helper,
                identity: &self.identity,
                locks: &self.locks,
                fs: &self.fs,
                dirs: &self.dirs,
                say: &self.say,
                clock: &self.clock,
                stamps: &FixedStamp,
                selector: &self.selector,
                suites: &self.suites,
                sandbox: &self.sandbox,
                stage: &self.stage,
                runtime: &self.runtime,
                verify: &self.verify,
            }
        }
    }

    pub fn merge(&self) -> Result<(), Exit> {
        self.gate().merge(&pr("7"))
    }

    pub fn update(&self) -> Result<(), Exit> {
        self.gate().update(&pr("7"))
    }

    pub fn stdout(&self) -> String {
        self.say.stdout()
    }

    pub fn receipt_on_disk(&self, n: u64) -> Option<Vec<u8>> {
        self.fs.peek(format!("/s/receipts/{n}.json"))
    }

    pub fn calls_of(&self, name: &str) -> usize {
        self.gh.calls().iter().filter(|c| format!("{c:?}").starts_with(name)).count()
    }
}

/// What the gate had done by the time it read the state of a pull request it enqueued: the merge
/// window and the receipt are still there until a read says MERGED, and `merged #N` has not been
/// said. A test reads one of these per read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub windows_given_back: usize,
    pub receipt_present: bool,
    pub enqueued_said: usize,
    pub merged_said: usize,
}

/// A [`GhPort`] over a world's [`FakeGh`] that writes down a [`Reading`] at every read of the
/// state, so a test can say what had and had not happened at that moment.
pub struct Probe<'a> {
    world: &'a World,
    pub readings: RefCell<Vec<Reading>>,
}

impl World {
    /// `merge`, with the state reads probed.
    pub fn merge_probed(&self) -> (Result<(), Exit>, Vec<Reading>) {
        let probe = Probe { world: self, readings: RefCell::new(Vec::new()) };
        let mut ports = self.ports();
        ports.gh = &probe;
        let done = Gate::new(&self.cfg, ports).merge(&pr("7"));
        (done, probe.readings.into_inner())
    }
}

type Answer<T> = Result<T, GhFailure>;

impl GhPort for Probe<'_> {
    fn list_open(&self) -> Answer<Vec<PrNumber>> {
        self.world.gh.list_open()
    }

    fn changed_files(&self, pr: &PrNumber) -> Answer<Vec<String>> {
        self.world.gh.changed_files(pr)
    }

    fn head(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.head(pr)
    }

    fn base_ref(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.base_ref(pr)
    }

    fn branch_rule_types(&self, base: &str) -> Answer<Vec<String>> {
        self.world.gh.branch_rule_types(base)
    }

    fn pr_state(&self, pr: &PrNumber) -> Answer<String> {
        let said = self.world.stdout();
        let count = |line: &str| said.lines().filter(|l| *l == line).count();
        self.readings.borrow_mut().push(Reading {
            windows_given_back: self
                .world
                .helper
                .calls()
                .iter()
                .filter(|c| **c == HelperCall::WindowRelease)
                .count(),
            receipt_present: self.world.receipt_on_disk(7).is_some(),
            enqueued_said: count("  enqueued #7"),
            merged_said: count("  merged #7"),
        });
        self.world.gh.pr_state(pr)
    }

    fn merge_state(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.merge_state(pr)
    }

    fn review_decision(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.review_decision(pr)
    }

    fn author(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.author(pr)
    }

    fn closing_issues(&self, pr: &PrNumber) -> Answer<Vec<crate::IssueNumber>> {
        self.world.gh.closing_issues(pr)
    }

    fn checks(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.checks(pr)
    }

    fn issue_has_label(&self, issue: crate::IssueNumber, label: &str) -> Answer<bool> {
        self.world.gh.issue_has_label(issue, label)
    }

    fn issue_assignees(&self, issue: crate::IssueNumber) -> Answer<Vec<String>> {
        self.world.gh.issue_assignees(issue)
    }

    fn issue_commenters(&self, issue: crate::IssueNumber) -> Answer<Vec<String>> {
        self.world.gh.issue_commenters(issue)
    }

    fn update_facts(&self, pr: &PrNumber) -> Answer<UpdateFacts> {
        self.world.gh.update_facts(pr)
    }

    fn reviews(&self, pr: &PrNumber) -> Answer<Vec<Review>> {
        self.world.gh.reviews(pr)
    }

    fn update_branch(&self, pr: &PrNumber, expected_head: &CommitId) -> Answer<()> {
        self.world.gh.update_branch(pr, expected_head)
    }

    fn merge(
        &self,
        pr: &PrNumber,
        head: &CommitId,
        landing: Landing,
        bypass: Bypass,
        spend: SpendToken,
    ) -> Answer<()> {
        self.world.gh.merge(pr, head, landing, bypass, spend)
    }

    fn diff(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.diff(pr)
    }

    fn approve_pull(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.approve_pull(pr)
    }

    fn approve_files(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.approve_files(pr)
    }

    fn workflow_file(&self, quoted: &str, sha: &Sha40) -> Answer<String> {
        self.world.gh.workflow_file(quoted, sha)
    }

    fn workflow_list(&self, base: &BaseRef) -> Answer<String> {
        self.world.gh.workflow_list(base)
    }

    fn workflow_at_base(&self, name: &WorkflowName, base: &BaseRef) -> Answer<String> {
        self.world.gh.workflow_at_base(name, base)
    }

    fn workflow_token(&self) -> Answer<String> {
        self.world.gh.workflow_token()
    }

    fn approve_held_runs(&self, sha: &Sha40) -> Answer<String> {
        self.world.gh.approve_held_runs(sha)
    }

    fn approve_run(&self, run: &ApprovableRun) -> Answer<()> {
        self.world.gh.approve_run(run)
    }

    fn own_facts(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.own_facts(pr)
    }

    fn head_branch(&self, pr: &PrNumber) -> Answer<String> {
        self.world.gh.head_branch(pr)
    }

    fn branch_activity(&self, branch: &str) -> Answer<String> {
        self.world.gh.branch_activity(branch)
    }

    fn branch_protection(&self, base: &str) -> Answer<String> {
        self.world.gh.branch_protection(base)
    }

    fn all_rules(&self, base: &str) -> Answer<String> {
        self.world.gh.all_rules(base)
    }

    fn repo_admin(&self) -> Answer<String> {
        self.world.gh.repo_admin()
    }

    fn ruleset_bypass(&self, id: u64) -> Answer<String> {
        self.world.gh.ruleset_bypass(id)
    }

    fn user_id(&self) -> Answer<String> {
        self.world.gh.user_id()
    }

    fn check_runs(&self, head: &CommitId) -> Answer<String> {
        self.world.gh.check_runs(head)
    }

    fn commit_statuses(&self, head: &CommitId) -> Answer<String> {
        self.world.gh.commit_statuses(head)
    }
}
