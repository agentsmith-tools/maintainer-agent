#!/usr/bin/env bash
# release-check reads an uncommitted fragment from disk and says origin/main does not have it yet.
mx_release_fixture
mx_commit "$MX_REPO" "fix(bin): a thing" bin/tool "one"
mx_release_push
mkdir -p "$MX_REPO/changelog.d"
printf 'Security\n\n- a fix ({pr})\n' > "$MX_REPO/changelog.d/new.md"
mx_run bin/maintainer-repo release-check
