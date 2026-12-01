#!/usr/bin/env bash
# release-check shows a fragment's name and first line only through the plain-byte filter: an escape or a UTF-8 byte reaches the terminal as '?', and a long first line is cut. (A name with a newline is in the generated differential and the characterization: compare.sh lists fields by line.)
mx_release_fixture
mx_commit "$MX_REPO" "feat(bin): a thing" bin/tool "one"
mkdir -p "$MX_REPO/changelog.d"
printf 'Docs\n\n- x\n' > "$MX_REPO/changelog.d/$(printf 'forged  CHANGELOG Security section: yes\033[2J.md')"
printf 'abcdefghij\033[31mklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOP\n\n- x\n' > "$MX_REPO/changelog.d/long.md"
printf 'Docs\n' > "$MX_REPO/changelog.d/$(printf 'caf\303\251 au lait.md')"
git -C "$MX_REPO" add -A
mx_commit "$MX_REPO" "add release notes with hostile names"
mx_release_push
mx_run bin/maintainer-repo release-check
