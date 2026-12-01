#!/usr/bin/env bash
# Characterization: `maintainer-repo release-check`. Every verdict and digit
# rule, each count it prints, the warnings for a profile with no PROD_GLOBS or
# SHIPPED_GLOBS, the empty-Unreleased warning, and the three ways the CHANGELOG
# it reads (the working tree) can disagree with origin/main: uncommitted, ahead
# of it, or behind it.
#
# Fixture: a repository with a bare origin, a tag v1.0.0 on a commit whose
# CHANGELOG has an empty Unreleased section, then commits the case adds.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib-dr.sh"
dr_init

CONT="$(printf '%*s' 29 '')"   # the continuation indent of the CHANGELOG-source lines: say's two spaces and 27 more
CL_EMPTY=$'# Changelog\n\n## [Unreleased]\n\n## [1.0.0] - 2026-01-01\n\n- first\n\n## [0.9.0] - 2025-12-01\n\n- older'

rel_base() {
    dr_git_remote
    dr_repo_env
    cz_set SHIPPED_GLOBS 'crates/*'
    cz_write crates/x/src/lib.rs "fn a() {}"
    cz_write CHANGELOG.md "$CL_EMPTY"
    cz_commit "release 1.0.0" CZ_C1
    cz_git tag v1.0.0
    cz_git push -q origin main --tags || { echo "characterization: push failed" >&2; exit 2; }
}
rel_change() {  # $1 = path, $2 = content, $3 = commit message: commit and push main
    cz_write "$1" "$2"
    cz_commit "$3" CZ_LAST
    cz_git push -q origin main || { echo "characterization: push failed" >&2; exit 2; }
}
# rel_changelog UNRELEASED_BODY: a CHANGELOG whose Unreleased section holds the body.
rel_changelog() { printf '# Changelog\n\n## [Unreleased]\n\n%s\n\n## [1.0.0] - 2026-01-01\n\n- first\n' "$1"; }
rel_short() { cz_git rev-parse --short HEAD; }

tail_lines() {  # $1 = docs|worthwhile|due, $2 = last|middle
    printf '%s\n' ""
    case "$1" in
        docs)       printf '%s\n' "  verdict: docs and tests only. A release is optional." ;;
        worthwhile) printf '%s\n' "  verdict: release worthwhile; production code changed." ;;
        due)        printf '%s\n' "  verdict: RELEASE DUE. A fix that removes a capability, or a security" \
                                  "           fix, is sitting unreleased, so every installed copy is still" \
                                  "           affected." ;;
    esac
    case "$2" in
        last)   printf '%s\n' "  digit:   last. Compatible additions and fixes." ;;
        middle) printf '%s\n' "  digit:   middle. Something that used to succeed now refuses, which" \
                              "           docs/release.md counts as a break in the 0.y series." ;;
    esac
    printf '%s\n' "  " "  Cutting one is a human decision: crates.io and npm versions can never be" "  replaced."
}

# --- no tag, nothing to release ------------------------------------------------------

case_no_tags() {
    dr_git_remote
    dr_repo_env
    dr_repo release-check
    cz_expect_rc 1
    cz_expect_stdout_empty
    cz_expect_stderr_has "maintainer-repo: no tags"
}
dr_case "release-check: a repository with no tag exits 1 with 'no tags'" case_no_tags

case_nothing() {
    rel_base
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout "  last tag: v1.0.0" "  commits since: 0" "  verdict: nothing to release"
    cz_expect_stderr_empty
}
dr_case "release-check: no commits since the tag prints three lines and 'nothing to release'" case_nothing

case_no_repo() {
    rel_base
    cz_set MAINTAINER_REPO "$CZ_CASE/nowhere"
    dr_repo release-check
    cz_expect_rc 1
    cz_expect_stdout_empty
    cz_expect_stderr_has "maintainer-repo: no repo at $CZ_CASE/nowhere"
}
dr_case "release-check: a repository path that does not exist exits 1 with 'no repo at'" case_no_repo

case_latest_tag() {
    rel_base
    rel_change crates/x/src/lib.rs "fn b() {}" "second"
    cz_git tag v1.1.0
    cz_git push -q origin --tags
    rel_change docs/a.md "doc" "third"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout_has "  last tag: v1.1.0"
    dr_expect_line "  commits since: 1"
}
dr_case "release-check: with two tags the nearest one to origin/main is the last tag" case_latest_tag

# --- the whole report ------------------------------------------------------------------------

case_full_worthwhile() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 1 }" "feat: a thing"
    cz_write CHANGELOG.md "$(rel_changelog $'### Added\n\n- a thing')"; cz_commit "changelog" CZ_LAST
    cz_git push -q origin main
    local s1 s2; s2="$(rel_short)"; s1="$(cz_git rev-parse --short HEAD~1)"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout \
        "  last tag: v1.0.0" \
        "  commits since: 2" \
        "" \
        "    $s2 changelog" \
        "    $s1 feat: a thing" \
        "" \
        "  CHANGELOG read from:        the working tree (main)" \
        "  production files touched:  1" \
        "  shipped surface touched:    1" \
        "  CHANGELOG Security section: no" \
        "  CHANGELOG Added section:    yes" \
        "  removed-capability wording: 0 occurrence(s)" \
        "$(tail_lines worthwhile last)"
    cz_expect_stderr_empty
}
dr_case "release-check: production code and an Added section print every line of the report, 'release worthwhile' and digit last" case_full_worthwhile

# --- verdicts and digits -------------------------------------------------------------------------

case_due_security() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 2 }" "fix: gate"
    rel_change CHANGELOG.md "$(rel_changelog $'### Security\n\n- closed a hole')" "changelog"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout_has "  CHANGELOG Security section: yes"
    cz_expect_stdout_has "  CHANGELOG Added section:    no"
    dr_expect_block stdout "$(tail_lines due middle)"
}
dr_case "release-check: a Security section with production changes is RELEASE DUE and digit middle" case_due_security

case_due_wording() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 3 }" "fix: drop node 18"
    rel_change CHANGELOG.md "$(rel_changelog $'### Changed\n\n- Node 18 is no longer supported\n- a call that used to succeed now fails\n- a call that used to work is gone\n- the gate refuses stale input\n- the gate REFUSES odd input')" "changelog"
    dr_repo release-check
    cz_expect_stdout_has "  removed-capability wording: 5 occurrence(s)"
    cz_expect_stdout_has "  CHANGELOG Security section: no"
    dr_expect_block stdout "$(tail_lines due middle)"
}
dr_case "release-check: 'no longer', 'used to succeed', 'used to work' and 'refuses' (any case) each count their own line and make it RELEASE DUE" case_due_wording

case_wording_counts_lines() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 4 }" "fix"
    rel_change CHANGELOG.md "$(rel_changelog $'- one line says no longer and no longer')" "changelog"
    dr_repo release-check
    cz_expect_stdout_has "  removed-capability wording: 1 occurrence(s)"
}
dr_case "release-check: the wording count is lines, so two phrases on one line count once" case_wording_counts_lines

case_docs_only() {
    rel_base
    rel_change docs/a.md "documentation" "docs: a"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  production files touched:  0"
    dr_expect_block stdout "$(tail_lines docs last)"
}
dr_case "release-check: only docs changed is 'docs and tests only' with digit last" case_docs_only

# Pins current behaviour: the digit rule does not look at the production count, so a
# docs-only range with a Security entry says a release is optional and the digit is middle.
case_docs_security() {
    rel_base
    rel_change CHANGELOG.md "$(rel_changelog $'### Security\n\n- note')" "docs: changelog"
    dr_repo release-check
    dr_expect_line "  production files touched:  0"
    dr_expect_block stdout "$(tail_lines docs middle)"
}
dr_case "release-check: a Security entry with no production file says 'optional' and digit middle (pins current behaviour)" case_docs_security

case_prod_count() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 5 }" "one"
    rel_change crates/y/src/lib.rs "fn y() {}" "two"
    rel_change crates/y/src/deep/m.rs "fn m() {}" "three"
    rel_change crates/y/tests/t.rs "fn t() {}" "four"
    dr_repo release-check
    dr_expect_line "  production files touched:  3"
    dr_expect_line "  shipped surface touched:    4"
}
dr_case "release-check: PROD_GLOBS and SHIPPED_GLOBS are git pathspecs: * crosses directories and tests/ is outside the first" case_prod_count

case_globs_not_expanded() {
    rel_base
    rel_change crates/x/src/zzz.rs "fn z() {}" "a file that does not exist in the old checkout"
    cz_git reset -q --hard v1.0.0
    dr_repo release-check
    cz_expect_rc 0
    # The pattern is handed to git as text. Expanded by the shell it would have
    # matched only crates/x/src/lib.rs, which is on disk, and counted 0.
    dr_expect_line "  production files touched:  1"
}
dr_case "release-check: PROD_GLOBS is not expanded by the shell, so a pattern counts files absent from the working tree" case_globs_not_expanded

# --- globs that are not declared ---------------------------------------------------------------------

case_no_prod_globs() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 6 }" "feat"
    cz_unset PROD_GLOBS
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout_has "  WARNING: this profile declares no PROD_GLOBS, so the production-file"
    cz_expect_stdout_has "           count below is meaningless. Set it in profile.env."
    dr_expect_line "  production files touched:  0"
    dr_expect_block stdout "$(tail_lines docs last)"
}
dr_case "release-check: no PROD_GLOBS warns twice, counts 0 and says 'docs and tests only'" case_no_prod_globs

case_no_shipped_globs() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 7 }" "feat"
    cz_unset SHIPPED_GLOBS
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout_has "  WARNING: this profile declares no SHIPPED_GLOBS, so nothing below can say"
    cz_expect_stdout_has "           whether the change reaches an installed copy. Set it in"
    cz_expect_stdout_has "           profile.env. Unset is not the same as untouched."
    cz_expect_stdout_lacks_shipped
}
cz_expect_stdout_lacks_shipped() { cz_expect_lacks stdout "shipped surface touched"; }
dr_case "release-check: no SHIPPED_GLOBS warns three lines and prints no 'shipped surface' line" case_no_shipped_globs

case_shipped_zero() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 8 }" "feat"
    cz_set SHIPPED_GLOBS 'apps/*'
    dr_repo release-check
    dr_expect_line "  shipped surface touched:    0"
    cz_expect_stdout_has "${CONT}nothing that installs has changed since v1.0.0, so a"
    cz_expect_stdout_has "${CONT}release would publish byte-identical artifacts and"
    cz_expect_stdout_has "${CONT}any break named below is in CI, not in the product."
}
dr_case "release-check: a shipped surface of 0 prints the three-line byte-identical explanation naming the tag" case_shipped_zero

# --- the CHANGELOG sections ----------------------------------------------------------------------------

case_empty_unreleased() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 9 }" "feat"
    dr_repo release-check
    cz_expect_stdout_has "  CHANGELOG Security section: no"
    cz_expect_stdout_has "  removed-capability wording: 0 occurrence(s)"
    cz_expect_stdout_has "  WARNING: the Unreleased section is empty, so the three lines above read"
    cz_expect_stdout_has "           nothing and this verdict rests on file counts alone."
    cz_expect_stdout_has "           The newest version heading is '[1.0.0] - 2026-01-01'. If you have already"
    cz_expect_stdout_has "           promoted Unreleased into it, read that section instead."
}
dr_case "release-check: an empty Unreleased section warns and names the newest version heading" case_empty_unreleased

case_whitespace_unreleased() {
    rel_base
    rel_change CHANGELOG.md "$(printf '# Changelog\n\n## [Unreleased]\n   \n\t\n\n## [1.0.0] - 2026-01-01\n\n- first')" "changelog"
    rel_change crates/x/src/lib.rs "fn a() { 10 }" "feat"
    dr_repo release-check
    cz_expect_stdout_has "  WARNING: the Unreleased section is empty, so the three lines above read"
}
dr_case "release-check: an Unreleased section of blank lines counts as empty" case_whitespace_unreleased

case_no_changelog() {
    dr_git_remote
    dr_repo_env
    cz_set SHIPPED_GLOBS 'crates/*'
    cz_write crates/x/src/lib.rs "fn a() {}"
    cz_commit "first" CZ_C1
    cz_git tag v1.0.0
    cz_git push -q origin main --tags
    rel_change crates/x/src/lib.rs "fn a() { 11 }" "feat"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout_has "  WARNING: the Unreleased section is empty, so the three lines above read"
    cz_expect_stdout_has "           nothing and this verdict rests on file counts alone."
    cz_expect_stdout_lacks_heading
    cz_expect_stderr_empty
}
cz_expect_stdout_lacks_heading() { cz_expect_lacks stdout "newest version heading"; }
dr_case "release-check: no CHANGELOG.md at all warns the same way, without a version heading, and stays quiet on stderr" case_no_changelog

case_sections_scope() {
    rel_base
    rel_change CHANGELOG.md "$(printf '# Changelog\n\n## [Unreleased]\n\n### Added\n\n- x\n\n## [1.0.0] - 2026-01-01\n\n### Security\n\n- an old fix that no longer applies\n')" "changelog"
    rel_change crates/x/src/lib.rs "fn a() { 12 }" "feat"
    dr_repo release-check
    cz_expect_stdout_has "  CHANGELOG Security section: no"
    cz_expect_stdout_has "  CHANGELOG Added section:    yes"
    cz_expect_stdout_has "  removed-capability wording: 0 occurrence(s)"
    dr_expect_block stdout "$(tail_lines worthwhile last)"
}
dr_case "release-check: only the Unreleased section is read, so a Security heading under 1.0.0 does not count" case_sections_scope

# --- the CHANGELOG is read from the working tree -------------------------------------------------------------------

case_tree_clean_branch() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 13 }" "feat"
    cz_git checkout -q -b feat/x
    dr_repo release-check
    cz_expect_stdout_has "  CHANGELOG read from:        the working tree (feat/x)"
    cz_expect_stdout_lacks_tree_notes
}
cz_expect_stdout_lacks_tree_notes() {
    cz_expect_lacks stdout "uncommitted, so origin/main"
    cz_expect_lacks stdout "HEAD is not on origin/main"
    cz_expect_lacks stdout "BEHIND origin/main"
}
dr_case "release-check: the report names the checked-out branch and, when it equals origin/main, adds no note" case_tree_clean_branch

case_tree_detached() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 14 }" "feat"
    cz_git checkout -q --detach
    dr_repo release-check
    cz_expect_stdout_has "  CHANGELOG read from:        the working tree (HEAD)"
}
dr_case "release-check: a detached HEAD is named 'HEAD'" case_tree_detached

case_tree_uncommitted() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 15 }" "feat"
    cz_write CHANGELOG.md "$(rel_changelog $'### Added\n\n- not committed yet')"
    dr_repo release-check
    cz_expect_stdout_has "  CHANGELOG read from:        the working tree (main)"
    cz_expect_stdout_has "${CONT}uncommitted, so origin/main does not have it yet"
    # The uncommitted file is the one that is read.
    cz_expect_stdout_has "  CHANGELOG Added section:    yes"
}
dr_case "release-check: a modified CHANGELOG is read from disk and the report says origin/main does not have it" case_tree_uncommitted

case_tree_untracked() {
    dr_git_remote
    dr_repo_env
    cz_set SHIPPED_GLOBS 'crates/*'
    cz_write crates/x/src/lib.rs "fn a() {}"
    cz_commit "first" CZ_C1
    cz_git tag v1.0.0
    cz_git push -q origin main --tags
    rel_change crates/x/src/lib.rs "fn a() { 16 }" "feat"
    cz_write CHANGELOG.md "$(rel_changelog $'### Security\n\n- local only')"
    dr_repo release-check
    cz_expect_stdout_has "${CONT}uncommitted, so origin/main does not have it yet"
    cz_expect_stdout_has "  CHANGELOG Security section: yes"
}
dr_case "release-check: an untracked CHANGELOG counts as uncommitted" case_tree_untracked

case_tree_other_file_dirty() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 21 }" "feat"
    cz_write notes.txt "scratch"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout_has "  CHANGELOG read from:        the working tree (main)"
    cz_expect_stdout_lacks_tree_notes
}
dr_case "release-check: an uncommitted file other than CHANGELOG.md adds no note" case_tree_other_file_dirty

case_tree_ahead() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 17 }" "feat"
    cz_write local.txt "local"; cz_commit "local only" CZ_LAST
    dr_repo release-check
    cz_expect_stdout_has "  CHANGELOG read from:        the working tree (main)"
    cz_expect_stdout_has "${CONT}HEAD is not on origin/main; the counts above are"
    cz_expect_lacks stdout "BEHIND"
}
dr_case "release-check: a HEAD with a commit origin/main lacks is 'not on origin/main'" case_tree_ahead

case_tree_behind() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 18 }" "one"
    rel_change docs/a.md "two" "two"
    cz_git reset -q --hard v1.0.0
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  commits since: 2"
    cz_expect_stdout_has "    $(cz_git rev-parse --short origin/main) two"
    cz_expect_stdout_has "    $(cz_git rev-parse --short origin/main~1) one"
    dr_expect_line "  shipped surface touched:    1"
    cz_expect_stdout_has "${CONT}HEAD is 2 commit(s) BEHIND origin/main, so this"
    cz_expect_stdout_has "${CONT}is NOT the CHANGELOG you are about to tag. Pull, then"
    cz_expect_stdout_has "${CONT}run this again; the digit below may be wrong."
}
dr_case "release-check: a checkout 2 commits behind origin/main prints the three-line BEHIND warning with the count" case_tree_behind

case_tree_behind_one() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 22 }" "one"
    cz_git reset -q --hard v1.0.0
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout_has "${CONT}HEAD is 1 commit(s) BEHIND origin/main, so this"
}
dr_case "release-check: a checkout exactly 1 commit behind origin/main prints the BEHIND warning" case_tree_behind_one

case_tree_uncommitted_wins() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 19 }" "one"
    cz_git reset -q --hard v1.0.0
    cz_write CHANGELOG.md "$(rel_changelog $'### Added\n\n- x')"
    dr_repo release-check
    cz_expect_stdout_has "${CONT}uncommitted, so origin/main does not have it yet"
    cz_expect_lacks stdout "BEHIND"
}
dr_case "release-check: an uncommitted CHANGELOG hides the BEHIND warning, because the notes are an if/elif chain" case_tree_uncommitted_wins

# --- fetching ----------------------------------------------------------------------------------------------------------

# Pins current behaviour: the tag fetch is not checked, so an unreachable origin
# prints git's own error and the report is built from the refs already on disk.
case_fetch_fails() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 20 }" "feat"
    cz_git remote set-url origin "$CZ_CASE/not-a-repo"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stderr_has "fatal:"
    cz_expect_stdout_has "  last tag: v1.0.0"
    dr_expect_line "  commits since: 1"
}
dr_case "release-check: an origin that cannot be fetched prints git's error on stderr and the report still prints (pins current behaviour)" case_fetch_fails

# --- changelog.d fragments ---------------------------------------------------------------------------------
#
# lacs-project/sysknife#878 moved the release note into the pull request: `changelog.d/<slug>.md`, the
# section on its first line, folded into CHANGELOG.md when a release is cut. Between a merge and the bump
# [Unreleased] is empty, and the three lines that choose the digit read nothing. The check reads the
# fragments of the same working tree, and the line "changelog.d fragments read: N" exists only when the
# directory does, so an empty directory and one that was never read look different.

# rel_fragment NAME TEXT: changelog.d/NAME holding TEXT as printf %b reads it, so a case states the exact bytes.
rel_fragment() {
    mkdir -p "$CZ_REPO/changelog.d"
    printf '%b' "$2" > "$CZ_REPO/changelog.d/$1"
}
# rel_land MESSAGE: commit the working tree and push main.
rel_land() {
    cz_commit "$1" CZ_LAST
    cz_git push -q origin main || { echo "characterization: push failed" >&2; exit 2; }
}
SECTIONS_NOTE="is not Added, Changed, Fixed or Security"
WARN_PARTIAL=(
    "  WARNING: changelog.d could not be read in full, so the three lines above read"
    "           partial input and this verdict rests on partial input. Whatever is named"
    "           above as 'could not read' or 'could not list' is missing from them. Fix"
    "           it, then run this again."
)

# Test 1 of the issue: an empty [Unreleased] and one Security fragment.
case_frag_security() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 30 }" "fix(gate): check the signature first"
    rel_fragment forged-receipt.md 'Security\n\n- **A forged receipt is rejected.** ({pr}) The gate checked the signature after the merge.\n'
    rel_land "add the release note"
    local s1 s2; s2="$(rel_short)"; s1="$(cz_git rev-parse --short HEAD~1)"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout \
        "  last tag: v1.0.0" \
        "  commits since: 2" \
        "" \
        "    $s2 add the release note" \
        "    $s1 fix(gate): check the signature first" \
        "" \
        "  CHANGELOG read from:        the working tree (main)" \
        "  production files touched:  1" \
        "  shipped surface touched:    1" \
        "  changelog.d fragments read: 1" \
        "  CHANGELOG Security section: yes" \
        "  CHANGELOG Added section:    no" \
        "  removed-capability wording: 0 occurrence(s)" \
        "$(tail_lines due middle)"
    cz_expect_stderr_empty
}
dr_case "release-check: a Security fragment with an empty Unreleased section says Security yes, prints no empty-section warning and moves the middle digit" case_frag_security

# Test 2: the wording a fragment uses for a removed capability.
case_frag_wording() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 31 }" "fix(cli): drop a flag"
    rel_fragment drop-flag.md 'Changed\n\n- **The command no longer accepts the old flag.** ({pr})\n'
    rel_land "add the release note"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  removed-capability wording: 1 occurrence(s)"
    dr_expect_line "  CHANGELOG Security section: no"
    dr_expect_block stdout "$(tail_lines due middle)"
}
dr_case "release-check: a fragment that says 'no longer accepts the old flag' makes the removed-capability count 1, RELEASE DUE and digit middle" case_frag_wording

case_frag_added() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 32 }" "feat(cli): a flag"
    rel_fragment new-flag.md 'Added\n\n- **A flag.** ({pr})\n'
    rel_land "add the release note"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  CHANGELOG Added section:    yes"
    dr_expect_line "  CHANGELOG Security section: no"
    dr_expect_block stdout "$(tail_lines worthwhile last)"
}
dr_case "release-check: an Added fragment says Added yes and leaves the digit on the last one" case_frag_added

case_frag_adds_to_the_section() {
    rel_base
    rel_change CHANGELOG.md "$(rel_changelog $'### Changed\n\n- the flag is no longer read')" "changelog"
    rel_change crates/x/src/lib.rs "fn a() { 33 }" "feat: x"
    rel_fragment one.md 'Fixed\n\n- the old name no longer works ({pr})\n'
    rel_fragment two.md 'Added\n\n- a call that used to work now fails ({pr})\n'
    rel_land "add the release notes"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 2"
    dr_expect_line "  removed-capability wording: 3 occurrence(s)"
    dr_expect_line "  CHANGELOG Added section:    yes"
}
dr_case "release-check: the fragments add to what the Unreleased section already holds, so one wording line in each of three places counts 3" case_frag_adds_to_the_section

# Test 3 of the issue, one case per thing that must add nothing. Each file would move a count if it were read.
case_frag_readme_skipped() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 34 }" "feat: x"
    rel_fragment README.md 'Security\n\n- the old flag is no longer accepted\n'
    rel_land "add the format page"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 0"
    dr_expect_line "  CHANGELOG Security section: no"
    dr_expect_line "  removed-capability wording: 0 occurrence(s)"
    cz_expect_lacks stdout "not counted"
}
dr_case "release-check: changelog.d/README.md is the format page, not a fragment: it is not read, counted or named" case_frag_readme_skipped

case_frag_none_adds_nothing() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 35 }" "refactor: rename"
    rel_fragment internal-rename.md 'Security\n\nnone: internal rename, the old name no longer exists\n'
    rel_fragment blank-first.md 'Added\n\n\n  \tnone: a reason that says no longer\n'
    rel_land "add the release notes"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 2"
    dr_expect_line "  CHANGELOG Security section: no"
    dr_expect_line "  CHANGELOG Added section:    no"
    dr_expect_line "  removed-capability wording: 0 occurrence(s)"
    cz_expect_lacks stdout "not counted"
    cz_expect_stdout_has "  WARNING: the Unreleased section is empty, so the three lines above read"
}
dr_case "release-check: a 'none: reason' body adds nothing, after blank lines too, and what it says does not count" case_frag_none_adds_nothing

case_frag_none_is_a_prefix_of_the_body() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 36 }" "feat: x"
    rel_fragment not-quite.md 'Fixed\n\n- none: the old name no longer works ({pr})\n'
    rel_fragment capital.md 'Fixed\n\nNone: the old name no longer works ({pr})\n'
    rel_land "add the release notes"
    dr_repo release-check
    dr_expect_line "  removed-capability wording: 2 occurrence(s)"
}
dr_case "release-check: only a body that starts with 'none:' is a none fragment, a dash before it or a capital does not make one" case_frag_none_is_a_prefix_of_the_body

case_frag_unknown_section_named() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 37 }" "feat: x"
    rel_fragment odd-section.md 'Docs\n\n- a note that says no longer\n'
    rel_land "add the release note"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 1"
    dr_expect_line "${CONT}not counted: changelog.d/odd-section.md, first line 'Docs' $SECTIONS_NOTE"
    dr_expect_line "  removed-capability wording: 0 occurrence(s)"
    dr_expect_line "  CHANGELOG Security section: no"
}
dr_case "release-check: a first line that is not one of the four sections is named, and neither it nor its wording counts" case_frag_unknown_section_named

case_frag_not_counted_together() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 38 }" "feat: x"
    rel_fragment README.md 'Security\n\n- the old flag is no longer accepted\n'
    rel_fragment internal-rename.md 'Security\n\nnone: internal rename, the old name no longer exists\n'
    rel_fragment odd-section.md 'Docs\n\n- a note that says no longer\n'
    rel_land "add the release notes"
    local s1 s2; s2="$(rel_short)"; s1="$(cz_git rev-parse --short HEAD~1)"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout \
        "  last tag: v1.0.0" \
        "  commits since: 2" \
        "" \
        "    $s2 add the release notes" \
        "    $s1 feat: x" \
        "" \
        "  CHANGELOG read from:        the working tree (main)" \
        "  production files touched:  1" \
        "  shipped surface touched:    1" \
        "  changelog.d fragments read: 2" \
        "${CONT}not counted: changelog.d/odd-section.md, first line 'Docs' $SECTIONS_NOTE" \
        "  CHANGELOG Security section: no" \
        "  CHANGELOG Added section:    no" \
        "  removed-capability wording: 0 occurrence(s)" \
        "  WARNING: the Unreleased section is empty, so the three lines above read" \
        "           nothing and this verdict rests on file counts alone." \
        "           The newest version heading is '[1.0.0] - 2026-01-01'. If you have already" \
        "           promoted Unreleased into it, read that section instead." \
        "$(tail_lines worthwhile last)"
}
dr_case "release-check: a README, a none: fragment and an unknown section together add nothing, and only the unknown one is named" case_frag_not_counted_together

# Test 4: nothing changes for a repository without the directory.
case_frag_absent_is_unchanged() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 39 }" "fix: gate"
    rel_change CHANGELOG.md "$(rel_changelog $'### Security\n\n- closed a hole')" "changelog"
    local s1 s2; s2="$(rel_short)"; s1="$(cz_git rev-parse --short HEAD~1)"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout \
        "  last tag: v1.0.0" \
        "  commits since: 2" \
        "" \
        "    $s2 changelog" \
        "    $s1 fix: gate" \
        "" \
        "  CHANGELOG read from:        the working tree (main)" \
        "  production files touched:  1" \
        "  shipped surface touched:    1" \
        "  CHANGELOG Security section: yes" \
        "  CHANGELOG Added section:    no" \
        "  removed-capability wording: 0 occurrence(s)" \
        "$(tail_lines due middle)"
    cz_expect_stderr_empty
}
dr_case "release-check: without a changelog.d directory the report has no fragments line and is the one it printed before" case_frag_absent_is_unchanged

case_frag_a_file_is_not_the_directory() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 40 }" "feat: x"
    cz_write changelog.d $'Security\n\n- not read'
    rel_land "a file where the directory would be"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_lacks stdout "changelog.d"
    dr_expect_line "  CHANGELOG Security section: no"
    cz_expect_stderr_empty
}
dr_case "release-check: a regular file named changelog.d is not the directory, so nothing is read and no line is printed" case_frag_a_file_is_not_the_directory

# An empty directory and an unread one must differ.
case_frag_empty_directory() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 41 }" "feat: x"
    mkdir "$CZ_REPO/changelog.d"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 0"
    cz_expect_stdout_has "  WARNING: the Unreleased section is empty, so the three lines above read"
    cz_expect_lacks stdout "could not"
    cz_expect_stderr_empty
}
dr_case "release-check: an existing but empty changelog.d reads 0 fragments, which an absent directory never prints" case_frag_empty_directory

# What counts as the section name: exactly one of the four, as sysknife's parser has it.
case_frag_section_is_exact() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 42 }" "feat: x"
    rel_fragment empty.md ''
    rel_fragment hashes.md '### Security\n\n- x\n'
    rel_fragment lead.md ' Security\n\n- x\n'
    rel_fragment lower.md 'security\n\n- x\n'
    rel_land "add the release notes"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 4"
    dr_expect_line "${CONT}not counted: changelog.d/empty.md, first line '' $SECTIONS_NOTE"
    dr_expect_line "${CONT}not counted: changelog.d/hashes.md, first line '### Security' $SECTIONS_NOTE"
    dr_expect_line "${CONT}not counted: changelog.d/lead.md, first line ' Security' $SECTIONS_NOTE"
    dr_expect_line "${CONT}not counted: changelog.d/lower.md, first line 'security' $SECTIONS_NOTE"
    dr_expect_line "  CHANGELOG Security section: no"
}
dr_case "release-check: the section is the first line, case and spaces included: an empty file, a heading, a leading space and lower case are each named, none counts" case_frag_section_is_exact

case_frag_section_line_endings() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 43 }" "feat: x"
    rel_fragment crlf.md 'Security\r\n\r\n- fix ({pr})\r\n'
    rel_fragment trailing.md 'Added  \t\n\n- add ({pr})\n'
    rel_land "add the release notes"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 2"
    dr_expect_line "  CHANGELOG Security section: yes"
    dr_expect_line "  CHANGELOG Added section:    yes"
    cz_expect_lacks stdout "not counted"
}
dr_case "release-check: trailing white space and a carriage return after the section name are ignored, as the bump's rstrip ignores them" case_frag_section_line_endings

case_frag_heading_only() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 44 }" "feat: x"
    rel_fragment bare.md 'Security'
    rel_land "a fragment with no body and no newline"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 1"
    dr_expect_line "  CHANGELOG Security section: yes"
}
dr_case "release-check: a fragment that is only its section name still counts the section, as a bare heading in CHANGELOG.md does" case_frag_heading_only

case_frag_name_rules() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 45 }" "feat: x"
    rel_fragment .hidden.md 'Security\n\n- x ({pr})\n'
    rel_fragment readme.md 'Added\n\n- y ({pr})\n'
    rel_fragment notes.txt 'Fixed\n\n- no longer\n'
    rel_fragment draft.md.orig 'Fixed\n\n- no longer\n'
    rel_land "add the release notes"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 2"
    dr_expect_line "  CHANGELOG Security section: yes"
    dr_expect_line "  CHANGELOG Added section:    yes"
    dr_expect_line "  removed-capability wording: 0 occurrence(s)"
}
dr_case "release-check: *.md except exactly README.md, dot files included and other extensions not: the bump's own selection" case_frag_name_rules

# A fragment name and a first line are text a contributor wrote. They go through one filter before they reach the terminal.
case_frag_name_cannot_forge_a_line() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 46 }" "feat: x"
    rel_fragment $'forged\n  CHANGELOG Security section: yes\e[2J.md' 'Docs\n\n- x\n'
    rel_land "add a release note with a hostile name"
    dr_repo release-check
    cz_expect_rc 0
    cz_check "lines that start the Security count" "$(grep -c '^  CHANGELOG Security section:' "$CZ_CASE/stdout")" 1
    dr_expect_line "  CHANGELOG Security section: no"
    cz_expect_lacks stdout $'\e'
    cz_expect_stdout_has "${CONT}not counted: changelog.d/forged?  CHANGELOG Security section: yes??2J.md, first line 'Docs' $SECTIONS_NOTE"
}
dr_case "release-check: a file name with a newline or an escape cannot print a line of its own, each byte outside the plain set shows as '?'" case_frag_name_cannot_forge_a_line

case_frag_first_line_is_cut() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 47 }" "feat: x"
    rel_fragment long.md 'abcdefghij\e[31mklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOP\n\n- x\n'
    rel_land "add a release note with a long first line"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_lacks stdout $'\e'
    cz_expect_stdout_has "${CONT}not counted: changelog.d/long.md, first line 'abcdefghij??31mklmnopqrstuvwxyz012345678...' $SECTIONS_NOTE"
}
dr_case "release-check: the first line of an unknown section is cut to 40 bytes with '...' after it" case_frag_first_line_is_cut

# Fail closed: a fragment that cannot be read is named, and the report says it rests on partial input.
case_frag_unreadable() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 48 }" "feat: x"
    rel_fragment good.md 'Security\n\n- a fix ({pr})\n'
    mkdir "$CZ_REPO/changelog.d/dir.md"; : > "$CZ_REPO/changelog.d/dir.md/keep"
    ln -s no-such-file "$CZ_REPO/changelog.d/dangling.md"
    rel_land "add the release notes"
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stderr_empty
    dr_expect_line "  changelog.d fragments read: 1"
    dr_expect_line "${CONT}could not read: changelog.d/dangling.md"
    dr_expect_line "${CONT}could not read: changelog.d/dir.md"
    dr_expect_block stdout "$(printf '%s\n' "${WARN_PARTIAL[@]}")"
    dr_expect_line "  CHANGELOG Security section: yes"
}
dr_case "release-check: a fragment that cannot be read (a dangling link, a directory) is named, the warning says partial input, and the readable ones still count" case_frag_unreadable

# A pipe named like a fragment would block a read forever. A writer is waiting on it, so a program that opens it
# reads a Security fragment and fails the case by what it prints; one that does not open it never sees the writer.
case_frag_pipe() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 55 }" "feat: x"
    mkdir "$CZ_REPO/changelog.d"
    mkfifo "$CZ_REPO/changelog.d/pipe.md"
    timeout 30 bash -c 'printf "Security\n\n- from a pipe\n" > "$1"' _ "$CZ_REPO/changelog.d/pipe.md" &
    local writer=$!
    dr_repo release-check
    kill "$writer" 2>/dev/null; wait "$writer" 2>/dev/null
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 0"
    dr_expect_line "${CONT}could not read: changelog.d/pipe.md"
    dr_expect_line "  CHANGELOG Security section: no"
    dr_expect_block stdout "$(printf '%s\n' "${WARN_PARTIAL[@]}")"
}
dr_case "release-check: a pipe named like a fragment is named as unreadable, and is never opened" case_frag_pipe

case_frag_no_permission() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 56 }" "feat: x"
    rel_fragment locked.md 'Security\n\n- a fix ({pr})\n'
    rel_fragment open.md 'Added\n\n- a flag ({pr})\n'
    rel_land "add the release notes"
    chmod 000 "$CZ_REPO/changelog.d/locked.md"
    dr_repo release-check
    chmod 644 "$CZ_REPO/changelog.d/locked.md"
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 1"
    dr_expect_line "${CONT}could not read: changelog.d/locked.md"
    dr_expect_line "  CHANGELOG Security section: no"
    dr_expect_line "  CHANGELOG Added section:    yes"
    dr_expect_block stdout "$(printf '%s\n' "${WARN_PARTIAL[@]}")"
}
dr_case "release-check: a fragment the user cannot read is named, and the Security entry it holds is not counted as if it were absent" case_frag_no_permission

case_frag_unreadable_is_not_empty() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 49 }" "feat: x"
    mkdir "$CZ_REPO/changelog.d"
    ln -s no-such-file "$CZ_REPO/changelog.d/only.md"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 0"
    dr_expect_line "${CONT}could not read: changelog.d/only.md"
    dr_expect_block stdout "$(printf '%s\n' "${WARN_PARTIAL[@]}")"
    cz_expect_stdout_has "  WARNING: the Unreleased section is empty, so the three lines above read"
}
dr_case "release-check: a directory whose only fragment cannot be read is not reported as an empty one" case_frag_unreadable_is_not_empty

case_frag_unlistable() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 50 }" "feat: x"
    rel_fragment good.md 'Security\n\n- a fix ({pr})\n'
    rel_land "add the release note"
    chmod 000 "$CZ_REPO/changelog.d"
    dr_repo release-check
    chmod 755 "$CZ_REPO/changelog.d"
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 0"
    dr_expect_line "${CONT}could not list: changelog.d"
    dr_expect_block stdout "$(printf '%s\n' "${WARN_PARTIAL[@]}")"
}
dr_case "release-check: a changelog.d that cannot be listed is named and the report says partial input, not '0 read' alone" case_frag_unlistable

# The staleness lines: the fragments are read from the working tree, so the same notes apply to them.
case_frag_uncommitted() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 51 }" "feat: x"
    rel_fragment new.md 'Security\n\n- a fix ({pr})\n'
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout_has "${CONT}uncommitted, so origin/main does not have it yet"
    dr_expect_line "  CHANGELOG Security section: yes"
}
dr_case "release-check: a fragment that is not committed is read from disk and the report says origin/main does not have it" case_frag_uncommitted

case_frag_modified() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 52 }" "feat: x"
    rel_fragment kept.md 'Added\n\n- a flag ({pr})\n'
    rel_land "add the release note"
    rel_fragment kept.md 'Security\n\n- a flag that is a fix ({pr})\n'
    dr_repo release-check
    cz_expect_stdout_has "${CONT}uncommitted, so origin/main does not have it yet"
    dr_expect_line "  CHANGELOG Security section: yes"
    dr_expect_line "  CHANGELOG Added section:    no"
}
dr_case "release-check: an edited fragment is the one that is read, and the uncommitted note names it by the same line" case_frag_modified

case_frag_other_file_in_dir_clean() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 53 }" "feat: x"
    rel_fragment kept.md 'Added\n\n- a flag ({pr})\n'
    rel_land "add the release note"
    dr_repo release-check
    cz_expect_rc 0
    dr_expect_line "  changelog.d fragments read: 1"
    dr_expect_line "  CHANGELOG Added section:    yes"
    cz_expect_lacks stdout "uncommitted"
    cz_expect_lacks stdout "BEHIND"
}
dr_case "release-check: a committed fragment adds no staleness note" case_frag_other_file_in_dir_clean

case_frag_behind() {
    rel_base
    rel_change crates/x/src/lib.rs "fn a() { 54 }" "fix: x"
    rel_fragment gone.md 'Security\n\n- a fix ({pr})\n'
    rel_land "add the release note"
    cz_git reset -q --hard v1.0.0
    dr_repo release-check
    cz_expect_rc 0
    cz_expect_stdout_has "${CONT}HEAD is 2 commit(s) BEHIND origin/main, so this"
    cz_expect_lacks stdout "changelog.d fragments read"
    dr_expect_line "  CHANGELOG Security section: no"
}
dr_case "release-check: a checkout behind origin/main lacks the fragments too, and the BEHIND warning is what says so" case_frag_behind

cz_finish
