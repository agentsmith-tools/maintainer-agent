#!/usr/bin/env bash
# approve-runs with APPROVE_RUNS at its default of 0 is exit 3 and asks GitHub nothing.
mx_merge_env
mx_approve_defaults
mx_env MAINTAINER_APPROVE_RUNS 0
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
