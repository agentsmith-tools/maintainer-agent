//! `release-check`: the CHANGELOG reading and the verdict as pure functions, and
//! the command over a scripted process fake.

mod common;

use common::{Rig, Scratch, settings, settings_with};
use mx_repo::release::{
    ChangelogFacts, Verdict, changelog_facts, closing_lines, cmd_release_check, digit_is_middle,
    unreleased_section, verdict,
};

fn facts(text: &str) -> ChangelogFacts {
    changelog_facts(Some(text.as_bytes()))
}

// ---- the Unreleased section -------------------------------------------------------------------

#[test]
fn the_unreleased_section_runs_from_its_heading_to_the_next_version_heading_and_drops_both() {
    let text = "# Changelog\n\n## [Unreleased]\n\n### Added\n\n- x\n\n## [1.0.0] - 2026-01-01\n\n### Security\n\n- old\n";
    assert_eq!(unreleased_section(text.as_bytes()), b"\n### Added\n\n- x");
}

#[test]
fn a_second_unreleased_heading_after_a_version_heading_opens_a_second_range() {
    // `sed -n '/start/,/end/p'` restarts after each range, so both sections count.
    let text =
        "## [Unreleased]\n- a\n## [1.0.0]\n- old\n## [Unreleased]\n- b\n## [0.9.0]\n- older\n";
    assert_eq!(unreleased_section(text.as_bytes()), b"- a\n- b");
}

#[test]
fn a_section_with_no_version_heading_after_it_runs_to_the_end_of_the_file() {
    assert_eq!(unreleased_section(b"## [Unreleased]\n- a\n- b\n"), b"- a\n- b");
}

#[test]
fn every_line_that_starts_with_two_hashes_and_a_bracket_is_dropped_even_inside_the_section() {
    assert_eq!(
        unreleased_section(b"## [Unreleased]\n- a\n## [Note] odd\n- b\n## [1.0.0]\n"),
        b"- a\n- b"
    );
}

#[test]
fn a_changelog_without_an_unreleased_heading_has_an_empty_section() {
    assert_eq!(unreleased_section(b"# Changelog\n## [1.0.0]\n- x\n"), b"");
    assert_eq!(unreleased_section(b""), b"");
}

#[test]
fn a_last_line_with_no_newline_is_still_read() {
    assert_eq!(unreleased_section(b"## [Unreleased]\n### Security"), b"### Security");
}

#[test]
fn the_unreleased_match_is_a_prefix_of_the_line_so_trailing_text_still_opens_it() {
    assert_eq!(unreleased_section(b"## [Unreleased] - soon\n- a\n"), b"- a");
    assert_eq!(unreleased_section(b" ## [Unreleased]\n- a\n"), b"");
}

// ---- the counts --------------------------------------------------------------------------------

#[test]
fn security_and_added_are_counted_as_lines_that_start_with_the_heading() {
    let f = facts(
        "## [Unreleased]\n### Security\n### Security notes\n### Addedum\n  ### Added\n### Added\n## [1.0.0]\n### Security\n",
    );
    assert_eq!(f.security, 2, "### Security and ### Security notes, not the one under 1.0.0");
    assert_eq!(f.added, 2, "### Addedum starts with the heading; the indented one does not");
}

#[test]
fn removed_capability_wording_is_counted_per_line_and_ignores_case() {
    let f = facts(
        "## [Unreleased]\n- Node 18 is no longer supported\n- a call that used to succeed now fails\n- used to work\n\
         - the gate refuses stale input\n- the gate REFUSES odd input\n- no longer and no longer\n- nothing here\n## [1.0.0]\n",
    );
    assert_eq!(f.breaking, 6, "the last line with two phrases counts once");
}

#[test]
fn the_wording_needs_the_whole_phrase() {
    let f = facts(
        "## [Unreleased]\n- used to  work\n- usedto work\n- no  longer\n- refuse\n## [1.0.0]\n",
    );
    assert_eq!(f.breaking, 0);
}

#[test]
fn a_section_of_blank_lines_is_empty_and_one_with_text_is_not() {
    assert!(facts("## [Unreleased]\n   \n\t\n\n## [1.0.0]\n").empty);
    assert!(!facts("## [Unreleased]\n- x\n## [1.0.0]\n").empty);
    assert!(changelog_facts(None).empty, "no CHANGELOG reads as an empty section");
}

#[test]
fn the_newest_version_heading_is_the_first_heading_with_a_digit_in_the_whole_file() {
    let f = facts("# C\n## [Unreleased]\n## [1.2.0] - 2026-02-02\n## [1.1.0]\n");
    assert_eq!(f.newest_heading.as_deref(), Some("## [1.2.0] - 2026-02-02"));
    assert_eq!(facts("## [Unreleased]\n").newest_heading, None);
    assert_eq!(changelog_facts(None).newest_heading, None);
}

// ---- the verdict -------------------------------------------------------------------------------

#[test]
fn the_verdict_reads_the_production_count_first() {
    assert_eq!(verdict(0, 0, 0), Verdict::DocsOnly);
    assert_eq!(
        verdict(0, 3, 3),
        Verdict::DocsOnly,
        "pins current behaviour: no production file, so a release is optional"
    );
    assert_eq!(verdict(2, 0, 0), Verdict::Worthwhile);
    assert_eq!(verdict(2, 1, 0), Verdict::ReleaseDue);
    assert_eq!(verdict(2, 0, 1), Verdict::ReleaseDue);
}

#[test]
fn the_digit_rule_does_not_read_the_production_count() {
    assert!(digit_is_middle(1, 0));
    assert!(digit_is_middle(0, 1));
    assert!(!digit_is_middle(0, 0));
}

#[test]
fn the_closing_lines_for_each_verdict_are_the_bash_s_text() {
    let none = facts("## [Unreleased]\n- x\n");
    assert_eq!(
        closing_lines(1, &none),
        [
            "verdict: release worthwhile; production code changed.",
            "digit:   last. Compatible additions and fixes.",
            "",
            "Cutting one is a human decision: crates.io and npm versions can never be",
            "replaced.",
        ]
    );
    let sec = facts("## [Unreleased]\n### Security\n");
    assert_eq!(
        closing_lines(1, &sec),
        [
            "verdict: RELEASE DUE. A fix that removes a capability, or a security",
            "         fix, is sitting unreleased, so every installed copy is still",
            "         affected.",
            "digit:   middle. Something that used to succeed now refuses, which",
            "         docs/release.md counts as a break in the 0.y series.",
            "",
            "Cutting one is a human decision: crates.io and npm versions can never be",
            "replaced.",
        ]
    );
    assert_eq!(closing_lines(0, &sec)[0], "verdict: docs and tests only. A release is optional.");
    assert_eq!(
        closing_lines(0, &sec)[1],
        "digit:   middle. Something that used to succeed now refuses, which"
    );
}

// ---- the command -------------------------------------------------------------------------------

const FETCH_TAGS: &[&str] = &["git", "fetch", "-q", "--tags", "origin"];
const DESCRIBE: &[&str] = &["git", "describe", "--tags", "--abbrev=0", "origin/main"];

#[test]
fn a_repository_with_no_tag_says_no_tags_after_the_fetch_and_exits_1() {
    let scratch = Scratch::new("rel-notag");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.reply(DESCRIBE, 128, "", "fatal: No names found\n");
    let got = rig
        .run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).expect_err("stops").0);
    assert_eq!(got.code, 1);
    assert_eq!(got.out, "");
    assert_eq!(got.err, "maintainer-repo: no tags\n", "describe's own error goes to /dev/null");
}

#[test]
fn no_commits_since_the_tag_prints_three_lines_and_stops_before_the_log() {
    let scratch = Scratch::new("rel-nothing");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "0\n");
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap());
    assert_eq!(got.code, 0);
    assert_eq!(
        got.out_lines(),
        ["  last tag: v1.0.0", "  commits since: 0", "  verdict: nothing to release"]
    );
    assert_eq!(rig.argvs().len(), 3);
}

#[test]
fn the_tag_fetch_is_not_checked_and_git_s_error_goes_to_standard_error() {
    let scratch = Scratch::new("rel-fetch");
    let rig = Rig::new();
    rig.reply(FETCH_TAGS, 128, "", "fatal: unreachable\n");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "0\n");
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap());
    assert_eq!(got.code, 0);
    assert_eq!(got.err, "fatal: unreachable\n");
}

#[test]
fn a_failed_rev_list_leaves_the_count_empty_and_the_report_goes_on() {
    // Pins current behaviour: `n` is empty, `[ "$n" = 0 ]` is false, and the
    // report continues with `commits since: ` and nothing after it.
    let scratch = Scratch::new("rel-revlist");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.reply(
        &["git", "rev-list", "--count", "v1.0.0..origin/main"],
        128,
        "",
        "fatal: bad range\n",
    );
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap());
    assert_eq!(got.err, "fatal: bad range\n");
    assert_eq!(got.out_lines()[..2], ["  last tag: v1.0.0", "  commits since: "]);
}

/// A scripted history: two commits since v1.0.0.
fn history(rig: &Rig, prod: &str, shipped: &str) {
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "2\n");
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "bbb2222 second\naaa1111 first\n");
    rig.ok(&["git", "diff", "--name-only", "v1.0.0..origin/main", "--", "crates/*/src/*"], prod);
    rig.ok(&["git", "diff", "--name-only", "v1.0.0..origin/main", "--", "crates/*"], shipped);
}

#[test]
fn the_full_report_prints_the_log_counts_sections_verdict_and_digit() {
    let scratch = Scratch::new("rel-full");
    scratch.file(
        "CHANGELOG.md",
        "# C\n\n## [Unreleased]\n\n### Added\n\n- a thing\n\n## [1.0.0] - 2026-01-01\n",
    );
    let rig = Rig::new();
    history(&rig, "crates/x/src/lib.rs\n", "crates/x/src/lib.rs\ncrates/y/tests/t.rs\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let settings = settings_with(
        &scratch.0,
        "/state",
        "on",
        &[("PROD_GLOBS", "crates/*/src/*"), ("SHIPPED_GLOBS", "crates/*")],
    );
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings).unwrap());
    assert_eq!(got.code, 0);
    assert_eq!(
        got.out,
        "  last tag: v1.0.0\n  commits since: 2\n\n    bbb2222 second\n    aaa1111 first\n\n\
         \x20 CHANGELOG read from:        the working tree (main)\n\
         \x20 production files touched:  1\n  shipped surface touched:    2\n\
         \x20 CHANGELOG Security section: no\n  CHANGELOG Added section:    yes\n\
         \x20 removed-capability wording: 0 occurrence(s)\n\n\
         \x20 verdict: release worthwhile; production code changed.\n\
         \x20 digit:   last. Compatible additions and fixes.\n  \n\
         \x20 Cutting one is a human decision: crates.io and npm versions can never be\n  replaced.\n"
    );
}

#[test]
fn globs_reach_git_as_separate_words_after_a_double_dash_and_are_not_expanded() {
    let scratch = Scratch::new("rel-globs");
    scratch.file("CHANGELOG.md", "## [Unreleased]\n- x\n## [1.0.0]\n");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "1\n");
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "a1 x\n");
    rig.ok(&["git", "diff", "--name-only", "v1.0.0..origin/main", "--", "a/*", "b/*.rs"], "a/1\n");
    rig.ok(&["git", "diff", "--name-only", "v1.0.0..origin/main", "--", "c/*"], "");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let settings = settings_with(
        &scratch.0,
        "/state",
        "on",
        &[("PROD_GLOBS", "  a/*\tb/*.rs  "), ("SHIPPED_GLOBS", "c/*")],
    );
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings).unwrap());
    assert!(got.out.contains("  production files touched:  1\n"), "{}", got.out);
    assert!(got.out.contains("  shipped surface touched:    0\n"), "{}", got.out);
    assert!(
        got.out.contains("nothing that installs has changed since v1.0.0, so a\n"),
        "{}",
        got.out
    );
}

#[test]
fn a_profile_with_no_globs_warns_and_counts_zero_without_asking_git() {
    let scratch = Scratch::new("rel-noglobs");
    scratch.file("CHANGELOG.md", "## [Unreleased]\n- x\n## [1.0.0]\n");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "1\n");
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "a1 x\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap());
    assert!(
        got.out
            .contains("  WARNING: this profile declares no PROD_GLOBS, so the production-file\n")
    );
    assert!(
        got.out.contains(
            "  WARNING: this profile declares no SHIPPED_GLOBS, so nothing below can say\n"
        )
    );
    assert!(got.out.contains("  production files touched:  0\n"));
    assert!(!got.out.contains("shipped surface touched"));
    assert!(rig.calls_starting(&["git", "diff"]).is_empty());
}

#[test]
fn globs_come_from_the_caller_s_environment_when_the_profile_does_not_set_them() {
    let scratch = Scratch::new("rel-envglobs");
    scratch.file("CHANGELOG.md", "## [Unreleased]\n- x\n## [1.0.0]\n");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "1\n");
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "a1 x\n");
    rig.ok(&["git", "diff", "--name-only", "v1.0.0..origin/main", "--", "e/*"], "e/1\ne/2\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let got = rig.run(&[("PROD_GLOBS", "e/*")], |ctx| {
        cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap()
    });
    assert!(got.out.contains("  production files touched:  2\n"), "{}", got.out);
}

#[test]
fn an_uncommitted_changelog_hides_the_behind_warning_because_the_notes_are_an_if_elif_chain() {
    let scratch = Scratch::new("rel-dirty");
    scratch.file("CHANGELOG.md", "## [Unreleased]\n- x\n## [1.0.0]\n");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "1\n");
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "a1 x\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], " M CHANGELOG.md\n");
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap());
    assert!(got.out.contains(
        "                             uncommitted, so origin/main does not have it yet\n"
    ));
    assert!(
        rig.calls_starting(&["git", "merge-base"]).is_empty(),
        "no ancestry test after the uncommitted note"
    );
}

#[test]
fn a_head_that_is_not_an_ancestor_of_origin_main_says_the_counts_are_from_another_tree() {
    let scratch = Scratch::new("rel-ahead");
    scratch.file("CHANGELOG.md", "## [Unreleased]\n- x\n## [1.0.0]\n");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "1\n");
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "a1 x\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "feat/x\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.reply(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], 1, "", "");
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap());
    assert!(got.out.contains("  CHANGELOG read from:        the working tree (feat/x)\n"));
    assert!(got.out.contains(
        "                             HEAD is not on origin/main; the counts above are\n"
    ));
    assert!(!got.out.contains("BEHIND"));
}

#[test]
fn a_head_behind_origin_main_prints_the_three_line_warning_with_the_count() {
    let scratch = Scratch::new("rel-behind");
    scratch.file("CHANGELOG.md", "## [Unreleased]\n- x\n## [1.0.0]\n");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "2\n");
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "a1 x\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "2\n");
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap());
    for line in [
        "                             HEAD is 2 commit(s) BEHIND origin/main, so this\n",
        "                             is NOT the CHANGELOG you are about to tag. Pull, then\n",
        "                             run this again; the digit below may be wrong.\n",
    ] {
        assert!(got.out.contains(line), "{line:?} in {}", got.out);
    }
}

#[test]
fn an_empty_unreleased_section_warns_and_names_the_newest_version_heading() {
    let scratch = Scratch::new("rel-empty");
    scratch.file("CHANGELOG.md", "# C\n\n## [Unreleased]\n\n## [1.0.0] - 2026-01-01\n\n- first\n");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "1\n");
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "a1 x\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap());
    assert!(
        got.out.contains(
            "           The newest version heading is '[1.0.0] - 2026-01-01'. If you have already\n"
        ),
        "{}",
        got.out
    );
    assert!(
        got.out.contains("           promoted Unreleased into it, read that section instead.\n")
    );
}

#[test]
fn a_head_exactly_one_commit_behind_origin_main_is_reported() {
    let scratch = Scratch::new("rel-behind-one");
    scratch.file("CHANGELOG.md", "## [Unreleased]\n- x\n## [1.0.0]\n");
    let rig = Rig::new();
    rig.ok(FETCH_TAGS, "");
    rig.ok(DESCRIBE, "v1.0.0\n");
    rig.ok(&["git", "rev-list", "--count", "v1.0.0..origin/main"], "1\n");
    rig.ok(&["git", "log", "--oneline", "v1.0.0..origin/main"], "a1 x\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "1\n");
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings(&scratch.0, "on")).unwrap());
    assert!(got.out.contains("HEAD is 1 commit(s) BEHIND origin/main, so this\n"), "{}", got.out);
}

use mx_repo::release::{MAX_LINE, changelog_facts_from};
use std::io::{BufReader, Cursor};

#[test]
fn reading_in_one_byte_chunks_gives_the_same_facts_as_reading_the_whole_text() {
    let text = "# C\n## [Unreleased]\n### Security\n- no longer works\n### Added\n\n## [1.0.0]\n- old\n## [Unreleased]\n- x\n";
    let tiny = changelog_facts_from(BufReader::with_capacity(1, Cursor::new(text.as_bytes())));
    assert_eq!(tiny, facts(text));
    assert_eq!((tiny.security, tiny.added, tiny.breaking, tiny.empty), (1, 1, 1, false));
}

#[test]
fn a_line_longer_than_the_buffer_cap_is_cut_and_its_start_still_counts() {
    // Decision P1H-15: a line is kept to MAX_LINE bytes. The heading at its start
    // still counts, a phrase after the cap does not, and the next line is read.
    let mut text = b"## [Unreleased]\n### Security".to_vec();
    text.extend(std::iter::repeat_n(b'x', MAX_LINE + 10));
    text.extend_from_slice(b" no longer\n### Added\n## [1.0.0]\n");
    let got = changelog_facts_from(BufReader::with_capacity(4096, Cursor::new(text)));
    assert_eq!((got.security, got.added, got.breaking), (1, 1, 0));
}

#[test]
fn a_very_long_changelog_is_scanned_line_by_line() {
    let mut text = String::from("## [Unreleased]\n");
    for n in 0..200_000 {
        text.push_str(if n % 50_000 == 0 { "### Security\n" } else { "- entry\n" });
    }
    text.push_str("## [1.0.0]\n");
    let got = changelog_facts_from(BufReader::with_capacity(8192, Cursor::new(text.into_bytes())));
    assert_eq!(got.security, 4);
    assert!(!got.empty);
}

/// Peak resident memory of this test process, in KiB, from `VmHWM`.
fn peak_rss_kib() -> u64 {
    let status =
        std::fs::read_to_string("/proc/self/status").expect("/proc/self/status is readable");
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("VmHWM is in /proc/self/status")
}

#[test]
fn a_changelog_of_a_quarter_gigabyte_is_read_in_a_bounded_buffer_not_loaded_whole() {
    // Lead 1 of the review of this PR: the bash reads the file with sed and grep line by line,
    // so its memory does not grow with the file. The file is sparse, so it costs no disk.
    use std::io::Write;
    const SIZE: u64 = 256 << 20;
    let scratch = Scratch::new("rel-huge");
    let path = scratch.path("CHANGELOG.md");
    {
        let mut file = std::fs::File::create(&path).expect("the changelog can be made");
        file.write_all(b"## [Unreleased]\n### Security\nit refuses now\n").expect("write");
        let head = file.metadata().expect("metadata").len();
        assert!(head < 100, "the head is {head} bytes");
        file.set_len(SIZE).expect("the file can be extended");
    }
    assert_eq!(std::fs::metadata(&path).expect("stat").len(), SIZE, "the file is 256 MiB");
    let rig = Rig::new();
    history(&rig, "", "");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let settings = settings_with(&scratch.0, "/state", "on", &[("PROD_GLOBS", "crates/*/src/*")]);
    let before = peak_rss_kib();
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings).unwrap());
    let grown = peak_rss_kib().saturating_sub(before);
    assert_eq!(got.code, 0);
    assert!(got.out.contains("CHANGELOG Security section: yes"), "the head was read: {}", got.out);
    assert!(
        got.out.contains("removed-capability wording: 1 occurrence(s)"),
        "the head was read: {}",
        got.out
    );
    assert!(grown < 96 * 1024, "peak memory grew by {grown} KiB reading a 256 MiB file");
}

// ---- changelog.d fragments --------------------------------------------------------------------
//
// lacs-project/sysknife#878 moved the release note into the pull request: `changelog.d/<slug>.md`,
// the section on its first line, folded into CHANGELOG.md when a release is cut. Until then
// `[Unreleased]` is empty and the three lines that choose the digit read nothing. The check reads
// the fragments of the same working tree. The `changelog.d fragments read` line exists only when the
// directory does, so an empty directory and an unread one look different.

use mx_repo::release::{
    FragmentCounts, FragmentRead, MAX_NAME_SHOWN, read_fragment, read_fragments,
};
use std::io::Read as _;
use std::os::unix::fs::{PermissionsExt, symlink};

const STATUS_WITH_FRAGMENTS: &[&str] =
    &["git", "status", "--porcelain", "CHANGELOG.md", "changelog.d"];
const SECTIONS_NOTE: &str = "is not Added, Changed, Fixed or Security";
const CONT: &str = "                             ";

/// A working tree with an empty Unreleased section and a `changelog.d` holding `files`.
fn fragment_tree(files: &[(&str, &[u8])]) -> Scratch {
    let scratch = Scratch::new("rel-frag");
    scratch.file("CHANGELOG.md", "# C\n\n## [Unreleased]\n\n## [1.0.0] - 2026-01-01\n\n- first\n");
    let dir = scratch.dir("changelog.d");
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).expect("a fragment can be written");
    }
    scratch
}

/// The report over `tree` after two commits since v1.0.0, one production file, `dirty` the answer of
/// `git status --porcelain CHANGELOG.md changelog.d`.
fn fragment_report(tree: &Scratch, dirty: &str) -> common::Outcome {
    let rig = Rig::new();
    history(&rig, "crates/x/src/lib.rs\n", "crates/x/src/lib.rs\ncrates/y/tests/t.rs\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(STATUS_WITH_FRAGMENTS, dirty);
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let settings = settings_with(
        &tree.0,
        "/state",
        "on",
        &[("PROD_GLOBS", "crates/*/src/*"), ("SHIPPED_GLOBS", "crates/*")],
    );
    rig.run(&[], |ctx| cmd_release_check(ctx, &settings).unwrap())
}

fn report(files: &[(&str, &[u8])]) -> common::Outcome {
    fragment_report(&fragment_tree(files), "")
}

fn has_line(got: &common::Outcome, line: &str) {
    assert!(got.out_lines().contains(&line), "no line {line:?} in {}", got.out);
}

fn lacks(got: &common::Outcome, text: &str) {
    assert!(!got.out.contains(text), "{text:?} must not appear in {}", got.out);
}

const PARTIAL_WARNING: &str = "  WARNING: changelog.d could not be read in full, so the three lines above read\n\
     \x20          partial input and this verdict rests on partial input. Whatever is named\n\
     \x20          above as 'could not read' or 'could not list' is missing from them. Fix\n\
     \x20          it, then run this again.\n";

// Test 1 of the issue.
#[test]
fn a_security_fragment_with_an_empty_unreleased_section_says_security_yes_and_prints_no_empty_warning()
 {
    let got = report(&[(
        "forged-receipt.md",
        b"Security\n\n- **A forged receipt is rejected.** ({pr}) The gate checked the signature after the merge.\n",
    )]);
    assert_eq!(got.code, 0);
    assert_eq!(
        got.out,
        "  last tag: v1.0.0\n  commits since: 2\n\n    bbb2222 second\n    aaa1111 first\n\n\
         \x20 CHANGELOG read from:        the working tree (main)\n\
         \x20 production files touched:  1\n  shipped surface touched:    2\n\
         \x20 changelog.d fragments read: 1\n\
         \x20 CHANGELOG Security section: yes\n  CHANGELOG Added section:    no\n\
         \x20 removed-capability wording: 0 occurrence(s)\n\n\
         \x20 verdict: RELEASE DUE. A fix that removes a capability, or a security\n\
         \x20          fix, is sitting unreleased, so every installed copy is still\n\
         \x20          affected.\n\
         \x20 digit:   middle. Something that used to succeed now refuses, which\n\
         \x20          docs/release.md counts as a break in the 0.y series.\n  \n\
         \x20 Cutting one is a human decision: crates.io and npm versions can never be\n  replaced.\n"
    );
}

// Test 2.
#[test]
fn a_fragment_that_says_no_longer_accepts_the_old_flag_makes_the_wording_count_1() {
    let got = report(&[(
        "drop-flag.md",
        b"Changed\n\n- **The command no longer accepts the old flag.** ({pr})\n",
    )]);
    has_line(&got, "  removed-capability wording: 1 occurrence(s)");
    has_line(&got, "  CHANGELOG Security section: no");
    assert!(got.out.contains("verdict: RELEASE DUE."), "{}", got.out);
    assert!(got.out.contains("digit:   middle."), "{}", got.out);
}

#[test]
fn an_added_fragment_says_added_yes_and_leaves_the_digit_on_the_last_one() {
    let got = report(&[("new-flag.md", b"Added\n\n- **A flag.** ({pr})\n")]);
    has_line(&got, "  CHANGELOG Added section:    yes");
    has_line(&got, "  CHANGELOG Security section: no");
    assert!(got.out.contains("verdict: release worthwhile;"), "{}", got.out);
    assert!(got.out.contains("digit:   last."), "{}", got.out);
}

#[test]
fn the_fragments_add_to_what_the_unreleased_section_already_holds() {
    let tree = Scratch::new("rel-frag-sum");
    tree.file(
        "CHANGELOG.md",
        "# C\n\n## [Unreleased]\n\n### Changed\n\n- the flag is no longer read\n\n## [1.0.0] - 2026-01-01\n",
    );
    let dir = tree.dir("changelog.d");
    std::fs::write(dir.join("one.md"), "Fixed\n\n- the old name no longer works ({pr})\n").unwrap();
    std::fs::write(dir.join("two.md"), "Added\n\n- a call that used to work now fails ({pr})\n")
        .unwrap();
    let got = fragment_report(&tree, "");
    has_line(&got, "  changelog.d fragments read: 2");
    has_line(&got, "  removed-capability wording: 3 occurrence(s)");
    has_line(&got, "  CHANGELOG Added section:    yes");
}

// Test 3: each file would move a count if it were read.
#[test]
fn readme_md_is_the_format_page_and_is_not_read_counted_or_named() {
    let got = report(&[("README.md", b"Security\n\n- the old flag is no longer accepted\n")]);
    has_line(&got, "  changelog.d fragments read: 0");
    has_line(&got, "  CHANGELOG Security section: no");
    has_line(&got, "  removed-capability wording: 0 occurrence(s)");
    lacks(&got, "not counted");
}

#[test]
fn a_none_body_adds_nothing_after_blank_lines_too_and_what_it_says_does_not_count() {
    let got = report(&[
        (
            "internal-rename.md",
            b"Security\n\nnone: internal rename, the old name no longer exists\n",
        ),
        ("blank-first.md", b"Added\n\n\n  \tnone: a reason that says no longer\n"),
    ]);
    has_line(&got, "  changelog.d fragments read: 2");
    has_line(&got, "  CHANGELOG Security section: no");
    has_line(&got, "  CHANGELOG Added section:    no");
    has_line(&got, "  removed-capability wording: 0 occurrence(s)");
    lacks(&got, "not counted");
    assert!(
        got.out.contains(
            "  WARNING: the Unreleased section is empty, so the three lines above read\n"
        ),
        "{}",
        got.out
    );
}

#[test]
fn only_a_body_that_starts_with_none_colon_is_a_none_fragment() {
    let got = report(&[
        ("not-quite.md", b"Fixed\n\n- none: the old name no longer works ({pr})\n"),
        ("capital.md", b"Fixed\n\nNone: the old name no longer works ({pr})\n"),
    ]);
    has_line(&got, "  removed-capability wording: 2 occurrence(s)");
}

#[test]
fn a_first_line_that_is_not_one_of_the_four_sections_is_named_and_neither_it_nor_its_wording_counts()
 {
    let got = report(&[("odd-section.md", b"Docs\n\n- a note that says no longer\n")]);
    has_line(&got, "  changelog.d fragments read: 1");
    has_line(
        &got,
        &format!(
            "{CONT}not counted: changelog.d/odd-section.md, first line 'Docs' {SECTIONS_NOTE}"
        ),
    );
    has_line(&got, "  removed-capability wording: 0 occurrence(s)");
    has_line(&got, "  CHANGELOG Security section: no");
}

#[test]
fn a_readme_a_none_fragment_and_an_unknown_section_together_add_nothing_and_only_the_unknown_one_is_named()
 {
    let got = report(&[
        ("README.md", b"Security\n\n- the old flag is no longer accepted\n"),
        (
            "internal-rename.md",
            b"Security\n\nnone: internal rename, the old name no longer exists\n",
        ),
        ("odd-section.md", b"Docs\n\n- a note that says no longer\n"),
    ]);
    assert_eq!(
        got.out,
        format!(
            "  last tag: v1.0.0\n  commits since: 2\n\n    bbb2222 second\n    aaa1111 first\n\n\
             \x20 CHANGELOG read from:        the working tree (main)\n\
             \x20 production files touched:  1\n  shipped surface touched:    2\n\
             \x20 changelog.d fragments read: 2\n\
             {CONT}not counted: changelog.d/odd-section.md, first line 'Docs' {SECTIONS_NOTE}\n\
             \x20 CHANGELOG Security section: no\n  CHANGELOG Added section:    no\n\
             \x20 removed-capability wording: 0 occurrence(s)\n\
             \x20 WARNING: the Unreleased section is empty, so the three lines above read\n\
             \x20          nothing and this verdict rests on file counts alone.\n\
             \x20          The newest version heading is '[1.0.0] - 2026-01-01'. If you have already\n\
             \x20          promoted Unreleased into it, read that section instead.\n\n\
             \x20 verdict: release worthwhile; production code changed.\n\
             \x20 digit:   last. Compatible additions and fixes.\n  \n\
             \x20 Cutting one is a human decision: crates.io and npm versions can never be\n  replaced.\n"
        )
    );
}

// Test 4: nothing changes for a tree without the directory. The other tests of this file run on
// trees that have none, with the scripted `git status` of one path, and still hold.
#[test]
fn without_a_changelog_d_directory_git_is_asked_about_changelog_md_alone_and_no_line_is_printed() {
    let scratch = Scratch::new("rel-frag-absent");
    scratch.file("CHANGELOG.md", "## [Unreleased]\n### Security\n- closed a hole\n## [1.0.0]\n");
    let rig = Rig::new();
    history(&rig, "crates/x/src/lib.rs\n", "crates/x/src/lib.rs\n");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let settings = settings_with(
        &scratch.0,
        "/state",
        "on",
        &[("PROD_GLOBS", "crates/*/src/*"), ("SHIPPED_GLOBS", "crates/*")],
    );
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings).unwrap());
    lacks(&got, "changelog.d");
    has_line(&got, "  CHANGELOG Security section: yes");
    assert_eq!(rig.calls_starting(&["git", "status"]).len(), 1);
    assert_eq!(
        rig.calls_starting(&["git", "status"])[0],
        ["git", "status", "--porcelain", "CHANGELOG.md"]
    );
}

#[test]
fn a_regular_file_named_changelog_d_is_not_the_directory() {
    let scratch = Scratch::new("rel-frag-file");
    scratch.file("CHANGELOG.md", "## [Unreleased]\n- x\n## [1.0.0]\n");
    scratch.file("changelog.d", "Security\n\n- not read\n");
    let rig = Rig::new();
    history(&rig, "crates/x/src/lib.rs\n", "");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(&["git", "status", "--porcelain", "CHANGELOG.md"], "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "0\n");
    let settings = settings_with(&scratch.0, "/state", "on", &[("PROD_GLOBS", "crates/*/src/*")]);
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings).unwrap());
    lacks(&got, "changelog.d");
    has_line(&got, "  CHANGELOG Security section: no");
    assert_eq!(got.err, "");
}

#[test]
fn an_existing_but_empty_changelog_d_reads_0_fragments_which_an_absent_one_never_prints() {
    let got = report(&[]);
    has_line(&got, "  changelog.d fragments read: 0");
    assert!(
        got.out.contains(
            "  WARNING: the Unreleased section is empty, so the three lines above read\n"
        ),
        "{}",
        got.out
    );
    lacks(&got, "could not");
}

#[test]
fn the_section_is_the_first_line_case_and_spaces_included() {
    let got = report(&[
        ("empty.md", b""),
        ("hashes.md", b"### Security\n\n- x\n"),
        ("lead.md", b" Security\n\n- x\n"),
        ("lower.md", b"security\n\n- x\n"),
    ]);
    has_line(&got, "  changelog.d fragments read: 4");
    for (name, first) in [
        ("empty.md", ""),
        ("hashes.md", "### Security"),
        ("lead.md", " Security"),
        ("lower.md", "security"),
    ] {
        has_line(
            &got,
            &format!("{CONT}not counted: changelog.d/{name}, first line '{first}' {SECTIONS_NOTE}"),
        );
    }
    has_line(&got, "  CHANGELOG Security section: no");
}

#[test]
fn trailing_white_space_and_a_carriage_return_after_the_section_name_are_ignored() {
    let got = report(&[
        ("crlf.md", b"Security\r\n\r\n- fix ({pr})\r\n"),
        ("trailing.md", b"Added  \t\n\n- add ({pr})\n"),
    ]);
    has_line(&got, "  changelog.d fragments read: 2");
    has_line(&got, "  CHANGELOG Security section: yes");
    has_line(&got, "  CHANGELOG Added section:    yes");
    lacks(&got, "not counted");
}

#[test]
fn a_fragment_that_is_only_its_section_name_still_counts_the_section() {
    let got = report(&[("bare.md", b"Security")]);
    has_line(&got, "  changelog.d fragments read: 1");
    has_line(&got, "  CHANGELOG Security section: yes");
}

#[test]
fn md_files_except_exactly_readme_md_are_fragments_dot_files_included_and_other_extensions_not() {
    let got = report(&[
        (".hidden.md", b"Security\n\n- x ({pr})\n"),
        ("readme.md", b"Added\n\n- y ({pr})\n"),
        ("notes.txt", b"Fixed\n\n- no longer\n"),
        ("draft.md.orig", b"Fixed\n\n- no longer\n"),
    ]);
    has_line(&got, "  changelog.d fragments read: 2");
    has_line(&got, "  CHANGELOG Security section: yes");
    has_line(&got, "  CHANGELOG Added section:    yes");
    has_line(&got, "  removed-capability wording: 0 occurrence(s)");
}

#[test]
fn a_file_name_with_a_newline_or_an_escape_cannot_print_a_line_of_its_own() {
    let got = report(&[("forged\n  CHANGELOG Security section: yes\x1b[2J.md", b"Docs\n\n- x\n")]);
    assert_eq!(
        got.out_lines()
            .iter()
            .filter(|line| line.starts_with("  CHANGELOG Security section:"))
            .count(),
        1,
        "{}",
        got.out
    );
    has_line(&got, "  CHANGELOG Security section: no");
    lacks(&got, "\x1b");
    has_line(
        &got,
        &format!(
            "{CONT}not counted: changelog.d/forged?  CHANGELOG Security section: yes??2J.md, first line 'Docs' {SECTIONS_NOTE}"
        ),
    );
}

#[test]
fn the_first_line_of_an_unknown_section_is_cut_to_40_bytes_with_dots_after_it() {
    assert_eq!(MAX_NAME_SHOWN, 40);
    let got = report(&[(
        "long.md",
        b"abcdefghij\x1b[31mklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOP\n\n- x\n",
    )]);
    lacks(&got, "\x1b");
    has_line(
        &got,
        &format!(
            "{CONT}not counted: changelog.d/long.md, first line 'abcdefghij??31mklmnopqrstuvwxyz012345678...' {SECTIONS_NOTE}"
        ),
    );
}

// Fail closed.
#[test]
fn a_fragment_that_cannot_be_read_is_named_the_warning_says_partial_input_and_the_readable_ones_count()
 {
    let tree = fragment_tree(&[("good.md", b"Security\n\n- a fix ({pr})\n")]);
    let dir = tree.path("changelog.d");
    std::fs::create_dir(dir.join("dir.md")).unwrap();
    symlink("no-such-file", dir.join("dangling.md")).unwrap();
    let got = fragment_report(&tree, "");
    assert_eq!(got.code, 0);
    assert_eq!(got.err, "");
    has_line(&got, "  changelog.d fragments read: 1");
    has_line(&got, &format!("{CONT}could not read: changelog.d/dangling.md"));
    has_line(&got, &format!("{CONT}could not read: changelog.d/dir.md"));
    assert!(got.out.contains(PARTIAL_WARNING), "{}", got.out);
    has_line(&got, "  CHANGELOG Security section: yes");
}

#[test]
fn a_fragment_the_user_cannot_read_is_named_and_the_entry_it_holds_is_not_counted_as_if_absent() {
    let tree = fragment_tree(&[
        ("locked.md", b"Security\n\n- a fix ({pr})\n"),
        ("open.md", b"Added\n\n- a flag ({pr})\n"),
    ]);
    let locked = tree.path("changelog.d").join("locked.md");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let got = fragment_report(&tree, "");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
    has_line(&got, "  changelog.d fragments read: 1");
    has_line(&got, &format!("{CONT}could not read: changelog.d/locked.md"));
    has_line(&got, "  CHANGELOG Security section: no");
    has_line(&got, "  CHANGELOG Added section:    yes");
    assert!(got.out.contains(PARTIAL_WARNING), "{}", got.out);
}

// A named pipe opens only when a writer opens its other end. The bash tests `-f` before it reads, so
// a pipe called `pipe.md` is named as unread; opening it would hold the check for a writer that
// never comes. Here a writer does come, with a Security entry, so a reader that opens the pipe
// counts it and fails the test instead of hanging.
#[test]
fn a_named_pipe_with_an_md_name_is_named_as_unread_and_never_opened() {
    use mx_ports::{Proc as _, ProcSpec, RealProc};
    use std::io::Write as _;
    use std::time::Duration;
    let tree = fragment_tree(&[("ok.md", b"Added\n")]);
    let dir = tree.path("changelog.d");
    let pipe = dir.join("pipe.md");
    let made = RealProc::new("/usr/bin:/bin", Vec::new())
        .run(&ProcSpec::command("mkfifo", [pipe.to_str().unwrap()], Duration::from_secs(10)))
        .expect("mkfifo can run");
    assert!(made.exit.success(), "mkfifo failed: {made:?}");
    let writer_end = pipe.clone();
    std::thread::spawn(move || {
        if let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(writer_end) {
            drop(file.write_all(b"Security\n"));
        }
    });
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || drop(sender.send(read_fragments(&dir))));
    let got = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("the check hung on a named pipe")
        .expect("changelog.d is a directory");
    // Opening both ends here lets a writer that is still waiting go, so no thread outlives the test.
    drop(std::fs::OpenOptions::new().read(true).write(true).open(&pipe));
    assert_eq!(got.notes, vec!["could not read: changelog.d/pipe.md".to_string()]);
    assert_eq!((got.read, got.bad, got.counts.security), (1, 1, 0));
}

#[test]
fn a_directory_whose_only_fragment_cannot_be_read_is_not_reported_as_an_empty_one() {
    let tree = fragment_tree(&[]);
    symlink("no-such-file", tree.path("changelog.d").join("only.md")).unwrap();
    let got = fragment_report(&tree, "");
    has_line(&got, "  changelog.d fragments read: 0");
    has_line(&got, &format!("{CONT}could not read: changelog.d/only.md"));
    assert!(got.out.contains(PARTIAL_WARNING), "{}", got.out);
    assert!(
        got.out.contains(
            "  WARNING: the Unreleased section is empty, so the three lines above read\n"
        ),
        "{}",
        got.out
    );
}

#[test]
fn a_changelog_d_that_cannot_be_listed_is_named_and_the_report_says_partial_input() {
    let tree = fragment_tree(&[("good.md", b"Security\n\n- a fix ({pr})\n")]);
    let dir = tree.path("changelog.d");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let got = fragment_report(&tree, "");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    has_line(&got, "  changelog.d fragments read: 0");
    has_line(&got, &format!("{CONT}could not list: changelog.d"));
    assert!(got.out.contains(PARTIAL_WARNING), "{}", got.out);
}

// The staleness lines.
#[test]
fn an_uncommitted_fragment_is_read_from_disk_and_the_report_says_origin_main_does_not_have_it() {
    let tree = fragment_tree(&[("new.md", b"Security\n\n- a fix ({pr})\n")]);
    let got = fragment_report(&tree, "?? changelog.d/new.md\n");
    assert!(
        got.out.contains(
            "                             uncommitted, so origin/main does not have it yet\n"
        ),
        "{}",
        got.out
    );
    has_line(&got, "  CHANGELOG Security section: yes");
}

#[test]
fn a_committed_fragment_adds_no_staleness_note() {
    let got = report(&[("kept.md", b"Added\n\n- a flag ({pr})\n")]);
    lacks(&got, "uncommitted");
    lacks(&got, "BEHIND");
}

#[test]
fn the_ancestry_notes_still_apply_when_the_fragments_are_read() {
    let tree = fragment_tree(&[("kept.md", b"Added\n\n- a flag ({pr})\n")]);
    let rig = Rig::new();
    history(&rig, "crates/x/src/lib.rs\n", "");
    rig.ok(&["git", "rev-parse", "--abbrev-ref", "HEAD"], "main\n");
    rig.ok(STATUS_WITH_FRAGMENTS, "");
    rig.ok(&["git", "merge-base", "--is-ancestor", "HEAD", "origin/main"], "");
    rig.ok(&["git", "rev-list", "--count", "HEAD..origin/main"], "2\n");
    let settings = settings_with(&tree.0, "/state", "on", &[("PROD_GLOBS", "crates/*/src/*")]);
    let got = rig.run(&[], |ctx| cmd_release_check(ctx, &settings).unwrap());
    assert!(
        got.out.contains(
            "                             HEAD is 2 commit(s) BEHIND origin/main, so this\n"
        ),
        "{}",
        got.out
    );
}

// The reader, without a process.
fn frag(bytes: &[u8]) -> FragmentRead {
    read_fragment(Cursor::new(bytes)).expect("a byte slice can be read")
}

fn counted(security: usize, added: usize, breaking: usize) -> FragmentRead {
    FragmentRead::Counted(FragmentCounts { security, added, breaking })
}

#[test]
fn the_first_line_names_the_section_and_the_heading_counts_as_a_line_of_it() {
    assert_eq!(frag(b"Security\n\n- x\n"), counted(1, 0, 0));
    assert_eq!(frag(b"Added\n\n- x\n"), counted(0, 1, 0));
    assert_eq!(frag(b"Changed\n\n- x\n"), counted(0, 0, 0));
    assert_eq!(frag(b"Fixed\n\n- x\n"), counted(0, 0, 0));
    assert_eq!(frag(b"Security"), counted(1, 0, 0), "no body and no newline");
}

#[test]
fn the_body_is_counted_by_lines_that_start_with_a_heading_or_hold_the_wording() {
    assert_eq!(
        frag(b"Fixed\n\n- no longer here and no longer there\n- used to work\n  ### Added\n### Added\n### Security notes\n- fine\n"),
        counted(1, 1, 2),
        "the wording counts a line once, an indented heading is not a heading"
    );
}

#[test]
fn a_none_body_adds_nothing_whatever_its_section_and_wherever_the_blank_lines_are() {
    for text in [
        &b"Security\n\nnone: a reason\n"[..],
        b"Added\n\n\n \t none: x no longer\n",
        b"Fixed\nnone:\n",
        b"Fixed\r\n\r\nnone: x\r\n",
    ] {
        assert_eq!(frag(text), FragmentRead::NoEntry, "{text:?}");
    }
    assert_eq!(frag(b"Fixed\n\n- none: x\n"), counted(0, 0, 0));
    assert_eq!(frag(b"Fixed\n\nNone: x\n"), counted(0, 0, 0));
}

#[test]
fn an_unknown_first_line_comes_back_without_its_trailing_white_space() {
    assert_eq!(frag(b"Docs \t\r\n\n- x\n"), FragmentRead::UnknownSection(b"Docs".to_vec()));
    assert_eq!(frag(b""), FragmentRead::UnknownSection(Vec::new()));
    assert_eq!(frag(b"\nSecurity\n"), FragmentRead::UnknownSection(Vec::new()));
    assert_eq!(frag(b" Security\n"), FragmentRead::UnknownSection(b" Security".to_vec()));
}

#[test]
fn nul_bytes_are_dropped_before_anything_is_read_as_the_shell_drops_them() {
    assert_eq!(frag(b"Sec\0urity\n\n- no\0 longer\n"), counted(1, 0, 1));
}

#[test]
fn a_read_error_is_an_error_and_not_an_empty_fragment() {
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("disk"))
        }
    }
    assert!(read_fragment(BufReader::new(Broken)).is_err());
    let after_the_first_line = Cursor::new(b"Security\n".to_vec()).chain(Broken);
    assert!(read_fragment(BufReader::new(after_the_first_line)).is_err());
}

#[test]
fn a_directory_that_does_not_exist_is_not_read() {
    let scratch = Scratch::new("rel-frag-none");
    assert!(read_fragments(&scratch.path("changelog.d")).is_none());
    scratch.file("changelog.d", "x");
    assert!(read_fragments(&scratch.path("changelog.d")).is_none(), "a file is not the directory");
}

#[test]
fn the_names_come_back_in_byte_order() {
    let tree = fragment_tree(&[
        ("b.md", b"Docs\n"),
        ("B.md", b"Docs\n"),
        ("a.md", b"Docs\n"),
        (".c.md", b"Docs\n"),
    ]);
    let got = read_fragments(&tree.path("changelog.d")).expect("the directory exists");
    let names: Vec<&str> = got.notes.iter().map(|note| note.split(", ").next().unwrap()).collect();
    assert_eq!(
        names,
        [
            "not counted: changelog.d/.c.md",
            "not counted: changelog.d/B.md",
            "not counted: changelog.d/a.md",
            "not counted: changelog.d/b.md"
        ]
    );
    assert_eq!(got.read, 4);
}
