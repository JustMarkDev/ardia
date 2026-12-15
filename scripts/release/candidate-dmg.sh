#!/usr/bin/env bash
# Fetches the Ardia-*.dmg out of a CI run's release-dmg artifact (or, for runs before the DMG got its own
# artifact, the release artifact) into <dir> and prints its path.
#
#   scripts/release/candidate-dmg.sh <run id> <dir> [--repo <owner/name>]
#
# Reads only the DMG's bytes from the artifact zip over parallel HTTP Range streams, checking size and CRC32
# (scripts/release/artifact-entry-fetch.mjs). Falls back to `gh run download` of the whole artifact when that
# can't apply (the DMG is compressed, Range isn't supported) or fails. Exits 10 when neither yields a DMG.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
usage() { sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//'; exit "${1:-64}"; }
run="" dir="" repo=ardia-browser/ardia
while [ $# -gt 0 ]; do
  case "$1" in
    -h | --help) usage 0 ;;
    --repo) repo="${2:?}"; shift 2 ;;
    -*) usage ;;
    *) if [ -z "$run" ]; then run="$1"; elif [ -z "$dir" ]; then dir="$1"; else usage; fi; shift ;;
  esac
done
[ -n "$run" ] && [ -n "$dir" ] || usage
mkdir -p "$dir"
artifacts=(release-dmg release)
for artifact in "${artifacts[@]}"; do
  fetched="$(node "$here/artifact-entry-fetch.mjs" --run "$run" --repo "$repo" --artifact "$artifact" --match 'Ardia-*.dmg' --out "$dir")"
  rc=$?
  if [ "$rc" -eq 0 ] && [ -s "$fetched" ]; then
    printf '%s\n' "$fetched"
    exit 0
  fi
  echo "candidate-dmg: the range fetch from run $run's $artifact artifact didn't apply (exit $rc)" >&2
done
whole="$(mktemp -d "$dir/whole.XXXXXX")" || exit 10
trap 'rm -rf "$whole"' EXIT
shopt -s nullglob
for artifact in "${artifacts[@]}"; do
  echo "candidate-dmg: downloading run $run's whole $artifact artifact" >&2
  gh run download "$run" -R "$repo" -n "$artifact" -D "$whole/$artifact" >&2 || { echo "candidate-dmg: couldn't download run $run's $artifact artifact" >&2; continue; }
  dmgs=("$whole/$artifact"/Ardia-*.dmg)
  if [ -s "${dmgs[0]:-}" ]; then
    target="$dir/$(basename "${dmgs[0]}")"
    mv -f "${dmgs[0]}" "$target" || exit 10
    printf '%s\n' "$target"
    exit 0
  fi
  echo "candidate-dmg: run $run's $artifact artifact has no Ardia-*.dmg" >&2
done
exit 10
