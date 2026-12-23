//! What the gate reads out of a container's log: killed, environmental, the first failure.

/// bash `looks_killed`: 137 is `SIGKILL` (the memory cap or the OOM killer), 143 is `SIGTERM` (the
/// `--timeout`), 124 is GNU `timeout`. A segfault (139) is absent on purpose: it can be the code
/// under test. A killed container is not a verdict and not a proof.
#[must_use]
pub fn looks_killed(code: i32) -> bool {
    matches!(code, 137 | 143 | 124)
}

/// One shape of `looks_environmental`, matched on one line, ignoring case (`grep -aiE`).
fn shape_matches(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    let contains = |s: &str| l.contains(s);
    if contains("command not found")
        || l.ends_with(": not found")
        || contains("permission denied")
        || contains("cannot execute")
        || contains("exec format error")
        || contains("could not find system library")
        || contains("failed to run custom build command")
        || contains("error while loading shared libraries")
        || contains("[errno 1] operation not permitted")
        || contains("required tool is missing")
    {
        return true;
    }
    // pkg-config[^ ]* (not found|exited|failed)
    let mut from = 0;
    while let Some(at) = l[from..].find("pkg-config") {
        let rest = &l[from + at + "pkg-config".len()..];
        let word_end = rest.find(' ').unwrap_or(rest.len());
        let after = &rest[word_end..];
        if [" not found", " exited", " failed"].iter().any(|s| after.starts_with(s)) {
            return true;
        }
        from += at + 1;
    }
    // linker .?cc.? not found
    let mut from = 0;
    while let Some(at) = l[from..].find("linker ") {
        let rest = &l[from + at + "linker ".len()..];
        for skip in 0..=rest.chars().next().map_or(0, char::len_utf8).min(4) {
            if !rest.is_char_boundary(skip) {
                continue;
            }
            if let Some(tail) = rest[skip..].strip_prefix("cc") {
                for skip2 in 0..=tail.chars().next().map_or(0, char::len_utf8).min(4) {
                    if tail.is_char_boundary(skip2) && tail[skip2..].starts_with(" not found") {
                        return true;
                    }
                }
            }
        }
        from += at + 1;
    }
    false
}

/// A passing case of the shell suite: `PASS ` after any number of spaces (bash `grep -avE '^ *PASS '`).
fn is_passing_case(line: &str) -> bool {
    let body = line.trim_start_matches(' ');
    // A test whose output ends without a newline leaves the next PASS on its line (#430). A FAIL line
    // stays whatever it quotes.
    body.starts_with("PASS ") || (line.contains("  PASS  ") && !body.starts_with("FAIL "))
}

/// bash `looks_environmental`: the last line of the log that matches one of the shapes of a gate
/// that could not run (a missing binary, an unexecutable path, a toolchain that cannot link, an
/// `EPERM` under dropped capabilities, a repository preflight naming a missing tool), or `None`.
/// The shapes are short and specific on purpose: a classifier that calls everything environmental
/// would excuse a real failure. A passing case is never evidence about the environment: the shell
/// suite prints its own test of this function as `PASS` lines that quote the shapes, so every clean
/// run of the whole suite held a match and any failing case was blamed on the container (#392).
#[must_use]
pub fn looks_environmental(log: &str) -> Option<String> {
    log.lines().rfind(|line| !is_passing_case(line) && shape_matches(line)).map(str::to_string)
}

/// bash `failing_cases`: the `FAIL` lines of a run (`^ *FAIL `), at most 20, each cut to 200
/// characters, then `  ... and N more` when there were more. A log with none (a cargo run) gives
/// an empty string and the tail of the log still speaks for it.
#[must_use]
pub fn failing_cases(log: &str) -> String {
    const SHOWN: usize = 20;
    let fails: Vec<&str> =
        log.lines().filter(|line| line.trim_start_matches(' ').starts_with("FAIL ")).collect();
    let mut out: Vec<String> =
        fails.iter().take(SHOWN).map(|line| line.chars().take(200).collect()).collect();
    if fails.len() > SHOWN {
        out.push(format!("  ... and {} more", fails.len() - SHOWN));
    }
    out.join("\n")
}

/// bash `failing_block`: what a refusal prints about the failing cases, which is nothing, or two
/// newlines, a label and the cases indented by four spaces.
#[must_use]
pub fn failing_block(log: &str) -> String {
    let cases = failing_cases(log);
    if cases.is_empty() {
        return String::new();
    }
    let indented: Vec<String> = cases.lines().map(|line| format!("    {line}")).collect();
    format!("\n\n  the failing case(s):\n{}", indented.join("\n"))
}

/// A line of runtime logfmt: `time="..." level=(debug|info|warning|error)`.
fn is_runtime_noise(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("time=\"") else { return false };
    let Some(end) = rest.find('"') else { return false };
    let after = &rest[end + 1..];
    ["debug", "info", "warning", "error"]
        .iter()
        .any(|level| after.starts_with(&format!(" level={level}")))
}

/// bash `first_failure_line`: the line of a failed run that goes into the receipt, at most 200
/// characters. The runtime's own logfmt lines are dropped first. The first line holding
/// `panicked at`, `assertion`, `FAILED`, `FAIL `, `Error` or `error` wins, unless it starts with
/// `PASS ` after spaces; with none, the last non-empty line does.
#[must_use]
pub fn first_failure_line(log: &str) -> String {
    let clean: Vec<&str> = log.lines().filter(|line| !is_runtime_noise(line)).collect();
    let hit = clean
        .iter()
        .find(|line| {
            // A passing case is never the failure, even when its name holds a keyword.
            !is_passing_case(line)
                && ["panicked at", "assertion", "FAILED", "FAIL ", "Error", "error"]
                    .iter()
                    .any(|p| line.contains(p))
        })
        .or_else(|| clean.iter().rev().find(|line| !line.is_empty()));
    hit.map_or_else(String::new, |line| line.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn killed_is_137_143_and_124_and_a_segfault_is_not() {
        for code in [137, 143, 124] {
            assert!(looks_killed(code), "{code}");
        }
        for code in [0, 1, 101, 139, 125, 126, 127] {
            assert!(!looks_killed(code), "{code}");
        }
    }

    #[test]
    fn each_environmental_shape_is_found_and_the_last_matching_line_wins() {
        for line in [
            "sh: 1: python3: not found",
            "bash: git: command not found",
            "/tmp/x: Permission denied",
            "cannot execute binary file",
            "exec format error",
            "The system library `glib-2.0` required by crate `glib-sys` was not found.\nerror: could not find system library",
            "error: failed to run custom build command for `glib-sys v0.18.1`",
            "pkg-config exited with status code 1",
            "pkg-config-rs not found",
            "pkg-config failed",
            "linker `cc` not found",
            "linker cc not found",
            "error while loading shared libraries: libz.so",
            "[Errno 1] Operation not permitted: '/x'",
            "ERROR: required tool is missing: cargo",
        ] {
            assert!(looks_environmental(line).is_some(), "{line:?}");
        }
        let log = "a: command not found\nfine\nb: Permission denied\nmore";
        assert_eq!(looks_environmental(log), Some("b: Permission denied".into()));
    }

    #[test]
    fn a_pass_line_that_starts_with_leaked_text_is_still_a_passing_case() {
        let leaked = "error: failed to run custom build command for `glib-sys v0.18.1`  PASS  a library\n\
                      ERROR: required tool is missing: cargo  PASS  y\n  FAIL  z\n";
        assert_eq!(looks_environmental(leaked), None);
        assert_eq!(first_failure_line(leaked), "  FAIL  z");
        let quoting =
            "  FAIL  release rehearsal: ERROR: required tool is missing: cargo  PASS  y\n";
        assert_eq!(looks_environmental(quoting).as_deref(), Some(quoting.trim_end()));
    }

    #[test]
    fn a_passing_case_that_quotes_an_environmental_shape_is_not_evidence_about_the_environment() {
        // The shell suite prints its own test of `looks_environmental` as PASS lines (#392).
        let log = "  PASS  and so does: bash: git: command not found\n\
                   PASS  and so does: ERROR: required tool is missing: cargo\n\
                   \x20 FAIL  uninstall leaves installed artifacts\n\
                   2737 passed, 1 failed";
        assert_eq!(looks_environmental(log), None);
        // A FAIL line that really is environmental is still found, whatever PASS lines surround it.
        let log = "  PASS  and so does: ERROR: required tool is missing: cargo\n\
                   \x20 FAIL  release rehearsal: ERROR: required tool is missing: cargo\n\
                   \x20 PASS  later";
        assert_eq!(
            looks_environmental(log),
            Some("  FAIL  release rehearsal: ERROR: required tool is missing: cargo".into())
        );
        // `PASS` is matched after spaces only and followed by a space, as `^ *PASS ` is.
        assert!(looks_environmental("\tPASS x: command not found").is_some());
        assert!(looks_environmental("PASSED: x: command not found").is_some());
    }

    #[test]
    fn failing_cases_lists_the_fail_lines_and_nothing_else() {
        let log = "  PASS  one\n  FAIL  case a\nFAIL case b\nnot a FAIL line\n  2 passed, 2 failed";
        assert_eq!(failing_cases(log), "  FAIL  case a\nFAIL case b");
        assert_eq!(failing_cases("Compiling x\ntest result: FAILED. 1 passed; 1 failed"), "");
        assert_eq!(failing_cases(""), "");
    }

    fn fail_lines(n: usize) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        for i in 1..=n {
            writeln!(out, "  FAIL  case {i}").unwrap();
        }
        out
    }

    #[test]
    fn failing_cases_shows_twenty_and_counts_the_rest() {
        let log = fail_lines(25);
        let shown = failing_cases(&log);
        assert_eq!(shown.lines().filter(|l| l.starts_with("  FAIL")).count(), 20);
        assert_eq!(shown.lines().last(), Some("  ... and 5 more"));
        let twenty = fail_lines(20);
        assert!(!failing_cases(&twenty).contains("more"));
    }

    #[test]
    fn a_failing_case_is_cut_to_two_hundred_characters() {
        let log = format!("  FAIL  {}", "x".repeat(400));
        assert_eq!(failing_cases(&log).chars().count(), 200);
    }

    #[test]
    fn the_failing_block_is_empty_without_a_case_and_labelled_with_one() {
        assert_eq!(failing_block("a\nb"), "");
        assert_eq!(
            failing_block("  FAIL  case a\n  FAIL  case b"),
            "\n\n  the failing case(s):\n      FAIL  case a\n      FAIL  case b"
        );
    }

    #[test]
    fn a_dependency_named_pkg_config_is_not_an_environmental_failure() {
        // The bare token once matched `Compiling pkg-config v0.3.33` and blamed the container.
        assert_eq!(looks_environmental("   Compiling pkg-config v0.3.33"), None);
        assert_eq!(looks_environmental("test result: FAILED. 1 passed; 1 failed"), None);
        assert_eq!(looks_environmental(""), None);
    }

    #[test]
    fn a_trailing_not_found_matches_only_at_the_end_of_the_line() {
        assert!(looks_environmental("x: not found").is_some());
        assert_eq!(looks_environmental("x: not found here"), None);
    }

    #[test]
    fn matching_ignores_case() {
        assert!(looks_environmental("PERMISSION DENIED").is_some());
    }

    #[test]
    fn the_first_failure_line_prefers_a_rust_shaped_line() {
        let log =
            "running 2 tests\nthread 'x' panicked at src/lib.rs:3:5:\nassertion failed\nafter";
        assert_eq!(first_failure_line(log), "thread 'x' panicked at src/lib.rs:3:5:");
    }

    #[test]
    fn a_passing_case_that_mentions_error_is_never_the_observed_failure() {
        // The shell suite prints hundreds of PASS lines before the one that fails, and a case
        // name such as "does not quote the error body" holds a failure keyword.
        let log = "  PASS  the alert does not quote the error body as an account\n  FAIL  the alert quotes the body as an account";
        assert_eq!(first_failure_line(log), "  FAIL  the alert quotes the body as an account");
        let only_pass = "  PASS  an error is refused\nlast line";
        assert_eq!(first_failure_line(only_pass), "last line");
    }

    #[test]
    fn runtime_logfmt_is_never_the_observed_failure() {
        let log = "time=\"2026-11-22T10:00:00Z\" level=warning msg=\"Error validating CNI config file\"\nall quiet\nlast line";
        assert_eq!(first_failure_line(log), "last line");
    }

    #[test]
    fn with_no_shaped_line_the_last_non_empty_line_is_used() {
        assert_eq!(first_failure_line("ok\nmismatch of the figure\n\n"), "mismatch of the figure");
        assert_eq!(first_failure_line(""), "");
    }

    #[test]
    fn the_line_is_cut_at_200_characters() {
        let long = format!("Error: {}", "x".repeat(400));
        assert_eq!(first_failure_line(&long).chars().count(), 200);
    }
}
