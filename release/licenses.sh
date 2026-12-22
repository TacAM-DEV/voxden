#!/usr/bin/env bash
# Writes the licenses of all libraries into dist/third-party.txt, which goes into the client.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p dist
./dev.sh python3 release/licenses.py > dist/third-party.new
# Left alone if nothing changed, so the client is not built again for nothing.
cmp -s dist/third-party.new dist/third-party.txt || cp dist/third-party.new dist/third-party.txt
rm dist/third-party.new
