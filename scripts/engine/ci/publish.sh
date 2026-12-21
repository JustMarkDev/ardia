#!/usr/bin/env bash
# Publishes the engine a main build packed, with the publishers the builders use, and prints the table row for
# commit-tables.sh as row-<platform>=<row> (for $GITHUB_OUTPUT). Runs only in the engine-publish environment, from main.
#
#   publish.sh --platform mac-arm64|mac-x64|linux-x64|linux-arm64|win-x64|win-arm64 --root <tree root> --dest <dir>
#
#   mac-arm64    scripts/publish-engine.sh: the engine-<key:12> prerelease, its symbols and source, and the
#                prebuilt-engines.tsv row
#   mac-x64      scripts/publish-engine.sh --cpu x64: the same prerelease's ArdiaCore-<key:12>-mac-x64.* assets and the
#                prebuilt-engines-mac-x64.tsv row
#   linux-x64    scripts/linux/publish-engine.sh --upload: the same prerelease's Linux assets and the
#                prebuilt-engines-linux.tsv row
#   linux-arm64  scripts/linux/publish-engine.sh --upload --cpu arm64: its ArdiaCore-<key:12>-linux-arm64.* assets and
#                the prebuilt-engines-linux-arm64.tsv row
#   win-x64    the windows-engine-<key:12> prerelease with ardia-chromium-win-x64.zip and its SHA-256
#   win-arm64  the same prerelease's ardia-chromium-win-arm64.zip; commit-tables.sh pins prebuilt.json once both are
#              there
#
# A key whose row is already in its table publishes nothing and prints no row. A key whose release already holds its
# archive, every companion and the <archive>.published.json this script uploads last (naming the archive's SHA-256)
# uploads nothing and prints the row from that asset's digest, so a rerun never replaces an asset a pending table row
# names; any other state of an existing release stops the publish for a maintainer to look at. Only the row goes to
# stdout; every publisher's own output goes to stderr.
set -euo pipefail
platform="" root="" dest="" check=0
while [ $# -gt 0 ]; do
  case "$1" in
    --check-only) check=1; shift ;;
    --platform) platform=$2; shift 2 ;;
    --root) root=$2; shift 2 ;;
    --dest) dest=$2; shift 2 ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "publish: unknown argument $1" >&2; exit 64 ;;
  esac
done
repo=$(cd "$(dirname "$0")/../../.." && pwd)
. "$repo/scripts/lib/releases.sh"
: "${GH_TOKEN:?}"
[ "${GITHUB_REF:-}" = refs/heads/main ] || { echo "publish: only main publishes" >&2; exit 1; }
if [ "$check" = 0 ]; then
  : "${root:?}" "${dest:?}"
  git -C "$repo" fetch -q origin main
  if ! git -C "$repo" merge-base --is-ancestor HEAD origin/main; then
    [ "$(git -C "$repo" rev-parse --is-shallow-repository)" = true ] && git -C "$repo" fetch -q --unshallow origin main
    git -C "$repo" merge-base --is-ancestor HEAD origin/main || { echo "publish: HEAD isn't on origin/main" >&2; exit 1; }
  fi
  export AC_CHROMIUM_BUILD=$root CHROMIUM_SRC=$root/chromium_git/chromium/src AC_LOCK_ROOT=$dest/.locks
  mkdir -p "$dest" "$AC_LOCK_ROOT"
fi
gh_repo=${GITHUB_REPOSITORY:-ardia-browser/ardia}

release_json() {
  local tag=$1 attempt raw status=""
  for attempt in 1 2 3; do
    raw=$(gh api -i "repos/$gh_repo/releases/tags/$tag" 2>/dev/null) || true
    status=$(head -1 <<<"$raw" | awk '{ print $2 }')
    case "$status" in
      200) awk 'body { print } /^\r?$/ { body = 1 }' <<<"$raw"; return 0 ;;
      404) return 1 ;;
    esac
    [ "$attempt" = 3 ] || sleep $((attempt * 10))
  done
  echo "publish: can't read the release $tag (HTTP ${status:-no answer})" >&2
  return 2
}

uploaded() {
  jq -e --arg name "$2" 'any(.assets[]; .name == $name and .state == "uploaded" and (.size | type) == "number" and .size > 0)' <<<"$1" >/dev/null
}

published_row() {
  local key=$1 tag=$2 asset=$3 release digest name recorded missing=()
  shift 3
  release=$(release_json "$tag") || { [ $? = 1 ] && return 1; exit 1; }
  tag_has_key "$tag" "$key"
  jq -e '(.prerelease | type) == "boolean" and (.draft | type) == "boolean" and (.assets | type) == "array" and
    all(.assets[]; type == "object" and (.name | type) == "string")' \
    <<<"$release" >/dev/null 2>&1 || { echo "publish: $tag's release can't be read as JSON" >&2; exit 1; }
  [ "$(jq -r '.prerelease and (.draft | not)' <<<"$release")" = true ] ||
    { echo "publish: $tag exists and isn't a published prerelease" >&2; exit 1; }
  jq -e --arg name "$asset" 'any(.assets[]; .name == $name)' <<<"$release" >/dev/null || return 1
  uploaded "$release" "$asset" || { echo "publish: $tag holds $asset, but not as a complete upload; check it by hand" >&2; exit 1; }
  digest=$(jq -r --arg name "$asset" '.assets[] | select(.name == $name) | .digest // ""' <<<"$release")
  [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || { echo "publish: $tag holds $asset without a SHA-256 digest; check it by hand" >&2; exit 1; }
  for name in "$@" "$asset.published.json"; do
    uploaded "$release" "$name" || missing+=("$name")
  done
  if [ "${#missing[@]}" -gt 0 ]; then
    echo "publish: $tag holds $asset but not ${missing[*]}: the earlier publish didn't finish; check it by hand" >&2
    exit 1
  fi
  recorded=$(gh release download "$tag" -R "$gh_repo" -p "$asset.published.json" -O - 2>/dev/null | jq -r '.sha256 // ""' 2>/dev/null) || recorded=""
  [ "$recorded" = "${digest#sha256:}" ] ||
    { echo "publish: $tag's $asset.published.json doesn't name $asset's digest; check it by hand" >&2; exit 1; }
  echo "publish: $tag already holds a finished publish of $asset; keeping it" >&2
  echo "row-$platform=$(printf '%s\t%s\t%s' "$key" "$tag" "${digest#sha256:}")"
  exit 0
}

tag_has_key() {
  local plat
  case "$platform" in
    mac-*) plat=macos ;;
    linux-*) plat=linux ;;
    win-*) plat=win ;;
    *) echo "publish: unknown platform $platform" >&2; exit 1 ;;
  esac
  engine_tag_has_key "$repo" "$gh_repo" "$1" "$plat" "$2" || exit 1
}

mark_published() {
  local tag=$1 asset=$2 sha=$3 release name marker
  shift 3
  release=$(release_json "$tag") || { echo "publish: can't read $tag back after uploading" >&2; exit 1; }
  for name in "$asset" "$@"; do
    uploaded "$release" "$name" || { echo "publish: $tag has no complete $name after the upload; check it by hand" >&2; exit 1; }
  done
  [ "$(jq -r --arg name "$asset" '.assets[] | select(.name == $name) | .digest // ""' <<<"$release")" = "sha256:$sha" ] ||
    { echo "publish: $tag's $asset isn't the bytes this run published; check it by hand" >&2; exit 1; }
  marker=$dest/$asset.published.json
  python3 -I -c 'import json,sys; print(json.dumps({"key": sys.argv[1], "asset": sys.argv[2], "sha256": sys.argv[3], "run": sys.argv[4]}))' \
    "$key" "$asset" "$sha" "${GITHUB_RUN_ID:-local}-${GITHUB_RUN_ATTEMPT:-1}" >"$marker"
  gh release upload "$tag" -R "$gh_repo" "$marker" >&2
}

case "$platform" in
  mac-arm64 | mac-x64)
    cpu=${platform#mac-}
    case "$cpu" in
      arm64) table=$repo/packages/ardiacore/prebuilt-engines.tsv suffix="" ;;
      x64) table=$repo/packages/ardiacore/prebuilt-engines-mac-x64.tsv suffix=-mac-x64 ;;
    esac
    key=$("$repo/engine/engine-key.sh" --platform macos)
    awk -v k="$key" '$1 == k { found = 1 } END { exit !found }' "$table" && exit 0
    k=${key:0:12} tag=engine-${key:0:12} asset=ArdiaCore-${key:0:12}$suffix.tar.xz
    companions=("$asset.sha256" "ArdiaCore-$k$suffix-symbols.tar.xz" "ArdiaCore-$k$suffix-uuids.txt" "ArdiaCore-$k$suffix-source.tar.xz")
    ;;
  linux-x64 | linux-arm64)
    cpu=${platform#linux-}
    case "$cpu" in
      x64) table=$repo/packages/ardiacore/prebuilt-engines-linux.tsv ;;
      arm64) table=$repo/packages/ardiacore/prebuilt-engines-linux-arm64.tsv ;;
    esac
    key=$("$repo/engine/engine-key.sh" --platform linux)
    awk -v k="$key" '$1 == k { found = 1 } END { exit !found }' "$table" && exit 0
    k=${key:0:12} tag=engine-${key:0:12} asset=ArdiaCore-${key:0:12}-linux-$cpu.tar.xz
    companions=("$asset.sha256" "ArdiaCore-$k-linux-$cpu-symbols.tar.xz" "ArdiaCore-$k-linux-$cpu-symbols.tar.xz.sha256")
    ;;
  win-x64 | win-arm64)
    cpu=${platform#win-}
    key=$("$repo/engine/engine-key.sh" --platform win)
    [ "$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["key"])' "$repo/scripts/windows/engine/prebuilt.json")" != "$key" ] || exit 0
    tag="windows-engine-${key:0:12}" asset=ardia-chromium-win-$cpu.zip
    companions=("$asset.sha256")
    ;;
  *) echo "publish: unknown platform $platform" >&2; exit 64 ;;
esac
published_row "$key" "$tag" "$asset" "${companions[@]}" || true
[ "$check" = 0 ] || exit 0

case "$platform" in
  mac-arm64 | mac-x64)
    before=$(wc -l <"$table")
    "$repo/scripts/publish-engine.sh" --keep-assets --cpu "$cpu" --out "$dest/publish" "$CHROMIUM_SRC/out/Release_GN_$cpu/Chromium Framework.framework" >&2
    row=$(tail -n +"$((before + 1))" "$table" | awk 'NR == 1')
    git -C "$repo" checkout -- "$table"
    ;;
  linux-x64 | linux-arm64)
    "$repo/scripts/linux/publish-engine.sh" --out "$CHROMIUM_SRC/out/Release_GN_linux_$cpu" --source "$repo" \
      --cpu "$cpu" --dest "$dest/publish" --repo "$gh_repo" --upload >"$dest/publish.log"
    row=$(tail -1 "$dest/publish.log")
    git -C "$repo" checkout -- "$table"
    ;;
  win-x64 | win-arm64)
    zip=$dest/$asset
    [ -f "$zip" ] || { echo "publish: no $zip (tree.sh package first)" >&2; exit 1; }
    sha=$(shasum -a 256 "$zip" | awk '{ print $1 }')
    echo "$sha  $asset" >"$zip.sha256"
    gh release view "$tag" -R "$gh_repo" >/dev/null 2>&1 ||
      gh release create "$tag" -R "$gh_repo" --prerelease --latest=false --target "$(git -C "$repo" rev-parse HEAD)" \
        --title "Windows engine ${key:0:12}" \
        --notes "Windows x64 and arm64 engines for engine key $key (engine/engine-key.sh --platform win), built by Engine CI from $(git -C "$repo" rev-parse HEAD). scripts/windows/engine/prebuilt.json pins both once both are here. Not an app release." >&2 ||
      gh release view "$tag" -R "$gh_repo" >/dev/null
    tag_has_key "$tag" "$key"
    gh release upload "$tag" -R "$gh_repo" "$zip" "$zip.sha256" >&2
    row=$(printf '%s\t%s\t%s' "$key" "$tag" "$sha")
    ;;
esac
[[ "$row" =~ ^[0-9a-f]{40}$'\t' ]] || { echo "publish: the publisher printed no table row" >&2; exit 1; }
mark_published "$tag" "$asset" "$(cut -f3 <<<"$row")" "${companions[@]}"
echo "row-$platform=$row"
