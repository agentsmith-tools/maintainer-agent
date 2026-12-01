#!/usr/bin/env bash
# release-check reads *.md except exactly README.md (dot files too), takes the section from the first line with trailing white space dropped, and counts a bare section name.
mx_release_fixture
mx_commit "$MX_REPO" "feat(bin): a thing" bin/tool "one"
mkdir -p "$MX_REPO/changelog.d"
printf 'Security\r\n\r\n- fix ({pr})\r\n' > "$MX_REPO/changelog.d/crlf.md"
printf 'Added  \t\n\n- add ({pr})\n' > "$MX_REPO/changelog.d/trailing.md"
printf 'Fixed\n\n- the old name no longer works ({pr})\n' > "$MX_REPO/changelog.d/.hidden.md"
printf 'Changed' > "$MX_REPO/changelog.d/bare.md"
printf 'Added\n\n- y ({pr})\n' > "$MX_REPO/changelog.d/readme.md"
printf 'Fixed\n\n- no longer\n' > "$MX_REPO/changelog.d/notes.txt"
printf 'security\n\n- x\n' > "$MX_REPO/changelog.d/lower.md"
: > "$MX_REPO/changelog.d/empty.md"
git -C "$MX_REPO" add -A
mx_commit "$MX_REPO" "add release notes"
mx_release_push
mx_run bin/maintainer-repo release-check
