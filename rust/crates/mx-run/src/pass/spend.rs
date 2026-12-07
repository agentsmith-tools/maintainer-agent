//! The spend guard of `run.sh` (magent#358): asked after the second cadence gate and before
//! the lease, and again once the agent has ended.
//!
//! `scripts/cost-guard.py` does the arithmetic and prints `key=value` lines. This file asks
//! it, reads the answer and acts on it, as the bash does, with the same sentences.
//!
//! A guard that cannot answer refuses. Every path that does not end in a verdict and a cap
//! ends the run with exit 78 and never lets it through: an empty answer read as "no
//! objection" is how a spend limit guards nothing. A stop exits 75, which the unit counts as
//! success, so a window that heals itself raises no second popup.

#[allow(
    clippy::wildcard_imports,
    reason = "the steps of one pass are split over files and share one vocabulary"
)]
use super::*;

/// The profile keys the guard reads, in the order of the call. A name the profile leaves
/// unset goes as `NAME=`, an empty word, and the guard decides what that means.
const COST_KEYS: [&str; 10] = [
    "COST_RUN_MAX_USD",
    "COST_DAY_MAX_USD",
    "COST_MONTH_MAX_USD",
    "COST_RUN_FLOOR_USD",
    "COST_RUN_MIN_RUNS",
    "COST_RUN_P95_FACTOR",
    "COST_HISTORY_DAYS",
    "COST_SUGGEST_FACTOR",
    "COST_ALERT_PERCENT",
    "COST_SETTLE_HOURS",
];

/// `sed -n "s/^$key=//p" | head -1`: the text after `key=` on the first line that starts with it.
fn field(answer: &str, key: &str) -> String {
    let prefix = format!("{key}=");
    answer
        .split('\n')
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .unwrap_or_default()
        .to_string()
}

/// `[[ $text =~ ^[0-9]+(\.[0-9]+)?$ ]]`: digits, and optionally a point and more digits.
fn is_cap_shape(text: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    match text.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(text),
    }
}

/// What the guard's answer lets the run do.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Spend {
    /// Over a limit: the sentence that says so, the one the log, the marker and the popup carry.
    Stop { message: String },
    /// Under both limits: the cap this run may spend, and the line the log keeps about it.
    Go { cap: String, line: String },
}

/// Reads the guard's status and its merged output. `Err` holds why the guard could not decide,
/// which the caller turns into a refusal.
pub(super) fn judge(rc: i32, answer: &str) -> Result<Spend, String> {
    if rc != 0 && rc != 3 {
        let first = answer.lines().next().unwrap_or("");
        let why = first.strip_prefix("cost-guard: ").unwrap_or(first);
        let why = if why.is_empty() { "it gave no reason" } else { why };
        return Err(format!("{why} (exit {rc})"));
    }
    // The status and the verdict have to agree: a 3 that says ok, or a 0 that says stop, is an
    // answer nobody can trust either way.
    match (rc, field(answer, "verdict").as_str()) {
        (0, "ok") | (3, "stop") => {}
        _ => return Err("its answer holds no verdict".to_string()),
    }
    if rc == 3 {
        let message = field(answer, "message");
        if message.is_empty() {
            return Err("its answer stops the run and gives no reason".to_string());
        }
        return Ok(Spend::Stop { message });
    }
    let cap = field(answer, "cap_usd");
    if !is_cap_shape(&cap) {
        return Err("its answer holds no cap".to_string());
    }
    let line = format!(
        "cost guard: ok, this run may spend {cap} USD (basis {}), the last 24 hours cost {} of {} USD, the month {} of {} USD\n",
        field(answer, "cap_basis"),
        field(answer, "day_usd"),
        field(answer, "day_max_usd"),
        field(answer, "month_usd"),
        field(answer, "month_max_usd"),
    );
    Ok(Spend::Go { cap, line })
}

impl Pass<'_, '_> {
    /// `cost_refuse`: the alert, and the exit that says the guard could not decide.
    fn cost_refuse(&mut self, why: &str) -> Stop {
        let log = self.log().display().to_string();
        self.alert(&format!(
            "cost guard: {why}. No model task starts without a decision. See {log}"
        ));
        Stop(78)
    }

    /// `cost_alert`: the desktop, then whatever the site uses, for an alert the guard says is due.
    fn cost_alert(&mut self, urgency: &str, what: &str, text: &str) {
        let title = format!("maintainer · {} {} · {what}", self.profile, self.task);
        let body = self.body_for(text);
        self.notify(urgency, &title, &body);
        let hook = self.var_or("MAINTAINER_ALERT_CMD", "").to_string();
        if hook.is_empty() {
            return;
        }
        let who = format!("{}/{}", self.profile, self.task);
        let log = self.log();
        let log_text = log.to_string_lossy().into_owned();
        let argv0 = self.argv0.clone();
        let rc = self.exec.to_log(
            &["sh", "-c", &hook, &argv0, text],
            &[("MAINTAINER_ALERT_TASK", &who), ("MAINTAINER_ALERT_LOG", &log_text)],
            &log,
        );
        if rc != 0 {
            self.append_log("run.sh: MAINTAINER_ALERT_CMD failed; the finding is in this log\n");
        }
    }

    /// `cost_raise`: the alert the answer says is due, once per day or month. `stopped` is the
    /// stop sentence, already in the log, and empty when the run goes ahead.
    fn cost_raise(&mut self, answer: &str, stopped: &str) {
        let level = field(answer, "alert");
        if level == "100" {
            self.cost_alert("critical", "SPEND LIMIT", stopped);
        } else if !level.is_empty() && level != "none" {
            let text = field(answer, "alert_text");
            self.append_log(&format!("{text}\n"));
            self.cost_alert("normal", &format!("spend at {level} percent"), &text);
        }
    }

    /// `record_budget_stop`, the seam for a hold (magent#346). A stop is recorded the way any
    /// failed task is, so `maintainer status` shows it and the next success clears it. When a
    /// held run exists, this is where the stop becomes one.
    fn record_budget_stop(&mut self, message: &str) {
        self.tee(message);
        self.record_failure(message);
    }

    /// The guard, before the lease and before any call to GitHub: a stop needs no network, and a
    /// run that is stopped must not touch the tracker.
    pub(super) fn spend_guard(&mut self) -> Flow {
        let guard = self.tree.root.join("scripts/cost-guard.py");
        if !std::fs::metadata(&guard).is_ok_and(|meta| meta.is_file()) {
            return Err(self.cost_refuse(&format!("{} is missing", guard.display())));
        }
        // The bash asks the search path before it asks the clock, and says these words, not the
        // shell's own with a script name and a line number in them.
        if !self.host().on_path("python3") {
            return Err(self.cost_refuse("python3: command not found (exit 127)"));
        }
        let state = self.state_dir.to_string_lossy().into_owned();
        let now = self.now().to_string();
        let mut argv: Vec<String> = ["python3", &guard.to_string_lossy(), "check"]
            .into_iter()
            .map(str::to_string)
            .collect();
        argv.extend([self.profile.clone(), self.task.clone()]);
        argv.extend(["--state-dir".to_string(), state, "--now".to_string(), now]);
        for key in COST_KEYS {
            argv.push(format!("{key}={}", self.var(key).unwrap_or_default()));
        }
        let words: Vec<&str> = argv.iter().map(String::as_str).collect();
        let done = self.exec.capture(&words, &[]);
        let answer = done.merged();
        match judge(done.rc, &answer) {
            Err(why) => Err(self.cost_refuse(&why)),
            Ok(Spend::Stop { message }) => {
                self.record_budget_stop(&message);
                self.cost_raise(&answer, &message);
                Err(Stop(75))
            }
            Ok(Spend::Go { cap, line }) => {
                self.append_log(&line);
                self.cost_raise(&answer, "");
                self.export("MAINTAINER_RUN_BUDGET_USD", &cap);
                Ok(())
            }
        }
    }

    /// Judges what the run spent, once the agent has ended and before the report is closed. A run
    /// that made no model call, cost nothing, or left no usage record is recorded as suspect
    /// (`state/suspect-<task>.json`, which maintainer-doctor reads), because a run that measured
    /// nothing measured nothing about its own spend. A check that cannot run is noted and never
    /// stops the close.
    pub(super) fn judge_spend(&mut self) {
        let guard = self.tree.root.join("scripts/cost-guard.py");
        let state = self.state_dir.to_string_lossy().into_owned();
        let now = self.now().to_string();
        let guard_text = guard.to_string_lossy().into_owned();
        let (profile, task, run_id) =
            (self.profile.clone(), self.task.clone(), self.run_id.clone());
        let done = self.exec.capture(
            &[
                "python3",
                &guard_text,
                "suspect",
                &profile,
                &task,
                &run_id,
                "--state-dir",
                &state,
                "--now",
                &now,
            ],
            &[],
        );
        let said = done.merged();
        if done.ok() {
            if !said.is_empty() {
                self.append_log(&format!("{said}\n"));
            }
        } else {
            self.append_log(&format!("run.sh: the suspect check failed: {said}\n"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "verdict=ok\ncap_usd=3.50\ncap_basis=history:6\nday_usd=1.5\nday_max_usd=47.01\nmonth_usd=9\nmonth_max_usd=466.27\nunknown_runs=0\nalert=none\n";

    #[test]
    fn a_field_is_the_text_after_its_name_on_the_first_line_that_starts_with_it() {
        assert_eq!(field("a=1\nb=2\na=3\n", "a"), "1");
        assert_eq!(field("xa=1\na=2", "a"), "2");
        assert_eq!(field("a=\nb=2", "a"), "");
        assert_eq!(field("nothing here", "a"), "");
        assert_eq!(field("a=b=c", "a"), "b=c");
        // `alert` is not `alert_text`.
        assert_eq!(field("alert_text=x\nalert=80", "alert"), "80");
    }

    #[test]
    fn a_cap_is_digits_and_at_most_one_point_between_digits() {
        for good in ["3", "3.5", "25.00", "007.50", "0", "0.0"] {
            assert!(is_cap_shape(good), "{good}");
        }
        for bad in ["", ".", "3.", ".5", "-3", "+3", "1e3", "3 ", " 3", "3.5.1", "abc", "3\n", "٣"]
        {
            assert!(!is_cap_shape(bad), "{bad:?}");
        }
    }

    #[test]
    fn an_ok_answer_gives_the_cap_and_the_log_line() {
        assert_eq!(
            judge(0, OK),
            Ok(Spend::Go {
                cap: "3.50".to_string(),
                line: "cost guard: ok, this run may spend 3.50 USD (basis history:6), the last 24 hours cost 1.5 of 47.01 USD, the month 9 of 466.27 USD\n".to_string(),
            })
        );
    }

    #[test]
    fn a_stop_answer_gives_its_sentence() {
        let answer = "verdict=stop\ncap_usd=3.50\nmessage=spend limit reached: x\nalert=100";
        assert_eq!(
            judge(3, answer),
            Ok(Spend::Stop { message: "spend limit reached: x".to_string() })
        );
    }

    #[test]
    fn a_status_the_guard_does_not_use_is_a_refusal_named_by_its_first_line() {
        assert_eq!(judge(7, ""), Err("it gave no reason (exit 7)".to_string()));
        assert_eq!(
            judge(2, "cost-guard: no STATE_DIR\nmore"),
            Err("no STATE_DIR (exit 2)".to_string())
        );
        assert_eq!(judge(1, "Traceback"), Err("Traceback (exit 1)".to_string()));
        // Only the guard's own prefix goes, and only at the start.
        assert_eq!(judge(2, "see cost-guard: x"), Err("see cost-guard: x (exit 2)".to_string()));
    }

    #[test]
    fn the_status_and_the_verdict_must_agree() {
        let no = Err("its answer holds no verdict".to_string());
        assert_eq!(judge(0, ""), no);
        assert_eq!(judge(3, OK), no);
        assert_eq!(judge(0, "verdict=stop\nmessage=m"), no);
        assert_eq!(judge(0, "verdict=maybe"), no);
        assert_eq!(judge(0, "Verdict=ok\ncap_usd=3"), no);
    }

    #[test]
    fn a_stop_without_its_sentence_and_a_clear_without_a_cap_are_refusals() {
        assert_eq!(
            judge(3, "verdict=stop\nmessage="),
            Err("its answer stops the run and gives no reason".to_string())
        );
        assert_eq!(judge(0, "verdict=ok"), Err("its answer holds no cap".to_string()));
        assert_eq!(
            judge(0, "verdict=ok\ncap_usd=lots"),
            Err("its answer holds no cap".to_string())
        );
    }
}
