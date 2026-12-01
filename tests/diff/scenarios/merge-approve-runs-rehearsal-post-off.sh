#!/usr/bin/env bash
# approve-runs at POST=off reads everything, prints the run it would approve and approves none.
mx_merge_env
mx_approve_defaults
mx_env MAINTAINER_POST off
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
