#!/usr/bin/env bash
# approve-runs approves the one held run of a clean fork pull request and reads it back.
mx_merge_env
mx_approve_defaults
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
