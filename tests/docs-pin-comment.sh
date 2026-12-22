#!/usr/bin/env bash
# The version comment beside a SHA pin in docs.yml must name a full release tag
# (vX.Y.Z), not a floating major tag such as `v5`. A floating major moves when
# upstream ships a patch, so the comment goes false and scripts/verify-action-pins.sh
# fails every pull request (issue #429).
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
wf="$root/.github/workflows/docs.yml"
line="$(grep -E 'uses: actions/upload-pages-artifact@[0-9a-f]{40}' "$wf" || true)"
if [ -z "$line" ]; then
    echo "docs-pin-comment: no upload-pages-artifact pin in $wf" >&2
    exit 2
fi
if printf '%s\n' "$line" | grep -Eq '# *v[0-9]+\.[0-9]+\.[0-9]+ *$'; then
    echo "ok: upload-pages-artifact pin comment names a full release tag"
    exit 0
fi
echo "FAIL floating pin comment, not a full release tag: ${line##*  }" >&2
exit 1
