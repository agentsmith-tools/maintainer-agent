//! `Gate::approve_runs`: the order of the checks and calls of `cmd_approve_runs` (bash lines 2690 to 2829).
//!
//! Nothing here is trusted until it has been read in full: the profile, the pull request, its files twice
//! over (head before and after), the runs, and, after the POSTs, the runs again. A read that fails is a
//! refusal that names what it could not read, never an empty answer.

use crate::approve::{
    ApproveRefusal, DenyGlob, FilesRead, RunsRead, check_files, pull_facts, pull_head, read_runs,
    split_globs,
};
use crate::approve_workflows::{
    BaseRef, TokenRead, WorkflowFault, WorkflowList, check_workflow, read_token, read_workflow_list,
};
use crate::engine::{R, die};
use crate::{Action, Exit, Gate, Posting, PrNumber, Progress, Sha40};
use std::time::Duration;

/// The globs that are refused whatever the profile says: a `.github` directory, at the root or below
/// another directory, is the path by which a fork takes the token.
const FLOOR: [&str; 2] = [".github/**", "**/.github/**"];

/// `tr -d '\000-\010\013\014\016-\037\177'`: what `gh` printed, without the control bytes that could move
/// the cursor or forge a line. Tab, newline and carriage return stay.
fn without_control_bytes(text: &str) -> String {
    text.chars().filter(|c| !matches!(u32::from(*c), 0..=8 | 11 | 12 | 14..=31 | 127)).collect()
}

fn first_8(text: &str) -> String {
    text.chars().take(8).collect()
}

impl Gate<'_> {
    /// `cmd_approve_runs`.
    #[allow(clippy::too_many_lines, reason = "one function per bash command, in its order")]
    pub fn approve_runs(&self, pr: &PrNumber, sha: &Sha40) -> R<()> {
        let refuse = |r: ApproveRefusal| Exit::from(&r);

        // 5. The profile. Only the exact values 0 and 1 are values, as with POST: an unknown one is a
        //    usage error and never permission.
        match self.cfg.approve_runs.as_deref().filter(|v| !v.is_empty()) {
            None => return Err(die("APPROVE_RUNS: lib/defaults.env was not loaded")),
            Some("1") => {}
            Some("0") => {
                return Err(refuse(ApproveRefusal::ProfileDoesNotApprove { pr: pr.clone() }));
            }
            Some(other) => {
                return Err(refuse(ApproveRefusal::ProfileValue {
                    quoted: crate::app::shell_quote(other),
                }));
            }
        }
        // The refused paths: the profile's list behind a floor of `.github/**` and `**/.github/**`. A list
        // that names nothing would refuse nothing, so it refuses everything.
        let Some(listed) = self.cfg.approve_deny_globs.as_deref() else {
            return Err(die("APPROVE_RUNS_DENY_GLOBS: lib/defaults.env was not loaded"));
        };
        let profile = split_globs(listed);
        if profile.is_empty() {
            return Err(refuse(ApproveRefusal::DenyGlobsEmpty));
        }
        let globs: Vec<DenyGlob> = FLOOR
            .iter()
            .copied()
            .chain(profile.iter().map(String::as_str))
            .map(DenyGlob::new)
            .collect();

        self.lease_gate(pr, Action::ApproveRuns)?;
        self.identity(pr)?;

        // 1, 2. The pull request, as one REST read so that its head, state, file count and repositories come
        //       from one answer. An unreadable one names the first fact it lacks.
        let facts = match self.p.gh.approve_pull(pr).ok().map(|text| pull_facts(&text)) {
            Some(Ok(facts)) => facts,
            Some(Err(key)) => {
                return Err(refuse(ApproveRefusal::FactUnreadable {
                    k: key.to_string(),
                    pr: pr.clone(),
                }));
            }
            None => {
                return Err(refuse(ApproveRefusal::FactUnreadable {
                    k: "head".to_string(),
                    pr: pr.clone(),
                }));
            }
        };
        if facts.head != sha.as_str() {
            return Err(refuse(ApproveRefusal::HeadIsNotSha {
                pr: pr.clone(),
                head_8: first_8(&facts.head),
                sha_8: sha.short().to_string(),
            }));
        }
        if facts.state != "open" {
            return Err(refuse(ApproveRefusal::NotOpen { pr: pr.clone(), state: facts.state }));
        }
        if facts.head_repo.to_lowercase() == facts.base_repo.to_lowercase() {
            return Err(refuse(ApproveRefusal::NotFork { pr: pr.clone() }));
        }
        // 0 changed files and 0 read would pass the count below, and GitHub also says 0 while it has not
        // computed the diff yet: neither is a clean diff.
        if facts.changed == 0 {
            return Err(refuse(ApproveRefusal::NoChangedFiles { pr: pr.clone() }));
        }

        // 3. The changed files, whole, against the refused paths.
        let Ok(listing) = self.p.gh.approve_files(pr) else {
            return Err(refuse(ApproveRefusal::FilesUnreadable { pr: pr.clone() }));
        };
        let nfiles = match check_files(&listing, facts.changed, &globs) {
            FilesRead::Clean { files } => files,
            FilesRead::Denied { renames, path, glob, all } => {
                return Err(refuse(ApproveRefusal::DeniedPath {
                    pr: pr.clone(),
                    what: if renames {
                        format!("renames {path} away")
                    } else {
                        format!("changes {path}")
                    },
                    glob,
                    more: if all <= 1 {
                        String::new()
                    } else {
                        format!(" (refused paths in all: {all})")
                    },
                }));
            }
            FilesRead::Duplicate { name } => {
                return Err(refuse(ApproveRefusal::DuplicateFile { pr: pr.clone(), name }));
            }
            FilesRead::Incomplete { got, want } => {
                return Err(refuse(ApproveRefusal::FilesIncomplete { pr: pr.clone(), got, want }));
            }
            FilesRead::Unreadable => {
                return Err(refuse(ApproveRefusal::FilesUnreadable { pr: pr.clone() }));
            }
        };
        // A push that landed while the files were read would make them describe a head that is not `sha`,
        // and an old run of `sha` could then be approved on the strength of a clean list. The head is read
        // again, and has to be unchanged.
        let Some(head_again) = self.p.gh.approve_pull(pr).ok().and_then(|text| pull_head(&text))
        else {
            return Err(refuse(ApproveRefusal::HeadUnreadableAgain { pr: pr.clone() }));
        };
        if head_again != sha.as_str() {
            return Err(refuse(ApproveRefusal::HeadMovedWhileReading {
                pr: pr.clone(),
                sha_8: sha.short().to_string(),
                now_8: first_8(&head_again),
            }));
        }

        // 3b. The three facts of the base branch that make an approved fork run safe (issue 333), read at this
        //     call: before the run list, so a repository that fails one is refused even when no run waits.
        self.workflows_hold(pr, &facts.base_ref)?;

        // 4. The held runs for this head, whole.
        let unreadable_runs = || {
            refuse(ApproveRefusal::RunsUnreadable {
                pr: pr.clone(),
                sha_8: sha.short().to_string(),
            })
        };
        let Ok(listing) = self.p.gh.approve_held_runs(sha) else { return Err(unreadable_runs()) };
        let (approvable, left, bad_id) = match read_runs(&listing, sha, &facts.head_repo) {
            RunsRead::Read { approvable, left, bad_id, .. } => (approvable, left, bad_id),
            RunsRead::Incomplete { read, total } => {
                return Err(refuse(ApproveRefusal::RunsIncomplete {
                    sha_8: sha.short().to_string(),
                    read,
                    total,
                }));
            }
            RunsRead::Unreadable => return Err(unreadable_runs()),
        };
        // A run id reaches `gh` only as digits that read as a number, or the verb names nothing at all.
        if let Some(id) = bad_id {
            return Err(refuse(ApproveRefusal::RunIdNotNumber {
                id: id.chars().take(30).collect(),
            }));
        }
        let leave = || {
            let listed: Vec<String> = left.iter().map(|line| format!("    {line}")).collect();
            refuse(ApproveRefusal::RunsLeftToTheMaintainer {
                pr: pr.clone(),
                head_8: sha.short().to_string(),
                listed: listed.join("\n"),
            })
        };

        self.p.say.say(&Progress::ApproveConditionsHold {
            pr: pr.clone(),
            head_repo: facts.head_repo.clone(),
            sha_8: sha.short().to_string(),
            nfiles,
        });
        if approvable.is_empty() {
            if !left.is_empty() {
                return Err(leave());
            }
            self.p.say.say(&Progress::ApproveNothingHeld {
                pr: pr.clone(),
                sha_8: sha.short().to_string(),
            });
            return Ok(());
        }
        // 6. A rehearsal reaches nobody.
        if self.cfg.posting == Posting::Off {
            self.p.say.say(&Progress::RehearsalApproveNotMade);
            for run in &approvable {
                self.p.say.say(&Progress::RehearsalApproveWouldRun {
                    id: run.id().as_str().to_string(),
                    repo_slug: self.cfg.slug.clone(),
                });
            }
            return if left.is_empty() { Ok(()) } else { Err(leave()) };
        }

        for run in &approvable {
            let id = run.id().as_str().to_string();
            if let Err(failure) = self.p.gh.approve_run(run) {
                return Err(refuse(ApproveRefusal::PostRefused {
                    id,
                    pr: pr.clone(),
                    put: without_control_bytes(&failure.output),
                }));
            }
            // 8. One line per approval.
            self.p.say.say(&Progress::ApprovedRun {
                id,
                pr: pr.clone(),
                sha_8: sha.short().to_string(),
                nfiles,
            });
        }

        // 7. The POST answers "accepted". It does not say the run started. Read it back.
        let reads_text = self.cfg.readback_reads.clone();
        let reads_f = Self::readback_number("UPDATE_READBACK_READS", reads_text.as_ref())?;
        let wait = Self::readback_number("UPDATE_READBACK_WAIT", self.cfg.readback_wait.as_ref())?;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "validated finite and non-negative"
        )]
        let reads = reads_f.floor() as u64;
        let ids: Vec<&str> = approvable.iter().map(|run| run.id().as_str()).collect();
        let mut unconfirmed = ids.join(", ");
        let mut confirmed = false;
        for i in 1..=reads {
            if i != 1 {
                self.p.clock.sleep(Duration::from_secs_f64(wait));
            }
            let Ok(listing) = self.p.gh.approve_held_runs(sha) else { continue };
            let RunsRead::Read { held, .. } = read_runs(&listing, sha, &facts.head_repo) else {
                continue;
            };
            unconfirmed = ids
                .iter()
                .filter(|id| held.iter().any(|h| h == *id))
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            if unconfirmed.is_empty() {
                confirmed = true;
                break;
            }
        }
        if !confirmed {
            return Err(refuse(ApproveRefusal::NotConfirmed {
                pr: pr.clone(),
                reads: reads_text.unwrap_or_default(),
                unconfirmed,
            }));
        }
        self.p.say.say(&Progress::ApproveConfirmed { pr: pr.clone(), count: approvable.len() });
        if left.is_empty() { Ok(()) } else { Err(leave()) }
    }

    /// The workflow invariants of issue 333, in the order the issue names them, read of the base branch of the
    /// pull request: no workflow file names `pull_request_target` or `workflow_run`, every workflow file has a
    /// top-level `permissions:` block, and the default workflow token is read-only. The files are read in name
    /// order, each one whole before the next is asked for, and the first failure ends the read. An answer that
    /// cannot be read is a refusal that names what it could not read, never a pass.
    fn workflows_hold(&self, pr: &PrNumber, base: &BaseRef) -> R<()> {
        let refuse = |r: ApproveRefusal| Exit::from(&r);
        let slug = &self.cfg.slug;
        let branch = base.as_str();
        let unreadable =
            |what: String| refuse(ApproveRefusal::WorkflowsUnreadable { pr: pr.clone(), what });
        let list_what =
            || format!("the list of workflow files of {slug} on {branch} (.github/workflows)");
        let token_what =
            || format!("the default workflow token of {slug} (actions/permissions/workflow)");

        let Ok(listing) = self.p.gh.workflow_list(base) else {
            return Err(unreadable(list_what()));
        };
        let names = match read_workflow_list(&listing) {
            WorkflowList::Names(names) => names,
            WorkflowList::Unreadable => return Err(unreadable(list_what())),
            WorkflowList::NoneListed => {
                return Err(unreadable(format!(
                    "a workflow file in .github/workflows on {branch} (it lists none)"
                )));
            }
            WorkflowList::Entry { shown, why } => {
                return Err(unreadable(format!(".github/workflows/{shown} on {branch} ({why})")));
            }
        };
        for name in &names {
            let file = format!(".github/workflows/{}", name.as_str());
            let Ok(text) = self.p.gh.workflow_at_base(name, base) else {
                return Err(unreadable(format!("{file} on {branch}")));
            };
            match check_workflow(&text) {
                None => {}
                Some(WorkflowFault::Trigger(word)) => {
                    return Err(refuse(ApproveRefusal::WorkflowTrigger {
                        pr: pr.clone(),
                        file,
                        base: branch.to_string(),
                        word: word.to_string(),
                    }));
                }
                Some(WorkflowFault::NoPermissions) => {
                    return Err(refuse(ApproveRefusal::WorkflowNoPermissions {
                        pr: pr.clone(),
                        file,
                        base: branch.to_string(),
                    }));
                }
            }
        }
        let Ok(text) = self.p.gh.workflow_token() else { return Err(unreadable(token_what())) };
        match read_token(&text) {
            TokenRead::ReadOnly => Ok(()),
            TokenRead::Write => {
                Err(refuse(ApproveRefusal::TokenNotReadOnly { pr: pr.clone(), repo: slug.clone() }))
            }
            TokenRead::Unreadable => Err(unreadable(token_what())),
        }
    }
}
