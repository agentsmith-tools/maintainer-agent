#!/usr/bin/env bash
# Regression test for first_failure_line in bin/maintainer-merge (issue #389).
# A PASS line that mentions "error" must never be recorded as the observed failure;
# the FAIL line after it must be.
set -u
# The tree under test is MX_TREE when it is set (tests/run-tests.sh sets it), and this checkout otherwise.
root="${MX_TREE:-$(cd "$(dirname "$0")/.." && pwd)}"
log="$(mktemp)"
printf '%s\n' \
    '  PASS  the alert does not quote the error body as an account' \
    '  FAIL  the alert quotes the body as an account' > "$log"
got="$(bash -c '. "$1"; first_failure_line "$2"' _ "$root/bin/maintainer-merge" "$log")"
rm -f "$log"
if [ "$got" = '  FAIL  the alert quotes the body as an account' ]; then
    echo "ok: the observed failure is the FAIL line"
    exit 0
fi
echo "observed=[$got]"
exit 1
