//! `Gate::verify_workflows` and `Gate::receipt_workflows`: the order of the checks and calls of
//! `cmd_verify_workflows` and `receipt_workflows` in the bash gate (issue 330).
//!
//! Every fact is read before it is trusted: the pull request, its files, each tag a pin names, and the
//! head again after all of them. A read that fails refuses and names what it could not read; it is never
//! an empty answer. Exit 3 is "a maintainer reads this", exit 1 is "the check could not be completed".

use crate::approve::pull_rows;
use crate::deps::{ActionRepo, Net, check_tag_pin};
use crate::engine::R;
use crate::workflows::{
    PathsRead, WorkflowRefusal, WorkflowsRead, check_workflow_files, read_paths,
};
use crate::workflows_whole::{judge_whole, rebuild};
use crate::{Action, Exit, Gate, GateDecision, PrNumber, Progress, Sha40};
use mx_receipt::{Kind, Receipt, WorkflowFacts, receipt_path};

fn first_8(text: &str) -> String {
    text.chars().take(8).collect()
}

fn first_12(text: &str) -> String {
    text.chars().take(12).collect()
}

impl Gate<'_> {
    /// `cmd_verify_workflows`. The number and the head were checked when the command was parsed
    /// (`pr_or_die`, then the 40-hex check), in that order.
    #[allow(clippy::too_many_lines, reason = "one function per bash command, in its order")]
    pub fn verify_workflows(&self, pr: &PrNumber, sha: &Sha40, net: &dyn Net) -> R<()> {
        let refuse = |r: WorkflowRefusal| Exit::from(&r);
        self.lease_gate(pr, Action::Verify)?;

        // The pull request, as one REST read: its head and its file count come from one answer. An
        // unreadable one names the first of the two it lacks.
        let rows = self.p.gh.approve_pull(pr).ok().and_then(|text| pull_rows(&text));
        let unreadable =
            |k: &str| refuse(WorkflowRefusal::FactUnreadable { k: k.to_string(), pr: pr.clone() });
        let Some([head, _, changed, _, _, _]) = rows else { return Err(unreadable("head")) };
        let Some(head) = head else { return Err(unreadable("head")) };
        let Some(changed) = changed else { return Err(unreadable("changed")) };
        if head != sha.as_str() {
            return Err(refuse(WorkflowRefusal::HeadIsNotSha {
                pr: pr.clone(),
                head_8: first_8(&head),
                sha_8: sha.short().to_string(),
            }));
        }
        // `[ "$changed" -gt 0 ]`: zero, and a number the shell cannot read, both refuse here.
        let Some(changed) = changed.parse::<u64>().ok().filter(|c| *c > 0) else {
            return Err(refuse(WorkflowRefusal::NoChangedFiles { pr: pr.clone() }));
        };

        // Every changed file, whole, and every changed line of every workflow file.
        let read = match self.p.gh.approve_files(pr) {
            Ok(listing) => check_workflow_files(&listing, changed),
            Err(_) => WorkflowsRead::Unreadable,
        };
        let (nfiles, nwf, nlines, paths, pins, whole) = match read {
            WorkflowsRead::Clean { files, workflow_files, lines, paths, pins, whole } => {
                (files, workflow_files, lines, paths, pins, whole)
            }
            WorkflowsRead::NotYaml { path } => {
                return Err(refuse(WorkflowRefusal::NotYaml { pr: pr.clone(), path }));
            }
            WorkflowsRead::Status { path, status } => {
                return Err(refuse(WorkflowRefusal::FileStatus { pr: pr.clone(), path, status }));
            }
            WorkflowsRead::NoPatch { path } => {
                return Err(refuse(WorkflowRefusal::NoPatch { pr: pr.clone(), path }));
            }
            WorkflowsRead::NoLine { path } => {
                return Err(refuse(WorkflowRefusal::NoLine { pr: pr.clone(), path }));
            }
            WorkflowsRead::Line { path, added, num, text, fault } => {
                return Err(refuse(WorkflowRefusal::Line {
                    pr: pr.clone(),
                    path,
                    side: if added { "added" } else { "removed" }.to_string(),
                    num,
                    why: fault.why().to_string(),
                    text,
                }));
            }
            WorkflowsRead::Duplicate { name } => {
                return Err(refuse(WorkflowRefusal::DuplicateFile { pr: pr.clone(), name }));
            }
            WorkflowsRead::Incomplete { got, want } => {
                return Err(refuse(WorkflowRefusal::FilesIncomplete { pr: pr.clone(), got, want }));
            }
            WorkflowsRead::NoWorkflowFile => {
                return Err(refuse(WorkflowRefusal::NoWorkflowFile { pr: pr.clone() }));
            }
            WorkflowsRead::BadPatch { path } => {
                return Err(refuse(WorkflowRefusal::BadPatch { path }));
            }
            WorkflowsRead::Unreadable => {
                return Err(refuse(WorkflowRefusal::FilesUnreadable { pr: pr.clone() }));
            }
        };
        self.p.say.say(&Progress::WorkflowsRead {
            pr: pr.clone(),
            sha_8: sha.short().to_string(),
            nfiles,
            nwf,
            nlines,
            npins: pins.len(),
        });

        // Every pin the diff adds, against the tag its comment names, by the check verify-deps makes. A
        // pin GitHub does not confirm is that check's own refusal, exit 1.
        let mut checked = 0;
        for pin in &pins {
            let deps_die = |refusal: crate::deps::DepsRefusal| Exit::die(1, &refusal.to_string());
            let repo = ActionRepo::of_action(&pin.action).map_err(deps_die)?;
            check_tag_pin(
                net,
                self.p.say,
                &repo,
                &pin.action,
                &pin.tag,
                &pin.sha,
                &first_12(&pin.sha),
            )
            .map_err(deps_die)?;
            checked += 1;
        }
        if checked != pins.len() {
            return Err(refuse(WorkflowRefusal::PinsNotAllChecked {
                declared: pins.len(),
                checked,
            }));
        }

        // Every workflow file whole: the file at the head from GitHub, every one of them first, then the
        // file before the change rebuilt from it and the patch, and the plain-shape reader over both, as
        // the bash gate reads them.
        let mut heads = Vec::new();
        for file in &whole {
            let text = self.p.gh.workflow_file(&file.quoted, sha).map_err(|_| {
                refuse(WorkflowRefusal::HeadFileUnreadable {
                    path: file.shown.clone(),
                    sha_8: sha.short().to_string(),
                })
            })?;
            heads.push(text);
        }
        for (file, head_text) in whole.iter().zip(&heads) {
            let Some(base_text) = rebuild(&file.patch, head_text) else {
                return Err(refuse(WorkflowRefusal::PatchNotHead { path: file.shown.clone() }));
            };
            if let Err(fault) = judge_whole(&base_text, head_text, &file.changed) {
                let side = if fault.head { "head" } else { "base" };
                let place = if fault.num == 0 {
                    format!("the file at the {side}")
                } else {
                    format!("line {} at the {side}", fault.num)
                };
                return Err(refuse(WorkflowRefusal::Whole {
                    pr: pr.clone(),
                    path: file.shown.clone(),
                    place,
                    why: fault.why.words().to_string(),
                }));
            }
        }

        // A push while the files and the tags were read would make them describe another head.
        let again = self.p.gh.approve_pull(pr).ok().and_then(|text| pull_rows(&text));
        let Some(head_again) = again.and_then(|[head, ..]| head) else {
            return Err(refuse(WorkflowRefusal::HeadUnreadableAgain { pr: pr.clone() }));
        };
        if head_again != sha.as_str() {
            return Err(refuse(WorkflowRefusal::HeadMovedWhileReading {
                pr: pr.clone(),
                sha_8: sha.short().to_string(),
                now_8: first_8(&head_again),
            }));
        }

        drop(self.p.dirs.make_dir(&self.cfg.receipts()));
        let facts = WorkflowFacts {
            files: paths.join(", "),
            changed_lines: nlines as u64,
            pins_verified: checked as u64,
        };
        let receipt = Receipt::workflow(pr.value(), sha.as_str(), &facts, &self.p.stamps.stamp());
        let signed = receipt.sign(&self.key()?);
        mx_receipt::write(self.p.fs, &receipt_path(&self.cfg.receipts(), pr.as_arg()), &signed)
            .map_err(|_| refuse(WorkflowRefusal::CannotRecord))?;
        self.p.say.say(&Progress::WorkflowReceiptRecorded {
            pr: pr.clone(),
            sha_8: sha.short().to_string(),
            nlines,
            nwf,
            checked,
        });
        Ok(())
    }

    /// `receipt_workflows`: what a receipt of `kind` may say about the workflow files of `pr`, asked by
    /// `merge` and `update` after `receipt_covers`.
    ///
    /// A `workflow` receipt proves the workflow paths and nothing else, and no suite ran to write it, so it
    /// lands a pull request only when every changed path is a workflow file. Any other receipt in an
    /// unattended run may not land a workflow change, except a `dependency` receipt, whose every changed
    /// line `verify-deps` read. Outside a run a person merges what they read.
    pub(crate) fn receipt_workflows(&self, pr: &PrNumber, kind: &Kind, action: Action) -> R<()> {
        let refuse = |r: WorkflowRefusal| Exit::from(&r);
        match kind {
            Kind::Workflow => {}
            Kind::Dependency => return Ok(()),
            _ if !self.cfg.in_run => return Ok(()),
            _ => {}
        }
        let unreadable = || Exit::from(&GateDecision::ChangedFilesUnreadable { pr: pr.clone() });
        let rows = self.p.gh.approve_pull(pr).ok().and_then(|text| pull_rows(&text));
        let Some(changed) = rows.and_then(|[_, _, changed, _, _, _]| changed) else {
            return Err(unreadable());
        };
        let Ok(changed) = changed.parse::<u64>() else { return Err(unreadable()) };
        let Ok(listing) = self.p.gh.approve_files(pr) else { return Err(unreadable()) };
        let (workflow, other, odd) = match read_paths(&listing, changed) {
            PathsRead::Read { workflow, other, odd } => (workflow, other, odd),
            PathsRead::Duplicate { name } => {
                return Err(refuse(WorkflowRefusal::MergeDuplicateFile { pr: pr.clone(), name }));
            }
            PathsRead::Incomplete { got, want } => {
                return Err(refuse(WorkflowRefusal::MergeFilesIncomplete {
                    pr: pr.clone(),
                    got,
                    want,
                }));
            }
            PathsRead::Unreadable => return Err(unreadable()),
        };
        if *kind != Kind::Workflow {
            let Some(path) = workflow.into_iter().next() else { return Ok(()) };
            return Err(refuse(WorkflowRefusal::WorkflowWithoutReceipt {
                action,
                pr: pr.clone(),
                path,
                kind: String::from(kind.clone()),
            }));
        }
        if let Some(path) = odd.into_iter().next() {
            return Err(refuse(WorkflowRefusal::OddPath { pr: pr.clone(), path }));
        }
        if workflow.is_empty() {
            return Err(refuse(WorkflowRefusal::ReceiptProvesNoWorkflow { pr: pr.clone() }));
        }
        let globs = self.prod_globs()?;
        if let Some(path) = workflow.iter().find(|p| !globs.matches(p)) {
            return Err(refuse(WorkflowRefusal::WorkflowNotProduction { path: path.clone() }));
        }
        if let Some(path) = other.into_iter().next() {
            return Err(refuse(WorkflowRefusal::OtherBesideWorkflow {
                action,
                pr: pr.clone(),
                path,
            }));
        }
        Ok(())
    }
}
