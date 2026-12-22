#!/usr/bin/env bash
# Signs the update of a draft release that GitHub has built: loads its files, writes and signs
# update.txt on this computer, where the key is, and adds it to the draft. Publishes nothing.
# Usage: release/sign.sh VERSION
set -euo pipefail
version=$1
cd "$(dirname "$0")/.."
repo=TacAM-DEV/voxden tag=v$version
[ "$(gh release view "$tag" -R $repo --json isDraft --jq .isDraft)" = true ] \
  || { echo "$tag is not a draft." >&2; exit 1; }
# Only sign what was built from the commit that is tagged here too.
here=$(git rev-parse "$tag^{commit}")
there=$(gh api "repos/$repo/commits/$tag" --jq .sha)
[ "$here" = "$there" ] || { echo "$tag is another commit on GitHub: $there" >&2; exit 1; }
runs=$(gh run list -R $repo --workflow release.yml --commit "$here" --branch "$tag" \
  --json conclusion --jq '[.[] | select(.conclusion == "success")] | length')
[ "$runs" -gt 0 ] || { echo "GitHub has not finished building $tag." >&2; exit 1; }

folder=dist/draft-$version
rm -rf "$folder" && mkdir -p "$folder"
gh release download "$tag" -R $repo -D "$folder"
rm -f "$folder/update.txt"
release/sign-update.sh "$version" "$folder"
gh release upload "$tag" "$folder/update.txt" -R $repo --clobber
ls -lh "$folder"
echo
echo "The draft is complete. Nothing has been published; to do so:"
echo "  gh release edit $tag -R $repo --draft=false --latest"
