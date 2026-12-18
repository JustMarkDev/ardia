#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/fetch-engine.sh [--cpu x64|arm64] [--nearest [--deepen] | --print-history]
       packages/ardiacore/scripts/fetch-engine.sh --arch linux-x86_64|linux-arm64 [--nearest]

Downloads, verifies and caches the prebuilt Linux ArdiaCore engine whose
engine key (engine/engine-key.sh --platform linux: engine/ but for the mac
lines of the series, and the offline game it packs) matches this checkout
(scripts/linux/publish-engine.sh makes them), and prints
the engine directory (the one holding chrome and manifest.json) for
scripts/linux/package.py --out.

  --cpu CPU   target CPU: x64 (default) or arm64
  --nearest   when this engine key has no published engine, use the one of
              the nearest earlier commit that changed a path the key covers,
              with a warning
  --deepen    allow CI to fetch missing history in a shallow clone for --nearest
  --print-history  print the checkout key and recent candidate keys for CI,
              stopping at the first checked-in row without fetching an engine

Rows come from packages/ardiacore/prebuilt-engines-linux.tsv (or
prebuilt-engines-linux-arm64.tsv for arm64)
(key<TAB>tag<TAB>sha256[<TAB>built key]), then from the published table. A
row with a built key serves an engine published under that other key (one the
engine key changed from) built from the sources of this key. The .complete of
a cached engine holds the archive SHA-256 and, below it, the row it was
fetched and verified for, so scripts/linux/runtime_files.py serves can tell it
is the exact engine of this key whichever table the row came from, and a cached
engine is found again with no table at hand.
Environment:
  ARDIA_ENGINE_HISTORY            CI keys from --print-history for --deepen
  ARDIACORE_PREBUILT_REPO          GitHub repo (default ardia-browser/ardia)
  ARDIACORE_PREBUILT_ASSETS        asset base URL (default
                                   https://github.com/<repo>/releases/download)
  ARDIACORE_PREBUILT_TABLE_URL     published table URL, or none (default the
                                   copy on the main branch of <repo>)
  ARDIACORE_PREBUILT_LINUX_TABLE   local table path (default the checked-in one)
Engines are cached in apps/browser/build-ardiacore/prebuilt-linux-x86_64 (or
prebuilt-linux-arm64 for arm64).'
nearest=0 deepen=0 print_history=0
cpu=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    --nearest) nearest=1; shift ;;
    --deepen) deepen=1; shift ;;
    --print-history) print_history=1; shift ;;
    --cpu)
      [ $# -ge 2 ] && [ -z "$cpu" ] && [ -n "$2" ] || { echo "$usage" >&2; exit 64; }
      cpu=$2
      shift 2
      ;;
    *) echo "$usage" >&2; exit 64 ;;
  esac
done
if (( (deepen && !nearest) || (nearest && print_history) )); then echo "$usage" >&2; exit 64; fi
cpu=${cpu:-x64}
case "$cpu" in
  x64) table_name=prebuilt-engines-linux.tsv; arch=linux-x86_64 ;;
  arm64) table_name=prebuilt-engines-linux-arm64.tsv; arch=linux-arm64 ;;
  *) echo "$usage" >&2; exit 64 ;;
esac

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
repo=${ARDIACORE_PREBUILT_REPO:-ardia-browser/ardia}
assets=${ARDIACORE_PREBUILT_ASSETS:-https://github.com/$repo/releases/download}
table=${ARDIACORE_PREBUILT_LINUX_TABLE:-$root/packages/ardiacore/$table_name}
store=$root/apps/browser/build-ardiacore/prebuilt-$arch
table_url=${ARDIACORE_PREBUILT_TABLE_URL:-https://raw.githubusercontent.com/$repo/main/packages/ardiacore/$table_name}
archive_root=ardiacore-linux-$cpu
die() { echo "fetch-engine.sh: $*" >&2; exit 1; }

for tool in git curl sha256sum python3; do
  command -v "$tool" >/dev/null || die "$tool is required"
done
key_script=$root/engine/engine-key.sh
engine_key() { "$key_script" --platform linux "$@"; }
git -C "$root" rev-parse --git-dir >/dev/null 2>&1 \
  || die "$root isn't a git checkout: a prebuilt engine is matched to its engine key (engine/engine-key.sh --platform linux)"
mapfile -t key_paths < <(engine_key --paths)
[ "${#key_paths[@]}" -gt 0 ] || die "engine/engine-key.sh --platform linux --paths listed nothing"
dirty=$(git -C "$root" status --porcelain -- "${key_paths[@]}" | cut -c4- | awk 'NR <= 5' | paste -sd ',' - | sed 's/,/, /g')
[ -z "$dirty" ] \
  || die "$dirty (in the Linux engine key, engine/engine-key.sh --platform linux) has uncommitted changes, and no prebuilt engine has them: build the engine (scripts/linux/linux-port.md)"
key=$(engine_key) || die "couldn't compute this checkout's engine key (engine/engine-key.sh --platform linux)"

mapfile -t history_paths < <(printf '%s\n' "${key_paths[@]}" | grep -Fvx ':(exclude,glob)engine/engine-key.*')
engine_commits() { git -C "$root" rev-list --max-count="$1" HEAD -- "${history_paths[@]}"; }

remote_rows="" remote_loaded=0
row_in() { awk -F'\t' -v t="$1" '$1 == t { print; exit }'; }
if (( print_history )); then
  keys=$key
  head=$(git -C "$root" rev-parse HEAD)
  if [ ! -f "$table" ] || [ -z "$(row_in "$key" <"$table")" ]; then
    while read -r commit; do
      candidate=$key
      if [ "$commit" != "$head" ]; then candidate=$(engine_key "$commit"); fi
      keys+=" $candidate"
      if [ -f "$table" ] && [ -n "$(row_in "$candidate" <"$table")" ]; then break; fi
    done < <(engine_commits 9)
  fi
  echo "$keys"
  exit 0
fi

load_remote() {
  [ "$remote_loaded" = 0 ] || return 0
  remote_loaded=1
  [ "$table_url" != none ] || return 0
  local download
  download=$(mktemp) || die "couldn't create a temporary engine table"
  if curl -fsSL --retry 2 --connect-timeout 5 --max-time 10 --retry-connrefused -o "$download" "$table_url" 2>/dev/null; then
    remote_rows=$(<"$download")
  else
    echo "warning: couldn't read the published engine table at $table_url" >&2
  fi
  rm -f "$download"
}
lock_store() {
  mkdir -p "$store" || die "could not create $store"
  exec 9>"$store/.lock" || die "could not open $store/.lock"
  if command -v flock >/dev/null; then
    flock -w 300 9 || die "another fetch-engine.sh still holds $store/.lock after 300s"
  fi
}
verified_under_lock=""
cached_serves() {
  local dir=$store/${1:0:12}
  [ -f "$dir/.complete" ] || return 1
  python3 -I "$here/runtime_files.py" serves --engine "$dir" --key "${2:-$1}" --cpu "$cpu" --table "$table"
}
row=""
resolve() {
  row=""
  [ -n "$1" ] || return 1
  [ ! -f "$table" ] || row=$(row_in "$1" <"$table")
  [ -z "$row" ] || return 0
  if [ -f "$store/${1:0:12}/.complete" ]; then
    lock_store
    if cached_serves "$1"; then
      row="$1"
      if command -v flock >/dev/null; then verified_under_lock=$1; fi
      return 0
    fi
    exec 9>&-
  fi
  load_remote
  row=$(row_in "$1" <<<"$remote_rows")
  [ -n "$row" ]
}

deepen_history() {
  local attempt
  for attempt in 1 2; do
    if timeout -k 5 60 git -C "$root" fetch "$1" --filter=blob:none --no-tags origin "$head"; then return 0; fi
    echo "warning: git fetch $1 failed (attempt $attempt of 2)" >&2
  done
  return 1
}

found="" distance=0
if resolve "$key"; then
  found=$row
else
  if (( deepen )) && [[ ${ARDIA_ENGINE_HISTORY:-} =~ ^[0-9a-f]{40}(\ [0-9a-f]{40})+$ ]]; then
    read -ra candidates <<<"$ARDIA_ENGINE_HISTORY"
    if [ "${candidates[0]}" = "$key" ]; then
      for candidate in "${candidates[@]:1}"; do
        if [ "$candidate" != "$key" ] && resolve "$candidate"; then found=$row; break; fi
        distance=$((distance + 1))
      done
    fi
  fi
  head=$(git -C "$root" rev-parse HEAD)
  declare -A checked=()
  for depth in local --deepen=32 --deepen=200 --unshallow; do
    [ -z "$found" ] || break
    if [ "$depth" != local ]; then
      (( deepen )) && [ "$(git -C "$root" rev-parse --is-shallow-repository)" = true ] || break
      deepen_history "$depth" || die "couldn't fetch Linux engine history ($depth)"
    fi
    distance=0
    while read -r commit; do
      if [ "$commit" != "$head" ] && [ -z "${checked[$commit]:-}" ]; then
        if (( deepen )); then
          candidate=$(timeout -k 5 30 "$key_script" --platform linux "$commit") || {
            case $? in
              124|137) die "timed out computing the Linux engine key for $commit" ;;
              *) candidate="" ;;
            esac
          }
        else
          candidate=$(engine_key "$commit" 2>/dev/null || true)
        fi
        checked[$commit]=1
        if [ "$candidate" != "$key" ] && resolve "$candidate"; then found=$row; break; fi
      fi
      distance=$((distance + 1))
    done < <(engine_commits 200)
  done
  if [ -z "$found" ]; then
    die "no prebuilt Linux engine for engine key ${key:0:12} or any of the 200 commits before it that changed a path the key covers: build this commit's engine on the Linux builder (scripts/linux/build.sh --apply), publish it with scripts/linux/publish-engine.sh --upload --cpu $cpu and commit packages/ardiacore/$table_name"
  fi
  if [ "$nearest" = 0 ]; then
    die "no prebuilt Linux engine for engine key ${key:0:12}: build this commit's engine on the Linux builder (scripts/linux/build.sh --apply), publish it with scripts/linux/publish-engine.sh --upload --cpu $cpu and commit packages/ardiacore/$table_name, or pass --nearest to use ${found:0:12}, $distance engine commits older"
  fi
  echo "warning: no prebuilt Linux engine for engine key ${key:0:12}; using ${found:0:12}, $distance engine commits older, and the app may not match it" >&2
fi

IFS=$'\t' read -r selected tag sha built <<<"$found"
built=${built:-$selected}
[[ "$selected" =~ ^[0-9a-f]{40}$ ]] && [[ "$built" =~ ^[0-9a-f]{40}$ ]] || die "bad engine table row: $found"
short=${selected:0:12}
dest=$store/$short
if [ "$verified_under_lock" != "$selected" ]; then
  lock_store
fi
if [ -z "${tag:-}" ] && [ -z "${sha:-}" ]; then
  [ "$verified_under_lock" = "$selected" ] || cached_serves "$selected" || die "cached Linux engine $short is no longer valid"
  echo "using the cached Linux engine $short" >&2
  touch "$dest/.complete"
  echo "$dest"
  exit 0
fi
[[ "${tag:-}" =~ ^[A-Za-z0-9._-]+$ ]] || die "bad release tag in the engine table row: $found"
[[ "$tag" != engine-* || "$tag" = "engine-${built:0:12}" ]] || die "bad release tag in the engine table row: $found"
[[ "${sha:-}" =~ ^[0-9a-f]{64}$ ]] || die "bad SHA-256 in the engine table row: $found"
if [ -f "$dest/.complete" ] && [ "$(head -n 1 "$dest/.complete")" = "$sha" ] && cached_serves "$selected" "$built"; then
  echo "using the cached Linux engine $short" >&2
  printf '%s\n%s\t%s\t%s\t%s\n' "$sha" "$selected" "$tag" "$sha" "$built" >"$dest/.complete"
  echo "$dest"
  exit 0
fi

for stale in "$store"/.tmp-*; do
  [ ! -e "$stale" ] || rm -rf "$stale"
done
tmp=$(mktemp -d "$store/.tmp-XXXXXX")
trap 'rm -rf "$tmp"' EXIT
file="ArdiaCore-${built:0:12}-linux-$cpu.tar.xz"
url="$assets/$tag/$file"
echo "downloading the Linux engine $short ($url)" >&2
curl -fsSL --retry 3 --connect-timeout 10 --max-time 900 --speed-limit 16384 --speed-time 30 --retry-connrefused -o "$tmp/$file" "$url" || die "couldn't download $url"
actual=$(sha256sum "$tmp/$file" | awk '{ print $1 }')
[ "$actual" = "$sha" ] || die "$file has SHA-256 $actual, not $sha from the engine table"
python3 -I "$here/runtime_files.py" unpack --archive "$tmp/$file" --into "$tmp/unpacked" --key "$built" --cpu "$cpu" >/dev/null \
  || die "$file isn't a valid Linux engine for $short"
rm -f "$tmp/$file"
rm -rf "$dest"
mv "$tmp/unpacked/$archive_root" "$dest"
printf '%s\n%s\t%s\t%s\t%s\n' "$sha" "$selected" "$tag" "$sha" "$built" >"$dest/.complete"
rm -rf "$tmp"
trap - EXIT

kept=0
while read -r marker; do
  dir=${marker%/.complete}
  [ "$dir" != "$dest" ] || continue
  kept=$((kept + 1))
  [ "$kept" -lt 2 ] || rm -rf "$dir"
done < <(ls -1t "$store"/*/.complete 2>/dev/null)
for dir in "$store"/*/; do
  dir=${dir%/}
  [ -f "$dir/.complete" ] || rm -rf "$dir"
done
echo "$dest"
