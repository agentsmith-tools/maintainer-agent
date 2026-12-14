# Verify-suite image for the magent rust suite (rust.sh beside this file).
#
# The toolchain is the version rust/Cargo.toml names as rust-version, which is also what CI installs for
# its rust job. rust.sh compares `rustc --version` with that line before it runs anything and refuses a
# tree that names another, so when main moves rust-version this recipe moves with it and the image is
# rebuilt; the offline suite fails first if the two disagree on main.
#
# The slim image carries cargo, rustc and the C compiler the linker needs. Running the whole workspace
# in it on 2026-12-14 showed what else the tests need, and each addition below is the program a test
# failed without:
#   - git and python3: the tests build real git repositories and run python3 helpers;
#   - procps, for /bin/kill: mx-ports signals a child's process group by running that program, and
#     mx-checks' stop_children test failed with "returned with the child still live" without it;
#   - systemd, for systemctl: mx-run's cadence gate asks the timer for its delay only when `systemctl` is
#     on PATH, and five lifecycle tests failed without it. The tests answer that call from a fake, so
#     the real program never runs; its presence is what they read.
# flock, bash and the coreutils come with the base. Nothing else is added: the dependencies come from
# `cargo fetch` against rust/Cargo.lock at verify time, never from this recipe.
#
# Build it with the command maintainer-doctor prints. This is the only step with network access besides
# the lockfile fetch; the suite itself runs with --network=none.
FROM docker.io/library/rust:1.97.1-slim-bookworm
RUN apt-get update -y \
 && apt-get install -y --no-install-recommends git python3 procps systemd ca-certificates \
 && rm -rf /var/lib/apt/lists/*
