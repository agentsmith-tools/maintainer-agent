#!/usr/bin/env bash
# release-check reads a Security fragment from changelog.d when the Unreleased section is empty: Security yes, no empty-section warning.
mx_release_fixture
mx_commit "$MX_REPO" "fix(bin): check the signature first" bin/tool "fixed" \
    changelog.d/forged-receipt.md $'Security\n\n- **A forged receipt is rejected.** ({pr}) The gate checked the signature after the merge.'
mx_release_push
mx_run bin/maintainer-repo release-check
