#!/usr/bin/env bash
# Makes the key that signs updates. Once per project: clients only accept updates signed
# with the key whose public part was built into them. The secret part stays outside of the
# repository; without it there are no more automatic updates, so keep a copy of it.
set -euo pipefail
cd "$(dirname "$0")/.."
key=${VOXDEN_UPDATE_KEY_FILE:-$HOME/.config/voxden-release/update-key.pem}
[ ! -e "$key" ] || { echo "$key exists already" >&2; exit 1; }
mkdir -p "$(dirname "$key")"
./dev.sh true # builds the toolchain image if needed
(umask 077 && docker run --rm voxden-dev openssl genpkey -algorithm ed25519 > "$key")
# The last 32 bytes of the public key file are the key itself.
docker run --rm -i voxden-dev sh -c 'openssl pkey -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d " \n"; echo' \
  < "$key" > release/update-key.pub
echo "Secret key: $key (keep a copy in a safe place, never commit it)"
echo "Public key: release/update-key.pub (commit it)"
