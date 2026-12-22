#!/usr/bin/env bash
# Prints the text of a release: what to download, then what is new.
# Usage: release/text.sh VERSION
set -euo pipefail
version=$1
cd "$(dirname "$0")"
files=https://github.com/${GITHUB_REPOSITORY:-TacAM-DEV/voxden}/releases/download/v$version
sed "s|@FILES@|$files|g; s|@VERSION@|$version|g" downloads.md
cat "notes-$version.md"
