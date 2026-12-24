#!/usr/bin/env bash
# Run once by the maintainer: makes the key that signs updates, gives it to the Release workflow and puts its public half
# into src/updater.rs. Keep the key file somewhere safe and offline: without it, copies already installed can't update.
# Usage: packaging/release-key.sh KEY.pem
set -euo pipefail
key=${1:?where to keep the key, outside this repository}
repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
case $(realpath -m "$key") in "$repo"/*) echo "Keep the key outside the repository" >&2; exit 1 ;; esac
[ ! -e "$key" ] || { echo "$key is already there" >&2; exit 1; }
if ! grep -q '^const RELEASE_KEY: Option<&str> = None;' "$repo/src/updater.rs"; then
  echo "src/updater.rs already has a key; another one would cut off copies that have it" >&2
  exit 1
fi
cd "$repo"
umask 077
openssl genpkey -algorithm ed25519 -out "$key"
public=$(openssl pkey -in "$key" -pubout -outform DER | tail -c 32 | base64)
# only runs on main may read it
name=$(gh repo view --json nameWithOwner --jq .nameWithOwner)
gh api -X PUT "repos/$name/environments/release" -F 'deployment_branch_policy[protected_branches]=false' -F 'deployment_branch_policy[custom_branch_policies]=true' > /dev/null
gh api -X POST "repos/$name/environments/release/deployment-branch-policies" -f name=main > /dev/null
gh secret set SONAVELT_RELEASE_KEY --env release < "$key"
sed -i "s|^const RELEASE_KEY: Option<&str> = None;|const RELEASE_KEY: Option<\&str> = Some(\"$public\");|" src/updater.rs
echo "Done. Back up $key, then commit src/updater.rs."
