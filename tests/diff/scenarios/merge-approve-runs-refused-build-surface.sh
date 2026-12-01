#!/usr/bin/env bash
# approve-runs refuses a Cargo.toml and a build.rs below the root, and counts the paths it refuses.
mx_merge_env
mx_approve_defaults
MX_A_FILES="$(mx_a_files crates/x/Cargo.toml docs/a.md crates/x/BUILD.RS)"; export MX_A_FILES
MX_A_PULL="$(mx_a_pull "$MX_A_HEAD" open 3 contrib/r o/r)"; export MX_A_PULL
mx_approve_gh
mx_run bin/maintainer-merge approve-runs 5 "$MX_A_HEAD"
