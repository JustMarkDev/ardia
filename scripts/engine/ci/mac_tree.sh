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
#   mac_tree.sh unpack --root <dir> --parts <dir> [--finish-preunpacked]
#                                                               check every part, rebuild the tree (or finish a tree
#                                                               already extracted by artifact_store.py fetch-tree
#                                                               --unpack-root), fix siso's mtimes; with TRIPWIRE_KEY set
#                                                               (main and the seed), first refuse an index main didn't sign
#   mac_tree.sh pack --root <dir> --parts <dir> --prefix <p> --run <id> --commit <sha> [--base] [--complete]
#                                                               write the parts and index.json; --base packs a new base
#                                                               (the seed), --complete marks the tree buildable; the
#                                                               index is signed (TRIPWIRE_KEY is required)
# Old parts aren't deleted here: base parts expire after 90 days and the others after 30.
set -euo pipefail
cmd=${1:-}; shift || true
case "$cmd" in
  -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
esac
root="" parts="" prefix="" run="" commit="" generation="" new_base=0 complete=false platform=mac-arm64 preunpacked=0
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
    --finish-preunpacked) preunpacked=1; shift ;;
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
need_zstd() { command -v zstd >/dev/null || brew install -q zstd; }
pack_list() { bsdtar --format pax --no-mac-metadata -cf - -C "$root" -T "$1" | zstd "-${2:-3}" -T0 -q -c; }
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
    dev_dir=${DEVELOPER_DIR:-$(xcode-select -p 2>/dev/null || true)}
    version_plist=${dev_dir:+$(dirname "$dev_dir")/version.plist}
    xcode=""
    if [ -n "$version_plist" ] && [ -r "$version_plist" ] && command -v plutil >/dev/null 2>&1; then
      xcode=$(plutil -extract ProductBuildVersion raw "$version_plist" 2>/dev/null || true)
    fi
    if [[ ! "$xcode" =~ ^[0-9A-Za-z]+$ ]]; then
      xcode=$(xcodebuild -version | awk '/Build version/ { print $3 }')
    fi
    sdk=$(xcrun --sdk macosx --show-sdk-version)
    echo "prefix=$stem-$generation-$xcode-$sdk"
    ;;
  keys)
    python3 -I "$here/snapshot_index.py" keys "$parts/index.json"
    ;;
  unpack)
    : "${root:?}" "${parts:?}"
    need_zstd
    if [ "$preunpacked" = 1 ]; then
      [ -d "$root" ] || { echo "mac_tree: pre-unpacked $root is missing" >&2; exit 1; }
      [ -f "$parts/listing.tsv" ] || { echo "mac_tree: pre-unpacked $parts/listing.tsv is missing" >&2; exit 1; }
      python3 -I "$here/snapshot_index.py" verify --index "$parts/index.json" --parts "$parts" >"$parts/verified-base.json"
      rm -f "$parts/.inline-digests.json"
      mkdir -p "$root/$out_rel"
    else
      [ ! -e "$root" ] || [ -z "$(ls -A "$root")" ] || { echo "mac_tree: $root isn't empty" >&2; exit 1; }
      if ! mkdir -p "$root" 2>/dev/null; then
        sudo mkdir -p "$root"
        sudo chown "$(id -u):$(id -g)" "$root"
      fi
      python3 -I "$here/snapshot_index.py" verify --index "$parts/index.json" --parts "$parts" >"$parts/verified-base.json"
      rm -f "$parts/.inline-digests.json"
      mkdir -p "$root/$out_rel"
      zstd -d -T0 -q -c "$parts/out/part.tar.zst" | bsdtar -xpf - --no-same-owner -C "$root" &
      pid_out=$!
      zstd -d -q -c "$parts/listing/listing.zst" >"$parts/listing.tsv" &
      pid_listing=$!
      (
        set -euo pipefail
        python3 -I "$here/snapshot_index.py" files --index "$parts/index.json" --parts "$parts" --part base | tr '\n' '\0' |
          xargs -0 cat | zstd -d -T0 -q | bsdtar -xpf - --no-same-owner -C "$root"
        zstd -d -T0 -q -c "$parts/overlay/part.tar.zst" | bsdtar -xpf - --no-same-owner -C "$root"
      ) &
      pid_base_overlay=$!
      wait_all "$pid_base_overlay" "$pid_out" "$pid_listing"
    fi
    python3 -I "$here/snapshot_index.py" reconcile --root "$root" --listing "$parts/listing.tsv"
    if [ -f "$root/$out_rel/.siso_fs_state" ]; then
      env -u TRIPWIRE_KEY python3 -I "$here/mtime_rescue.py" --out "$root/$out_rel" --index "$parts/index.json"
    fi
    ;;
  pack)
    : "${root:?}" "${parts:?}" "${prefix:?}" "${run:?}" "${commit:?}"
    need_zstd
    verified=""
    if [ "$new_base" = 0 ] && [ -f "$parts/verified-base.json" ]; then
      verified=$(cat "$parts/verified-base.json")
    fi
    rm -rf "$parts" && mkdir -p "$parts"
    work=$parts/.work
    mkdir -p "$work"
    if [ "$new_base" = 1 ]; then
      python3 -I "$here/snapshot_index.py" list --root "$root" --exclude "$out_rel" >"$work/base.tsv"
      mv "$work/base.tsv" "$root/.ardia-ci-base-listing.tsv"
      cut -f1 "$root/.ardia-ci-base-listing.tsv" >"$work/base.list"
      verified=$(pack_list "$work/base.list" 1 |
        python3 -I "$here/snapshot_index.py" split --root "$root" --parts "$parts" --prefix "$prefix")
    fi
    IFS=$'\t' read -r base_sha count <"$root/.ardia-ci-base.tsv"
    mkdir -p "$parts/overlay" "$parts/out" "$parts/listing" "$work/digests"
    (
      if [ -f "$root/$out_rel/.siso_fs_state" ]; then
        env -u TRIPWIRE_KEY python3 -I "$here/mtime_rescue.py" --out "$root/$out_rel" --save-mtimes "$parts/out/mtimes.gz"
      fi
    ) &
    pid_mtimes=$!
    python3 -I "$here/snapshot_index.py" list --root "$root" --exclude "$out_rel/siso_" >"$work/listing.tsv"
    LC_ALL=C awk -F '\t' -v prefix="$out_rel/" 'index($1, prefix) == 1 && ($2 == "0o100000" || $2 == "0o120000") { print $1 }' "$work/listing.tsv" >"$work/out.list"
    pack_list "$work/out.list" 1 | python3 -I "$here/snapshot_index.py" hash-write --out "$parts/out/part.tar.zst" --digest-out "$work/digests/out.json" &
    pid_out=$!
    zstd -q -3 -T0 -c "$work/listing.tsv" | python3 -I "$here/snapshot_index.py" hash-write --out "$parts/listing/listing.zst" --digest-out "$work/digests/listing.json" &
    pid_listing=$!
    python3 -I "$here/snapshot_index.py" overlay --base "$root/.ardia-ci-base-listing.tsv" --now "$work/listing.tsv" \
      --exclude "$out_rel" >"$work/overlay.list"
    pack_list "$work/overlay.list" 1 | python3 -I "$here/snapshot_index.py" hash-write --out "$parts/overlay/part.tar.zst" --digest-out "$work/digests/overlay.json" &
    pid_overlay=$!
    wait_all "$pid_overlay" "$pid_out" "$pid_listing" "$pid_mtimes"
    python3 -I "$here/snapshot_index.py" index --prefix "$prefix" --run "$run" --commit "$commit" --complete "$complete" \
      --base-sha "$base_sha" --base-count "$count" --base-new "$new_base" --verified-base "$verified" --parts "$parts" --part-digests "$work/digests" >"$parts/index.json"
    python3 -I "$here/snapshot_index.py" sign --index "$parts/index.json"
    rm -rf "$work"
    ;;
  *) echo "usage: mac_tree.sh prefix|keys|unpack|pack (--help)" >&2; exit 64 ;;
esac
