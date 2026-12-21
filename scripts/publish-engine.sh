#!/usr/bin/env bash
# Publishes this checkout's arm64 engine for CI releases: packs the local Chromium Framework (stripped, unpruned, as
# release.sh packs it), the dSYMs the build wrote beside it (ArdiaCore-<key:12>-symbols.tar.xz, with
# ArdiaCore-<key:12>-uuids.txt naming the dSYM of each image by its UUID: scripts/symbolicate-crash.sh reads them) and
# its source, then uploads them to the GitHub prerelease engine-<engine key:12> (never latest) and appends the key's
# line to packages/ardiacore/prebuilt-engines.tsv. The key (engine/engine-key.sh --platform macos) covers what the macOS
# engine is built from: engine/ but for Linux's lines of the series, and the offline game the framework packs.
#
#   scripts/publish-engine.sh [--dry-run] [--keep-assets] [--cpu arm64|x64] [--out <dir>] [<Chromium Framework.framework>]
#   scripts/publish-engine.sh -h | --help
#
# --cpu x64 publishes the Intel engine of the same key beside it in the same release, under names of its own
# (ArdiaCore-<key:12>-mac-x64.tar.xz, -mac-x64-symbols.tar.xz, -mac-x64-uuids.txt, -mac-x64-source.tar.xz), and
# appends to packages/ardiacore/prebuilt-engines-mac-x64.tsv instead.
# The framework defaults to $CHROMIUM_SRC/out/Release_GN_<cpu> (~/chromium-build/chromium_git/chromium/src). It must
# be fresh: the key's paths committed and pushed, the Chromium tree matching them and nothing in it newer than the build.
# Its dSYMs are the *.dSYM folders beside it, copied with it under the chromium lock; the framework's own must match it.
# --dry-run packs into <dir> (default dist/engine-<tree:12>), prints the gh commands and the table line, and
# publishes nothing; staleness is a warning there instead of an error. Commit the table line after a real run.
# --keep-assets never replaces an asset the release already has (Engine CI's publish uses it): the upload fails instead.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd -P)"
. "$root/scripts/lib/releases.sh"
. "$root/scripts/lib/paths.sh"
die() { echo "error: $*" >&2; exit 1; }
dry=0 keep=0 out="" framework="" cpu=arm64
while [ $# -gt 0 ]; do
  case "$1" in
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    --dry-run) dry=1 ;;
    --keep-assets) keep=1 ;;
    --out) out="${2:?--out takes a directory}"; shift ;;
    --cpu) cpu="${2:?--cpu takes arm64 or x64}"; shift ;;
    -*) die "unknown option $1 (--help)" ;;
    *) framework="$1" ;;
  esac
  shift
done
xz_level=6
[ "$dry" = 0 ] || xz_level=1
xz_level=${ARDIA_ENGINE_XZ_LEVEL:-$xz_level}
[[ "$xz_level" =~ ^[0-9]$ ]] || die "ARDIA_ENGINE_XZ_LEVEL must be 0 through 9"
case "$cpu" in
  arm64) slice=arm64 suffix="" table="$root/packages/ardiacore/prebuilt-engines.tsv" ;;
  x64) slice=x86_64 suffix="-mac-x64" table="$root/packages/ardiacore/prebuilt-engines-mac-x64.tsv" ;;
  *) die "--cpu takes arm64 or x64, not $cpu" ;;
esac
framework="${framework:-$chromium_src/out/Release_GN_$cpu/Chromium Framework.framework}"
problem() { if [ "$dry" = 1 ]; then echo "warning: $*" >&2; else die "$*"; fi; }
run() {
  printf '+'; printf ' %q' "$@"; echo
  [ "$dry" = 1 ] || "$@"
}

[ -f "$framework/Versions/Current/Chromium Framework" ] || die "no Chromium Framework at $framework"
[[ " $(lipo -archs "$framework/Versions/Current/Chromium Framework") " == *" $slice "* ]] || die "$framework has no $slice slice"
tree="$("$root/engine/engine-key.sh" --platform macos)"
key_paths=($("$root/engine/engine-key.sh" --platform macos --paths))
short="${tree:0:12}"
tag="engine-$short"
commit="$(git -C "$root" rev-parse HEAD)"
[ -z "$(git -C "$root" status --porcelain -- "${key_paths[@]}")" ] || problem "${key_paths[*]} have uncommitted changes: the engine would be published under a key it wasn't built from"
"$root/scripts/lib/engine-fresh.sh" "$framework" "$chromium_src" || problem "the framework isn't built from this checkout's engine sources (above)"
git -C "$root" fetch -q origin main || problem "couldn't fetch origin"
if ! git -C "$root" merge-base --is-ancestor "$commit" origin/main; then
  if [ "$(git -C "$root" rev-parse --is-shallow-repository)" = true ]; then
    git -C "$root" fetch -q --unshallow origin main || problem "couldn't unshallow origin"
  fi
  git -C "$root" merge-base --is-ancestor "$commit" origin/main || problem "HEAD ($commit) isn't on origin/main: push it first, the tag $tag points at it"
fi
existing="$(awk -v t="$tree" '$1 == t { print $2; exit }' "$table")"
[ -z "$existing" ] || problem "$(basename "$table") already lists this engine key under $existing"

out="${out:-$root/dist/$tag$suffix}"
rm -rf "$out" && mkdir -p "$out"
out="$(cd "$out" && pwd -P)"
archive="$out/ArdiaCore-$short$suffix.tar.xz"
source_archive="$out/ArdiaCore-$short$suffix-source.tar.xz"
symbols_archive="$out/$(engine_symbols_name "$tag" "$cpu")"
uuids_file="$out/$(engine_uuids_name "$tag" "$cpu")"
work="$out/pack"
mkdir -p "$work/Ardia.app/Contents/Frameworks"
echo "==> Copy the engine"
copy=(bash -c 'cp -cR "$1" "$2" && mkdir -p "$4" && find "$3" -maxdepth 1 -name "*.dSYM" -exec cp -cR {} "$4/" ";"' copy
  "$framework" "$work/Ardia.app/Contents/Frameworks/" "$(dirname "$framework")" "$out/dsyms")
case "$framework" in
  "$chromium_src/"*) "$root/scripts/agent/locked" chromium --wait 500 -- "${copy[@]}" ;;
  *) "${copy[@]}" ;;
esac
source_pid=""
cleanup_source() {
  if [ -n "$source_pid" ]; then
    kill -TERM -- "-$source_pid" "$source_pid" 2>/dev/null || true
    wait "$source_pid" 2>/dev/null || true
  fi
}
trap cleanup_source EXIT
perl -e 'setpgrp(0, 0); exec @ARGV' -- "$root/scripts/engine-source.sh" "$tag" "$source_archive" >/dev/null &
source_pid=$!
echo "==> Symbols"
"$root/scripts/lib/pack-symbols.sh" "$work/Ardia.app/Contents/Frameworks/Chromium Framework.framework" "$out/dsyms" "$symbols_archive" "$uuids_file"
echo "==> Strip"
"$root/packages/ardiacore/scripts/strip-engine.sh" "$work/Ardia.app" "$out/symbols"
echo "==> Pack"
tar --no-mac-metadata -cf - -C "$work/Ardia.app/Contents/Frameworks" "Chromium Framework.framework" | xz -T0 "-$xz_level" >"$archive"
packed="$work/Ardia.app/Contents/Frameworks/Chromium Framework.framework"
sha="$(shasum -a 256 "$archive" | awk '{ print $1 }')"
echo "$sha  $(basename "$archive")" >"$archive.sha256"
echo "==> Source"
source_status=0
wait "$source_pid" || source_status=$?
source_pid=""
[ "$source_status" -eq 0 ] || exit "$source_status"
assets=("$archive" "$archive.sha256" "$symbols_archive" "$uuids_file" "$source_archive")
line="$(printf '%s\t%s\t%s' "$tree" "$tag" "$sha")"

echo "==> Publish"
notes="ArdiaCore's macOS engines for engine key $tree (engine/engine-key.sh --platform macos, commit $commit), for builds without a Chromium tree (packages/ardiacore/scripts/fetch-engine.sh), with their dSYMs for scripts/symbolicate-crash.sh: arm64 as ArdiaCore-$short.tar.xz, Intel as ArdiaCore-$short-mac-x64.tar.xz. Not an app release."
if [ "$dry" = 1 ] || ! gh release view "$tag" -R "$REPO" >/dev/null 2>&1; then
  run gh release create "$tag" -R "$REPO" --prerelease --latest=false --target "$commit" --title "Engine $short" --notes "$notes" ||
    gh release view "$tag" -R "$REPO" >/dev/null || die "couldn't create or read the release $tag"
fi
[ "$dry" = 1 ] || engine_tag_has_key "$root" "$REPO" "$tag" macos "$tree" || die "$tag isn't this engine's release (above)"
if [ "$keep" = 1 ]; then
  run gh release upload "$tag" -R "$REPO" "${assets[@]}"
else
  run gh release upload "$tag" -R "$REPO" --clobber "${assets[@]}"
fi
if [ "$dry" = 1 ]; then
  echo "dry run: nothing published. The table line would be:"
  echo "$line"
else
  [ "$(gh release view "$tag" -R "$REPO" --json isPrerelease -q .isPrerelease)" = true ] || die "$tag isn't a prerelease"
  "$root/scripts/lib/engine-symbols-published.sh" --cpu "$cpu" "$tag" "$packed" || die "$tag went up without symbols that name this engine's crashes (above): upload them again before committing the table line"
  printf '%s\n' "$line" >>"$table"
  echo "Published $tag. Commit packages/ardiacore/$(basename "$table") (appended: $line)."
fi
rm -rf "$work"
du -sh "${assets[@]}"
