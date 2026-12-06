#!/usr/bin/env bash
# another actor holds the merge window and a required check is still running: the window refusal (exit 3) comes first and the checks of the head are not read, because they are the last read before the merge.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_window run:other "merge #3"
export MX_O_STATE=BLOCKED MX_O_PROT=1
export MX_O_RUNS='{"app_id":15368,"conclusion":null,"name":"ci","status":"in_progress"}'
mx_own_gh "$MX_HEAD"
mx_run bin/maintainer-merge merge 5
