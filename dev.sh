#!/usr/bin/env bash
# Runs a command in the toolchain container, e.g. ./dev.sh cargo test
set -euo pipefail
cd "$(dirname "$0")"
docker image inspect voxden-dev >/dev/null 2>&1 || docker build -t voxden-dev -f docker/dev.Dockerfile docker
tty=(); [ -t 0 ] && tty=(-it)
exec docker run --rm "${tty[@]}" -u "$(id -u):$(id -g)" -e HOME=/tmp \
  -v "$PWD:/work" -v voxden-cache:/cache voxden-dev "$@"
