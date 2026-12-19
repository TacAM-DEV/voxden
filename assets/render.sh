#!/usr/bin/env bash
# Renders logo.png and logo.ico from logo.svg. Run it after changing the logo.
set -euo pipefail
cd "$(dirname "$0")"
docker run --rm -v "$PWD:/assets" -w /assets alpine:3 sh -euc "
  apk add -q rsvg-convert imagemagick
  for s in 16 24 32 48 256; do rsvg-convert -w \$s -h \$s logo.svg -o /tmp/\$s.png; done
  magick /tmp/16.png /tmp/24.png /tmp/32.png /tmp/48.png /tmp/256.png logo.ico
  cp /tmp/256.png logo.png
  chown $(id -u):$(id -g) logo.png logo.ico"
