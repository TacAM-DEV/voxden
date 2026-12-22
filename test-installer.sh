#!/usr/bin/env bash
# Installs dist/windows/VoxDen-setup.exe silently in Wine, for the user and for everyone,
# updates over it and removes it again, and checks files, shortcuts and registry each time.
# Wine counts as administrator, so this does not test the questions of Windows (UAC).
set -euo pipefail
cd "$(dirname "$0")"
[ -f dist/windows/VoxDen-setup.exe ] || { echo "Build it first: ./build-installer.sh" >&2; exit 1; }
docker image inspect voxden-wine >/dev/null 2>&1 || docker build -t voxden-wine -f docker/wine.Dockerfile docker
docker run --rm -v "$PWD/dist/windows:/setup:ro" voxden-wine bash -euc '
  export WINEDEBUG=-all WINEPREFIX=/tmp/wine
  wineboot -i >/dev/null 2>&1
  # Waits for the setup and its uninstaller, which runs from a copy in the temporary folder.
  run() { wine "$@" >/dev/null 2>&1; wineserver -w; }
  c=/tmp/wine/drive_c
  me=$(ls -d $c/users/*/AppData/Local | grep -v Public | head -1)
  key="Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\VoxDen"
  value() { wine reg query "$1\\$key" /v "$2" /reg:64 2>/dev/null | tr -d "\r" | awk -v n="$2" "\$1==n {sub(/.*REG_SZ +/, \"\"); print}"; }
  link="Software\\Classes\\voxden"
  opens() { wine reg query "$1\\$link\\shell\\open\\command" /ve /reg:64 2>/dev/null | tr -d "\r" | sed -n "s/.*REG_SZ *//p"; }
  check() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; failed=1; fi; }
  failed=0

  echo "== for me"
  run /setup/VoxDen-setup.exe /S
  check "program in AppData" "[ -f \"$me/Programs/VoxDen/voxden.exe\" ]"
  check "key in HKCU" "[ -n \"\$(value HKCU InstallLocation)\" ]"
  check "uninstall without /ALLUSERS" "value HKCU UninstallString | grep -vq ALLUSERS"
  check "links open it" "opens HKCU | grep -q \"Programs.VoxDen.voxden.exe. .%1\""

  echo "== update for me, as the client replaces itself"
  # The client renews the version under Apps at its start; a copy elsewhere leaves it alone.
  version=$(value HKCU DisplayVersion)
  # The client writes remote.json just before it looks at the version: wait for it, then a
  # little longer. One X server for all starts; the wineserver that "reg query" left running
  # has no display, so it is ended first.
  cfg="${me%/Local}/Roaming/VoxDen"
  Xvfb :7 -screen 0 1280x800x24 >/dev/null 2>&1 &
  start() {
    rm -f "$cfg/remote.json"
    wineserver -k || true; wineserver -w
    DISPLAY=:7 wine "$1" >/dev/null 2>&1 &
    for _ in $(seq 120); do [ -f "$cfg/remote.json" ] && break; sleep 1; done
    sleep 5; wineserver -k || true; wait $! || true
  }
  mkdir -p "$c/Portable"
  cp "$me/Programs/VoxDen/voxden.exe" "$c/Portable/voxden.exe"
  wine reg add "HKCU\\$key" /v DisplayVersion /d 0.1.0 /f /reg:64 >/dev/null 2>&1
  # As after an update from a version without links.
  wine reg delete "HKCU\\$link" /f >/dev/null 2>&1
  start "C:\\Portable\\voxden.exe"
  check "a copy elsewhere changes nothing" "[ \"\$(value HKCU DisplayVersion)\" = 0.1.0 ]"
  check "and takes no links" "[ -z \"\$(opens HKCU)\" ]"
  start "$me/Programs/VoxDen/voxden.exe"
  check "version $version under Apps" "[ \"\$(value HKCU DisplayVersion)\" = \"$version\" ]"

  check "links open it after the update" "opens HKCU | grep -q \"Programs.VoxDen.voxden.exe. .%1\""

  run "$me/Programs/VoxDen/uninstall.exe" /S
  check "links gone" "[ -z \"\$(opens HKCU)\" ]"
  check "removed" "[ ! -e \"$me/Programs/VoxDen/voxden.exe\" ] && [ -z \"\$(value HKCU InstallLocation)\" ]"

  echo "== for everyone"
  all="$c/Program Files/VoxDen"
  # As the setup of the user starts it at "Install".
  run /setup/VoxDen-setup.exe /S /ALLUSERS /DESKTOP=0 /TS3=1 "/D=C:\\Program Files\\VoxDen"
  check "program in Program Files" "[ -f \"$all/voxden.exe\" ]"
  check "key in HKLM, 64 bit" "[ \"\$(value HKLM InstallLocation)\" = \"C:\\Program Files\\VoxDen\" ]"
  check "uninstall with /ALLUSERS" "value HKLM UninstallString | grep -q ALLUSERS"
  check "links open it for everyone" "opens HKLM | grep -q \"Program Files.VoxDen.voxden.exe. .%1\" && [ -z \"\$(opens HKCU)\" ]"
  check "nothing in HKCU" "[ -z \"\$(value HKCU InstallLocation)\" ]"
  check "shortcut for everyone" "ls $c/ProgramData/Microsoft/Windows/Start\ Menu/Programs/VoxDen.lnk >/dev/null"
  check "TeamSpeak marker" "[ -f \"$all/take-over-ts3\" ]"
  check "no desktop shortcut, as chosen" "[ ! -e $c/users/Public/Desktop/VoxDen.lnk ]"

  echo "== update for everyone, as the client starts it"
  # A desktop shortcut of the user from before: the update writes it anew.
  mydesk=$(dirname $(dirname "$me"))/Desktop
  mkdir -p "$mydesk"; echo stale > "$mydesk/VoxDen.lnk"
  run /setup/VoxDen-setup.exe /S /ALLUSERS /UPDATE "/D=C:\\Program Files\\VoxDen"
  check "the user desktop shortcut written anew" "[ -s \"$mydesk/VoxDen.lnk\" ] && ! grep -q stale \"$mydesk/VoxDen.lnk\""
  check "no second one for everyone" "[ ! -e $c/users/Public/Desktop/VoxDen.lnk ]"
  rm -f "$mydesk/VoxDen.lnk"
  run /setup/VoxDen-setup.exe /S /ALLUSERS /UPDATE "/D=C:\\Program Files\\VoxDen"
  check "without one, an update makes one for everyone" "[ -s $c/users/Public/Desktop/VoxDen.lnk ]"
  echo stale > "$mydesk/VoxDen.lnk"
  check "program still there" "[ -f \"$all/voxden.exe\" ]"
  check "TeamSpeak marker kept" "[ -f \"$all/take-over-ts3\" ]"
  check "old one put aside" "[ -f \"$all/voxden.exe.old\" ]"
  check "one key only" "[ \"\$(value HKLM InstallLocation)\" = \"C:\\Program Files\\VoxDen\" ]"

  echo "== remove for everyone"
  run "$all/uninstall.exe" /ALLUSERS /S
  check "files gone" "[ ! -e \"$all/voxden.exe\" ] && [ ! -e \"$all/voxden.exe.old\" ] && [ ! -e \"$all/take-over-ts3\" ]"
  check "key gone" "[ -z \"\$(value HKLM InstallLocation)\" ]"
  check "links gone" "[ -z \"\$(opens HKLM)\" ]"
  check "shortcut gone" "[ ! -e $c/ProgramData/Microsoft/Windows/Start\ Menu/Programs/VoxDen.lnk ]"
  check "desktop shortcuts gone" "[ ! -e $c/users/Public/Desktop/VoxDen.lnk ] && [ ! -e \"$mydesk/VoxDen.lnk\" ]"
  exit $failed'
