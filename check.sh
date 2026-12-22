#!/usr/bin/env bash
# What has to be fine before a change goes to main: format, warnings, tests.
# Usage: ./check.sh [lint|test], without anything both.
set -euo pipefail
cd "$(dirname "$0")"
what=${1:-all}
if [ "$what" != test ]; then
  ./dev.sh cargo fmt --check
  ./dev.sh cargo clippy -q --locked --workspace --all-targets -- -D warnings
fi
if [ "$what" != lint ]; then
  ./dev.sh cargo test -q --locked --workspace
fi
