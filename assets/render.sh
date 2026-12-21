#!/usr/bin/env bash
# Renders logo.png, logo.ico and the Stream Deck icon from logo.svg, and the tray icons from
# tray/*.svg. Run it after changing one of them.
set -euo pipefail
cd "$(dirname "$0")"
docker run --rm -v "$PWD:/assets" -v "$PWD/../streamdeck/images:/streamdeck" -w /assets alpine:3 sh -euc "
  apk add -q rsvg-convert imagemagick
  for s in 16 24 32 48 256; do rsvg-convert -w \$s -h \$s logo.svg -o /tmp/\$s.png; done
  magick /tmp/16.png /tmp/24.png /tmp/32.png /tmp/48.png /tmp/256.png logo.ico
  cp /tmp/256.png logo.png
  cp /tmp/256.png /streamdeck/plugin.png
  rsvg-convert -w 512 -h 512 logo.svg -o /streamdeck/plugin@2x.png
  for svg in tray/*.svg; do rsvg-convert -w 64 -h 64 \$svg -o \${svg%.svg}.png; done
  chown $(id -u):$(id -g) logo.png logo.ico /streamdeck/*.png tray/*.png"
