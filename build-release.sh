#!/usr/bin/env bash
# Builds and packs the downloads of a release into dist/release, without update.txt, which
# release/sign.sh adds. It publishes nothing. GitHub runs this for every version tag.
set -euo pipefail
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -f "release/notes-$version.md" ] || { echo "release/notes-$version.md is missing" >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "There are changes that are not committed." >&2; exit 1; }

./build-windows.sh
./build-installer.sh
./build-linux.sh
./build-appimage.sh
./build-streamdeck.sh

./dev.sh sh -euc '
  version=$1
  rm -rf dist/release && mkdir -p dist/release/tmp
  cd dist/release/tmp
  # The server has no window that could show the licenses: they lie beside it.
  # pack NAME PROGRAM
  pack() {
    mkdir "$1"
    cp "../../$2" "$1/"
    cp ../../third-party.txt "$1/THIRD-PARTY.txt"
    cp ../../../LICENSE "$1/LICENSE.txt"
    sed "s/@VERSION@/$version/" ../../../release/server.txt > "$1/README.txt"
  }
  pack "VoxDen-server-$version-windows" windows/voxden-server.exe
  pack "VoxDen-server-$version-linux" linux/voxden-server
  # Notepad and friends expect Windows line ends.
  sed -i "s/\$/\r/" "VoxDen-server-$version-windows"/*.txt
  python3 -m zipfile -c "../VoxDen-server-$version-windows.zip" "VoxDen-server-$version-windows"
  tar czf "../VoxDen-server-$version-linux.tar.gz" --owner=0 --group=0 "VoxDen-server-$version-linux"
  cp ../../windows/VoxDen-setup.exe "../VoxDen-$version-setup.exe"
  cp ../../linux/VoxDen-x86_64.AppImage "../VoxDen-$version-x86_64.AppImage"
  cp ../../streamdeck/VoxDen.streamDeckPlugin "../VoxDen-$version.streamDeckPlugin"
  # What running clients load to update themselves.
  cp ../../windows/voxden.exe "../voxden-$version-windows.exe"
  cp ../../linux/voxden "../voxden-$version-linux"
  cd .. && rm -r tmp' sh "$version"
ls -lh dist/release
