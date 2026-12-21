#!/usr/bin/env bash
# Packs the Linux client from dist/linux into dist/linux/VoxDen-x86_64.AppImage: one file that
# runs on most Linux desktops without installing. Run build-linux.sh first.
set -euo pipefail
cd "$(dirname "$0")"
[ -x dist/linux/voxden ] || { echo "dist/linux/voxden is missing: run ./build-linux.sh" >&2; exit 1; }
./dev.sh sh -euc '
  # Pinned, and checked against the digests GitHub shows for these releases.
  tool=appimagetool-1.9.1-x86_64.AppImage
  tool_sha=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
  runtime=runtime-20251108-x86_64
  runtime_sha=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
  tools=/cache/appimage
  mkdir -p $tools
  fetch() { # NAME URL SHA256
    if [ ! -f "$tools/$1" ]; then
      curl -fsSL -o "$tools/$1.part" "$2"
      echo "$3  $tools/$1.part" | sha256sum -c --quiet
      mv "$tools/$1.part" "$tools/$1"
    fi
    echo "$3  $tools/$1" | sha256sum -c --quiet
  }
  fetch $tool https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage $tool_sha
  fetch $runtime https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 $runtime_sha
  chmod +x $tools/$tool

  app=/tmp/VoxDen.AppDir
  rm -rf $app && mkdir -p $app/usr/bin $app/usr/share/icons/hicolor/256x256/apps
  cp dist/linux/voxden $app/usr/bin/
  cp assets/logo.png $app/voxden.png
  cp assets/logo.png $app/usr/share/icons/hicolor/256x256/apps/voxden.png
  ln -s usr/bin/voxden $app/AppRun
  cat > $app/voxden.desktop <<EOF
[Desktop Entry]
Type=Application
Name=VoxDen
Comment=Voice chat for gaming communities
Exec=voxden
Icon=voxden
Categories=Network;Chat;
Terminal=false
EOF
  # Docker has no FUSE: the tool unpacks itself instead.
  ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 $tools/$tool --no-appstream \
    --runtime-file $tools/$runtime $app dist/linux/VoxDen-x86_64.AppImage >/tmp/appimagetool.log 2>&1 \
    || { cat /tmp/appimagetool.log; exit 1; }
'
ls -lh dist/linux/VoxDen-x86_64.AppImage
