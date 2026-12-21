#!/usr/bin/env bash
# Writes and signs update.txt, which tells running clients about a new version.
# Usage: release/sign-update.sh VERSION FOLDER; the programs are already in FOLDER.
set -euo pipefail
version=$1 folder=$(realpath "$2")
cd "$(dirname "$0")/.."
key=${VOXDEN_UPDATE_KEY_FILE:-$HOME/.config/voxden-release/update-key.pem}
public=${VOXDEN_UPDATE_PUBLIC_KEY_FILE:-release/update-key.pub}
[ -f "$key" ] || { echo "The key for signing updates is missing: $key" >&2; exit 1; }
docker run --rm --network none -u "$(id -u):$(id -g)" \
  -v "$folder:/out" -v "$(realpath "$key"):/key.pem:ro" -v "$(realpath "$public"):/key.pub:ro" \
  voxden-dev sh -euc '
  cd /out
  python3 - "$1" > /tmp/update.json <<"PY"
import hashlib, json, pathlib, sys
version = sys.argv[1]
files = {}
# windows-setup updates a VoxDen installed for all users; clients before 0.5 ignore it.
for system, name in (("windows", f"voxden-{version}-windows.exe"),
                     ("linux", f"voxden-{version}-linux"),
                     ("windows-setup", f"VoxDen-{version}-setup.exe"),
                     # Clients before 0.8 ignore it.
                     ("linux-appimage", f"VoxDen-{version}-x86_64.AppImage")):
    path = pathlib.Path(name)
    content = path.read_bytes()
    digest = hashlib.sha256(content).hexdigest()
    files[system] = {"name": path.name, "size": len(content), "sha256": digest}
json.dump({"product": "voxden", "version": version, "files": files}, sys.stdout)
PY
  # The clients only know this one key: a wrong one would shut them out for good.
  public=$(openssl pkey -in /key.pem -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d " \n")
  [ "$public" = "$(cat /key.pub)" ] || { echo "This key does not belong to release/update-key.pub" >&2; exit 1; }
  openssl pkeyutl -sign -rawin -inkey /key.pem -in /tmp/update.json -out /tmp/signature
  { od -An -v -tx1 /tmp/signature | tr -d " \n"; echo; cat /tmp/update.json; } > update.txt' sh "$version"
