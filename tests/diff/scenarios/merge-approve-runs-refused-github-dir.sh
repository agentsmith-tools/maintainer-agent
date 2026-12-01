#!/usr/bin/env bash
# approve-runs refuses a fork pull request that changes a file under .github/, in any case, and approves nothing.
mx_merge_env
mx_approve_defaults
MX_A_FILES="$(mx_a_files docs/a.md .GitHub/workflows/ci.yml)"; export MX_A_FILES
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
