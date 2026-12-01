#!/usr/bin/env bash
# release-check: an existing but empty changelog.d prints "fragments read: 0", which an absent directory never does.
mx_release_fixture
mx_commit "$MX_REPO" "feat(bin): a thing" bin/tool "one"
mx_release_push
mkdir "$MX_REPO/changelog.d"
mx_run bin/maintainer-repo release-check
