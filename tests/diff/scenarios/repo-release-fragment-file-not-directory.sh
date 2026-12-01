#!/usr/bin/env bash
# release-check: a regular file named changelog.d is not the directory, so no fragments line is printed.
mx_release_fixture
mx_commit "$MX_REPO" "feat(bin): a thing" bin/tool "one" changelog.d $'Security\n\n- not read'
mx_release_push
mx_run bin/maintainer-repo release-check
