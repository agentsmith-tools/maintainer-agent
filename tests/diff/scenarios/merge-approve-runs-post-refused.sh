#!/usr/bin/env bash
# approve-runs stops with exit 1 when GitHub refuses the approval.
mx_merge_env
mx_approve_defaults
MX_A_POST_RC=1; export MX_A_POST_RC
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
