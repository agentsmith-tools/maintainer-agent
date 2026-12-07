//! Lines 159 to 368 of `run.sh`: the stamp, the log, `PATH`, the notification and
//! the alert, the choice of backend, the rehearsal wall, the version stamp and the
//! checks a backend must pass before anything is locked.

#[allow(
    clippy::wildcard_imports,
    reason = "the steps of one pass are split over files and share one vocabulary"
)]
use super::*;
use mx_profile::overdue::{self, Systemd};

/// The mtime of a path in whole seconds, when it passes `keep` (the shell test `-f`, `-d` or
/// `-e` that the bash puts in front of its `stat`).
pub(super) fn mtime_secs(path: &Path, keep: fn(&std::fs::Metadata) -> bool) -> Option<i64> {
    let meta = std::fs::metadata(path).ok().filter(keep)?;
    let since = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(since.as_secs()).ok()
}

/// `touch -d "@$when" path`: creates the file when it is missing and sets its mtime.
pub(super) fn touch_at(path: &Path, when: i64) -> std::io::Result<()> {
    let file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    let at = std::time::UNIX_EPOCH
        + std::time::Duration::from_secs(u64::try_from(when.max(0)).unwrap_or(0));
    file.set_modified(at)
}

/// `overdue::Systemd` over the run's own process port.
struct RunSystemd<'a> {
    exec: &'a Exec,
}

impl RunSystemd<'_> {
    /// The text of a call that succeeded, or the first line of why it did not, the way the
    /// bash reads `$(cmd 2>&1)`.
    fn answer(&self, argv: &[&str]) -> Result<String, String> {
        let done = self.exec.capture(argv, &[]);
        if done.ok() {
            return Ok(done.stdout_text());
        }
        let program = argv[0];
        let said =
            if done.started { done.merged() } else { format!("{program}: command not found") };
        Err(format!("{program} exited {}: {}", done.rc, said.lines().next().unwrap_or("")))
    }
}

impl Systemd for RunSystemd<'_> {
    fn show(&self, unit: &str, props: &[&str]) -> Result<String, String> {
        let mut argv = vec!["systemctl", "--user", "show", "--timestamp=unix", unit];
        for prop in props {
            argv.push("-p");
            argv.push(prop);
        }
        self.answer(&argv)
    }

    fn calendar(&self, spec: &str, now: i64) -> Result<String, String> {
        let iterations = format!("--iterations={}", overdue::ITERATIONS);
        let base = format!("--base-time=@{now}");
        self.answer(&["systemd-analyze", "calendar", &iterations, &base, spec])
    }
}

/// `sed -n 's/^KEY=//p'` over a file's text, read by a command substitution: the
/// matching lines joined by newlines, NUL bytes dropped, trailing newlines gone.
#[must_use]
pub fn stamp_value(text: &[u8], key: &str) -> String {
    let prefix = format!("{key}=");
    let lines: Vec<String> = text
        .split(|byte| *byte == b'\n')
        .filter_map(|line| line.strip_prefix(prefix.as_bytes()))
        .map(text_of)
        .collect();
    lines.join("\n").replace('\0', "").trim_end_matches('\n').to_string()
}

impl Pass<'_, '_> {
    /// The time stamp, the log path and the `PATH` prefix (lines 159 to 173).
    ///
    /// `~/.cargo/bin` too: rustup puts the toolchain there and a systemd user unit
    /// does not read the shell profile that adds it.
    pub fn prepare(&mut self) -> Flow {
        let stamp = self.exec.capture(&["date", "+%Y-%m-%dT%H-%M"], &[]).stdout_text();
        let log = if self.show {
            // A preview leaves no trace.
            PathBuf::from("/dev/null")
        } else {
            let logs = self.state_dir.join("logs");
            drop(std::fs::create_dir_all(&logs));
            let log = logs.join(format!("{stamp}-{}.log", self.task));
            self.logs_dir = Some(logs);
            log
        };
        shared(&self.shared).log = log;
        let home = self.exec.env.get("HOME").unwrap_or_default().to_string();
        let old = self.exec.env.get("PATH").unwrap_or(DEFAULT_PATH).to_string();
        let path = format!("{home}/.local/bin:{home}/.cargo/bin:{old}");
        self.export("PATH", &path);
        let locale = self.exec.locale.clone();
        self.exec.adapters = (self.svc.adapters)(OsStr::new(&path), locale);
        self.lock_wait = self.var_or("LOCK_WAIT", "3600").to_string();
        self.helper = self.var("HELPER").unwrap_or_default().to_string();
        Ok(())
    }

    /// `session_display`: the display, asked for rather than assumed.
    fn session_display(&self) -> String {
        let who = match self.exec.env.non_empty("USER") {
            Some(user) => user.to_string(),
            None => self.exec.capture(&["id", "-un"], &[]).stdout_text(),
        };
        let user_display =
            self.exec.capture(&["loginctl", "show-user", &who, "-p", "Display", "--value"], &[]);
        let session = user_display.stdout_text();
        let display = self
            .exec
            .capture(&["loginctl", "show-session", &session, "-p", "Display", "--value"], &[])
            .stdout_text();
        if display.is_empty() {
            self.exec.env.non_empty("DISPLAY").unwrap_or(":0").to_string()
        } else {
            display
        }
    }

    /// `notify`: one shape for the failure and the success alike. A headless host
    /// has nobody to tell, and the test suite must never reach a real desktop.
    pub(super) fn notify(&mut self, urgency: &str, title: &str, body: &str) {
        if self.exec.env.get("MAINTAINER_NOTIFY").unwrap_or("on") == "off" {
            return;
        }
        let display = self.session_display();
        let uid = self.exec.capture(&["id", "-u"], &[]).stdout_text();
        let bus = format!("unix:path=/run/user/{uid}/bus");
        let done = self.exec.capture(
            &["notify-send", "-u", urgency, "-a", "maintainer", title, body],
            &[("DISPLAY", &display), ("DBUS_SESSION_BUS_ADDRESS", &bus)],
        );
        put(self.svc.out, &done.stdout);
    }

    /// `printf '%s\n' "$1" | tee -a "$log" >&2`.
    pub(super) fn tee(&mut self, message: &str) {
        let line = format!("{message}\n");
        self.say_err(&line);
        self.append_log(&line);
    }

    /// `record_failure`: `$HELPER failed task message log`, whose own output is discarded. The
    /// marker lives in the state directory, which is the disk that fills (magent#361), so a
    /// write the helper cannot make goes to a second file under the runtime directory, a tmpfs,
    /// and standard error names where it went.
    pub(super) fn record_failure(&mut self, message: &str) {
        let log = self.log().to_string_lossy().into_owned();
        let (helper, task) = (self.helper.clone(), self.task.clone());
        if self.exec.capture(&[&helper, "failed", &task, message, &log], &[]).ok() {
            return;
        }
        let second = self.second_failure_file();
        let line = format!("{} {}/{} {message}\n", self.date_iso(), self.profile, self.task);
        if self.write_second_failure(&second, &line) {
            self.say_err(&format!(
                "run.sh: could not even record the failure marker; wrote it to {} instead\n",
                second.display()
            ));
        } else {
            self.say_err(&format!(
                "run.sh: could not even record the failure marker, and could not write it to {} either\n",
                second.display()
            ));
        }
    }

    /// `printf ... >>"$second" 2>/dev/null`: whether the line was written. A file that cannot be
    /// opened is named by the shell (line 294 of `run.sh`) before `2>/dev/null` takes effect, so
    /// the reason is printed; a write that fails after the open is silent, as it is there.
    fn write_second_failure(&mut self, second: &Path, line: &str) -> bool {
        use std::io::Write;
        match std::fs::OpenOptions::new().create(true).append(true).open(second) {
            Ok(mut file) => file.write_all(line.as_bytes()).is_ok(),
            Err(error) => {
                let what = format!("{}: {}", second.display(), crate::lock::os_text(&error));
                self.bash_error(294, &what);
                false
            }
        }
    }

    /// `${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}/maintainer-failed.log`.
    fn second_failure_file(&self) -> PathBuf {
        let dir = self
            .shell_value("XDG_RUNTIME_DIR")
            .or_else(|| self.shell_value("TMPDIR"))
            .unwrap_or_else(|| "/tmp".to_string());
        PathBuf::from(dir).join("maintainer-failed.log")
    }

    /// `${NAME:-}` of the shell: what the profile left, else what the caller passed, and nothing
    /// when it is unset or empty.
    pub(super) fn shell_value(&self, name: &str) -> Option<String> {
        self.var(name)
            .filter(|value| !value.is_empty())
            .or_else(|| self.exec.env.non_empty(name))
            .map(str::to_string)
    }

    pub(super) fn body_for(&self, message: &str) -> String {
        let human = humanise(message, &self.lock_wait, &self.gh_account);
        let log = format!("log  {}", self.log().display());
        toast_body(&[&human, &log])
    }

    /// A failure that retries itself, reported without interrupting anybody.
    ///
    /// 2026-09-08 produced six unit failures and up to twelve critical popups,
    /// because each alerted twice. The record is unchanged and only the urgency
    /// drops, because a critical popup six times a day for a condition that heals
    /// itself teaches you to dismiss the one that matters.
    pub(super) fn alert_transient(&mut self, message: &str) {
        self.tee(message);
        self.record_failure(message);
        let title = format!("maintainer · {} {} · will retry", self.profile, self.task);
        let body = self.body_for(message);
        self.notify("low", &title, &body);
    }

    /// The alert: the disk first, then the desktop, then whatever the site uses.
    pub(super) fn alert(&mut self, message: &str) {
        self.tee(message);
        // A preview reports the refusal and stops there: recording it would mark
        // the task failed until the next real success.
        if self.show {
            return;
        }
        self.record_failure(message);
        let title = format!("maintainer · {} {} · FAILED", self.profile, self.task);
        let body = self.body_for(message);
        self.notify("critical", &title, &body);
        let hook = self.var_or("MAINTAINER_ALERT_CMD", "").to_string();
        if hook.is_empty() {
            return;
        }
        let task = format!("{}/{}", self.profile, self.task);
        let log = self.log();
        let log_text = log.to_string_lossy().into_owned();
        let argv0 = self.argv0.clone();
        let rc = self.exec.to_log(
            &["sh", "-c", &hook, &argv0, message],
            &[("MAINTAINER_ALERT_TASK", &task), ("MAINTAINER_ALERT_LOG", &log_text)],
            &log,
        );
        if rc != 0 {
            // Failure here is reported and never fatal: an alert path that can
            // abort a run is worse than no alert path.
            self.append_log(
                "run.sh: MAINTAINER_ALERT_CMD failed; the marker and the log still stand\n",
            );
        }
    }

    // ----- the overdue check (magent#335) ----------------------------------------

    /// `maintainer_overdue_session`: `command -v systemctl` and a user session that answers.
    fn systemd_session(&self) -> bool {
        self.host().on_path("systemctl")
            && self.exec.capture(&["systemctl", "--user", "show-environment"], &[]).ok()
    }

    /// `overdue_check`: judges every other task of the profile with the decision
    /// maintainer-doctor uses, tells the desktop, and keeps the findings for the report.
    /// Without a systemd user session there are no timers to read and the doctor says so.
    fn overdue_check(&mut self) {
        let tasks = self.var("TASKS").unwrap_or_default().to_string();
        if tasks.is_empty() || !self.systemd_session() {
            return;
        }
        let now = self.now();
        let state = self.state_dir.join("state");
        let stamps = PathBuf::from(self.exec.env.get("HOME").unwrap_or_default())
            .join(".local/share/systemd/timers");
        let last = |task: &str| {
            mtime_secs(&state.join(format!("last-{task}.json")), std::fs::Metadata::is_file)
        };
        let checked = |task: &str| {
            mtime_secs(&state.join(format!("checked-{task}.json")), std::fs::Metadata::is_file)
        };
        let stamp = |task: &str| {
            let unit = overdue::timer_unit(&self.profile, task);
            mtime_secs(&stamps.join(format!("stamp-{unit}")), |_| true)
        };
        let disk = overdue::Disk {
            now,
            last: &last,
            checked: &checked,
            stamp: &stamp,
            state_dir: mtime_secs(&self.state_dir, std::fs::Metadata::is_dir),
        };
        let min_of =
            |task: &str| self.var(&format!("MIN_HOURS_{task}")).unwrap_or_default().to_string();
        let sys = RunSystemd { exec: &self.exec };
        let rows = overdue::scan(&tasks, &min_of, &self.profile, Some(&self.task), &disk, &sys);
        for row in rows.iter().filter(|row| row.is_finding()) {
            let text = overdue::text(row);
            self.append_log(&format!("overdue: {text}\n"));
            self.overdue_lines.push(text.clone());
            if self.overdue_claim(&row.task) {
                self.overdue_alert(&row.task, &text, &row.unit);
            } else {
                self.append_log(&format!(
                    "overdue: {} was reported less than a day ago, so no popup\n",
                    row.task
                ));
            }
        }
    }

    /// `maintainer_timer_jitter`: the delay and the accuracy of this task's timer in whole seconds,
    /// read in one `systemctl show`. `(0, None)` when the timer cannot be read.
    pub(super) fn timer_jitter(&self) -> (i64, Option<i64>) {
        if !self.host().on_path("systemctl") {
            return (0, None);
        }
        let unit = overdue::timer_unit(&self.profile, &self.task);
        let shown = self.exec.capture(
            &[
                "systemctl",
                "--user",
                "show",
                "--timestamp=unix",
                &unit,
                "-p",
                "RandomizedDelayUSec",
                "-p",
                "AccuracyUSec",
            ],
            &[],
        );
        if !shown.ok() {
            return (0, None);
        }
        limits::timer_jitter(&shown.stdout_text())
    }

    /// `maintainer_gate_tolerance`: the seconds this task's timer may fire early or late of the
    /// time it was set for, `RandomizedDelaySec` plus `AccuracySec`. 0 when the timer cannot be
    /// read, which leaves the cadence gate as it always was.
    pub(super) fn gate_tolerance(&self) -> i64 {
        limits::gate_tolerance(self.timer_jitter())
    }

    /// `record_check`: `state/checked-<task>.json`, the last time a run looked at the task and did
    /// not start it. Written beside `last-<task>.json`, never over it, with the clock the gate used.
    /// A write that fails costs the line "last check" in a finding and nothing else.
    pub(super) fn record_check(&self, now: i64, why: &str) {
        let dir = self.state_dir.join("state");
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let file = dir.join(format!("checked-{}.json", self.task));
        let tmp = dir.join(format!("checked-{}.json.{}.tmp", self.task, std::process::id()));
        let body = format!("{{\"task\": \"{}\", \"skipped\": \"{why}\"}}\n", self.task);
        let written = std::fs::write(&tmp, body)
            .and_then(|()| touch_at(&tmp, now))
            .and_then(|()| std::fs::rename(&tmp, &file));
        if written.is_err() {
            drop(std::fs::remove_file(&tmp));
        }
    }

    /// A popup for a task goes out at most once a day. The mark is the mtime of
    /// `state/overdue-<task>.notified`, stamped with the clock the decision used. There is no
    /// lock: two runs that start in the same second can both pass and raise one popup each.
    fn overdue_claim(&mut self, task: &str) -> bool {
        let dir = self.state_dir.join("state");
        let mark = dir.join(format!("overdue-{task}.notified"));
        let now = self.now();
        let last = mtime_secs(&mark, std::fs::Metadata::is_file).map(|at| now - at);
        if !overdue::notify_due(last) {
            return false;
        }
        // A mark that cannot be written costs a popup per run, which beats a swallowed one.
        drop(std::fs::create_dir_all(&dir));
        if touch_at(&mark, now).is_err() {
            self.append_log(&format!(
                "run.sh: could not record the overdue popup for {task} in {}\n",
                mark.display()
            ));
        }
        true
    }

    /// The same critical popup as a failure, and the same site hook, for an overdue task.
    fn overdue_alert(&mut self, task: &str, text: &str, unit: &str) {
        let title = format!("maintainer · {} {task} · OVERDUE", self.profile);
        let fix = format!("fix  systemctl --user status {unit}");
        let log_line = format!("log  {}", self.log().display());
        self.notify("critical", &title, &toast_body(&[text, &fix, &log_line]));
        let hook = self.var_or("MAINTAINER_ALERT_CMD", "").to_string();
        if hook.is_empty() {
            return;
        }
        let who = format!("{}/{task}", self.profile);
        let log = self.log();
        let log_text = log.to_string_lossy().into_owned();
        let argv0 = self.argv0.clone();
        let rc = self.exec.to_log(
            &["sh", "-c", &hook, &argv0, text],
            &[("MAINTAINER_ALERT_TASK", &who), ("MAINTAINER_ALERT_LOG", &log_text)],
            &log,
        );
        if rc != 0 {
            self.append_log(
                "run.sh: MAINTAINER_ALERT_CMD failed; the finding is in this log and in the report\n",
            );
        }
    }

    /// The findings go on the first lines of the report once the run has closed it. Before
    /// `finish` they would hide the placeholder from the check that refuses a report nobody
    /// wrote, and would count the heading as body. The index line `finish` writes counts the
    /// report as it was then, one line per finding short of the file.
    pub(super) fn overdue_stamp_report(&mut self) {
        if self.overdue_lines.is_empty() {
            return;
        }
        let report = self.state_dir.join("runs").join(format!("{}.md", self.run_id));
        if !std::fs::metadata(&report).is_ok_and(|meta| meta.is_file()) {
            return;
        }
        let mut stamped = Vec::new();
        for line in &self.overdue_lines {
            stamped.extend_from_slice(format!("> {line}\n").as_bytes());
        }
        stamped.push(b'\n');
        let tmp = PathBuf::from(format!("{}.overdue.{}", report.display(), std::process::id()));
        let written = std::fs::read(&report).and_then(|body| {
            stamped.extend_from_slice(&body);
            std::fs::write(&tmp, &stamped)?;
            std::fs::rename(&tmp, &report)
        });
        if written.is_ok() {
            self.append_log(&format!(
                "overdue: the finding is on the first line of {}\n",
                report.display()
            ));
        } else {
            drop(std::fs::remove_file(&tmp));
            self.append_log(&format!(
                "run.sh: could not write the overdue finding into {}\n",
                report.display()
            ));
        }
    }

    // ----- lines 302 to 368 ------------------------------------------------------

    pub(super) fn backend_ctx(&self) -> BackendCtx {
        let mut vars = self.vars.clone();
        for (name, value) in &self.exported {
            vars.insert(name.clone(), value.clone());
        }
        let scripts = self.tree.root.join("scripts");
        BackendCtx {
            profile_dir: self.profile_dir.clone(),
            repo_path: self.repo_path.clone(),
            task: self.task.clone(),
            home: PathBuf::from(self.exec.env.get("HOME").unwrap_or_default()),
            scripts_dir: std::fs::metadata(&scripts).is_ok_and(|m| m.is_dir()).then_some(scripts),
            vars,
        }
    }

    pub(super) fn host(&self) -> RealHost {
        RealHost::new(OsStr::new(self.exec.env.get("PATH").unwrap_or_default()))
    }

    pub(super) fn backend(&self) -> &dyn Backend {
        self.backend.as_deref().expect("the backend was chosen before it is used")
    }

    /// Chooses the backend and checks what a rehearsal and the task need of it.
    pub fn choose_backend(&mut self) -> Flow {
        self.post = self.var_or("POST", "on").to_string();
        let post = self.post.clone();
        // Exported, because the wall governs what the agent types and not what the
        // tools it may call then do: `maintainer-repo prune` pushes branch
        // deletions from inside a script, which no deny rule can see.
        self.export("MAINTAINER_POST", &post);
        let name = self.required("BACKEND", 560)?;
        self.backend_name.clone_from(&name);
        // Decision D18: the bash joins BACKEND into a path and sources it, so a
        // name with a slash or a dot-dot reaches any file. A backend here is one of
        // the names the backends crate knows, and every other string is refused.
        let refused_name = name.contains('/') || name.contains("..");
        let found = if refused_name { None } else { (self.svc.backend)(&name) };
        let Some(backend) = found else {
            if !refused_name {
                let dir = self.tree.backend_dir.display().to_string();
                self.bash_error(560, &format!("{dir}/{name}.sh: No such file or directory"));
            }
            self.alert(&format!("no backend '{name}'"));
            return Err(Stop(64));
        };
        self.backend = Some(backend);
        self.check_rehearsal()?;
        self.stamp_version();
        self.write_header();
        self.check_backend()?;
        self.check_allowed_tasks()?;
        // What the machine allows, checked once the backend is known and before anything is
        // locked (magent#361). A preview locks nothing and starts nothing.
        if !self.show {
            self.host_limits_check()?;
        }
        Ok(())
    }

    /// A backend with no per-command control cannot honour POST=off, and a
    /// rehearsal needs its deny wall (lines 313 to 339).
    fn check_rehearsal(&mut self) -> Flow {
        let name = self.backend_name.clone();
        if !self.show && self.post == "off" && !self.backend().declares_rehearsal() {
            self.alert(&format!(
                "backend '{name}' cannot enforce POST=off (no per-command deny list); use claude or opencode"
            ));
            return Err(Stop(78));
        }
        if self.post != "off" {
            return Ok(());
        }
        let wall = self.backend().rehearsal_wall(&self.backend_ctx(), &self.host());
        match wall {
            Some(Export { name, value }) => {
                self.export(&name, &value);
                Ok(())
            }
            None if self.show => {
                self.say_err(
                    "run.sh: (preview) no rehearsal wall is rendered in this tree; a real\n",
                );
                self.say_err("        run would refuse here. ./install.sh renders it.\n");
                Ok(())
            }
            None => {
                let line = format!(
                    "run.sh: POST=off but backend '{name}' has no rehearsal wall rendered for '{}'\n        re-run ./install.sh, which renders it beside the live wall\n",
                    self.profile
                );
                self.say_err(&line);
                Err(Stop(78))
            }
        }
    }

    /// The deployed tree stamps itself at install time (lines 341 to 347).
    fn stamp_version(&mut self) {
        let file = std::fs::read(self.tree.root.join("VERSION")).unwrap_or_default();
        let version = stamp_value(&file, "version");
        let commit = stamp_value(&file, "commit");
        self.version = if version.is_empty() { "unstamped".to_string() } else { version };
        self.commit = if commit.is_empty() { "unknown".to_string() } else { commit };
        let (version, commit) = (self.version.clone(), self.commit.clone());
        self.export("MAINTAINER_VERSION", &version);
        self.export("MAINTAINER_COMMIT", &commit);
    }

    pub(super) fn date_iso(&self) -> String {
        self.exec.capture(&["date", "-Is"], &[]).stdout_text()
    }

    fn write_header(&mut self) {
        let when = self.date_iso();
        let header = format!(
            "=== run.sh {}/{} {when} ===\nmaintainer={} backend={} model={} log={}\n",
            self.profile,
            self.task,
            self.version,
            self.backend().name(),
            self.model,
            self.log().display()
        );
        self.append_log(&header);
        // Judge the other tasks of this profile before anything that needs the network:
        // a run that cannot reach GitHub exits 75, and a task is most often overdue for
        // that very reason (magent#335).
        if !self.show {
            self.overdue_check();
        }
    }

    fn check_backend(&mut self) -> Flow {
        if self.show {
            return Ok(());
        }
        let checked = self.backend().check(&self.backend_ctx(), &self.host());
        if let Err(message) = checked {
            let message = message.trim_end_matches('\n').to_string();
            let name = self.backend_name.clone();
            self.alert(&format!("backend {name} unusable: {message}"));
            return Err(Stop(1));
        }
        Ok(())
    }

    /// A backend may declare the only tasks it is fit for (lines 358 to 368).
    fn check_allowed_tasks(&mut self) -> Flow {
        let Some(allowed) = self.backend().allowed_tasks() else {
            return Ok(());
        };
        let allowed = allowed.join(" ");
        if !format!(" {allowed} ").contains(&format!(" {} ", self.task)) {
            let (name, task) = (self.backend_name.clone(), self.task.clone());
            self.alert(&format!("backend '{name}' may only run: {allowed} (refused '{task}')"));
            return Err(Stop(78));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_comes_from_the_matching_lines_only() {
        let text = b"# comment\nversion=1.2.3\ncommit=abc\nversionx=no\n";
        assert_eq!(stamp_value(text, "version"), "1.2.3");
        assert_eq!(stamp_value(text, "commit"), "abc");
        assert_eq!(stamp_value(text, "missing"), "");
    }

    #[test]
    fn two_version_lines_are_joined_as_the_command_substitution_joins_them() {
        assert_eq!(stamp_value(b"version=1\nversion=2\n", "version"), "1\n2");
    }

    #[test]
    fn an_empty_value_is_empty_and_so_reads_as_unstamped() {
        assert_eq!(stamp_value(b"version=\n", "version"), "");
    }
}
