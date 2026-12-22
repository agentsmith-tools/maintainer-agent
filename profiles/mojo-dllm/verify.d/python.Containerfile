# Verify-suite image for the mojo-dllm python suite (python.sh beside this file).
#
# The packages come from main's lock, never from a pull request's: the two files
# uv needs are fetched from the commit MOJO_DLLM_COMMIT names, each checked
# against its sha256, so the image is a function of this recipe and
# maintainer-doctor's recipe fingerprint covers the lock. python.sh refuses a
# tree whose uv.lock pins other packages than the image holds. When main moves
# its lock, move the commit and both checksums together; mojo.Containerfile
# pins the same commit.
#
# python 3.13 is .python-version. uv is CI's pin (setup-uv `version: "0.9.7"`).
# The three groups are what CI installs for tests/python across its two steps.
# git, g++, procps (kill) and time are what the tests run besides python; the
# CI runner has all four.
#
# Build it with the command maintainer-doctor prints. This is the only step with
# network access; the suite itself runs with --network=none.
FROM docker.io/library/python:3.13-slim
RUN pip install --no-cache-dir uv==0.9.7
ENV UV_PROJECT_ENVIRONMENT=/opt/mojo-verify/venv UV_PYTHON_DOWNLOADS=never UV_NO_CACHE=1
ARG MOJO_DLLM_COMMIT=e4d24a1a008e9ba07308bb207d7a6e8036959799
ADD --checksum=sha256:1bebc42990afa1b137c8410607080f93caa4a88ec636287fb60ee983dbddc6f1 https://raw.githubusercontent.com/dllm-labs/mojo-dllm/${MOJO_DLLM_COMMIT}/uv.lock /opt/mojo-verify/lock/uv.lock
ADD --checksum=sha256:7043b7fa3a8428d90caff623a4480e60c3f0ebcb0218d29ae464040ed3538000 https://raw.githubusercontent.com/dllm-labs/mojo-dllm/${MOJO_DLLM_COMMIT}/pyproject.toml /opt/mojo-verify/lock/pyproject.toml
# podman writes a URL fetched by ADD as 0600 owned by root; the suite runs as the host user.
RUN chmod 0644 /opt/mojo-verify/lock/uv.lock /opt/mojo-verify/lock/pyproject.toml
RUN cd /opt/mojo-verify/lock \
 && uv sync --frozen --no-install-project --only-group test --only-group fixtures --only-group lint \
      --python /usr/local/bin/python3.13 \
 && uv export --frozen --no-header --no-emit-project --only-group test --only-group fixtures --only-group lint \
      > /opt/mojo-verify/python.requirements \
 && printf '%s\n' "${MOJO_DLLM_COMMIT}" > /opt/mojo-verify/commit
RUN apt-get update -y \
 && apt-get install -y --no-install-recommends git g++ procps time \
 && rm -rf /var/lib/apt/lists/*
ENV PATH=/opt/mojo-verify/venv/bin:$PATH
