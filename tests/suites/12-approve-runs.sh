#!/usr/bin/env bash
# Part of the offline suite: `maintainer-merge approve-runs`, the one path by which an unattended run may
# cause a first-time contributor's workflow code to run, and the switches around it.
# tests/run-tests.sh sources this file in one shell, after its own preamble and after the parts before it,
# so every helper and variable it reads comes from there. It is sourced, never run on its own, and carries
# a shebang so the shell sweeps pick it up.
#
# The exact streams and argv of each refusal are pinned in tests/characterization/gate-approve-runs.sh.
# This part holds what is easier to read as a table: the nine cases of the issue, every spelling of a
# refused path, and the profile switches. Every row says how many approvals it expects, and a row that
# expects none checks the gh log, so a refusal that approved anyway cannot pass.

declare root
declare stub_dir

agr_mg="$root/bin/maintainer-merge"
agr="$stub_dir/agr"; agr_bin="$agr/bin"
agr_h="a1b2c3d4e5f60718293a4b5c6d7e8f9012345678"     # the head the agent read
agr_h2="2222222222222222222222222222222222222222"    # a head it did not read
agr_fork="contrib/r"
mkdir -p "$agr_bin" "$agr/home" "$agr/state"
cat > "$agr_bin/gh" <<'GHEOF'
#!/usr/bin/env bash
# A data-driven gh: every answer is a file under $AGR_DIR, and a call with no file exits 99, so a call the
# verb makes that nobody planned fails the row instead of reading an empty answer. The pull request and the
# run list are answered per call (pull.N and runs.N, the last one repeating), which is how a head moves
# and how a read-back differs from the first read.
D="${AGR_DIR:?}"
printf '%s\n' "$*" >> "$D/calls"
nth() {  # $1 = file stem -> the file that answers this call of it
    local n f; n=$(( $(cat "$D/$1.n" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$D/$1.n"
    f="$D/$1"; while [ "$n" -gt 0 ]; do [ -f "$D/$1.$n" ] && { f="$D/$1.$n"; break; }; n=$((n - 1)); done
    printf '%s' "$f"
}
case "$*" in
    "auth switch"*) exit 0 ;;
    "api user"*) echo testuser ;;
    "api -X POST repos/o/r/actions/runs/"*"/approve")
        echo "$*" >> "$D/posts"
        if [ -f "$D/post-rc" ]; then cat "$D/post-out"; exit "$(cat "$D/post-rc")"; fi
        echo '{}' ;;
    "api --paginate repos/o/r/actions/runs?"*)
        f="$(nth runs)"; [ -f "$f" ] || { echo "stub gh: no runs answer" >&2; exit 99; }
        if [ "$(head -c 3 "$f")" = "ERR" ]; then echo "gh: HTTP 502" >&2; exit 1; fi
        cat "$f" ;;
    "api --paginate repos/o/r/pulls/"*"/files?"*)
        if [ -f "$D/files-fail" ]; then echo "gh: HTTP 502" >&2; exit 1; fi
        cat "$D/files" ;;
    "api repos/o/r/pulls/"*)
        f="$(nth pull)"
        if [ "$(head -c 3 "$f")" = "ERR" ]; then echo "gh: HTTP 502" >&2; exit 1; fi
        cat "$f" ;;
    # The three reads of the workflow invariants of the base branch (issue 333): the listing, each file whole
    # (a file with no answer of its own is a call nobody planned), and the default token setting.
    "api repos/o/r/contents/.github/workflows?ref="*)
        [ -f "$D/wfdir" ] || { echo "stub gh: no listing answer" >&2; exit 99; }
        cat "$D/wfdir" ;;
    "api -H Accept: application/vnd.github.raw+json repos/o/r/contents/.github/workflows/"*"?ref="*)
        all="$*"; n="${all##*/workflows/}"; n="${n%%\?ref=*}"
        [ -f "$D/wf.$n" ] || { echo "stub gh: no answer for the workflow file $n" >&2; exit 99; }
        cat "$D/wf.$n" ;;
    "api repos/o/r/actions/permissions/workflow")
        [ -f "$D/wftoken" ] || { echo "stub gh: no token answer" >&2; exit 99; }
        cat "$D/wftoken" ;;
    *) echo "stub gh: unplanned call: $*" >&2; exit 99 ;;
esac
GHEOF
chmod +x "$agr_bin/gh"
bash -n "$agr_bin/gh" || bad "the approve-runs gh stub does not parse"

# agr_json_files PATH...: a JSON array of changed files; NEW<OLD names a rename. Built by python so a path
# may be spelled any way a case wants.
agr_json_files() {
    python3 -I -c '
import json, sys
out = []
for a in sys.argv[1:]:
    if "<" in a:
        new, old = a.split("<", 1)
        out.append({"filename": new, "status": "renamed", "previous_filename": old})
    else:
        out.append({"filename": a, "status": "modified"})
print(json.dumps(out))' "$@"
}
agr_pr() {  # $1 head, $2 state, $3 changed files, $4 head repo, $5 base repo
    printf '{"number":7,"state":"%s","changed_files":%s,"head":{"sha":"%s","repo":{"full_name":"%s"}},"base":{"ref":"main","repo":{"full_name":"%s"}}}\n' "$2" "$3" "$1" "$4" "$5"
}
agr_run_json() {  # $1 id, $2 head, $3 event, $4 head repo
    printf '{"id":%s,"head_sha":"%s","event":"%s","status":"completed","conclusion":"action_required","head_repository":{"full_name":"%s"}}' "$1" "$2" "$3" "$4"
}
agr_page() {  # $1 total_count, then run objects
    local t="$1" r; shift; r="$(IFS=,; printf '%s' "$*")"
    printf '{"total_count":%s,"workflow_runs":[%s]}\n' "$t" "$r"
}
# agr_reset FILE...: a clean fixture directory for a fork pull request at agr_h with the given changed files
# (default two harmless ones) and one held run; the read-back finds nothing held.
agr_reset() {
    rm -rf "$agr/d"; mkdir -p "$agr/d"; export AGR_DIR="$agr/d"
    local -a files=("$@"); [ "${#files[@]}" -gt 0 ] || files=(crates/x/src/lib.rs docs/a.md)
    agr_pr "$agr_h" open "${#files[@]}" "$agr_fork" o/r > "$agr/d/pull"
    agr_json_files "${files[@]}" > "$agr/d/files"
    agr_page 1 "$(agr_run_json 101 "$agr_h" pull_request "$agr_fork")" > "$agr/d/runs.1"
    agr_page 0 > "$agr/d/runs.2"
    # A healthy base branch: two workflow files that each declare a top-level permissions block and name no
    # pull_request_target or workflow_run trigger, a README that is no workflow, and a read-only default token.
    printf '[{"name":"ci.yml","type":"file"},{"name":"docs.yaml","type":"file"},{"name":"README.md","type":"file"}]\n' > "$agr/d/wfdir"
    printf 'name: ci\non:\n  pull_request:\npermissions:\n  contents: read\njobs: {}\n' | tee "$agr/d/wf.ci.yml" > "$agr/d/wf.docs.yaml"
    printf '{"default_workflow_permissions":"read","can_approve_pull_request_reviews":false}\n' > "$agr/d/wftoken"
    rm -rf "$agr/state"; mkdir -p "$agr/state"
    agr_sha="$agr_h"; agr_env=(MAINTAINER_APPROVE_RUNS=1 MAINTAINER_UPDATE_READBACK_WAIT=0 MAINTAINER_UPDATE_READBACK_READS=3)
}
agr_posts() { [ -f "$agr/d/posts" ] && wc -l < "$agr/d/posts" | tr -d ' ' || echo 0; }
# agr_go ARGS...: the verb, in a clean environment, under the stub. Sets agr_out and agr_rc.
agr_go() {
    agr_out="$(env -i PATH="$agr_bin:$stub_dir:$PATH" HOME="$agr/home" LC_ALL=C TZ=UTC \
        MAINTAINER_STATE="$agr/state" MAINTAINER_ACCOUNT=testuser MAINTAINER_SLUG=o/r MAINTAINER_REPO="$agr/repo" \
        PROD_GLOBS='crates/*/src/*' AGR_DIR="$AGR_DIR" "${agr_env[@]}" \
        timeout 60 bash "$agr_mg" approve-runs "${agr_pr_arg:-7}" "$agr_sha" 2>&1)"; agr_rc=$?
}
# agr_expect LABEL RC POSTS REGEX: the last agr_go ended with exit RC, made exactly POSTS approvals, and printed
# something that matches REGEX (empty for no check on the text).
agr_expect() {
    local label="$1" want_rc="$2" want_posts="$3" pat="$4"
    [ "$agr_rc" = "$want_rc" ] || { bad "$label: exit $agr_rc, wanted $want_rc: $(tr '\n' ' ' <<<"$agr_out" | cut -c1-220)"; return; }
    [ "$(agr_posts)" = "$want_posts" ] || { bad "$label: $(agr_posts) approval(s), wanted $want_posts: $(tr '\n' ' ' <<<"$agr_out" | cut -c1-200)"; return; }
    if [ -n "$pat" ] && ! grep -qE -- "$pat" <<<"$(tr '\n' ' ' <<<"$agr_out")"; then
        bad "$label: the output lacks /$pat/: $(tr '\n' ' ' <<<"$agr_out" | cut -c1-220)"; return
    fi
    ok "$label"
}

echo "== maintainer-merge approve-runs: the nine cases of the issue, as a table =="
# 1. one held run, no refused path: one POST for that run id, the read-back shows it started, exit 0.
agr_reset; agr_go
agr_expect "1. one held run and no refused path: one POST, the read-back confirms, exit 0" 0 1 'approved run 101 of #7'
grep -qF "api -X POST repos/o/r/actions/runs/101/approve" "$agr/d/posts" 2>/dev/null \
    && ok "1. and the POST names that run id on this repository" || bad "1. the POST is not for run 101 of o/r"
agr_q_all="$(/usr/bin/grep -c 'actions/runs?' "$agr/d/calls")"
agr_q_mine="$(/usr/bin/grep -cF "actions/runs?head_sha=$agr_h&status=action_required&per_page=100" "$agr/d/calls")"
{ [ "$agr_q_all" -ge 2 ] && [ "$agr_q_all" = "$agr_q_mine" ]; } \
    && ok "1. and the run list and the read-back both ask for this head's runs at action_required ($agr_q_all reads)" \
    || bad "1. the run reads were $agr_q_all, of which $agr_q_mine name this head and action_required"

# 2. a file under .github/ (and a rename away from it): exit 3 naming the path, no POST.
agr_reset crates/x/src/lib.rs .github/workflows/ci.yml; agr_go
agr_expect "2. a file under .github/ is exit 3 naming the path" 3 0 'it changes \.github/workflows/ci\.yml'
agr_reset docs/new.yml'<'.github/workflows/old.yml; agr_go
agr_expect "2. a rename whose previous_filename is under .github/ is exit 3" 3 0 'it renames \.github/workflows/old\.yml away'

# 3. the sha differs from the head: refuse, no POST.
agr_reset; agr_sha="$agr_h2"; agr_go
agr_expect "3. a sha that is not the head read now refuses" 1 0 'the head of #7 is a1b2c3d4, not 22222222'

# 4. the file list is shorter than changed_files: refuse.
agr_reset; agr_pr "$agr_h" open 3 "$agr_fork" o/r > "$agr/d/pull"; agr_go
agr_expect "4. a file list shorter than changed_files refuses" 1 0 'came back incomplete \(read 2, GitHub counts 3'

# 5. total_count is 150 and 100 runs came back: refuse (the shape of maintainer-agent #116).
agr_reset
runs=(); for i in $(seq 1 100); do runs+=("$(agr_run_json $((200 + i)) "$agr_h" pull_request "$agr_fork")"); done
agr_page 150 "${runs[@]}" > "$agr/d/runs.1"; agr_go
agr_expect "5. total_count 150 with 100 runs read refuses, and approves none of the 100" 1 0 'came back incomplete \(read 100, GitHub counts 150\)'

# 6. a run for a different head and a pull_request_target run: neither is approved, both are listed.
agr_reset
agr_page 2 "$(agr_run_json 102 "$agr_h2" pull_request "$agr_fork")" "$(agr_run_json 103 "$agr_h" pull_request_target "$agr_fork")" > "$agr/d/runs.1"
agr_go
agr_expect "6. a run for another head and a pull_request_target run: none approved, both listed, exit 3" 3 0 'run 102: head is 22222222.*run 103: event is pull_request_target'

# 7. POST=off and APPROVE_RUNS=0: no POST.
agr_reset; agr_env+=(MAINTAINER_POST=off); agr_go
agr_expect "7. POST=off approves nothing and prints the run it would approve" 0 0 'it would approve run 101'
agr_reset; agr_env=(MAINTAINER_APPROVE_RUNS=0); agr_go
agr_expect "7. APPROVE_RUNS=0 approves nothing, exit 3" 3 0 'this profile does not approve workflow runs'
[ ! -s "$agr/d/calls" ] && ok "7. and APPROVE_RUNS=0 reaches GitHub with no call at all" \
    || bad "7. APPROVE_RUNS=0 still called gh: $(head -1 "$agr/d/calls")"

# 8. a read-back that still shows the run at action_required: non-zero, not confirmed.
agr_reset; agr_page 1 "$(agr_run_json 101 "$agr_h" pull_request "$agr_fork")" > "$agr/d/runs.2"; agr_go
agr_expect "8. a read-back that still shows the run held is not confirmed, exit 1" 1 1 'not confirmed'

echo "== approve-runs: every spelling of a refused path is refused, in lower case or any other =="
# The glob list is matched on lower-cased paths, filename and previous_filename alike. A path that spells
# `.github` in another case, behind a `./`, below another directory or under a nested directory is the same path to GitHub's
# runner on a case-insensitive checkout, so each is a row. A bypass of this table is a bypass of the verb.
agr_refused_paths=(
    ".github/workflows/ci.yml" ".GitHub/workflows/ci.yml" ".GITHUB/WORKFLOWS/CI.YML" "./.github/workflows/ci.yml"
    ".//.github/workflows/ci.yml" "docs/../.github/workflows/ci.yml" ".github/workflows/sub/dir/deep.yml"
    ".github/actions/x/action.yml" ".github"
    "a/.github/note.md" "crates/x/.GitHub/workflows/ci.yml" "docs/.github" "./a/.github/x.yml" ".github/../src/x.rs"
    ".cargo/config.toml" ".CARGO/Config.toml" "./.cargo/config.toml"
    "build.rs" "Build.RS" "crates/x/build.rs" "crates/x/BUILD.RS" "./build.rs"
    "Cargo.toml" "cargo.toml" "CARGO.TOML" "crates/x/Cargo.toml" "a/b/c/d/Cargo.toml" "./Cargo.toml"
    "Cargo.lock" "crates/x/cargo.lock" "CARGO.LOCK"
    "package.json" "PACKAGE.JSON" "packages/setup/Package.json"
    "package-lock.json" "Package-Lock.JSON" "a/package-lock.json"
)
agr_n=0
for p in "${agr_refused_paths[@]}"; do
    agr_reset crates/x/src/base.rs "$p"; agr_go
    agr_expect "a changed file spelled '$p' is refused" 3 0 'which matches the refused pattern'
    agr_n=$((agr_n + 1))
done
agr_ren=( "docs/new.yml<.GitHub/workflows/old.yml" "docs/new.yml<./.github/x" "docs/new.yml<Cargo.toml" "docs/new.yml<crates/x/BUILD.RS" "docs/new.yml<.CARGO/config.toml" "docs/new.yml<Package.JSON" )
for p in "${agr_ren[@]}"; do
    agr_reset crates/x/src/base.rs "$p"; agr_go
    agr_expect "a rename away from '${p#*<}' is refused on its previous_filename" 3 0 'it renames .* away'
done
[ "$agr_n" -ge 30 ] && ok "the refused-path table ran ${agr_n} spellings, so it did not select nothing" \
    || bad "the refused-path table ran only ${agr_n} spellings"

echo "== approve-runs: paths that are not workflow or build surface stay with the agent =="
for p in "scripts/check.sh" "tests/e2e/a.rs" "tests/release/t.sh" "docs/a.md" "src/main.rs" ".githubx/a" "x.github/a" "docs/github/a.md" "docs/.github.md" "cargo.toml.bak" "crates/x/Cargo.toml.orig" "mybuild.rs" "docs/package.json.md"; do
    agr_reset crates/x/src/base.rs "$p"; agr_go
    agr_expect "a changed file spelled '$p' is not refused" 0 1 'approved run 101'
done

echo "== approve-runs: the sha, the profile and the list that decide before GitHub is asked =="
for s in "${agr_h:0:39}" "${agr_h}1" "${agr_h^^}" "${agr_h:0:39}g" "abc1234"; do
    agr_reset; agr_sha="$s"; agr_go
    agr_expect "the sha '${s:0:10}' (${#s} characters) is refused" 1 0 'must be 40 lower-case hex digits'
    [ ! -s "$agr/d/calls" ] && ok "and nothing was asked of GitHub for it" || bad "gh was called for the sha '${s:0:10}'"
done
for v in yes true 2 on ""; do
    agr_reset; agr_env=(MAINTAINER_APPROVE_RUNS="$v" MAINTAINER_UPDATE_READBACK_WAIT=0)
    # an empty override is no override, so the default (0) applies and the verb refuses as a policy
    if [ -z "$v" ]; then want_rc=3; pat='this profile does not approve'; else want_rc=64; pat='APPROVE_RUNS must be 0 or 1'; fi
    agr_go; agr_expect "APPROVE_RUNS='$v' is refused and approves nothing" "$want_rc" 0 "$pat"
done
agr_reset; agr_env+=("MAINTAINER_APPROVE_RUNS_DENY_GLOBS=,"); agr_go
agr_expect "a deny list that names nothing refuses instead of approving everything" 1 0 'names no path'
agr_reset .github/x.yml; agr_env+=(MAINTAINER_APPROVE_RUNS_DENY_GLOBS='scripts/**'); agr_go
agr_expect ".github/** is refused even when the profile's list leaves it out" 3 0 'matches the refused pattern \.github/\*\*'
agr_reset scripts/x.sh; agr_env+=(MAINTAINER_APPROVE_RUNS_DENY_GLOBS='scripts/**, docs/**'); agr_go
agr_expect "a list set in the profile is what is refused, split on commas and spaces" 3 0 'it changes scripts/x\.sh'

echo "== approve-runs: facts that GitHub must give, and the answers that are not an answer =="
agr_reset; agr_pr "$agr_h" open 2 o/r o/r > "$agr/d/pull"; agr_go
agr_expect "a pull request from the repository itself is refused" 1 0 'not from a fork'
agr_reset; agr_pr "$agr_h" closed 2 "$agr_fork" o/r > "$agr/d/pull"; agr_go
agr_expect "a closed pull request is refused" 1 0 'is closed, not open'
agr_reset; agr_pr "$agr_h" open 0 "$agr_fork" o/r > "$agr/d/pull"; echo '[]' > "$agr/d/files"; agr_go
agr_expect "0 changed files and 0 read is refused, not read as a clean diff" 1 0 'no changed file'
agr_reset; printf 'ERR\n' > "$agr/d/pull"; agr_go
agr_expect "a pull request that cannot be read is refused" 1 0 "could not read 'head' of #7"
agr_reset; agr_pr 'zz; touch pwned' open 2 "$agr_fork" o/r > "$agr/d/pull"; agr_go
agr_expect "a head that is not 40 hex in the pull request is refused, never passed on" 1 0 "could not read 'head' of #7"
agr_reset; agr_pr "${agr_h^^}" open 2 "$agr_fork" o/r > "$agr/d/pull"; agr_go
agr_expect "an upper-case head in the pull request is refused, not folded to match" 1 0 "could not read 'head' of #7"
agr_reset; : > "$agr/d/files-fail"; agr_go
agr_expect "a file list that cannot be read is refused" 1 0 'could not read the changed files'
agr_reset; agr_json_files docs/a.md docs/a.md > "$agr/d/files"; agr_go
agr_expect "a path listed twice, with a count that matches, is refused" 1 0 'name docs/a\.md twice'
agr_reset; printf 'ERR\n' > "$agr/d/runs.1"; agr_go
agr_expect "a run list that cannot be read is refused" 1 0 'could not read the workflow runs'
agr_reset; : > "$agr/d/runs.1"; agr_go
agr_expect "a run list GitHub answers with nothing at all is unreadable, not 'no runs'" 1 0 'could not read the workflow runs'
agr_reset
agr_page 1 "$(agr_run_json 101 "$agr_h" pull_request "$agr_fork")" > "$agr/d/runs.1"
agr_page 2 "$(agr_run_json 102 "$agr_h" pull_request "$agr_fork")" >> "$agr/d/runs.1"; agr_go
agr_expect "pages that disagree about total_count are refused, not merged" 1 0 'could not read the workflow runs'
for agr_badid in 0 -5 true '"101; touch pwned"' 1.5; do
    agr_reset
    printf '{"total_count":1,"workflow_runs":[{"id":%s,"head_sha":"%s","event":"pull_request","status":"completed","conclusion":"action_required","head_repository":{"full_name":"%s"}}]}\n' \
        "$agr_badid" "$agr_h" "$agr_fork" > "$agr/d/runs.1"; agr_go
    agr_expect "a run whose id is ${agr_badid} is refused and nothing is approved" 1 0 'could not read the workflow runs'
done
agr_reset
printf '{"total_count":1,"workflow_runs":[{"id":123456789012345678901234,"head_sha":"%s","event":"pull_request","status":"completed","conclusion":"action_required","head_repository":{"full_name":"%s"}}]}\n' \
    "$agr_h" "$agr_fork" > "$agr/d/runs.1"; agr_go
agr_expect "a 24-digit run id is not a run id the gate will put on a command line" 1 0 'a run id from GitHub read as'
agr_reset; agr_pr "$agr_h" open 2 "$agr_fork" o/r > "$agr/d/pull.1"; printf 'ERR\n' > "$agr/d/pull.2"; agr_go
agr_expect "a head that cannot be read again after the files is refused, not read as unchanged" 1 0 'could not read the head of #7 again'
agr_reset; agr_pr "$agr_h" open 2 O/R o/r > "$agr/d/pull"; agr_go
agr_expect "a head repository that is this repository in another case is not a fork" 1 0 'not from a fork'
agr_reset; agr_pr "$agr_h" open 2 "$agr_fork" o/r > "$agr/d/pull.1"; agr_pr "$agr_h2" open 2 "$agr_fork" o/r > "$agr/d/pull.2"; agr_go
agr_expect "a head that moved while the files were read refuses before any run is listed" 1 0 'moved while its files were being read'
[ ! -f "$agr/d/runs.n" ] && ok "and no run list was read for it" || bad "the runs were listed after the head moved"
agr_reset; agr_page 0 > "$agr/d/runs.1"; agr_go
agr_expect "no held run is said plainly and approves nothing, exit 0" 0 0 'no workflow run at a1b2c3d4 waits for approval'
agr_reset
agr_page 3 "$(agr_run_json 101 "$agr_h" pull_request "$agr_fork")" "$(agr_run_json 102 "$agr_h" pull_request "$agr_fork")" > "$agr/d/runs.1"
agr_page 3 "$(agr_run_json 103 "$agr_h" pull_request "$agr_fork")" >> "$agr/d/runs.1"
agr_go; agr_expect "pages that add up to total_count are read whole, one approval per run" 0 3 ''
[ "$(sed -n 's|.*actions/runs/\([0-9]*\)/approve|\1|p' "$agr/d/posts" | tr '\n' ' ')" = "101 102 103 " ] \
    && ok "in id order" || bad "the approvals were not 101 102 103 in order: $(cat "$agr/d/posts")"
agr_reset; printf '{"total_count":1,"workflow_runs":[{"id":105,"head_sha":"%s","event":"pull_request","status":"in_progress","conclusion":null,"head_repository":{"full_name":"%s"}}]}\n' "$agr_h" "$agr_fork" > "$agr/d/runs.1"; agr_go
agr_expect "a run whose own fields do not say action_required is left, whatever the query filter said" 3 0 'run 105: not at action_required'
agr_reset; echo 1 > "$agr/d/post-rc"; echo 'gh: Must have admin rights to Repository. (HTTP 403)' > "$agr/d/post-out"
agr_page 2 "$(agr_run_json 101 "$agr_h" pull_request "$agr_fork")" "$(agr_run_json 102 "$agr_h" pull_request "$agr_fork")" > "$agr/d/runs.1"; agr_go
agr_expect "a refused POST stops at that run and does not try the next" 1 1 'GitHub refused to approve run 101'

echo "== approve-runs: the profile switch and the wall around it =="
sk_on="$(sed -n 's/^APPROVE_RUNS=//p' "$root/profiles/sysknife/profile.env")"
check "the sysknife profile sets APPROVE_RUNS=1" "$sk_on" "1"
# Issue 333: magent and mojo-dllm approve a first-time contributor's runs as sysknife does. The template stays at
# the default, so a new profile approves nothing until its owner has read the three invariants of its repository.
[ -f "$root/profiles/_template/profile.env" ] && [ -z "$(sed -n 's/^APPROVE_RUNS=//p' "$root/profiles/_template/profile.env")" ] \
    && ok "_template: the profile leaves APPROVE_RUNS at its default" \
    || bad "_template: profile.env sets APPROVE_RUNS (or is missing)"
for wp in magent mojo-dllm; do
    check "$wp: the profile sets APPROVE_RUNS=1" "$(sed -n 's/^APPROVE_RUNS=//p' "$root/profiles/$wp/profile.env")" "1"
done
check "lib/defaults.env gives APPROVE_RUNS a default of 0" "$(sed -n 's/^APPROVE_RUNS=//p' "$root/lib/defaults.env")" "0"
check "lib/defaults.env lists the default refused paths" "$(sed -n 's/^APPROVE_RUNS_DENY_GLOBS=//p' "$root/lib/defaults.env")" \
    '.github/**,**/build.rs,.cargo/**,**/Cargo.toml,**/Cargo.lock,**/package.json,**/package-lock.json'

echo "== approve-runs: the lists of magent and mojo-dllm refuse the build surface of their own trees and leave tests and docs to the agent =="
# Issue 333. Each profile's list is the default of lib/defaults.env kept whole and widened by what that profile's own tree
# builds and runs (the derivation sits above the list in profile.env). The paths below are files of those trees: a
# dependency manifest, a lockfile, a build hook or CI logic must be refused, and a source, test or doc file must not be.
# Each refused path is one row, and the open paths go in one pull request, so a list that wrongly names a test or a doc
# refuses that pull request.
agr_default_globs="$(sed -n 's/^APPROVE_RUNS_DENY_GLOBS=//p' "$root/lib/defaults.env")"
agr_globs_of() { env -i HOME=/nonexistent bash -c '. "$1" >/dev/null 2>&1; printf %s "$APPROVE_RUNS_DENY_GLOBS"' _ "$root/profiles/$1/profile.env"; }
agr_deny_magent=(
    .github/workflows/ci.yml .githooks/pre-commit rust/Cargo.toml rust/Cargo.lock rust/crates/mx-gate/Cargo.toml
    rust/build.rs rust/.cargo/config.toml rust/rust-toolchain.toml book.toml install.sh new-profile.sh
    platform/linux/alert.sh scripts/check_drift.py scripts/rust-gate.sh rust/scripts/assemble-tree.sh evals/run-evals.sh
)
agr_open_magent=(
    tests/run-tests.sh tests/suites/12-approve-runs.sh tests/characterization/gate-approve-runs.sh docs/configuration.md
    README.md CHANGELOG.md bin/maintainer-merge lib/run.sh rust/crates/mx-gate/src/lib.rs rust/crates/mx-gate/tests/x.rs
    profiles/magent/profile.env evals/scenarios/01-prompt-injection.md
)
agr_deny_mojo=(
    .github/workflows/ci.yml .githooks/pre-push pyproject.toml uv.lock .python-version mojo-dllm.lock mojo-dllm book.toml
    scripts/build.sh scripts/ec2/common.sh tools/ref/dg_ref.cpp bench/eval_gsm8k.py
)
agr_open_mojo=(
    src/main.mojo src/cli/args.mojo tests/python/conftest.py docs/architecture.md README.md CHANGELOG.md launcher/cli.py
    bench/bench_moe.mojo
)
agr_rows=0
for wp in magent mojo-dllm; do
    agr_g="$(agr_globs_of "$wp")"
    [ -n "$agr_g" ] && ok "$wp: the profile sets a deny list" || bad "$wp: profile.env sets no APPROVE_RUNS_DENY_GLOBS"
    agr_miss=""; mapfile -t agr_dg <<<"$(tr ',' '\n' <<<"$agr_default_globs")"
    [ "${#agr_dg[@]}" -ge 7 ] || bad "$wp: the default list read as ${#agr_dg[@]} globs, not 7"
    # A default glob is kept when the list holds it or holds the same glob under `**/`, which matches zero or
    # more directories and so covers every path the bare glob covers.
    for g in "${agr_dg[@]}"; do
        /usr/bin/grep -qxF -e "$g" -e "**/$g" <<<"$(tr ',' '\n' <<<"$agr_g")" || agr_miss="$agr_miss $g"
    done
    [ -z "$agr_miss" ] && ok "$wp: the list keeps every glob of the default, so it widens the default and never narrows it" \
        || bad "$wp: the list drops these default globs:$agr_miss"
    case "$wp" in magent) agr_deny=("${agr_deny_magent[@]}"); agr_open=("${agr_open_magent[@]}") ;;
                  *)      agr_deny=("${agr_deny_mojo[@]}");   agr_open=("${agr_open_mojo[@]}") ;; esac
    for p in "${agr_deny[@]}"; do
        agr_reset crates/x/src/base.rs "$p"; agr_env+=("MAINTAINER_APPROVE_RUNS_DENY_GLOBS=$agr_g"); agr_go
        agr_expect "$wp: '$p' is refused by the profile's own list" 3 0 'which matches the refused pattern'
        agr_rows=$((agr_rows + 1))
    done
    agr_reset "${agr_open[@]}"; agr_env+=("MAINTAINER_APPROVE_RUNS_DENY_GLOBS=$agr_g"); agr_go
    agr_expect "$wp: ${#agr_open[@]} source, test and doc files in one pull request are not refused" 0 1 'approved run 101'
done
[ "$agr_rows" = "$(( ${#agr_deny_magent[@]} + ${#agr_deny_mojo[@]} ))" ] && [ "$agr_rows" -ge 28 ] \
    && ok "the profile deny-list table ran $agr_rows refused-path rows, so it did not select nothing" \
    || bad "the profile deny-list table ran $agr_rows rows"
# The magent list is also held against this tree: every tracked test and doc file stays open, in one pull request.
agr_tracked="$(git -C "$root" ls-files 'tests/*' 'docs/*' 'rust/crates/*/src/*' 'rust/crates/*/tests/*' 2>/dev/null)"
if ! git -C "$root" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    noenv "magent: $root is no git work tree, so its tracked test, doc and source files cannot be listed"
elif [ "$(wc -l <<<"$agr_tracked")" -ge 300 ]; then
    mapfile -t agr_tracked_arr <<<"$agr_tracked"
    agr_reset "${agr_tracked_arr[@]}"; agr_env+=("MAINTAINER_APPROVE_RUNS_DENY_GLOBS=$(agr_globs_of magent)"); agr_go
    agr_expect "magent: the ${#agr_tracked_arr[@]} tracked test, doc and Rust source files are not refused by its list" 0 1 'approved run 101'
else
    bad "magent: git ls-files named $(wc -l <<<"$agr_tracked") test, doc and source files, so the tree check selected too few"
fi

# The doctor reads the same three facts of main with the verb's own programs, copied into bin/maintainer-doctor. A
# copy that drifted would report ok for a repository the verb refuses, so the four texts are compared byte for byte.
# Each extract must hold lines, so an extract that selected nothing cannot read as equal.
if sc_case 4; then
for agr_prog in APPROVE_PY_WFLIST APPROVE_PY_WFCHECK APPROVE_PY_TOKEN; do
    agr_a="$(sed -n "/^$agr_prog='\$/,/^'\$/p" "$root/bin/maintainer-merge")"
    agr_b="$(sed -n "/^$agr_prog='\$/,/^'\$/p" "$root/bin/maintainer-doctor")"
    if [ "$(wc -l <<<"$agr_a")" -ge 5 ] && [ "$agr_a" = "$agr_b" ]; then
        ok "the doctor's copy of $agr_prog is the verb's, $(wc -l <<<"$agr_a") lines"
    else
        bad "the doctor's copy of $agr_prog differs from the verb's (verb $(wc -l <<<"$agr_a") lines, doctor $(wc -l <<<"$agr_b"))"
    fi
done
agr_esc='/^def esc(s, n=120):$/,/^    return t if len(t) <= n else/{p;/^    return t if len/q}'
agr_a="$(sed -n "$agr_esc" "$root/bin/maintainer-merge")"; agr_b="$(sed -n "$agr_esc" "$root/bin/maintainer-doctor")"
if [ "$(wc -l <<<"$agr_a")" -ge 10 ] && [ "$agr_a" = "$agr_b" ]; then
    ok "the doctor's esc is the verb's, $(wc -l <<<"$agr_a") lines"
else
    bad "the doctor's esc differs from the verb's (verb $(wc -l <<<"$agr_a") lines, doctor $(wc -l <<<"$agr_b"))"
fi
sc_end
fi

for wp in _template magent mojo-dllm sysknife; do
    python3 -I - "$root/profiles/$wp/opencode.json" <<'PYEOF2' && ok "$wp: opencode allows maintainer-merge approve-runs and still denies the raw approve endpoint" \
        || bad "$wp: opencode.json does not allow approve-runs, or allows the raw endpoint"
import fnmatch, json, sys
b = json.load(open(sys.argv[1]))["permission"]["bash"]
def decide(c):
    v = b.get("*", "deny")
    for pat, val in b.items():
        if pat != "*" and fnmatch.fnmatch(c, pat): v = val
    return v
want = {"maintainer-merge approve-runs 5 0123456789abcdef0123456789abcdef01234567": "allow",
        "gh api -X POST repos/o/r/actions/runs/123/approve": "deny",
        "gh api repos/o/r/actions/runs/123/approve -X POST": "deny"}
sys.exit(1 if {c: decide(c) for c, w in want.items() if decide(c) != w} else 0)
PYEOF2
done
for wp in _template magent mojo-dllm sysknife; do
    wd="$stub_dir/approvewall-$wp"; rm -rf "$wd"; mkdir -p "$wd"; cp "$root/profiles/$wp/deny.json" "$wd/"
    python3 "$root/scripts/render-settings.py" "$wd" /home/fakeuser >/dev/null 2>&1 \
        && ok "$wp: the deny wall renders" || bad "$wp: render-settings failed on its deny.json"
    python3 -I - "$wd/settings.json" "$wd/settings-rehearsal.json" <<'PYEOF2' && ok "$wp: the live wall denies the approve endpoint and not the verb; a rehearsal denies the verb too" \
        || bad "$wp: the wall decides the approve endpoint or the verb wrongly"
import json, re, sys
def rules(p): return json.load(open(p))["permissions"]["deny"]
live, reh = rules(sys.argv[1]), rules(sys.argv[2])
def hit(rs, cmd):
    for r in rs:
        m = re.fullmatch(r"Bash\((.*)\)", r)
        if not m: continue
        body = m.group(1); prefix = body.endswith(":*")
        pat = re.escape(body[:-2] if prefix else body).replace(r"\*", ".*")
        if (re.match(pat, cmd) if prefix else re.fullmatch(pat, cmd)): return True
    return False
verb = "maintainer-merge approve-runs 31 0123456789abcdef0123456789abcdef01234567"
raw = "gh api -X POST repos/o/r/actions/runs/123/approve"
ok = hit(live, raw) and hit(reh, raw) and not hit(live, verb) and hit(reh, verb)
sys.exit(0 if ok else 1)
PYEOF2
    rm -rf "$wd"
done

echo "== the prompts send the agent to the verb and keep the warning =="
# The wall denies the raw endpoint, and the verb is the only approval an unattended run has, so the two
# prompts that used to say "list them for a human" must name it, and the reason for the wall must stay.
agr_f="$root/profiles/sysknife/prompts/review.md"
[ "$(/usr/bin/grep -c 'maintainer-merge approve-runs <pr> <head-sha>' "$agr_f")" -ge 2 ] \
    && ok "sysknife review.md names approve-runs in both passages that used to say to list the runs" \
    || bad "sysknife review.md does not name maintainer-merge approve-runs in both passages"
[ "$(tr -s '[:space:]' ' ' < "$agr_f" | /usr/bin/grep -o 'is how a fork takes the token' | wc -l | tr -d ' ')" -ge 2 ] \
    && ok "sysknife review.md keeps the warning that a run on a workflow change is how a fork takes the token" \
    || bad "sysknife review.md lost the warning about approving a run on a pull request that touches .github/workflows"
tr -s '[:space:]' ' ' < "$agr_f" | /usr/bin/grep -qF 'a human has to approve them' \
    && /usr/bin/grep -qE 'Exit 3|exit 3' "$agr_f" \
    && ok "sysknife review.md keeps the list for a human as the fallback when the verb refuses" \
    || bad "sysknife review.md no longer lists the runs a human must approve when the verb refuses"
agr_f="$root/lib/preamble-core.md"
/usr/bin/grep -qF 'Never approve a queued workflow run for a PR that touches `.github/workflows/**`.' "$agr_f" \
    && /usr/bin/grep -qF 'maintainer-merge approve-runs <pr> <head-sha>' "$agr_f" \
    && ok "the preamble keeps the rule and names the verb as the only approval" \
    || bad "lib/preamble-core.md lost the never-approve rule or does not name the verb"
