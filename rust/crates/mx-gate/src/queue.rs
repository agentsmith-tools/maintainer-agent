//! The merge queue: how the gate tells that a base branch has one, how it spells the branch to
//! GitHub, and the two settings of the wait that follows an enqueue.
//!
//! On a base branch whose rules include a merge queue `gh pr merge` does not merge: it adds the pull
//! request to the queue and exits 0, and GitHub lands it when the queue's group has built and passed.
//! The gate reads the rule types of the base branch (`gh api repos/<slug>/rules/branches/<base>`),
//! merges without `--delete-branch` when one of them is the queue (`gh` refuses that flag there), and
//! reads the pull request until it says `MERGED` (bash `queue_detect`, `queue_settings`, `queue_wait`).

/// The `type` of the rule that is a merge queue. GitHub REST docs, "Get rules for a branch"
/// (<https://docs.github.com/en/rest/repos/rules#get-rules-for-a-branch>); the REST description's schema
/// `repository-rule-merge-queue` has `type` enum `["merge_queue"]`. The bash gate has the same
/// word, once, in `MERGE_QUEUE_RULE_TYPE`.
pub const MERGE_QUEUE_RULE_TYPE: &str = "merge_queue";

/// How the base branch takes a merge, read from its rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    /// No merge queue: `gh pr merge` merges, and `--delete-branch` is allowed.
    Direct,
    /// A merge queue: `gh pr merge` enqueues, and `--delete-branch` is refused by `gh`.
    Queue,
}

impl Landing {
    /// A queue when one of the rule types is exactly `merge_queue` (bash `grep -qxF`: a type that
    /// only contains the word is not it). An empty list is a branch with no rules, so no queue; a
    /// list that could not be read never gets here.
    #[must_use]
    pub fn from_rules(types: &[String]) -> Self {
        if types.iter().any(|t| t == MERGE_QUEUE_RULE_TYPE) { Self::Queue } else { Self::Direct }
    }

    /// Whether the merge call may carry `--delete-branch`.
    #[must_use]
    pub fn deletes_branch(self) -> bool {
        self == Self::Direct
    }
}

/// A branch name as one path segment: bash `urllib.parse.quote(branch, safe="")`. Letters, digits and
/// `_.-~` stay, every other byte of the UTF-8 text is `%XX` in capitals, so `release/1.0` is
/// `release%2F1.0`.
#[must_use]
pub fn encode_branch(branch: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(branch.len());
    for byte in branch.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    out
}

/// A setting of the wait that is not a whole number of seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueSettingError {
    /// The setting: `MERGE_QUEUE_POLL_SECONDS` or `MERGE_QUEUE_WAIT_SECONDS`.
    pub name: &'static str,
    /// What it holds; the empty text when it is unset.
    pub value: String,
    /// Present when the value is numeric but below a setting's required floor.
    pub minimum: Option<u64>,
}

/// `MERGE_QUEUE_POLL_SECONDS` and `MERGE_QUEUE_WAIT_SECONDS`, checked before anything is enqueued: a
/// non-whole value would break the wait after enqueue, and a zero poll interval would busy-loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueSettings {
    poll: u64,
    wait: u64,
    wait_text: String,
}

impl QueueSettings {
    /// Digits only, a positive poll interval, the poll judged before the wait, unset values refused.
    pub fn parse(poll: Option<&str>, wait: Option<&str>) -> Result<Self, QueueSettingError> {
        let whole =
            |name: &'static str, value: Option<&str>| {
                let text = value.unwrap_or_default();
                let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
                digits.then(|| text.parse::<u64>().ok()).flatten().ok_or_else(|| {
                    QueueSettingError { name, value: text.to_string(), minimum: None }
                })
            };
        let poll_text = poll.unwrap_or_default();
        let poll = whole("MERGE_QUEUE_POLL_SECONDS", poll)?;
        let wait_seconds = whole("MERGE_QUEUE_WAIT_SECONDS", wait)?;
        if poll == 0 {
            return Err(QueueSettingError {
                name: "MERGE_QUEUE_POLL_SECONDS",
                value: poll_text.to_string(),
                minimum: Some(1),
            });
        }
        Ok(Self { poll, wait: wait_seconds, wait_text: wait.unwrap_or_default().to_string() })
    }

    /// Seconds between two reads.
    #[must_use]
    pub fn poll_seconds(&self) -> u64 {
        self.poll
    }

    /// Seconds the wait lasts at most.
    #[must_use]
    pub fn wait_seconds(&self) -> u64 {
        self.wait
    }

    /// The wait as it was written, which is what the messages print.
    #[must_use]
    pub fn wait_text(&self) -> &str {
        &self.wait_text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(types: &[&str]) -> Vec<String> {
        types.iter().map(|t| (*t).to_string()).collect()
    }

    #[test]
    fn the_rule_type_is_merge_queue_and_only_a_whole_line_of_it_is_a_queue() {
        assert_eq!(MERGE_QUEUE_RULE_TYPE, "merge_queue");
        assert_eq!(Landing::from_rules(&rules(&["deletion", "merge_queue"])), Landing::Queue);
        assert_eq!(Landing::from_rules(&rules(&["merge_queue"])), Landing::Queue);
        // `grep -qxF merge_queue` in the bash: a type that merely contains the word is not it.
        assert_eq!(
            Landing::from_rules(&rules(&["merge_queue_v2", "x_merge_queue", "Merge_Queue"])),
            Landing::Direct
        );
        assert_eq!(Landing::from_rules(&rules(&["merge_queue "])), Landing::Direct);
    }

    #[test]
    fn an_empty_rule_list_is_no_queue() {
        assert_eq!(Landing::from_rules(&[]), Landing::Direct);
    }

    #[test]
    fn only_a_queue_drops_delete_branch() {
        assert!(Landing::Direct.deletes_branch());
        assert!(!Landing::Queue.deletes_branch());
    }

    #[test]
    fn a_branch_is_percent_encoded_like_python_quote_with_no_safe_characters() {
        // `urllib.parse.quote(branch, safe="")` in the bash gate.
        for (branch, want) in [
            ("main", "main"),
            ("release/1.0", "release%2F1.0"),
            ("x~y_z.w-v", "x~y_z.w-v"),
            ("a b", "a%20b"),
            ("feat/\u{fc}n", "feat%2F%C3%BCn"),
            ("100%", "100%25"),
            ("a?b#c", "a%3Fb%23c"),
        ] {
            assert_eq!(encode_branch(branch), want, "{branch}");
        }
    }

    #[test]
    fn the_settings_are_whole_seconds_and_nothing_else() {
        let ok = QueueSettings::parse(Some("20"), Some("1500")).unwrap();
        assert_eq!((ok.poll_seconds(), ok.wait_seconds(), ok.wait_text()), (20, 1500, "1500"));
        // A leading zero is still a whole number, and the text keeps what was written.
        let zeros = QueueSettings::parse(Some("0020"), Some("0300")).unwrap();
        assert_eq!(
            (zeros.poll_seconds(), zeros.wait_seconds(), zeros.wait_text()),
            (20, 300, "0300")
        );
        for bad in ["", "soon", "1.5", "-1", " 5", "5 ", "+5", "1e3", "0x10"] {
            assert_eq!(
                QueueSettings::parse(Some(bad), Some("1500")),
                Err(QueueSettingError {
                    name: "MERGE_QUEUE_POLL_SECONDS",
                    value: bad.to_string(),
                    minimum: None
                }),
                "{bad:?}"
            );
            assert_eq!(
                QueueSettings::parse(Some("20"), Some(bad)),
                Err(QueueSettingError {
                    name: "MERGE_QUEUE_WAIT_SECONDS",
                    value: bad.to_string(),
                    minimum: None
                }),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn an_unset_setting_is_refused_as_the_empty_text_and_the_poll_is_judged_first() {
        assert_eq!(
            QueueSettings::parse(None, Some("1500")),
            Err(QueueSettingError {
                name: "MERGE_QUEUE_POLL_SECONDS",
                value: String::new(),
                minimum: None
            })
        );
        assert_eq!(
            QueueSettings::parse(Some("20"), None),
            Err(QueueSettingError {
                name: "MERGE_QUEUE_WAIT_SECONDS",
                value: String::new(),
                minimum: None
            })
        );
        assert_eq!(
            QueueSettings::parse(Some("x"), Some("y")).unwrap_err().name,
            "MERGE_QUEUE_POLL_SECONDS"
        );
    }

    #[test]
    fn a_zero_poll_interval_is_refused_before_the_queue_wait() {
        assert_eq!(
            QueueSettings::parse(Some("0"), Some("1500")),
            Err(QueueSettingError {
                name: "MERGE_QUEUE_POLL_SECONDS",
                value: "0".into(),
                minimum: Some(1),
            })
        );
        // The refused text is kept as written, as the bash gate prints it.
        assert_eq!(
            QueueSettings::parse(Some("00"), Some("1500")),
            Err(QueueSettingError {
                name: "MERGE_QUEUE_POLL_SECONDS",
                value: "00".into(),
                minimum: Some(1),
            })
        );
    }

    #[test]
    fn the_wait_is_parsed_before_the_minimum_poll_interval_is_checked() {
        assert_eq!(
            QueueSettings::parse(Some("0"), Some("soon")),
            Err(QueueSettingError {
                name: "MERGE_QUEUE_WAIT_SECONDS",
                value: "soon".into(),
                minimum: None,
            })
        );
    }

    #[test]
    fn a_number_too_large_for_the_clock_is_refused_and_not_wrapped() {
        let huge = "99999999999999999999999999";
        assert!(QueueSettings::parse(Some("20"), Some(huge)).is_err());
        assert!(QueueSettings::parse(Some(huge), Some("1500")).is_err());
    }
}
