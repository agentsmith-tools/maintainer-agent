#!/usr/bin/env bash
# release-check names a fragment it cannot read (a dangling link, a directory) and warns that the verdict rests on partial input.
mx_release_fixture
mx_commit "$MX_REPO" "fix(bin): a thing" bin/tool "one" changelog.d/good.md $'Security\n\n- a fix ({pr})'
ln -s no-such-file "$MX_REPO/changelog.d/dangling.md"
mkdir "$MX_REPO/changelog.d/dir.md"
: > "$MX_REPO/changelog.d/dir.md/keep"
git -C "$MX_REPO" add -A
mx_commit "$MX_REPO" "add what cannot be read"
mx_release_push
mx_run bin/maintainer-repo release-check
