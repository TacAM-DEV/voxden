#!/usr/bin/env bash
# Builds the Stream Deck plugin for Windows and Linux (OpenDeck) into dist/streamdeck.
set -euo pipefail
cd "$(dirname "$0")"
./dev.sh sh -euc '
  cargo build --locked --release -p voxden-streamdeck
  cargo build --locked --release -p voxden-streamdeck --target x86_64-pc-windows-gnu
  version=$(sed -n "s/^version = \"\(.*\)\"/\1/p" Cargo.toml)
  name=io.github.tacam-dev.voxden.sdPlugin
  rm -rf dist/streamdeck && mkdir -p dist/streamdeck/$name
  cp -r streamdeck/* dist/streamdeck/$name/
  cp LICENSE dist/streamdeck/$name/LICENSE.txt
  sed -i "s/@VERSION@/$version/" dist/streamdeck/$name/manifest.json
  cp /cache/target/release/voxden-streamdeck dist/streamdeck/$name/
  cp /cache/target/x86_64-pc-windows-gnu/release/voxden-streamdeck.exe dist/streamdeck/$name/
  cd dist/streamdeck
  python3 -m zipfile -c VoxDen.streamDeckPlugin $name
  rm -r $name
  x86_64-w64-mingw32-objdump -p /cache/target/x86_64-pc-windows-gnu/release/voxden-streamdeck.exe | grep "DLL Name"'
ls -lh dist/streamdeck
