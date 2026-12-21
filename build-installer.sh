#!/usr/bin/env bash
# Builds the Windows installer dist/windows/VoxDen-setup.exe from dist/windows/voxden.exe
# (run ./build-windows.sh first). Only Docker is needed.
set -euo pipefail
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -f dist/windows/voxden.exe ] || { echo "dist/windows/voxden.exe is missing: run ./build-windows.sh" >&2; exit 1; }
docker image inspect voxden-installer >/dev/null 2>&1 || docker build -t voxden-installer -f docker/installer.Dockerfile docker
mkdir -p dist/installer
./dev.sh sh -c 'python3 release/licenses.py' > dist/installer/THIRD-PARTY.txt
cp LICENSE dist/installer/LICENSE.txt
cp dist/windows/voxden.exe dist/installer/
# Notepad and the license page expect Windows line ends.
sed -i 's/\r\?$/\r/' dist/installer/*.txt
docker run --rm -u "$(id -u):$(id -g)" -v "$PWD:/work" voxden-installer \
  makensis -V2 -NOCD -DVERSION="$version" -DSOURCE=dist/installer -DOUTFILE=dist/windows/VoxDen-setup.exe installer/voxden.nsi
ls -lh dist/windows/VoxDen-setup.exe
