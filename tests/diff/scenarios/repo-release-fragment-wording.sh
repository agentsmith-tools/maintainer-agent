#!/usr/bin/env bash
# release-check counts the removed-capability wording of a fragment, beside what the Unreleased section already holds.
mx_release_fixture
mx_commit "$MX_REPO" "fix(bin): drop a flag" bin/tool "fixed" CHANGELOG.md "# Changelog

## [Unreleased]

### Changed
- The flag is no longer read.

## [0.1.0] - 2026-01-01
### Added
- first release" \
    changelog.d/drop-flag.md $'Changed\n\n- **The command no longer accepts the old flag.** ({pr})' \
    changelog.d/new-flag.md $'Added\n\n- A call that used to work now refuses a blank name. ({pr})'
mx_release_push
mx_run bin/maintainer-repo release-check
