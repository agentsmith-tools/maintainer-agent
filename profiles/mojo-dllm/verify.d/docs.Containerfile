# Verify-suite image for the mojo-dllm docs suite (docs.sh beside this file).
#
# CI's docs checks, at CI's versions: markdownlint-cli2 at the pin
# .github/workflows/ci.yml installs (`npm install --global markdownlint-cli2@0.23.2`)
# under node 22, which is what CI's setup-node installs, and python 3.13 for
# scripts/bench_table.py, which CI runs under .python-version. trixie carries
# python 3.13; bookworm carries 3.11.
#
# The version is written to /opt/mojo-verify/markdownlint-cli2, and docs.sh
# refuses a tree whose CI installs another one. Move both together.
#
# markdownlint runs with --config /opt/mojo-verify/.markdownlint-cli2.jsonc,
# which holds main's .markdownlint.json from the commit below as its rules and
# names no customRules, markdownItPlugins or outputFormatters module. The same
# commit pins the python and mojo images. docs.sh refuses a tree whose root
# .markdownlint.json is not this copy, and a tree carrying any other
# markdownlint configuration.
#
# Build it with the command maintainer-doctor prints. This is the only step with
# network access; the suite itself runs with --network=none.
FROM docker.io/library/node:22-trixie-slim
ARG MARKDOWNLINT_CLI2=0.23.2
RUN apt-get update -y \
 && apt-get install -y --no-install-recommends python3 \
 && rm -rf /var/lib/apt/lists/* \
 && npm install --global "markdownlint-cli2@${MARKDOWNLINT_CLI2}" \
 && npm cache clean --force \
 && mkdir -p /opt/mojo-verify \
 && printf '%s\n' "${MARKDOWNLINT_CLI2}" > /opt/mojo-verify/markdownlint-cli2
ARG MOJO_DLLM_COMMIT=af20e01a7da0b5fceb86a1076bba3abbfbd2a82c
ADD --checksum=sha256:26d103b9d848c7dfa9c0cf0d0ed744ff738b970b9126a8c21ed436eee51549c8 https://raw.githubusercontent.com/dllm-labs/mojo-dllm/${MOJO_DLLM_COMMIT}/.markdownlint.json /opt/mojo-verify/markdownlint.json
RUN chmod 0644 /opt/mojo-verify/markdownlint.json \
 && python3 -c 'import json; rules = json.load(open("/opt/mojo-verify/markdownlint.json")); json.dump({"config": rules, "customRules": [], "markdownItPlugins": []}, open("/opt/mojo-verify/.markdownlint-cli2.jsonc", "w"), indent=2)' \
 && chmod 0644 /opt/mojo-verify/.markdownlint-cli2.jsonc \
 && printf '%s\n' "${MOJO_DLLM_COMMIT}" > /opt/mojo-verify/commit
