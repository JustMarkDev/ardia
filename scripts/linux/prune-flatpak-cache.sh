#!/usr/bin/env bash
set -euo pipefail

[[ ${GITHUB_ACTIONS:-} == true ]] || exit 1
state="$HOME/.cache/ardia-flatpak-state"
flatpak="$HOME/.local/share/flatpak"
cache=(ostree --repo="$state/cache")
refs=$("${cache[@]}" refs)
if ! grep -q '/build-zypak$' <<< "$refs"; then
  echo "::warning::No zypak stage to cache"
  exit 1
fi

echo "Flatpak cache before pruning"
du -sh --exclude="$state/build" "$flatpak" "$state"
while read -r ref; do
  case "$ref" in
    */init|*/build-zypak) ;;
    *) "${cache[@]}" refs --delete "$ref" ;;
  esac
done <<< "$refs"
"${cache[@]}" prune --refs-only --depth=0
rm -rf "$state"/{rofiles,downloads,ccache,manifest}
find "$flatpak/repo/tmp" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
echo "Flatpak cache after pruning"
du -sh --exclude="$state/build" "$flatpak" "$state"
