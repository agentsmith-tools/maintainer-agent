#!/usr/bin/env bash
# Characterization: `maintainer-merge verify-workflows <pr> <sha>` (issue 330), and what `merge` does with
# the receipt it writes.
#
# The verb lets an unattended run merge a change to a workflow file, so it is a trust boundary. The table
# of the issue lives in rust/crates/mx-gate/tests/fixtures/workflow_cases.json and the Rust tests read the
# same file: each `verify` row is a set of changed files as GitHub's file list prints them, the answers
# GitHub gives about each tag, and the exit code and first line the verb must end with; each `merge` row is
# a receipt kind, the changed files and the suites that cover them. Exit 3 is "the maintainer decides",
# exit 1 is "the check could not be completed", exit 64 is the usage line. The cases after the table pin
# whole streams and the exact gh argv of the calls.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
cz_init

TABLE="$CZ_LIB_DIR/../../rust/crates/mx-gate/tests/fixtures/workflow_cases.json"
[ -f "$TABLE" ] || { echo "characterization: no table at $TABLE" >&2; exit 2; }
H="a1b2c3d4e5f60718293a4b5c6d7e8f9012345678"
# Which gate MX_TREE holds: the assembled Rust tree's maintainer-merge is a wrapper that says so. Only the
# cases that stub python3 differ between the two, because the Rust gate runs no python.
WF_IMPL=bash
grep -q '^# Written by rust/scripts/assemble-tree.sh' "$CZ_MM" && WF_IMPL=rust
H8="${H:0:8}"

# One python program turns a row of the table into the gh stub's answer files, and prints what the row
# expects as `key=value` lines. Written once, from a quoted here-document, and compiled before any case.
WF_PY="$CZ_ROOT/workflow_rows.py"
cat > "$WF_PY" <<'PYEOF'
import json, os, sys

table, section, ident, ghdir = sys.argv[1:5]
row = [r for r in json.load(open(table))[section] if r["id"] == ident]
if len(row) != 1:
    sys.exit("no single row %s in %s" % (ident, section))
row = row[0]
head = json.load(open(table))["head"]


def put(key, text, rc=0, n=None):
    name = key.replace("/", "%") + (".out.%d" % n if n else ".out")
    with open(os.path.join(ghdir, name), "w") as f:
        f.write(text + "\n" if text else "")
    with open(os.path.join(ghdir, key.replace("/", "%") + ".rc"), "w") as f:
        f.write(str(rc))


def pull(sha, changed):
    return json.dumps({"number": 7, "state": "open", "changed_files": changed,
                       "head": {"sha": sha, "repo": {"full_name": "contrib/r"}},
                       "base": {"repo": {"full_name": "o/r"}}})


files = row.get("files", [])
if section == "merge":
    files = [{"filename": p, "status": "modified", "patch": "@@ -1 +1 @@\n-a\n+b"} for p in files]
changed = row.get("changed_files", len(files))
put("api-pull", pull(row.get("pull_head", head), changed), n=1)
put("api-pull", pull(row.get("pull_head_again", row.get("pull_head", head)), changed), n=2)
if row.get("files_fail"):
    put("api-files", "gh: HTTP 502", rc=1)
elif "files_raw" in row:
    put("api-files", row["files_raw"])
else:
    # files_exit: gh printed the whole list and still exited non-zero (a page after it failed).
    put("api-files", json.dumps(files), rc=row.get("files_exit", 0))
for t in row.get("tags", []):
    owner, repo = t["repo"].split("/")
    key = "api-tag-ref.%s%%%s%%%s" % (owner, repo, t["tag"])
    if "fail" in t:
        put(key, t["fail"], rc=1)
    else:
        put(key, "\t".join((t["ref"], t["type"], t["sha"])))
# The whole file at the head, for each workflow file that carries one, byte for byte.
for f in files:
    if "content" in f:
        name = "api-contents.%s.out" % f["filename"].replace("/", "%")
        with open(os.path.join(ghdir, name), "w") as out:
            out.write(f["content"])
        with open(os.path.join(ghdir, "api-contents.%s.rc" % f["filename"].replace("/", "%")), "w") as out:
            out.write(str(f.get("content_rc", 0)))
for o in row.get("tag_objects", []):
    owner, repo = o["repo"].split("/")
    put("api-tag-object.%s%%%s%%%s" % (owner, repo, o["sha"]), "\t".join((o["type"], o["obj"])))
want = row["expect"]
print("rc=%d" % want["rc"])
print("receipt=%d" % (1 if want.get("receipt") else 0))
print("first=" + want.get("first", ""))
print("last=" + want.get("last", ""))
print("in_run=%d" % (1 if row.get("in_run") else 0))
print("kind=" + row.get("kind", ""))
print("prod_globs=" + row.get("prod_globs", "crates/*/src/* .github/*"))
PYEOF
python3 -I -m py_compile "$WF_PY" 2>/dev/null || { echo "characterization: the row reader does not compile" >&2; exit 2; }
rm -rf "$CZ_ROOT/__pycache__"

# The ids of one section of the table, in order.
wf_ids() {
    python3 -I -c 'import json, sys; print("\n".join(r["id"] for r in json.load(open(sys.argv[1]))[sys.argv[2]]))' "$TABLE" "$1"
}
# wf_row SECTION ID: the stub answers for the row, and its expectations in WF_RC, WF_RECEIPT, WF_FIRST and
# WF_LAST (and for a merge row WF_IN_RUN, WF_KIND and WF_PROD).
wf_row() {
    local out
    out="$(python3 -I "$WF_PY" "$TABLE" "$1" "$2" "$CZ_CASE/gh")" \
        || { cz_note_fail "the table row $2 could not be read: $out"; return 1; }
    WF_RC="$(sed -n 's/^rc=//p' <<<"$out")"
    WF_RECEIPT="$(sed -n 's/^receipt=//p' <<<"$out")"
    WF_FIRST="$(sed -n 's/^first=//p' <<<"$out")"
    WF_LAST="$(sed -n 's/^last=//p' <<<"$out")"
    WF_IN_RUN="$(sed -n 's/^in_run=//p' <<<"$out")"
    WF_KIND="$(sed -n 's/^kind=//p' <<<"$out")"
    WF_PROD="$(sed -n 's/^prod_globs=//p' <<<"$out")"
}

# The receipt verify-workflows wrote, read by an independent reader: its fields, and whether the
# signature is the HMAC of the gate's key over the payload.
wf_receipt_fields() {
    python3 -I - "$CZ_RECEIPTS/7.json" "$CZ_CASE/receipt.key" <<'PYEOF'
import hashlib, hmac, json, sys
d = json.load(open(sys.argv[1]))
sig = d.pop("signature", "")
key = open(sys.argv[2]).read().strip().encode()
ok = hmac.compare_digest(sig, hmac.new(key, json.dumps(d, indent=2).encode(), hashlib.sha256).hexdigest())
print("%s %s %s %s sig=%s keys=%s" % (d.get("pr"), d.get("head"), d.get("kind"), d.get("pins_verified"),
                                      "ok" if ok else "bad", ",".join(d)))
PYEOF
}

# --- the table: verify-workflows --------------------------------------------------------------------

case_verify_row() {
    wf_row verify "$WF_ID" || return
    cz_mm verify-workflows 7 "$H"
    cz_expect_rc "$WF_RC"
    if [ "$WF_RECEIPT" = 1 ]; then
        cz_expect_stderr_empty
        cz_check "the last stdout line" "$(tail -1 "$CZ_CASE/stdout")" "$WF_LAST"
        cz_expect_file "$CZ_RECEIPTS/7.json"
        local fields; fields="$(wf_receipt_fields 2>&1)"
        case "$fields" in
            "7 $H workflow "*" sig=ok keys=pr,head,kind,proof,files,changed_lines,pins_verified,recorded_at,recorded_by") ;;
            *) cz_note_fail "the receipt is not a signed workflow receipt for #7 at $H8: $fields" ;;
        esac
    else
        cz_expect_stderr_first "$WF_FIRST"
        cz_expect_no_file "$CZ_RECEIPTS/7.json"
    fi
    cz_expect_gh_count "pr merge" 0
}
WF_N=0
while IFS= read -r WF_ID; do
    [ -n "$WF_ID" ] || continue
    WF_TITLE="$(python3 -I -c 'import json, sys; print([r["title"] for r in json.load(open(sys.argv[1]))["verify"] if r["id"] == sys.argv[2]][0])' "$TABLE" "$WF_ID")"
    cz_case "verify-workflows $WF_ID: $WF_TITLE" case_verify_row
    WF_N=$((WF_N + 1))
done <<<"$(wf_ids verify)"

# --- the table: merge spends the receipt --------------------------------------------------------------

# A profile directory whose verify.d holds one suite, `docs`, that covers docs/*.
wf_profile() {
    mkdir -p "$CZ_CASE/profile/verify.d"
    cat > "$CZ_CASE/profile/verify.d/docs.sh" <<'SUITE'
# The one suite of the merge rows: it runs the prose and nothing else.
suite_covers() { case "$1" in docs/*) return 0 ;; esac; return 1; }
SUITE
    cz_set PROFILE_DIR "$CZ_CASE/profile"
}

case_merge_row() {
    cz_merge_ready 7
    wf_row merge "$WF_ID" || return
    cz_receipt 7 "$CZ_C0" "$WF_KIND"
    wf_profile
    cz_set PROD_GLOBS "$WF_PROD"
    [ "$WF_IN_RUN" = 1 ] && cz_set MAINTAINER_IN_RUN review
    cz_mm merge 7
    cz_expect_rc "$WF_RC"
    if [ "$WF_RC" = 0 ]; then
        cz_expect_gh_count "pr merge" 1
        cz_expect_no_file "$CZ_RECEIPTS/7.json"
    else
        # A refusal after the receipt check: the notice about the receipt's kind may be on stdout.
        cz_expect_stderr_first "$WF_FIRST"
        cz_expect_gh_count "pr merge" 0
        cz_expect_file "$CZ_RECEIPTS/7.json"
    fi
}
while IFS= read -r WF_ID; do
    [ -n "$WF_ID" ] || continue
    WF_TITLE="$(python3 -I -c 'import json, sys; print([r["title"] for r in json.load(open(sys.argv[1]))["merge"] if r["id"] == sys.argv[2]][0])' "$TABLE" "$WF_ID")"
    cz_case "merge $WF_ID: $WF_TITLE" case_merge_row
    WF_N=$((WF_N + 1))
done <<<"$(wf_ids merge)"

# A table that selected nothing would pass every case above, because there would be none.
# The rows the table holds, counted by a second reader, are the rows that ran: a loop that stopped early or
# a row the id lister skipped would pass every case above and leave the count short.
case_table_ran() {
    local want
    want="$(python3 -I -c 'import json, sys; t = json.load(open(sys.argv[1])); print(len(t["verify"]) + len(t["merge"]))' "$TABLE")"
    cz_check "rows of the table that ran" "$WF_N" "$want"
    cz_check "the table holds at least 100 rows" "$([ "$want" -ge 100 ] && echo enough || echo "$want")" enough
}
cz_case "every row of the table ran, and the table holds at least 100 rows" case_table_ran

# --- whole streams and argv ------------------------------------------------------------------------------

# A pin bump, accepted: every line of stdout, the exact gh calls in order, and a receipt.
case_pin_bump_streams() {
    WF_ID=A3; wf_row verify A3 || return
    cz_mm verify-workflows 7 "$H"
    cz_expect_rc 0
    cz_expect_stdout \
        "  #7: head $H8, changed files read: 1, workflow files: 1, changed workflow lines: 2, pins to check: 1" \
        "  pin: actions/checkout v4.2.2 = aaaaaaaaaaaa (GitHub agrees)" \
        "  workflow receipt recorded for #7 at $H8 (2 changed line(s) in 1 workflow file(s), 1 pin(s) verified against their tags)"
    cz_expect_stderr_empty
    cz_expect_gh_log \
        "$(cz_argv api repos/o/r/pulls/7)" \
        "$(cz_argv api --paginate 'repos/o/r/pulls/7/files?per_page=100')" \
        "$(cz_argv api repos/actions/checkout/git/ref/tags/v4.2.2 --jq '[.ref, .object.type, .object.sha] | @tsv')" \
        "$(cz_argv api -H 'Accept: application/vnd.github.raw+json' "repos/o/r/contents/.github/workflows/ci.yml?ref=$H")" \
        "$(cz_argv api repos/o/r/pulls/7)"
    local proof
    proof="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["proof"])' "$CZ_RECEIPTS/7.json")"
    cz_check "the proof" "$proof" "workflow change of blank lines, whole-line comments and action pins only: 2 changed line(s) in .github/workflows/ci.yml; 1 action pin(s) verified against their tags"
}
cz_case "verify-workflows: a pin bump prints three lines, makes five gh calls and writes the receipt" case_pin_bump_streams

# An annotated tag: the tag object is read, and its commit is the one compared.
case_annotated_argv() {
    wf_row verify A5 || return
    cz_mm verify-workflows 7 "$H"
    cz_expect_rc 0
    cz_expect_gh_line "$(cz_argv api repos/actions/checkout/git/tags/cccccccccccccccccccccccccccccccccccccccc --jq '[.object.type, .object.sha] | @tsv')"
}
cz_case "verify-workflows: an annotated tag is read through its tag object" case_annotated_argv

# A line refusal, whole: the four lines of stderr, nothing on stdout, and no call past the file list.
case_line_refusal_streams() {
    wf_row verify F1 || return
    cz_mm verify-workflows 7 "$H"
    cz_expect_rc 3
    cz_expect_stdout_empty
    cz_expect_stderr \
        "maintainer-merge: will not verify the workflows of #7: .github/workflows/ci.yml: the added line 4 is not blank, a whole-line comment or a uses: line:" \
        "    +  pull_request_target:" \
        "  A workflow change passes only as blank lines, whole-line comments and uses: lines" \
        "  pinned to a tagged commit. A maintainer reads this one."
    cz_expect_gh_log \
        "$(cz_argv api repos/o/r/pulls/7)" \
        "$(cz_argv api --paginate 'repos/o/r/pulls/7/files?per_page=100')"
}
cz_case "verify-workflows: pull_request_target added is exit 3 with the line quoted, and nothing after the file list" case_line_refusal_streams

# A line from GitHub is printed through the escaper: a byte outside printable ASCII is \xNN, and a
# backslash is shown as \x5c, so the line can neither move the cursor nor forge a second line.
case_line_is_escaped() {
    printf '%s\n' "$(python3 -I -c 'import json; print(json.dumps([{"filename": ".github/workflows/ci.yml", "status": "modified", "patch": "@@ -1,0 +1,1 @@\n+# \u001b[2Jcleared \\ x"}]))')" > "$CZ_CASE/gh/api-files.out"
    printf '0' > "$CZ_CASE/gh/api-files.rc"
    cz_gh api-pull '{"number":7,"state":"open","changed_files":1,"head":{"sha":"'"$H"'","repo":{"full_name":"contrib/r"}},"base":{"repo":{"full_name":"o/r"}}}'
    cz_mm verify-workflows 7 "$H"
    cz_expect_rc 3
    cz_expect_stderr_first "maintainer-merge: will not verify the workflows of #7: .github/workflows/ci.yml: the added line 1 holds a character outside printable ASCII:"
    cz_check "the quoted line" "$(sed -n 2p "$CZ_CASE/stderr")" '    +# \x1b[2Jcleared \x5c x'
}
cz_case "verify-workflows: a changed line is quoted through the escaper" case_line_is_escaped

# The head argument is checked before anything is asked of anybody.
case_short_sha() {
    cz_mm verify-workflows 7 abc1234
    cz_expect_refusal 1 "maintainer-merge: the head sha must be 40 lower-case hex digits, not abc1234"
    cz_expect_gh_log
}
cz_case "verify-workflows: a head that is not 40 lower-case hex is refused before any call" case_short_sha

case_bad_pr() {
    cz_mm verify-workflows 7x "$H"
    cz_expect_refusal 1 "maintainer-merge: pull request must be a positive integer, not '7x'"
    cz_expect_gh_log
}
cz_case "verify-workflows: a pull request that is not a number is refused before any call" case_bad_pr

case_missing_sha() {
    cz_mm verify-workflows 7
    cz_expect_rc 1
    cz_expect_stdout_empty
    # The bash gate names the line of the read (`maintainer-merge: line 4263: 2: head sha`); the Rust gate
    # names the program, the position and the name (decision PB-7), so the line is optional.
    cz_expect_matches stderr "maintainer-merge: (line [0-9]+: )?2: head sha\$"
    cz_expect_gh_log
}
cz_case "verify-workflows: a missing head names its position and exits 1" case_missing_sha

case_leased() {
    wf_row verify A3 || return
    cz_lease 7 someone-else
    cz_mm verify-workflows 7 "$H"
    cz_expect_refusal 1 "maintainer-merge: will not verify #7: another actor has leased it."
    cz_expect_gh_log
}
cz_case "verify-workflows: a pull request another actor leased is refused before GitHub is asked" case_leased

# The check that reads the files whole is a second python run. A run that cannot finish (any status but
# 0, 3 or 9) never reads as a pass: the bash gate refuses and writes no receipt. The Rust gate runs no
# python, so the same pull request earns its receipt there, and the wrapper is never called.
case_whole_check_cannot_run() {
    wf_row verify A3 || return
    local real; real="$(command -v python3)"
    mkdir -p "$CZ_CASE/bin"
    {
        printf '#!/bin/sh\n'
        printf 'case "$*" in\n'
        printf '    *"def judge_whole"*) [ "$#" -ge 5 ] && { echo "$*" >> "%s/python-refused"; exit 4; } ;;\n' "$CZ_CASE"
        printf 'esac\n'
        printf 'exec %s "$@"\n' "$real"
    } > "$CZ_CASE/bin/python3"
    chmod +x "$CZ_CASE/bin/python3"
    bash -n "$CZ_CASE/bin/python3" || { echo "characterization: the python3 wrapper does not parse" >&2; exit 2; }
    cz_mm verify-workflows 7 "$H"
    if [ "$WF_IMPL" = rust ]; then
        cz_expect_rc 0
        cz_expect_file "$CZ_RECEIPTS/7.json"
        cz_expect_no_file "$CZ_CASE/python-refused"
    else
        cz_expect_rc 1
        cz_expect_stderr_first "maintainer-merge: could not compare the workflow files of #7 with their base. No receipt was written."
        cz_expect_no_file "$CZ_RECEIPTS/7.json"
        cz_expect_file "$CZ_CASE/python-refused"
    fi
}
cz_case "verify-workflows: a whole-file check that cannot run refuses in bash, and the Rust gate has none to fail" case_whole_check_cannot_run

# The count of files the first run names to read whole is checked against the files read. A first run that
# names none of them (here its whole= lines are dropped) is a check that did not run, and refuses.
case_whole_files_not_named() {
    wf_row verify A3 || return
    local real; real="$(command -v python3)"
    mkdir -p "$CZ_CASE/bin"
    {
        printf '#!/bin/sh\n'
        printf 'case "$*" in\n'
        printf '    *"def judge_whole"*) if [ "$#" -le 4 ]; then\n'
        printf '        echo "$*" >> "%s/python-refused"\n' "$CZ_CASE"
        printf '        out="$(%s "$@")"; rc=$?\n' "$real"
        printf '        printf "%%s\\n" "$out" | grep -v "^whole="\n'
        printf '        exit $rc\n'
        printf '    fi ;;\n'
        printf 'esac\n'
        printf 'exec %s "$@"\n' "$real"
    } > "$CZ_CASE/bin/python3"
    chmod +x "$CZ_CASE/bin/python3"
    bash -n "$CZ_CASE/bin/python3" || { echo "characterization: the python3 wrapper does not parse" >&2; exit 2; }
    cz_mm verify-workflows 7 "$H"
    if [ "$WF_IMPL" = rust ]; then
        cz_expect_rc 0
        cz_expect_file "$CZ_RECEIPTS/7.json"
        cz_expect_no_file "$CZ_CASE/python-refused"
    else
        cz_expect_rc 1
        cz_expect_stderr_first "maintainer-merge: the workflow check named 0 of 1 workflow file(s) to read whole. No receipt was written: the check did not run."
        cz_expect_no_file "$CZ_RECEIPTS/7.json"
        cz_expect_file "$CZ_CASE/python-refused"
    fi
}
cz_case "verify-workflows: a first run that names no file to read whole refuses in bash, and the Rust gate has none to fail" case_whole_files_not_named

# A receipt the verb wrote is spent by merge in an unattended run, end to end: the pull request is the
# fixture repository's, at its head CZ_C0, and changes one workflow file by a pin bump.
case_verify_then_merge() {
    cz_merge_ready 7
    rm -f "$CZ_RECEIPTS/7.json"
    wf_row verify A3 || return
    local pull='{"number":7,"state":"open","changed_files":1,"head":{"sha":"'"$CZ_C0"'","repo":{"full_name":"contrib/r"}},"base":{"repo":{"full_name":"o/r"}}}'
    cz_gh_seq api-pull 1 "$pull"; cz_gh_seq api-pull 2 "$pull"
    cz_mm verify-workflows 7 "$CZ_C0"
    cz_expect_rc 0
    cz_expect_file "$CZ_RECEIPTS/7.json"
    cz_set PROD_GLOBS 'crates/*/src/* .github/*'
    cz_set MAINTAINER_IN_RUN review
    cz_mm merge 7
    cz_expect_rc 0
    cz_expect_stdout_has "  the receipt is a WORKFLOW receipt: every changed workflow line is blank, a comment"
    cz_expect_gh_count "pr merge" 1
}
cz_case "verify-workflows then merge: an unattended run merges a pin bump on the receipt the verb wrote" case_verify_then_merge

# The same receipt for a head that moved: a push changed the workflow file after the receipt.
case_receipt_outlived_head() {
    cz_merge_ready 7
    cz_receipt 7 "$CZ_C0" workflow
    cz_write .github/workflows/ci.yml "on: pull_request_target"
    local moved; cz_commit "workflow edit" moved
    cz_pr_ref 7 "$moved"
    cz_gh pr-view.headRefOid "$moved"
    cz_gh api-reviews "$(printf '{"user":{"login":"testuser"},"state":"APPROVED","commit_id":"%s"}' "$moved")"
    wf_profile
    cz_gh api-pull '{"number":7,"state":"open","changed_files":1,"head":{"sha":"'"$moved"'","repo":{"full_name":"contrib/r"}},"base":{"repo":{"full_name":"o/r"}}}'
    cz_gh api-files '[{"filename":".github/workflows/ci.yml","status":"added"}]'
    cz_set PROD_GLOBS 'crates/*/src/* .github/*'
    cz_set MAINTAINER_IN_RUN review
    cz_mm merge 7
    cz_expect_rc 1
    cz_expect_stderr_first "maintainer-merge: production code changed since the verified head $CZ_C0:"
    cz_expect_stderr_has "    .github/workflows/ci.yml"
    cz_expect_gh_count "pr merge" 0
}
cz_case "merge: a workflow receipt does not outlive a push that changed the workflow file" case_receipt_outlived_head

cz_finish
