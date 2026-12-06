#!/usr/bin/env bash
# Characterization: who counts as approved (issue 331).
#
# GitHub does not let an account approve its own pull request, so `merge` and
# `update` meet the approval requirement of one the gate account opened another
# way: path A when the base branch requires no approving review, path B when it
# requires some, exempts the gate account as an admin and has no rule --admin
# would skip, and then the merge uses --admin after comparing the required
# checks with what reported at the head. Somebody else's pull request needs the
# gate account's own approval at the head. The cases are rows of own-pr.json,
# the table the Rust gate's tests read as well
# (rust/crates/mx-gate/src/own_tests.rs), so both implementations answer the
# same questions with the same words.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
cz_init

OWN_TABLE="$CZ_LIB_DIR/own-pr.json"
[ -f "$OWN_TABLE" ] || { echo "characterization: no table at $OWN_TABLE" >&2; exit 2; }

# The head of the pull request and the head its receipt was earned at, for the
# placeholders of the table.
OWN_HEAD=""; OWN_VERIFIED=""

own_subst() {  # $1 = a text of the table -> the text with {head}, {head8}, {verified} and {verified8} filled in
    local t="$1"
    t="${t//\{head8\}/${OWN_HEAD:0:8}}"
    t="${t//\{head\}/$OWN_HEAD}"
    t="${t//\{verified8\}/${OWN_VERIFIED:0:8}}"
    t="${t//\{verified\}/$OWN_VERIFIED}"
    printf '%s' "$t"
}

own_answer() {  # KEY TEXT RC: every call of KEY prints TEXT and exits RC
    cz_gh "$1" "$(own_subst "$2")" "$3"
}

own_answer_seq() {  # KEY N TEXT RC: the Nth call of KEY, and every call after it until the next N
    [ "$2" -gt 1 ] || cz_gh "$1" "$(own_subst "$3")" "$4"
    cz_gh_seq "$1" "$2" "$(own_subst "$3")"
    cz_gh_seq_rc "$1" "$2" "$4"
}

# own_setup VERB POST STATE DECISION RECEIPT QUEUE AUTHOR: the fixture repository,
# the receipt, and the answers every case shares. RECEIPT is head (earned at the
# head), none, moved-prod (earned at the base commit, and the head changed a
# production file since) or moved-docs (the same, with a change to no
# production file, so the receipt still holds). AUTHOR is the login `update`
# reads among its facts.
own_setup() {
    local verb="$1" post="$2" state="$3" decision="$4" receipt="$5" queue="$6" author="$7"
    OWN_VERB="$verb"
    cz_repo_basic
    OWN_HEAD="$CZ_C0"; OWN_VERIFIED="$CZ_C0"
    if [ "$receipt" = moved-prod ]; then
        local c1
        cz_write crates/x/src/lib.rs "fn changed() {}"; cz_commit prod-change c1
        OWN_HEAD="$c1"
    elif [ "$receipt" = moved-docs ]; then
        local c1
        cz_write docs/later.md "later"; cz_commit docs-change c1
        OWN_HEAD="$c1"
    fi
    cz_pr_ref 7 "$OWN_HEAD"
    [ "$receipt" = none ] || cz_receipt 7 "$OWN_VERIFIED" observed
    [ "$post" = off ] && cz_set MAINTAINER_POST off
    cz_gh auth-switch ""
    cz_gh api-user testuser
    cz_gh pr-view.closingIssuesReferences ""
    cz_gh pr-merge "stub gh: pr merge ran"
    if [ "$queue" = true ]; then
        cz_gh api-rules "$(printf 'deletion\nmerge_queue\nrequired_status_checks')"
    else
        cz_gh api-rules "$(printf 'deletion\nnon_fast_forward\npull_request\nrequired_status_checks')"
    fi
    if [ "$verb" = update ]; then
        local facts='{"headRefOid":"%s","mergeStateStatus":"%s","reviewDecision":"%s","author":{"login":"%s"},"isCrossRepository":false,"maintainerCanModify":false}'
        # shellcheck disable=SC2059  # the format is the line above
        cz_gh pr-view.headRefOid "$(printf "$facts" "$OWN_HEAD" "$state" "$decision" "$author")"
        # shellcheck disable=SC2059
        cz_gh_seq pr-view.headRefOid 2 "$(printf "$facts" "${OWN_HEAD:0:39}f" CLEAN "$decision" "$author")"
        cz_gh api-put ""
        cz_set MAINTAINER_UPDATE_READBACK_WAIT 0
    else
        cz_gh pr-view.headRefOid "$OWN_HEAD"
        cz_gh pr-view.mergeStateStatus "$state"
        cz_gh pr-view.reviewDecision "$decision"
    fi
}

own_run() { cz_mm "$OWN_VERB" 7; }

own_reserved() { cz_set RESERVED_PATHS "$1"; }  # the RESERVED_PATHS of the profile

own_window() {  # free or held: held means another actor holds the merge window
    [ "$1" != held ] || cz_window run:other "merge #3"
}

own_expect_rc() { cz_expect_rc "$1"; }
own_expect_stderr_first() { cz_expect_stderr_first "$(own_subst "$1")"; }
own_expect_stdout_empty() { cz_expect_stdout_empty; }
own_expect_stdout_has() {  # $1 = a whole line stdout must hold
    local want; want="$(own_subst "$1")"
    grep -qxF -- "$want" "$CZ_CASE/stdout" \
        || cz_note_fail "stdout lacks the line '$want': $(tr '\n' '|' < "$CZ_CASE/stdout" | cut -c1-300)"
}
own_expect_stdout_lacks() { cz_expect_lacks stdout "$(own_subst "$1")"; }
own_expect_gh_lacks() { cz_expect_gh_count "$1" 0; }
own_expect_merge() {  # FLAGS...: one `gh pr merge` with these flags, pinned to the head
    cz_expect_gh_count "pr merge" 1
    cz_expect_gh_line "$(cz_argv pr merge 7 --repo o/r "$@" --match-head-commit "$OWN_HEAD")"
}
own_expect_no_merge() { cz_expect_gh_count "pr merge" 0; }
own_expect_checks_last() {  # the check runs and then the commit statuses are the last two reads before the merge
    local calls="$CZ_CASE/gh/calls" n before_two before_one
    n="$(grep -n -m1 -F 'pr merge' "$calls" | cut -d: -f1)"
    if [ -z "$n" ] || [ "$n" -lt 3 ]; then
        cz_note_fail "no gh pr merge call after two reads (calls: $(tr '\n' '|' < "$calls" | cut -c1-300))"
        return
    fi
    before_two="$(sed -n "$((n - 2))p" "$calls")"; before_one="$(sed -n "$((n - 1))p" "$calls")"
    [[ "$before_two" == *"/check-runs"* && "$before_one" == *"/status"* && "$before_one" != *"/check-runs"* ]] \
        || cz_note_fail "the two calls before the merge are not the check runs and the statuses of the head: '$before_two' then '$before_one'"
}
own_expect_put() {  # true or false
    if [ "$1" = true ]; then cz_expect_gh_count "update-branch" 1; else cz_expect_gh_count "update-branch" 0; fi
}

# The table, turned into one function per case. Every text reaches the shell
# through shlex.quote, so nothing in the table is ever run as code.
own_cases="$(python3 -I - "$OWN_TABLE" <<'PYEOF'
import json, shlex, sys

table = json.load(open(sys.argv[1]))
d = table["defaults"]
q = shlex.quote

# The table must be the one that was meant: a truncated file, or a row dropped by hand, changes
# the count, and the count of the rows that run is printed by the summary line.
if table.get("count") != len(table["cases"]):
    sys.exit("%s says it holds %r cases and holds %d" % (sys.argv[1], table.get("count"), len(table["cases"])))
# A refusal is the half of the table that matters most: every row that refuses must also say that
# nothing was merged (or, for `update`, that nothing was pushed). A refusal row without that
# assertion would pass over a gate that refuses in words and merges anyway.
for case in table["cases"]:
    e, verb = case["expect"], case.get("verb", d["verb"])
    if e["rc"] != 0 and not (e.get("put") is False if verb == "update" else ("merge" in e and e["merge"] is None)):
        sys.exit("case %r refuses and does not assert that no %s happened" % (case["name"], "push" if verb == "update" else "merge"))
KEYS = {"author": "pr-view.author", "reviews": "api-reviews", "base": "pr-view.baseRefName",
        "protection": "api-protection", "rules": "api-rules-all", "admin": "api-repo-admin",
        "user_id": "api-user-id", "check_runs": "api-check-runs", "statuses": "api-statuses",
        "head_ref": "pr-view.headRefName", "activity": "api-activity", "pull": "api-pull", "files": "api-files"}
out = []
for i, case in enumerate(table["cases"]):
    c = dict(d)
    c.update(case)
    out.append(f"own_case_{i}() {{")
    out.append("  own_setup " + " ".join(q(str(x)) for x in (
        c["verb"], c["post"], c["state"], c["decision"], c["receipt"],
        "true" if c["queue"] else "false", c["author"]["text"])))
    for name, key in KEYS.items():
        if name == "author" and c["verb"] == "update":
            continue
        out.append(f"  own_answer {key} {q(c[name]['text'])} {int(c[name]['rc'])}")
    for n, a in enumerate(c["own"], 1):
        out.append(f"  own_answer_seq pr-view.isDraft {n} {q(a['text'])} {int(a['rc'])}")
    for n, a in enumerate(c.get("reviews_seq") or [], 1):
        out.append(f"  own_answer_seq api-reviews {n} {q(a['text'])} {int(a['rc'])}")
    for n, a in enumerate(c.get("pull_seq") or [], 1):
        out.append(f"  own_answer_seq api-pull {n} {q(a['text'])} {int(a['rc'])}")
    for rid, a in c["rulesets"].items():
        out.append(f"  own_answer api-ruleset.{int(rid)} {q(a['text'])} {int(a['rc'])}")
    out.append(f"  own_answer pr-checks {q(c['checks'])} 0")
    out.append(f"  own_reserved {q(c['reserved'])}")
    out.append(f"  own_window {q(c['window'])}")
    out.append("  own_run")
    e = case["expect"]
    out.append(f"  own_expect_rc {int(e['rc'])}")
    if e.get("stderr_first") is not None:
        out.append(f"  own_expect_stderr_first {q(e['stderr_first'])}")
    if e.get("stdout_empty"):
        out.append("  own_expect_stdout_empty")
    for line in e.get("stdout_has", []):
        out.append(f"  own_expect_stdout_has {q(line)}")
    for text in e.get("stdout_lacks", []):
        out.append(f"  own_expect_stdout_lacks {q(text)}")
    for text in e.get("gh_lacks", []):
        out.append(f"  own_expect_gh_lacks {q(text)}")
    if e.get("checks_last"):
        out.append("  own_expect_checks_last")
    if "merge" in e:
        if e["merge"] is None:
            out.append("  own_expect_no_merge")
        else:
            out.append("  own_expect_merge " + " ".join(q(f) for f in e["merge"]))
    if "put" in e:
        out.append(f"  own_expect_put {'true' if e['put'] else 'false'}")
    out.append("}")
    out.append(f"cz_case {q(case['name'])} own_case_{i}")
print("\n".join(out))
PYEOF
)" || { echo "characterization: could not read $OWN_TABLE" >&2; exit 2; }
[ -n "$own_cases" ] || { echo "characterization: $OWN_TABLE holds no case" >&2; exit 2; }
eval "$own_cases"

cz_finish
