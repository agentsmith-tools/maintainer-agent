#!/usr/bin/env bash
# approve-runs refuses a deny list that names no path.
mx_merge_env
mx_approve_defaults
mx_env MAINTAINER_APPROVE_RUNS_DENY_GLOBS ,
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
