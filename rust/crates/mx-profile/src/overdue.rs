//! Tasks that have stopped: the `maintainer_overdue_*` functions of `lib/profile.sh`.
//!
//! A task is overdue when its last success (`last-<task>.json`) is older than the longest its own
//! timer can go between two successes, plus the time a run may take (`TimeoutStartSec` of the
//! service) and the jitter of the timer (`RandomizedDelaySec`). The timer sets the interval, not
//! `MIN_HOURS_<task>`: `MIN_HOURS` is a gate that stays below the nominal interval on purpose, and
//! the timers leave 14 to 19 hour gaps overnight, so a multiple of `MIN_HOURS` alarmed on 23 of 25
//! real review gaps.
//!
//! The wait after a success is measured on the schedule. From each firing in the next 7 days,
//! count the later firings the cadence gate would let through (`min_gate` skips a run younger than
//! `MIN_HOURS_<task>` less `RandomizedDelaySec`); the [`K`]-th of them is the latest the next
//! success is due, so one missed slot is tolerated and two are red. The longest of those spans is
//! the limit. A task with no `MIN_HOURS` has no gate, and the span is the longest sum of [`K`]
//! consecutive gaps between firings.
//!
//! Every read that fails is a finding and never a pass: a timer that is not installed, not active,
//! disabled, without a next elapse or without an `OnCalendar` line, and any property or duration
//! that cannot be read, all make the task red with the reason ([`plan`]).
//!
//! The decision is pure. `tests/fixtures/overdue.tsv` is the one table every implementation is
//! held to: `tests/suites/03` reads it against the bash functions, and `the_fixture_table_holds`
//! below reads it against these. The two cannot drift apart without one of them failing on a row.
//!
//! Two callers read the disk and the timers and hand them in: `mx-doctor` (the Audit trail) and
//! `mx-run` (the start of every run). [`scan`] is the same loop as `maintainer_overdue_scan`.

/// Missed firings tolerated before the alarm, plus one.
pub const K: usize = 2;

/// The firings counted as starting points: the next 7 days.
const WINDOW_SECS: i64 = 7 * 86_400;

/// A day: a popup for a task holds back for this long after the last one.
pub const NOTIFY_HOLD_SECS: i64 = 86_400;

/// `systemd-analyze calendar --iterations=N`: enough firings for 40 days of a twice-a-day timer
/// and more for a daily one.
pub const ITERATIONS: u32 = 400;

/// `maintainer_overdue_secs`: a systemd timespan (`3h`, `5min`, `1d 2h 3min 4.5s`) as whole
/// seconds, rounded up. `None` for infinity and for text it does not know.
#[must_use]
pub fn parse_span(text: &str) -> Option<i64> {
    let tokens: Vec<&str> = text.split(' ').filter(|token| !token.is_empty()).collect();
    if tokens.is_empty() {
        return None;
    }
    if tokens == ["0"] {
        return Some(0);
    }
    let mut micros: i128 = 0;
    for token in tokens {
        let bytes = token.as_bytes();
        let int_len = bytes.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if int_len == 0 {
            return None;
        }
        let mut end = int_len;
        let mut fraction = "";
        if bytes.get(end) == Some(&b'.') {
            let frac_len = bytes[end + 1..].iter().take_while(|byte| byte.is_ascii_digit()).count();
            if frac_len > 0 {
                fraction = &token[end + 1..end + 1 + frac_len];
                end += 1 + frac_len;
            }
        }
        let unit_us: i128 = match &token[end..] {
            "us" | "\u{b5}s" => 1,
            "ms" => 1_000,
            "s" => 1_000_000,
            "min" => 60_000_000,
            "h" => 3_600_000_000,
            "d" => 86_400_000_000,
            "w" => 604_800_000_000,
            "month" => 2_629_800_000_000,
            "y" => 31_557_600_000_000,
            _ => return None,
        };
        let whole: i128 = token[..int_len].parse().ok()?;
        micros += whole * unit_us;
        if !fraction.is_empty() {
            let digits = u32::try_from(fraction.len()).ok().filter(|digits| *digits <= 18)?;
            let part: i128 = fraction.parse().ok()?;
            micros += part * unit_us / 10_i128.pow(digits);
        }
    }
    i64::try_from((micros + 999_999) / 1_000_000).ok()
}

/// `maintainer_overdue_min_secs`: `MIN_HOURS_<task>` as seconds. Empty is 0 (no gate). `None` when
/// the text is not a whole number of hours of nine digits at most.
#[must_use]
pub fn min_secs(text: &str) -> Option<i64> {
    if text.is_empty() {
        return Some(0);
    }
    if text.len() > 9 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<i64>().ok().map(|hours| hours * 3600)
}

/// `maintainer_overdue_prop`: the value of the first `KEY=value` line of `systemctl show` output.
#[must_use]
pub fn prop<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
}

/// `maintainer_overdue_calendars`: the `OnCalendar` specs of the `TimersCalendar` lines of
/// `systemctl show`.
#[must_use]
pub fn calendars(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("TimersCalendar={ OnCalendar=")?.strip_suffix(" }")?;
            let (spec, _) = rest.split_once(" ; next_elapse=")?;
            Some(spec.to_string())
        })
        .collect()
}

/// Seconds since the epoch of a civil date and time in UTC.
fn epoch_utc(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + hour * 3600 + minute * 60 + second
}

/// One line of `systemd-analyze calendar` that carries a firing in UTC.
fn firing_in_utc(line: &str) -> Option<i64> {
    let line = line.trim_start_matches(' ');
    let rest = line
        .strip_prefix("Next elapse: ")
        .or_else(|| line.strip_prefix("(in UTC): "))
        .or_else(|| {
            let label =
                line.strip_prefix("Iter. #").or_else(|| line.strip_prefix("Iteration #"))?;
            let (number, rest) = label.split_once(": ")?;
            (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())).then_some(rest)
        })?;
    let parts: Vec<&str> = rest.split(' ').collect();
    let [weekday, date, time, "UTC"] = parts[..] else { return None };
    let weekday_ok = weekday.len() == 3
        && weekday.as_bytes()[0].is_ascii_uppercase()
        && weekday.as_bytes()[1..].iter().all(u8::is_ascii_lowercase);
    let numbers = |text: &str, sep: char, widths: &[usize]| -> Option<Vec<i64>> {
        let fields: Vec<&str> = text.split(sep).collect();
        if fields.len() != widths.len() {
            return None;
        }
        fields
            .iter()
            .zip(widths)
            .map(|(field, width)| {
                (field.len() == *width && field.bytes().all(|byte| byte.is_ascii_digit()))
                    .then(|| field.parse::<i64>().ok())
                    .flatten()
            })
            .collect()
    };
    let d = numbers(date, '-', &[4, 2, 2])?;
    let t = numbers(time, ':', &[2, 2, 2])?;
    weekday_ok.then(|| epoch_utc(d[0], d[1], d[2], t[0], t[1], t[2]))
}

/// `maintainer_overdue_firings`: the firings `systemd-analyze calendar` printed, as epoch seconds.
/// Only the lines in UTC are read: the `(in UTC)` line of each firing, or the firing itself when
/// the host runs in UTC.
#[must_use]
pub fn firings(text: &str) -> Vec<i64> {
    text.lines().filter_map(firing_in_utc).collect()
}

/// `maintainer_overdue_span`: for each firing in the 7 days after `now`, the `k`-th later firing
/// at least `min_s - tol` seconds after it (the `k`-th the cadence gate lets through). The longest
/// such span in seconds, or `None` when no firing has `k` of them after it. `firings` is ascending.
#[must_use]
pub fn span(firings: &[i64], now: i64, min_s: i64, tol: i64, k: usize) -> Option<i64> {
    let mut best: Option<i64> = None;
    for (i, start) in firings.iter().enumerate() {
        if *start > now + WINDOW_SECS {
            break;
        }
        let due = firings[i + 1..]
            .iter()
            .filter(|later| **later - *start >= min_s - tol)
            .nth(k.saturating_sub(1));
        if let Some(later) = due {
            let wait = *later - *start;
            best = Some(best.map_or(wait, |best| best.max(wait)));
        }
    }
    best
}

/// `maintainer_overdue_hm`: 97500 is `27h05m` (minutes truncated).
#[must_use]
pub fn hm(seconds: i64) -> String {
    format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60)
}

/// What stands in for a missing `last-<task>.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// The timer stamp, `stamp-maintainer@<profile>-<task>.timer`.
    Stamp(i64),
    /// The state directory of the profile.
    State(i64),
}

/// Which age was judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Last,
    Stamp,
    State,
}

impl Via {
    /// The word the bash prints.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Last => "last",
            Self::Stamp => "stamp",
            Self::State => "state",
        }
    }
}

/// The limits the timer gives a task, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The longest wait for [`K`] firings the cadence gate lets through.
    pub span: i64,
    /// The longest sum of [`K`] consecutive gaps, with no gate.
    pub raw: i64,
    /// `TimeoutStartSec` of the service.
    pub timeout: i64,
    /// `RandomizedDelaySec` of the timer.
    pub delay: i64,
}

impl Limits {
    /// The four texts of a table row, or `None` when any is not a whole number of seconds.
    #[must_use]
    pub fn parse(span: &str, raw: &str, timeout: &str, delay: &str) -> Option<Self> {
        let number = |text: &str| {
            (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| text.parse::<i64>().ok())
                .flatten()
        };
        Some(Self {
            span: number(span)?,
            raw: number(raw)?,
            timeout: number(timeout)?,
            delay: number(delay)?,
        })
    }

    /// The age past which a success is overdue.
    #[must_use]
    pub fn limit(&self) -> i64 {
        self.span + self.timeout + self.delay
    }

    /// The age past which the timer itself is stale.
    #[must_use]
    pub fn trigger_limit(&self) -> i64 {
        self.raw + self.delay
    }
}

/// What the pure decision says about one task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Within its limit. The age is of the file or the basis that was judged.
    Ok { age: i64, limit: i64, via: Via },
    /// Past its limit.
    Overdue { age: i64, limit: i64, via: Via },
    /// The timer itself last fired longer ago than the schedule allows.
    Stale { age: i64, limit: i64 },
    /// A missing file and nothing to judge it by.
    NoBasis { limit: i64 },
    /// The limit could not be computed.
    NoLimit,
}

/// `maintainer_overdue_decide`. `last` is the seconds since `last-<task>.json` was written
/// (`None` when it does not exist), `basis` what a missing file is judged by, `trigger` the
/// seconds since the timer last fired (`None` when it never has).
#[must_use]
pub fn decide(
    last: Option<i64>,
    basis: Option<Basis>,
    trigger: Option<i64>,
    limits: Option<Limits>,
) -> Decision {
    let Some(limits) = limits else { return Decision::NoLimit };
    let limit = limits.limit();
    let judged = match (last, basis) {
        (Some(age), _) => Some((age, Via::Last)),
        (None, Some(Basis::Stamp(age))) => Some((age, Via::Stamp)),
        (None, Some(Basis::State(age))) => Some((age, Via::State)),
        (None, None) => None,
    };
    // A file written by a clock that ran ahead is not old.
    let judged = judged.map(|(age, via)| (age.max(0), via));
    if let Some((age, via)) = judged
        && age > limit
    {
        return Decision::Overdue { age, limit, via };
    }
    if let Some(age) = trigger
        && age > limits.trigger_limit()
    {
        return Decision::Stale { age, limit: limits.trigger_limit() };
    }
    match judged {
        Some((age, via)) => Decision::Ok { age, limit, via },
        None => Decision::NoBasis { limit },
    }
}

/// `maintainer_overdue_notify_due`: true when a popup for the task may go out. `last` is the
/// seconds since the notified file was written, `None` when there is none. A mark from a
/// clock that ran ahead counts as never sent, as a value that is not a number does in the
/// bash: a popup too many is better than one swallowed.
#[must_use]
pub fn notify_due(last: Option<i64>) -> bool {
    match last {
        Some(age) if age >= 0 => age >= NOTIFY_HOLD_SECS,
        _ => true,
    }
}

/// The timer unit of a task: `maintainer@<profile>-<task>.timer`.
#[must_use]
pub fn timer_unit(profile: &str, task: &str) -> String {
    format!("maintainer@{profile}-{task}.timer")
}

/// What the timer and its service say, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub limits: Limits,
    /// Seconds since the timer last fired, `None` when it never has.
    pub trigger_age: Option<i64>,
}

/// What [`plan`] asks of the machine: `systemctl --user show` and `systemd-analyze calendar`. An
/// `Err` is the reason the call failed, as the bash prints it after `could not be read:`.
pub trait Systemd {
    /// `systemctl --user show --timestamp=unix UNIT -p PROP ...`: its output.
    ///
    /// # Errors
    /// The reason the call failed.
    fn show(&self, unit: &str, props: &[&str]) -> Result<String, String>;
    /// `systemd-analyze calendar --iterations=400 --base-time=@NOW SPEC`: its output.
    ///
    /// # Errors
    /// The reason the call failed.
    fn calendar(&self, spec: &str, now: i64) -> Result<String, String>;
}

/// The properties asked of the timer.
pub const TIMER_PROPS: [&str; 8] = [
    "LoadState",
    "ActiveState",
    "UnitFileState",
    "LastTriggerUSec",
    "NextElapseUSecRealtime",
    "RandomizedDelayUSec",
    "Unit",
    "TimersCalendar",
];

/// `@<digits>` as the number, `None` for anything else.
fn epoch(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('@')?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

/// `maintainer_overdue_plan`: reads the timer `maintainer@<profile>-<task>.timer` and its service.
/// `now` is the epoch second and `min_s` the gate of the task in seconds. `Err` is the reason the
/// timer cannot judge anything, in the words the bash uses.
///
/// # Errors
/// The reason, when the timer is not installed, not active or disabled, has no next elapse or no
/// schedule, or when a property, a duration or a calendar cannot be read.
pub fn plan(
    sys: &dyn Systemd,
    profile: &str,
    task: &str,
    now: i64,
    min_s: i64,
) -> Result<Plan, String> {
    let unit = timer_unit(profile, task);
    let unread = |why: &str| format!("could not be read: {why}");
    let show = sys.show(&unit, &TIMER_PROPS).map_err(|why| unread(&why))?;
    let load = prop(&show, "LoadState").ok_or_else(|| unread("no LoadState"))?;
    if load == "not-found" {
        return Err("is not installed (LoadState=not-found)".to_string());
    }
    if load != "loaded" {
        return Err(format!("is not loaded (LoadState={load})"));
    }
    let active = prop(&show, "ActiveState").ok_or_else(|| unread("no ActiveState"))?;
    if active != "active" {
        return Err(format!("is not active (ActiveState={active})"));
    }
    let file = prop(&show, "UnitFileState").ok_or_else(|| unread("no UnitFileState"))?;
    if matches!(file, "disabled" | "masked" | "masked-runtime" | "bad" | "invalid") {
        return Err(format!("is disabled (UnitFileState={file})"));
    }
    if file.is_empty() {
        return Err(unread("UnitFileState is empty"));
    }
    let next =
        prop(&show, "NextElapseUSecRealtime").ok_or_else(|| unread("no NextElapseUSecRealtime"))?;
    if next == "@0" || next.is_empty() {
        let shown = if next.is_empty() { "empty" } else { next };
        return Err(format!("has no next elapse (NextElapseUSecRealtime={shown})"));
    }
    if epoch(next).is_none() {
        return Err(unread(&format!("NextElapseUSecRealtime={next}")));
    }
    let delay_text =
        prop(&show, "RandomizedDelayUSec").ok_or_else(|| unread("no RandomizedDelayUSec"))?;
    let delay = parse_span(delay_text)
        .ok_or_else(|| unread(&format!("RandomizedDelayUSec={delay_text}")))?;
    let trigger_text =
        prop(&show, "LastTriggerUSec").ok_or_else(|| unread("no LastTriggerUSec"))?;
    let trigger_age = if trigger_text.is_empty() {
        None
    } else {
        let fired = epoch(trigger_text)
            .ok_or_else(|| unread(&format!("LastTriggerUSec={trigger_text}")))?;
        Some((now - fired).max(0))
    };
    let service =
        prop(&show, "Unit").filter(|name| !name.is_empty()).ok_or_else(|| unread("no Unit"))?;
    let svc = sys
        .show(service, &["TimeoutStartUSec"])
        .map_err(|why| unread(&format!("{service}: {why}")))?;
    let timeout_text = prop(&svc, "TimeoutStartUSec")
        .ok_or_else(|| unread(&format!("{service}: no TimeoutStartUSec")))?;
    if timeout_text == "infinity" {
        return Err(
            "has a service with TimeoutStartSec=infinity, so a run has no time bound".to_string()
        );
    }
    let timeout = parse_span(timeout_text)
        .ok_or_else(|| unread(&format!("{service}: TimeoutStartUSec={timeout_text}")))?;
    let specs = calendars(&show);
    if specs.is_empty() {
        return Err("has no OnCalendar line, so it has no schedule to judge".to_string());
    }
    let mut all: Vec<i64> = Vec::new();
    for spec in &specs {
        let out =
            sys.calendar(spec, now).map_err(|why| unread(&format!("OnCalendar={spec}: {why}")))?;
        let times = firings(&out);
        if times.is_empty() {
            return Err(unread(&format!(
                "OnCalendar={spec}: no firing in the output of systemd-analyze"
            )));
        }
        all.extend(times);
    }
    all.sort_unstable();
    all.dedup();
    let (Some(gated), Some(raw)) = (span(&all, now, min_s, delay, K), span(&all, now, 0, 0, K))
    else {
        return Err(format!(
            "has fewer firings than the {K} the limit needs in the next 7 days, so it has no schedule to judge"
        ));
    };
    Ok(Plan { limits: Limits { span: gated, raw, timeout, delay }, trigger_age })
}

/// What the scan says about one task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Within its limit.
    Ok { age: i64, limit: i64, via: Via },
    /// Past its limit.
    Overdue { age: i64, limit: i64, via: Via, limits: Limits },
    /// The timer last fired longer ago than the schedule allows.
    Stale { age: i64, limit: i64, delay: i64 },
    /// The timer cannot judge anything: the reason.
    Timer(String),
    /// `MIN_HOURS_<task>` is not a whole number of hours: its text.
    MinBad(String),
    /// A missing file and nothing to judge it by.
    NoBasis,
}

/// One line of the scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub task: String,
    pub unit: String,
    pub outcome: Outcome,
    /// Seconds since `checked-<task>.json` was written, when it exists.
    pub check_age: Option<i64>,
}

impl Row {
    /// True for the outcomes that are a finding and not a pass: everything but `Ok` and `NoBasis`.
    #[must_use]
    pub fn is_finding(&self) -> bool {
        !matches!(self.outcome, Outcome::Ok { .. } | Outcome::NoBasis)
    }
}

/// `maintainer_overdue_text`: one finding as one line.
#[must_use]
pub fn text(row: &Row) -> String {
    let task = &row.task;
    let unit = &row.unit;
    let tail = row.check_age.map(|age| format!("; last check {} ago", hm(age))).unwrap_or_default();
    match &row.outcome {
        Outcome::Overdue { age, limit, via, limits } => {
            let what = match via {
                Via::Last => format!("last success {} ago", hm(*age)),
                Via::Stamp => {
                    format!("no completion on record and the timer stamp is {} old", hm(*age))
                }
                Via::State => {
                    format!("no completion on record and the state directory is {} old", hm(*age))
                }
            };
            format!(
                "{task} is overdue: {what}, limit {} ({} for {K} firings of {unit}, {} TimeoutStartSec, {} RandomizedDelaySec){tail}",
                hm(*limit),
                hm(limits.span),
                hm(limits.timeout),
                hm(limits.delay),
            )
        }
        Outcome::Stale { age, limit, delay } => format!(
            "{task}: timer {unit} last fired {} ago, limit {} ({K} firings of the schedule plus {} RandomizedDelaySec){tail}",
            hm(*age),
            hm(*limit),
            hm(*delay),
        ),
        Outcome::Timer(reason) => format!("{task}: timer {unit} {reason}{tail}"),
        Outcome::MinBad(min) => format!(
            "{task}: MIN_HOURS_{task}='{min}' is not a whole number of hours, so its cadence gate cannot be modelled and the task was not judged"
        ),
        Outcome::Ok { .. } => String::new(),
        Outcome::NoBasis => {
            format!("{task} has no completion on record and nothing to say how long it has waited")
        }
    }
}

/// What [`scan`] reads off the disk, as seconds since the epoch, `None` when absent.
pub struct Disk<'a> {
    /// The current time.
    pub now: i64,
    /// The mtime of `last-<task>.json` when it is a regular file.
    pub last: &'a dyn Fn(&str) -> Option<i64>,
    /// The mtime of `checked-<task>.json` when it is a regular file.
    pub checked: &'a dyn Fn(&str) -> Option<i64>,
    /// The mtime of the timer stamp of a task when it exists.
    pub stamp: &'a dyn Fn(&str) -> Option<i64>,
    /// The mtime of the profile's state directory when it is a directory.
    pub state_dir: Option<i64>,
}

/// The tasks of a `TASKS` value the check can judge: split on blanks as the shell splits an
/// unquoted expansion, and a name that is not a shell identifier cannot name `MIN_HOURS_<task>`.
pub fn judgeable_tasks(tasks: &str) -> impl Iterator<Item = &str> {
    tasks
        .split([' ', '\t', '\n'])
        .filter(|task| !task.is_empty())
        .filter(|task| task.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
}

/// `maintainer_overdue_scan`: every task of `tasks` except `skip`, in order. `min_of` gives
/// the text of `MIN_HOURS_<task>`.
#[must_use]
pub fn scan(
    tasks: &str,
    min_of: &dyn Fn(&str) -> String,
    profile: &str,
    skip: Option<&str>,
    disk: &Disk<'_>,
    sys: &dyn Systemd,
) -> Vec<Row> {
    judgeable_tasks(tasks)
        .filter(|task| Some(*task) != skip)
        // `land` is a model-free pass every twenty minutes. Its limit would be the span of that gap
        // plus TimeoutStartSec, and a laptop that slept through three of them is not a task that
        // stopped. A pass that fails raises the OnFailure alert of its own unit instead.
        .filter(|task| *task != "land")
        .map(|task| {
            let unit = timer_unit(profile, task);
            let min = min_of(task);
            let check_age = (disk.checked)(task).map(|mtime| disk.now - mtime);
            let row =
                |outcome| Row { task: task.to_string(), unit: unit.clone(), outcome, check_age };
            let Some(min_s) = min_secs(&min) else { return row(Outcome::MinBad(min)) };
            let (last, basis) = if let Some(mtime) = (disk.last)(task) {
                (Some(disk.now - mtime), None)
            } else {
                let basis = (disk.stamp)(task)
                    .map(|mtime| Basis::Stamp(disk.now - mtime))
                    .or_else(|| disk.state_dir.map(|mtime| Basis::State(disk.now - mtime)));
                (None, basis)
            };
            let plan = match plan(sys, profile, task, disk.now, min_s) {
                Ok(plan) => plan,
                Err(reason) => return row(Outcome::Timer(reason)),
            };
            match decide(last, basis, plan.trigger_age, Some(plan.limits)) {
                Decision::Ok { age, limit, via } => row(Outcome::Ok { age, limit, via }),
                Decision::Overdue { age, limit, via } => {
                    row(Outcome::Overdue { age, limit, via, limits: plan.limits })
                }
                Decision::Stale { age, limit } => {
                    row(Outcome::Stale { age, limit, delay: plan.limits.delay })
                }
                Decision::NoBasis { .. } => row(Outcome::NoBasis),
                Decision::NoLimit => {
                    row(Outcome::Timer("the limit could not be computed".to_string()))
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;

    const NOW: i64 = 1_796_145_601;

    fn table() -> String {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../tests/fixtures/overdue.tsv");
        std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    fn gaps() -> serde_json::Value {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/fixtures/overdue-gaps-november.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        serde_json::from_str(&text).expect("the gaps fixture is JSON")
    }

    fn unempty(text: &str) -> &str {
        if text == "EMPTY" { "" } else { text }
    }

    /// The decision as the four tab-separated fields the table and the bash print.
    fn fields(decision: &Decision) -> [String; 4] {
        let dash = || "-".to_string();
        match decision {
            Decision::Ok { age, limit, via } => {
                ["ok".into(), age.to_string(), limit.to_string(), via.word().into()]
            }
            Decision::Overdue { age, limit, via } => {
                ["overdue".into(), age.to_string(), limit.to_string(), via.word().into()]
            }
            Decision::Stale { age, limit } => {
                ["stale".into(), age.to_string(), limit.to_string(), "trigger".into()]
            }
            Decision::NoBasis { limit } => ["nobasis".into(), dash(), limit.to_string(), dash()],
            Decision::NoLimit => {
                ["timer".into(), dash(), dash(), "the limit could not be computed".into()]
            }
        }
    }

    /// Every row of the table, against the Rust. The bash reads the same rows in suite 03.
    #[test]
    fn the_fixture_table_holds() {
        let mut sched: HashMap<String, Vec<i64>> = HashMap::new();
        let mut limit_of: HashMap<String, i64> = HashMap::new();
        let gaps = gaps();
        let mut checked = 0usize;
        for line in table().lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            match f[0] {
                "secs" => {
                    let want = (f[2] != "-").then(|| f[2].parse::<i64>().unwrap());
                    assert_eq!(parse_span(unempty(f[1])), want, "secs {:?}", f[1]);
                }
                "min" => {
                    let want = (f[2] != "-").then(|| f[2].parse::<i64>().unwrap());
                    assert_eq!(min_secs(unempty(f[1])), want, "min {:?}", f[1]);
                }
                "sched" => {
                    let times: Vec<i64> = f[2].split(',').map(|t| t.parse().unwrap()).collect();
                    assert!(times.len() > 1, "schedule {} holds {} firings", f[1], times.len());
                    sched.insert(f[1].to_string(), times);
                }
                "span" => {
                    let want = (f[6] != "-").then(|| f[6].parse::<i64>().unwrap());
                    let got = span(
                        &sched[f[1]],
                        f[2].parse().unwrap(),
                        f[3].parse().unwrap(),
                        f[4].parse().unwrap(),
                        f[5].parse().unwrap(),
                    );
                    assert_eq!(got, want, "span {line}");
                }
                "limit" => {
                    let min_s = f[3].parse::<i64>().unwrap() * 3600;
                    let delay: i64 = f[4].parse().unwrap();
                    let timeout: i64 = f[5].parse().unwrap();
                    let got =
                        span(&sched[f[2]], NOW, min_s, delay, K).expect("a span") + timeout + delay;
                    assert_eq!(got, f[6].parse::<i64>().unwrap(), "limit {line}");
                    limit_of.insert(f[1].to_string(), got);
                }
                "real" => {
                    let series = &gaps[format!("{}-maint", f[1])][f[2]]["gaps_hours"];
                    let series = series.as_array().expect("gaps_hours is a list");
                    let limit = limit_of[f[3]];
                    #[allow(clippy::cast_precision_loss)]
                    let red = series
                        .iter()
                        .filter(|gap| gap.as_f64().unwrap() * 3600.0 > limit as f64)
                        .count();
                    assert_eq!(
                        (series.len(), red),
                        (f[4].parse().unwrap(), f[5].parse().unwrap()),
                        "real {line}"
                    );
                }
                "decide" => {
                    let last = f[1].parse::<i64>().ok();
                    let amount = f[3].parse::<i64>().ok();
                    let basis = match f[2] {
                        "stamp" => amount.map(Basis::Stamp),
                        "state" => amount.map(Basis::State),
                        _ => None,
                    };
                    let trigger = f[4].parse::<i64>().ok();
                    let limits = Limits::parse(f[5], f[6], unempty(f[7]), f[8]);
                    let got = fields(&decide(last, basis, trigger, limits));
                    assert_eq!(got.join("\t"), f[9..13].join("\t"), "decide {line}");
                }
                "notify" => {
                    let last = unempty(f[1]).parse::<i64>().ok();
                    assert_eq!(notify_due(last), f[2] == "send", "notify {line}");
                }
                other => panic!("a row of kind {other:?} that no case reads"),
            }
            checked += 1;
        }
        assert!(checked > 100, "only {checked} rows were checked, so the proof would be vacuous");
    }

    #[test]
    fn a_time_span_rounds_up_and_refuses_what_it_does_not_know() {
        assert_eq!(parse_span("3h"), Some(10_800));
        assert_eq!(parse_span("13h 8min 57.091072s"), Some(47_338));
        assert_eq!(parse_span("500ms"), Some(1));
        assert_eq!(parse_span("infinity"), None);
        assert_eq!(parse_span(""), None);
        assert_eq!(parse_span("3 h"), None);
        assert_eq!(parse_span("5.min"), None);
    }

    #[test]
    fn both_layouts_of_systemd_analyze_give_the_same_firings() {
        let local = "  Original form: *-*-* 11:17\n\
                     Normalized form: *-*-* 11:17:00\n    Next elapse: Wed 2026-12-02 11:17:00 CST\n       (in UTC): Wed 2026-12-02 17:17:00 UTC\n       From now: 22h left\n   Iteration #2: Thu 2026-12-03 11:17:00 CST\n       (in UTC): Thu 2026-12-03 17:17:00 UTC\n       From now: 1 day 22h left\n";
        assert_eq!(firings(local), vec![1_796_231_820, 1_796_318_220]);
        let old = "Normalized form: *-*-* 11:17:00\n    Next elapse: Wed 2026-12-02 11:17:00 UTC\n       From now: 16h left\n       Iter. #2: Thu 2026-12-03 11:17:00 UTC\n       From now: 1 day 16h left\n";
        assert_eq!(firings(old), vec![1_796_210_220, 1_796_296_620]);
        assert_eq!(firings("Failed to parse calendar specification"), Vec::<i64>::new());
        assert_eq!(firings("    Next elapse: Wed 2026-12-02 11:17 UTC\n"), Vec::<i64>::new());
        assert_eq!(firings("    Next elapse: Wed 2026-12-02 11:17:00 CST\n"), Vec::<i64>::new());
    }

    // --- plan: what a timer that cannot be read does ---------------------------------------

    struct FakeSystemd {
        shows: HashMap<String, Result<String, String>>,
        calendars: HashMap<String, Result<String, String>>,
    }

    impl Systemd for FakeSystemd {
        fn show(&self, unit: &str, _props: &[&str]) -> Result<String, String> {
            self.shows.get(unit).cloned().unwrap_or_else(|| Err(format!("no answer for {unit}")))
        }
        fn calendar(&self, spec: &str, _now: i64) -> Result<String, String> {
            self.calendars
                .get(spec)
                .cloned()
                .unwrap_or_else(|| Err(format!("no answer for {spec}")))
        }
    }

    fn analyze(times: &[i64]) -> String {
        use std::fmt::Write as _;
        let mut out = String::from("Normalized form: x\n");
        for (i, time) in times.iter().enumerate() {
            let label = if i == 0 {
                "    Next elapse".to_string()
            } else {
                format!("   Iteration #{}", i + 1)
            };
            let day = (time - 1_796_083_200) / 86_400;
            let secs = (time - 1_796_083_200) % 86_400;
            // 1796083200 is 2026-12-01T00:00:00Z.
            writeln!(
                out,
                "{label}: Mon 2026-12-{:02} {:02}:{:02}:{:02} UTC",
                1 + day,
                secs / 3600,
                secs % 3600 / 60,
                secs % 60
            )
            .unwrap();
        }
        out
    }

    fn healthy(trigger: &str) -> FakeSystemd {
        let timer = format!(
            "LoadState=loaded\nActiveState=active\nUnitFileState=enabled\nLastTriggerUSec={trigger}\nNextElapseUSecRealtime=@1796163609\nRandomizedDelayUSec=5min\nUnit=maintainer@p-review.service\nTimersCalendar={{ OnCalendar=*-*-* 11:17:00 ; next_elapse=@1796231820 }}\nTimersCalendar={{ OnCalendar=*-*-* 16:17:00 ; next_elapse=@1796163420 }}\n"
        );
        let mut shows = HashMap::new();
        shows.insert("maintainer@p-review.timer".to_string(), Ok(timer));
        shows.insert(
            "maintainer@p-review.service".to_string(),
            Ok("LoadState=loaded\nTimeoutStartUSec=3h\n".to_string()),
        );
        // Daily at 11:17 and 16:17 for ten days, one spec each.
        let at = |h: i64, m: i64| {
            (0..10)
                .map(|d| 1_796_083_200 + 86_400 * (1 + d) + h * 3600 + m * 60)
                .collect::<Vec<_>>()
        };
        let mut calendars = HashMap::new();
        calendars.insert("*-*-* 11:17:00".to_string(), Ok(analyze(&at(11, 17))));
        calendars.insert("*-*-* 16:17:00".to_string(), Ok(analyze(&at(16, 17))));
        FakeSystemd { shows, calendars }
    }

    fn reason(sys: &FakeSystemd) -> String {
        plan(sys, "p", "review", NOW, 6 * 3600).expect_err("the timer cannot be judged")
    }

    #[test]
    fn a_healthy_timer_gives_the_limits_of_its_schedule() {
        let got = plan(&healthy("@1796145601"), "p", "review", NOW, 6 * 3600).expect("a plan");
        assert_eq!(got.limits, Limits { span: 104_400, raw: 86_400, timeout: 10_800, delay: 300 });
        assert_eq!(got.trigger_age, Some(0));
        assert_eq!(got.limits.limit(), 115_500);
        let never = plan(&healthy(""), "p", "review", NOW, 6 * 3600).expect("a plan");
        assert_eq!(never.trigger_age, None);
        // No gate: the longest sum of two gaps of the schedule, 24h, and nothing else.
        let ungated = plan(&healthy(""), "p", "review", NOW, 0).expect("a plan");
        assert_eq!(ungated.limits.span, 86_400);
    }

    /// The timer fires up to `RandomizedDelaySec` early, so a gap that is that much short of
    /// `MIN_HOURS` still lets the run through the cadence gate. With a 5 minute delay the 5 hour
    /// gap of the fixture schedule does not reach a 6 hour minimum; with a 1 hour delay it does.
    #[test]
    fn the_delay_of_the_timer_lets_a_gap_just_short_of_the_minimum_count() {
        let mut sys = healthy("");
        let short = plan(&sys, "p", "review", NOW, 6 * 3600).expect("a plan");
        assert_eq!(short.limits.span, 104_400);
        let timer = sys.shows.get_mut("maintainer@p-review.timer").unwrap();
        *timer = Ok(timer
            .clone()
            .unwrap()
            .replace("RandomizedDelayUSec=5min", "RandomizedDelayUSec=1h"));
        let wide = plan(&sys, "p", "review", NOW, 6 * 3600).expect("a plan");
        assert_eq!(wide.limits, Limits { span: 86_400, raw: 86_400, timeout: 10_800, delay: 3600 });
        assert_eq!(wide.limits.limit(), 100_800);
    }

    /// Two `OnCalendar` lines that name the same instant are one firing, not two: a daily timer
    /// written twice still waits 24 hours between runs, and two gaps are 48.
    #[test]
    fn two_calendar_lines_that_fire_together_are_one_firing() {
        let mut sys = healthy("");
        let timer = sys.shows.get_mut("maintainer@p-review.timer").unwrap();
        let line = "TimersCalendar={ OnCalendar=*-*-* 11:17:00 ; next_elapse=@1796231820 }";
        *timer = Ok(timer
            .clone()
            .unwrap()
            .lines()
            .filter(|row| !row.starts_with("TimersCalendar"))
            .chain([line, line])
            .collect::<Vec<_>>()
            .join("\n"));
        let got = plan(&sys, "p", "review", NOW, 0).expect("a plan");
        assert_eq!(got.limits.span, 172_800);
    }

    #[test]
    fn a_trigger_from_a_clock_that_ran_ahead_is_not_old() {
        let got = plan(&healthy("@1796145999"), "p", "review", NOW, 6 * 3600).expect("a plan");
        assert_eq!(got.trigger_age, Some(0));
    }

    #[test]
    fn a_timer_that_cannot_run_or_be_read_is_a_reason_and_never_a_plan() {
        let mut sys = healthy("");
        let set = |sys: &mut FakeSystemd, from: &str, to: &str| {
            let entry = sys.shows.get_mut("maintainer@p-review.timer").unwrap();
            *entry = Ok(entry.clone().unwrap().replace(from, to));
        };
        set(&mut sys, "ActiveState=active", "ActiveState=inactive");
        assert_eq!(reason(&sys), "is not active (ActiveState=inactive)");
        let mut sys = healthy("");
        set(&mut sys, "UnitFileState=enabled", "UnitFileState=disabled");
        assert_eq!(reason(&sys), "is disabled (UnitFileState=disabled)");
        let mut sys = healthy("");
        set(&mut sys, "LoadState=loaded", "LoadState=not-found");
        assert_eq!(reason(&sys), "is not installed (LoadState=not-found)");
        let mut sys = healthy("");
        set(&mut sys, "LoadState=loaded", "LoadState=masked");
        assert_eq!(reason(&sys), "is not loaded (LoadState=masked)");
        let mut sys = healthy("");
        set(&mut sys, "UnitFileState=enabled", "UnitFileState=masked");
        assert_eq!(reason(&sys), "is disabled (UnitFileState=masked)");
        let mut sys = healthy("");
        set(&mut sys, "UnitFileState=enabled", "UnitFileState=");
        assert_eq!(reason(&sys), "could not be read: UnitFileState is empty");
        let mut sys = healthy("");
        set(&mut sys, "Unit=maintainer@p-review.service\n", "");
        assert_eq!(reason(&sys), "could not be read: no Unit");
        let mut sys = healthy("");
        sys.shows
            .insert("maintainer@p-review.service".into(), Ok("TimeoutStartUSec=soon\n".into()));
        assert_eq!(
            reason(&sys),
            "could not be read: maintainer@p-review.service: TimeoutStartUSec=soon"
        );
        let mut sys = healthy("");
        set(&mut sys, "NextElapseUSecRealtime=@1796163609", "NextElapseUSecRealtime=");
        assert_eq!(reason(&sys), "has no next elapse (NextElapseUSecRealtime=empty)");
        let mut sys = healthy("");
        set(&mut sys, "NextElapseUSecRealtime=@1796163609", "NextElapseUSecRealtime=@");
        assert_eq!(reason(&sys), "could not be read: NextElapseUSecRealtime=@");
        let mut sys = healthy("");
        set(&mut sys, "RandomizedDelayUSec=5min", "RandomizedDelayUSec=soon");
        assert_eq!(reason(&sys), "could not be read: RandomizedDelayUSec=soon");
        let mut sys = healthy("");
        set(&mut sys, "LastTriggerUSec=", "LastTriggerUSec=yesterday");
        assert_eq!(reason(&sys), "could not be read: LastTriggerUSec=yesterday");
        let mut sys = healthy("");
        let timer = sys.shows.get_mut("maintainer@p-review.timer").unwrap();
        *timer = Ok(timer
            .clone()
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with("TimersCalendar"))
            .collect::<Vec<_>>()
            .join("\n"));
        assert_eq!(reason(&sys), "has no OnCalendar line, so it has no schedule to judge");
        let mut sys = healthy("");
        sys.shows
            .insert("maintainer@p-review.service".into(), Ok("TimeoutStartUSec=infinity\n".into()));
        assert_eq!(
            reason(&sys),
            "has a service with TimeoutStartSec=infinity, so a run has no time bound"
        );
        let mut sys = healthy("");
        sys.shows.remove("maintainer@p-review.timer");
        assert_eq!(reason(&sys), "could not be read: no answer for maintainer@p-review.timer");
        let mut sys = healthy("");
        sys.calendars.insert(
            "*-*-* 16:17:00".into(),
            Err("systemd-analyze exited 1: Failed to parse".into()),
        );
        assert_eq!(
            reason(&sys),
            "could not be read: OnCalendar=*-*-* 16:17:00: systemd-analyze exited 1: Failed to parse"
        );
        let mut sys = healthy("");
        sys.calendars.insert("*-*-* 16:17:00".into(), Ok("nothing useful\n".into()));
        assert_eq!(
            reason(&sys),
            "could not be read: OnCalendar=*-*-* 16:17:00: no firing in the output of systemd-analyze"
        );
        let mut sys = healthy("");
        sys.calendars.insert("*-*-* 16:17:00".into(), Ok(analyze(&[1_796_300_000])));
        sys.calendars.insert("*-*-* 11:17:00".into(), Ok(analyze(&[1_796_300_100])));
        assert!(
            reason(&sys).starts_with("has fewer firings than the 2 the limit needs"),
            "{}",
            reason(&sys)
        );
    }

    fn disk<'a>(
        last: &'a dyn Fn(&str) -> Option<i64>,
        none: &'a dyn Fn(&str) -> Option<i64>,
    ) -> Disk<'a> {
        Disk { now: NOW, last, checked: none, stamp: none, state_dir: Some(NOW - 60) }
    }

    #[test]
    fn the_scan_names_the_task_the_age_and_the_limit_and_shows_the_last_check() {
        let sys = healthy("@1796145000");
        let last = |_: &str| Some(NOW - 40 * 3600);
        let checked = |_: &str| Some(NOW - 3600);
        let mut d = disk(&last, &|_| None);
        d.checked = &checked;
        let rows = scan("review", &|_| "6".to_string(), "p", None, &d, &sys);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            text(&rows[0]),
            "review is overdue: last success 40h00m ago, limit 32h05m (29h00m for 2 firings of maintainer@p-review.timer, 3h00m TimeoutStartSec, 0h05m RandomizedDelaySec); last check 1h00m ago"
        );
        assert!(rows[0].is_finding());
    }

    #[test]
    fn a_fresh_check_is_not_a_success() {
        let sys = healthy("@1796145000");
        let last = |_: &str| Some(NOW - 40 * 3600);
        let checked = |_: &str| Some(NOW - 60);
        let mut d = disk(&last, &|_| None);
        d.checked = &checked;
        let rows = scan("review", &|_| "6".to_string(), "p", None, &d, &sys);
        assert!(
            matches!(rows[0].outcome, Outcome::Overdue { age, .. } if age == 40 * 3600),
            "{:?}",
            rows[0]
        );
    }

    #[test]
    fn the_scan_skips_the_running_task_and_a_bad_min_hours_is_red() {
        let sys = healthy("");
        let last = |_: &str| Some(60);
        let none = |_: &str| None;
        let rows = scan(
            "review issues",
            &|_| "six".to_string(),
            "p",
            Some("review"),
            &disk(&last, &none),
            &sys,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].task, "issues");
        assert_eq!(
            text(&rows[0]),
            "issues: MIN_HOURS_issues='six' is not a whole number of hours, so its cadence gate cannot be modelled and the task was not judged"
        );
    }

    #[test]
    fn the_land_task_is_never_judged() {
        let sys = healthy("");
        let last = |_: &str| Some(60);
        let none = |_: &str| None;
        let rows = scan("review land", &|_| "6".to_string(), "p", None, &disk(&last, &none), &sys);
        assert_eq!(rows.iter().map(|row| row.task.as_str()).collect::<Vec<_>>(), ["review"]);
    }

    #[test]
    fn a_task_name_that_is_not_an_identifier_is_not_judged() {
        let sys = healthy("");
        let last = |_: &str| Some(60);
        let none = |_: &str| None;
        let rows =
            scan("a-b review $(x) c.d", &|_| "6".to_string(), "p", None, &disk(&last, &none), &sys);
        assert_eq!(rows.iter().map(|row| row.task.as_str()).collect::<Vec<_>>(), ["review"]);
    }

    #[test]
    fn a_stale_timer_is_red_even_when_the_last_success_is_on_time() {
        let sys = healthy("@1795785601");
        let last = |_: &str| Some(NOW - 60);
        let none = |_: &str| None;
        let rows = scan("review", &|_| "6".to_string(), "p", None, &disk(&last, &none), &sys);
        assert_eq!(
            text(&rows[0]),
            "review: timer maintainer@p-review.timer last fired 100h00m ago, limit 24h05m (2 firings of the schedule plus 0h05m RandomizedDelaySec)"
        );
    }

    #[test]
    fn each_task_is_held_to_the_gaps_of_its_own_timer() {
        // The same age, 40 hours: review's two slots a day leave 32h05m, and issues' MIN_HOURS of 36
        // holds the gate shut until the second day, so its limit is 56h05m.
        let mut sys = healthy("");
        let issues_timer = sys.shows["maintainer@p-review.timer"]
            .clone()
            .unwrap()
            .replace("p-review.service", "p-issues.service")
            .replace("11:17:00", "12:17:00")
            .replace("16:17:00", "17:17:00");
        sys.shows.insert("maintainer@p-issues.timer".into(), Ok(issues_timer));
        sys.shows.insert("maintainer@p-issues.service".into(), Ok("TimeoutStartUSec=3h\n".into()));
        let at = |h: i64, m: i64| {
            (0..10)
                .map(|d| 1_796_083_200 + 86_400 * (1 + d) + h * 3600 + m * 60)
                .collect::<Vec<_>>()
        };
        sys.calendars.insert("*-*-* 12:17:00".into(), Ok(analyze(&at(12, 17))));
        sys.calendars.insert("*-*-* 17:17:00".into(), Ok(analyze(&at(17, 17))));
        let last = |_: &str| Some(NOW - 40 * 3600);
        let none = |_: &str| None;
        let min = |task: &str| if task == "review" { "6" } else { "36" }.to_string();
        let rows = scan("review issues", &min, "p", None, &disk(&last, &none), &sys);
        assert!(
            matches!(rows[0].outcome, Outcome::Overdue { limit: 115_500, .. }),
            "{:?}",
            rows[0]
        );
        assert!(matches!(rows[1].outcome, Outcome::Ok { limit: 201_900, .. }), "{:?}", rows[1]);
    }
}
