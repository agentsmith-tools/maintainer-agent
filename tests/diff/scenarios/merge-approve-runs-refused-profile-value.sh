#!/usr/bin/env bash
# approve-runs with a profile value that is not 0 or 1 is a usage error, exit 64.
mx_merge_env
mx_approve_defaults
mx_env MAINTAINER_APPROVE_RUNS yes
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
