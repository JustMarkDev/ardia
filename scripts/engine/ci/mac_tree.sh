#!/usr/bin/env bash
# A Mac runner's engine tree between CI runs (the Mac engine, with --platform mac-x64 the Intel Mac engine, or with
# --platform win-arm64 the Windows arm64 engine, whose V8 snapshot an arm64 host builds natively), carried as Actions
# artifacts (macOS runners have no sticky disks, and their Actions cache is GitHub's own 10 GB one; artifact_store.py
# moves the parts). The tree is packed into part directories under
# <parts>, one artifact each, named by its key, as zstd'd pax tars that keep nanosecond mtimes and modes:
#   base-1 … base-6  the tree as the seed's first job left it, out/ aside, split into 3 GiB pieces
#   overlay          every entry whose type, mode, size, mtime or link target differs from the base's listing
#   out              out/Release_GN_arm64 with siso's state, its logs aside
#   listing          every entry of the saved tree, so restore removes what was deleted since the base and checks the
#                    tree it rebuilt is the one that was saved
# <parts>/index.json names each part's key and SHA-256; the workflow uploads it last, as <prefix>-index-<run>, and
# restores the newest one, so a reader sees a whole saved set or the one before it.
#
#   mac_tree.sh prefix --generation <g>                         print prefix=engine-mac-<g>-<xcode build>-<sdk>
#                                                               (engine-mac-x64-… or engine-win-arm64-… with
#                                                               --platform mac-x64 or win-arm64)
#   mac_tree.sh keys --parts <dir>                              print each part's cache key from index.json
#   mac_tree.sh unpack --root <dir> --parts <dir>               check every part, rebuild the tree, fix siso's mtimes;
#                                                               with TRIPWIRE_KEY set (main and the seed), first refuse
#                                                               an index main didn't sign
#   mac_tree.sh pack --root <dir> --parts <dir> --prefix <p> --run <id> --commit <sha> [--base] [--complete]
#                                                               write the parts and index.json; --base packs a new base
#                                                               (the seed), --complete marks the tree buildable; the
#                                                               index is signed (TRIPWIRE_KEY is required)
# Old parts aren't deleted here: base parts expire after 90 days and the others after 30.
set -euo pipefail
cmd=${1:-}; shift || true
root="" parts="" prefix="" run="" commit="" generation="" new_base=0 complete=false platform=mac-arm64
while [ $# -gt 0 ]; do
  case "$1" in
    --root) root=$2; shift 2 ;;
    --parts) parts=$2; shift 2 ;;
    --prefix) prefix=$2; shift 2 ;;
    --run) run=$2; shift 2 ;;
    --commit) commit=$2; shift 2 ;;
    --generation) generation=$2; shift 2 ;;
    --platform) platform=$2; shift 2 ;;
    --base) new_base=1; shift ;;
    --complete) complete=true; shift ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "mac_tree: unknown argument $1" >&2; exit 64 ;;
  esac
done
here=$(cd "$(dirname "$0")" && pwd)
case "$platform" in
  mac-arm64) out_rel=chromium_git/chromium/src/out/Release_GN_arm64 stem=engine-mac ;;
  mac-x64) out_rel=chromium_git/chromium/src/out/Release_GN_x64 stem=engine-mac-x64 ;;
  win-arm64) out_rel=chromium_git/chromium/src/out/Release_GN_win_arm64 stem=engine-win-arm64 ;;
  *) echo "mac_tree: unknown platform $platform" >&2; exit 64 ;;
esac
slots=6
piece=3g
sha() { shasum -a 256 "$1" | awk '{ print $1 }'; }
need_zstd() { command -v zstd >/dev/null || brew install -q zstd; }
pack_list() { bsdtar --format pax --no-mac-metadata -cf - -C "$root" -T "$1" | zstd "-${3:-3}" -T0 -q -o "$2"; }
wait_all() {
  local status=0 pid
  for pid in "$@"; do
    wait "$pid" || status=$?
  done
  return "$status"
}

case "$cmd" in
  prefix)
    [ -n "$generation" ] || { echo "mac_tree: --generation is required" >&2; exit 64; }
    xcode=$(xcodebuild -version | awk '/Build version/ { print $3 }')
    sdk=$(xcrun --sdk macosx --show-sdk-version)
    echo "prefix=$stem-$generation-$xcode-$sdk"
    ;;
  keys)
    python3 -I "$here/snapshot_index.py" keys "$parts/index.json"
    ;;
  unpack)
    : "${root:?}" "${parts:?}"
    need_zstd
    if [ -n "${TRIPWIRE_KEY:-}" ]; then
      python3 -I "$here/snapshot_index.py" check-signature --index "$parts/index.json"
    fi
    [ ! -e "$root" ] || [ -z "$(ls -A "$root")" ] || { echo "mac_tree: $root isn't empty" >&2; exit 1; }
    if ! mkdir -p "$root" 2>/dev/null; then
      sudo mkdir -p "$root"
      sudo chown "$(id -u):$(id -g)" "$root"
    fi
    python3 -I "$here/snapshot_index.py" verify --index "$parts/index.json" --parts "$parts"
    mkdir -p "$root/$out_rel"
    overlay_file=$(python3 -I "$here/snapshot_index.py" files --index "$parts/index.json" --parts "$parts" --part overlay)
    out_file=$(python3 -I "$here/snapshot_index.py" files --index "$parts/index.json" --parts "$parts" --part out)
    listing_file=$(python3 -I "$here/snapshot_index.py" files --index "$parts/index.json" --parts "$parts" --part listing)
    (
      set -euo pipefail
      python3 -I "$here/snapshot_index.py" files --index "$parts/index.json" --parts "$parts" --part base | tr '\n' '\0' |
        xargs -0 cat | zstd -d -T0 -q | bsdtar -xpf - --no-same-owner -C "$root"
      zstd -d -T0 -q -c "$overlay_file" | bsdtar -xpf - --no-same-owner -C "$root"
    ) &
    pid_base_overlay=$!
    (
      set -euo pipefail
      zstd -d -T0 -q -c "$out_file" | bsdtar -xpf - --no-same-owner -C "$root"
    ) &
    pid_out=$!
    zstd -d -q -c "$listing_file" >"$parts/listing.tsv" &
    pid_listing=$!
    wait_all "$pid_base_overlay" "$pid_out" "$pid_listing"
    python3 -I "$here/snapshot_index.py" reconcile --root "$root" --listing "$parts/listing.tsv"
    if [ -f "$root/$out_rel/.siso_fs_state" ]; then
      python3 -I "$here/mtime_rescue.py" --out "$root/$out_rel"
    fi
    ;;
  pack)
    : "${root:?}" "${parts:?}" "${prefix:?}" "${run:?}" "${commit:?}"
    need_zstd
    rm -rf "$parts" && mkdir -p "$parts"
    work=$parts/.work
    mkdir -p "$work"
    if [ "$new_base" = 1 ]; then
      python3 -I "$here/snapshot_index.py" list --root "$root" --exclude "$out_rel" >"$root/.ardia-ci-base-listing.tsv"
      cut -f1 "$root/.ardia-ci-base-listing.tsv" >"$work/base.list"
      pack_list "$work/base.list" "$work/base.tar.zst"
      base_sha=$(sha "$work/base.tar.zst")
      (cd "$work" && split -b "$piece" -a 1 base.tar.zst base.piece.)
      count=$(find "$work" -maxdepth 1 -name 'base.piece.*' | wc -l | tr -d ' ')
      [ "$count" -le "$slots" ] || { echo "mac_tree: the base needs $count pieces, more than $slots slots" >&2; exit 1; }
      i=1
      for piece_file in "$work"/base.piece.*; do
        mkdir -p "$parts/base-$i" && mv "$piece_file" "$parts/base-$i/piece"
        i=$((i + 1))
      done
      rm -f "$work/base.tar.zst"
      printf '%s\t%s\n' "$base_sha" "$count" >"$root/.ardia-ci-base.tsv"
    fi
    IFS=$'\t' read -r base_sha count <"$root/.ardia-ci-base.tsv"
    python3 -I "$here/snapshot_index.py" list --root "$root" --exclude "$out_rel/siso_" >"$work/listing.tsv" &
    pid_list=$!
    (cd "$root" && { find "$out_rel" \( -type f -o -type l \) ! -name 'siso_*' -print 2>/dev/null || true; }) >"$work/out.list" &
    pid_out_list=$!
    wait_all "$pid_list" "$pid_out_list"
    python3 -I "$here/snapshot_index.py" overlay --base "$root/.ardia-ci-base-listing.tsv" --now "$work/listing.tsv" \
      --exclude "$out_rel" >"$work/overlay.list"
    mkdir -p "$parts/overlay" "$parts/out" "$parts/listing"
    pack_list "$work/overlay.list" "$parts/overlay/part.tar.zst" 1 &
    pid_overlay=$!
    pack_list "$work/out.list" "$parts/out/part.tar.zst" 1 &
    pid_out=$!
    zstd -q -9 -T0 -o "$parts/listing/listing.zst" "$work/listing.tsv" &
    pid_listing=$!
    wait_all "$pid_overlay" "$pid_out" "$pid_listing"
    python3 -I "$here/snapshot_index.py" index --prefix "$prefix" --run "$run" --commit "$commit" --complete "$complete" \
      --base-sha "$base_sha" --base-count "$count" --base-new "$new_base" --parts "$parts" >"$parts/index.json"
    python3 -I "$here/snapshot_index.py" sign --index "$parts/index.json"
    rm -rf "$work"
    ;;
  *) echo "usage: mac_tree.sh prefix|keys|unpack|pack (--help)" >&2; exit 64 ;;
esac
