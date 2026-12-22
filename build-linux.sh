#!/usr/bin/env bash
# Builds client and server for Linux (x86-64, glibc 2.35 or newer) into dist/linux.
set -euo pipefail
cd "$(dirname "$0")"
release/licenses.sh
./dev.sh env VOXDEN_LICENSES=/work/dist/third-party.txt cargo build --locked --release -p voxden -p voxden-server
mkdir -p dist/linux
./dev.sh sh -c 'cp /cache/target/release/voxden /cache/target/release/voxden-server dist/linux/'
ls -lh dist/linux
