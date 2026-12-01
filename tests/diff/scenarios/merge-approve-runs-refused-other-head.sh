#!/usr/bin/env bash
# approve-runs refuses a sha that is not the head GitHub reports and reads nothing else.
mx_merge_env
mx_approve_defaults
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 2222222222222222222222222222222222222222
