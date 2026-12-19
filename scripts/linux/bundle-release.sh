#!/usr/bin/env bash
set -euo pipefail

repo=$1
out=$2
name="Ardia-$VERSION-linux-$CPU.flatpak"
mkdir -p "$out"
drop() {
  rm -f "$out/$name" "$out/$name.sha256"
  echo "flatpak dropped: $1" >"$out/flatpak-provenance.txt"
  echo "::error::$1, so the release ships without the Flatpak"
  echo "- Linux: the Flatpak is left out ($1)" >>"$GITHUB_STEP_SUMMARY"
  exit 0
}

[ -d "$repo" ] || drop "building it failed or tools unavailable (flatpak-build.log)"
bundle_rc=0
timeout -k 1m 20m python3 scripts/linux/linux_formats.py bundle-flatpak --cpu "$CPU" --repo "$repo" --destination "$out/$name" || bundle_rc=$?
[ "$bundle_rc" = 0 ] && [ -s "$out/$name" ] || drop "flatpak build-bundle failed in run $GITHUB_RUN_ID"
(cd "$out" && sha256sum "$name" >"$name.sha256")
echo "flatpak $(cat "$out/$name.sha256")" >"$out/flatpak-provenance.txt"
