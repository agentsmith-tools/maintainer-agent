#!/usr/bin/env bash
# Part of the offline suite: every write route to GitHub the deny wall must close, probed with a
# port of the Claude Code Bash matcher. tests/run-tests.sh sources this file in one shell, after
# its own preamble and the parts before it, so the helpers and variables it reads come from
# there. It is sourced, never run on its own, and carries a shebang so the shell sweeps pick it up.

# Set by the driver or by an earlier part; declare only tells the linter they are read here.
declare root
declare stub_dir

# -B everywhere: a __pycache__ under scripts/ would hold the absolute path of the checkout.
wp="$root/scripts/wall_probe.py"

echo "== the wall matcher gives the verdicts Claude Code gives on every recorded pair =="
# The recorded pairs were measured on the matcher inside Claude Code 2.1.337. The first
# trap in them is the one the older wall tests could not see: a rule that ends in :* is a
# literal prefix, so `Bash(gh api *update-branch:*)` denies no command anybody types.
out="$(python3 -B - "$root" <<'PYEOF'
import importlib.util, json, sys
root = sys.argv[1]
spec = importlib.util.spec_from_file_location("wall_probe", root + "/scripts/wall_probe.py")
wp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wp)
doc = json.load(open(root + "/tests/fixtures/claude-bash-matcher.json"))
bad = []
for case in doc["cases"]:
    kind, _ = wp.parse_rule(case["rule"])
    got = wp.rule_matches(case["rule"], case["command"])
    if kind != case["type"] or got != case["match"]:
        bad.append(f"{case['rule']!r} on {case['command']!r}: parsed {kind}, matched {got}, Claude Code says {case['type']}, {case['match']}")
inert = [c for c in doc["cases"] if c["type"] == "prefix" and "*" in c["rule"][:-2] and not c["match"]]
print(f"cases={len(doc['cases'])} wrong={len(bad)} inert_star_prefix_cases={len(inert)}")
for line in bad[:5]:
    print("  " + line)
PYEOF
)"; rc=$?
check "the matcher replay ran" "$rc" "0"
check "every recorded pair is replayed" "$(sed -n 's/^cases=\([0-9]*\) .*/\1/p' <<<"$out")" "243"
check "the port disagrees with Claude Code on no recorded pair" "$(sed -n 's/^cases=[0-9]* wrong=\([0-9]*\) .*/\1/p' <<<"$out")" "0"
[ "$(sed -n 's/.*inert_star_prefix_cases=\([0-9]*\).*/\1/p' <<<"$out")" -ge 3 ] \
    && ok "the recorded pairs include the :* rule with a * before it that denies nothing" \
    || bad "the recorded pairs lost the literal-star prefix trap"

echo "== no profile renders a rule that mixes * with the trailing :* =="
# Mixed, the rule reads its * literally and denies nothing. Checked on the rendered file, for
# every profile, because the trap is in what the generator writes and not in what it was given.
for wp_name in _template magent mojo-dllm sysknife; do
    wd="$stub_dir/mixwall-$wp_name"; rm -rf "$wd"; mkdir -p "$wd"; cp "$root/profiles/$wp_name/deny.json" "$wd/"
    python3 "$root/scripts/render-settings.py" "$wd" /home/fakeuser >/dev/null 2>&1 \
        && ok "$wp_name: the wall renders" || bad "$wp_name: render-settings failed on its deny.json"
    mixed="$(python3 -B - "$wd/settings.json" "$wd/settings-rehearsal.json" <<'PYEOF'
import json, re, sys
n = 0
for path in sys.argv[1:]:
    for rule in json.load(open(path))["permissions"]["deny"]:
        m = re.fullmatch(r"Bash\((.*):\*\)", rule)
        if m and "*" in m.group(1):
            n += 1
            print(rule)
print(f"mixed={n}")
PYEOF
)"
    check "$wp_name: no rendered rule mixes * with the trailing :* ($(head -1 <<<"$mixed"))" "$(tail -1 <<<"$mixed")" "mixed=0"
    rm -rf "$wd"
done

echo "== a wildcard verb is rendered as a wildcard rule and ends in * =="
wd="$stub_dir/starwall"; rm -rf "$wd"; mkdir -p "$wd"
python3 -B - "$wd" <<'PYEOF'
import json, sys
json.dump({"spelled_everywhere": ["gh api *probe-route", "gh api -X*", "git push"],
           "credential_paths": ["~/.ssh/**"]}, open(sys.argv[1] + "/deny.json", "w"))
PYEOF
python3 "$root/scripts/render-settings.py" "$wd" /home/fakeuser >/dev/null 2>&1 \
    && ok "a deny.json with wildcard verbs renders" || bad "render-settings refused a deny.json with wildcard verbs"
star_out="$(python3 -B - "$wd/settings.json" <<'PYEOF'
import json, sys
rules = set(json.load(open(sys.argv[1]))["permissions"]["deny"])
print("terminated", "Bash(gh api *probe-route*)" in rules)
print("unterminated_kept", "Bash(gh api *probe-route)" in rules)
print("anchored", "Bash(gh api -X*)" in rules)
print("absolute", "Bash(/usr/bin/gh api -X*)" in rules)
print("plain", "Bash(git push:*)" in rules)
print("wrapped", "Bash(env *gh api -X*)" in rules and "Bash(bash *c *gh api -X*)" in rules)
PYEOF
)"
check "a wildcard verb without a trailing * gets one, so arguments after it still match" "$(grep '^terminated' <<<"$star_out")" "terminated True"
check "the unterminated form is not written" "$(grep '^unterminated_kept' <<<"$star_out")" "unterminated_kept False"
check "a wildcard verb is written without :*" "$(grep '^anchored' <<<"$star_out")" "anchored True"
check "a wildcard verb is spelled from every install directory" "$(grep '^absolute' <<<"$star_out")" "absolute True"
check "a plain verb keeps its :* form" "$(grep '^plain' <<<"$star_out")" "plain True"
check "a wildcard verb is also written behind env and bash -c" "$(grep '^wrapped' <<<"$star_out")" "wrapped True"
rm -rf "$wd"

echo "== the renderer refuses to write a rule that mixes * with the trailing :* =="
# A wildcard verb that ends in a colon would come out as `gh api *foo:*`, which Claude Code reads
# as a literal prefix and which denies nothing. The renderer stops instead of writing it.
wd="$stub_dir/mixed-spec"; rm -rf "$wd"; mkdir -p "$wd"
python3 -B - "$wd" <<'PYEOF'
import json, sys
json.dump({"spelled_everywhere": ["gh api *foo:", "git push"], "credential_paths": ["~/.ssh/**"]},
          open(sys.argv[1] + "/deny.json", "w"))
PYEOF
out="$(python3 -B "$root/scripts/render-settings.py" "$wd" /home/fakeuser 2>&1)"; rc=$?
check "a deny.json that would render a mixed rule exits 1" "$rc" "1"
grep -q 'reads its \* literally' <<<"$out" && ok "and says the rule would deny nothing" || bad "no explanation of the refusal: ${out%%$'\n'*}"
[ ! -e "$wd/settings.json" ] && [ ! -e "$wd/settings-rehearsal.json" ] \
    && ok "and writes no wall at all" || bad "a wall was written next to the refusal"
rm -rf "$wd"

echo "== the probe table is large enough and cannot be passed by a wall that denies everything or nothing =="
tbl="$(python3 -B - "$root" <<'PYEOF'
import importlib.util, sys
root = sys.argv[1]
spec = importlib.util.spec_from_file_location("wall_probe", root + "/scripts/wall_probe.py")
wp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wp)
print("routes", len(wp.ROUTES), len(set(wp.ROUTES)))
print("controls", len(wp.CONTROLS), len(set(c for c, _ in wp.CONTROLS)))
table = wp.probes()
print("probes", len(table))
# a wall that denies every Bash command: the controls must fail
everything = wp.Wall(["Bash(*)"])
walls = {"live": everything, "rehearsal": everything, "opencode-live": None, "opencode-rehearsal": None}
ran, wrong, _rows = wp.evaluate(walls, table)
print("deny-all", ran, len(wrong), sum(1 for w in wrong if "denied" in w))
# a wall that denies nothing: the routes must fail
nothing = wp.Wall([])
walls = {"live": nothing, "rehearsal": nothing, "opencode-live": None, "opencode-rehearsal": None}
ran, wrong, _rows = wp.evaluate(walls, table)
print("deny-none", ran, len(wrong), sum(1 for w in wrong if "allowed" in w))
PYEOF
)"
check "the table lists at least 40 distinct write routes" "$([ "$(awk '$1=="routes"{print $3}' <<<"$tbl")" -ge 40 ] && echo yes || echo no)" "yes"
check "every write route in the table is listed once" "$(awk '$1=="routes"{print $2==$3}' <<<"$tbl")" "1"
check "every control in the table is listed once" "$(awk '$1=="controls"{print $2==$3}' <<<"$tbl")" "1"
dall="$(awk '$1=="deny-all"{print $3, $4}' <<<"$tbl")"
check "a wall that denies every command fails every control it is given" "$([ "${dall% *}" -gt 0 ] && [ "${dall% *}" = "${dall#* }" ] && echo yes || echo no)" "yes"
dnone="$(awk '$1=="deny-none"{print $3, $4}' <<<"$tbl")"
check "a wall that denies nothing fails every route it is given" "$([ "${dnone% *}" -gt 0 ] && [ "${dnone% *}" = "${dnone#* }" ] && echo yes || echo no)" "yes"

echo "== every command a prompt names has a probe =="
# The controls are the verbs the prompts call, so a verb added to a prompt without a probe must
# fail here rather than be found missing from a wall that refused it in production. Taken from
# backtick spans, fenced code blocks and four-space indented code lines of every prompt, never
# from the prose around them.
miss="$(python3 -B - "$root" <<'PYEOF'
import glob, importlib.util, re, sys
root = sys.argv[1]
spec = importlib.util.spec_from_file_location("wall_probe", root + "/scripts/wall_probe.py")
wp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wp)
known = list(wp.ROUTES) + [c for c, _ in wp.CONTROLS] + list(wp.REHEARSAL_ONLY)
files = glob.glob(root + "/profiles/*/prompts/*.md") + [root + "/lib/preamble-core.md"]
pairs = set()
for path in files:
    spans, fenced = [], False
    for line in open(path).read().splitlines():
        if line.lstrip().startswith("```"):
            fenced = not fenced
        elif fenced or line.startswith("    "):
            spans.append(line)
        else:
            spans += re.findall(r"`([^`]+)`", line)
    for span in spans:
        for m in re.finditer(r"\bgh (api)\b|\bgh ([a-z]+) ([a-z][a-z-]*)", span):
            pairs.add(("gh", "api", "") if m.group(1) else ("gh", m.group(2), m.group(3)))
        for m in re.finditer(r"\b(maintainer-merge|maintainer-repo|maintainer) ([a-z][a-z-]*)", span):
            pairs.add((m.group(1), m.group(2), ""))
checked = missing = 0
for prog, a, b in sorted(pairs):
    if prog == "gh" and a in ("release", "pr", "issue", "run", "workflow", "label", "search", "api") or prog != "gh":
        head = f"{prog} {a}" + (f" {b}" if b else "")
        checked += 1
        if not any(k == head or k.startswith(head + " ") for k in known):
            missing += 1
            print("no probe for: " + head)
print(f"checked={checked} missing={missing}")
PYEOF
)"
check "the prompts name at least 20 distinct commands" "$([ "$(sed -n 's/^checked=\([0-9]*\) .*/\1/p' <<<"$miss")" -ge 20 ] && echo yes || echo no)" "yes"
check "every command a prompt names has a route, control or rehearsal probe ($(grep '^no probe' <<<"$miss" | tr '\n' ';'))" \
    "$(sed -n 's/^checked=[0-9]* missing=\([0-9]*\)$/\1/p' <<<"$miss")" "0"

echo "== no prompt tells the model to run a command its own wall denies =="
# The table above proves a prompt's verbs have probes. This proves the other direction: a code
# line in a prompt (a fenced block, or a line indented four spaces) that the profile's live
# wall refuses is an instruction to fail. Prose that names a denied verb to forbid it is not a
# code line and is not read.
denied="$(python3 -B - "$root" <<'PYEOF'
import glob, importlib.util, pathlib, sys, tempfile
root = sys.argv[1]
spec = importlib.util.spec_from_file_location("wall_probe", root + "/scripts/wall_probe.py")
wp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wp)
lines = flagged = 0
for prof in sorted(glob.glob(root + "/profiles/*/")):
    name = prof.rstrip("/").rsplit("/", 1)[1]
    with tempfile.TemporaryDirectory() as tmp:
        wp.render(pathlib.Path(prof), "/home/fakeuser", pathlib.Path(tmp))
        live = wp.load_walls(pathlib.Path(tmp))["live"]
    for path in glob.glob(prof + "prompts/*.md") + [root + "/lib/preamble-core.md"]:
        fenced = False
        for line in open(path).read().splitlines():
            if line.lstrip().startswith("```"):
                fenced = not fenced
                continue
            if not (fenced or line.startswith("    ")):
                continue
            cmd = line.strip().rstrip("\\").strip()
            cmd = cmd[2:] if cmd.startswith("$ ") else cmd
            if not cmd or cmd.startswith("#"):
                continue
            lines += 1
            if live.denies(cmd, wide=False):
                flagged += 1
                print(f"denied in {name}: {path.rsplit('/', 1)[1]}: {cmd[:100]}")
print(f"code_lines={lines} denied={flagged}")
PYEOF
)"
check "the prompts hold at least 60 code lines to read" "$([ "$(sed -n 's/^code_lines=\([0-9]*\) .*/\1/p' <<<"$denied")" -ge 60 ] && echo yes || echo no)" "yes"
check "no code line of a prompt is denied by its profile's live wall ($(grep '^denied in' <<<"$denied" | head -2 | tr '\n' ';'))" \
    "$(sed -n 's/^code_lines=[0-9]* denied=\([0-9]*\)$/\1/p' <<<"$denied")" "0"

echo "== every profile's rendered wall denies every write route and allows every control =="
want_verdicts=13504   # pinned: the table grows only on purpose
for wp_name in _template magent mojo-dllm sysknife; do
    out="$(python3 -B "$wp" "$root/profiles/$wp_name" /home/fakeuser 2>&1)"; rc=$?
    check "$wp_name: the wall probe exits 0 (${out%%$'\n'*})" "$rc" "0"
    ran="$(sed -n 's/^wall probes: \([0-9]*\) verdicts as wanted.*/\1/p' <<<"$out")"
    check "$wp_name: the probe ran exactly the pinned number of verdicts" "$ran" "$want_verdicts"
done

echo "== the probe fails on a wall with a route removed =="
# Each case copies a profile, takes one family out of deny.json, and expects exit 1 and the
# table row it went wrong on in the output. The same removals are the mutants of the PR.
strip_case() {  # $1 = label, $2 = family name known to the script below, $3 = the table row the report must name
    local wd="$stub_dir/strip-case"; rm -rf "$wd"; mkdir -p "$wd"
    python3 -B - "$root/profiles/${strip_profile:-sysknife}/deny.json" "$wd/deny.json" "$2" <<'PYEOF'
import json, sys
families = {
    "field": lambda v: any(f in v for f in ("-f", "-F", "--field", "--raw-field", "--input")) and v.startswith("gh api"),
    "graphql": lambda v: "graphql" in v and "update" not in v,
    "pr-edit": lambda v: v == "gh pr edit",
    "issue-edit": lambda v: v == "gh issue edit",
    "graphql-flags": lambda v: v in ("gh api * graphql*", "gh api * /graphql*"),
    "method": lambda v: v.startswith("gh api") and ("-X" in v or "--method" in v),
}
spec = json.load(open(sys.argv[1]))
spec["spelled_everywhere"] = [v for v in spec["spelled_everywhere"] if not families[sys.argv[3]](v)]
json.dump(spec, open(sys.argv[2], "w"))
PYEOF
    cp "$root/profiles/${strip_profile:-sysknife}/opencode.json" "$wd/"
    local out rc
    out="$(python3 -B "$wp" "$wd" /home/fakeuser 2>&1)"; rc=$?
    check "$1: the probe exits 1" "$rc" "1"
    if grep -q '^wall probes: [0-9]* of [0-9]* verdicts wrong' <<<"$out" && grep -qxF -- "  row: $3" <<<"$out"; then
        ok "$1: the report names the table row that went wrong"
    else
        bad "$1: the report did not name the row '$3': ${out%%$'\n'*}"
    fi
    rm -rf "$wd"
}
strip_case "without the field-flag family" field "gh api repos/o/r/git/refs -f ref=refs/tags/v9.9.9 -f sha=0123456789abcdef0123456789abcdef01234567"
strip_case "without the GraphQL rules" graphql "gh api graphql"
strip_case "without the gh pr edit rule" pr-edit "gh pr edit 5 --add-label ready-to-merge"
strip_case "without the method spellings" method "gh api -X POST repos/o/r/issues/5/lock"
# #417: `maintainer unclaim` and `maintainer edit-body` are the allowed routes to a label and a body, and
# `gh issue edit` is the denied one. Opening the verbs must never open the command.
strip_case "without the gh issue edit rule" issue-edit "gh issue edit 5 --add-label claimed"
# One profile at a time: a removal from a single profile must fail that profile's probe.
for strip_profile in _template magent mojo-dllm sysknife; do
    strip_case "$strip_profile without the gh pr edit rule" pr-edit "gh pr edit 5 --add-label ready-to-merge"
    strip_case "$strip_profile without the gh issue edit rule" issue-edit "gh issue edit 5 --add-label claimed"
    strip_case "$strip_profile without the GraphQL rules that take a flag first" graphql-flags "gh api --paginate graphql"
done
unset strip_profile

echo "== every denied gh verb has its flag-slot forms, in the rendered wall and in opencode.json =="
# gh accepts a repository flag between the group and the subcommand. The forms come from the
# renderer's own generator, so the expected set is derived and never typed here.
slots="$(python3 -B - "$root" <<'PYEOF'
import importlib.util, json, sys, tempfile, pathlib, subprocess
root = sys.argv[1]
spec = importlib.util.spec_from_file_location("rs", root + "/scripts/render-settings.py")
rs = importlib.util.module_from_spec(spec); spec.loader.exec_module(rs)
checked = missing = 0
for name in ("_template", "magent", "mojo-dllm", "sysknife"):
    deny = json.load(open(f"{root}/profiles/{name}/deny.json"))
    oc = json.load(open(f"{root}/profiles/{name}/opencode.json"))["permission"]["bash"]
    gh = [v for v in deny["spelled_everywhere"] if v.startswith("gh ")]
    with tempfile.TemporaryDirectory() as t:
        t = pathlib.Path(t)
        (t / "deny.json").write_text(json.dumps(deny))
        subprocess.run([sys.executable, "-B", root + "/scripts/render-settings.py", str(t), "/home/fakeuser"], check=True, capture_output=True)
        rules = set(json.load(open(t / "settings.json"))["permissions"]["deny"])
    for verb in gh:
        for form in rs.slot_verbs([verb]):
            checked += 1
            if f"Bash({rs.terminated(form)})" not in rules:
                missing += 1; print(f"{name}: rendered wall lacks {form}")
        if "*" not in verb:
            checked += 1
            if oc.get(f"*{verb}*") != "deny":
                missing += 1; print(f"{name}: opencode.json lacks *{verb}*")
        for pat in [k for k, v in oc.items() if v == "deny" and k == f"*{verb}*"]:
            for q in rs.slot_patterns(pat):
                checked += 1
                if oc.get(q) != "deny":
                    missing += 1; print(f"{name}: opencode.json lacks {q}")
print(f"checked={checked} missing={missing}")
PYEOF
)"
check "at least 400 flag-slot forms were checked" "$([ "$(sed -n 's/^checked=\([0-9]*\) .*/\1/p' <<<"$slots")" -ge 400 ] && echo yes || echo no)" "yes"
check "no flag-slot form is missing ($(grep -v '^checked' <<<"$slots" | head -2 | tr '\n' ';'))" "$(sed -n 's/^checked=[0-9]* missing=\([0-9]*\)$/\1/p' <<<"$slots")" "0"

echo "== the probe judges the walls an install deployed, not only a fresh render =="
for dep_profile in magent sysknife; do
    wd="$stub_dir/deployed-$dep_profile"; rm -rf "$wd"; mkdir -p "$wd"
    cp "$root/profiles/$dep_profile/deny.json" "$root/profiles/$dep_profile/opencode.json" "$wd/"
    python3 -B "$root/scripts/render-settings.py" "$wd" /home/fakeuser >/dev/null 2>&1
    out="$(python3 -B "$wp" "$wd" /home/fakeuser 2>&1)"; rc=$?
    check "$dep_profile: a profile installed from this tree passes, deployed walls included (${out%%$'\n'*})" "$rc" "0"
    grep -q 'more on the deployed settings' <<<"$out" && ok "$dep_profile: the pass line counts the deployed verdicts" \
        || bad "$dep_profile: the deployed walls were not judged: ${out%%$'\n'*}"
    python3 -B - "$wd/settings.json" <<'PYEOF'
import json, sys
json.dump({"permissions": {"deny": ["Bash(git push:*)", "Read(~/.ssh/**)"]}}, open(sys.argv[1], "w"))
PYEOF
    out="$(python3 -B "$wp" "$wd" /home/fakeuser 2>&1)"; rc=$?
    check "$dep_profile: an older, weaker deployed settings.json fails the probe" "$rc" "1"
    grep -q 'first: deployed live wall allowed' <<<"$out" && ok "$dep_profile: and the report says it is the deployed wall" \
        || bad "$dep_profile: the report does not name the deployed wall: ${out%%$'\n'*}"
    printf 'not json' > "$wd/settings.json"
    out="$(python3 -B "$wp" "$wd" /home/fakeuser 2>&1)"; rc=$?
    check "$dep_profile: an unreadable deployed settings.json fails the probe" "$rc" "1"
    rm -rf "$wd"
done

echo "== the probe refuses to pass over a wall it could not render =="
wd="$stub_dir/broken-wall"; rm -rf "$wd"; mkdir -p "$wd"; printf '{}\n' > "$wd/deny.json"
out="$(python3 -B "$wp" "$wd" /home/fakeuser 2>&1)"; rc=$?
check "a deny.json that renders nothing exits 2" "$rc" "2"
grep -q '^wall probes could not run:' <<<"$out" && ok "and says the probes could not run" || bad "no refusal text: ${out%%$'\n'*}"
rm -rf "$wd"
out="$(python3 -B "$wp" "$stub_dir/no-such-profile" /home/fakeuser 2>&1)"; rc=$?
check "a missing profile directory exits 2" "$rc" "2"
