#!/usr/bin/env bash
# Part of the offline suite: issue claims, offers, settle, release and the claim gate.
# tests/run-tests.sh sources this file in one shell, after its own preamble and after
# the parts before it, so every helper and variable it reads comes from there. It is
# sourced, never run on its own, and carries a shebang so the shell sweeps pick it up.

# The parts share one shell. These names are set by the driver or by an earlier part;
# declare only tells the linter they are read here, and assigns and changes nothing.
declare gate_settings
declare mg
declare ofd
declare root
declare stub_dir

echo "== somebody who claimed an issue themselves is holding it =="
# The person side of the #371 bug. `offers` derived "who holds something" from
# maintainer @mentions alone, so a contributor who wrote "I'll take this",
# received the claim label and the assignment, and opened a pull request, never
# appeared in the table at all. The table's own footer says an absent person is
# an eligible one, so the tool positively recommended double-booking the person
# it had just correctly refused to double-book on the issue side.
#
# Measured on sysknife 2026-09-09: @sonalisrisivani held #371 by assignment and
# by open PR #379, and `maintainer offers` printed seventeen people, none of
# them her.
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'pr list'*'--state merged'*) echo '[{"author":{"login":"carla"}},{"author":{"login":"carla"}},{"author":{"login":"veteran"}},{"author":{"login":"veteran"}},{"author":{"login":"owner"}},{"author":{"login":"app/dependabot"}}]';;
  *'pr list'*) echo '[{"number":88,"author":{"login":"carla"},"title":"fix","body":"Closes #40"}]';;
  *'issue list'*) echo '[{"number":40,"labels":[{"name":"claimed"}],"assignees":[{"login":"carla"}]},{"number":43,"labels":[],"assignees":[{"login":"selfclaim"}]},{"number":44,"labels":[],"assignees":[]}]';;
  *issues/40/comments*) printf '%s\n' '{"u":"carla","b":"I will take this one"}';;
  *issues/43/comments*) printf '%s\n' '{"u":"selfclaim","b":"mine"}';;
  *issues/44/comments*) :;;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$ofd" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=of \
      python3 "$root/bin/maintainer" offers 2>&1)
grep -qE '^carla ' <<<"$out" \
    && ok "a contributor holding an issue by their own pull request is listed as holding it" \
    || bad "somebody with an open PR against an issue reads as eligible: $(printf '%s' "$out" | tr '\n' ' ' | cut -c1-100)"
grep -qE '^carla .*#40' <<<"$out" \
    && ok "and the table names the issue they are on" \
    || bad "carla is listed with no issue against her name"
grep -qE '^selfclaim ' <<<"$out" \
    && ok "an assignee with no maintainer mention is holding it too" \
    || bad "a self-claimed assignment leaves the person invisible"
grep -qE 'free to offer:[^\n]*#43' <<<"$out" \
    && bad "an assigned issue was offered to somebody else" \
    || ok "an assigned issue is not free"
grep -qE 'free to offer:[^\n]*#44' <<<"$out" \
    && ok "an issue nobody holds is still free" \
    || bad "the free pool collapsed once assignees were counted"

echo "== the table names who IS eligible, not only who is not =="
# Absence is not an answer a reader can act on. On 2026-09-09 this table listed
# seventeen blocked people and was read, by me, as "zero eligible contributors",
# and that went to the user as a finding. @Georgefifth had five merged pull
# requests, the most recent merged the previous day, and held nothing at all. He
# was eligible and warm, and the only evidence of it was a name that was not
# printed.
grep -qE '^(eligible|[0-9]+ (person|people) (are|is) free)' <<<"$out" \
    && ok "offers names the people who can take one" \
    || bad "the tool still asks the reader to notice an absence"
grep -qE 'veteran' <<<"$out" \
    && ok "a past contributor holding nothing is named" \
    || bad "veteran has two merged PRs and holds nothing, and is not named"
grep -qE '^owner |eligible.*owner' <<<"$out" \
    && bad "the maintainer's own account is offered work" \
    || ok "the maintainer is not in their own eligible list"
grep -qE 'dependabot' <<<"$out" \
    && bad "a bot is listed as an eligible contributor" \
    || ok "bots are not people"

echo "== an unreadable merged listing refuses rather than reporting nobody =="
# MISTAKES rule 6. "I could not ask" and "nobody is eligible" are the same empty
# list, and the second is the one that reads as permission to stop looking.
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'pr list'*'--state merged'*) echo 'gh: rate limited' >&2; exit 1;;
  *'pr list'*) echo '[]';;
  *'issue list'*) echo '[{"number":50,"labels":[],"assignees":[]}]';;
  *issues/50/comments*) :;;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$ofd" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=of \
      python3 "$root/bin/maintainer" offers 2>&1)
grep -qiE 'could not read the merged' <<<"$out" \
    && ok "an unreadable merged listing says so instead of printing an empty roster" \
    || bad "a rate limit reads as nobody having ever contributed"

echo "== an assignment to somebody else retires an older mention =="
# sysknife #331, live on 2026-09-09. @ITSMERNB was offered it on 09-01 and
# answered "I will verify the gate wiring path first". On 09-06 it was offered
# to @be-student, who took it, got the assignment and opened PR #377. `offers`
# still printed "ITSMERNB  no: working on #331", so a contributor with five
# merged pull requests was held out of the eligible pool by an issue that had
# been handed to somebody else four days earlier.
#
# GitHub's assignee is the tiebreak, because it is the field the project uses to
# say out loud who has it.
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'pr list'*'--state merged'*) echo '[{"author":{"login":"first"},"mergedAt":"2026-09-08T00:00:00Z"}]';;
  *'pr list'*) echo '[]';;
  *'issue list'*) echo '[{"number":60,"labels":[{"name":"claimed"}],"assignees":[{"login":"second"}]}]';;
  *issues/60/comments*) printf '%s\n' '{"u":"owner","b":"@first this one is yours"}' '{"u":"first","b":"looking"}' '{"u":"owner","b":"@second holding this for you"}' '{"u":"second","b":"taking it"}';;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$ofd" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=of \
      python3 "$root/bin/maintainer" offers 2>&1)
grep -qE '^second .*#60' <<<"$out" \
    && ok "the assignee is reported as holding the issue" \
    || bad "the person GitHub says owns it is not listed"
grep -qE '^first ' <<<"$out" \
    && bad "an earlier mention still holds an issue assigned to somebody else: $(grep -E '^first ' <<<"$out")" \
    || ok "an earlier mention is retired by a later assignment to somebody else"
grep -qE 'free to take one' <<<"$out" \
    && ok "and the person it freed is offered back to the reader" \
    || bad "freeing the person did not put them in the eligible list"
grep -qE '#60 .*(superseded|reassigned|assigned to)' <<<"$out" \
    && ok "the retirement is stated, not silent" \
    || bad "a hold disappeared with no line saying why"


echo "== a model usage window that resets on a clock is transient =="
# 2026-09-07T20-34-issues: the backend stopped with
#   You've hit your session limit · resets 10:10pm (America/Mexico_City)
# run.sh alerted at `critical` for the backend exit, alerted again because the
# run wrote no report, and exited 1 so systemd's OnFailure alerted a third time.
# Three popups for a condition that healed itself ninety minutes later, and a
# permanent red in maintainer-doctor until somebody re-ran the task by hand.
# This is the same class as the unreachable-API path, arriving through the
# backend instead of through gh.
tfix="$stub_dir/transient"; rm -rf "$tfix"; mkdir -p "$tfix"
if sc_case 1; then
( . "$root/lib/profile.sh" 2>/dev/null
  declare -F backend_transient_reason >/dev/null ) \
    && ok "the transient classifier is a sourceable function, so it can be tested" \
    || bad "no backend_transient_reason in lib/profile.sh"
sc_end; fi

printf "I'll start by loading the skill.\nYou've hit your session limit · resets 10:10pm (America/Mexico_City)\n" > "$tfix/limit.log"
printf 'API Error: 529 {"type":"overloaded_error"}\n' > "$tfix/overloaded.log"
printf 'API Error: 429 rate_limit_error\n' > "$tfix/rate.log"
printf 'Credit balance is too low to run this request\n' > "$tfix/credit.log"
printf 'thread panicked at src/main.rs:12: assertion failed\n' > "$tfix/real.log"
printf 'wrote the report and finished cleanly\n' > "$tfix/clean.log"

check_transient() { ( . "$root/lib/profile.sh" 2>/dev/null; backend_transient_reason "$1" ); }

if sc_case 8; then
r="$(check_transient "$tfix/limit.log")"; rc=$?
[ "$rc" = 0 ] && ok "a session limit that names its reset time is transient" \
    || bad "the 2026-09-07 session limit still reads as a real failure"
grep -qi 'session limit' <<<"$r" \
    && ok "and the reason quotes what the backend actually said" \
    || bad "the reason does not name the limit: '$r'"
check_transient "$tfix/overloaded.log" >/dev/null \
    && ok "a 529 overloaded_error is transient" || bad "an overloaded upstream reads as a defect"
check_transient "$tfix/rate.log" >/dev/null \
    && ok "a 429 rate_limit_error is transient" || bad "a rate limit reads as a defect"
# The negative twins. A guard that calls everything transient silences the
# alerts it exists to raise, which is worse than the popups it removes.
check_transient "$tfix/credit.log" >/dev/null \
    && bad "an empty credit balance was called transient; no retry pays an invoice" \
    || ok "an empty credit balance stays critical, because no retry fixes it"
check_transient "$tfix/real.log" >/dev/null \
    && bad "a panic was classified as transient" || ok "a real failure stays a real failure"
check_transient "$tfix/clean.log" >/dev/null \
    && bad "a clean log was classified as transient" || ok "a clean log is not transient"
check_transient "$tfix/does-not-exist.log" >/dev/null \
    && bad "a missing log was called transient" || ok "a log that cannot be read is not transient"
sc_end; fi

# run.sh has to USE it, on both alert paths, or the classifier is decoration.
if sc_case 1; then
grep -q 'backend_transient_reason' "$root/lib/run.sh" \
    && ok "run.sh consults the classifier" \
    || bad "the classifier exists and run.sh never calls it"
sc_end; fi

echo "== the pinned token never survives the run that used it =="
# Found by the magent issues run on 2026-09-09, in its own report: it wrote
#   echo "GH_TOKEN set? ${GH_TOKEN:+yes}${GH_TOKEN:-no}"
# and the `:-` arm expands to the VALUE when the variable is set, so the live
# PAT printed. It went nowhere public, and it landed in two Claude session
# transcripts on disk, from two separate runs. run.sh exports the pinned token
# for the whole run on purpose, so the token being reachable is by design and
# the token OUTLIVING the run is the defect.
scr="$stub_dir/scrub"; rm -rf "$scr"; mkdir -p "$scr/sub"
if sc_case 1; then
( . "$root/lib/profile.sh" 2>/dev/null; declare -F maintainer_scrub_secret >/dev/null ) \
    && ok "the scrubber is a sourceable function" \
    || bad "no maintainer_scrub_secret in lib/profile.sh"
sc_end; fi

SECRET='ghp_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA'
printf 'line one\nGH_TOKEN set? yes%s\nline three\n' "$SECRET" > "$scr/a.log"
printf '{"t":"x","stdout":"len=40 %s"}\n' "$SECRET" > "$scr/sub/b.jsonl"
printf 'nothing sensitive here\n' > "$scr/clean.log"
head -c 512 /dev/urandom > "$scr/sub/binary.bin"
before_a=$(wc -l < "$scr/a.log"); before_b=$(wc -l < "$scr/sub/b.jsonl")

if sc_case 5; then
( . "$root/lib/profile.sh" 2>/dev/null; maintainer_scrub_secret "$SECRET" "$scr" ) > "$scr/report.txt" 2>&1
grep -qF "$SECRET" "$scr/a.log" \
    && bad "the secret survived in a.log" || ok "the secret is gone from the log"
grep -qF "$SECRET" "$scr/sub/b.jsonl" \
    && bad "the secret survived in a nested jsonl" || ok "it recurses into subdirectories"
[ "$(wc -l < "$scr/a.log")" = "$before_a" ] && [ "$(wc -l < "$scr/sub/b.jsonl")" = "$before_b" ] \
    && ok "the surrounding records are intact, line for line" \
    || bad "scrubbing changed the file structure"
grep -q 'line three' "$scr/a.log" \
    && ok "and the content around the secret survives" \
    || bad "the scrubber ate more than the secret"
grep -qE 'a\.log|b\.jsonl' "$scr/report.txt" \
    && ok "it names the files it changed" \
    || bad "the scrubber cleans in silence, so nothing can act on it"
sc_end; fi
# The negative twin that matters most. An empty secret matches everywhere, and a
# scrubber that accepts one rewrites every file it walks.
if sc_case 2; then
: > "$scr/canary.log"; printf 'untouched\n' > "$scr/canary.log"
( . "$root/lib/profile.sh" 2>/dev/null; maintainer_scrub_secret "" "$scr" ) >/dev/null 2>&1
[ "$(cat "$scr/canary.log")" = "untouched" ] \
    && ok "an empty secret is refused rather than matched against everything" \
    || bad "an empty secret rewrote a file"
( . "$root/lib/profile.sh" 2>/dev/null; maintainer_scrub_secret "short" "$scr" ) >/dev/null 2>&1
[ "$(cat "$scr/canary.log")" = "untouched" ] \
    && ok "a too-short secret is refused, because a common substring is not a credential" \
    || bad "a five-character string was scrubbed out of every file"
sc_end; fi
# The secret must not travel in argv, where /proc and any ps make it readable.
if sc_case 1; then
grep -nE 'maintainer_scrub_secret\(\)' -A 24 "$root/lib/profile.sh" 2>/dev/null \
    | grep -qE '(sed|perl|grep)[^\n]*"\$(secret|1)"' \
    && bad "the scrubber passes the secret as a command-line argument" \
    || ok "the secret reaches the helper through the environment, not argv"
sc_end; fi

# A grep for the NAME used to stand here, and it passed for the whole life of
# the feature while the trap was a no-op. lib/run.sh calls
# maintainer_scrub_secret and never sources the file that defines it, so every
# exit logged "maintainer_scrub_secret: command not found", the `|| true` turned
# that into success, and the token stayed on disk. Seen in the wild at the tail
# of 2026-09-21T11-17-review. Drive the real script and look at the file.
scrubrun="$stub_dir/scrubrun"; rm -rf "$scrubrun"; mkdir -p "$scrubrun/state"
sr_repo="$scrubrun/repo"; git init -q -b main "$sr_repo"
SR_TOKEN='ghp_ScrubRunTokenAAAAAAAAAAAAAAAAAAAA'
# `api user` answers before the pin and fails after it, so the run gets past the
# first identity check, exports GH_TOKEN, installs the trap, and then refuses.
# That is the shortest real path through the trap.
cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env bash
case "\$*" in
  *'auth switch'*) exit 0;;
  *'auth token'*) echo '$SR_TOKEN';;
  *'api user'*)
      if [ -n "\${GH_TOKEN:-}" ]; then echo "error connecting to api.github.com" >&2; exit 1; fi
      echo vladimirrott;;
esac
GHEOF
chmod +x "$stub_dir/gh"
printf 'an earlier line\nGH_TOKEN=%s\ntrailing line\n' "$SR_TOKEN" > "$scrubrun/state/leaked.log"
PATH="$stub_dir:$PATH" HOME="$scrubrun" MAINTAINER_SETTINGS="$gate_settings" \
    MAINTAINER_STATE_DIR="$scrubrun/state" MAINTAINER_REPO_PATH="$sr_repo" \
    MAINTAINER_GH_TRIES=1 MAINTAINER_GH_BACKOFF=0 \
    bash "$root/lib/run.sh" sysknife review >/dev/null 2>&1
if grep -qF "$SR_TOKEN" "$scrubrun/state/leaked.log" 2>/dev/null; then
    bad "run.sh exited with the pinned token still on disk; the EXIT trap scrubbed nothing"
else
    ok "run.sh's EXIT trap really removes the pinned token from what the run left behind"
fi
grep -q 'trailing line' "$scrubrun/state/leaked.log" 2>/dev/null \
    && ok "and the scrub on exit leaves the rest of the file alone" \
    || bad "the scrub on exit ate more than the token"

# The class, not the one instance. Any shell script that CALLS a helper defined
# in lib/profile.sh has to source lib/profile.sh, and naming one without
# sourcing it fails open every time, because the callers all use `|| true`.
if sc_case 1; then
scrub_helpers="$(grep -oE '^maintainer_[a-z_]+' "$root/lib/profile.sh" | sort -u)"
scrub_unsourced=""
for _f in "$root"/lib/run.sh "$root"/lib/run-instance.sh "$root"/bin/*; do
    [ -f "$_f" ] || continue
    case "$_f" in *profile.sh) continue ;; esac
    head -1 "$_f" | grep -q 'bash' || continue
    for _h in $scrub_helpers; do
        # a call site: the name followed by whitespace, never `name()`
        grep -qE "(^|[^-_[:alnum:]])${_h}[[:space:]]" "$_f" || continue
        grep -qE "^$_h\(\)" "$_f" && continue
        grep -q 'profile\.sh' "$_f" && continue
        scrub_unsourced="$scrub_unsourced $(basename "$_f"):$_h"
    done
done
[ -z "$scrub_unsourced" ] \
    && ok "every shell script that calls a profile.sh helper also sources it" \
    || bad "these call a helper whose definition they never load:$scrub_unsourced"
sc_end; fi
# The other direction. A tree missing profile.sh has to refuse at the start,
# not reach the exit trap and find nothing there. Failing open on the way out is
# how this went unnoticed; failing open on the way in would be the same defect
# wearing the repair.
nolib="$stub_dir/noproflib"; rm -rf "$nolib"; mkdir -p "$nolib/profiles/sysknife/prompts"
cp "$root/lib/run.sh" "$nolib/run.sh"; cp -r "$root/lib/backends" "$nolib/backends"
cp "$root/profiles/sysknife/profile.env" "$nolib/profiles/sysknife/"
out=$(PATH="$stub_dir:$PATH" HOME="$nolib" bash "$nolib/run.sh" sysknife review 2>&1); rc=$?
if [ "$rc" = 64 ] && grep -q 'profile\.sh' <<<"$out"; then
    ok "a tree with no profile.sh refuses to start, and the refusal names the file"
else
    bad "a tree with no profile.sh started anyway (rc=$rc)"
fi
if sc_case 1; then
grep -q 'maintainer_scrub_secret\|token still on disk\|pinned token' "$root/bin/maintainer-doctor" \
    && ok "doctor looks for a token left behind by an earlier run" \
    || bad "nothing notices a token that a previous run left on disk"
sc_end; fi
# Could not ask is not an answer. With the listing unreadable the free list must
# say it is unverified rather than silently claim every issue is offerable.
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'pr list'*) exit 1;;
  *'issue list'*) echo '[{"number":40,"labels":[]}]';;
  *issues/40/comments*) :;;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$ofd" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=of \
      python3 "$root/bin/maintainer" offers 2>&1)
grep -q 'could not read the open pull requests' <<<"$out" \
    && ok "an unreadable PR listing is said out loud before anything is offered" \
    || bad "offers claims a free list it could not verify"
rm -f "$stub_dir/gh"

echo "== somebody working an issue, and somebody else turning up on it =="
# The double-booked check only sees issues offered to two people who have NOT
# answered. On 2026-09-07 that missed the case that cost the most: #252 was
# offered to one contributor who ANSWERED and was working it, while a second
# contributor nobody had pointed anywhere implemented it independently and
# opened a PR. The first finished their evening against an issue that had
# already been closed. An issue somebody is actively working deserves more
# protection than one that has been ignored for a week, not less.
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'issue list'*) echo '[{"number":40,"labels":[]},{"number":41,"labels":[]}]';;
  # 40: ana holds it and answered; bruno turns up independently.
  *issues/40/comments*) printf '%s\n' '{"u":"owner","b":"@ana this one is yours"}' '{"u":"ana","b":"taking it"}' '{"u":"bruno","b":"I have this implemented now"}';;
  # 41: ana holds it and answered; nobody else has posted.
  *issues/41/comments*) printf '%s\n' '{"u":"owner","b":"@ana yours"}' '{"u":"ana","b":"on it"}';;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$ofd" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=of \
      python3 "$root/bin/maintainer" offers 2>&1)
grep -qE 'CONTENDED.*#40' <<<"$out" \
    && ok "an issue whose holder is working it flags a second person turning up" \
    || bad "a second contributor on a live issue goes unreported (this cost #252)"
grep -qE 'CONTENDED.*#40.*bruno|CONTENDED.*#40[^\n]*bruno' <<<"$out" \
    && ok "and it names who turned up" \
    || bad "the contention does not name the second person"
grep -qE 'CONTENDED.*#41' <<<"$out" \
    && bad "an issue with only its holder posting was reported as contended" \
    || ok "the holder posting on their own issue is not contention"
# A person the maintainer mentioned and then RELEASED is a resolved case, not
# an unknown second party. #219 was claimed in August, released on 2026-09-02
# with the marker, and reserved for somebody else on 2026-09-07; the first
# claimant still shows in the comment history and must not read as contention.
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'issue list'*) echo '[{"number":42,"labels":[]}]';;
  *issues/42/comments*) cat <<'J'
{"u":"owner","b":"@early this one is yours"}
{"u":"early","b":"on it"}
{"u":"owner","b":"@early releasing this, no hard feelings <!-- maintainer: claim-released -->"}
{"u":"owner","b":"@later reserved for you"}
{"u":"later","b":"taking it"}
J
    ;;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$ofd" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=of \
      python3 "$root/bin/maintainer" offers 2>&1)
grep -qE 'CONTENDED.*#42' <<<"$out" \
    && bad "a released earlier claimant reads as contention on a reassigned issue" \
    || ok "a released claimant is a resolved case, not a second party"

echo "== a profile variable the tool reads must be in the allowlist =="
# _profile_env sources profile.env and reads back a literal tuple of key names.
# A key the code reads but the tuple omits comes back empty, which is
# indistinguishable from the profile not declaring it: `maintainer claims`
# shipped reporting "this profile declares no CLAIM_LABEL" against a profile
# that declares it on line 74.
python3 - "$root/bin/maintainer" <<'PYEOF'
import re, sys
src = open(sys.argv[1]).read()
m = re.search(r'keys = \((.*?)\)', src, re.S)
allow = set(re.findall(r'"([A-Z_]+)"', m.group(1))) if m else set()
read = set(re.findall(r'_ENV\.get\(\s*"([A-Z_]+)"', src))
read |= set(re.findall(r'_setting\(\s*"[A-Z_]*"\s*,\s*"([A-Z_]+)"', src))
missing = sorted(read - allow)
sys.exit(f"keys read from _ENV but absent from the allowlist: {missing}" if missing else 0)
PYEOF
[ $? = 0 ] && ok "every profile key the tool reads is in the allowlist" \
    || bad "a profile variable is read and can never be seen"

echo "== claims are visible, and staleness survives the maintainer touching them =="
cm="$stub_dir/claimsview"; mkdir -p "$cm"
# Dates are computed from today, never written down. The first version of this
# fixture hardcoded 2026-08-24 and asserted the idle column matched 1[0-9]d, so
# it passed for nine days and went red for good on the tenth, reporting a bug in
# the tool that did not exist. A fixture that expires is a fixture that will one
# day be "fixed" by loosening the assertion it was written to make.
export CLAIMS_NOW CLAIMS_CLAIMANT_AT CLAIMS_OTHER_AT
CLAIMS_NOW="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
CLAIMS_CLAIMANT_AT="$(date -u -d '14 days ago - 1 hour' +%Y-%m-%dT%H:%M:%SZ)"
CLAIMS_OTHER_AT="$(date -u -d '3 days ago - 1 hour' +%Y-%m-%dT%H:%M:%SZ)"
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'issue list'*) cat <<J
[{"number":272,"title":"t","assignees":[{"login":"atanishka308"}],"updatedAt":"${CLAIMS_NOW}","labels":[]},
 {"number":229,"title":"u","assignees":[],"updatedAt":"${CLAIMS_NOW}","labels":[]}]
J
    ;;
  *issues/272/comments*) echo "{\"u\":\"atanishka308\",\"at\":\"${CLAIMS_CLAIMANT_AT}\"}";;
  *issues/229/comments*) echo "{\"u\":\"someone\",\"at\":\"${CLAIMS_OTHER_AT}\"}";;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$cm" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=t MAINTAINER_PROFILE=cv CLAIM_LABEL=claimed \
      python3 "$root/bin/maintainer" claims 2>&1)
# updatedAt on BOTH rows is today, because assigning them moved it. Idle must
# come from the claimant's own last comment or the check is blind to exactly
# the claims it exists to find.
grep -qE '#272 +atanishka308 +14d' <<<"$out" \
    && ok "idle is measured from the claimant, not from updatedAt" \
    || bad "the maintainer touching an issue resets its staleness: $(printf '%s' "$out" | tr '\n' ' ' | cut -c1-90)"
grep -q 'stale, a check-in is due' <<<"$out" \
    && ok "and an old claim is called stale" || bad "a stale claim is reported as active"
grep -q 'NOT assigned' <<<"$out" \
    && ok "a claim with no assignee is named as invisible to their dashboard" \
    || bad "a label-only claim looks the same as an assigned one"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$cm" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=t MAINTAINER_PROFILE=cv CLAIM_LABEL="" \
      python3 "$root/bin/maintainer" claims 2>&1)
grep -q 'declares no CLAIM_LABEL' <<<"$out" \
    && ok "a profile that tracks no claims says so" || bad "claims assumes every project uses a label"


echo "== a pull request answers an offer more strongly than a comment does =="
# On 2026-09-07 `claims` reported sysknife#390 as "OFFERED 0d ago and never
# answered; do not assign", while Georgefifth had an open PR #389 whose body
# said `Closes #390`. Opening the pull request is the strongest answer anybody
# can give to an offer, and the check that decides whether to assign them read
# only the comment thread. The offer looked unanswered for as long as the
# contributor did the work instead of replying.
cp2="$stub_dir/claimspr"; mkdir -p "$cp2"
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'pr list'*) cat <<'J'
[{"number":389,"author":{"login":"georgefifth"},"title":"fix(e2e): per-word tags","body":"Closes #390"},
 {"number":401,"author":{"login":"driveby"},"title":"unrelated","body":"see #391 for context"}]
J
    ;;
  *'issue list'*) cat <<'J'
[{"number":390,"title":"t","assignees":[],"updatedAt":"2026-09-07T19:00:00Z","labels":[]},
 {"number":391,"title":"u","assignees":[],"updatedAt":"2026-09-07T19:00:00Z","labels":[]}]
J
    ;;
  *issues/390/comments*) printf '%s\n' '{"u":"maint","b":"@georgefifth this one is yours","at":"2026-09-01T10:00:00Z"}';;
  *issues/391/comments*) printf '%s\n' '{"u":"maint","b":"@driveby this one is yours","at":"2026-09-01T10:00:00Z"}';;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$cp2" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=maint MAINTAINER_PROFILE=cp CLAIM_LABEL=claimed \
      python3 "$root/bin/maintainer" claims 2>&1)
grep -qE '#390.*never answered' <<<"$out" \
    && bad "an offer answered by a pull request is still reported as unanswered" \
    || ok "an offer answered by a pull request is not reported as unanswered"
grep -qE '#390.*#389' <<<"$out" \
    && ok "and the pull request that answered it is named" \
    || bad "the answer is accepted without saying where it came from"
grep -q 'maintainer assign 390 georgefifth' <<<"$out" \
    && ok "and the assignment is recommended, because they did answer" \
    || bad "somebody who answered with a PR gets no assignment suggestion"
# The negative twin, and it is the whole point: a bare mention of the issue is
# not a closing reference. #401 says "see #391", which GitHub would not act on
# either, so neither does this.
grep -qE '#391.*never answered' <<<"$out" \
    && ok "a PR that merely mentions an issue does not answer the offer" \
    || bad "any mention of the number counts as a claim, which is worse than the bug"
grep -q 'maintainer assign 391' <<<"$out" \
    && bad "a drive-by mention produced an assignment recommendation" \
    || ok "and it recommends no assignment for a mere mention"
# Could not ask is not an answer of "nobody". A failed PR listing must leave the
# offer looking unanswered rather than inventing an answer, and must say so.
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'pr list'*) exit 1;;
  *'issue list'*) cat <<'J'
[{"number":390,"title":"t","assignees":[],"updatedAt":"2026-09-07T19:00:00Z","labels":[]}]
J
    ;;
  *issues/390/comments*) printf '%s\n' '{"u":"maint","b":"@georgefifth this one is yours","at":"2026-09-01T10:00:00Z"}';;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$cp2" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=maint MAINTAINER_PROFILE=cp CLAIM_LABEL=claimed \
      python3 "$root/bin/maintainer" claims 2>&1)
grep -q 'could not read the open pull requests' <<<"$out" \
    && ok "a failed PR listing is reported rather than read as 'nobody answered'" \
    || bad "an unreadable PR list is indistinguishable from an empty one"
grep -q 'maintainer assign 390' <<<"$out" \
    && bad "an unreadable PR list still produced an assignment recommendation" \
    || ok "and it recommends no assignment it could not justify"
rm -f "$stub_dir/gh"

echo "== a claimed issue is a promise the gate has to keep =="
# Measured on lacs-project/sysknife, 2026-09-04. A contributor said "I am taking
# this" on #355; the maintainer replied "it is yours", applied `claimed`, and
# said in the same comment that the label "is what the other contributors read".
# Ten hours later a different contributor opened a pull request closing it. The
# review approved it, the gate merged it, and the claimant had nothing.
cl="$stub_dir/claimstate"; mkdir -p "$cl/receipts"
# A real repository, because the gate fetches refs/pull/N/head before it compares
# the verified head. The pass-path cases died there against /tmp and read as the
# claim check firing on every PR, which is the opposite of what they measure.
clr="$stub_dir/clrepo"; git init -q -b main "$clr"
git -C "$clr" config user.email t@t; git -C "$clr" config user.name t
printf 'x\n' > "$clr/f"; git -C "$clr" add -A >/dev/null; git -C "$clr" commit -qm base
clsha="$(git -C "$clr" rev-parse HEAD)"
git -C "$clr" update-ref refs/pull/1/head "$clsha"
git -C "$clr" remote add origin "$clr"
# The stub is written as a plain heredoc, not through make_stub. Nested quoting
# through a `make_stub "..."` argument mangled the case patterns, so the stub
# answered nothing, the gate sailed past the check, and all five cases failed
# while the guard itself was working.
cl_gh() {  # $1 = label index (0 = claimed, null = not), $2 = commenter logins
    cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env bash
case "\$*" in
  *'auth switch'*) exit 0;;
  *'api user'*) echo testuser;;
  *reviewDecision*) echo APPROVED;;
  */reviews*) echo '{"user":{"login":"testuser"},"state":"APPROVED","commit_id":"$clsha"}';;
  *closingIssuesReferences*) echo 355;;
  *'pr view'*author*) echo newcomer;;
  # The gate asks \`maintainer holders\` before it looks at the label. These
  # cases measure the LABEL path, so the thread says nobody was pointed here.
  *issues/355/comments*) :;;
  # gh --jq prints NOTHING for a JSON null, and an index when the label is
  # present. Echoing the literal "null" is a shape gh never produces.
  *'issue view'*labels*) [ "$1" = null ] || echo $1;;
  # The gate reads an assignee list and a list of commenter logins now. The old
  # stub answered both with an index, which modelled "is the author present"
  # and could not express WHO else was, which is the question that matters.
  *'issue view'*assignees*) echo "";;
  *'issue view'*comments*) printf '%s\n' $2;;
  *headRefOid*) echo $clsha;;
  *baseRefName*) echo main;;
  *mergeStateStatus*) echo CLEAN;;
  *'pr checks'*) echo '[{"name":"x","bucket":"pass"}]';;
  *'pr merge'*) echo MERGED_STUB;;
esac
GHEOF
    chmod +x "$stub_dir/gh"
}
# MAINTAINER_PROFILE is set here on purpose. A real run.sh exports it, and the
# gate now shells out to `maintainer holders`, which refuses to guess a profile
# when more than one is deployed. Leaving it unset made that call fail, and the
# first version of the holder check swallowed the failure and merged anyway.
cl_merge() { PATH="$stub_dir:$PATH" MAINTAINER_STATE="$cl" MAINTAINER_ACCOUNT=testuser \
    MAINTAINER_SLUG=o/r MAINTAINER_REPO="$clr" PROD_GLOBS="bin/*" CLAIM_LABEL="${1-claimed}" \
    MAINTAINER_PROFILE=of MAINTAINER_POST=off bash "$mg" merge 1 2>&1; }
cl_gh 0 claimant
PATH="$stub_dir:$PATH" MAINTAINER_STATE="$cl" MAINTAINER_ACCOUNT=testuser \
    MAINTAINER_SLUG=o/r MAINTAINER_REPO="$clr" \
    bash "$mg" receipt 1 "$clsha" 'proved' >/dev/null 2>&1

# Claimed by someone else, and this author never posted on it.
out="$(cl_merge)"
grep -q "closes #355, which carries the 'claimed' label" <<<"$out" \
    && ok "a PR closing another person's claimed issue is refused" \
    || bad "the gate merged over a claim: $(printf '%s' "$out" | tr '\n' ' ' | cut -c1-90)"
grep -q 'takes their work away' <<<"$out" \
    && ok "and says why, rather than naming a rule" || bad "the refusal does not say what it protects"
# The three cases below are about the claim guard LETTING a merge through, so
# they assert its refusal text is absent rather than that the whole merge
# succeeds. The success path prints "receipt valid" only after a real git fetch,
# which flakes under load; whether the claim guard blocked is decided before it.
claim_allowed() {  # stdin = gate output -> 0 if the claim guard did not block
    ! grep -q "carries the '.*' label" ; }
# Labelled, unassigned, and the author is the only voice on the thread: there is
# nobody whose claim this could be taking. Note this used to pass merely because
# the author had commented, which is the flaw that let a stranger clear somebody
# else's claim by saying "I have this implemented".
cl_gh 0 newcomer
cl_merge | claim_allowed \
    && ok "the author's own claim does not block them" \
    || bad "a contributor is refused their own claimed issue"
# No claim label on the issue.
cl_gh null claimant
cl_merge | claim_allowed \
    && ok "an unclaimed issue is not blocked by the claim guard" || bad "the check fires on every PR"
# A project that does not use claims switches it off.
cl_gh 0 claimant
cl_merge "" | claim_allowed \
    && ok "an empty CLAIM_LABEL disables the check" || bad "the check cannot be turned off"
for pe in "$root"/profiles/*/profile.env; do
    pn="$(basename "$(dirname "$pe")")"
    grep -q '^CLAIM_LABEL=' "$pe" && ok "$pn states whether it uses a claim label" \
        || bad "$pn leaves CLAIM_LABEL undeclared, so the check silently does nothing"
done

echo "== an offer nobody answered is not a claim, and claims must not conflate them =="
# The agent found this in its own tooling on 2026-09-07: `claims` printed
# "NOT assigned, so it is invisible to their dashboard" and told the maintainer
# to assign, for two issues that `offers` called "offered and never answered".
# Assigning somebody who never replied commits them in public to work they have
# not accepted. The label was doing double duty as "offered" and "taken".
clm="$stub_dir/claimstate2"; mkdir -p "$clm"
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
case "$*" in
  *'issue list'*) cat <<'J'
[{"number":50,"title":"never answered","assignees":[],"updatedAt":"2026-09-01T00:00:00Z","labels":[{"name":"claimed"}]},
 {"number":51,"title":"they replied","assignees":[],"updatedAt":"2026-09-01T00:00:00Z","labels":[{"name":"claimed"}]}]
J
    ;;
  # 50: offered, silence. 51: offered, and they answered.
  *issues/50/comments*) printf '%s\n' '{"u":"owner","b":"@quiet this one is yours","at":"2026-09-01T00:00:00Z"}';;
  *issues/51/comments*) printf '%s\n' '{"u":"owner","b":"@keen this one is yours","at":"2026-09-01T00:00:00Z"}' '{"u":"keen","b":"taking it","at":"2026-09-02T00:00:00Z"}';;
  *comments*) :;;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$clm" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=of CLAIM_LABEL=claimed \
      python3 "$root/bin/maintainer" claims 2>&1)
grep -qE '#50.*(unanswered|never answered|no reply)' <<<"$out" \
    && ok "an unanswered offer is reported as an offer, not as a claim" \
    || bad "claims still calls an unanswered offer a claim: $(grep '#50' <<<"$out" | cut -c1-70)"
grep -q 'gh issue edit N --repo <slug> --add-assignee' <<<"$out" \
    && bad "claims still recommends the command that 404s for a non-collaborator" \
    || ok "claims no longer recommends gh issue edit --add-assignee"
grep -q 'maintainer assign' <<<"$out" \
    && ok "claims points at the verb that verifies the assignment took" \
    || bad "claims does not mention maintainer assign"

echo "== a run can find the toolchain it is asked to use =="
# The unattended ci run on 2026-09-07 hit `cargo: command not found` (rc=127) on
# its first invocation and had to prefix PATH by hand for every later command.
# rustup installs into ~/.cargo/bin, which is on an interactive shell's PATH via
# the profile and absent from a systemd user unit's.
if sc_case 1; then
grep -q 'cargo/bin' "$root/lib/run.sh" \
    && ok "run.sh puts the cargo toolchain on PATH" \
    || bad "a run cannot find cargo; every Rust gate it is asked to run fails 127"
sc_end; fi

echo "== the gate reads the thread, not only the label =="
# sysknife#252, 2026-09-07. The maintainer pointed a contributor at the issue
# with an @mention on 1 September and never applied the label. A second
# contributor read the same public thread, implemented it, and opened a PR. The
# gate skipped the issue entirely, because its only notion of a claim was a
# label nobody had applied, and the merge closed the issue about twenty minutes
# before the first contributor posted their finished implementation.
#
# `offers` derives holders from the thread and the gate derived them from a
# label: two sources of truth for one fact, and the fragile one is the one a
# human has to remember. The gate now asks `maintainer holders`, which is the
# same derivation `offers` uses, rather than carrying a second copy of it.
thread_gh() {  # $1 = JSON array of {u,b} for the comments API, $2 = PR author (default newcomer)
    cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env bash
case "\$*" in
  *'auth switch'*) exit 0;;
  *'api user'*) echo testuser;;
  *reviewDecision*) echo APPROVED;;
  */reviews*) echo '{"user":{"login":"testuser"},"state":"APPROVED","commit_id":"$clsha"}';;
  *closingIssuesReferences*) echo 355;;
  *'pr view'*author*) echo ${2:-newcomer};;
  *issues/355/comments*) printf '%s' '$1' | python3 -c 'import json,sys;[print(json.dumps(r)) for r in json.load(sys.stdin)]';;
  *'issue view'*labels*) echo null;;
  *'issue view'*comments*) echo 0;;
  *headRefOid*) echo $clsha;;
  *baseRefName*) echo main;;
  *mergeStateStatus*) echo CLEAN;;
  *'pr checks'*) echo '[{"name":"x","bucket":"pass"}]';;
  *'pr merge'*) echo MERGED_STUB;;
esac
GHEOF
    chmod +x "$stub_dir/gh"
}
# The output is captured before it is inspected, never piped into grep. The
# suite runs with `set -o pipefail` and the gate exits non-zero when it refuses,
# so `cl_merge | grep -q ...` reports the gate's exit code rather than whether
# the text matched. Every assertion below would have been decided by the die,
# not by the message, which is the same trap as reading `$?` after a pipe.

# Somebody else was pointed at it, and no label was ever applied.
thread_gh '[{"u":"testuser","b":"@holder this one is yours"}]'
out="$(cl_merge)"
grep -q 'was pointed at #355' <<<"$out" \
    && ok "the gate refuses a PR closing an issue pointed at somebody else" \
    || bad "an unlabelled issue somebody was pointed at is merged out from under them"
grep -q 'holder' <<<"$out" \
    && ok "and it names who was pointed there" \
    || bad "the refusal does not name the person who was promised the issue"

# The author is the person who was pointed there.
thread_gh '[{"u":"testuser","b":"@newcomer this one is yours"}]'
out="$(cl_merge)"
grep -q 'was pointed at #355' <<<"$out" \
    && bad "a contributor is refused the issue the maintainer gave them" \
    || ok "the author being the person pointed there is not blocked"

# Pointed there, then released out loud.
thread_gh '[{"u":"testuser","b":"@holder yours"},{"u":"testuser","b":"@holder releasing <!-- maintainer: claim-released -->"}]'
out="$(cl_merge)"
grep -q 'was pointed at #355' <<<"$out" \
    && bad "a released claim still blocks a merge" \
    || ok "a released holder does not block anybody"

# Nobody was ever pointed at it.
thread_gh '[{"u":"someone","b":"is this still open?"}]'
out="$(cl_merge)"
grep -q 'was pointed at #355' <<<"$out" \
    && bad "the thread check fires when there is no holder" \
    || ok "an issue nobody was pointed at is not blocked"

# GitHub logins are case-insensitive, and a mention is whatever case the
# maintainer typed. sysknife#521, 2026-09-30: #519 was offered to
# `@TayfurYldz`, the pull request's author came back from the API as
# `tayfuryldz`, and the gate refused to merge the offered person's own work
# because it compared the two strings exactly. Same account, id 238304586.
# Each case below changes the case on one side of one comparison.
thread_gh '[{"u":"testuser","b":"@NewComer this one is yours"}]'
out="$(cl_merge)"
grep -q 'was pointed at #355' <<<"$out" \
    && bad "the person offered the issue is refused because the offer spelled their handle in another case" \
    || ok "an offer to @NewComer is the same person as the author newcomer"

# A release has to retract the offer it answers. Keyed by the handle as typed,
# `@Holder yours` and `@holder releasing` were two people, so the release
# retracted nothing and the offer stood for ever.
thread_gh '[{"u":"testuser","b":"@Holder yours"},{"u":"testuser","b":"@holder releasing <!-- maintainer: claim-released -->"}]'
out="$(cl_merge)"
grep -q 'was pointed at #355' <<<"$out" \
    && bad "a release spelled in another case left the offer standing" \
    || ok "a release retracts an offer whatever case either one used"

# The other boundary. MAINTAINER_ACCOUNT is typed by a person and the comment's
# author comes from the API. Compared exactly, every maintainer comment reads as
# somebody else's, the gate finds no holders, and it lets the merge through:
# this one fails OPEN, which is the direction that costs somebody their work.
thread_gh '[{"u":"testuser","b":"@holder this one is yours"}]'
out="$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$cl" MAINTAINER_ACCOUNT=TestUser \
    MAINTAINER_SLUG=o/r MAINTAINER_REPO="$clr" PROD_GLOBS="bin/*" CLAIM_LABEL=claimed \
    MAINTAINER_PROFILE=of MAINTAINER_POST=off bash "$mg" merge 1 2>&1)"
grep -q 'was pointed at #355' <<<"$out" \
    && ok "the maintainer's own offers still count when the configured account is in another case" \
    || bad "a MAINTAINER_ACCOUNT in another case hid every offer, and the gate merged over one"

# And the refusal has to be readable. The holder list was printed with no
# separator after the last name, so the message read "TayfurYldzwas pointed at".
thread_gh '[{"u":"testuser","b":"@holder this one is yours"}]'
out="$(cl_merge)"
grep -q 'holder was pointed at #355' <<<"$out" \
    && ok "the refusal separates the holder's name from the sentence after it" \
    || bad "the refusal runs the handle into the next word: $(grep -o '[a-z]*was pointed at' <<<"$out")"

# The other side of the same comparison. Mentions are canonicalised to lower
# case at the source, so the gate's match against the author is the one place
# left where a login keeps the case it was registered in. QinXi-ai is a real
# contributor on sysknife: offered as @qinxi-ai, their pull request would have
# been refused as somebody else's.
thread_gh '[{"u":"testuser","b":"@newcomer this one is yours"}]' NewComer
out="$(cl_merge)"
grep -q 'was pointed at #355' <<<"$out" \
    && bad "an author registered with capitals is refused the issue offered to them in lower case" \
    || ok "the author NewComer is the person offered it as @newcomer"

# Two holders, so the list itself is on show.
thread_gh '[{"u":"testuser","b":"@alpha this one is yours"},{"u":"testuser","b":"@beta this one too"}]'
out="$(cl_merge)"
grep -q 'alpha, beta was pointed at #355' <<<"$out" \
    && ok "a refusal naming two holders separates them" \
    || bad "two holders ran together: $(grep -o '[a-z, ]*was pointed at' <<<"$out")"

# A labelled issue WITH an assignee: posting on it is not the same as being the
# person it was given to. The old check let any author through who had commented,
# so "I've got this implemented" from a stranger cleared a claim somebody else
# held. That is the half of sysknife#252 the thread check does not cover, for
# projects that reserve with labels and assignments rather than mentions.
assigned_gh() {   # $1 = assignee login
    cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env bash
case "\$*" in
  *'auth switch'*) exit 0;;
  *'api user'*) echo testuser;;
  *reviewDecision*) echo APPROVED;;
  */reviews*) echo '{"user":{"login":"testuser"},"state":"APPROVED","commit_id":"$clsha"}';;
  *closingIssuesReferences*) echo 355;;
  *'pr view'*author*) echo newcomer;;
  *issues/355/comments*) :;;
  *'issue view'*labels*) echo 0;;
  *'issue view'*assignees*) echo $1;;
  *'issue view'*comments*) echo 0;;
  *headRefOid*) echo $clsha;;
  *baseRefName*) echo main;;
  *mergeStateStatus*) echo CLEAN;;
  *'pr checks'*) echo '[{"name":"x","bucket":"pass"}]';;
  *'pr merge'*) echo MERGED_STUB;;
esac
GHEOF
    chmod +x "$stub_dir/gh"
}
assigned_gh someone-else
out="$(cl_merge)"
grep -qE 'assigned to|is assigned' <<<"$out" \
    && ok "a labelled issue assigned to somebody else refuses another author's PR" \
    || bad "posting on a claimed issue still clears a claim held by its assignee"
assigned_gh newcomer
out="$(cl_merge)"
grep -qE 'assigned to|is assigned' <<<"$out" \
    && bad "the assignee is refused their own assigned issue" \
    || ok "the assignee of a claimed issue is not blocked"

# And the question failing is not the same as the answer being "nobody".
thread_gh_broken() {   # the comments call fails outright
    cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env bash
case "\$*" in
  *'auth switch'*) exit 0;;
  *'api user'*) echo testuser;;
  *reviewDecision*) echo APPROVED;;
  */reviews*) echo '{"user":{"login":"testuser"},"state":"APPROVED","commit_id":"$clsha"}';;
  *closingIssuesReferences*) echo 355;;
  *'pr view'*author*) echo newcomer;;
  *issues/355/comments*) echo "gh: server error" >&2; exit 1;;
  *'issue view'*labels*) echo null;;
  *'issue view'*comments*) echo 0;;
  *headRefOid*) echo $clsha;;
  *baseRefName*) echo main;;
  *mergeStateStatus*) echo CLEAN;;
  *'pr checks'*) echo '[{"name":"x","bucket":"pass"}]';;
  *'pr merge'*) echo MERGED_STUB;;
esac
GHEOF
    chmod +x "$stub_dir/gh"
}
thread_gh_broken
out="$(cl_merge)"
grep -q 'could not read who was pointed at it' <<<"$out" \
    && ok "an unreadable thread refuses the merge instead of assuming nobody" \
    || bad "the holder check fails OPEN when it cannot read the issue"


echo "== every read the claim check depends on fails closed, not only the innermost one =="
# Issue #29. The innermost check (`maintainer holders`) was hardened to fail
# closed and its comment says so. The reads that decide whether it runs at all
# were not. Each of these swallowed its error into an empty string, and empty
# read as permission:
#
#   closingIssuesReferences   -> `for iss in $closes` runs zero times
#   the missing-helper break  -> leaves the loop before rc is ever set
#   issue view --json labels  -> `|| continue` skips the whole claim branch
#   issue view --json assignees -> reads as "nobody is assigned"
#   issue view --json comments  -> reads as "nobody else spoke"
#   pr view --json author       -> an empty author, compared with grep -qxF
#
# `maintainer holders` reads REST and these read GraphQL, so a partial outage on
# one and not the other left the claim protection off with nothing printed.
cl_gh_broken() {  # $1 = the case pattern whose gh call must fail
    cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env bash
case "\$*" in
  $1) echo "gh: could not reach api.github.com" >&2; exit 1;;
  *'auth switch'*) exit 0;;
  *'api user'*) echo testuser;;
  *reviewDecision*) echo APPROVED;;
  */reviews*) echo '{"user":{"login":"testuser"},"state":"APPROVED","commit_id":"$clsha"}';;
  *closingIssuesReferences*) echo 355;;
  *'pr view'*author*) echo newcomer;;
  *issues/355/comments*) :;;
  *'issue view'*labels*) echo 0;;
  *'issue view'*assignees*) echo "";;
  *'issue view'*comments*) printf '%s\n' claimant;;
  *headRefOid*) echo $clsha;;
  *baseRefName*) echo main;;
  *mergeStateStatus*) echo CLEAN;;
  *'pr checks'*) echo '[{"name":"x","bucket":"pass"}]';;
  *'pr merge'*) echo MERGED_STUB;;
esac
GHEOF
    chmod +x "$stub_dir/gh"
}
# Asserted on the refusal TEXT, not on the exit code. The gate refuses this
# fixture later for an unrelated reason (the receipt is asserted rather than
# observed), so a non-zero exit proves nothing about the claim reads; the
# existing `claim_allowed` helper above is written the same way and for the same
# reason. Every new refusal below says "could not read", so that phrase is the
# observable.
broken_read_refuses() {  # $1 = case pattern, $2 = what it is
    cl_gh_broken "$1"
    local o; o="$(cl_merge)"
    if grep -q 'could not read' <<<"$o"; then
        ok "an unreadable $2 refuses the merge"
    else
        bad "an unreadable $2 let the claim check run on nothing: $(printf '%s' "$o" | tr '\n' ' ' | cut -c1-80)"
    fi
}
# The regression this pair exists to prevent. `gh --jq` prints NOTHING for a
# JSON null, so "this issue does not carry the claim label" arrives as an empty
# string with rc=0. Hardening the read to refuse on empty turned the ordinary
# case into a hard refusal and blocked every merge whose closed issue is
# unlabelled, which is most of them. Measured against the live tracker:
# `[.labels[].name]|index("claimed")` gave [] for #396 and [3] for #336.
cl_gh null claimant
out="$(cl_merge)"
grep -q 'could not read its labels' <<<"$out" \
    && bad "an unlabelled issue is refused as unreadable, which blocks most merges" \
    || ok "an issue without the claim label is not mistaken for an unreadable one"
grep -q 'carries the .* label' <<<"$out" \
    && bad "the claim branch ran on an issue that has no claim label" \
    || ok "and the claim branch is skipped for it"

broken_read_refuses "*closingIssuesReferences*"   "list of issues the PR closes"
broken_read_refuses "*'pr view'*author*"          "pull request author"
broken_read_refuses "*'issue view'*labels*"       "claim label"
broken_read_refuses "*'issue view'*assignees*"    "assignee list"
broken_read_refuses "*'issue view'*comments*"     "comment list"
# The helper that answers the thread question. Absent, the loop used to `break`
# before `rc` was ever set, so the fail-closed branch below it never ran.
# A whole little tree, because maintainer-merge sources ../lib/profile.sh
# relative to itself and falls back to the deployed copy under HOME. CI runs
# this job with no deployed tree on purpose, so a copy sitting next to no lib/
# died at line 15 and the case reported the gate as having merged. What must be
# absent here is `maintainer`, not everything.
nohelp="$stub_dir/nohelperroot"; rm -rf "$nohelp"; mkdir -p "$nohelp/bin" "$nohelp/lib"
cp "$mg" "$nohelp/bin/maintainer-merge"
cp "$root/lib/profile.sh" "$nohelp/lib/profile.sh"; cp "$root/lib/defaults.env" "$nohelp/lib/defaults.env"
cl_gh 0 claimant
out="$(PATH="$stub_dir:/usr/bin:/bin" MAINTAINER_STATE="$cl" MAINTAINER_ACCOUNT=testuser \
    MAINTAINER_SLUG=o/r MAINTAINER_REPO="$clr" PROD_GLOBS="bin/*" CLAIM_LABEL=claimed \
    MAINTAINER_PROFILE=of MAINTAINER_POST=off bash "$nohelp/bin/maintainer-merge" merge 1 2>&1)"; rc=$?
# The lease gate looks for the same helper first and refuses first, with its own words;
# either refusal is the helper's absence being treated as "cannot ask", never as "free".
grep -q 'could not read\|cannot tell whether' <<<"$out" \
    && ok "a missing holders helper refuses the merge" \
    || bad "with no helper on PATH the gate merged without asking who holds the issue: $(printf '%s' "$out" | tr '\n' ' ' | cut -c1-80)"
grep -q 'maintainer' <<<"$out" \
    && ok "and the refusal names the helper it could not run" \
    || bad "the refusal does not say what was missing: $(printf '%s' "$out" | tr '\n' ' ' | cut -c1-80)"
# The twin, and it is the one that matters: with every read answering, an
# unclaimed issue still merges. A guard that refuses everything protects nothing
# because it gets turned off.
cl_gh null claimant
printf '%s' "$(cl_merge)" | claim_allowed \
    && ok "with every read answering, an unclaimed issue is not blocked" \
    || bad "the hardened reads now block a merge they should allow"

echo "== the agent cannot uninstall the thing that runs it =="
# On 2026-09-04 an unattended run of the magent profile, reviewing THIS
# repository at POST=off, ran `./install.sh --uninstall` against the real HOME
# while root-causing a failing uninstall test. It disabled all six timers,
# including the four maintaining a different project, then died before removing
# anything. Nothing ran unattended for three and a half hours and nothing said
# so. The rehearsal wall stopped it reaching GitHub and had nothing to say about
# the scheduler.
uh="$stub_dir/unins"; mkdir -p "$uh/.config/systemd/user" "$uh/.local/bin"
# A "live" deployment: systemctl is stubbed to report an enabled timer.
make_stub systemctl 'case "$*" in
  *"show-environment"*) exit 0;;
  *"list-timers"*) echo "Fri 2026-09-05 09:13 maintainer@sysknife-review.timer"; exit 0;;
  *) exit 0;; esac'
out=$(PATH="$stub_dir:$PATH" HOME="$uh" bash "$root/install.sh" --uninstall 2>&1); rc=$?
[ "$rc" = 3 ] && ok "uninstall refuses while timers are enabled" \
    || bad "uninstall proceeded against a live deployment (rc=$rc)"
grep -q 'maintains a repository other than this one' <<<"$out" \
    && ok "and says it would stop another project's profile too" \
    || bad "the refusal does not say what else it would stop"
out=$(PATH="$stub_dir:$PATH" HOME="$uh" MAINTAINER_UNINSTALL_YES=1 \
      bash "$root/install.sh" --uninstall 2>&1); rc=$?
[ "$rc" = 0 ] && ok "and proceeds when explicitly told to" \
    || bad "the override does not work, so uninstall is unreachable (rc=$rc)"
# It must also never stop half way. The previous version put cron removal at the
# end of an && list, so a crontab that exists but cannot write killed the script
# under set -e after the timers were off and before a file was removed.
if sc_case 2; then
grep -v '^[[:space:]]*#' "$root/install.sh" \
    | grep -q 'command -v crontab.*&&.*&&.*run' \
    && bad "cron removal is still an && list; set -e aborts the uninstall mid-way" \
    || ok "no uninstall step can abort the ones after it"
grep -q '_failed' "$root/install.sh" \
    && ok "and a failed step is reported rather than silently skipped" \
    || bad "a failing uninstall step leaves no trace"
sc_end; fi
# The wall spells it too, in every profile.
for pdj in "$root"/profiles/*/deny.json; do
    pn="$(basename "$(dirname "$pdj")")"
    grep -q 'install.sh --uninstall' "$pdj" \
        && ok "$pn denies install.sh --uninstall" \
        || bad "$pn lets the agent uninstall the maintainer"
    grep -q 'systemctl --user disable' "$pdj" \
        && ok "$pn denies disabling a timer" \
        || bad "$pn lets the agent turn off its own scheduler"
done


echo "== assign puts the claim label on after the assignment reads back =="
# `gh issue edit --add-label` is denied to the model in every wall, so the claim label of a
# self-claim has to come from the verb that assigns. The label goes second: an assignment
# GitHub dropped leaves the issue untouched, as the claim flow has always required.
asg="$stub_dir/assign-label"; mkdir -p "$asg"
asg_gh() {  # $1 = whether the assignment lands (yes|no), $2 = whether the label edit succeeds (yes|no)
    rm -f "$asg"/assigned "$asg"/labelled "$asg"/calls
    cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env bash
echo "\$*" >> "$asg/calls"
case "\$*" in
  *'-X POST'*issues/60/assignees*) [ "$1" = yes ] && touch "$asg/assigned"; echo '{}';;
  *'issue edit 60'*'--add-label claimed'*) [ "$2" = yes ] && touch "$asg/labelled"; [ "$2" = yes ] || { echo 'label refused' >&2; exit 1; };;
  *issues/60*'.assignees'*) [ -f "$asg/assigned" ] && echo '["eve"]' || echo '[]';;
  *issues/60*'.labels'*) [ -f "$asg/labelled" ] && echo '["claimed"]' || echo '[]';;
esac
GHEOF
    chmod +x "$stub_dir/gh"
}
asg_run() {  # $1 = POST, $2 = CLAIM_LABEL
    PATH="$stub_dir:$PATH" MAINTAINER_STATE="$asg" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
        MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=as MAINTAINER_POST="$1" CLAIM_LABEL="$2" \
        python3 "$root/bin/maintainer" assign 60 eve 2>&1
}
asg_gh yes yes
out="$(asg_run on claimed)"; rc=$?
[ "$rc" = 0 ] && [ -f "$asg/assigned" ] && [ -f "$asg/labelled" ] && grep -q '#60 assigned to eve, labelled claimed' <<<"$out" \
    && ok "an assignment that reads back is followed by the claim label, and the output says both" \
    || bad "assign did not assign and label (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
asg_gh yes yes
out="$(asg_run on "")"; rc=$?
[ "$rc" = 0 ] && [ -f "$asg/assigned" ] && [ ! -f "$asg/labelled" ] && ! grep -q 'issue edit' "$asg/calls" \
    && ok "a profile with no claim label assigns and edits nothing else" \
    || bad "assign touched labels in a profile that declares none (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
asg_gh no yes
out="$(asg_run on claimed)"; rc=$?
[ "$rc" != 0 ] && [ ! -f "$asg/labelled" ] && ! grep -q 'issue edit' "$asg/calls" \
    && ok "an assignment GitHub dropped leaves no label standing alone" \
    || bad "assign labelled an issue whose assignment did not land (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
asg_gh yes no
out="$(asg_run on claimed)"; rc=$?
[ "$rc" != 0 ] && grep -q "is assigned to eve, but the 'claimed' label did not apply" <<<"$out" \
    && ok "a label that did not apply is reported with the assignment that stands, and exits non-zero" \
    || bad "assign reported success without the label (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
asg_gh yes yes
out="$(asg_run off claimed)"; rc=$?
[ "$rc" = 0 ] && grep -q 'would assign (POST=off): #60 to eve' <<<"$out" && [ ! -s "$asg/calls" ] \
    && ok "with POST off assign names what it would do and calls gh for nothing" \
    || bad "assign wrote or called gh at POST=off (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"

echo "== every profile runs the whole issue loop: spot, offer, assign, settle, release when stale =="
# Vladimir's definition of autonomous (2026-12-07): the issues task spots new issues, assigns them to
# the recent top contributors, and takes the issue back and reassigns it when the holder goes quiet.
# Only sysknife did. magent's prompt said "skip the assignment step entirely" while jay23606 had six
# merged pull requests, and mojo-dllm held issues with a `for:<handle>` label that its wall denies the
# agent to create or remove, so a hold there could never be released. The shared verbs read CLAIM_LABEL,
# and with it empty `claims` and `stale` print "tracks no claims" and exit 0: a green run that did nothing.
iss_ran=0
for wp in sysknife magent mojo-dllm; do
    pe="$root/profiles/$wp/profile.env"; pi="$root/profiles/$wp/prompts/issues.md"
    cl="$(sed -n 's/^CLAIM_LABEL="\(.*\)"[[:space:]]*$/\1/p' "$pe")"
    [ -n "$cl" ] \
        && ok "$wp: the profile names a claim label, so claims and stale have something to read" \
        || bad "$wp: CLAIM_LABEL is empty, so claims and stale report nothing and the loop cannot run"
    iss_ran=$((iss_ran+1))
    for verb in 'maintainer offers' 'maintainer offer ' 'maintainer assign' 'maintainer settle' \
                'maintainer stale' 'maintainer release' 'maintainer file-issue'; do
        grep -qF -- "$verb" "$pi" \
            && ok "$wp: the issues prompt tells the run to use \`$verb\`" \
            || bad "$wp: the issues prompt never names \`$verb\`, so that step of the loop is left to the model's improvisation"
        iss_ran=$((iss_ran+1))
    done
    for stale_text in 'Skip the assignment step' 'for:<handle>' 'never remove the label yourself'; do
        { grep -qF -- "$stale_text" "$pi" || grep -qF -- "$stale_text" "$root/profiles/$wp/prompts/review.md"; } \
            && bad "$wp: a prompt still says \"$stale_text\", which switches the loop off" \
            || ok "$wp: no prompt says \"$stale_text\""
        iss_ran=$((iss_ran+1))
    done
done
[ "$iss_ran" = 33 ] \
    && ok "the issue-loop table ran all 33 of its cases (3 profiles x 11)" \
    || bad "the issue-loop table ran $iss_ran cases, not 33"

echo "== unclaim lifts a stale claim label and refuses every claim that is live =="
# #417 and #120. `release` left the claim label on an offer nobody was assigned, and no verb took a label off
# an issue whose claim had gone stale: sysknife #847, #863, #824 and #682 carried `claimed` with no assignee
# and sat outside the offer pool for five reports in a row. `gh issue edit` stays denied to the model, so the
# lift is a verb, and the verb refuses unless the claim is stale: no assignee, no open pull request that
# closes the issue, and nobody the maintainer pointed at it and did not release. It writes only when the
# deployed profile.env says SELF_REPAIR=on and POST is on; otherwise it prints what it would change.
#
# Every refusal case asserts the refusal's own words as well as the exit status and the absence of a write.
# Written first, against a tree with no `unclaim`, "exits non-zero and wrote nothing" is true of the unknown
# verb too, and the cases would have passed before the verb existed.
ucd="$stub_dir/unclaim"; mkdir -p "$ucd"
cat > "$ucd/rm-labels.py" <<'PYEOF'
import sys
path, args = sys.argv[1], sys.argv[2:]
drop = {args[i + 1] for i, a in enumerate(args) if a == "--remove-label"}
keep = [l for l in open(path).read().splitlines() if l not in drop]
open(path, "w").write("".join(l + "\n" for l in keep))
PYEOF
cat > "$ucd/post-comment.py" <<'PYEOF'
import json, sys
path, field = sys.argv[1], sys.argv[2]
rows = json.load(open(path))
rows.append({"u": "owner", "b": field.split("=", 1)[1], "at": "2026-12-14T00:00:00Z"})
json.dump(rows, open(path, "w"))
PYEOF
cat > "$ucd/issue-json.py" <<'PYEOF'
import json, sys
d, which = sys.argv[1], sys.argv[2]
flag = lambda name: __import__("os").path.exists(f"{d}/{name}")
labels = [l for l in open(f"{d}/labels").read().splitlines()]
if which == "claim":
    print(json.dumps({"pr": flag("is-pr"), "state": "open", "labels": labels,
                      "assignees": json.load(open(f"{d}/assignees.json"))}))
elif which == "labels":
    print(json.dumps(labels))
elif which == "author":
    print(json.dumps({"pr": flag("is-pr"), "author": open(f"{d}/author").read().strip(),
                      "body": open(f"{d}/body.txt", newline="").read()}))
elif which == "body":
    print(json.dumps({"body": open(f"{d}/body.txt", newline="").read()}))
elif which == "bodies":
    for c in json.load(open(f"{d}/comments.json")):
        print(json.dumps({"b": c["b"]}))
elif which == "comments":
    for c in json.load(open(f"{d}/comments.json")):
        print(json.dumps(c))
PYEOF
cat > "$stub_dir/gh" <<'GHEOF'
#!/usr/bin/env bash
d="$UC_DIR"
printf '%s\n' "$*" >> "$d/calls"
case "$*" in
  *'pr list'*) [ -f "$d/prs-unreadable" ] && { echo 'gh: rate limited' >&2; exit 1; }; cat "$d/prs.json";;
  *'-X POST'*issues/60/comments*) python3 "$d/post-comment.py" "$d/comments.json" "${@: -1}"; echo '{}';;
  *issues/60/comments*'{b:.body}'*) python3 "$d/issue-json.py" "$d" bodies;;
  *issues/60/comments*) [ -f "$d/comments-unreadable" ] && exit 1; python3 "$d/issue-json.py" "$d" comments;;
  *'issue edit 60 '*'--body-file -'*)
      [ -f "$d/edit-fails" ] && { echo 'edit refused' >&2; exit 1; }
      cat > "$d/body.written"
      [ -f "$d/edit-noop" ] || cp "$d/body.written" "$d/body.txt";;
  *'issue edit 60 '*)
      [ -f "$d/edit-fails" ] && { echo 'edit refused' >&2; exit 1; }
      [ -f "$d/edit-noop" ] || python3 "$d/rm-labels.py" "$d/labels" "$@";;
  *issues/60*'author:.user.login'*) [ -f "$d/issue-unreadable" ] && exit 1; python3 "$d/issue-json.py" "$d" author;;
  *issues/60*'labels:[.labels[].name]'*) [ -f "$d/issue-unreadable" ] && exit 1; python3 "$d/issue-json.py" "$d" claim;;
  *issues/60*'{body:'*) [ -f "$d/readback-unreadable" ] && exit 1; python3 "$d/issue-json.py" "$d" body;;
  *'issues/60 --jq [.labels[].name]') python3 "$d/issue-json.py" "$d" labels;;
  *'issues/60 --jq [.assignees[].login]') cat "$d/assignees.json";;
esac
GHEOF
chmod +x "$stub_dir/gh"
# One issue, #60, in a scratch directory. Labels are one word each; `_` stands for a space.
uc_fixture() {  # $1 labels, $2 assignees (json), $3 open pull requests (json), $4 comments (json)
    rm -f "$ucd"/{edit-fails,edit-noop,issue-unreadable,prs-unreadable,comments-unreadable,readback-unreadable,is-pr,body.written}
    : > "$ucd/calls"; : > "$ucd/labels"
    for l in $1; do [ "$l" = - ] || printf '%s\n' "${l//_/ }" >> "$ucd/labels"; done
    printf '%s\n' "${2:-[]}" > "$ucd/assignees.json"; printf '%s\n' "${3:-[]}" > "$ucd/prs.json"
    printf '%s\n' "${4:-[]}" > "$ucd/comments.json"
}
uc_run() {  # $1 = SELF_REPAIR in the deployed profile.env (on|off|absent), $2 = POST, then the verb and its arguments
    local flag="$1" post="$2"; shift 2
    rm -rf "${ucd:?}/home"; mkdir -p "$ucd/home/.local/share/maintainer/profiles/uc"
    { echo 'CLAIM_LABEL="claimed"'; [ "$flag" = absent ] || echo "SELF_REPAIR=\"$flag\""; } \
        > "$ucd/home/.local/share/maintainer/profiles/uc/profile.env"
    HOME="$ucd/home" PATH="$stub_dir:$PATH" UC_DIR="$ucd" MAINTAINER_STATE="$ucd" MAINTAINER_SLUG=o/r \
        MAINTAINER_REPO=/tmp MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=uc MAINTAINER_POST="$post" \
        python3 "$root/bin/maintainer" "$@" 2>&1
}
uc_edits() { local n; n="$(grep -c 'issue edit' "$ucd/calls" 2>/dev/null)" || true; echo "${n:-0}"; }
uc_labels() { paste -sd, "$ucd/labels"; }
uc_refused() {  # $1 = what the case proves, $2 = the words the refusal must contain, $3 = labels that must still be there
    [ "$rc" != 0 ] && grep -qF -- "$2" <<<"$out" && [ "$(uc_edits)" = 0 ] && [ "$(uc_labels)" = "$3" ] \
        && ok "$1" \
        || bad "$1 (rc=$rc, edits=$(uc_edits), labels=$(uc_labels)): $(tr '\n' ' ' <<<"$out" | cut -c1-150)"
}

uc_fixture "claimed bug" '["eve"]'
out="$(uc_run on on unclaim 60)"; rc=$?
uc_refused "an assigned issue is refused, and its label stays" "#60 is assigned to eve" "claimed,bug"

uc_fixture "claimed bug" '[]' '[{"number":88,"author":{"login":"carla"},"title":"fix","body":"Closes #60"}]'
out="$(uc_run on on unclaim 60)"; rc=$?
uc_refused "an issue an open pull request closes is refused, and the report names the pull request" "PR #88" "claimed,bug"

uc_fixture "claimed bug" '[]' '[{"number":89,"author":{"login":"carla"},"title":"x","body":"see #60 for context"}]'
out="$(uc_run on on unclaim 60)"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_labels)" = "bug" ] \
    && ok "a pull request that only mentions the issue closes nothing, so the label comes off" \
    || bad "a bare mention blocked the lift (rc=$rc, labels=$(uc_labels)): $(tr '\n' ' ' <<<"$out" | cut -c1-120)"

uc_fixture "bug good_first_issue"
out="$(uc_run on on unclaim 60)"; rc=$?
uc_refused "an issue with only foreign labels is refused as carrying no claim" "carries no claim label" "bug,good first issue"

uc_fixture "claimed bug good_first_issue"
out="$(uc_run on on unclaim 60)"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 1 ] && [ "$(uc_labels)" = "bug,good first issue" ] \
    && grep -q -- '--remove-label claimed' "$ucd/calls" && ! grep -q -- '--remove-label bug' "$ucd/calls" \
    && grep -q '#60 unclaimed: removed claimed' <<<"$out" \
    && ok "a stale claim loses exactly the claim label, in one edit, and every other label stays" \
    || bad "unclaim did not remove exactly 'claimed' (rc=$rc, edits=$(uc_edits), labels=$(uc_labels)): $(tr '\n' ' ' <<<"$out" | cut -c1-140)"

uc_fixture "for:jabrailkhalil claimed forward-compat bug"
out="$(uc_run on on unclaim 60)"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_labels)" = "forward-compat,bug" ] \
    && ok "a for:<login> label goes with the claim label, and a label that only starts like one stays" \
    || bad "the per-contributor label was not lifted, or a lookalike went with it (labels=$(uc_labels)): $(tr '\n' ' ' <<<"$out" | cut -c1-120)"

uc_fixture "for:dannyward630 bug"
out="$(uc_run on on unclaim 60)"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_labels)" = "bug" ] \
    && ok "a for:<login> label alone is a stale claim too" \
    || bad "a leftover for:<login> label was not lifted (rc=$rc, labels=$(uc_labels)): $(tr '\n' ' ' <<<"$out" | cut -c1-120)"

uc_fixture "claimed" '[]' '[]' '[{"u":"owner","b":"@dana this one is yours","at":"2026-12-01T00:00:00Z"}]'
out="$(uc_run on on unclaim 60)"; rc=$?
uc_refused "an issue the maintainer offered to somebody who was never released is refused, naming them" "@dana" "claimed"

uc_fixture "claimed" '[]' '[]' '[{"u":"owner","b":"@dana yours","at":"2026-12-01T00:00:00Z"},{"u":"owner","b":"@dana freeing this <!-- maintainer: claim-released -->","at":"2026-12-05T00:00:00Z"}]'
out="$(uc_run on on unclaim 60)"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_labels)" = "" ] \
    && ok "a holder who was released no longer blocks the lift" \
    || bad "a released holder still blocks unclaim (rc=$rc, labels=$(uc_labels)): $(tr '\n' ' ' <<<"$out" | cut -c1-120)"

uc_fixture "claimed"
touch "$ucd/is-pr"
out="$(uc_run on on unclaim 60)"; rc=$?
uc_refused "a pull request number is refused: this verb lifts labels from issues" "is a pull request" "claimed"

uc_fixture "claimed"
touch "$ucd/issue-unreadable"
out="$(uc_run on on unclaim 60)"; rc=$?
uc_refused "an issue that cannot be read is refused, never read as having no assignee" "could not read #60" "claimed"
uc_fixture "claimed"
touch "$ucd/prs-unreadable"
out="$(uc_run on on unclaim 60)"; rc=$?
uc_refused "an unreadable pull request listing refuses, because nobody can say none closes it" "open pull requests" "claimed"
uc_fixture "claimed"
touch "$ucd/comments-unreadable"
out="$(uc_run on on unclaim 60)"; rc=$?
uc_refused "an unreadable thread refuses, because nobody can say who holds it" "comments on #60" "claimed"
uc_fixture "claimed"
out="$(uc_run on on unclaim sixty)"; rc=$?
uc_refused "an argument that is not an issue number is refused" "needs an issue number" "claimed"

uc_fixture "claimed bug"
touch "$ucd/edit-noop"
out="$(uc_run on on unclaim 60)"; rc=$?
[ "$rc" != 0 ] && grep -q "'claimed' is still on #60" <<<"$out" \
    && ok "an edit GitHub did not apply is reported from the read-back, and exits non-zero" \
    || bad "unclaim said it worked while the label was still there (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-140)"

echo "== unclaim writes only when SELF_REPAIR is on in the profile and POST is on =="
# umbrella #412: the default is off, and an off run changes nothing. The flag is read from the deployed
# profile.env and nowhere else. A run's own command line can set an environment variable, so a flag taken from
# the environment would let the agent turn the repair on for itself.
uc_fixture "claimed bug"
out="$(uc_run off on unclaim 60)"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 0 ] && [ "$(uc_labels)" = "claimed,bug" ] \
    && grep -q 'would unclaim (SELF_REPAIR=off): #60, remove label claimed' <<<"$out" \
    && ok "SELF_REPAIR=off prints what it would remove and edits nothing" \
    || bad "unclaim wrote with SELF_REPAIR=off, or said nothing (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-140)"
uc_fixture "claimed bug"
out="$(uc_run absent on unclaim 60)"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 0 ] && grep -q 'SELF_REPAIR=off' <<<"$out" \
    && ok "a profile that does not set SELF_REPAIR is off" \
    || bad "an unset SELF_REPAIR was read as on (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-140)"
uc_fixture "claimed bug"
out="$(SELF_REPAIR=on MAINTAINER_SELF_REPAIR=on uc_run off on unclaim 60)"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 0 ] && grep -q 'SELF_REPAIR=off' <<<"$out" \
    && ok "an environment variable cannot turn SELF_REPAIR on over the profile" \
    || bad "SELF_REPAIR=on in the environment switched the repair on (rc=$rc, edits=$(uc_edits))"
uc_fixture "claimed bug"
out="$(uc_run on off unclaim 60)"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 0 ] && grep -q 'would unclaim (POST=off): #60' <<<"$out" \
    && ok "POST=off rehearses it too, even with SELF_REPAIR on" \
    || bad "unclaim wrote with POST=off (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-140)"
uc_fixture "claimed" '["eve"]'
out="$(uc_run off on unclaim 60)"; rc=$?
uc_refused "with SELF_REPAIR off the refusals still hold: an assigned issue is not reported as one it would change" "#60 is assigned to eve" "claimed"

echo "== release lifts the claim label from an offer nobody was assigned =="
# #120: `release` read the assignee list, found the person was not on it, printed "released" and returned, so
# the label stayed and the issue was neither free nor held. It now asks `unclaim` once the marker is read back.
rel_offer='[{"u":"owner","b":"@dana this one is yours","at":"2026-12-01T00:00:00Z"}]'
uc_fixture "claimed bug" '[]' '[]' "$rel_offer"
out="$(uc_run on on release 60 dana "freeing this.")"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_labels)" = "bug" ] && [ "$(uc_edits)" = 1 ] \
    && grep -q -- '--remove-label claimed' "$ucd/calls" && ! grep -q -- '--remove-assignee' "$ucd/calls" \
    && grep -q '#60 released from dana' <<<"$out" && grep -q 'claimed' <<<"$out" \
    && ok "a labelled, unassigned offer is released and its label lifted, in one edit that unassigns nobody" \
    || bad "release left the claim label on an unassigned offer (rc=$rc, edits=$(uc_edits), labels=$(uc_labels)): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
uc_fixture "claimed bug" '[]' '[]' "$rel_offer"
out="$(uc_run off on release 60 dana "freeing this.")"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 0 ] && [ "$(uc_labels)" = "claimed,bug" ] \
    && grep -q '#60 released from dana' <<<"$out" && grep -q 'would unclaim (SELF_REPAIR=off): #60' <<<"$out" \
    && ok "with SELF_REPAIR off the release still posts, and the label lift is printed and not done" \
    || bad "release wrote the label with SELF_REPAIR off, or lost the release (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
uc_fixture "claimed bug" '[]' '[]' '[{"u":"owner","b":"@dana this one is yours","at":"2026-12-01T00:00:00Z"},{"u":"owner","b":"@erin this one is yours","at":"2026-12-02T00:00:00Z"}]'
out="$(uc_run on on release 60 dana "freeing this.")"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 0 ] && [ "$(uc_labels)" = "claimed,bug" ] && grep -q '@erin' <<<"$out" \
    && ok "a release leaves the label when somebody else still holds the issue, and says who" \
    || bad "release lifted the label from an issue another holder still has (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
uc_fixture "claimed bug" '[]' '[{"number":88,"author":{"login":"dana"},"title":"fix","body":"Closes #60"}]' "$rel_offer"
out="$(uc_run on on release 60 dana "freeing this.")"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 0 ] && [ "$(uc_labels)" = "claimed,bug" ] && grep -q 'PR #88' <<<"$out" \
    && ok "a release leaves the label while an open pull request closes the issue" \
    || bad "release lifted the label from an issue with a closing pull request (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
uc_fixture "claimed bug" '[]' '[]' "$rel_offer"
touch "$ucd/issue-unreadable"
out="$(uc_run on on release 60 dana "freeing this.")"; rc=$?
[ "$rc" != 0 ] && [ "$(uc_edits)" = 0 ] && grep -q 'maintainer unclaim 60' <<<"$out" \
    && ok "a release that cannot read the labels afterwards exits non-zero and names the follow-up command" \
    || bad "release reported a lifted label it could not read (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"

echo "== edit-body replaces one exact line of an issue this account wrote, and keeps the old body =="
# #417: on 2026-12-11 the account promised "I'll change the body" on #676, #847, #908 and #909, and all four
# still hold anchors such as `dispatcher.rs:2741` where HEAD has `2780:async fn handle_execute(`. No verb
# edited a body and `gh issue edit` is walled on purpose. The verb is narrower than the command it replaces:
# an issue the runner's own account wrote, one whole line that occurs exactly once, the previous body saved
# before anything is written, and the new body read back.
eb_body=$'Where: `dispatcher.rs:2741` in handle_execute\nWhy: the anchor moved\n\nRepro:\n1. run it\n2. see it'
eb_fixture() {  # $1 = author login, $2 = the body, as the tracker holds it
    uc_fixture "claimed"
    printf '%s' "$2" > "$ucd/body.txt"; printf '%s\n' "$1" > "$ucd/author"
    rm -rf "$ucd/state"
}
eb_saved() { local n; n="$(find "$ucd/state/issue-bodies" -type f 2>/dev/null | wc -l)"; echo "$n"; }
eb_refused() {  # $1 = what the case proves, $2 = the words the refusal must contain
    [ "$rc" != 0 ] && grep -qF -- "$2" <<<"$out" && [ "$(uc_edits)" = 0 ] && [ "$(eb_saved)" = 0 ] \
        && cmp -s "$ucd/body.txt" <(printf '%s' "$eb_want") \
        && ok "$1" \
        || bad "$1 (rc=$rc, edits=$(uc_edits), saved=$(eb_saved)): $(tr '\n' ' ' <<<"$out" | cut -c1-150)"
}
eb_want="$eb_body"
eb_fixture someone-else "$eb_body"
out="$(uc_run on on edit-body 60 'Where: `dispatcher.rs:2741` in handle_execute' 'Where: `dispatcher.rs:2780` in handle_execute')"; rc=$?
eb_refused "an issue another account wrote is refused, naming the author, and nothing is written" "written by @someone-else"

eb_fixture owner $'a line\nrepeated\nmiddle\nrepeated\nend'
eb_want=$'a line\nrepeated\nmiddle\nrepeated\nend'
out="$(uc_run on on edit-body 60 repeated changed)"; rc=$?
eb_refused "a line that appears twice is refused, with both line numbers, and nothing is written" "lines 2 and 4"

eb_fixture owner "$eb_body"; eb_want="$eb_body"
out="$(uc_run on on edit-body 60 'Where: nowhere' 'Where: somewhere')"; rc=$?
eb_refused "a line that is absent is refused" "no line of #60 equals"
out="$(uc_run on on edit-body 60 'Why: the anchor' 'Why: another')"; rc=$?
eb_refused "a piece of a line is not a line: only a whole line matches" "no line of #60 equals"
out="$(uc_run on on edit-body 60 $'Why: the anchor moved\nRepro:' 'x')"; rc=$?
eb_refused "an old text that spans two lines is refused" "one line"
out="$(uc_run on on edit-body 60 'Repro:' $'two\nlines')"; rc=$?
eb_refused "a new text that spans two lines is refused" "one line"
out="$(uc_run on on edit-body 60 '' 'x')"; rc=$?
eb_refused "an empty old line is refused, because it would match every blank line" "cannot be empty"
out="$(uc_run on on edit-body 60 'Repro:' '')"; rc=$?
eb_refused "an empty new line is refused: the verb replaces a line, it does not delete one" "cannot be empty"
out="$(uc_run on on edit-body 60 'Repro:' 'Repro:')"; rc=$?
eb_refused "replacing a line with itself is refused" "same line"
out="$(uc_run on on edit-body sixty 'Repro:' 'Steps:')"; rc=$?
eb_refused "an argument that is not an issue number is refused" "needs an issue number"
touch "$ucd/is-pr"
out="$(uc_run on on edit-body 60 'Repro:' 'Steps:')"; rc=$?
eb_refused "a pull request is refused even when this account wrote it: gh pr edit is denied on purpose" "is a pull request"
rm -f "$ucd/is-pr"; touch "$ucd/issue-unreadable"
out="$(uc_run on on edit-body 60 'Repro:' 'Steps:')"; rc=$?
eb_refused "an issue that cannot be read is refused, not treated as this account's" "could not read #60"
rm -f "$ucd/issue-unreadable"
# uc_run sets the account itself, so the case that needs none calls the program directly.
eb_fixture "" "$eb_body"
out="$(HOME="$ucd/home" PATH="$stub_dir:$PATH" UC_DIR="$ucd" MAINTAINER_STATE="$ucd" MAINTAINER_SLUG=o/r \
       MAINTAINER_REPO=/tmp MAINTAINER_ACCOUNT='' MAINTAINER_PROFILE=uc MAINTAINER_POST=on \
       python3 "$root/bin/maintainer" edit-body 60 'Repro:' 'Steps:' 2>&1)"; rc=$?
eb_refused "with no account configured nothing is this account's: an empty author does not match an empty account" "names no account"

eb_fixture owner "$eb_body"
out="$(uc_run on on edit-body 60 'Where: `dispatcher.rs:2741` in handle_execute' 'Where: `dispatcher.rs:2780` in handle_execute')"; rc=$?
want_after=$'Where: `dispatcher.rs:2780` in handle_execute\nWhy: the anchor moved\n\nRepro:\n1. run it\n2. see it'
saved="$(find "$ucd/state/issue-bodies" -type f 2>/dev/null | head -1)"
[ "$rc" = 0 ] && [ "$(uc_edits)" = 1 ] && cmp -s "$ucd/body.txt" <(printf '%s' "$want_after") \
    && ok "the one matching line is replaced and every other byte of the body is untouched" \
    || bad "the body was not rewritten as one line (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
[ -n "$saved" ] && cmp -s "$saved" <(printf '%s' "$eb_body") && [ "$(eb_saved)" = 1 ] \
    && ok "the previous body is saved byte for byte in the state directory" \
    || bad "the previous body was not saved, or saved wrong (saved='$saved')"
grep -qF -- '-Where: `dispatcher.rs:2741` in handle_execute' <<<"$out" \
    && grep -qF -- '+Where: `dispatcher.rs:2780` in handle_execute' <<<"$out" \
    && ok "the output is the diff: the old line with a minus and the new line with a plus" \
    || bad "no diff in the output: $(tr '\n' ' ' <<<"$out" | cut -c1-200)"
[ -n "$saved" ] && grep -qF -- "$saved" <<<"$out" && grep -q -- 'gh issue edit 60 --repo o/r --body-file' <<<"$out" \
    && ok "and it names the saved file and the command that puts it back" \
    || bad "the output does not say where the old body is or how to restore it: $(tr '\n' ' ' <<<"$out" | cut -c1-200)"

eb_fixture OWNER $'one\r\ntwo\r\nthree\r\n'
out="$(uc_run on on edit-body 60 two 'two, changed')"; rc=$?
[ "$rc" = 0 ] && cmp -s "$ucd/body.txt" <(printf '%s' $'one\r\ntwo, changed\r\nthree\r\n') \
    && ok "a body written on the web (CRLF) keeps its line endings, and the author compares without regard to case" \
    || bad "CRLF line endings were lost or the match failed (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-140)"

eb_fixture owner "$eb_body"; eb_want="$eb_body"
out="$(uc_run off on edit-body 60 'Repro:' 'Steps:')"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 0 ] && [ "$(eb_saved)" = 0 ] && cmp -s "$ucd/body.txt" <(printf '%s' "$eb_body") \
    && grep -q 'would edit body (SELF_REPAIR=off): #60, line 4' <<<"$out" && grep -qF -- '+Steps:' <<<"$out" \
    && ok "SELF_REPAIR=off prints the diff and what it would do, and writes and saves nothing" \
    || bad "edit-body wrote or saved with SELF_REPAIR=off (rc=$rc, edits=$(uc_edits), saved=$(eb_saved)): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
out="$(uc_run on off edit-body 60 'Repro:' 'Steps:')"; rc=$?
[ "$rc" = 0 ] && [ "$(uc_edits)" = 0 ] && [ "$(eb_saved)" = 0 ] && grep -q 'would edit body (POST=off)' <<<"$out" \
    && ok "POST=off rehearses it too" \
    || bad "edit-body wrote with POST=off (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"

eb_fixture owner "$eb_body"
touch "$ucd/edit-fails"
out="$(uc_run on on edit-body 60 'Repro:' 'Steps:')"; rc=$?
[ "$rc" != 0 ] && cmp -s "$ucd/body.txt" <(printf '%s' "$eb_body") && grep -q 'edit refused' <<<"$out" && grep -q 'issue-bodies' <<<"$out" \
    && ok "a write gh refuses is reported with its reason and the saved copy" \
    || bad "a refused write was reported as done (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
eb_fixture owner "$eb_body"
touch "$ucd/edit-noop"
out="$(uc_run on on edit-body 60 'Repro:' 'Steps:')"; rc=$?
[ "$rc" != 0 ] && grep -q 'could not confirm' <<<"$out" \
    && ok "a write that did not change the body is caught by the read-back and exits non-zero" \
    || bad "edit-body reported success over an unchanged body (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
eb_fixture owner "$eb_body"
touch "$ucd/readback-unreadable"
out="$(uc_run on on edit-body 60 'Repro:' 'Steps:')"; rc=$?
[ "$rc" != 0 ] && grep -q 'could not confirm' <<<"$out" && grep -q 'issue-bodies' <<<"$out" \
    && ok "a read-back that fails is not a confirmation" \
    || bad "edit-body reported success without reading the body back (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
eb_fixture owner "$eb_body"
mkdir -p "$ucd/state"; : > "$ucd/state/issue-bodies"
out="$(uc_run on on edit-body 60 'Repro:' 'Steps:')"; rc=$?
[ "$rc" != 0 ] && [ "$(uc_edits)" = 0 ] && grep -q 'could not save the previous body' <<<"$out" \
    && ok "when the old body cannot be saved nothing is written" \
    || bad "edit-body wrote a body it could not back up (rc=$rc, edits=$(uc_edits)): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"

echo "== a reply that carries the assignment marker is an assignment, not an offer =="
# #417: on sysknife #928 the account answered the issue's author "It's yours, and I've assigned it to you",
# and `offers` printed "jseiden12: #928 offered and never answered" while GitHub listed jseiden12 as the
# assignee. An offer and an assignment are the same sentence to the same person, which is the shape the release
# marker was added for. The assignment marker is its twin: a comment of the maintainer's that names one person
# and ends in `<!-- maintainer: claim-assigned -->` says the issue is theirs now. `offers` counts that person as
# working, and `settle` assigns them. A reply with no marker stays an offer, and a person GitHub lists as the
# assignee is working whether or not they ever posted: the same ledger already counts an assignee nobody
# mentioned that way.
asn_gh() {  # $1 = open issues (json), $2.. = lines of the case body that answer issues/N/comments
    local issues="$1"; shift
    {
        printf '#!/usr/bin/env bash\ncase "$*" in\n'
        printf "  *'pr list'*) echo '[]';;\n"
        printf "  *'issue list'*) echo '%s';;\n" "$issues"
        cat
        printf 'esac\n'
    } > "$stub_dir/gh"
    chmod +x "$stub_dir/gh"
}
asn_offers() {
    PATH="$stub_dir:$PATH" MAINTAINER_STATE="$ofd" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
        MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=of python3 "$root/bin/maintainer" offers 2>&1
}
asn_row() { grep -E "^$1 " <<<"$out" | head -1; }
asn_marker='<!-- maintainer: claim-assigned -->'
asn_gh '[{"number":60,"labels":[{"name":"claimed"}],"assignees":[]}]' <<GHEOF
  *issues/60/comments*) printf '%s\n' '{"u":"owner","b":"@jo It is yours. ${asn_marker}"}';;
GHEOF
out="$(asn_offers)"
grep -qE '^jo .*working on #60' <<<"$out" && ! grep -q 'never answered' <<<"$out" \
    && ok "a reply with the assignment marker reads as working, not as an offer nobody answered" \
    || bad "a marked reply is still read as an unanswered offer: $(asn_row jo)"
asn_gh '[{"number":60,"labels":[{"name":"claimed"}],"assignees":[]}]' <<GHEOF
  *issues/60/comments*) printf '%s\n' '{"u":"owner","b":"@jo It is yours."}';;
GHEOF
out="$(asn_offers)"
grep -qE '^jo .*#60 offered and never answered' <<<"$out" \
    && ok "the same reply without the marker is still an offer" \
    || bad "an unmarked reply was read as an assignment: $(asn_row jo)"
asn_gh '[{"number":61,"labels":[{"name":"claimed"}],"assignees":[{"login":"jo"}]}]' <<GHEOF
  *issues/61/comments*) printf '%s\n' '{"u":"owner","b":"@jo Good catch. It is yours, and I have assigned it to you."}';;
GHEOF
out="$(asn_offers)"
grep -qE '^jo .*working on #61' <<<"$out" && ! grep -q 'never answered' <<<"$out" \
    && ok "a person GitHub lists as the assignee is working even if they never posted (the #928 shape)" \
    || bad "the assignee of #61 reads as an unanswered offer: $(asn_row jo)"
asn_gh '[{"number":62,"labels":[],"assignees":[]}]' <<GHEOF
  *issues/62/comments*) printf '%s\n' '{"u":"owner","b":"@jo It is yours. ${asn_marker}"}' '{"u":"owner","b":"@jo freeing this <!-- maintainer: claim-released -->"}';;
GHEOF
out="$(asn_offers)"
! grep -qE '^jo ' <<<"$out" && grep -qE 'free to offer:.*#62' <<<"$out" \
    && ok "a later release ends the assignment: the person holds nothing and the issue is free" \
    || bad "a released assignment still holds the issue: $(asn_row jo)"
asn_gh '[{"number":60,"labels":[{"name":"claimed"}],"assignees":[]}]' <<GHEOF
  *issues/60/comments*) printf '%s\n' '{"u":"owner","b":"@jo It is yours. ${asn_marker}"}' '{"u":"owner","b":"@jo any news?"}';;
GHEOF
out="$(asn_offers)"
grep -qE '^jo .*working on #60' <<<"$out" \
    && ok "a later plain mention does not turn the assignment back into an offer" \
    || bad "a follow-up mention undid the assignment: $(asn_row jo)"
asn_gh '[{"number":60,"labels":[{"name":"claimed"}],"assignees":[]}]' <<GHEOF
  *issues/60/comments*) printf '%s\n' '{"u":"owner","b":"@jo and @kay one of you takes it. ${asn_marker}"}';;
GHEOF
out="$(asn_offers)"
! grep -qE '^(jo|kay) .*working on' <<<"$out" && grep -q 'AMBIGUOUS #60' <<<"$out" \
    && ok "a marker on a comment that names two people assigns neither, and the issue stays ambiguous" \
    || bad "a marker on a two-name comment assigned somebody: $(asn_row jo) $(asn_row kay)"
asn_gh '[{"number":60,"labels":[{"name":"claimed"}],"assignees":[]}]' <<GHEOF
  *issues/60/comments*) printf '%s\n' '{"u":"stranger","b":"@jo It is yours. ${asn_marker}"}';;
GHEOF
out="$(asn_offers)"
! grep -qE '^jo ' <<<"$out" \
    && ok "a marker in somebody else's comment is not the maintainer's word" \
    || bad "a stranger's comment assigned an issue: $(asn_row jo)"

# A marker on a comment that names two people is not an assignment for either. With nothing else to go on the
# issue is ambiguous and the ledger holds neither, so the case that tells the guard from the rest needs a pull
# request by one of them: that answers for them, and the other must still read as an unanswered offer.
cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env bash
case "\$*" in
  *'pr list'*'--state merged'*) echo '[]';;
  *'pr list'*) echo '[{"number":91,"author":{"login":"jo"},"title":"fix","body":"Closes #66"}]';;
  *'issue list'*) echo '[{"number":66,"labels":[{"name":"claimed"}],"assignees":[]}]';;
  *issues/66/comments*) printf '%s\n' '{"u":"owner","b":"@jo and @kay one of you takes it. ${asn_marker}"}';;
esac
GHEOF
chmod +x "$stub_dir/gh"
out="$(asn_offers)"
grep -qE '^jo .*working on #66' <<<"$out" && grep -qE '^kay .*#66 offered and never answered' <<<"$out" \
    && ok "a marker on a two-name comment assigns neither: the one with a pull request works, the other is still an offer" \
    || bad "a marker on a two-name comment assigned the second person: $(asn_row jo) $(asn_row kay)"
# A release ends the assignment for good. A later plain mention is a fresh offer, and it must read as one.
asn_gh '[{"number":60,"labels":[{"name":"claimed"}],"assignees":[]}]' <<GHEOF
  *issues/60/comments*) printf '%s\n' '{"u":"owner","b":"@jo It is yours. ${asn_marker}"}' '{"u":"owner","b":"@jo freeing this <!-- maintainer: claim-released -->"}' '{"u":"owner","b":"@jo would you like it back?"}';;
GHEOF
out="$(asn_offers)"
grep -qE '^jo .*#60 offered and never answered' <<<"$out" \
    && ok "an assignment that was released and offered again reads as an offer" \
    || bad "a released assignment came back with the next mention: $(asn_row jo)"

echo "== settle assigns the holder of a marked reply =="
std3="$stub_dir/settle-marker"; mkdir -p "$std3"; rm -f "$std3"/assigned*
cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env bash
case "\$*" in
  *'pr list'*) echo '[]';;
  *'issue list'*) echo '[{"number":63,"labels":[{"name":"claimed"}],"assignees":[]},{"number":64,"labels":[{"name":"claimed"}],"assignees":[]},{"number":65,"labels":[{"name":"claimed"}],"assignees":[{"login":"max"}]}]';;
  *'-X POST'*issues/63/assignees*) touch "$std3/assigned63"; echo '{}';;
  *'-X POST'*issues/64/assignees*) touch "$std3/assigned64"; echo '{}';;
  *'-X POST'*issues/65/assignees*) touch "$std3/assigned65"; echo '{}';;
  *issues/63*'.assignees'*) [ -f "$std3/assigned63" ] && echo '["kay"]' || echo '[]';;
  *issues/63/comments*) printf '%s\n' '{"u":"owner","b":"@kay It is yours. ${asn_marker}"}';;
  *issues/64/comments*) printf '%s\n' '{"u":"owner","b":"@lou It is yours."}';;
  *issues/65/comments*) printf '%s\n' '{"u":"owner","b":"@max It is yours. ${asn_marker}"}';;
esac
GHEOF
chmod +x "$stub_dir/gh"
out=$(PATH="$stub_dir:$PATH" MAINTAINER_STATE="$std3" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
      MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=st MAINTAINER_POST=on \
      python3 "$root/bin/maintainer" settle 2>&1); rc=$?
[ "$rc" = 0 ] && [ -f "$std3/assigned63" ] && grep -q '#63 assigned to kay' <<<"$out" \
    && ok "a marked reply is assigned without waiting for the person to post, and read back" \
    || bad "settle did not assign the holder of a marked reply (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
[ ! -f "$std3/assigned64" ] \
    && ok "an unmarked reply nobody answered is still left alone" \
    || bad "settle assigned an offer with no marker and no answer"
[ ! -f "$std3/assigned65" ] \
    && ok "a marked reply whose holder is already the assignee is not assigned again" \
    || bad "settle re-assigned an issue that already had its holder"

echo "== every reader of an issue thread walks all of its pages =="
# Issue #291. GitHub answers `repos/{slug}/issues/N/comments` with its first 30
# comments unless the caller pages, and six readers did not: `holders` (the merge
# gate's claim check), the ledger behind `offers` and `offer`, `stale`, the idle
# time `claims` falls back to, and the read-backs in `offer` and `release`. An
# offer posted as comment 31 was invisible to all of them, so the gate was told
# nobody held a long-running issue.
#
# The stub below is GitHub's paging, not a canned answer per jq string: it holds
# raw comments, serves 30 a page, and walks past the first page only when
# --paginate is passed. A per-row --jq prints one line per row, and an
# array-building one prints one array per page, which is what real gh does.
pgd="$stub_dir/paging"; rm -rf "$pgd"; mkdir -p "$pgd"
cat > "$stub_dir/gh" <<GHEOF
#!/usr/bin/env python3
import json, os, re, sys
d = "$pgd"
a = sys.argv[1:]
s = " ".join(a)
def load(name, default):
    p = os.path.join(d, name)
    return json.load(open(p)) if os.path.exists(p) else default
def field(row, path):
    for k in path.strip(".").split("."):
        row = (row or {}).get(k)
    return row
def shape(f, row):
    if f.startswith(".[]."):
        return field(row, f[4:])
    out = {}
    for part in f[f.index("{") + 1:f.rindex("}")].split(","):
        k, _, v = part.strip().partition(":")
        out[k.strip()] = field(row, v.strip() or "." + k.strip())
    return out
if "pr list" in s:
    print("[]"); sys.exit(0)
if "issue list" in s:
    print(json.dumps(load("issues.json", []))); sys.exit(0)
if "issue edit" in s:
    open(os.path.join(d, "edited-" + a[2]), "w").close(); print("ok"); sys.exit(0)
m = re.search(r"repos/o/r/issues/([0-9]+)(/comments)?\$", " ".join(x for x in a if x.startswith("repos/")))
if not m:
    sys.exit(0)
n = m.group(1)
if not m.group(2):
    print("[]" if os.path.exists(os.path.join(d, "edited-" + n)) else json.dumps(load("assignees-" + n + ".json", [])))
    sys.exit(0)
rows = load("c" + n + ".json", [])
if "POST" in a:
    body = next(x for x in a if x.startswith("body="))[5:]
    rows.append({"user": {"login": "owner"}, "body": body, "created_at": "2026-12-01T00:00:00Z"})
    json.dump(rows, open(os.path.join(d, "c" + n + ".json"), "w"))
    print("{}"); sys.exit(0)
jq = a[a.index("--jq") + 1].replace(" ", "")
if ".body" in jq and os.path.exists(os.path.join(d, "fail-body-" + n)):
    sys.exit(1)
pages = [rows[i:i + 30] for i in range(0, len(rows), 30)] or [[]]
if "--paginate" not in a:
    pages = pages[:1]
whole = jq.startswith("[") and jq.endswith("]")
f = jq[1:-1] if whole else jq
for page in pages:
    got = [shape(f, r) for r in page]
    if whole:
        print(json.dumps(got))
    else:
        for g in got:
            print(json.dumps(g))
GHEOF
chmod +x "$stub_dir/gh"
# $1 = issue, then each comment in order: "+N" for N filler comments from
# "chatter", or "login|body|created_at" for one comment.
pg_thread() {
    python3 - "$pgd/c$1.json" "${@:2}" <<'PY'
import json, sys
rows = []
for c in sys.argv[2:]:
    if c.startswith("+"):
        rows += [{"user": {"login": "chatter"}, "body": "+1", "created_at": "2026-01-01T00:00:00Z"}
                 for _ in range(int(c[1:]))]
        continue
    u, b, t = c.split("|")
    rows.append({"user": {"login": u}, "body": b, "created_at": t})
json.dump(rows, open(sys.argv[1], "w"))
PY
}
pg_run() { PATH="$stub_dir:$PATH" MAINTAINER_STATE="$pgd" MAINTAINER_SLUG=o/r MAINTAINER_REPO=/tmp \
           MAINTAINER_ACCOUNT=owner MAINTAINER_PROFILE=pg python3 "$root/bin/maintainer" "$@" 2>&1; }
now_utc="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

# holders: the merge gate's claim check.
pg_thread 7 +30 "owner|@alice this one is yours|2026-01-02T00:00:00Z"
out=$(pg_run holders 7); rc=$?
[ "$rc" = 0 ] && [ "$out" = alice ] \
    && ok "holders names an offer posted as comment 31, so the gate is told the issue is held" \
    || bad "holders missed the offer on page 2 of the thread (rc=$rc): [$out]"

# offers: the ledger behind offers and offer.
printf '%s\n' '[{"number":7,"labels":[],"assignees":[]}]' > "$pgd/issues.json"
out=$(pg_run offers)
grep -qE '^alice +1 +1 ' <<<"$out" && ! grep -qE 'free to offer:.*#7' <<<"$out" \
    && ok "offers counts an offer posted as comment 31 and does not list the issue as free" \
    || bad "the ledger missed the offer on page 2 of the thread: $(tr '\n' ' ' <<<"$out" | cut -c1-160)"

# stale: the holder answered as comment 31, today.
pg_thread 7 "owner|@alice this one is yours|2026-01-01T00:00:00Z" +29 "alice|on it, PR soon|$now_utc"
out=$(pg_run stale 9)
grep -q 'no hold is older than 9 days' <<<"$out" && ! grep -q 'STALE #7' <<<"$out" \
    && ok "stale sees a holder's reply posted as comment 31" \
    || bad "stale reported a hold whose holder answered on page 2: $(tr '\n' ' ' <<<"$out" | cut -c1-160)"

# claims: when the full read fails, the idle time is read again on its own.
printf '%s\n' '[{"number":7,"title":"t","assignees":[{"login":"alice"}],"updatedAt":"2026-01-01T00:00:00Z","labels":[{"name":"claimed"}]}]' \
    > "$pgd/issues.json"
touch "$pgd/fail-body-7"
out=$(CLAIM_LABEL=claimed pg_run claims)
rm -f "$pgd/fail-body-7"
grep -qE '^#7 +alice +0d +active' <<<"$out" \
    && ok "claims measures idle time from a reply posted as comment 31" \
    || bad "claims measured idle time from page 1 only: $(grep '#7' <<<"$out" | cut -c1-120)"

# offer: 30 comments already there, so the offer it posts is comment 31.
printf '%s\n' '[{"number":9,"labels":[],"assignees":[]}]' > "$pgd/issues.json"
pg_thread 9 +30
out=$(MAINTAINER_POST=on pg_run offer 9 bob "it fits the parser work you did"); rc=$?
[ "$rc" = 0 ] && grep -q '#9 offered to bob' <<<"$out" \
    && ok "offer reads back an offer it posted as comment 31" \
    || bad "offer posted comment 31 and could not read it back (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"

# release: the same, for the release marker.
pg_thread 10 +29 "owner|@carl this one is yours|2026-01-02T00:00:00Z"
printf '%s\n' '["carl"]' > "$pgd/assignees-10.json"
rm -f "$pgd/edited-10"
out=$(MAINTAINER_POST=on pg_run release 10 carl "you said you are busy, so I am freeing it"); rc=$?
[ "$rc" = 0 ] && grep -q '#10 released from carl, and unassigned' <<<"$out" \
    && ok "release reads back a release it posted as comment 31" \
    || bad "release posted comment 31 and could not read it back (rc=$rc): $(tr '\n' ' ' <<<"$out" | cut -c1-160)"
