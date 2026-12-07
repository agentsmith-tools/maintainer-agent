//! Spend (magent#358): what the maintainer may spend, and whether anybody can tell what it did.
//!
//! `scripts/cost-guard.py` holds the arithmetic, so `run.sh`, the bash doctor and the Rust
//! twins read the usage records one way. It answers `level<TAB>message<TAB>fix` lines: how the
//! backend bills, a failure for a limit the profile leaves out with a figure to start from, and
//! a warning for runs whose spend nobody recorded. This section asks it and turns each line
//! into a finding.
//!
//! A check that cannot run is a failure, never a pass: no model task starts without the guard
//! behind it, and a doctor that stayed green while the guard could not answer would say the
//! opposite.

use crate::ctx::{Ctx, Out, limit};
use crate::report::Item;
use crate::text;

/// The profile keys the guard reads, in the order the bash doctor passes them. A name the
/// profile leaves unset goes as `NAME=`, an empty word, and the guard decides what that means.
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

/// `IFS=$'\t' read -r level message fix`: a tab is white space to `read`, so leading tabs and
/// a run of tabs are one separator, the last name takes the rest of the line, and trailing tabs
/// do not count.
fn read_fields(line: &str) -> (&str, &str, &str) {
    let rest = line.trim_start_matches('\t');
    let (level, rest) = rest.split_once('\t').unwrap_or((rest, ""));
    let rest = rest.trim_start_matches('\t');
    let (message, rest) = rest.split_once('\t').unwrap_or((rest, ""));
    (level, message, rest.trim_start_matches('\t').trim_end_matches('\t'))
}

/// Spend.
pub fn spend(ctx: &Ctx<'_>, out: &mut Out<'_>) {
    out.add(Item::head("Spend"));
    let guard = format!("{}/scripts/cost-guard.py", ctx.share);
    if !ctx.host.stat(&guard).is_file() {
        out.add(Item::fail(
            "scripts/cost-guard.py is not installed, so no model task can start",
            "./install.sh",
        ));
        return;
    }
    let state = ctx.settings.get("STATE_DIR");
    if state.is_empty() {
        out.add(Item::fail(
            "the profile names no STATE_DIR, so its spend cannot be counted",
            format!("set it in profiles/{}/profile.env", ctx.profile),
        ));
        return;
    }
    let backend = ctx.settings.get_or("BACKEND", "claude");
    let now = ctx.clock.now_unix().to_string();
    let mut argv: Vec<String> = ["python3", &guard, "doctor", ctx.profile, "--backend", backend]
        .into_iter()
        .map(str::to_string)
        .collect();
    argv.extend(["--state-dir", state, "--now", &now].into_iter().map(str::to_string));
    argv.extend(COST_KEYS.iter().map(|key| format!("{key}={}", ctx.settings.get(key))));
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    // `$(... 2>&1)`: what it printed and what it complained about, as one text. A call that
    // never started is the shell's 127.
    let (code, said) = match ctx.run(&words, limit::QUICK) {
        Some(call) => {
            let mut bytes = call.stdout.clone();
            bytes.extend_from_slice(&call.stderr);
            (call.code, text::captured(&bytes))
        }
        None => (127, "python3: command not found".to_string()),
    };
    if code != 0 {
        let first = said.split('\n').next().unwrap_or_default();
        let tail = if said.is_empty() { String::new() } else { format!(": {first}") };
        out.add(Item::fail(
            format!("the spend check could not run (exit {code}){tail}"),
            "no model task starts until it can; fix what it names",
        ));
        return;
    }
    // `<<<"$out"` adds the newline the substitution took, so an empty answer is one empty line.
    for line in said.split('\n') {
        let (level, message, fix) = read_fields(line);
        out.add(match level {
            "ok" => Item::ok(message),
            "warn" => Item::warn(message, fix),
            "fail" => Item::fail(message, fix),
            other => Item::fail(
                format!("the spend check answered '{other}', which this doctor does not know"),
                "reinstall with ./install.sh so scripts/cost-guard.py matches this doctor",
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::read_fields;

    #[test]
    fn the_shells_read_takes_the_rest_of_the_line_as_the_last_field() {
        assert_eq!(read_fields("warn\ta\tb"), ("warn", "a", "b"));
        assert_eq!(read_fields("warn\ta\tb\tc"), ("warn", "a", "b\tc"));
        assert_eq!(read_fields("warn\ta"), ("warn", "a", ""));
        assert_eq!(read_fields("warn"), ("warn", "", ""));
        assert_eq!(read_fields(""), ("", "", ""));
    }

    #[test]
    fn a_run_of_tabs_is_one_separator_and_the_edges_are_trimmed() {
        assert_eq!(read_fields("\t\twarn\t\ta\t\tb \t"), ("warn", "a", "b "));
        assert_eq!(read_fields("warn\t\t\ta\t\t\tb"), ("warn", "a", "b"));
        assert_eq!(read_fields("ok\tmessage\t"), ("ok", "message", ""));
    }
}
