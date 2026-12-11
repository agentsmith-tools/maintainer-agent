#!/usr/bin/env python3
"""Mutation proof for the mx-run crate and the RealPipe adapter.

  python3 mutants.py            every mutant
  python3 mutants.py M03 M17    only these
  python3 mutants.py --check    only check that every anchor occurs exactly once

Each mutant is applied to a fresh copy of the workspace (the checkout is never
edited): every file of the copy is touched, so cargo cannot reuse an older
build; the old text must occur exactly once; the edit is read back and the
file's hash must differ from the pristine one; then `cargo test -p mx-run -p
mx-ports --no-fail-fast` runs in a private target directory under a time limit
and an address-space cap. A mutant is KILLED when the crate builds, the run
reports failed tests, and every failure is an assertion or a refused call (a
panic), never a compile error. BUILD_ERR, TIMEOUT, CAPPED and SURVIVED are
reported as such and are never counted as kills.

The pristine copy runs before the batch and after it (the same test count, no
failure), and the hash of every source file of the checkout is compared before
and after.

Environment: MX_SCRATCH (default ~/.cache/magent-wt-scratch), CARGO_BUILD_JOBS.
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
RUST = HERE.parent.parent.parent  # rust/

R = "crates/mx-run/src/"
P = "crates/mx-ports/src/"
# id, file, old text (exactly once), new text, what it breaks
MUTANTS = [
    ("M01", R + "cadence.rs", "    if last > now {", "    if false {", "D12 undone: a stamp from the future skips the run"),
    ("M02", R + "cadence.rs", "    if age >= min_secs || age.saturating_add(facts.tolerance) >= min_secs {", "    if age > min_secs || age.saturating_add(facts.tolerance) > min_secs {", "a stamp exactly as old as the minimum skips"),
    ("M03", R + "cadence.rs", "Decision::Skip { age_hours: age / SECONDS_PER_HOUR, min_hours }", "Decision::Skip { age_hours: (age + 3599) / SECONDS_PER_HOUR, min_hours }", "the age rounds up instead of down"),
    ("M04", R + "cadence.rs", "    if facts.forced {", "    if false {", "MAINTAINER_FORCE=1 does not force"),
    ("M05", R + "cadence.rs", "        return Decision::Refuse { min_hours: facts.min_hours.clone() };", "        return Decision::Run;", "D11 undone: a minimum that is not a number runs"),
    ("M06", R + "cadence.rs", "Some(b'-') => (true, &trimmed[1..]),", "Some(b'-') => (false, &trimmed[1..]),", "a negative minimum reads as positive"),
    ("M07", R + "identity.rs", "Answer::NoAnswer if attempt >= tries => Next::GiveUp,", "Answer::NoAnswer if attempt > tries => Next::GiveUp,", "one try too many"),
    ("M08", R + "identity.rs", "login.eq_ignore_ascii_case(account)", "login == account", "the login compare is case sensitive"),
    ("M09", R + "identity.rs", 'if contains(stderr, b"HTTP 401") {', "if false {", "the 401 branch is gone, so a rejected token is retried"),
    ("M10", R + "identity.rs", "token.chars().count() >= MIN_SECRET_CHARS", "token.chars().count() > MIN_SECRET_CHARS", "D15 boundary: a token of exactly 16 characters is refused"),
    ("M11", R + "identity.rs", "attempt.saturating_mul(backoff)", "backoff", "the backoff does not grow with the attempt"),
    ("M12", R + "identity.rs", "if rc != 0 || login.is_empty() {", "if login.is_empty() {", "a pinned token whose gh failed but printed a login is confirmed"),
    ("M13", R + "humanise.rs", '"Another run held the shared tree for over {lock_wait}s.', '"Another run held the shared tree for over {lock_wait} s.', "the lock toast wording"),
    ("M14", R + "prompt.rs", "    out.extend_from_slice(parts.core);", "    out.extend_from_slice(parts.task_prompt);", "the doctrine is dropped from the prompt"),
    ("M15", R + "prompt.rs", '.replace(\'&\', "\\\\&").replace(\'|\', "\\\\|")', '.replace(\'&\', "\\\\&")', "a | in the maintainer name is not escaped"),
    ("M16", R + "prompt.rs", '    post == "off"', '    post.eq_ignore_ascii_case("off")', "POST=OFF is a rehearsal"),
    ("M17", R + "prompt.rs", "    if let Some(prose) = parts.prose {", "    if let Some(prose) = parts.prose.filter(|_| false) {", "the prose section is dropped"),
    ("M18", R + "prompt.rs", 'out.extend_from_slice(b"\\n\\n## Context for this run, computed just now\\n\\n```\\n");', 'out.extend_from_slice(b"\\n## Context for this run, computed just now\\n\\n```\\n");', "one blank line short before the context"),
    ("M19", R + "pass.rs", 'self.forced = self.inv.env.get("MAINTAINER_FORCE") == Some("1");', 'self.forced = self.inv.env.get("MAINTAINER_FORCE").is_some();', "any MAINTAINER_FORCE forces"),
    ("M20", R + "pass.rs", '        self.unset("MAINTAINER_FORCE");\n', "", "unset MAINTAINER_FORCE removed: the override travels to the agent"),
    ("M21", R + "pass.rs", '        self.unset("GH_TOKEN");\n', "", "D13 undone: an inherited GH_TOKEN reaches the first calls"),
    ("M22", R + "pass.rs", 'self.bash_error(58, &format!("1: {USAGE}"));', 'self.bash_error(59, &format!("1: {USAGE}"));', "the usage message names the wrong line"),
    ("M23", R + "pass.rs", "        Err(Stop(78))", "        Err(Stop(1))", "a nested run exits 1, not 78"),
    ("M24", R + "pass.rs", 'let Some(marker) = self.inv.env.non_empty("MAINTAINER_IN_RUN")', 'let Some(marker) = self.inv.env.get("MAINTAINER_IN_RUN")', "an empty MAINTAINER_IN_RUN counts as a marker"),
    ("M25", R + "pass.rs", ".contains(&format!(\" {} \", self.task))", ".contains(&self.task)", "a prefix of a task is a task"),
    ("M26", R + "pass.rs", "|| byte == b'_')", "|| byte == b'_' || byte == b'-')", "a hyphenated task passes the model lookup"),
    ("M27", R + "pass.rs", "            self.gate(None)?;", "            let _ = self.gate(None);", "the first cadence gate does not skip"),
    ("M28", R + "pass/locked.rs", 'self.gate(Some("after waiting for the lock"))?;', 'let _ = self.gate(Some("after waiting for the lock"));', "the second cadence gate does not skip"),
    ("M29", R + "pass/locked.rs", "        self.write_lease();\n        // The host slot, after the profile lock and the lease, so `maintainer status` already\n        // names the run that waits for one. Then the disk floor, read now and not before the\n        // wait: a run that queued for an hour decides on the disk of the moment it would start\n        // spending (magent#361).\n        self.take_host_slot()?;\n        self.disk_floor()?;\n        self.confirm_account()?;\n        self.pin_token()?;\n", "        self.take_host_slot()?;\n        self.disk_floor()?;\n        self.confirm_account()?;\n        self.pin_token()?;\n        self.write_lease();\n", "the lease is written after the pin instead of before the slot and the identity"),
    ("M30", R + "pass/locked.rs", "        self.arm_scrub_trap(&token);\n", "", "the exit scrub is never armed"),
    ("M31", R + "pass/locked.rs", "if !identity::token_can_be_scrubbed(&token) {", "if false {", "D15 undone: a short token runs"),
    ("M32", R + "pass/locked.rs", '        self.export("GH_TOKEN", &token);\n', "", "the token is never pinned into GH_TOKEN"),
    ("M34", R + "pass/locked.rs", "            if by_id.exists() {", "            if false {", "an existing log under the run id is replaced"),
    ("M35", R + "pass/locked.rs", ".take_while(|b| b.is_ascii_lowercase() || *b == b'-')", ".take_while(|b| b.is_ascii_alphabetic() || *b == b'-')", "the run id accepts a capital in the first word"),
    ("M36", R + "pass/locked.rs", '"log renamed to match run id {}\\n"', '"log renamed to {}\\n"', "the rename line wording"),
    ("M37", R + "pass/locked.rs", "            64 => {", "            65 => {", "flock status 64 is not the bad-wait refusal"),
    ("M38", R + "pass/locked.rs", "                Err(Stop(75))\n            }\n            64 => {", "                Err(Stop(1))\n            }\n            64 => {", "a held lock exits 1, not 75"),
    ("M39", R + "pass/locked.rs", "            PinnedVerdict::Unresolved { rc } => {\n                // 75, not 1: nothing is wrong with the credentials, the run could not ask.\n                self.alert_transient(&identity::pinned_unresolved_message(rc, &log_text));\n                Err(Stop(75))", "            PinnedVerdict::Unresolved { rc } => {\n                // 75, not 1: nothing is wrong with the credentials, the run could not ask.\n                self.alert_transient(&identity::pinned_unresolved_message(rc, &log_text));\n                Err(Stop(1))", "an unresolved pinned token exits 1, not 75"),
    ("M40", R + "pass/locked.rs", "c == '/' || c == '.'", "c == '/'", "a dot of the repository path stays a dot in the session directory name"),
    ("M41", R + "pass/close.rs", 'format!("no report; {cause}")', 'format!("no report")', "the abort reason loses its cause"),
    ("M42", R + "pass/close.rs", 'let refused = finish_out.contains("fixture rather than a report");', "let refused = false;", "a refused report is aborted as a missing one"),
    ("M43", R + "pass/close.rs", "        if end.alerted {", "        if false {", "a backend failure with no report alerts twice"),
    ("M44", R + "pass/close.rs", "            return Err(Stop(75));", "            return Err(Stop(1));", "a transient stop with no report exits 1, not 75"),
    ("M45", R + "pass/close.rs", "if answer.ok() { answer.stdout_text() } else { String::new() }", "answer.stdout_text()", "a failing digest is not dropped"),
    ("M46", R + "pass/setup.rs", "let refused_name = name.contains('/') || name.contains(\"..\");", "let refused_name = false;", "D18 undone: a BACKEND with a slash is looked up"),
    ("M47", R + "pass/setup.rs", "if !self.show && self.post == \"off\" && !self.backend().declares_rehearsal() {", "if self.post == \"off\" && !self.backend().declares_rehearsal() {", "a preview refuses POST=off on a backend that cannot rehearse"),
    ("M48", R + "pass/setup.rs", "            return Err(Stop(78));\n        }\n        Ok(())\n    }\n}\n", "            return Err(Stop(1));\n        }\n        Ok(())\n    }\n}\n", "a task the backend may not run exits 1, not 78"),
    ("M49", R + "lock.rs", "dup2(&file, &mut target)", "rustix::io::dup3(&file, &mut target, rustix::io::DupFlags::CLOEXEC)", "descriptor 9 is close-on-exec, so the agent loses the lock"),
    ("M50", R + "trap.rs", "            let _ = mx_ports::kill_live_pipelines();\n", "", "the signal thread leaves the agent running"),
    ("M51", R + "trap.rs", "            run_now();\n            // The default action", "            // The default action", "the signal thread does not run the exit trap"),
    ("M52", R + "trap.rs", "    if !has_signalled() {\n        return;\n    }", "    if true {\n        return;\n    }", "the checkpoint never waits, so the pass goes on after a signal"),
    ("M53", R + "trap.rs", "    fn drop(&mut self) {\n        run_now();\n        // A signal", "    fn drop(&mut self) {\n        // A signal", "a panic does not run the exit trap"),
    ("M61", R + "trap.rs", "                state = CHANGED.wait(state).unwrap_or_else(PoisonError::into_inner);", "                return;", "P2A-trap: run_now returns while another thread still runs the work"),
    ("M62", R + "trap.rs", "    run_now();\n    give_up();", "    give_up();", "P2A-trap: the checkpoint leaves while the work is running"),
    ("M63", R + "trap.rs", "            // Returns after the work has finished, also when the main thread started it.\n            run_now();\n", "", "P2A-trap: the signal thread ends the process before the work is done"),
    ("M64", R + "trap.rs", "    if state.phase == Phase::Done {\n        state.phase = Phase::NotRun;\n    }\n", "", "work armed after an earlier run never runs"),
    ("M65", R + "pass/setup.rs", "        self.check_rehearsal()?;\n        self.stamp_version();\n        self.write_header();\n        self.check_backend()?;", "        self.check_backend()?;\n        self.check_rehearsal()?;\n        self.stamp_version();\n        self.write_header();", "the backend is checked before its wall is in the variable set"),
    ("M66", R + "pass/close.rs", '            self.append_log(&format!("{note}\\n"));', '            self.append_log(&format!("{note}"));', "log notes run together on one line"),
    ("M67", R + "pass/close.rs", "        for export in &plan.exports {\n            self.export(&export.name, &export.value);\n        }", "        for export in &plan.exports {\n            self.export(&export.name, &export.value);\n        }\n        for (name, value) in plan.pipeline.stages.first().env.clone() {\n            self.export(&name, &value);\n        }", "a key in the stage environment is exported to finish and the digest"),
    ("M68", R + "exec.rs", "            if stage.cwd.is_none() {", "            if true {", "the executor overrides the working directory the plan names"),
    ("M69", R + "exec.rs", "            stage.env = self.child_env(&plan_env);", "            stage.env = plan_env.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect();", "the agent gets only what the plan names, not the run environment"),
    ("M70", P + "real_pipe.rs", "        #[cfg(test)]\n        run_hook();\n        live.leaders.push(child.id());\n        drop(live);", "        drop(live);\n        #[cfg(test)]\n        run_hook();\n        self.live.lock().leaders.push(child.id());", "P2A-live: the stage is registered after an unlocked spawn"),
    ("M71", P + "real_pipe.rs", "        if live.closing {", "        if false {", "P2A-live: a stage starts after the stop began"),
    ("M72", P + "real_pipe.rs", "        live.closing = true;\n", "", "P2A-live: the stop does not refuse later spawns"),
    ("M73", R + "exec.rs", "    fn before_call(&self) {\n        if self.checkpoint {\n            crate::trap::checkpoint();\n        }\n    }", "    fn before_call(&self) {}", "P2A-live: the executor starts a program after the signal flag is up"),
    ("M74", R + "lib.rs", "            let _guard = trap::ExitGuard;\n            let flow = pass.go();", "            let _guard = trap::ExitGuard;\n            let mut pass = pass;\n            let flow = pass.go();", "the run lock closes before the scrub when the pass panics"),
    ("M75", R + "pass.rs", '        self.unset("GITHUB_TOKEN");\n', "", "D22 undone: an inherited GITHUB_TOKEN reaches the first calls"),
    ("M76", R + "pass.rs", "            Ok(meta) if !meta.is_file() => Stamp::Missing,\n", "", "a directory named like the stamp skips the run"),
    ("M77", R + "env.rs", '.field("names", &self.vars.keys().collect::<Vec<_>>())', '.field("vars", &self.vars)', "Env prints its values, GH_TOKEN among them"),
    ("M78", R + "reexec.rs", " || take_argv0().is_some()", "", "the second image starts again when descriptor 9 is still open"),
    ("M79", R + "reexec.rs", 'std::fs::read_link("/proc/self/fd/9").is_ok()', "false", "an open descriptor 9 is not noticed, so the run lock refuses"),
    ("M80", R + "pass.rs", "            self.retry_settings()?;\n", "", "a GH_TRIES that is not a number refuses only after the lock and the lease"),
    ("M81", R + "trap.rs", "const FATAL: [i32; 6] = [SIGHUP, SIGINT, SIGTERM, SIGUSR1, SIGUSR2, SIGALRM];", "const FATAL: [i32; 5] = [SIGHUP, SIGINT, SIGTERM, SIGUSR1, SIGUSR2];", "SIGALRM is not handled"),
    ("M82", R + "trap.rs", "            drop(emulate_default_handler(signal));\n", "", "the process exits with 128 + n instead of dying of the signal"),
    ("M83", R + "exec.rs", "pub const CALL_TIMEOUT: Duration = Duration::from_hours(3);", "pub const CALL_TIMEOUT: Duration = Duration::from_hours(30);", "one call may run for 30 hours"),
    ("M84", P + "real_pipe.rs", "        let deadline = Deadline::after(spec.timeout);", "        let deadline = Deadline::after(spec.timeout.saturating_mul(2));", "the deadline is doubled"),
    ("M85", R + "pass/setup.rs", 'format!("{home}/.local/bin:{home}/.cargo/bin:{old}")', 'format!("{home}/.cargo/bin:{home}/.local/bin:{old}")', "the cargo bin comes before the local bin on PATH"),
    ("M86", R + "pass/close.rs", 'self.var_or("PROSE_STYLE", "stop-slop") != "raw"', 'self.var_or("PROSE_STYLE", "stop-slop").to_lowercase() != "raw"', "RAW counts as raw"),
    ("M87", R + "exec.rs", "    text.trim_end_matches('\\n').to_string()", "    text.trim_end().to_string()", "command substitution strips trailing blanks too"),
    ("M88", R + "humanise.rs", "lines.join(\"\\n\").trim_end_matches('\\n').to_string()", "lines.join(\"\\n\").trim_end().to_string()", "the toast body is stripped of blanks too"),
    ("M89", R + "host.rs", "meta.permissions().mode() & 0o111 != 0", "meta.permissions().mode() & 0o100 != 0", "only the owner's execute bit makes a command"),
    ("M90", R + "exec.rs", "        if !self.checkpoint {\n            let done = self.capture(words, extra);", "        if false {\n            let done = self.capture(words, extra);", "the exit trap calls the helper through a pipe port that is closed after a stop"),
    ("M54", R + "exec.rs", "            if stage.cwd.is_none() {", "            if false {", "the agent does not run in the checkout"),
    ("M55", R + "exec.rs", "            vars.insert((*name).to_string(), (*value).to_string());\n", "", "the extra variables of a call are dropped"),
    ("M56", R + "env.rs", '.filter(|(name, _)| name.as_str() != "PATH" && name.as_str() != "LC_ALL")', '.filter(|(name, _)| name.as_str() != "PATH")', "a child gets LC_ALL from the environment"),
    ("M57", P + "real_pipe.rs", "            .process_group(0)\n", "", "stages share the caller's process group"),
    ("M58", P + "real_pipe.rs", "OpenOptions::new().create(true).append(true).open(path)", "OpenOptions::new().create(true).write(true).truncate(true).open(path)", "an appended file is truncated"),
    ("M59", P + "real_pipe.rs", '.env("LC_ALL", plain_locale(self.locale.as_deref()));', '.env("LC_ALL", "C");', "the locale of the caller is not passed"),
    ("M60", P + "real_pipe.rs", "        command.arg0(name).args(&stage.argv.as_slice()[1..]).env_clear();", "        command.arg0(name).args(&stage.argv.as_slice()[1..]);", "a stage inherits the whole environment"),
    # magent#361: the cadence gate in seconds, the host slot, the disk floor, the catch-up spread and the second failure file.
    ("M91", R + "cadence.rs", "    if age >= min_secs || age.saturating_add(facts.tolerance) >= min_secs {", "    if age / SECONDS_PER_HOUR >= min_hours {", "the gate compares whole hours again, so a 2 h minimum skips at 1 h 56 m"),
    ("M92", R + "cadence.rs", "age.saturating_add(facts.tolerance) >= min_secs", "age >= min_secs", "the timer's tolerance is ignored"),
    ("M93", R + "limits.rs", "    jitter.0.saturating_add(jitter.1.unwrap_or(0))\n}\n\n/// Whether a start", "    jitter.0\n}\n\n/// Whether a start", "the gate counts the delay and not the accuracy"),
    ("M94", R + "limits.rs", "pub const DEFAULT_ACCURACY_SECONDS: i64 = 60;", "pub const DEFAULT_ACCURACY_SECONDS: i64 = 0;", "an unreadable accuracy counts as 0 for the catch-up, not systemd's 60 s"),
    ("M95", R + "limits.rs", "    late > jitter.0.saturating_add(jitter.1.unwrap_or(DEFAULT_ACCURACY_SECONDS))", "    late >= jitter.0.saturating_add(jitter.1.unwrap_or(DEFAULT_ACCURACY_SECONDS))", "a start exactly on the jitter is a catch-up"),
    ("M96", R + "pass/host_limits.rs", "            if self.flock_slot(&[\"-n\"]) {\n                return Ok(());", "            if self.flock_slot(&[\"-n\"]) {\n                self.host_slot = None;\n                return Ok(());", "the slot is released the moment it is taken"),
    ("M97", R + "pass/host_limits.rs", "        self.disk_floor_one(\"the state directory\", &state, limits.min_free_gib, \"MIN_FREE_GIB\")?;", "        self.disk_floor_one(\"the state directory\", Path::new(\"/\"), limits.min_free_gib, \"MIN_FREE_GIB\")?;", "the floor of the state directory is read on /"),
    ("M98", R + "pass/host_limits.rs", "self.shell_value(\"TMPDIR\").unwrap_or_else(|| \"/tmp\".to_string())", "\"/tmp\".to_string()", "the floor is read on /tmp whatever TMPDIR says"),
    ("M99", R + "limits.rs", "    u128::from(avail_kib) >= u128::from(min_free_gib) * KIB_PER_GIB", "    u128::from(avail_kib) > u128::from(min_free_gib) * KIB_PER_GIB", "exactly MIN_FREE_GIB free stops the run"),
    ("M100", R + "limits.rs", "pub const KIB_PER_GIB: u128 = 1_048_576;", "pub const KIB_PER_GIB: u128 = 1_000_000;", "a GiB is a million KiB"),
    ("M101", R + "pass/setup.rs", "        if !self.show {\n            self.host_limits_check()?;\n        }\n", "", "the host limits are never checked"),
    ("M102", R + "pass/setup.rs", "        if !self.show {\n            self.host_limits_check()?;\n        }\n", "        self.host_limits_check()?;\n", "a preview checks the host limits"),
    ("M103", R + "pass/locked.rs", "        self.disk_floor()?;\n", "", "the disk floor is never read"),
    ("M104", R + "pass/locked.rs", "        self.take_host_slot()?;\n", "", "no host slot is taken"),
    ("M105", R + "pass/locked.rs", "        self.catchup_wait()?;\n", "", "a catch-up never waits"),
    ("M106", R + "pass/host_limits.rs", "            self.lock_deadline = self.now().saturating_add(wait);", "            self.lock_deadline = self.now();", "the deadline is read as now, so the slot never waits"),
    ("M107", R + "pass/host_limits.rs", "        let left = self.lock_deadline.saturating_sub(self.now());", "        let left = self.lock_wait.parse::<i64>().unwrap_or(0);", "the wait for the slot spends a whole LOCK_WAIT again"),
    ("M108", R + "pass/setup.rs", "        if self.write_second_failure(&second, &line) {", "        if !line.is_empty() && false {", "the second failure file is never written"),
    ("M109", R + "pass/setup.rs", "            .shell_value(\"XDG_RUNTIME_DIR\")\n            .or_else(|| self.shell_value(\"TMPDIR\"))", "            .shell_value(\"TMPDIR\")\n            .or_else(|| self.shell_value(\"XDG_RUNTIME_DIR\"))", "the second failure file prefers TMPDIR to the runtime directory"),
    ("M110", R + "pass/setup.rs", "        if self.exec.capture(&[&helper, \"failed\", &task, message, &log], &[]).ok() {\n            return;\n        }", "        if false {\n            return;\n        }", "the second failure file is written even when the helper recorded the marker"),
    ("M111", R + "limits.rs", "    u64::try_from(hash % u128::from(max_runs.max(1))).unwrap_or(0) + 1", "    u64::try_from(hash % u128::from(max_runs.max(1))).unwrap_or(0)", "the queue slot is 0-based"),
    ("M112", R + "limits.rs", "hash % (u128::from(spread) + 1)", "hash % (u128::from(spread) + 2)", "the offset can exceed the spread"),
    ("M113", R + "limits.rs", "(hash ^ u32::from(byte)).wrapping_mul(FNV_PRIME)", "hash.wrapping_mul(FNV_PRIME) ^ u32::from(byte)", "the hash is FNV-1, not FNV-1a"),
    ("M114", R + "limits.rs", "    while !exists(&probe) && probe != Path::new(\"/\") && probe != Path::new(\".\") {", "    while false && !exists(&probe) && probe != Path::new(\"/\") && probe != Path::new(\".\") {", "df is asked about a path that does not exist"),
    ("M115", R + "pass/host_limits.rs", "        for slot in 1..=max_runs {", "        for slot in 1..max_runs {", "the last slot is never tried"),
    ("M116", R + "limits.rs", "    let avail_kib = fields.get(3).and_then(|field| digits(field));", "    let avail_kib = fields.get(2).and_then(|field| digits(field));", "the Used column is read as the free space"),
    ("M117", R + "limits.rs", "    if rest > half || (rest == half && tenths % 2 == 1) {", "    if rest >= half {", "free space rounds half up, not half to even"),
    ("M118", R + "limits.rs", "    if text.starts_with('0') {\n        return None;\n    }", "", "a leading zero is a whole number"),
    ("M119", R + "limits.rs", "    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {", "    if !text.bytes().all(|byte| byte.is_ascii_digit()) {", "an empty limit is read as the largest number"),
    ("M120", R + "pass/host_limits.rs", "            row.mount,\n            path.display()\n        ));\n        Err(Stop(75))", "            row.mount,\n            path.display()\n        ));\n        Err(Stop(1))", "a disk below the floor exits 1, not 75"),
    ("M121", R + "pass/host_limits.rs", "self.exec.capture(&[\"df\", \"-Pk\", \"--\", &probe.to_string_lossy()], &[])", "self.exec.capture(&[\"df\", \"-k\", \"--\", &probe.to_string_lossy()], &[])", "df is not asked for the portable format"),
    ("M122", R + "pass/host_limits.rs", "        if self.host().on_path(\"podman\") {", "        if !self.host().on_path(\"podman\") {", "the podman storage is checked only where there is no podman"),
    ("M123", R + "pass/host_limits.rs", "            Some(dir) => PathBuf::from(dir),\n            None => {", "            Some(_) => PathBuf::from(self.exec.env.get(\"HOME\").unwrap_or_default()).join(\".local/state\"),\n            None => {", "the slots ignore XDG_RUNTIME_DIR"),
    ("M124", R + "lock.rs", "pub const SLOT_FD: i32 = 8;", "pub const SLOT_FD: i32 = 7;", "the slot lives on descriptor 7"),
    ("M125", R + "pass/host_limits.rs", "        // The descriptor is the slot: a slot still open would read as a taken descriptor.\n        self.host_slot = None;\n", "", "a slot still open is not released before the next is opened"),
    ("M126", R + "pass/host_limits.rs", "            && self.flock_slot(&[\"-w\", &left.to_string()])", "            && self.flock_slot(&[\"-n\"])", "the queue for the slot does not wait"),
    ("M127", R + "pass/setup.rs", "                self.bash_error(298, &what);\n", "", "the failure file that cannot be opened is not named"),
    ("M128", "../lib/failure-shapes.json", '"id": "enospc",\n      "class": "needs_human",', '"id": "enospc",\n      "class": "transient",', "a full disk is classed as a cause the next slot retries"),
    ("M129", R + "pass/host_limits.rs", "        if min_free.len() > limits::MIN_FREE_GIB_DIGITS {", "        if false && min_free.len() > limits::MIN_FREE_GIB_DIGITS {", "a floor above the cap is not refused"),
    ("M130", R + "pass.rs", '        if self.task == "land" && !self.show {\n', '        if self.task == "land" {\n', "a preview of the land task runs it"),
    ("M131", R + "pass.rs", "        self.say_err(&err);\n        Err(Stop(done.rc))\n", "        self.say_err(&err);\n        Err(Stop(0))\n", "the land task ends with success whatever the helper said"),
    ("M132", R + "pass.rs", '        let helper = self.required("HELPER", 105)?;\n', '        let helper = self.var("HELPER").unwrap_or_default().to_string();\n', "the land task runs with no helper named"),
    ("M133", R + "pass.rs", '        let done = self.exec.capture(&[&helper, "land"], &[]);\n', '        let done = self.exec.capture(&[&helper, "status"], &[]);\n', "the land task runs another verb of the helper"),
    # the spend guard (magent#358)
    ("B01", R + "pass/spend.rs", '        (0, "ok") | (3, "stop") => {}', '        (0, "ok") | (3, "stop") | (0, "stop") => {}', "a 0 that says stop is read as a clear"),
    ("B02", R + "pass/spend.rs", "        if message.is_empty() {", "        if false {", "a stop with no sentence stops anyway, with nothing to record"),
    ("B03", R + "pass/spend.rs", "    if !is_cap_shape(&cap) {", "    if false {", "an ok with no cap lets the run start uncapped"),
    ("B04", R + "pass/spend.rs", '                self.export("MAINTAINER_RUN_BUDGET_USD", &cap);\n', "", "the cap never reaches the backend"),
    ("B05", R + "pass/locked.rs", "        self.spend_guard()?;\n", "", "no model task asks the guard"),
    ("B06", R + "pass/locked.rs", "        self.spend_guard()?;\n        self.write_lease();\n", "        self.write_lease();\n        self.spend_guard()?;\n", "the lease is written before the guard decides"),
    ("B07", R + "pass.rs", "        self.judge_spend();\n", "", "no run is judged for what it spent"),
    ("B08", R + "pass/spend.rs", "                self.record_budget_stop(&message);\n                self.cost_raise(&answer, &message);\n                Err(Stop(75))", "                self.record_budget_stop(&message);\n                self.cost_raise(&answer, &message);\n                Err(Stop(1))", "a stop exits 1 and raises the unit's failure popup"),
    ("B09", R + "pass/spend.rs", "        Stop(78)\n", "        Stop(1)\n", "a refusal exits 1, not 78"),
    ("B10", R + "pass/spend.rs", '        if level == "100" {', '        if level == "10" {', "the stop popup is never critical"),
    ("B11", R + "pass/spend.rs", '        } else if !level.is_empty() && level != "none" {', "        } else if !level.is_empty() {", "an alert of none raises a popup"),
    ("B12", R + "pass/spend.rs", '            self.append_log(&format!("{text}\\n"));\n', "", "the 80 percent text is not in the log"),
    ("B13", R + "pass/spend.rs", "        self.tee(message);\n        self.record_failure(message);", "        self.tee(message);", "a stop leaves no failure marker"),
    ("B14", R + "pass/spend.rs", "        self.tee(message);\n        self.record_failure(message);", "        self.record_failure(message);", "a stop is not on standard error or in the log"),
    ("B15", R + "humanise.rs", '} else if raw.starts_with("cost guard:") {', '} else if raw.contains("cost guard:") {', "a message that merely mentions the guard gets its fix"),
    ("B16", R + "pass/spend.rs", "        .find_map(|line| line.strip_prefix(prefix.as_str()))", "        .filter_map(|line| line.strip_prefix(prefix.as_str()))\n        .last()", "the last field wins, not the first"),
    ("B17", R + "pass/spend.rs", '        let first = answer.lines().next().unwrap_or("");', '        let first = answer.lines().last().unwrap_or("");', "the reason is the last line, not the first"),
    ("B18", R + "pass/spend.rs", '        if !self.host().on_path("python3") {', "        if false {", "a search path with no python3 reads the clock and asks"),
    ("B19", R + "pass/spend.rs", "        argv.extend([self.profile.clone(), self.task.clone()]);", "        argv.extend([self.task.clone(), self.profile.clone()]);", "the guard is told the task as the profile"),
    ("B20", R + "pass/spend.rs", '                self.cost_raise(&answer, "");\n', "", "the 80 percent alert is never raised"),
    ("B21", R + "pass/spend.rs", "    if !std::fs::metadata(&guard).is_ok_and(|meta| meta.is_file()) {", "    if false {", "a tree with no guard script starts the run"),
    # the floor of the temporary directory and the log of what fills a mount (2026-12-08)
    ("T01", R + "pass/host_limits.rs", '            limits.min_free_tmp_gib,\n            "MIN_FREE_TMP_GIB",', '            limits.min_free_gib,\n            "MIN_FREE_TMP_GIB",', "TMPDIR is held to MIN_FREE_GIB again"),
    ("T02", R + "pass/host_limits.rs", '"the state directory", &state, limits.min_free_gib, "MIN_FREE_GIB"', '"the state directory", &state, limits.min_free_tmp_gib, "MIN_FREE_GIB"', "the state directory is held to the temporary floor"),
    ("T03", R + "pass/host_limits.rs", "        let floor_text = self.var(setting).unwrap_or_default().to_string();", '        let floor_text = self.var("MIN_FREE_GIB").unwrap_or_default().to_string();', "a refusal quotes MIN_FREE_GIB whichever floor stopped the run"),
    ("T04", R + "pass/host_limits.rs", "        if min_free_tmp.len() > limits::MIN_FREE_GIB_DIGITS {", "        if false && min_free_tmp.len() > limits::MIN_FREE_GIB_DIGITS {", "a temporary floor above the cap is not refused"),
    ("T05", R + "pass/host_limits.rs", "limits::positive(&min_free_tmp)", "limits::digits(&min_free_tmp)", "a temporary floor of 0 or 010 is a number"),
    ("T06", R + "pass/host_limits.rs", "b.0.cmp(&a.0)", "a.0.cmp(&b.0)", "the smallest entries are named, not the largest"),
    ("T07", R + "pass/host_limits.rs", "then_with(|| a.1.as_bytes().cmp(b.1.as_bytes()))", "then_with(|| b.1.as_bytes().cmp(a.1.as_bytes()))", "equal sizes come out in reverse name order"),
    ("T08", R + "pass/host_limits.rs", "            .filter(|(_, path)| *path != shown)\n", "", "the directory itself is named as its own largest entry"),
    ("T09", R + "pass/host_limits.rs", "            .take(4)", "            .take(5)", "five entries are named"),
    ("T10", R + "pass/host_limits.rs", "        let text = done.stdout_text();\n", "        if !done.ok() {\n            return None;\n        }\n        let text = done.stdout_text();\n", "a du that exits 1 on one unreadable subdirectory is discarded"),
    ("T11", R + "pass/host_limits.rs", 'self.exec.capture(&["timeout", "10", "du",', 'self.exec.capture(&["timeout", "99", "du",', "du is given 99 seconds"),
    ("T12", R + "pass/host_limits.rs", "        if let Some(hogs) = self.disk_hogs(&probe) {", "        if let Some(hogs) = self.disk_hogs(&probe).filter(|_| false) {", "a refusal never says what fills the mount"),
    ("T13", R + "pass/host_limits.rs", "        (!top.is_empty()).then(|| top.join(\", \"))", "        Some(top.join(\", \"))", "a du that says nothing still writes a line"),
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
    """dest/rust is the workspace; dest/lib is lib/, which the lifecycle tests copy from."""
    if dest.exists():
        shutil.rmtree(dest)
    shutil.copytree(RUST, dest / "rust", ignore=shutil.ignore_patterns("target", "__pycache__"), symlinks=True)
    shutil.copytree(RUST.parent / "lib", dest / "lib", symlinks=True)


def touch_all(root):
    now = time.time()
    for path in Path(root).rglob("*"):
        if path.is_file():
            os.utime(path, (now, now))


def cap():
    resource.setrlimit(resource.RLIMIT_AS, (12 << 30, 12 << 30))


def cargo_test(copy, target, timeout):
    env = dict(os.environ)
    env.update({"CARGO_TARGET_DIR": str(target), "CARGO_TERM_COLOR": "never", "CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS", "2"),
                "PYTHONDONTWRITEBYTECODE": "1"})
    # Popen in a session of its own, so a timeout kills the whole group: killing only cargo
    # leaves a hung test binary alive (the reviewer of the first version found it).
    proc = subprocess.Popen(["cargo", "test", "-p", "mx-run", "-p", "mx-ports", "--locked", "--offline", "--no-fail-fast"], cwd=copy / "rust",
                            env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, preexec_fn=cap, start_new_session=True)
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
    if "Compiling mx-run" not in out and "Compiling mx-ports" not in out:
        return "NOT_REBUILT", names, passed, failed, out
    return ("RED" if failed else "GREEN"), names, passed, failed, out


def first_failure_kind(out, name):
    """How the named test failed: `assert` for an assertion macro, else the first line of its panic.

    `assert!(cond, "message")` panics with the message alone, so the macro is read from the source
    line the panic names, not from the text.
    """
    if name == "-":
        return "-"
    short = name.split("::")[-1]
    match = re.search(r"^---- (?:\S*::)?%s stdout ----\n(.*?)(?=^---- |^failures:|\Z)" % re.escape(short), out, re.M | re.S)
    if not match:
        return "unread"
    block = match.group(1)
    lines = block.splitlines()
    panic = next((i for i, line in enumerate(lines) if "panicked at" in line), None)
    if panic is None or panic + 1 >= len(lines):
        return "unread"
    message = lines[panic + 1].strip()
    if message.startswith("assertion"):
        return "assert"
    where = re.search(r"panicked at (\S+?):(\d+):\d+:", lines[panic])
    if where:
        for base in (RUST, RUST / "crates" / "mx-run", RUST / "crates" / "mx-ports"):
            source = base / where.group(1)
            if source.is_file():
                text = source.read_text().splitlines()
                at = int(where.group(2)) - 1
                if 0 <= at < len(text) and text[at].lstrip().startswith(("assert!(", "assert_eq!(", "assert_ne!(")):
                    return "assert"
                break
    return "panic: " + message[:60]


def check_anchors():
    bad = 0
    for mid, rel, old, new, note in MUTANTS:
        text = (RUST / rel).read_text()
        n = text.count(old)
        if n != 1 or old == new:
            print("%s: the old text occurs %d times in %s" % (mid, n, rel))
            bad += 1
    print("anchors: %d mutants, %d bad" % (len(MUTANTS), bad))
    return bad == 0


def main():
    args = sys.argv[1:]
    if args == ["--check"]:
        sys.exit(0 if check_anchors() else 1)
    scratch = Path(os.environ.get("MX_SCRATCH", Path.home() / ".cache" / "magent-wt-scratch")) / "mx-run-mutants"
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
        if status != "GREEN" or passed < 150:
            print(out[-2500:])
            sys.exit("mutants: the pristine control is not green with the full suite")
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
        how = first_failure_kind(out, first)
        # Put the file back from the pristine copy and compare it with the checkout's: the
        # mutant must leave nothing behind that the next mutant, or the green control, could see.
        shutil.copy2(pristine / "rust" / rel, path)
        restored = "match" if sha(path) == before_hash == sha(RUST / rel) else "MISMATCH"
        if restored != "match":
            survivors.append((mid, "restore " + restored))
        rows.append((mid, rel.split("/")[-1], note, outcome, failed, first, how, restored))
        print("%-4s %-14s %-8s %3d red  %s  (%s)  restore %s  [%s]" % (mid, rel.split("/")[-1], outcome, failed, first, how, restored, note), flush=True)
    after = control("after")
    live_after = tree_hash(RUST)
    pristine_after = tree_hash(pristine)
    print()
    print("| # | File | Mutation | Result | Tests red | First named test that went red | How it failed | Restore hash |")
    print("|---|---|---|---|---|---|---|---|")
    for mid, name, note, outcome, failed, first, how, restored in rows:
        print("| %s | %s | %s | %s | %d | `%s` | %s | %s |" % (mid, name, note, outcome, failed, first, how, restored))
    print()
    print("mutants: %d run, %d killed, %d not killed %s" % (len(rows), killed, len(survivors), survivors))
    print("mutants: pristine control %d passed before, %d after; checkout tree hash %s; pristine copy hash %s"
          % (before, after, "unchanged" if live_before == live_after else "CHANGED", "unchanged" if pristine_hash == pristine_after else "CHANGED"))
    ok = live_before == live_after and pristine_hash == pristine_after and before == after and not survivors
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
