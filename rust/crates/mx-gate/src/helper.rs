//! The Python helper `maintainer`: the lease, the merge window and the issue holders.

use crate::{Action, CommitId, GateDecision, IssueNumber, PrNumber};
use mx_ports::Script;
use mx_suite::Recorder;
use std::sync::{Mutex, PoisonError};

/// There is no `maintainer` helper beside the gate or on `PATH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelperMissing;

/// What `maintainer lease check <pr>` answered, with its output and standard error together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseAnswer {
    /// Status 0: nobody holds it, or the holder is this actor.
    Free,
    /// Status 1: another actor holds it. `output` says who.
    Held { output: String },
    /// Any other status, including a helper that could not start: the question
    /// was not answered.
    Unreadable { output: String },
}

/// What `maintainer lease take --window --for <note>` answered, with its output and standard error together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowTake {
    /// Status 0 and a first line that says "leased": this call took a window nobody held, or an
    /// expired one, so a refusal after it gives the window back.
    Took,
    /// Status 0 and any other first line ("renewed"): the actor already held it, from an earlier
    /// `update`, and it is not this call's to give back.
    Renewed,
    /// Status 1: another actor holds it. `output` is the helper's description of the holder, without
    /// the `refused: ` the helper puts in front of it.
    Held { output: String },
    /// Any other status, including a helper that could not start: the question was not answered.
    Unreadable { output: String },
}

/// `maintainer lease release --window` failed: another actor holds the window now, it could not
/// be read, or there was no helper to ask. The gate says so and carries on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowReleaseFailed {
    /// What the helper printed.
    pub output: String,
}

/// Why `maintainer holders <issue>` gave no list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoldersFailure {
    /// No helper to ask.
    HelperMissing,
    /// The helper exited non-zero. `output` is what it printed. Exit 0 with no
    /// output means nobody holds the issue; any non-zero status means the
    /// question was never answered.
    Failed { output: String },
}

/// How a `verify` ended, as `maintainer attempts record <pr> <head> <class>` takes it. The retry rule
/// reads these: a pull request held for a fault of the gate (`Env`, `NoSuite`) is verified again when
/// the gate changes, and one that ended any other way is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptClass {
    /// A receipt was written.
    Pass,
    /// The gate's own environment stopped it: a killed container, a missing tool, a failed fetch, a
    /// state directory it could not write.
    Env,
    /// The profile has no suite for the change, or no `verify.d` at all.
    NoSuite,
    /// The run reached a verdict about the pull request: its test fails, or the guard does not bite.
    Fail,
}

impl AttemptClass {
    /// The word the helper takes.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Env => "env",
            Self::NoSuite => "no-suite",
            Self::Fail => "fail",
        }
    }
}

/// `maintainer attempts record` did not write the record: the helper refused, could not start, or is
/// not there. The gate says so and carries on, because the verdict it reached stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptNotRecorded {
    /// What the helper printed, or why it could not start.
    pub output: String,
}

/// The questions the gate puts to the helper.
///
/// The gate asks the helper because the helper is "the one place that knows who
/// holds what", and deriving it a second time in the gate is how two answers
/// drift apart. The real adapter starts it through [`mx_ports::Proc`] with
/// `MAINTAINER_STATE`, `MAINTAINER_SLUG` and `MAINTAINER_PROFILE` in the
/// environment, as the bash does, and finds it beside the gate or on `PATH`.
pub trait Helper {
    /// `maintainer lease check <pr> 2>&1`.
    fn lease_check(&self, pr: &PrNumber) -> Result<LeaseAnswer, HelperMissing>;

    /// `maintainer lease check --window 2>&1`: what `POST=off` asks, so a rehearsal refuses what a
    /// live call would refuse and takes nothing.
    fn window_check(&self) -> Result<LeaseAnswer, HelperMissing>;

    /// `maintainer lease take --window --for <note> 2>&1`: one atomic read, decide and write.
    fn window_take(&self, note: &str) -> Result<WindowTake, HelperMissing>;

    /// `maintainer lease release --window 2>&1`.
    fn window_release(&self) -> Result<(), WindowReleaseFailed>;

    /// `maintainer holders <issue> 2>&1`: the logins pointed at the issue by the
    /// maintainer and not released, one per line. Empty lines are dropped.
    fn holders(&self, issue: IssueNumber) -> Result<Vec<String>, HoldersFailure>;

    /// `maintainer attempts record <pr> <head> <class>`: how a `verify` ended at `head`, which must
    /// be a full commit id. The helper owns the record and the fingerprint of the gate that wrote it.
    fn attempt_record(
        &self,
        pr: &PrNumber,
        head: &CommitId,
        class: AttemptClass,
    ) -> Result<(), AttemptNotRecorded>;
}

/// The witness that nobody else holds a live lease on the pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseFree {
    pr: PrNumber,
}

impl LeaseFree {
    /// bash `lease_gate`: status 0 is free, 1 is held, anything else could not be
    /// read, and a missing helper could not be asked. Each refuses, because a gate
    /// that could not ask has not said "free".
    pub fn from_answer(
        pr: &PrNumber,
        action: Action,
        answer: Result<LeaseAnswer, HelperMissing>,
    ) -> Result<Self, GateDecision> {
        let pr = pr.clone();
        match answer {
            Ok(LeaseAnswer::Free) => Ok(Self { pr }),
            Ok(LeaseAnswer::Held { output }) => Err(GateDecision::LeaseHeld { pr, action, output }),
            Ok(LeaseAnswer::Unreadable { output }) => {
                Err(GateDecision::LeaseUnreadable { pr, action, output })
            }
            Err(HelperMissing) => Err(GateDecision::LeaseHelperMissing { pr, action }),
        }
    }

    /// The pull request this witness is about.
    #[must_use]
    pub fn pr(&self) -> &PrNumber {
        &self.pr
    }
}

/// The witness that nobody else holds the merge window, so this actor may update or merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowOpen {
    took: bool,
}

impl WindowOpen {
    /// bash `window_gate` at `POST=off`: `lease check --window`. Status 0 is free or ours and takes
    /// nothing; 1 is held; anything else could not be read; a missing helper could not be asked.
    pub fn from_check(
        pr: &PrNumber,
        action: Action,
        answer: Result<LeaseAnswer, HelperMissing>,
    ) -> Result<Self, GateDecision> {
        match answer {
            Ok(LeaseAnswer::Free) => Ok(Self { took: false }),
            Ok(LeaseAnswer::Held { output }) => {
                Err(GateDecision::WindowHeld { pr: pr.clone(), action, output })
            }
            Ok(LeaseAnswer::Unreadable { output }) => {
                Err(GateDecision::WindowUnreadable { pr: pr.clone(), action, output })
            }
            Err(HelperMissing) => Err(GateDecision::WindowHelperMissing { pr: pr.clone(), action }),
        }
    }

    /// bash `window_gate` live: `lease take --window --for <note>`.
    pub fn from_take(
        pr: &PrNumber,
        action: Action,
        answer: Result<WindowTake, HelperMissing>,
    ) -> Result<Self, GateDecision> {
        match answer {
            Ok(WindowTake::Took) => Ok(Self { took: true }),
            Ok(WindowTake::Renewed) => Ok(Self { took: false }),
            Ok(WindowTake::Held { output }) => {
                Err(GateDecision::WindowHeld { pr: pr.clone(), action, output })
            }
            Ok(WindowTake::Unreadable { output }) => {
                Err(GateDecision::WindowUnreadable { pr: pr.clone(), action, output })
            }
            Err(HelperMissing) => Err(GateDecision::WindowHelperMissing { pr: pr.clone(), action }),
        }
    }

    /// Did this call take a window nobody held? Only such a window is this call's to give back.
    #[must_use]
    pub fn took(&self) -> bool {
        self.took
    }
}

/// One call to a [`FakeHelper`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperCall {
    LeaseCheck(PrNumber),
    WindowCheck,
    WindowTake { note: String },
    WindowRelease,
    Holders(IssueNumber),
    AttemptRecord { pr: PrNumber, head: String, class: AttemptClass },
}

/// A scripted [`Helper`].
#[derive(Debug, Default)]
pub struct FakeHelper {
    calls: Recorder<HelperCall>,
    lease: Mutex<Script<Result<LeaseAnswer, HelperMissing>>>,
    window_check: Mutex<Script<Result<LeaseAnswer, HelperMissing>>>,
    window_take: Mutex<Script<Result<WindowTake, HelperMissing>>>,
    window_release: Mutex<Script<Result<(), WindowReleaseFailed>>>,
    holders: Mutex<Script<Result<Vec<String>, HoldersFailure>>>,
    attempt_record: Mutex<Script<Result<(), AttemptNotRecorded>>>,
}

impl FakeHelper {
    /// A fake with no scripted answers.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Scripts `lease_check`.
    pub fn script_lease(&self, script: Script<Result<LeaseAnswer, HelperMissing>>) {
        *self.lease.lock().unwrap_or_else(PoisonError::into_inner) = script;
    }

    /// Scripts `window_check`.
    pub fn script_window_check(&self, script: Script<Result<LeaseAnswer, HelperMissing>>) {
        *self.window_check.lock().unwrap_or_else(PoisonError::into_inner) = script;
    }

    /// Scripts `window_take`.
    pub fn script_window_take(&self, script: Script<Result<WindowTake, HelperMissing>>) {
        *self.window_take.lock().unwrap_or_else(PoisonError::into_inner) = script;
    }

    /// Scripts `window_release`.
    pub fn script_window_release(&self, script: Script<Result<(), WindowReleaseFailed>>) {
        *self.window_release.lock().unwrap_or_else(PoisonError::into_inner) = script;
    }

    /// Scripts `holders`.
    pub fn script_holders(&self, script: Script<Result<Vec<String>, HoldersFailure>>) {
        *self.holders.lock().unwrap_or_else(PoisonError::into_inner) = script;
    }

    /// Scripts `attempt_record`.
    pub fn script_attempt_record(&self, script: Script<Result<(), AttemptNotRecorded>>) {
        *self.attempt_record.lock().unwrap_or_else(PoisonError::into_inner) = script;
    }

    /// Every call so far.
    #[must_use]
    pub fn calls(&self) -> Vec<HelperCall> {
        self.calls.entries()
    }
}

impl Helper for FakeHelper {
    fn lease_check(&self, pr: &PrNumber) -> Result<LeaseAnswer, HelperMissing> {
        self.calls.push(HelperCall::LeaseCheck(pr.clone()));
        self.lease.lock().unwrap_or_else(PoisonError::into_inner).next("Helper::lease_check")
    }

    fn window_check(&self) -> Result<LeaseAnswer, HelperMissing> {
        self.calls.push(HelperCall::WindowCheck);
        self.window_check
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .next("Helper::window_check")
    }

    fn window_take(&self, note: &str) -> Result<WindowTake, HelperMissing> {
        self.calls.push(HelperCall::WindowTake { note: note.to_string() });
        self.window_take.lock().unwrap_or_else(PoisonError::into_inner).next("Helper::window_take")
    }

    fn window_release(&self) -> Result<(), WindowReleaseFailed> {
        self.calls.push(HelperCall::WindowRelease);
        self.window_release
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .next("Helper::window_release")
    }

    fn holders(&self, issue: IssueNumber) -> Result<Vec<String>, HoldersFailure> {
        self.calls.push(HelperCall::Holders(issue));
        self.holders.lock().unwrap_or_else(PoisonError::into_inner).next("Helper::holders")
    }

    fn attempt_record(
        &self,
        pr: &PrNumber,
        head: &CommitId,
        class: AttemptClass,
    ) -> Result<(), AttemptNotRecorded> {
        self.calls.push(HelperCall::AttemptRecord {
            pr: pr.clone(),
            head: head.as_str().to_string(),
            class,
        });
        self.attempt_record
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .next("Helper::attempt_record")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr() -> PrNumber {
        PrNumber::parse("7").unwrap()
    }

    #[test]
    fn a_free_lease_passes_and_remembers_the_pull_request() {
        let free = LeaseFree::from_answer(&pr(), Action::Merge, Ok(LeaseAnswer::Free)).unwrap();
        assert_eq!(free.pr(), &pr());
    }

    #[test]
    fn a_lease_held_by_another_actor_refuses_and_quotes_the_helper() {
        let refused = LeaseFree::from_answer(
            &pr(),
            Action::Merge,
            Ok(LeaseAnswer::Held { output: "#7 held by run:other (run)".into() }),
        )
        .unwrap_err();
        // bash lease_gate, status 1:
        //   die "will not $2 #$1: another actor has leased it.
        //     $out
        //     Ask them, wait for it to expire, or have them \`maintainer lease release $1\`."
        assert_eq!(
            refused.to_string(),
            "will not merge #7: another actor has leased it.\n  #7 held by run:other (run)\n  Ask them, wait for it to expire, or have them `maintainer lease release 7`."
        );
    }

    #[test]
    fn an_unreadable_lease_refuses_because_the_question_was_not_answered() {
        let refused = LeaseFree::from_answer(
            &pr(),
            Action::Verify,
            Ok(LeaseAnswer::Unreadable { output: "not a lease".into() }),
        )
        .unwrap_err();
        // bash: die "could not read the lease on #$1, so I will not $2 it:\n  $out"
        assert_eq!(
            refused.to_string(),
            "could not read the lease on #7, so I will not verify it:\n  not a lease"
        );
    }

    #[test]
    fn a_missing_helper_refuses_and_names_the_gate() {
        let refused =
            LeaseFree::from_answer(&pr(), Action::Update, Err(HelperMissing)).unwrap_err();
        assert_eq!(refused, GateDecision::LeaseHelperMissing { pr: pr(), action: Action::Update });
        // bash: die "cannot tell whether #$1 is leased, so I will not $2 it:
        //   no \`maintainer\` helper beside $(basename ...) or on PATH.
        //   Install the agent (./install.sh) or put \`maintainer\` on PATH, then retry."
        assert_eq!(
            refused.to_string(),
            "cannot tell whether #7 is leased, so I will not update it:\n  no `maintainer` helper beside maintainer-merge or on PATH.\n  Install the agent (./install.sh) or put `maintainer` on PATH, then retry."
        );
    }

    #[test]
    fn the_action_words_are_the_ones_the_bash_passes() {
        assert_eq!(Action::Verify.to_string(), "verify");
        assert_eq!(Action::Merge.to_string(), "merge");
        assert_eq!(Action::Update.to_string(), "update");
    }

    #[test]
    fn the_fake_records_each_call_and_plays_its_scripts() {
        let helper = FakeHelper::new();
        let issue = IssueNumber::new(355).unwrap();
        helper.script_lease(Script::always(Ok(LeaseAnswer::Free)));
        helper.script_holders(Script::sequence([
            Ok(vec!["TayfurYldz".to_string()]),
            Err(HoldersFailure::Failed { output: "no profile".into() }),
        ]));
        assert_eq!(helper.lease_check(&pr()), Ok(LeaseAnswer::Free));
        assert_eq!(helper.holders(issue), Ok(vec!["TayfurYldz".to_string()]));
        assert_eq!(
            helper.holders(issue),
            Err(HoldersFailure::Failed { output: "no profile".into() })
        );
        assert_eq!(
            helper.calls(),
            vec![
                HelperCall::LeaseCheck(pr()),
                HelperCall::Holders(issue),
                HelperCall::Holders(issue)
            ]
        );
    }

    fn held() -> String {
        "the merge window held by run:other (run), \"merge #3\"; expires in 29m".into()
    }

    #[test]
    fn a_window_this_call_took_is_the_only_one_it_gives_back() {
        let took = WindowOpen::from_take(&pr(), Action::Merge, Ok(WindowTake::Took)).unwrap();
        assert!(took.took());
        let renewed = WindowOpen::from_take(&pr(), Action::Merge, Ok(WindowTake::Renewed)).unwrap();
        assert!(!renewed.took(), "an earlier update's window is not this call's to give back");
    }

    #[test]
    fn a_rehearsal_check_never_takes_a_window() {
        let free = WindowOpen::from_check(&pr(), Action::Update, Ok(LeaseAnswer::Free)).unwrap();
        assert!(!free.took());
    }

    #[test]
    fn a_window_held_by_another_actor_refuses_with_exit_3_in_either_mode() {
        let by_take =
            WindowOpen::from_take(&pr(), Action::Update, Ok(WindowTake::Held { output: held() }))
                .unwrap_err();
        let by_check =
            WindowOpen::from_check(&pr(), Action::Update, Ok(LeaseAnswer::Held { output: held() }))
                .unwrap_err();
        assert_eq!(by_take, by_check);
        assert_eq!(by_take.exit_code(), 3);
        // bash `window_gate`, status 1, through `refuse3`:
        //   will not $verb #$pr: another actor holds the merge window.
        //     ${LEASE_OUT#refused: }
        //     Wait for it to expire, or have them \`maintainer lease release --window\`.
        assert_eq!(
            by_take.to_string(),
            "will not update #7: another actor holds the merge window.\n  the merge window held by run:other (run), \"merge #3\"; expires in 29m\n  Wait for it to expire, or have them `maintainer lease release --window`."
        );
    }

    #[test]
    fn an_unreadable_window_refuses_with_exit_1_because_the_question_was_not_answered() {
        let refused = WindowOpen::from_take(
            &pr(),
            Action::Merge,
            Ok(WindowTake::Unreadable { output: "not a lease".into() }),
        )
        .unwrap_err();
        // bash: die "could not read the merge window, so I will not $verb #$pr:\n  $LEASE_OUT"
        assert_eq!(refused.exit_code(), 1);
        assert_eq!(
            refused.to_string(),
            "could not read the merge window, so I will not merge #7:\n  not a lease"
        );
        assert_eq!(
            WindowOpen::from_check(
                &pr(),
                Action::Merge,
                Ok(LeaseAnswer::Unreadable { output: "not a lease".into() })
            )
            .unwrap_err(),
            refused
        );
    }

    #[test]
    fn a_missing_helper_refuses_the_window_and_names_the_gate() {
        let refused = WindowOpen::from_take(&pr(), Action::Update, Err(HelperMissing)).unwrap_err();
        assert_eq!(refused, GateDecision::WindowHelperMissing { pr: pr(), action: Action::Update });
        assert_eq!(
            WindowOpen::from_check(&pr(), Action::Update, Err(HelperMissing)).unwrap_err(),
            refused
        );
        // bash `lease_ask "cannot tell whether the merge window is free, so I will not $verb #$pr:"`
        assert_eq!(
            refused.to_string(),
            "cannot tell whether the merge window is free, so I will not update #7:\n  no `maintainer` helper beside maintainer-merge or on PATH.\n  Install the agent (./install.sh) or put `maintainer` on PATH, then retry."
        );
    }

    #[test]
    fn the_fake_records_the_window_calls_and_plays_their_scripts() {
        let helper = FakeHelper::new();
        helper.script_window_check(Script::always(Ok(LeaseAnswer::Free)));
        helper
            .script_window_take(Script::sequence([Ok(WindowTake::Took), Ok(WindowTake::Renewed)]));
        helper.script_window_release(Script::always(Err(WindowReleaseFailed {
            output: "refused".into(),
        })));
        assert_eq!(helper.window_check(), Ok(LeaseAnswer::Free));
        assert_eq!(helper.window_take("update #7"), Ok(WindowTake::Took));
        assert_eq!(helper.window_take("merge #7"), Ok(WindowTake::Renewed));
        assert_eq!(helper.window_release(), Err(WindowReleaseFailed { output: "refused".into() }));
        assert_eq!(
            helper.calls(),
            vec![
                HelperCall::WindowCheck,
                HelperCall::WindowTake { note: "update #7".into() },
                HelperCall::WindowTake { note: "merge #7".into() },
                HelperCall::WindowRelease,
            ]
        );
    }

    #[test]
    #[should_panic(expected = "unscripted call: no answer left for Helper::window_take")]
    fn an_unscripted_window_take_panics() {
        drop(FakeHelper::new().window_take("merge #7"));
    }

    #[test]
    #[should_panic(expected = "unscripted call: no answer left for Helper::lease_check")]
    fn an_unscripted_lease_check_panics() {
        drop(FakeHelper::new().lease_check(&pr()));
    }
}
