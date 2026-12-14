#!/usr/bin/env python3
"""Mutation proof for the wiring of the Rust merge gate (lane p3w).

  python3 mutants.py          every mutant
  python3 mutants.py W03 A07  only these
  python3 mutants.py --check  only check that every anchor occurs exactly once

Each mutant is applied to a fresh copy of the workspace (the checkout is never edited): every file
is touched, the old text must occur exactly once, the edit is read back, and the tests of mx-gate
(library and verify_end_to_end) and mx-suite (library and real_host) run in a private target
directory under a time limit and an address-space cap. KILLED means the crates built and a test
failed; BUILD_ERR, TIMEOUT, CAPPED, NOT_REBUILT and SURVIVED are never counted as kills. The pristine
copy runs before and after, and the checkout's tree hash is compared before and after.

Environment: MX_SCRATCH (default ~/.cache/magent-wt-scratch), CARGO_BUILD_JOBS (default 2).
"""

import hashlib
import os
import re
import resource
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
RUST = HERE.parent.parent.parent
V = "crates/mx-gate/src/verify_run.rs"
A = "crates/mx-gate/src/app.rs"
R = "crates/mx-gate/src/real.rs"
SR = "crates/mx-suite/src/real.rs"
E = "crates/mx-gate/src/engine.rs"
H = "crates/mx-gate/src/helper.rs"
D = "crates/mx-gate/src/decision.rs"
P = "crates/mx-gate/src/progress.rs"
Q = "crates/mx-gate/src/queue.rs"
U = "crates/mx-gate/src/update.rs"
O = "crates/mx-gate/src/own.rs"
F = "crates/mx-gate/src/facts.rs"
M = "crates/mx-gate/src/main.rs"
TR = "crates/mx-gate/src/trap.rs"

RUN_FIRST = "        self.stage_gate(tree)?;\n        match self.p.sandbox.run_container(spec, log) {"
MUTANTS = [
 ("W01", V, "        if runtime == Runtime::Docker {", "        if runtime == Runtime::Docker && false {", "a docker machine is not refused by name"),
 ("W02", V, "        if runtime == Runtime::Docker {", "        if runtime == Runtime::Podman {", "a podman machine is refused as docker"),
 ("W03", V, "        self.p.suites.set_work(&work);\n", "", "the suite host is never told the extracted tree"),
 ("W04", V, "            self.stage_gate(&tree)?;\n", "", "the prefetch container runs over an unstaged tree"),
 ("W05", V, RUN_FIRST, "        match self.p.sandbox.run_container(spec, log) {", "no container run is staged for"),
 ("W06", V, RUN_FIRST, '        if log.ends_with("clean.log") {\n            self.stage_gate(tree)?;\n        }\n        match self.p.sandbox.run_container(spec, log) {', "only the unmutated run is staged for"),
 ("W07", V, RUN_FIRST + "\n            Ok(exit) => Ok(exit.code()),\n            Err(error) => Err(die(&error.to_string())),\n        }", "        let ran = match self.p.sandbox.run_container(spec, log) {\n            Ok(exit) => Ok(exit.code()),\n            Err(error) => Err(die(&error.to_string())),\n        };\n        self.stage_gate(tree)?;\n        ran", "the staging comes after the container run"),
 ("W08", V, "self.p.stage.stage(tree).map_err(|error| die(&error.to_string()))", "self.p.stage.stage(tree).or_else(|_| Ok(()))", "a staging that failed does not stop the run"),
 ("W09", R, "        self.sandbox.stage_executable(tree, &self.exe, STAGED_NAME).map(drop)", "        let _ = (tree, &self.exe, STAGED_NAME, self.sandbox);\n        Ok(())", "the real stage copies nothing"),
 ("W10", R, 'pub const STAGED_NAME: &str = "maintainer-merge";', 'pub const STAGED_NAME: &str = "gate";', "the binary is staged under another name"),
 ("W11", R, "        Self { sandbox, exe: exe.to_path_buf() }", '        Self { sandbox, exe: PathBuf::from("/nonexistent") }', "the real stage copies another file"),
 ("A01", A, "        has_suite_host: true,", "        has_suite_host: false,", "the program is built without a suite host"),
 ("A02", A, "    for name in SUITE_ENV_NAMES {", "    for name in SUITE_ENV_NAMES.into_iter().take(0) {", "a suite sees none of the variables the shipped suites read"),
 ("A03", A, "        if env.iter().all(|(have, _)| have != name)\n            && let Some(value) = pick(name)", "        if true\n            && let Some(value) = pick(name)", "a suite variable the environment holds is added twice"),
 ("A04", A, "            env.push((name.to_string(), value));", "            drop(value);\n            env.push((name.to_string(), String::new()));", "a suite variable reaches the suite empty"),
 ("A05", A, "        || SUITE_ENV_NAMES.contains(&name)\n", "", "a suite variable that is not text is ignored"),
 ("A06", A, "        || RUNTIME_ENV_NAMES.contains(&name)\n", "", "a container runtime variable that is not text is ignored"),
 ("A07", A, '            profile_dir: pick("PROFILE_DIR").unwrap_or_default(),', "            profile_dir: String::new(),", "PROFILE_DIR is not read for the suite folder"),
 ("A08", A, '            home: vars.get("HOME").cloned().unwrap_or_default(),', "            home: String::new(),", "the suite folder under HOME is not looked in"),
 ("A09", A, '            profile: pick("MAINTAINER_PROFILE").unwrap_or_default(),', "            profile: String::new(),", "the profile name is not part of the suite folder"),
 ("A10", A, "            here: tree.bin_dir.clone(),", "            here: PathBuf::new(),", "the folder beside the gate is not looked in"),
 ("A11", A, "    for (name, value) in pick_env(&RUNTIME_ENV_NAMES, |name| vars.get(name).cloned()) {", "    for (name, value) in pick_env(&RUNTIME_ENV_NAMES, |_| None) {", "the container runtime gets none of its own variables"),
 ("A17", A, "    let mut env = child_env(vars);\n    for (name, value) in pick_env(", "    let mut env = Vec::new();\n    for (name, value) in pick_env(", "the container runtime gets none of what a child gets"),
 ("A18", A, "        if env.iter().all(|(have, _)| *have != name) {\n            env.push((name, value));", "        {\n            env.push((name, value));", "a variable the runtime and a child both get is handed over twice"),
 ("A19", A, 'stderr: format!("{argv0}: {position}: {name}\\n") }', 'stderr: format!("{argv0}: line 1: {position}: {name}\\n") }', "a missing argument names a line of a bash file that is archived"),
 ("A12", A, "            Runtime::Podman,\n            runtime_env(vars),", "            Runtime::Docker,\n            runtime_env(vars),", "the sandbox is built for docker"),
 ("A13", A, "        Arc::new(RealPipe::new(search_path, None)),", '        Arc::new(RealPipe::new("", None)),', "the container runtime is not found on the search path"),
 ("A14", A, "    let stage = RealStage::new(&sandbox, exe);", '    let stage = RealStage::new(&sandbox, Path::new("/nonexistent"));', "the gate stages a file that is not itself"),
 ("A15", A, "            Arc::new(RealProc::new(search_path, child_env(vars))),\n            Arc::new(RealPipe", "            Arc::new(RealProc::new(search_path, Vec::new())),\n            Arc::new(RealPipe", "the sandbox's git gets no environment"),
 ("A16", A, "        Arc::new(RealProc::new(search_path, suite_env(vars, &pick))),", "        Arc::new(RealProc::new(search_path, Vec::new())),", "the suites get no environment"),
 ("S01", SR, "        *self.shared.work.lock().unwrap_or_else(PoisonError::into_inner) = Some(work.to_path_buf());", "        *self.shared.work.lock().unwrap_or_else(PoisonError::into_inner) = None;\n        let _ = work;", "the real suite host forgets the tree it was told"),
 # The merge window (issue 315): the bash window_gate and its giveback, in the engine and its adapters.
 ("N01", E, "        let window = self.window_gate(pr, Action::Merge)?;\n", "        let window = WindowGuard { helper: self.p.helper, say: self.p.say, took: false };\n", "merge never asks for the merge window"),
 ("N02", E, "        let window = self.window_gate(pr, Action::Update)?;\n", "        let window = WindowGuard { helper: self.p.helper, say: self.p.say, took: false };\n", "update never asks for the merge window"),
 ("N03", H, "            Ok(WindowTake::Held { output }) => {\n                Err(GateDecision::WindowHeld { pr: pr.clone(), action, output })\n            }\n", "            Ok(WindowTake::Held { output }) => {\n                drop(output);\n                Ok(Self { took: false })\n            }\n", "a window another actor holds is read as free"),
 ("N04", H, "            Ok(WindowTake::Unreadable { output }) => {\n                Err(GateDecision::WindowUnreadable { pr: pr.clone(), action, output })\n            }\n", "            Ok(WindowTake::Unreadable { output }) => {\n                drop(output);\n                Ok(Self { took: false })\n            }\n", "a window that cannot be read is read as free"),
 ("N05", E, "        self.took = false;\n        self.release();\n        self.settle();\n    }", "        self.took = false;\n        self.settle();\n    }", "a merge that landed never gives the window back"),
 ("N06", E, "        if self.took {\n            self.release();\n        }\n        self.settle();", "        if false && self.took {\n            self.release();\n        }\n        self.settle();", "a refusal after the take never gives the window back"),
 ("N07", H, "            Ok(WindowTake::Renewed) => Ok(Self { took: false }),", "            Ok(WindowTake::Renewed) => Ok(Self { took: true }),", "a failing call gives back a window the actor already held"),
 ("N08", E, "    fn keep(mut self) {\n        self.took = false;\n        self.settle();\n    }", "    fn keep(mut self) {\n        self.settle();\n    }", "an update that landed gives the window back"),
 ("N09", E, "        let open = if self.cfg.posting == Posting::Off {", "        let open = if false {", "a rehearsal takes the window"),
 ("N10", E, "        let open = if self.cfg.posting == Posting::Off {", "        let open = if true {", "a live call only checks the window"),
 ("N11", D, "            Self::WindowHeld { .. } => 3,", "            Self::WindowHeld { .. } => 1,", "a held window exits 1 and not 3"),
 ("N12", R, '            &["lease", "take", "--window", "--for", note],', '            &["lease", "check", "--window", "--for", note],', "the real helper checks where it should take"),
 ("N13", R, "            0 => WindowTake::Renewed,\n", "            0 => WindowTake::Took,\n", "the real helper reads a renewed window as taken"),
 ("N14", R, '                output: output.strip_prefix("refused: ").unwrap_or(&output).to_string(),', "                output: output.to_string(),", "the real helper quotes the refused: prefix of a held window"),
 ("N15", E, '            WindowOpen::from_take(pr, action, self.p.helper.window_take(&format!("{action} #{pr}")))', '            WindowOpen::from_take(pr, action, self.p.helper.window_take(""))', "the window is taken with no note"),
 ("N16", E, "        self.p.say.say(&Progress::WindowKept);\n", "", "an update does not say the window stays with the actor"),
 ("N17", P, "the merge window stays with you; `maintainer-merge merge` gives it back, and it expires on its own\"\n    )]\n    WindowKept", "the merge window stays with you; `maintainer-merge merge` gives it back\"\n    )]\n    WindowKept", "the kept-window line is not the bash line"),
 ("N18", D, "will not {action} #{pr}: another actor holds the merge window.", "will not {action} #{pr}: another actor has the merge window.", "the held-window refusal is not the bash refusal"),
 ("N19", R, "        if ran.ok() { Ok(()) } else { Err(WindowReleaseFailed { output: ran.merged() }) }", "        let _ = ran;\n        Ok(())", "a release the helper refused is read as done"),
 # The merge queue (issue 317): queue_detect, queue_settings and queue_wait of the bash gate, in the engine and its adapters.
 ("Q01", E, "            self.p.say.say(&Progress::Enqueued { pr: pr.clone() });\n", "            self.p.say.say(&Progress::Enqueued { pr: pr.clone() });\n            self.p.say.say(&Progress::Merged { pr: pr.clone() });\n", "merged is said before the read-back"),
 ("Q02", E, "            if self.p.clock.now_unix().saturating_sub(started) >= settings.wait_seconds() {", "            if false {", "the wait has no deadline"),
 ("Q03", E, "        let types = self.p.gh.branch_rule_types(&base).map_err(|failure| {", "        let types = self.p.gh.branch_rule_types(&base).or_else(|failure| -> Result<Vec<String>, crate::GhFailure> {\n            drop(failure);\n            Ok(Vec::new())\n        }).map_err(|failure| {", "rules that cannot be read are read as no queue"),
 ("Q04", R, '        if landing.deletes_branch() {\n            args.push("--delete-branch");\n        }', '        {\n            args.push("--delete-branch");\n        }', "the merge into a queue keeps --delete-branch"),
 ("Q05", Q, "        self == Self::Direct\n", "        true\n", "a queue still deletes the branch"),
 ("Q06", E, "        window.give_back();\n        if closes_nothing {", "        window.keep();\n        if closes_nothing {", "a merge that reads MERGED never gives the window back"),
 ("Q07", E, "            self.queue_wait(pr, queue)?;\n", "            window.release();\n            self.queue_wait(pr, queue)?;\n", "the window goes back before the wait"),
 ("Q08", E, "        drop(self.p.fs.remove(&receipt_path(&self.cfg.receipts(), pr.as_arg())));\n", "        let _ = ();\n", "a merged pull request keeps its receipt"),
 ("Q09", E, '                "MERGED" => return Ok(()),', '                "MERGED" | "CLOSED" => return Ok(()),', "a closed pull request is read as merged"),
 ("Q10", E, "            let state = self.p.gh.pr_state(pr).unwrap_or_default();", '            let state = self.p.gh.pr_state(pr).unwrap_or_else(|_| "MERGED".to_string());', "a state that cannot be read is read as merged"),
 ("Q11", E, "                if self.landing(pr, Action::Merge)? != Landing::Queue {\n", "                if self.landing(pr, Action::Merge)? == Landing::Queue {\n", "a branch BEHIND a base without a queue is accepted and one under a queue refuses"),
 ("Q12", E, "                if self.landing(pr, Action::Merge)? != Landing::Queue {\n", "                if self.landing(pr, Action::Merge).is_err() || true {\n", "a branch BEHIND a base under a queue still refuses"),
 ("Q13", Q, "        if types.iter().any(|t| t == MERGE_QUEUE_RULE_TYPE) {", "        if types.iter().any(|t| t.contains(MERGE_QUEUE_RULE_TYPE)) {", "a type that contains the word is read as the queue"),
 ("Q14", Q, "            out.push('%');\n", "            out.push(char::from(byte));\n            out.push('%');\n", "the branch is not percent-encoded"),
 ("Q15", Q, "            let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());", "            let digits = true;", "a setting is not checked for digits"),
 ("Q16", E, "            Landing::Queue => Some(self.queue_settings(pr)?),", '            Landing::Queue => Some(QueueSettings::parse(Some("20"), Some("1500")).unwrap()),', "the queue settings are not read"),
 ("Q17", E, "            } else if let Some(queue) = &queue {\n                self.p.say.say(&Progress::RehearsalMergeQueue {", "            } else if let Some(queue) = None::<&QueueSettings> {\n                self.p.say.say(&Progress::RehearsalMergeQueue {", "a rehearsal under a queue does not say it would enqueue"),
 ("Q18", R, '        let ran = self.gh(&["api", "--paginate", &path, "--jq", ".[].type"], GH_TIMEOUT);', '        let ran = self.gh(&["api", &path, "--jq", ".[].type"], GH_TIMEOUT);', "the real rules read is not paginated"),
 ("Q19", E, "        let landing = self.landing(pr, Action::Merge)?;\n", "        let landing = Landing::Direct;\n", "merge never asks whether the base branch has a queue"),
 ("Q20", D, "\"{name} is '{value}', not a whole number of seconds, so I will not enqueue #{pr}\"", "\"{name} is '{value}', not a number, so I will not enqueue #{pr}\"", "the setting refusal is not the bash refusal"),
 # A pull request of the gate account's own (issue 331): approval_route and own_ready of the bash
 # gate, in the engine, the parsers of own.rs, the state rule of facts.rs and the merge argv.
 ("O01", E, "        if author.is_empty() || author.to_lowercase() != identity.login().to_lowercase() {", "        if false {", "the author is not compared with the gate account"),
 ("O02", O, "        } else if names.contains(&OWN_PR_LABEL) {", "        } else if names.contains(&OWN_PR_LABEL) || true {", "the ready-to-merge label is not looked for"),
 ("O03", E, "        if route.is_own() {\n            self.own_ready(pr, Action::Merge)?;\n        }\n", "", "the label is not read again after the checks"),
 ("O04", O, "        Some(if draft {\n            Self::Draft", "        Some(if draft && false {\n            Self::Draft", "a draft is read as ready"),
 ("O05", E, "        if !matches!(decision, \"APPROVED\" | \"\" | \"REVIEW_REQUIRED\") {", "        if !matches!(decision, \"APPROVED\" | \"\" | \"REVIEW_REQUIRED\" | \"CHANGES_REQUESTED\") {", "a CHANGES_REQUESTED decision reaches a route"),
 ("O06", E, "            Ok(_) => {\n                return Err(refuse(OwnRefusal::ChangesRequested { action, pr: pr_(), head_8 }));\n            }", "            Ok(_) => {}", "a review at the head that asks for changes is ignored"),
 ("O07", E, "            return Err(Exit::from(&GateDecision::NoReceipt { pr: pr.clone() }));", "            return Err(Exit::from(&GateDecision::ReceiptNotJson { pr: pr.clone() }));", "a missing receipt is refused in other words (a merge without one has no type)"),
 ("O08", E, "        if required == 0 {\n            return Ok(Some(Approved::routed(pr, Route::NoneRequired", "        if required <= 1 {\n            return Ok(Some(Approved::routed(pr, Route::NoneRequired", "a base that requires 1 review takes path A"),
 ("O09", E, "        let rules = match self.p.gh.all_rules(&base) {", "        let rules = match Ok::<String, GhFailure>(String::new()) {", "only the classic protection is read"),
 ("O10", E, "        let classic = Classic::read(self.p.gh.branch_protection(&base)).map_err(|output| {", "        let classic = Classic::read(Ok(\"{}\".to_string())).map_err(|output| {", "only the rules are read"),
 ("O11", O, "            Err(failure) if failure.output.ends_with(NOT_PROTECTED) => Ok(Self::unprotected()),", "            Err(failure) if failure.output.ends_with(NOT_PROTECTED) || true => Ok(Self::unprotected()),", "a protection that cannot be read is read as none"),
 ("O12", E, "            Ok(\"true\") => {}\n            Ok(\"false\") => {\n                return Err(refuse(OwnRefusal::NotAdmin {", "            Ok(\"true\") | Err(_) => {}\n            Ok(\"false\") => {\n                return Err(refuse(OwnRefusal::NotAdmin {", "an admin flag that cannot be read is read as admin"),
 ("O13", E, "            Ok(text) => Rules::parse(&text).ok_or(text),\n            Err(failure) => Err(failure.output),\n        }\n        .map_err(|output| {", "            Ok(text) => Ok(Rules::parse(&text).unwrap_or(Rules { pairs: Vec::new(), skip: None, checks: Vec::new() })),\n            Err(_failure) => Ok(Rules { pairs: Vec::new(), skip: None, checks: Vec::new() }),\n        }\n        .map_err(|output: String| {", "rules that cannot be read are read as none"),
 ("O14", E, "                Ok(text) => Bypassers::parse(&text).ok_or(text),\n                Err(failure) => Err(failure.output),\n            }\n            .map_err(|output| {", "                Ok(text) => Ok(Bypassers::parse(&text).unwrap_or(Bypassers::AdminRole)),\n                Err(_failure) => Ok(Bypassers::AdminRole),\n            }\n            .map_err(|output: String| {", "a ruleset that cannot be read is read as exempting admins"),
 ("O15", E, "                        user_id = Some(read.ok_or_else(|| {", "                        user_id = Some(read.or_else(|| users.first().cloned()).ok_or_else(|| {", "an account id that cannot be read matches the first listed user"),
 ("O16", E, "            match rules.classic.enforce {", "            match rules.classic.enforce.or(Some(false)) {", "an enforce_admins that cannot be read is read as false"),
 ("O17", E, "            None => OwnRefusal::ReadinessUnreadable { action, pr: pr.clone() },", "            None => return Ok(()),", "a draft flag and labels that cannot be read are read as ready"),
 ("O18", E, "            Err(_) => {\n                return Err(refuse(OwnRefusal::ReviewsUnreadable { action, pr: pr_(), head_8 }));\n            }", "            Err(_) => {}", "reviews that cannot be read are read as none asking for changes"),
 ("O19", O, "        self.classic.count.max(self.rules_count())", "        self.classic.count.min(self.rules_count())", "protection and rules that disagree take the smaller count"),
 ("O20", E, "            Ok(\"true\") => {}\n            Ok(\"false\") => {\n                return Err(refuse(OwnRefusal::NotAdmin {", "            Ok(\"true\" | \"false\") => {}\n            Ok(\"never\") => {\n                return Err(refuse(OwnRefusal::NotAdmin {", "an account that is not an admin takes path B"),
 ("O21", E, "        self.required_at_head(pr, &head, &route)?;\n", "        let _ = self.required_at_head(pr, &head, &route);\n", "path B does not compare the required checks with the head"),
 ("O22", F, "        if self.pending != 0 {", "        if false {", "a pending check is green"),
 ("O23", R, "        args.extend([\"--match-head-commit\", head.as_str()]);", "        let _ = head;", "the merge drops --match-head-commit"),
 ("O24", E, "        if author.is_empty() || author.to_lowercase() != identity.login().to_lowercase() {", "        if author.is_empty() || !author.to_lowercase().starts_with(&identity.login().to_lowercase()) {", "a login that starts with the gate account's is the gate account"),
 ("O25", F, "            (Self::Blocked, Route::AdminBypass { .. }) => {", "            (Self::Blocked, Route::AdminBypass { .. } | Route::NoneRequired { .. }) => {", "path A takes a BLOCKED pull request"),
 ("O26", E, "            match rules.classic.enforce {", "            match rules.classic.enforce.map(|_| false) {", "a protection that enforces reviews on admins takes path B"),
 ("O27", E, "            } else {\n                continue;\n            }\n            return Err(refuse(OwnRefusal::RulesetNoBypass {", "            } else {\n                continue;\n            }\n            if n > 0 {\n                continue;\n            }\n            return Err(refuse(OwnRefusal::RulesetNoBypass {", "a ruleset that exempts nobody is passed"),
 ("O28", E, "                    if users.iter().any(|user| Some(user) == user_id.as_ref()) {", "                    if users.iter().any(|user| Some(user) == user_id.as_ref()) || !users.is_empty() {", "a ruleset that lists another account exempts this one"),
 ("O29", E, "            MergeState::Behind => {}", "            MergeState::Behind | MergeState::Blocked => {}", "update goes on past a state that is not BEHIND"),
 ("O30", E, "                Some(&facts.author),", "                Some(identity.login()),", "update reads every author as the gate account"),
 ("O31", E, "        if let (Route::AdminBypass { base, .. }, Landing::Queue) = (&route, landing) {", "        if let (Route::AdminBypass { base, .. }, Landing::Queue) = (&route, Landing::Direct) {", "path B goes on past a merge queue the second read finds"),
 ("O32", E, "            match self.approved_by_me(pr, head.as_str()) {", "            match (if decision == \"APPROVED\" { Ok(true) } else { self.approved_by_me(pr, head.as_str()) }) {", "the review route skips the approval at the head where reviewDecision is APPROVED"),
 ("O33", O, "        if matches!(self, Self::AdminBypass { .. }) { Bypass::Admin } else { Bypass::NotUsed }", "        if matches!(self, Self::AdminBypass { .. } | Self::NoneRequired { .. }) { Bypass::Admin } else { Bypass::NotUsed }", "path A merges with --admin"),
 ("O34", R, "        if bypass == Bypass::Admin {\n            args.push(\"--admin\");", "        if bypass == Bypass::Admin && false {\n            args.push(\"--admin\");", "the real merge never passes --admin"),
 ("O35", O, "                (\"RepositoryRole\", Some(ADMIN_ROLE)) => role = true,", "                (\"RepositoryRole\", Some(_)) => role = true,", "any repository role is read as the admin role"),
 ("O36", E, "            match self.approved_by_me(pr, head.as_str()) {", "            match (if decision.is_empty() { Ok(true) } else { self.approved_by_me(pr, head.as_str()) }) {", "the review route skips the approval at the head where reviewDecision is empty"),
 ("O37", E, "            if decision != \"APPROVED\" && self.base_requirement(pr, action)?.required() > 0 {", "            if false && decision != \"APPROVED\" && self.base_requirement(pr, action)?.required() > 0 {", "the review route takes an empty reviewDecision where the base requires a review"),
 ("O38", E, "            if decision == \"REVIEW_REQUIRED\" {\n                return Ok(None);\n            }\n            // A base", "            if false {\n                return Ok(None);\n            }\n            // A base", "somebody else's REVIEW_REQUIRED reaches the review route"),
 ("O39", E, "            if !review.user.eq_ignore_ascii_case(me) {\n                continue;\n            }\n", "", "another account's approval counts as the gate account's"),
 ("O40", O, "            if !SAFE_RULE_TYPES.contains(&kind) {", "            if [\"merge_queue\", \"code_scanning\"].contains(&kind) {", "the allowlist of rule types becomes a list of the two known blockers"),
 ("O41", E, "        if let Some(skip) = rules.skip() {", "        if let Some(skip) = rules.skip().filter(|_| false) {", "path B goes on past a rule --admin would skip"),
 ("O42", O, "            (\"required_conversation_resolution\", conv),", "            (\"required_conversation_resolution\", conv && false),", "classic conversation resolution is not a blocker"),
 ("O43", O, "            (\"require_code_owner_reviews\", owners),", "            (\"require_code_owner_reviews\", owners && false),", "a classic code owner review is not a blocker"),
 ("O44", O, "        \"required_review_thread_resolution\",\n        \"require_code_owner_review\",\n        \"require_last_push_approval\",", "        \"require_code_owner_review\",\n        \"require_last_push_approval\",", "a rule that requires resolved threads is not a blocker"),
 ("O45", O, "        \"required_review_thread_resolution\",\n        \"require_code_owner_review\",\n        \"require_last_push_approval\",", "        \"required_review_thread_resolution\",\n        \"require_last_push_approval\",", "a rule that requires a code owner is not a blocker"),
 ("O46", O, "pub const SAFE_RULE_TYPES: [&str; 6] = [\n    \"creation\",", "pub const SAFE_RULE_TYPES: [&str; 7] = [\n    \"merge_queue\",\n    \"creation\",", "a merge queue is a rule --admin keeps"),
 ("O47", O, "pub const SAFE_RULE_TYPES: [&str; 6] = [\n    \"creation\",", "pub const SAFE_RULE_TYPES: [&str; 7] = [\n    \"code_scanning\",\n    \"creation\",", "code scanning is a rule --admin keeps"),
 ("O48", O, "        let theirs: Vec<&Mark> = if check.app.is_none() {", "        let theirs: Vec<&Mark> = if true {", "a commit status stands in for a check an app must report"),
 ("O49", O, "            .filter(|r| r.name == check.name && (check.app.is_none() || r.app == check.app))", "            .filter(|r| r.name == check.name)", "a check run from another app counts"),
 ("O50", O, "        if mine.is_empty() && theirs.is_empty() {", "        if mine.is_empty() && theirs.is_empty() && false {", "a required check that never reported passes"),
 ("O51", O, "            if run.status != \"completed\" {", "            if false && run.status != \"completed\" {", "a running check is not said to be running"),
 ("O52", O, "            if !PASSING.contains(&ended) {", "            if !PASSING.contains(&ended) && false {", "a failed check passes"),
 ("O53", O, "            if mark.state == \"pending\" {", "            if false && mark.state == \"pending\" {", "a pending status is not said to be running"),
 ("O54", O, "            if mark.state != \"success\" {", "            if false && mark.state != \"success\" {", "a status in error passes"),
 ("O55", O, "const PASSING: [&str; 3] = [\"success\", \"neutral\", \"skipped\"];", "const PASSING: [&str; 1] = [\"success\"];", "neutral and skipped are not passes"),
 ("O56", E, "        if checks.is_empty() {\n            return Err(refuse(OwnRefusal::NoRequiredCheck {", "        if checks.is_empty() && false {\n            return Err(refuse(OwnRefusal::NoRequiredCheck {", "a base that names no required check passes path B"),
 ("O57", E, "        let runs = self.p.gh.check_runs(head).map_err(|failure| {", "        let runs = self.p.gh.check_runs(head).or_else(|_| Ok::<String, GhFailure>(String::new())).map_err(|failure: GhFailure| {", "check runs that cannot be read are read as none"),
 ("O58", E, "        let statuses = self.p.gh.commit_statuses(head).map_err(|failure| {", "        let statuses = self.p.gh.commit_statuses(head).or_else(|_| Ok::<String, GhFailure>(String::new())).map_err(|failure: GhFailure| {", "commit statuses that cannot be read are read as none"),
 ("O59", O, "        for c in self.classic.checks.iter().chain(&self.rules.checks) {", "        for c in self.classic.checks.iter() {", "the checks a rule requires are not compared"),
 ("O60", O, "        for c in self.classic.checks.iter().chain(&self.rules.checks) {", "        for c in self.rules.checks.iter() {", "the checks the classic protection requires are not compared"),
 ("O61", O, "            if n < 32 || n == 127 || (128..160).contains(&n) {", "            if n < 32 {", "DEL and the C1 controls of a name reach the terminal"),
 ("O62", O, "            for name in list(rsc.get(\"contexts\"))? {", "            for name in list(None)? {", "a context the protection lists only by name is not required"),
 ("O63", O, "                    let app = app_id(c.get(\"integration_id\"))?;", "                    let app = app_id(None)?;", "a check a rule binds to an app counts from any app"),
 ("O64", O, "                let app = app_id(c.get(\"app_id\"))?;", "                let app = app_id(None)?;", "a check the protection binds to an app counts from any app"),
 ("O65", O, "            (\"lock_branch\", lock),", "            (\"lock_branch\", lock && false),", "a locked branch is not a rule --admin would skip"),
 ("O66", O, "            (\"required_status_checks.strict\", strict),", "            (\"required_status_checks.strict\", strict && false),", "a classic protection that requires the branch up to date is not a rule --admin would skip"),
 ("O67", O, "            (\"required_signatures\", signatures),", "            (\"required_signatures\", signatures && false),", "classic signed commits are not a rule --admin would skip"),
 ("O68", O, "            (\"restrictions\", got(p, \"restrictions\").is_some()),", "            (\"restrictions\", false),", "classic push restrictions are not a rule --admin would skip"),
 ("O69", O, "        .or_else(|| unknown.into_iter().next());", "        .or_else(|| unknown.into_iter().next().filter(|_| false));", "a classic setting the gate does not know is not a rule --admin would skip"),
 ("O70", O, "                        skips.push(\"strict_required_status_checks_policy\".to_string());", "                        let _ = &skips;", "a rule that requires the branch up to date is not a rule --admin would skip"),
 ("O71", O, "            if actor.as_deref().unwrap_or(\"\").to_lowercase() != me {", "            if false {", "another account's push to a pull request of the gate account's own counts as its own"),
 ("O72", O, "            if actor.as_deref().unwrap_or(\"\").to_lowercase() != me {", "            if actor.as_deref().unwrap_or(&me).to_lowercase() != me {", "a push GitHub links to no account counts as the gate account's"),
 ("O73", O, "        for (kind, actor, after) in rows {", "        for (kind, actor, after) in rows.into_iter().take(1) {", "only the newest push is compared with the account"),
 ("O74", O, "        if after != head {\n            return None;\n        }\n        let me", "        if after.is_empty() {\n            return None;\n        }\n        let me", "pushes that end before the head are read as all of them"),
 ("O75", O, "        let (_, _, after) = rows.first()?;", "        let Some((_, _, after)) = rows.first() else { return Some(Self::Own) };", "a branch with no push listed is read as all pushes the account's"),
 ("O76", E, "            .and_then(|text| Pushers::parse(&text, identity.login(), head.as_str()));", "            .and_then(|text| Pushers::parse(&text, identity.login(), head.as_str()))\n            .or(Some(Pushers::Own));", "pushes that cannot be read are read as the gate account's own"),
 ("O77", E, "                return Err(refuse(OwnRefusal::BranchElsewhere { action, pr: pr_() }));", "                String::new()", "a branch in another repository goes on"),
 ("O78", E, "        own_receipt_at_head(&route, pr, Action::Merge, &head, &verified_head)?;\n", "", "merge takes a receipt of an older head for a pull request of the gate account's own"),
 ("O79", E, "        own_receipt_at_head(&route, pr, Action::Update, &head, &receipt_head)?;\n", "", "update takes a receipt of an older head for a pull request of the gate account's own"),
 ("O80", E, "    if !route.is_own() || head.as_str() == verified_head {", "    if head.as_str() == verified_head {", "somebody else's pull request needs a receipt at its head too"),
 ("O81", E, "            None => return Err(refuse(OwnRefusal::HeadBranchUnreadable { action, pr: pr_() })),", "            None => String::new(),", "a branch that cannot be read goes on"),
 ("O82", O, "        \"require_last_push_approval\",\n        \"require_extra_approval_for_unattributed_changes\",\n    ] {", "        \"require_extra_approval_for_unattributed_changes\",\n    ] {", "a rule asking for the last push approved by somebody else is not a blocker"),
 ("O83", O, "        \"require_last_push_approval\",\n        \"require_extra_approval_for_unattributed_changes\",\n    ] {", "        \"require_last_push_approval\",\n    ] {", "a rule asking another approval of unattributed changes is not a blocker"),
 ("O84", O, "            if !reviewers.is_empty() {", "            if false {", "required reviewers are not a blocker"),
 ("O85", O, "            if !methods.contains(&\"squash\") {", "            if false {", "a rule that does not allow a squash merge is not a blocker"),
 ("O86", O, "        .filter(|k| !KNOWN_REVIEW_PARAMS.contains(&k.as_str()))", "        .filter(|_| false)", "a pull_request rule parameter the gate does not know is not a blocker"),
 ("O87", O, "            Some(Value::Bool(true)) => skips.push(key.to_string()),\n            Some(_) => return None,\n        }\n    }\n    match params.get(\"required_reviewers\")", "            Some(Value::Bool(true)) => skips.push(key.to_string()),\n            Some(_) => {}\n        }\n    }\n    match params.get(\"required_reviewers\")", "a pull_request rule flag of the wrong shape is read as off"),
 ("O88", O, "pub const KNOWN_REVIEW_PARAMS: [&str; 10] = [\n    \"required_approving_review_count\",\n    \"dismiss_stale_reviews_on_push\",\n    \"dismissal_restriction\",", "pub const KNOWN_REVIEW_PARAMS: [&str; 9] = [\n    \"required_approving_review_count\",\n    \"dismiss_stale_reviews_on_push\",", "a squash merge's own parameters are counted as rules --admin would skip"),
 ("O89", O, "            (\"required_pull_request_reviews.require_last_push_approval\", last_push),", "            (\"required_pull_request_reviews.require_last_push_approval\", false),", "classic protection that asks for the last push approved is not a blocker"),
 ("O90", O, "                unknown.extend(", "                let _ = (", "a classic review setting the gate does not know is not a blocker"),
 ("O91", O, "                    Some(v) => v.as_bool(),", "                    Some(v) => Some(v.as_bool() == Some(true)),", "a classic review flag of the wrong shape is read as off"),
 ("O92", O, "pub const KNOWN_CLASSIC_REVIEWS: [&str; 6] = [\n    \"url\",\n    \"required_approving_review_count\",\n    \"dismiss_stale_reviews\",\n    \"dismissal_restrictions\",", "pub const KNOWN_CLASSIC_REVIEWS: [&str; 5] = [\n    \"url\",\n    \"required_approving_review_count\",\n    \"dismiss_stale_reviews\",", "a classic review setting a squash merge keeps is counted as a rule --admin would skip"),
 ("O93", E, "            if decision.is_empty() {\n                match self", "            if false {\n                match self", "review route: a change request at the head is ignored where reviewDecision is empty"),
 ("O94", E, "                    .reviews(pr)\n                    .map(|reviews| changes_requested_at(&reviews, head.as_str()))", "                    .reviews(pr)\n                    .or_else(|e| if true { Ok(Vec::new()) } else { Err(e) })\n                    .map(|reviews| changes_requested_at(&reviews, head.as_str()))", "review route: reviews that cannot be read the second time are read as no change request"),
 ("O95", O, "        .filter(|r| r.state == \"CHANGES_REQUESTED\" && r.commit_id.as_deref() == Some(head))", "        .filter(|r| r.state == \"CHANGES_REQUESTED\")", "a change request at any head counts as one at the head"),
 ("O96", E, "        self.reserved_clear(pr, action, head, &rules.base, required)?;", "        if false {\n            self.reserved_clear(pr, action, head, &rules.base, required)?;\n        }", "the reserved paths are never read on path B"),
 ("O97", E, "        if globs.is_empty() {", "        if false {", "a profile that reserves no path is accepted"),
 ("O98", E, "        if seen != head.as_str() {", "        if false {", "the head the facts name is not compared with the head being merged"),
 ("O99", E, "        if changed == 0 {", "        if false {", "a count of no changed file is accepted"),
 ("O100", E, "            FilesRead::Clean { .. } => {}\n            FilesRead::Denied { renames, path, glob, all } => {", "            FilesRead::Clean { .. } | FilesRead::Denied { .. } => {}\n            FilesRead::Denied { renames, path, glob, all } => {", "a reserved path found in the files is accepted"),
 ("O101", E, "            FilesRead::Duplicate { name } => {\n                return Err(refuse(OwnRefusal::ReservedFilesRepeated {\n                    action,\n                    pr: pr.clone(),\n                    name,\n                }));\n            }", "            FilesRead::Duplicate { .. } => {}", "a file listed twice is accepted"),
 ("O102", E, "            FilesRead::Incomplete { got, want } => {\n                return Err(refuse(OwnRefusal::ReservedFilesIncomplete {\n                    action,\n                    pr: pr.clone(),\n                    got,\n                    want,\n                }));\n            }", "            FilesRead::Incomplete { .. } => {}", "a list shorter than the count GitHub gives is accepted"),
 ("O103", E, "            FilesRead::Unreadable => return Err(files_unreadable()),", "            FilesRead::Unreadable => {}", "changed files that cannot be read are accepted"),
 ("O104", E, "        if again != head.as_str() {", "        if false {", "the head is not compared again after the changed files"),
 ("O105", E, "            .and_then(|text| pull_head(&text))\n            .ok_or_else(unreadable)?;", "            .and_then(|text| pull_head(&text))\n            .unwrap_or_else(|| head.as_str().to_string());", "a head that cannot be read again after the changed files is accepted"),
 ("O106", E, "            .and_then(|text| pull_head_and_changed(&text))\n            .ok_or_else(unreadable)?;", "            .and_then(|text| pull_head_and_changed(&text))\n            .unwrap_or_else(|| (head.as_str().to_string(), 1));", "facts that cannot be read are accepted"),
 ("O107", E, "        if required == 0 {\n            return Ok(Some(Approved::routed(pr, Route::NoneRequired { base: rules.base })));", "        if required == 0 {\n            self.reserved_clear(pr, action, head, &rules.base, required)?;\n            return Ok(Some(Approved::routed(pr, Route::NoneRequired { base: rules.base })));", "the reserved paths stop path A too"),
 ("O108", E, "        let window = self.window_gate(pr, Action::Merge)?;\n        // The opt-in, read again: a label taken off since the first read stops the merge.\n        if route.is_own() {\n            self.own_ready(pr, Action::Merge)?;\n        }\n", "        if route.is_own() {\n            self.own_ready(pr, Action::Merge)?;\n        }\n        let window = self.window_gate(pr, Action::Merge)?;\n", "the label is read again before the merge window, not after it"),
 ("O109", E, "        let window = self.window_gate(pr, Action::Merge)?;\n        // The opt-in, read again: a label taken off since the first read stops the merge.\n        if route.is_own() {\n            self.own_ready(pr, Action::Merge)?;\n        }\n        // Path B merges with --admin, which GitHub honours past every rule an admin may bypass,\n        // the required checks among them. So the checks the base requires are the last thing read\n        // before the merge (see `required_at_head`).\n        self.required_at_head(pr, &head, &route)?;\n", "        self.required_at_head(pr, &head, &route)?;\n        let window = self.window_gate(pr, Action::Merge)?;\n        if route.is_own() {\n            self.own_ready(pr, Action::Merge)?;\n        }\n", "the required checks are read before the merge window, not after it"),
 ("O110", E, "        if route.is_own() {\n            self.own_ready(pr, Action::Merge)?;\n        }\n        // Path B merges with --admin, which GitHub honours past every rule an admin may bypass,\n        // the required checks among them. So the checks the base requires are the last thing read\n        // before the merge (see `required_at_head`).\n        self.required_at_head(pr, &head, &route)?;\n", "        self.required_at_head(pr, &head, &route)?;\n        if route.is_own() {\n            self.own_ready(pr, Action::Merge)?;\n        }\n", "the label is read after the required checks, so the checks are not the last read"),
 ("O111", A, "        reserved_paths: pick(\"RESERVED_PATHS\"),", "        reserved_paths: None,", "the profile's RESERVED_PATHS never reaches the gate"),
 ("O112", A, "            \"PROD_GLOBS\" | \"RESERVED_PATHS\" | \"CLAIM_LABEL\"", "            \"PROD_GLOBS\" | \"CLAIM_LABEL\"", "RESERVED_PATHS is not among the variables the gate reads"),
 ("O113", O, "            | Self::ReservedPath { .. } => 3,", "            | Self::ReservedPath { .. } => 1,", "a reserved path refuses with the exit of a fact that could not be read"),
 ("O114", O, "            if mark.state != \"success\" {", "            if !matches!(mark.state.as_str(), \"success\" | \"failure\") {", "a commit status in failure counts as a pass"),
 ("O115", O, "filter(|c| !c.is_empty()).unwrap_or(\"null\");", "filter(|c| !c.is_empty()).unwrap_or(\"success\");", "a completed check run with no conclusion counts as a pass"),
 ("O116", F, "        if self.fail != 0 {\n            return Err(GateDecision::FailingChecks { pr, count: self.fail });", "        if false {\n            return Err(GateDecision::FailingChecks { pr, count: self.fail });", "a failing check of the board is ignored"),
# PB-8: a signal that ends a verify or a merge cleans up as the bash EXIT trap does.
 ("T01", M, "    mx_gate::trap::install();\n", "", "a signal ends a verify or a merge with no cleanup at all"),
 ("T03", E, "let held = took.then(crate::trap::WindowHeld::new);", "let held = None;", "a merge window that was taken is not known to a signal"),
 ("T04", A, "            drop(crate::helper::Helper::window_release(&helper));", "            let _ = &helper;", "the signal handler never gives the window back"),
 ("T05", A, "                sandbox.remove_scratch();\n", "", "the private git index of an extraction stays after a signal"),
 ("T06", TR, "    let _ = mx_ports::kill_live_pipelines();\n", "", "the container run outlives the gate that a signal ended"),
 ("T07", TR, "[SIGHUP, SIGINT, SIGTERM, SIGUSR1, SIGUSR2, SIGALRM];", "[SIGINT, SIGINT, SIGTERM, SIGUSR1, SIGUSR2, SIGALRM];", "SIGHUP kills the gate with no cleanup"),
 ("T08", TR, "                drop(std::fs::remove_dir_all(&path));\n            } else {", "            } else {", "an armed scratch directory is not removed by a signal"),
 ("T09", TR, "        if self.held.load(Ordering::SeqCst) > 0\n", "        if self.held.load(Ordering::SeqCst) > 99\n", "a held window is not given back by a signal"),
 ("T10", TR, "        if !self.settled {\n            self.settled = true;\n            self.registry.held.fetch_sub(1, Ordering::SeqCst);", "        if !self.settled {\n            self.settled = true;", "a window that was given back still counts as held"),

 ('K01', V, '        attempt.ended(AttemptClass::Pass);\n', '', 'a verify that earned a receipt records no pass'),
 ('K02', V, "        // The proof held. What can still stop the receipt is the gate's own: a missing key, a state\n        // directory it cannot write, a receipt it cannot trust.\n        attempt.ended(AttemptClass::Env);\n", "        // The proof held. What can still stop the receipt is the gate's own: a missing key, a state\n        // directory it cannot write, a receipt it cannot trust.\n        attempt.ended(AttemptClass::Pass);\n", 'a gate that could not write the receipt after the proof records a pass'),
 ('K03', V, "        // The proof held. What can still stop the receipt is the gate's own: a missing key, a state\n        // directory it cannot write, a receipt it cannot trust.\n        attempt.ended(AttemptClass::Env);\n", "        // The proof held. What can still stop the receipt is the gate's own: a missing key, a state\n        // directory it cannot write, a receipt it cannot trust.\n        attempt.ended(AttemptClass::Fail);\n", 'a gate that could not write the receipt after the proof records a verdict about the change'),
 ('K04', V, '            if looks_killed(clean_rc) {\n                attempt.ended(AttemptClass::Env);', '            if looks_killed(clean_rc) {\n                attempt.ended(AttemptClass::Fail);', "a killed clean run is recorded as the change's fault"),
 ('K05', V, '            if let Some(env_hit) = looks_environmental(&text) {\n                attempt.ended(AttemptClass::Env);', '            if let Some(env_hit) = looks_environmental(&text) {\n                attempt.ended(AttemptClass::Fail);', "a clean run that failed on the suite environment is recorded as the change's fault"),
 ('K06', V, 'attempt.ended(if clean_rc == 125 { AttemptClass::Env } else { AttemptClass::Fail });', 'attempt.ended(AttemptClass::Fail);', "a runtime that could not run the image (125) is recorded as the change's fault"),
 ('K07', V, 'attempt.ended(if clean_rc == 125 { AttemptClass::Env } else { AttemptClass::Fail });', 'attempt.ended(AttemptClass::Env);', "a clean run that failed on its own assertion is recorded as the gate's fault"),
 ('K08', V, '                attempt.ended(AttemptClass::Env);\n                let work_tail', '                let work_tail', 'a failed dependency fetch records nothing'),
 ('K09', V, '            attempt.ended(AttemptClass::Fail);\n            return Err(refuse(VerifyRefusal::NoEvidenceItRan {', '            attempt.ended(AttemptClass::Env);\n            return Err(refuse(VerifyRefusal::NoEvidenceItRan {', "a filter that ran nothing is recorded as the gate's fault"),
 ('K10', V, '            attempt.ended(AttemptClass::Fail);\n            return Err(refuse(VerifyRefusal::GuardDoesNotBite {', '            attempt.ended(AttemptClass::Env);\n            return Err(refuse(VerifyRefusal::GuardDoesNotBite {', "a guard that does not bite is recorded as the gate's fault"),
 ('K11', V, '            attempt.ended(AttemptClass::Env);\n            return Err(refuse(VerifyRefusal::MutatedRunKilled {', '            attempt.ended(AttemptClass::Fail);\n            return Err(refuse(VerifyRefusal::MutatedRunKilled {', "a killed mutated run is recorded as the change's fault"),
 ('K12', V, '            Err(error) => {\n                attempt.ended(AttemptClass::Fail);\n                return Err(die(&error.to_string()));', '            Err(error) => {\n                attempt.ended(AttemptClass::Env);\n                return Err(die(&error.to_string()));', "a mutation that did not apply is recorded as the gate's fault"),
 ('K13', V, '                attempt.ended(AttemptClass::Fail);\n                return Err(die(&mx_sandbox::NothingChanged', '                attempt.ended(AttemptClass::Env);\n                return Err(die(&mx_sandbox::NothingChanged', "a mutation that changed nothing is recorded as the gate's fault"),
 ('K14', V, '            attempt.ended(AttemptClass::Fail);\n            return Err(refuse(VerifyRefusal::LandedOutsideProduction {', '            attempt.ended(AttemptClass::Env);\n            return Err(refuse(VerifyRefusal::LandedOutsideProduction {', "a mutation outside production is recorded as the gate's fault"),
 ('K15', V, '            attempt.ended(AttemptClass::Fail);\n            return Err(refuse(VerifyRefusal::LandedOnUnchangedProduction {', '            attempt.ended(AttemptClass::Env);\n            return Err(refuse(VerifyRefusal::LandedOnUnchangedProduction {', "a mutation on unchanged production is recorded as the gate's fault"),
 ('K16', V, '.map_err(|e| {\n                attempt.ended(AttemptClass::NoSuite);\n                die(&e.to_string())\n            })?;', '.map_err(|e| die(&e.to_string()))?;', 'a suite pick that is refused records nothing'),
 ('K17', V, '            attempt.ended(AttemptClass::NoSuite);\n            return Err(die(crate::NO_SUITE_HOST));', '            return Err(die(crate::NO_SUITE_HOST));', 'a build with no suite host records nothing'),
 ('K18', V, '            if e == SuiteError::NoSuiteDir {', '            if false {', 'a part on a profile with no verify.d records nothing'),
 ('K19', V, 'CommitId::parse_full(sha.as_str())', 'CommitId::parse(sha.as_str())', 'an abbreviated head is written into a record'),
 ('K20', V, '        attempt.at(&real_head);\n', '', 'a record keeps the head the caller gave instead of the one read from the repository'),
 ('K21', V, '            Err(_) => format!(\n                "{PROGRAM}: could not record this attempt of #{pr} ({}), so a fix of the gate will not repeat it\\n",\n                class.as_str()\n            ),', '            Err(_) => String::new(),', 'a record the helper would not write is not said'),
 ('K22', V, 'Ok(()) => Ok(Printed { stdout: Vec::new(), stderr: notes + &unrecorded }),', 'Ok(()) => Ok(Printed { stdout: Vec::new(), stderr: notes }),', 'a record that failed on a verify that succeeded is not said'),
 ('K23', V, '                exit.stderr.push_str(&unrecorded);', '                exit.stderr.insert_str(0, &unrecorded);', 'the unrecorded note comes before the refusal it follows'),
 ('K24', V, '            attempt.at(&full);\n        }\n', '            attempt.at(&full);\n        }\n        attempt.ended(AttemptClass::Fail);\n', 'a class is set before any verdict, so a run that ended without one still records'),
 ('K25', R, '&["attempts", "record", pr.as_arg(), head.as_str(), class.as_str()]', '&["attempts", "record", pr.as_arg(), class.as_str(), head.as_str()]', 'the real helper is asked with the class before the head'),
 ('K26', R, '        if ran.ok() { Ok(()) } else { Err(AttemptNotRecorded { output: ran.merged() }) }', '        drop(ran);\n        Ok(())', 'a record the helper refused reads as written'),
 ('K27', H, '            Self::NoSuite => "no-suite",', '            Self::NoSuite => "nosuite",', 'the no-suite class goes to the helper under a word it refuses'),
]


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def tree_hash(root):
    digest = hashlib.sha256()
    for path in sorted(Path(root).rglob("*")):
        if path.is_file() and "target" not in path.parts and "__pycache__" not in path.parts:
            digest.update(str(path.relative_to(root)).encode())
            digest.update(sha(path).encode())
    return digest.hexdigest()


def copy_workspace(dest):
    """dest/rust is the workspace. lib/ (the profile loader the end-to-end tests run), profiles/ (the
    shipped suites a test loads), scripts/ (the helpers the dependency tests run), bin/maintainer-merge (read for the texts of its refusals)
    and tests/characterization/own-pr.json (the table of issue 331 the gate's tests run) are copied
    beside it, where the tests look for them."""
    if dest.exists():
        shutil.rmtree(dest)
    shutil.copytree(RUST, dest / "rust", ignore=shutil.ignore_patterns("target", "__pycache__"), symlinks=True)
    shutil.copytree(RUST.parent / "lib", dest / "lib", symlinks=True)
    shutil.copytree(RUST.parent / "profiles", dest / "profiles", symlinks=True)
    shutil.copytree(RUST.parent / "scripts", dest / "scripts", symlinks=True)
    (dest / "bin").mkdir()
    shutil.copy2(RUST.parent / "bin" / "maintainer-merge", dest / "bin" / "maintainer-merge")
    (dest / "tests" / "characterization").mkdir(parents=True)
    shutil.copy2(RUST.parent / "tests" / "characterization" / "own-pr.json",
                 dest / "tests" / "characterization" / "own-pr.json")


def touch_all(root):
    now = time.time()
    for path in Path(root).rglob("*"):
        if path.is_file():
            os.utime(path, (now, now))


def cap():
    resource.setrlimit(resource.RLIMIT_AS, (12 << 30, 12 << 30))


def cargo_test(copy, target, timeout):
    env = dict(os.environ)
    env.update({"CARGO_TARGET_DIR": str(target), "CARGO_TERM_COLOR": "never",
                "CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS", "2"), "PYTHONDONTWRITEBYTECODE": "1"})
    cmd = ["cargo", "test", "-p", "mx-gate", "-p", "mx-suite", "--lib", "--test", "verify_end_to_end",
           "--test", "real_host", "--locked", "--offline", "--no-fail-fast"]
    # A session of its own, so a timeout kills the whole group and not only cargo.
    proc = subprocess.Popen(cmd, cwd=copy / "rust", env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            text=True, preexec_fn=cap, start_new_session=True)
    try:
        out, _ = proc.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(proc.pid, signal.SIGKILL)
        out, _ = proc.communicate()
        return "TIMEOUT", [], 0, 0, out or ""
    if "memory allocation" in out and "failed" in out:
        return "CAPPED", [], 0, 0, out
    if "could not compile" in out or re.search(r"^error(\[E\d+\])?: (?!test failed|\d+ targets? failed)", out, re.M):
        return "BUILD_ERR", [], 0, 0, out
    passed = sum(int(n) for n in re.findall(r"test result: \w+\. (\d+) passed", out))
    failed = sum(int(n) for n in re.findall(r"; (\d+) failed", out))
    names = re.findall(r"^test (\S+) \.\.\. FAILED$", out, re.M)
    if "Compiling mx-gate" not in out and "Compiling mx-suite" not in out:
        return "NOT_REBUILT", names, passed, failed, out
    return ("RED" if failed else "GREEN"), names, passed, failed, out


def check_anchors():
    bad = 0
    ids = [m[0] for m in MUTANTS]
    if len(set(ids)) != len(ids):
        print("duplicate mutant ids")
        bad += 1
    for mid, rel, old, new, note in MUTANTS:
        n = (RUST / rel).read_text().count(old)
        if n != 1 or old == new:
            print("%s: the old text occurs %d times in %s" % (mid, n, rel))
            bad += 1
    print("anchors: %d mutants, %d bad" % (len(MUTANTS), bad))
    return bad == 0


def main():
    args = sys.argv[1:]
    if args == ["--check"]:
        sys.exit(0 if check_anchors() else 1)
    if not check_anchors():
        sys.exit("mutants: fix the anchors first")
    scratch = Path(os.environ.get("MX_SCRATCH", Path.home() / ".cache" / "magent-wt-scratch")) / "mx-p3w-mutants"
    scratch.mkdir(parents=True, exist_ok=True)
    target = scratch / "target"
    pristine = scratch / "pristine"
    copy_workspace(pristine)
    live_before = tree_hash(RUST)
    pristine_hash = tree_hash(pristine)
    work = scratch / "work"

    def control(label):
        copy_workspace(work)
        touch_all(work)
        status, names, passed, failed, out = cargo_test(work, target, 3000)
        print("control %-6s %s: %d passed, %d failed" % (label, status, passed, failed), flush=True)
        if status != "GREEN" or passed < 400:
            print("red tests: %s" % (names or "none named"))
            print(out[-2500:])
            sys.exit("mutants: the pristine control is not green with the full set")
        return passed

    before = control("before")
    rows, survivors, killed = [], [], 0
    chosen = [m for m in MUTANTS if not args or m[0] in args]
    for mid, rel, old, new, note in chosen:
        copy_workspace(work)
        path = work / "rust" / rel
        text = path.read_text()
        if text.count(old) != 1:
            sys.exit("mutants: %s: the old text occurs %d times in %s" % (mid, text.count(old), rel))
        before_hash = sha(path)
        assert sha(RUST / rel) == before_hash
        path.write_text(text.replace(old, new))
        back = path.read_text()
        if new not in back or sha(path) == before_hash:
            sys.exit("mutants: %s: the edit did not land" % mid)
        touch_all(work)
        status, names, passed, failed, out = cargo_test(work, target, 2400)
        if status == "BUILD_ERR":
            print(out[-1500:])
        if status == "RED":
            outcome = "KILLED"
            killed += 1
        else:
            outcome = status
            survivors.append((mid, status))
        first = names[0] if names else "-"
        rows.append((mid, rel.split("/")[-1], note, outcome, failed, first))
        print("%-4s %-14s %-8s %3d red  %s  [%s]" % (mid, rel.split("/")[-1], outcome, failed, first, note), flush=True)
        # The table of issue 331 is one test; name the first of its rows that went red.
        row = re.search(r"\d+ of \d+ rows failed:\n(.+)", out)
        if row:
            print("     first red row of own-pr.json: %s" % row.group(1), flush=True)
    after = control("after")
    live_after = tree_hash(RUST)
    pristine_after = tree_hash(pristine)
    print()
    print("| # | File | Mutation | Result | Tests red | First named test that went red |")
    print("|---|---|---|---|---|---|")
    for mid, name, note, outcome, failed, first in rows:
        print("| %s | %s | %s | %s | %d | `%s` |" % (mid, name, note, outcome, failed, first))
    print()
    print("mutants: %d run, %d killed, %d not killed %s" % (len(rows), killed, len(survivors), survivors))
    print("mutants: pristine control %d passed before, %d after; checkout tree hash %s; pristine copy hash %s"
          % (before, after, "unchanged" if live_before == live_after else "CHANGED", "unchanged" if pristine_hash == pristine_after else "CHANGED"))
    ok = live_before == live_after and pristine_hash == pristine_after and before == after and not survivors
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
