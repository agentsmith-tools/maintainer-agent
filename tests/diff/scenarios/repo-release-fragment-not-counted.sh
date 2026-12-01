#!/usr/bin/env bash
# release-check: a README.md, a none: fragment and an unknown section add nothing, and only the unknown one is named.
mx_release_fixture
mx_commit "$MX_REPO" "feat(bin): a thing" bin/tool "one" \
    changelog.d/README.md $'Security\n\n- the old flag is no longer accepted' \
    changelog.d/internal-rename.md $'Security\n\nnone: internal rename, the old name no longer exists' \
    changelog.d/blank-first.md $'Added\n\n\n  \tnone: a reason that says no longer' \
    changelog.d/odd-section.md $'Docs\n\n- a note that says no longer'
mx_release_push
mx_run bin/maintainer-repo release-check
