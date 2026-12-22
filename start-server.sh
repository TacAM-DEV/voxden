#!/usr/bin/env bash
# Builds and starts the server container, then prints what clients need to connect.
set -euo pipefail
cd "$(dirname "$0")"
# Asked once, before the first start. Compose reads the file by itself from then on.
project=$(docker compose config | sed -n 's/^name: //p')
known=$(docker volume ls -q --filter "label=com.docker.compose.project=$project")
if [ -z "$known" ] && [ ! -e docker-compose.override.yml ] && [ -t 0 ]; then
  echo "Programs such as bots and tournament tools can control the server over HTTP (API)."
  echo "You can change this later: docs/api.md"
  read -rp "Switch on the API? [y/N] " answer
  case $answer in
    [yY]*) cat > docker-compose.override.yml <<'YML'
# Made by start-server.sh: the API for programs on this computer.
services:
  voxden:
    command: ["--api", "0.0.0.0:9991"]
    ports:
      - "127.0.0.1:9991:9991"
YML
    ;;
  esac
fi
docker compose up -d --build
fingerprint=
for _ in $(seq 20); do
  fingerprint=$(docker compose logs --no-log-prefix voxden | sed -n 's/.*fingerprint (.*): //p' | tail -n 1)
  [ -z "$fingerprint" ] || break
  sleep 0.5
done
if [ -z "$fingerprint" ]; then
  echo "The server did not start:" >&2
  docker compose logs --tail 20 voxden >&2
  exit 1
fi
# The address of the default route. In WSL this is also the one Windows can reach:
# Windows does not forward UDP from 127.0.0.1 to WSL.
address=$(ip -4 route get 1.1.1.1 | sed -n 's/.* src \([0-9.]*\).*/\1/p')
echo
echo "Address:     $address"
echo "Fingerprint: $fingerprint"
key=$(docker compose logs --no-log-prefix voxden | sed -n 's/.*one-time key for the first admin (.*): //p' | tail -n 1)
[ -z "$key" ] || echo "Admin key:   $key  (works once, in the client: Connection > Use a key)"
