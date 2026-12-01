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
