#!/usr/bin/env bash
# Signs a release for the in-app updater: SIGNED-SUMS names the version and each file's SHA-256, SIGNED-SUMS.sig is its
# Ed25519 signature. The app checks both against the key built into it (RELEASE_KEY in src/updater.rs).
# Usage: packaging/sign-update.sh VERSION KEY.pem PUBLIC_KEY OUT_DIR FILE...
set -euo pipefail
version=$1 key=$2 public=$3 out=$4
shift 4
mkdir -p "$out"
{
  echo "Sonavelt $version"
  for f in "$@"; do printf '%s  %s\n' "$(sha256sum < "$f" | cut -d' ' -f1)" "$(basename "$f")"; done
} > "$out/SIGNED-SUMS"
# signing with another key than the app has would leave every installed copy unable to update
if [ "$(openssl pkey -in "$key" -pubout -outform DER | tail -c 32 | base64)" != "$public" ]; then
  echo "This key isn't the one in src/updater.rs" >&2
  exit 1
fi
openssl pkeyutl -sign -rawin -inkey "$key" -in "$out/SIGNED-SUMS" -out "$out/SIGNED-SUMS.sig"
cat "$out/SIGNED-SUMS"
