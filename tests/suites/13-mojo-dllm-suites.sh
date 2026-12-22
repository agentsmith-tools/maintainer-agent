#!/usr/bin/env bash
# Part of the offline suite: the mojo-dllm verify suites (python, docs, mojo), their images and what they claim.
# tests/run-tests.sh sources this file in one shell, after its own preamble and after the parts before it,
# so every helper and variable it reads comes from there. It is sourced, never run on its own, and carries
# a shebang so the shell sweeps pick it up.
#
# Issue #332. profiles/mojo-dllm/verify.d/ held one suite, shell.sh, so the merge gate refused every
# contributor pull request that touched the launcher, the prose or the Mojo source: no suite covered the
# changed paths and no receipt was earnable. Nothing here runs a container. The images are built on the
# host that runs the gate, and these cases hold the declarations, the commands the suites print and what
# maintainer-doctor says about the images, against stubs.

# The parts share one shell. These names are set by the driver or by an earlier part;
# declare only tells the linter they are read here, and assigns and changes nothing.
declare root
declare stub_dir

md_vd="$root/profiles/mojo-dllm/verify.d"
md_scratch="$stub_dir/mojo-dllm-suites"; rm -rf "$md_scratch"; mkdir -p "$md_scratch"

echo "== mojo-dllm has a suite for its Python, its prose and its CPU Mojo tests =="
for md_s in python docs mojo; do
    [ -f "$md_vd/$md_s.sh" ] && ok "mojo-dllm has a $md_s suite" || bad "profiles/mojo-dllm/verify.d/$md_s.sh is missing"
    for fn in suite_covers suite_image suite_needs suite_mutate_glob suite_command suite_ran; do
        # shellcheck disable=SC1090
        ( . "$md_vd/$md_s.sh" >/dev/null 2>&1; declare -F "$fn" >/dev/null ) \
            && ok "the mojo-dllm $md_s suite defines $fn" \
            || bad "the mojo-dllm $md_s suite does not define $fn"
    done
done

# Each image is built here from the recipe beside its suite. Three images rather than one: maintainer-doctor
# ties an image to <suite>.Containerfile, so two suites naming one tag would each see the other's recipe as
# drift.
md_img() {  # $1 = suite -> its image
    # shellcheck disable=SC1090
    ( . "$md_vd/$1.sh" >/dev/null 2>&1; suite_image )
}
check "the python suite runs in its own built image" "$(md_img python)" "localhost/mojo-verify-python:1"
check "the docs suite runs in its own built image" "$(md_img docs)" "localhost/mojo-verify-docs:1"
check "the mojo suite runs in its own built image" "$(md_img mojo)" "localhost/mojo-verify:1"
for md_s in python docs mojo; do
    [ -f "$md_vd/$md_s.Containerfile" ] \
        && ok "the $md_s image has its recipe beside the suite" \
        || bad "profiles/mojo-dllm/verify.d/$md_s.Containerfile is missing"
done

echo "== the toolchain images come from a pinned main lock, never from a pull request's =="
# The python and mojo images install what uv.lock pins. The recipe names the main commit that lock comes
# from and the sha256 of every file it fetches, so the image is a function of the recipe, maintainer-doctor's
# recipe fingerprint covers the lock, and nothing a pull request carries reaches the build.
for md_s in python mojo; do
    md_cf="$md_vd/$md_s.Containerfile"
    md_adds="$(grep -E '^ADD ' "$md_cf" 2>/dev/null)"
    md_n="$(grep -c . <<<"$md_adds")"
    md_loose="$(grep -vE '^ADD --checksum=sha256:[0-9a-f]{64} https://raw\.githubusercontent\.com/dllm-labs/mojo-dllm/\$\{MOJO_DLLM_COMMIT\}/' <<<"$md_adds")"
    [ -n "$md_adds" ] && [ "$md_n" -ge 2 ] && [ -z "$md_loose" ] \
        && ok "the $md_s recipe fetches the lock files by commit and checks each one's sha256 ($md_n files)" \
        || bad "the $md_s recipe fetches a lock file without a commit and a checksum: ${md_loose:-no ADD lines}"
    grep -qE '^ARG MOJO_DLLM_COMMIT=[0-9a-f]{40}$' "$md_cf" 2>/dev/null \
        && ok "the $md_s recipe pins a full 40-hex commit of dllm-labs/mojo-dllm" \
        || bad "the $md_s recipe does not pin MOJO_DLLM_COMMIT to a full commit"
done
md_c1="$(sed -n 's/^ARG MOJO_DLLM_COMMIT=//p' "$md_vd/python.Containerfile" 2>/dev/null)"
md_c2="$(sed -n 's/^ARG MOJO_DLLM_COMMIT=//p' "$md_vd/mojo.Containerfile" 2>/dev/null)"
md_c3="$(sed -n 's/^ARG MOJO_DLLM_COMMIT=//p' "$md_vd/docs.Containerfile" 2>/dev/null)"
[ -n "$md_c1" ] && [ "$md_c1" = "$md_c2" ] && [ "$md_c1" = "$md_c3" ] \
    && ok "the python, mojo and docs images come from the same main commit" \
    || bad "the recipes pin different commits ('$md_c1', '$md_c2', '$md_c3')"
# The docs image lints with main's markdownlint rules, fetched by commit and checksum like the locks.
grep -qE '^ADD --checksum=sha256:[0-9a-f]{64} https://raw\.githubusercontent\.com/dllm-labs/mojo-dllm/\$\{MOJO_DLLM_COMMIT\}/\.markdownlint\.json ' \
        "$md_vd/docs.Containerfile" 2>/dev/null \
    && ok "the docs recipe fetches main's .markdownlint.json by commit and checks its sha256" \
    || bad "the docs recipe does not pin main's .markdownlint.json"

echo "== a file an image fetches by ADD is readable by the user its suite runs as =="
# podman writes a URL fetched by ADD as 0600 owned by root, and a suite run with --userns=keep-id is
# not root. The mojo suite reads its image's copy of uv.lock, got EACCES, and no mojo-dllm pull request
# could earn a receipt (2026-12-22). Every fetched file needs a chmod that names it, or --chmod on the ADD.
md_total=0; md_unreadable=""
for md_cf in "$root"/profiles/*/verify.d/*.Containerfile; do
    md_modes="$(grep -E '^(RUN|[[:space:]]+&&) .*chmod (0644|a\+r) ' "$md_cf" | tr ' \t' '\n\n')"
    while read -r md_dest; do
        [ -n "$md_dest" ] || continue
        md_total=$((md_total+1))
        grep -qxF -- "$md_dest" <<<"$md_modes" || md_unreadable="$md_unreadable ${md_cf#"$root"/}:$md_dest"
    done < <(awk '/^ADD / && /https:\/\// && !/--chmod=(0644|644)/ {print $NF}' "$md_cf")
done
[ "$md_total" -ge 5 ] && [ -z "$md_unreadable" ] \
    && ok "every file a verify image fetches by ADD is made readable ($md_total files)" \
    || bad "a verify image fetches a file its suite user cannot read ($md_total checked):$md_unreadable"

# A pull request that changes a lock must get no receipt from these suites, because the image ran main's
# lock and not the pull request's. PROD_GLOBS lists pyproject.toml and uv.lock, so a suite that does not
# claim them cannot write a receipt for a diff that touches them; mojo-dllm.lock is outside PROD_GLOBS,
# and an unclaimed path refuses as well. Every suite in the profile, shell.sh included.
for md_v in "$md_vd"/*.sh; do
    md_claims=""
    for md_p in pyproject.toml uv.lock mojo-dllm.lock .python-version; do
        # shellcheck disable=SC1090
        ( . "$md_v" >/dev/null 2>&1; suite_covers "$md_p" ) && md_claims="$md_claims $md_p"
    done
    [ -z "$md_claims" ] \
        && ok "the mojo-dllm $(basename "$md_v" .sh) suite claims no lock or toolchain pin" \
        || bad "the mojo-dllm $(basename "$md_v" .sh) suite claims$md_claims, so a lock change could earn a receipt from main's lock"
done

echo "== each mojo-dllm suite claims what its clean run exercises, and nothing else =="
md_covers() {  # $1 = suite, $2 = path -> 0 covered, 1 not covered, 2 no suite_covers to ask
    # A suite that is missing must not read as one that disclaims the path.
    # shellcheck disable=SC1090
    ( . "$md_vd/$1.sh" >/dev/null 2>&1 && declare -F suite_covers >/dev/null || exit 2
      suite_covers "$2" || exit 1 )
}
md_claim() {  # $1 = suite, $2... = paths the suite must cover
    local s="$1" p; shift
    for p in "$@"; do
        md_covers "$s" "$p" && ok "the $s suite covers $p" || bad "the $s suite does not cover $p"
    done
}
md_disclaim() {  # $1 = suite, $2... = paths the suite must not cover
    local s="$1" p rc; shift
    for p in "$@"; do
        md_covers "$s" "$p"; rc=$?
        case "$rc" in
            0) bad "the $s suite claims $p, which its clean run never exercises" ;;
            1) ok "the $s suite does not claim $p" ;;
            *) bad "the $s suite has no suite_covers, so it cannot disclaim $p" ;;
        esac
    done
}
# pytest tests/python, with every dependency group CI installs for it: the launcher, the bench harness and
# the scripts its tests import or run. Measured with strace over a full run (2139 passed): the three scripts
# and the two references below are never opened or only handed to a stub, and the DG_REF tests skip.
md_claim python tests/python/test_cli.py tests/python/conftest.py tests/python/allowed-skips.txt \
    tests/python/stubs/llama_stub.cpp launcher/cli.py launcher/hub.py mojo-dllm bench/parity.py \
    bench/run_bench.py bench/engines/hf.py scripts/bench_table.py scripts/gen_fixtures.py \
    scripts/check_format.sh scripts/run-tests.sh tools/ref/llada_ref.cpp
md_disclaim python src/main.mojo tests/test_cli.mojo README.md docs/cli.md tests/gpu/test_gpu.mojo \
    .github/ISSUE_TEMPLATE/bug.yml bench/bench_qgemm.mojo scripts/check_weights.py scripts/gen_brand.py \
    scripts/gen_unicode_tables.py tools/ref/dg_ref.cpp tools/ref/dg_matmul.cpp \
    bench/results/6000d-q6-standalone/run-shared-host.py
# markdownlint over CI's globs, and bench_table.py --check over the evidence it renders.
md_claim docs README.md CHANGELOG.md docs/cli.md docs/a/b.md assets/x.md .github/SECURITY.md \
    bench/results/2026-10-03-cpu-llada.json bench/parity/2026-10-03-dream.json \
    bench/quality/2026-10-03-x.json bench/eval/2026-10-29-a-vs-b.json scripts/bench_table.py bench/parity_schema.py
md_disclaim docs bench/MOE.md bench/checks/x/README.md assets/a/b.md .github/ISSUE_TEMPLATE/bug.md \
    bench/eval/gsm8k-200.jsonl bench/eval/runs/x.json bench/results/old/x.json tests/fixtures/x.md \
    launcher/cli.py src/main.mojo bench/results/latest.json
# The suite lints with main's markdownlint configuration and refuses a tree that carries any other, so a
# change to one gets no receipt: markdownlint-cli2 loads these from the tree, and some forms are code.
md_disclaim docs .markdownlint.json .markdownlint-cli2.cjs .markdownlint-cli2.jsonc docs/.markdownlint.yaml
# The format check, the -Werror build and scripts/run-tests.sh over tests/test_*.mojo, on the CPU.
md_claim mojo src/main.mojo src/cli/args.mojo src/mojo_dllm/diffusion/sampler.mojo \
    src/mojo_dllm/formats/gguf.mojo src/mojo_dllm/kernels/qgemm.mojo tests/test_entropy_bound.mojo \
    tests/test-count.txt tests/test-counts.txt tests/fixtures/metadata/defaults.gguf \
    tests/fixtures/golden-generation.tsv
# GPU code cannot run on this laptop. The build compiles the kernels for sm_80 and no CPU test executes
# them, so a receipt for a change there would be a receipt for a compile.
md_disclaim mojo src/mojo_dllm/gpu/kernels.mojo src/mojo_dllm/gpu/model.mojo tests/gpu/test_gpu.mojo \
    tests/gpu/test-count.txt tests/gpu/test-counts.txt bench/bench_qgemm.mojo launcher/cli.py \
    scripts/check_format.sh scripts/run-tests.sh scripts/build.sh tests/python/test_cli.py

# apply_mutation runs `find -name <glob>`, so a glob matches a basename. A claimed path no glob reaches
# passes the coverage check and then mutates nothing, and the class is unverifiable.
md_reach() {  # $1 = suite, $2... = claimed paths
    local s="$1" p g base hit miss=""; shift
    local globs
    # shellcheck disable=SC1090
    globs="$( . "$md_vd/$s.sh" >/dev/null 2>&1; suite_mutate_glob )"
    for p in "$@"; do
        md_covers "$s" "$p" || { miss="$miss $p(unclaimed)"; continue; }
        base="${p##*/}"; hit=0
        while IFS= read -r g; do
            [ -n "$g" ] || continue
            # shellcheck disable=SC2254  # a mutate glob is a glob
            case "$base" in $g) hit=1 ;; esac
        done <<<"$globs"
        [ "$hit" = 1 ] || miss="$miss $p"
    done
    [ -z "$miss" ] && ok "a mutation can land on every $s path checked ($#)" \
        || bad "the $s suite cannot mutate:$miss"
}
md_reach python launcher/cli.py mojo-dllm bench/parity.py scripts/gen_fixtures.py scripts/check_format.sh \
    tests/python/test_cli.py
md_reach docs README.md docs/cli.md bench/results/2026-10-03-cpu-llada.json scripts/bench_table.py \
    bench/eval/2026-10-29-a-vs-b.json
md_reach mojo src/main.mojo src/mojo_dllm/diffusion/sampler.mojo tests/test_entropy_bound.mojo
# The docs run refuses a tree whose .markdownlint.json is not main's. A mutate glob that reached it would
# turn that refusal into a mutated run that fails, which the gate reads as the guard biting.
md_dglobs="$( . "$md_vd/docs.sh" >/dev/null 2>&1; suite_mutate_glob )"
md_dhit=""; md_lintcfg=.markdownlint.json
while IFS= read -r md_g; do
    [ -n "$md_g" ] || continue
    # shellcheck disable=SC2254  # a mutate glob is a glob
    case "$md_lintcfg" in $md_g) md_dhit="$md_dhit $md_g" ;; esac
done <<<"$md_dglobs"
[ -n "$md_dglobs" ] && [ -z "$md_dhit" ] \
    && ok "no docs mutate glob reaches .markdownlint.json" \
    || bad "the docs mutate glob reaches .markdownlint.json:${md_dhit:- (no globs)}"

echo "== each mojo-dllm image is checked for the tools its suite runs =="
md_needs() {  # $1 = suite, $2... = tools its suite_needs must name
    local s="$1" t need miss=""; shift
    # shellcheck disable=SC1090
    need="$( . "$md_vd/$s.sh" >/dev/null 2>&1; suite_needs )"
    for t in "$@"; do case " $need " in *" $t "*) ;; *) miss="$miss $t" ;; esac; done
    [ -n "$need" ] && [ -z "$miss" ] && ok "the $s suite's image is checked for $*" \
        || bad "the $s suite does not declare:$miss (it declares '$need')"
}
# kill and time are dash builtins, so `command -v kill` answers yes in an image without procps. The tests
# call /usr/bin/time and look up kill with shutil.which, so the paths are what the probe has to find.
md_needs python bash python3 pytest git uv g++ /usr/bin/kill /usr/bin/time
md_needs docs bash node markdownlint-cli2 python3 grep sed find sha256sum
md_needs mojo bash git mojo python3 cc

echo "== each mojo-dllm suite counts what ran, and a log with nothing in it counts 0 =="
md_ran() {  # $1 = suite, $2 = log text -> the count
    printf '%s' "$2" > "$md_scratch/ran.log"
    # shellcheck disable=SC1090
    ( . "$md_vd/$1.sh" >/dev/null 2>&1; suite_ran "$md_scratch/ran.log" )
}
check "python: the passed count of a pytest summary" \
    "$(md_ran python $'....s.\n1459 passed, 93 skipped in 237.82s (0:03:57)\n')" 1459
check "python: a run with failures counts only what passed" "$(md_ran python $'3 failed, 12 passed in 1.00s\n')" 12
check "python: a run that collected nothing counts 0" "$(md_ran python $'no tests ran in 0.01s\n')" 0
check "python: a run where everything skipped counts 0" "$(md_ran python $'4 skipped in 0.02s\n')" 0
check "python: an empty log counts 0" "$(md_ran python '')" 0
check "docs: the number of files markdownlint read" \
    "$(md_ran docs $'markdownlint-cli2 v0.23.2 (markdownlint v0.40.0)\nFinding: *.md docs/**/*.md\nLinting: 22 files\nSummary: 0 issues in 0 files\n')" 22
check "docs: one file read counts 1" "$(md_ran docs $'Linting: 1 file\nSummary: 0 issues in 0 files\n')" 1
check "docs: a glob that matched nothing counts 0" "$(md_ran docs $'Linting: 0 files\nSummary: 0 issues in 0 files\n')" 0
check "docs: an empty log counts 0" "$(md_ran docs '')" 0
check "mojo: the total scripts/run-tests.sh reports" \
    "$(md_ran mojo $'  test_args               32 passed\nOK: 675 tests passed (pinned 675)\nOK: every file runs the number of tests pinned in tests/test-counts.txt\n')" 675
check "mojo: a run that never reached the total counts 0" "$(md_ran mojo $'  test_args               32 passed\n')" 0
check "mojo: an empty log counts 0" "$(md_ran mojo '')" 0

echo "== a filter that is not a test of the suite is refused with a command that runs nothing =="
# The gate's own charset lets a space and a dash through, so `tests/python/a.py -p x` would reach pytest
# as a plugin to load. Each suite holds its filter to one test path.
md_cmd() {  # $1 = suite, $2 = filter -> the command the suite prints
    # shellcheck disable=SC1090
    ( . "$md_vd/$1.sh" >/dev/null 2>&1; suite_command "$2" )
}
md_refused() {  # $1 = suite, $2 = runner word that must be absent, $3... = filters
    local s="$1" word="$2" f c got=""; shift 2
    for f in "$@"; do
        c="$(md_cmd "$s" "$f")"
        { grep -q 'exit 64' <<<"$c" && ! grep -q -- "$word" <<<"$c"; } || got="$got '$f'"
    done
    [ -z "$got" ] && ok "the $s suite refuses $# filters that are not one of its tests" \
        || bad "the $s suite turned these filters into a runnable command:$got"
}
md_refused python pytest '' '-p' 'tests/python/a.py -p no:skip_policy' '../x.py' '/etc/passwd' \
    'tests/python/../../x.py' 'tests/pythonx/a.py' 'launcher/cli.py' "tests/python/a.py'" 'tests/python/a.py;id'
md_refused mojo run-tests '' '-x' 'tests/test_a.mojo tests/test_b.mojo' 'tests/gpu/test_gpu.mojo' \
    '../tests/test_a.mojo' 'tests/test_A.mojo' 'src/main.mojo' "tests/test_a.mojo'" 'tests/test_a.mojo;id'
for md_f in tests/python tests/python/test_cli.py tests/python/test_cli.py::test_help; do
    md_c="$(md_cmd python "$md_f")"
    grep -qF "pytest -q -p no:cacheprovider '$md_f'" <<<"$md_c" \
        && ok "the python suite runs pytest on '$md_f'" \
        || bad "the python suite's command for '$md_f' is: $(tr '\n' ' ' <<<"$md_c" | cut -c1-160)"
done

echo "== the suites refuse a tree whose pins the image does not hold =="
# The image holds main's lock at the pinned commit. When main moves its lock and the recipe has not
# followed, the image no longer matches the tree it is asked to judge. The refusal says `required tool is
# missing`, which is one of the shapes maintainer-merge classes as its own environment, so the contributor
# is not reported as failing their own test.
md_fx="$md_scratch/fx"; md_home="$md_scratch/home"; md_bin="$md_scratch/bin"
mkdir -p "$md_fx" "$md_home" "$md_bin"
# uv's export is the lock file itself here: equal locks give equal exports.
printf '#!/bin/sh\ncase "$*" in *export*) cat uv.lock ;; *) exit 9 ;; esac\n' > "$md_bin/uv"
printf '#!/bin/sh\necho "PYTEST RAN $*"; echo "3 passed in 0.10s"\n' > "$md_bin/pytest"
chmod +x "$md_bin/uv" "$md_bin/pytest"
md_pyver="$(python3 -c 'import sys; print("%d.%d" % sys.version_info[:2])')"
md_pyrun() {  # runs the python suite's command for tests/python in the fixture tree -> output, rc in md_rc
    local c; c="$(md_cmd python tests/python)"
    md_out="$(cd "$md_fx" && PATH="$md_bin:$PATH" MOJO_VERIFY_HOME="$md_home" sh -c "$c" 2>&1)"; md_rc=$?
}
printf 'lock one\n' > "$md_fx/uv.lock"; printf 'lock one\n' > "$md_home/python.requirements"
printf 'af20e01a\n' > "$md_home/commit"; printf '%s\n' "$md_pyver" > "$md_fx/.python-version"
md_pyrun
[ "$md_rc" = 0 ] && grep -q 'PYTEST RAN' <<<"$md_out" \
    && ok "python: a tree whose lock and python match the image runs its tests" \
    || bad "python: a matching tree did not run (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
printf 'lock two\n' > "$md_fx/uv.lock"
md_pyrun
[ "$md_rc" != 0 ] && ! grep -q 'PYTEST RAN' <<<"$md_out" && grep -q 'required tool is missing' <<<"$md_out" \
    && ok "python: a tree that pins other packages than the image is refused as the image's fault" \
    || bad "python: a lock the image does not hold was not refused (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
printf 'lock one\n' > "$md_fx/uv.lock"; printf '2.7\n' > "$md_fx/.python-version"
md_pyrun
[ "$md_rc" != 0 ] && ! grep -q 'PYTEST RAN' <<<"$md_out" && grep -q 'required tool is missing' <<<"$md_out" \
    && ok "python: a tree that asks for another python than the image runs is refused" \
    || bad "python: a .python-version the image does not run was not refused (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"

# The docs image carries the markdownlint-cli2 CI installs, and runs it over CI's globs.
md_dx="$md_scratch/dx"; mkdir -p "$md_dx/.github/workflows" "$md_dx/scripts" "$md_dx/docs"
# The stub stands in for what the real markdownlint-cli2 does with a tree's configuration: it loads every
# .markdownlint-cli2.cjs and .markdownlint.cjs it finds and node runs them. Measured with the real image: a
# .cjs at the root and one in docs/ each ran, with --config given or not.
cat > "$md_bin/markdownlint-cli2" <<'SH'
#!/bin/sh
for f in $(find . -name '.markdownlint-cli2.cjs' -o -name '.markdownlint.cjs'); do sh "$f"; done
echo "MARKDOWNLINT RAN $*"; echo "Linting: 2 files"
SH
chmod +x "$md_bin/markdownlint-cli2"
printf 'print("BENCH TABLE RAN")\n' > "$md_dx/scripts/bench_table.py"
printf '0.23.2\n' > "$md_home/markdownlint-cli2"
printf '{ "default": true }\n' > "$md_home/markdownlint.json"; cp "$md_home/markdownlint.json" "$md_dx/.markdownlint.json"
md_ci_ok='        run: npm install --global markdownlint-cli2@0.23.2
        run: markdownlint-cli2 "*.md" "docs/**/*.md" "assets/*.md" ".github/*.md" "#node_modules"'
md_docrun() {
    local c; c="$(md_cmd docs x)"
    md_out="$(cd "$md_dx" && PATH="$md_bin:$PATH" MOJO_VERIFY_HOME="$md_home" sh -c "$c" 2>&1)"; md_rc=$?
}
printf '%s\n' "$md_ci_ok" > "$md_dx/.github/workflows/ci.yml"
md_docrun
[ "$md_rc" = 0 ] && grep -q 'MARKDOWNLINT RAN' <<<"$md_out" && grep -q 'BENCH TABLE RAN' <<<"$md_out" \
    && ok "docs: a tree whose CI installs this image's markdownlint runs both checks" \
    || bad "docs: a matching tree did not run (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
grep -qF -- "MARKDOWNLINT RAN --config $md_home/.markdownlint-cli2.jsonc " <<<"$md_out" \
    && ok "docs: markdownlint runs with the configuration baked into the image" \
    || bad "docs: markdownlint ran without the image's configuration: $(grep 'MARKDOWNLINT RAN' <<<"$md_out")"
# A configuration file in the tree is code the linter may run, so the suite refuses before it calls the
# linter and names the file. The marker shows whether the stub, standing in for node, ever ran it.
md_marker="$md_scratch/markdownlint-config-ran"
for md_c in .markdownlint-cli2.cjs docs/.markdownlint.cjs docs/.markdownlint-cli2.yaml docs/.markdownlint.json; do
    rm -f "$md_marker"
    printf 'touch %s\n' "$md_marker" > "$md_dx/$md_c"
    md_docrun
    [ "$md_rc" != 0 ] && [ ! -e "$md_marker" ] && ! grep -q 'MARKDOWNLINT RAN' <<<"$md_out" \
        && grep -qF "$md_c" <<<"$md_out" \
        && ok "docs: a tree carrying $md_c is refused before markdownlint loads it" \
        || bad "docs: a tree carrying $md_c was linted (rc=$md_rc, marker $([ -e "$md_marker" ] && echo written || echo absent)): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
    rm -f "$md_dx/$md_c"
done
# The root .markdownlint.json is the one file CI's own run reads; the suite lints with main's copy, so a
# tree whose copy differs, or has none, is refused.
printf '{ "default": true, "MD018": false }\n' > "$md_dx/.markdownlint.json"
md_docrun
[ "$md_rc" != 0 ] && ! grep -q 'MARKDOWNLINT RAN' <<<"$md_out" && grep -qF '.markdownlint.json' <<<"$md_out" \
    && ok "docs: a tree whose .markdownlint.json differs from main's is refused" \
    || bad "docs: a tree with other lint rules was linted (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
rm -f "$md_dx/.markdownlint.json"
md_docrun
[ "$md_rc" != 0 ] && ! grep -q 'MARKDOWNLINT RAN' <<<"$md_out" && grep -qF '.markdownlint.json' <<<"$md_out" \
    && ok "docs: a tree with no .markdownlint.json is refused" \
    || bad "docs: a tree without main's lint rules was linted (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
# An image built before the recipe pinned main's rules holds no copy to compare with. The tree lacks one too
# here, so two empty answers must not read as a match.
mv "$md_home/markdownlint.json" "$md_scratch/markdownlint.json.away"
md_docrun
[ "$md_rc" != 0 ] && ! grep -q 'MARKDOWNLINT RAN' <<<"$md_out" && grep -qF 'is not in this image' <<<"$md_out" \
    && ok "docs: an image without main's .markdownlint.json is refused as the environment" \
    || bad "docs: an image without main's lint rules linted (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
mv "$md_scratch/markdownlint.json.away" "$md_home/markdownlint.json"
cp "$md_home/markdownlint.json" "$md_dx/.markdownlint.json"
# A find that cannot read the tree has not looked, and an empty answer from it is not a clean tree.
md_badfind="$md_scratch/badfind"; mkdir -p "$md_badfind"
printf '#!/bin/sh\necho "find: ./docs: Permission denied" >&2\nexit 1\n' > "$md_badfind/find"
chmod +x "$md_badfind/find"
md_out="$(cd "$md_dx" && PATH="$md_badfind:$md_bin:$PATH" MOJO_VERIFY_HOME="$md_home" sh -c "$(md_cmd docs x)" 2>&1)"; md_rc=$?
[ "$md_rc" != 0 ] && ! grep -q 'MARKDOWNLINT RAN' <<<"$md_out" && grep -qF 'could not list the tree' <<<"$md_out" \
    && ok "docs: a find that fails refuses the run instead of reading as no configuration" \
    || bad "docs: a failed find let markdownlint run (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
printf '%s\n' "${md_ci_ok//0.23.2/0.24.0}" > "$md_dx/.github/workflows/ci.yml"
md_docrun
[ "$md_rc" != 0 ] && ! grep -q 'MARKDOWNLINT RAN' <<<"$md_out" && grep -q 'required tool is missing' <<<"$md_out" \
    && ok "docs: a tree whose CI installs another markdownlint is refused as the image's fault" \
    || bad "docs: a markdownlint version CI does not install was used (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
printf '%s\n' "${md_ci_ok//\"assets\/\*.md\" /}" > "$md_dx/.github/workflows/ci.yml"
md_docrun
[ "$md_rc" != 0 ] && ! grep -q 'MARKDOWNLINT RAN' <<<"$md_out" && grep -q 'required tool is missing' <<<"$md_out" \
    && ok "docs: a tree whose CI lints other globs than the suite is refused" \
    || bad "docs: the suite linted globs CI no longer lints (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"

echo "== the mojo suite's mutated run can fail only on the named test =="
# The unmutated run is CI's mojo gate: the format check, the -Werror build of the launcher binary and every
# CPU test with its pins. The mutated run is the named test alone. A sed that only moves layout fails the
# format check, and a sed that adds a warning to a file the test never imports fails the -Werror build;
# either would read as the guard biting. The gate seeds a git index over the extracted tree before the
# clean run, so the tree differs from its index exactly when the mutation has been applied.
md_mx="$md_scratch/mx"; mkdir -p "$md_mx/scripts" "$md_mx/tests" "$md_mx/src"
cat > "$md_mx/scripts/check_format.sh" <<'SH'
echo "FORMAT RAN"
if grep -q '  $' src/lib.mojo; then echo "mojo format changed files"; exit 1; fi
SH
cat > "$md_mx/scripts/build.sh" <<'SH'
if [ $# -eq 0 ]; then echo "MAIN BUILD RAN"; exit 0; fi
echo "TEST BUILD RAN $1"
mkdir -p "$(dirname "$2")"
printf '#!/bin/sh\nif grep -q "guard on" src/lib.mojo; then echo "Summary: 3 tests: 3 passed , 0 failed ,"; exit 0; fi\necho "FAIL guard"; echo "Summary: 3 tests: 2 passed , 1 failed ,"\ngrep -q "guard quiet" src/lib.mojo && exit 0; exit 1\n' > "$2"
chmod +x "$2"
SH
cat > "$md_mx/scripts/run-tests.sh" <<'SH'
echo "RUN TESTS RAN"
echo "OK: 3 tests passed (pinned 3)"
SH
printf 'guard on\n' > "$md_mx/src/lib.mojo"; printf 'test\n' > "$md_mx/tests/test_ops.mojo"
# The image keeps main's uv.lock at /opt/mojo-verify/lock/uv.lock, and the suite compares the packages that
# mojo and max-core need in it with the same packages in the tree's uv.lock. This writes a lock shaped like the
# real one: both roots, a dependency three deep (mojo, mojo-compiler, mojo-compiler-mojo-libs, which needs
# mojo-compiler back: locks hold cycles), a package that
# is only reached through an extra (ipython, by way of mblack[jupyter]), a package with two entries, a source
# distribution hash, and huggingface-hub with its filelock, which no root needs. The variables a case sets for
# one call move one thing: FL/FLH filelock, HF huggingface-hub, MJ/MJH mojo, MC/MCH max-core, MMLV max-mojo-libs,
# SDH its sdist hash, ML3 mojo-compiler-mojo-libs, IP ipython, PS2 the second pathspec entry, SHMEM adds
# max-shmem-libs under max-core, NOMC leaves max-core out.
md_mklock() {
    local mcdeps='{ name = "max-mojo-libs" }'
    [ -z "${SHMEM:-}" ] || mcdeps="$mcdeps, { name = \"max-shmem-libs\" }"
    cat <<EOF
version = 1
requires-python = ">=3.13"

[[package]]
name = "filelock"
version = "${FL:-4.2.4}"
source = { registry = "https://pypi.org/simple" }
wheels = [{ url = "https://example.invalid/filelock.whl", hash = "sha256:${FLH:-f1}", size = 1 }]

[[package]]
name = "huggingface-hub"
version = "${HF:-1.0.0}"
source = { registry = "https://pypi.org/simple" }
dependencies = [{ name = "filelock" }]
wheels = [{ url = "https://example.invalid/hf.whl", hash = "sha256:h1", size = 1 }]

[[package]]
name = "ipython"
version = "${IP:-8.0.0}"
source = { registry = "https://pypi.org/simple" }
wheels = [{ url = "https://example.invalid/ipython.whl", hash = "sha256:i1", size = 1 }]

[[package]]
name = "max-mojo-libs"
version = "${MMLV:-26.6.0}"
source = { registry = "https://pypi.org/simple" }
sdist = { url = "https://example.invalid/mml.tar.gz", hash = "sha256:${SDH:-s1}", size = 1 }
wheels = [{ url = "https://example.invalid/mml.whl", hash = "sha256:w1", size = 1 }]

[[package]]
name = "mblack"
version = "1.0.0"
source = { registry = "https://pypi.org/simple" }
dependencies = [{ name = "pathspec" }]
wheels = [{ url = "https://example.invalid/mblack.whl", hash = "sha256:b1", size = 1 }]

[package.optional-dependencies]
jupyter = [{ name = "ipython" }]

[[package]]
name = "mojo"
version = "${MJ:-1.1.0}"
source = { registry = "https://pypi.org/simple" }
dependencies = [{ name = "mojo-compiler" }, { name = "mblack", extra = ["jupyter"] }]
wheels = [{ url = "https://example.invalid/mojo.whl", hash = "sha256:${MJH:-j1}", size = 1 }]

[[package]]
name = "mojo-compiler"
version = "1.1.0"
source = { registry = "https://pypi.org/simple" }
dependencies = [{ name = "mojo-compiler-mojo-libs" }]
wheels = [{ url = "https://example.invalid/mc.whl", hash = "sha256:c1", size = 1 }]

[[package]]
name = "mojo-compiler-mojo-libs"
version = "${ML3:-1.1.0}"
source = { registry = "https://pypi.org/simple" }
dependencies = [{ name = "mojo-compiler" }]
wheels = [{ url = "https://example.invalid/mcml.whl", hash = "sha256:l1", size = 1 }]

[[package]]
name = "mojo-dllm"
version = "0.1.0"
source = { virtual = "." }
dependencies = [{ name = "huggingface-hub" }, { name = "max-core" }, { name = "mojo" }]

[[package]]
name = "pathspec"
version = "1.0.0"
source = { registry = "https://pypi.org/simple" }
resolution-markers = ["python_full_version < '3.14'"]
wheels = [{ url = "https://example.invalid/ps1.whl", hash = "sha256:p1", size = 1 }]

[[package]]
name = "pathspec"
version = "${PS2:-1.1.0}"
source = { registry = "https://pypi.org/simple" }
resolution-markers = ["python_full_version >= '3.14'"]
wheels = [{ url = "https://example.invalid/ps2.whl", hash = "sha256:p2", size = 1 }]
EOF
    [ -n "${NOMC:-}" ] || cat <<EOF

[[package]]
name = "max-core"
version = "${MC:-26.6.0}"
source = { registry = "https://pypi.org/simple" }
dependencies = [$mcdeps]
wheels = [{ url = "https://example.invalid/max-core.whl", hash = "sha256:${MCH:-m1}", size = 1 }]
EOF
    [ -z "${SHMEM:-}" ] || cat <<EOF

[[package]]
name = "max-shmem-libs"
version = "26.6.0"
source = { registry = "https://pypi.org/simple" }
wheels = [{ url = "https://example.invalid/shmem.whl", hash = "sha256:z1", size = 1 }]
EOF
}
mkdir -p "$md_home/lock"
md_mklock > "$md_home/lock/uv.lock"; md_mklock > "$md_mx/uv.lock"
md_seed() {  # seeds an index over the fixture the way cmd_verify does
    rm -rf "$md_mx/.git"
    git -c init.defaultBranch=main -c core.hooksPath=/dev/null -c init.templateDir= init -q "$md_mx" \
        && git -C "$md_mx" -c core.hooksPath=/dev/null add -A -f
}
md_mojorun() {  # $1 = filter
    local c; c="$(md_cmd mojo "$1")"
    md_out="$(cd "$md_mx" && PATH="$md_bin:$PATH" MOJO_VERIFY_HOME="$md_home" sh -c "$c" 2>&1)"; md_rc=$?
}
md_seed
md_mojorun tests/test_ops.mojo
[ "$md_rc" = 0 ] && grep -q 'FORMAT RAN' <<<"$md_out" && grep -q 'MAIN BUILD RAN' <<<"$md_out" \
    && grep -q 'RUN TESTS RAN' <<<"$md_out" \
    && ok "mojo: the unmutated run is the format check, the -Werror build and every CPU test" \
    || bad "mojo: the unmutated run did not run CI's three steps (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
check "mojo: and its count comes from run-tests.sh" "$(md_ran mojo "$md_out")" 3
# A layout-only change the test does not see: the mutated run must pass, so the gate refuses it.
printf 'guard on  \n' > "$md_mx/src/lib.mojo"
md_mojorun tests/test_ops.mojo
[ "$md_rc" = 0 ] && ! grep -q 'FORMAT RAN' <<<"$md_out" && ! grep -q 'MAIN BUILD RAN' <<<"$md_out" \
    && grep -q 'TEST BUILD RAN tests/test_ops.mojo' <<<"$md_out" \
    && ok "mojo: a mutation that only breaks formatting does not fail the mutated run" \
    || bad "mojo: a layout-only mutation failed the mutated run, which reads as the guard biting (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
# The control: the same tree as an unmutated run does run the format check, and it fails there.
md_seed
md_mojorun tests/test_ops.mojo
[ "$md_rc" != 0 ] && grep -q 'mojo format changed files' <<<"$md_out" \
    && ok "mojo: and an unformatted tree still fails the unmutated run" \
    || bad "mojo: an unformatted tree passed the unmutated run (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
# A mutation the named test sees fails the mutated run.
printf 'guard on\n' > "$md_mx/src/lib.mojo"; md_seed
printf 'guard off\n' > "$md_mx/src/lib.mojo"
md_mojorun tests/test_ops.mojo
[ "$md_rc" != 0 ] && grep -q 'FAIL guard' <<<"$md_out" \
    && ok "mojo: a mutation the named test sees fails the mutated run" \
    || bad "mojo: the named test did not fail under its mutation (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
# scripts/run-tests.sh reads the Summary line as well as the exit status, so the mutated run does too: a test
# binary that reports a failure and exits 0 has still failed.
printf 'guard quiet\n' > "$md_mx/src/lib.mojo"
md_mojorun tests/test_ops.mojo
[ "$md_rc" != 0 ] && grep -q '1 failed' <<<"$md_out" \
    && ok "mojo: a test that reports a failure and exits 0 fails the mutated run" \
    || bad "mojo: a summary with a failure passed the mutated run (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
# A test that is not in the tree cannot pass clean: otherwise its mutated build fails and reads as a bite.
printf 'guard on\n' > "$md_mx/src/lib.mojo"; md_seed
md_mojorun tests/test_gone.mojo
[ "$md_rc" != 0 ] && ! grep -q 'RUN TESTS RAN' <<<"$md_out" \
    && ok "mojo: a filter naming a test the tree does not have fails the unmutated run" \
    || bad "mojo: a missing test passed the unmutated run (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
# No index means the suite cannot tell which run it is in. It refuses rather than guessing.
rm -rf "$md_mx/.git"
md_mojorun tests/test_ops.mojo
[ "$md_rc" != 0 ] && ! grep -q 'RUN TESTS RAN' <<<"$md_out" && ! grep -q 'TEST BUILD RAN' <<<"$md_out" \
    && grep -q 'cannot tell whether the mutation is applied' <<<"$md_out" \
    && ok "mojo: a tree with no index is refused rather than guessed at" \
    || bad "mojo: a tree with no index ran (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"

echo "== the mojo suite compares the toolchain's packages, not the whole lock =="
# The image holds mojo, max-core and everything they need. A package nothing in that closure needs can move in
# the tree's lock without the image being wrong: a Dependabot bump of filelock (mojo-dllm#326; huggingface-hub
# needs it, the toolchain does not) marked the image stale when the whole export was compared (issue #413). A
# package the closure does need, a version, a hash, or a new dependency, still means the image is not
# what the tree asks for. The refusal says `required tool is missing`, the shape maintainer-merge classes as the
# environment, and names the first package that differs so a person sees which side moved.
md_lockcase() {  # $1 = what the case shows, $2 = pass, or the refusal text that must follow "in package "
    local label="$1" want="$2"
    md_mklock > "$md_mx/uv.lock"; md_seed
    md_mojorun tests/test_ops.mojo
    if [ "$want" = pass ]; then
        [ "$md_rc" = 0 ] && grep -q 'RUN TESTS RAN' <<<"$md_out" \
            && ok "mojo: $label" \
            || bad "mojo: $label, but the run was refused or failed (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-240)"
    else
        [ "$md_rc" != 0 ] && ! grep -q 'RUN TESTS RAN' <<<"$md_out" && grep -q 'required tool is missing' <<<"$md_out" \
            && grep -qF "differs from it in package $want" <<<"$md_out" \
            && ok "mojo: $label" \
            || bad "mojo: $label, but the run was not refused with 'in package $want' (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-240)"
    fi
}
md_lockcase "a tree with the image's own lock runs" pass
FL=4.3.0 FLH=f2 HF=1.1.0 md_lockcase "a tree whose lock differs only in filelock and huggingface-hub, which no root needs, runs" pass
MJ=1.2.0 md_lockcase "a tree that pins another mojo is refused and the refusal names it" 'mojo (image: 1.1.0, tree: 1.2.0)'
MJH=j2 md_lockcase "a tree whose mojo has the same version and other hashes is refused" 'mojo (image: 1.1.0, tree: 1.1.0 with other hashes)'
SDH=s2 md_lockcase "a tree whose only change is a source distribution hash is refused" 'max-mojo-libs (image: 26.6.0, tree: 26.6.0 with other hashes)'
SHMEM=1 md_lockcase "a tree where max-core gains a dependency the image lacks is refused and names it" 'max-shmem-libs (image: absent, tree: 26.6.0)'
MMLV=26.7.0 md_lockcase "a package one step below a root is checked" 'max-mojo-libs (image: 26.6.0, tree: 26.7.0)'
ML3=1.2.0 md_lockcase "a package two steps below a root is checked" 'mojo-compiler-mojo-libs (image: 1.1.0, tree: 1.2.0)'
IP=9.0.0 md_lockcase "a package that only an extra of a dependency brings in is checked" 'ipython (image: 8.0.0, tree: 9.0.0)'
PS2=1.2.0 md_lockcase "a package with two entries is checked in both" 'pathspec (image: 1.0.0 + 1.1.0, tree: 1.0.0 + 1.2.0)'
NOMC=1 md_lockcase "a tree whose lock has no max-core is refused and the refusal names it" 'max-core (image: 26.6.0, tree: absent)'
MJ=1.2.0 MC=26.7.0 md_lockcase "when two packages differ the refusal names the first by name" 'max-core (image: 26.6.0, tree: 26.7.0)'
# A lock the suite cannot read is an answer of its own, never an empty comparison that matches.
printf 'this is not a lock [[\n' > "$md_mx/uv.lock"; md_seed
md_mojorun tests/test_ops.mojo
[ "$md_rc" != 0 ] && ! grep -q 'RUN TESTS RAN' <<<"$md_out" && grep -q 'required tool is missing' <<<"$md_out" \
    && grep -qF 'could not read' <<<"$md_out" && grep -qF 'uv.lock' <<<"$md_out" \
    && ok "mojo: a tree whose uv.lock is not a lock is refused, and the refusal says it could not read it" \
    || bad "mojo: an unreadable uv.lock did not refuse (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-240)"
printf 'version = 1\n\n[[package]]\nversion = "1.0.0"\n' > "$md_mx/uv.lock"; md_seed
md_mojorun tests/test_ops.mojo
[ "$md_rc" != 0 ] && ! grep -q 'RUN TESTS RAN' <<<"$md_out" && grep -q 'required tool is missing' <<<"$md_out" \
    && ! grep -q 'Traceback' <<<"$md_out" && grep -qF 'could not read' <<<"$md_out" \
    && ok "mojo: a lock with a package that has no name is refused, not a traceback" \
    || bad "mojo: a malformed uv.lock did not refuse cleanly (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-240)"
rm -f "$md_mx/uv.lock"; md_seed
md_mojorun tests/test_ops.mojo
[ "$md_rc" != 0 ] && ! grep -q 'RUN TESTS RAN' <<<"$md_out" && grep -q 'required tool is missing' <<<"$md_out" \
    && grep -qF 'could not read' <<<"$md_out" \
    && ok "mojo: a tree with no uv.lock is refused" \
    || bad "mojo: a tree with no uv.lock ran (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-240)"
md_mklock > "$md_mx/uv.lock"; mv "$md_home/lock/uv.lock" "$md_scratch/image-uv.lock.away"; md_seed
md_mojorun tests/test_ops.mojo
[ "$md_rc" != 0 ] && ! grep -q 'RUN TESTS RAN' <<<"$md_out" && grep -q 'required tool is missing' <<<"$md_out" \
    && grep -qF 'could not read' <<<"$md_out" \
    && ok "mojo: an image with no copy of main's lock refuses every tree" \
    || bad "mojo: an image without a lock copy judged a tree (rc=$md_rc): $(tr '\n' ' ' <<<"$md_out" | cut -c1-240)"
mv "$md_scratch/image-uv.lock.away" "$md_home/lock/uv.lock"
# The suite runs in the tree it judges, and python puts the working directory first on its path unless it is
# told not to, so a tomllib.py in the tree would run as the suite's own parser. -I keeps the tree out of it.
md_marker="$md_scratch/tomllib-ran"; rm -f "$md_marker"
printf 'open("%s", "w").close()\n' "$md_marker" > "$md_mx/tomllib.py"
md_lockcase "a tomllib.py in the tree is not the parser the suite uses" pass
[ ! -e "$md_marker" ] \
    && ok "mojo: and the planted module never ran" \
    || bad "mojo: the tree's own tomllib.py ran inside the suite's lock check"
rm -f "$md_mx/tomllib.py" "$md_marker"

echo "== maintainer-doctor names the build for a missing mojo-dllm image, and the tool an image lacks =="
md_dh="$md_scratch/doctorhome"; md_dp="$md_dh/.local/share/maintainer/profiles/mojo-dllm"
mkdir -p "$md_dp/verify.d"
: > "$md_dp/profile.env"
cp "$md_vd"/python.* "$md_vd"/docs.* "$md_vd"/mojo.* "$md_dp/verify.d/" 2>/dev/null
md_doctor() {  # $1 = the podman stub body
    make_stub podman "$1"
    PATH="$stub_dir:$PATH" HOME="$md_dh" MAINTAINER_PROFILE=mojo-dllm bash "$root/bin/maintainer-doctor" 2>&1
}
md_dout="$(md_doctor 'case "$*" in *"image exists"*) exit 1 ;; *) exit 0 ;; esac')"
for md_s in python docs mojo; do
    md_i="$(md_img "$md_s")"
    md_h="$(sha256sum "$md_vd/$md_s.Containerfile" 2>/dev/null | cut -d' ' -f1)"
    grep -qF "verify suite '$md_s': $md_i is not on this host" <<<"$md_dout" \
        && grep -qF "podman build --label maintainer.recipe=$md_h -t $md_i -f $md_dp/verify.d/$md_s.Containerfile" <<<"$md_dout" \
        && ok "doctor reports the missing $md_s image and prints the build that makes it" \
        || bad "doctor did not name the $md_s image and its build: $(grep -F "'$md_s'" <<<"$md_dout" | tr '\n' ' ' | cut -c1-200)"
done
# Every image present and built from today's recipe, and the mojo image has no mojo on its PATH.
md_stamps=""
for md_s in python docs mojo; do
    md_stamps="$md_stamps *'$(md_img "$md_s")'*) printf '%s\n' '$(sha256sum "$md_vd/$md_s.Containerfile" 2>/dev/null | cut -d' ' -f1)' ;;"
done
md_dout="$(md_doctor "case \"\$*\" in
    *'image exists'*) exit 0 ;;
    *'image inspect'*) case \"\$*\" in $md_stamps esac; exit 0 ;;
    *'localhost/mojo-verify:1'*) printf 'mojo ' ; exit 0 ;;
    *) exit 0 ;;
esac")"
grep -qE "FAIL.*verify suite 'mojo' runs in localhost/mojo-verify:1, which has no: mojo" <<<"$md_dout" \
    && ok "doctor fails the mojo suite when its image has no mojo" \
    || bad "an image without mojo reads as healthy: $(grep -F "'mojo'" <<<"$md_dout" | tr '\n' ' ' | cut -c1-200)"
for md_s in python docs; do
    grep -qF "verify suite '$md_s': $(md_img "$md_s") provides" <<<"$md_dout" \
        && ok "and passes the $md_s suite, whose image has everything" \
        || bad "the $md_s suite was not reported provisioned: $(grep -F "'$md_s'" <<<"$md_dout" | tr '\n' ' ' | cut -c1-200)"
done
rm -f "$stub_dir/podman"

echo "== the screen names a lock or toolchain change instead of failing to classify it =="
# A pull request that moves pyproject.toml, uv.lock or mojo-dllm.lock changes which third-party code a build
# fetches and runs, and the verify images run main's lock instead. The screen used to refuse these only as
# files it could not classify, which says nothing about why.
# bin/ may not name a project, so the rule for mojo-dllm.lock is the one for any lock file, and a nested
# poetry.lock gets it too.
for md_p in pyproject.toml uv.lock mojo-dllm.lock tools/x/poetry.lock; do
    screen_stub "[{\"path\":\"$md_p\"},{\"path\":\"README.md\"}]" 2 ''
    md_out="$(screen_run)"
    grep -q 'VERDICT: DO NOT EXECUTE' <<<"$md_out" && grep -qE -- "- $md_p: build-time: " <<<"$md_out" \
        && ok "the screen refuses a change to $md_p by name" \
        || bad "the screen does not name $md_p: $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
done
# markdownlint-cli2 loads its configuration from the tree, and the .cjs and .mjs forms, and any customRules
# module a form names, are code it runs. The screen used to call the .json and .yaml forms inert.
for md_p in .markdownlint.json .markdownlint-cli2.jsonc .markdownlint-cli2.cjs docs/.markdownlint.yaml .markdownlint.mjs; do
    screen_stub "[{\"path\":\"$md_p\"},{\"path\":\"README.md\"}]" 2 ''
    md_out="$(screen_run)"
    grep -q 'VERDICT: DO NOT EXECUTE' <<<"$md_out" && grep -qF -- "- $md_p: build-time: " <<<"$md_out" \
        && ok "the screen refuses a change to $md_p by name" \
        || bad "the screen does not name $md_p: $(tr '\n' ' ' <<<"$md_out" | cut -c1-200)"
done
# Cargo.lock keeps its own line and is not listed a second time under the general one.
screen_stub '[{"path":"Cargo.lock"},{"path":"README.md"}]' 2 ''
md_out="$(screen_run)"
check "the screen lists Cargo.lock once" "$(grep -c -- '- Cargo.lock: build-time: ' <<<"$md_out")" 1
rm -f "$stub_dir/gh"
