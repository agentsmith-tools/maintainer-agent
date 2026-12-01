#!/usr/bin/env bash
# merge gives the merge window back when gh pr merge fails, because this call took it.
mx_merge_env
mx_git_repo "$MX_REPO"
mx_commit "$MX_REPO" "base" crates/x/src/lib.rs "fn main() {}"
mx_pr_origin 5
MX_HEAD="$(git -C "$MX_REPO" rev-parse HEAD)"
mx_receipt 5 "$MX_HEAD" observed "guard mutated, went red"
mx_stub gh <<STUB
case "\$*" in
  *'auth switch'*) exit 0 ;;
  *'api user'*) echo testuser ;;
$(mx_queue_arms)
  *headRefOid*) echo $MX_HEAD ;;
  *mergeStateStatus*) echo CLEAN ;;
  *reviewDecision*) echo APPROVED ;;
  *closingIssuesReferences*) ;;
  *'pr checks'*) printf '%s\n' '[{"name":"ci","bucket":"pass"}]' ;;
  *'pr merge'*) echo 'gh: merge conflict'; exit 1 ;;
esac
STUB
mx_run bin/maintainer-merge merge 5
