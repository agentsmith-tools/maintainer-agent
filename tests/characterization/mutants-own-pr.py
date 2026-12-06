#!/usr/bin/env python3
"""Replay the mutation proof for the approval rule of issue 331 in bin/maintainer-merge.

  python3 tests/characterization/mutants-own-pr.py                 # every mutant, 4 at a time
  python3 tests/characterization/mutants-own-pr.py --jobs 6 B22    # named mutants, 6 at a time
  python3 tests/characterization/mutants-own-pr.py --check         # only validate the list

Each mutant is applied to bin/maintainer-merge in a fresh, touched copy of the checkout
(the checkout itself is never edited): the old text must occur exactly once, the mutated
gate is read back and parsed with bash -n, and gate-own-pr.sh runs the table
tests/characterization/own-pr.json against it under a time limit and an address-space
cap. A mutant is CAUGHT only when the runner printed its summary and the case named
for it printed FAIL. A run that printed no summary, ran out of time or address space,
or failed other cases only, is reported as its own outcome and never counts as caught.

The pristine copy runs first and last, and the tree hash of the copy is compared. One
run of the table takes four to nine minutes, depending on the load of the machine; 90
mutants took 96 minutes at four jobs on a loaded one. The Rust twins of these mutants
are O01 to O116 in rust/crates/mx-gate/tests/mutants.py.
"""
import concurrent.futures, hashlib, os, re, shutil, subprocess, sys, tempfile, threading, time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
ITEMS = ["bin", "lib", "scripts", "profiles", "tests", "README.md"]
GATE = "bin/maintainer-merge"
CASES = "gate-own-pr.sh"
TIMEOUT = 1200

# id, what the mutant does, old text (exactly once in the gate), new text, the case that must fail
M = []
def m(mid, what, old, new, case): M.append((mid, what, old, new, case))

m('B01', 'author compare skipped',
  '    if [ -z "$author" ] || [ "${author,,}" != "${GATE_LOGIN,,}" ]; then',
  '    if false; then',
  'refused: another author still needs APPROVED')
m('B02', 'label check skipped',
  'print("draft" if draft else "ready" if sys.argv[1] in names else "unlabelled")',
  'print("draft" if draft else "ready")',
  'refused: no ready-to-merge label')
m('B03', 'label re-read after the checks skipped',
  '    [ "$ROUTE" = review ] || own_ready "$pr" merge',
  '    true',
  'refused: the label came off after the checks, so the merge stops')
m('B04', 'draft accepted',
  'print("draft" if draft else "ready" if sys.argv[1] in names else "unlabelled")',
  'print("draft" if False else "ready" if sys.argv[1] in names else "unlabelled")',
  'refused: a draft')
m('B05a', 'CHANGES_REQUESTED decision reaches a route',
  '    case "$decision" in APPROVED|\'\'|REVIEW_REQUIRED) ;; *) return 1 ;; esac',
  '    case "$decision" in APPROVED|\'\'|REVIEW_REQUIRED|CHANGES_REQUESTED) ;; *) return 1 ;; esac',
  'refused: a pull request of yours with a change request in reviewDecision keeps the old refusal')
m('B05b', 'change request at the head ignored',
  '        *) refuse3 "$verb" "$pr" "it is yours and a review at ${head:0:8} asks for changes. Answer that review first." ;;',
  '        *) ;;',
  'refused: a review at the head asks for changes')
m('B06', 'no receipt accepted',
  '[ -f "$receipt" ] || die "no verification receipt for #$pr.',
  '[ -f "$receipt" ] || return 0; true || die "no verification receipt for #$pr.',
  'refused: no receipt')
m('B07', 'a base that requires 1 taken as path A',
  '    if [ "$ROUTE_N" -eq 0 ]; then\n        ROUTE=A',
  '    if [ "$ROUTE_N" -le 1 ]; then\n        ROUTE=A',
  'path B: classic protection asks for 1 review and exempts admins, so the merge uses --admin')
m('B08a', "only the protection read (the rules' count ignored)",
  '        [ "$id" = none ] || [ "$n" -le "$rules_n" ] || rules_n="$n"',
  '        :',
  'refused: protection says 0, a ruleset says 1 and exempts nobody')
m('B08b', "only the rules read (the protection's count ignored)",
  '    { read -r BASE_CLASSIC; read -r BASE_ENFORCE; read -r skip_classic; read -r BASE_CONTEXTS_CLASSIC; } <<<"$classic"',
  '    { read -r BASE_CLASSIC; read -r BASE_ENFORCE; read -r skip_classic; read -r BASE_CONTEXTS_CLASSIC; } <<<"$classic"; BASE_CLASSIC=0',
  'refused: protection says 1 and enforces it on admins, the rules say 0')
m('B09a', 'unreadable protection read as none',
  '    elif [[ "$prot" == *"gh: Branch not protected (HTTP 404)" ]]; then',
  '    else',
  'refused: the branch protection could not be read')
m('B09b', 'unreadable admin flag accepted',
  '        *) die "could not read whether $ACCOUNT is an admin of $REPO_SLUG,',
  '        *) : die "could not read whether $ACCOUNT is an admin of $REPO_SLUG,',
  'refused: whether the account is an admin could not be read')
m('B09c', 'unreadable rules read as none',
  '    [ -n "$parsed" ] || die "could not read the rules of $base,',
  '    [ -n "$parsed" ] || parsed=$\'\\n[]\\nnone\'; [ -n "$parsed" ] || die "could not read the rules of $base,',
  'refused: the rules of the branch could not be read')
m('B09d', 'unreadable ruleset read as exempting admins',
  '        [ -n "$who" ] || die "could not read ruleset $id of $REPO_SLUG,',
  '        [ -n "$who" ] || who=role; [ -n "$who" ] || die "could not read ruleset $id of $REPO_SLUG,',
  'refused: the ruleset could not be read')
m('B09e', 'unreadable user id read as a match',
  '                \'\'|*[!0-9]*) die "could not read the id of $ACCOUNT,',
  '                \'\'|*[!0-9]*) continue; die "could not read the id of $ACCOUNT,',
  "refused: the account's id could not be read")
m('B09f', 'unreadable enforce_admins accepted',
  '            *) die "could not read whether the branch protection of $ROUTE_BASE exempts admins,',
  '            *) ;; esac; case x in y) die "could not read whether the branch protection of $ROUTE_BASE exempts admins,',
  'refused: whether the protection exempts admins could not be read')
m('B09g', 'unreadable draft flag and labels accepted',
  '        *) die "could not read whether #$pr is a draft or carries the $OWN_PR_LABEL label,',
  '        *) ;; esac; case x in y) die "could not read whether #$pr is a draft or carries the $OWN_PR_LABEL label,',
  'refused: the draft flag and the labels could not be read')
m('B09h', 'unreadable reviews read as no change request',
  '        0) ;;\n        \'\'|*[!0-9]*) die "could not read the reviews of #$pr, so I cannot tell whether a review at',
  '        0) ;;\n        \'\'|*[!0-9]*) : die "could not read the reviews of #$pr, so I cannot tell whether a review at',
  'refused: the reviews could not be read')
m('B10', 'disagreeing counts take the smaller',
  '    ROUTE_N=$((BASE_CLASSIC > rules_n ? BASE_CLASSIC : rules_n))',
  '    ROUTE_N=$((BASE_CLASSIC < rules_n ? BASE_CLASSIC : rules_n))',
  'refused: protection says 0, a ruleset says 1 and exempts nobody')
m('B11', 'non-admin accepted on path B',
  '        false) refuse3 "$verb" "$pr" "it is yours, $ROUTE_BASE requires $ROUTE_N approving review(s)',
  '        false) : refuse3 "$verb" "$pr" "it is yours, $ROUTE_BASE requires $ROUTE_N approving review(s)',
  'refused: the gate account is not an admin')
m('B12', 'required checks not compared with the head',
  '    [ "$ROUTE" != B ] || required_at_head "$pr" "$head"',
  '    [ "$ROUTE" != B ] || true',
  'path B refused: a required check failed at the head')
m('B14', '--match-head-commit dropped',
  '        --match-head-commit "$head" || die "merge failed"',
  '        || die "merge failed"',
  'path A: the base requires no approving review, so a pull request of yours merges without one')
m('B15', 'another author through by prefix',
  '    if [ -z "$author" ] || [ "${author,,}" != "${GATE_LOGIN,,}" ]; then',
  '    if [ -z "$author" ] || [[ "${author,,}" != "${GATE_LOGIN,,}"* ]]; then',
  "refused: a login that only starts with the account's is another author")
m('B16', 'BLOCKED accepted on path A',
  '        BLOCKED) [ "$ROUTE" = B ] || die "#$pr is BLOCKED: a required review or check is missing" ;;',
  '        BLOCKED) ;;',
  'refused: path A does not take a BLOCKED pull request')
m('B17', 'enforce_admins true ignored',
  '            true) refuse3 "$verb" "$pr" "it is yours, and the branch protection of $ROUTE_BASE requires $BASE_CLASSIC approving review(s) and enforces them on admins too.',
  '            true) : refuse3 "$verb" "$pr" "it is yours, and the branch protection of $ROUTE_BASE requires $BASE_CLASSIC approving review(s) and enforces them on admins too.',
  'refused: protection says 1 and enforces it on admins, the rules say 0')
m('B18', 'a ruleset that exempts nobody accepted',
  '        refuse3 "$verb" "$pr" "it is yours, and ruleset $id requires',
  '        continue; refuse3 "$verb" "$pr" "it is yours, and ruleset $id requires',
  'refused: a ruleset lists another account, not this one')
m('B19', "listed user ids not compared with the account's",
  '            [[ " ${who#users} " == *" $uid "* ]] && continue',
  '            continue',
  'refused: a ruleset lists another account, not this one')
m('B20', 'update past a state that is not BEHIND',
  '        *) die "#$pr mergeStateStatus is \'$state\', not BEHIND, so Update branch is not what is missing. Refusing." ;;',
  '        *) ;;',
  "update refused: a pull request of yours that is not BEHIND is not this verb's")
m('B21', 'update lets an unapproved pull request through',
  '    approval_route "$pr" update "$decision" "$head" "$author" \\\n        || die',
  '    approval_route "$pr" update "$decision" "$head" "$author" \\\n        || true || die',
  'update refused: another author still needs APPROVED')
m('B22', 'second read of the rules: a merge queue ignored on path B',
  '    [ "$ROUTE" != B ] || [ "$QUEUE_ON" = 0 ] \\\n        || refuse3 merge',
  '    true \\\n        || refuse3 merge',
  'path B refused: a merge queue that the second read of the rules finds')
m('B23', 'review route: no approval at the head needed where reviewDecision is APPROVED',
  '        update_approved_by_me "$pr" "$head" || arc=$?',
  '        [ "$decision" = APPROVED ] || update_approved_by_me "$pr" "$head" || arc=$?',
  'review refused: approval at an older head, on a base that requires 1')
m('B24', 'review route: no approval at the head needed where reviewDecision is empty',
  '        update_approved_by_me "$pr" "$head" || arc=$?',
  '        [ -z "$decision" ] || update_approved_by_me "$pr" "$head" || arc=$?',
  'review refused: approval at an older head, on a base that requires no review')
m('B25', 'review route: reviewDecision APPROVED not needed where the base requires 1',
  '            [ "$ROUTE_N" -eq 0 ] || return 1',
  '            true || return 1',
  'review refused: a base that requires 1 still needs reviewDecision APPROVED, and an empty one is not')
m('B26', "review route: somebody else's REVIEW_REQUIRED goes on",
  '        [ "$decision" != REVIEW_REQUIRED ] || return 1',
  '        true || return 1',
  "refused: another author's REVIEW_REQUIRED, even on a base that requires no review")
m('B27', "another account's approval counts",
  '        if str((r.get("user") or {}).get("login", "")).lower() != me:\n            continue\n',
  '',
  "review refused: somebody else's approval at the head does not count")
m('B28', 'allowlist of rule types made a list of two blockers',
  '        if kind not in SAFE:',
  '        if kind in ("merge_queue", "code_scanning"):',
  'path B refused: a rule type the gate does not know is one --admin may skip')
m('B29', 'a rule --admin would skip does not stop path B',
  '    [ -z "$BASE_SKIP" ] || refuse3 "$verb" "$pr" "it is yours, and ${BASE_SKIP%%',
  '    true || refuse3 "$verb" "$pr" "it is yours, and ${BASE_SKIP%%',
  'path B refused: the rules include code scanning')
m('B30', 'classic conversation resolution not a blocker',
  '("required_conversation_resolution", conv), ("require_code_owner_reviews", owners),',
  '("required_conversation_resolution", conv and False), ("require_code_owner_reviews", owners),',
  'path B refused: classic protection requires conversations resolved')
m('B31', 'classic code owner review not a blocker',
  '("required_conversation_resolution", conv), ("require_code_owner_reviews", owners),',
  '("required_conversation_resolution", conv), ("require_code_owner_reviews", owners and False),',
  'path B refused: classic protection requires a code owner review')
m('B32', 'rule thread resolution not a blocker',
  '            for key in ("required_review_thread_resolution", "require_code_owner_review",\n',
  '            for key in ("require_code_owner_review",\n',
  'path B refused: the pull_request rule requires review threads resolved')
m('B33', 'rule code owner review not a blocker',
  '            for key in ("required_review_thread_resolution", "require_code_owner_review",\n',
  '            for key in ("required_review_thread_resolution",\n',
  'path B refused: the pull_request rule requires a code owner review')
m('B34', 'merge_queue counted as a rule --admin keeps',
  'SAFE = ("creation", "deletion",',
  'SAFE = ("merge_queue", "creation", "deletion",',
  'path B refused: a merge queue the first read of the rules finds, though the second read does not')
m('B35', 'code_scanning counted as a rule --admin keeps',
  'SAFE = ("creation", "deletion",',
  'SAFE = ("code_scanning", "creation", "deletion",',
  'path B refused: the rules include code scanning')
m('B36', 'a commit status stands in for an app-bound check',
  '    marks = [s for s in statuses if s["context"] == name] if app is None else []',
  '    marks = [s for s in statuses if s["context"] == name]',
  'path B refused: a commit status does not stand in for a check an app must report')
m('B37', 'the app of a check run ignored',
  '    mine = [r for r in runs if r["name"] == name and (app is None or r["app_id"] == app)]',
  '    mine = [r for r in runs if r["name"] == name]',
  'path B refused: a check of the required name from another app does not count')
m('B38', 'a required check that never reported passes',
  '    if not mine and not marks:',
  '    if False:',
  'path B refused: a required check has not reported at the head')
m('B39', 'a running check not said to be running',
  '        if r["status"] != "completed":',
  '        if False:',
  'path B refused: a required check is still running at the head')
m('B40', 'a failed check passes',
  '        if r["conclusion"] not in PASS:',
  '        if False:',
  'path B refused: a required check failed at the head')
m('B41', 'a pending status not said to be running',
  '        if s["state"] == "pending":',
  '        if False:',
  'path B refused: a pending commit status is not a pass')
m('B42', 'a status in error passes',
  '        if s["state"] != "success":',
  '        if False:',
  'path B refused: a commit status in error')
m('B43', 'neutral and skipped not passes',
  'PASS = ("success", "neutral", "skipped")',
  'PASS = ("success",)',
  'path B: a required check that ended skipped or neutral counts as GitHub counts it')
m('B44', 'a base that names no required check passes path B',
  '    [ "$BASE_CONTEXTS_CLASSIC" != "[]" ] || [ "$BASE_CONTEXTS_RULES" != "[]" ] \\\n        || die',
  '    true \\\n        || die',
  'path B refused: a base that names no required check proves nothing')
m('B45', 'check runs that cannot be read are read as none',
  '    [ "$rrc" -eq 0 ] || die "could not read the check runs of ${head:0:8}',
  '    [ "$rrc" -eq 0 ] || runs=""; true || die "could not read the check runs of ${head:0:8}',
  'path B refused: the check runs of the head could not be read')
m('B46', 'commit statuses that cannot be read are read as none',
  '    [ "$src" -eq 0 ] || die "could not read the commit statuses of ${head:0:8}',
  '    [ "$src" -eq 0 ] || statuses=""; true || die "could not read the commit statuses of ${head:0:8}',
  'path B refused: the commit statuses of the head could not be read')
m('B47', 'the checks a rule requires not compared',
  '    for src in sys.argv[1:3]:',
  '    for src in sys.argv[1:2]:',
  'path B refused: a check the ruleset requires is read too, besides the classic ones')
m('B48', 'the checks the protection requires not compared',
  '    for src in sys.argv[1:3]:',
  '    for src in sys.argv[2:3]:',
  'path B refused: a required check failed at the head')
m('B49', 'DEL and C1 controls of a check name reach the terminal',
  'PASS = ("success", "neutral", "skipped")\ndef clean(s):\n    return "".join(c if 32 <= ord(c) != 127 and not 128 <= ord(c) < 160 else',
  'PASS = ("success", "neutral", "skipped")\ndef clean(s):\n    return "".join(c if 32 <= ord(c) else',
  'path B refused: a control character in the name of a required check is written out')
m('B50', 'a context the protection lists only by name not required',
  '        for name in arr(rsc.get("contexts")):',
  '        for name in arr(None):',
  'path B refused: a context the protection lists only by name is required too')
m('B51', 'a check a rule binds to an app counts from any app',
  '                want.append([c["context"], app(c.get("integration_id"))])',
  '                want.append([c["context"], None])',
  'path B refused: a check a rule binds to an app does not count from another app')
m('B52', 'a check the protection binds to an app counts from any app',
  '            want.append([c["context"], app(c.get("app_id"))])',
  '            want.append([c["context"], None])',
  'path B refused: a check of the required name from another app does not count')
m('B53', 'path A merges with --admin',
  '    [ "$ROUTE" != B ] || merge_flags+=(--admin)',
  '    [ "$ROUTE" = review ] || merge_flags+=(--admin)',
  'path A: the base requires no approving review, so a pull request of yours merges without one')
m('B54', 'any repository role read as the admin role',
  '        if kind == "RepositoryRole" and whole and ident == 5:',
  '        if kind == "RepositoryRole" and whole:',
  'refused: a ruleset that lets another repository role bypass it exempts nobody')
m('B55', 'a locked branch not a blocker',
  '("lock_branch", lock), ("required_status_checks.strict", strict),',
  '("lock_branch", lock and False), ("required_status_checks.strict", strict),',
  'path B refused: classic protection locks the branch')

m('B56', 'classic protection that requires the branch up to date not a blocker',
  '("lock_branch", lock), ("required_status_checks.strict", strict),',
  '("lock_branch", lock), ("required_status_checks.strict", strict and False),',
  'path B refused: classic protection requires the branch up to date')
m('B57', 'a rule that requires the branch up to date not a blocker',
  '            if strict:\n                skip.append("strict_required_status_checks_policy")',
  '            if False:\n                skip.append("strict_required_status_checks_policy")',
  'path B refused: a required_status_checks rule requires the branch up to date')
m('B58', 'classic signed commits not a blocker',
  '("required_signatures", sig),',
  '("required_signatures", sig and False),',
  'path B refused: classic protection requires signed commits')
m('B59', 'classic push restrictions not a blocker',
  '("restrictions", p.get("restrictions") is not None)',
  '("restrictions", False)',
  'path B refused: classic protection restricts who may push')
m('B60', 'a classic setting the gate does not know not a blocker',
  '    skip += sorted([clean(k) for k in p if k not in KNOWN] + [clean(k) for k in unknown])',
  '    skip += sorted([clean(k) for k in unknown])',
  'path B refused: a classic setting the gate does not know is one --admin may skip')
m('B61', "another account's push counts as the gate account's",
  '    if (actor or "").lower() != me:',
  '    if False:',
  'refused: another account pushed to the branch of a pull request of yours')
m('B62', "a push GitHub links to no account counts as the gate account's",
  '    if (actor or "").lower() != me:',
  '    if (actor or me).lower() != me:',
  'refused: a push GitHub links to no account')
m('B63', 'only the newest push is compared with the account',
  'for kind, actor, after in rows:',
  'for kind, actor, after in rows[:1]:',
  'refused: another account pushed to the branch of a pull request of yours')
m('B64', 'pushes that end before the head read as all of them',
  '    if not rows or rows[0][2] != head:',
  '    if not rows:',
  'refused: the pushes to the branch of a pull request of yours end before its head')
m('B65', 'a branch with no push listed read as all pushes the account\'s',
  '    if not rows or rows[0][2] != head:',
  '    if rows and rows[0][2] != head:',
  'refused: no push to the branch of a pull request of yours is listed')
m('B66', 'pushes that cannot be read are read as the account\'s own',
  '        *) die "could not read who pushed to the branch of #$pr up to',
  '        *) ;; esac; case x in y) die "could not read who pushed to the branch of #$pr up to',
  'refused: who pushed to the branch of a pull request of yours could not be read')
m('B67', 'merge takes a receipt of an older head for a pull request of yours',
  '    own_receipt_at_head "$pr" merge "$head"\n',
  '',
  'refused: a pull request of yours on a receipt earned before a later commit, though it touched no production file')
m('B68', 'update takes a receipt of an older head for a pull request of yours',
  '    own_receipt_at_head "$pr" update "$head"\n',
  '',
  'update refused: a pull request of yours on a receipt earned before a later commit')
m('B69', "somebody else's pull request needs a receipt at its head too",
  '    [ "$ROUTE" = review ] || [ "$head" = "$RECEIPT_HEAD" ] \\',
  '    [ "$head" = "$RECEIPT_HEAD" ] \\',
  'review path: a later push of no production file, approved again at the head, merges on the old receipt')
m('B70', 'a branch in another repository goes on',
  '        elsewhere) refuse3 "$verb" "$pr" "it is yours, but its branch lives',
  '        elsewhere) ;; xx) refuse3 "$verb" "$pr" "it is yours, but its branch lives',
  'refused: a pull request of yours from a branch in another repository')
m('B71', 'a branch that cannot be read goes on',
  '        *) die "could not read the branch of #$pr, so',
  '        *) ;; esac; case x in y) die "could not read the branch of #$pr, so',
  'refused: the branch of a pull request of yours could not be read')
m('B72', 'a rule asking for the last push approved by somebody else not a blocker',
  '                        "require_last_push_approval", "require_extra_approval_for_unattributed_changes"):',
  '                        "require_extra_approval_for_unattributed_changes",):',
  'path B refused: a pull_request rule requires the last push approved by somebody else')
m('B73', 'a rule asking another approval of unattributed changes not a blocker',
  '                        "require_last_push_approval", "require_extra_approval_for_unattributed_changes"):',
  '                        "require_last_push_approval",):',
  'path B refused: a pull_request rule asks for another approval of unattributed changes')
m('B74', 'required reviewers not a blocker',
  '            if reviewers:',
  '            if False:',
  'path B refused: a pull_request rule names required reviewers')
m('B75', 'a rule that does not allow a squash merge not a blocker',
  '            if "squash" not in methods:',
  '            if False:',
  'path B refused: a pull_request rule that does not allow a squash merge')
m('B76', 'a pull_request rule parameter the gate does not know not a blocker',
  '            skip.extend(sorted(clean(k) for k in params if k not in KNOWN_REVIEW))',
  '            skip.extend([])',
  'path B refused: a pull_request rule parameter the gate does not know is one --admin may skip')
m('B77', 'a pull_request rule flag of the wrong shape read as off',
  '                check(isinstance(on, bool), on)\n                if on:\n                    skip.append(key)\n            reviewers',
  '                on = on is True\n                if on:\n                    skip.append(key)\n            reviewers',
  'refused: a pull_request rule parameter of the wrong shape is unreadable')
m('B78', 'a squash merge counted as a rule --admin would skip',
  'KNOWN_REVIEW = ("required_approving_review_count", "dismiss_stale_reviews_on_push", "dismissal_restriction",',
  'KNOWN_REVIEW = ("required_approving_review_count", "dismiss_stale_reviews_on_push",',
  'path B: the pull_request rule parameters a squash merge keeps are not rules --admin would skip')

m('B79', 'classic protection that asks for the last push approved not a blocker',
  '("required_pull_request_reviews.require_last_push_approval", last_push),',
  '("required_pull_request_reviews.require_last_push_approval", False),',
  'path B refused: classic protection requires the last push approved by somebody else')
m('B80', 'a classic review setting the gate does not know not a blocker',
  '        unknown = ["required_pull_request_reviews." + k for k in reviews if k not in KNOWN_REVIEWS]',
  '        unknown = []',
  'path B refused: a setting of the classic review requirement the gate does not know is one --admin may skip')
m('B81', 'a classic last-push flag of the wrong shape read as off',
  '        check(isinstance(last_push, bool), last_push)',
  '        last_push = last_push is True',
  'refused: a classic review setting of the wrong shape is unreadable')
m('B82', 'a classic review setting a squash merge keeps counted as a rule --admin would skip',
  '"dismiss_stale_reviews", "dismissal_restrictions",',
  '"dismiss_stale_reviews",',
  'path B: the classic review settings a squash merge keeps are not rules --admin would skip')
m('B83', 'review route: a change request at the head ignored where reviewDecision is empty',
  '        if [ -z "$decision" ]; then\n            changes="$(changes_at_head "$pr" "$head")"',
  '        if false; then\n            changes="$(changes_at_head "$pr" "$head")"',
  'review refused: a change request by somebody else at the head, on a base that requires no review')
m('B84', 'review route: reviews that cannot be read the second time read as no change request',
  '                \'\'|*[!0-9]*) die "could not read the reviews of #$pr, so I cannot tell whether a review at ${head:0:8} asks for changes, and will not $verb it" ;;\n                *) refuse3 "$verb" "$pr" "a review at',
  '                \'\') ;; *[!0-9]*) die "could not read the reviews of #$pr, so I cannot tell whether a review at ${head:0:8} asks for changes, and will not $verb it" ;;\n                *) refuse3 "$verb" "$pr" "a review at',
  'review refused: the reviews could not be read a second time, to look for a change request at the head')
m('B85', 'a change request at any head counts as one at the head',
  'r.get("state") == "CHANGES_REQUESTED" and r.get("commit_id") == sys.argv[1]:',
  'r.get("state") == "CHANGES_REQUESTED":',
  'review path: a change request at an older head does not stop the approval at the head')

HEADMOVED = ('the head of #$pr is not ${head:0:8} any more (GitHub says ${seen:0:8}), so the files I read '
             'may describe another commit, and I will not $verb it')
NOREAD = 'could not read #$pr from GitHub, so I cannot tell which paths it changes and will not $verb it'
m('B86', 'the reserved paths are never read on path B',
  '    reserved_clear "$pr" "$verb" "$head"',
  '    true',
  'path B refused: it changes a path the profile reserves')
m('B87', 'a profile that reserves no path is accepted',
  '    [ -n "$globs_text" ] \\\n        || die "RESERVED_PATHS names no path,',
  '    true \\\n        || die "RESERVED_PATHS names no path,',
  'path B refused: the profile reserves no path')
m('B88', 'the head the facts name is not compared with the head being merged',
  '; fi\n    [ "$seen" = "$head" ] \\\n        || die "' + HEADMOVED[:30],
  '; fi\n    true \\\n        || die "' + HEADMOVED[:30],
  'path B refused: the head GitHub reports is not the head the gate read')
m('B89', 'facts that cannot be read are not refused by name',
  '    if [ -z "$seen" ] || [ -z "$changed" ]; then die "' + NOREAD + '"; fi',
  '    if false; then die "' + NOREAD + '"; fi',
  'path B refused: the facts of the pull request could not be read')
m('B90', 'a count of no changed file is accepted',
  '    [ "$changed" -gt 0 ] || die "could not read the changed files of #$pr,',
  '    true || die "could not read the changed files of #$pr,',
  'path B refused: GitHub counts no changed file, which is not a diff to read')
m('B91', 'a reserved path found in the files is accepted',
  '        0) ;;\n        3) local dk dp dg dn what more=""',
  '        0|3) ;;\n        3) local dk dp dg dn what more=""',
  'path B refused: it changes a path the profile reserves')
m('B92', 'a file listed twice is accepted',
  '        4) die "the changed files of #$pr name $(sed -n \'s/^dup=//p\' <<<"$fout") twice, so the pages overlapped and a file may be missing, and I will not $verb it" ;;',
  '        4) ;;',
  'path B refused: a changed file listed twice means the pages overlapped')
m('B93', 'a list shorter than the count GitHub gives is accepted',
  '        5) die "the changed files of #$pr came back incomplete (read $(sed -n \'s/^got=//p\' <<<"$fout"), GitHub counts $(sed -n \'s/^want=//p\' <<<"$fout"); it lists at most 3000), so I cannot tell which paths it changes and will not $verb it" ;;',
  '        5) ;;',
  'path B refused: the list of changed files is shorter than the count GitHub gives')
m('B94', 'changed files that cannot be read are accepted',
  '        *) die "could not read the changed files of #$pr, so I cannot tell which paths it changes and will not $verb it" ;;',
  '        *) ;;',
  'path B refused: the changed files could not be read')
m('B95', 'the head is not compared again after the changed files',
  '    [ -n "$seen" ] || die "' + NOREAD + '"\n    [ "$seen" = "$head" ] \\\n        || die "' + HEADMOVED + '"\n}',
  '    [ -n "$seen" ] || die "' + NOREAD + '"\n    true\n}',
  'path B refused: the head moved while the changed files were read')
m('B96', 'a head that cannot be read again after the changed files is accepted',
  '    [ -n "$seen" ] || die "' + NOREAD + '"\n    [ "$seen" = "$head" ]',
  '    true\n    [ "$seen" = "$head" ]',
  'path B refused: the head could not be read again after the changed files')
m('B97', 'the reserved paths stop path A too',
  '    if [ "$ROUTE_N" -eq 0 ]; then\n        ROUTE=A',
  '    if [ "$ROUTE_N" -eq 0 ]; then\n        reserved_clear "$pr" "$verb" "$head"\n        ROUTE=A',
  'path A: a reserved path does not stop path A, which merges without --admin and reads no changed file')
LABEL = '    # The opt-in, read again: a label taken off since the first read stops the\n    # merge.\n    [ "$ROUTE" = review ] || own_ready "$pr" merge\n'
CHECKS = ('    # Path B merges with --admin, which GitHub honours past every rule an admin\n'
          '    # may bypass, the required checks among them. So the checks the base\n'
          '    # requires are the last thing read before the merge (see required_at_head).\n'
          '    [ "$ROUTE" != B ] || required_at_head "$pr" "$head"\n')
WINDOW = '    window_gate merge "$pr"\n'
m('B98', 'the label is read again before the merge window, not after it',
  WINDOW + LABEL,
  '    [ "$ROUTE" = review ] || own_ready "$pr" merge\n' + WINDOW,
  'path A refused: another actor holds the merge window, so the label is not read again before it')
m('B99', 'the required checks are read before the merge window, not after it',
  WINDOW + LABEL + CHECKS,
  '    [ "$ROUTE" != B ] || required_at_head "$pr" "$head"\n' + WINDOW + LABEL,
  'path B refused: another actor holds the merge window, so the checks of the head are not read before it')
m('B100', 'the label is read after the required checks, so the checks are not the last read',
  LABEL + CHECKS,
  CHECKS + '    [ "$ROUTE" = review ] || own_ready "$pr" merge\n',
  'path B: classic protection asks for 1 review and exempts admins, so the merge uses --admin')
m('B101', 'a rename away from a reserved path is not a change to it',
  '        if prev:\n            rows.append(("renames", prev))',
  '        if False:\n            rows.append(("renames", prev))',
  'path B refused: a rename away from a reserved path is a change to it')
m('B102', 'a path in other letters is a different path',
  '    low = path.lower()\n',
  '    low = path\n',
  'path B refused: a reserved path in other letters, or behind ./ and .., is the same path')
m('B103', 'a path behind ./ and .. is a different path',
  '    tries = {low, posixpath.normpath(low).lstrip("/")}',
  '    tries = {low}',
  'path B refused: a reserved path in other letters, or behind ./ and .., is the same path')
m('B104', 'a star crosses directories',
  '            out.append("[^/]*"); i += 1',
  '            out.append(".*"); i += 1',
  'path B: a star stays inside one directory, so a file one level deeper is not a reserved one')
m('B105', 'a star matches one letter, not a whole name',
  '            out.append("[^/]*"); i += 1',
  '            out.append("[^/]"); i += 1',
  'path B refused: a star matches a whole directory name, not one letter of it')

m('B106', 'a commit status in failure counts as a pass',
  '        if s["state"] != "success":',
  '        if s["state"] not in ("success", "failure"):',
  'path B refused: a commit status in failure')
m('B107', 'a completed check run with no conclusion counts as a pass',
  '        if r["conclusion"] not in PASS:',
  '        if r["conclusion"] not in PASS + (None,):',
  'path B refused: a completed check run with no conclusion')
m('B108', 'a failing check of the board is ignored',
  '    [ "$fails" = 0 ] || die "#$pr has $fails failing check(s)"',
  '    true || die "#$pr has $fails failing check(s)"',
  'path A refused: a check of the board failed')

def tree_hash(root):
    h = hashlib.sha256()
    for it in ITEMS:
        p = os.path.join(root, it)
        files = [p] if os.path.isfile(p) else sorted(os.path.join(d, f) for d, _, fs in os.walk(p) for f in fs)
        for f in files:
            if os.path.islink(f) or "__pycache__" in f:
                continue
            h.update(f[len(root):].encode()); h.update(open(f, "rb").read())
    return h.hexdigest()


def fresh(work):
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    for it in ITEMS:
        src, dst = os.path.join(ROOT, it), os.path.join(work, it)
        if os.path.isdir(src):
            shutil.copytree(src, dst, symlinks=True, ignore=shutil.ignore_patterns("__pycache__"))
        else:
            shutil.copy2(src, dst)
    shutil.rmtree(os.path.join(work, "tests", "diff"), ignore_errors=True)
    for base, _, fs in os.walk(work):
        for f in fs:
            if not os.path.islink(os.path.join(base, f)):
                os.utime(os.path.join(base, f))


def run(work):
    env = {k: v for k, v in os.environ.items() if k != "MX_TREE"}
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    env["TMPDIR"] = os.path.join(work, ".tmp")
    os.makedirs(env["TMPDIR"], exist_ok=True)
    try:
        cp = subprocess.run(["bash", "-c", "ulimit -v 8000000; exec bash tests/run-characterization.sh " + CASES],
                            cwd=work, capture_output=True, text=True, env=env, timeout=TIMEOUT,
                            start_new_session=True)
    except subprocess.TimeoutExpired:
        return "TIMEOUT", []
    out = cp.stdout + cp.stderr
    found = re.findall(r"^(\d+) cases, (\d+) passed, (\d+) failed", out, re.M)
    fails = [l[6:] for l in out.splitlines() if l.startswith("FAIL  ")]
    if not found or not re.search(r"^files run: \d+$", out, re.M):
        return "NO-SUMMARY", fails
    return tuple(map(int, found[-1])), fails


def main():
    args = sys.argv[1:]
    only_check = "--check" in args
    jobs = 4
    if "--jobs" in args:
        jobs = int(args[args.index("--jobs") + 1])
        del args[args.index("--jobs"):args.index("--jobs") + 2]
    want = [a for a in args if not a.startswith("--")]
    ids = [x[0] for x in M]
    dupes = {i for i in ids if ids.count(i) > 1}
    if dupes:
        sys.exit("duplicate mutant ids: " + ", ".join(sorted(dupes)))
    unknown = [w for w in want if w not in ids]
    if unknown:
        sys.exit("unknown mutant: " + ", ".join(unknown))
    import json
    rows = {c["name"] for c in json.load(open(os.path.join(ROOT, "tests/characterization/own-pr.json")))["cases"]}
    gate = open(os.path.join(ROOT, GATE)).read()
    # Every assertion comes before the first edit.
    bad = 0
    for mid, what, old, new, case in M:
        n = gate.count(old)
        if n != 1:
            print("!! %s: the old text occurs %d times in %s" % (mid, n, GATE)); bad += 1
        elif old == new:
            print("!! %s: the new text equals the old" % mid); bad += 1
        if case not in rows:
            print("!! %s: no row named %r in own-pr.json" % (mid, case)); bad += 1
    if bad:
        sys.exit("%d mutant definitions are wrong; nothing was run" % bad)
    print("%d mutants defined, every old text occurs exactly once, every case is a row" % len(M))
    if only_check:
        return 0
    scratch = os.path.expanduser("~/.cache/magent-wt-scratch")
    tmp = tempfile.mkdtemp(prefix="mut-own-pr-", dir=scratch if os.path.isdir(scratch) else None)
    work0 = os.path.join(tmp, "control")
    fresh(work0)
    pristine_hash = tree_hash(work0)
    r, fails = run(work0)
    print("pristine control before: %s" % (r,), flush=True)
    if not (isinstance(r, tuple) and r[0] == len(rows) and r[2] == 0):
        shutil.rmtree(tmp, ignore_errors=True)
        sys.exit("the pristine control is not green over every row; nothing else was run")
    chosen = [x for x in M if not want or x[0] in want]
    slots = list(range(jobs))
    lock = threading.Lock()

    def one(mut):
        mid, what, old, new, case = mut
        with lock:
            slot = slots.pop()
        try:
            work = os.path.join(tmp, "w%d" % slot)
            fresh(work)
            p = os.path.join(work, GATE)
            s = open(p).read()
            assert s.count(old) == 1, mid
            line = s[:s.index(old)].count("\n") + 1
            open(p, "w").write(s.replace(old, new))
            back = open(p).read()
            assert back != s and new in back, mid + ": the mutation did not land"
            if subprocess.run(["bash", "-n", p], capture_output=True).returncode != 0:
                return mid, line, what, "DOES NOT PARSE", case, []
            r, fails = run(work)
            if isinstance(r, str):
                return mid, line, what, r, case, fails
            if case in fails:
                return mid, line, what, "CAUGHT", case, fails
            return mid, line, what, "OTHER-RED" if fails else "SURVIVED", case, fails
        finally:
            with lock:
                slots.append(slot)

    tally = {}
    with concurrent.futures.ThreadPoolExecutor(jobs) as ex:
        for mid, line, what, outcome, case, fails in ex.map(one, chosen):
            tally[outcome] = tally.get(outcome, 0) + 1
            print("%-5s line %-5d %-14s %s" % (mid, line, outcome, what), flush=True)
            if outcome != "CAUGHT":
                print("      wanted %r; red: %s" % (case, fails[:4]), flush=True)
    fresh(work0)
    r, _ = run(work0)
    print("pristine control after: %s" % (r,))
    same = tree_hash(work0) == pristine_hash
    print("tree hash of the control copy unchanged: %s" % same)
    print("mutants run: %d; %s" % (len(chosen), ", ".join("%s %d" % kv for kv in sorted(tally.items()))))
    shutil.rmtree(tmp, ignore_errors=True)
    green = isinstance(r, tuple) and r[2] == 0
    return 0 if (same and green and tally.get("CAUGHT", 0) == len(chosen)) else 1


if __name__ == "__main__":
    sys.exit(main())
