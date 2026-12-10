//! What the machine allows a run, as pure decisions: the host limits of `lib/run.sh`
//! (`host_limits_check`, `host_hash`, `catchup_wait`, `take_host_slot`, `disk_floor`;
//! magent#361).
//!
//! The functions here read no file, run no program and ask no clock. The callers in
//! `pass/limits.rs` gather the facts (the `df` answer, the text of `storage.conf`, which
//! paths exist) and these turn them into the numbers and lines the bash prints, so each rule
//! has a test without a process.
//!
//! # What the bash does, kept
//!
//! - A limit that is not a number refuses the run: there is no silent fallback.
//! - [`host_hash`] is FNV-1a over the bytes of `profile/task`, 32 bits. A unit lands on the same
//!   catch-up offset and the same first slot on every run, so both can be tested.
//! - `df` is asked about the nearest directory that exists ([`nearest_existing`]), and a
//!   `df` whose answer is not a number refuses the run ([`parse_df`]).
//!
//! # What differs, on purpose
//!
//! - The bash reads one character of a name where this reads one byte. The two agree on every
//!   name of ASCII letters, digits and punctuation, which is every profile and task name the
//!   suite uses; a profile directory named with a multibyte character hashes to another offset
//!   here than under a UTF-8 bash.

use mx_profile::overdue;
use std::path::{Path, PathBuf};

/// The FNV-1a 32-bit offset basis and prime.
const FNV_OFFSET: u32 = 2_166_136_261;
const FNV_PRIME: u32 = 16_777_619;

/// `maintainer_timer_jitter` over the answer of `systemctl --user show <timer> -p
/// RandomizedDelayUSec -p AccuracyUSec`: the delay in whole seconds, 0 when the property is
/// missing or not a timespan, and the accuracy in whole seconds, or `None` when it is missing or
/// not a timespan, so each caller says what an unreadable accuracy means to it: the cadence gate
/// counts it as 0 ([`gate_tolerance`]) and the catch-up spread as systemd's own default of
/// [`DEFAULT_ACCURACY_SECONDS`].
#[must_use]
pub fn timer_jitter(shown: &str) -> (i64, Option<i64>) {
    let seconds = |key: &str| overdue::prop(shown, key).and_then(overdue::parse_span);
    (seconds("RandomizedDelayUSec").unwrap_or(0), seconds("AccuracyUSec"))
}

/// `AccuracySec` when systemd does not say: its default, one minute.
pub const DEFAULT_ACCURACY_SECONDS: i64 = 60;

/// `maintainer_gate_tolerance`: the seconds a timer may fire early or late of the time it was set
/// for, `RandomizedDelaySec` plus `AccuracySec`, an unreadable accuracy counting as 0.
#[must_use]
pub fn gate_tolerance(jitter: (i64, Option<i64>)) -> i64 {
    jitter.0.saturating_add(jitter.1.unwrap_or(0))
}

/// Whether a start `late` seconds after the time its timer was set for is a catch-up: later than
/// the timer's own jitter, the accuracy being [`DEFAULT_ACCURACY_SECONDS`] when unreadable.
#[must_use]
pub fn is_catchup(late: i64, jitter: (i64, Option<i64>)) -> bool {
    late > jitter.0.saturating_add(jitter.1.unwrap_or(DEFAULT_ACCURACY_SECONDS))
}

/// Most digits `MIN_FREE_GIB` and `MIN_FREE_TMP_GIB` may have, so 999999 GiB is the largest floor: the bash multiplies
/// it by 1048576 in shell arithmetic and a longer number can wrap to a negative one.
pub const MIN_FREE_GIB_DIGITS: usize = 6;

/// KiB in a GiB: `MIN_FREE_GIB * 1048576` is the floor in the unit `df -k` prints.
pub const KIB_PER_GIB: u128 = 1_048_576;

/// `host_hash`: FNV-1a over the bytes of `text`, 32 bits.
#[must_use]
pub fn host_hash(text: &str) -> u32 {
    text.bytes().fold(FNV_OFFSET, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(FNV_PRIME))
}

/// The seconds a catch-up waits: the hash of `profile/task` modulo `spread + 1`, so a spread of
/// 0 never waits and a spread of 600 picks one of 601 offsets.
#[must_use]
pub fn catchup_offset(profile: &str, task: &str, spread: u64) -> u64 {
    let hash = u128::from(host_hash(&format!("{profile}/{task}")));
    u64::try_from(hash % (u128::from(spread) + 1)).unwrap_or(u64::MAX)
}

/// The slot a run queues on when every slot is busy, 1-based: the hash of `profile/task` modulo
/// `max_runs`, plus one. `max_runs` is at least 1 here because [`positive`] refused 0.
#[must_use]
pub fn queue_slot(profile: &str, task: &str, max_runs: u64) -> u64 {
    let hash = u128::from(host_hash(&format!("{profile}/{task}")));
    u64::try_from(hash % u128::from(max_runs.max(1))).unwrap_or(0) + 1
}

/// `case "$x" in ''|*[!0-9]*) refuse ;; esac`: all ASCII digits and at least one. A number too
/// big for 64 bits saturates, which stays a number, as the case pattern accepts it.
#[must_use]
pub fn digits(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(text.parse().unwrap_or(u64::MAX))
}

/// `case "$x" in ''|*[!0-9]*|0|0[0-9]*) refuse ;; esac`: a whole number of at least 1 with no
/// leading zero, which a shell would read as octal.
#[must_use]
pub fn positive(text: &str) -> Option<u64> {
    if text.starts_with('0') {
        return None;
    }
    digits(text)
}

/// The `graphroot` of a `storage.conf`: the first line shaped `graphroot = "<path>"`, with
/// blanks allowed around the name, the `=` and after the closing quote, and nothing else on the
/// line (a trailing comment makes the line not match). `None` when no line matches or the path
/// is empty, which the caller reads as "use the default".
///
/// This is `sed -n 's/^[[:space:]]*graphroot[[:space:]]*=[[:space:]]*"\(.*\)"[[:space:]]*$/\1/p'
/// | head -1`, whose `.*` is greedy: the path runs to the last quote of the line.
#[must_use]
pub fn graphroot(conf: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\x0b' | b'\x0c' | b'\r');
    let skip = |bytes: &[u8]| -> usize { bytes.iter().take_while(|byte| blank(byte)).count() };
    for line in conf.split(|byte| *byte == b'\n') {
        let line = &line[skip(line)..];
        let Some(rest) = line.strip_prefix(b"graphroot") else { continue };
        let rest = &rest[skip(rest)..];
        let Some(rest) = rest.strip_prefix(b"=") else { continue };
        let rest = &rest[skip(rest)..];
        let Some(rest) = rest.strip_prefix(b"\"") else { continue };
        let end = rest.len() - rest.iter().rev().take_while(|byte| blank(byte)).count();
        let Some(path) = rest[..end].strip_suffix(b"\"") else { continue };
        if path.is_empty() {
            return None;
        }
        return Some(PathBuf::from(std::ffi::OsStr::from_bytes(path)));
    }
    None
}

/// `while [ ! -e "$probe" ] && [ "$probe" != / ] && [ "$probe" != . ]; do probe=$(dirname ...)`:
/// the path itself when it exists, else its nearest ancestor that does, stopping at `/` or `.`.
/// `dirname` of a bare name is `.`, and of an empty string too.
#[must_use]
pub fn nearest_existing(path: &Path, exists: &dyn Fn(&Path) -> bool) -> PathBuf {
    let mut probe = path.to_path_buf();
    while !exists(&probe) && probe != Path::new("/") && probe != Path::new(".") {
        probe = match probe.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        };
    }
    probe
}

/// The two facts of a `df -Pk` answer the floor needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DfRow {
    /// The `Available` column, KiB, when it is a number.
    pub avail_kib: Option<u64>,
    /// The `Mounted on` column: the fields from the sixth on, joined by one blank, as the awk
    /// of the bash rebuilds the line.
    pub mount: String,
}

/// `awk 'NR == 2 { a = $4; $1 = $2 = $3 = $4 = $5 = ""; sub(/^ +/, ""); ... }'` over the text of
/// `df -Pk`: the second line, split on blanks. A text with no second line has no usable row, and
/// neither has a line whose fourth field is empty or not a number.
#[must_use]
pub fn parse_df(text: &str) -> DfRow {
    let fields: Vec<&str> =
        text.lines().nth(1).map(|row| row.split_whitespace().collect()).unwrap_or_default();
    let avail_kib = fields.get(3).and_then(|field| digits(field));
    let mount = fields.get(5..).map(|rest| rest.join(" ")).unwrap_or_default();
    DfRow { avail_kib, mount }
}

/// `[ "$avail" -ge $(( MIN_FREE_GIB * 1048576 )) ]`.
#[must_use]
pub fn meets_floor(avail_kib: u64, min_free_gib: u64) -> bool {
    u128::from(avail_kib) >= u128::from(min_free_gib) * KIB_PER_GIB
}

/// `awk 'BEGIN { printf "%.1f", k / 1048576 }'`: GiB with one decimal, rounded half to even as C
/// does. Integer arithmetic, because the quotient of an integer by 2^20 is exact in binary and
/// the tie has to fall where the C library puts it.
#[must_use]
pub fn gib_text(kib: u64) -> String {
    let scaled = u128::from(kib) * 10;
    let (mut tenths, rest) = (scaled / KIB_PER_GIB, scaled % KIB_PER_GIB);
    let half = KIB_PER_GIB / 2;
    if rest > half || (rest == half && tenths % 2 == 1) {
        tenths += 1;
    }
    format!("{}.{}", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_hash_is_fnv_1a_over_the_bytes() {
        // The reference values of the 32-bit FNV-1a: the empty string is the offset basis.
        assert_eq!(host_hash(""), 2_166_136_261);
        assert_eq!(host_hash("a"), 0xe40c_292c);
        assert_eq!(host_hash("foobar"), 0xbf9c_f968);
    }

    #[test]
    fn host_hash_matches_the_bash_for_the_names_of_the_suite() {
        // Printed by `host_hash` of lib/run.sh, bash 5.3, for each name.
        for (name, expect) in [
            ("magent/review", 2_216_159_226_u32),
            ("mojo-dllm/issues", 373_121_123),
            ("sysknife/ci", 1_101_662_688),
        ] {
            assert_eq!(host_hash(name), expect, "{name}");
        }
    }

    #[test]
    fn the_offset_and_the_slot_are_the_hash_modulo_their_range() {
        // 2216159226 % 601 = 574, 2216159226 % 3 = 0 and 1101662688 % 600 = 288.
        assert_eq!(catchup_offset("magent", "review", 600), 574);
        assert_eq!(queue_slot("magent", "review", 3), 1);
        assert_eq!(catchup_offset("sysknife", "ci", 599), 288);
    }

    #[test]
    fn the_timers_delay_and_accuracy_are_read_in_whole_seconds() {
        let shown = "RandomizedDelayUSec=5min\nAccuracyUSec=1min\n";
        assert_eq!(timer_jitter(shown), (300, Some(60)));
        assert_eq!(gate_tolerance(timer_jitter(shown)), 360);
        // Rounded up, as the awk of the bash rounds a fraction of a second.
        assert_eq!(timer_jitter("RandomizedDelayUSec=1.5s\nAccuracyUSec=0\n"), (2, Some(0)));
    }

    #[test]
    fn an_unreadable_property_is_a_delay_of_zero_and_an_accuracy_of_nothing() {
        for shown in
            ["", "Id=maintainer@a-b.timer\n", "RandomizedDelayUSec=infinity\nAccuracyUSec=soon\n"]
        {
            assert_eq!(timer_jitter(shown), (0, None), "{shown:?}");
        }
        // One property read, the other not: each stands alone.
        assert_eq!(timer_jitter("AccuracyUSec=1min\n"), (0, Some(60)));
        assert_eq!(timer_jitter("RandomizedDelayUSec=5min\n"), (300, None));
    }

    #[test]
    fn the_gate_counts_an_unreadable_accuracy_as_zero_and_the_spread_as_a_minute() {
        assert_eq!(gate_tolerance((300, None)), 300);
        assert_eq!(gate_tolerance((0, None)), 0);
        // 300 s of delay and the default minute: 360 s late is on time, 361 s is a catch-up.
        assert!(!is_catchup(360, (300, None)));
        assert!(is_catchup(361, (300, None)));
        // A readable accuracy of 0 is 0, not the default.
        assert!(is_catchup(301, (300, Some(0))));
        assert!(!is_catchup(300, (300, Some(0))));
    }

    #[test]
    fn a_spread_of_zero_never_waits_and_a_spread_picks_an_offset_inside_it() {
        assert_eq!(catchup_offset("magent", "review", 0), 0);
        for spread in [1_u64, 59, 600, 3599] {
            let offset = catchup_offset("magent", "review", spread);
            assert!(offset <= spread, "{offset} > {spread}");
        }
    }

    #[test]
    fn the_queue_slot_is_one_based_and_inside_the_slots() {
        assert_eq!(queue_slot("magent", "review", 1), 1);
        for max in [2_u64, 3, 7] {
            let slot = queue_slot("sysknife", "ci", max);
            assert!((1..=max).contains(&slot), "{slot} outside 1..={max}");
        }
    }

    #[test]
    fn digits_reads_the_case_pattern_of_the_bash() {
        assert_eq!(digits("0"), Some(0));
        assert_eq!(digits("007"), Some(7));
        assert_eq!(digits("600"), Some(600));
        for bad in ["", "-1", "+1", "1.5", "6h", " 6", "6 ", "0x10", "٣"] {
            assert_eq!(digits(bad), None, "{bad:?}");
        }
        assert_eq!(digits("99999999999999999999"), Some(u64::MAX), "saturates, stays a number");
    }

    #[test]
    fn positive_refuses_zero_and_a_leading_zero() {
        assert_eq!(positive("1"), Some(1));
        assert_eq!(positive("10"), Some(10));
        for bad in ["", "0", "00", "01", "-1", "two", "1.0"] {
            assert_eq!(positive(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn graphroot_is_the_first_line_that_names_one() {
        let conf = b"[storage]\ndriver = \"overlay\"\ngraphroot = \"/data/containers\"\ngraphroot = \"/other\"\n";
        assert_eq!(graphroot(conf), Some(PathBuf::from("/data/containers")));
    }

    #[test]
    fn graphroot_allows_blanks_around_the_equals_sign_and_after_the_quote() {
        assert_eq!(graphroot(b"  graphroot=\"/a\""), Some(PathBuf::from("/a")));
        assert_eq!(graphroot(b"\tgraphroot\t=\t\"/a b\" \t\r\n"), Some(PathBuf::from("/a b")));
    }

    #[test]
    fn graphroot_with_a_trailing_comment_or_no_quotes_names_nothing() {
        assert_eq!(graphroot(b"graphroot = \"/a\" # moved\n"), None);
        assert_eq!(graphroot(b"graphroot = /a\n"), None);
        assert_eq!(graphroot(b"graphroot = \"/a\n"), None);
        assert_eq!(graphroot(b"# graphroot = \"/a\"\n"), None);
        assert_eq!(graphroot(b"graphrootx = \"/a\"\n"), None);
        assert_eq!(graphroot(b""), None);
    }

    #[test]
    fn graphroot_runs_to_the_last_quote_of_the_line() {
        assert_eq!(graphroot(b"graphroot = \"/a\"b\"\n"), Some(PathBuf::from("/a\"b")));
    }

    #[test]
    fn an_empty_graphroot_is_no_graphroot() {
        assert_eq!(graphroot(b"graphroot = \"\"\n"), None);
    }

    #[test]
    fn a_missing_path_is_asked_about_through_its_nearest_existing_ancestor() {
        let exists = |path: &Path| path == Path::new("/var") || path == Path::new("/");
        assert_eq!(nearest_existing(Path::new("/var/lib/x/y"), &exists), PathBuf::from("/var"));
        assert_eq!(nearest_existing(Path::new("/var"), &exists), PathBuf::from("/var"));
        assert_eq!(nearest_existing(Path::new("/nowhere/at/all"), &exists), PathBuf::from("/"));
        let nothing = |_: &Path| false;
        assert_eq!(nearest_existing(Path::new("a/b"), &nothing), PathBuf::from("."));
        assert_eq!(nearest_existing(Path::new(""), &nothing), PathBuf::from("."));
        assert_eq!(nearest_existing(Path::new("/a/b/"), &nothing), PathBuf::from("/"));
    }

    #[test]
    fn a_df_row_gives_the_available_kib_and_the_mount() {
        let text = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n/dev/nvme0n1p2   491030528 300000000 166000000      65% /home\n";
        assert_eq!(
            parse_df(text),
            DfRow { avail_kib: Some(166_000_000), mount: "/home".to_string() }
        );
    }

    #[test]
    fn a_mount_with_blanks_is_rejoined_by_single_blanks() {
        let text = "Filesystem 1024-blocks Used Available Capacity Mounted on\ntmpfs 10 5 5 50% /mnt/a  b\n";
        assert_eq!(parse_df(text).mount, "/mnt/a b");
    }

    #[test]
    fn a_df_answer_with_no_usable_row_has_no_available_figure() {
        for text in [
            "",
            "Filesystem 1024-blocks Used Available Capacity Mounted on\n",
            "Filesystem 1024-blocks Used Available Capacity Mounted on\nx y z\n",
            "Filesystem 1024-blocks Used Available Capacity Mounted on\nx 1 2 many 3% /\n",
            "Filesystem 1024-blocks Used Available Capacity Mounted on\nx 1 2 -5 3% /\n",
        ] {
            assert_eq!(parse_df(text).avail_kib, None, "{text:?}");
        }
    }

    #[test]
    fn the_floor_is_met_at_exactly_min_free_gib() {
        assert!(meets_floor(10 * 1_048_576, 10));
        assert!(!meets_floor(10 * 1_048_576 - 1, 10));
        // No overflow in the product, whatever the numbers.
        assert!(meets_floor(u64::MAX, 1));
        assert!(!meets_floor(u64::MAX, u64::MAX));
    }

    #[test]
    fn free_space_is_shown_in_gib_with_one_decimal_rounded_as_c_rounds() {
        assert_eq!(gib_text(0), "0.0");
        assert_eq!(gib_text(1_048_576), "1.0");
        assert_eq!(gib_text(9 * 1_048_576 + 524_288), "9.5");
        // 0.25 GiB is a tie between 0.2 and 0.3: C picks the even one.
        assert_eq!(gib_text(262_144), "0.2");
        // 0.75 GiB is a tie between 0.7 and 0.8: C picks the even one.
        assert_eq!(gib_text(786_432), "0.8");
        // Values checked against awk's printf "%.1f" in the shell.
        assert_eq!(gib_text(10_476_380), "10.0");
        assert_eq!(gib_text(1_900_000), "1.8");
        assert_eq!(gib_text(10_223_616), "9.8");
        assert_eq!(gib_text(11), "0.0");
    }
}
