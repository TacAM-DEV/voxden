#!/usr/bin/env bash
# Tests everything and packs all downloads of a release into dist/release.
# It publishes nothing.
set -euo pipefail
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -f "release/notes-$version.md" ] || { echo "release/notes-$version.md is missing" >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "There are changes that are not committed." >&2; exit 1; }

./dev.sh cargo fmt --check
./dev.sh cargo clippy -q --locked --workspace --all-targets -- -D warnings
./dev.sh cargo test -q --locked --workspace
./build-windows.sh
./build-installer.sh
./build-linux.sh
./build-appimage.sh
./build-streamdeck.sh

./dev.sh sh -euc '
  version=$1
  rm -rf dist/release && mkdir -p dist/release/tmp
  python3 release/licenses.py > dist/release/tmp/THIRD-PARTY.txt
  cd dist/release/tmp
  # pack NAME TEXT PROGRAM
  pack() {
    mkdir "$1"
    cp "../../$3" THIRD-PARTY.txt "$1/"
    cp ../../../LICENSE "$1/LICENSE.txt"
    sed "s/@VERSION@/$version/" "../../../release/$2" > "$1/README.txt"
  }
  pack "VoxDen-$version-windows" client.txt windows/voxden.exe
  pack "VoxDen-$version-linux" client.txt linux/voxden
  pack "VoxDen-server-$version-windows" server.txt windows/voxden-server.exe
  pack "VoxDen-server-$version-linux" server.txt linux/voxden-server
  for dir in *-windows; do
    # Notepad and friends expect Windows line ends.
    sed -i "s/\$/\r/" "$dir"/*.txt
    python3 -m zipfile -c "../$dir.zip" "$dir"
  done
  for dir in *-linux; do
    tar czf "../$dir.tar.gz" --owner=0 --group=0 "$dir"
  done
  # What running clients load to update themselves.
  cp ../../windows/VoxDen-setup.exe "../VoxDen-$version-setup.exe"
  cp ../../windows/voxden.exe "../voxden-$version-windows.exe"
  cp ../../linux/voxden "../voxden-$version-linux"
  cp ../../linux/VoxDen-x86_64.AppImage "../VoxDen-$version-x86_64.AppImage"
  cp ../../streamdeck/VoxDen.streamDeckPlugin "../VoxDen-$version.streamDeckPlugin"
  cd .. && rm -r tmp' sh "$version"
release/sign-update.sh "$version" dist/release
(cd dist/release && sha256sum VoxDen* voxden* update.txt > SHA256SUMS)
ls -lh dist/release
echo
echo "Release text: release/notes-$version.md. Nothing has been published."
