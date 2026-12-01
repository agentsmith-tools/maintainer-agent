#!/usr/bin/env bash
# approve-runs refuses a sha that is not 40 lower-case hex before it asks GitHub anything.
mx_merge_env
mx_approve_defaults
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 A1B2C3D4E5F60718293A4B5C6D7E8F9012345678
