#!/usr/bin/env python3
"""Mutation proof for the approve-runs verb of the Rust merge gate (issue 316).

  python3 approve_mutants.py          every mutant
  python3 approve_mutants.py X03 X07  only these
  python3 approve_mutants.py --check  only check that every anchor occurs exactly once

The harness of mutants.py runs these: a fresh copy of the workspace per mutant, every file touched, the
edit read back, a time limit and an address-space cap, a pristine control before and after, and the
checkout's tree hash compared before and after. KILLED means the crates built and a test failed.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.dont_write_bytecode = True
import mutants  # noqa: E402

AP = "crates/mx-gate/src/approve.rs"
AR = "crates/mx-gate/src/approve_run.rs"

MUTANTS = [
 ("X01", AP, "globs.iter().find(|g| g.matches_path(path)).map(|g| (*renames, *path, g))", "globs.iter().find(|g| g.matches_path(path) && false).map(|g| (*renames, *path, g))", "the path check refuses nothing"),
 ("X02", AP, '} else if run.get("head_sha").and_then(Value::as_str) != Some(sha.as_str()) {', "} else if false {", "a run of another head is approvable"),
 ("X03", AP, '} else if run.get("event").and_then(Value::as_str) != Some("pull_request") {', "} else if false {", "a run of another event is approvable"),
 ("X04", AP, "} else if head_repo.to_lowercase() != repo.to_lowercase() {", "} else if false {", "a run of another repository is approvable"),
 ("X05", AP, "if runs.len().to_string() != total {", "if false && runs.len().to_string() != total {", "total_count is not compared with the runs read"),
 ("X06", AR, "if head_again != sha.as_str() {", "if false {", "a head that moved during the file read is accepted"),
 ("X07", AR, "if !confirmed {", "if false {", "the read-back never refuses"),
 ("X08", AR, "let mut confirmed = false;", "let mut confirmed = true;", "the read-back is skipped as confirmed"),
 ("X09", AR, "if profile.is_empty() {", "if false {", "an empty deny list is accepted"),
 ("X10", AP, "let low = path.to_lowercase();", "let low = path.to_string();", "paths are compared case-sensitively"),
 ("X11", AP, "self.matches(&low) || self.matches(&normal)", "self.matches(&low)", "the normalised spelling is not tried"),
 ("X12", AR, "if facts.head_repo.to_lowercase() == facts.base_repo.to_lowercase() {", "if false {", "a pull request from the same repository is accepted"),
 ("X13", AP, "let full = text.len() == 40", "let full = true || text.len() == 40", "a sha of any length or digits is accepted"),
 ("X14", AR, "if facts.head != sha.as_str() {", "if false {", "a sha that is not the current head is accepted"),
 ("X15", AR, "return Err(refuse(ApproveRefusal::ProfileDoesNotApprove { pr: pr.clone() }));", "let _ = pr;", "APPROVE_RUNS=0 approves"),
 ("X16", AP, "if !seen.insert(*name) {", "if false && !seen.insert(*name) {", "a duplicate file name is accepted"),
 ("X17", AP, "if names.len() as u64 != want {", "if (names.len() as u64) > want {", "a file count below changed_files is accepted"),
 ("X18", AR, "self.lease_gate(pr, Action::ApproveRuns)?;", "let _ = Action::ApproveRuns;", "the lease gate is skipped"),
 ("X19", AP, "let Some(total) = total else { return RunsRead::Unreadable };", 'let total = total.unwrap_or_else(|| "0".to_string());', "a read with no page is no runs"),
 ("X20", AR, "let Ok(listing) = self.p.gh.approve_held_runs(sha) else { return Err(unreadable_runs()) };", 'let listing = self.p.gh.approve_held_runs(sha).unwrap_or_else(|_| r#"{"total_count":0,"workflow_runs":[]}"#.to_string());', "a failed read of the runs is no runs"),
 ("X21", AR, "for i in 1..=reads {", "for i in 1..=reads.saturating_mul(1000) {", "the read-back is not bounded by UPDATE_READBACK_READS"),
 ("X22", AP, "if total.as_ref().is_some_and(|t| *t != count) {", "if false {", "pages that disagree about total_count are accepted"),
 ("X23", AP, ".filter(|digits| digits.bytes().any(|b| b != b'0'))", ".filter(|_| true)", "a run id of zero is accepted"),
 ("X24", AR, "if facts.changed == 0 {", "if false {", "a pull request with 0 changed files is accepted"),
 ("X25", AR, ".filter(|c| !matches!(u32::from(*c), 0..=8 | 11 | 12 | 14..=31 | 127))", ".filter(|_| true)", "control bytes of a refusal from gh are printed"),
 ("X26", AR, "if facts.state != \"open\" {", "if false {", "a pull request that is not open is accepted"),
 ("X27", AP, "rows.push((true, prev));", "let _ = prev;", "a rename away from a refused path is not checked"),
 ("X28", AR, 'const FLOOR: [&str; 2] = [".github/**", "**/.github/**"];', 'const FLOOR: [&str; 2] = ["zzz1", "zzz2"];', "the .github floor is dropped"),
 ("X29", AR, "if self.cfg.posting == Posting::Off {", "if false {", "a rehearsal posts"),
 ("X30", AP, "let Ok(pages) = documents(text) else { return FilesRead::Unreadable };", "let pages = documents(text).unwrap_or_default();", "a file list that is not documents is an empty list"),
]

mutants.MUTANTS = MUTANTS
if __name__ == "__main__":
    mutants.main()
